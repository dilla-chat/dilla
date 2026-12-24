package ds_test

// protocol/01 § Cadence: "a device that has not connected for 90 days is removed from every group
// by a DS Remove proposal". The connection is the gateway's `ready` (gateway_touch_test.go in
// internal/gateway records it as the device's last_seen); the removal is the sweep's.

import (
	"context"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
)

// A member device unseen for more than 90 days gets one instance Remove of its leaf; a member seen
// inside the window keeps its leaf, and a second sweep does not propose the same removal twice.
func TestADeviceUnseenForNinetyDaysIsRemovedByTheInstance(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.groupWithMembers(t, 2)
	for i := range 2 {
		h.account(t, g.sessionOf(i).UserID, g.members[i])
	}

	h.clk.Advance(91 * 24 * time.Hour)
	// members[0] connected yesterday; members[1] has not connected since the account was made.
	if err := h.repo.TouchDevice(ctx, g.members[0], h.clk.Now().Add(-24*time.Hour).Unix()); err != nil {
		t.Fatalf("TouchDevice: %v", err)
	}

	report, err := h.ds.Sweep(ctx)
	if err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if report.InactiveRemoved < 1 {
		t.Fatalf("the sweep proposed %d inactivity Removes, want at least the unseen member's",
			report.InactiveRemoved)
	}
	targets := removeTargets(t, h, g)
	if !targets[g.leafOf(1)] {
		t.Fatalf("no instance Remove targets the unseen member's leaf %d: %v", g.leafOf(1), targets)
	}
	if targets[g.leafOf(0)] {
		t.Fatal("a member that connected yesterday must keep its leaf")
	}

	before := len(targets)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if after := len(removeTargets(t, h, g)); after != before {
		t.Fatalf("a second sweep changed the outstanding Removes from %d to %d; one is enough",
			before, after)
	}
}

// A device that connects is seen: the gateway's `ready` records last_seen, so a device that comes
// back after 91 days of silence is not removed by the sweep that follows its connection.
func TestADeviceThatConnectsIsNotRemovedForInactivity(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.groupWithMembers(t, 1)
	h.account(t, g.sessionOf(0).UserID, g.members[0])
	h.clk.Advance(91 * 24 * time.Hour)
	h.online(g.members[0])

	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if removeTargets(t, h, g)[g.leafOf(0)] {
		t.Fatal("a device that has just connected was proposed for removal for inactivity")
	}
}

// DS-2 of the server-half review: the sweep reads its members outside the group lock, so the leaf
// it read can hold another device by the time the Remove is built (a commit that removed the
// unseen device and added a newcomer at its index). The Remove names the device the sweep read and
// is refused when the leaf holds another one: the newcomer keeps its leaf.
func TestAnInactivityRemoveOfALeafReusedSinceTheReadIsRefused(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.groupWithMembers(t, 2)
	for i := range 2 {
		h.account(t, g.sessionOf(i).UserID, g.members[i])
	}
	h.clk.Advance(91 * 24 * time.Hour)
	if err := h.repo.TouchDevice(ctx, g.members[0], h.clk.Now().Add(-24*time.Hour).Unix()); err != nil {
		t.Fatalf("TouchDevice: %v", err)
	}
	newcomer := id.New()
	h.repo.reuseLeafAfterNextRead(t, g.id, g.leafOf(1), newcomer)
	if _, err := ds.RemoveInactiveForTest(h.ds, ctx); err != nil {
		t.Fatalf("removeInactive: %v", err)
	}
	for _, r := range h.instanceRemovesOf(t, g.id, g.leafOf(1)) {
		if r.TargetDevice != nil && *r.TargetDevice == newcomer {
			t.Fatalf("the inactivity Remove of %s landed on %s, which took leaf %d after the sweep read it",
				g.members[1].String()[:8], newcomer.String()[:8], g.leafOf(1))
		}
	}
	if n := len(h.instanceRemovesOf(t, g.id, g.leafOf(1))); n != 0 {
		t.Fatalf("%d instance Removes of the reused leaf, want none", n)
	}
}

// The inactivity removal and the prune floor agree about one device by construction (winter
// follow-ups Task 15, from the Task 10 re-review's check 5). The floor counts a current member
// device that was SEEN OR ACKNOWLEDGING inside the 90-day window (MinCursor). The removal read
// `last_seen` and the live connection alone, so in one state the two disagreed: a member whose
// cursor in the group moved inside the window while its `last_seen` was older. The floor held
// every message for that device and the same sweep proposed its leaf out.
//
// The ordinary path reaches that state, with no write failing. `last_seen` is written at `ready`,
// at `resumed` and once a day while the connection stays up, and a cursor moves whenever the
// device acknowledges in between. So a cursor can be up to about a day newer than its device's
// `last_seen` (more when a daily write failed), and a device that acknowledged after its
// connection's last write and then went away is, once its `last_seen` is 90 days old, in that
// state for as long as that lead. The removal now asks the floor's own question, the member's
// cursor in THAT group, before it proposes a stale and offline member out, so the two agree
// during it. Each case also asserts the floor's half: a member that keeps its leaf holds the
// floor at its cursor, and one that is proposed out does not hold it.
func TestTheInactivityRemovalAgreesWithThePruneFloor(t *testing.T) {
	const stale = 91 * 24 * time.Hour
	window := ds.DefaultPolicy().InactivityRemove
	for _, c := range []struct {
		name string
		// cursor writes the cursor the case names for a member whose last_seen is already stale.
		cursor      func(h *dsHarness, t *testing.T, g *dsMessageGroup, member id.ID, first ds.UploadResult)
		proposedOut bool
	}{
		{"a_stale_offline_member_with_a_fresh_cursor_is_not_proposed_out",
			func(h *dsHarness, t *testing.T, g *dsMessageGroup, member id.ID, first ds.UploadResult) {
				// It acknowledges the first message now, as a device that is reading does.
				if err := h.ds.AdvanceCursor(context.Background(), h.sessions[member], g.id, first.Seq, first.Epoch); err != nil {
					t.Fatalf("the member's AdvanceCursor: %v", err)
				}
			}, false},
		{"a_stale_offline_member_whose_cursor_moved_exactly_at_the_horizon_is_not_proposed_out",
			func(h *dsHarness, t *testing.T, g *dsMessageGroup, member id.ID, first ds.UploadResult) {
				h.idleCursor(t, g, member, first.Seq, window)
			}, false},
		{"a_stale_offline_member_whose_cursor_moved_a_second_before_the_horizon_is_proposed_out",
			func(h *dsHarness, t *testing.T, g *dsMessageGroup, member id.ID, first ds.UploadResult) {
				h.idleCursor(t, g, member, first.Seq, window+time.Second)
			}, true},
		{"a_stale_offline_member_with_no_cursor_is_proposed_out",
			func(*dsHarness, *testing.T, *dsMessageGroup, id.ID, ds.UploadResult) {}, true},
		{"a_stale_offline_member_with_a_fresh_cursor_in_another_group_only_is_proposed_out",
			func(h *dsHarness, t *testing.T, g *dsMessageGroup, member id.ID, first ds.UploadResult) {
				if err := h.repo.PutCursor(context.Background(), member, id.New(), first.Seq, first.Epoch,
					h.clk.Now().Unix()); err != nil {
					t.Fatalf("PutCursor in another group: %v", err)
				}
			}, true},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g := h.group(t)
			member := h.silentMember(t, g) // a current member, never connected in this harness
			sent := h.uploadThree(t, g)    // before the sweep: a proposed Remove freezes the group
			h.unseenFor(t, member, stale)
			c.cursor(h, t, g, member, sent[0])

			report, err := h.ds.Sweep(context.Background())
			if err != nil {
				t.Fatalf("Sweep: %v", err)
			}
			// The uploader is seen now and every other leaf of the fixture is trimmed, so the
			// member is the only one the removal can propose out.
			wantRemoved, wantPruned := 0, int64(1)
			if c.proposedOut {
				wantRemoved, wantPruned = 1, 3
			}
			if report.InactiveRemoved != wantRemoved {
				t.Fatalf("the sweep proposed %d inactivity Removes, want %d", report.InactiveRemoved, wantRemoved)
			}
			if report.MessagesPruned != wantPruned {
				t.Fatalf("the same sweep deleted %d messages, want %d: the floor counts a member "+
					"exactly while the removal keeps it", report.MessagesPruned, wantPruned)
			}
		})
	}
}

// removeTargets is every leaf an outstanding non-void instance Remove names at the group's epoch.
func removeTargets(t *testing.T, h *dsHarness, g *dsGroup) map[uint32]bool {
	t.Helper()
	rows, err := h.repo.ListProposals(context.Background(), g.id, g.epoch(t), false)
	if err != nil {
		t.Fatalf("ListProposals: %v", err)
	}
	out := map[uint32]bool{}
	for _, r := range rows {
		if r.Origin == 0 && r.Kind == uint8(mlswasi.ProposalRemove) && r.TargetLeaf != nil {
			out[*r.TargetLeaf] = true
		}
	}
	return out
}
