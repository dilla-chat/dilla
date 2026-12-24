package service

// Task 11 (winter follow-ups, Jonas 2026-12-24 "Self-resync"): a Bot whose Bot channel group is pruned past its read
// cursor (410 E_PRUNED) rejoins at the current epoch through the DS own-leaf resync (POST /v1/groups/{id}/resync), an
// external commit that replaces its own leaf. It gives the Bot the new epoch's secrets only, never a pruned epoch's, and
// nothing its existing leaf does not already grant (design: .superpowers/sdd/2026-12-24-winter-followups/
// task-11-resync-design.md). A Bot channel group the helper holds as NEEDS_RESYNC recovers the same way. A resync runs
// only while all of these hold:
//   - C1: on the same pass the channel is a Bot channel (the feed's snapshot known and the channel marked) and its text
//     group is this group;
//   - C2: the server still counts the Bot's leaf: an E_PRUNED answers only a member's read; every other try first probes
//     the leaf (GroupLeafHeld), and a leaf that is gone forgets the group;
//   - C3: one episode per (group, local epoch it opened at), kept in a persisted marker written before anything is
//     staged; the operation id is derived from it, so a lost reply resumes the same staged upload;
//   - C4: at most one answered try per group per hour (a stale answer's one restage belongs to its try), and one try
//     per pass across all groups;
//   - C5: a final refusal discards the staged upload and forgets the group; the next pass reports the channel in
//     needsReAdd, so the manager sees "Add the Bot again".
//
// The marker's life (review fix round 1, I3). It is open from the save that precedes a try's staging until its episode
// ends, and a resync is in flight only while its marker is open (textResyncMarker.open, the one place that decides).
// closeTextResync, the one place that closes it, runs when:
//   - the resync lands;
//   - the resync is refused;
//   - a Welcome joins the group;
//   - the group is forgotten for any other reason (forgetTextGroup).
//
// A closed marker keeps two things for the group's next episode: the upload counter, so no operation id is used
// twice, and the time of the last answer, for the hourly cap.
//
// How a post's answer is settled (postTextResync):
//   - accepted: the helper joins the new epoch and the marker is closed;
//   - a final refusal (C5): discard, forget, close;
//   - a transient one (busy, unavailable, a 5xx, a rate refusal, a timeout or any other unknown outcome): the server
//     did not judge the upload. It stays staged, and the next pass, on the pass's own back-off, posts the same bytes
//     again. Such a try does not count for the hourly cap;
//   - any other answer (a stale epoch, or a refusal this Bot does not know): the upload is dropped, the episode stays
//     open and the answer starts the hourly cap. A stale epoch first restages once on fresh state.
//
// While a group waits, for the cap or for the pass's one try, the pass still reports the group's failure, so the
// installation's health is not green and the group is never held and silent.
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
	"math"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

const (
	// textResyncPrefix keys one group's resync marker in membershipStateArea: [1, epoch, answered at, spent, try].
	textResyncPrefix = "dilla.bot.membership.resync."
	// textResyncBackoff is the hourly cap (C4): once the server has answered a try, the group's next try waits this long.
	textResyncBackoff = time.Hour
)

// errTextResyncLost is a JOINING text row with no staged upload of an open episode: there is nothing to resume.
var errTextResyncLost = errors.New("text group resync intent missing")

// errTextResyncLeafGone is a leaf probe that found the Bot's leaf gone (C2).
var errTextResyncLeafGone = errors.New("text group resync leaf gone")

// errTextResyncStaged is the failure a pass reports for a group whose staged resync waits for the next pass's try.
var errTextResyncStaged = errors.New("text group resync staged, not yet accepted")

// textResyncMarker is one group's resync episode:
//   - Epoch: the local epoch the episode opened at (its key, part of the operation id);
//   - At: when the server last answered a try, in unix seconds (0: never). It is the hourly cap's clock;
//   - Spent: 0 while the episode is open, 1 once it is closed;
//   - Try: the number of the group's last staged upload (part of the operation id). It only grows, across episodes
//     too, so no operation id is used twice.
type textResyncMarker struct {
	Epoch, At, Spent, Try uint64
	rev                   uint64
	present               bool
}

// open is the one place that decides whether a resync is in flight: the group has a marker and it is not spent.
func (m textResyncMarker) open() bool { return m.present && m.Spent == 0 }

// capped reports whether the hourly cap (C4) holds the group's next try at now. It counts from the last try the server
// answered, never from one it did not answer. A time in the future is a wrong clock's, not a back-off: it holds
// nothing (M3).
func (m textResyncMarker) capped(now uint64) bool {
	return m.present && m.At != 0 && m.At <= now && now-m.At < uint64(textResyncBackoff/time.Second)
}

type textResyncOutcome uint8

const (
	// textResyncSkipped: nothing was tried and nothing waits (C1 no longer holds, or the step itself failed).
	textResyncSkipped textResyncOutcome = iota
	// textResyncWaiting: nothing was tried: the hourly cap holds the group's next try. The pass reports the group's
	// failure meanwhile.
	textResyncWaiting
	// textResyncJoined: the resync landed; the next sync reads from the new epoch.
	textResyncJoined
	// textResyncForgotten: refused; the group is forgotten and the channel is reported for a re-add on the next pass.
	textResyncForgotten
	// textResyncTried: a try was made and did not finish.
	textResyncTried
)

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

// nowSeconds is the resync's clock in whole unix seconds, clamped: a clock before 1970 reads as 0, never as the value
// above MaxInt64 that a plain conversion would write into the marker (review I1).
func (r *MembershipReconciler) nowSeconds() uint64 {
	now := time.Now()
	if r.now != nil {
		now = r.now()
	}
	seconds, _ := checkedUint64(now.Unix()) // 0 when negative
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
	if cborx.Unmarshal(v.Value, &a) != nil || len(a) != 5 || a[0] != uint64(1) {
		return textResyncMarker{}, errors.New("invalid text resync marker")
	}
	fields := []*uint64{&m.Epoch, &m.At, &m.Spent, &m.Try}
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
	value, err := cborx.Marshal([]any{uint64(1), m.Epoch, m.At, m.Spent, m.Try})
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
// was dropped (the row is NEEDS_RESYNC) goes on under its own epoch; any other try opens an episode at the row's epoch.
func (r *MembershipReconciler) openTextResync(ctx context.Context, g native.GroupInfo, m textResyncMarker) (textResyncMarker, error) {
	next := textResyncMarker{Epoch: g.Epoch, At: m.At, rev: m.rev}
	if m.present {
		next.Try = m.Try + 1
	}
	if m.open() && g.State == 3 {
		next.Epoch = m.Epoch
	}
	return r.saveTextResync(ctx, g.ID, next)
}

// closeTextResync is the one place a resync marker is closed (see the marker's life above). answered, when not 0, is
// when the server answered the try that ends the episode; it starts the hourly cap. A group with no open marker is
// left as it is.
func (r *MembershipReconciler) closeTextResync(ctx context.Context, group id.ID, answered uint64) error {
	m, err := r.loadTextResync(ctx, group)
	if err != nil || !m.open() {
		return err
	}
	m.Spent = 1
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

// yieldTextResyncToWelcome makes way for a kept Welcome to text group g, which the helper holds as JOINING: the
// Welcome replaces the resync in flight (review I2). The core refuses a Welcome for a row it holds as JOINING, and the
// server serves the Welcome again until it is applied, so that refusal would fail this pass and every later one. So,
// before the Welcome is applied, the staged upload is discarded, which leaves the row NEEDS_RESYNC (a Welcome joins
// that), and the marker is closed. A JOINING row with no staged upload of an open episode has nothing to discard: it
// is forgotten instead, and a Welcome joins a forgotten row too.
func (r *MembershipReconciler) yieldTextResyncToWelcome(ctx context.Context, g native.GroupInfo) error {
	m, err := r.loadTextResync(ctx, g.ID)
	if err != nil {
		return err
	}
	staged := false
	op := textResyncOperation(r.binding.Installation, g.ID, m.Epoch, m.Try)
	if m.open() {
		intent, readErr := r.native.GroupIntentResult(ctx, op)
		if readErr != nil {
			return readErr
		}
		staged = pendingJoin(intent, g.ID)
	}
	if !staged {
		_, err = r.forgetTextGroup(ctx, g.ID, 0)
		return err
	}
	if err = r.native.DiscardGroup(ctx, op, g.ID); err != nil {
		return fmt.Errorf("discard text resync for a welcome: %w", err)
	}
	return r.closeTextResync(ctx, g.ID, 0)
}

func isPruned(err error) bool {
	var apiErr *client.APIError
	return errors.As(err, &apiErr) && apiErr.Status == 410 && apiErr.Code == "E_PRUNED"
}

// resyncCode is the fixed code a refusal is logged with.
func resyncCode(err error) string {
	var apiErr *client.APIError
	if errors.As(err, &apiErr) && apiErr.Code != "" {
		return apiErr.Code
	}
	switch {
	case errors.Is(err, errTextResyncLost):
		return "intent_missing"
	case errors.Is(err, errTextResyncLeafGone):
		return "leaf_gone"
	case errors.Is(err, ErrMembershipUnproven):
		return "unproven"
	}
	return helper.Class(err)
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

// resyncPrunedTextGroup runs one step of g's resync. The caller has checked C1 on this pass (ch is a Bot channel and
// its text group is g). By the helper's state of g:
//   - ACTIVE: its sync was just answered E_PRUNED, which proves the leaf (C2). A new try, unless the hourly cap holds it;
//   - NEEDS_RESYNC: its open episode's upload was dropped, or no episode is open and one opens here. The leaf is
//     probed, then a new try, unless the hourly cap holds it;
//   - JOINING: an upload is staged. It is resumed (resumeTextResync).
func (r *MembershipReconciler) resyncPrunedTextGroup(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, log *slog.Logger) (textResyncOutcome, error) {
	if !r.ownTextRow(g) || ch.TextGroupID == nil || *ch.TextGroupID != g.ID {
		return textResyncSkipped, ErrMembershipUnproven
	}
	m, err := r.loadTextResync(ctx, g.ID)
	if err != nil {
		return textResyncSkipped, err
	}
	if g.State == 1 {
		return r.resumeTextResync(ctx, session, g, ch, policy, m, log)
	}
	if g.State != 2 && g.State != 3 {
		return textResyncSkipped, nil
	}
	if m.capped(r.nowSeconds()) {
		return textResyncWaiting, nil
	}
	if g.State == 3 {
		if held, probeErr := GroupLeafHeld(ctx, session, g.ID); probeErr != nil {
			return textResyncSkipped, probeErr
		} else if !held {
			return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLeafGone, log)
		}
	}
	if m, err = r.openTextResync(ctx, g, m); err != nil {
		return textResyncSkipped, err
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
		return textResyncSkipped, err
	}
	if intent != nil && (intent.Kind != 5 || intent.Group != g.ID) {
		return textResyncSkipped, errors.New("text resync intent binding mismatch")
	}
	if !pendingJoin(intent, g.ID) || len(intent.Result) == 0 {
		return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLost, log)
	}
	joined, err := native.DecodeExternalJoin(intent.Result)
	if err != nil {
		return textResyncSkipped, err
	}
	// A lost reply: the exact staged GroupInfo is now current, so the server took the upload.
	if current, readErr := session.GroupInfo(ctx, g.ID); readErr == nil && current.NextSequence > 0 && bytes.Equal(current.Info, joined.GroupInfo) {
		return r.finishTextResync(ctx, session, g, ch, op, current.NextSequence-1, log)
	}
	if held, probeErr := GroupLeafHeld(ctx, session, g.ID); probeErr != nil {
		return textResyncSkipped, probeErr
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
		return textResyncTried, errors.New("text group snapshot changed during resync")
	}
	infoBody, err := cborx.Marshal([]any{info.Epoch, info.Info, info.TreeHash, info.NextSequence})
	if err != nil {
		return textResyncTried, client.ErrProtocol
	}
	treeBody, err := cborx.Marshal([]any{tree.Epoch, tree.Tree, tree.TreeHash})
	if err != nil {
		return textResyncTried, client.ErrProtocol
	}
	joined, err := r.native.ExternalJoin(ctx, op, g.ID, ch.ID, 0, policy, infoBody, treeBody)
	if err != nil {
		return textResyncTried, fmt.Errorf("stage text resync: %w", err)
	}
	return r.postTextResync(ctx, session, g, ch, policy, m, op, joined, restage, log)
}

// stageRefused handles a failed read of the server's GroupInfo or tree before anything is staged.
func (r *MembershipReconciler) stageRefused(ctx context.Context, g native.GroupInfo, err error, log *slog.Logger) (textResyncOutcome, error) {
	var apiErr *client.APIError
	if errors.As(err, &apiErr) && apiErr.Outcome == client.OutcomeDefinitive && finalRefusal(apiErr) {
		return r.refuseTextResync(ctx, g, id.ID{}, err, log)
	}
	return textResyncTried, err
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
		// stays staged, and the next pass proves it or posts it again under the same operation id.
		current, readErr := session.GroupInfo(ctx, g.ID)
		if readErr != nil || current.NextSequence == 0 || !bytes.Equal(current.Info, joined.GroupInfo) {
			return textResyncTried, err
		}
		return r.finishTextResync(ctx, session, g, ch, op, current.NextSequence-1, log)
	}
	if finalRefusal(apiErr) {
		return r.refuseTextResync(ctx, g, op, err, log)
	}
	if transientRefusal(apiErr) {
		return textResyncTried, err // not judged: the upload stays staged for the next pass
	}
	// The server answered and will not take this upload: drop it. The episode stays open and the answer starts the
	// hourly cap. A stale epoch (a member committed between the read and the post) restages on fresh state, in this
	// try: once in a pass, and only when no other answer of the last hour precedes it.
	now := r.nowSeconds()
	restage = restage && staleEpoch(apiErr) && !m.capped(now)
	if discardErr := r.native.DiscardGroup(ctx, op, g.ID); discardErr != nil {
		return textResyncTried, errors.Join(err, fmt.Errorf("discard text resync: %w", discardErr))
	}
	m.At = now
	if restage {
		m.Try++
	}
	m, saveErr := r.saveTextResync(ctx, g.ID, m)
	if saveErr != nil {
		return textResyncTried, errors.Join(err, saveErr)
	}
	if !restage {
		return textResyncTried, err
	}
	return r.stageTextResync(ctx, session, g, ch, policy, m, false, log)
}

// finishTextResync records the accepted resync, closes its marker and rechecks the channel's access, as a Welcome's
// join does.
func (r *MembershipReconciler) finishTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, op id.ID, sequence uint64, log *slog.Logger) (textResyncOutcome, error) {
	if sequence == 0 || sequence > math.MaxInt64 {
		return textResyncTried, errors.New("text resync returned an invalid sequence")
	}
	if err := r.native.GroupJoined(ctx, op, g.ID, sequence); err != nil {
		return textResyncTried, fmt.Errorf("resolve text resync: %w", err)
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
			return textResyncTried, fmt.Errorf("discard refused text resync: %w", err)
		}
	}
	forgotten, err := r.forgetTextGroup(ctx, g.ID, r.nowSeconds())
	if !forgotten {
		return textResyncTried, fmt.Errorf("forget refused text resync group: %w", err)
	}
	log.Warn("bot text group resync refused", "code", resyncCode(cause))
	if err != nil {
		return textResyncForgotten, fmt.Errorf("close refused text resync marker: %w", err)
	}
	return textResyncForgotten, nil
}
