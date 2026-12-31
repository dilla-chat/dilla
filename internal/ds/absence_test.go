package ds_test

import (
	"context"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// absentCall is a call group two of whose devices dropped out: leaves 1 and 2 have a Remove for their absence.
type absentCall struct {
	*dsHarness
	group id.ID
	back  []id.ID
	asked [][]store.MemberRow
	// during runs while the delivery service asks who is back.
	during func()
}

func newAbsentCall(t *testing.T) *absentCall {
	t.Helper()
	c := &absentCall{dsHarness: newDSHarness(t)}
	reg, _ := c.mustRegister(t)
	c.group = reg.GroupID
	c.enrolLeaves(t, c.group, nil)
	members, err := c.repo.ListMembers(context.Background(), c.group)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for _, m := range members {
		c.acl.allow(m.UserID)
	}
	c.repo.markCall(c.group)
	c.restartWithBackInCall(c.answer)
	for leaf := range uint32(2) {
		c.drops(t, leaf+1)
	}
	return c
}

func (c *absentCall) answer(_ context.Context, _ id.ID, absent []store.MemberRow) []id.ID {
	c.asked = append(c.asked, absent)
	if c.during != nil {
		c.during()
	}
	return c.back
}

func (c *absentCall) member(t *testing.T, leaf uint32) store.MemberRow {
	t.Helper()
	members, err := c.repo.ListMembers(context.Background(), c.group)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for _, m := range members {
		if m.LeafIndex == leaf {
			return m
		}
	}
	t.Fatalf("no member at leaf %d", leaf)
	return store.MemberRow{}
}

func (c *absentCall) drops(t *testing.T, leaf uint32) {
	t.Helper()
	m := c.member(t, leaf)
	if err := c.ds.ProposeRemoveOfMember(context.Background(), c.group, leaf, m.DeviceID, m.AddedEpoch, id.New()); err != nil {
		t.Fatalf("ProposeRemoveOfMember: %v", err)
	}
}

func (c *absentCall) sweepAfterTheTTL(t *testing.T) {
	t.Helper()
	c.clk.Advance(31 * time.Second)
	if _, err := ds.SweepProposalsForTest(c.ds, context.Background()); err != nil {
		t.Fatalf("sweep: %v", err)
	}
}

// removing is which of the two leaves an outstanding instance Remove takes out.
func (c *absentCall) removing(t *testing.T) []uint32 {
	t.Helper()
	var leaves []uint32
	for _, r := range c.proposals(t, c.group, false) {
		if leaf := *r.TargetLeaf; leaf == 1 || leaf == 2 { // the user of leaf 1 has others
			leaves = append(leaves, leaf)
		}
	}
	slices.Sort(leaves)
	return leaves
}

func (c *absentCall) wantRemoving(t *testing.T, when string, want ...uint32) {
	t.Helper()
	if got := c.removing(t); !slices.Equal(got, want) {
		t.Errorf("%s: Removes of leaves %v stand, want %v", when, got, want)
	}
}

// protocol/02 invariant 6: a Remove for absence that ran out is not issued again when its device is back.
func TestTheRemoveOfADeviceThatIsBackInTheCallIsNotIssuedAgain(t *testing.T) {
	c := newAbsentCall(t)
	c.back = []id.ID{c.member(t, 1).DeviceID}
	c.wantRemoving(t, "at first", 1, 2)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after the TTL", 2)
	if len(c.asked) != 1 || len(c.asked[0]) != 2 {
		t.Errorf("asked %+v, want once about both", c.asked)
	}
	if n := len(c.proposals(t, c.group, true)); n != 2 {
		t.Errorf("%d rows, want 2: members hold the Remove that ran out", n)
	}

	// Neither a later sweep, nor a restart, nor the next epoch brings it back.
	c.back = nil
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after another TTL", 2)
	c.restartWithBackInCall(c.answer)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after a restart", 2)
	if err := ds.RedriveCallRemovesForTest(c.ds, context.Background(), c.group, 6, 6); err != nil {
		t.Fatalf("redrive: %v", err)
	}
	c.wantRemoving(t, "after the re-drive of a commit", 2)

	c.drops(t, 1)
	c.wantRemoving(t, "when it drops out again", 1, 2)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "while it stays away", 1, 2)
}

// Another reason to remove the device counts whether or not it is in the call.
func TestTheRemoveOfADeviceThatIsBackIsIssuedAgainForAnyOtherReason(t *testing.T) {
	for name, remove := range map[string]func(c *absentCall, m store.MemberRow) error{
		"by device": func(c *absentCall, m store.MemberRow) error {
			return c.ds.ProposeRemoveDevice(context.Background(), c.group, m.DeviceID, id.New())
		},
		"by leaf": func(c *absentCall, m store.MemberRow) error {
			return c.ds.ProposeRemove(context.Background(), c.group, m.LeafIndex, id.New())
		},
		"by leaf and device": func(c *absentCall, m store.MemberRow) error {
			return c.ds.ProposeRemoveOf(context.Background(), c.group, m.LeafIndex, m.DeviceID, id.New())
		},
	} {
		t.Run(name, func(t *testing.T) {
			c := newAbsentCall(t)
			m := c.member(t, 1)
			c.back = []id.ID{m.DeviceID}
			if err := remove(c, m); err != nil {
				t.Fatalf("the other Remove: %v", err)
			}
			c.drops(t, 1) // its absence does not take the other reason away
			c.sweepAfterTheTTL(t)
			c.wantRemoving(t, "after the TTL", 1, 2)
		})
	}
}

// mayNotStay is what takes a member's place in the call away, with the way back where there is one.
var mayNotStay = map[string]struct {
	now  func(*testing.T, *absentCall, store.MemberRow)
	undo func(*testing.T, *absentCall, store.MemberRow)
}{
	"quarantined": {now: func(t *testing.T, c *absentCall, m store.MemberRow) {
		if err := c.repo.QuarantineDevice(context.Background(), m.DeviceID, c.clk.Now().Unix(), "test"); err != nil {
			t.Fatalf("QuarantineDevice: %v", err)
		}
	}},
	"revoked": {now: func(t *testing.T, c *absentCall, m store.MemberRow) { c.revokeDevice(t, m.DeviceID) }},
	"of a deleted account": {now: func(t *testing.T, c *absentCall, m store.MemberRow) {
		if err := c.repo.TombstoneUser(context.Background(), m.UserID, c.clk.Now().Unix()); err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
	}},
	"unlisted": {now: func(t *testing.T, c *absentCall, m store.MemberRow) {
		members, err := c.repo.ListMembers(context.Background(), c.group)
		if err != nil {
			t.Fatalf("ListMembers: %v", err)
		}
		// The user's identity is that of their first leaf (enrolLeaves).
		first := members[slices.IndexFunc(members, func(o store.MemberRow) bool { return o.UserID == m.UserID })]
		other := id.New()
		c.publishNewer(t, first, other[:])
	}},
	"without access": {
		now:  func(_ *testing.T, c *absentCall, m store.MemberRow) { c.acl.forbid(m.UserID) },
		undo: func(_ *testing.T, c *absentCall, m store.MemberRow) { c.acl.allow(m.UserID) },
	},
}

func (c *absentCall) reconcile(t *testing.T) {
	t.Helper()
	if _, err := ds.ReconcileLeavesForTest(c.ds, context.Background()); err != nil {
		t.Fatalf("reconcile: %v", err)
	}
}

// A device that may not stay goes, back in the call or not, at whatever moment its place is taken away.
func TestADeviceThatMayNotStayIsRemovedThoughItIsBackInTheCall(t *testing.T) {
	for name, reason := range mayNotStay {
		t.Run(name+" while it is away", func(t *testing.T) {
			c := newAbsentCall(t)
			m := c.member(t, 1)
			c.back = []id.ID{m.DeviceID}
			reason.now(t, c, m)
			c.reconcile(t)
			if reason.undo != nil {
				reason.undo(t, c, m) // the Remove that was asked for meanwhile is owed still
			}
			c.drops(t, 1)
			c.sweepAfterTheTTL(t)
			c.wantRemoving(t, "after the TTL", 1, 2)
		})
		t.Run(name+" while the server asks", func(t *testing.T) {
			c := newAbsentCall(t)
			m := c.member(t, 1)
			c.back = []id.ID{m.DeviceID}
			c.during = func() { reason.now(t, c, m) }
			c.sweepAfterTheTTL(t)
			c.wantRemoving(t, "after the TTL", 1, 2)
		})
		t.Run(name+" once it is back", func(t *testing.T) {
			c := newAbsentCall(t)
			m := c.member(t, 1)
			c.back = []id.ID{m.DeviceID}
			c.sweepAfterTheTTL(t)
			c.wantRemoving(t, "after the TTL", 2)
			reason.now(t, c, m)
			c.reconcile(t)
			c.wantRemoving(t, "after the reconcile", 1, 2)
			c.sweepAfterTheTTL(t)
			c.wantRemoving(t, "after another TTL", 1, 2)
		})
	}
}

// Nobody can say whether the device may stay: its Remove is issued again, as before it was back.
func TestADeviceThatIsBackIsRemovedWhenItsAccessIsUnknown(t *testing.T) {
	c := newAbsentCall(t)
	m := c.member(t, 1)
	c.back = []id.ID{m.DeviceID}
	c.acl.failFor(m.UserID)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after the TTL", 1, 2)
}

// A Remove for another reason that has run out is owed still, and an absence noted then does not take its place.
func TestAnAbsenceDoesNotReplaceARemoveThatRanOut(t *testing.T) {
	c := newAbsentCall(t)
	m := c.member(t, 1)
	c.back = []id.ID{m.DeviceID}
	if err := c.ds.ProposeRemoveDevice(context.Background(), c.group, m.DeviceID, id.New()); err != nil {
		t.Fatalf("ProposeRemoveDevice: %v", err)
	}
	for _, r := range c.proposals(t, c.group, false) {
		if *r.TargetLeaf == 1 {
			if err := c.ds.Void(context.Background(), c.group, r.Ref); err != nil {
				t.Fatalf("Void: %v", err)
			}
		}
	}
	c.drops(t, 1)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after the TTL", 1, 2)
}

// The answer is about the absence that was asked about, and no group waits for it.
func TestADeviceThatDropsOutWhileTheServerAsksIsRemoved(t *testing.T) {
	c := newAbsentCall(t)
	c.back = []id.ID{c.member(t, 1).DeviceID}
	c.during = func() { c.drops(t, 1) } // it takes the group's lock
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after the TTL", 1, 2)
	c.during = nil
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "when it is back after that", 2)
}

func TestTheRemoveForAnAbsenceIsIssuedAgainAfterARestart(t *testing.T) {
	c := newAbsentCall(t)
	c.back = []id.ID{c.member(t, 1).DeviceID}
	c.restartWithBackInCall(c.answer)
	c.sweepAfterTheTTL(t)
	c.wantRemoving(t, "after the TTL", 1, 2)
}
