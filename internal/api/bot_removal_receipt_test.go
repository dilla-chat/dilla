package api_test

import (
	"bytes"
	"context"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestBotRemovalReceiptRequiresAcceptedActionAndCurrentCapability(t *testing.T) {
	f := newBotModerationFixture(t, 0)
	request := id.New()
	path := "/v1/bot-runtime/installations/" + f.installation.String() + "/moderation/removals/" + request.String()
	if got := doCBORAuth(f.h, http.MethodGet, path, nil, f.token); got.Code != http.StatusForbidden {
		t.Fatalf("without removal capability = %d: %s", got.Code, got.Body.String())
	}
	ctx := context.Background()
	f.allowRemovals(t)
	if got := doCBORAuth(f.h, http.MethodGet, path, nil, f.token); got.Code != http.StatusNotFound {
		t.Fatalf("unaccepted request = %d: %s", got.Code, got.Body.String())
	}
	actor, actorDevice, action := id.New(), id.New(), id.New()
	proof, err := cborx.Marshal([]any{uint64(1), request, actor, actorDevice, f.community, f.group, uint64(1), uint64(f.deps.Clock.Now().Unix() + 30)})
	if err != nil {
		t.Fatal(err)
	}
	if err := f.deps.Repo.Tx(ctx, func(tx store.Repository) error {
		_, err := tx.AcceptModerationRemoval(ctx, store.ModerationRemovalRow{RequestID: request, ActionID: action,
			CommunityID: f.community, GroupID: f.group, TargetSequence: 1, Proof: proof, Signature: make([]byte, 64), AcceptedAt: f.deps.Clock.Now().Unix()})
		return err
	}); err != nil {
		t.Fatal(err)
	}
	got := doCBORAuth(f.h, http.MethodGet, path, nil, f.token)
	if got.Code != http.StatusOK {
		t.Fatalf("accepted receipt = %d: %s", got.Code, got.Body.String())
	}
	var wire []any
	if err := cborx.Unmarshal(got.Body.Bytes(), &wire); err != nil || len(wire) != 8 {
		t.Fatalf("receipt wire = %v, %v", wire, err)
	}
	wrong := "/v1/bot-runtime/installations/" + id.New().String() + "/moderation/removals/" + request.String()
	if got := doCBORAuth(f.h, http.MethodGet, wrong, nil, f.token); got.Code != http.StatusForbidden {
		t.Fatalf("foreign installation = %d", got.Code)
	}
}

// allowRemovals gives the fixture's installation the removal capability, which both receipts of a removal need.
func (f botModerationFixture) allowRemovals(t *testing.T) {
	t.Helper()
	if err := f.deps.Repo.Tx(t.Context(), func(tx store.Repository) error {
		row, err := tx.GetBotInstallation(t.Context(), f.installation)
		if err != nil {
			return err
		}
		row.Capabilities |= 1 << 5
		row.Revision++
		return tx.UpdateBotInstallation(t.Context(), row.ID, row.Revision-1, row)
	}); err != nil {
		t.Fatal(err)
	}
}

// receiptOf asks for the receipt of request, kind being the route's last word before it.
func (f botModerationFixture) receiptOf(kind string, installation, request id.ID) *httptest.ResponseRecorder {
	return doCBORAuth(f.h, http.MethodGet, "/v1/bot-runtime/installations/"+installation.String()+"/moderation/"+kind+"/"+request.String(), nil, f.token)
}

// accepted writes an accepted removal from message 1 of group: of one file of it, or of the message itself.
func (f botModerationFixture) accepted(t *testing.T, community, group id.ID, ofFile bool) store.ModerationRemovalRow {
	t.Helper()
	row := store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(), CommunityID: community, GroupID: group,
		TargetSequence: 1, Signature: make([]byte, 64), AcceptedAt: f.deps.Clock.Now().Unix()}
	proof := []any{uint64(1), row.RequestID, f.target, f.device, community, group, row.TargetSequence}
	accept := store.Repository.AcceptModerationRemoval
	if ofFile {
		proof = append(proof, [][]byte{bytes.Repeat([]byte{7}, 32)})
		accept = store.Repository.AcceptModerationFileRemoval
	}
	row.Proof = mustCBOR(t, append(proof, uint64(row.AcceptedAt+25)))
	if err := f.deps.Repo.Tx(t.Context(), func(tx store.Repository) (err error) {
		row, err = accept(tx, t.Context(), row)
		return err
	}); err != nil {
		t.Fatal(err)
	}
	return row
}

// The Bot takes the reason of a removal of files only for one this instance accepted in the Bot's own server.
func TestFileRemovalReceiptForTheBot(t *testing.T) {
	f := newBotModerationFixture(t, 0)
	removal := f.accepted(t, f.community, f.group, true)
	if got := f.receiptOf("file-removals", f.installation, removal.RequestID); got.Code != http.StatusForbidden {
		t.Fatalf("without the removal capability = %d: %x", got.Code, got.Body.Bytes())
	}
	f.allowRemovals(t)
	receipt := mustCBOR(t, []any{removal.ActionID, f.community, f.group, f.target, f.device, uint64(1), removal.Revision, uint64(removal.AcceptedAt)})
	isFound := func(when string) {
		t.Helper()
		got := f.receiptOf("file-removals", f.installation, removal.RequestID)
		if got.Code != http.StatusOK || !bytes.Equal(got.Body.Bytes(), receipt) {
			t.Fatalf("%s: %d %x, want %x", when, got.Code, got.Body.Bytes(), receipt)
		}
	}
	isFound("the accepted removal")

	message := f.accepted(t, f.community, f.group, false)
	isFound("once the message is removed too")
	if got := f.receiptOf("file-removals", id.New(), removal.RequestID); got.Code != http.StatusForbidden {
		t.Fatalf("for another installation = %d: %x", got.Code, got.Body.Bytes())
	}

	// Each kind of removal answers on its own route only.
	unused := f.receiptOf("file-removals", f.installation, id.New())
	if unused.Code != http.StatusNotFound {
		t.Fatalf("an unused id = %d: %x", unused.Code, unused.Body.Bytes())
	}
	for what, got := range map[string]*httptest.ResponseRecorder{
		"a message removal among the files' removals": f.receiptOf("file-removals", f.installation, message.RequestID),
		"a file removal among the messages' removals": f.receiptOf("removals", f.installation, removal.RequestID),
	} {
		if got.Code != http.StatusNotFound {
			t.Errorf("%s = %d: %x", what, got.Code, got.Body.Bytes())
		}
	}
}

// Another server's removal is answered as an id that nobody used, byte for byte: a Bot learns nothing about a server
// that it is not in.
func TestARemovalReceiptOfAnotherServerIsUnknown(t *testing.T) {
	f := newBotModerationFixture(t, 0)
	f.allowRemovals(t)
	other, group, now := seedBotCommunity(t, f.deps, f.target), id.New(), f.deps.Clock.Now().Unix()
	if err := f.deps.Repo.CreateGroup(t.Context(), store.GroupRow{GroupID: group, Binding: []byte{0x80}, Kind: api.GroupText,
		CommunityID: &other, TargetID: id.New(), Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1,
		MediaVersion: 1, PolicyVersion: 1, Created: now}); err != nil {
		t.Fatal(err)
	}
	if err := f.deps.Repo.PutAppMessage(t.Context(), store.AppMessageRow{GroupID: group, Seq: 1, UploaderDevice: f.device,
		Blob: []byte("ciphertext"), FrankingTag: make([]byte, 32), Created: now, FrankingKeyID: f.deps.Instance.FrankingKeyID}); err != nil {
		t.Fatal(err)
	}
	for kind, ofFile := range map[string]bool{"removals": false, "file-removals": true} {
		unused := f.receiptOf(kind, f.installation, id.New())
		got := f.receiptOf(kind, f.installation, f.accepted(t, other, group, ofFile).RequestID)
		if got.Code != http.StatusNotFound || !bytes.Equal(got.Body.Bytes(), unused.Body.Bytes()) {
			t.Errorf("%s: another server's = %d %x, an unused id = %d %x", kind, got.Code, got.Body.Bytes(), unused.Code, unused.Body.Bytes())
		}
	}
}
