package store_test

// The releases channel (00062_releases.sql): a community's setting and its exactly-once posts.
// Every case runs on both engines.

import (
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func releasePost(community, channel id.ID, tag string, event uint8, created int64) store.ReleasePostRow {
	return store.ReleasePostRow{CommunityID: community, ChannelID: channel, Tag: tag, Event: event, Kind: store.ReleaseKindServer, CreatedAt: created}
}

func mustPutRelease(ctx context.Context, t *testing.T, repo store.Repository, p store.ReleasePostRow) {
	t.Helper()
	if inserted, err := repo.PutReleasePost(ctx, p); err != nil || !inserted {
		t.Fatalf("PutReleasePost(%s) = %v, %v; want inserted", p.Tag, inserted, err)
	}
}

// The key (community, channel, tag, event) is inserted once; the same tag with another event, or
// in another channel, is its own row; the table refuses a tag, event or kind out of range.
func TestReleasePostKeyIsExactlyOnce(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			community := seedCommunity(ctx, t, repo)
			channel, other := id.New(), id.New()
			first := releasePost(community, channel, "v1.0.0", store.ReleaseEventPublished, 10)
			mustPutRelease(ctx, t, repo, first)
			dup := first
			dup.Kind, dup.CreatedAt = store.ReleaseKindDesktop, 99
			if inserted, err := repo.PutReleasePost(ctx, dup); err != nil || inserted {
				t.Fatalf("a second row for one key = %v, %v; want not inserted", inserted, err)
			}
			rows, err := repo.ListPendingReleasePosts(ctx, community)
			if err != nil || len(rows) != 1 || rows[0].Kind != store.ReleaseKindServer || rows[0].CreatedAt != 10 {
				t.Fatalf("pending = %+v, %v; want the first row unchanged", rows, err)
			}
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v1.0.0", store.ReleaseEventRunning, 11))
			mustPutRelease(ctx, t, repo, releasePost(community, other, "v1.0.0", store.ReleaseEventPublished, 12))
			for name, bad := range map[string]store.ReleasePostRow{
				"empty tag":    releasePost(community, channel, "", store.ReleaseEventPublished, 1),
				"long tag":     releasePost(community, channel, string(make([]byte, 65)), store.ReleaseEventPublished, 1),
				"event 2":      releasePost(community, channel, "v2", 2, 1),
				"kind 2":       {CommunityID: community, ChannelID: channel, Tag: "v3", Event: 0, Kind: 2, CreatedAt: 1},
				"no community": releasePost(id.New(), channel, "v4", store.ReleaseEventPublished, 1),
			} {
				if inserted, err := repo.PutReleasePost(ctx, bad); err == nil {
					t.Fatalf("%s was stored (inserted=%v)", name, inserted)
				}
			}
			long := releasePost(community, channel, string(make([]byte, 0)), 0, 1)
			long.Tag = "0123456789012345678901234567890123456789012345678901234567890123"
			mustPutRelease(ctx, t, repo, long)
		})
	}
}

// A confirm stamps a pending row once; a repeat, an unknown key and the wrong event change nothing.
func TestMarkReleasePostedIsIdempotent(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			community := seedCommunity(ctx, t, repo)
			channel := id.New()
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v1", store.ReleaseEventPublished, 10))
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v1", store.ReleaseEventRunning, 11))
			if ok, err := repo.MarkReleasePosted(ctx, community, channel, "v1", store.ReleaseEventPublished, 500); err != nil || !ok {
				t.Fatalf("first mark = %v, %v; want true", ok, err)
			}
			if ok, err := repo.MarkReleasePosted(ctx, community, channel, "v1", store.ReleaseEventPublished, 900); err != nil || ok {
				t.Fatalf("second mark = %v, %v; want false", ok, err)
			}
			if ok, err := repo.MarkReleasePosted(ctx, community, channel, "v9", store.ReleaseEventPublished, 500); err != nil || ok {
				t.Fatalf("an unknown tag = %v, %v; want false", ok, err)
			}
			rows, err := repo.ListPendingReleasePosts(ctx, community)
			if err != nil || len(rows) != 1 || rows[0].Event != store.ReleaseEventRunning {
				t.Fatalf("pending = %+v, %v; want only the running row", rows, err)
			}
			// The stamp is the first one: a row put again does not reset it.
			if inserted, err := repo.PutReleasePost(ctx, releasePost(community, channel, "v1", store.ReleaseEventPublished, 12)); err != nil || inserted {
				t.Fatalf("re-put of a posted row = %v, %v; want not inserted", inserted, err)
			}
			if rows, _ := repo.ListPendingReleasePosts(ctx, community); len(rows) != 1 {
				t.Fatalf("pending after the re-put = %+v; want 1", rows)
			}
		})
	}
}

// A give-up (ruling R11) retires a pending row without stamping it posted: it is no longer pending, a
// repeat and an unknown key change nothing, a posted row cannot be given up, and the count sees it.
func TestMarkReleaseGivenUpRetiresTheRow(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			community := seedCommunity(ctx, t, repo)
			channel := id.New()
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v1", store.ReleaseEventPublished, 10))
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v1", store.ReleaseEventRunning, 11))
			mustPutRelease(ctx, t, repo, releasePost(community, channel, "v0", store.ReleaseEventPublished, 9))
			if n, err := repo.CountGivenUpReleasePosts(ctx); err != nil || n != 0 {
				t.Fatalf("given up before = %d, %v; want 0", n, err)
			}
			if ok, err := repo.MarkReleaseGivenUp(ctx, community, channel, "v1", store.ReleaseEventPublished, 500); err != nil || !ok {
				t.Fatalf("first give-up = %v, %v; want true", ok, err)
			}
			if ok, err := repo.MarkReleaseGivenUp(ctx, community, channel, "v1", store.ReleaseEventPublished, 900); err != nil || ok {
				t.Fatalf("second give-up = %v, %v; want false", ok, err)
			}
			if ok, err := repo.MarkReleaseGivenUp(ctx, community, channel, "v9", store.ReleaseEventPublished, 500); err != nil || ok {
				t.Fatalf("an unknown tag = %v, %v; want false", ok, err)
			}
			if ok, err := repo.MarkReleasePosted(ctx, community, channel, "v0", store.ReleaseEventPublished, 500); err != nil || !ok {
				t.Fatalf("mark v0 posted = %v, %v", ok, err)
			}
			if ok, err := repo.MarkReleaseGivenUp(ctx, community, channel, "v0", store.ReleaseEventPublished, 600); err != nil || ok {
				t.Fatalf("a posted row given up = %v, %v; want false", ok, err)
			}
			rows, err := repo.ListPendingReleasePosts(ctx, community)
			if err != nil || len(rows) != 1 || rows[0].Event != store.ReleaseEventRunning {
				t.Fatalf("pending = %+v, %v; want only the running row", rows, err)
			}
			if n, err := repo.CountGivenUpReleasePosts(ctx); err != nil || n != 1 {
				t.Fatalf("given up = %d, %v; want 1", n, err)
			}
			// The key stays: the row put again is not inserted, so it is never handed over again.
			if inserted, err := repo.PutReleasePost(ctx, releasePost(community, channel, "v1", store.ReleaseEventPublished, 12)); err != nil || inserted {
				t.Fatalf("re-put of a given-up row = %v, %v; want not inserted", inserted, err)
			}
		})
	}
}

// Pending rows come back oldest first, only the community's own, and a row stored posted is not pending.
func TestPendingPostsAreOldestFirst(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			community, elsewhere := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo)
			channel := id.New()
			for _, p := range []store.ReleasePostRow{
				releasePost(community, channel, "v3", store.ReleaseEventPublished, 30),
				releasePost(community, channel, "v1", store.ReleaseEventPublished, 10),
				releasePost(community, channel, "v2", store.ReleaseEventPublished, 20),
				releasePost(elsewhere, channel, "v0", store.ReleaseEventPublished, 5),
			} {
				mustPutRelease(ctx, t, repo, p)
			}
			baseline := releasePost(community, channel, "v0", store.ReleaseEventRunning, 1)
			now := int64(1)
			baseline.PostedAt = &now
			mustPutRelease(ctx, t, repo, baseline)
			rows, err := repo.ListPendingReleasePosts(ctx, community)
			if err != nil || len(rows) != 3 {
				t.Fatalf("pending = %+v, %v; want 3", rows, err)
			}
			for i, tag := range []string{"v1", "v2", "v3"} {
				if rows[i].Tag != tag || rows[i].PostedAt != nil || rows[i].ChannelID != channel || rows[i].CommunityID != community {
					t.Fatalf("pending[%d] = %+v, want %s unposted", i, rows[i], tag)
				}
			}
			if rows, err := repo.ListPendingReleasePosts(ctx, id.New()); err != nil || len(rows) != 0 {
				t.Fatalf("pending of a stranger = %+v, %v; want none", rows, err)
			}
		})
	}
}

// The setting round-trips, an unknown community is ErrNotFound, only the enabled ones with a channel
// are listed, and P20's enable (the row plus the running baseline, in one Tx) leaves nothing pending.
func TestCommunityReleasesRoundTrip(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			a, b, c := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo)
			admin, channel := seedUser(ctx, t, repo).ID, id.New()
			if _, err := repo.GetCommunityReleases(ctx, a); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a community with no row = %v, want ErrNotFound", err)
			}
			off := store.CommunityReleasesRow{CommunityID: a, UpdatedBy: admin, UpdatedAt: 5}
			if err := repo.PutCommunityReleases(ctx, off); err != nil {
				t.Fatalf("PutCommunityReleases: %v", err)
			}
			got, err := repo.GetCommunityReleases(ctx, a)
			if err != nil || got.Enabled || got.ChannelID != nil || got.EnabledAt != 0 || got.UpdatedBy != admin || got.UpdatedAt != 5 {
				t.Fatalf("round trip = %+v, %v; want %+v", got, err, off)
			}
			// Enabled without a channel, and a disabled one with a channel, are not listed.
			if err := repo.PutCommunityReleases(ctx, store.CommunityReleasesRow{CommunityID: b, Enabled: true, UpdatedBy: admin, UpdatedAt: 6}); err != nil {
				t.Fatal(err)
			}
			if err := repo.PutCommunityReleases(ctx, store.CommunityReleasesRow{CommunityID: c, ChannelID: &channel, UpdatedBy: admin, UpdatedAt: 6}); err != nil {
				t.Fatal(err)
			}
			if rows, err := repo.ListEnabledReleaseCommunities(ctx); err != nil || len(rows) != 0 {
				t.Fatalf("enabled = %+v, %v; want none", rows, err)
			}
			now := int64(700)
			err = repo.Tx(ctx, func(tx store.Repository) error {
				if err := tx.PutCommunityReleases(ctx, store.CommunityReleasesRow{
					CommunityID: a, Enabled: true, ChannelID: &channel, EnabledAt: now, UpdatedBy: admin, UpdatedAt: now,
				}); err != nil {
					return err
				}
				baseline := releasePost(a, channel, "v1.2.3", store.ReleaseEventRunning, now)
				baseline.PostedAt = &now
				_, err := tx.PutReleasePost(ctx, baseline)
				return err
			})
			if err != nil {
				t.Fatalf("enable: %v", err)
			}
			rows, err := repo.ListEnabledReleaseCommunities(ctx)
			if err != nil || len(rows) != 1 || rows[0].CommunityID != a || !rows[0].Enabled || rows[0].ChannelID == nil ||
				*rows[0].ChannelID != channel || rows[0].EnabledAt != now || rows[0].UpdatedAt != now {
				t.Fatalf("enabled = %+v, %v; want community a, enabled at %d", rows, err, now)
			}
			if pending, err := repo.ListPendingReleasePosts(ctx, a); err != nil || len(pending) != 0 {
				t.Fatalf("pending after enable = %+v, %v; want none", pending, err)
			}
			if err := repo.PutCommunityReleases(ctx, store.CommunityReleasesRow{CommunityID: id.New(), UpdatedBy: admin}); err == nil {
				t.Fatal("a row for no community was stored")
			}
		})
	}
}
