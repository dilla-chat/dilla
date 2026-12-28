package service

import (
	"bytes"
	"context"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/moderation"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// The message's words in these tests. Nothing the Bot stores or answers may hold them.
const removedWords = "the words of the removed message"

// excerptElement is where a stored evidence row and a stored automatic case hold their excerpt.
const (
	evidenceExcerptElement = 10
	caseExcerptElement     = 13
)

// manualEvidence is the evidence handler over a real writer and reader, with one accepted removal.
func manualEvidence(t *testing.T) (ModerationInteractions, *moderationCaseNativeFake, InteractionActor) {
	t.Helper()
	state := newModerationCaseNative()
	state.binding.Community = interactionID(1)
	actor := InteractionActor{User: interactionID(5), Device: interactionID(6)}
	authority := &caseReadAuthority{result: client.ActorAuthority{EffectiveBits: moderationViewAuditLogBit}, present: true}
	return ModerationInteractions{CommunityID: state.binding.Community, InstallationID: state.binding.Installation,
		ManualRemovalLookup: &manualRemovalLookupFake{receipt: evidenceRemovalReceipt(actor.User, actor.Device)},
		EvidenceWriter:      moderation.NewEvidenceWriter(state),
		EvidenceReader:      moderation.NewEvidenceReader(state, authority),
	}, state, actor
}

func sendEvidence(t *testing.T, h ModerationInteractions, actor InteractionActor, request id.ID, excerpt string) uint64 {
	t.Helper()
	result, err := h.Handlers()[protocol.OpModerationEvidence].Handle(context.Background(), actor,
		protocol.Request{CommunityID: h.CommunityID, Args: []any{request, "spam", excerpt}})
	if err != nil {
		t.Fatal(err)
	}
	return result.Status
}

func storedRow(t *testing.T, raw []byte) []any {
	t.Helper()
	var row []any
	if err := cborx.Unmarshal(raw, &row); err != nil {
		t.Fatal(err)
	}
	return row
}

// onlyEvidence is the key of the one stored evidence row.
func onlyEvidence(t *testing.T, state *moderationCaseNativeFake) string {
	t.Helper()
	if len(state.evidence) != 1 {
		t.Fatalf("%d evidence rows, want one", len(state.evidence))
	}
	for key := range state.evidence {
		return key
	}
	return ""
}

// giveStoredExcerpt rewrites the one stored evidence row as an earlier Bot wrote it, with the message's words.
func giveStoredExcerpt(t *testing.T, state *moderationCaseNativeFake) {
	t.Helper()
	key := onlyEvidence(t, state)
	value := state.evidence[key]
	row := storedRow(t, value.Value)
	row[evidenceExcerptElement] = removedWords
	raw, err := cborx.Marshal(row)
	if err != nil {
		t.Fatal(err)
	}
	value.Value = raw
	state.evidence[key] = value
}

func TestEvidenceStoresNoExcerpt(t *testing.T) {
	h, state, actor := manualEvidence(t)
	if status := sendEvidence(t, h, actor, interactionID(60), removedWords); status != 0 {
		t.Fatalf("an older app's evidence answered %d", status)
	}
	value := state.evidence[onlyEvidence(t, state)]
	if bytes.Contains(value.Value, []byte(removedWords)) {
		t.Fatal("the stored row holds the message's words")
	}
	if row := storedRow(t, value.Value); len(row) != 20 || row[evidenceExcerptElement] != "" || row[9] != "spam" {
		t.Fatalf("stored row has %d elements, excerpt %q", len(row), row[evidenceExcerptElement])
	}
}

func TestEvidenceRetryMatchesWithoutTheExcerpt(t *testing.T) {
	for _, tc := range []struct{ name, first, second string }{
		{"with, then without", removedWords, ""},
		{"without, then with", "", removedWords},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h, state, actor := manualEvidence(t)
			request := interactionID(60)
			if status := sendEvidence(t, h, actor, request, tc.first); status != 0 {
				t.Fatalf("first answered %d", status)
			}
			if status := sendEvidence(t, h, actor, request, tc.second); status != 0 {
				t.Fatalf("retry answered %d", status)
			}
			if value := state.evidence[onlyEvidence(t, state)]; value.Revision != 1 {
				t.Fatalf("the retry wrote the row again: revision %d", value.Revision)
			}
		})
	}
	t.Run("a row an earlier Bot wrote", func(t *testing.T) {
		h, state, actor := manualEvidence(t)
		request := interactionID(60)
		sendEvidence(t, h, actor, request, "")
		giveStoredExcerpt(t, state)
		if status := sendEvidence(t, h, actor, request, ""); status != 0 {
			t.Fatalf("retry answered %d", status)
		}
	})
}

func TestEvidenceListServesNoStoredExcerpt(t *testing.T) {
	h, state, actor := manualEvidence(t)
	sendEvidence(t, h, actor, interactionID(60), "")
	giveStoredExcerpt(t, state)
	result, err := h.Handlers()[protocol.OpModerationEvidenceList].Handle(context.Background(), actor,
		protocol.Request{CommunityID: h.CommunityID, Args: []any{nil}})
	if err != nil || result.Status != 0 {
		t.Fatalf("list answered %d, %v", result.Status, err)
	}
	if bytes.Contains(result.Data, []byte(removedWords)) {
		t.Fatal("the list serves the stored words")
	}
	rows := storedRow(t, result.Data)[1].([]any)
	if len(rows) != 1 {
		t.Fatalf("%d rows", len(rows))
	}
	if row := rows[0].([]any); len(row) != 5 || row[2] != "spam" || row[3] != "" {
		t.Fatalf("row has %d elements, excerpt %q", len(row), row[3])
	}
}

func TestAutomaticCasesKeepNoExcerpt(t *testing.T) {
	ctx := context.Background()
	state := newModerationCaseNative()
	now := time.Unix(1_800_000_100, 0)
	sink, err := NewModerationCaseSink(state, func() time.Time { return now })
	if err != nil {
		t.Fatal(err)
	}
	action := sampleModerationAction(state, 1)
	action.Excerpt = removedWords
	if err := sink.ApplyModerationAction(ctx, action); err != nil {
		t.Fatal(err)
	}
	key := moderationCaseKey(action.Message, action.SourceRevision)

	reader, err := NewModerationCaseReader(sink, &caseReadAuthority{result: client.ActorAuthority{EffectiveBits: moderationViewAuditLogBit}, present: true})
	if err != nil {
		t.Fatal(err)
	}
	h := ModerationInteractions{Reader: reader, CommunityID: state.binding.Community}
	result, err := h.Handlers()[protocol.OpModerationCases].Handle(ctx, InteractionActor{User: interactionID(6)},
		protocol.Request{CommunityID: h.CommunityID, Args: []any{nil}})
	if err != nil || result.Status != 0 {
		t.Fatalf("list answered %d, %v", result.Status, err)
	}
	if bytes.Contains(result.Data, []byte(removedWords)) {
		t.Fatal("the list serves the stored words")
	}
	if rows := storedRow(t, result.Data)[1].([]any); len(rows) != 1 || len(rows[0].([]any)) != 10 || rows[0].([]any)[8] != "" {
		t.Fatalf("case list = %d rows", len(rows))
	}

	// The helper empties it when it opens the store (state.rs, stored_excerpts), and takes the receipt of the write with it,
	// which it finds by the old value. So the purge leaves such a row as it is. An emptied one still reads.
	stored := state.rows[string(key)]
	if removed, err := sink.PurgeExpiredResumable(ctx); err != nil || removed != 0 {
		t.Fatalf("the purge removed %d, %v", removed, err)
	}
	value := state.rows[string(key)]
	if value.Revision != stored.Revision || !bytes.Equal(value.Value, stored.Value) {
		t.Fatalf("the purge rewrote the case: revision %d", value.Revision)
	}
	row := storedRow(t, value.Value)
	row[caseExcerptElement] = ""
	if value.Value, err = cborx.Marshal(row); err != nil {
		t.Fatal(err)
	}
	value.Revision++
	state.rows[string(key)] = value
	if cases, _, err := sink.list(ctx, nil, 10); err != nil || len(cases) != 1 {
		t.Fatalf("the emptied case no longer reads: %d, %v", len(cases), err)
	}
}

// Like an automatic case, a row of evidence that holds an excerpt is the helper's to empty.
func TestThePurgeRewritesNoStoredEvidence(t *testing.T) {
	h, state, actor := manualEvidence(t)
	sendEvidence(t, h, actor, interactionID(60), "")
	giveStoredExcerpt(t, state)
	key := onlyEvidence(t, state)
	stored := state.evidence[key]
	if removed, err := moderation.NewEvidenceWriter(state).PurgeExpiredResumable(context.Background()); err != nil || removed != 0 {
		t.Fatalf("the purge removed %d, %v", removed, err)
	}
	if value := state.evidence[key]; value.Revision != stored.Revision || !bytes.Equal(value.Value, stored.Value) {
		t.Fatalf("the purge rewrote the evidence: revision %d", value.Revision)
	}
}
