package service

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"slices"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

const (
	membershipStateArea = 8
	membershipStateKey  = "dilla.bot.membership.v1"
	defaultWelcomePage  = 32
	maxMembershipGroups = 64
)

var ErrMembershipUnproven = errors.New("welcome membership target is not currently authorized")

// ErrTooManyGroups refuses a pass of a Bot that holds more groups than a pass takes (maxMembershipGroups). Every pass
// ends with it until the Bot holds fewer, so the logs have a class of its own for it.
var ErrTooManyGroups = errors.New("native membership group set exceeds bound")

var ErrMembershipReconcileBusy = errors.New("membership reconciliation is already active")

// MembershipPhase identifies a fixed, non-sensitive step of membership reconciliation.
type MembershipPhase uint8

const (
	MembershipPhaseUnknown MembershipPhase = iota
	MembershipPhaseWelcomeFetch
	MembershipPhaseWelcomeApply
	MembershipPhaseWelcomeRevalidation
	MembershipPhaseWelcomeAcknowledge
	MembershipPhaseTextSourceSync
	MembershipPhaseCallSourceSync
	MembershipPhaseCallForget
)

func (p MembershipPhase) String() string {
	switch p {
	case MembershipPhaseWelcomeFetch:
		return "welcome_fetch"
	case MembershipPhaseWelcomeApply:
		return "welcome_apply"
	case MembershipPhaseWelcomeRevalidation:
		return "welcome_revalidation"
	case MembershipPhaseWelcomeAcknowledge:
		return "welcome_acknowledge"
	case MembershipPhaseTextSourceSync:
		return "text_source_sync"
	case MembershipPhaseCallSourceSync:
		return "call_source_sync"
	case MembershipPhaseCallForget:
		return "call_forget"
	default:
		return "unknown"
	}
}

// MembershipPhaseError carries a fixed diagnostic phase while preserving the original cause
// for programmatic inspection. Its Error text intentionally excludes request, group, and body data.
type MembershipPhaseError struct {
	Phase MembershipPhase
	err   error
}

func (e *MembershipPhaseError) Error() string { return "membership reconciliation phase failed" }
func (e *MembershipPhaseError) Unwrap() error { return e.err }

// Class is the fixed word the failure is reported and logged with (failureClass): a code or a class, never an id, a
// name or content.
func (e *MembershipPhaseError) Class() string { return failureClass(e.err) }

func membershipPhaseError(phase MembershipPhase, err error) error {
	if err == nil {
		return nil
	}
	return &MembershipPhaseError{Phase: phase, err: err}
}

type membershipNative interface {
	sourceSyncNative
	Binding() native.Binding
	Groups(context.Context) ([]native.GroupInfo, error)
	ApplyWelcomes(context.Context, []native.GroupWelcome, []native.GroupExpected) ([]native.GroupWelcomeOutcome, error)
	StateGet(context.Context, uint64, []byte) (native.StateValue, error)
	StateTransaction(context.Context, id.ID, []native.StateChange) ([]uint64, error)
	// GroupForget drops a text group's local MLS state (helper op 27, Bot v2 Task 23).
	GroupForget(context.Context, id.ID) error
	// CallGroupForget drops a call group's local MLS state (helper op 20).
	CallGroupForget(context.Context, id.ID) error
	// The own-leaf resync of a pruned text group (text_resync.go): stage, resolve or discard one external commit.
	ExternalJoin(ctx context.Context, operation, group, channel id.ID, kind, policy uint64, groupInfo, tree []byte) (native.GroupExternalJoinResult, error)
	GroupJoined(ctx context.Context, operation, group id.ID, sequence uint64) error
	DiscardGroup(ctx context.Context, operation, group id.ID) error
	GroupIntentResult(ctx context.Context, operation id.ID) (*native.GroupIntentResult, error)
}
type membershipSession interface {
	Community(context.Context, id.ID) (client.Community, error)
	Channels(context.Context, id.ID) ([]client.Channel, error)
	Welcomes(context.Context, uint64, uint64) ([]client.Welcome, error)
	AcknowledgeWelcome(context.Context, uint64) error
	GroupTree(context.Context, id.ID) (client.GroupTree, error)
	Resync(ctx context.Context, group id.ID, commit, info []byte) (client.SequenceResult, error)
	sourceSyncSession
}
type membershipOptions struct{ WelcomePageLimit uint64 }
type MembershipResult struct {
	Applied, Acknowledged, GroupsSynced, SourcePages uint64
	// More asks for another pass at once: this one left work it could not take (a full Welcome page, a source page
	// budget, a group waiting for the pass's one resync try, a group just joined or forgotten).
	More bool
	// RetryAfter, when not 0, is how long until the first group that waits on a clock may take its next step: the
	// hourly cap of a text resync, or a group's own back-off (text_resync.go). The caller schedules a pass for then, so
	// the retry does not wait for an unrelated event.
	RetryAfter time.Duration
}
type MembershipReconciler struct {
	mu        sync.Mutex
	active    bool
	native    membershipNative
	binding   native.Binding
	source    *SourceSync
	pageLimit uint64
	// botChannels is the community's Bot channels as the Bot's feed last applied them (Bot v2 Task 16); nil keeps v1
	// membership (every authorised channel group).
	botChannels BotChannels
	log         *slog.Logger
	// reAdd is the Bot channels last reported as needing the Bot re-added (NeedsReAdd).
	reAdd map[id.ID]bool
	// now is the clock of the text resync back-off (tests); nil is time.Now.
	now func() time.Time
	// memory is the text resyncs' back-offs between passes (text_resync.go); never nil.
	memory *ResyncMemory
	// inCall reports whether the Bot has an active call session in a voice channel (UseCallSessions); nil: in none.
	inCall func(channel id.ID) bool
}

// BotChannels is the reconciler's link to the Bot's event feed (Bot v2 Task 16).
type BotChannels interface {
	// Marked reports the community's Bot channels as the feed last applied them, and whether the feed has applied a
	// snapshot (known). Until known, membership is not narrowed: an empty set before the first snapshot must not leave
	// every group.
	Marked() (marked map[id.ID]bool, known bool)
	// Membership receives, after each reconcile with the Bot channels known, the text groups the Bot has left (no
	// trust work for them, fix round 1 M-5) and the Bot channels whose group the Bot cannot join on its own (no stored
	// Welcome, or a stale one): a member's client must add the Bot again (the admin page shows it, Task 22).
	Membership(left, needsReAdd map[id.ID]bool)
}

// BotChannelsFunc is a BotChannels from a Marked function alone; Membership is dropped.
type BotChannelsFunc func() (map[id.ID]bool, bool)

func (f BotChannelsFunc) Marked() (map[id.ID]bool, bool) { return f() }
func (BotChannelsFunc) Membership(_, _ map[id.ID]bool)   {}

// Deferred Welcomes (Task 16 fix round 1, I-1) kept a refused Welcome to apply when the channel was marked later. Task 23
// (R1 d) refuses such a Welcome outright: it could carry keys for epochs in which the channel was not a Bot channel. A
// mark proposes a fresh Add instead. Welcomes kept by an earlier version are dropped, never applied.
const (
	deferredWelcomeIndexKey = "dilla.bot.membership.deferred-welcomes"
	deferredWelcomePrefix   = "dilla.bot.membership.deferred-welcome."
	maxDeferredWelcomes     = maxMembershipGroups
)

// botChannelMigrationKey marks that the Bot's first start under v2 has left every channel group that is not a Bot
// channel (state area membershipStateArea): the one-time migration is not repeated.
const botChannelMigrationKey = "dilla.bot.membership.v2.bot-channels-only"

// UseBotChannels makes the reconciler keep the Bot in Bot channel groups only (Bot v2 Task 16):
//   - a Welcome to a text channel that is not a Bot channel is refused: acknowledged, not applied and not kept (Task 23);
//   - a text channel group whose channel is not (or no longer) a Bot channel is never synced, and its local MLS state
//     is forgotten (Task 23, R1 d), so nothing of it is read, applied or answered. Marking the channel proposes the Bot
//     in again: the fresh Add's Welcome is applied and the group synced;
//   - a text group whose source the server no longer serves the Bot (404: it was removed) is forgotten too;
//   - a text group its channel no longer names is forgotten before Welcomes are applied, so its successor's Welcome
//     can join (Task 14 fix round 1, forgetStaleTextGroups). This one does not need the feed link;
//   - a Bot channel's text group pruned past the Bot's cursor (410 E_PRUNED), or one the helper holds as NEEDS_RESYNC,
//     is resynced: the Bot replaces its own leaf at the current epoch (Task 11, text_resync.go). A refused resync
//     forgets the group, so the channel is reported for a re-add;
//   - a Welcome to a Bot channel's group that the helper refuses for good is acknowledged, and the Bot holds nothing
//     for that group from then on, so the channel is reported for a re-add (Task 14, welcomeRefusedForGood);
//   - the first reconcile with the Bot channels known logs "bot left non-Bot channel group" with the channel id for
//     every such group and persists botChannelMigrationKey, once.
//
// Call groups are not narrowed: the Bot is in a call group while it plays music.
func (r *MembershipReconciler) UseBotChannels(channels BotChannels, log *slog.Logger) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.botChannels = channels
	if log == nil {
		log = slog.New(slog.DiscardHandler)
	}
	r.log = log
}

// UseCallSessions tells the reconciler which voice channels the Bot has an active call session in: its music plays,
// starts or holds the room there. A call membership in use is never forgotten for a Welcome (callInUse). inCall is
// asked during a pass and must not block.
func (r *MembershipReconciler) UseCallSessions(inCall func(channel id.ID) bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.inCall = inCall
}

// logJoinFailed logs a Bot channel join that failed in phase: where it stopped and the class of the error, never the
// error's text.
func logJoinFailed(log *slog.Logger, channel id.ID, phase string, err error) {
	log.Warn("bot Bot channel join failed", "channel_id", channel.String(), "phase", phase, "error_class", helper.Class(err))
}

// botChannelSet is the reconciler's Bot channels now. linked is false only with no feed link (v1 membership); with
// one, known is false until the feed has applied a snapshot.
func (r *MembershipReconciler) botChannelSet() (marked map[id.ID]bool, linked, known bool, log *slog.Logger) {
	r.mu.Lock()
	channels, log := r.botChannels, r.log
	r.mu.Unlock()
	if log == nil {
		log = slog.New(slog.DiscardHandler)
	}
	if channels == nil {
		return nil, false, false, log
	}
	marked, known = channels.Marked()
	return marked, true, known, log
}

// NeedsReAdd is the Bot channels the last reconcile found the Bot cannot join on its own: a member's client must add
// it again (fix round 1, I-1).
func (r *MembershipReconciler) NeedsReAdd() map[id.ID]bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := make(map[id.ID]bool, len(r.reAdd))
	for k := range r.reAdd {
		out[k] = true
	}
	return out
}

// NewMembershipReconciler binds bounded membership work to one opened installation helper.
func NewMembershipReconciler(n membershipNative, sourceOptions SourceSyncOptions, welcomePageLimit uint64) (*MembershipReconciler, error) {
	if n == nil {
		return nil, errors.New("missing native client")
	}
	return newMembershipReconciler(n, sourceSyncOptions{PageLimit: sourceOptions.PageLimit, PageBudget: sourceOptions.PageBudget}, membershipOptions{WelcomePageLimit: welcomePageLimit})
}
func newMembershipReconciler(n membershipNative, sourceOptions sourceSyncOptions, options membershipOptions) (*MembershipReconciler, error) {
	if n == nil {
		return nil, errors.New("missing native client")
	}
	b := n.Binding()
	if b.Instance.IsZero() || b.Community.IsZero() || b.Installation.IsZero() {
		return nil, errors.New("invalid membership binding")
	}
	if options.WelcomePageLimit == 0 {
		options.WelcomePageLimit = defaultWelcomePage
	}
	if options.WelcomePageLimit > 64 {
		return nil, errors.New("welcome page bound exceeds 64")
	}
	source, err := newSourceSync(n, sourceOptions)
	if err != nil {
		return nil, err
	}
	return &MembershipReconciler{native: n, binding: b, source: source, pageLimit: options.WelcomePageLimit, memory: NewResyncMemory()}, nil
}

// ReconcileOnce reads the bound community's current authorized channel view, applies one
// bounded Welcome page idempotently, then catches up currently accessible native groups.
func (r *MembershipReconciler) ReconcileOnce(ctx context.Context, session *client.Session) (MembershipResult, error) {
	if session == nil {
		return MembershipResult{}, errors.New("missing device session")
	}
	return r.reconcileOnce(ctx, session)
}
func (r *MembershipReconciler) reconcileOnce(ctx context.Context, session membershipSession) (MembershipResult, error) {
	var out MembershipResult
	if r == nil || session == nil {
		return out, errors.New("invalid membership reconciliation")
	}
	r.mu.Lock()
	if r.active {
		r.mu.Unlock()
		return MembershipResult{More: true}, ErrMembershipReconcileBusy
	}
	r.active = true
	r.mu.Unlock()
	defer func() {
		r.mu.Lock()
		r.active = false
		r.mu.Unlock()
	}()
	if err := client.CooperativeCheckpoint(ctx); err != nil {
		return out, err
	}
	own, err := session.Community(ctx, r.binding.Community)
	if err != nil {
		return out, err
	}
	if own.ID != r.binding.Community {
		return out, errors.New("installation community is no longer accessible")
	}
	channels, err := session.Channels(ctx, r.binding.Community)
	if err != nil {
		return out, err
	}
	channelByID := make(map[id.ID]client.Channel, len(channels))
	seenChannels := make(map[id.ID]bool, len(channels))
	textGroup := make(map[id.ID]client.Channel)
	for _, ch := range channels {
		if ch.ID.IsZero() || ch.CommunityID != r.binding.Community || ch.Kind > 2 || seenChannels[ch.ID] {
			return out, client.ErrProtocol
		}
		seenChannels[ch.ID] = true
		// Categories are returned by the community channel list but have no MLS group to sync.
		if ch.Kind == 2 {
			if ch.TextGroupID != nil {
				return out, client.ErrProtocol
			}
			continue
		}
		channelByID[ch.ID] = ch
		if ch.Kind == 0 && ch.TextGroupID != nil && !ch.TextGroupID.IsZero() {
			if prior, exists := textGroup[*ch.TextGroupID]; exists && prior.ID != ch.ID {
				return out, client.ErrProtocol
			}
			textGroup[*ch.TextGroupID] = ch
		}
	}
	marked, linked, known, log := r.botChannelSet()
	// participates: a text channel's group is one the Bot is in only while the channel is a Bot channel. With a feed
	// link, no text channel participates until the feed has applied a snapshot (fix round 2, N-2, fail closed): no
	// Welcome is applied (it is kept) and no text group is synced before the Bot knows its Bot channels.
	participates := func(ch client.Channel) bool { return !linked || ch.Kind != 0 || known && marked[ch.ID] }
	// failures is the groups that fail alone on this pass (the sync loop below says which do).
	var failures GroupFailures
	groups, err := r.liveGroups(ctx)
	if err != nil {
		return out, err
	}
	if groups, err = r.forgetGoneChannelsCalls(ctx, groups, channelByID, &failures, log); err != nil {
		return out, err
	}
	if len(groups) > maxMembershipGroups {
		return out, ErrTooManyGroups
	}
	// Before the Welcome stage, the Bot forgets the text groups it may no longer hold. No Welcome that ends the pass
	// can then keep one held (review I-3), and a group its channel no longer names has made way for its successor's
	// Welcome (review I-2). left is the groups forgotten because their channel is not a Bot channel.
	groups, left, err := r.forgetStaleTextGroups(ctx, groups, channelByID, participates, !linked || known, known, log)
	if err != nil {
		return out, err
	}
	// rowByGroup is the helper's row of each group as the Welcome stage finds it.
	rowByGroup := make(map[id.ID]native.GroupInfo, len(groups))
	activeCall := map[id.ID]native.GroupInfo{}
	for _, g := range groups {
		if _, seen := rowByGroup[g.ID]; g.ID.IsZero() || seen {
			return out, client.ErrProtocol
		}
		rowByGroup[g.ID] = g
		if g.State == 2 && g.Kind == 1 && g.Community != nil && *g.Community == r.binding.Community {
			if ch, ok := channelByID[g.Target]; ok && ch.Kind == 1 {
				activeCall[g.ID] = g
			}
		}
	}
	cursor, revision, err := r.loadMembershipCursor(ctx)
	if err != nil {
		return out, err
	}
	var welcomes []client.Welcome
	// Before the feed has applied a snapshot the Bot cannot tell a Bot channel's Welcome from another's: none is read,
	// applied or acknowledged; they wait on the server for the first pass with the Bot channels known (Task 23).
	if !linked || known {
		welcomes, err = session.Welcomes(ctx, cursor, r.pageLimit)
		if err != nil {
			return out, membershipPhaseError(MembershipPhaseWelcomeFetch, err)
		}
	}
	if uint64(len(welcomes)) > r.pageLimit {
		return out, client.ErrProtocol
	}
	// Each Welcome is sorted by what its group proves, before any is applied:
	//   - refused: its group is the text group of a channel that is not a Bot channel. It is acknowledged without being
	//     applied (Bot v2 Task 16);
	//   - unproven: its group is neither a channel's text group nor a call the Bot is in. It is acknowledged without
	//     being applied too (Task 14 fix round 1, dismissUnprovenWelcomes);
	//   - kept: the helper judges it, for the channel and the kind its group proves (targets).
	type welcomeTarget struct {
		channel id.ID
		kind    uint64
	}
	all := welcomes
	var refused, unproven []client.Welcome
	kept := make([]client.Welcome, 0, len(welcomes))
	targets := make(map[id.ID]welcomeTarget, len(welcomes))
	for _, w := range welcomes {
		if w.ID <= cursor || w.ID > math.MaxInt64 || w.GroupID.IsZero() {
			return out, client.ErrProtocol
		}
		if ch, ok := textGroup[w.GroupID]; ok {
			if !participates(ch) {
				refused = append(refused, w)
				continue
			}
			targets[w.GroupID] = welcomeTarget{channel: ch.ID, kind: 0}
		} else if g, ok := activeCall[w.GroupID]; ok {
			targets[w.GroupID] = welcomeTarget{channel: g.Target, kind: 1}
		} else {
			unproven = append(unproven, w)
			continue
		}
		if len(w.TreeHash) != 32 || len(w.Blob) == 0 || len(w.Tree) == 0 {
			return out, client.ErrProtocol
		}
		kept = append(kept, w)
	}
	welcomes = kept
	applied := map[id.ID]bool{}
	// dropped is the groups forgotten on this pass because the helper refused their Welcome for good.
	dropped := map[id.ID]bool{}
	if len(welcomes) > 0 {
		apply := make([]native.GroupWelcome, 0, len(welcomes))
		expected := make([]native.GroupExpected, 0, len(welcomes))
		expectedByGroup := make(map[id.ID]native.GroupExpected, len(welcomes))
		channelByGroup := make(map[id.ID]id.ID, len(welcomes))
		kindByGroup := make(map[id.ID]uint64, len(welcomes))
		for _, w := range welcomes {
			target := targets[w.GroupID]
			apply = append(apply, native.GroupWelcome{ID: w.ID, Group: w.GroupID, Epoch: w.Epoch, CommitSequence: w.CommitSequence, Welcome: w.Blob, RatchetTree: w.Tree, TreeHash: bytes32(w.TreeHash)})
			channelByGroup[w.GroupID] = target.channel
			kindByGroup[w.GroupID] = target.kind
			if _, known := expectedByGroup[w.GroupID]; !known {
				want := native.GroupExpected{Group: w.GroupID, Community: r.binding.Community, Channel: target.channel, Kind: target.kind, Policy: own.PolicyVersion}
				expected = append(expected, want)
				expectedByGroup[w.GroupID] = want
			}
		}
		// applyFailed reports a failed call of the helper's: a transient failure, which ends the pass.
		applyFailed := func(applyErr error) error {
			for group, channel := range channelByGroup {
				if kindByGroup[group] == 0 {
					logJoinFailed(log, channel, MembershipPhaseWelcomeApply.String(), applyErr)
				}
			}
			return membershipPhaseError(MembershipPhaseWelcomeApply, applyErr)
		}
		outcomes, applyErr := r.native.ApplyWelcomes(ctx, apply, expected)
		if applyErr != nil {
			return out, applyFailed(applyErr)
		}
		if len(outcomes) != len(welcomes) {
			return out, errors.New("native welcome outcome count mismatch")
		}
		// madeWay is the groups whose resync in flight made way for a Welcome on this pass.
		madeWay := map[id.ID]bool{}
		// acceptedLater reports whether the helper accepted a later Welcome of this page for the same group as the
		// i-th: the group's state is then that later Welcome's.
		acceptedLater := func(i int) bool {
			for j := i + 1; j < len(outcomes); j++ {
				if welcomes[j].GroupID == welcomes[i].GroupID && outcomes[j].ID == welcomes[j].ID && outcomes[j].Outcome < 2 {
					return true
				}
			}
			return false
		}
		for i, o := range outcomes {
			group := welcomes[i].GroupID
			text := kindByGroup[group] == 0
			row, held := rowByGroup[group]
			if o.ID == welcomes[i].ID && o.Group == group && o.Outcome == 2 && o.Reason == welcomeHeldRow && text && held && row.State == 1 && r.ownTextRow(row) {
				// A kept Welcome replaces a resync in flight (Task 11 review I2), but the helper refused this one for the
				// JOINING row before it read the Welcome. The staged upload makes way, and the helper judges the Welcome
				// itself. The resync yields only once the helper has accepted it: its marker is closed below (review O-1).
				if !madeWay[group] {
					if err = r.makeWayForWelcome(ctx, row); err != nil {
						return out, membershipPhaseError(MembershipPhaseWelcomeApply, err)
					}
					madeWay[group] = true
				}
				again, againErr := r.native.ApplyWelcomes(ctx, apply[i:i+1], []native.GroupExpected{expectedByGroup[group]})
				if againErr != nil {
					return out, applyFailed(againErr)
				}
				if len(again) != 1 {
					return out, errors.New("native welcome outcome count mismatch")
				}
				o = again[0]
			}
			answered := o.ID == welcomes[i].ID && o.Group == group
			refusedForGood := answered && o.Outcome == 2 && welcomeRefusedForGood(o.Reason, row, held)
			if !answered || o.Outcome > 1 && !refusedForGood {
				// Not applied, and not for a reason known to last: the Welcome is served again on the next pass.
				if text {
					logJoinFailed(log, channelByGroup[group], "outcome_validation", errors.New("welcome outcome mismatch"))
				}
				return out, fmt.Errorf("native welcome %d was not durably applied: outcome %d", o.ID, o.Outcome)
			}
			if refusedForGood {
				// Refused for good (review O-1): no later pass can apply this Welcome, so it is acknowledged, and the
				// rest of the pass runs. The Bot holds nothing for its group from here on: whatever it held is forgotten
				// first, so acknowledging the Welcome never leaves the Bot with keys. A text group's channel is then
				// reported for a re-add on this pass. A call group has no re-add: the Bot joins a call again by its own
				// external commit when music needs it (fix round 1, review I-3). Three things the Bot holds stay:
				//   - the join of a later Welcome of the same page that the helper accepted after this one;
				//   - a call group the Bot is using (fix round 2, n-1). It joined that call by its own commit, so the
				//     Welcome is redundant, and its refusal says nothing against the membership;
				//   - a text group the Bot holds at the Welcome's epoch or a later one while the server counts its leaf
				//     (newerMembership).
				keep := acceptedLater(i)
				if !keep && text && o.Reason == welcomeHeldRow {
					if keep, err = r.newerMembership(ctx, session, welcomes[i]); err != nil {
						return out, membershipPhaseError(MembershipPhaseWelcomeApply, err)
					}
				}
				if !keep && !text {
					now, stillHeld, rowErr := r.heldRow(ctx, group)
					if rowErr != nil {
						return out, membershipPhaseError(MembershipPhaseWelcomeApply, rowErr)
					}
					keep = !stillHeld || r.callInUse(now) // music may have forgotten the row itself since
				}
				if !keep {
					if err = r.holdNothingFor(ctx, group, !text); err != nil {
						return out, membershipPhaseError(MembershipPhaseWelcomeApply, fmt.Errorf("forget the group of a refused welcome: %w", err))
					}
					dropped[group] = true
					delete(applied, group)
				}
				if err = session.AcknowledgeWelcome(ctx, o.ID); err != nil {
					return out, membershipPhaseError(MembershipPhaseWelcomeAcknowledge, err)
				}
				out.Acknowledged++
				log.Warn("bot welcome refused by the helper", "code", o.Reason)
				continue
			}
			if text {
				// The Welcome joined the group: no resync of it is in flight any more (Task 11 review I3).
				if err = r.closeTextResync(ctx, o.Group, 0); err != nil {
					return out, membershipPhaseError(MembershipPhaseWelcomeApply, err)
				}
			}
			if err = r.revalidateChannelAccess(ctx, session, o.Group, channelByGroup[o.Group], kindByGroup[o.Group]); err != nil {
				if text {
					logJoinFailed(log, channelByGroup[o.Group], MembershipPhaseWelcomeRevalidation.String(), err)
				}
				return out, membershipPhaseError(MembershipPhaseWelcomeRevalidation, err)
			}
			if err = session.AcknowledgeWelcome(ctx, o.ID); err != nil {
				if text {
					logJoinFailed(log, channelByGroup[o.Group], MembershipPhaseWelcomeAcknowledge.String(), err)
				}
				return out, membershipPhaseError(MembershipPhaseWelcomeAcknowledge, err)
			}
			out.Applied++
			out.Acknowledged++
			applied[o.Group] = true
			delete(dropped, o.Group)
			if text {
				// The join is done by this Welcome: applied, revalidated and acknowledged.
				log.Info("bot joined Bot channel group", "channel_id", channelByGroup[o.Group].String())
			}
		}
	}
	for _, w := range refused {
		ch := textGroup[w.GroupID]
		// Refused (Task 23, R1 d): never applied and not kept. A mark proposes the Bot in with a fresh Add.
		if err = session.AcknowledgeWelcome(ctx, w.ID); err != nil {
			return out, membershipPhaseError(MembershipPhaseWelcomeAcknowledge, err)
		}
		out.Acknowledged++
		log.Info("bot welcome to a non-Bot channel group refused", "channel_id", ch.ID.String())
	}
	dismissed, err := r.dismissUnprovenWelcomes(ctx, session, unproven, dropped, log)
	out.Acknowledged += dismissed
	if err != nil {
		return out, err
	}
	if len(all) > 0 {
		last := all[len(all)-1].ID
		_, err = r.saveMembershipCursor(ctx, revision, last)
		if err != nil {
			return out, fmt.Errorf("persist welcome cursor: %w", err)
		}
		out.More = uint64(len(all)) == r.pageLimit
	}
	if len(dropped) > 0 {
		// A group forgotten for its Welcome reads back gone: what follows must not take it for held.
		if groups, err = r.heldGroups(ctx); err != nil {
			return out, err
		}
	}
	if known {
		if err = r.reconcileBotChannels(ctx, groups, applied, left, channelByID, participates, log); err != nil {
			return out, err
		}
	}
	if len(applied) > 0 {
		// The groups this pass's Welcomes joined are synced in this pass too, and first, and the sync posts the Bot's
		// cursor for each. Posting it promptly is the Bot's duty. Since Task 10 the instance's retention floor (ds
		// MinCursor) counts a current member device with no cursor as 0, so until the Bot posts one its group prunes
		// nothing. Before Task 10 the floor left such a device out: a sweep after the members read past the Bot's first
		// posts deleted them, the Bot's first catch-up was E_PRUNED for good, and each later post was sealed at a stale
		// epoch and refused. A quiet Bot channel may send no hint for a next pass, and a held group whose sync fails
		// must not hold the new one back (review I-1).
		reread, err := r.heldGroups(ctx)
		if err != nil {
			return out, err
		}
		groups = joinedFirst(reread, applied)
	}
	// One group's failed sync or resync does not stop the groups after it (review I-2), and a failure of the server,
	// the transport or the helper ends the pass at that group: failures.Failed decides which it is, by the part of the
	// pass the group is in. A pass that ran to its end returns every class of failure it met (GroupFailures), so the
	// health and the logs see each of them. A Bot channel group answered E_PRUNED, or held as NEEDS_RESYNC, resyncs
	// the Bot's own leaf instead (Task 11, text_resync.go); a refused resync forgets the group, and the next pass
	// reports the channel for a re-add.
	//
	// groups go through one session for the whole loop: it marks a call that got no answer and counts the resync posts.
	syncSession := &groupSession{membershipSession: session}
	// botChannel is C1 of the resync: the feed's snapshot is known and the channel is marked, on this pass.
	botChannel := func(ch client.Channel) bool { return linked && known && ch.Kind == 0 && marked[ch.ID] }
	var retryAt time.Time
	// retry asks for a pass at at, when a waiting group's clock ends; the first of them counts.
	retry := func(at time.Time) {
		if retryAt.IsZero() || at.Before(retryAt) {
			retryAt = at
			out.RetryAfter = max(retryAt.Sub(r.clock()), time.Millisecond)
		}
	}
	memory := r.resyncMemory()
	// resyncNow runs one step of g's resync. waiting is g's failure as it stands. The pass reports it while the resync
	// waits, for the hourly cap, for the group's own back-off or for the pass's one try (C4), so a waiting group is
	// never held and silent.
	resyncNow := func(g native.GroupInfo, ch client.Channel, waiting error) error {
		// One resync try per pass (C4), and only a post takes it. Once a failure of the server's has ended the turns, no
		// group is tried either: the groups after it wait for the next pass's try.
		tryTaken := syncSession.resyncPosts > 0 || failures.TurnsEnded()
		step, e := r.resyncPrunedTextGroup(ctx, syncSession, g, ch, own.PolicyVersion, tryTaken, log)
		if !step.retryAt.IsZero() {
			retry(step.retryAt)
		}
		switch step.outcome {
		case textResyncWaiting:
			e = waiting
			// Held by no clock, it waits for the pass's one try: the next pass takes this group.
			out.More = out.More || step.retryAt.IsZero()
		case textResyncJoined, textResyncForgotten:
			// The next pass syncs the group from its new epoch, or reports the forgotten group's channel for a re-add.
			out.More = true
		case textResyncSkipped, textResyncUnjudged, textResyncAnswered:
		}
		return failures.Failed(ctx, MembershipPhaseTextSourceSync, e)
	}
	// syncStep is one group's whole step: its plain sync and, when that says the Bot's leaf must be replaced, its
	// resync. The error it answers ends the pass.
	syncStep := func(g native.GroupInfo, ch client.Channel) error {
		phase := MembershipPhaseTextSourceSync
		if g.Kind == 1 {
			phase = MembershipPhaseCallSourceSync
		}
		if g.State != 2 {
			// The helper holds the text group as JOINING (an upload is staged) or NEEDS_RESYNC: there is nothing to sync.
			waiting := ErrSourceNeedsResync
			if g.State == 1 {
				waiting = errTextResyncStaged
			}
			return resyncNow(g, ch, waiting)
		}
		if failures.TurnsEnded() {
			// The server is not asked about this group on this pass. A due group asks for the next pass.
			if until, backing := memory.backingOff(g.ID, r.clock()); backing {
				retry(until)
			} else {
				out.More = true
			}
			return failures.Failed(ctx, phase, errGroupTurnWaits)
		}
		res, e := r.source.sync(ctx, syncSession, native.GroupExpected{Group: g.ID, Community: r.binding.Community, Channel: ch.ID, Kind: g.Kind})
		if e == nil {
			memory.clear(g.ID)
			out.More = out.More || res.More
			out.GroupsSynced++
			out.SourcePages += res.Pages
			return nil
		}
		// A locally held group can outlive its server membership. Ordinary
		// member-only reads answer 404; the managed-session gate answers 403
		// for a closed call group. Calls are optional, so neither refusal may
		// block the installation's text reconciliation. Do not
		// apply or acknowledge denied sources; retry on the next pass, with
		// fresh call admission still required before music can publish.
		var apiErr *client.APIError
		if errors.As(e, &apiErr) && (apiErr.Status == 404 && apiErr.Code == "E_NOT_FOUND" ||
			g.Kind == 1 && apiErr.Status == 403 && apiErr.Code == "E_FORBIDDEN") {
			memory.clear(g.ID)
			// A text group the server no longer serves the Bot: its leaf was removed. The Bot keeps no keys for it
			// (Task 23, R1 d); a later Add's Welcome joins it again.
			if g.Kind == 0 && apiErr.Status == 404 {
				forgotten, forgetErr := r.forgetTextGroup(ctx, g.ID, 0)
				if forgotten {
					log.Info("bot forgot text group it was removed from", "channel_id", ch.ID.String())
				}
				if forgetErr != nil {
					return fmt.Errorf("forget removed group: %w", forgetErr)
				}
			}
			return nil
		}
		if g.Kind == 0 && isPruned(e) && botChannel(ch) {
			// Pruned past the Bot's cursor (410 proves the server still counts its leaf): resync its own leaf. The server has
			// answered, so a back-off that only failed syncs built does not hold the first resync back.
			memory.answered(g.ID)
			return resyncNow(g, ch, e)
		}
		if serverFailed(e) && !endsPass(ctx, e) {
			// The server failed the sync itself: from here on the group is in trouble, a call's too, and its next steps
			// are taken in its turn (fix round 2, m-1).
			retry(memory.failed(g.ID, r.clock()))
		}
		if errors.Is(e, ErrSourceNeedsResync) && botChannel(ch) {
			// The catch-up itself left the group NEEDS_RESYNC: its resync is work for the next pass. The server served
			// the sync, so, as after an E_PRUNED, a back-off that only failed syncs built does not hold it back.
			memory.answered(g.ID)
			out.More = true
		}
		return failures.Failed(ctx, phase, e)
	}
	// later is the groups in trouble: those whose last sync or resync the server failed (ResyncMemory). The scan leaves
	// them alone, their plain sync included (fix round 2, I-1a). Each takes its whole step in its turn, after the groups
	// that are well, the one that has waited longest first: a group in trouble cannot take every pass's try from the
	// others (review I-1), however far apart the passes are, and the groups in trouble take turns. A failure of the
	// server's in those turns is that group's own when a group synced before it (failures.TakeTurn).
	type laterStep struct {
		group    native.GroupInfo
		channel  client.Channel
		failedAt time.Time
	}
	var later []laterStep
	for _, g := range groups {
		if err = client.CooperativeCheckpoint(ctx); err != nil {
			return out, err
		}
		// A text group the helper holds as JOINING (an upload is staged) or NEEDS_RESYNC is not synced: it is resynced.
		recovering := g.Kind == 0 && (g.State == 1 || g.State == 3)
		if g.State != 2 && !recovering || g.Community == nil || *g.Community != r.binding.Community {
			continue
		}
		if g.Kind > 1 {
			continue
		}
		ch, ok := channelByID[g.Target]
		if !ok || ch.Kind != g.Kind {
			continue
		}
		if g.Kind == 0 && (ch.TextGroupID == nil || *ch.TextGroupID != g.ID) {
			continue
		}
		if !participates(ch) {
			continue // not a Bot channel: the Bot has left its group (Bot v2 Task 16)
		}
		if recovering && !botChannel(ch) {
			continue
		}
		if failedAt, failed := memory.lastFailure(g.ID); failed {
			later = append(later, laterStep{group: g, channel: ch, failedAt: failedAt})
			continue
		}
		if err = syncStep(g, ch); err != nil {
			return out, err
		}
	}
	slices.SortStableFunc(later, func(a, b laterStep) int { return a.failedAt.Compare(b.failedAt) })
	for _, turn := range later {
		if err = client.CooperativeCheckpoint(ctx); err != nil {
			return out, err
		}
		failures.TakeTurn(out.GroupsSynced > 0)
		if err = syncStep(turn.group, turn.channel); err != nil {
			return out, err
		}
	}
	return out, failures.Err()
}

// heldRow reads the helper's row of group as it is now, not as the pass found it at its start. held is false when the
// helper holds nothing for the group: no row, or a gone one (heldGroups).
func (r *MembershipReconciler) heldRow(ctx context.Context, group id.ID) (row native.GroupInfo, held bool, err error) {
	groups, err := r.heldGroups(ctx)
	if err != nil {
		return native.GroupInfo{}, false, err
	}
	for _, g := range groups {
		if g.ID == group {
			return g, true, nil
		}
	}
	return native.GroupInfo{}, false, nil
}

// newerMembership reports whether the Bot is in w's text group by a membership at least as new as w: its row is ACTIVE at
// w's epoch or a later one, and the server still counts its leaf (GroupLeafHeld). A Bot that was added again after a
// pass had read its Welcomes, and whose leaf that same pass resynced, meets the Add's Welcome only on the next pass. An
// error is no verdict: the Welcome must then stay unacknowledged.
func (r *MembershipReconciler) newerMembership(ctx context.Context, session membershipSession, w client.Welcome) (bool, error) {
	row, held, err := r.heldRow(ctx, w.GroupID)
	if err != nil || !held || row.State != 2 || row.Epoch < w.Epoch {
		return false, err
	}
	return GroupLeafHeld(ctx, session, w.GroupID)
}

// callInUse reports whether the Bot is using its membership of the call group row now: the row is ACTIVE, or JOINING
// (the Bot's own external commit is under way), and the Bot has an active call session in its channel. row is read
// just before (heldRow), because music joins and leaves calls while a pass runs.
//
// The session is the sign that the membership works. The server cannot tell: it counts a leaf of the Bot's for the
// Welcome itself, and so does a leaf probe (GroupLeafHeld).
func (r *MembershipReconciler) callInUse(row native.GroupInfo) bool {
	r.mu.Lock()
	inCall := r.inCall
	r.mu.Unlock()
	return inCall != nil && row.Kind == 1 && (row.State == 1 || row.State == 2) && inCall(row.Target)
}

// heldGroups reads the groups the helper holds, within the pass's bound.
func (r *MembershipReconciler) heldGroups(ctx context.Context) ([]native.GroupInfo, error) {
	groups, err := r.liveGroups(ctx)
	if err == nil && len(groups) > maxMembershipGroups {
		return nil, ErrTooManyGroups
	}
	return groups, err
}

// liveGroups reads the groups the helper holds, however many. The helper lists a forgotten group too, as a gone row
// (state 4) that it never deletes, one more for each call the Bot has left. Those are left out before the bound is
// checked: they hold nothing, and counted they would fail every pass for good once there are enough of them.
func (r *MembershipReconciler) liveGroups(ctx context.Context) ([]native.GroupInfo, error) {
	groups, err := r.native.Groups(ctx)
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(groups, func(g native.GroupInfo) bool { return g.State == 4 }), nil
}

// forgetGoneChannelsCalls forgets the call groups of the Bot's community whose voice channel the pass's channel list no
// longer has, and answers the other groups. Music forgets an ended call's group when it joins the next call in the same
// channel, which never comes for a channel that is gone. A call the Bot is using stays until a later pass (callInUse).
// The channel may only be hidden from the Bot: it then joins a later call there by its own external commit, as always.
// It runs before the pass's bound is checked, so that a Bot that already holds too many groups can come back under it.
//
// A group the helper refuses to forget is kept, and the refusal is that group's own failure (failures): damaged local
// state refuses it on every pass, and must not cost the Bot its other groups. The callers log a failure when it
// appears, not on every pass. Any other error ends the pass.
func (r *MembershipReconciler) forgetGoneChannelsCalls(ctx context.Context, groups []native.GroupInfo, channelByID map[id.ID]client.Channel, failures *GroupFailures, log *slog.Logger) ([]native.GroupInfo, error) {
	kept := make([]native.GroupInfo, 0, len(groups))
	for _, g := range groups {
		_, listed := channelByID[g.Target]
		if listed || g.Kind != 1 || g.Community == nil || *g.Community != r.binding.Community || r.callInUse(g) {
			kept = append(kept, g)
			continue
		}
		if err := r.native.CallGroupForget(ctx, g.ID); err != nil {
			var refused *helper.StatusError
			if !errors.As(err, &refused) {
				return nil, membershipPhaseError(MembershipPhaseCallForget, err)
			}
			if err = failures.Failed(ctx, MembershipPhaseCallForget, err); err != nil {
				return nil, err
			}
			kept = append(kept, g)
			continue
		}
		log.Info("bot forgot the call group of a gone channel", "code", "channel_gone")
	}
	return kept, nil
}

// welcomeHeldRow is the reason the helper gives when it refuses a Welcome for the row it holds, before it reads the
// Welcome: a Bot's row that is REGISTERING or JOINING, or ACTIVE and not at least two epochs behind the Welcome
// (core/dilla-core/src/client/groups.rs, welcomes_apply_kind). A Welcome's own binding that does not match is refused
// with the same word.
const welcomeHeldRow = "E_BINDING"

// welcomeRefusedForGood reports whether the helper's refusal of a Welcome (outcome 2, with reason) can
// never become an acceptance, however often the same Welcome is applied. row is the helper's row of the group at the
// start of the pass, when it held one.
//
// What the helper can answer for a Welcome (welcomes_apply_kind and the Bot adapter around it):
//   - outcome 0 or 1: joined, or already joined by this very Welcome;
//   - outcome 2 with E_CORE_INPUT: the blob or the tree does not parse, the Welcome's epoch or tree hash is not the
//     served label, or it would rejoin at or below an epoch the Bot has held (the floor only rises). For good;
//   - outcome 2 with E_CORE_MLS: OpenMLS refuses the Welcome (no KeyPackage of this Bot's, a bad signature or tree).
//     The bytes and the Bot's keys do not change. For good;
//   - outcome 2 with E_CORE_STATE: the row is bound to another channel, or another group holds the channel. For
//     good: a text group its channel no longer names was forgotten before the Welcome was applied
//     (forgetStaleTextGroups), and a call group's Welcome is not needed (the Bot joins a call by external commit);
//   - outcome 2 with E_BINDING: the Welcome's own binding or group id is wrong (for good), or the helper refused it
//     for the row it holds. For an ACTIVE row that is for good too: the Welcome is not ahead of what the row holds,
//     and the row's highest epoch only rises. A JOINING row makes way first (makeWayForWelcome) and the Welcome is
//     then judged itself. A REGISTERING row is a registration of the Bot's own that may still be dropped, after
//     which the same Welcome could join: not for good;
//   - outcome 2 with any other reason (a store written by a newer build, a code this Bot does not know): not known to
//     last, so not for good;
//   - outcome 3: the helper had no expected entry for the group, which this pass always sends: not for good;
//   - a failure of the whole call (the helper's store, a reload, a timeout, a helper that is gone): transient.
//
// Only a refusal for good is acknowledged. Everything else ends the pass, and the Welcome is served again.
func welcomeRefusedForGood(reason string, row native.GroupInfo, held bool) bool {
	switch reason {
	case "E_CORE_INPUT", "E_CORE_MLS", "E_CORE_STATE":
		return true
	case welcomeHeldRow:
		return !held || row.State != 0
	}
	return false
}

// joinedFirst orders the helper's groups for the sync loop: the groups this pass joined first, then the rest, each
// once; a zero id is dropped (review M-2).
func joinedFirst(groups []native.GroupInfo, joined map[id.ID]bool) []native.GroupInfo {
	out := make([]native.GroupInfo, 0, len(groups))
	seen := make(map[id.ID]bool, len(groups))
	for _, first := range []bool{true, false} {
		for _, g := range groups {
			if g.ID.IsZero() || seen[g.ID] || joined[g.ID] != first {
				continue
			}
			seen[g.ID] = true
			out = append(out, g)
		}
	}
	return out
}

func (r *MembershipReconciler) revalidateChannelAccess(ctx context.Context, session membershipSession, group, channel id.ID, kind uint64) error {
	if group.IsZero() || channel.IsZero() || kind > 1 {
		return ErrMembershipUnproven
	}
	own, err := session.Community(ctx, r.binding.Community)
	if err != nil {
		return err
	}
	if own.ID != r.binding.Community {
		return errors.New("installation community is no longer accessible")
	}
	channels, err := session.Channels(ctx, r.binding.Community)
	if err != nil {
		return err
	}
	for _, current := range channels {
		if current.ID != channel || current.CommunityID != r.binding.Community || current.Kind != kind {
			continue
		}
		if kind == 0 {
			if current.TextGroupID != nil && *current.TextGroupID == group {
				return nil
			}
			return ErrMembershipUnproven
		}
		bound, inspectErr := r.native.InspectGroup(ctx, group)
		if inspectErr != nil {
			return inspectErr
		}
		if bound.ID == group && bound.State == 2 && bound.Kind == 1 && bound.Community != nil && *bound.Community == r.binding.Community && bound.Target == channel && !bound.PendingCommit {
			return nil
		}
		return ErrMembershipUnproven
	}
	return ErrMembershipUnproven
}
func bytes32(b []byte) (out [32]byte) { copy(out[:], b); return }

func deferredWelcomeKey(group id.ID) []byte {
	return []byte(deferredWelcomePrefix + hex.EncodeToString(group[:]))
}

// loadDeferredIndex reads the groups with a kept Welcome.
func (r *MembershipReconciler) loadDeferredIndex(ctx context.Context) ([]id.ID, uint64, error) {
	v, err := r.native.StateGet(ctx, membershipStateArea, []byte(deferredWelcomeIndexKey))
	if err != nil {
		return nil, 0, err
	}
	if v.Tombstone || len(v.Value) == 0 {
		return nil, v.Revision, nil
	}
	var a []any
	if cborx.Unmarshal(v.Value, &a) != nil || len(a) != 2 || a[0] != uint64(1) {
		return nil, 0, errors.New("invalid deferred welcome index")
	}
	raw, ok := a[1].([]any)
	if !ok || len(raw) > maxDeferredWelcomes {
		return nil, 0, errors.New("invalid deferred welcome index")
	}
	out := make([]id.ID, 0, len(raw))
	for _, x := range raw {
		b, ok := x.([]byte)
		if !ok || len(b) != id.Size {
			return nil, 0, errors.New("invalid deferred welcome index")
		}
		out = append(out, id.ID(b))
	}
	return out, v.Revision, nil
}

func encodeDeferredIndex(groups []id.ID) ([]byte, error) {
	raw := make([]any, 0, len(groups))
	for _, g := range groups {
		raw = append(raw, append([]byte(nil), g[:]...))
	}
	return cborx.Marshal([]any{uint64(1), raw})
}

// deferredWelcomeRevision reads the revision of group's kept Welcome (0 when there is none).
func (r *MembershipReconciler) deferredWelcomeRevision(ctx context.Context, group id.ID) (uint64, error) {
	v, err := r.native.StateGet(ctx, membershipStateArea, deferredWelcomeKey(group))
	if err != nil {
		return 0, err
	}
	return v.Revision, nil
}

// stateOperation is a deterministic transaction id for one state change of the reconciler.
func (r *MembershipReconciler) stateOperation(label string, parts ...[]byte) id.ID {
	seed := append([]byte("dilla.bot.membership."+label+".v1\x00"), r.binding.Installation[:]...)
	for _, p := range parts {
		var n [8]byte
		binary.BigEndian.PutUint64(n[:], uint64(len(p)))
		seed = append(append(seed, n[:]...), p...)
	}
	sum := sha256.Sum256(seed)
	return id.ID(sum[:16])
}

func revBytes(v uint64) []byte {
	var b [8]byte
	binary.BigEndian.PutUint64(b[:], v)
	return b[:]
}

// dropDeferredWelcome forgets group's kept Welcome.
func (r *MembershipReconciler) dropDeferredWelcome(ctx context.Context, group id.ID, index []id.ID, indexRev uint64) error {
	rev, err := r.deferredWelcomeRevision(ctx, group)
	if err != nil {
		return err
	}
	rest := make([]id.ID, 0, len(index))
	for _, g := range index {
		if g != group {
			rest = append(rest, g)
		}
	}
	next, err := encodeDeferredIndex(rest)
	if err != nil {
		return err
	}
	changes := []native.StateChange{{Area: membershipStateArea, Key: []byte(deferredWelcomeIndexKey), ExpectedRevision: indexRev, Value: next}}
	if rev != 0 {
		changes = append(changes, native.StateChange{Area: membershipStateArea, Key: deferredWelcomeKey(group), ExpectedRevision: rev})
	}
	op := r.stateOperation("deferred-welcome.drop", group[:], revBytes(rev), revBytes(indexRev))
	_, err = r.native.StateTransaction(ctx, op, changes)
	return err
}

// reconcileBotChannels drops every Welcome an earlier version kept (Task 23: none is applied), and reports the left
// groups and the Bot channels that need the Bot re-added (fix round 1, I-1 and M-5). left is the groups this pass
// forgot because their channel is not a Bot channel (forgetStaleTextGroups).
func (r *MembershipReconciler) reconcileBotChannels(ctx context.Context, groups []native.GroupInfo, applied, left map[id.ID]bool,
	channelByID map[id.ID]client.Channel, participates func(client.Channel) bool, log *slog.Logger,
) error {
	held := map[id.ID]bool{}
	for _, g := range groups {
		if g.State != 2 {
			// A text group the Bot is rejoining on its own is held (Task 11, text_resync.go).
			rejoining, err := r.rejoining(ctx, g)
			if err != nil {
				return err
			}
			if rejoining {
				held[g.ID] = true
			}
			continue
		}
		held[g.ID] = true
	}
	for g := range applied {
		held[g] = true
	}
	index, indexRev, err := r.loadDeferredIndex(ctx)
	if err != nil {
		return err
	}
	needsReAdd := map[id.ID]bool{}
	for _, group := range index {
		if err = client.CooperativeCheckpoint(ctx); err != nil {
			return err
		}
		if err = r.dropDeferredWelcome(ctx, group, index, indexRev); err != nil {
			return err
		}
		index, indexRev, err = r.loadDeferredIndex(ctx)
		if err != nil {
			return err
		}
	}
	for _, ch := range channelByID {
		if ch.Kind == 0 && participates(ch) && ch.TextGroupID != nil && !ch.TextGroupID.IsZero() && !held[*ch.TextGroupID] {
			needsReAdd[ch.ID] = true
		}
	}
	for _, ch := range r.resyncMemory().newReAdds(needsReAdd) {
		log.Warn("bot channel group needs the Bot re-added: no Welcome on this pass", "channel_id", ch.String())
	}
	r.mu.Lock()
	r.reAdd = needsReAdd
	channels := r.botChannels
	r.mu.Unlock()
	if channels != nil {
		channels.Membership(left, needsReAdd)
	}
	return nil
}

// forgetStaleTextGroups runs before the Welcome stage. It forgets the local MLS state of every text group of the Bot's
// community that the Bot still holds and may no longer hold:
//   - its channel is not a Bot channel, or is gone (Task 23, R1 d): a commit in flight across an unmark can carry the
//     Bot in, and the Bot keeps no keys for a channel it may not read. Only with the Bot channels known. These are
//     the left groups. It ran after the Welcome stage until Task 14's fix round 1, so a Welcome that ended every pass
//     kept such a group held for as long as the server served the Welcome (review I-3);
//   - its channel now names another text group (review I-2): the server closed the group and gave the channel a
//     successor. The Bot is no longer in its channel's group. The helper refuses a Welcome while another row holds
//     its channel (E_CORE_STATE), so the old row would block its successor's Welcome for good, on every re-add. Only
//     on a pass that reads Welcomes (readsWelcomes).
//
// A row that is still its Bot channel's group is never touched, and neither is one whose channel names no text group.
// Each forget is logged once: a forgotten group reads back gone. It answers the helper's groups, read again when one
// was forgotten, so that what follows does not take a forgotten group for held.
func (r *MembershipReconciler) forgetStaleTextGroups(ctx context.Context, groups []native.GroupInfo, channelByID map[id.ID]client.Channel,
	participates func(client.Channel) bool, readsWelcomes, known bool, log *slog.Logger,
) (current []native.GroupInfo, left map[id.ID]bool, err error) {
	left = map[id.ID]bool{}
	if known {
		if err = r.leaveNonBotChannelsOnce(ctx, groups, channelByID, participates, log); err != nil {
			return nil, nil, err
		}
	}
	forgot := false
	for _, g := range groups {
		if g.State == 4 || !r.ownTextRow(g) {
			continue
		}
		ch, ok := channelByID[g.Target]
		notBotChannel := known && (!ok || !participates(ch))
		replaced := readsWelcomes && ok && ch.Kind == 0 && ch.TextGroupID != nil && !ch.TextGroupID.IsZero() && *ch.TextGroupID != g.ID
		if !notBotChannel && !replaced {
			continue
		}
		forgotten, forgetErr := r.forgetTextGroup(ctx, g.ID, 0)
		if forgotten {
			forgot = true
			if notBotChannel {
				left[g.ID] = true
				log.Info("bot forgot non-Bot channel group", "channel_id", g.Target.String())
			} else {
				log.Info("bot forgot a text group its channel no longer names", "code", "group_replaced")
			}
		}
		if forgetErr != nil {
			return nil, nil, fmt.Errorf("forget stale text group: %w", forgetErr)
		}
	}
	if !forgot {
		return groups, left, nil
	}
	current, err = r.heldGroups(ctx)
	return current, left, err
}

// holdNothingFor drops what the helper holds for group: a text group of the Bot's community, or a call group.
func (r *MembershipReconciler) holdNothingFor(ctx context.Context, group id.ID, call bool) error {
	if call {
		return r.native.CallGroupForget(ctx, group)
	}
	_, err := r.forgetTextGroup(ctx, group, 0)
	return err
}

// dismissUnprovenWelcomes acknowledges the Welcomes that prove no membership (review I-3): each is to a group that is
// neither a channel's text group nor a call the Bot is in. Such a Welcome is never applied, and the server served it
// on every pass for 30 days, each of which ended at it. Acknowledged, it stops coming back, and the pass runs on.
//
// The Bot holds nothing for such a group once its Welcome is acknowledged: a row it still has is forgotten first, and
// recorded in forgotten. The rows are read again here, because music joins calls while a pass runs (fix round 2, n-2).
// The one row that stays is that of a listed voice channel's call the Bot is using (callInUse): it became a call the
// Bot is in after the pass sorted the Welcomes, or its join is under way. A text group of its community goes the way every
// text group does, and a call group goes as one does when music leaves it; the Bot joins a call again by its own
// external commit when music needs it.
//
// Three things are not for good. They end the pass with that Welcome not acknowledged, so it is served again:
//   - the channel list, read again, names the group as a text group. The pass read its list before the Welcomes, so a
//     channel made, or given this group, in between was not in it. The next pass sorts the Welcome with a fresh list;
//   - a forget or an acknowledgement that fails;
//   - a row the Bot has no way to forget (not a text group of its community, and not a call group), which the helper
//     never makes for a Bot. The Bot will not acknowledge a Welcome and keep what it holds for its group.
func (r *MembershipReconciler) dismissUnprovenWelcomes(ctx context.Context, session membershipSession, unproven []client.Welcome,
	forgotten map[id.ID]bool, log *slog.Logger,
) (acknowledged uint64, err error) {
	if len(unproven) == 0 {
		return 0, nil
	}
	channels, err := session.Channels(ctx, r.binding.Community)
	if err != nil {
		return 0, membershipPhaseError(MembershipPhaseWelcomeRevalidation, err)
	}
	named, voice := map[id.ID]bool{}, map[id.ID]bool{}
	for _, ch := range channels {
		voice[ch.ID] = ch.Kind == 1
		if ch.Kind == 0 && ch.TextGroupID != nil {
			named[*ch.TextGroupID] = true
		}
	}
	for _, w := range unproven {
		if named[w.GroupID] {
			return acknowledged, membershipPhaseError(MembershipPhaseWelcomeRevalidation, ErrMembershipUnproven)
		}
		row, held, rowErr := r.heldRow(ctx, w.GroupID)
		if rowErr != nil {
			return acknowledged, membershipPhaseError(MembershipPhaseWelcomeApply, rowErr)
		}
		if held && (!voice[row.Target] || !r.callInUse(row)) {
			if !r.ownTextRow(row) && row.Kind != 1 {
				return acknowledged, membershipPhaseError(MembershipPhaseWelcomeRevalidation, ErrMembershipUnproven)
			}
			if err = r.holdNothingFor(ctx, w.GroupID, row.Kind == 1); err != nil {
				return acknowledged, membershipPhaseError(MembershipPhaseWelcomeApply, fmt.Errorf("forget the group of an unproven welcome: %w", err))
			}
			forgotten[w.GroupID] = true
		}
		if err = session.AcknowledgeWelcome(ctx, w.ID); err != nil {
			return acknowledged, membershipPhaseError(MembershipPhaseWelcomeAcknowledge, err)
		}
		acknowledged++
		log.Warn("bot welcome proves no membership: acknowledged, not applied", "code", failureClass(ErrMembershipUnproven))
	}
	return acknowledged, nil
}

// leaveNonBotChannelsOnce is the Bot's first start under v2 (Bot v2 Task 16): every channel group it holds that is not
// a Bot channel is left, each logged once with its channel id, and botChannelMigrationKey is persisted so it is not
// repeated. Leaving is not syncing the group (reconcileOnce skips it from here on); it is idempotent, so a failure to
// persist the marker only logs the same groups again on the next pass.
func (r *MembershipReconciler) leaveNonBotChannelsOnce(ctx context.Context, groups []native.GroupInfo, channelByID map[id.ID]client.Channel, participates func(client.Channel) bool, log *slog.Logger) error {
	done, err := r.native.StateGet(ctx, membershipStateArea, []byte(botChannelMigrationKey))
	if err != nil {
		return err
	}
	if done.Revision != 0 && !done.Tombstone {
		return nil
	}
	for _, g := range groups {
		if g.State != 2 || g.Kind != 0 || g.Community == nil || *g.Community != r.binding.Community {
			continue
		}
		if ch, ok := channelByID[g.Target]; ok && participates(ch) {
			continue
		}
		log.Info("bot left non-Bot channel group", "channel_id", g.Target.String(), "reason", "first_v2_start")
	}
	value, err := cborx.Marshal([]any{uint64(1)})
	if err != nil {
		return err
	}
	sum := sha256.Sum256(append([]byte("dilla.bot.membership.v2-migration\x00"), r.binding.Installation[:]...))
	revs, err := r.native.StateTransaction(ctx, id.ID(sum[:16]), []native.StateChange{{Area: membershipStateArea, Key: []byte(botChannelMigrationKey), ExpectedRevision: done.Revision, Value: value}})
	if err != nil {
		return fmt.Errorf("persist Bot channel migration: %w", err)
	}
	if len(revs) != 1 {
		return errors.New("invalid Bot channel migration revision")
	}
	return nil
}

func (r *MembershipReconciler) loadMembershipCursor(ctx context.Context) (uint64, uint64, error) {
	v, err := r.native.StateGet(ctx, membershipStateArea, []byte(membershipStateKey))
	if err != nil {
		return 0, 0, err
	}
	if v.Tombstone {
		return 0, 0, errors.New("membership cursor tombstoned")
	}
	if v.Revision == 0 {
		return 0, 0, nil
	}
	var a []any
	if cborx.Unmarshal(v.Value, &a) != nil || len(a) != 2 || a[0] != uint64(1) {
		return 0, 0, errors.New("invalid membership cursor")
	}
	n, ok := a[1].(uint64)
	if !ok || n > math.MaxInt64 {
		return 0, 0, errors.New("invalid membership cursor")
	}
	return n, v.Revision, nil
}
func (r *MembershipReconciler) saveMembershipCursor(ctx context.Context, revision, sequence uint64) (uint64, error) {
	v, err := cborx.Marshal([]any{uint64(1), sequence})
	if err != nil {
		return revision, err
	}
	var rev [8]byte
	binary.BigEndian.PutUint64(rev[:], revision)
	seed := append([]byte("dilla.bot.membership.cursor.v1\x00"), r.binding.Installation[:]...)
	seed = append(seed, rev[:]...)
	seed = append(seed, v...)
	sum := sha256.Sum256(seed)
	op := id.ID(sum[:16])
	if op.IsZero() {
		return revision, errors.New("invalid membership cursor transaction id")
	}
	revs, err := r.native.StateTransaction(ctx, op, []native.StateChange{{Area: membershipStateArea, Key: []byte(membershipStateKey), ExpectedRevision: revision, Value: v}})
	if err != nil {
		return revision, err
	}
	if len(revs) != 1 || revs[0] != revision+1 {
		return revision, errors.New("invalid membership cursor revision")
	}
	return revs[0], nil
}
