package service

// What one group's failed sync or resync means for a membership pass (winter follow-ups, Task 14). A pass must not
// stop because one group is in trouble, and a failure that concerns the whole server must still end it at once:
//   - GroupFailures.Failed is the one place that decides what a failure means: it is the group's own, it ends the
//     pass, or (in the turns of the groups in trouble) it is the group's own and ends the turns. The sync loop asks it
//     for every failed group;
//   - the pass's error then carries that decision. A pass that ran to its end returns its GroupFailures, with one
//     failure for each class of failure. A pass that ended early returns the error that ended it;
//   - IsolatedGroupFailures is how a caller reads it: the installation's readiness and the text poller go on past
//     groups that failed alone, and stop for anything else.

import (
	"context"
	"errors"
	"io"
	"os"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/id"
)

// GroupFailures is the error of a membership pass that ran to its end while groups failed alone. It holds one failure
// for each class of failure in each phase, the first of its class, so every class is reported and none twice. It also
// knows which part of the pass the sync loop is in (TakeTurn), because Failed's decision depends on it. The zero value
// is ready to use, in the pass's first part.
type GroupFailures struct {
	failures []*MembershipPhaseError
	// turns: the pass is in its second part (TakeTurn). served: a group has synced on this pass.
	turns, served bool
	// turnsEnded: a failure of the server's, taken for a group's own, has ended the turns.
	turnsEnded bool
}

func (f *GroupFailures) Error() string { return "membership reconciliation phase failed" }

// Unwrap gives each class's failure, so errors.Is and errors.As reach every cause.
func (f *GroupFailures) Unwrap() []error {
	out := make([]error, 0, len(f.failures))
	for _, failure := range f.failures {
		out = append(out, failure)
	}
	return out
}

// Err is the pass's error: f when a group failed alone, nil when none did.
func (f *GroupFailures) Err() error {
	if f == nil || len(f.failures) == 0 {
		return nil
	}
	return f
}

// TakeTurn begins the turn of a group in trouble. The first one moves the pass into its second part: every group that
// is well has had its sync, and the groups whose last sync or resync the server failed now take their turns, each of
// them a retry. served is whether a group has synced on this pass so far, in either part: that is all the pass knows
// of the server's health when a turn fails.
func (f *GroupFailures) TakeTurn(served bool) { f.turns, f.served = true, served }

// TurnsEnded reports whether a failure of the server's has ended the turns: no group in trouble is tried after it on
// this pass.
func (f *GroupFailures) TurnsEnded() bool { return f.turnsEnded }

// Failed is the one place that decides what a group's failed sync or resync (cause, in phase) means for the pass. It
// answers the error the pass returns when the failure ends the pass at that group, and nil when the pass goes on.
//
// The pass cannot go on, in either of its parts (endsPass):
//   - its context is done, or the failure is a cancel;
//   - a deferral: no gateway, a cooperative stop or a rate refusal (client.IsDeferred, which covers every
//     client.RateLimitError);
//   - the helper is gone or did not answer in time.
//
// The server failed or did not answer (serverFailed): a 5xx, a 429 that is no deferral, an unknown outcome, or a call
// that got no answer at all (a connection error or a timeout, see groupSession). What that means depends on the part
// of the pass:
//   - in the first part it ends the pass: the groups after this one would only meet it again;
//   - in the turns, when a group synced on this pass, it is that group's own. The server served that group, so an
//     outage would have been met there, and one that began since is met there by the next pass. The failure is
//     recorded, and it ends the turns, not the pass (TurnsEnded): a retry that the daemon scheduled must not fail
//     the installation's pass and close its music (review I-1);
//   - in the turns with no group synced, nothing on this pass shows the server serving a group: it ends the pass.
//
// Every other failure is about that group alone, in either part: a refusal the server answered with a 4xx other than
// 429, a refusal of the helper's, or a verdict of the Bot's own on what it read. Failed records it, unless one of its
// class is recorded already, and the pass goes on to the next group.
func (f *GroupFailures) Failed(ctx context.Context, phase MembershipPhase, cause error) error {
	if cause == nil {
		return nil
	}
	if endsPass(ctx, cause) {
		return membershipPhaseError(phase, cause)
	}
	if serverFailed(cause) {
		if !f.turns || !f.served {
			return membershipPhaseError(phase, cause)
		}
		f.turnsEnded = true
	}
	class := failureClass(cause)
	for _, known := range f.failures {
		if known.Phase == phase && known.Class() == class {
			return nil
		}
	}
	f.failures = append(f.failures, &MembershipPhaseError{Phase: phase, err: cause})
	return nil
}

// IsolatedGroupFailures reads a membership pass's error:
//   - the groups that failed alone, one failure for each class, when the pass ran to its end. What follows the pass
//     may run: those groups say nothing about the server or about the other groups;
//   - nil when err is nil, or when the pass ended early (a failure of the server, the transport or the helper, a
//     deferral, a rate refusal, a cancel, or any failure outside the sync of one group).
func IsolatedGroupFailures(err error) []*MembershipPhaseError {
	var failures *GroupFailures
	if !errors.As(err, &failures) {
		return nil
	}
	out := make([]*MembershipPhaseError, len(failures.failures))
	copy(out, failures.failures)
	return out
}

// endsPass reports a failure that ends the pass wherever it is met: it says the pass itself cannot go on, not that the
// server failed.
func endsPass(ctx context.Context, cause error) bool {
	if ctx.Err() != nil || client.IsDeferred(cause) {
		return true
	}
	return errors.Is(cause, context.Canceled) || errors.Is(cause, context.DeadlineExceeded) || helperGone(cause)
}

// serverFailed reports a failure of the server or of the transport to it, for a cause that endsPass has let through:
// the server did not answer the call, or answered that it failed.
func serverFailed(cause error) bool {
	var unanswered *unansweredError
	if errors.As(cause, &unanswered) {
		return true
	}
	var apiErr *client.APIError
	if errors.As(cause, &apiErr) {
		return apiErr.Outcome == client.OutcomeUnknown || apiErr.Status >= 500 || apiErr.Status == 429
	}
	return false
}

// helperGone reports a helper that is closed, has exited, was never opened, or did not answer in time. A status the
// helper answered with is not one of these: the helper is there, and refused this call.
func helperGone(err error) bool {
	for _, gone := range []error{helper.ErrClosed, helper.ErrNotOpened, helper.ErrOutcomeUnknown, helper.ErrLaunch,
		helper.ErrOpenResponse, io.EOF, io.ErrUnexpectedEOF, os.ErrDeadlineExceeded} {
		if errors.Is(err, gone) {
			return true
		}
	}
	return false
}

// failureClass is the fixed word a group's failure is reported and logged with, never an id, a name or content:
//   - an API code from the client's fixed list;
//   - a fixed word for each verdict of the Bot's own;
//   - otherwise helper.Class's fixed word.
func failureClass(err error) string {
	var apiErr *client.APIError
	if errors.As(err, &apiErr) {
		if apiErr.Code != "" {
			return apiErr.Code
		}
		return "E_HTTP_ERROR" // the client's own word for an answer with no code it knows
	}
	switch {
	case errors.Is(err, errTextResyncLost):
		return "intent_missing"
	case errors.Is(err, errTextResyncLeafGone):
		return "leaf_gone"
	case errors.Is(err, errTextResyncStaged):
		return "resync_staged"
	case errors.Is(err, errGroupTurnWaits):
		return "turn_waiting"
	case errors.Is(err, ErrMembershipUnproven):
		return "unproven"
	case errors.Is(err, ErrSourceNeedsResync):
		return "needs_resync"
	case errors.Is(err, ErrSourceGroupGone):
		return "group_gone"
	case errors.Is(err, ErrSourceSyncBusy):
		return "sync_busy"
	}
	return helper.Class(err)
}

// unansweredError marks a call of the session that got no answer the client could read as the server's. The client
// reports a read that failed on the connection, or timed out, as a plain error with nothing to tell it by
// (client.go, "request failed"), so the pass's session marks it at the call.
type unansweredError struct{ err error }

func (e *unansweredError) Error() string { return e.err.Error() }
func (e *unansweredError) Unwrap() error { return e.err }

// unanswered marks err when the server gave no answer: err carries no API error, and it is not the client's own
// verdict on an answer it did get (a protocol error) or on the call's arguments.
func unanswered(err error) error {
	var apiErr *client.APIError
	if err == nil || errors.As(err, &apiErr) || errors.Is(err, client.ErrProtocol) || errors.Is(err, client.ErrInvalidConfig) {
		return err
	}
	return &unansweredError{err: err}
}

// groupSession is the session a pass's group syncs and resyncs go through. It adds two things the client does not
// report:
//   - a call that got no answer is marked as one (unansweredError), so Failed ends the pass for it;
//   - the resyncs posted are counted. Only a try that reached the server with a post is the pass's one try.
type groupSession struct {
	membershipSession
	resyncPosts int
}

func (s *groupSession) Community(ctx context.Context, community id.ID) (client.Community, error) {
	out, err := s.membershipSession.Community(ctx, community)
	return out, unanswered(err)
}

func (s *groupSession) Channels(ctx context.Context, community id.ID) ([]client.Channel, error) {
	out, err := s.membershipSession.Channels(ctx, community)
	return out, unanswered(err)
}

func (s *groupSession) GroupInfo(ctx context.Context, group id.ID) (client.GroupInfo, error) {
	out, err := s.membershipSession.GroupInfo(ctx, group)
	return out, unanswered(err)
}

func (s *groupSession) GroupPage(ctx context.Context, group id.ID, kind string, from, limit uint64) (client.Page, error) {
	out, err := s.membershipSession.GroupPage(ctx, group, kind, from, limit)
	return out, unanswered(err)
}

func (s *groupSession) GroupTree(ctx context.Context, group id.ID) (client.GroupTree, error) {
	out, err := s.membershipSession.GroupTree(ctx, group)
	return out, unanswered(err)
}

func (s *groupSession) AdvanceCursor(ctx context.Context, group id.ID, sequence, epoch uint64) error {
	return unanswered(s.membershipSession.AdvanceCursor(ctx, group, sequence, epoch))
}

func (s *groupSession) Resync(ctx context.Context, group id.ID, commit, info []byte) (client.SequenceResult, error) {
	s.resyncPosts++
	out, err := s.membershipSession.Resync(ctx, group, commit, info)
	return out, unanswered(err)
}
