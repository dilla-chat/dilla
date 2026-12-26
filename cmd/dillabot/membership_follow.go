//go:build linux

package main

import (
	"errors"
	"log/slog"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/id"
)

// What a membership pass leaves to do is followed here (winter follow-ups Task 14). Both of its callers, the
// installation's main pass and the text poller, discarded the pass's result, so a group that waited for "the next
// pass" waited for an unrelated event. Now:
//   - More asks for another pass at once, through requestPass: the loop spaces and coalesces it like every ask;
//   - RetryAfter schedules one pass request for when the first waiting group's clock ends (the hourly cap of a text
//     resync, or a group's own back-off).
//
// An installation has at most one scheduled request at a time, the earliest asked for. When it fires it asks for a
// pass, and that pass schedules the next one, so no number of waiting groups or of passes can raise a storm of timers.

// passWake is an installation's one scheduled pass request.
type passWake struct {
	at     time.Time
	cancel func()
}

// passWakeSlack is how much earlier a new request must be to replace the standing one. Every pass of a waiting group
// asks for the same moment again, a clock reading apart: those asks leave the standing request alone.
const passWakeSlack = time.Second

// passWakeAfter runs f after d and answers what cancels it; a variable so tests run it on a fake clock.
var passWakeAfter = func(d time.Duration, f func()) (cancel func()) {
	timer := time.AfterFunc(d, f)
	return func() { timer.Stop() }
}

// followMembership is the follow-up of installation's membership passes (membershipFollowUp).
func (r *botGatewayRuntime) followMembership(installation id.ID) membershipFollowUp {
	return func(result service.MembershipResult, completed bool) {
		// A pass that ended early is retried by what ended it (the pass's back-off, the next hint): its More is not an
		// ask, or a pass that keeps ending early would ask for itself without end.
		if completed && result.More {
			r.requestPass(installation)
		}
		if result.RetryAfter > 0 {
			r.schedulePass(installation, result.RetryAfter)
		}
	}
}

// schedulePass asks for a pass of installation after delay. One request stands per installation: one that is already
// scheduled for then or earlier is kept, and a later one gives way to this.
func (r *botGatewayRuntime) schedulePass(installation id.ID, delay time.Duration) {
	at := r.clock().Add(delay)
	r.mu.Lock()
	if standing := r.passWakes[installation]; standing != nil {
		if !at.Before(standing.at.Add(-passWakeSlack)) {
			r.mu.Unlock()
			return
		}
		standing.cancel()
	}
	if r.passWakes == nil {
		r.passWakes = map[id.ID]*passWake{}
	}
	wake := &passWake{at: at}
	wake.cancel = passWakeAfter(delay, func() {
		r.mu.Lock()
		due := r.passWakes[installation] == wake
		if due {
			delete(r.passWakes, installation)
		}
		r.mu.Unlock()
		if due {
			r.requestPass(installation)
		}
	})
	r.passWakes[installation] = wake
	r.mu.Unlock()
}

// equipMembership gives a pass's reconciler what outlives the pass. The main pass builds a reconciler each time, so
// each of these is kept with the installation:
//   - its Bot channels: the Bot stays in their groups only, as its feed last applied them (Bot v2 Task 16);
//   - what its resyncs remember between passes (Task 14). Without it each pass would take a group in trouble for one
//     that is well, and that group's failure would end the pass again;
//   - its active call sessions: a call the Bot's music is using is not forgotten for a Welcome it does not need (Task
//     14 fix round 2, n-1).
func (r *botGatewayRuntime) equipMembership(membership *service.MembershipReconciler, registry *musicQueueRegistry, installation, community id.ID, logger *slog.Logger) {
	membership.UseBotChannels(r.BotChannels(installation), logger.With("installation_id", installation.String()))
	membership.UseResyncMemory(r.resyncMemory(installation))
	membership.UseCallSessions(func(channel id.ID) bool { return registry.InCall(installation, community, channel) })
}

// resyncMemory is what installation's membership passes remember between passes. The main pass builds a reconciler
// each time, so the memory is kept here and handed to each of them.
func (r *botGatewayRuntime) resyncMemory(installation id.ID) *service.ResyncMemory {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.resyncMemories == nil {
		r.resyncMemories = map[id.ID]*service.ResyncMemory{}
	}
	memory := r.resyncMemories[installation]
	if memory == nil {
		memory = service.NewResyncMemory()
		r.resyncMemories[installation] = memory
	}
	return memory
}

// groupFailure is one class of a single group's failure in one phase of the pass.
type groupFailure struct {
	phase service.MembershipPhase
	class string
}

// newGroupFailures records failures as what installation's last completed pass met, and answers those the pass before it
// did not meet. Passes and polls may be seconds apart while a group waits out an hour, so each class is logged when it
// appears or changes and not every time. Both callers share the record.
func (r *botGatewayRuntime) newGroupFailures(installation id.ID, failures []*service.MembershipPhaseError) []*service.MembershipPhaseError {
	r.mu.Lock()
	defer r.mu.Unlock()
	met := make(map[groupFailure]bool, len(failures))
	var fresh []*service.MembershipPhaseError
	for _, failure := range failures {
		key := groupFailure{phase: failure.Phase, class: failure.Class()}
		if !r.groupFailures[installation][key] {
			fresh = append(fresh, failure)
		}
		met[key] = true
	}
	if r.groupFailures == nil {
		r.groupFailures = map[id.ID]map[groupFailure]bool{}
	}
	r.groupFailures[installation] = met
	return fresh
}

// newPassFailures is newGroupFailures for the main pass, from what reconcileReadiness answered. A pass that ended early
// (an error at the membership stage) says nothing about the groups, so the record stays as it was.
func (r *botGatewayRuntime) newPassFailures(installation id.ID, stage string, failures []*service.MembershipPhaseError, err error) []*service.MembershipPhaseError {
	if err != nil && stage == membershipStage {
		return nil
	}
	return r.newGroupFailures(installation, failures)
}

// passErrorClass is helper.Class with the one failure of a membership pass that needs a word of its own: the Bot holds
// more groups than a pass takes, and no later pass can work until it holds fewer.
func passErrorClass(err error) string {
	if errors.Is(err, service.ErrTooManyGroups) {
		return "too_many_groups"
	}
	return helper.Class(err)
}

// newPollFailures is the parts of one poll's outcome err to log: what ended the poll, and the group failures that are
// new (newGroupFailures). A poll whose pass ended early says nothing about the groups.
func (r *botGatewayRuntime) newPollFailures(installation id.ID, err error) []error {
	ended := textPollEnding(err)
	if textPollStage(ended) == textPollMembership {
		return []error{ended}
	}
	var failures []*service.MembershipPhaseError
	var joined *textPollJoin
	if errors.As(err, &joined) {
		for _, group := range joined.groups {
			var failure *service.MembershipPhaseError
			if errors.As(group, &failure) {
				failures = append(failures, failure)
			}
		}
	}
	var out []error
	for _, failure := range r.newGroupFailures(installation, failures) {
		out = append(out, &textPollError{stage: textPollMembership, err: failure})
	}
	if ended != nil {
		out = append(out, ended)
	}
	return out
}
