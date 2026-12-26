package service

// Winter follow-ups, Task 14, fix round 1: what still stood in a Welcome's way.
//   - Review I-2: a text group its channel no longer names blocked its successor's Welcome for good.
//   - Review I-3: a Welcome to a call group that the helper refuses for good, and a Welcome that proves no
//     membership, ended every pass at the Welcome stage; while that lasted no unmarked channel's group was forgotten.

import (
	"bytes"
	"errors"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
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

// served is the fixture with its own text group's catch-up served and nothing to read: a pass syncs that one group.
func served(t *testing.T) *resyncFixture {
	t.Helper()
	f := newResyncFixture(t)
	f.s.pageErr = nil
	f.n.row(f.group).NextSequence = 40
	return f
}

// addCall adds a voice channel and the call group the Bot holds for it, in state. Its source has nothing to read.
func (f *resyncFixture) addCall(state uint64) (channel, group id.ID) {
	channel, group = membershipID(71), membershipID(72)
	f.s.channels = append(f.s.channels, client.Channel{ID: channel, CommunityID: f.community, Kind: 1})
	f.n.groups = append(f.n.groups, native.GroupInfo{ID: group, Kind: 1, Community: &f.community, Target: channel, State: state, NextSequence: 9, Epoch: 5})
	f.s.infos[group] = &client.GroupInfo{Epoch: 5, Info: []byte{0x43}, TreeHash: bytes.Repeat([]byte{6}, 32), NextSequence: 9}
	return channel, group
}

// held reports whether the helper holds anything for group: a row that is not gone.
func (f *resyncFixture) held(group id.ID) bool {
	row := f.n.row(group)
	return row != nil && row.State != 4
}

// reAdds is how many channels the last pass reported as needing the Bot re-added.
func (f *resyncFixture) reAdds() int {
	_, reAdd := f.channels.reported()
	return len(reAdd)
}

// endedAtTheWelcomes requires that a pass ended early, and not at a group.
func endedAtTheWelcomes(t *testing.T, err error) {
	t.Helper()
	if err == nil || failedAlone(err) {
		t.Fatalf("pass: %v, want the pass ended at the Welcome stage", err)
	}
}

const (
	refusedLine  = "bot welcome refused by the helper"
	unprovenLine = "bot welcome proves no membership: acknowledged, not applied"
)

// callWelcome is the fixture with a call the Bot is in, and a Welcome to its group that the helper reads (it is two
// epochs on, a re-admission) and answers as the test sets.
func callWelcome(t *testing.T, answer native.GroupWelcomeOutcome) (f *resyncFixture, call id.ID) {
	t.Helper()
	f = served(t)
	_, call = f.addCall(2)
	f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: answer}
	f.s.welcomes = []client.Welcome{{ID: 1, GroupID: call, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	return f, call
}

// Review I-3, the call group's half. A Welcome to a call group that the helper refuses for a reason that will not
// change ended every pass at the Welcome stage: only a text group's refusal was acknowledged. Now the Bot forgets what
// it holds for the call group, then acknowledges the Welcome, and the pass runs on. It holds nothing for the call
// group afterwards; it joins a call again by its own external commit when music needs it, so no channel is reported
// for a re-add. A refusal that may change, and a failed call of the helper's, still end the pass.
// The Bot has no active call session here; TestARefusedWelcomeToACallTheBotIsPlayingInKeepsTheCall is the other case.
func TestARefusedCallGroupWelcomeIsAcknowledgedAndNothingIsHeld(t *testing.T) {
	for _, reason := range []string{"E_CORE_INPUT", "E_CORE_MLS", "E_CORE_STATE", "E_BINDING"} {
		t.Run(reason, func(t *testing.T) {
			f, call := callWelcome(t, native.GroupWelcomeOutcome{Outcome: 2, Reason: reason})
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !slices.Equal(f.s.acked, []uint64{1}) || res.Acknowledged != 1 || res.Applied != 0 || f.welcomeCursor(t) != 1 {
				t.Fatalf("acked %v, result %+v, cursor %d; want the Welcome acknowledged, not applied, and the cursor past it", f.s.acked, res, f.welcomeCursor(t))
			}
			// Nothing is held for the call group, and it was forgotten before the Welcome was acknowledged.
			if f.held(call) || !slices.Equal(f.n.callsForgotten, []id.ID{call}) || !subsequence(*f.s.calls, "ApplyWelcomes", "CallGroupForget", "AcknowledgeWelcome") {
				t.Fatalf("held %v, call groups forgotten %v, calls %v; want the call group forgotten, then the Welcome acknowledged", f.held(call), f.n.callsForgotten, *f.s.calls)
			}
			if len(f.n.forgotten) != 0 || f.reAdds() != 0 {
				t.Fatalf("text groups forgotten %v, %d channels reported for a re-add; want neither", f.n.forgotten, f.reAdds())
			}
			if lines := f.logs.with(refusedLine); len(lines) != 1 || lines[0]["code"] != reason || len(lines[0]) != 2 {
				t.Fatalf("refusal logged %v, want one line with the code alone", lines)
			}
			if res.GroupsSynced != 1 {
				t.Fatalf("result %+v, want the rest of the pass run: the text group synced, the call group not", res)
			}
			// It is not served again, and nothing more is forgotten or logged.
			if _, err = f.pass(t); err != nil || f.s.count("ApplyWelcomes") != 1 || len(f.n.callsForgotten) != 1 || len(f.logs.with(refusedLine)) != 1 {
				t.Fatalf("next pass: %v, welcome applies %d, call groups forgotten %v", err, f.s.count("ApplyWelcomes"), f.n.callsForgotten)
			}
		})
	}
	t.Run("an ACTIVE row the helper will not replace", func(t *testing.T) {
		// The Welcome is not ahead of what the Bot holds: the helper refuses it for the row, without reading it.
		f, call := callWelcome(t, native.GroupWelcomeOutcome{})
		f.s.welcomes[0].Epoch = 5
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if !slices.Equal(f.s.acked, []uint64{1}) || f.held(call) || len(f.n.callsForgotten) != 1 || f.reAdds() != 0 {
			t.Fatalf("acked %v, held %v, call groups forgotten %v; want the Welcome acknowledged and nothing held", f.s.acked, f.held(call), f.n.callsForgotten)
		}
	})
	for _, tc := range []struct {
		name   string
		answer native.GroupWelcomeOutcome
		fail   error
	}{
		{name: "a store a newer build wrote", answer: native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_STORE_NEWER"}},
		{name: "a reason this Bot does not know", answer: native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_SOMETHING_NEW"}},
		{name: "no reason", answer: native.GroupWelcomeOutcome{Outcome: 2}},
		{name: "no expected entry", answer: native.GroupWelcomeOutcome{Outcome: 3}},
		{name: "the helper's call fails", fail: &helper.StatusError{Status: 9}},
	} {
		t.Run("not for good: "+tc.name, func(t *testing.T) {
			f, call := callWelcome(t, tc.answer)
			if tc.fail != nil {
				f.n.applyErrs = []error{tc.fail, tc.fail}
			}
			for range 2 {
				_, err := f.pass(t)
				endedAtTheWelcomes(t, err)
			}
			if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || len(f.n.callsForgotten) != 0 || !f.held(call) || f.s.count("ApplyWelcomes") != 2 {
				t.Fatalf("acked %v, cursor %d, call groups forgotten %v, welcome applies %d; want nothing acknowledged or forgotten, and the Welcome applied again",
					f.s.acked, f.welcomeCursor(t), f.n.callsForgotten, f.s.count("ApplyWelcomes"))
			}
			if len(f.logs.with(refusedLine)) != 0 {
				t.Fatal("a refusal that may change is logged as one for good")
			}
		})
	}
	t.Run("the forget fails: the Welcome is not acknowledged", func(t *testing.T) {
		f, call := callWelcome(t, native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_CORE_MLS"})
		failure := &helper.StatusError{Status: 9}
		f.n.forgetErrFor = map[id.ID]error{call: failure}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeApply, failure)
		if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || !f.held(call) {
			t.Fatalf("acked %v, cursor %d; want the Welcome kept while the Bot still holds the call group", f.s.acked, f.welcomeCursor(t))
		}
		f.n.forgetErrFor = nil
		if _, err = f.pass(t); err != nil || !slices.Equal(f.s.acked, []uint64{1}) || f.held(call) {
			t.Fatalf("next pass: %v, acked %v, held %v; want the call group forgotten and the Welcome acknowledged", err, f.s.acked, f.held(call))
		}
	})
	t.Run("a later Welcome of the page that the helper accepted is kept", func(t *testing.T) {
		f, call := callWelcome(t, native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_CORE_MLS"})
		f.s.welcomes = append(f.s.welcomes, client.Welcome{ID: 2, GroupID: call, Epoch: 14, CommitSequence: 48, Blob: []byte{3}, Tree: []byte{4}, TreeHash: make([]byte, 32)})
		f.s.infos[call].NextSequence = 49
		res, err := f.pass(t)
		if err != nil {
			t.Fatalf("pass: %v", err)
		}
		if !slices.Equal(f.s.acked, []uint64{1, 2}) || res.Applied != 1 || len(f.n.callsForgotten) != 0 || f.n.row(call).State != 2 || f.n.row(call).Epoch != 14 {
			t.Fatalf("acked %v, result %+v, call groups forgotten %v, row %+v; want both acknowledged and the second one's join kept", f.s.acked, res, f.n.callsForgotten, f.n.row(call))
		}
	})
}

// playingIn makes the Bot's music have an active call session in channel, and in no other.
func (f *resyncFixture) playingIn(channel id.ID) {
	f.r.UseCallSessions(func(asked id.ID) bool { return asked == channel })
}

// Fix round 2 (n-1). The Bot joins a call by its own external commit, so a Welcome to that call is redundant: a refusal
// of it says nothing against the membership the Bot is playing with. The Welcome is acknowledged, and the row and the
// keys stay, so playback goes on. With no active call session in that channel the membership is forgotten, then the
// Welcome acknowledged, as before.
func TestARefusedWelcomeToACallTheBotIsPlayingInKeepsTheCall(t *testing.T) {
	for _, reason := range []string{"E_CORE_INPUT", "E_CORE_MLS", "E_CORE_STATE", "E_BINDING"} {
		t.Run("playing: "+reason, func(t *testing.T) {
			f, call := callWelcome(t, native.GroupWelcomeOutcome{Outcome: 2, Reason: reason})
			before := *f.n.row(call)
			f.playingIn(before.Target)
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !slices.Equal(f.s.acked, []uint64{1}) || res.Acknowledged != 1 || res.Applied != 0 || f.welcomeCursor(t) != 1 {
				t.Fatalf("acked %v, result %+v, cursor %d; want the Welcome acknowledged and the cursor past it", f.s.acked, res, f.welcomeCursor(t))
			}
			if after := *f.n.row(call); len(f.n.callsForgotten) != 0 || after != before {
				t.Fatalf("call groups forgotten %v, row %+v; want the call kept as it was (%+v)", f.n.callsForgotten, after, before)
			}
			if res.GroupsSynced != 2 || f.reAdds() != 0 {
				t.Fatalf("result %+v, %d re-adds; want the text group and the call both synced", res, f.reAdds())
			}
			if lines := f.logs.with(refusedLine); len(lines) != 1 || lines[0]["code"] != reason {
				t.Fatalf("refusal logged %v, want one line with the code", lines)
			}
		})
	}
	for _, tc := range []struct {
		name  string
		setup func(f *resyncFixture, call id.ID)
	}{
		{"no active session", func(f *resyncFixture, _ id.ID) { f.playingIn(id.ID{}) }},
		{"a session in another channel", func(f *resyncFixture, _ id.ID) { f.playingIn(f.channel) }},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f, call := callWelcome(t, native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_BINDING"})
			tc.setup(f, call)
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if f.held(call) || !slices.Equal(f.s.acked, []uint64{1}) || !subsequence(*f.s.calls, "ApplyWelcomes", "CallGroupForget", "AcknowledgeWelcome") {
				t.Fatalf("held %v, acked %v, calls %v; want the call forgotten, then the Welcome acknowledged", f.held(call), f.s.acked, *f.s.calls)
			}
		})
	}
}

// Fix round 2 (n-2). Music joins calls while a pass runs. A call that was not yet one the Bot is in when the pass
// sorted its Welcomes, and is by the time an unproven Welcome is dismissed, is kept: the row is read again first. The
// same Welcome with no active call session, or for a channel that is gone, leaves nothing held.
func TestAnUnprovenWelcomeDoesNotEndACallJoinedDuringThePass(t *testing.T) {
	for _, tc := range []struct {
		name string
		// state is the row's at the dismissal; it was REGISTERING when the pass began.
		state               uint64
		playing, channelOut bool
		kept                bool
	}{
		{name: "joined and playing", state: 2, playing: true, kept: true},
		{name: "its join under way", state: 1, playing: true, kept: true},
		{name: "a row that needs a resync", state: 3, playing: true},
		{name: "no active call session", state: 2},
		{name: "its channel is gone", state: 2, playing: true, channelOut: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := served(t)
			channel, call := f.addCall(0)
			if tc.playing {
				f.playingIn(channel)
			}
			// The pass reads the channel list once at its start, and again to dismiss the Welcome.
			f.s.beforeChannels = func(read int) {
				if read < 2 {
					return
				}
				f.n.row(call).State = tc.state
				if tc.channelOut {
					f.s.channels = f.s.channels[:1]
				}
			}
			f.s.welcomes = []client.Welcome{welcomeTo(1, call)}
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !slices.Equal(f.s.acked, []uint64{1}) || f.held(call) != tc.kept || (len(f.n.callsForgotten) == 0) != tc.kept {
				t.Fatalf("acked %v, held %v, call groups forgotten %v; want the Welcome acknowledged and the call kept: %v", f.s.acked, f.held(call), f.n.callsForgotten, tc.kept)
			}
		})
	}
}

// Review m-8: the other order. The helper accepted the page's first Welcome and refused the second for good. What the
// Bot holds is not what the server's last Welcome says, so it is forgotten, for a text group and for a call group alike.
func TestAWelcomeRefusedAfterAnAcceptedOneLeavesNothingHeld(t *testing.T) {
	refusal := native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_CORE_MLS"}
	page := func(group id.ID) []client.Welcome {
		return []client.Welcome{
			{ID: 1, GroupID: group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)},
			{ID: 2, GroupID: group, Epoch: 15, CommitSequence: 48, Blob: []byte{3}, Tree: []byte{4}, TreeHash: make([]byte, 32)},
		}
	}
	for _, call := range []bool{false, true} {
		t.Run(map[bool]string{false: "a text group", true: "a call group"}[call], func(t *testing.T) {
			f := served(t)
			group := f.group
			if call {
				_, group = f.addCall(2)
			}
			f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{2: refusal}
			f.s.welcomes = page(group)
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !slices.Equal(f.s.acked, []uint64{1, 2}) || f.held(group) {
				t.Fatalf("acked %v, held %v; want both acknowledged and nothing held", f.s.acked, f.held(group))
			}
			f.requireReAdd(t, f.channel, !call)
		})
	}
}

// Review I-3, the other half. A Welcome to a group that is neither a channel's text group nor a call the Bot is in
// proves no membership. It is never applied. It ended every pass at the Welcome stage for as long as the server
// served it (30 days): the installation did not come up, or its music was closed. Now it is acknowledged, so it stops
// coming back, and the pass runs on. The Bot holds nothing for that group once its Welcome is acknowledged: a row it
// still has is forgotten first.
func TestAWelcomeThatProvesNoMembershipIsAcknowledgedAndNeverApplied(t *testing.T) {
	stray := membershipID(81)
	other := membershipID(82)
	for _, tc := range []struct {
		name string
		// setup puts the Welcome's group in place and answers its id.
		setup func(f *resyncFixture) id.ID
		// text and call: the forget the Bot owes for what it held. synced: the groups the rest of the pass syncs.
		text, call bool
		synced     uint64
		reAdd      bool // the fixture's channel is reported for a re-add
	}{
		{name: "a group the Bot holds nothing for", setup: func(*resyncFixture) id.ID { return stray }, synced: 1},
		{name: "a group the Bot holds a gone row for", synced: 1, setup: func(f *resyncFixture) id.ID {
			f.n.groups = append(f.n.groups, native.GroupInfo{ID: stray, Kind: 0, Community: &f.community, Target: membershipID(83), State: 4})
			return stray
		}},
		// The review's scenario: the Welcome waits for the Bot while its channel's group is replaced. The old group is
		// forgotten once, before the Welcome stage (I-2), and its channel needs the Bot added to the successor.
		{name: "the group its channel no longer names", text: true, reAdd: true, setup: func(f *resyncFixture) id.ID {
			f.s.channels[0].TextGroupID = &other
			return f.group
		}},
		{name: "a text group whose channel names no group", text: true, setup: func(f *resyncFixture) id.ID {
			f.s.channels[0].TextGroupID = nil
			return f.group
		}},
		{name: "a text group whose channel names no group, a resync staged", text: true, setup: func(f *resyncFixture) id.ID {
			f.s.channels[0].TextGroupID = nil
			f.n.row(f.group).State = 1
			return f.group
		}},
		{name: "a text group whose channel is gone", text: true, setup: func(f *resyncFixture) id.ID {
			f.s.channels = nil
			return f.group
		}},
		{name: "a call the Bot is joining", call: true, synced: 1, setup: func(f *resyncFixture) id.ID {
			_, call := f.addCall(1)
			return call
		}},
		{name: "a call the Bot must resync", call: true, synced: 1, setup: func(f *resyncFixture) id.ID {
			_, call := f.addCall(3)
			return call
		}},
		{name: "a call whose channel is gone", call: true, synced: 1, setup: func(f *resyncFixture) id.ID {
			_, call := f.addCall(2)
			f.s.channels = f.s.channels[:1]
			return call
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := served(t)
			group := tc.setup(f)
			f.s.welcomes = []client.Welcome{welcomeTo(1, group)}
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if f.s.count("ApplyWelcomes") != 0 || res.Applied != 0 {
				t.Fatalf("welcome applies %d, result %+v; want the Welcome never applied", f.s.count("ApplyWelcomes"), res)
			}
			if !slices.Equal(f.s.acked, []uint64{1}) || res.Acknowledged != 1 || f.welcomeCursor(t) != 1 {
				t.Fatalf("acked %v, result %+v, cursor %d; want the Welcome acknowledged and the cursor past it", f.s.acked, res, f.welcomeCursor(t))
			}
			if f.held(group) {
				t.Fatalf("the helper holds the group in state %d after its Welcome was acknowledged", f.n.row(group).State)
			}
			var text, call []id.ID
			if tc.text {
				text = []id.ID{group}
			}
			if tc.call {
				call = []id.ID{group}
			}
			if !slices.Equal(f.n.forgotten, text) || !slices.Equal(f.n.callsForgotten, call) {
				t.Fatalf("text groups forgotten %v, call groups forgotten %v; want %v and %v, each once", f.n.forgotten, f.n.callsForgotten, text, call)
			}
			if forget := map[bool]string{true: "CallGroupForget", false: "GroupForget"}[tc.call]; (tc.text || tc.call) && !subsequence(*f.s.calls, forget, "AcknowledgeWelcome") {
				t.Fatalf("calls %v, want the group forgotten before its Welcome is acknowledged", *f.s.calls)
			}
			if lines := f.logs.with(unprovenLine); len(lines) != 1 || lines[0]["code"] != "unproven" || len(lines[0]) != 2 {
				t.Fatalf("logged %v, want one line with a code alone", lines)
			}
			if res.GroupsSynced != tc.synced {
				t.Fatalf("result %+v, want the rest of the pass run and %d groups synced", res, tc.synced)
			}
			f.requireReAdd(t, f.channel, tc.reAdd)
			// It is not served again.
			if _, err = f.pass(t); err != nil || len(f.s.acked) != 1 || len(f.logs.with(unprovenLine)) != 1 || f.s.count("ApplyWelcomes") != 0 {
				t.Fatalf("next pass: %v, acked %v", err, f.s.acked)
			}
		})
	}
	t.Run("the Welcomes around it are applied", func(t *testing.T) {
		f := served(t)
		joinedChannel, joined := membershipID(84), membershipID(85)
		f.s.channels = append(f.s.channels, client.Channel{ID: joinedChannel, CommunityID: f.community, Kind: 0, TextGroupID: &joined})
		f.channels.set(joinedChannel, true)
		f.s.infos[joined] = &client.GroupInfo{Epoch: 3, Info: []byte{0x4B}, TreeHash: bytes.Repeat([]byte{9}, 32), NextSequence: 6}
		f.n.welcomeTargets = map[id.ID]id.ID{joined: joinedChannel}
		f.s.welcomes = []client.Welcome{welcomeTo(1, stray), welcomeTo(2, joined), welcomeTo(3, other)}
		res, err := f.pass(t)
		if err != nil {
			t.Fatalf("pass: %v", err)
		}
		if res.Applied != 1 || res.Acknowledged != 3 || len(f.s.acked) != 3 || f.welcomeCursor(t) != 3 || !f.held(joined) || res.GroupsSynced != 2 {
			t.Fatalf("result %+v, acked %v, cursor %d; want the Welcome between them applied, all three acknowledged, both groups synced", res, f.s.acked, f.welcomeCursor(t))
		}
		if f.held(stray) || f.held(other) || len(f.logs.with(unprovenLine)) != 2 {
			t.Fatalf("the helper holds a group no Welcome proved, or logged %v", f.logs.with(unprovenLine))
		}
	})
	// Not for good. The channel list was read before the Welcomes: a channel made, or given this group, in between is
	// not in it. The list is read again before a Welcome is given up, and a group it now names ends the pass with
	// nothing acknowledged. The next pass applies the Welcome.
	t.Run("the channel list read again names the group: the pass ends and the Welcome is kept", func(t *testing.T) {
		f := served(t)
		newChannel := membershipID(86)
		f.channels.set(newChannel, true)
		f.s.infos[stray] = &client.GroupInfo{Epoch: 3, Info: []byte{0x4C}, TreeHash: bytes.Repeat([]byte{4}, 32), NextSequence: 6}
		f.n.welcomeTargets = map[id.ID]id.ID{stray: newChannel}
		f.s.beforeChannels = func(read int) {
			if read == 2 {
				f.s.channels = append(f.s.channels, client.Channel{ID: newChannel, CommunityID: f.community, Kind: 0, TextGroupID: &stray})
			}
		}
		f.s.welcomes = []client.Welcome{welcomeTo(1, stray)}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeRevalidation, ErrMembershipUnproven)
		if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || f.s.count("ApplyWelcomes") != 0 || len(f.logs.with(unprovenLine)) != 0 {
			t.Fatalf("acked %v, cursor %d; want the Welcome neither applied nor given up on this pass", f.s.acked, f.welcomeCursor(t))
		}
		res, err := f.pass(t)
		if err != nil || res.Applied != 1 || !f.held(stray) || !slices.Equal(f.s.acked, []uint64{1}) {
			t.Fatalf("next pass: %+v, %v, acked %v; want the Welcome applied", res, err, f.s.acked)
		}
	})
	t.Run("the channel list cannot be read again: the pass ends and the Welcome is kept", func(t *testing.T) {
		f := served(t)
		f.s.welcomes = []client.Welcome{welcomeTo(1, stray)}
		unavailable := apiRefusal(503, "E_UNAVAILABLE")
		f.s.channelsErr = map[int]error{2: unavailable}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeRevalidation, unavailable)
		if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 {
			t.Fatalf("acked %v, cursor %d; want nothing acknowledged", f.s.acked, f.welcomeCursor(t))
		}
	})
	t.Run("the forget fails: the pass ends and the Welcome is kept", func(t *testing.T) {
		f := served(t)
		_, call := f.addCall(1)
		failure := &helper.StatusError{Status: 9}
		f.n.forgetErrFor = map[id.ID]error{call: failure}
		f.s.welcomes = []client.Welcome{welcomeTo(1, call)}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeApply, failure)
		if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || !f.held(call) {
			t.Fatalf("acked %v, cursor %d; want the Welcome kept while the Bot still holds the group", f.s.acked, f.welcomeCursor(t))
		}
		f.n.forgetErrFor = nil
		if _, err = f.pass(t); err != nil || !slices.Equal(f.s.acked, []uint64{1}) || f.held(call) {
			t.Fatalf("next pass: %v, acked %v, held %v; want the group forgotten and the Welcome acknowledged", err, f.s.acked, f.held(call))
		}
	})
	// A row the Bot has no way to forget must not be left held behind an acknowledged Welcome: the pass ends, as before.
	t.Run("a group the Bot cannot forget: the pass ends and the Welcome is kept", func(t *testing.T) {
		f := served(t)
		f.n.groups = append(f.n.groups, native.GroupInfo{ID: stray, Kind: 0, Community: &other, Target: membershipID(83), State: 2})
		f.s.welcomes = []client.Welcome{welcomeTo(1, stray)}
		for range 2 {
			_, err := f.pass(t)
			requireMembershipPhase(t, err, MembershipPhaseWelcomeRevalidation, ErrMembershipUnproven)
		}
		if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || !f.held(stray) || len(f.n.forgotten) != 0 {
			t.Fatalf("acked %v, cursor %d, forgotten %v; want nothing acknowledged or forgotten", f.s.acked, f.welcomeCursor(t), f.n.forgotten)
		}
	})
	t.Run("its acknowledgement fails: the pass ends", func(t *testing.T) {
		f := served(t)
		f.s.welcomes = []client.Welcome{welcomeTo(1, stray)}
		f.s.ackErr = errors.New("ack lost")
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeAcknowledge, f.s.ackErr)
		if f.welcomeCursor(t) != 0 {
			t.Fatal("the cursor moved past a Welcome whose acknowledgement failed")
		}
	})
}

// Review I-3, what the wedge held back. While a Welcome ended every pass at the Welcome stage, the pass never reached
// the forget of a channel that is no longer a Bot channel: the Bot kept that group's keys for as long as the Welcome
// was served. The forget now runs before the Welcome stage, so it runs on that pass whatever a Welcome does.
func TestAnUnmarkedChannelsGroupIsForgottenEvenWhenAWelcomeIsRefused(t *testing.T) {
	stray := membershipID(81)
	failure := &helper.StatusError{Status: 9}
	for _, tc := range []struct {
		name  string
		setup func(f *resyncFixture)
		// ends: the Welcome still ends the pass at the Welcome stage.
		ends bool
	}{
		{name: "a text group's Welcome, refused for now", ends: true, setup: func(f *resyncFixture) {
			f.n.row(f.group).State = 3
			f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: {Outcome: 2, Reason: "E_STORE_NEWER"}}
			f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		}},
		{name: "a call group's Welcome, refused for now", ends: true, setup: func(f *resyncFixture) {
			_, call := f.addCall(2)
			f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: {Outcome: 2, Reason: "E_STORE_NEWER"}}
			f.s.welcomes = []client.Welcome{{ID: 1, GroupID: call, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		}},
		{name: "the helper's call fails", ends: true, setup: func(f *resyncFixture) {
			f.n.applyErrs = []error{failure}
			f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		}},
		{name: "the Welcomes cannot be read", ends: true, setup: func(f *resyncFixture) { f.s.welcomesErr = apiRefusal(503, "E_UNAVAILABLE") }},
		{name: "a Welcome that proves no membership, whose group cannot be forgotten", ends: true, setup: func(f *resyncFixture) {
			_, call := f.addCall(1)
			f.n.forgetErrFor = map[id.ID]error{call: failure}
			f.s.welcomes = []client.Welcome{welcomeTo(1, call)}
		}},
		{name: "a call group's Welcome, refused for good", setup: func(f *resyncFixture) {
			_, call := f.addCall(2)
			f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: {Outcome: 2, Reason: "E_CORE_MLS"}}
			f.s.welcomes = []client.Welcome{{ID: 1, GroupID: call, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		}},
		// The review's probe E.
		{name: "a Welcome that proves no membership", setup: func(f *resyncFixture) { f.s.welcomes = []client.Welcome{welcomeTo(1, stray)} }},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := served(t)
			unmarked, group := f.addGroup()
			f.channels.set(unmarked, false)
			tc.setup(f)
			_, err := f.pass(t)
			if tc.ends {
				endedAtTheWelcomes(t, err)
			} else if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if f.held(group) || !slices.Contains(f.n.forgotten, group) {
				t.Fatalf("the unmarked channel's group: held %v, forgotten %v; want it forgotten on this pass", f.held(group), f.n.forgotten)
			}
			if lines := f.logs.with("bot forgot non-Bot channel group"); len(lines) != 1 || lines[0]["channel_id"] != unmarked.String() {
				t.Fatalf("logged %v, want the forget of the unmarked channel's group, once", lines)
			}
			if left, _ := f.channels.reported(); !tc.ends && !left[group] {
				t.Fatalf("left groups %v, want the unmarked channel's group on the pass that forgot it", left)
			}
		})
	}
}
