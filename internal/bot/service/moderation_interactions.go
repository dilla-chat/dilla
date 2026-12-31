package service

import (
	"context"
	"errors"
	"math"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/dilla-chat/dilla/internal/bot/moderation"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

const (
	moderationInteractionPageSize  = 8
	moderationInteractionDataLimit = 2400
	moderationInteractionCursorMax = 256
)

type moderationCaseListReader interface {
	List(context.Context, id.ID, []byte, uint64) ([]ModerationCase, []byte, error)
}

type moderationEvidenceListReader interface {
	List(context.Context, id.ID, []byte, uint64) ([]moderation.Evidence, []byte, error)
}

// AcceptedManualRemovalReceipt is returned only by the authenticated server
// lookup for an immutable, previously accepted moderator removal, of a message or of files of one.
type AcceptedManualRemovalReceipt struct {
	ActionID, CommunityID, GroupID, ActorUserID, ActorDeviceID id.ID
	TargetSequence, Revision                                   uint64
	AcceptedAt                                                 int64
}

type manualRemovalReceiptLookup interface {
	AcceptedManualRemoval(context.Context, id.ID, id.ID) (AcceptedManualRemovalReceipt, error)
}

// AcceptedManualWarningReceipt is the authoritative, persisted metadata for a
// human warning action. It contains no case text.
type AcceptedManualWarningReceipt struct {
	RequestID, ActionID, CommunityID id.ID
	ActorUserID, ActorDeviceID       id.ID
	TargetUserID                     id.ID
	Revision                         uint64
	AcceptedAt                       int64
}

type manualWarningReceiptLookup interface {
	AcceptedManualWarning(context.Context, id.ID, id.ID) (AcceptedManualWarningReceipt, error)
}

type manualEvidenceWriter interface {
	BoundTo(id.ID, id.ID) bool
	Save(context.Context, moderation.EvidenceInput) error
}

// ModerationInteractions exposes bounded, freshly authorized encrypted case
// pages through the typed interaction dispatcher.
type ModerationInteractions struct {
	Reader              moderationCaseListReader
	CommunityID         id.ID
	InstallationID      id.ID
	ManualRemovalLookup manualRemovalReceiptLookup
	// ManualFileRemovalLookup answers for removals of files, in the shape of a message removal's receipt.
	ManualFileRemovalLookup manualRemovalReceiptLookup
	ManualWarningLookup     manualWarningReceiptLookup
	EvidenceWriter          manualEvidenceWriter
	EvidenceReader          moderationEvidenceListReader
	// VoiceReader reads the voice cases (batch 4, operation 65).
	VoiceReader voiceCaseListReader
}

func (h ModerationInteractions) Handlers() map[protocol.Operation]InteractionHandlerSpec {
	return map[protocol.Operation]InteractionHandlerSpec{
		protocol.OpModerationCases:        {RecomputeOnReplay: true, Handle: h.listCases},
		protocol.OpModerationEvidence:     {RevisionInHandler: true, Handle: h.saveManualEvidence},
		protocol.OpModerationEvidenceList: {RecomputeOnReplay: true, Handle: h.listManualEvidence},
		protocol.OpModerationManual:       {RecomputeOnReplay: true, Handle: h.listManualCases},
		protocol.OpModerationVoice:        {RecomputeOnReplay: true, Handle: h.listVoiceCases},
	}
}

// listManualEvidence answers operation 64 (app operation 164). Shipped apps refuse the whole page on an action they do not
// know, so a removal of files is a `remove` here; operation 66 tells them apart.
func (h ModerationInteractions) listManualEvidence(ctx context.Context, actor InteractionActor, request protocol.Request) (InteractionResult, error) {
	return h.manualPage(ctx, actor, request, func(row moderation.Evidence, at uint64) []any {
		action := row.Action
		if action == moderation.ActionRemoveFile {
			action = moderation.ActionRemove
		}
		// The row keeps its excerpt element, empty: the shape every app decodes.
		return []any{row.ID, string(action), row.Reason, "", at}
	})
}

// listManualCases answers operation 66 (app operation 166): the cases of operation 64, each with the moderator and, for a
// removal, the group and the message's seq. A warning is about a person and has neither.
func (h ModerationInteractions) listManualCases(ctx context.Context, actor InteractionActor, request protocol.Request) (InteractionResult, error) {
	return h.manualPage(ctx, actor, request, func(row moderation.Evidence, at uint64) []any {
		var group, seq any
		if !row.GroupID.IsZero() {
			group, seq = row.GroupID, row.TargetSequence
		}
		return []any{row.ID, string(row.Action), row.Reason, at, row.ActorUserID, group, seq}
	})
}

// manualPage answers `[1, rows, cursor|null]`, at most one manual case, written by encode. The reader checks the actor's
// current view_audit_log before it reads anything; whoever lacks it gets the answer of every other failure.
//
//nolint:nilerr // Invalid client input intentionally maps to an unavailable protocol result.
func (h ModerationInteractions) manualPage(ctx context.Context, actor InteractionActor, request protocol.Request, encode func(moderation.Evidence, uint64) []any) (InteractionResult, error) {
	if ctx == nil || h.EvidenceReader == nil || h.CommunityID.IsZero() || h.InstallationID.IsZero() || request.CommunityID != h.CommunityID || actor.User.IsZero() || len(request.Args) != 1 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	after, ok := decodeEvidenceInteractionCursor(request.Args[0], h.CommunityID, h.InstallationID)
	if !ok {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	rows, next, err := h.EvidenceReader.List(ctx, actor.User, after, 1)
	if err != nil || len(rows) > 1 || len(next) > moderationCaseMaxCursor {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	page := make([]any, 0, len(rows))
	for _, row := range rows {
		createdAt := row.CreatedAt.Unix()
		if row.Rule != moderation.RuleManual || row.ID.IsZero() || !manualActionAllowed(row.Action) || createdAt <= 0 ||
			len(row.Reason) == 0 || len(row.Reason) > moderation.MaxEvidenceReasonBytes {
			return InteractionResult{Status: interactionStatusUnavailable}, nil
		}
		page = append(page, encode(row, uint64(createdAt)))
	}
	var cursor []byte
	if len(next) > 0 {
		cursor, ok = encodeEvidenceInteractionCursor(h.CommunityID, h.InstallationID, next)
		if !ok {
			return InteractionResult{Status: interactionStatusUnavailable}, nil
		}
	}
	data, err := cborx.Marshal([]any{uint64(1), page, cursor})
	if err != nil || len(data) > moderationInteractionDataLimit {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	return InteractionResult{Status: 0, Data: data}, nil
}

func encodeEvidenceInteractionCursor(community, installation id.ID, after []byte) ([]byte, bool) {
	if community.IsZero() || installation.IsZero() || len(after) == 0 || len(after) > moderationCaseMaxCursor {
		return nil, false
	}
	cursor, err := cborx.Marshal([]any{uint64(1), community[:], installation[:], after})
	return cursor, err == nil && len(cursor) <= moderationInteractionCursorMax
}

func decodeEvidenceInteractionCursor(value any, community, installation id.ID) ([]byte, bool) {
	if value == nil {
		return nil, true
	}
	cursor, ok := value.([]byte)
	if !ok || len(cursor) == 0 || len(cursor) > moderationInteractionCursorMax || cborx.CheckDeterministic(cursor) != nil {
		return nil, false
	}
	var fields []any
	if cborx.Unmarshal(cursor, &fields) != nil || len(fields) != 4 || fields[0] != uint64(1) {
		return nil, false
	}
	c, cok := fields[1].([]byte)
	i, iok := fields[2].([]byte)
	after, aok := fields[3].([]byte)
	if !cok || !iok || !aok || len(c) != len(community) || len(i) != len(installation) || len(after) == 0 || len(after) > moderationCaseMaxCursor {
		return nil, false
	}
	if string(c) != string(community[:]) || string(i) != string(installation[:]) {
		return nil, false
	}
	return append([]byte(nil), after...), true
}

// saveManualEvidence stores the reason of a removal, of a message or of files, or of a warning. An older app also sends
// an excerpt of the removed message: it is bounded as before and not stored. Any current member's request reaches it: the
// instance's receipt is the only authorization. It must name this community and exactly this user and device as the actor;
// without one nothing is stored, and the answer is the same whether or not a receipt names another actor.
//
//nolint:nilerr // Invalid client input intentionally maps to an unavailable protocol result.
func (h ModerationInteractions) saveManualEvidence(ctx context.Context, actor InteractionActor, request protocol.Request) (InteractionResult, error) {
	if ctx == nil || h.CommunityID.IsZero() || request.CommunityID != h.CommunityID || actor.User.IsZero() || actor.Device.IsZero() ||
		h.InstallationID.IsZero() || h.EvidenceWriter == nil ||
		!h.EvidenceWriter.BoundTo(h.InstallationID, h.CommunityID) ||
		request.Revision != nil && *request.Revision != 0 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	var requestID id.ID
	var reason, excerpt string
	if len(request.Args) != 3 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	requestID, _ = request.Args[0].(id.ID)
	reason, _ = request.Args[1].(string)
	excerpt, _ = request.Args[2].(string)
	ok := !requestID.IsZero()
	reasonOK, excerptOK := true, true
	if !ok || requestID.IsZero() || !reasonOK || !excerptOK || !utf8.ValidString(reason) || len(reason) == 0 || len(reason) > moderation.MaxEvidenceReasonBytes ||
		strings.TrimSpace(reason) == "" || !utf8.ValidString(excerpt) || len(excerpt) > moderation.ExcerptMaxBytes {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	var accepted []moderation.EvidenceInput
	if receipt, ok := h.acceptedRemoval(ctx, h.ManualRemovalLookup, actor, requestID); ok {
		accepted = append(accepted, removalEvidence(moderation.ActionRemove, requestID, receipt))
	}
	// Only a message's removal is kept under its request id. That id stands in the channel's feed, and a file removal or a
	// warning may have the same one: kept under the instance's action id, it cannot take the place of a colleague's reason.
	// Only an older app sends an excerpt, and only that of a removed message.
	if excerpt == "" {
		if receipt, ok := h.acceptedRemoval(ctx, h.ManualFileRemovalLookup, actor, requestID); ok {
			accepted = append(accepted, removalEvidence(moderation.ActionRemoveFile, receipt.ActionID, receipt))
		}
		if receipt, ok := h.acceptedWarning(ctx, actor, requestID); ok {
			accepted = append(accepted, moderation.EvidenceInput{
				OperationID: receipt.ActionID, EarlierOperationID: requestID, Action: moderation.ActionWarn, CreatedAt: time.Unix(receipt.AcceptedAt, 0).UTC(),
				AcceptedActionID: receipt.ActionID, AcceptedRevision: receipt.Revision,
				ActorUserID: receipt.ActorUserID, ActorDeviceID: receipt.ActorDeviceID, TargetUserID: receipt.TargetUserID,
			})
		}
	}
	// The wire tuple has no action label; only a single unambiguous accepted
	// action receipt may authorize storing the evidence.
	if len(accepted) != 1 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	evidence := accepted[0]
	evidence.Rule, evidence.Reason = moderation.RuleManual, reason
	if err := h.EvidenceWriter.Save(ctx, evidence); err != nil {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	return InteractionResult{Status: 0}, nil
}

// acceptedRemoval is lookup's receipt for the request, if it is one of actor's own in this community.
func (h ModerationInteractions) acceptedRemoval(ctx context.Context, lookup manualRemovalReceiptLookup, actor InteractionActor, requestID id.ID) (AcceptedManualRemovalReceipt, bool) {
	if lookup == nil {
		return AcceptedManualRemovalReceipt{}, false
	}
	receipt, err := lookup.AcceptedManualRemoval(ctx, h.InstallationID, requestID)
	return receipt, err == nil && !receipt.ActionID.IsZero() && receipt.CommunityID == h.CommunityID && !receipt.GroupID.IsZero() &&
		receipt.ActorUserID == actor.User && receipt.ActorDeviceID == actor.Device && receipt.TargetSequence > 0 && receipt.TargetSequence <= math.MaxInt64 &&
		acceptedByNow(receipt.Revision, receipt.AcceptedAt)
}

// acceptedWarning is acceptedRemoval for a warning.
func (h ModerationInteractions) acceptedWarning(ctx context.Context, actor InteractionActor, requestID id.ID) (AcceptedManualWarningReceipt, bool) {
	if h.ManualWarningLookup == nil {
		return AcceptedManualWarningReceipt{}, false
	}
	receipt, err := h.ManualWarningLookup.AcceptedManualWarning(ctx, h.InstallationID, requestID)
	return receipt, err == nil && receipt.RequestID == requestID && !receipt.ActionID.IsZero() && receipt.CommunityID == h.CommunityID &&
		receipt.ActorUserID == actor.User && receipt.ActorDeviceID == actor.Device && !receipt.TargetUserID.IsZero() &&
		acceptedByNow(receipt.Revision, receipt.AcceptedAt)
}

func acceptedByNow(revision uint64, at int64) bool {
	return revision > 0 && revision <= math.MaxInt64 && at > 0 && at <= time.Now().Add(5*time.Minute).Unix()
}

func removalEvidence(action moderation.Action, key id.ID, receipt AcceptedManualRemovalReceipt) moderation.EvidenceInput {
	return moderation.EvidenceInput{
		OperationID: key, Action: action, CreatedAt: time.Unix(receipt.AcceptedAt, 0).UTC(),
		AcceptedActionID: receipt.ActionID, AcceptedRevision: receipt.Revision,
		ActorUserID: receipt.ActorUserID, ActorDeviceID: receipt.ActorDeviceID,
		GroupID: receipt.GroupID, TargetSequence: receipt.TargetSequence,
	}
}

func (h ModerationInteractions) listCases(ctx context.Context, actor InteractionActor, request protocol.Request) (InteractionResult, error) {
	if h.Reader == nil || h.CommunityID.IsZero() || request.CommunityID != h.CommunityID || actor.User.IsZero() {
		return InteractionResult{}, errors.New("missing moderation interaction authority or context")
	}
	if len(request.Args) != 1 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	after, ok := decodeModerationInteractionCursor(request.Args[0], h.CommunityID)
	if !ok {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	rows, next, err := h.Reader.List(ctx, actor.User, after, moderationInteractionPageSize)
	if err != nil {
		return InteractionResult{}, err
	}
	if len(next) > moderationCaseMaxCursor {
		return InteractionResult{}, ErrModerationCaseState
	}
	page := make([]any, 0, len(rows))
	var data []byte
	for i, row := range rows {
		receivedAt := row.ReceivedAt.Unix()
		if row.SourceRevision > math.MaxInt64 || receivedAt <= 0 || !moderationActionAllowed(row.Action) {
			return InteractionResult{}, ErrModerationCaseState
		}
		candidate := append(page, []any{row.Community, row.Group, row.Channel, row.Actor, row.Message,
			row.SourceRevision, row.Reason(), string(row.Action), "", uint64(receivedAt)})
		cursorAfter := next
		if i < len(rows)-1 {
			cursorAfter = moderationCaseKey(row.Message, row.SourceRevision)
		}
		var cursorToken []byte
		if len(cursorAfter) > 0 {
			cursorToken, ok = encodeModerationInteractionCursor(h.CommunityID, cursorAfter)
			if !ok {
				return InteractionResult{}, ErrModerationCaseState
			}
		}
		encoded, marshalErr := cborx.Marshal([]any{uint64(1), candidate, cursorToken})
		if marshalErr != nil {
			return InteractionResult{}, marshalErr
		}
		if len(encoded) > moderationInteractionDataLimit {
			if len(page) == 0 {
				return InteractionResult{}, ErrModerationCaseState
			}
			break
		}
		page, data = candidate, encoded
	}
	if data == nil {
		var cursorToken []byte
		if len(next) > 0 {
			cursorToken, ok = encodeModerationInteractionCursor(h.CommunityID, next)
			if !ok {
				return InteractionResult{}, ErrModerationCaseState
			}
		}
		data, err = cborx.Marshal([]any{uint64(1), []any{}, cursorToken})
		if err != nil {
			return InteractionResult{}, err
		}
	}
	return InteractionResult{Status: 0, Data: data}, nil
}

func encodeModerationInteractionCursor(community id.ID, after []byte) ([]byte, bool) {
	if community.IsZero() || len(after) == 0 || len(after) > moderationCaseMaxCursor {
		return nil, false
	}
	cursor, err := cborx.Marshal([]any{uint64(1), community[:], after})
	return cursor, err == nil && len(cursor) <= moderationInteractionCursorMax
}

func decodeModerationInteractionCursor(value any, community id.ID) ([]byte, bool) {
	if value == nil {
		return nil, true
	}
	cursor, ok := value.([]byte)
	if !ok || len(cursor) == 0 || len(cursor) > moderationInteractionCursorMax || cborx.CheckDeterministic(cursor) != nil {
		return nil, false
	}
	var fields []any
	if cborx.Unmarshal(cursor, &fields) != nil || len(fields) != 3 || fields[0] != uint64(1) {
		return nil, false
	}
	boundCommunityBytes, communityOK := fields[1].([]byte)
	after, afterOK := fields[2].([]byte)
	if !communityOK || len(boundCommunityBytes) != len(community) || !afterOK || len(after) == 0 || len(after) > moderationCaseMaxCursor {
		return nil, false
	}
	var boundCommunity id.ID
	copy(boundCommunity[:], boundCommunityBytes)
	if boundCommunity != community {
		return nil, false
	}
	return append([]byte(nil), after...), true
}

// manualActionAllowed is what a moderator's own case can be, as moderationActionAllowed is for the automatic ones.
func manualActionAllowed(action moderation.Action) bool {
	return action == moderation.ActionRemove || action == moderation.ActionRemoveFile || action == moderation.ActionWarn
}

func moderationActionAllowed(action moderation.Action) bool {
	return action == moderation.ActionLog || action == moderation.ActionRemove || action == moderation.ActionWarn || action == moderation.ActionTimeout
}
