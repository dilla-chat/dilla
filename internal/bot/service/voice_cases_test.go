package service

import (
	"context"
	"errors"
	"sort"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// voiceStateFake is helper state for the voice cases: area 10, keys in byte order, and the voice purge cursor in area 8.
type voiceStateFake struct {
	binding native.Binding
	rows    map[string]native.StateValue
	cursor  native.StateValue
	scans   int
}

func isVoiceCursor(area uint64, key []byte) bool {
	return area == moderationPurgeCursorArea && string(key) == string(voicePurgeCursorKey)
}

func newVoiceStateFake() *voiceStateFake {
	return &voiceStateFake{binding: native.Binding{Instance: id.New(), Community: id.New(), Installation: id.New()}, rows: map[string]native.StateValue{}}
}

func (n *voiceStateFake) Binding() native.Binding { return n.binding }

func (n *voiceStateFake) StateGet(_ context.Context, area uint64, key []byte) (native.StateValue, error) {
	if isVoiceCursor(area, key) {
		return n.cursor, nil
	}
	if area != voiceCaseStateArea {
		return native.StateValue{}, errors.New("wrong area")
	}
	return n.rows[string(key)], nil
}

func (n *voiceStateFake) StateTransaction(_ context.Context, _ id.ID, changes []native.StateChange) ([]uint64, error) {
	if len(changes) != 1 {
		return nil, errors.New("bad transaction")
	}
	c := changes[0]
	if isVoiceCursor(c.Area, c.Key) {
		if n.cursor.Revision != c.ExpectedRevision {
			return nil, errors.New("cursor revision conflict")
		}
		n.cursor = native.StateValue{Revision: n.cursor.Revision + 1, Value: append([]byte(nil), c.Value...), Tombstone: c.Value == nil}
		return []uint64{n.cursor.Revision}, nil
	}
	if c.Area != voiceCaseStateArea {
		return nil, errors.New("bad transaction")
	}
	old := n.rows[string(c.Key)]
	if old.Revision != c.ExpectedRevision {
		return nil, errors.New("revision conflict")
	}
	n.rows[string(c.Key)] = native.StateValue{Revision: old.Revision + 1, Value: append([]byte(nil), c.Value...), Tombstone: c.Value == nil}
	return []uint64{old.Revision + 1}, nil
}

func (n *voiceStateFake) StateScan(_ context.Context, area uint64, after []byte, limit uint64) (native.StatePage, error) {
	if area != voiceCaseStateArea || limit == 0 || limit > 100 {
		return native.StatePage{}, errors.New("bad scan")
	}
	n.scans++
	var keys []string
	for k := range n.rows {
		if k > string(after) {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	page := native.StatePage{}
	if len(keys) > int(limit) {
		keys = keys[:limit]
		page.Next = []byte(keys[len(keys)-1])
	}
	for _, k := range keys {
		v := n.rows[k]
		page.Entries = append(page.Entries, native.StateEntry{Key: []byte(k), Revision: v.Revision, Value: v.Value, Tombstone: v.Tombstone})
	}
	return page, nil
}

// live is the stored, not tombstoned, cases.
func (n *voiceStateFake) live() int {
	count := 0
	for _, v := range n.rows {
		if !v.Tombstone {
			count++
		}
	}
	return count
}

func voiceFixture(t *testing.T, now time.Time, allowed bool) (*voiceStateFake, *VoiceCaseSink, ModerationInteractions, *caseReadAuthority) {
	t.Helper()
	state := newVoiceStateFake()
	sink, err := NewVoiceCaseSink(state, func() time.Time { return now })
	if err != nil {
		t.Fatal(err)
	}
	authority := &caseReadAuthority{present: true}
	if allowed {
		authority.result.EffectiveBits = uint64(1 << 17)
	}
	reader, err := NewVoiceCaseReader(sink, authority)
	if err != nil {
		t.Fatal(err)
	}
	h := ModerationInteractions{CommunityID: state.binding.Community, InstallationID: state.binding.Installation}.WithVoice(reader)
	return state, sink, h, authority
}

func voicePage(t *testing.T, h ModerationInteractions, actor id.ID, cursor any) (InteractionResult, [][]any, any) {
	t.Helper()
	spec, ok := h.Handlers()[protocol.OpModerationVoice]
	if !ok {
		t.Fatal("operation 65 has no handler")
	}
	result, err := spec.Handle(context.Background(), InteractionActor{User: actor, Device: id.New()},
		protocol.Request{RequestID: id.New(), CommunityID: h.CommunityID, Operation: protocol.OpModerationVoice, Args: []any{cursor}})
	if err != nil {
		t.Fatalf("voice page: %v", err)
	}
	if result.Status != 0 {
		return result, nil, nil
	}
	if cborx.CheckDeterministic(result.Data) != nil {
		t.Fatal("the voice page is not deterministic CBOR")
	}
	var data []any
	if err := cborx.Unmarshal(result.Data, &data); err != nil || len(data) != 3 || data[0] != uint64(1) {
		t.Fatalf("voice page data %x is not [1, rows, cursor]", result.Data)
	}
	raw, _ := data[1].([]any)
	rows := make([][]any, 0, len(raw))
	for _, r := range raw {
		row, ok := r.([]any)
		if !ok || len(row) != 7 {
			t.Fatalf("voice row %v is not [event_id, actor, target, action, channel, to, at]", r)
		}
		rows = append(rows, row)
	}
	return result, rows, data[2]
}

// The voice log is for those who view the audit log: their permission is read afresh on each page, and without it the
// page is refused forbidden before any case is read.
func TestTheVoiceLogNeedsViewAuditLog(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	for _, allowed := range []bool{true, false} {
		state, sink, h, authority := voiceFixture(t, now, allowed)
		if err := sink.Record(context.Background(), VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Action: VoiceActionMute, At: now}); err != nil {
			t.Fatal(err)
		}
		result, rows, _ := voicePage(t, h, id.New(), nil)
		if authority.calls != 1 {
			t.Fatalf("permission lookups %d, want one fresh lookup", authority.calls)
		}
		if allowed {
			if result.Status != 0 || len(rows) != 1 || state.scans != 1 {
				t.Fatalf("with view_audit_log: status %d, %d rows, %d scans", result.Status, len(rows), state.scans)
			}
			continue
		}
		if result.Status != interactionStatusForbidden || state.scans != 0 {
			t.Fatalf("without view_audit_log: status %d after %d scans, want forbidden before any", result.Status, state.scans)
		}
	}
}

// The voice log pages its cases newest first, 8 a page, under a community-bound cursor; each row is
// [event_id, actor, target, action, channel, to|null, at].
func TestTheVoiceLogPagesNewestFirst(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	_, sink, h, _ := voiceFixture(t, now, true)
	var cases []VoiceCase
	for i := range 10 {
		c := VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Channel: id.New(), Action: VoiceActionDisconnect,
			At: now.Add(-time.Duration(10-i) * time.Minute)}
		if i == 9 {
			to := id.New()
			c.Action, c.ToChannel = VoiceActionMove, &to
		}
		cases = append(cases, c)
	}
	// Recorded out of time order: the key, not the write, orders the log.
	for _, i := range []int{3, 9, 0, 5, 1, 8, 2, 7, 4, 6} {
		if err := sink.Record(context.Background(), cases[i]); err != nil {
			t.Fatal(err)
		}
	}
	actor := id.New()
	_, first, cursor := voicePage(t, h, actor, nil)
	if len(first) != 8 || cursor == nil {
		t.Fatalf("first page %d rows, cursor %v; want 8 and a cursor", len(first), cursor)
	}
	newest := first[0]
	c := cases[9]
	if newest[0].([]byte) == nil || string(newest[0].([]byte)) != string(c.EventID[:]) || string(newest[1].([]byte)) != string(c.Actor[:]) ||
		string(newest[2].([]byte)) != string(c.Target[:]) || newest[3] != uint64(VoiceActionMove) || string(newest[4].([]byte)) != string(c.Channel[:]) ||
		string(newest[5].([]byte)) != string(c.ToChannel[:]) || newest[6] != uint64(c.At.Unix()) {
		t.Fatalf("the newest row %v is not the move", newest)
	}
	_, second, end := voicePage(t, h, actor, cursor)
	if len(second) != 2 || end != nil {
		t.Fatalf("second page %d rows, cursor %v; want the last 2 and no cursor", len(second), end)
	}
	got := append(first, second...)
	for i, row := range got {
		want := cases[9-i]
		if string(row[0].([]byte)) != string(want.EventID[:]) {
			t.Fatalf("row %d is not the case %d newest first", i, 9-i)
		}
		if i > 0 && row[5] != nil {
			t.Fatalf("a disconnect's row %d names a destination", i)
		}
	}
	// A cursor of another community is refused without a read.
	other, ok := encodeModerationInteractionCursor(id.New(), []byte(voiceCaseKeyPrefix+"00"))
	if !ok {
		t.Fatal("cursor")
	}
	if result, _, _ := voicePage(t, h, actor, other); result.Status != interactionStatusUnavailable {
		t.Fatalf("another community's cursor answered status %d", result.Status)
	}
}

// A voice case is recorded once per event, whatever replays it, and goes at 90 days.
func TestAVoiceCaseIsRecordedOnceAndExpires(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	clock := now
	state := newVoiceStateFake()
	sink, err := NewVoiceCaseSink(state, func() time.Time { return clock })
	if err != nil {
		t.Fatal(err)
	}
	c := VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Action: VoiceActionDeafen, At: now}
	for range 2 {
		if err := sink.Record(context.Background(), c); err != nil {
			t.Fatal(err)
		}
	}
	if state.live() != 1 || state.rows[string(voiceCaseKey(c.EventID, c.At))].Revision != 1 {
		t.Fatalf("the same event twice stored %d cases", state.live())
	}
	if err := sink.Record(context.Background(), VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Action: VoiceActionMove, At: now}); !errors.Is(err, ErrVoiceCaseState) {
		t.Fatalf("a move with no destination: %v", err)
	}
	clock = now.Add(moderationCaseRetention - time.Second)
	if removed, err := sink.PurgeExpiredResumable(context.Background()); err != nil || removed != 0 {
		t.Fatalf("before 90 days the purge removed %d (%v)", removed, err)
	}
	clock = now.Add(moderationCaseRetention)
	if removed, err := sink.PurgeExpiredResumable(context.Background()); err != nil || removed != 1 || state.live() != 0 {
		t.Fatalf("at 90 days the purge removed %d (%v), %d left", removed, err, state.live())
	}
}

// Fix round 1 (I1): more expired cases than one page are all purged, run after run. The purge keeps its cursor in
// encrypted state, so the tombstones a run leaves never fill the next run's page and hide older cases behind them.
func TestEveryExpiredVoiceCaseIsPurgedAcrossRuns(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	clock := now
	state := newVoiceStateFake()
	sink, err := NewVoiceCaseSink(state, func() time.Time { return clock })
	if err != nil {
		t.Fatal(err)
	}
	for i := range 150 {
		c := VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Action: VoiceActionMute, At: now.Add(-time.Duration(i) * time.Minute)}
		if err := sink.Record(context.Background(), c); err != nil {
			t.Fatal(err)
		}
	}
	keep := VoiceCase{EventID: id.New(), Actor: id.New(), Target: id.New(), Action: VoiceActionUnmute, At: now.Add(moderationCaseRetention)}
	clock = now.Add(moderationCaseRetention)
	if err := sink.Record(context.Background(), keep); err != nil {
		t.Fatal(err)
	}
	total := 0
	for run := range 2 {
		removed, err := sink.PurgeExpiredResumable(context.Background())
		if err != nil {
			t.Fatalf("purge run %d: %v", run, err)
		}
		total += removed
	}
	if total != 150 || state.live() != 1 {
		t.Fatalf("two purge runs removed %d of 150 expired cases, %d cases left; want all expired gone and the new one kept", total, state.live())
	}
	if !state.cursor.Tombstone {
		t.Fatal("the purge cursor is left set after the expired cases ran out")
	}
}

// Fix round 1 (M3): a voice page with no reader bound answers unavailable, as the evidence page does.
func TestAVoicePageWithNoReaderIsUnavailable(t *testing.T) {
	h := ModerationInteractions{CommunityID: id.New(), InstallationID: id.New()}
	result, err := h.listVoiceCases(context.Background(), InteractionActor{User: id.New(), Device: id.New()},
		protocol.Request{RequestID: id.New(), CommunityID: h.CommunityID, Operation: protocol.OpModerationVoice, Args: []any{nil}})
	if err != nil || result.Status != interactionStatusUnavailable {
		t.Fatalf("no reader: status %d, err %v; want unavailable", result.Status, err)
	}
}
