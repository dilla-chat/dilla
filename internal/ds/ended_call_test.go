package ds_test

import (
	"context"
	"database/sql"
	"testing"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// setGroupKind makes the stored row a call group's: the fixture's binding is a text group's.
func setGroupKind(t *testing.T, h *dsHarness, group id.ID, kind uint8) {
	t.Helper()
	db, err := sql.Open("sqlite", h.path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = db.Close() }()
	if _, err := db.ExecContext(t.Context(), `UPDATE mls_groups SET kind=? WHERE group_id=?`, kind, group); err != nil {
		t.Fatal(err)
	}
}

// uploads sends n messages and answers the last one's seq.
func (h *dsHarness) uploads(t *testing.T, g *dsMessageGroup, n int) uint64 {
	t.Helper()
	var last uint64
	for range n {
		out, err := h.ds.Upload(t.Context(), g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
		if err != nil {
			t.Fatalf("Upload: %v", err)
		}
		last = out.Seq
	}
	return last
}

// wantEmptyAndDone is what a device that was away reads of an ended call, whether its messages are deleted yet or not:
// an empty list from wherever it stood, never E_PRUNED, and a heal check whose next_seq is not above what it can read.
func (h *dsHarness) wantEmptyAndDone(t *testing.T, g *dsMessageGroup, last uint64) {
	t.Helper()
	for from := uint64(0); from <= last+1; from++ {
		rows, err := h.ds.Messages(t.Context(), g.id, g.session, from, 100)
		if err != nil || len(rows) != 0 {
			t.Errorf("Messages from %d = %d rows, %v; want an empty list", from, len(rows), err)
		}
	}
	status, err := h.ds.HealStatus(t.Context(), g.session, g.id)
	if err != nil {
		t.Fatalf("HealStatus: %v", err)
	}
	if status.NextSeq != 1 || status.NeedFromSeq != 1 || status.NeedsHeal {
		t.Errorf("the heal check of an ended call with an empty log = %+v, want next_seq and need_from_seq 1 and nothing to heal", status)
	}
}

func TestTheMessagesOfACallAreDeletedWhenItEnds(t *testing.T) {
	for name, end := range map[string]func(*dsHarness, *dsMessageGroup) error{
		"closed": func(h *dsHarness, g *dsMessageGroup) error { return h.ds.Close(context.Background(), g.id) },
		"closed by the last device": func(h *dsHarness, g *dsMessageGroup) error {
			return h.ds.CloseIfAlone(context.Background(), g.id, g.device)
		},
	} {
		t.Run(name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.soloGroup(t)
			last := h.uploads(t, g, 3)
			setGroupKind(t, h, g.id, 1)
			if rows, err := h.ds.Messages(t.Context(), g.id, g.session, 0, 100); err != nil || len(rows) != 3 {
				t.Fatalf("while the call lasts: %d rows, %v; want 3", len(rows), err)
			}
			if status, err := h.ds.HealStatus(t.Context(), g.session, g.id); err != nil || status.NextSeq != last+1 {
				t.Fatalf("while the call lasts next_seq = %d, %v; want %d", status.NextSeq, err, last+1)
			}
			if err := end(h, g); err != nil {
				t.Fatal(err)
			}
			h.wantEmptyAndDone(t, g, last)
			if info, err := h.ds.Info(t.Context(), g.id, g.session); err != nil || info.NextSeq != last+1 {
				t.Errorf("Info's next_seq = %d, %v; want %d, the group's own", info.NextSeq, err, last+1)
			}
		})
	}
}

// A call that ended without a close (a restore, or before the server deleted anything) loses its messages with the
// sweeps: a bounded number of rows each, and none of a live call or a closed text group.
func TestTheSweepDeletesTheMessagesOfCallsThatHadEnded(t *testing.T) {
	defer ds.SetEndedCallLimitsForTest(2, 4)()
	h := newDSHarness(t)
	g := h.soloGroup(t)
	last := h.uploads(t, g, 7)
	setGroupKind(t, h, g.id, 1)
	// A second call, which a restore ends: the rows of a sweep are those of all calls together.
	other := h.liveCallGroup(t)
	for seq := uint64(1); seq <= 3; seq++ {
		if err := h.repo.PutAppMessage(t.Context(), store.AppMessageRow{
			GroupID: other, Seq: seq, UploaderDevice: id.New(), Blob: []byte("ct"),
			FrankingTag: make([]byte, 32), Size: 2, Created: h.clk.Now().Unix(),
		}); err != nil {
			t.Fatal(err)
		}
	}
	left := func() int {
		t.Helper()
		n := 0
		for _, group := range []id.ID{g.id, other} {
			rows, err := h.repo.ListAppMessages(t.Context(), group, 0, 100)
			if err != nil {
				t.Fatal(err)
			}
			n += len(rows)
		}
		return n
	}
	sweep := func(wantDeleted int64, wantLeft int) {
		t.Helper()
		report, err := h.ds.Sweep(t.Context())
		if err != nil {
			t.Fatalf("Sweep: %v", err)
		}
		if report.MessagesPruned != wantDeleted || left() != wantLeft {
			t.Fatalf("the sweep deleted %d and left %d; want %d and %d", report.MessagesPruned, left(), wantDeleted, wantLeft)
		}
	}
	sweep(0, 10)
	// As a restore leaves it: marked, and then closed.
	if err := h.repo.MarkAllGroupsEpochUnknown(t.Context(), h.clk.Now().Unix()+3600); err != nil {
		t.Fatal(err)
	}
	// Closed as a text group, which deletes nothing, and a call's again after that.
	setGroupKind(t, h, g.id, 0)
	if err := h.repo.CloseGroup(t.Context(), g.id, h.clk.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	sweep(0, 10)
	if status, err := h.ds.HealStatus(t.Context(), g.session, g.id); err != nil || !status.NeedsHeal || status.NextSeq != last+1 {
		t.Fatalf("the heal check of a closed text group = %+v, %v; want its own next_seq and the mark", status, err)
	}
	setGroupKind(t, h, g.id, 1)
	if err := h.repo.EndAllVoiceSessions(t.Context(), h.clk.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	// Nothing of them is served from the end on, though the sweep has not deleted them yet.
	h.wantEmptyAndDone(t, g, last)
	sweep(4, 6)
	sweep(4, 2)
	sweep(2, 0)
	// The sweeps after that send no delete for the calls whose messages are gone.
	before := h.repo.endedDeletes.Load()
	sweep(0, 0)
	if n := h.repo.endedDeletes.Load() - before; n != 0 {
		t.Errorf("a sweep sent %d deletes for calls with no messages left", n)
	}
	h.wantEmptyAndDone(t, g, last)
}
