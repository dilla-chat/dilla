package service

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/moderation"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

var errNoReceipt = errors.New("not found")

// fileReceipt is the instance's receipt for a removal of files. Its action id is not the message removal's.
func fileReceipt(actor InteractionActor) AcceptedManualRemovalReceipt {
	receipt := evidenceRemovalReceipt(actor.User, actor.Device)
	receipt.ActionID, receipt.TargetSequence = interactionID(45), 46
	return receipt
}

// fileEvidence is manualEvidence with one accepted removal of files in place of the message removal.
func fileEvidence(t *testing.T) (ModerationInteractions, *moderationCaseNativeFake, InteractionActor) {
	t.Helper()
	h, state, actor := manualEvidence(t)
	h.ManualRemovalLookup = &manualRemovalLookupFake{err: errNoReceipt}
	h.ManualFileRemovalLookup = &manualRemovalLookupFake{receipt: fileReceipt(actor)}
	return h, state, actor
}

func TestEvidenceForAFileRemoval(t *testing.T) {
	h, state, actor := fileEvidence(t)
	request := interactionID(60)
	for _, attempt := range []string{"first", "retry"} {
		if status := sendEvidence(t, h, actor, request, ""); status != 0 {
			t.Fatalf("%s answered %d", attempt, status)
		}
	}
	if lookup := h.ManualFileRemovalLookup.(*manualRemovalLookupFake); lookup.installation != h.InstallationID || lookup.request != request {
		t.Fatalf("looked up %+v", lookup)
	}
	want := fileReceipt(actor)
	row := storedRow(t, state.evidence[onlyEvidence(t, state)].Value)
	if row[7] != "remove" || !bytes.Equal(row[4].([]byte), want.ActionID[:]) || row[9] != "spam" || !bytes.Equal(row[13].([]byte), want.ActionID[:]) ||
		!bytes.Equal(row[15].([]byte), actor.User[:]) || !bytes.Equal(row[17].([]byte), want.GroupID[:]) || row[18] != want.TargetSequence {
		t.Fatalf("stored %v", row)
	}
}

// Nothing is stored for a removal of files whose receipt is not wholly this device's, in this server.
func TestEvidenceForAFileRemovalNeedsItsOwnReceipt(t *testing.T) {
	for name, spoil := range map[string]func(*manualRemovalLookupFake){
		"a failed lookup":     func(f *manualRemovalLookupFake) { f.err = errNoReceipt },
		"another server":      func(f *manualRemovalLookupFake) { f.receipt.CommunityID = interactionID(2) },
		"another moderator":   func(f *manualRemovalLookupFake) { f.receipt.ActorUserID = interactionID(7) },
		"another device":      func(f *manualRemovalLookupFake) { f.receipt.ActorDeviceID = interactionID(8) },
		"no action":           func(f *manualRemovalLookupFake) { f.receipt.ActionID = id.ID{} },
		"no channel":          func(f *manualRemovalLookupFake) { f.receipt.GroupID = id.ID{} },
		"no message":          func(f *manualRemovalLookupFake) { f.receipt.TargetSequence = 0 },
		"no revision":         func(f *manualRemovalLookupFake) { f.receipt.Revision = 0 },
		"accepted at no time": func(f *manualRemovalLookupFake) { f.receipt.AcceptedAt = 0 },
		"accepted in an hour": func(f *manualRemovalLookupFake) { f.receipt.AcceptedAt = time.Now().Add(time.Hour).Unix() },
	} {
		t.Run(name, func(t *testing.T) {
			h, state, actor := fileEvidence(t)
			spoil(h.ManualFileRemovalLookup.(*manualRemovalLookupFake))
			if status := sendEvidence(t, h, actor, interactionID(60), ""); status != interactionStatusUnavailable || len(state.evidence) != 0 {
				t.Fatalf("answered %d and stored %d", status, len(state.evidence))
			}
		})
	}
}

// The request names no action, so the reason is taken only when exactly one of the three lookups has it.
func TestEvidenceNeedsExactlyOneAction(t *testing.T) {
	request := interactionID(60)
	for _, tc := range []struct {
		name                   string
		message, file, warning bool
		stored                 string
	}{
		{name: "none"},
		{name: "a message", message: true, stored: "remove"},
		{name: "a file", file: true, stored: "remove"},
		{name: "a warning", warning: true, stored: "warn"},
		{name: "a message and a file", message: true, file: true},
		{name: "a message and a warning", message: true, warning: true},
		{name: "a file and a warning", file: true, warning: true},
		{name: "all three", message: true, file: true, warning: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h, state, actor := manualEvidence(t)
			missing := &manualRemovalLookupFake{err: errNoReceipt}
			h.ManualFileRemovalLookup = missing
			warning := &manualWarningLookupFake{err: errNoReceipt}
			if !tc.message {
				h.ManualRemovalLookup = missing
			}
			if tc.file {
				h.ManualFileRemovalLookup = &manualRemovalLookupFake{receipt: fileReceipt(actor)}
			}
			if tc.warning {
				warning = &manualWarningLookupFake{receipt: evidenceWarningReceipt(request, actor.User, actor.Device)}
			}
			h.ManualWarningLookup = warning
			status := sendEvidence(t, h, actor, request, "")
			if tc.stored == "" {
				if status != interactionStatusUnavailable || len(state.evidence) != 0 {
					t.Fatalf("answered %d and stored %d", status, len(state.evidence))
				}
				return
			}
			if status != 0 {
				t.Fatalf("answered %d", status)
			}
			if row := storedRow(t, state.evidence[onlyEvidence(t, state)].Value); row[7] != tc.stored {
				t.Fatalf("stored as %v, want %s", row[7], tc.stored)
			}
		})
	}
}

// A removal's request id stands in a feed that the channel reads, and the instance takes the same id once more for a
// removal of files and for a warning. A moderator who does that must not take the place of a colleague's reason, whoever
// sends theirs first.
func TestAnotherActionUnderAColleaguesRequestIDKeepsTheirReason(t *testing.T) {
	request, other := interactionID(60), InteractionActor{User: interactionID(7), Device: interactionID(8)}
	for name, act := range map[string]func(*ModerationInteractions){
		"a removal of files": func(h *ModerationInteractions) {
			h.ManualFileRemovalLookup = &manualRemovalLookupFake{receipt: fileReceipt(other)}
		},
		"a warning": func(h *ModerationInteractions) {
			h.ManualWarningLookup = &manualWarningLookupFake{receipt: evidenceWarningReceipt(request, other.User, other.Device)}
		},
	} {
		for _, otherFirst := range []bool{true, false} {
			h, state, actor := manualEvidence(t)
			act(&h)
			senders := []InteractionActor{actor, other}
			if otherFirst {
				slices.Reverse(senders)
			}
			for i, sender := range slices.Concat(senders, senders) {
				if status := sendEvidence(t, h, sender, request, ""); status != 0 {
					t.Errorf("%s, the other first %t: send %d answered %d", name, otherFirst, i, status)
				}
			}
			if len(state.evidence) != 2 {
				t.Errorf("%s, the other first %t: %d reasons kept, want both", name, otherFirst, len(state.evidence))
			}
		}
	}
}

// Released Bots kept a warning under its request id. Such a case is still listed, and the app that sends it again, since
// the answer was lost, gets no second one.
func TestAWarningThatAnEarlierBotKeptIsNotKeptTwice(t *testing.T) {
	h, state, actor := manualEvidence(t)
	request := interactionID(60)
	receipt := evidenceWarningReceipt(request, actor.User, actor.Device)
	h.ManualRemovalLookup, h.ManualWarningLookup = nil, &manualWarningLookupFake{receipt: receipt}
	if err := h.EvidenceWriter.Save(t.Context(), moderation.EvidenceInput{OperationID: request, Action: moderation.ActionWarn,
		Rule: moderation.RuleManual, Reason: "spam", CreatedAt: time.Unix(receipt.AcceptedAt, 0), AcceptedActionID: receipt.ActionID,
		AcceptedRevision: receipt.Revision, ActorUserID: actor.User, ActorDeviceID: actor.Device, TargetUserID: receipt.TargetUserID}); err != nil {
		t.Fatal(err)
	}
	if status := sendEvidence(t, h, actor, request, ""); status != 0 {
		t.Errorf("the same reason again: %d", status)
	}
	other, err := h.Handlers()[protocol.OpModerationEvidence].Handle(t.Context(), actor,
		protocol.Request{CommunityID: h.CommunityID, Args: []any{request, "another reason", ""}})
	if err != nil || other.Status != interactionStatusUnavailable {
		t.Errorf("another reason: %d, %v", other.Status, err)
	}
	onlyEvidence(t, state)
	rows, _ := manualPage(t, h, protocol.OpModerationManual, actor, nil)
	if len(rows) != 1 || rows[0].([]any)[1] != "warn" || !bytes.Equal(rows[0].([]any)[0].([]byte), request[:]) {
		t.Errorf("listed %v", rows)
	}
}

// releasedBotReads is the rule by which the reader of server-v0.6.0 takes a manual row (EvidenceReader.Read and List in
// internal/bot/moderation/evidence_access.go there). One row it refuses ends its page, and its cursor never passes it.
func releasedBotReads(binding native.Binding, key string, row []any) bool {
	if len(row) != 20 || row[0] != uint64(3) || row[8] != "manual_moderator" {
		return false
	}
	set := func(i int) bool {
		b, ok := row[i].([]byte)
		return ok && len(b) == 16 && !bytes.Equal(b, make([]byte, 16))
	}
	positive := func(i int) bool { n, ok := row[i].(uint64); return ok && n > 0 }
	scope := slices.Concat(binding.Instance[:], binding.Community[:], binding.Installation[:], row[5].([]byte))
	if key != fmt.Sprintf("ev2-%x", sha256.Sum256(scope)) || !bytes.Equal(row[4].([]byte), row[5].([]byte)) ||
		!bytes.Equal(row[1].([]byte), binding.Instance[:]) || !bytes.Equal(row[2].([]byte), binding.Community[:]) ||
		!bytes.Equal(row[3].([]byte), binding.Installation[:]) || row[9] == "" || !positive(11) ||
		row[12] != row[11].(uint64)+90*24*60*60 || !set(13) || !positive(14) || !set(15) || !set(16) {
		return false
	}
	switch row[7] {
	case "remove":
		return set(17) && positive(18) && !set(19)
	case "warn":
		return !set(17) && !positive(18) && set(19) && !set(6) && row[10] == ""
	}
	return false
}

// A released Bot that is put back reads the whole log, and this one still tells a removal of files from a message's.
func TestAReleasedBotReadsEveryManualCase(t *testing.T) {
	_, state, _ := threeCases(t, "spam")
	if len(state.evidence) != 3 {
		t.Fatalf("%d cases", len(state.evidence))
	}
	for key, value := range state.evidence {
		if row := storedRow(t, value.Value); !releasedBotReads(state.binding, key, row) {
			t.Errorf("refused: %v", row)
		}
	}
}

// manualPage reads a page of op as actor: its rows and its cursor.
func manualPage(t *testing.T, h ModerationInteractions, op protocol.Operation, actor InteractionActor, after any) ([]any, any) {
	t.Helper()
	spec, ok := h.Handlers()[op]
	if !ok {
		t.Fatalf("operation %d has no handler", op)
	}
	result, err := spec.Handle(context.Background(), actor, protocol.Request{CommunityID: h.CommunityID, Args: []any{after}})
	if err != nil || result.Status != 0 {
		t.Fatalf("operation %d answered %d, %v", op, result.Status, err)
	}
	if len(result.Data) > moderationInteractionDataLimit {
		t.Fatalf("a page of %d bytes", len(result.Data))
	}
	page := storedRow(t, result.Data)
	return page[1].([]any), page[2]
}

// Shipped apps know the words `remove` and `warn` and refuse a whole page for any other.
func TestEvidenceListAnswersRemoveForAFile(t *testing.T) {
	h, _, actor := fileEvidence(t)
	sendEvidence(t, h, actor, interactionID(60), "")
	rows, _ := manualPage(t, h, protocol.OpModerationEvidenceList, actor, nil)
	if len(rows) != 1 {
		t.Fatalf("%d rows", len(rows))
	}
	if row := rows[0].([]any); len(row) != 5 || row[1] != "remove" || row[2] != "spam" || row[3] != "" {
		t.Fatalf("row = %v", row)
	}
}

// threeCases stores the reason of a message removal, of a removal of files and of a warning, all by one moderator.
func threeCases(t *testing.T, reason string) (ModerationInteractions, *moderationCaseNativeFake, InteractionActor) {
	t.Helper()
	h, state, actor := manualEvidence(t)
	none, noWarning := &manualRemovalLookupFake{err: errNoReceipt}, &manualWarningLookupFake{err: errNoReceipt}
	message := h.ManualRemovalLookup
	send := func(request byte, m, f manualRemovalReceiptLookup, w manualWarningReceiptLookup) {
		h.ManualRemovalLookup, h.ManualFileRemovalLookup, h.ManualWarningLookup = m, f, w
		result, err := h.Handlers()[protocol.OpModerationEvidence].Handle(context.Background(), actor,
			protocol.Request{CommunityID: h.CommunityID, Args: []any{interactionID(request), reason, ""}})
		if err != nil || result.Status != 0 {
			t.Fatalf("evidence answered %d, %v", result.Status, err)
		}
	}
	send(60, message, none, noWarning)
	send(61, none, &manualRemovalLookupFake{receipt: fileReceipt(actor)}, noWarning)
	send(62, none, none, &manualWarningLookupFake{receipt: evidenceWarningReceipt(interactionID(62), actor.User, actor.Device)})
	return h, state, actor
}

// Operation 66 tells of each manual case who acted, and of a removal also where: the group and the message's seq.
func TestManualCasesSayWhereAndByWhom(t *testing.T) {
	reason := strings.Repeat("r", moderation.MaxEvidenceReasonBytes)
	h, _, actor := threeCases(t, reason)
	message, file := evidenceRemovalReceipt(actor.User, actor.Device), fileReceipt(actor)
	want := map[string][]any{
		"remove":      {message.GroupID[:], message.TargetSequence},
		"remove_file": {file.GroupID[:], file.TargetSequence},
		"warn":        {nil, nil},
	}
	var after any
	for page := 0; ; page++ {
		if page > 3 {
			t.Fatal("the pages do not end")
		}
		rows, next := manualPage(t, h, protocol.OpModerationManual, actor, after)
		if len(rows) > 1 {
			t.Fatalf("%d rows on a page", len(rows))
		}
		for _, r := range rows {
			row := r.([]any)
			if len(row) != 7 || len(row[0].([]byte)) != 16 || row[2] != reason || !bytes.Equal(row[4].([]byte), actor.User[:]) {
				t.Fatalf("row = %v", row)
			}
			action := row[1].(string)
			where, ok := want[action]
			if !ok || !slices.EqualFunc(where, row[5:], sameValue) {
				t.Fatalf("%s: %v, want %v", action, row[5:], where)
			}
			delete(want, action)
		}
		if next == nil {
			break
		}
		after = next
	}
	if len(want) != 0 {
		t.Fatalf("not listed: %v", want)
	}
}

func sameValue(a, b any) bool {
	x, _ := cborx.Marshal(a)
	y, _ := cborx.Marshal(b)
	return bytes.Equal(x, y)
}

// Who may not read the log gets one answer, with cases or without any, and nothing is read for them.
func TestManualCasesAreOnlyForThoseWhoReadTheLog(t *testing.T) {
	full, state, actor := threeCases(t, "spam")
	empty, _, _ := manualEvidence(t)
	var first *InteractionResult
	for name, authority := range map[string]*caseReadAuthority{
		"without the permission": {result: client.ActorAuthority{EffectiveBits: ^moderationViewAuditLogBit}, present: true},
		"not a member":           {result: client.ActorAuthority{EffectiveBits: moderationViewAuditLogBit}},
		"the instance is away":   {result: client.ActorAuthority{EffectiveBits: moderationViewAuditLogBit}, present: true, err: errNoReceipt},
	} {
		for what, h := range map[string]ModerationInteractions{"with cases": full, "with none": empty} {
			source := state
			if what == "with none" {
				source = newModerationCaseNative()
				source.binding = state.binding
				h.InstallationID = state.binding.Installation
			}
			h.EvidenceReader = moderation.NewEvidenceReader(source, authority)
			result, err := h.Handlers()[protocol.OpModerationManual].Handle(context.Background(), actor,
				protocol.Request{CommunityID: h.CommunityID, Args: []any{nil}})
			if err != nil || result.Status == 0 || len(result.Data) != 0 {
				t.Fatalf("%s, %s: answered %+v, %v", name, what, result, err)
			}
			if first == nil {
				first = &result
			}
			if result.Status != first.Status {
				t.Fatalf("%s, %s: %d, elsewhere %d", name, what, result.Status, first.Status)
			}
		}
	}
}

// A cursor of another server or another Bot, and a request of another server, read nothing.
func TestManualCasesRefuseAForeignCursor(t *testing.T) {
	h, _, actor := threeCases(t, "spam")
	foreign := func(community, installation id.ID) []byte {
		cursor, ok := encodeEvidenceInteractionCursor(community, installation, []byte("key"))
		if !ok {
			t.Fatal("no cursor")
		}
		return cursor
	}
	for name, request := range map[string]protocol.Request{
		"another server's cursor": {CommunityID: h.CommunityID, Args: []any{foreign(interactionID(2), h.InstallationID)}},
		"another Bot's cursor":    {CommunityID: h.CommunityID, Args: []any{foreign(h.CommunityID, interactionID(2))}},
		"no cursor at all":        {CommunityID: h.CommunityID, Args: []any{[]byte("cursor")}},
		"another server":          {CommunityID: interactionID(2), Args: []any{nil}},
	} {
		reader := &evidenceListFake{}
		h.EvidenceReader = reader
		result, err := h.Handlers()[protocol.OpModerationManual].Handle(context.Background(), actor, request)
		if err != nil || result.Status != interactionStatusUnavailable || !reader.actor.IsZero() {
			t.Fatalf("%s: answered %+v, %v; read for %v", name, result, err, reader.actor)
		}
	}
}

// The sealed operation 166 runs the page, with the cursor as it was sent.
func TestSealedManualCasesRunTheirReader(t *testing.T) {
	d, h := sealedFixture(protocol.OpModerationManual)
	page, _ := cborx.Marshal([]any{uint64(1), []any{}, nil})
	h.results[protocol.OpModerationManual] = []InteractionResult{{Data: page}}
	cursor := []byte{0x84, 1, 2, 3}
	if got := collect(d, sealedRequest(protocol.OpAppModerationManual, cursor)); len(got) != 1 || got[0].Status != 200 || !got[0].Final {
		t.Fatalf("answered %+v", got)
	}
	if r := h.calls[0].req; r.Operation != protocol.OpModerationManual || r.Revision != nil || len(r.Args) != 1 || !bytes.Equal(r.Args[0].([]byte), cursor) {
		t.Fatalf("the handler got %+v", r)
	}
}
