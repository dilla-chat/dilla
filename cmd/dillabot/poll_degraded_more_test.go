package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/health"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/id"
)

func newTestMonitor() *health.Monitor {
	return health.New(health.ProberFunc(func(context.Context) error { return nil }),
		health.ReporterFunc(func(context.Context, health.Report) error { return nil }), nil)
}

// A failure before the events stage breaks the run: events, membership, events, events is not three in a row.
func TestNonEventsFailureResetsTheEventsRun(t *testing.T) {
	installation := id.New()
	stages := []string{textPollEvents, textPollMembership, textPollEvents, textPollEvents}
	next := 0
	poll := func(context.Context) error {
		stage := stages[next%len(stages)]
		next++
		return &textPollError{stage: stage, err: errors.New("failed")}
	}
	monitor := newTestMonitor()
	r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&bytes.Buffer{}, nil)),
		pollers: map[id.ID]func(context.Context) error{installation: poll}}
	r.sealed.entries = map[id.ID]*sealedEntry{installation: {installation: installation, monitor: monitor}}
	for range 4 {
		r.PollText(context.Background())
	}
	if _, ok := monitor.FailingSince(); ok {
		t.Fatal("degraded although a membership failure came between the events failures")
	}
}

// The mark made before the installation's health monitor exists is applied when the monitor appears.
func TestDegradedMarkWaitsForTheMonitor(t *testing.T) {
	installation := id.New()
	poll := func(context.Context) error {
		return &textPollError{stage: textPollEvents, err: errors.New("events failed")}
	}
	entry := &sealedEntry{installation: installation}
	r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&bytes.Buffer{}, nil)),
		pollers: map[id.ID]func(context.Context) error{installation: poll}}
	r.sealed.entries = map[id.ID]*sealedEntry{installation: entry}
	for range 3 {
		r.PollText(context.Background())
	}
	if got := entry.healthLoad(time.Now(), nil).FailedCommands; got != 1 {
		t.Fatalf("failed commands = %d, want 1 without a monitor", got)
	}
	monitor := newTestMonitor()
	entry.mu.Lock()
	entry.monitor = monitor
	entry.mu.Unlock()
	if _, ok := monitor.FailingSince(); ok {
		t.Fatal("marked before a poll")
	}
	r.PollText(context.Background())
	if _, ok := monitor.FailingSince(); !ok {
		t.Fatal("the monitor was never marked")
	}
	if got := entry.healthLoad(time.Now(), nil).FailedCommands; got != 0 {
		t.Fatalf("failed commands counted again: %d", got)
	}
}

// pollStages is what the stages of one poll answer: the membership pass, the gateway subscribe and the journal drain
// (limited: the drain is refused for rate).
type pollStages struct {
	membership, subscribe, events error
	limited                       *client.APIError
}

// stagedPolls is a runtime with one installation, polled by the text poller over the stages the test sets.
type stagedPolls struct {
	r       *botGatewayRuntime
	entry   *sealedEntry
	monitor *health.Monitor
	out     bytes.Buffer
	stages  pollStages
}

func newStagedPolls() *stagedPolls {
	h := &stagedPolls{monitor: newTestMonitor()}
	installation := id.New()
	h.entry = &sealedEntry{installation: installation, monitor: h.monitor}
	poll := func(ctx context.Context) error {
		s := h.stages
		var drain groupEventPoller = stageEvents{s.events}
		if s.limited != nil {
			drain = resultEvents{service.GroupEventPollResult{RateLimited: s.limited}}
		}
		return newTextPoller(stageMembership{s.membership}, nil, func(context.Context) error { return s.subscribe }, drain)(ctx)
	}
	h.r = &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&h.out, nil)),
		pollers: map[id.ID]func(context.Context) error{installation: poll}}
	h.r.sealed.entries = map[id.ID]*sealedEntry{installation: h.entry}
	return h
}

// poll runs n polls whose stages answer s.
func (h *stagedPolls) poll(n int, s pollStages) {
	h.stages = s
	for range n {
		h.r.PollText(context.Background())
	}
}

func (h *stagedPolls) degraded() bool        { _, ok := h.monitor.FailingSince(); return ok }
func (h *stagedPolls) logged(msg string) int { return strings.Count(h.out.String(), msg) }

type groupSyncCause struct {
	name  string
	cause error
}

// groupSyncCauses is why one group's sync failed. The poll runs past each of them, a wait for the gateway and a rate
// refusal included (those end the membership pass at that group, not the poll), so none is part of what the poll says
// about the journal.
func groupSyncCauses() []groupSyncCause {
	return []groupSyncCause{
		{name: "pruned", cause: errors.New("group pruned")},
		{name: "no gateway", cause: client.ErrNoGateway},
		{name: "rate refused", cause: rateRefusal()},
	}
}

// A group whose sync keeps failing does not hide a failing journal drain: the poll runs past the group, and three
// polls in a row whose drain fails mark the installation degraded, exactly as three plain events-stage failures do,
// with one failed command counted and one degraded line.
func TestThreeGroupAndJournalFailuresInARowDegradeTheInstallation(t *testing.T) {
	for _, tc := range groupSyncCauses() {
		t.Run(tc.name, func(t *testing.T) {
			h := newStagedPolls()
			both := pollStages{membership: groupSyncFailed(tc.cause), events: errors.New("events failed")}
			h.poll(2, both)
			if h.degraded() {
				t.Fatal("degraded after two failures")
			}
			h.poll(1, both)
			if !h.degraded() {
				t.Fatal("not degraded after three failed drains in a row beside a group's failed sync")
			}
			h.poll(4, both)
			if got := h.entry.healthLoad(time.Now(), nil).FailedCommands; got != 1 {
				t.Fatalf("failed commands in the health load = %d, want 1", got)
			}
			if n := h.logged("bot installation poll degraded"); n != 1 {
				t.Fatalf("degraded line %d times:\n%s", n, h.out.String())
			}
		})
	}
}

// A poll whose only failure is one group's sync drained the journal cleanly: it ends the failure run and clears the
// degraded mark, exactly as a poll without a failure does.
func TestAGroupFailureWithACleanDrainClearsTheDegradedMark(t *testing.T) {
	for _, tc := range groupSyncCauses() {
		t.Run(tc.name, func(t *testing.T) {
			h := newStagedPolls()
			drainFailed := pollStages{events: errors.New("events failed")}
			groupOnly := pollStages{membership: groupSyncFailed(tc.cause)}
			h.poll(3, drainFailed)
			if !h.degraded() {
				t.Fatal("not degraded after three consecutive events failures")
			}
			h.poll(2, groupOnly)
			if h.degraded() {
				t.Fatal("still degraded after a clean drain beside a group's failed sync")
			}
			if n := h.logged("bot installation poll recovered"); n != 1 {
				t.Fatalf("recovered line %d times:\n%s", n, h.out.String())
			}
			// The run starts over, and such a poll breaks it again: failed, failed, clean, failed is not three in a row.
			h.poll(2, drainFailed)
			h.poll(1, groupOnly)
			h.poll(1, drainFailed)
			if h.degraded() {
				t.Fatal("degraded although a clean drain came between the failed ones")
			}
		})
	}
}

// A poll that brought no answer from the journal counts as it does without a group's failed sync beside it. One that
// stopped before the drain (a membership failure that is not one group's sync, or a failed subscribe) breaks the
// failure run; a rate-limited drain, or a stage that only waits for the gateway, leaves the run as it was. None of
// them clears a degraded mark.
func TestAPollWithoutADrainOutcomeLeavesTheDegradedMark(t *testing.T) {
	failed := errors.New("stage failed")
	pruned := groupSyncFailed(errors.New("group pruned"))
	welcomeFetch := fmt.Errorf("%w: %w", &service.MembershipPhaseError{Phase: service.MembershipPhaseWelcomeFetch}, failed)
	for _, tc := range []struct {
		name     string
		stages   pollStages
		keepsRun bool
	}{
		{name: "membership", stages: pollStages{membership: failed}},
		{name: "membership welcome fetch", stages: pollStages{membership: welcomeFetch}},
		{name: "subscribe", stages: pollStages{subscribe: failed}},
		{name: "subscribe beside a group failure", stages: pollStages{membership: pruned, subscribe: failed}},
		{name: "rate limited drain", stages: pollStages{limited: rateRefusal()}, keepsRun: true},
		{name: "rate limited drain beside a group failure", stages: pollStages{membership: pruned, limited: rateRefusal()}, keepsRun: true},
		{name: "membership no gateway", stages: pollStages{membership: fmt.Errorf("reconcile: %w", client.ErrNoGateway)}, keepsRun: true},
		{name: "subscribe no gateway", stages: pollStages{subscribe: client.ErrNoGateway}, keepsRun: true},
		{name: "subscribe no gateway beside a group failure", stages: pollStages{membership: pruned, subscribe: client.ErrNoGateway}, keepsRun: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h := newStagedPolls()
			drainFailed := pollStages{events: errors.New("events failed")}
			h.poll(2, drainFailed)
			h.poll(1, tc.stages)
			h.poll(1, drainFailed)
			if h.degraded() != tc.keepsRun {
				t.Fatalf("degraded = %v after two failed drains, this poll and a third failed drain; want %v", h.degraded(), tc.keepsRun)
			}
			h.poll(2, drainFailed) // three in a row by now, whichever way the poll counted
			h.poll(2, tc.stages)
			if !h.degraded() || h.logged("bot installation poll recovered") != 0 {
				t.Fatalf("the poll cleared the degraded mark:\n%s", h.out.String())
			}
		})
	}
}
