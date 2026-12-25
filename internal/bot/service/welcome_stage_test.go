package service

// Winter follow-ups, Task 14, fix round 1: what still stood in a Welcome's way.
//   - Review I-2: a text group its channel no longer names blocked its successor's Welcome for good.

import (
	"bytes"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/id"
)

// replaced is the fixture with its channel's text group replaced on the server: the channel names successor, and the
// Bot still holds the old group, in state. The old group's catch-up would be served; the successor is at sequence 5.
func replaced(t *testing.T, state uint64) (f *resyncFixture, successor id.ID) {
	t.Helper()
	f = newResyncFixture(t)
	f.s.pageErr = nil
	successor = membershipID(61)
	f.s.channels[0].TextGroupID = &successor
	f.n.row(f.group).State = state
	f.s.infos[successor] = &client.GroupInfo{Epoch: 3, Info: []byte{0x53}, TreeHash: bytes.Repeat([]byte{5}, 32), NextSequence: 6}
	f.n.welcomeTargets = map[id.ID]id.ID{successor: f.channel}
	return f, successor
}

// welcomeTo is a Welcome into group at epoch 3, whose commit is the group's fifth.
func welcomeTo(welcome uint64, group id.ID) client.Welcome {
	return client.Welcome{ID: welcome, GroupID: group, Epoch: 3, CommitSequence: 5, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}
}

const replacedLine = "bot forgot a text group its channel no longer names"

// Review I-2. The server closed a Bot channel's text group and the channel names a successor (a restore does that to
// every channel). The Bot's row for the old group holds the channel in the helper, so the successor's Welcome was
// refused for good, acknowledged and lost, on every re-add. Now the old row is forgotten before Welcomes are applied:
// it is no longer its channel's group, and the Bot keeps no keys for it. The successor's Welcome then joins.
func TestAReplacedTextGroupIsForgottenBeforeItsSuccessorsWelcome(t *testing.T) {
	for name, state := range map[string]uint64{"an ACTIVE row": 2, "a NEEDS_RESYNC row": 3, "a JOINING row": 1, "a REGISTERING row": 0} {
		t.Run(name, func(t *testing.T) {
			f, successor := replaced(t, state)
			f.s.welcomes = []client.Welcome{welcomeTo(1, successor)}
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !slices.Equal(f.n.forgotten, []id.ID{f.group}) || f.state() != 4 || !subsequence(*f.s.calls, "GroupForget", "ApplyWelcomes") {
				t.Fatalf("forgotten %v, the old row's state %d, calls %v; want the old group forgotten before the Welcome is applied", f.n.forgotten, f.state(), *f.s.calls)
			}
			joined := f.n.row(successor)
			if joined == nil || joined.State != 2 || res.Applied != 1 || !slices.Equal(f.s.acked, []uint64{1}) || res.GroupsSynced != 1 {
				t.Fatalf("the successor's row %+v, result %+v, acked %v; want its Welcome joined, acknowledged and the group synced", joined, res, f.s.acked)
			}
			f.requireReAdd(t, f.channel, false)
			if lines := f.logs.with(replacedLine); len(lines) != 1 || lines[0]["code"] != "group_replaced" || len(lines[0]) != 2 {
				t.Fatalf("logged %v, want one line with a code alone", lines)
			}
			if len(f.logs.with("bot welcome refused by the helper")) != 0 || f.s.count("Resync") != 0 {
				t.Fatal("the successor's Welcome was refused, or the old group was resynced")
			}
			// Nothing is forgotten or logged again.
			if _, err = f.pass(t); err != nil || len(f.n.forgotten) != 1 || len(f.logs.with(replacedLine)) != 1 {
				t.Fatalf("next pass: %v, forgotten %v", err, f.n.forgotten)
			}
		})
	}
	// The review's probe A: the successor's first Welcome is already acknowledged and lost. Each re-add was lost the
	// same way. Now the first pass forgets the old group and reports the channel, and the re-add's Welcome joins.
	t.Run("no Welcome waits: the channel is reported, and the re-add joins", func(t *testing.T) {
		f, successor := replaced(t, 2)
		res, err := f.pass(t)
		if err != nil || res.GroupsSynced != 0 || !slices.Equal(f.n.forgotten, []id.ID{f.group}) {
			t.Fatalf("pass: %+v, %v, forgotten %v; want the old group forgotten and not synced", res, err, f.n.forgotten)
		}
		f.requireReAdd(t, f.channel, true)
		f.s.welcomes = []client.Welcome{welcomeTo(1, successor)}
		if res, err = f.pass(t); err != nil || res.Applied != 1 || f.n.row(successor) == nil || f.n.row(successor).State != 2 {
			t.Fatalf("the re-add's pass: %+v, %v; want its Welcome joined", res, err)
		}
		f.requireReAdd(t, f.channel, false)
		if len(f.n.forgotten) != 1 {
			t.Fatalf("forgotten %v, want the old group alone", f.n.forgotten)
		}
	})
	// Until the feed has applied a snapshot the Bot reads no Welcome and changes nothing; the first pass that reads
	// Welcomes forgets the replaced group.
	t.Run("before the Bot channels are known nothing is forgotten", func(t *testing.T) {
		f, successor := replaced(t, 2)
		f.channels.known = false
		f.s.welcomes = []client.Welcome{welcomeTo(1, successor)}
		if _, err := f.pass(t); err != nil || len(f.n.forgotten) != 0 || len(f.s.acked) != 0 {
			t.Fatalf("before the snapshot: %v, forgotten %v, acked %v; want nothing done", err, f.n.forgotten, f.s.acked)
		}
		f.channels.known = true
		if res, err := f.pass(t); err != nil || res.Applied != 1 || !slices.Equal(f.n.forgotten, []id.ID{f.group}) {
			t.Fatalf("after the snapshot: %+v, %v, forgotten %v; want the old group forgotten and the Welcome joined", res, err, f.n.forgotten)
		}
	})
}

// The other side of I-2: only a row whose channel names another text group is forgotten by that rule. A row that is
// still its channel's group is never touched, whatever its state, and neither is a row the rule does not cover.
func TestATextGroupItsChannelStillNamesIsNotForgotten(t *testing.T) {
	other := membershipID(62)
	for _, tc := range []struct {
		name  string
		setup func(f *resyncFixture)
		// synced and resynced: what the pass does with the fixture's group instead.
		synced, resynced bool
	}{
		{name: "an ACTIVE row", setup: func(f *resyncFixture) { f.s.pageErr = nil; f.n.row(f.group).NextSequence = 40 }, synced: true},
		{name: "a pruned row", setup: func(*resyncFixture) {}, resynced: true},
		{name: "a NEEDS_RESYNC row", setup: func(f *resyncFixture) { f.s.pageErr = nil; f.n.row(f.group).State = 3 }, resynced: true},
		{name: "its channel names no text group", setup: func(f *resyncFixture) { f.s.channels[0].TextGroupID = nil }},
		{name: "a call group's row", setup: func(f *resyncFixture) {
			f.s.channels[0].TextGroupID = &other
			f.n.row(f.group).Kind = 1
		}},
		{name: "a row of another community", setup: func(f *resyncFixture) {
			f.s.channels[0].TextGroupID = &other
			f.n.row(f.group).Community = &other
		}},
		{name: "a row that is gone already", setup: func(f *resyncFixture) {
			f.s.channels[0].TextGroupID = &other
			f.n.row(f.group).State = 4
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			tc.setup(f)
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if len(f.n.forgotten) != 0 || len(f.logs.with(replacedLine)) != 0 {
				t.Fatalf("forgotten %v, logged %v; want the row left as it is", f.n.forgotten, f.logs.with(replacedLine))
			}
			if (res.GroupsSynced == 1) != tc.synced || (f.s.count("Resync") == 1) != tc.resynced {
				t.Fatalf("result %+v, resyncs %d; want synced %v, resynced %v", res, f.s.count("Resync"), tc.synced, tc.resynced)
			}
		})
	}
}
