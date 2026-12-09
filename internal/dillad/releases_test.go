package dillad_test

import (
	"context"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// Task 17: the composition root hands cmd/dillad's Version to the release posts (S7), which queue the running post
// for a release version in each community whose releases channel is on, once, and nothing for a dev build (C1). The
// poller is started and stopped with the server.

func TestAStartOnAReleaseVersionQueuesItsRunningPostOnce(t *testing.T) {
	cfg := testConfig(t)
	cfg.Log.Level = "warn"
	// No network in a test: the poller with no URL returns at once.
	cfg.Releases.FeedURL = ""
	start := func(version string) *dillad.Server {
		t.Helper()
		s, err := dillad.New(context.Background(), dillad.Options{Config: cfg, Clock: clock.NewFake(time.Unix(1_700_000_000, 0)),
			Wasm: sharedRuntime(t), Version: version})
		if err != nil {
			t.Fatalf("dillad.New: %v", err)
		}
		return s
	}
	pending := func(s *dillad.Server, community id.ID) []store.ReleasePostRow {
		t.Helper()
		rows, err := s.Repo().ListPendingReleasePosts(context.Background(), community)
		if err != nil {
			t.Fatal(err)
		}
		return rows
	}

	first := start("0.0.0-dev")
	ctx := context.Background()
	repo := first.Repo()
	now := int64(1_700_000_000)
	owner := store.UserRow{ID: id.New(), Username: "owner", Display: "Owner", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}
	if err := repo.CreateUser(ctx, owner); err != nil {
		t.Fatal(err)
	}
	cid := id.New()
	if err := repo.CreateCommunity(ctx, store.CommunityRow{ID: cid, Owner: owner.ID, Name: "c", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
		t.Fatal(err)
	}
	ch := store.ChannelRow{ID: id.New(), CommunityID: &cid, Kind: api.ChannelText, Mode: api.ModeE2EE, Name: "releases", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
	if err := repo.CreateChannel(ctx, ch); err != nil {
		t.Fatal(err)
	}
	if err := repo.PutCommunityReleases(ctx, store.CommunityReleasesRow{CommunityID: cid, Enabled: true, ChannelID: &ch.ID, EnabledAt: now, UpdatedBy: owner.ID, UpdatedAt: now}); err != nil {
		t.Fatal(err)
	}
	if err := first.Shutdown(ctx); err != nil {
		t.Fatal(err)
	}

	dev := start("0.0.0-dev")
	if got := pending(dev, cid); len(got) != 0 {
		t.Fatalf("a dev build queued %+v", got)
	}
	if err := dev.Shutdown(ctx); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		s := start("1.2.0")
		got := pending(s, cid)
		if len(got) != 1 || got[0].Tag != "server-v1.2.0" || got[0].Event != store.ReleaseEventRunning || got[0].ChannelID != ch.ID {
			t.Fatalf("pending after starting 1.2.0 = %+v, want one running post for server-v1.2.0", got)
		}
		if err := s.Shutdown(ctx); err != nil {
			t.Fatal(err)
		}
	}
}
