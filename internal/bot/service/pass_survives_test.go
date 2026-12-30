package service

// Winter follow-ups, Task 14: a pass, a poll or an installation must not stop because one group, one Welcome or one
// attempt is in trouble, and a failure that concerns the whole server must still end the pass at once.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// passAt moves the fixture's clock on and runs a pass.
func (f *resyncFixture) passAt(t *testing.T, after time.Duration) (MembershipResult, error) {
	t.Helper()
	f.clock = f.clock.Add(after)
	return f.pass(t)
}

func (f *resyncFixture) postsTo(group id.ID) int {
	n := 0
	for _, to := range f.s.postedTo {
		if to == group {
			n++
		}
	}
	return n
}

// classesOf is the classes of the groups that failed alone in a pass, sorted.
func classesOf(err error) []string {
	var classes []string
	for _, failure := range IsolatedGroupFailures(err) {
		classes = append(classes, failure.Class())
	}
	slices.Sort(classes)
	return classes
}

// Behaviour 1. Only a try that reached the server with a post is the pass's one try. A group whose try fails before
// any post, on every pass, steps aside on a back-off of its own, and the scan moves on: the pruned group after it is
// resynced. Before, the failing group took the try on every pass and the group after it never resynced (review I-1).
func TestAGroupWhoseTryFailsBeforeAPostDoesNotStarveTheNextPrunedGroup(t *testing.T) {
	conflict := apiRefusal(409, "E_CONFLICT")
	stageRefused := &helper.StatusError{Status: 1}
	unavailable := apiRefusal(503, "E_UNAVAILABLE")
	treeAnswers503 := func(f *resyncFixture) { f.s.treeErrFor = map[id.ID]error{f.group: unavailable} }
	for _, tc := range []struct {
		name string
		// fail makes every try of the first group fail before a post.
		fail  func(f *resyncFixture)
		cause error
		// endsPass: the failure is the server's, so the pass ends at the first group and the second waits a pass,
		// which comes after next.
		endsPass bool
		next     time.Duration
	}{
		{name: "the helper refuses to stage it", fail: func(f *resyncFixture) { f.n.externalErrFor = map[id.ID]error{f.group: stageRefused} }, cause: stageRefused},
		{name: "its tree read is refused", fail: func(f *resyncFixture) { f.s.treeErrFor = map[id.ID]error{f.group: conflict} }, cause: conflict},
		{name: "its tree read answers 503", fail: treeAnswers503, cause: unavailable, endsPass: true, next: 2 * time.Second},
		// The review's probe: the passes are two hours apart, so the failing group's back-off is long over on each.
		{name: "its tree read answers 503, the next pass two hours on", fail: treeAnswers503, cause: unavailable, endsPass: true, next: 2 * time.Hour},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			_, second := f.addGroup()
			tc.fail(f)
			res, err := f.pass(t)
			if !errors.Is(err, tc.cause) || failedAlone(err) == tc.endsPass {
				t.Fatalf("first pass: %v (ran to its end: %v), want the first group's failure reported", err, failedAlone(err))
			}
			if res.RetryAfter != textResyncRetryBase {
				t.Fatalf("retry after %v, want the failing group's own back-off (%v)", res.RetryAfter, textResyncRetryBase)
			}
			if tc.endsPass {
				// The server failed: the second group is not asked on this pass. On the next one the first group takes
				// its turn after the second, whether its own back-off is over or not.
				if f.postsTo(second) != 0 {
					t.Fatalf("posts to the second group %d on a pass the server failed, want none", f.postsTo(second))
				}
				if _, err = f.passAt(t, tc.next); !failedAlone(err) {
					t.Fatalf("second pass: %v, want it to run to its end", err)
				}
			}
			if f.postsTo(f.group) != 0 || f.postsTo(second) != 1 || f.n.row(second).State != 2 {
				t.Fatalf("posts to the first group %d, to the second %d, the second's state %d; want the second group resynced, the first never posted",
					f.postsTo(f.group), f.postsTo(second), f.n.row(second).State)
			}
			// The first group goes on failing on every pass. It is kept and reported, on a back-off that grows, and it
			// is never forgotten or reported for a re-add.
			tries := f.s.count("GroupTree")
			for range 6 {
				if _, err = f.passAt(t, 2*time.Second); err == nil {
					t.Fatal("a pass with the failing group reports nothing")
				}
			}
			if got := f.s.count("GroupTree") - tries; got < 1 || got > 2 {
				t.Fatalf("%d tries of the failing group in six passes two seconds apart, want its own back-off to space them (1 or 2)", got)
			}
			for _, read := range f.s.treeReads[tries:] {
				if read != f.group {
					t.Fatal("the resynced group was tried again")
				}
			}
			if f.postsTo(f.group) != 0 || len(f.n.forgotten) != 0 || f.state() == 4 {
				t.Fatalf("posts %d, forgotten %v, state %d; want the failing group kept", f.postsTo(f.group), f.n.forgotten, f.state())
			}
			f.requireReAdd(t, f.channel, false)
		})
	}
}

// The same for a group whose posts the server does not judge, on every pass (review I-1's second probe): the group
// steps aside between its posts, and the pruned group after it is resynced.
func TestAGroupWhosePostsGoUnjudgedDoesNotStarveTheNextPrunedGroup(t *testing.T) {
	lost := &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}
	busy := apiRefusal(409, "E_BUSY")
	for _, tc := range []struct {
		name     string
		answer   *client.APIError
		endsPass bool
		// next is how long after the first pass the second comes.
		next time.Duration
	}{
		{name: "an unknown outcome", answer: lost, endsPass: true, next: 2 * time.Second},
		// The review's probe: passes five seconds apart, so the first group's back-off is just over on each.
		{name: "an unknown outcome, the passes five seconds apart", answer: lost, endsPass: true, next: 5 * time.Second},
		{name: "an unknown outcome, the next pass two hours on", answer: lost, endsPass: true, next: 2 * time.Hour},
		{name: "a busy answer about the group", answer: busy, next: 2 * time.Second},
		{name: "a busy answer about the group, the passes five seconds apart", answer: busy, next: 5 * time.Second},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			_, second := f.addGroup()
			f.s.resyncErrFor = map[id.ID]error{f.group: tc.answer}
			// The lost-reply check finds the server's GroupInfo unchanged: nothing proves the post.
			res, err := f.pass(t)
			if !errors.Is(err, tc.answer) || failedAlone(err) == tc.endsPass || f.postsTo(f.group) != 1 {
				t.Fatalf("first pass: %v, posts %d; want the first group's post reported", err, f.postsTo(f.group))
			}
			if tc.endsPass == res.More {
				t.Fatalf("More = %v; want another pass asked for exactly when this one ran to its end with a group waiting for its try", res.More)
			}
			if _, err = f.passAt(t, tc.next); err == nil {
				t.Fatal("second pass reports nothing while the first group waits")
			}
			if f.postsTo(second) != 1 || f.n.row(second).State != 2 || f.postsTo(f.group) != 1 {
				t.Fatalf("posts to the second group %d (state %d), to the first %d; want the second resynced on the pass after",
					f.postsTo(second), f.n.row(second).State, f.postsTo(f.group))
			}
			// The same staged upload is posted again once its back-off is over, and no new one is staged.
			if _, err = f.passAt(t, 5*time.Second); !errors.Is(err, tc.answer) || f.postsTo(f.group) != 2 || !bytes.Equal(f.s.posted[0], f.s.posted[2]) {
				t.Fatalf("after the back-off: %v, posts to the first group %d; want the same upload posted again", err, f.postsTo(f.group))
			}
			if len(f.n.joinOps) != 2 {
				t.Fatalf("uploads staged %d, want one for each group", len(f.n.joinOps))
			}
		})
	}
}

// Groups in trouble take the pass's try in turns. Three pruned groups whose every try the server fails (so each
// group's first failure ends its pass) and a fourth that is well: the fourth is resynced as soon as each of the three
// has failed once, and from then on the three are tried in turn, the one that has waited longest first. The passes are
// two hours apart, so no back-off decides any of it. Once the fourth group syncs, a turn's failure is that group's own
// and the pass runs to its end (fix round 1, review I-1).
func TestGroupsInTroubleTakeThePassesTryInTurns(t *testing.T) {
	f := newResyncFixture(t)
	_, second := f.addGroup()
	third, fourth := membershipID(24), membershipID(26)
	for i, group := range []id.ID{third, fourth} {
		channel := membershipID(byte(23 + 2*i))
		f.s.channels = append(f.s.channels, client.Channel{ID: channel, CommunityID: f.community, Kind: 0, TextGroupID: &group})
		f.n.groups = append(f.n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &f.community, Target: channel, State: 2, NextSequence: 3, Epoch: 5})
		f.s.infos[group] = &client.GroupInfo{Epoch: 8, Info: []byte{0x4C + byte(i)}, TreeHash: bytes.Repeat([]byte{9 + byte(i)}, 32), NextSequence: 70}
		f.channels.set(channel, true)
	}
	unavailable := apiRefusal(503, "E_UNAVAILABLE")
	f.s.treeErrFor = map[id.ID]error{f.group: unavailable, second: unavailable, third: unavailable}
	var endedEarly []bool
	for range 7 {
		_, err := f.passAt(t, 2*time.Hour)
		if err == nil {
			t.Fatal("a pass with groups in trouble reports nothing")
		}
		endedEarly = append(endedEarly, !failedAlone(err))
	}
	// Passes 1 to 3: each group in trouble fails once, and ends its pass. Pass 4: the fourth group is reached and
	// resynced, and the three wait behind its post. Passes 5 to 7: the three again, in the order they have waited.
	want := []id.ID{f.group, second, third, fourth, f.group, second, third}
	if !slices.Equal(f.s.treeReads, want) {
		t.Fatalf("tries, by group: %v, want each group in trouble in turn and the healthy group as soon as it is reached: %v", f.s.treeReads, want)
	}
	if f.postsTo(fourth) != 1 || f.n.row(fourth).State != 2 || len(f.s.postedTo) != 1 {
		t.Fatalf("posts %v, the fourth group's state %d; want the healthy group resynced, and nothing posted for the others", f.s.postedTo, f.n.row(fourth).State)
	}
	if want := []bool{true, true, true, false, false, false, false}; !slices.Equal(endedEarly, want) {
		t.Fatalf("passes that ended early: %v, want only the three first failures to end a pass: %v", endedEarly, want)
	}
}

// realClientFailure is what the real client answers for a read the server did not answer: the connection fails, or
// the request times out. The client reports both with a plain error and nothing to tell them by.
func realClientFailure(t *testing.T, timeout bool) error {
	t.Helper()
	instance := id.New()
	discovery, err := cborx.Marshal([]any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}, instance, uint64(1), "probe", uint64(0), []any{uint64(0)}, uint64(1), id.New(), make([]byte, 32)})
	if err != nil {
		t.Fatal(err)
	}
	api, err := client.New(client.Config{BaseURL: "https://example.invalid", InstanceID: instance, Timeout: 50 * time.Millisecond,
		HTTPClient: &http.Client{Transport: roundTripper(func(r *http.Request) (*http.Response, error) {
			if r.URL.Path == "/v1/instance" {
				return &http.Response{StatusCode: http.StatusOK, Header: http.Header{"Content-Type": []string{"application/cbor"}}, Body: io.NopCloser(bytes.NewReader(discovery)), Request: r}, nil
			}
			if timeout {
				<-r.Context().Done()
				return nil, r.Context().Err()
			}
			return nil, errors.New("dial tcp: connection refused")
		})}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err = api.Discover(t.Context()); err != nil {
		t.Fatalf("discover: %v", err)
	}
	session, err := api.Session("token")
	if err != nil {
		t.Fatal(err)
	}
	_, err = session.GroupInfo(t.Context(), membershipID(6))
	var apiErr *client.APIError
	if err == nil || errors.As(err, &apiErr) {
		t.Fatalf("the client's answer to an unanswered read: %v, want a plain error", err)
	}
	return err
}

type roundTripper func(*http.Request) (*http.Response, error)

func (f roundTripper) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

// Behaviour 4. A failure of the server or the transport ends the pass at that group: the groups after it would only
// meet it again, so none of them is requested (PR #310 review M-2). It stands beside
// TestADeferralARateRefusalOrACancelEndsThePassAtTheFirstGroup; a refusal about the group itself leaves the later
// groups to sync (TestAPrunedGroupDoesNotStopTheGroupsAfterIt).
func TestAServerWideFailureEndsThePassAtTheFirstGroup(t *testing.T) {
	for _, tc := range []struct {
		name  string
		cause error
		// helper: the failure is the helper's, not the server's.
		helper bool
	}{
		{name: "503", cause: apiRefusal(503, "E_UNAVAILABLE")},
		{name: "500 with no body the client knows", cause: &client.APIError{Status: 500, Code: "E_INTERNAL", Outcome: client.OutcomeDefinitive}},
		{name: "an unknown outcome", cause: &client.APIError{Status: 502, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}},
		{name: "timeout", cause: realClientFailure(t, true)},
		{name: "connection error", cause: realClientFailure(t, false)},
		{name: "the helper is gone", cause: helper.ErrClosed, helper: true},
		{name: "the helper does not answer in time", cause: fmt.Errorf("helper call: %w", os.ErrDeadlineExceeded), helper: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r, n, s, community, group, otherGroup := twoGroupFixture(t)
			n.groups = append(n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: membershipID(3), State: 2, NextSequence: 7, Epoch: 2})
			n.cursors[group] = native.GroupCursor{Sequence: 6, Epoch: 2}
			s.heads[group] = 7
			if tc.helper {
				n.cursorErr = map[id.ID]error{otherGroup: tc.cause}
			} else {
				s.refuse[otherGroup] = tc.cause
			}

			result, err := r.reconcileOnce(context.Background(), s)
			requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, tc.cause)
			if len(s.synced) != 1 || s.synced[0] != otherGroup || len(s.cursors) != 0 || result.GroupsSynced != 0 {
				t.Fatalf("groups requested %v, cursors %v, result %+v; want the pass ended at the first group (%v)",
					s.synced, s.cursors, result, otherGroup)
			}
			if IsolatedGroupFailures(err) != nil {
				t.Fatal("a pass the server ended early reads as one that ran to its end")
			}
		})
	}
}

// silentNative is a helper that no longer answers.
type silentNative struct {
	*multiNative
	cause error
}

func (n silentNative) Groups(context.Context) ([]native.GroupInfo, error) { return nil, n.cause }

// The pass asks the helper for its groups before anything one group could fail alone at. A helper that stopped answering
// ends it there: what follows the pass in a text poll does not run, and only the Bot's health probe tells dillad.
func TestASilentHelperEndsThePassAtItsFirstQuestion(t *testing.T) {
	for _, cause := range []error{helper.ErrOutcomeUnknown, helper.ErrClosed, os.ErrDeadlineExceeded, errors.New("helper refused")} {
		r, n, s, _, _, _ := twoGroupFixture(t)
		r.native = silentNative{n, cause}
		_, err := r.reconcileOnce(context.Background(), s)
		if !errors.Is(err, cause) || IsolatedGroupFailures(err) != nil {
			t.Fatalf("error %v, want the pass ended by %v", err, cause)
		}
		if len(s.synced) != 0 {
			t.Fatalf("groups requested %v after the helper fell silent", s.synced)
		}
	}
}

// Behaviour 9. The sync loop's guard asks client.IsDeferred alone: it covers every rate refusal, so the
// RateLimitError operand that stood beside it is gone. TestADeferralARateRefusalOrACancelEndsThePassAtTheFirstGroup
// shows the loop still ending on a 429.
func TestARateRefusalIsADeferral(t *testing.T) {
	retry := uint64(1500)
	refusal := &client.APIError{Status: 429, Code: "E_RATE_LIMITED", Outcome: client.OutcomeDefinitive, RetryAfterMS: &retry}
	for name, err := range map[string]error{
		"bare":                    refusal,
		"wrapped":                 fmt.Errorf("sync: %w", refusal),
		"in a phase error":        membershipPhaseError(MembershipPhaseTextSourceSync, refusal),
		"joined with a cancel":    errors.Join(refusal, context.Canceled),
		"joined with another":     errors.Join(refusal, fmt.Errorf("again: %w", refusal)),
		"marked as a failed call": unanswered(fmt.Errorf("sync: %w", refusal)),
	} {
		t.Run(name, func(t *testing.T) {
			if client.RateLimitError(err) == nil {
				t.Fatal("the fixture is not a rate refusal")
			}
			if !client.IsDeferred(err) {
				t.Fatal("a rate refusal is not a deferral: the sync loop's guard would run past it")
			}
			var failures GroupFailures
			if failures.Failed(context.Background(), MembershipPhaseTextSourceSync, err) == nil || failures.Err() != nil {
				t.Fatal("a rate refusal does not end the pass")
			}
		})
	}
}

// manyGroups is twoGroupFixture with one more held group for each cause, failing with it, and a healthy group after
// them all, which has nothing to catch up on.
func manyGroups(t *testing.T, causes ...error) (r *MembershipReconciler, s *multiSession, healthy id.ID) {
	t.Helper()
	r, n, s, community, _, first := twoGroupFixture(t)
	add := func(i int, head uint64) id.ID {
		channel, group := membershipID(byte(40+2*i)), membershipID(byte(41+2*i))
		s.channels = append(s.channels, client.Channel{ID: channel, CommunityID: community, Kind: 0, TextGroupID: &group})
		n.groups = append(n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 1, Epoch: 1})
		s.heads[group] = head
		return group
	}
	for i, cause := range causes {
		group := first
		if i > 0 {
			group = add(i, 3) // behind the server's head: its sync reads a page
		}
		s.refuse[group] = cause
	}
	return r, s, add(len(causes), 1)
}

// Behaviour 6. The pass's error carries the failure class of every group that failed alone, each class once (PR #310
// review M-5: only the first group's failure was reported, so a second kind of trouble stayed hidden until the first
// recovered).
func TestEveryIsolatedGroupFailureClassIsReportedOnce(t *testing.T) {
	forbidden, forbiddenAgain := apiRefusal(403, "E_FORBIDDEN"), apiRefusal(403, "E_FORBIDDEN")
	pruned := apiRefusal(410, "E_PRUNED")
	malformed := client.ErrProtocol
	r, s, healthy := manyGroups(t, forbidden, pruned, forbiddenAgain, malformed)

	result, err := r.reconcileOnce(context.Background(), s)
	if got, want := classesOf(err), []string{"E_FORBIDDEN", "E_PRUNED", "other"}; !slices.Equal(got, want) {
		t.Fatalf("classes reported %v, want each class once: %v", got, want)
	}
	for _, cause := range []error{forbidden, pruned, malformed} {
		if !errors.Is(err, cause) {
			t.Fatalf("the pass error does not carry %v", cause)
		}
	}
	if errors.Is(err, forbiddenAgain) {
		t.Fatal("a class is carried twice")
	}
	for _, failure := range IsolatedGroupFailures(err) {
		if failure.Phase != MembershipPhaseTextSourceSync || failure.Error() != "membership reconciliation phase failed" {
			t.Fatalf("failure %q in phase %v, want the fixed text and the text sync phase", failure.Error(), failure.Phase)
		}
	}
	if err.Error() != "membership reconciliation phase failed" {
		t.Fatalf("the pass error leaks text: %q", err.Error())
	}
	if result.GroupsSynced != 1 || !slices.Contains(s.synced, healthy) || len(s.synced) != 5 {
		t.Fatalf("result %+v, groups requested %v; want every group tried and the healthy one synced", result, s.synced)
	}
}

// refusedWelcome is the fixture's group with a Welcome the helper answers as the test sets, on a row in state.
func refusedWelcome(t *testing.T, state uint64, answer native.GroupWelcomeOutcome) *resyncFixture {
	t.Helper()
	f := newResyncFixture(t)
	f.s.pageErr = nil // the catch-up is served: this is not about a pruned group
	switch state {
	case 2: // ACTIVE, and the Welcome is at least two epochs on: the helper reads it
		f.n.row(f.group).NextSequence = 40
	case 0xFF: // no row
		f.n.groups = nil
	default:
		f.n.row(f.group).State = state
	}
	f.n.welcomeTargets = map[id.ID]id.ID{f.group: f.channel}
	f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: answer}
	f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	return f
}

// welcomeCursor is the Welcome cursor the helper's state holds.
func (f *resyncFixture) welcomeCursor(t *testing.T) uint64 {
	t.Helper()
	cursor, _, err := f.r.loadMembershipCursor(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	return cursor
}

// Behaviour 3. A Welcome the helper refuses for a reason that will not change is acknowledged: the cursor moves past
// it, it is logged once by its code, the Bot holds nothing for its group, and the channel is reported for a re-add.
// Before, the pass failed at the Welcome stage on every pass (review O-1). A refusal that may change, and a failure
// of the helper's call, still end the pass with nothing acknowledged.
func TestARefusedWelcomeIsAcknowledgedAndItsChannelReportedForReAdd(t *testing.T) {
	const noRow = 0xFF
	for _, tc := range []struct {
		name   string
		state  uint64
		reason string
	}{
		{name: "it does not parse, no row held", state: noRow, reason: "E_CORE_INPUT"},
		{name: "OpenMLS refuses it, a gone row", state: 4, reason: "E_CORE_MLS"},
		{name: "another group holds the channel, no row held", state: noRow, reason: "E_CORE_STATE"},
		{name: "below the epoch floor, a NEEDS_RESYNC row", state: 3, reason: "E_CORE_INPUT"},
		{name: "its binding is wrong, an ACTIVE row", state: 2, reason: "E_BINDING"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := refusedWelcome(t, tc.state, native.GroupWelcomeOutcome{Outcome: 2, Reason: tc.reason})
			res, err := f.pass(t)
			if err != nil {
				t.Fatalf("pass: %v", err)
			}
			if len(f.s.acked) != 1 || f.s.acked[0] != 1 || res.Acknowledged != 1 || res.Applied != 0 || f.welcomeCursor(t) != 1 {
				t.Fatalf("acked %v, result %+v, cursor %d; want the Welcome acknowledged, not applied, and the cursor past it", f.s.acked, res, f.welcomeCursor(t))
			}
			// The Bot holds nothing for the group: whatever it held is forgotten before the Welcome is acknowledged.
			if !subsequence(*f.s.calls, "ApplyWelcomes", "GroupForget") || len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
				t.Fatalf("calls %v, forgotten %v; want the group forgotten", *f.s.calls, f.n.forgotten)
			}
			if row := f.n.row(f.group); row != nil && row.State != 4 {
				t.Fatalf("the helper holds the group in state %d after its Welcome was refused", row.State)
			}
			if res.GroupsSynced != 0 || f.s.count("Resync") != 0 {
				t.Fatalf("result %+v, resyncs %d; want nothing synced or resynced for the group", res, f.s.count("Resync"))
			}
			f.requireReAdd(t, f.channel, true) // on this very pass
			refused := f.logs.with("bot welcome refused by the helper")
			if len(refused) != 1 || refused[0]["code"] != tc.reason || len(refused[0]) != 2 {
				t.Fatalf("refusal logged %v, want one line with the code alone", refused)
			}
			// It is not served again: the next pass applies nothing, logs nothing more and still reports the channel.
			if _, err = f.pass(t); err != nil || f.s.count("ApplyWelcomes") != 1 || len(f.logs.with("bot welcome refused by the helper")) != 1 {
				t.Fatalf("next pass: %v, welcome applies %d", err, f.s.count("ApplyWelcomes"))
			}
			f.requireReAdd(t, f.channel, true)
		})
	}
	t.Run("an ACTIVE row the helper will not replace, its leaf gone", func(t *testing.T) {
		// The Welcome is not ahead of what the Bot holds: the helper refuses it for the row, without reading it. With
		// the leaf held the group stays (TestAnOlderWelcomeDoesNotCostTheBotAGroupItHoldsALeafIn).
		f := newResyncFixture(t)
		f.s.pageErr = apiRefusal(404, "E_NOT_FOUND")
		f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 5, CommitSequence: 2, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.s.acked) != 1 || len(f.n.forgotten) != 1 || f.state() != 4 {
			t.Fatalf("acked %v, forgotten %v, state %d; want the Welcome acknowledged and nothing held", f.s.acked, f.n.forgotten, f.state())
		}
		f.requireReAdd(t, f.channel, true)
	})
	for _, tc := range []struct {
		name   string
		state  uint64
		answer native.GroupWelcomeOutcome
		fail   error
	}{
		{name: "a store a newer build wrote", state: noRow, answer: native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_STORE_NEWER"}},
		{name: "a reason this Bot does not know", state: 3, answer: native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_SOMETHING_NEW"}},
		{name: "no reason", state: 3, answer: native.GroupWelcomeOutcome{Outcome: 2}},
		{name: "no expected entry", state: 3, answer: native.GroupWelcomeOutcome{Outcome: 3}},
		{name: "a registration of the Bot's own in flight", state: 0, answer: native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_BINDING"}},
		{name: "the helper's call fails", state: 3, fail: &helper.StatusError{Status: 9}},
	} {
		t.Run("not for good: "+tc.name, func(t *testing.T) {
			f := refusedWelcome(t, tc.state, tc.answer)
			if tc.fail != nil {
				f.n.applyErrs = []error{tc.fail, tc.fail}
			}
			for range 2 {
				_, err := f.pass(t)
				if err == nil || IsolatedGroupFailures(err) != nil {
					t.Fatalf("pass: %v, want the pass ended at the Welcome", err)
				}
			}
			if len(f.s.acked) != 0 || f.welcomeCursor(t) != 0 || len(f.n.forgotten) != 0 || f.s.count("ApplyWelcomes") != 2 {
				t.Fatalf("acked %v, cursor %d, forgotten %v, welcome applies %d; want nothing acknowledged or forgotten, and the Welcome applied again",
					f.s.acked, f.welcomeCursor(t), f.n.forgotten, f.s.count("ApplyWelcomes"))
			}
			if len(f.logs.with("bot welcome refused by the helper")) != 0 {
				t.Fatal("a refusal that may change is logged as one for good")
			}
		})
	}
	t.Run("a later Welcome of the page that the helper accepted is kept", func(t *testing.T) {
		f := refusedWelcome(t, 3, native.GroupWelcomeOutcome{Outcome: 2, Reason: "E_CORE_MLS"})
		f.s.welcomes = append(f.s.welcomes, client.Welcome{ID: 2, GroupID: f.group, Epoch: 14, CommitSequence: 48, Blob: []byte{3}, Tree: []byte{4}, TreeHash: make([]byte, 32)})
		f.s.infos[f.group].NextSequence = 49
		res, err := f.pass(t)
		if err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.s.acked) != 2 || res.Applied != 1 || len(f.n.forgotten) != 0 || f.state() != 2 || f.n.row(f.group).Epoch != 14 {
			t.Fatalf("acked %v, result %+v, forgotten %v, state %d; want both acknowledged and the second one's join kept", f.s.acked, res, f.n.forgotten, f.state())
		}
		f.requireReAdd(t, f.channel, false)
	})
}

// Behaviour 3, the rest of the pass. A Welcome refused for good no longer ends the pass: the Welcomes after it are
// applied, the other groups are synced, and a pruned group is resynced, all on the same pass.
func TestARefusedWelcomeDoesNotStopTheRestOfThePass(t *testing.T) {
	f := newResyncFixture(t) // the fixture's group is pruned and resyncs on this pass
	refusedChannel, refusedGroup := membershipID(31), membershipID(32)
	joinedChannel, joinedGroup := membershipID(33), membershipID(34)
	for channel, group := range map[id.ID]id.ID{refusedChannel: refusedGroup, joinedChannel: joinedGroup} {
		f.s.channels = append(f.s.channels, client.Channel{ID: channel, CommunityID: f.community, Kind: 0, TextGroupID: &group})
		f.channels.set(channel, true)
		f.s.infos[group] = &client.GroupInfo{Epoch: 3, Info: []byte{0x4B}, TreeHash: bytes.Repeat([]byte{9}, 32), NextSequence: 6}
	}
	f.s.pageErrFor = map[id.ID]error{joinedGroup: nil} // the joined group's catch-up is served
	f.n.welcomeTargets = map[id.ID]id.ID{refusedGroup: refusedChannel, joinedGroup: joinedChannel}
	f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: {Outcome: 2, Reason: "E_CORE_MLS"}}
	f.s.welcomes = []client.Welcome{
		{ID: 1, GroupID: refusedGroup, Epoch: 3, CommitSequence: 5, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)},
		{ID: 2, GroupID: joinedGroup, Epoch: 3, CommitSequence: 5, Blob: []byte{3}, Tree: []byte{4}, TreeHash: make([]byte, 32)},
	}

	res, err := f.pass(t)
	if err != nil {
		t.Fatalf("pass: %v", err)
	}
	if len(f.s.acked) != 2 || res.Applied != 1 || res.Acknowledged != 2 || f.welcomeCursor(t) != 2 {
		t.Fatalf("acked %v, result %+v, cursor %d; want both Welcomes acknowledged, one applied, the cursor past both", f.s.acked, res, f.welcomeCursor(t))
	}
	if joined := f.n.row(joinedGroup); joined == nil || joined.State != 2 || res.GroupsSynced != 1 {
		t.Fatalf("the Welcome after the refused one: row %+v, result %+v; want its group joined and synced on this pass", joined, res)
	}
	if f.postsTo(f.group) != 1 || f.state() != 2 {
		t.Fatalf("posts %d, state %d; want the pruned group resynced on this pass", f.postsTo(f.group), f.state())
	}
	_, reAdd := f.channels.reported()
	if !reAdd[refusedChannel] || reAdd[joinedChannel] || reAdd[f.channel] {
		t.Fatalf("reported for a re-add: %v, want the refused Welcome's channel alone", reAdd)
	}
}

// stagedResync leaves the fixture's group JOINING with a staged upload whose post was not answered, and the server
// re-adding the Bot meanwhile: a Welcome for the same group is served.
func stagedResync(t *testing.T) *resyncFixture {
	t.Helper()
	f := newResyncFixture(t)
	f.s.lostReply = true
	if _, err := f.r.reconcileOnce(context.Background(), &lostCheck{resyncSession: f.s}); err == nil || f.state() != 1 {
		t.Fatalf("setup: %v, state %d; want a staged upload left JOINING", err, f.state())
	}
	*f.s.infos[f.group] = client.GroupInfo{Epoch: 12, Info: []byte{0x57}, TreeHash: bytes.Repeat([]byte{7}, 32), NextSequence: 45}
	f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	f.s.pageErr = nil
	f.clock = f.clock.Add(time.Minute)
	return f
}

// inFlight reports whether the fixture's group has a resync in flight: its marker is open.
func (f *resyncFixture) inFlight(t *testing.T) bool {
	t.Helper()
	m, ok := f.marker(t, f.group)
	return ok && m.spent == 0
}

// markerOpenAt records, at each ApplyWelcomes call, whether the group's resync marker was open.
type markerOpenAt struct {
	*resyncNative
	t     *testing.T
	group id.ID
	open  []bool
}

func (n *markerOpenAt) ApplyWelcomes(ctx context.Context, ws []native.GroupWelcome, expected []native.GroupExpected) ([]native.GroupWelcomeOutcome, error) {
	m, ok := decodeResyncMarker(n.t, n.other[string(textResyncKey(n.group))])
	n.open = append(n.open, ok && m.spent == 0)
	return n.resyncNative.ApplyWelcomes(ctx, ws, expected)
}

// Behaviour 3, the yield. A resync in flight yields to a Welcome only once the helper has accepted that Welcome. The
// yield used to come first: the staged upload was discarded and the marker closed before the helper had judged the
// Welcome, so a Welcome the helper then did not take cost the resync for nothing (review O-1).
//
// The helper refuses any Welcome for a JOINING row before it reads the Welcome, so the staged upload has to make way
// for the helper to judge it at all. That happens only after the helper has answered so, and the resync's marker stays
// open until the Welcome is accepted.
func TestAResyncYieldsToAWelcomeOnlyOnceTheHelperAcceptedIt(t *testing.T) {
	unavailable := &helper.StatusError{Status: 5}
	t.Run("the helper's call fails: nothing of the resync is touched", func(t *testing.T) {
		f := stagedResync(t)
		f.n.applyErrs = []error{unavailable}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeApply, unavailable)
		if len(f.n.discarded) != 0 || len(f.n.forgotten) != 0 || f.state() != 1 || !f.inFlight(t) || len(f.s.acked) != 0 {
			t.Fatalf("discarded %v, forgotten %v, state %d, in flight %v, acked %v; want the staged resync as it was",
				f.n.discarded, f.n.forgotten, f.state(), f.inFlight(t), f.s.acked)
		}
		// The helper is back: the Welcome replaces the resync.
		if res, err := f.pass(t); err != nil || res.Applied != 1 || f.state() != 2 || f.inFlight(t) {
			t.Fatalf("next pass: %+v, %v, state %d, in flight %v; want the Welcome joined and the marker closed", res, err, f.state(), f.inFlight(t))
		}
	})
	t.Run("the helper accepts: the marker is closed after it, not before", func(t *testing.T) {
		f := stagedResync(t)
		watch := &markerOpenAt{resyncNative: f.n, t: t, group: f.group}
		r, err := newMembershipReconciler(watch, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8})
		if err != nil {
			t.Fatal(err)
		}
		r.UseBotChannels(f.channels, nil)
		r.now = func() time.Time { return f.clock }
		res, err := r.reconcileOnce(context.Background(), f.s)
		if err != nil || res.Applied != 1 || f.state() != 2 {
			t.Fatalf("pass: %+v, %v, state %d; want the Welcome joined", res, err, f.state())
		}
		if !slices.Equal(watch.open, []bool{true, true}) {
			t.Fatalf("the marker was open at the Welcome's applies: %v; want it open at both, the one the helper refused for the row and the one it accepted", watch.open)
		}
		if f.inFlight(t) || !subsequence(*f.s.calls, "ApplyWelcomes", "DiscardGroup", "ApplyWelcomes", "MarkerSave") {
			t.Fatalf("in flight %v, calls %v; want the marker closed once the Welcome was accepted", f.inFlight(t), *f.s.calls)
		}
	})
	t.Run("the helper fails after the upload made way: the resync is still in flight", func(t *testing.T) {
		f := stagedResync(t)
		f.n.applyErrs = []error{nil, unavailable}
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseWelcomeApply, unavailable)
		if len(f.n.discarded) != 1 || f.state() != 3 || !f.inFlight(t) || len(f.s.acked) != 0 || len(f.n.forgotten) != 0 {
			t.Fatalf("discarded %v, state %d, in flight %v, acked %v, forgotten %v; want the upload dropped and the episode still open",
				f.n.discarded, f.state(), f.inFlight(t), f.s.acked, f.n.forgotten)
		}
		row := *f.n.row(f.group)
		if inFlight, err := f.r.resyncInFlight(context.Background(), row); err != nil || !inFlight {
			t.Fatalf("resync in flight: %v, %v; want true", inFlight, err)
		}
		if res, err := f.pass(t); err != nil || res.Applied != 1 || f.state() != 2 || f.inFlight(t) {
			t.Fatalf("next pass: %+v, %v, state %d, in flight %v; want the Welcome joined and the marker closed", res, err, f.state(), f.inFlight(t))
		}
	})
	t.Run("the helper refuses the Welcome for good: the Bot holds nothing", func(t *testing.T) {
		f := stagedResync(t)
		f.n.welcomeAnswers = map[uint64]native.GroupWelcomeOutcome{1: {Outcome: 2, Reason: "E_CORE_INPUT"}}
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.s.acked) != 1 || f.state() != 4 || f.inFlight(t) || f.s.count("Resync") != 1 {
			t.Fatalf("acked %v, state %d, in flight %v, resyncs %d; want the Welcome acknowledged, the group forgotten and no post",
				f.s.acked, f.state(), f.inFlight(t), f.s.count("Resync"))
		}
		f.requireReAdd(t, f.channel, true)
	})
}

// Behaviour 8. A definitive refusal that is in neither the final list nor the transient list is not retried hourly
// without end (review m1): the third answered attempt of the episode is final. The group is forgotten and its channel
// reported for a re-add.
func TestAnUnknownDefinitiveRefusalBecomesFinalAfterThreeAnswers(t *testing.T) {
	upgrade, stale := apiRefusal(426, "E_UPGRADE_REQUIRED"), staleEpochRefusal()
	for _, tc := range []struct {
		name string
		// answers is what the server answers the posts of one attempt.
		answers []error
		code    string
	}{
		{name: "a refusal this Bot does not know", answers: []error{upgrade}, code: "E_UPGRADE_REQUIRED"},
		{name: "a stale epoch, and again after the restage", answers: []error{stale, stale}, code: "E_COMMIT_INVALID"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			for attempt := uint64(1); attempt <= 2; attempt++ {
				f.s.resyncErrs = slices.Clone(tc.answers)
				res, err := f.passAt(t, 61*time.Minute)
				if !errors.Is(err, tc.answers[0]) || !failedAlone(err) {
					t.Fatalf("attempt %d: %v, want the refusal reported as the group's own", attempt, err)
				}
				if m, _ := f.marker(t, f.group); m.refused != attempt || m.spent != 0 || f.state() != 3 || len(f.n.forgotten) != 0 {
					t.Fatalf("attempt %d: marker %+v, state %d, forgotten %v; want the group kept with %d refused attempts", attempt, m, f.state(), f.n.forgotten, attempt)
				}
				if res.RetryAfter != textResyncBackoff {
					t.Fatalf("attempt %d: retry after %v, want the hourly cap", attempt, res.RetryAfter)
				}
				// Inside the hour nothing is tried, and a transient answer would not count.
				if _, err = f.passAt(t, 10*time.Minute); !errors.Is(err, ErrSourceNeedsResync) {
					t.Fatalf("attempt %d, inside the hour: %v", attempt, err)
				}
				f.requireReAdd(t, f.channel, false)
			}
			f.s.resyncErrs = slices.Clone(tc.answers)
			res, err := f.passAt(t, 61*time.Minute)
			if err != nil || !res.More {
				t.Fatalf("third attempt: %+v, %v; want the refusal final, and another pass to report it", res, err)
			}
			if posts := 3 * len(tc.answers); f.s.count("Resync") != posts || len(f.n.forgotten) != 1 || f.state() != 4 {
				t.Fatalf("resyncs %d, forgotten %v, state %d; want %d posts, then the group forgotten", f.s.count("Resync"), f.n.forgotten, f.state(), posts)
			}
			if got := f.refusedCodes(); len(got) != 1 || got[0] != tc.code {
				t.Fatalf("refusal logged %v", got)
			}
			f.requireClosed(t, f.group)
			if m, _ := f.marker(t, f.group); m.refused != 0 {
				t.Fatalf("a closed marker keeps %d refused attempts", m.refused)
			}
			if _, err = f.pass(t); err != nil {
				t.Fatalf("the pass after: %v", err)
			}
			f.requireReAdd(t, f.channel, true)
			f.requireNoIDs(t)
		})
	}
	t.Run("an answer the server did not judge does not count", func(t *testing.T) {
		f := newResyncFixture(t)
		for range 5 {
			f.s.resyncErrs = []error{apiRefusal(409, "E_BUSY")}
			if _, err := f.passAt(t, 61*time.Minute); err == nil {
				t.Fatal("a busy answer is not reported")
			}
		}
		if m, _ := f.marker(t, f.group); m.refused != 0 || len(f.n.forgotten) != 0 || f.state() != 1 {
			t.Fatalf("marker %+v, forgotten %v, state %d; want the upload still staged and nothing counted", m, f.n.forgotten, f.state())
		}
	})
	t.Run("a restart keeps the count", func(t *testing.T) {
		f := newResyncFixture(t)
		for range 2 {
			f.s.resyncErrs = []error{upgrade}
			if _, err := f.passAt(t, 61*time.Minute); err == nil {
				t.Fatal("the refusal is not reported")
			}
			f.restart(t)
		}
		f.s.resyncErrs = []error{upgrade}
		if _, err := f.passAt(t, 61*time.Minute); err != nil || len(f.n.forgotten) != 1 {
			t.Fatalf("third attempt after restarts: %v, forgotten %v; want the group forgotten", err, f.n.forgotten)
		}
	})
}

// Behaviour 7, the pass's half. A pass says what it left to do: More when a group waits only for the pass's one try,
// or was just joined or forgotten; RetryAfter when a group waits on a clock, with the time left on the first of them.
// The daemon asks for the next pass from these (cmd/dillabot: TestMoreRequestsAnotherPass,
// TestABackOffsEndSchedulesAPass).
func TestAPassSaysWhenItsWaitingGroupsAreDue(t *testing.T) {
	t.Run("a group waiting for the pass's one try asks for another pass at once", func(t *testing.T) {
		f := newResyncFixture(t)
		f.addGroup()
		res, err := f.pass(t)
		if !failedAlone(err) || !res.More || res.RetryAfter != 0 {
			t.Fatalf("result %+v, %v; want More and no clock to wait for", res, err)
		}
	})
	t.Run("a group inside the hourly cap is due when the cap ends", func(t *testing.T) {
		f := newResyncFixture(t)
		f.putMarker(t, resyncMarker{epoch: 4, at: uint64(f.clock.Unix()) - 600, spent: 1})
		res, err := f.pass(t)
		if !failedAlone(err) || res.More || res.RetryAfter != 50*time.Minute {
			t.Fatalf("result %+v, %v; want no More and the 50 minutes left of the cap", res, err)
		}
	})
	t.Run("a group on its own back-off is due when that ends, and the soonest group counts", func(t *testing.T) {
		f := newResyncFixture(t)
		_, second := f.addGroup()
		f.s.treeErrFor = map[id.ID]error{f.group: apiRefusal(409, "E_CONFLICT")}
		f.s.resyncErrFor = map[id.ID]error{second: apiRefusal(426, "E_UPGRADE_REQUIRED")}
		// The first group fails before a post (5 s of its own); the second is answered and waits the hour.
		res, err := f.pass(t)
		if !failedAlone(err) || res.More || res.RetryAfter != textResyncRetryBase {
			t.Fatalf("result %+v, %v; want the first group's back-off, the sooner of the two", res, err)
		}
		res, err = f.passAt(t, 2*time.Second)
		if !failedAlone(err) || res.More || res.RetryAfter != 3*time.Second || f.s.count("GroupTree") != 2 {
			t.Fatalf("inside the back-off: %+v, %v, tree reads %d; want nothing tried and 3 s left", res, err, f.s.count("GroupTree"))
		}
		// Each failure in a row doubles the back-off.
		if res, _ = f.passAt(t, 3*time.Second); res.RetryAfter != 2*textResyncRetryBase {
			t.Fatalf("after the second failure: retry after %v, want %v", res.RetryAfter, 2*textResyncRetryBase)
		}
	})
	t.Run("a new reconciler of the same installation keeps the back-off", func(t *testing.T) {
		f := newResyncFixture(t)
		memory := NewResyncMemory()
		f.r.UseResyncMemory(memory)
		f.s.treeErr = apiRefusal(409, "E_CONFLICT")
		if _, err := f.pass(t); err == nil {
			t.Fatal("the failing try is not reported")
		}
		f.restart(t) // the daemon builds a reconciler for each pass
		f.r.UseResyncMemory(memory)
		if res, _ := f.passAt(t, time.Second); res.RetryAfter != 4*time.Second || f.s.count("GroupTree") != 1 {
			t.Fatalf("retry after %v, tree reads %d; want the back-off kept across reconcilers", res.RetryAfter, f.s.count("GroupTree"))
		}
	})
}

// Fix round 1, review m-8 (H5): a pass whose context is done ends at that group, whatever the group's own failure was,
// also one that would otherwise be the group's alone.
func TestADoneContextEndsThePassWhateverTheGroupsFailureWas(t *testing.T) {
	forbidden := apiRefusal(403, "E_FORBIDDEN")
	var failures GroupFailures
	if err := failures.Failed(context.Background(), MembershipPhaseTextSourceSync, forbidden); err != nil {
		t.Fatalf("with a live context: %v, want the failure to be the group's own", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := failures.Failed(ctx, MembershipPhaseTextSourceSync, forbidden); !errors.Is(err, forbidden) {
		t.Fatalf("with a done context: %v, want the pass ended", err)
	}
}

// Fix round 1, review m-8 (H3): the group's own back-off ends with its episode. A group forgotten or joined while it
// was backing off starts from the base again if it is ever pruned again.
func TestAnEpisodesEndForgetsTheGroupsBackOff(t *testing.T) {
	f := newResyncFixture(t)
	f.s.treeErr = apiRefusal(409, "E_CONFLICT")
	for range 3 {
		_, _ = f.passAt(t, 2*time.Hour)
	}
	if _, failed := f.r.resyncMemory().lastFailure(f.group); !failed {
		t.Fatal("the group has no back-off to end")
	}
	if err := f.r.closeTextResync(context.Background(), f.group, 0); err != nil {
		t.Fatal(err)
	}
	if _, failed := f.r.resyncMemory().lastFailure(f.group); failed {
		t.Fatal("the back-off outlived its episode")
	}
}

// Fix round 1, review m-11: a channel that needs the Bot re-added is logged once, not once for every pass's reconciler,
// and again only after it stopped needing it.
func TestAReAddIsLoggedOnceAcrossReconcilers(t *testing.T) {
	const line = "bot channel group needs the Bot re-added: no Welcome on this pass"
	f := newResyncFixture(t)
	memory := NewResyncMemory()
	f.r.UseResyncMemory(memory)
	f.n.row(f.group).State = 4
	for range 3 {
		_, _ = f.pass(t)
		f.requireReAdd(t, f.channel, true) // reported on every pass
		f.restart(t)
		f.r.UseResyncMemory(memory)
	}
	if got := len(f.logs.with(line)); got != 1 {
		t.Fatalf("logged %d times over three reconcilers, want once", got)
	}
	if fresh := memory.newReAdds(nil); len(fresh) != 0 {
		t.Fatalf("new re-adds %v of none", fresh)
	}
	_, _ = f.pass(t)
	if got := len(f.logs.with(line)); got != 2 {
		t.Fatalf("logged %d times, want it again once the channel needs it again", got)
	}
}
