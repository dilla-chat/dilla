package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/id"
)

func TestTextIntakeDeferredLogsClass(t *testing.T) {
	var out bytes.Buffer
	installation := id.New()
	r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&out, nil)),
		pollers: map[id.ID]func(context.Context) error{installation: func(context.Context) error { return helper.ErrClosed }}}
	r.PollText(context.Background())
	line := out.String()
	if !strings.Contains(line, "bot text command intake deferred") || !strings.Contains(line, "error_class=closed") {
		t.Fatalf("log %q", line)
	}
}

// A refused event page defers the poll with its fixed detail token and nothing of the page.
func TestTextIntakeDeferredLogsDecodeDetail(t *testing.T) {
	var out bytes.Buffer
	installation := id.New()
	refused := native.NewDetailError(native.EventsCursorAboveHighWater, errors.New("event cursors"))
	r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&out, nil)),
		pollers: map[id.ID]func(context.Context) error{installation: func(context.Context) error { return refused }}}
	r.PollText(context.Background())
	line := out.String()
	if !strings.Contains(line, "bot text command intake deferred") || !strings.Contains(line, "error_class=other") ||
		!strings.Contains(line, "detail=events.cursor_above_high_water") || strings.Contains(line, "event cursors") {
		t.Fatalf("log %q", line)
	}
}

type stageMembership struct{ err error }

func (m stageMembership) ReconcileOnce(context.Context, *client.Session) (service.MembershipResult, error) {
	return service.MembershipResult{}, m.err
}

// groupSyncFailed is the membership pass's error when one group's text sync failed with cause, as the sync loop's one
// decision gives it (service.GroupFailures.Failed): the error of a pass that ran to its end when cause is about that
// group alone, and the error that ended the pass at the group otherwise.
func groupSyncFailed(cause error) error {
	return groupFailedIn(service.MembershipPhaseTextSourceSync, cause)
}

func groupFailedIn(phase service.MembershipPhase, causes ...error) error {
	var failures service.GroupFailures
	for _, cause := range causes {
		if ended := failures.Failed(context.Background(), phase, cause); ended != nil {
			return ended
		}
	}
	return failures.Err()
}

// groupFailedInItsTurn is the membership pass's error when the resync try of a group in trouble failed with cause in
// its turn, after the groups that are well (service.GroupFailures.TakeTurns). served is whether one of those synced.
func groupFailedInItsTurn(served bool, cause error) error {
	var failures service.GroupFailures
	failures.TakeTurns(served)
	if ended := failures.Failed(context.Background(), service.MembershipPhaseTextSourceSync, cause); ended != nil {
		return ended
	}
	return failures.Err()
}

// rateRefusal is the server's definitive rate refusal, with its retry time (1500 ms).
func rateRefusal() *client.APIError {
	retry := uint64(1500)
	return &client.APIError{Status: 429, Code: "E_RATE_LIMITED", Outcome: client.OutcomeDefinitive, RetryAfterMS: &retry}
}

type stageEvents struct{ err error }

func (e stageEvents) PollOnce(context.Context, service.GroupEventHandler) (service.GroupEventPollResult, error) {
	return service.GroupEventPollResult{}, e.err
}

// Each stage of the text poller names itself on the deferred line, so an operator can tell a transient membership or
// subscribe failure from a refused event page; a failure that only waits for the gateway is deferred=true at Info.
func TestTextIntakeDeferredLogsTheFailingStage(t *testing.T) {
	failed := errors.New("stage failed")
	for _, tc := range []struct {
		name       string
		stage      string
		membership error
		subscribe  error
		events     error
		level      string
		deferred   bool
	}{
		{name: "membership", stage: "membership", membership: failed, level: "level=WARN"},
		{name: "subscribe", stage: "subscribe", subscribe: failed, level: "level=WARN"},
		{name: "events", stage: "events", events: failed, level: "level=WARN"},
		{name: "subscribe no gateway", stage: "subscribe", subscribe: client.ErrNoGateway, level: "level=INFO", deferred: true},
		{name: "membership no gateway", stage: "membership", membership: fmt.Errorf("reconcile: %w", client.ErrNoGateway), level: "level=INFO", deferred: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var out bytes.Buffer
			installation := id.New()
			subscribe := func(context.Context) error { return tc.subscribe }
			poll := newTextPoller(stageMembership{tc.membership}, nil, subscribe, stageEvents{tc.events}, nil)
			r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&out, nil)),
				pollers: map[id.ID]func(context.Context) error{installation: poll}}
			r.PollText(context.Background())
			line := out.String()
			if strings.Count(line, "\n") != 1 || !strings.Contains(line, "bot text command intake deferred") ||
				!strings.Contains(line, "stage="+tc.stage) || !strings.Contains(line, tc.level) ||
				strings.Contains(line, "deferred=true") != tc.deferred || strings.Contains(line, "stage failed") {
				t.Fatalf("log %q", line)
			}
		})
	}
}

// A group that failed alone (in the membership pass's text or call source sync) no longer skips the poll's other
// stages: the gateway subscribe and the event-journal drain still run, and the poll still reports the membership stage
// (review I-2). A pass that ended early, at a group or anywhere else, still stops the poll before them (Task 14).
func TestAGroupSyncFailureStillSubscribesAndDrainsEvents(t *testing.T) {
	pruned := &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}
	unavailable := &client.APIError{Status: 503, Code: "E_UNAVAILABLE", Outcome: client.OutcomeDefinitive}
	welcomeFetch, other := errors.New("welcome fetch failed"), errors.New("community read failed")
	for _, tc := range []struct {
		name  string
		err   error
		cause error
		runs  bool
	}{
		{name: "text source sync", err: groupFailedIn(service.MembershipPhaseTextSourceSync, pruned), cause: pruned, runs: true},
		{name: "call source sync", err: groupFailedIn(service.MembershipPhaseCallSourceSync, pruned), cause: pruned, runs: true},
		{name: "text source sync, the server failing", err: groupFailedIn(service.MembershipPhaseTextSourceSync, unavailable), cause: unavailable},
		{name: "welcome fetch", err: fmt.Errorf("%w: %w", &service.MembershipPhaseError{Phase: service.MembershipPhaseWelcomeFetch}, welcomeFetch), cause: welcomeFetch},
		{name: "other", err: other, cause: other},
	} {
		t.Run(tc.name, func(t *testing.T) {
			subscribed, drained := false, false
			subscribe := func(context.Context) error { subscribed = true; return nil }
			poll := newTextPoller(stageMembership{tc.err}, nil, subscribe, drainEvents{&drained}, nil)
			err := poll(context.Background())
			if textPollStage(err) != textPollMembership || !errors.Is(err, tc.cause) {
				t.Fatalf("poll error %v (stage %q), want the membership failure", err, textPollStage(err))
			}
			if subscribed != tc.runs || drained != tc.runs {
				t.Fatalf("subscribed=%v drained=%v, want %v", subscribed, drained, tc.runs)
			}
		})
	}
}

type drainEvents struct{ drained *bool }

func (e drainEvents) PollOnce(context.Context, service.GroupEventHandler) (service.GroupEventPollResult, error) {
	*e.drained = true
	return service.GroupEventPollResult{}, nil
}

// A group's failed sync next to a transient later stage logs each part as it logged alone (review r1 m-1): the group
// failure at Warn with the membership stage, a subscribe that waits for the gateway at Info deferred=true, and a
// rate-limited drain through the rate-limit line. The joined poll error is not transient as a whole, so a single
// classification would put the transient part at Warn.
func TestAGroupFailureBesideATransientStageLogsEachPartAtItsOwnLevel(t *testing.T) {
	groupFailed := groupSyncFailed(errors.New("group pruned")) // a permanent cause, as a pruned group's 410 is
	for _, tc := range []struct {
		name      string
		subscribe error
		events    service.GroupEventPollResult
		want      []string
	}{
		{name: "no gateway subscribe", subscribe: client.ErrNoGateway,
			want: []string{"level=WARN msg=\"bot text command intake deferred\"", "stage=membership",
				"level=INFO msg=\"bot text command intake deferred\"", "stage=subscribe", "deferred=true"}},
		{name: "rate limited drain", events: service.GroupEventPollResult{RateLimited: rateRefusal()},
			want: []string{"level=WARN msg=\"bot text command intake deferred\"", "stage=membership",
				"level=INFO msg=\"bot rate limited; resuming next tick\"", "retry_after_ms=1500"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var out bytes.Buffer
			installation := id.New()
			subscribe := func(context.Context) error { return tc.subscribe }
			poll := newTextPoller(stageMembership{groupFailed}, nil, subscribe, resultEvents{tc.events}, nil)
			r := &botGatewayRuntime{log: slog.New(slog.NewTextHandler(&out, nil)),
				pollers: map[id.ID]func(context.Context) error{installation: poll}}
			r.PollText(context.Background())
			logged := out.String()
			if strings.Count(logged, "\n") != 2 {
				t.Fatalf("log %q, want one line per part", logged)
			}
			for _, w := range tc.want {
				if !strings.Contains(logged, w) {
					t.Fatalf("log %q, want %q", logged, w)
				}
			}
			if strings.Contains(strings.Split(logged, "\n")[0], "deferred=true") || strings.Contains(logged, "group pruned") {
				t.Fatalf("log %q: the group failure is not deferred, and no error text is logged", logged)
			}
		})
	}
}

type resultEvents struct{ result service.GroupEventPollResult }

func (e resultEvents) PollOnce(context.Context, service.GroupEventHandler) (service.GroupEventPollResult, error) {
	return e.result, nil
}
