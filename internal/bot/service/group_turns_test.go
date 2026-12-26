package service

// Winter follow-ups, Task 14, fix round 1 (review I-1): a group's scheduled retries must not close the music. A group
// whose last try the server did not judge takes its turn after every group that is well. A failure of the server's met
// in those turns is the group's own, and ends the turns, when a group synced on that pass; with no group synced it
// still ends the pass. A try that keeps going unjudged backs off further each time, up to an hour, and stays there.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// addHealthyGroup adds a Bot channel whose text group the Bot holds at the server's head: its sync is served, and has
// nothing to read.
func (f *resyncFixture) addHealthyGroup() (channel, group id.ID) {
	channel, group = membershipID(51), membershipID(52)
	f.s.channels = append(f.s.channels, client.Channel{ID: channel, CommunityID: f.community, Kind: 0, TextGroupID: &group})
	f.n.groups = append(f.n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &f.community, Target: channel, State: 2, NextSequence: 9, Epoch: 3})
	f.s.infos[group] = &client.GroupInfo{Epoch: 3, Info: []byte{0x48}, TreeHash: bytes.Repeat([]byte{6}, 32), NextSequence: 9}
	f.channels.set(channel, true)
	return channel, group
}

func (f *resyncFixture) treeReadsOf(group id.ID) int {
	n := 0
	for _, read := range f.s.treeReads {
		if read == group {
			n++
		}
	}
	return n
}

// serverFailure is one way the server fails a group's resync try without judging it, on every try.
type serverFailure struct {
	name  string
	cause error
	// fail makes every try of each of groups fail with cause; tried counts a group's tries that reached the failing call.
	fail  func(f *resyncFixture, cause error, groups ...id.ID)
	tried func(f *resyncFixture, group id.ID) int
	class string
}

func serverFailures() []serverFailure {
	post := func(f *resyncFixture, cause error, groups ...id.ID) {
		f.s.resyncErrFor = map[id.ID]error{}
		for _, group := range groups {
			f.s.resyncErrFor[group] = cause
		}
	}
	tree := func(f *resyncFixture, cause error, groups ...id.ID) {
		f.s.treeErrFor = map[id.ID]error{}
		for _, group := range groups {
			f.s.treeErrFor[group] = cause
		}
	}
	posts := func(f *resyncFixture, group id.ID) int { return f.postsTo(group) }
	treeReads := func(f *resyncFixture, group id.ID) int { return f.treeReadsOf(group) }
	return []serverFailure{
		// The review's probe C: the same staged upload is posted again and again, and no post is judged.
		{name: "its post's outcome is unknown", cause: &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown},
			fail: post, tried: posts, class: "E_OUTCOME_UNKNOWN"},
		{name: "its post answers 500", cause: apiRefusal(500, "E_INTERNAL"), fail: post, tried: posts, class: "E_INTERNAL"},
		{name: "its tree read answers 503", cause: apiRefusal(503, "E_UNAVAILABLE"), fail: tree, tried: treeReads, class: "E_UNAVAILABLE"},
		// As the client reports a read that timed out or failed on the connection: a plain error.
		{name: "its tree read gets no answer", cause: errors.New("bot client: request failed"), fail: tree, tried: treeReads, class: "other"},
	}
}

// followed is how long after a pass the daemon runs the next one (cmd/dillabot, followMembership): at once for More,
// which the loop spaces two seconds, or at the end of the first waiting group's back-off.
func followed(t *testing.T, res MembershipResult) time.Duration {
	t.Helper()
	const spacing = 2 * time.Second
	switch {
	case res.More && (res.RetryAfter == 0 || res.RetryAfter > spacing):
		return spacing
	case res.RetryAfter > 0:
		return res.RetryAfter
	}
	t.Fatalf("result %+v: the pass leaves the waiting group no next pass", res)
	return 0
}

// Review I-1. One Bot channel group's resync try fails on the server's side on every try: its post is never judged, or
// a read before the post fails. The rest of the server is well. The group's first failure is met in its place in the
// scan and ends that pass, as any failure of the server's does. From then on the group is in trouble: it takes its turn
// after the groups that are well, the failure is recorded as its own, and every pass runs to its end. The installation's
// pass therefore succeeds, and its music stays open, while the group retries.
//
// Before, each scheduled retry was a pass that ended early: 29 of them in two hours for an unjudged post, and a failed
// main pass closes the installation's music.
func TestARetryingGroupsServerFailureDoesNotFailTheInstallationsPass(t *testing.T) {
	for _, tc := range serverFailures() {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			f.addHealthyGroup()
			tc.fail(f, tc.cause, f.group)
			res, err := f.pass(t)
			if !errors.Is(err, tc.cause) || failedAlone(err) {
				t.Fatalf("first pass: %v (ran to its end: %v); want the group's first failure to end its pass", err, failedAlone(err))
			}
			start, tries := f.clock, tc.tried(f, f.group)
			var endedEarly, retries int
			for f.clock.Sub(start) < 2*time.Hour {
				res, err = f.passAt(t, followed(t, res))
				if err == nil {
					t.Fatal("a pass with the group in trouble reports nothing")
				}
				if !failedAlone(err) {
					endedEarly++
					continue
				}
				if res.GroupsSynced != 1 {
					t.Fatalf("result %+v, want the healthy group synced on every pass", res)
				}
				if now := tc.tried(f, f.group); now > tries {
					tries = now
					retries++
					// The failure is reported as the group's own, with its class.
					if !errors.Is(err, tc.cause) || !slices.Contains(classesOf(err), tc.class) {
						t.Fatalf("a retry's pass reports %v (%v), want the failure with its class %q", err, classesOf(err), tc.class)
					}
				}
			}
			if endedEarly != 0 {
				t.Fatalf("%d passes ended early in two hours while one group retried, want none: each would fail the installation's pass", endedEarly)
			}
			if retries < 5 {
				t.Fatalf("%d retries in two hours, want the group still tried", retries)
			}
			if len(f.n.forgotten) != 0 {
				t.Fatalf("forgotten %v, want the group kept", f.n.forgotten)
			}
			f.requireReAdd(t, f.channel, false)
		})
	}
}

// Fix round 2 (I-1a). A pruned group whose try failed before it staged anything stays ACTIVE, so its retry begins with
// its plain sync, and that sync reads the group's GroupInfo first. The whole step belongs to the group's turn: when that
// read answers 5xx, on one pass after another, each pass still syncs the group that is well and runs to its end.
//
// Before, the scan synced the group in its place, and the pass ended there, with the healthy group behind it not
// synced and the installation's music closed.
func TestAGroupInTroubleIsNotSyncedBeforeItsTurn(t *testing.T) {
	unavailable := apiRefusal(503, "E_UNAVAILABLE")
	inTrouble := func(t *testing.T) (f *resyncFixture, healthy id.ID) {
		f = newResyncFixture(t)
		_, healthy = f.addHealthyGroup()
		f.s.treeErrFor = map[id.ID]error{f.group: unavailable}
		if _, err := f.pass(t); !errors.Is(err, unavailable) || failedAlone(err) {
			t.Fatalf("first pass: %v, want the group's first failure to end it", err)
		}
		return f, healthy
	}
	t.Run("its GroupInfo read answers 5xx on four passes in a row", func(t *testing.T) {
		f, _ := inTrouble(t)
		f.s.infoErrFor = map[id.ID]error{f.group: unavailable}
		for pass := range 4 {
			res, err := f.passAt(t, 2*time.Hour)
			if !failedAlone(err) || !slices.Contains(classesOf(err), "E_UNAVAILABLE") {
				t.Fatalf("pass %d: %v, want it to run to its end with the failure as the group's own", pass+1, err)
			}
			if res.GroupsSynced != 1 {
				t.Fatalf("pass %d: result %+v, want the healthy group synced", pass+1, res)
			}
			if res.RetryAfter == 0 || res.More {
				t.Fatalf("pass %d: result %+v, want the group's retry on its own back-off", pass+1, res)
			}
		}
		// The server is well again: the group resyncs in its turn.
		f.s.infoErrFor, f.s.treeErrFor = nil, nil
		if _, err := f.passAt(t, 2*time.Hour); err != nil || f.postsTo(f.group) != 1 {
			t.Fatalf("once the server is well: %v, %d posts; want the group resynced", err, f.postsTo(f.group))
		}
	})
	t.Run("no healthy group meets the outage", func(t *testing.T) {
		f, healthy := inTrouble(t)
		f.s.infoErrFor = map[id.ID]error{f.group: unavailable, healthy: unavailable}
		for pass := range 4 {
			res, err := f.passAt(t, 2*time.Hour)
			requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, unavailable)
			if failedAlone(err) || res.GroupsSynced != 0 {
				t.Fatalf("pass %d: %v, result %+v; want the outage to end the pass", pass+1, err, res)
			}
		}
	})
	t.Run("once the turns have ended, the groups after it are not read", func(t *testing.T) {
		f, _ := inTrouble(t)
		_, second := f.addGroup()
		f.s.treeErrFor[second] = unavailable
		if _, err := f.passAt(t, time.Second); failedAlone(err) {
			t.Fatalf("the second group's first failure: %v, want it to end its pass", err)
		}
		f.s.infoErrFor = map[id.ID]error{f.group: unavailable, second: errors.New("read after the turns ended")}
		res, err := f.passAt(t, 2*time.Hour)
		if !failedAlone(err) || !res.More || res.GroupsSynced != 1 {
			t.Fatalf("pass: %v, result %+v; want it run to its end and another asked for", err, res)
		}
		if got := classesOf(err); !slices.Equal(got, []string{"E_UNAVAILABLE", "turn_waiting"}) {
			t.Fatalf("classes %v, want the failure and the group that waits for its turn", got)
		}
	})
	// Failed syncs lengthen the back-off that holds the resync. E_PRUNED is an answer: it ends a back-off that only syncs
	// built, and the group's first resync is posted on the pass that learns of it.
	t.Run("a group found pruned after a long failure of its syncs resyncs at once", func(t *testing.T) {
		f := newResyncFixture(t)
		f.addHealthyGroup()
		f.s.infoErrFor = map[id.ID]error{f.group: unavailable}
		for range 14 {
			_, _ = f.passAt(t, 2*time.Hour)
		}
		f.s.infoErrFor = nil
		if _, err := f.passAt(t, time.Minute); err != nil || f.postsTo(f.group) != 1 {
			t.Fatalf("once the server answers: %v, %d posts; want the group resynced at once", err, f.postsTo(f.group))
		}
	})
	t.Run("a back-off that a resync's try built still holds it", func(t *testing.T) {
		f, _ := inTrouble(t)
		f.s.treeErrFor = nil
		if _, err := f.passAt(t, time.Second); !failedAlone(err) || f.postsTo(f.group) != 0 {
			t.Fatalf("a second after the failed try: %v, %d posts; want it held", err, f.postsTo(f.group))
		}
	})
	t.Run("a sync that is served ends its trouble", func(t *testing.T) {
		f, _ := inTrouble(t)
		// The Bot is at the group's head again: there is nothing to read, and nothing pruned to meet.
		f.n.row(f.group).NextSequence = f.s.infos[f.group].NextSequence
		if res, err := f.passAt(t, 2*time.Hour); err != nil || res.GroupsSynced != 2 {
			t.Fatalf("pass: %v, result %+v; want both groups synced", err, res)
		}
		if _, failed := f.r.resyncMemory().lastFailure(f.group); failed {
			t.Fatal("the group is still held to be in trouble")
		}
	})
}

// Fix round 2 (m-1). A group whose reads answer 5xx from its very first sync, a text group or a call, never came as far
// as a resync try, so it was never held to be in trouble: it ended every pass at its place in the scan, with the groups
// behind it not synced and the installation's music closed. Its first failure still ends its pass, and puts it in
// trouble: from then on it takes its turn, and every pass runs to its end.
func TestAGroupTheServerFailsFromItsFirstSyncTakesItsTurn(t *testing.T) {
	unavailable := apiRefusal(503, "E_UNAVAILABLE")
	for _, tc := range []struct {
		name  string
		phase MembershipPhase
		setup func(f *resyncFixture) (failing, healthy id.ID)
	}{
		{"a text group", MembershipPhaseTextSourceSync, func(f *resyncFixture) (failing, healthy id.ID) {
			_, healthy = f.addHealthyGroup()
			return f.group, healthy
		}},
		{"a call", MembershipPhaseCallSourceSync, func(f *resyncFixture) (failing, healthy id.ID) {
			_, failing = f.addCall(2)
			_, healthy = f.addHealthyGroup()
			f.n.groups = f.n.groups[1:]
			f.s.channels = f.s.channels[1:]
			return failing, healthy
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			failing, healthy := tc.setup(f)
			f.n.row(failing).NextSequence = f.s.infos[failing].NextSequence
			f.s.infoErrFor = map[id.ID]error{failing: unavailable}
			res, err := f.pass(t)
			requireMembershipPhase(t, err, tc.phase, unavailable)
			if failedAlone(err) || res.GroupsSynced != 0 || res.RetryAfter != textResyncRetryBase {
				t.Fatalf("first pass: %v, result %+v; want the first failure to end it, and a retry on the group's back-off", err, res)
			}
			for pass := range 4 {
				res, err = f.passAt(t, 2*time.Second)
				requireMembershipPhase(t, err, tc.phase, unavailable)
				if !failedAlone(err) || res.GroupsSynced != 1 || res.More || res.RetryAfter == 0 {
					t.Fatalf("pass %d: %v, result %+v; want it run to its end with the healthy group synced", pass+2, err, res)
				}
			}
			// The back-off does not hold the plain sync: the server serves the group again, and the next pass syncs it.
			f.s.infoErrFor = nil
			if res, err = f.passAt(t, time.Millisecond); err != nil || res.GroupsSynced != 2 {
				t.Fatalf("once the server is well: %v, result %+v; want both groups synced", err, res)
			}
			// And it is well again: its next failure is met in the scan and ends the pass, as an outage would.
			f.s.infoErrFor = map[id.ID]error{failing: unavailable, healthy: unavailable}
			for range 4 {
				if res, err = f.passAt(t, 2*time.Second); failedAlone(err) || !errors.Is(err, unavailable) || res.GroupsSynced != 0 {
					t.Fatalf("an outage: %v, result %+v; want every pass ended by it", err, res)
				}
			}
			// The outage is over for the healthy group alone. It is synced in its turn, and that is enough to show the
			// server serving a group: the other one's failure is its own again.
			f.s.infoErrFor = map[id.ID]error{failing: unavailable}
			ended := 0
			for range 4 {
				if _, err = f.passAt(t, 2*time.Second); !failedAlone(err) {
					ended++
				}
			}
			if ended > 1 || !failedAlone(err) {
				t.Fatalf("%d passes ended early after the outage, the last one %v; want at most the one whose first turn was the failing group's", ended, err)
			}
		})
	}
}

// Such a failure ends the turns: the groups in trouble after it are not tried on that pass, because the server may be
// failing for them all. They wait for the pass's try, so another pass is asked for, and each gets its turn.
func TestAServerFailureInTheTurnsEndsTheTurnsNotThePass(t *testing.T) {
	f := newResyncFixture(t)
	_, second := f.addGroup()
	f.addHealthyGroup()
	unavailable := apiRefusal(503, "E_UNAVAILABLE")
	f.s.treeErrFor = map[id.ID]error{f.group: unavailable, second: unavailable}
	// Each group's first failure ends its pass.
	for range 2 {
		if _, err := f.passAt(t, 2*time.Hour); !errors.Is(err, unavailable) || failedAlone(err) {
			t.Fatalf("a first failure: %v, want it to end its pass", err)
		}
	}
	// Both are in trouble. The one that has waited longest is tried and fails; the other is not asked.
	res, err := f.passAt(t, 2*time.Hour)
	if !failedAlone(err) || !errors.Is(err, unavailable) {
		t.Fatalf("pass: %v, want it to run to its end with the failure as the group's own", err)
	}
	if want := []id.ID{f.group, second, f.group}; !slices.Equal(f.s.treeReads, want) {
		t.Fatalf("tries, by group: %v, want %v: the turns end at the first failure of the server's", f.s.treeReads, want)
	}
	if !res.More || res.GroupsSynced != 1 {
		t.Fatalf("result %+v; want the healthy group synced and another pass asked for, for the group that was not tried", res)
	}
	// The next pass is the other group's turn.
	if _, err = f.passAt(t, 2*time.Second); !failedAlone(err) {
		t.Fatalf("next pass: %v, want it to run to its end", err)
	}
	if want := []id.ID{f.group, second, f.group, second}; !slices.Equal(f.s.treeReads, want) {
		t.Fatalf("tries, by group: %v, want %v", f.s.treeReads, want)
	}
}

// What must still end the pass. A failure of the server's in the turns is taken for the group's own only because a
// group synced on that pass: the server served it, so an outage would have been met there. With no group synced,
// nothing on the pass shows the server serving a group, and the failure ends the pass as before. A real outage ends
// the pass at the first group that is well. And what ends a pass for another reason than the server (a cancel, a
// deferral, a helper that is gone) ends it in the turns too.
func TestAServerOutageStillEndsThePassWhenOnlyGroupsInTroubleRemain(t *testing.T) {
	for _, tc := range serverFailures() {
		t.Run("only groups in trouble: "+tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			_, second := f.addGroup()
			tc.fail(f, tc.cause, f.group, second)
			for range 2 {
				if _, err := f.passAt(t, 2*time.Hour); !errors.Is(err, tc.cause) || failedAlone(err) {
					t.Fatalf("a first failure: %v, want it to end its pass", err)
				}
			}
			tries := tc.tried(f, f.group) + tc.tried(f, second)
			for range 3 {
				res, err := f.passAt(t, 2*time.Hour)
				requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, tc.cause)
				if failedAlone(err) || res.GroupsSynced != 0 {
					t.Fatalf("pass: %v, result %+v; want the pass ended by the failure, with no group synced", err, res)
				}
				// The pass ends at that group: the other group in trouble is not tried behind it.
				if now := tc.tried(f, f.group) + tc.tried(f, second); now != tries+1 {
					t.Fatalf("%d tries on a pass the server failed, want one", now-tries)
				}
				tries++
			}
		})
	}
	t.Run("an outage is met by the group that is well", func(t *testing.T) {
		f := newResyncFixture(t)
		_, healthy := f.addHealthyGroup()
		unavailable := apiRefusal(503, "E_UNAVAILABLE")
		f.s.treeErrFor = map[id.ID]error{f.group: unavailable}
		if _, err := f.pass(t); failedAlone(err) {
			t.Fatalf("first pass: %v", err)
		}
		// The group is in trouble and takes its turn last. The outage: the server fails every group's reads.
		f.s.infoErrFor = map[id.ID]error{healthy: unavailable}
		tries := f.treeReadsOf(f.group)
		res, err := f.passAt(t, 2*time.Hour)
		requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, unavailable)
		if failedAlone(err) || res.GroupsSynced != 0 || f.treeReadsOf(f.group) != tries {
			t.Fatalf("pass: %v, result %+v, tries of the group in trouble %d; want the pass ended at the healthy group", err, res, f.treeReadsOf(f.group)-tries)
		}
	})
	t.Run("an outage that begins behind the healthy group is met by the next pass", func(t *testing.T) {
		f := newResyncFixture(t)
		_, healthy := f.addHealthyGroup()
		unavailable := apiRefusal(503, "E_UNAVAILABLE")
		f.s.treeErrFor = map[id.ID]error{f.group: unavailable}
		if _, err := f.pass(t); failedAlone(err) {
			t.Fatalf("first pass: %v", err)
		}
		if _, err := f.passAt(t, 2*time.Hour); !failedAlone(err) {
			t.Fatalf("the pass the outage began in: %v, want it to run to its end", err)
		}
		f.s.infoErrFor = map[id.ID]error{healthy: unavailable}
		if _, err := f.passAt(t, 2*time.Second); failedAlone(err) || !errors.Is(err, unavailable) {
			t.Fatalf("the next pass: %v, want it ended at the healthy group", err)
		}
	})
	retry := uint64(1500)
	for _, tc := range []struct {
		name  string
		cause error
		// helper: the failure is the helper's, met when the try stages its upload.
		helper bool
	}{
		{name: "no gateway", cause: client.ErrNoGateway},
		{name: "a rate refusal", cause: &client.APIError{Status: 429, Code: "E_RATE_LIMITED", Outcome: client.OutcomeDefinitive, RetryAfterMS: &retry}},
		{name: "a cancelled call", cause: context.Canceled},
		{name: "the helper is gone", cause: helper.ErrClosed, helper: true},
		{name: "the helper does not answer in time", cause: fmt.Errorf("helper call: %w", os.ErrDeadlineExceeded), helper: true},
	} {
		t.Run("in the turns, still ends the pass: "+tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			f.addHealthyGroup()
			unavailable := apiRefusal(503, "E_UNAVAILABLE")
			f.s.treeErrFor = map[id.ID]error{f.group: unavailable}
			if _, err := f.pass(t); failedAlone(err) {
				t.Fatalf("first pass: %v", err)
			}
			if tc.helper {
				f.s.treeErrFor, f.n.externalErrFor = nil, map[id.ID]error{f.group: tc.cause}
			} else {
				f.s.treeErrFor[f.group] = tc.cause
			}
			res, err := f.passAt(t, 2*time.Hour)
			requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, tc.cause)
			if failedAlone(err) || res.GroupsSynced != 1 {
				t.Fatalf("pass: %v, result %+v; want the pass ended in the turns, after the healthy group synced", err, res)
			}
		})
	}
}

// The group's own back-off. A try that keeps going unjudged backs off further each time: five seconds, doubling, up to
// an hour, and there it stays, whether the try made a post or failed before one. Before, a try that had made its post
// came back every five minutes without end, and a pass that came more than an hour late started the back-off over.
func TestAnUnansweredTrysBackOffGrowsToAnHour(t *testing.T) {
	want := []time.Duration{5 * time.Second, 10 * time.Second, 20 * time.Second, 40 * time.Second, 80 * time.Second, 160 * time.Second,
		320 * time.Second, 640 * time.Second, 1280 * time.Second, 2560 * time.Second, time.Hour, time.Hour, time.Hour, time.Hour}
	for _, tc := range serverFailures() {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			f.addHealthyGroup()
			tc.fail(f, tc.cause, f.group)
			res, _ := f.pass(t)
			var delays []time.Duration
			for range want {
				if res.More || res.RetryAfter == 0 {
					t.Fatalf("result %+v after %v; want the group on its own back-off and nothing else asked for", res, delays)
				}
				delays = append(delays, res.RetryAfter)
				tries := tc.tried(f, f.group)
				// A pass inside the back-off tries nothing, and says how much of it is left.
				if early, _ := f.passAt(t, res.RetryAfter-time.Second); tc.tried(f, f.group) != tries || early.RetryAfter != time.Second {
					t.Fatalf("a pass a second before the back-off's end: %d tries, %v left; want none and one second", tc.tried(f, f.group)-tries, early.RetryAfter)
				}
				if res, _ = f.passAt(t, time.Second); tc.tried(f, f.group) != tries+1 {
					t.Fatalf("%d tries at the back-off's end, want one", tc.tried(f, f.group)-tries)
				}
			}
			if !slices.Equal(delays, want) {
				t.Fatalf("back-offs %v, want them doubled up to an hour and kept there: %v", delays, want)
			}
			// It stays there when a pass comes late: the next try does not start the back-off over.
			if res, _ = f.passAt(t, 5*time.Hour); res.RetryAfter != time.Hour {
				t.Fatalf("after a try five hours on: retry after %v, want the hour kept", res.RetryAfter)
			}
		})
	}
	// A pass the group did not ask for syncs it inside its back-off. That failure moves the group's place among the
	// groups in trouble, and neither lengthens its back-off nor puts off its end.
	t.Run("a failure inside the back-off leaves its end alone", func(t *testing.T) {
		memory, group, now := NewResyncMemory(), membershipID(4), time.Unix(1_800_000_000, 0)
		until := memory.failed(group, now)
		if again := memory.failed(group, now.Add(2*time.Second)); !again.Equal(until) {
			t.Fatalf("the back-off ends at %v, want %v", again, until)
		}
		if failedAt, _ := memory.lastFailure(group); !failedAt.Equal(now.Add(2 * time.Second)) {
			t.Fatalf("last failure at %v, want the later one", failedAt)
		}
		if next := memory.failed(group, until); next.Sub(until) != 10*time.Second {
			t.Fatalf("the back-off after its end: %v, want it doubled once", next.Sub(until))
		}
	})
	t.Run("a try the server judges ends it", func(t *testing.T) {
		memory, group, now := NewResyncMemory(), membershipID(4), time.Unix(1_800_000_000, 0)
		for range 4 {
			now = memory.failed(group, now)
		}
		memory.clear(group)
		if until := memory.failed(group, now); until.Sub(now) != 5*time.Second {
			t.Fatalf("the back-off after a judged try: %v, want it started over", until.Sub(now))
		}
	})
}
