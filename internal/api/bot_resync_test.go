package api_test

import (
	"context"
	"errors"
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// Winter follow-ups Task 11 (S1), against the real ResolverACL: a Bot that holds its leaf in a text group resyncs it
// while the channel is a Bot channel, and is refused 404 once the channel is unmarked, before the sync's Remove of its
// leaf lands (a stale feed's "marked" view). No external commit can be accepted in this repository, and the fixture's
// group has no MLS state, so "admitted" means the commit got past the guard to the commit path (which then fails on
// the missing state), and "refused" means the guard's 404.
//
// On both engines: DILLA_TEST_PG adds a migrated Postgres repository, so the ACL's Bot-channel read runs on each.
func TestABotResyncAfterAnUnmarkIsRefused(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) { botResyncAfterAnUnmarkIsRefused(t, repo) })
	}
}

func botResyncAfterAnUnmarkIsRefused(t *testing.T, repo store.Repository) {
	f := newCatalogFixtureOn(t, repo, func(d *api.Deps) { d.BotMembership = &voidingDS{recordingDS: &recordingDS{}} })
	ctx := context.Background()
	cid := f.community
	group := store.GroupRow{GroupID: id.New(), Binding: []byte{0x80}, Kind: 0, CommunityID: &cid, TargetID: f.text,
		Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1,
		Created: f.deps.Clock.Now().Unix()}
	if err := f.deps.Repo.CreateGroup(ctx, group); err != nil {
		t.Fatal(err)
	}
	botLeafIn(t, f, group.GroupID)

	wasm, err := mlswasi.New(ctx, apiFixtureData(t).wasm, mlswasi.Options{PoolSize: 2, CacheDir: apiWasmCacheDir(t)})
	if err != nil {
		t.Fatalf("mlswasi.New: %v", err)
	}
	t.Cleanup(func() { _ = wasm.Close(context.Background()) })
	var keys ds.InstanceKeys
	keys.InstanceID = f.deps.Instance.InstanceID
	keys.ExternalSenderPriv[0] = 1
	d, err := ds.New(ds.Options{Store: f.deps.Repo, Wasm: wasm, Clock: clock.System(), Keys: keys,
		Policy: ds.DefaultPolicy(), ACL: api.ResolverACL{Repo: f.deps.Repo}})
	if err != nil {
		t.Fatalf("ds.New: %v", err)
	}
	t.Cleanup(func() { _ = d.Shutdown(context.Background()) })

	bot := auth.Session{UserID: f.botUser, DeviceID: f.botDevice, Scope: auth.ScopeEnrolled, WireVersion: auth.WireVersion, E2EEVersion: 1, MediaVersion: 1,
		Bot: &auth.BotSessionBinding{InstallationID: f.installation, State: store.BotInstallationReady}}
	refused := func() bool {
		t.Helper()
		_, err := d.Resync(ctx, bot, group.GroupID, ds.ResyncRequest{ExternalCommit: []byte{0x00, 0x01, 0x02}, GroupInfo: []byte{0x03}})
		if err == nil {
			t.Fatal("resync of placeholder bytes was accepted")
		}
		var dsErr *ds.Error
		return errors.As(err, &dsErr) && dsErr.Code == "E_NOT_FOUND" && dsErr.Status == http.StatusNotFound
	}

	if rec := putCBORAuth(f.h, f.botChannelPath(f.text), nil, f.ownerTok); rec.Code != http.StatusNoContent {
		t.Fatalf("mark = %d", rec.Code)
	}
	if refused() {
		t.Fatal("a Bot channel's resync by its leaf holder was refused 404")
	}
	if rec := deleteAuthCBOR(f.h, f.botChannelPath(f.text), f.ownerTok); rec.Code != http.StatusNoContent {
		t.Fatalf("unmark = %d", rec.Code)
	}
	if !refused() {
		t.Fatal("a resync after the unmark was not refused 404 E_NOT_FOUND")
	}
}
