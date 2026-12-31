package dillad_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// Through the composition root: a moderator's removal of a file sends op 23 files_removed [revision] to the group's
// connected members (protocol/10 § Removing files of a message).
func TestARemovalOfFilesTellsTheGroup(t *testing.T) {
	cfg, code := testConfigInvite(t)
	cfg.Log.Level = "warn"
	srv, err := dillad.New(context.Background(), dillad.Options{Config: cfg, Clock: clock.System(), Wasm: sharedRuntime(t)})
	if err != nil {
		t.Fatalf("dillad.New: %v", err)
	}
	t.Cleanup(func() { _ = srv.Shutdown(context.Background()) })
	ts := httptest.NewServer(srv.Handler())
	t.Cleanup(ts.Close)
	h, repo, ctx := socketHandler(srv), srv.Repo(), t.Context()

	account := func(code, name string) (testDevice, id.ID, string) {
		dev := newTestDevice(t)
		rec := call(t, srv.Handler(), http.MethodPost, "/v1/accounts", "", newAccountRequest(code, name, dev))
		if rec.Code != http.StatusOK {
			t.Fatalf("POST /v1/accounts %s = %d %q", name, rec.Code, errorCode(rec))
		}
		out := decodeArray(t, rec)
		user := idOf(t, out[0])
		satisfyFactor(t, srv, user)
		token, _ := out[2].(string)
		return dev, user, token
	}
	owner, ownerID, ownerToken := account(code, "jonas")
	friend, _, friendToken := account(mintInvite(t, srv), "friend")
	rec := call(t, h, http.MethodPost, "/v1/communities", ownerToken, []any{"fika", []byte("{}"), uint64(0), uint64(0)})
	if rec.Code != http.StatusCreated {
		t.Fatalf("POST /v1/communities = %d %q", rec.Code, errorCode(rec))
	}
	community := idOf(t, decodeArray(t, rec)[0])
	if rec := call(t, h, http.MethodPost, "/v1/communities/"+community.String()+"/join", friendToken, []any{nil}); rec.Code != http.StatusOK {
		t.Fatalf("join = %d %q", rec.Code, errorCode(rec))
	}

	// A channel whose group holds the friend's message, a file the friend uploaded, and the owner's device list.
	now, channel, group, file := srv.Now().Unix(), id.New(), id.New(), bytes.Repeat([]byte{0xa1}, 32)
	entry := []any{owner.ID[:], owner.Priv.Public().(ed25519.PublicKey), uint64(0), uint64(1), nil}
	list, err := cborx.Marshal([]any{uint64(1), ownerID, uint64(1), make([]byte, 32), []any{entry}, make([]byte, 64)})
	if err != nil {
		t.Fatal(err)
	}
	if err := repo.Tx(ctx, func(tx store.Repository) error {
		for _, write := range []func() error{
			func() error {
				return tx.PutDeviceList(ctx, store.DeviceListRow{UserID: ownerID, Version: 1, Blob: list, SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: now})
			},
			func() error {
				return tx.CreateChannel(ctx, store.ChannelRow{ID: channel, CommunityID: &community, Kind: api.ChannelText, Name: "planering", SettingsJSON: []byte("{}"), HostPolicyVersion: 1, Created: now})
			},
			func() error {
				return tx.CreateGroup(ctx, store.GroupRow{GroupID: group, Binding: []byte{0x80}, Kind: api.GroupText, CommunityID: &community, TargetID: channel,
					Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now})
			},
			func() error {
				return tx.PutAppMessage(ctx, store.AppMessageRow{GroupID: group, Seq: 1, UploaderDevice: friend.ID, Blob: []byte{1}, FrankingTag: make([]byte, 32), Created: now, FrankingKeyID: id.New()})
			},
			func() error {
				return tx.PutBlob(ctx, store.BlobRow{BlobID: file, Size: 1, StorageRef: "fs:a1", Created: now})
			},
			func() error { return tx.PutBlobRef(ctx, file, channel, friend.ID, "", now) },
		} {
			if err := write(); err != nil {
				return err
			}
		}
		return nil
	}); err != nil {
		t.Fatalf("the message and its file: %v", err)
	}
	reading, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	conn := dialReady(t, reading, ts, friendToken)
	srv.Gateway().SetGroupMembers(group, []id.ID{friend.ID})

	if err := srv.Sessions().RecordCapabilities(ctx, auth.TokenHash(ownerToken), auth.WireVersion, 1, 1); err != nil {
		t.Fatalf("RecordCapabilities: %v", err)
	}
	proof, err := cborx.Marshal([]any{uint64(1), id.New(), ownerID, owner.ID, community, group, uint64(1), [][]byte{file}, uint64(srv.Now().Unix() + 25)})
	if err != nil {
		t.Fatal(err)
	}
	signature := ed25519.Sign(owner.Priv, append([]byte("dilla moderation file removal v1"), proof...))
	if rec := call(t, h, http.MethodPost, "/v1/groups/"+group.String()+"/moderation/file-removals", ownerToken, []any{proof, signature}); rec.Code != http.StatusOK {
		t.Fatalf("the removal = %d %q", rec.Code, errorCode(rec))
	}
	if payload, ok := nextOp(reading, conn, 23); !ok || len(payload) != 1 || payload[0] != uint64(1) {
		t.Fatalf("the member's connection got files_removed %v (%t), want [1]", payload, ok)
	}
}
