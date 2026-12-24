//go:build linux

package main

import (
	"cmp"
	"context"
	"crypto/sha256"
	"errors"
	"log/slog"
	"maps"
	"math"
	"reflect"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/community/welcome"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/bot/trust"
	"github.com/dilla-chat/dilla/internal/id"
)

// memberEpisodeResolver resolves a member's current membership episode (client.CommunityMembers).
type memberEpisodeResolver interface {
	ResolveCurrentEpisode(context.Context, id.ID) (id.ID, bool, error)
}

// feedDeps is what an installation's feed handler acts through. A pass builds it from the installation's current
// helper and session (setDeps); the handler outlives passes and connections. ingest is bound as soon as the
// installation has a helper; the rest once it is membership-ready (fix round 1, M-2).
type feedDeps struct {
	// core is the installation's helper as membership trust uses it (op 24, pending leaves, revalidation): the
	// production binding. A new core (a fresh helper after a closed one) retries every held user at once.
	core trust.TrustCore
	// ingest is helper op 24 alone, for tests without MLS groups (no leaves to re-judge). core wins when both are set.
	ingest func(ctx context.Context, user id.ID, push []byte) (native.DeviceListIngest, error)
	// episodes resolves a member's current membership episode (the Bot-scoped episode route).
	episodes memberEpisodeResolver
	// welcome runs a member-join episode through the welcome and join-role handler; nil when neither is enabled.
	welcome func(context.Context, protocol.Event) error
	// voice seals a voice moderation action into a voice case (batch 4): the installation's helper state, bound with
	// the helper.
	voice voiceCaseRecorder
	// release posts one release event into the releases channel (Task 18, release_post.go): nil until a pass binds it
	// with the helper, the session and the send coordinator. It returns nil once dillad has the confirmation.
	release func(context.Context, releaseEvent) error
}

// voiceCaseRecorder is service.VoiceCaseSink as the feed uses it.
type voiceCaseRecorder interface {
	Record(context.Context, service.VoiceCase) error
}

// feedState is what the Bot was told: the membership, the roles, the owner, the Bot channels and the channel groups
// (by group id, each at its highest epoch).
type feedState struct {
	members     map[id.ID]bool
	roles       map[id.ID]RoleEvent
	owner       id.ID
	botChannels map[id.ID]bool
	groups      map[id.ID]ChannelGroupEvent
}

func newFeedState() *feedState {
	return &feedState{members: map[id.ID]bool{}, roles: map[id.ID]RoleEvent{}, botChannels: map[id.ID]bool{}, groups: map[id.ID]ChannelGroupEvent{}}
}

// installationFeed is one installation's Feed: what the Bot learns from op 65 and what it does about it.
//
//   - device_list: membership trust (internal/bot/trust, Bot v2 Task 16) applies the push: helper op 24 unchanged,
//     then only that user's leaves in the Bot's groups are re-judged. A held or behind answer, or a transient failure,
//     makes the user Held, which the Bot's command intake refuses (fail closed). A transient failure (a closed helper,
//     a timeout, a busy, unavailable or internal status) is retried out of band on trust.DefaultRetry, per user: the
//     event is acknowledged in order, so a failing user never delays another user's events or the snapshot. A
//     definitive refusal is applied as it is.
//   - member: a live join runs the welcome and join-role handler; a leave forgets the member. Either asks for a pass
//     of this installation.
//   - role, community, channel_group: state only (Task 15 authorises commands from them, Task 16 joins Bot channels);
//     they ask for no pass (fix round 1, I-3). A channel group keeps its highest epoch (M-4). bot_channel asks for one.
//   - a snapshot (SnapshotBegin … SnapshotDone) is staged whole and replaces the state at SnapshotDone (fix round 1,
//     I-1): a role deleted or a channel unmarked while the Bot was away is gone after it, and a snapshot cut off before
//     snapshot_end leaves the state untouched. A later snapshot's members the Bot did not know joined while it was away:
//     each is welcomed then.
type installationFeed struct {
	installation, community, botUser id.ID
	log                              *slog.Logger
	requestPass                      func()
	now                              func() time.Time

	mu          sync.Mutex
	deps        feedDeps
	state       *feedState
	staging     *feedState // non-nil between SnapshotBegin and SnapshotDone
	hadSnapshot bool
	// trust is the installation's membership trust: it applies device lists and keeps the held users.
	trust *trust.Trust
	// sweeping is set while a snapshot's trust sweep runs.
	sweeping atomic.Bool
	// left is the text groups the Bot has left (not a Bot channel), as the membership reconciler last reported them:
	// no trust work for them (fix round 1, M-5). needsReAdd is the Bot channels whose group the Bot cannot join on its
	// own (fix round 1, I-1).
	left, needsReAdd map[id.ID]bool
	// firstSeen is when a join episode was first heard: the welcome handler keys its pending state on the event's id
	// and time, so a retried episode must present the same ones.
	firstSeen map[id.ID]uint64
	// welcomeRetries is the joins whose welcome was deferred (welcome.ErrRetryLater), by episode: run again by
	// retryWelcomes on the due-work tick, after a pass binds the welcome handler, and on a live channel-group commit.
	welcomeRetries map[id.ID]*welcomeRetry
	// welcomeKicked is set by a kick (a pass, a commit): the next retry run waits only welcomeRetryMin.
	welcomeKicked bool
	// welcomeRunning is set while a kicked retry run is in flight; welcomeMu serializes the welcome runs, the feed
	// worker's and the retries', so one episode is never sent twice at once.
	welcomeRunning atomic.Bool
	welcomeMu      sync.Mutex
	closed         atomic.Bool
	// releases is the release posts dillad handed over that are not confirmed yet, by operation id (Task 18). They run
	// off the feed's worker (kickReleases): the handler may not be bound yet, and a post into a channel the Bot has not
	// joined waits. dillad hands every pending post over again until it is confirmed, so this set is a cache of work,
	// not the record of it. releaseForce is set by a kick (a new post, a bound handler, a channel group commit).
	releases       map[id.ID]*pendingRelease
	releaseForce   bool
	releaseRunning atomic.Bool
}

// pendingRelease is one release post waiting to be posted and confirmed.
type pendingRelease struct {
	ev    releaseEvent
	tries int
	last  time.Time
}

// releaseRetryMin and releaseRetryCap bound the wait before a refused post is tried again (doubling per try);
// releaseLimit keeps the set from growing without end, and releaseRunTimeout bounds one run.
const (
	releaseRetryMin   = 2 * time.Second
	releaseRetryCap   = time.Minute
	releaseLimit      = 64
	releaseRunTimeout = 2 * time.Minute
)

// welcomeRetry is one deferred join: the member, how many retries ran, and when the last run was.
type welcomeRetry struct {
	user  id.ID
	tries int
	last  time.Time
}

// A deferred welcome is retried no sooner than welcomeRetryMin after its last run, doubling per retry up to
// welcomeRetryCap. The welcome itself bounds the episode (8 send attempts, the 24 h catch-up cutoff); welcomeRetryMaxAge
// and welcomeRetryLimit only keep the set from holding an entry, or growing, without end.
const (
	welcomeRetryMin        = 2 * time.Second
	welcomeRetryCap        = time.Minute
	welcomeRetryMaxAge     = 25 * time.Hour
	welcomeRetryLimit      = 1024
	welcomeRetryRunTimeout = 2 * time.Minute
)

func welcomeRetryBackoff(tries int) time.Duration {
	return min(welcomeRetryMin<<min(tries, 5), welcomeRetryCap)
}

var _ Feed = (*installationFeed)(nil)

// feedTrustRetry is the out-of-band retry of a user's failed device list (tests shorten it).
var feedTrustRetry = trust.DefaultRetry

func newInstallationFeed(installation, community, botUser id.ID, log *slog.Logger, requestPass func()) *installationFeed {
	f := &installationFeed{installation: installation, community: community, botUser: botUser, log: log, requestPass: requestPass, now: time.Now,
		state: newFeedState(), firstSeen: map[id.ID]uint64{}, welcomeRetries: map[id.ID]*welcomeRetry{}, releases: map[id.ID]*pendingRelease{}}
	f.trust = trust.New(feedTrustCore{f}, feedTrustRetry).WithLogger(log).WithGroups(f.inTrustGroup)
	return f
}

// inTrustGroup reports whether membership trust works on group: not a group the Bot has left.
func (f *installationFeed) inTrustGroup(group id.ID) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return !f.left[group]
}

// close stops the feed's trust retries: the installation's feed is dropped (fix round 1, M-3).
func (f *installationFeed) close() {
	f.closed.Store(true)
	f.trust.Close()
}

// NeedsReAdd is the Bot channels whose group the Bot cannot join on its own: a member's client must add the Bot again
// (the admin page shows them, Task 22).
func (f *installationFeed) NeedsReAdd() map[id.ID]bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return maps.Clone(f.needsReAdd)
}

// setDeps replaces the handler's dependencies with the current pass's. A dependency the pass did not build (nil)
// keeps the previous one. A new helper retries every user whose list is waiting for a retry (R2-3).
func (f *installationFeed) setDeps(d feedDeps) {
	f.mu.Lock()
	rebound := d.core != nil && !sameTrustCore(d.core, f.deps.core)
	if d.core != nil {
		f.deps.core = d.core
	}
	if d.ingest != nil {
		f.deps.ingest = d.ingest
	}
	if d.episodes != nil {
		f.deps.episodes = d.episodes
	}
	if d.welcome != nil {
		f.deps.welcome = d.welcome
	}
	if d.voice != nil {
		f.deps.voice = d.voice
	}
	if d.release != nil {
		f.deps.release = d.release
	}
	f.mu.Unlock()
	if rebound {
		f.trust.Kick()
	}
	if d.release != nil {
		f.kickReleases(true) // posts that arrived before the handler was bound
	}
	if d.welcome != nil {
		// A pass bound the welcome handler, after its membership work: a Bot channel's group it joined just now can take
		// the welcomes that were waiting for it.
		f.kickWelcomes(true)
	}
}

// sameTrustCore reports whether a and b are the same helper; a core of an uncomparable type is never the same.
func sameTrustCore(a, b trust.TrustCore) bool {
	if a == nil || b == nil {
		return a == nil && b == nil
	}
	ta, tb := reflect.TypeOf(a), reflect.TypeOf(b)
	return ta == tb && ta.Comparable() && a == b
}

// feedTrustCore is the feed's current helper as membership trust sees it: whatever the latest pass bound. Before any
// pass bound one, every call fails with errFeedNoHelper (transient: the user is held and retried).
type feedTrustCore struct{ f *installationFeed }

func (c feedTrustCore) IngestDeviceList(ctx context.Context, user id.ID, push []byte) (native.DeviceListIngest, error) {
	d := c.f.current()
	switch {
	case d.core != nil:
		return d.core.IngestDeviceList(ctx, user, push)
	case d.ingest != nil:
		return d.ingest(ctx, user, push)
	}
	return native.DeviceListIngest{}, errFeedNoHelper
}

func (c feedTrustCore) PendingLeaves(ctx context.Context) ([]native.GroupPendingLeaf, error) {
	d := c.f.current()
	switch {
	case d.core != nil:
		return d.core.PendingLeaves(ctx)
	case d.ingest != nil:
		return nil, nil // the test seam: no MLS groups
	}
	return nil, errFeedNoHelper
}

func (c feedTrustCore) RevalidateGroup(ctx context.Context, group id.ID, leaf, limit uint64) (uint32, error) {
	d := c.f.current()
	if d.core == nil {
		return 0, errFeedNoHelper
	}
	return d.core.RevalidateGroup(ctx, group, leaf, limit)
}

func (f *installationFeed) current() feedDeps {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.deps
}

func (f *installationFeed) changed() {
	if f.requestPass != nil {
		f.requestPass()
	}
}

// Held reports whether user's commands are refused by membership trust: their latest device list failed to apply (a
// transient failure being retried out of band, or one whose retries ran out), or it answered held (a key change) or
// behind. A later push for the user that applies current releases them (their next push, or the next snapshot's).
// Command intake (Task 15) enforces it through botGatewayRuntime.Held.
func (f *installationFeed) Held(user id.ID) bool {
	return f.trust.Held(user)
}

// BotChannels is the community's Bot channels as the feed last applied them, and whether a snapshot has been applied
// (the membership reconciler narrows the Bot to these only once it has).
func (f *installationFeed) BotChannels() (map[id.ID]bool, bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return maps.Clone(f.state.botChannels), f.hadSnapshot
}

// target is the state an event writes: the staged snapshot's, or the live one.
func (f *installationFeed) target(snapshot bool) *feedState {
	if snapshot && f.staging != nil {
		return f.staging
	}
	return f.state
}

// errFeedNoHelper is a device list that arrived before any pass bound a helper: transient.
var errFeedNoHelper = errors.New("bot feed: no helper bound yet")

// DeviceList applies a pushed list through membership trust and never returns an error: a failure holds the user and
// is retried out of band (Bot v2 Task 16, R2-1), so the event is acknowledged in order and nothing behind it waits.
func (f *installationFeed) DeviceList(ctx context.Context, user id.ID, push []byte, snapshot bool) error {
	_, err := f.trust.Pushed(ctx, user, push)
	if err != nil && !errors.Is(err, trust.ErrHeld) && !trust.Definitive(err) &&
		(errors.Is(err, helper.ErrClosed) || errors.Is(err, errFeedNoHelper)) {
		// The helper went away (or none is bound yet): a pass binds a fresh one, and its binding retries now (R2-3).
		f.changed()
	}
	return nil
}

// episode reads the member's current membership episode.
func (f *installationFeed) episode(ctx context.Context, d feedDeps, user id.ID) (episode id.ID, ok bool) {
	if d.episodes == nil {
		return id.ID{}, false
	}
	episode, present, err := d.episodes.ResolveCurrentEpisode(ctx, user)
	if err != nil {
		f.log.Warn("bot feed member episode unavailable", "error", err.Error())
		return id.ID{}, false
	}
	if !present || episode.IsZero() {
		return id.ID{}, false
	}
	return episode, true
}

// joined handles a member join: the welcome and join role.
func (f *installationFeed) joined(ctx context.Context, user id.ID) {
	if user == f.botUser {
		return
	}
	d := f.current()
	if d.welcome == nil {
		return
	}
	episode, ok := f.episode(ctx, d, user)
	if !ok {
		return
	}
	f.runWelcome(ctx, d, user, episode)
}

// runWelcome runs the welcome and join-role handler for one episode, with the event id and time fixed for that
// episode, and keeps or drops its retry by the outcome. Logs carry ids, counts and the error only: never a name or
// the welcome text.
func (f *installationFeed) runWelcome(ctx context.Context, d feedDeps, user, episode id.ID) {
	f.mu.Lock()
	at, seen := f.firstSeen[episode]
	if !seen {
		at = uint64(max(f.now().Unix(), 1))
		f.firstSeen[episode] = at
	}
	f.mu.Unlock()
	h := sha256.Sum256(append(append([]byte("dilla.bot.feed.member-join.v1\x00"), f.community[:]...), episode[:]...))
	var eventID id.ID
	copy(eventID[:], h[:id.Size])
	ev := protocol.Event{ID: eventID, CommunityID: f.community, Sequence: 1, Timestamp: at, Kind: protocol.EventMemberJoin, Data: []any{user, episode}}
	f.welcomeMu.Lock()
	err := d.welcome(ctx, ev)
	f.welcomeMu.Unlock()
	f.mu.Lock()
	defer f.mu.Unlock()
	retry := f.welcomeRetries[episode]
	switch {
	case errors.Is(err, welcome.ErrRetryLater):
		if retry == nil {
			if len(f.welcomeRetries) >= welcomeRetryLimit {
				f.log.Warn("bot feed member join not welcomed", "episode_id", episode.String(), "reason", "retry_set_full", "pending", len(f.welcomeRetries))
				return
			}
			retry = &welcomeRetry{user: user}
			f.welcomeRetries[episode] = retry
			f.log.Info("bot feed member join welcome deferred", "episode_id", episode.String())
		} else {
			retry.tries++
		}
		retry.last = f.now()
		return
	case errors.Is(err, welcome.ErrGaveUp):
		tries := 0
		if retry != nil {
			tries = retry.tries
		}
		f.log.Warn("bot feed member join welcome given up", "episode_id", episode.String(), "retries", tries)
	case err != nil:
		f.log.Warn("bot feed member join not welcomed", "episode_id", episode.String(), "error", err.Error())
	}
	delete(f.welcomeRetries, episode)
}

// pendingWelcomes is how many deferred joins wait for a retry.
func (f *installationFeed) pendingWelcomes() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.welcomeRetries)
}

// kickWelcomes starts a retry run off the caller's goroutine when joins are waiting and none is running. kicked lets
// the run take each join after welcomeRetryMin instead of its full backoff. A kick that finds a run in flight is kept
// for the next run.
func (f *installationFeed) kickWelcomes(kicked bool) {
	if f.closed.Load() {
		return
	}
	f.mu.Lock()
	waiting := len(f.welcomeRetries)
	if kicked && waiting > 0 {
		f.welcomeKicked = true
	}
	f.mu.Unlock()
	if waiting == 0 || !f.welcomeRunning.CompareAndSwap(false, true) {
		return
	}
	go func() {
		defer f.welcomeRunning.Store(false)
		ctx, cancel := context.WithTimeout(context.Background(), welcomeRetryRunTimeout)
		defer cancel()
		f.retryWelcomes(ctx)
	}()
}

// retryWelcomes runs every deferred join whose backoff passed. A member no longer in the community, or whose current
// episode is another one, is dropped unwelcomed: the welcome is for that membership episode only.
func (f *installationFeed) retryWelcomes(ctx context.Context) {
	d := f.current()
	if d.welcome == nil {
		return
	}
	now := f.now()
	type due struct{ user, episode id.ID }
	var runs []due
	f.mu.Lock()
	kicked := f.welcomeKicked
	f.welcomeKicked = false
	for episode, r := range f.welcomeRetries {
		at := f.firstSeen[episode]
		if !f.state.members[r.user] || at <= uint64(max(now.Add(-welcomeRetryMaxAge).Unix(), 0)) {
			delete(f.welcomeRetries, episode)
			continue
		}
		wait := welcomeRetryBackoff(r.tries)
		if kicked {
			wait = welcomeRetryMin
		}
		if now.Sub(r.last) >= wait {
			runs = append(runs, due{user: r.user, episode: episode})
		}
	}
	f.mu.Unlock()
	for _, r := range runs {
		if ctx.Err() != nil || f.closed.Load() {
			return
		}
		if d.episodes == nil {
			return
		}
		current, present, err := d.episodes.ResolveCurrentEpisode(ctx, r.user)
		f.mu.Lock()
		if err != nil {
			// Unknown, not gone: the join waits for its next backoff.
			if retry := f.welcomeRetries[r.episode]; retry != nil {
				retry.last = f.now()
			}
			f.mu.Unlock()
			f.log.Warn("bot feed member episode unavailable", "episode_id", r.episode.String(), "error", err.Error())
			continue
		}
		if !present || current != r.episode {
			delete(f.welcomeRetries, r.episode)
			f.mu.Unlock()
			continue
		}
		f.mu.Unlock()
		f.runWelcome(ctx, d, r.user, r.episode)
	}
}

func (f *installationFeed) Member(ctx context.Context, ev MemberEvent) {
	f.mu.Lock()
	if ev.Snapshot && f.staging != nil {
		if ev.Joined {
			f.staging.members[ev.User] = true
		}
		f.mu.Unlock()
		return
	}
	was := f.state.members[ev.User]
	if ev.Joined {
		f.state.members[ev.User] = true
	} else {
		delete(f.state.members, ev.User)
		// A member who left is not welcomed for the episode they left.
		for episode, r := range f.welcomeRetries {
			if r.user == ev.User {
				delete(f.welcomeRetries, episode)
			}
		}
	}
	f.mu.Unlock()
	if ev.Joined && !was {
		f.joined(ctx, ev.User)
	}
	f.changed()
}

func (f *installationFeed) Role(_ context.Context, ev RoleEvent) {
	f.mu.Lock()
	defer f.mu.Unlock()
	s := f.target(ev.FromSnapshot)
	if ev.Deleted {
		delete(s.roles, ev.Role)
	} else {
		s.roles[ev.Role] = ev
	}
}

func (f *installationFeed) Community(_ context.Context, _, owner id.ID, snapshot bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.target(snapshot).owner = owner
}

func (f *installationFeed) ChannelGroup(_ context.Context, ev ChannelGroupEvent) {
	f.mu.Lock()
	s := f.target(ev.Snapshot)
	if old, ok := s.groups[ev.Group]; ok && old.Epoch >= ev.Epoch {
		f.mu.Unlock()
		return // an older epoch, queued before a newer one arrived, never goes back
	}
	s.groups[ev.Group] = ev
	f.mu.Unlock()
	if !ev.Snapshot {
		// A commit moved a channel group on: a newcomer's Add, which held a deferred welcome, may be committed now.
		f.kickWelcomes(true)
		f.kickReleases(true) // the Bot's join of the releases channel's group may have just committed
	}
}

// Release queues a release post (Task 18) and runs it off the feed's worker. It is acknowledged at once: dillad hands
// the post over again, live or in a snapshot, until the Bot confirms it, so a crash before the post loses nothing. A
// post already queued is not queued twice.
func (f *installationFeed) Release(_ context.Context, ev releaseEvent) {
	op := releaseOperationID(ev.Community, ev.Channel, ev.Tag, ev.Event)
	f.mu.Lock()
	if _, queued := f.releases[op]; !queued {
		if len(f.releases) >= releaseLimit {
			f.mu.Unlock()
			f.log.Warn("bot release post not queued", "reason", "queue_full")
			return
		}
		f.releases[op] = &pendingRelease{ev: ev}
	}
	f.mu.Unlock()
	f.kickReleases(true)
}

// pendingReleases is how many release posts wait (tests).
func (f *installationFeed) pendingReleases() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.releases)
}

// kickReleases starts a run off the caller's goroutine when posts are waiting and none is running. force lets the run
// take each post after releaseRetryMin instead of its full backoff; a force that finds a run in flight is kept for the
// run after it.
func (f *installationFeed) kickReleases(force bool) {
	if f.closed.Load() {
		return
	}
	f.mu.Lock()
	waiting := len(f.releases)
	if force && waiting > 0 {
		f.releaseForce = true
	}
	f.mu.Unlock()
	if waiting == 0 || !f.releaseRunning.CompareAndSwap(false, true) {
		return
	}
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), releaseRunTimeout)
		defer cancel()
		f.runReleases(ctx)
		f.releaseRunning.Store(false)
		f.mu.Lock()
		again := f.releaseForce && len(f.releases) > 0
		f.mu.Unlock()
		if again {
			f.kickReleases(false)
		}
	}()
}

// runReleases runs every waiting post whose backoff passed, published posts before running ones (a running post
// replies to its published post), and drops each that dillad has confirmed. A refused post stays for a later run.
func (f *installationFeed) runReleases(ctx context.Context) {
	d := f.current()
	if d.release == nil {
		return
	}
	now := f.now()
	f.mu.Lock()
	force := f.releaseForce
	f.releaseForce = false
	var due []*pendingRelease
	for _, r := range f.releases {
		wait := min(releaseRetryMin<<min(r.tries, 5), releaseRetryCap)
		if force {
			wait = releaseRetryMin
		}
		if r.tries == 0 || now.Sub(r.last) >= wait {
			due = append(due, r)
		}
	}
	f.mu.Unlock()
	slices.SortFunc(due, func(a, b *pendingRelease) int { return cmp.Compare(a.ev.Event, b.ev.Event) })
	for _, r := range due {
		if ctx.Err() != nil || f.closed.Load() {
			return
		}
		err := d.release(ctx, r.ev)
		f.mu.Lock()
		if err == nil || errors.Is(err, errReleaseGaveUp) {
			// Confirmed, or given up for good and dillad told so (R11): either way nothing more to try, and dillad
			// hands neither over again.
			delete(f.releases, releaseOperationID(r.ev.Community, r.ev.Channel, r.ev.Tag, r.ev.Event))
		} else {
			r.tries++
			r.last = f.now()
		}
		f.mu.Unlock()
		if errors.Is(err, service.ErrReleaseNotAccepted) && f.requestPass != nil {
			// The server closed the attempt: it was sealed at an epoch the group has moved past (422 E_COMMIT_INVALID).
			// A retry is sealed at the same epoch unless the Bot catches the group up first, and a missed hint may never
			// send the pass that does (bot-fix-review M-4): ask for one now, while the post waits out its backoff.
			f.requestPass()
		}
		if err == nil {
			// The outcome and a count only, so the log tells a sent post from a stuck one: never an id, a tag or a text.
			f.log.Info("bot release post sent", "feature", "releases", "tries", r.tries)
		} else if errors.Is(err, errReleaseGaveUp) {
			f.log.Warn("bot release post given up", "event", r.ev.Event)
		} else {
			// The class only: never an id, a tag, a URL or a text.
			f.log.Info("bot release post waiting", "event", r.ev.Event, "tries", r.tries, "class", releaseFailureClass(err))
		}
	}
}

// releaseFailureClass names why a post is still owed, without any detail of the post.
func releaseFailureClass(err error) string {
	switch {
	case errors.Is(err, service.ErrNeedsBotChannel):
		return "needs_bot_channel"
	case errors.Is(err, service.ErrBotNotJoined):
		return "not_joined"
	case errors.Is(err, service.ErrGroupBusy):
		return "group_busy"
	case errors.Is(err, service.ErrReleaseNotAccepted):
		return "not_accepted"
	}
	return "failed"
}

// BotChannel records a mark. A live mark asks for a pass, which joins the channel's group (applies its Welcome and syncs
// it); a live unmark asks for one too, and the Bot leaves the group: it is no longer synced (Bot v2 Task 16).
func (f *installationFeed) BotChannel(_ context.Context, _, channel id.ID, marked, snapshot bool) {
	f.mu.Lock()
	s := f.target(snapshot)
	was := s.botChannels[channel]
	if marked {
		s.botChannels[channel] = true
	} else {
		delete(s.botChannels, channel)
	}
	f.mu.Unlock()
	if snapshot {
		return
	}
	switch {
	case marked && !was:
		f.log.Info("bot joining Bot channel group", "channel_id", channel.String())
	case !marked && was:
		f.log.Info("bot left non-Bot channel group", "channel_id", channel.String(), "reason", "unmarked")
	}
	f.changed()
}

// VoiceModeration seals one voice moderation action as a voice case (batch 4). The sink leaves an event it already
// recorded as it is, so a snapshot's replay of a live event adds nothing. A failure to write is returned, and the feed
// applies the event again; with no sink bound yet the event is skipped (the next snapshot replays it). Only ids and the
// action code are logged.
func (f *installationFeed) VoiceModeration(ctx context.Context, ev VoiceModerationEvent) error {
	f.mu.Lock()
	sink := f.deps.voice
	f.mu.Unlock()
	if sink == nil {
		f.log.Warn("bot voice case skipped; no case store bound", "event_id", ev.Event.String(), "action", ev.Action)
		return nil
	}
	if ev.At > math.MaxInt64/1000 {
		f.log.Warn("bot voice case refused", "event_id", ev.Event.String(), "action", ev.Action)
		return nil
	}
	err := sink.Record(ctx, service.VoiceCase{EventID: ev.Event, Actor: ev.Actor, Target: ev.Target, Channel: ev.Channel, ToChannel: ev.To,
		Action: ev.Action, At: time.Unix(int64(ev.At), 0)})
	if errors.Is(err, service.ErrVoiceCaseState) {
		f.log.Warn("bot voice case refused", "event_id", ev.Event.String(), "action", ev.Action)
		return nil
	}
	// A definitive helper refusal (an older helper refuses state area 10 as invalid) never succeeds on a retry: the
	// event is given up at once, so the feed behind it is not held, and the next snapshot replays it (fix round 1, I2).
	var refused *helper.StatusError
	if errors.As(err, &refused) && permanentVoiceRefusal(refused.Status) {
		f.log.Warn("bot voice case refused by the helper", "event_id", ev.Event.String(), "action", ev.Action, "status", refused.Status)
		return nil
	}
	return err
}

// permanentVoiceRefusal reports whether a helper status (protocol/10: 1 invalid, 2 forbidden, 7 not_found, 8
// upgrade_required) is one a retry of the same write cannot change. Unavailable, busy, conflict and internal are retried.
func permanentVoiceRefusal(status uint64) bool {
	switch status {
	case 1, 2, 7, 8:
		return true
	}
	return false
}

// SnapshotBegin starts staging: whatever an earlier, cut-off snapshot staged is dropped.
func (f *installationFeed) SnapshotBegin(context.Context) {
	f.mu.Lock()
	f.staging = newFeedState()
	f.mu.Unlock()
}

// SnapshotDone replaces the state with the staged snapshot. The members it names that the Bot did not know joined
// while it was away (after its first snapshot): each is welcomed now.
func (f *installationFeed) SnapshotDone(ctx context.Context) {
	// The music path's reused installation row and policy version are read again after every applied snapshot (Bot v2
	// Task 19 fix round 2).
	musicSignals.communityChanged(f.installation)
	f.mu.Lock()
	snap := f.staging
	if snap == nil {
		f.mu.Unlock()
		return
	}
	var missed []id.ID
	if f.hadSnapshot {
		for u := range snap.members {
			if !f.state.members[u] {
				missed = append(missed, u)
			}
		}
	}
	f.state, f.staging, f.hadSnapshot = snap, nil, true
	f.mu.Unlock()
	for _, u := range missed {
		f.joined(ctx, u)
	}
	f.sweep(ctx)
	f.changed()
}

// sweep re-judges, once per applied snapshot and off the feed's worker (readiness never waits on it), every leaf whose
// list changed since it was judged: leaves left unjudged by a restart between op 24 and op 13, and on the first start
// under v2 every leaf once (Bot v2 Task 16). A sweep already running covers this snapshot too.
func (f *installationFeed) sweep(ctx context.Context) {
	if !f.sweeping.CompareAndSwap(false, true) {
		return
	}
	go func() {
		defer f.sweeping.Store(false)
		if err := f.trust.Sweep(context.WithoutCancel(ctx)); err != nil {
			f.log.Warn("bot trust snapshot sweep incomplete; the leaves are judged on their users' next push or snapshot", "error", err.Error())
		}
	}()
}

// snapshotOfState is a copy of the handler's state (tests).
func (f *installationFeed) snapshotOfState() feedState {
	f.mu.Lock()
	defer f.mu.Unlock()
	return feedState{members: maps.Clone(f.state.members), roles: maps.Clone(f.state.roles), owner: f.state.owner,
		botChannels: maps.Clone(f.state.botChannels), groups: maps.Clone(f.state.groups)}
}

// Held is the query command intake (Task 15) refuses a user's command by: whether membership trust holds user on
// installation's feed (installationFeed.Held). An installation without a feed yet has applied nothing and holds no
// one; intake gates on the feed's readiness for that.
func (r *botGatewayRuntime) Held(installation, user id.ID) bool {
	f := r.feedHandler(installation)
	return f != nil && f.Held(user)
}

// BotChannels is the membership reconciler's view of installation's Bot channels (service.BotChannels): unknown until
// the installation's feed has applied a snapshot.
func (r *botGatewayRuntime) BotChannels(installation id.ID) service.BotChannels {
	return feedBotChannels{r: r, installation: installation}
}

// feedBotChannels links installation's membership reconciler to its feed (service.BotChannels).
type feedBotChannels struct {
	r            *botGatewayRuntime
	installation id.ID
}

func (b feedBotChannels) Marked() (map[id.ID]bool, bool) {
	f := b.r.feedHandler(b.installation)
	if f == nil {
		return nil, false
	}
	return f.BotChannels()
}

func (b feedBotChannels) Membership(left, needsReAdd map[id.ID]bool) {
	f := b.r.feedHandler(b.installation)
	if f == nil {
		return
	}
	f.mu.Lock()
	f.left, f.needsReAdd = maps.Clone(left), maps.Clone(needsReAdd)
	f.mu.Unlock()
}

// nativeRegistry is where a pass finds an installation's retained helper (musicQueueRegistry).
type nativeRegistry interface {
	Native(installation, community id.ID) musicRuntimeNative
	Disable(installation id.ID, reason string) error
}

// retainedNativeClient is installation's retained helper while it can still serve calls. A retained helper that
// closed (its process went away) or was invalidated is retired, so the pass starts a fresh one and the feed's ingest
// works again without a Bot restart (Bot v2 Task 16, R2-3).
func retainedNativeClient(reg nativeRegistry, installation, community id.ID) (*native.Client, bool) {
	n := reg.Native(installation, community)
	if u, ok := n.(interface{ Usable() bool }); ok && !u.Usable() {
		_ = reg.Disable(installation, helper.ReasonRetainedUnusable)
		return nil, false
	}
	c, ok := n.(*native.Client)
	return c, ok
}
