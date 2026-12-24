package service

// Task 11 (winter follow-ups, Jonas 2026-12-24 "Self-resync"): a Bot whose Bot channel group is pruned past its read
// cursor (410 E_PRUNED) rejoins at the current epoch through the DS own-leaf resync (POST /v1/groups/{id}/resync), an
// external commit that replaces its own leaf. It gives the Bot the new epoch's secrets only, never a pruned epoch's, and
// nothing its existing leaf does not already grant (design: .superpowers/sdd/2026-12-24-winter-followups/
// task-11-resync-design.md). It runs only while all of these hold:
//   - C1: on the same pass the channel is a Bot channel (the feed's snapshot known and the channel marked) and its text
//     group is this group;
//   - C2: the server still counts the Bot's leaf: an E_PRUNED answers only a member's read; a later try first probes it
//     again, and a server read of 404 forgets the group;
//   - C3: one episode per (group, local epoch before the resync), kept in a persisted marker written before anything is
//     staged; the operation id is derived from it, so a lost reply resumes the same staged upload;
//   - C4: at most one try per group per hour, and one per pass across all groups;
//   - C5: a definitive refusal discards the staged upload and forgets the group; the next pass reports the channel in
//     needsReAdd, so the manager sees "Add the Bot again".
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
	// textResyncPrefix keys one group's resync marker in membershipStateArea: [1, epoch, unix seconds, spent, try].
	textResyncPrefix = "dilla.bot.membership.resync."
	// textResyncBackoff spaces two tries for one group.
	textResyncBackoff = time.Hour
)

// errTextResyncSpent is a second E_PRUNED at the local epoch of a resync that already landed: it did not help, so the
// Bot does not try again and falls back to being re-added.
var errTextResyncSpent = errors.New("text group resync episode already spent")

// errTextResyncLost is a JOINING resync row whose staged upload the Bot cannot find.
var errTextResyncLost = errors.New("text group resync intent missing")

// textResyncMarker is one group's resync episode: the local epoch before the resync (the episode's key), when the last
// try started, whether a resync of this episode landed, and the try number (part of the operation id).
type textResyncMarker struct {
	Epoch, At, Spent, Try uint64
	rev                   uint64
	present               bool
}

type textResyncOutcome uint8

const (
	// textResyncSkipped: nothing was tried (no episode in flight, backed off, or C1 no longer holds).
	textResyncSkipped textResyncOutcome = iota
	// textResyncJoined: the resync landed; the next sync reads from the new epoch.
	textResyncJoined
	// textResyncForgotten: refused; the group is forgotten and the channel is reported for a re-add on the next pass.
	textResyncForgotten
	// textResyncTried: a try was made and did not finish; it is retried after the back-off.
	textResyncTried
)

func textResyncKey(group id.ID) []byte {
	return []byte(textResyncPrefix + hex.EncodeToString(group[:]))
}

// textResyncOperation is the episode's deterministic operation id: sha256("dilla.bot.text-resync.v1\0" ‖ installation ‖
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

func (r *MembershipReconciler) clock() time.Time {
	if r.now != nil {
		return r.now()
	}
	return time.Now()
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

// resyncInFlight reports whether a text group the helper holds as JOINING or NEEDS_RESYNC is in a resync episode: it is
// held, not a channel that needs the Bot re-added.
func (r *MembershipReconciler) resyncInFlight(ctx context.Context, g native.GroupInfo) (bool, error) {
	if g.Kind != 0 || (g.State != 1 && g.State != 3) || g.Community == nil || *g.Community != r.binding.Community {
		return false, nil
	}
	m, err := r.loadTextResync(ctx, g.ID)
	return m.present, err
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
	case errors.Is(err, errTextResyncSpent):
		return "episode_spent"
	case errors.Is(err, errTextResyncLost):
		return "intent_missing"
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

func staleEpoch(apiErr *client.APIError) bool {
	return apiErr.Code == "E_COMMIT_INVALID" && apiErr.Rule == "epoch"
}

// resyncPrunedTextGroup runs one step of g's resync episode. The caller has checked C1 on this pass (ch is a Bot channel
// and its text group is g). g in state 2 is the trigger (its sync was just answered E_PRUNED); g in state 1 or 3 is an
// episode in flight (a staged upload, or one discarded by a transient refusal).
func (r *MembershipReconciler) resyncPrunedTextGroup(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, log *slog.Logger) (textResyncOutcome, error) {
	if g.Kind != 0 || g.Community == nil || *g.Community != r.binding.Community || ch.TextGroupID == nil || *ch.TextGroupID != g.ID {
		return textResyncSkipped, ErrMembershipUnproven
	}
	m, err := r.loadTextResync(ctx, g.ID)
	if err != nil {
		return textResyncSkipped, err
	}
	now := r.clock()
	backedOff := m.present && now.Unix() >= 0 && uint64(now.Unix()) < m.At+uint64(textResyncBackoff/time.Second)
	switch g.State {
	case 2:
		if m.present && m.Epoch == g.Epoch && m.Spent == 1 {
			return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncSpent, log)
		}
		if backedOff {
			return textResyncSkipped, nil
		}
		next := textResyncMarker{Epoch: g.Epoch, At: uint64(now.Unix()), rev: m.rev}
		if m.present && m.Epoch == g.Epoch {
			next.Try = m.Try + 1
		}
		if m, err = r.saveTextResync(ctx, g.ID, next); err != nil {
			return textResyncSkipped, err
		}
		return r.stageTextResync(ctx, session, g, ch, policy, m, true, log)
	case 1, 3:
		if !m.present {
			return textResyncSkipped, nil
		}
	default:
		return textResyncSkipped, nil
	}
	op := textResyncOperation(r.binding.Installation, g.ID, m.Epoch, m.Try)
	intent, err := r.native.GroupIntentResult(ctx, op)
	if err != nil {
		return textResyncSkipped, err
	}
	if intent != nil && (intent.Kind != 5 || intent.Group != g.ID) {
		return textResyncSkipped, errors.New("text resync intent binding mismatch")
	}
	staged := intent != nil && intent.State == 0 && len(intent.Result) > 0
	if g.State == 1 && !staged {
		// JOINING with no staged upload of this episode: nothing to resume. Forget it; the manager re-adds the Bot.
		return r.refuseTextResync(ctx, g, id.ID{}, errTextResyncLost, log)
	}
	if staged {
		joined, decodeErr := decodeTextExternalJoin(intent.Result)
		if decodeErr != nil {
			return textResyncSkipped, decodeErr
		}
		// A lost reply: the exact staged GroupInfo is now current, so the server took the upload.
		if current, readErr := session.GroupInfo(ctx, g.ID); readErr == nil && current.NextSequence > 0 && bytes.Equal(current.Info, joined.GroupInfo) {
			return r.finishTextResync(ctx, session, g, ch, m, op, current.NextSequence-1, log)
		}
		if backedOff {
			return textResyncSkipped, nil
		}
		if gone, probeErr := r.leafGone(ctx, session, g.ID); probeErr != nil {
			return textResyncSkipped, probeErr
		} else if gone {
			return r.refuseTextResync(ctx, g, op, &client.APIError{Status: 404, Code: "E_NOT_FOUND", Outcome: client.OutcomeDefinitive}, log)
		}
		m.At = uint64(now.Unix())
		if m, err = r.saveTextResync(ctx, g.ID, m); err != nil {
			return textResyncSkipped, err
		}
		return r.postTextResync(ctx, session, g, ch, policy, m, op, joined, true, log)
	}
	// NEEDS_RESYNC: the last try's upload was discarded after a transient refusal. A new try after the back-off.
	if backedOff {
		return textResyncSkipped, nil
	}
	if gone, probeErr := r.leafGone(ctx, session, g.ID); probeErr != nil {
		return textResyncSkipped, probeErr
	} else if gone {
		return r.refuseTextResync(ctx, g, id.ID{}, &client.APIError{Status: 404, Code: "E_NOT_FOUND", Outcome: client.OutcomeDefinitive}, log)
	}
	m.Try++
	m.At = uint64(now.Unix())
	if m, err = r.saveTextResync(ctx, g.ID, m); err != nil {
		return textResyncSkipped, err
	}
	return r.stageTextResync(ctx, session, g, ch, policy, m, true, log)
}

// leafGone probes the server's membership (C2) for a try that no fresh E_PRUNED proves: a member's read is served or
// pruned; a 404 means the Bot holds no leaf.
func (r *MembershipReconciler) leafGone(ctx context.Context, session membershipSession, group id.ID) (bool, error) {
	_, err := session.GroupPage(ctx, group, "handshakes", 1, 1)
	if err == nil || isPruned(err) {
		return false, nil
	}
	var apiErr *client.APIError
	if errors.As(err, &apiErr) && apiErr.Status == 404 {
		return true, nil
	}
	return false, err
}

// stillBotChannel re-reads the feed's Bot channels just before an upload is staged (C1).
func (r *MembershipReconciler) stillBotChannel(channel id.ID) bool {
	marked, linked, known, _ := r.botChannelSet()
	return linked && known && marked[channel]
}

// stageTextResync stages the external commit from the server's current GroupInfo and tree, then posts it.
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

// postTextResync posts the staged upload and settles its answer.
func (r *MembershipReconciler) postTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, policy uint64, m textResyncMarker, op id.ID, joined native.GroupExternalJoinResult, restage bool, log *slog.Logger) (textResyncOutcome, error) {
	accepted, err := session.Resync(ctx, g.ID, joined.Commit, joined.GroupInfo)
	if err != nil {
		var apiErr *client.APIError
		if errors.As(err, &apiErr) && apiErr.Outcome == client.OutcomeDefinitive {
			if finalRefusal(apiErr) {
				return r.refuseTextResync(ctx, g, op, err, log)
			}
			// Not stored: drop the upload. The row is NEEDS_RESYNC until the next try.
			if discardErr := r.native.DiscardGroup(ctx, op, g.ID); discardErr != nil {
				return textResyncTried, errors.Join(err, fmt.Errorf("discard text resync: %w", discardErr))
			}
			if staleEpoch(apiErr) && restage {
				// A member committed between the read and the post: restage once on fresh state, in this try.
				m.Try++
				if m, err = r.saveTextResync(ctx, g.ID, m); err != nil {
					return textResyncTried, err
				}
				return r.stageTextResync(ctx, session, g, ch, policy, m, false, log)
			}
			return textResyncTried, err
		}
		// The outcome is unknown: resolved only when the exact staged GroupInfo is now current. Otherwise the upload
		// stays staged and a later pass resumes it under the same operation id.
		current, readErr := session.GroupInfo(ctx, g.ID)
		if readErr != nil || current.NextSequence == 0 || !bytes.Equal(current.Info, joined.GroupInfo) {
			return textResyncTried, err
		}
		accepted.Sequence = current.NextSequence - 1
	}
	return r.finishTextResync(ctx, session, g, ch, m, op, accepted.Sequence, log)
}

// finishTextResync records the accepted resync and rechecks the channel's access, as a Welcome's join does.
func (r *MembershipReconciler) finishTextResync(ctx context.Context, session membershipSession, g native.GroupInfo, ch client.Channel, m textResyncMarker, op id.ID, sequence uint64, log *slog.Logger) (textResyncOutcome, error) {
	if sequence == 0 || sequence > math.MaxInt64 {
		return textResyncTried, errors.New("text resync returned an invalid sequence")
	}
	if err := r.native.GroupJoined(ctx, op, g.ID, sequence); err != nil {
		return textResyncTried, fmt.Errorf("resolve text resync: %w", err)
	}
	m.Spent = 1
	if _, err := r.saveTextResync(ctx, g.ID, m); err != nil {
		return textResyncJoined, err
	}
	if err := r.revalidateChannelAccess(ctx, session, g.ID, ch.ID, 0); err != nil {
		if !errors.Is(err, ErrMembershipUnproven) {
			return textResyncJoined, err
		}
		return r.refuseTextResync(ctx, g, id.ID{}, err, log)
	}
	if !r.stillBotChannel(ch.ID) {
		return r.refuseTextResync(ctx, g, id.ID{}, ErrMembershipUnproven, log)
	}
	log.Info("bot text group resynced after prune")
	return textResyncJoined, nil
}

// refuseTextResync is C5: the staged upload (if any) is discarded and the group forgotten, so the next pass reports the
// channel for a re-add and a later Add's Welcome can join it.
func (r *MembershipReconciler) refuseTextResync(ctx context.Context, g native.GroupInfo, op id.ID, cause error, log *slog.Logger) (textResyncOutcome, error) {
	if !op.IsZero() {
		if err := r.native.DiscardGroup(ctx, op, g.ID); err != nil {
			return textResyncTried, fmt.Errorf("discard refused text resync: %w", err)
		}
	}
	if err := r.native.GroupForget(ctx, g.ID); err != nil {
		return textResyncTried, fmt.Errorf("forget refused text resync group: %w", err)
	}
	log.Warn("bot text group resync refused", "code", resyncCode(cause))
	return textResyncForgotten, nil
}

func decodeTextExternalJoin(body []byte) (native.GroupExternalJoinResult, error) {
	var row []any
	if len(body) == 0 || cborx.Unmarshal(body, &row) != nil || len(row) != 2 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	commit, ok := row[0].([]byte)
	if !ok || len(commit) == 0 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	info, ok := row[1].([]byte)
	if !ok || len(info) == 0 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	return native.GroupExternalJoinResult{Commit: append([]byte(nil), commit...), GroupInfo: append([]byte(nil), info...)}, nil
}
