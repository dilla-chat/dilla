package service

// The whole-branch review of 2026-12-25: a pass that meets forgotten groups, a group left needing its resync, or
// a Welcome older than what the Bot holds must not leave the Bot out of its channels.

import (
	"context"
	"encoding/binary"
	"errors"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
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
	for n := range uint64(maxMembershipGroups) {
		f.s.channels = append(f.s.channels, client.Channel{ID: row(f, 1000+n, 2).Target, CommunityID: f.community, Kind: 1})
	}
	if _, err := f.pass(t); !errors.Is(err, ErrTooManyGroups) {
		t.Fatalf("a pass over %d live groups: %v, want ErrTooManyGroups", maxMembershipGroups+1, err)
	}
}

// The call group of a voice channel that is gone is forgotten as an ended call's is: no later call in that channel would
// make the Bot let go of it. It is forgotten before the bound is checked, so a Bot that already holds too many works
// again. A call the Bot is using stays until it stops, and so does one whose channel is still there.
func TestTheCallOfAGoneChannelIsForgotten(t *testing.T) {
	setup := func(t *testing.T) (f *resyncFixture, channel, call id.ID) {
		f = newResyncFixture(t)
		f.s.pageErr = nil
		f.s.infos[f.group].NextSequence = f.n.row(f.group).NextSequence
		channel, call = f.addCall(2)
		return f, channel, call
	}
	pass := func(t *testing.T, f *resyncFixture) {
		t.Helper()
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
	}
	t.Run("the channel is there", func(t *testing.T) {
		f, _, call := setup(t)
		if pass(t, f); !f.held(call) {
			t.Fatal("the call was forgotten")
		}
	})
	t.Run("the channel is gone", func(t *testing.T) {
		f, channel, call := setup(t)
		f.s.channels = f.s.channels[:1]
		f.playingIn(channel)
		if pass(t, f); !f.held(call) {
			t.Fatal("the call was forgotten while the Bot was using it")
		}
		f.playingIn(id.ID{})
		if pass(t, f); f.held(call) || len(f.n.callsForgotten) != 1 || !f.held(f.group) {
			t.Fatalf("calls forgotten %v; want the call and nothing else", f.n.callsForgotten)
		}
		if pass(t, f); len(f.n.callsForgotten) != 1 {
			t.Fatalf("calls forgotten %v; want it forgotten once", f.n.callsForgotten)
		}
	})
	t.Run("more of them than the bound", func(t *testing.T) {
		f, _, _ := setup(t)
		for n := range uint64(maxMembershipGroups) {
			var group, channel id.ID
			group[0], channel[0] = 0xE0, 0xE1
			binary.BigEndian.PutUint64(group[8:], n)
			binary.BigEndian.PutUint64(channel[8:], n)
			f.n.groups = append(f.n.groups, native.GroupInfo{ID: group, Kind: 1, Community: &f.community, Target: channel, State: 2})
		}
		if pass(t, f); len(f.n.callsForgotten) != maxMembershipGroups {
			t.Fatalf("%d calls forgotten, want %d", len(f.n.callsForgotten), maxMembershipGroups)
		}
	})
	// Damaged local state fails the forget of one row for good. It must not cost the Bot its other groups.
	t.Run("the helper refuses the forget", func(t *testing.T) {
		f, _, call := setup(t)
		f.s.channels = f.s.channels[:1]
		second := membershipID(73)
		f.n.groups = append(f.n.groups, native.GroupInfo{ID: second, Kind: 1, Community: &f.community, Target: membershipID(74), State: 2})
		refused := &helper.StatusError{Status: 9}
		f.n.forgetErrFor = map[id.ID]error{call: refused, second: refused}
		f.s.welcomes = []client.Welcome{welcomeTo(1, membershipID(75))}
		for range 2 {
			res, err := f.pass(t)
			failures := IsolatedGroupFailures(err)
			if len(failures) != 1 || failures[0].Phase.String() != "call_forget" || failures[0].Class() != "status_internal" {
				t.Fatalf("pass: %v, failures %v; want the two rows reported as one failure of the forget", err, failures)
			}
			if res.GroupsSynced != 1 || !slices.Equal(f.s.acked, []uint64{1}) || !f.held(call) || !f.held(second) {
				t.Fatalf("result %+v, acked %v; want the text group synced, the Welcome handled and both rows kept", res, f.s.acked)
			}
		}
	})
	t.Run("the helper is gone", func(t *testing.T) {
		f, _, call := setup(t)
		f.s.channels = f.s.channels[:1]
		f.n.forgetErrFor = map[id.ID]error{call: helper.ErrClosed}
		if res, err := f.pass(t); !errors.Is(err, helper.ErrClosed) || failedAlone(err) || res.GroupsSynced != 0 {
			t.Fatalf("pass: %v, result %+v; want it ended by the helper's failure", err, res)
		}
	})
	// A list the Bot could not read names no channel, which is not the same as a list without them.
	for name, cause := range map[string]error{
		"the channel list fails":     apiRefusal(503, "E_UNAVAILABLE"),
		"the channel list times out": context.DeadlineExceeded,
	} {
		t.Run(name, func(t *testing.T) {
			f, _, call := setup(t)
			f.s.channelsErr = map[int]error{1: cause}
			if _, err := f.pass(t); !errors.Is(err, cause) || failedAlone(err) {
				t.Fatalf("pass: %v, want it ended by the read of the list", err)
			}
			if !f.held(call) || !f.held(f.group) || len(f.n.callsForgotten)+len(f.n.forgotten) != 0 {
				t.Fatalf("forgotten: calls %v, text groups %v; want none", f.n.callsForgotten, f.n.forgotten)
			}
		})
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
