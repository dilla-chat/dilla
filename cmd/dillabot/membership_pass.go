//go:build linux

package main

import (
	"context"
	"errors"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
)

// installationMembership is the installation's membership pass (Bot v2): Welcomes to Bot channels' groups, the groups
// synced, the groups of other channels forgotten.
type installationMembership interface {
	ReconcileOnce(context.Context, *client.Session) (service.MembershipResult, error)
}

// membershipFollowUp is told what a membership pass left to do: its result, and whether it ran to its end
// (botGatewayRuntime.followMembership). Nil follows nothing.
type membershipFollowUp func(result service.MembershipResult, completed bool)

// runMembershipPass runs one membership pass and reads its error the one way both callers do, the installation's
// readiness and the text poller (service.IsolatedGroupFailures):
//   - the pass ran to its end: failures is the groups that failed alone, one for each class of failure, and err is
//     nil. What follows the pass runs, and the caller reports each failure with its class;
//   - the pass ended early (a failure of the server, the transport or the helper, a deferral, a rate refusal, a
//     cancel, or a failure outside one group's sync): err is what ended it, and what follows the pass does not run.
func runMembershipPass(ctx context.Context, membership installationMembership, session *client.Session, follow membershipFollowUp) (failures []*service.MembershipPhaseError, err error) {
	result, err := membership.ReconcileOnce(ctx, session)
	failures = service.IsolatedGroupFailures(err)
	completed := err == nil || failures != nil
	if follow != nil {
		follow(result, completed)
	}
	if completed {
		return failures, nil
	}
	return nil, err
}

// reconcileReadiness runs the installation's membership pass and then marks the installation ready once dillad's
// prerequisites (the Bot channels' joins) are met. Groups that failed alone do not stop it (Task 14): the installation
// comes up, and stays up, while one group waits or retries. They are answered as failures, for the caller to report.
func reconcileReadiness(ctx context.Context, installation client.Installation, session *client.Session, membership installationMembership, follow membershipFollowUp) (ready bool, stage string, failures []*service.MembershipPhaseError, err error) {
	stage = "membership_source_sync"
	if session == nil {
		return false, stage, nil, errors.New("identity lifecycle returned no scoped device session")
	}
	if failures, err = runMembershipPass(ctx, membership, session, follow); err != nil {
		return false, stage, nil, err
	}
	stage = "readiness"
	ready, err = markReadyAfterMembership(ctx, session, installation)
	return ready, stage, failures, err
}

// groupFailureAttrs are the fixed log attributes of one class of group failure: its phase and its code, both fixed
// words, never an id, a name or content.
func groupFailureAttrs(failure *service.MembershipPhaseError) []any {
	return []any{"membership_phase", failure.Phase.String(), "code", failure.Class()}
}

// groupEventPoller drains the helper's event journal (*service.GroupEventPoller).
type groupEventPoller interface {
	PollOnce(context.Context, service.GroupEventHandler) (service.GroupEventPollResult, error)
}

// ignoredGroupEvents drains the journal without acting on an event: a channel message is never a command (Bot v2 Task
// 15: commands are sealed requests), and nothing else reads the journal since Task 23 removed the v1 intake.
type ignoredGroupEvents struct{}

func (ignoredGroupEvents) HandleGroupEvent(context.Context, native.GroupEvent) error { return nil }

// The text poller's stages, as fixed log words: which step of the pass failed.
const (
	textPollMembership = "membership"
	textPollSubscribe  = "subscribe"
	textPollEvents     = "events"
)

// textPollError tags a text-poller failure with the stage that failed; it unwraps to the failure itself, so
// helper.Class, client.IsDeferred and client.RateLimitError still see the cause.
type textPollError struct {
	stage string
	err   error
}

func (e *textPollError) Error() string { return e.stage + ": " + e.err.Error() }
func (e *textPollError) Unwrap() error { return e.err }

// textPollStage returns the fixed stage word of a text-poller failure, or "" when err carries none.
func textPollStage(err error) string {
	var tagged *textPollError
	if errors.As(err, &tagged) {
		return tagged.stage
	}
	return ""
}

// textPollJoin is a poll whose membership pass ran to its end while groups failed alone: those failures, each tagged
// with the membership stage, and what ended the poll after them, if anything did. Each part is logged on its own
// (textPollParts), at the level and through the line it takes alone (review r1 m-1). It unwraps to its parts, so a
// reader of the whole error (helper.Class, textPollStage) meets the membership failure first; the journal's health is
// counted from what ended the poll (textPollEnding).
type textPollJoin struct {
	groups []error
	ended  error
}

func (e *textPollJoin) Error() string { return errors.Join(e.Unwrap()...).Error() }
func (e *textPollJoin) Unwrap() []error {
	parts := append([]error(nil), e.groups...)
	if e.ended != nil {
		parts = append(parts, e.ended)
	}
	return parts
}

// joinPollStages is the poll error of the groups that failed alone (may be none) and a later stage's failure (may be
// nil).
func joinPollStages(groups []error, stageErr error) error {
	if len(groups) == 0 {
		return stageErr
	}
	return &textPollJoin{groups: groups, ended: stageErr}
}

// textPollParts is one poll's failures: each part of a textPollJoin, or err itself.
func textPollParts(err error) []error {
	var joined *textPollJoin
	if !errors.As(err, &joined) {
		return []error{err}
	}
	return joined.Unwrap()
}

// textPollEnding is the failure that ended a poll, or nil when the poll drained the journal cleanly. A group that
// failed alone is never it, alone or beside a later stage's failure: the poll runs past it, so it says nothing about
// the subscribe or the drain.
func textPollEnding(err error) error {
	var joined *textPollJoin
	if errors.As(err, &joined) {
		return joined.ended
	}
	return err
}

// errTextPollSkipped is a poll that did not run: its helper is no longer the installation's, or is not usable
// (helperBoundPoller). It says nothing, about the journal or anything else.
var errTextPollSkipped = errors.New("text poll skipped")

// newTextPoller is an installation's hint-driven pass: membership (Welcomes, Bot channel groups), the gateway's group
// subscriptions, and one page of the event journal drained. Each failure names its stage.
func newTextPoller(membership installationMembership, session *client.Session, subscribe func(context.Context) error, events groupEventPoller, follow membershipFollowUp) func(context.Context) error {
	return func(ctx context.Context) error {
		// Groups that failed alone leave the rest of the poll to run: the pass synced the other groups, and the
		// subscribe and the journal drain do not depend on those groups (review I-2). The poll then still reports each
		// class of group failure, first and beside the failure of a later stage, so it is logged with its class; the
		// journal's health counts only what ended the poll (textPollEnding). A pass that ended early stops the poll
		// here: the server, the transport or the helper failed, and the later stages would only meet that again.
		failures, err := runMembershipPass(ctx, membership, session, follow)
		if err != nil {
			return &textPollError{stage: textPollMembership, err: err}
		}
		groups := make([]error, 0, len(failures))
		for _, failure := range failures {
			groups = append(groups, &textPollError{stage: textPollMembership, err: failure})
		}
		if err := subscribe(ctx); err != nil {
			return joinPollStages(groups, &textPollError{stage: textPollSubscribe, err: err})
		}
		result, err := events.PollOnce(ctx, ignoredGroupEvents{})
		if err == nil && result.RateLimited != nil {
			return joinPollStages(groups, result.RateLimited)
		}
		if err != nil {
			return joinPollStages(groups, &textPollError{stage: textPollEvents, err: err})
		}
		return joinPollStages(groups, nil)
	}
}
