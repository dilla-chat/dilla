package main

import (
	"context"
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"log/slog"
	"os"
	"path/filepath"
	"testing"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// The operator deletes an account while `dillad serve` runs. The command cannot reach the running instance, whose first
// sweep after it proposes the person's device out of its encrypted group, although a thousand other groups come before
// it by their ids. The group is a direct message of testkit/fixtures/registration. The command runs on SQLite here; its
// effect on Postgres is internal/dillad's to test.
func TestUserDeleteThenTheFirstSweepProposesTheRemoves(t *testing.T) {
	h := newCLIHarness(t)
	ctx, repo, now := t.Context(), h.Repo(t), h.Now()
	must := func(what string, err error) {
		t.Helper()
		if err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	unhex := func(s string) []byte {
		t.Helper()
		b, err := hex.DecodeString(s)
		must("DecodeString", err)
		return b
	}

	raw, err := os.ReadFile("../../testkit/fixtures/registration/manifest.json")
	must("read the fixture", err)
	var fixture struct {
		User   string `json:"user_id_hex"`
		Device string `json:"device_id_hex"`
		Groups []struct {
			ID        string `json:"group_id_hex"`
			Binding   string `json:"binding_hex"`
			GroupInfo string `json:"group_info_hex"`
			Tree      string `json:"ratchet_tree_hex"`
		} `json:"groups"`
	}
	must("decode the fixture", json.Unmarshal(raw, &fixture))
	user, device, group := id.ID(unhex(fixture.User)), id.ID(unhex(fixture.Device)), id.ID(unhex(fixture.Groups[0].ID))

	// The fixture's groups take proposals of the fixture's instance key only.
	row, err := repo.GetInstance(ctx)
	must("GetInstance", err)
	seed := dstest.FixtureSenderKey()
	sender := ed25519.NewKeyFromSeed(seed[:])
	history, err := cborx.Marshal([]any{uint64(1), []any{
		[]any{uint64(0), row.ExternalSenderKeyID, []byte(sender.Public().(ed25519.PublicKey)), sender.Seed(), uint64(now), nil},
		[]any{uint64(1), row.FrankingKeyID, []byte{}, make([]byte, 32), uint64(now), nil},
	}})
	must("encode the key history", err)
	db, err := openSQLiteForTest(h.cfg.DB.Path)
	must("open the database", err)
	_, err = db.ExecContext(ctx, `UPDATE instances SET key_history = ?`, history)
	must("set the instance key", err)
	must("close the database", db.Close())

	core, err := os.ReadFile(filepath.Join("..", "..", "internal", "mlswasi", "testdata", "dilla_core_wasi.wasm"))
	must("read the wasi core", err)
	wasm, err := mlswasi.New(context.Background(), core, mlswasi.Options{PoolSize: 2})
	must("mlswasi.New", err)
	t.Cleanup(func() { _ = wasm.Close(context.Background()) })
	srv, err := dillad.New(ctx, dillad.Options{Config: h.cfg, Clock: h.clk, Wasm: wasm, Log: slog.New(slog.DiscardHandler)})
	must("dillad.New", err)
	t.Cleanup(func() { _ = srv.Shutdown(context.Background()) })

	must("CreateUser", repo.CreateUser(ctx, store.UserRow{ID: user, Username: "mallory", Display: "Mallory", UMKPub: make([]byte, 32),
		SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}))
	must("CreateDevice", repo.CreateDevice(ctx, store.DeviceRow{ID: device, UserID: user, DSKPub: make([]byte, 32), CredentialBlob: []byte{1},
		LastSeen: now, Created: now}))
	must("SeedGroup", dstest.SeedGroup(ctx, srv.DS(), repo, wasm, row.ExternalSenderKeyID, now, dstest.Group{
		GroupID: group, Binding: unhex(fixture.Groups[0].Binding), GroupInfo: unhex(fixture.Groups[0].GroupInfo), RatchetTree: unhex(fixture.Groups[0].Tree),
	}))
	must("CreateGroup", repo.Tx(ctx, func(tx store.Repository) error {
		for i := range 1000 {
			gid := id.ID{1, byte(i >> 8), byte(i)}
			if err := tx.CreateGroup(ctx, store.GroupRow{GroupID: gid, Binding: []byte{0x80}, TargetID: gid, Ciphersuite: 1,
				ExternalSenderKeyID: row.ExternalSenderKeyID, E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now}); err != nil {
				return err
			}
		}
		return nil
	}))
	removes := func() int {
		t.Helper()
		g, err := repo.GetGroup(ctx, group)
		must("GetGroup", err)
		proposals, err := repo.ListProposals(ctx, group, g.Epoch, false)
		must("ListProposals", err)
		n := 0
		for _, p := range proposals {
			if p.Kind == uint8(mlswasi.ProposalRemove) && p.TargetDevice != nil && *p.TargetDevice == device {
				n++
			}
		}
		return n
	}

	if code, out := h.Run(t, "admin", "user", "delete", "--username=mallory", "--yes", "--config="+h.ConfigPath); code != 0 {
		t.Fatalf("delete: %d %s", code, out)
	}
	if n := removes(); n != 0 {
		t.Fatalf("the command itself left %d Removes", n)
	}
	_, err = srv.DS().Sweep(ctx)
	must("Sweep", err)
	if n := removes(); n != 1 {
		t.Errorf("after the first sweep the group holds %d Removes of the device, want 1", n)
	}
}
