package api

import (
	"cmp"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/releasefeed"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// The releases channel's posts (docs/superpowers/specs/2026-12-06-releases-channel-design.md, Task 17). dillad
// decides what the Bot owes each community's releases channel and records it in release_posts, one row per
// (community, channel, tag, event): the key is the exactly-once guarantee. A pending row (no posted_at) is handed to
// the Bot as Bot feed kind 12, live when anything about it changes and again in every cold-start snapshot, until the
// Bot confirms it with POST /v1/bot-runtime/communities/{community}/release-posts. The Bot posts idempotently, with an
// operation id derived from (community, channel, tag, event), so a post handed over twice is still posted once.
//
// What is queued:
//   - turning the channel on (or moving it) queues the newest server release and the newest desktop release the
//     verified feed lists, and writes the running version's row already posted, so the version already running is
//     never announced (P20);
//   - a verified feed queues, for every community whose channel is on and live, every entry published at or after
//     the community's enabled_at, and the newest of each kind again (a no-op once queued; it is how a turn-on before
//     the first fetch gets its newest posts);
//   - a start on a release version queues "running" for tag "v"+version (a dev build queues nothing, C1).
//
// Nothing is queued for a community whose channel is off, never on, or deleted, and nothing is handed over for a row
// whose channel is no longer the community's live releases channel: those rows wait, and T16's turn-on retires them.

// ReleasePostsOptions configure NewReleasePosts.
type ReleasePostsOptions struct {
	Repo  store.Repository
	Clock clock.Clock // nil is clock.System()
	// Log receives outcome codes only, never an id, a tag, a URL or a body. Nil discards.
	Log *slog.Logger
	// Notify tells the Bot feed that a community's pending posts changed (BotFeed.ReleasesChanged). Nil tells nobody.
	Notify func(community id.ID)
}

// ReleasePosts queues the release posts and answers which the Bot should post now. It implements ReleasesHooks and
// is the Bot feed's ReleaseSource.
type ReleasePosts struct {
	o ReleasePostsOptions

	mu sync.Mutex
	// feed is the newest verified feed; fetched is set once one arrived since start (P19).
	feed    releasefeed.Feed
	fetched bool
	// version is the version this dillad runs, from Started.
	version string
}

// NewReleasePosts returns release posts over o.
func NewReleasePosts(o ReleasePostsOptions) *ReleasePosts {
	if o.Clock == nil {
		o.Clock = clock.System()
	}
	if o.Log == nil {
		o.Log = slog.New(slog.DiscardHandler)
	}
	return &ReleasePosts{o: o}
}

// PendingRelease is one kind 12 the Bot should post now.
type PendingRelease struct {
	Community, Channel id.ID
	Event, Kind        uint8
	Tag, Title, Body   string
}

// releaseVersion is a release build's version (C1): X.Y.Z and an optional prerelease. A prerelease naming "dev" is a
// dev build, as is cmd/dillad's default "0.0.0-dev".
var releaseVersion = regexp.MustCompile(`^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`)

// maxReleaseTag is release_posts.tag's bound.
const maxReleaseTag = 64

func isReleaseVersion(v string) bool {
	m := releaseVersion.FindStringSubmatch(v)
	return m != nil && !strings.Contains(strings.ToLower(m[1]), "dev") && len(v)+1 <= maxReleaseTag
}

// releaseKind is the release_posts kind of a feed entry's kind.
func releaseKind(kind string) (uint8, bool) {
	switch kind {
	case "server":
		return store.ReleaseKindServer, true
	case "desktop":
		return store.ReleaseKindDesktop, true
	}
	return 0, false
}

// Active reports whether any community has the releases channel on with a channel: the poller's half of Active (the
// composition root adds "and the Bot is enabled").
func (p *ReleasePosts) Active(ctx context.Context) (bool, error) {
	rows, err := p.o.Repo.ListEnabledReleaseCommunities(ctx)
	return len(rows) > 0, err
}

func (p *ReleasePosts) notify(community id.ID) {
	if p.o.Notify != nil {
		p.o.Notify(community)
	}
}

func (p *ReleasePosts) state() (releasefeed.Feed, bool, string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.feed, p.fetched, p.version
}

// enabledChannel is community's releases setting when it is on and its channel is live, with that channel.
func (p *ReleasePosts) enabledChannel(ctx context.Context, community id.ID) (store.CommunityReleasesRow, id.ID, bool, error) {
	row, err := p.o.Repo.GetCommunityReleases(ctx, community)
	if errors.Is(err, store.ErrNotFound) {
		return row, id.ID{}, false, nil
	}
	if err != nil || !row.Enabled || row.ChannelID == nil {
		return row, id.ID{}, false, err
	}
	ch, live, err := liveReleasesChannel(ctx, p.o.Repo, community, row)
	if err != nil || !live {
		return row, id.ID{}, false, err
	}
	return row, ch.ID, true, nil
}

// Enabled is the ReleasesHooks hook: community turned its releases channel on, or moved it, into channel. It writes
// the running version's row already posted (P20) and queues the newest server and desktop release of the verified
// feed, when one was fetched; otherwise the first feed queues them.
func (p *ReleasePosts) Enabled(ctx context.Context, community, channel id.ID) error {
	row, live, ok, err := p.enabledChannel(ctx, community)
	if err != nil || !ok || live != channel {
		return err
	}
	feed, fetched, version := p.state()
	now := p.o.Clock.Now().Unix()
	if isReleaseVersion(version) {
		posted := now
		if _, err := p.o.Repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: community, ChannelID: channel, Tag: "v" + version,
			Event: store.ReleaseEventRunning, Kind: store.ReleaseKindServer, CreatedAt: now, PostedAt: &posted}); err != nil {
			return err
		}
	}
	if fetched {
		if err := p.queue(ctx, row, channel, feed, now); err != nil {
			return err
		}
	}
	p.notify(community)
	return nil
}

// FeedArrived is the poller's OnFeed: it keeps the verified feed and queues, for every community whose channel is on
// and live, each entry published at or after its enabled_at and the newest of each kind. A failure for one community
// is logged without ids and the others go on.
func (p *ReleasePosts) FeedArrived(ctx context.Context, f releasefeed.Feed) {
	p.mu.Lock()
	p.feed, p.fetched = f, true
	p.mu.Unlock()
	rows, err := p.o.Repo.ListEnabledReleaseCommunities(ctx)
	if err != nil {
		p.o.Log.WarnContext(ctx, "release posts: the communities could not be listed", "outcome", "list_failed")
		return
	}
	now := p.o.Clock.Now().Unix()
	failed := 0
	for _, row := range rows {
		_, channel, ok, err := p.enabledChannel(ctx, row.CommunityID)
		if err == nil && ok {
			err = p.queue(ctx, row, channel, f, now)
		}
		if err != nil {
			failed++
			continue
		}
		// Notified even when nothing was queued: a feed fetched since start lets held running posts go (P19).
		p.notify(row.CommunityID)
	}
	if failed > 0 {
		p.o.Log.WarnContext(ctx, "release posts: some communities' posts could not be queued", "outcome", "queue_failed", "failed", failed)
	}
}

// queue writes a published row into channel for the newest entry of each kind and for every entry published at or
// after row.EnabledAt, oldest first.
func (p *ReleasePosts) queue(ctx context.Context, row store.CommunityReleasesRow, channel id.ID, f releasefeed.Feed, now int64) error {
	newest := map[string]bool{}
	var picked []releasefeed.Release
	for _, r := range f.Releases { // newest first
		first := !newest[r.Kind]
		newest[r.Kind] = true
		if first || r.PublishedAt.Unix() >= row.EnabledAt {
			picked = append(picked, r)
		}
	}
	slices.Reverse(picked)
	for _, r := range picked {
		kind, ok := releaseKind(r.Kind)
		if !ok || r.Tag == "" || len(r.Tag) > maxReleaseTag {
			continue
		}
		if _, err := p.o.Repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: row.CommunityID, ChannelID: channel, Tag: r.Tag,
			Event: store.ReleaseEventPublished, Kind: kind, CreatedAt: now}); err != nil {
			return err
		}
	}
	return nil
}

// Started queues the running post for tag "v"+version in every community whose channel is on and live, once per
// (channel, tag): a second start on the same version, or the version the channel was turned on under, queues nothing.
// A dev build queues nothing. The composition root calls it once, at start-up.
func (p *ReleasePosts) Started(ctx context.Context, version string) error {
	p.mu.Lock()
	p.version = version
	p.mu.Unlock()
	if !isReleaseVersion(version) {
		return nil
	}
	rows, err := p.o.Repo.ListEnabledReleaseCommunities(ctx)
	if err != nil {
		return err
	}
	now := p.o.Clock.Now().Unix()
	for _, row := range rows {
		_, channel, ok, err := p.enabledChannel(ctx, row.CommunityID)
		if err != nil {
			return err
		}
		if !ok {
			continue
		}
		inserted, err := p.o.Repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: row.CommunityID, ChannelID: channel, Tag: "v" + version,
			Event: store.ReleaseEventRunning, Kind: store.ReleaseKindServer, CreatedAt: now})
		if err != nil {
			return err
		}
		if inserted {
			p.notify(row.CommunityID)
		}
	}
	return nil
}

// Pending is the Bot feed's ReleaseSource: community's pending posts the Bot should post now, oldest first. Only rows
// for the community's live releases channel while it is on, and only once a feed was fetched since start:
//   - a published row goes out only while the verified feed lists its tag (title and body come from it);
//   - a running row waits while a published row for the same channel and tag is pending and listed (P19), so the
//     Bot can reply to that post; it goes out with the feed's title and body, or empty ones when the feed does not
//     list the tag.
func (p *ReleasePosts) Pending(ctx context.Context, community id.ID) ([]PendingRelease, error) {
	feed, fetched, _ := p.state()
	if !fetched {
		return nil, nil
	}
	_, channel, ok, err := p.enabledChannel(ctx, community)
	if err != nil || !ok {
		return nil, err
	}
	rows, err := p.o.Repo.ListPendingReleasePosts(ctx, community)
	if err != nil {
		return nil, err
	}
	listed := make(map[string]int, len(feed.Releases))
	for i, r := range feed.Releases {
		listed[r.Tag] = i
	}
	publishing := map[string]bool{}
	for _, r := range rows {
		if _, ok := listed[r.Tag]; ok && r.ChannelID == channel && r.Event == store.ReleaseEventPublished {
			publishing[r.Tag] = true
		}
	}
	type ranked struct {
		post PendingRelease
		at   int64
		age  int // the feed's index, newest first; an unlisted tag sorts last
	}
	var out []ranked
	for _, r := range rows {
		if r.ChannelID != channel {
			continue
		}
		i, ok := listed[r.Tag]
		post := PendingRelease{Community: community, Channel: channel, Event: r.Event, Kind: r.Kind, Tag: r.Tag}
		switch r.Event {
		case store.ReleaseEventPublished:
			if !ok {
				continue
			}
		case store.ReleaseEventRunning:
			if publishing[r.Tag] {
				continue
			}
		default:
			continue
		}
		age := -1
		if ok {
			post.Title, post.Body = feed.Releases[i].Title, feed.Releases[i].Body
			age = i
		}
		out = append(out, ranked{post: post, at: r.CreatedAt, age: age})
	}
	// Oldest first: by when the row was queued, then by publication (rows queued together), stable.
	slices.SortStableFunc(out, func(a, b ranked) int {
		if c := cmp.Compare(a.at, b.at); c != 0 {
			return c
		}
		return cmp.Compare(b.age, a.age)
	})
	posts := make([]PendingRelease, 0, len(out))
	for _, r := range out {
		posts = append(posts, r.post)
	}
	return posts, nil
}

func registerReleasePosts(m *server.Mux, d Deps) {
	const pattern = "POST /v1/bot-runtime/communities/{community}/release-posts"
	m.SocketAuthed(pattern, botSocketChain(d.Sessions, d.Limiter, pattern), http.HandlerFunc(d.ConfirmReleasePost))
}

type confirmReleasePostReq struct {
	_       struct{} `cbor:",toarray"`
	Channel id.ID
	Tag     string
	Event   uint64
}

// ConfirmReleasePost is POST /v1/bot-runtime/communities/{community}/release-posts [channel_id, tag, event]: 204. Only
// the community's ready Bot calls it (the session's Bot allow-list and this check); it stamps the pending row posted,
// and a second call, or one for a row that is not pending, is also 204. A stamp tells the Bot feed, so a running post
// held behind the published one goes out.
func (d Deps) ConfirmReleasePost(w http.ResponseWriter, r *http.Request) {
	s, ok := session(r)
	if !ok || s.Bot == nil || s.Bot.State != store.BotInstallationReady {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "ready Bot session required"))
		return
	}
	cid, err := server.PathID(r, "community")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if s.Bot.CommunityID.IsZero() || s.Bot.CommunityID != cid {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "the Bot of another community"))
		return
	}
	if err := requireBotWire(s.WireVersion); err != nil {
		server.WriteError(w, err)
		return
	}
	var req confirmReleasePostReq
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if req.Event > uint64(store.ReleaseEventRunning) || req.Tag == "" || len(req.Tag) > maxReleaseTag || req.Channel.IsZero() {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "the body is [channel_id, tag (1 to 64 bytes), event (0 or 1)]"))
		return
	}
	ctx := r.Context()
	marked, err := d.Repo.MarkReleasePosted(ctx, cid, req.Channel, req.Tag, uint8(req.Event), d.Clock.Now().Unix())
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if marked && d.ReleasesPosted != nil {
		d.ReleasesPosted(cid)
	}
	w.WriteHeader(http.StatusNoContent)
}
