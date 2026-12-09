package api_test

import (
	"context"
	"fmt"
	"net/http"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/releasefeed"
	"github.com/dilla-chat/dilla/internal/store"
)

// The releases channel, Task 17 (docs/superpowers/specs/2026-12-06-releases-channel-design.md): the release posts
// queued exactly once per (community, channel, tag, event), handed to the Bot as feed kind 12 until it confirms them
// with POST /v1/bot-runtime/communities/{community}/release-posts.

// postsFixture is the releases fixture with the release posts wired as its ReleasesHooks, and a Bot feed over them.
type postsFixture struct {
	*releasesFixture
	posts *api.ReleasePosts
	feed  *api.BotFeed
	fgw   *feedGateway
	clk   *clock.Fake
}

func newPostsFixture(t *testing.T, f *releasesFixture) *postsFixture {
	t.Helper()
	p := &postsFixture{releasesFixture: f, fgw: &feedGateway{frames: map[id.ID][]gateway.Frame{}}, clk: f.deps.Clock.(*clock.Fake)}
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	p.posts = p.newPosts()
	p.feed = api.NewBotFeed(ctx, api.BotFeedOptions{Repo: f.deps.Repo, Gateway: p.fgw, Log: f.deps.Log, Clock: f.deps.Clock, Releases: p.posts})
	t.Cleanup(p.feed.Stop)
	f.hooks.mu.Lock()
	f.hooks.next = p.posts
	f.hooks.posted = p.feed.ReleasesChanged
	f.hooks.mu.Unlock()
	return p
}

// newPosts is a ReleasePosts over the fixture's store, as a fresh dillad start builds it.
func (p *postsFixture) newPosts() *api.ReleasePosts {
	return api.NewReleasePosts(api.ReleasePostsOptions{Repo: p.deps.Repo, Clock: p.deps.Clock, Log: p.deps.Log,
		Notify: func(c id.ID) {
			if p.feed != nil {
				p.feed.ReleasesChanged(c)
			}
		}})
}

func rel(tag, kind, version string, at time.Time) releasefeed.Release {
	return releasefeed.Release{Tag: tag, Kind: kind, Version: version, Title: "dilla " + tag, Body: "## Notes for " + tag, PublishedAt: at}
}

func feedOf(rs ...releasefeed.Release) releasefeed.Feed {
	return releasefeed.Feed{Releases: rs}
}

// postKey names one release_posts row as "channel tag event kind".
func postKey(ch id.ID, tag string, event, kind uint8) string {
	return fmt.Sprintf("%s %s %d %d", ch, tag, event, kind)
}

func (p *postsFixture) pendingOf(t *testing.T, community id.ID) []string {
	t.Helper()
	rows, err := p.deps.Repo.ListPendingReleasePosts(context.Background(), community)
	if err != nil {
		t.Fatal(err)
	}
	out := make([]string, 0, len(rows))
	for _, r := range rows {
		out = append(out, postKey(r.ChannelID, r.Tag, r.Event, r.Kind))
	}
	slices.Sort(out)
	return out
}

func (p *postsFixture) pending(t *testing.T) []string { return p.pendingOf(t, p.community) }

func wantKeys(t *testing.T, label string, got []string, want ...string) {
	t.Helper()
	slices.Sort(want)
	if !slices.Equal(got, want) {
		t.Fatalf("%s = %q, want %q", label, got, want)
	}
}

func (p *postsFixture) drain(t *testing.T) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	if err := p.feed.Drain(ctx); err != nil {
		t.Fatalf("Drain: %v", err)
	}
}

func (p *postsFixture) identify(t *testing.T) *feedStream {
	t.Helper()
	s := &feedStream{installation: p.installation, community: p.community, device: p.botDevice}
	p.feed.BotIdentified(s)
	p.drain(t)
	return s
}

// releaseEvent is one decoded kind 12.
type releaseEvent struct {
	community, channel id.ID
	event, kind        uint64
	tag, title, body   string
}

func releasesIn(t *testing.T, frames []gateway.Frame) []releaseEvent {
	t.Helper()
	var out []releaseEvent
	for _, ev := range decodeFeed(t, frames) {
		if ev.kind != gateway.BotEventRelease {
			continue
		}
		if len(ev.body) != 7 {
			t.Fatalf("kind 12 has %d elements, want 7", len(ev.body))
		}
		r := releaseEvent{community: feedID(t, ev.body[0]), channel: feedID(t, ev.body[1]), event: feedUint(t, ev.body[2]), kind: feedUint(t, ev.body[3])}
		for i, s := range []*string{&r.tag, &r.title, &r.body} {
			if err := cborx.Unmarshal(ev.body[4+i], s); err != nil {
				t.Fatalf("kind 12 element %d: %v", 4+i, err)
			}
		}
		out = append(out, r)
	}
	return out
}

func tagsOf(rs []releaseEvent) []string {
	out := make([]string, 0, len(rs))
	for _, r := range rs {
		out = append(out, fmt.Sprintf("%s/%d", r.tag, r.event))
	}
	return out
}

func (p *postsFixture) confirmPath(community id.ID) string {
	return "/v1/bot-runtime/communities/" + community.String() + "/release-posts"
}

func (p *postsFixture) confirm(t *testing.T, community, channel id.ID, tag string, event uint8, token string) int {
	t.Helper()
	return postCBORAuth(p.h, p.confirmPath(community), mustCBOR(t, []any{channel, tag, uint64(event)}), token).Code
}

// The feed the tests use: two server and two desktop releases, all published before the turn-on.
func (p *postsFixture) olderFeed() releasefeed.Feed {
	now := p.clk.Now()
	return feedOf(
		rel("server-v1.2.0", "server", "1.2.0", now.Add(-1*time.Hour)),
		rel("desktop-gpui-v1.1.0", "desktop", "1.1.0", now.Add(-2*time.Hour)),
		rel("server-v1.1.0", "server", "1.1.0", now.Add(-3*time.Hour)),
		rel("desktop-gpui-v1.0.0", "desktop", "1.0.0", now.Add(-4*time.Hour)),
	)
}

func TestTurningOnQueuesOnlyTheNewestOfEachKind(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.2.0"); err != nil {
			t.Fatal(err)
		}
		p.posts.FeedArrived(ctx, p.olderFeed())
		wantKeys(t, "pending before the turn-on", p.pending(t))
		f.turnOn(t)
		wantKeys(t, "pending after the turn-on", p.pending(t),
			postKey(f.text, "server-v1.2.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(f.text, "desktop-gpui-v1.1.0", store.ReleaseEventPublished, store.ReleaseKindDesktop))
		// P20: the running version is the baseline, written already posted.
		inserted, err := p.deps.Repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: f.community, ChannelID: f.text, Tag: "server-v1.2.0",
			Event: store.ReleaseEventRunning, Kind: store.ReleaseKindServer, CreatedAt: p.clk.Now().Unix()})
		if err != nil || inserted {
			t.Fatalf("the running baseline: inserted %v, %v; want it already there", inserted, err)
		}
	})
}

func TestANewServerEntryIsQueuedOnce(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		f.turnOn(t)
		older := p.olderFeed()
		p.posts.FeedArrived(ctx, older)
		p.clk.Advance(2 * time.Minute)
		next := feedOf(append([]releasefeed.Release{rel("server-v1.3.0", "server", "1.3.0", p.clk.Now().Add(-time.Minute))}, older.Releases...)...)
		p.posts.FeedArrived(ctx, next)
		p.posts.FeedArrived(ctx, next)
		wantKeys(t, "pending", p.pending(t),
			postKey(f.text, "server-v1.3.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(f.text, "server-v1.2.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(f.text, "desktop-gpui-v1.1.0", store.ReleaseEventPublished, store.ReleaseKindDesktop))
		for _, k := range []struct {
			tag string
		}{{"server-v1.3.0"}, {"server-v1.2.0"}, {"desktop-gpui-v1.1.0"}} {
			if code := p.confirm(t, f.community, f.text, k.tag, store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
				t.Fatalf("confirm %s = %d", k.tag, code)
			}
		}
		p.posts.FeedArrived(ctx, next)
		wantKeys(t, "pending after the Bot confirmed", p.pending(t))
	})
}

func TestOlderEntriesThanTheTurnOnAreNotBackfilled(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		// Turned on before the feed was fetched: the first feed still brings only the newest of each kind.
		f.turnOn(t)
		wantKeys(t, "pending before any feed", p.pending(t))
		p.clk.Advance(time.Minute)
		p.posts.FeedArrived(ctx, p.olderFeed())
		wantKeys(t, "pending", p.pending(t),
			postKey(f.text, "server-v1.2.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(f.text, "desktop-gpui-v1.1.0", store.ReleaseEventPublished, store.ReleaseKindDesktop))
	})
}

func TestTwoStartsOnOneVersionQueueOneRunningPost(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.0.0"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		// A restart on the version it was turned on under announces nothing (P20).
		if err := p.newPosts().Started(ctx, "1.0.0"); err != nil {
			t.Fatal(err)
		}
		wantKeys(t, "pending after a restart on the same version", p.pending(t))
		for range 2 {
			if err := p.newPosts().Started(ctx, "1.1.0"); err != nil {
				t.Fatal(err)
			}
		}
		wantKeys(t, "pending after two starts on 1.1.0", p.pending(t),
			postKey(f.text, "server-v1.1.0", store.ReleaseEventRunning, store.ReleaseKindServer))
	})
}

func TestADevBuildQueuesNoRunningPost(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		// Turned on under a dev build: no baseline either.
		if err := p.posts.Started(ctx, "0.0.0-dev"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		for _, v := range []string{"0.0.0-dev", "1.2.0-dev", "1.2.0-dev.4", "1.2.0-rc.1.DEV", "1.2.0-gpui15dev", "", "v1.2.0", "1.2", "1.2.0+abc", "1.2.0-"} {
			if err := p.newPosts().Started(ctx, v); err != nil {
				t.Fatal(err)
			}
			wantKeys(t, "pending after starting "+v, p.pending(t))
		}
		// A prerelease that is not a dev build is a release.
		if err := p.newPosts().Started(ctx, "0.1.0-gpui15"); err != nil {
			t.Fatal(err)
		}
		wantKeys(t, "pending after starting 0.1.0-gpui15", p.pending(t),
			postKey(f.text, "v0.1.0-gpui15", store.ReleaseEventRunning, store.ReleaseKindServer))
	})
}

func TestAPendingPostIsSentAgainUntilTheBotConfirms(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.2.0"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		if got := releasesIn(t, p.identify(t).sent); len(got) != 0 {
			t.Fatalf("snapshot before any feed carried %v", tagsOf(got))
		}
		p.fgw.take(p.botDevice)
		p.posts.FeedArrived(ctx, p.olderFeed())
		p.drain(t)
		live := releasesIn(t, p.fgw.take(p.botDevice))
		if !slices.Equal(tagsOf(live), []string{"desktop-gpui-v1.1.0/0", "server-v1.2.0/0"}) {
			t.Fatalf("live = %v, want the two newest, oldest first", tagsOf(live))
		}
		want := releaseEvent{community: f.community, channel: f.text, event: 0, kind: 0, tag: "server-v1.2.0", title: "dilla server-v1.2.0", body: "## Notes for server-v1.2.0"}
		if live[1] != want {
			t.Fatalf("the server post = %+v, want %+v", live[1], want)
		}
		if live[0].kind != 1 {
			t.Fatalf("the desktop post's kind = %d, want 1", live[0].kind)
		}
		// Poked again, unconfirmed: sent again.
		p.feed.ReleasesChanged(f.community)
		p.drain(t)
		if got := releasesIn(t, p.fgw.take(p.botDevice)); len(got) != 2 {
			t.Fatalf("poked again: %v, want both again", tagsOf(got))
		}
		// In the snapshot: after everything else, right before snapshot_end.
		s := p.identify(t)
		events := decodeFeed(t, s.sent)
		n := len(events)
		if n < 3 || events[n-1].kind != gateway.BotEventSnapshotEnd || events[n-2].kind != gateway.BotEventRelease || events[n-3].kind != gateway.BotEventRelease {
			kinds := make([]uint64, 0, n)
			for _, e := range events {
				kinds = append(kinds, e.kind)
			}
			t.Fatalf("snapshot kinds = %v, want the two release posts right before snapshot_end", kinds)
		}
		p.fgw.take(p.botDevice)
		for range 2 {
			if code := p.confirm(t, f.community, f.text, "server-v1.2.0", store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
				t.Fatalf("confirm = %d, want 204 (twice)", code)
			}
		}
		p.drain(t)
		if got := tagsOf(releasesIn(t, p.fgw.take(p.botDevice))); !slices.Equal(got, []string{"desktop-gpui-v1.1.0/0"}) {
			t.Fatalf("after the confirm, live = %v, want the desktop post only", got)
		}
		if got := tagsOf(releasesIn(t, p.identify(t).sent)); !slices.Equal(got, []string{"desktop-gpui-v1.1.0/0"}) {
			t.Fatalf("after the confirm, snapshot = %v, want the desktop post only", got)
		}
	})
}

// P19: a running post waits until the feed was fetched since start, and until its release's published post is
// confirmed, so the Bot can reply to it instead of posting the notes twice.
func TestTheRunningPostFollowsItsPublishedPost(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.0.0"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		p.identify(t)
		p.clk.Advance(2 * time.Minute)
		if err := p.posts.Started(ctx, "1.1.0"); err != nil {
			t.Fatal(err)
		}
		p.drain(t)
		if got := releasesIn(t, p.fgw.take(p.botDevice)); len(got) != 0 {
			t.Fatalf("before any feed: %v, want the running post held", tagsOf(got))
		}
		p.posts.FeedArrived(ctx, feedOf(rel("server-v1.1.0", "server", "1.1.0", p.clk.Now().Add(-time.Minute))))
		p.drain(t)
		if got := tagsOf(releasesIn(t, p.fgw.take(p.botDevice))); !slices.Equal(got, []string{"server-v1.1.0/0"}) {
			t.Fatalf("with the published post pending: %v, want it alone", got)
		}
		if code := p.confirm(t, f.community, f.text, "server-v1.1.0", store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
			t.Fatalf("confirm = %d", code)
		}
		p.drain(t)
		got := releasesIn(t, p.fgw.take(p.botDevice))
		if len(got) != 1 || got[0].tag != "server-v1.1.0" || got[0].event != 1 || got[0].title != "dilla server-v1.1.0" || got[0].body == "" {
			t.Fatalf("after the published post: %+v, want the running post with the notes", got)
		}
		if code := p.confirm(t, f.community, f.text, "server-v1.1.0", store.ReleaseEventRunning, f.botTok); code != http.StatusNoContent {
			t.Fatalf("confirm running = %d", code)
		}
		p.drain(t)
		p.fgw.take(p.botDevice)
		// A version the feed does not list: the running post goes out with an empty title and body.
		if err := p.posts.Started(ctx, "1.1.1"); err != nil {
			t.Fatal(err)
		}
		p.drain(t)
		got = releasesIn(t, p.fgw.take(p.botDevice))
		if len(got) != 1 || got[0].tag != "server-v1.1.1" || got[0].event != 1 || got[0].title != "" || got[0].body != "" {
			t.Fatalf("an unlisted version: %+v, want an empty title and body", got)
		}
	})
}

// Release split: a dillad on 0.2.0 runs the release tagged server-v0.2.0, so its running post is that tag's and
// follows the feed's server-v0.2.0 entry (P19) rather than standing beside it as a second post.
func TestRunningPostOfANewFormatReleaseDedupesWithItsFeedEntry(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "0.1.0-gpui17"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		p.identify(t)
		p.clk.Advance(2 * time.Minute)
		if err := p.newPosts().Started(ctx, "0.2.0"); err != nil {
			t.Fatal(err)
		}
		wantKeys(t, "pending after starting 0.2.0", p.pending(t),
			postKey(f.text, "server-v0.2.0", store.ReleaseEventRunning, store.ReleaseKindServer))
		p.drain(t)
		if got := releasesIn(t, p.fgw.take(p.botDevice)); len(got) != 0 {
			t.Fatalf("before any feed: %v, want the running post held", tagsOf(got))
		}
		p.posts.FeedArrived(ctx, feedOf(rel("server-v0.2.0", "server", "0.2.0", p.clk.Now().Add(-time.Minute))))
		wantKeys(t, "pending after the feed", p.pending(t),
			postKey(f.text, "server-v0.2.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(f.text, "server-v0.2.0", store.ReleaseEventRunning, store.ReleaseKindServer))
		p.drain(t)
		if got := tagsOf(releasesIn(t, p.fgw.take(p.botDevice))); !slices.Equal(got, []string{"server-v0.2.0/0"}) {
			t.Fatalf("with the published post pending: %v, want it alone", got)
		}
		if code := p.confirm(t, f.community, f.text, "server-v0.2.0", store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
			t.Fatalf("confirm = %d", code)
		}
		p.drain(t)
		got := releasesIn(t, p.fgw.take(p.botDevice))
		if len(got) != 1 || got[0].tag != "server-v0.2.0" || got[0].event != 1 || got[0].title != "dilla server-v0.2.0" || got[0].body == "" {
			t.Fatalf("after the published post: %+v, want the running post with the notes", got)
		}
	})
}

// giveUp is the Bot's confirm with the given_up outcome (ruling R11).
func (p *postsFixture) giveUp(t *testing.T, community, channel id.ID, tag string, event uint8, token string) int {
	t.Helper()
	return postCBORAuth(p.h, p.confirmPath(community), mustCBOR(t, []any{channel, tag, uint64(event), uint64(1)}), token).Code
}

// R11: a published post the Bot gave up is retired, not posted. It is never handed over again, the running post held
// behind it goes out, a second give-up is harmless, and doctor's count sees it. An explicit posted outcome (0) is the
// same as none, and any other outcome is a 400.
func TestAGivenUpPublishedPostFreesItsRunningPost(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.0.0"); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		p.identify(t)
		p.clk.Advance(2 * time.Minute)
		if err := p.posts.Started(ctx, "1.1.0"); err != nil {
			t.Fatal(err)
		}
		p.drain(t)
		p.fgw.take(p.botDevice)
		p.posts.FeedArrived(ctx, feedOf(rel("server-v1.1.0", "server", "1.1.0", p.clk.Now().Add(-time.Minute))))
		p.drain(t)
		if got := tagsOf(releasesIn(t, p.fgw.take(p.botDevice))); !slices.Equal(got, []string{"server-v1.1.0/0"}) {
			t.Fatalf("with the published post pending: %v, want it alone", got)
		}
		if rec := postCBORAuth(p.h, p.confirmPath(f.community), mustCBOR(t, []any{f.text, "server-v1.1.0", uint64(0), uint64(2)}), f.botTok); rec.Code != http.StatusBadRequest {
			t.Fatalf("outcome 2 = %d, want 400", rec.Code)
		}
		for range 2 {
			if code := p.giveUp(t, f.community, f.text, "server-v1.1.0", store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
				t.Fatalf("give up = %d, want 204 (twice)", code)
			}
		}
		p.drain(t)
		got := releasesIn(t, p.fgw.take(p.botDevice))
		if len(got) != 1 || got[0].tag != "server-v1.1.0" || got[0].event != 1 || got[0].title != "dilla server-v1.1.0" || got[0].body == "" {
			t.Fatalf("after the give-up: %+v, want the running post with the notes", got)
		}
		if got := tagsOf(releasesIn(t, p.identify(t).sent)); !slices.Equal(got, []string{"server-v1.1.0/1"}) {
			t.Fatalf("snapshot after the give-up = %v, want the running post only", got)
		}
		if n, err := p.deps.Repo.CountGivenUpReleasePosts(ctx); err != nil || n != 1 {
			t.Fatalf("given up = %d, %v; want 1", n, err)
		}
		p.fgw.take(p.botDevice)
		if rec := postCBORAuth(p.h, p.confirmPath(f.community), mustCBOR(t, []any{f.text, "server-v1.1.0", uint64(1), uint64(0)}), f.botTok); rec.Code != http.StatusNoContent {
			t.Fatalf("confirm running with outcome posted = %d, want 204", rec.Code)
		}
		wantKeys(t, "pending after the running post", p.pending(t))
		p.drain(t)
		if got := releasesIn(t, p.identify(t).sent); len(got) != 0 {
			t.Fatalf("snapshot at the end = %v, want nothing owed", tagsOf(got))
		}
	})
}

func TestOnlyTheCommunitysBotConfirms(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		p.posts.FeedArrived(ctx, p.olderFeed())
		f.turnOn(t)
		before := p.pending(t)
		if len(before) != 2 {
			t.Fatalf("pending = %q", before)
		}
		for _, who := range []struct {
			label, token string
			community    id.ID
		}{
			{"the owner", f.ownerTok, f.community},
			{"a member", f.memberTok, f.community},
			{"the Bot, for another community", f.botTok, id.New()},
			{"the Bot, for a community it is not installed in", f.botTok, f.otherCommunity(t)},
		} {
			if code := p.confirm(t, who.community, f.text, "server-v1.2.0", store.ReleaseEventPublished, who.token); code != http.StatusForbidden {
				t.Fatalf("%s confirming = %d, want 403", who.label, code)
			}
		}
		wantKeys(t, "pending after the refusals", p.pending(t), before...)
		if rec := postCBORAuth(p.h, p.confirmPath(f.community), mustCBOR(t, []any{f.text, "server-v1.2.0", uint64(2)}), f.botTok); rec.Code != http.StatusBadRequest {
			t.Fatalf("event 2 = %d, want 400", rec.Code)
		}
		if code := p.confirm(t, f.community, f.text, "server-v1.2.0", store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
			t.Fatalf("the Bot confirming = %d, want 204", code)
		}
		wantKeys(t, "pending after the Bot confirmed", p.pending(t),
			postKey(f.text, "desktop-gpui-v1.1.0", store.ReleaseEventPublished, store.ReleaseKindDesktop))
	})
}

// otherCommunity is a second community the owner owns, with no Bot, whose releases channel is on with a pending post.
func (f *releasesFixture) otherCommunity(t *testing.T) id.ID {
	t.Helper()
	ctx := context.Background()
	repo := f.deps.Repo
	now := f.deps.Clock.Now().Unix()
	cid := id.New()
	if err := repo.CreateCommunity(ctx, store.CommunityRow{ID: cid, Owner: f.owner.ID, Name: "other", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
		t.Fatal(err)
	}
	ch := store.ChannelRow{ID: id.New(), CommunityID: &cid, Kind: api.ChannelText, Mode: api.ModeE2EE, Name: "releases", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
	if err := repo.CreateChannel(ctx, ch); err != nil {
		t.Fatal(err)
	}
	if err := repo.PutCommunityReleases(ctx, store.CommunityReleasesRow{CommunityID: cid, Enabled: true, ChannelID: &ch.ID, EnabledAt: now, UpdatedBy: f.owner.ID, UpdatedAt: now}); err != nil {
		t.Fatal(err)
	}
	if _, err := repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: cid, ChannelID: ch.ID, Tag: "server-v1.2.0", Event: store.ReleaseEventPublished,
		Kind: store.ReleaseKindServer, CreatedAt: now}); err != nil {
		t.Fatal(err)
	}
	return cid
}

func TestARecreatedChannelGetsTheNewestPostsAgain(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		older := p.olderFeed()
		p.posts.FeedArrived(ctx, older)
		f.turnOn(t)
		for _, tag := range []string{"server-v1.2.0", "desktop-gpui-v1.1.0"} {
			if code := p.confirm(t, f.community, f.text, tag, store.ReleaseEventPublished, f.botTok); code != http.StatusNoContent {
				t.Fatalf("confirm %s = %d", tag, code)
			}
		}
		if rec := deleteAuthCBOR(f.h, "/v1/channels/"+f.text.String(), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("deleting the releases channel = %d %q", rec.Code, rec.Body.String())
		}
		// Still on, but its channel is gone: nothing is queued for, or sent into, the deleted channel.
		p.clk.Advance(2 * time.Minute)
		newer := feedOf(append([]releasefeed.Release{rel("server-v1.3.0", "server", "1.3.0", p.clk.Now().Add(-time.Minute))}, older.Releases...)...)
		p.posts.FeedArrived(ctx, newer)
		wantKeys(t, "pending with the channel deleted", p.pending(t))
		if rec := f.putReleases(t, 1, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("turning it on again = %d %q", rec.Code, rec.Body.String())
		}
		fresh := f.getReleases(t, f.ownerTok).channel
		if fresh == nil || *fresh == f.text {
			t.Fatalf("the recreated channel = %v", fresh)
		}
		wantKeys(t, "pending in the recreated channel", p.pending(t),
			postKey(*fresh, "server-v1.3.0", store.ReleaseEventPublished, store.ReleaseKindServer),
			postKey(*fresh, "desktop-gpui-v1.1.0", store.ReleaseEventPublished, store.ReleaseKindDesktop))
	})
}

func TestACommunityThatNeverTurnedItOnGetsNothing(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		if err := p.posts.Started(ctx, "1.2.0"); err != nil {
			t.Fatal(err)
		}
		p.posts.FeedArrived(ctx, p.olderFeed())
		if err := p.newPosts().Started(ctx, "1.3.0"); err != nil {
			t.Fatal(err)
		}
		wantKeys(t, "pending", p.pending(t))
		if got := releasesIn(t, p.identify(t).sent); len(got) != 0 {
			t.Fatalf("snapshot carried %v", tagsOf(got))
		}
		if active, err := p.posts.Active(ctx); err != nil || active {
			t.Fatalf("Active = %v, %v; want false with no community on", active, err)
		}
	})
}

func TestTheReleaseEventCarriesNoOtherCommunity(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		p := newPostsFixture(t, f)
		ctx := context.Background()
		other := f.otherCommunity(t)
		f.turnOn(t)
		p.posts.FeedArrived(ctx, p.olderFeed())
		if got := p.pendingOf(t, other); len(got) < 2 {
			t.Fatalf("the other community's pending posts = %q, want its own queued too", got)
		}
		s := p.identify(t)
		p.feed.ReleasesChanged(other)
		p.feed.ReleasesChanged(f.community)
		p.drain(t)
		got := append(releasesIn(t, s.sent), releasesIn(t, p.fgw.take(p.botDevice))...)
		if len(got) != 4 {
			t.Fatalf("release events = %v, want the community's two, in the snapshot and live", tagsOf(got))
		}
		for _, r := range got {
			if r.community != f.community || r.channel != f.text {
				t.Fatalf("a release event names community %s channel %s", r.community, r.channel)
			}
		}
		if active, err := p.posts.Active(ctx); err != nil || !active {
			t.Fatalf("Active = %v, %v; want true", active, err)
		}
	})
}
