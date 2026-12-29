package ds_test

import (
	"context"
	"errors"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// An epoch with a withdrawn Add is ended: each device online is asked for a commit, then each to come back by
// external commit, and after that each once an hour. A new epoch ends the questions.
func TestTheEpochOfAWithdrawnAddIsEnded(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.group(t)
	one, two := h.connectable(t, g, 3), h.connectable(t, g, 5)
	h.online(one.DeviceID, two.DeviceID)
	// sweep answers which of the two was asked after a wait.
	sweep := func(after time.Duration) *auth.Session {
		t.Helper()
		h.later(after, one, two)
		if _, err := ds.SweepProposalsForTest(h.ds, ctx); err != nil {
			t.Fatalf("SweepProposals: %v", err)
		}
		var who *auth.Session
		for _, s := range []auth.Session{one, two} {
			if n := h.commitNeededFrames(t, s.DeviceID); n > 0 {
				if who != nil {
					t.Fatal("both devices were asked at once")
				}
				who = &s
			}
		}
		return who
	}
	// reads is what the device reads then: an item that asks for a commit, a refusal that makes it resync,
	// or neither.
	reads := func(s auth.Session) (item, resync bool) {
		t.Helper()
		got, err := h.ds.Proposals(ctx, g.id, s)
		if hasCode(err, "E_LEAF_NOT_CURRENT") {
			return false, true
		}
		if err != nil {
			t.Fatalf("Proposals: %v", err)
		}
		for _, p := range got {
			item = item || p.Row.Kind == 0
		}
		return item, false
	}

	ref := h.putDSAddProposal(t, g.id, g.epoch)
	if err := h.repo.VoidProposal(ctx, g.id, ref, h.clk.Now().Unix()); err != nil {
		t.Fatalf("VoidProposal: %v", err)
	}
	if sweep(0) != nil {
		t.Fatal("asked in the sweep that withdrew the Add")
	}
	first := sweep(time.Minute)
	if first == nil {
		t.Fatal("nobody was asked")
	}
	other := one
	if first.DeviceID == one.DeviceID {
		other = two
	}
	if item, resync := reads(other); item || resync {
		t.Error("the device that was not asked is given the question")
	}
	if item, resync := reads(*first); !item || resync {
		t.Errorf("the first question: item %t, resync %t; want the item", item, resync)
	}
	if item, resync := reads(*first); item || resync {
		t.Error("one question is given twice")
	}
	if sweep(4*time.Minute) != nil {
		t.Error("asked again while the question stands")
	}
	second := sweep(time.Minute)
	if second == nil || second.DeviceID != other.DeviceID {
		t.Fatalf("the second question went to %v, want the other device", second)
	}
	if item, resync := reads(*second); !item || resync {
		t.Errorf("the second question: item %t, resync %t; want the item", item, resync)
	}
	for i, want := range []*auth.Session{first, second} {
		got := sweep(5 * time.Minute)
		if got == nil || got.DeviceID != want.DeviceID {
			t.Fatalf("question %d went to %v, want the devices in turn", i+3, got)
		}
		if item, resync := reads(*got); item || !resync {
			t.Errorf("question %d: item %t, resync %t; want a resync", i+3, item, resync)
		}
		if item, resync := reads(*got); item || resync {
			t.Error("the resync is asked for twice")
		}
	}
	if sweep(54*time.Minute) != nil {
		t.Error("a device that was asked for both is asked again within the hour")
	}
	if again := sweep(time.Minute); again == nil || again.DeviceID != first.DeviceID {
		t.Errorf("an hour later %v was asked, want the first device", again)
	}
	if err := h.repo.DeleteProposals(ctx, g.id, [][]byte{ref}); err != nil {
		t.Fatalf("DeleteProposals: %v", err)
	}
	if sweep(2*time.Hour) != nil {
		t.Error("asked though no Add is withdrawn")
	}
}

// withdrawnAdd puts a withdrawn Add into the group's epoch, of a KeyPackage that is good for so long.
func (h *dsHarness) withdrawnAdd(t *testing.T, g *dsMessageGroup, good time.Duration) (ref []byte) {
	t.Helper()
	spec := dstest.NewKeyPackageSpec(h.clk.Now())
	spec.NotAfter = h.clk.Now().Add(good)
	if good <= 0 {
		spec.NotBefore = spec.NotAfter.Add(-24 * time.Hour)
	}
	add := id.New()
	if err := errors.Join(h.repo.PutProposal(context.Background(), store.ProposalRow{
		GroupID: g.id, Ref: add[:], Epoch: g.epoch, Kind: uint8(mlswasi.ProposalAdd), KeyPackage: spec.Bytes(),
		ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400,
	}), h.repo.VoidProposal(context.Background(), g.id, add[:], h.clk.Now().Unix())); err != nil {
		t.Fatalf("a withdrawn Add: %v", err)
	}
	return add[:]
}

// endedAfter runs the sweep once a minute until one of the honest devices ends the epoch, and answers after how
// long that was. A device that is asked to commit does so only if commits is set.
// online is who is there at each minute, counted from the withdrawal.
func (h *dsHarness) endedAfter(t *testing.T, g *dsMessageGroup, honest []auth.Session, commits bool, online func(minute int)) (time.Duration, string) {
	t.Helper()
	ctx := context.Background()
	for minute := 1; minute <= 24*60; minute++ {
		h.clk.Advance(time.Minute)
		online(minute)
		if _, err := ds.SweepProposalsForTest(h.ds, ctx); err != nil {
			t.Fatalf("SweepProposals: %v", err)
		}
		for _, s := range honest {
			if !h.gw.Online(s.DeviceID) {
				continue
			}
			got, err := h.ds.Proposals(ctx, g.id, s)
			if hasCode(err, "E_LEAF_NOT_CURRENT") {
				return time.Duration(minute) * time.Minute, "came back"
			}
			if err != nil {
				t.Fatalf("Proposals: %v", err)
			}
			if commits && slices.ContainsFunc(got, func(p ds.Proposal) bool { return p.Row.Kind == 0 }) {
				return time.Duration(minute) * time.Minute, "committed"
			}
		}
	}
	t.Fatal("the epoch stands after a day")
	return 0, ""
}

// epochEndCases are what the clients can do about a withdrawn Add.
var epochEndCases = []struct {
	name    string
	good    time.Duration // the KeyPackage
	commits bool
	end     string
}{
	{"the package is good", 30 * day, true, "committed"},
	{"the package is good and no commit is built", 30 * day, false, "came back"},
	{"the package has ended", -time.Hour, false, "came back"},
}

// Whatever the number of devices online, one of them that does not answer does not keep an epoch with a withdrawn
// Add: the others are asked in their turn, within these times of the withdrawal, whichever of them is the silent one.
func TestASilentDeviceDoesNotKeepAnEpoch(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	var all []auth.Session
	for _, leaf := range []uint32{3, 5, 7, 9} {
		all = append(all, h.connectable(t, g, leaf))
	}
	worst := map[int][3]time.Duration{ // by devices online: for each of epochEndCases
		2: {6 * time.Minute, 16 * time.Minute, 6 * time.Minute},
		3: {6 * time.Minute, 21 * time.Minute, 6 * time.Minute},
		4: {6 * time.Minute, 26 * time.Minute, 6 * time.Minute},
	}
	for i, c := range epochEndCases {
		for n := 2; n <= len(all); n++ {
			var longest time.Duration
			for silent := range n {
				ref := h.withdrawnAdd(t, g, c.good)
				honest := slices.Concat(all[:silent], all[silent+1:n])
				after, end := h.endedAfter(t, g, honest, c.commits, func(int) { h.stay(all[:n]...) })
				if end != c.end {
					t.Errorf("%s, %d online: a device %s, want it to have %s", c.name, n, end, c.end)
				}
				longest = max(longest, after)
				h.endQuestions(t, g, ref)
			}
			if longest != worst[n][i] {
				t.Errorf("%s, %d online: the epoch ended after %v at most, want %v", c.name, n, longest, worst[n][i])
			}
		}
		// One device alone that does not answer: the next that comes, here after 30 minutes, ends the epoch.
		ref := h.withdrawnAdd(t, g, c.good)
		h.offline(all[1].DeviceID, all[2].DeviceID, all[3].DeviceID)
		after, end := h.endedAfter(t, g, all[1:2], true, func(minute int) {
			h.stay(all[0])
			if minute >= 30 {
				h.stay(all[1])
			}
		})
		if after > 35*time.Minute || c.good < 0 && end != "came back" {
			t.Errorf("%s: %v after the withdrawal the second device %s, want it by 5 minutes after it came", c.name, after, end)
		}
		h.endQuestions(t, g, ref)
		// And one device alone that answers.
		ref = h.withdrawnAdd(t, g, c.good)
		h.offline(all[1].DeviceID)
		if after, _ := h.endedAfter(t, g, all[:1], c.commits, func(int) { h.stay(all[0]) }); after > 6*time.Minute {
			t.Errorf("%s: a device alone ends the epoch after %v, want 6 minutes at most", c.name, after)
		}
		h.endQuestions(t, g, ref)
	}
}

// People are asked in turn, however many devices each has.
func TestThePeopleOfAGroupAreAskedInTurn(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	leaves := []uint32{3, 4, 5, 6, 7, 8, 9, 10}
	h.leavesOnlyOf(t, g, h.memberSession(t, g.id, 3).UserID, leaves...)
	var all []auth.Session
	for _, leaf := range append(leaves, 11) {
		all = append(all, h.connectable(t, g, leaf))
	}
	for i, want := range []time.Duration{6 * time.Minute, 46 * time.Minute, 6 * time.Minute} {
		c := epochEndCases[i]
		ref := h.withdrawnAdd(t, g, c.good)
		if after, _ := h.endedAfter(t, g, all[8:], c.commits, func(int) { h.stay(all...) }); after > want {
			t.Errorf("%s: the ninth device ends the epoch after %v, want %v at most", c.name, after, want)
		}
		h.endQuestions(t, g, ref)
	}
}

// When another Add is withdrawn and the first one is issued again, there are as many withdrawn ones as before; the
// end of the new one's KeyPackage counts all the same.
func TestTheEndOfAnotherWithdrawnPackageCounts(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	all := []auth.Session{h.connectable(t, g, 3), h.connectable(t, g, 5)}
	online := func(int) { h.stay(all...) }
	ref := h.withdrawnAdd(t, g, 30*day)
	if _, end := h.endedAfter(t, g, all, true, online); end != "committed" {
		t.Fatalf("a device %s, want it to have committed", end)
	}
	h.withdrawnAdd(t, g, -time.Hour)
	if err := h.repo.DeleteProposals(context.Background(), g.id, [][]byte{ref}); err != nil {
		t.Fatalf("DeleteProposals: %v", err)
	}
	if _, end := h.endedAfter(t, g, all, true, online); end != "came back" {
		t.Errorf("a device %s, want it to have come back", end)
	}
}

// stay keeps the devices connected while the clock moves on.
func (h *dsHarness) stay(devices ...auth.Session) {
	h.t.Helper()
	for _, s := range devices {
		h.offline(s.DeviceID)
		h.online(s.DeviceID)
	}
}

// endQuestions takes the withdrawn Add away, as the commit does, and with it the questions.
func (h *dsHarness) endQuestions(t *testing.T, g *dsMessageGroup, ref []byte) {
	t.Helper()
	if err := h.repo.DeleteProposals(context.Background(), g.id, [][]byte{ref}); err != nil {
		t.Fatalf("DeleteProposals: %v", err)
	}
	if _, err := ds.SweepProposalsForTest(h.ds, context.Background()); err != nil {
		t.Fatalf("SweepProposals: %v", err)
	}
}

// A member's own proposal that was withdrawn is in the clients' queues too.
func TestTheEpochOfAMembersWithdrawnProposalIsEnded(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	s := h.connectable(t, g, 3)
	ref, leaf := id.New(), uint32(5)
	if err := errors.Join(h.repo.PutProposal(context.Background(), store.ProposalRow{
		GroupID: g.id, Ref: ref[:], Epoch: g.epoch, Kind: uint8(mlswasi.ProposalRemove), Origin: 1, TargetLeaf: &leaf,
		ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400,
	}), h.repo.VoidProposal(context.Background(), g.id, ref[:], h.clk.Now().Unix())); err != nil {
		t.Fatalf("a withdrawn proposal: %v", err)
	}
	if after, end := h.endedAfter(t, g, []auth.Session{s}, true, func(int) { h.stay(s) }); after != time.Minute || end != "committed" {
		t.Errorf("after %v the device %s, want a commit after a minute", after, end)
	}
}

// The Bot commits nothing, and a device that the instance is removing cannot come back.
func TestWhoIsNotAskedToEndAnEpoch(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g := h.group(t)
	bot, leaving := h.connectable(t, g, 3), h.connectable(t, g, 5)
	h.markBot(bot.DeviceID)
	h.online(bot.DeviceID, leaving.DeviceID)
	if err := h.ds.ProposeRemove(ctx, g.id, 5, id.New()); err != nil {
		t.Fatalf("ProposeRemove: %v", err)
	}
	h.commitNeededFrames(t, bot.DeviceID) // of the Remove
	ref := h.putDSAddProposal(t, g.id, g.epoch)
	if err := h.repo.VoidProposal(ctx, g.id, ref, h.clk.Now().Unix()); err != nil {
		t.Fatalf("VoidProposal: %v", err)
	}
	h.clk.Advance(time.Hour)
	if _, err := ds.SweepProposalsForTest(h.ds, ctx); err != nil {
		t.Fatalf("SweepProposals: %v", err)
	}
	if n := h.commitNeededFrames(t, bot.DeviceID) + h.commitNeededFrames(t, leaving.DeviceID); n != 0 {
		t.Errorf("%d questions, want none", n)
	}
}
