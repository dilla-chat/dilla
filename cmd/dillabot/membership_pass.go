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

// reconcileReadiness runs the installation's membership pass and then marks the installation ready once dillad's
// prerequisites (the Bot channels' joins) are met.
func reconcileReadiness(ctx context.Context, installation client.Installation, session *client.Session, membership installationMembership) (ready bool, stage string, err error) {
	stage = "membership_source_sync"
	if session == nil {
		return false, stage, errors.New("identity lifecycle returned no scoped device session")
	}
	if _, err = membership.ReconcileOnce(ctx, session); err != nil {
		return false, stage, err
	}
	stage = "readiness"
	ready, err = markReadyAfterMembership(ctx, session, installation)
	return ready, stage, err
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

// textPollJoin is a poll that failed in more than one stage: a group's failed sync (the membership stage) and a later
// stage's failure. The whole is not transient when the group's failure is permanent, so each part is logged on its own
// (textPollParts), at the level and through the line it takes alone (review r1 m-1). It unwraps to its parts, so a
// reader of the whole error (helper.Class, textPollStage) meets the membership failure first; the journal's health is
// counted from the later part (textPollEnding).
type textPollJoin struct{ parts []error }

func (e *textPollJoin) Error() string   { return errors.Join(e.parts...).Error() }
func (e *textPollJoin) Unwrap() []error { return e.parts }

// joinPollStages is the poll error of a group failure (may be nil) and a later stage's failure.
func joinPollStages(groupErr, stageErr error) error {
	if groupErr == nil {
		return stageErr
	}
	return &textPollJoin{parts: []error{groupErr, stageErr}}
}

// textPollParts is one poll's failures: each part of a textPollJoin, or err itself.
func textPollParts(err error) []error {
	var joined *textPollJoin
	if errors.As(err, &joined) {
		return joined.parts
	}
	return []error{err}
}

// textPollEnding is the failure that ended a poll, or nil when the poll drained the journal cleanly. One group's failed
// sync (service.IsSourceSyncFailure) is never it, alone or beside a later stage's failure: the poll runs past it, so
// it says nothing about the subscribe or the drain.
func textPollEnding(err error) error {
	for _, part := range textPollParts(err) {
		if !service.IsSourceSyncFailure(part) {
			return part
		}
	}
	return nil
}

// newTextPoller is an installation's hint-driven pass: membership (Welcomes, Bot channel groups), the gateway's group
// subscriptions, and one page of the event journal drained. Each failure names its stage.
func newTextPoller(membership installationMembership, session *client.Session, subscribe func(context.Context) error, events groupEventPoller) func(context.Context) error {
	return func(ctx context.Context) error {
		// One group's failed sync (service.IsSourceSyncFailure) leaves the rest of the poll to run: the pass synced the
		// other groups, and the subscribe and the journal drain do not depend on that group (review I-2). The poll then
		// still reports the membership failure, first and beside the failure of a later stage, so it is logged with its
		// class; the journal's health counts only what ended the poll (textPollEnding). Any other membership failure
		// stops the poll here.
		var groupErr error
		if _, err := membership.ReconcileOnce(ctx, session); err != nil {
			if !service.IsSourceSyncFailure(err) {
				return &textPollError{stage: textPollMembership, err: err}
			}
			groupErr = &textPollError{stage: textPollMembership, err: err}
		}
		if err := subscribe(ctx); err != nil {
			return joinPollStages(groupErr, &textPollError{stage: textPollSubscribe, err: err})
		}
		result, err := events.PollOnce(ctx, ignoredGroupEvents{})
		if err == nil && result.RateLimited != nil {
			return joinPollStages(groupErr, result.RateLimited)
		}
		if err != nil {
			return joinPollStages(groupErr, &textPollError{stage: textPollEvents, err: err})
		}
		return groupErr
	}
}
