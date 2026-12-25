package service

// Task 11 (winter follow-ups, Jonas 2026-12-24 "Self-resync"): a Bot whose Bot channel group is pruned past its read
// cursor (410 E_PRUNED) rejoins at the current epoch through the DS own-leaf resync (POST /v1/groups/{id}/resync), an
// external commit that replaces its own leaf. It gives the Bot the new epoch's secrets only, never a pruned epoch's, and
// nothing its existing leaf does not already grant. A Bot channel group the helper holds as NEEDS_RESYNC recovers the same way. A resync runs
// only while all of these hold:
//   - C1: on the same pass the channel is a Bot channel (the feed's snapshot known and the channel marked) and its text
//     group is this group;
//   - C2: the server still counts the Bot's leaf: an E_PRUNED answers only a member's read; every other try first probes
//     the leaf (GroupLeafHeld), and a leaf that is gone forgets the group;
//   - C3: one episode per (group, local epoch it opened at), kept in a persisted marker written before anything is
//     staged; the operation id is derived from it, so a lost reply resumes the same staged upload;
//   - C4: at most one answered try per group per hour (a stale answer's one restage belongs to its try), and one try
//     per pass across all groups. Only a try that reached the server with a post is the pass's one try (Task 14): a
//     try that fails before any post leaves the pass's try to the next group;
//   - C5: a final refusal discards the staged upload and forgets the group; the next pass reports the channel in
//     needsReAdd, so the manager sees "Add the Bot again".
//
// The marker's life (review fix round 1, I3). It is open from the save that precedes a try's staging until its episode
// ends, and a resync is in flight only while its marker is open (textResyncMarker.open, the one place that decides).
// closeTextResync, the one place that closes it, runs when:
//   - the resync lands;
//   - the resync is refused;
//   - a Welcome joins the group. A resync in flight yields to a Welcome only once the helper has accepted that
//     Welcome (makeWayForWelcome): until then its marker stays open;
//   - the group is forgotten for any other reason (forgetTextGroup).
//
// A closed marker keeps two things for the group's next episode: the upload counter, so no operation id is used
// twice, and the time of the last answer, for the hourly cap.
//
// How a post's answer is settled (postTextResync):
//   - accepted: the helper joins the new epoch and the marker is closed;
//   - a final refusal (C5): discard, forget, close;
//   - a transient one (busy, unavailable, a 5xx, a rate refusal, a timeout or any other unknown outcome): the server
//     did not judge the upload. It stays staged, and the same bytes are posted again after the group's own back-off.
//     Such a try does not count for the hourly cap;
//   - any other answer (a stale epoch, or a refusal this Bot does not know): the upload is dropped, the episode stays
//     open and the answer starts the hourly cap. A stale epoch first restages once on fresh state. The third such
//     attempt of an episode is final (textResyncRefusalLimit), so no group is retried hourly without end.
//
// The group's own back-off (ResyncMemory, Task 14). A try the server did not judge (it failed before any post, or its
// post was not judged) is not held by the hourly cap, so the group steps aside for a time of its own, kept in memory:
// textResyncRetryBase, doubled by each such try in a row, up to textResyncRetryCap, where it stays until a try is
// judged. It stands where the pass's back-off stood while a group's failure still failed the whole pass. A try that
// never reached the server (no gateway connection, or the pass was stopped) says nothing about the group: it is not
// counted.
//
// Turns (Task 14, review I-1). A group whose last try went unjudged is in trouble, and so is one, a call's included,
// whose plain sync the server failed (fix round 2, m-1). It takes its whole step, the plain
// sync that begins it included, in its turn: after the groups that are well, and among the groups in trouble the one
// that has waited longest goes first (the membership pass's sync loop). So one group in trouble cannot take every
// pass's try from the others, however far apart the passes are. In those turns a failure of the server's is the
// group's own when a group synced on the pass (GroupFailures.Failed), so the retries the daemon schedules do not fail
// the installation's pass.
//
// The back-off holds the resync, never the plain sync: a group in trouble is synced in its turn, whatever its
// back-off has grown to, and one served sync ends its trouble. E_PRUNED is an answer too: it ends a back-off that only
// failed syncs built, so the group's first resync does not wait for it. A group whose turn was not reached, because a
// failure of the server's ended the turns before it, waits for a later pass. It asks for one at once when its
// back-off has ended, and otherwise for the moment it ends; a pass that runs sooner for another reason takes it.
//
// While a group waits, for the cap, for its own back-off or for the pass's one try, the pass still reports the
// group's failure, which the daemon logs with its class when it appears, so the group is never held and silent. The installation's
// health report does not show it. The pass also says when the first of those waits ends (MembershipResult.RetryAfter),
// so the retry does not wait for an unrelated event.
//
// Log lines carry a fixed code only, never an id, a name or content.

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"math"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

const (
	// textResyncPrefix keys one group's resync marker in membershipStateArea: [1, epoch, answered at, spent, try], with
	// the episode's refused attempts as a sixth element while there are any.
	textResyncPrefix = "dilla.bot.membership.resync."
	// textResyncBackoff is the hourly cap (C4): once the server has answered a try, the group's next try waits this long.
	textResyncBackoff = time.Hour
	// textResyncRetryBase is where a group's own back-off starts after a try the server did not judge. It doubles with
	// each such try in a row.
	textResyncRetryBase = 5 * time.Second
	// textResyncRetryCap is where that back-off stops growing, and where it stays while the group's tries go unjudged,
	// whether a try made its post or failed before one: such a group is tried once an hour, not every few minutes for
	// ever (review I-1).
	textResyncRetryCap = time.Hour
	// textResyncRefusalLimit is how many attempts of one episode the server may answer with a refusal that is neither
	// final nor transient. The last of them is final.
	textResyncRefusalLimit = 3
)

// errTextResyncLost is a JOINING text row with no staged upload of an open episode: there is nothing to resume.
var errTextResyncLost = errors.New("text group resync intent missing")

// errTextResyncLeafGone is a leaf probe that found the Bot's leaf gone (C2).
var errTextResyncLeafGone = errors.New("text group resync leaf gone")

// errGroupTurnWaits is the failure a pass reports for a group in trouble that it did not reach: the turns had ended.
var errGroupTurnWaits = errors.New("group in trouble waits for its turn")

// errTextResyncStaged is the failure a pass reports for a group whose staged resync waits for the next pass's try.
var errTextResyncStaged = errors.New("text group resync staged, not yet accepted")

// textResyncMarker is one group's resync episode:
//   - Epoch: the local epoch the episode opened at (its key, part of the operation id);
//   - At: when the server last answered a try, in unix seconds (0: never). It is the hourly cap's clock;
//   - Spent: 0 while the episode is open, 1 once it is closed;
//   - Try: the number of the group's last staged upload (part of the operation id). It only grows, across episodes
//     too, so no operation id is used twice;
//   - Refused: how many attempts of the open episode the server answered with a refusal that is neither final nor
//     transient (textResyncRefusalLimit). 0 in a closed marker.
type textResyncMarker struct {
	Epoch, At, Spent, Try, Refused uint64
	rev                            uint64
	present                        bool
}

// open is the one place that decides whether a resync is in flight: the group has a marker and it is not spent.
func (m textResyncMarker) open() bool { return m.present && m.Spent == 0 }

// capped reports whether the hourly cap (C4) holds the group's next try at now. It counts from the last try the server
// answered, never from one it did not answer. A time in the future is a wrong clock's, not a back-off: it holds
// nothing (M3).
func (m textResyncMarker) capped(now uint64) bool {
	return m.present && m.At != 0 && m.At <= now && now-m.At < uint64(textResyncBackoff/time.Second)
}

// capEnds is when the hourly cap lets the group's next try through: an hour after the last answered try.
func (m textResyncMarker) capEnds() time.Time {
	answered, _ := checkedInt64(m.At) // a stored marker's time is at most MaxInt64 (loadTextResync)
	return time.Unix(answered, 0).Add(textResyncBackoff)
}

type textResyncOutcome uint8

const (
	// textResyncSkipped: nothing was tried and nothing waits (C1 no longer holds).
	textResyncSkipped textResyncOutcome = iota
	// textResyncWaiting: nothing was tried: the hourly cap, the group's own back-off or the pass's one try holds the
	// group's next step. The pass reports the group's failure meanwhile.
	textResyncWaiting
	// textResyncJoined: the resync landed; the next sync reads from the new epoch.
	textResyncJoined
	// textResyncForgotten: refused; the group is forgotten and the channel is reported for a re-add on the next pass.
	textResyncForgotten
	// textResyncUnjudged: a try was made and the server did not judge it: it failed before any post, or its post was
	// not judged. The group's own back-off holds its next step.
	textResyncUnjudged
	// textResyncAnswered: the server answered the try and will not take its upload. The episode stays open, and the
	// hourly cap holds the group's next try.
	textResyncAnswered
)

// textResyncStep is what one step of a group's resync came to.
type textResyncStep struct {
	outcome textResyncOutcome
	// retryAt is when the group's next step is due, when a clock holds it: the hourly cap's end, or the end of the
	// group's own back-off. Zero when no clock holds it.
	retryAt time.Time
}

// ResyncMemory is what an installation's membership passes remember about its groups in trouble between passes, in
// memory only: for each group whose last resync try the server did not judge, or whose last plain sync it failed, when
// that was and how long the group backs off after it. A reconciler has one of its own; the daemon hands every reconciler of an installation the same
// one (UseResyncMemory), because it builds a reconciler for each pass. A restart forgets it, and the first try after
// it starts the back-off again.
//
// It also keeps which channels were last logged as needing the Bot re-added, so each is logged once and not once for
// every pass's reconciler (Task 14 review m-11).
type ResyncMemory struct {
	mu     sync.Mutex
	groups map[id.ID]resyncBackOff
	reAdd  map[id.ID]bool
}

// newReAdds records channels as those that need the Bot re-added, and answers the ones that did not on the last pass.
func (m *ResyncMemory) newReAdds(channels map[id.ID]bool) []id.ID {
	m.mu.Lock()
	defer m.mu.Unlock()
	var fresh []id.ID
	for ch := range channels {
		if !m.reAdd[ch] {
			fresh = append(fresh, ch)
		}
	}
	m.reAdd = maps.Clone(channels)
	return fresh
}

// resyncBackOff is a group's last sync or try that the server failed: when it was made, and the back-off that follows
// it.
//
// failedAt also gives the group its place among the groups in trouble, so it moves with every failure. The back-off
// does not: a failure inside it (a plain sync, which a pass the group did not ask for may make) leaves its end alone.
type resyncBackOff struct {
	failedAt, until time.Time
	delay           time.Duration
	// resync: one of the failures in a row was a resync's try, not a plain sync.
	resync bool
}

// holds reports whether the back-off holds the group's next step at now. One that began after now was set under
// another clock: it holds nothing.
func (b resyncBackOff) holds(now time.Time) bool {
	return !now.Before(b.failedAt) && now.Before(b.until)
}

// maxResyncMemory bounds the groups remembered. A group leaves the memory when its try is judged or it is forgotten,
// so the bound only matters for groups that vanished some other way.
const maxResyncMemory = 2 * maxMembershipGroups

// NewResyncMemory is an empty memory.
func NewResyncMemory() *ResyncMemory { return &ResyncMemory{} }

// backingOff reports whether group's own back-off holds its next step at now, and until when.
func (m *ResyncMemory) backingOff(group id.ID, now time.Time) (time.Time, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	b, ok := m.groups[group]
	if !ok || !b.holds(now) {
		return time.Time{}, false
	}
	return b.until, true
}

// lastFailure is when the server last failed group's sync or left its try unjudged. It answers false for a group that
// is well: its last step was served or judged, or it has made none.
func (m *ResyncMemory) lastFailure(group id.ID) (time.Time, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	b, ok := m.groups[group]
	return b.failedAt, ok
}

// failed records a sync or a try of group's at now that the server failed, and answers when the back-off after it ends.
// The back-off is twice the group's last one, at most textResyncRetryCap. It starts from the base again only once a
// sync is served, a try is judged or the group stops resyncing (clear), however late a try comes.
func (m *ResyncMemory) failed(group id.ID, now time.Time) time.Time {
	return m.record(group, now, false)
}

// tryFailed is failed for a resync's try, whose back-off only a served sync or a judged try ends (answered).
func (m *ResyncMemory) tryFailed(group id.ID, now time.Time) time.Time {
	return m.record(group, now, true)
}

func (m *ResyncMemory) record(group id.ID, now time.Time, resync bool) time.Time {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.groups == nil {
		m.groups = map[id.ID]resyncBackOff{}
	}
	next := resyncBackOff{failedAt: now, delay: textResyncRetryBase, resync: resync}
	next.until = now.Add(next.delay)
	if last, ok := m.groups[group]; ok {
		next.resync = resync || last.resync
		if last.holds(now) {
			next.delay, next.until = last.delay, last.until
		} else {
			next.delay = max(next.delay, min(2*last.delay, textResyncRetryCap))
			next.until = now.Add(next.delay)
		}
	}
	m.groups[group] = next
	for len(m.groups) > maxResyncMemory {
		oldest, found := id.ID{}, false
		for g, b := range m.groups {
			if g != group && (!found || b.failedAt.Before(m.groups[oldest].failedAt)) {
				oldest, found = g, true
			}
		}
		if !found {
			break
		}
		delete(m.groups, oldest)
	}
	return next.until
}

// answered ends group's trouble when only plain syncs built it: the server has answered one, with E_PRUNED.
func (m *ResyncMemory) answered(group id.ID) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if !m.groups[group].resync {
		delete(m.groups, group)
	}
}

// clear forgets group's last failure: its sync was served, its try was judged, or the group is no longer resyncing.
func (m *ResyncMemory) clear(group id.ID) {
	m.mu.Lock()
	defer m.mu.Unlock()
	delete(m.groups, group)
}

// UseResyncMemory makes the reconciler keep its resync back-offs in memory, which outlives it.
func (r *MembershipReconciler) UseResyncMemory(memory *ResyncMemory) {
	if memory == nil {
		return
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.memory = memory
}

// resyncMemory is the reconciler's resync back-offs.
func (r *MembershipReconciler) resyncMemory() *ResyncMemory {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.memory
}

func textResyncKey(group id.ID) []byte {
	return []byte(textResyncPrefix + hex.EncodeToString(group[:]))
}

// textResyncOperation is a try's deterministic operation id: sha256("dilla.bot.text-resync.v1\0" ‖ installation ‖
// group ‖ epoch [‖ try when > 0])[:16].
func textResyncOperation(installation, group id.ID, epoch, try uint64) id.ID {
	seed := append([]byte("dilla.bot.text-resync.v1\x00"), installation[:]...)
	seed = append(seed, group[:]...)
	seed = binary.BigEndian.AppendUint64(seed, epoch)
	if try > 0 {
		seed = binary.BigEndian.AppendUint64(seed, try)
	}
	sum := sha256.Sum256(seed)
	return id.ID(sum[:16])
}

// clock is the resync's clock.
func (r *MembershipReconciler) clock() time.Time {
	if r.now != nil {
		return r.now()
	}
	return time.Now()
}

// nowSeconds is the resync's clock in whole unix seconds, clamped: a clock before 1970 reads as 0, never as the value
// above MaxInt64 that a plain conversion would write into the marker (review I1).
func (r *MembershipReconciler) nowSeconds() uint64 {
	seconds, _ := checkedUint64(r.clock().Unix()) // 0 when negative
	return seconds
}

func (r *MembershipReconciler) loadTextResync(ctx context.Context, group id.ID) (textResyncMarker, error) {
	v, err := r.native.StateGet(ctx, membershipStateArea, textResyncKey(group))
	if err != nil {
		return textResyncMarker{}, err
	}
	m := textResyncMarker{rev: v.Revision}
	if v.Tombstone || len(v.Value) == 0 {
		return m, nil
	}
	var a []any
	if cborx.Unmarshal(v.Value, &a) != nil || (len(a) != 5 && len(a) != 6) || a[0] != uint64(1) {
		return textResyncMarker{}, errors.New("invalid text resync marker")
	}
	fields := []*uint64{&m.Epoch, &m.At, &m.Spent, &m.Try, &m.Refused}[:len(a)-1]
	for i, f := range fields {
		n, ok := a[i+1].(uint64)
		if !ok || n > math.MaxInt64 {
			return textResyncMarker{}, errors.New("invalid text resync marker")
		}
		*f = n
	}
	m.present = true
	return m, nil
}

func (r *MembershipReconciler) saveTextResync(ctx context.Context, group id.ID, m textResyncMarker) (textResyncMarker, error) {
	// The count of refused attempts is written only while there is one, so every other marker keeps the five
	// elements a Bot from before Task 14 reads.
	fields := []any{uint64(1), m.Epoch, m.At, m.Spent, m.Try}
	if m.Refused > 0 {
		fields = append(fields, m.Refused)
	}
	value, err := cborx.Marshal(fields)
	if err != nil {
		return m, err
	}
	op := r.stateOperation("text-resync", group[:], revBytes(m.rev), value)
	revs, err := r.native.StateTransaction(ctx, op, []native.StateChange{{Area: membershipStateArea, Key: textResyncKey(group), ExpectedRevision: m.rev, Value: value}})
	if err != nil {
		return m, err
	}
	if len(revs) != 1 || revs[0] != m.rev+1 {
		return m, errors.New("invalid text resync marker revision")
	}
	m.rev, m.present = revs[0], true
	return m, nil
}

// openTextResync opens g's next try and persists it before anything is staged (C3), so a restart finds the same
// operation id. The upload counter goes on from the group's last marker, open or closed. An open episode whose upload
// was dropped (the row is NEEDS_RESYNC) goes on under its own epoch, with its count of refused attempts; any other try
// opens an episode at the row's epoch.
func (r *MembershipReconciler) openTextResync(ctx context.Context, g native.GroupInfo, m textResyncMarker) (textResyncMarker, error) {
	next := textResyncMarker{Epoch: g.Epoch, At: m.At, rev: m.rev}
	if m.present {
		next.Try = m.Try + 1
	}
	if m.open() && g.State == 3 {
		next.Epoch, next.Refused = m.Epoch, m.Refused
	}
	return r.saveTextResync(ctx, g.ID, next)
}

// closeTextResync is the one place a resync marker is closed (see the marker's life above). answered, when not 0, is
// when the server answered the try that ends the episode; it starts the hourly cap. A group with no open marker is
// left as it is. The group's own back-off ends with its episode.
func (r *MembershipReconciler) closeTextResync(ctx context.Context, group id.ID, answered uint64) error {
	r.resyncMemory().clear(group)
	m, err := r.loadTextResync(ctx, group)
	if err != nil || !m.open() {
		return err
	}
	m.Spent, m.Refused = 1, 0
	if answered != 0 {
		m.At = answered
	}
	_, err = r.saveTextResync(ctx, group, m)
	return err
}

// forgetTextGroup drops a text group's local MLS state and closes its resync marker: a forgotten group has no resync
// in flight. Every forget of a text group goes through here. forgotten is true once the state is dropped, also when
// closing the marker then failed.
func (r *MembershipReconciler) forgetTextGroup(ctx context.Context, group id.ID, answered uint64) (forgotten bool, err error) {
	if err = r.native.GroupForget(ctx, group); err != nil {
		return false, err
	}
	return true, r.closeTextResync(ctx, group, answered)
}

// ownTextRow reports whether g is a text group of the Bot's own community.
func (r *MembershipReconciler) ownTextRow(g native.GroupInfo) bool {
	return g.Kind == 0 && g.Community != nil && *g.Community == r.binding.Community
}

// resyncInFlight reports whether text group g, which the helper holds as JOINING or NEEDS_RESYNC, has a resync in
// flight.
func (r *MembershipReconciler) resyncInFlight(ctx context.Context, g native.GroupInfo) (bool, error) {
	if !r.ownTextRow(g) || (g.State != 1 && g.State != 3) {
		return false, nil
	}
	m, err := r.loadTextResync(ctx, g.ID)
	return m.open(), err
}

// rejoining reports whether the Bot is getting back into text group g on its own, so that g counts as held and its
// channel is not one that needs the Bot re-added:
//   - NEEDS_RESYNC: always. Its open episode goes on, or this pass's sync loop opens one (review I3): either way it is
//     resynced, and only a refusal forgets it;
//   - JOINING: only while a resync is in flight. A JOINING row with no open marker has nothing to resume, and the
//     sync loop forgets it.
func (r *MembershipReconciler) rejoining(ctx context.Context, g native.GroupInfo) (bool, error) {
	if r.ownTextRow(g) && g.State == 3 {
		return true, nil
	}
	return r.resyncInFlight(ctx, g)
}

// pendingJoin reports whether intent is an unresolved external join of group.
func pendingJoin(intent *native.GroupIntentResult, group id.ID) bool {
	return intent != nil && intent.Kind == 5 && intent.Group == group && intent.State == 0
}

// makeWayForWelcome lets the helper judge a kept Welcome to text group g, which it holds as JOINING. The core refuses
// any Welcome for such a row before it reads the Welcome (welcomes_apply_kind: E_BINDING), and the server serves the
// Welcome again until it is applied, so that refusal would come back on every pass. The staged upload is therefore
// discarded, which leaves the row NEEDS_RESYNC: a Welcome joins that. The resync is still in flight after it: its
// marker stays open, and is closed only once the helper has accepted the Welcome (review O-1). A Welcome the helper
// then refuses for good forgets the group, and a transient failure leaves the episode to its next try.
//
// A JOINING row with no staged upload of an open episode has nothing to discard and nothing in flight: it is forgotten
// instead, and a Welcome joins a forgotten row too.
func (r *MembershipReconciler) makeWayForWelcome(ctx context.Context, g native.GroupInfo) error {
	m, err := r.loadTextResync(ctx, g.ID)
	if err != nil {
		return err
	}
	if m.open() {
		op := textResyncOperation(r.binding.Installation, g.ID, m.Epoch, m.Try)
		intent, readErr := r.native.GroupIntentResult(ctx, op)
		if readErr != nil {
			return readErr
		}
		if pendingJoin(intent, g.ID) {
			if err = r.native.DiscardGroup(ctx, op, g.ID); err != nil {
				return fmt.Errorf("discard text resync for a welcome: %w", err)
			}
			return nil
		}
	}
	_, err = r.forgetTextGroup(ctx, g.ID, 0)
	return err
}

func isPruned(err error) bool {
	var apiErr *client.APIError
	return errors.As(err, &apiErr) && apiErr.Status == 410 && apiErr.Code == "E_PRUNED"
}

// finalRefusal: the server will not take this Bot's resync (C5).
func finalRefusal(apiErr *client.APIError) bool {
	switch {
	case apiErr.Status == 404, apiErr.Status == 403:
		return true
	case apiErr.Code == "E_REMOVE_PENDING", apiErr.Code == "E_GROUP_CLOSED", apiErr.Code == "E_FORBIDDEN", apiErr.Code == "E_NOT_FOUND":
		return true
	case apiErr.Code == "E_COMMIT_INVALID":
		return apiErr.Rule != "epoch"
	}
	return false
}

// transientRefusal: the server did not judge the upload and may take the same bytes later: it is busy or unavailable,
// it refused the rate, it asked to wait, or it failed (any 5xx).
func transientRefusal(apiErr *client.APIError) bool {
	switch apiErr.Code {
	case "E_BUSY", "E_UNAVAILABLE", "E_RATE_LIMITED", "E_COMMIT_REQUIRED":
		return true
	}
	return apiErr.Status >= 500 || apiErr.Status == 429 || apiErr.Status == 408
}

func staleEpoch(apiErr *client.APIError) bool {
	return apiErr.Code == "E_COMMIT_INVALID" && apiErr.Rule == "epoch"
}

// resyncPrunedTextGroup runs one step of g's resync, when nothing holds it. The caller has checked C1 on this pass (ch
// is a Bot channel and its text group is g). tryTaken is whether a resync was already posted in this pass (C4).
//
// What can hold the step, in this order: the group's own back-off; the hourly cap, unless an upload is staged (the
// server has not answered that one yet); the pass's one try. The step then answers textResyncWaiting, with the time
// the back-off or the cap ends.
func (r *MembershipReconciler) resyncPrunedTextGroup(ctx context.Context, session *groupSession, g native.GroupInfo, ch client.Channel, policy uint64, tryTaken bool, log *slog.Logger) (textResyncStep, error) {
	if !r.ownTextRow(g) || ch.TextGroupID == nil || *ch.TextGroupID != g.ID {
		return textResyncStep{}, ErrMembershipUnproven
	}
	if g.State != 1 && g.State != 2 && g.State != 3 {
		return textResyncStep{}, nil
	}
	now, memory := r.clock(), r.resyncMemory()
	if until, backing := memory.backingOff(g.ID, now); backing {
		return textResyncStep{outcome: textResyncWaiting, retryAt: until}, nil
	}
	m, err := r.loadTextResync(ctx, g.ID)
	if err != nil {
		return textResyncStep{outcome: textResyncUnjudged, retryAt: memory.tryFailed(g.ID, now)}, err
	}
	if g.State != 1 && m.capped(r.nowSeconds()) {
		return textResyncStep{outcome: textResyncWaiting, retryAt: m.capEnds()}, nil
	}
	if tryTaken {
		return textResyncStep{outcome: textResyncWaiting}, nil
	}
	outcome, err := r.stepTextResync(ctx, session, g, ch, policy, m, log)
	step := textResyncStep{outcome: outcome}
	switch outcome {
	case textResyncUnjudged:
		if notTheGroups(ctx, err) {
			break
		}
		// Not held by the hourly cap, so the group steps aside on its own: the scan moves on to the next group.
		step.retryAt = memory.tryFailed(g.ID, now)
	case textResyncAnswered:
		memory.clear(g.ID)
		step.retryAt = now.Add(textResyncBackoff)
	case textResyncJoined, textResyncForgotten:
		memory.clear(g.ID)
	case textResyncSkipped, textResyncWaiting:
	}
	return step, err
}

// notTheGroups reports a try that ended for a reason that says nothing about the group: there was no gateway connection,
// or the pass was stopped, before its post went out or after. An upload whose answer the stop cut off stays staged, and
// the next pass resumes it. A rate refusal is not such a reason: the server refused the try.
func notTheGroups(ctx context.Context, err error) bool {
	return ctx.Err() != nil || errors.Is(err, context.Canceled) || errors.Is(err, client.ErrCooperativeStop) || errors.Is(err, client.ErrNoGateway)
}

// stepTextResync is the step itself, by the helper's state of g:
//   - ACTIVE: its sync was just answered E_PRUNED, which proves the leaf (C2). A new try;
//   - NEEDS_RESYNC: its open episode's upload was dropped, or no episode is open and one opens here. The leaf is
//     probed, then a new try;
//   - JOINING: an upload is staged. It is resumed (resumeTextResync).
func (r *MembershipReconciler) stepTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, m textResyncMarker, log *slog.Logger) (textResyncOutcome, error) {
	if g.State == 1 {
		return r.resumeTextResync(ctx, session, g, ch, policy, m, log)
	}
	if g.State == 3 {
		if held, probeErr := GroupLeafHeld(ctx, session, g.ID); probeErr != nil {
			return textResyncUnjudged, probeErr
		} else if !held {
			return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLeafGone, log)
		}
	}
	m, err := r.openTextResync(ctx, g, m)
	if err != nil {
		return textResyncUnjudged, err
	}
	return r.stageTextResync(ctx, session, g, ch, policy, m, true, log)
}

// resumeTextResync takes up the upload a JOINING row has staged: a lost reply is proven, or the same bytes are posted
// again. The hourly cap does not hold it: the server has not answered this upload yet.
func (r *MembershipReconciler) resumeTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, m textResyncMarker, log *slog.Logger) (textResyncOutcome, error) {
	if !m.open() {
		// JOINING with no resync in flight: the row is not one this Bot can resume. Forget it; the manager re-adds the Bot.
		return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLost, log)
	}
	op := textResyncOperation(r.binding.Installation, g.ID, m.Epoch, m.Try)
	intent, err := r.native.GroupIntentResult(ctx, op)
	if err != nil {
		return textResyncUnjudged, err
	}
	if intent != nil && (intent.Kind != 5 || intent.Group != g.ID) {
		return textResyncUnjudged, errors.New("text resync intent binding mismatch")
	}
	if !pendingJoin(intent, g.ID) || len(intent.Result) == 0 {
		return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLost, log)
	}
	joined, err := native.DecodeExternalJoin(intent.Result)
	if err != nil {
		return textResyncUnjudged, err
	}
	// A lost reply: the exact staged GroupInfo is now current, so the server took the upload.
	if current, readErr := session.GroupInfo(ctx, g.ID); readErr == nil && current.NextSequence > 0 && bytes.Equal(current.Info, joined.GroupInfo) {
		return r.finishTextResync(ctx, session, g, ch, op, current.NextSequence-1, log)
	}
	if held, probeErr := GroupLeafHeld(ctx, session, g.ID); probeErr != nil {
		return textResyncUnjudged, probeErr
	} else if !held {
		return r.refuseTextResync(ctx, g, op, errTextResyncLeafGone, log)
	}
	return r.postTextResync(ctx, session, g, ch, policy, m, op, joined, true, log)
}

// stillBotChannel re-reads the feed's Bot channels just before an upload is staged (C1).
func (r *MembershipReconciler) stillBotChannel(channel id.ID) bool {
	marked, linked, known, _ := r.botChannelSet()
	return linked && known && marked[channel]
}

// stageTextResync stages the external commit of try m from the server's current GroupInfo and tree, then posts it.
// restage is whether a stale-epoch answer to that post may still restage in this pass.
func (r *MembershipReconciler) stageTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, m textResyncMarker, restage bool, log *slog.Logger) (textResyncOutcome, error) {
	if !r.stillBotChannel(ch.ID) {
		return textResyncSkipped, nil // unmarked meanwhile: the next pass forgets the group
	}
	op := textResyncOperation(r.binding.Installation, g.ID, m.Epoch, m.Try)
	info, err := session.GroupInfo(ctx, g.ID)
	if err != nil {
		return r.stageRefused(ctx, g, err, log)
	}
	tree, err := session.GroupTree(ctx, g.ID)
	if err != nil {
		return r.stageRefused(ctx, g, err, log)
	}
	if info.Epoch != tree.Epoch || !bytes.Equal(info.TreeHash, tree.TreeHash) {
		return textResyncUnjudged, errors.New("text group snapshot changed during resync")
	}
	infoBody, err := cborx.Marshal([]any{info.Epoch, info.Info, info.TreeHash, info.NextSequence})
	if err != nil {
		return textResyncUnjudged, client.ErrProtocol
	}
	treeBody, err := cborx.Marshal([]any{tree.Epoch, tree.Tree, tree.TreeHash})
	if err != nil {
		return textResyncUnjudged, client.ErrProtocol
	}
	joined, err := r.native.ExternalJoin(ctx, op, g.ID, ch.ID, 0, policy, infoBody, treeBody)
	if err != nil {
		return textResyncUnjudged, fmt.Errorf("stage text resync: %w", err)
	}
	return r.postTextResync(ctx, session, g, ch, policy, m, op, joined, restage, log)
}

// stageRefused handles a failed read of the server's GroupInfo or tree before anything is staged.
func (r *MembershipReconciler) stageRefused(ctx context.Context, g native.GroupInfo, err error, log *slog.Logger) (textResyncOutcome, error) {
	var apiErr *client.APIError
	if errors.As(err, &apiErr) && apiErr.Outcome == client.OutcomeDefinitive && finalRefusal(apiErr) {
		return r.refuseTextResync(ctx, g, id.ID{}, err, log)
	}
	return textResyncUnjudged, err
}

// postTextResync posts the upload staged under op (try m) and settles its answer, as the file's header lists.
func (r *MembershipReconciler) postTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, m textResyncMarker, op id.ID, joined native.GroupExternalJoinResult, restage bool, log *slog.Logger) (textResyncOutcome, error) {
	accepted, err := session.Resync(ctx, g.ID, joined.Commit, joined.GroupInfo)
	if err == nil {
		return r.finishTextResync(ctx, session, g, ch, op, accepted.Sequence, log)
	}
	var apiErr *client.APIError
	if !errors.As(err, &apiErr) || apiErr.Outcome != client.OutcomeDefinitive {
		// The outcome is unknown: resolved only when the exact staged GroupInfo is now current. Otherwise the upload
		// stays staged, and a later pass proves it or posts it again under the same operation id.
		current, readErr := session.GroupInfo(ctx, g.ID)
		if readErr != nil || current.NextSequence == 0 || !bytes.Equal(current.Info, joined.GroupInfo) {
			return textResyncUnjudged, err
		}
		return r.finishTextResync(ctx, session, g, ch, op, current.NextSequence-1, log)
	}
	if finalRefusal(apiErr) {
		return r.refuseTextResync(ctx, g, op, err, log)
	}
	if transientRefusal(apiErr) {
		return textResyncUnjudged, err // not judged: the upload stays staged for a later pass
	}
	// The server answered and will not take this upload: drop it. The episode stays open and the answer starts the
	// hourly cap. A stale epoch (a member committed between the read and the post) restages on fresh state, in this
	// try: once in a pass, and only when no other answer of the last hour precedes it.
	now := r.nowSeconds()
	restage = restage && staleEpoch(apiErr) && !m.capped(now)
	if !restage && m.Refused+1 >= textResyncRefusalLimit {
		// The episode's last attempt was answered as the ones before it: the refusal is final, so the group is not
		// retried hourly without end (review m1). Its channel is reported for a re-add.
		return r.refuseTextResync(ctx, g, op, err, log)
	}
	if discardErr := r.native.DiscardGroup(ctx, op, g.ID); discardErr != nil {
		return textResyncUnjudged, errors.Join(err, fmt.Errorf("discard text resync: %w", discardErr))
	}
	m.At = now
	if restage {
		m.Try++
	} else {
		m.Refused++
	}
	m, saveErr := r.saveTextResync(ctx, g.ID, m)
	if saveErr != nil {
		return textResyncUnjudged, errors.Join(err, saveErr)
	}
	if !restage {
		return textResyncAnswered, err
	}
	return r.stageTextResync(ctx, session, g, ch, policy, m, false, log)
}

// finishTextResync records the accepted resync, closes its marker and rechecks the channel's access, as a Welcome's
// join does.
func (r *MembershipReconciler) finishTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, op id.ID, sequence uint64, log *slog.Logger) (textResyncOutcome, error) {
	if sequence == 0 || sequence > math.MaxInt64 {
		return textResyncUnjudged, errors.New("text resync returned an invalid sequence")
	}
	if err := r.native.GroupJoined(ctx, op, g.ID, sequence); err != nil {
		return textResyncUnjudged, fmt.Errorf("resolve text resync: %w", err)
	}
	// The resync landed. A marker that cannot be closed is reported, but only after the post-join checks (M4): the
	// group is joined either way, and a row the helper holds as ACTIVE has no resync in flight whatever its marker says.
	closeErr := r.closeTextResync(ctx, g.ID, r.nowSeconds())
	if err := r.revalidateChannelAccess(ctx, session, g.ID, ch.ID, 0); err != nil {
		if !errors.Is(err, ErrMembershipUnproven) {
			return textResyncJoined, errors.Join(err, closeErr)
		}
		return r.refuseTextResync(ctx, g, id.ID{}, err, log)
	}
	if !r.stillBotChannel(ch.ID) {
		return r.refuseTextResync(ctx, g, id.ID{}, ErrMembershipUnproven, log)
	}
	log.Info("bot text group resynced after prune")
	return textResyncJoined, closeErr
}

// refuseTextResync is C5: the upload staged under op (if any) is discarded, the group is forgotten and its marker is
// closed, so the next pass reports the channel for a re-add and a later Add's Welcome can join it.
func (r *MembershipReconciler) refuseTextResync(ctx context.Context, g native.GroupInfo, op id.ID, cause error, log *slog.Logger) (textResyncOutcome, error) {
	if !op.IsZero() {
		if err := r.native.DiscardGroup(ctx, op, g.ID); err != nil {
			return textResyncUnjudged, fmt.Errorf("discard refused text resync: %w", err)
		}
	}
	forgotten, err := r.forgetTextGroup(ctx, g.ID, r.nowSeconds())
	if !forgotten {
		return textResyncUnjudged, fmt.Errorf("forget refused text resync group: %w", err)
	}
	log.Warn("bot text group resync refused", "code", failureClass(cause))
	if err != nil {
		return textResyncForgotten, fmt.Errorf("close refused text resync marker: %w", err)
	}
	return textResyncForgotten, nil
}
