package service

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"net/http"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

// errSendGroupLeft is a group that the Bot is not in now. Nothing was posted, so the same attempt can be made
// again once it is back; one that was sealed before is then resolved, and a successor sent if it was closed.
var errSendGroupLeft = errors.New("the bot is not in the send's group")

var ErrSendTerminal = errors.New("bot send attempt is already accepted or unknown")

// ErrSendNotPrepared is a terminal resolve-only result: native cannot replay
// ciphertext for this exact immutable input. It is never a reason to upload a
// replacement or fabricate a receipt; the caller may discard its notification.
var ErrSendNotPrepared = errors.New("bot send has no recoverable prepared ciphertext")

// sendRefusedError marks a definitive resolve refusal after receipt lookup has
// proved this exact attempt has no receipt. Recovery cannot upload a substitute.
type sendRefusedError struct{ cause error }

func (e sendRefusedError) Error() string        { return "bot prepared send resolution refused" }
func (e sendRefusedError) Unwrap() error        { return e.cause }
func (e sendRefusedError) Is(target error) bool { return target == ErrSendTerminal }
func (e sendRefusedError) FailureClass() string { return "send_terminal" }

type sendNotPreparedError struct{ cause error }

func (e sendNotPreparedError) Error() string        { return ErrSendNotPrepared.Error() }
func (e sendNotPreparedError) Unwrap() error        { return e.cause }
func (e sendNotPreparedError) Is(target error) bool { return target == ErrSendNotPrepared }
func (e sendNotPreparedError) FailureClass() string { return "send_not_prepared" }

// SendNative is the bounded native-state and crypto boundary consumed by the
// coordinator. Production passes native.Client; runtime integration tests can
// supply a deterministic fake while exercising the coordinator itself.
type SendNative interface {
	Binding() native.Binding
	InspectGroup(context.Context, id.ID) (native.GroupInfo, error)
	PrepareSend(context.Context, id.ID, id.ID, id.ID, []byte, uint64, uint64) (native.PreparedSend, error)
	ConfirmSendReceipt(context.Context, id.ID, []byte) error
	WaitingSends(context.Context, *id.ID) ([]native.WaitingSend, error)
}

type sendNative = SendNative

// SendAuthority supplies live instance identity and generation.
type SendAuthority interface {
	DiscoverObserved(context.Context) (client.Discovery, client.ResponseObservation, error)
}

type sendAuthority = SendAuthority

// SendSession is the live managed-bot transport used by SendCoordinator.
// Keeping it structural lets runtime assembly tests exercise the real
// coordinator with a controlled network boundary.
type SendSession interface {
	PostBotMessage(context.Context, id.ID, id.ID, client.BotMessageUpload) (protocol.SendReceipt, error)
	BotMessageReceipt(context.Context, id.ID, id.ID, id.ID, id.ID) (protocol.SendReceipt, error)
	ResolveBotMessage(context.Context, id.ID, id.ID, client.BotMessageResolution) (protocol.SendReceipt, error)
}

type sendSession = SendSession

// SendCoordinator serializes one bot send against the identity binding and the
// server generation advertised by discovery. Calls with the same input are
// safe to resume after restart because native PrepareSend returns its durable
// ciphertext unchanged.
type SendCoordinator struct {
	native    sendNative
	authority sendAuthority
	binding   native.Binding
	// settleWait and settlePoll override sendSettleWait and sendSettlePoll (tests).
	settleWait, settlePoll time.Duration
	// noSettle makes a busy group fail the send at once with ErrGroupBusy instead of waiting (WithoutSettleWait).
	noSettle bool
}

// WithoutSettleWait returns a copy of s whose sends do not wait for a busy group: the first busy refusal (helper
// status 6) fails the send with ErrGroupBusy, and so does a settling of this same send that is under way. Nothing is
// sealed or posted by this call then and the helper keeps nothing of it (prepareSettled), so the caller repeats the same
// send later. A left post that keeps the group busy is settled by the next maintenance tick (wantLeft). The Bot's welcome
// on a live join uses it so that it never holds the feed worker, and so do its release posts; every other caller keeps
// the sendSettleWait wait. s itself is unchanged.
func (s *SendCoordinator) WithoutSettleWait() *SendCoordinator {
	c := *s
	c.noSettle = true
	return &c
}

const (
	// helperStatusBusy is the frozen protocol 10 helper status 6: a transient refusal, never a verdict on the attempt.
	// For a send it comes from the core's pending group (a proposal, an unmerged commit or an earlier message not yet
	// resolved), a store lock held elsewhere, or a transfer still running; each clears by itself. A permanent refusal
	// is status 4 (conflict) or 5 and fails at once.
	helperStatusBusy = 6
	// sendSettleWait and sendSettlePoll bound how long a send waits for its group to settle, when the context sets no
	// earlier end. They are the role panel's join wait and poll.
	sendSettleWait = 45 * time.Second
	sendSettlePoll = time.Second
)

// sendGroup inspects the send's group and checks that the Bot may post into it.
func (s *SendCoordinator) sendGroup(ctx context.Context, in SendInput) (native.GroupInfo, error) {
	group, err := s.native.InspectGroup(ctx, in.GroupID)
	if err != nil {
		return native.GroupInfo{}, err
	}
	if group.ID == in.GroupID && group.State != 2 {
		return native.GroupInfo{}, errSendGroupLeft
	}
	if group.ID != in.GroupID || group.Community == nil || *group.Community != s.binding.Community || group.Epoch > math.MaxInt64 {
		return native.GroupInfo{}, errors.New("native send group does not match identity binding")
	}
	// Bot v2 Task 17: the Bot posts only into a marked Bot channel's group. The gate sits here, below every feature and
	// the webhook post, so no caller can bypass it.
	if err := s.requireBotChannelGroup(group); err != nil {
		logRefusal(ctx, "send", group.Target, err)
		return native.GroupInfo{}, err
	}
	return group, nil
}

// prepareSettled is PrepareSend that waits while the helper answers busy. The refusal happens before anything is
// sealed or posted and the helper keeps nothing of the attempt, so the same call is safe to repeat; the group's own feed
// clears the cause. The wait ends with the context, or after settleWait, with the last busy refusal. waited reports that
// the group was busy at least once, so its epoch may have moved since it was inspected. A coordinator from
// WithoutSettleWait does not wait: the first busy refusal returns at once, wrapped in ErrGroupBusy, without a question to
// the server. What makes the group busy may be a post that nobody asks about any more: a send that waits settles that one
// first (settleLeft), one that does not leaves it to the next maintenance tick (wantLeft).
func (s *SendCoordinator) prepareSettled(ctx context.Context, session sendSession, in SendInput) (prepared native.PreparedSend, waited bool, err error) {
	wait, poll := s.settleWait, s.settlePoll
	if wait <= 0 {
		wait = sendSettleWait
	}
	if poll <= 0 {
		poll = sendSettlePoll
	}
	var deadline time.Time
	for sends := 1; ; sends++ {
		prepared, err = s.native.PrepareSend(ctx, in.OperationID, in.AttemptID, in.GroupID, in.RequestBody, in.OriginalNow, in.ExpectedGeneration)
		var status *helper.StatusError
		if err == nil || !errors.As(err, &status) || status.Status != helperStatusBusy {
			if sends > 1 {
				slog.InfoContext(ctx, "bot send group settled", "sends", sends, "ok", err == nil)
			}
			return prepared, sends > 1, err
		}
		if s.noSettle {
			s.wantLeft(ctx, in.GroupID)
			slog.InfoContext(ctx, "bot send group busy")
			return native.PreparedSend{}, false, fmt.Errorf("%w: %w", ErrGroupBusy, err)
		}
		if s.settleLeft(ctx, session, in.GroupID) {
			continue
		}
		if deadline.IsZero() {
			deadline = time.Now().Add(wait)
			slog.InfoContext(ctx, "bot send waits for its group to settle")
		}
		if !time.Now().Add(poll).Before(deadline) {
			slog.InfoContext(ctx, "bot send group did not settle", "sends", sends)
			return native.PreparedSend{}, true, err
		}
		timer := time.NewTimer(poll)
		select {
		case <-timer.C:
		case <-ctx.Done():
			timer.Stop()
			return native.PreparedSend{}, true, ctx.Err()
		}
	}
}

type SendInput struct {
	OperationID, AttemptID id.ID
	PredecessorAttemptID   *id.ID
	GroupID                id.ID
	RequestBody            []byte
	OriginalNow            uint64
	ExpectedGeneration     uint64
}

func NewSendCoordinator(n *native.Client, authority *client.Client) (*SendCoordinator, error) {
	if n == nil || authority == nil {
		return nil, errors.New("missing send dependency")
	}
	return newSendCoordinator(n, authority)
}

// NewSendCoordinatorWithAdapters is the shared construction path for the
// daemon and tests that provide controlled native/network boundaries.
func NewSendCoordinatorWithAdapters(n SendNative, authority SendAuthority) (*SendCoordinator, error) {
	return newSendCoordinator(n, authority)
}

func newSendCoordinator(n sendNative, authority sendAuthority) (*SendCoordinator, error) {
	if n == nil || authority == nil {
		return nil, errors.New("missing send dependency")
	}
	b := n.Binding()
	if b.Instance.IsZero() || b.Community.IsZero() || b.Installation.IsZero() {
		return nil, errors.New("invalid native send binding")
	}
	return &SendCoordinator{native: n, authority: authority, binding: b}, nil
}

// Send prepares one immutable attempt, then either posts its exact ciphertext
// or recovers the same attempt by receipt lookup and resolution. It never
// creates a replacement attempt automatically.
func (s *SendCoordinator) Send(ctx context.Context, session *client.Session, in SendInput) (protocol.SendReceipt, error) {
	if session == nil {
		return protocol.SendReceipt{}, errors.New("missing send session")
	}
	return s.send(ctx, session, in)
}

// SendAuthorized resumes the same durable send attempt as Send, while checking
// caller supplied authorization after receipt recovery and before any new
// ciphertext is prepared or uploaded.
func (s *SendCoordinator) SendAuthorized(ctx context.Context, session SendSession, in SendInput, preflight func(context.Context) error) (protocol.SendReceipt, error) {
	if session == nil || preflight == nil {
		return protocol.SendReceipt{}, errors.New("missing authorized send prerequisite")
	}
	return s.sendWithPreflight(ctx, session, in, preflight)
}

// ResolvePrepared settles an ordinary-group attempt after its caller loses
// authority. It recovers an existing receipt first, otherwise reconstructs the
// same durable ciphertext and asks the server to close or resolve that attempt.
// It never calls PostBotMessage and never creates a replacement send identity.
//
// Its PrepareSend replay does not wait (it must not hold a lost-authority notification). The core's "pending group"
// refusals (proposals, an unmerged commit, a message in flight) come from the encrypt step, which a replay of an
// already sealed attempt never reaches; if one did arrive it is status 6 (busy), a retryable failure, and no longer
// the terminal ErrSendNotPrepared that a status-4 conflict maps to. That is correct: a pending group says nothing
// about whether the ciphertext can be rebuilt, so the caller must keep the attempt and try again.
func (s *SendCoordinator) ResolvePrepared(ctx context.Context, session SendSession, in SendInput) (protocol.SendReceipt, error) {
	return s.sendAttempt(ctx, session, in, nil, true)
}

func (s *SendCoordinator) send(ctx context.Context, session sendSession, in SendInput) (protocol.SendReceipt, error) {
	return s.sendWithPreflight(ctx, session, in, nil)
}

// sendWithPreflight checks authorization after looking up a durable receipt.
// A receipt already accepted by the server remains authoritative and is
// confirmed unchanged; an attempt with no receipt must pass preflight before
// any native preparation or network send can occur.
func (s *SendCoordinator) sendWithPreflight(ctx context.Context, session sendSession, in SendInput, preflight func(context.Context) error) (protocol.SendReceipt, error) {
	return s.sendAttempt(ctx, session, in, preflight, false)
}

func (s *SendCoordinator) sendAttempt(ctx context.Context, session sendSession, in SendInput, preflight func(context.Context) error, resolveOnly bool) (protocol.SendReceipt, error) {
	release, err := s.holdSend(ctx, in)
	if err != nil {
		return protocol.SendReceipt{}, err
	}
	receipt, err := s.attemptSend(ctx, session, in, preflight, resolveOnly)
	if client.IsDeferred(err) {
		// The server asked for patience and the caller makes the same send again.
		time.AfterFunc(deferredSendHold, release)
	} else {
		release()
	}
	return receipt, err
}

// holdSend holds the send against being settled. If it is being settled right now, holdSend waits for the end of that
// within the send's own time, or answers busy at once for a send that must not wait: the receipt lookup then finds the
// outcome. A send that waits here holds nothing itself, so two sends cannot wait for each other.
func (s *SendCoordinator) holdSend(ctx context.Context, in SendInput) (release func(), err error) {
	for {
		release, claimed := sendsHeld.hold(in.OperationID, in.AttemptID)
		if claimed == nil {
			return release, nil
		}
		if s.noSettle {
			slog.InfoContext(ctx, "bot send is being settled")
			return nil, ErrGroupBusy
		}
		select {
		case <-claimed:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

func (s *SendCoordinator) attemptSend(ctx context.Context, session sendSession, in SendInput, preflight func(context.Context) error, resolveOnly bool) (protocol.SendReceipt, error) {
	if s == nil || session == nil || in.OperationID.IsZero() || in.AttemptID.IsZero() || in.GroupID.IsZero() || in.ExpectedGeneration == 0 || in.ExpectedGeneration > math.MaxInt64 || in.OriginalNow > math.MaxInt64 || len(in.RequestBody) == 0 || in.PredecessorAttemptID != nil && in.PredecessorAttemptID.IsZero() {
		return protocol.SendReceipt{}, errors.New("invalid send input")
	}
	if err := ctx.Err(); err != nil {
		return protocol.SendReceipt{}, err
	}
	discovery, _, err := s.authority.DiscoverObserved(ctx)
	if err != nil {
		return protocol.SendReceipt{}, err
	}
	if discovery.InstanceID != s.binding.Instance || discovery.Generation == 0 || discovery.Generation > math.MaxInt64 {
		return protocol.SendReceipt{}, client.ErrInstanceChanged
	}
	// A durable server receipt is authoritative even if the local helper has
	// already sealed its outbox entry and no longer permits PrepareSend.
	receipt, lookupErr := session.BotMessageReceipt(ctx, s.binding.Community, in.OperationID, in.AttemptID, in.GroupID)
	if lookupErr == nil {
		if !receiptMatchesInput(receipt, s.binding.Community, in) {
			return protocol.SendReceipt{}, client.ErrProtocol
		}
		body, encodeErr := protocol.EncodeReceipt(receipt)
		if encodeErr != nil {
			return protocol.SendReceipt{}, encodeErr
		}
		if err = s.native.ConfirmSendReceipt(ctx, in.OperationID, body); err != nil {
			return protocol.SendReceipt{}, err
		}
		if receipt.Outcome == protocol.ReceiptUnknownAfterRestore {
			return receipt, ErrSendTerminal
		}
		return receipt, nil
	}
	if !errors.Is(lookupErr, client.ErrBotSendReceiptNotFound) {
		return protocol.SendReceipt{}, lookupErr
	}
	if resolveOnly {
		// PrepareSend replays the original immutable native attempt. No active
		// group or posting permission is needed to recover or close old ciphertext.
		prepared, err := s.native.PrepareSend(ctx, in.OperationID, in.AttemptID, in.GroupID, in.RequestBody, in.OriginalNow, in.ExpectedGeneration)
		if err != nil {
			var status *helper.StatusError
			// Exact ready ciphertext replays before native's active-group gate. A
			// permanent conflict/not-found here cannot reconstruct this attempt; keep
			// unknown, transport and deadline failures retryable instead.
			if errors.As(err, &status) && (status.Status == 4 || status.Status == 7) {
				return protocol.SendReceipt{}, sendNotPreparedError{cause: err}
			}
			return protocol.SendReceipt{}, err
		}
		upload, resolution, err := preparedSendArtifacts(in, prepared)
		if err != nil {
			return protocol.SendReceipt{}, err
		}
		receipt, err := session.ResolveBotMessage(ctx, s.binding.Community, in.OperationID, resolution)
		if err != nil {
			var refusal *client.APIError
			if errors.As(err, &refusal) && refusal.Outcome == client.OutcomeDefinitive &&
				(refusal.Status == http.StatusNotFound || refusal.Status == http.StatusForbidden || refusal.Code == "E_LEAF_NOT_CURRENT") {
				return protocol.SendReceipt{}, sendRefusedError{cause: err}
			}
			return protocol.SendReceipt{}, err
		}
		return s.confirm(ctx, in.OperationID, receipt, upload, resolution)
	}
	if preflight != nil {
		if err := preflight(ctx); err != nil {
			return protocol.SendReceipt{}, err
		}
	}
	group, err := s.sendGroup(ctx, in)
	if err != nil {
		return protocol.SendReceipt{}, err
	}
	if in.PredecessorAttemptID != nil {
		previous, lookupErr := session.BotMessageReceipt(ctx, s.binding.Community, in.OperationID, *in.PredecessorAttemptID, in.GroupID)
		if lookupErr != nil {
			return protocol.SendReceipt{}, lookupErr
		}
		if previous.AttemptID != *in.PredecessorAttemptID || previous.OperationID != in.OperationID || previous.Outcome != protocol.ReceiptClosedNotAccepted || protocol.ValidateReceiptContext(previous, s.binding.Community, in.GroupID) != nil {
			return protocol.SendReceipt{}, ErrSendTerminal
		}
		previousBody, encodeErr := protocol.EncodeReceipt(previous)
		if encodeErr != nil {
			return protocol.SendReceipt{}, encodeErr
		}
		if err = s.native.ConfirmSendReceipt(ctx, in.OperationID, previousBody); err != nil {
			return protocol.SendReceipt{}, err
		}
	}

	prepared, waited, err := s.prepareSettled(ctx, session, in)
	if err != nil {
		return protocol.SendReceipt{}, err
	}
	if waited {
		// A pending proposal or commit clears by moving the group to a new epoch, so the attempt just sealed at the
		// group's current epoch. Inspect the group again: compared with the epoch read before the wait, this fresh
		// attempt would look like a crash recovery and be closed unsent. A replay of older ciphertext still differs
		// from the current epoch and still resolves.
		if group, err = s.sendGroup(ctx, in); err != nil {
			return protocol.SendReceipt{}, err
		}
	}
	upload, resolution, err := preparedSendArtifacts(in, prepared)
	if err != nil {
		return protocol.SendReceipt{}, err
	}

	// A retry after a crash first checks whether the previous process completed
	// the POST and lost its response.
	if discovery.Generation != in.ExpectedGeneration || prepared.Epoch != group.Epoch {
		receipt, err = session.ResolveBotMessage(ctx, s.binding.Community, in.OperationID, resolution)
		if err != nil {
			return protocol.SendReceipt{}, err
		}
		return s.confirm(ctx, in.OperationID, receipt, upload, resolution)
	}
	// Preparation may take substantial time. Recheck authorization at the last
	// local boundary before a fresh upload, including attempts whose ciphertext
	// was prepared by an earlier process and resumed here.
	if preflight != nil {
		if err := preflight(ctx); err != nil {
			return protocol.SendReceipt{}, err
		}
	}

	receipt, postErr := session.PostBotMessage(ctx, s.binding.Community, in.GroupID, upload)
	if postErr == nil {
		return s.confirm(ctx, in.OperationID, receipt, upload, resolution)
	}
	// A definitive rate refusal never entered the upload handler. Keep the
	// prepared attempt pending; receipt resolution would close an unsent attempt.
	if client.IsDeferred(postErr) {
		return protocol.SendReceipt{}, postErr
	}
	// A lost or malformed HTTP result is not evidence of refusal. Recheck the
	// exact attempt, then let the server close/resolve that same ciphertext.
	receipt, lookupErr = session.BotMessageReceipt(ctx, s.binding.Community, in.OperationID, in.AttemptID, in.GroupID)
	if lookupErr == nil {
		return s.confirm(ctx, in.OperationID, receipt, upload, resolution)
	}
	if !errors.Is(lookupErr, client.ErrBotSendReceiptNotFound) {
		return protocol.SendReceipt{}, errors.Join(postErr, lookupErr)
	}
	receipt, err = session.ResolveBotMessage(ctx, s.binding.Community, in.OperationID, resolution)
	if err != nil {
		return protocol.SendReceipt{}, errors.Join(postErr, err)
	}
	return s.confirm(ctx, in.OperationID, receipt, upload, resolution)
}

func preparedSendArtifacts(in SendInput, prepared native.PreparedSend) (client.BotMessageUpload, client.BotMessageResolution, error) {
	if len(prepared.Ciphertext) == 0 || prepared.Epoch > math.MaxInt64 || prepared.Class > 1 {
		return client.BotMessageUpload{}, client.BotMessageResolution{}, errors.New("native helper returned invalid prepared send")
	}
	predecessor := cloneID(in.PredecessorAttemptID)
	upload := client.BotMessageUpload{OperationID: in.OperationID, AttemptID: in.AttemptID, PredecessorAttemptID: predecessor, ExpectedGeneration: in.ExpectedGeneration, Epoch: prepared.Epoch, PrivateMessage: append([]byte(nil), prepared.Ciphertext...), Class: prepared.Class}
	resolution := client.BotMessageResolution{AttemptID: in.AttemptID, PredecessorAttemptID: cloneID(predecessor), GroupID: in.GroupID, ExpectedGeneration: in.ExpectedGeneration, Epoch: prepared.Epoch, Class: prepared.Class, CiphertextSHA256: sha256.Sum256(prepared.Ciphertext)}
	return upload, resolution, nil
}

func receiptMatchesInput(receipt protocol.SendReceipt, community id.ID, in SendInput) bool {
	if receipt.OperationID != in.OperationID || receipt.AttemptID != in.AttemptID || receipt.ExpectedGeneration != in.ExpectedGeneration || protocol.ValidateReceiptContext(receipt, community, in.GroupID) != nil {
		return false
	}
	if receipt.PredecessorAttemptID == nil {
		return in.PredecessorAttemptID == nil
	}
	return in.PredecessorAttemptID != nil && *receipt.PredecessorAttemptID == *in.PredecessorAttemptID
}

func (s *SendCoordinator) confirm(ctx context.Context, operation id.ID, receipt protocol.SendReceipt, upload client.BotMessageUpload, resolution client.BotMessageResolution) (protocol.SendReceipt, error) {
	if receipt.OperationID != upload.OperationID || receipt.AttemptID != upload.AttemptID || receipt.PredecessorAttemptID != nil && (upload.PredecessorAttemptID == nil || *receipt.PredecessorAttemptID != *upload.PredecessorAttemptID) || receipt.PredecessorAttemptID == nil && upload.PredecessorAttemptID != nil || receipt.ExpectedGeneration != upload.ExpectedGeneration || receipt.Epoch != upload.Epoch || receipt.Class != upload.Class || !equalHash(receipt.CiphertextHash, resolution.CiphertextSHA256) || protocol.ValidateReceiptContext(receipt, s.binding.Community, resolution.GroupID) != nil {
		return protocol.SendReceipt{}, client.ErrProtocol
	}
	if receipt.Outcome == protocol.ReceiptAccepted || receipt.Outcome == protocol.ReceiptUnknownAfterRestore {
		body, err := protocol.EncodeReceipt(receipt)
		if err != nil {
			return protocol.SendReceipt{}, err
		}
		if err = s.native.ConfirmSendReceipt(ctx, operation, body); err != nil {
			return protocol.SendReceipt{}, err
		}
		if receipt.Outcome == protocol.ReceiptUnknownAfterRestore {
			return receipt, ErrSendTerminal
		}
		return receipt, nil
	}
	if receipt.Outcome != protocol.ReceiptClosedNotAccepted {
		return protocol.SendReceipt{}, client.ErrProtocol
	}
	body, err := protocol.EncodeReceipt(receipt)
	if err != nil {
		return protocol.SendReceipt{}, err
	}
	if err = s.native.ConfirmSendReceipt(ctx, operation, body); err != nil {
		return protocol.SendReceipt{}, err
	}
	return receipt, nil
}

func cloneID(v *id.ID) *id.ID {
	if v == nil {
		return nil
	}
	x := *v
	return &x
}

func equalHash(got []byte, want [32]byte) bool {
	if len(got) != len(want) {
		return false
	}
	for i := range want {
		if got[i] != want[i] {
			return false
		}
	}
	return true
}

// requireBotChannelGroup refuses a group that is not a text channel group (kind 0) of a marked Bot channel of the
// community's registered marks (SetPostGate); with none registered it refuses everything (fix round 2, M1).
func (s *SendCoordinator) requireBotChannelGroup(group native.GroupInfo) error {
	if _, gated := postGates.Load(s.binding.Community); !gated && ungatedForTests {
		return nil
	}
	if group.Kind != 0 {
		return &NeedsBotChannelError{}
	}
	return CheckBotChannel(s.binding.Community, group.Target)
}
