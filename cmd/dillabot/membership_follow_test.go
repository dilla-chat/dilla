//go:build linux

package main

// Winter follow-ups, Task 14: what a membership pass leaves to do is followed (More, RetryAfter), groups that failed
// alone do not fail the installation's readiness, and a skipped poll says nothing about the journal.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/id"
)

// passMembership is a membership pass that answers a result and an error.
type passMembership struct {
	result service.MembershipResult
	err    error
}

func (m passMembership) ReconcileOnce(context.Context, *client.Session) (service.MembershipResult, error) {
	return m.result, m.err
}

func testSession(t *testing.T) *client.Session {
	t.Helper()
	session, err := backgroundAPI(t).Session("token")
	if err != nil {
		t.Fatal(err)
	}
	return session
}

// readyInstallation is an installation dillad already counts as ready: marking it ready sends nothing.
func readyInstallation() client.Installation {
	return client.Installation{ID: id.New(), CommunityID: id.New(), State: 3, Revision: 7}
}

func failureClasses(failures []*service.MembershipPhaseError) []string {
	classes := make([]string, 0, len(failures))
	for _, failure := range failures {
		classes = append(classes, failure.Class())
	}
	slices.Sort(classes)
	return classes
}

// Behaviour 2. The installation's main pass goes on past groups that failed alone, as the text poller does: the
// installation comes up, and its music stays open, while one group waits or retries. Before, every such group failed
// the main pass, which paused the installation's music and kept it from coming up at all (review I-2). The failures
// are still answered, each class once, for the pass to report. A pass that ended early still fails.
func TestAWaitingGroupDoesNotFailTheInstallationsReadiness(t *testing.T) {
	pruned := &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}
	unavailable := &client.APIError{Status: 503, Code: "E_UNAVAILABLE", Outcome: client.OutcomeDefinitive}
	welcomeApply := fmt.Errorf("%w: %w", &service.MembershipPhaseError{Phase: service.MembershipPhaseWelcomeApply}, errors.New("helper store"))
	for _, tc := range []struct {
		name    string
		err     error
		classes []string
		fails   error
	}{
		{name: "no group failed", classes: []string{}},
		{name: "a pruned group inside its hourly cap", err: groupSyncFailed(pruned), classes: []string{"E_PRUNED"}},
		{name: "a group needing its resync and a staged one", err: groupFailedIn(service.MembershipPhaseTextSourceSync, service.ErrSourceNeedsResync, pruned),
			classes: []string{"E_PRUNED", "needs_resync"}},
		{name: "the server failing at a group", err: groupSyncFailed(unavailable), fails: unavailable},
		// Fix round 1 (review I-1): the scheduled retry of a group in trouble, in its turn after a group that synced.
		{name: "the server failing a group in trouble, in its turn", err: groupFailedInItsTurn(true, unavailable), classes: []string{"E_UNAVAILABLE"}},
		{name: "the server failing a group in trouble, no group synced", err: groupFailedInItsTurn(false, unavailable), fails: unavailable},
		{name: "the gateway gone at a group", err: groupSyncFailed(client.ErrNoGateway), fails: client.ErrNoGateway},
		{name: "the Welcome stage", err: welcomeApply, fails: welcomeApply},
	} {
		t.Run(tc.name, func(t *testing.T) {
			followed := 0
			follow := func(_ service.MembershipResult, completed bool) {
				followed++
				if completed != (tc.fails == nil) {
					t.Fatalf("the pass is followed as completed = %v", completed)
				}
			}
			ready, stage, failures, err := reconcileReadiness(context.Background(), readyInstallation(), testSession(t), passMembership{err: tc.err}, follow)
			if followed != 1 {
				t.Fatalf("the pass was followed %d times", followed)
			}
			if tc.fails != nil {
				if !errors.Is(err, tc.fails) || ready || stage != "membership_source_sync" || failures != nil {
					t.Fatalf("ready %v at %q, failures %v, error %v; want the pass failed at the membership stage", ready, stage, failures, err)
				}
				return
			}
			if err != nil || !ready || stage != "readiness" {
				t.Fatalf("ready %v at %q, error %v; want the installation ready", ready, stage, err)
			}
			if got := failureClasses(failures); !slices.Equal(got, tc.classes) {
				t.Fatalf("failures reported %v, want %v", got, tc.classes)
			}
			for _, failure := range failures {
				attrs := groupFailureAttrs(failure)
				if len(attrs) != 4 || attrs[0] != "membership_phase" || attrs[1] != "text_source_sync" || attrs[2] != "code" || attrs[3] != failure.Class() {
					t.Fatalf("log attributes %v, want the phase and the code alone", attrs)
				}
			}
		})
	}
}

// Behaviour 6, in the poller's log. Each class of group failure is logged on its own line, with its phase and its
// code and nothing of the error's text.
func TestEachClassOfGroupFailureIsLoggedOnItsOwnLine(t *testing.T) {
	pruned := &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}
	forbidden := &client.APIError{Status: 403, Code: "E_FORBIDDEN", Outcome: client.OutcomeDefinitive}
	var out bytes.Buffer
	installation := id.New()
	drained := false
	poll := newTextPoller(passMembership{err: groupFailedIn(service.MembershipPhaseTextSourceSync, pruned, forbidden, pruned)}, nil,
		func(context.Context) error { return nil }, drainEvents{&drained}, nil)
	r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&out, nil)), pollers: map[id.ID]func(context.Context) error{installation: poll}}
	r.PollText(context.Background())
	lines := strings.Split(strings.TrimSpace(out.String()), "\n")
	if len(lines) != 2 || !drained {
		t.Fatalf("drained %v, log %q; want the journal drained and one line for each class", drained, out.String())
	}
	for i, class := range []string{"E_PRUNED", "E_FORBIDDEN"} {
		for _, want := range []string{"level=WARN", "stage=membership", "membership_phase=text_source_sync", "code=" + class} {
			if !strings.Contains(lines[i], want) {
				t.Fatalf("line %q, want %q", lines[i], want)
			}
		}
	}
	if strings.Contains(out.String(), "HTTP") || strings.Contains(out.String(), "bot client") {
		t.Fatalf("log %q carries the error's text", out.String())
	}
}

// Behaviour 5, the skipped poll. A poll that did not run, because its helper is no longer the installation's or is
// not usable, says nothing about the journal: it is not a clean poll. Before, it read as one, cleared a degraded mark
// and ended the failure run although no drain had run (PR #310 review M-6).
func TestASkippedPollSaysNothingAboutTheJournal(t *testing.T) {
	installation, community := id.New(), id.New()
	registry := newMusicQueueRegistry()
	t.Cleanup(func() { _ = registry.Close() })
	n := newUsableTestNative(installation, community)
	if err := registry.RetainInteractions(installation, community, n); err != nil {
		t.Fatal(err)
	}
	h := newStagedPolls()
	polls := 0
	drainFails := func(context.Context) error {
		polls++
		return &textPollError{stage: textPollEvents, err: errors.New("events failed")}
	}
	h.r.sealed.entries = map[id.ID]*sealedEntry{installation: {installation: installation, monitor: h.monitor}}
	h.r.pollers = map[id.ID]func(context.Context) error{installation: helperBoundPoller(registry, installation, community, n, drainFails)}
	poll := func(times int) {
		for range times {
			h.r.PollText(context.Background())
		}
	}

	// Two failed drains, two skipped polls, a third failed drain: three in a row.
	poll(2)
	n.dead.Store(true)
	logged := h.out.Len()
	poll(2)
	if polls != 2 || h.out.Len() != logged {
		t.Fatalf("polls run %d, logged %q; want the poll skipped in silence", polls, h.out.String()[logged:])
	}
	n.dead.Store(false)
	poll(1)
	if !h.degraded() {
		t.Fatal("a skipped poll broke the events-failure run")
	}
	// A skipped poll does not clear the mark either.
	n.dead.Store(true)
	poll(3)
	if !h.degraded() || h.logged("bot installation poll recovered") != 0 {
		t.Fatalf("a skipped poll cleared the degraded mark:\n%s", h.out.String())
	}
}

// requested reports whether a pass of installation is asked for, and takes the ask.
func requested(r *botGatewayRuntime, installation id.ID) bool {
	select {
	case <-r.Pass():
	default:
	}
	targets, _ := r.takePassTargets()
	return targets[installation]
}

// Behaviour 7, More. When a pass reports More, another pass is requested, from the main pass and from the text poller
// alike. Before, both discarded the result, and what the pass left for "the next pass" waited for an unrelated event
// (Task 11 review M2). A pass that ended early asks for nothing: what ended it retries it.
func TestMoreRequestsAnotherPass(t *testing.T) {
	pruned := groupSyncFailed(&client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive})
	unavailable := groupSyncFailed(&client.APIError{Status: 503, Code: "E_UNAVAILABLE", Outcome: client.OutcomeDefinitive})
	for _, tc := range []struct {
		name string
		pass passMembership
		asks bool
	}{
		{name: "more", pass: passMembership{result: service.MembershipResult{More: true}}, asks: true},
		{name: "more, beside a group that failed alone", pass: passMembership{result: service.MembershipResult{More: true}, err: pruned}, asks: true},
		{name: "nothing more", pass: passMembership{}},
		{name: "nothing more, beside a group that failed alone", pass: passMembership{err: pruned}},
		{name: "more, but the pass ended early", pass: passMembership{result: service.MembershipResult{More: true}, err: unavailable}},
		{name: "another pass is running", pass: passMembership{result: service.MembershipResult{More: true}, err: service.ErrMembershipReconcileBusy}},
	} {
		t.Run(tc.name+", the main pass", func(t *testing.T) {
			r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
			defer r.Close()
			installation := readyInstallation()
			_, _, _, _ = reconcileReadiness(context.Background(), installation, testSession(t), tc.pass, r.followMembership(installation.ID))
			if got := requested(r, installation.ID); got != tc.asks {
				t.Fatalf("pass requested: %v, want %v", got, tc.asks)
			}
		})
		t.Run(tc.name+", the text poller", func(t *testing.T) {
			r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
			defer r.Close()
			installation := id.New()
			drained := false
			r.SetTextPoller(installation, newTextPoller(tc.pass, nil, func(context.Context) error { return nil }, drainEvents{&drained}, r.followMembership(installation)))
			r.PollText(context.Background())
			if got := requested(r, installation); got != tc.asks {
				t.Fatalf("pass requested: %v, want %v", got, tc.asks)
			}
			if requested(r, id.New()) {
				t.Fatal("a pass of another installation is requested")
			}
		})
	}
}

// fakeWakes stands in for the timers of the scheduled pass requests.
type fakeWakes struct {
	timers []*fakeWake
}

type fakeWake struct {
	delay     time.Duration
	fire      func()
	cancelled bool
}

func (w *fakeWakes) install(t *testing.T) {
	t.Helper()
	prior := passWakeAfter
	t.Cleanup(func() { passWakeAfter = prior })
	passWakeAfter = func(d time.Duration, f func()) func() {
		timer := &fakeWake{delay: d, fire: f}
		w.timers = append(w.timers, timer)
		return func() { timer.cancelled = true }
	}
}

// live is the delays of the timers that still stand.
func (w *fakeWakes) live() []time.Duration {
	var out []time.Duration
	for _, timer := range w.timers {
		if !timer.cancelled {
			out = append(out, timer.delay)
		}
	}
	return out
}

// Behaviour 7, the back-off's end. A group waiting on a back-off has a pass scheduled for the back-off's end, so its
// retry does not wait for an unrelated event. The request goes through requestPass, and an installation has at most
// one scheduled at a time: the earliest asked for.
func TestABackOffsEndSchedulesAPass(t *testing.T) {
	wakes := &fakeWakes{}
	wakes.install(t)
	r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
	defer r.Close()
	now := time.Unix(1_800_000_000, 0)
	r.now = func() time.Time { return now }
	installation, other := id.New(), id.New()
	follow := r.followMembership(installation)
	after := func(d time.Duration) service.MembershipResult { return service.MembershipResult{RetryAfter: d} }

	follow(service.MembershipResult{}, true)
	if len(wakes.timers) != 0 {
		t.Fatal("a pass with no waiting group scheduled a request")
	}
	follow(after(40*time.Second), true)
	if got := wakes.live(); !slices.Equal(got, []time.Duration{40 * time.Second}) || requested(r, installation) {
		t.Fatalf("scheduled %v, want one request in 40 s and no pass asked for yet", got)
	}
	// A later end while one stands adds nothing: that pass will schedule it. Passes may come many times a minute.
	for range 50 {
		follow(after(50*time.Minute), true)
		follow(after(40*time.Second), true)
	}
	if got := wakes.live(); !slices.Equal(got, []time.Duration{40 * time.Second}) || len(wakes.timers) != 1 {
		t.Fatalf("scheduled %v (%d timers made), want the one request to stand", got, len(wakes.timers))
	}
	// The same moment asked for again, a clock reading earlier, leaves it standing too.
	follow(after(40*time.Second-time.Millisecond), true)
	if len(wakes.timers) != 1 {
		t.Fatalf("%d timers made, want the one request to stand", len(wakes.timers))
	}
	// An earlier end replaces it.
	follow(after(5*time.Second), true)
	if got := wakes.live(); !slices.Equal(got, []time.Duration{5 * time.Second}) {
		t.Fatalf("scheduled %v, want the earlier request alone", got)
	}
	// Another installation has its own, also from a pass that ended early.
	r.followMembership(other)(after(time.Minute), false)
	if got := wakes.live(); !slices.Equal(got, []time.Duration{5 * time.Second, time.Minute}) {
		t.Fatalf("scheduled %v, want one request for each installation", got)
	}
	// At its end the request asks for a pass of its installation, through requestPass. The replaced one asks nothing.
	wakes.timers[0].fire()
	if requested(r, installation) {
		t.Fatal("a replaced request asked for a pass")
	}
	wakes.timers[1].fire()
	if !requested(r, installation) || requested(r, other) {
		t.Fatal("the request did not ask for a pass of its installation alone")
	}
	// Nothing stands for the installation now: the pass it asked for schedules the next one.
	follow(after(time.Hour), true)
	if got := wakes.live(); !slices.Equal(got, []time.Duration{5 * time.Second, time.Minute, time.Hour}) {
		t.Fatalf("scheduled %v, want a new request after the last one fired", got)
	}
	// A removed installation's request goes with it.
	r.RetainOnly([]id.ID{other})
	if !wakes.timers[3].cancelled || wakes.timers[2].cancelled {
		t.Fatal("the removed installation's request stands, or the kept one's was cancelled")
	}
	wakes.timers[3].fire()
	if requested(r, installation) {
		t.Fatal("a removed installation's request asked for a pass")
	}
}

// The text poller and the main pass schedule the request the same way.
func TestAPollAndAMainPassBothScheduleTheBackOffsEnd(t *testing.T) {
	pruned := groupSyncFailed(&client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive})
	waiting := passMembership{result: service.MembershipResult{RetryAfter: 30 * time.Second}, err: pruned}
	t.Run("the text poller", func(t *testing.T) {
		wakes := &fakeWakes{}
		wakes.install(t)
		r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
		defer r.Close()
		installation := id.New()
		drained := false
		r.SetTextPoller(installation, newTextPoller(waiting, nil, func(context.Context) error { return nil }, drainEvents{&drained}, r.followMembership(installation)))
		for range 3 {
			r.PollText(context.Background())
		}
		if got := wakes.live(); !slices.Equal(got, []time.Duration{30 * time.Second}) || !drained {
			t.Fatalf("scheduled %v, drained %v; want one request and the poll run on", got, drained)
		}
	})
	t.Run("the main pass", func(t *testing.T) {
		wakes := &fakeWakes{}
		wakes.install(t)
		r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
		defer r.Close()
		installation := readyInstallation()
		if ready, _, _, err := reconcileReadiness(context.Background(), installation, testSession(t), waiting, r.followMembership(installation.ID)); err != nil || !ready {
			t.Fatalf("ready %v, %v", ready, err)
		}
		if got := wakes.live(); !slices.Equal(got, []time.Duration{30 * time.Second}) {
			t.Fatalf("scheduled %v, want one request", got)
		}
	})
}

// An installation's reconcilers share what its resyncs remember between passes; another installation's do not.
func TestAnInstallationsPassesShareTheirResyncMemory(t *testing.T) {
	r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
	defer r.Close()
	installation, other := id.New(), id.New()
	memory := r.resyncMemory(installation)
	if memory == nil || r.resyncMemory(installation) != memory || r.resyncMemory(other) == memory {
		t.Fatal("the memory is not one for each installation")
	}
	r.RetainOnly([]id.ID{other})
	if r.resyncMemory(installation) == memory {
		t.Fatal("a removed installation's memory was kept")
	}
}

// unopenedNative is a helper client that only knows its binding: enough to build a reconciler, not to run a pass.
type unopenedNative struct {
	*native.Client
	binding native.Binding
}

func (n unopenedNative) Binding() native.Binding { return n.binding }

// Review n-4. The daemon builds a reconciler for each pass, and each must get the installation's one resync memory: on
// its own memory a group in trouble looks well on every pass, and its failure closes the installation's music again.
// The memory is the reconciler's own field, so the test looks it up by name.
func TestEachPassesReconcilerGetsTheInstallationsMemoryAndCallSessions(t *testing.T) {
	r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.DiscardHandler))
	defer r.Close()
	registry := newMusicQueueRegistry()
	defer func() { _ = registry.Close() }()
	installation, community := id.New(), id.New()
	want := reflect.ValueOf(r.resyncMemory(installation)).Pointer()
	for pass := range 2 {
		membership, err := service.NewMembershipReconciler(unopenedNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}},
			service.SourceSyncOptions{}, 32)
		if err != nil {
			t.Fatal(err)
		}
		r.equipMembership(membership, registry, installation, community, slog.New(slog.DiscardHandler))
		fields := reflect.ValueOf(membership).Elem()
		if fields.FieldByName("memory").Pointer() != want {
			t.Fatalf("pass %d: the reconciler does not use the installation's resync memory", pass+1)
		}
		if fields.FieldByName("inCall").IsNil() || fields.FieldByName("botChannels").IsNil() {
			t.Fatalf("pass %d: the reconciler does not know the installation's call sessions or Bot channels", pass+1)
		}
	}
}

// A group that waits is met by every pass and every poll, a few seconds apart on a busy server. Its class of failure is
// logged when it appears or changes, not each time, whichever of the two meets it.
func TestAWaitingGroupsFailureIsLoggedWhenItAppearsOrChanges(t *testing.T) {
	pruned := groupSyncFailed(&client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive})
	needsResync := groupSyncFailed(service.ErrSourceNeedsResync)
	unforgotten := groupFailedIn(service.MembershipPhaseCallForget, &helper.StatusError{Status: 9})
	endedEarly := errors.New("community read failed")
	var out bytes.Buffer
	r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.NewTextHandler(&out, nil)))
	defer r.Close()
	installation := id.New()
	poll := func(pass error) string {
		out.Reset()
		r.SetTextPoller(installation, newTextPoller(passMembership{err: pass}, nil, func(context.Context) error { return nil }, drainEvents{new(bool)}, nil))
		r.PollText(context.Background())
		return out.String()
	}
	for i, step := range []struct {
		pass error
		want string
	}{
		{pruned, "code=E_PRUNED"},
		{pruned, ""},
		{endedEarly, "stage=membership"}, // says nothing about the groups
		{pruned, ""},
		{needsResync, "code=needs_resync"},
		{unforgotten, "membership_phase=call_forget code=status_internal"}, // refused on every pass, logged once
		{unforgotten, ""},
		{nil, ""},
		{needsResync, "code=needs_resync"},
	} {
		got := poll(step.pass)
		if step.want == "" && got != "" || step.want != "" && (strings.Count(got, "\n") != 1 || !strings.Contains(got, step.want)) {
			t.Fatalf("poll %d logged %q, want %q", i, got, step.want)
		}
	}
	// The main pass meets the same group: it was logged already. One that ends early says nothing about the groups.
	main := func(pass error) int {
		_, stage, failures, err := reconcileReadiness(context.Background(), readyInstallation(), testSession(t), passMembership{err: pass}, nil)
		return len(r.newPassFailures(installation, stage, failures, err))
	}
	for i, pass := range []error{needsResync, endedEarly} {
		if fresh := main(pass); fresh != 0 {
			t.Fatalf("main pass %d would log %d failures", i, fresh)
		}
		if got := poll(needsResync); got != "" {
			t.Fatalf("the poll after main pass %d logged the waiting group again: %q", i, got)
		}
	}
	// One that fails after its membership pass met the groups all the same.
	if fresh := r.newPassFailures(installation, "readiness", service.IsolatedGroupFailures(pruned), endedEarly); len(fresh) != 1 {
		t.Fatalf("a main pass that failed at readiness would log %d failures, want the new one", len(fresh))
	}
	if fresh := r.newGroupFailures(id.New(), service.IsolatedGroupFailures(needsResync)); len(fresh) != 1 {
		t.Fatalf("another installation's failure: %d to log, want 1", len(fresh))
	}
}

// A Bot in more groups than a pass takes is told apart from every other failure, by a fixed word alone.
func TestTooManyGroupsHasAnErrorClassOfItsOwn(t *testing.T) {
	var out bytes.Buffer
	r := newBotGatewayRuntime(t.Context(), nil, true, slog.New(slog.NewTextHandler(&out, nil)))
	defer r.Close()
	r.SetTextPoller(id.New(), newTextPoller(passMembership{err: service.ErrTooManyGroups}, nil, func(context.Context) error { return nil }, drainEvents{new(bool)}, nil))
	r.PollText(context.Background())
	if !strings.Contains(out.String(), "error_class=too_many_groups") {
		t.Fatalf("logged %q", out.String())
	}
	if got := passErrorClass(errors.New("anything else")); got != "other" {
		t.Fatalf("class of another failure = %q", got)
	}
}
