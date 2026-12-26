package ds_test

// retention_test.go is task 26's half of the delivery service's tests: invariant 10's two
// independent deletion triggers, the eligibility of the cursors that hold the delivery floor, and
// the sweeper that applies both on one tick.
//
// The harness helpers these tests need live here rather than in harness_test.go for the reason
// message_harness_test.go and election_harness_test.go give: `dsHarness` is one type and
// harness_test.go is already the longest file in the package.

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
)

// Delivery retention: handshakes are kept 30 days, and a ?from= below the floor is E_PRUNED,
// which tells the client to resync rather than to retry.
//
// DEVIATION from the brief's literal test, which drives two `h.ds.Commit` calls through
// `h.commitFor`. No commit in this package can be ACCEPTED — the committed fixture ships one
// GroupInfo at epoch 6 and invariant 4 wants epoch n+1, the blocker that moved
// `TestAnAcceptedCommitFansOutHandshakeEpochChangedAndWelcomes` to internal/testkit — and there is no
// `commitFor` helper. The handshake log is therefore seeded exactly as every other test in this
// package seeds it (`appendHandshake`, commit_test.go), which is what
// `TestACatchUpBelowTheRetentionFloorIsPruned` already does; the assertion — the SWEEP deletes the
// row older than the window, and the catch-up below the resulting floor is E_PRUNED/410 — is the
// brief's own.
func TestAHandshakeOlderThanThirtyDaysIsPrunedAndFromBelowTheFloorIsEPruned(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, session := h.mustRegister(t)

	// Seq 1 is written now and seq 20 thirty-one days later, so exactly one of the two is older
	// than HandshakeRetention when the sweep runs.
	h.appendHandshake(t, reg.GroupID, 1, 6, 1, []byte("swept"))
	h.clk.Advance(31 * 24 * time.Hour)
	h.appendHandshake(t, reg.GroupID, 20, 7, 1, []byte("commit"))

	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.HandshakesPruned != 1 {
		t.Fatalf("the sweep deleted %d handshakes, want the one at seq 1: "+
			"the hole below the floor has to be real", report.HandshakesPruned)
	}

	_, err = h.ds.Handshakes(ctx, reg.GroupID, session, 0, 100)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_PRUNED" {
		t.Fatalf("from=0 after pruning: got %v, want E_PRUNED", err)
	}
	if dsErr.Status != 410 {
		t.Errorf("status = %d, want 410", dsErr.Status)
	}
	rows, err := h.ds.Handshakes(ctx, reg.GroupID, session, 19, 100)
	if err != nil {
		t.Fatalf("from the floor: %v", err)
	}
	if len(rows) != 1 {
		t.Fatalf("got %d handshakes, want the 1 that survived", len(rows))
	}
}

// Ciphertext is kept until every ELIGIBLE cursor has passed it. A revoked, disabled or
// 90-day-inactive device does not hold the floor — otherwise one abandoned phone pins a
// community's storage forever. Inactive is neither seen nor acknowledging for 90 days: the device's
// `last_seen` and its cursor's `updated` are both that old.
func TestAnIneligibleDeviceDoesNotHoldThePruneFloor(t *testing.T) {
	for _, c := range []struct {
		name string
		make func(h *dsHarness, t *testing.T, g *dsMessageGroup, laggard id.ID)
	}{
		{"a revoked device", func(h *dsHarness, t *testing.T, _ *dsMessageGroup, laggard id.ID) {
			h.revokeDevice(t, laggard)
		}},
		{"a disabled user's device", func(h *dsHarness, t *testing.T, _ *dsMessageGroup, laggard id.ID) {
			h.disableUserOf(t, laggard)
		}},
		{"a device neither seen nor acknowledging for 90 days", func(h *dsHarness, t *testing.T, g *dsMessageGroup, laggard id.ID) {
			h.awayFor(t, g, laggard, 91*24*time.Hour)
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			ctx := context.Background()
			h := newDSHarness(t)
			g := h.group(t)
			laggard := h.laggardMember(t, g) // its cursor stays at 0
			c.make(h, t, g, laggard)

			out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
			if err != nil {
				t.Fatalf("Upload: %v", err)
			}
			if err := h.ds.AdvanceCursor(ctx, g.session, g.id, out.Seq, out.Epoch); err != nil {
				t.Fatalf("AdvanceCursor: %v", err)
			}
			if _, err := h.ds.Sweep(ctx); err != nil {
				t.Fatalf("Sweep: %v", err)
			}
			// The sweep emptied the stream, so a catch-up from before the message is told it is
			// gone (E_PRUNED, emptied_log_test.go) rather than served an empty page; either way
			// the message did not survive, which is what the ineligible device must not prevent.
			rows, err := h.ds.Messages(ctx, g.id, g.session, 0, 10)
			var dsErr *ds.Error
			if errors.As(err, &dsErr) && dsErr.Code == "E_PRUNED" {
				return
			}
			if err != nil {
				t.Fatalf("Messages: %v", err)
			}
			if len(rows) != 0 {
				t.Fatal("every eligible cursor has passed the message; " +
					"an ineligible device must not hold it")
			}
		})
	}
}

// A live laggard DOES hold the floor.
func TestALiveDeviceBehindTheStreamHoldsTheFloor(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	laggard := h.laggardMember(t, g)
	h.online(laggard)

	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, out.Seq, out.Epoch); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	rows, err := h.ds.Messages(ctx, g.id, g.session, 0, 10)
	if err != nil {
		t.Fatalf("Messages: %v", err)
	}
	if len(rows) != 1 {
		t.Fatal("a live member that has not acknowledged the message must hold it")
	}
}

// Archival retention (R28/D14) is a separate half: expires NULL means retained indefinitely, and
// a passed expires deletes even though no cursor has moved and the delivery window has not closed.
//
// DEVIATION from the brief's literal test, which also calls `AdvanceCursor` to the expiring
// message's seq. The brief's own prose for this test says it "advances **no** cursor and stays
// inside the 30-day window", and the two are not the same test: with the acknowledgement in place
// the delivery half deletes BOTH rows (the cursor floor is the higher seq, and `seq <= floor`
// covers the lower one), which is rule 1 firing, not rule 2 — and the brief's assertion that the
// `expires IS NULL` row survives is then unsatisfiable for any definition of the two rules. The
// prose is the normative half and is what this test does.
func TestArchivalRetentionIsIndependentOfDeliveryRetention(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	kept, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	expiring, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	h.setExpires(t, g, expiring.Seq, h.clk.Now().Add(time.Hour))

	h.clk.Advance(2 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	rows, err := h.repo.ListAppMessages(ctx, g.id, 0, 10)
	if err != nil {
		t.Fatalf("ListAppMessages: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != kept.Seq {
		t.Fatalf("got %v, want only the message with expires = NULL (retained)", rows)
	}
	// And the catch-up: the expired message is NEWER than the retained one, so a floor raised to
	// its seq would stand above a message that still exists. Plan 2 task 8's retention ruling
	// exempts archival deletions from the floor, so the catch-up serves the survivor instead of
	// answering E_PRUNED for a range it can serve.
	got, err := h.ds.Messages(ctx, g.id, g.session, kept.Seq, 10)
	if err != nil {
		t.Fatalf("a catch-up from the retained message = %v; an archival expiry above it must not prune it", err)
	}
	if len(got) != 1 || got[0].Seq != kept.Seq {
		t.Fatalf("catch-up = %v, want the retained message alone", got)
	}
}

// The sweeper is idempotent and bounded: a second run changes nothing, and one run never scans
// the whole table.
func TestTheSweeperIsIdempotentAndBounded(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	for range 5 {
		if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0); err != nil {
			t.Fatalf("Upload: %v", err)
		}
	}
	h.clk.Advance(31 * 24 * time.Hour)

	first, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	second, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("second Sweep: %v", err)
	}
	if second.MessagesPruned != 0 || second.HandshakesPruned != 0 {
		t.Fatalf("a second sweep pruned %+v, want nothing", second)
	}
	if first.MessagesPruned == 0 {
		t.Fatal("the first sweep pruned nothing")
	}
}

// The delivery-cursor half of the sweep deletes whenever every eligible cursor has passed, in a
// group of any age, so the catch-up has to see it. What it must NOT do is read "some
// cursor has moved" as "a message is gone": `from` is a cursor in the ONE seq space handshakes and
// application messages share, so the gap between a member's cursor and the oldest surviving
// message is routinely handshakes. A group whose early seqs are handshakes has lost nothing, and
// protocol/02 makes E_PRUNED mean "resync by external commit" — a full rejoin for a healthy
// member.
func TestAnAdvancedCursorOverHandshakeSeqsDoesNotForceAResync(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)

	// Seqs 1-3 are handshakes: the seq space is the group's, not the table's, so each one is
	// burned on `mls_groups.seq` and recorded in the handshake log, exactly as Commit does it.
	for seq := uint64(1); seq <= 3; seq++ {
		if err := h.repo.Tx(ctx, func(tx store.Repository) error {
			_, err := tx.NextSeq(ctx, g.id)
			return err
		}); err != nil {
			t.Fatalf("NextSeq: %v", err)
		}
		h.appendHandshake(t, g.id, seq, g.Epoch(), 1, []byte("commit"))
	}
	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	if out.Seq != 4 {
		t.Fatalf("the message took seq %d, want 4", out.Seq)
	}
	// The member has acknowledged the three handshakes and nothing else. Its cursor is above zero
	// and below the message floor — the shape every healthy catch-up has.
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, 3, g.Epoch()); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}

	rows, err := h.ds.Messages(ctx, g.id, g.session, 0, 10)
	if err != nil {
		t.Fatalf("nothing has been deleted in this group; the catch-up must be served: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != out.Seq {
		t.Fatalf("got %d rows, want the one message at seq %d", len(rows), out.Seq)
	}
}

// The hole the clause above must still catch: a cursor-floor prune is bounded by no age at all, so
// a group younger than MessageRetention CAN have lost a message. Below that floor the answer must
// be E_PRUNED, not a silently short list.
func TestACatchUpBelowACursorFloorPruneIsEPrunedInAYoungGroup(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.soloGroup(t)
	first, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	second, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("second Upload: %v", err)
	}
	// Every eligible cursor has passed the first message and only the first: delivery retention is
	// satisfied for it while the group is minutes old.
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, first.Seq, first.Epoch); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}
	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.MessagesPruned != 1 {
		t.Fatalf("the sweep deleted %d messages, want the one at seq %d", report.MessagesPruned, first.Seq)
	}

	_, err = h.ds.Messages(ctx, g.id, g.session, 0, 10)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_PRUNED" {
		t.Fatalf("a catch-up below the cursor-floor prune: got %v, want E_PRUNED", err)
	}
	if dsErr.Status != 410 {
		t.Errorf("status = %d, want 410", dsErr.Status)
	}
	rows, err := h.ds.Messages(ctx, g.id, g.session, first.Seq+1, 10)
	if err != nil {
		t.Fatalf("a catch-up from one past the deleted seq must be served: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != second.Seq {
		t.Fatalf("got %d rows, want the survivor at seq %d", len(rows), second.Seq)
	}
}

// `MinCursor` returning 0 has two meanings, and both must delete nothing rather than everything:
// an eligible member has acknowledged nothing yet (TestACursorlessMemberDeviceAndThePruneFloor),
// or NO ELIGIBLE DEVICE EXISTS. This is the second. The three ineligibility rules are what make it
// reachable while cursors are on file: here both cursors have passed the message and both devices
// are outside the 90-day horizon, so the floor is 0 and the young ciphertext stays.
func TestAGroupWithOnlyIneligibleCursorsKeepsItsCiphertext(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	laggard := h.laggardMember(t, g)

	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	// Both cursors sit ON the message, so an eligibility rule that did not fire would put the
	// floor at out.Seq and delete it. Both last moved 91 days ago and neither device has been seen
	// since, so none is eligible.
	for _, device := range []id.ID{g.device, laggard} {
		h.idleCursor(t, g, device, out.Seq, 91*24*time.Hour)
		h.unseenFor(t, device, 91*24*time.Hour)
	}

	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.MessagesPruned != 0 {
		t.Fatalf("the sweep deleted %d messages; no ELIGIBLE cursor has passed anything, "+
			"so delivery retention deletes nothing", report.MessagesPruned)
	}
	rows, err := h.ds.Messages(ctx, g.id, g.session, 0, 10)
	if err != nil {
		t.Fatalf("Messages: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != out.Seq {
		t.Fatalf("got %d rows, want the message the sweep must not have touched", len(rows))
	}
}

// Invariant 10 caps ciphertext at thirty days, and a group that invariant 11 closed is still
// ciphertext on the disk. `ListOpenGroups` is the wrong walk for retention: a closed group would
// never be swept again by either half, so its blobs would outlive the promise forever and no other
// path would ever reclaim them.
func TestAClosedGroupStillHasItsCiphertextPruned(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.soloGroup(t)
	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, out.Seq, out.Epoch); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}
	if err := h.repo.CloseGroup(ctx, g.id, h.clk.Now().Unix()); err != nil {
		t.Fatalf("CloseGroup: %v", err)
	}

	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := h.countRows(t, "mls_app_messages"); n != 0 {
		t.Fatalf("a closed group kept %d ciphertext rows; retention does not stop at close", n)
	}
}

// A device has no `device_cursors` row until its FIRST `AdvanceCursor` call. A current member in
// that state holds the floor at 0 while its device is seen inside the 90-day horizon (the next
// test); one UNSEEN past the horizon does not, and a cursor-floor sweep deletes ciphertext it never
// received. When it comes back — it connects, and posts an ordinary presence `AdvanceCursor(0)`,
// which the endpoint keeps idempotent for retried and reordered posts — the floor recomputed at
// that moment is a different number from the floor the sweep actually deleted at, and it is
// lower. Its catch-up must still answer E_PRUNED: a silently short list, with no error and no
// resync, is the one thing this predicate exists to prevent.
func TestAQuietMemberIsToldItsCiphertextIsGoneRatherThanServedAShortList(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	quiet := h.silentMember(t, g)          // a genesis member with NO device_cursors row at all
	h.unseenFor(t, quiet, 91*24*time.Hour) // and past the horizon, so it does not hold the floor

	var last ds.UploadResult
	for range 5 {
		out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
		if err != nil {
			t.Fatalf("Upload: %v", err)
		}
		last = out
	}
	// Only the uploader acknowledges, and it is the only cursor ON FILE: the floor the sweep
	// deletes at is its own, and the unseen quiet member is not in the aggregate at all.
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, last.Seq, last.Epoch); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}
	// The survivor is uploaded BEFORE the sweep and above the uploader's cursor: the same sweep
	// proposes the inactivity Remove of the unseen member, and an outstanding delivery-service
	// proposal refuses every later upload (E_COMMIT_REQUIRED).
	survivor, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload of the survivor: %v", err)
	}
	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.MessagesPruned != 5 {
		t.Fatalf("the sweep deleted %d messages, want the 5 the uploader acknowledged: "+
			"the loss the quiet member has to be told about must be real", report.MessagesPruned)
	}

	// The quiet member connects, and makes its FIRST cursor write, at zero. It acknowledges
	// nothing. Either one drags a freshly recomputed MinCursor down to 0: being seen again does it
	// with or without the row, and the cursor write does it whatever `last_seen` says.
	h.seenNow(t, quiet)
	quietSession := h.sessions[quiet]
	if err := h.ds.AdvanceCursor(ctx, quietSession, g.id, 0, g.Epoch()); err != nil {
		t.Fatalf("the quiet member's first AdvanceCursor: %v", err)
	}
	if floor := h.pruneFloor(t, g); floor != 0 {
		t.Fatalf("the floor after the return = %d, want 0, below what the sweep deleted at", floor)
	}
	_, err = h.ds.Messages(ctx, g.id, quietSession, 0, 10)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_PRUNED" {
		t.Fatalf("the quiet member's catch-up from 0: got %v, want E_PRUNED — "+
			"5 application messages it was entitled to were deleted", err)
	}
	if dsErr.Status != 410 {
		t.Errorf("status = %d, want 410", dsErr.Status)
	}
	// A cursor contiguous with the surviving floor is still served, so the refusal above is the
	// hole talking and not a group-wide refusal.
	rows, err := h.ds.Messages(ctx, g.id, quietSession, survivor.Seq, 10)
	if err != nil {
		t.Fatalf("a catch-up from the first surviving seq must be served: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != survivor.Seq {
		t.Fatalf("got %d rows, want the survivor at seq %d", len(rows), survivor.Seq)
	}
}

// The same divergence through the other gap, and the reason the answer is a recorded high-water
// rather than a member-shaped `MinCursor`: a device away for 90 days is INELIGIBLE, so it does
// not hold the floor and the sweep deletes past it — and then it comes back. Connecting moves its
// `last_seen` inside the horizon again, and so does its first acknowledgement its cursor's
// `updated`; either puts it in a floor recomputed at that moment, at the low seq its cursor row
// was left at. What the sweep deleted does not un-happen, and the returning device must be told so.
func TestAReturningIdleDeviceIsToldItsCiphertextIsGone(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	idle := h.laggardMember(t, g)          // a cursor row at 0
	h.awayFor(t, g, idle, 91*24*time.Hour) // neither moved nor seen inside the horizon

	h.uploadThree(t, g)
	// The survivor is uploaded BEFORE the sweep and above the uploader's cursor: the same sweep
	// proposes the inactivity Remove of the unseen device, and an outstanding delivery-service
	// proposal refuses every later upload (E_COMMIT_REQUIRED).
	survivor, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload of the survivor: %v", err)
	}
	if n := h.sweepPruned(t); n != 3 {
		t.Fatalf("the sweep deleted %d messages, want the 3 the idle device did not hold", n)
	}

	// It comes back: the gateway records the connection, and its first acknowledgement follows.
	h.seenNow(t, idle)
	idleSession := h.sessions[idle]
	if err := h.ds.AdvanceCursor(ctx, idleSession, g.id, 0, g.Epoch()); err != nil {
		t.Fatalf("the returning device's AdvanceCursor: %v", err)
	}
	if floor := h.pruneFloor(t, g); floor != 0 {
		t.Fatalf("the floor after the return = %d, want 0, below what the sweep deleted at", floor)
	}
	_, err = h.ds.Messages(ctx, g.id, idleSession, 0, 10)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_PRUNED" {
		t.Fatalf("the returning device's catch-up from 0: got %v, want E_PRUNED — "+
			"3 application messages were deleted while it was away", err)
	}
	rows, err := h.ds.Messages(ctx, g.id, idleSession, survivor.Seq, 10)
	if err != nil {
		t.Fatalf("a catch-up from the first surviving seq must be served: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != survivor.Seq {
		t.Fatalf("got %d rows, want the survivor at seq %d", len(rows), survivor.Seq)
	}
}

// The high-water only ever rises. The sweep's floor is a MINIMUM over eligible cursors, so it
// falls whenever a device behind the stream becomes eligible — and a later, lower floor must not
// un-say what an earlier, higher one deleted. Seqs 1-2 here are handshakes and 3-5 messages, so a
// high-water walked back to 2 would find the window fully covered by the handshake log and serve a
// silently short list.
func TestTheRetentionHighWaterNeverWalksBack(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	behind := h.laggardMember(t, g)

	// Seqs 1-2 are handshakes, burned on the group's counter exactly as Commit burns them.
	for seq := uint64(1); seq <= 2; seq++ {
		if err := h.repo.Tx(ctx, func(tx store.Repository) error {
			_, err := tx.NextSeq(ctx, g.id)
			return err
		}); err != nil {
			t.Fatalf("NextSeq: %v", err)
		}
		h.appendHandshake(t, g.id, seq, g.Epoch(), 1, []byte("commit"))
	}
	if last := h.uploadThree(t, g)[2]; last.Seq != 5 {
		t.Fatalf("the last message took seq %d, want 5", last.Seq)
	}
	// The device behind the stream was neither seen nor acknowledging for 91 days, so it is not
	// eligible yet and the first sweep deletes at seq 5. The survivor goes up before that sweep,
	// above the uploader's cursor: the sweep also proposes the unseen device's inactivity Remove,
	// and an outstanding delivery-service proposal refuses every later upload (E_COMMIT_REQUIRED).
	h.awayFor(t, g, behind, 91*24*time.Hour)
	survivor, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload of the survivor: %v", err)
	}
	if n := h.sweepPruned(t); n != 3 {
		t.Fatalf("the first sweep deleted %d messages, want 3", n)
	}

	// It comes back and acknowledges the two handshakes, which puts the NEXT sweep's floor at 2 —
	// below the 5 the first one deleted at.
	h.seenNow(t, behind)
	if err := h.ds.AdvanceCursor(ctx, h.sessions[behind], g.id, 2, g.Epoch()); err != nil {
		t.Fatalf("the returning device's AdvanceCursor: %v", err)
	}
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("second Sweep: %v", err)
	}

	_, err = h.ds.Messages(ctx, g.id, h.sessions[behind], 0, 10)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_PRUNED" {
		t.Fatalf("a catch-up from 0 after the lower second floor: got %v, want E_PRUNED — "+
			"the three messages the first sweep deleted are still gone", err)
	}
	rows, err := h.ds.Messages(ctx, g.id, h.sessions[behind], survivor.Seq, 10)
	if err != nil {
		t.Fatalf("a catch-up from the first surviving seq must be served: %v", err)
	}
	if len(rows) != 1 || rows[0].Seq != survivor.Seq {
		t.Fatalf("got %d rows, want the survivor at seq %d", len(rows), survivor.Seq)
	}
}

// Task 10 (Jonas, 2026-12-24, "count cursorless as 0"): the floor is the minimum over every
// eligible CURRENT MEMBER device, and a member device with no cursor row counts as 0. Before this a
// member that had never posted a cursor was absent from the aggregate, so the sweep pruned past it
// and its first catch-up read E_PRUNED for good — the Bot release-post failure on main, where a Bot
// that joined a channel group had not posted its first cursor when the humans' cursors passed its
// own two posts. A cursorless member is eligible on the cursor rule's other terms (device not
// revoked, user not disabled) with the device's `last_seen` as its horizon.
func TestACursorlessMemberDeviceAndThePruneFloor(t *testing.T) {
	t.Run("a_member_device_with_no_cursor_holds_the_floor_at_zero", func(t *testing.T) {
		h := newDSHarness(t)
		g := h.group(t)
		h.silentMember(t, g) // seen now, never posted a cursor
		h.uploadThree(t, g)
		if n := h.sweepPruned(t); n != 0 {
			t.Fatalf("the sweep deleted %d messages; a current member with no cursor has read none "+
				"of them and holds the floor at 0", n)
		}
		if n := h.countRows(t, "mls_app_messages"); n != 3 {
			t.Fatalf("%d messages left, want all 3", n)
		}
	})

	for _, c := range []struct {
		name string
		make func(h *dsHarness, t *testing.T, g *dsMessageGroup, silent id.ID)
	}{
		{"a_cursorless_member_unseen_past_the_horizon_does_not_hold_the_floor",
			func(h *dsHarness, t *testing.T, _ *dsMessageGroup, silent id.ID) {
				h.unseenFor(t, silent, 91*24*time.Hour)
			}},
		{"a_removed_member_without_a_cursor_does_not_hold_the_floor",
			func(h *dsHarness, t *testing.T, g *dsMessageGroup, silent id.ID) {
				h.removeMember(t, g, silent)
			}},
		{"a_revoked_cursorless_device_does_not_hold_the_floor",
			func(h *dsHarness, t *testing.T, _ *dsMessageGroup, silent id.ID) {
				h.revokeDevice(t, silent)
			}},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			silent := h.silentMember(t, g)
			c.make(h, t, g, silent)
			h.uploadThree(t, g)
			if n := h.sweepPruned(t); n != 3 {
				t.Fatalf("the sweep deleted %d messages, want 3: the floor is the uploader's cursor, "+
					"and an ineligible cursorless member must not hold it", n)
			}
		})
	}
}

// Task 10's two fix rounds (Jonas, 2026-12-24): a current member device holds the floor while it
// is SEEN OR ACKNOWLEDGING inside the 90-day horizon. Either one is enough, and each covers a case
// the other loses.
//
//   - Seen (`devices.last_seen`), with an idle cursor. A cursor's `updated` moves only when the
//     device acknowledges at or above its last seq, so in a group silent for 91 days EVERY cursor is idle.
//     Measured by `updated` alone, the next message was pruned as soon as its sender's device
//     acknowledged it, and a member that was offline for those minutes read E_PRUNED.
//   - Acknowledging (the cursor's `updated`), with a stale `last_seen`. A device is reading when
//     its cursor moves, whatever the gateway last recorded about its connection. Measured by
//     `last_seen` alone (fix round 1), a device whose connection outlived the horizon stopped
//     holding the floor while it was reading.
//
// A member that is neither is away, and one abandoned phone must not pin a community's storage.
func TestAMemberDeviceHoldsTheFloorWhileItIsSeenOrAcknowledging(t *testing.T) {
	// heldAtTheFirstMessage asserts the sweep deleted the one message the member has acknowledged
	// and kept the two past its cursor.
	heldAtTheFirstMessage := func(t *testing.T, h *dsHarness, g *dsMessageGroup, sent [3]ds.UploadResult) {
		t.Helper()
		if n := h.sweepPruned(t); n != 1 {
			t.Fatalf("the sweep deleted %d messages, want the 1 the member has acknowledged: "+
				"it holds the floor at its cursor", n)
		}
		rows, err := h.repo.ListAppMessages(context.Background(), g.id, 0, 10)
		if err != nil {
			t.Fatalf("ListAppMessages: %v", err)
		}
		if len(rows) != 2 || rows[0].Seq != sent[1].Seq || rows[1].Seq != sent[2].Seq {
			t.Fatalf("got %d messages left, want the two past the member's cursor", len(rows))
		}
	}

	t.Run("a_seen_device_with_an_idle_cursor_still_holds_the_floor", func(t *testing.T) {
		h := newDSHarness(t)
		g := h.group(t)
		reader := h.silentMember(t, g) // seen now
		sent := h.uploadThree(t, g)
		// The reader acknowledged the first message 91 days ago and nothing since.
		h.idleCursor(t, g, reader, sent[0].Seq, 91*24*time.Hour)
		heldAtTheFirstMessage(t, h, g, sent)
	})

	t.Run("a_member_with_a_fresh_cursor_and_a_stale_last_seen_still_holds_the_floor", func(t *testing.T) {
		h := newDSHarness(t)
		g := h.group(t)
		reader := h.silentMember(t, g)
		sent := h.uploadThree(t, g)
		// The reader acknowledges the first message now, over a connection the gateway last
		// recorded 91 days ago.
		h.unseenFor(t, reader, 91*24*time.Hour)
		if err := h.ds.AdvanceCursor(context.Background(), h.sessions[reader], g.id, sent[0].Seq, sent[0].Epoch); err != nil {
			t.Fatalf("the reader's AdvanceCursor: %v", err)
		}
		heldAtTheFirstMessage(t, h, g, sent)
	})

	t.Run("a_member_neither_seen_nor_acknowledging_does_not_hold_the_floor", func(t *testing.T) {
		h := newDSHarness(t)
		g := h.group(t)
		gone := h.laggardMember(t, g)
		h.awayFor(t, g, gone, 91*24*time.Hour)
		h.uploadThree(t, g)
		if n := h.sweepPruned(t); n != 3 {
			t.Fatalf("the sweep deleted %d messages, want 3: a device that was neither seen nor "+
				"acknowledging for 91 days does not hold the floor", n)
		}
	})
}

// ---------------------------------------------------------------- retention harness

// silentMember is a SECOND current member device of the fixture group, of a different user from
// the uploader, with the `users` and `devices` rows the eligibility joins read and — the point —
// NO `device_cursors` row at all. That is what every member looks like before its first
// POST /cursor: `MinCursor` counts it as 0 while its device is seen inside the horizon.
//
// The user must differ from the uploader's: the disabled-user case disables the whole account, and
// a shared user would take the uploader's own cursor out of the floor with it.
func (h *dsHarness) silentMember(t *testing.T, g *dsMessageGroup) id.ID {
	t.Helper()
	ctx := context.Background()
	members, err := h.repo.ListMembers(ctx, g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for _, m := range members {
		if m.DeviceID == g.device || m.UserID == g.session.UserID || m.RemovedEpoch != nil {
			continue
		}
		h.account(t, m.UserID, m.DeviceID)
		if h.sessions == nil {
			h.sessions = map[id.ID]auth.Session{}
		}
		h.sessions[m.DeviceID] = auth.Session{
			UserID: m.UserID, DeviceID: m.DeviceID, Scope: auth.ScopeEnrolled,
		}
		h.trimMembers(t, g, m.DeviceID)
		return m.DeviceID
	}
	t.Fatal("the fixture has no second member of another user")
	return id.ID{}
}

// laggardMember is `silentMember` that HAS spoken: the same second member with a live cursor that
// has acknowledged nothing. It is what "one device is behind the stream" looks like in SQL. A row
// at zero and no row hold the prune floor alike (Task 10, 2026-12-24: a cursorless current member
// counts as 0). A row adds a second way to stay eligible: the member's `last_seen` or the row's
// `updated` inside the horizon, where no row has `last_seen` alone.
func (h *dsHarness) laggardMember(t *testing.T, g *dsMessageGroup) id.ID {
	t.Helper()
	device := h.silentMember(t, g)
	if err := h.repo.PutCursor(context.Background(), device, g.id, 0, g.Epoch(),
		h.clk.Now().Unix()); err != nil {
		t.Fatalf("PutCursor: %v", err)
	}
	return device
}

// uploadThree puts three messages in the group and moves the uploader's cursor past all of them, so
// the uploader alone would put the floor on the last one. It answers the three in seq order.
func (h *dsHarness) uploadThree(t *testing.T, g *dsMessageGroup) [3]ds.UploadResult {
	t.Helper()
	ctx := context.Background()
	var sent [3]ds.UploadResult
	for i := range sent {
		out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
		if err != nil {
			t.Fatalf("Upload: %v", err)
		}
		sent[i] = out
	}
	if err := h.ds.AdvanceCursor(ctx, g.session, g.id, sent[2].Seq, sent[2].Epoch); err != nil {
		t.Fatalf("AdvanceCursor: %v", err)
	}
	return sent
}

// sweepPruned runs one sweep and answers how many application messages it deleted.
func (h *dsHarness) sweepPruned(t *testing.T) int64 {
	t.Helper()
	report, err := h.ds.Sweep(context.Background())
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	return report.MessagesPruned
}

// pruneFloor is the cursor floor a sweep run at this moment would delete the group's ciphertext at.
func (h *dsHarness) pruneFloor(t *testing.T, g *dsMessageGroup) uint64 {
	t.Helper()
	activeSince := h.clk.Now().Add(-ds.DefaultPolicy().InactivityRemove).Unix()
	floor, err := h.repo.MinCursor(context.Background(), g.id, activeSince)
	if err != nil {
		t.Fatalf("MinCursor: %v", err)
	}
	return floor
}

// trimMembers marks every leaf of the fixture group removed except the uploader's and keep's. The
// committed fixture group has some 1,500 leaves with no `devices` row, and a current member with
// no `devices` row holds the prune floor at 0 (the conservative direction, MinCursor), so a
// retention test that wants the floor to be the cursors it writes says which members exist.
func (h *dsHarness) trimMembers(t *testing.T, g *dsMessageGroup, keep ...id.ID) {
	t.Helper()
	ctx := context.Background()
	members, err := h.repo.ListMembers(ctx, g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	epoch := g.Epoch()
	for i := range members {
		if members[i].DeviceID == g.device || slices.Contains(keep, members[i].DeviceID) {
			continue
		}
		members[i].RemovedEpoch = &epoch
	}
	if err := h.repo.ReplaceMembers(ctx, g.id, epoch, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
}

// soloGroup is the fixture group with the uploader as its only current member.
func (h *dsHarness) soloGroup(t *testing.T) *dsMessageGroup {
	t.Helper()
	g := h.group(t)
	h.trimMembers(t, g)
	return g
}

// unseenFor puts a device's `last_seen` at `age` ago: the activity the 90-day inactivity removal
// reads, and one of the two the prune floor reads. Past InactivityRemove it makes a member with no
// cursor row ineligible. A member with a cursor row stays eligible while that row's `updated` is
// inside the horizon (awayFor ages both).
func (h *dsHarness) unseenFor(t *testing.T, device id.ID, age time.Duration) {
	t.Helper()
	if err := h.repo.TouchDevice(context.Background(), device, h.clk.Now().Add(-age).Unix()); err != nil {
		t.Fatalf("TouchDevice: %v", err)
	}
}

// awayFor is the third ineligibility when age is past InactivityRemove, after revokeDevice and
// disableUserOf: the device was neither seen nor acknowledging for that long. It puts the device's
// `last_seen` at `age` ago and, when the device has a cursor row in the group, leaves the row at
// its seq as one that last moved then.
func (h *dsHarness) awayFor(t *testing.T, g *dsMessageGroup, device id.ID, age time.Duration) {
	t.Helper()
	h.unseenFor(t, device, age)
	cur, err := h.repo.GetCursor(context.Background(), device, g.id)
	if errors.Is(err, store.ErrNotFound) {
		return
	}
	if err != nil {
		t.Fatalf("GetCursor: %v", err)
	}
	h.idleCursor(t, g, device, cur.LastSeq, age)
}

// seenNow is the device connecting: the gateway writes `last_seen` when it sends `ready` or
// `resumed`, and once a day while the connection stays up.
func (h *dsHarness) seenNow(t *testing.T, device id.ID) {
	t.Helper()
	h.unseenFor(t, device, 0)
}

// removeMember marks one device's leaf removed in the group's member table. Only a test writes
// that shape: a committed Remove DELETES the row, because `replaceMembersTx` rewrites the table
// from the MLS state and no production code sets `removed_epoch`. The column and the query's
// `removed_epoch IS NULL` filter exist all the same, and this is what pins the filter.
func (h *dsHarness) removeMember(t *testing.T, g *dsMessageGroup, device id.ID) {
	t.Helper()
	ctx := context.Background()
	members, err := h.repo.ListMembers(ctx, g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	epoch := g.Epoch()
	found := false
	for i := range members {
		if members[i].DeviceID == device {
			members[i].RemovedEpoch = &epoch
			found = true
		}
	}
	if !found {
		t.Fatal("removeMember: the device is not a current member")
	}
	if err := h.repo.ReplaceMembers(ctx, g.id, epoch, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
}

// revokeDevice is the first ineligibility: the device's credential is gone, so nothing will ever
// fetch on its behalf again.
func (h *dsHarness) revokeDevice(t *testing.T, device id.ID) {
	t.Helper()
	if err := h.repo.RevokeDevice(context.Background(), device, h.clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
}

// disableUserOf is the second: the whole account is disabled, so none of its devices may fetch.
func (h *dsHarness) disableUserOf(t *testing.T, device id.ID) {
	t.Helper()
	ctx := context.Background()
	row, err := h.repo.GetDevice(ctx, device)
	if err != nil {
		t.Fatalf("GetDevice: %v", err)
	}
	at := h.clk.Now().Unix()
	if err := h.repo.SetUserDisabled(ctx, row.UserID, &at); err != nil {
		t.Fatalf("SetUserDisabled: %v", err)
	}
}

// idleCursor writes the device's cursor at seq as one that last moved `age` ago. Alone that makes
// no SEEN member ineligible: a cursor's `updated` is the whole horizon only of a row whose device
// is not a current member, or has no `devices` row.
func (h *dsHarness) idleCursor(t *testing.T, g *dsMessageGroup, device id.ID, seq uint64, age time.Duration) {
	t.Helper()
	if err := h.repo.PutCursor(context.Background(), device, g.id, seq, g.Epoch(),
		h.clk.Now().Add(-age).Unix()); err != nil {
		t.Fatalf("PutCursor: %v", err)
	}
}

// setExpires writes one message's ARCHIVAL deadline. `expires` is a column no Plan-1 path fills —
// `Upload` writes NULL and the community policy that sets it is Plan 2's — and `store.Messages`
// has no method for it (ID1 fixes that method set), so the row is updated straight on the
// harness's database file, exactly as `countRows` reads straight off it.
func (h *dsHarness) setExpires(t *testing.T, g *dsMessageGroup, seq uint64, at time.Time) {
	t.Helper()
	db, err := sqlite.OpenWrite(h.path)
	if err != nil {
		t.Fatalf("sqlite.OpenWrite: %v", err)
	}
	defer func() { _ = db.Close() }()
	res, err := db.ExecContext(t.Context(),
		`UPDATE mls_app_messages SET expires = ? WHERE group_id = ? AND seq = ?`,
		at.Unix(), g.id, int64(seq))
	if err != nil {
		t.Fatalf("UPDATE expires: %v", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		t.Fatalf("RowsAffected: %v", err)
	}
	if n != 1 {
		t.Fatalf("UPDATE expires touched %d rows, want 1", n)
	}
}

func TestASweepStillPrunesHandshakesWhenTheClosedGroupVoidFails(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	h.appendHandshake(t, reg.GroupID, 1, 6, 1, []byte("expired"))
	h.clk.Advance(31 * 24 * time.Hour)
	h.repo.failNext("ListClosedGroupLiveProposals")
	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.HandshakesPruned != 1 {
		t.Fatalf("HandshakesPruned = %d, want 1", report.HandshakesPruned)
	}
	rows, err := h.repo.ListHandshakes(ctx, reg.GroupID, 0, 100)
	if err != nil || len(rows) != 0 {
		t.Fatalf("handshakes after Sweep = %v, %v, want none", rows, err)
	}
}

// liveChannel gives the fixture group's target a real, live channel row. The harness's channels
// are a fake (fakeChannels), so a group has no channels row unless a test makes one, and only a
// text group whose channel is live keeps fingerprint rows (Part C wave 1). The channel is a text
// channel of the group's community, or a DM when the group has none.
func (h *dsHarness) liveChannel(t *testing.T, g *dsMessageGroup) id.ID {
	t.Helper()
	ctx := context.Background()
	row, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatalf("GetGroup: %v", err)
	}
	ch := store.ChannelRow{
		ID: row.TargetID, Kind: 3, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1,
		Created: h.clk.Now().Unix(),
	}
	if row.CommunityID != nil {
		if _, err := h.repo.GetCommunity(ctx, *row.CommunityID); errors.Is(err, store.ErrNotFound) {
			if err := h.repo.CreateCommunity(ctx, store.CommunityRow{
				ID: *row.CommunityID, Owner: g.session.UserID, Name: "c", PolicyJSON: []byte(`{}`),
				PolicyVersion: 1, Created: h.clk.Now().Unix(),
			}); err != nil {
				t.Fatalf("CreateCommunity: %v", err)
			}
		} else if err != nil {
			t.Fatalf("GetCommunity: %v", err)
		}
		c := *row.CommunityID
		ch.CommunityID, ch.Kind, ch.Name = &c, 0, "text"
	}
	if err := h.repo.CreateChannel(ctx, ch); err != nil {
		t.Fatalf("CreateChannel: %v", err)
	}
	return ch.ID
}

// The fingerprint row (Part C wave 1) outlives the ciphertext: 31 days on, the sweep has deleted
// the message, and the row still answers with exactly the six values the upload produced.
func TestAFingerprintOutlivesItsCiphertext(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	channel := h.liveChannel(t, g)
	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	stored, err := h.repo.GetAppMessage(ctx, g.id, out.Seq)
	if err != nil {
		t.Fatalf("GetAppMessage before the sweep: %v", err)
	}
	if len(stored.CommitmentC) != 32 {
		t.Fatalf("the stored commitment is %d bytes, want 32", len(stored.CommitmentC))
	}

	h.clk.Advance(31 * 24 * time.Hour)
	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.MessagesPruned != 1 {
		t.Fatalf("the sweep pruned %d messages, want the one upload", report.MessagesPruned)
	}
	if _, err := h.repo.GetAppMessage(ctx, g.id, out.Seq); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("GetAppMessage after the sweep = %v, want ErrNotFound", err)
	}
	rows, err := h.repo.ListFingerprints(ctx, g.id, 0, 0, 100)
	if err != nil {
		t.Fatalf("ListFingerprints: %v", err)
	}
	if len(rows) != 1 {
		t.Fatalf("ListFingerprints = %d rows, want the one upload's", len(rows))
	}
	f := rows[0]
	if f.GroupID != g.id || f.ChannelID != channel || f.Seq != out.Seq || f.Epoch != out.Epoch ||
		f.UploaderDevice != g.session.DeviceID || !bytes.Equal(f.CommitmentC, stored.CommitmentC) ||
		!bytes.Equal(f.FrankingTag, out.FrankingTag) || f.RecvTS != int64(out.RecvTS) ||
		f.FrankingKeyID != stored.FrankingKeyID {
		t.Fatalf("the fingerprint row = %+v, want seq %d, epoch %d, uploader %v, C %x, T %x, recv_ts %d",
			f, out.Seq, out.Epoch, g.session.DeviceID, stored.CommitmentC, out.FrankingTag, out.RecvTS)
	}
}

// A delete tombstones the message and keeps its fingerprint row (the controller's call: the row
// goes only with the channel).
func TestADeleteKeepsTheFingerprint(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	h.liveChannel(t, g)
	out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload: %v", err)
	}
	if err := h.ds.DeleteMessage(ctx, g.session, g.id, out.Seq); err != nil {
		t.Fatalf("DeleteMessage: %v", err)
	}
	stored, err := h.repo.GetAppMessage(ctx, g.id, out.Seq)
	if err != nil || stored.DeletedAt == nil || stored.Blob != nil {
		t.Fatalf("GetAppMessage after the delete = %+v, %v; want a tombstone", stored, err)
	}
	rows, err := h.repo.ListFingerprints(ctx, g.id, out.Seq, 0, 100)
	if err != nil || len(rows) != 1 || rows[0].Seq != out.Seq || !bytes.Equal(rows[0].FrankingTag, out.FrankingTag) {
		t.Fatalf("ListFingerprints after the delete = %+v, %v; want the deleted message's row", rows, err)
	}
}

// A text group with no live channel row keeps no fingerprint row, and its upload is still accepted.
// The case is not expected in production, so it is logged with ids only.
func TestAnUploadWithoutALiveChannelKeepsNoFingerprint(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	var logged bytes.Buffer
	d, err := ds.New(ds.Options{
		Store: h.repo, Wasm: h.wasm, Gateway: h.gw, Clock: h.clk,
		Keys: testInstanceKeys(t), Policy: ds.DefaultPolicy(), Channels: h.channels, ACL: h.acl,
		Log: slog.New(slog.NewTextHandler(&logged, &slog.HandlerOptions{Level: slog.LevelWarn})),
	})
	if err != nil {
		t.Fatalf("ds.New: %v", err)
	}
	t.Cleanup(func() { _ = d.Shutdown(context.Background()) })
	if _, err := d.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0); err != nil {
		t.Fatalf("Upload: %v", err)
	}
	rows, err := h.repo.ListFingerprints(ctx, g.id, 0, 0, 100)
	if err != nil || len(rows) != 0 {
		t.Fatalf("ListFingerprints = %+v, %v; want none without a channel row", rows, err)
	}
	row, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatalf("GetGroup: %v", err)
	}
	line := logged.String()
	if !strings.Contains(line, "level=WARN") || !strings.Contains(line, "no live channel") ||
		!strings.Contains(line, "group="+g.id.String()) || !strings.Contains(line, "channel="+row.TargetID.String()) ||
		strings.Count(line, "\n") != 1 {
		t.Fatalf("the log = %q, want one warning naming the group and the channel", line)
	}
}
