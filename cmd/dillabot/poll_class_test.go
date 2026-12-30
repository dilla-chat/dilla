package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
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
// its turn, after the groups that are well (service.GroupFailures.TakeTurn). served is whether one of those synced.
func groupFailedInItsTurn(served bool, cause error) error {
	var failures service.GroupFailures
	failures.TakeTurn(served)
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

// Each stage of the text poller names itself on the deferred line, so an operator can tell a transient membership or
// subscribe failure; a failure that only waits for the gateway is deferred=true at Info.
func TestTextIntakeDeferredLogsTheFailingStage(t *testing.T) {
	failed := errors.New("stage failed")
	for _, tc := range []struct {
		name       string
		stage      string
		membership error
		subscribe  error
		level      string
		deferred   bool
	}{
		{name: "membership", stage: "membership", membership: failed, level: "level=WARN"},
		{name: "subscribe", stage: "subscribe", subscribe: failed, level: "level=WARN"},
		{name: "subscribe no gateway", stage: "subscribe", subscribe: client.ErrNoGateway, level: "level=INFO", deferred: true},
		{name: "membership no gateway", stage: "membership", membership: fmt.Errorf("reconcile: %w", client.ErrNoGateway), level: "level=INFO", deferred: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var out bytes.Buffer
			installation := id.New()
			subscribe := func(context.Context) error { return tc.subscribe }
			poll := newTextPoller(stageMembership{tc.membership}, nil, subscribe, nil)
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

// A poll is two stages, in this order: the membership pass, then the gateway subscribe. A group that failed alone in the
// pass's text or call source sync does not stop it (review I-2): the subscribe runs, and the poll still reports the
// membership stage. A pass that ended early, at a group or anywhere else, ends the poll (Task 14): the server, the
// transport or the helper failed, and the subscribe would only meet that again.
func TestAPollIsMembershipThenSubscribe(t *testing.T) {
	type poll struct {
		name  string
		err   error
		cause error
		runs  bool
	}
	polls := []poll{{name: "nothing failed", runs: true}}
	for _, c := range []struct {
		name  string
		cause error
	}{
		{"pruned", &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}},
		{"refused", &client.APIError{Status: 403, Code: "E_FORBIDDEN", Outcome: client.OutcomeDefinitive}},
		{"the Bot's own verdict", service.ErrSourceNeedsResync},
	} {
		polls = append(polls, poll{"a text group alone: " + c.name, groupSyncFailed(c.cause), c.cause, true},
			poll{"a call group alone: " + c.name, groupFailedIn(service.MembershipPhaseCallSourceSync, c.cause), c.cause, true})
	}
	for _, c := range []struct {
		name  string
		cause error
	}{
		{"no gateway", client.ErrNoGateway},
		{"rate refused", rateRefusal()},
		{"the server failing", &client.APIError{Status: 503, Code: "E_UNAVAILABLE", Outcome: client.OutcomeDefinitive}},
		{"an unknown outcome", &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}},
		{"the helper gone", helper.ErrClosed},
	} {
		polls = append(polls, poll{"the pass ended at a group: " + c.name, groupSyncFailed(c.cause), c.cause, false})
	}
	welcome, other := errors.New("welcome fetch failed"), errors.New("community read failed")
	polls = append(polls,
		poll{"the Welcome stage", fmt.Errorf("%w: %w", &service.MembershipPhaseError{Phase: service.MembershipPhaseWelcomeFetch}, welcome), welcome, false},
		poll{"before any stage", other, other, false})
	for _, tc := range polls {
		t.Run(tc.name, func(t *testing.T) {
			var stages []string
			subscribe := func(context.Context) error { stages = append(stages, "subscribe"); return nil }
			err := newTextPoller(notedMembership{stageMembership{tc.err}, &stages}, nil, subscribe, nil)(context.Background())
			want := []string{"membership"}
			if tc.runs {
				want = append(want, "subscribe")
			}
			if !slices.Equal(stages, want) {
				t.Fatalf("stages %v, want %v", stages, want)
			}
			if tc.cause == nil {
				if err != nil {
					t.Fatalf("a clean poll answered %v", err)
				}
				return
			}
			if textPollStage(err) != textPollMembership || !errors.Is(err, tc.cause) {
				t.Fatalf("poll error %v (stage %q), want the membership failure", err, textPollStage(err))
			}
		})
	}
}

// notedMembership notes when the membership pass runs.
type notedMembership struct {
	stageMembership
	stages *[]string
}

func (m notedMembership) ReconcileOnce(ctx context.Context, session *client.Session) (service.MembershipResult, error) {
	*m.stages = append(*m.stages, "membership")
	return m.stageMembership.ReconcileOnce(ctx, session)
}

// A group's failed sync next to a transient later stage logs each part as it logged alone (review r1 m-1): the group
// failure at Warn with the membership stage, a subscribe that waits for the gateway at Info deferred=true, and a
// rate-limited one through the rate-limit line. The joined poll error is not transient as a whole, so a single
// classification would put the transient part at Warn.
func TestAGroupFailureBesideATransientStageLogsEachPartAtItsOwnLevel(t *testing.T) {
	groupFailed := groupSyncFailed(errors.New("group pruned")) // a permanent cause, as a pruned group's 410 is
	for _, tc := range []struct {
		name      string
		subscribe error
		want      []string
	}{
		{name: "no gateway subscribe", subscribe: client.ErrNoGateway,
			want: []string{"level=WARN msg=\"bot text command intake deferred\"", "stage=membership",
				"level=INFO msg=\"bot text command intake deferred\"", "stage=subscribe", "deferred=true"}},
		{name: "rate limited subscribe", subscribe: rateRefusal(),
			want: []string{"level=WARN msg=\"bot text command intake deferred\"", "stage=membership",
				"level=INFO msg=\"bot rate limited; resuming next tick\"", "retry_after_ms=1500"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var out bytes.Buffer
			installation := id.New()
			subscribe := func(context.Context) error { return tc.subscribe }
			poll := newTextPoller(stageMembership{groupFailed}, nil, subscribe, nil)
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
