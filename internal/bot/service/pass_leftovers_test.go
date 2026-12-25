package service

// The whole-branch review of 2026-12-25: a pass that meets forgotten groups, a group left needing its resync, or
// a Welcome older than what the Bot holds must not leave the Bot out of its channels.

import (
	"encoding/binary"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// The helper never deletes the row of a forgotten group: it lists it as gone (state 4), and each call the Bot has left
// is one more. They do not count against the pass's bound, so a Bot that holds more of them than the bound works.
func TestForgottenGroupsDoNotCountAgainstThePassesBound(t *testing.T) {
	row := func(f *resyncFixture, n uint64, state uint64) native.GroupInfo {
		var group, call id.ID
		group[0], call[0] = 0xE0, 0xE1
		binary.BigEndian.PutUint64(group[8:], n)
		binary.BigEndian.PutUint64(call[8:], n)
		return native.GroupInfo{ID: group, Kind: 1, Community: &f.community, Target: call, State: state}
	}
	f := newResyncFixture(t)
	f.s.pageErr = nil
	f.s.infos[f.group].NextSequence = f.n.row(f.group).NextSequence // nothing to catch up
	for n := range uint64(maxMembershipGroups + 1) {
		f.n.groups = append(f.n.groups, row(f, n, 4))
	}
	if res, err := f.pass(t); err != nil || res.GroupsSynced != 1 {
		t.Fatalf("pass over %d gone rows: %v, result %+v; want the live group synced", maxMembershipGroups+1, err, res)
	}
	// The bound still holds for the groups the Bot is in.
	for n := range uint64(maxMembershipGroups) {
		f.n.groups = append(f.n.groups, row(f, 1000+n, 2))
	}
	if _, err := f.pass(t); err == nil {
		t.Fatalf("a pass over %d live groups ran, want the bound to refuse it", maxMembershipGroups+1)
	}
}

// A Bot channel's group that the catch-up leaves NEEDS_RESYNC is work the pass leaves (protocol/10 § The Bot's
// membership pass): the pass asks for the next one, which resyncs it. A back-off that only failed syncs built does not
// hold that resync, because the server has just served the group's sync.
func TestAGroupTheCatchUpLeavesNeedingItsResyncAsksForTheNextPass(t *testing.T) {
	for name, failedBefore := range map[string]bool{"a group that was well": false, "a group whose last sync the server failed": true} {
		t.Run(name, func(t *testing.T) {
			f := newResyncFixture(t)
			f.s.pageErrFor = map[id.ID]error{f.group: nil} // the catch-up is served
			f.n.row(f.group).NextSequence = 40
			f.s.infos[f.group].NextSequence = 41
			if failedBefore {
				f.r.resyncMemory().failed(f.group, f.clock)
			}
			f.n.applyLeaves = 3
			res, err := f.pass(t)
			if !failedAlone(err) || !errors.Is(err, ErrSourceNeedsResync) || f.state() != 3 {
				t.Fatalf("pass: %v, state %d; want the group reported as needing its resync", err, f.state())
			}
			if !res.More {
				t.Fatalf("result %+v, want another pass asked for", res)
			}
			res, err = f.pass(t)
			if err != nil || f.postsTo(f.group) != 1 || f.state() != 2 {
				t.Fatalf("next pass: %v, result %+v, posts %d, state %d; want the group resynced", err, res, f.postsTo(f.group), f.state())
			}
		})
	}
}

// A Welcome at or below the epoch the Bot holds is older than a membership that may be sound: the Bot was added again
// after a pass had read its Welcomes, and that pass resynced its leaf past the Add. The server says which it is. While
// it counts the Bot's leaf the group is kept; a leaf that is gone is forgotten; no verdict leaves the Welcome.
func TestAnOlderWelcomeDoesNotCostTheBotAGroupItHoldsALeafIn(t *testing.T) {
	setup := func(t *testing.T, probe error) *resyncFixture {
		f := newResyncFixture(t)
		f.s.pageErr = nil
		f.n.row(f.group).Epoch, f.n.row(f.group).NextSequence = 9, 40
		f.s.pageErrFor = map[id.ID]error{f.group: probe}
		f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 8, CommitSequence: 38, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		return f
	}
	t.Run("the leaf is held", func(t *testing.T) {
		f := setup(t, nil)
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.s.acked) != 1 || len(f.n.forgotten) != 0 || f.state() != 2 {
			t.Fatalf("acked %v, forgotten %v, state %d; want the Welcome acknowledged and the group kept", f.s.acked, f.n.forgotten, f.state())
		}
		f.requireReAdd(t, f.channel, false)
	})
	t.Run("the leaf is gone", func(t *testing.T) {
		f := setup(t, apiRefusal(404, "E_NOT_FOUND"))
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.s.acked) != 1 || len(f.n.forgotten) != 1 || f.state() != 4 {
			t.Fatalf("acked %v, forgotten %v, state %d; want the Welcome acknowledged and nothing held", f.s.acked, f.n.forgotten, f.state())
		}
		f.requireReAdd(t, f.channel, true)
	})
	t.Run("the server gives no verdict", func(t *testing.T) {
		f := setup(t, apiRefusal(503, "E_UNAVAILABLE"))
		if _, err := f.pass(t); err == nil || failedAlone(err) {
			t.Fatalf("pass: %v, want it ended at the Welcome", err)
		}
		if len(f.s.acked) != 0 || len(f.n.forgotten) != 0 || f.state() != 2 {
			t.Fatalf("acked %v, forgotten %v, state %d; want nothing decided", f.s.acked, f.n.forgotten, f.state())
		}
	})
}

// A try that never reached the server, for want of a gateway connection or because the pass was stopped, says nothing
// about the group: it does not lengthen the group's back-off.
func TestATryThatNeverReachedTheServerDoesNotBackTheGroupOff(t *testing.T) {
	for name, stop := range map[string]error{"no gateway": client.ErrNoGateway, "a cooperative stop": client.ErrCooperativeStop} {
		t.Run(name, func(t *testing.T) {
			f := newResyncFixture(t)
			f.s.treeErr = stop
			for range 3 {
				res, err := f.passAt(t, time.Second)
				if !errors.Is(err, stop) || failedAlone(err) {
					t.Fatalf("pass: %v, want it ended by the deferral", err)
				}
				if res.RetryAfter != 0 {
					t.Fatalf("retry after %v, want no back-off", res.RetryAfter)
				}
			}
			if _, failed := f.r.resyncMemory().lastFailure(f.group); failed {
				t.Fatal("the group is taken for one in trouble")
			}
			f.s.treeErr = nil
			if _, err := f.passAt(t, time.Second); err != nil || f.postsTo(f.group) != 1 {
				t.Fatalf("pass with the gateway back: %v, posts %d; want the resync made at once", err, f.postsTo(f.group))
			}
		})
	}
}
