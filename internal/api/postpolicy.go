package api

import (
	"context"
	"errors"

	botaccess "github.com/dilla-chat/dilla/internal/bot/access"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// PostPolicy is the delivery service's ds.PostPolicy (web3.7 SB1, protocol/02 § Upload class): the
// host's two rules for an end-to-end encrypted upload into a community text group. Active member timeouts block every community text upload,
// including class-1 folds, before the class-1 shortcut. A class-0 upload (a post) also needs
// send_messages in the channel and waits out slow mode unless the user holds bypass_slowmode.
// Direct messages are unchecked. Every group kind takes only its classes of the wire-8 class table
// (ds.ClassAllowed): a call group takes plays and stops (classes 3 and 4) and call-state messages
// (class 6, through CheckCallStateTx), an assets group asset messages (class 5), each decided by
// Sounds.
type PostPolicy struct {
	Repo     store.Repository
	Resolver *Resolver
	// History is the [history] section: share_bytes_per_day bounds the class-2 uploads (Task 21).
	History HistoryLimits
	// Sounds decides the wire-8 classes 3 (a sound play), 4 (a sound stop) and 5 (an asset message)
	// once the class table admits them (soundgate.go); nil refuses all three, fail closed.
	Sounds SoundGate
}

// CheckHistoryTx is the delivery service's ds.HistoryEnvelopePolicy (Part C wave 4 Task 21,
// protocol/02 § Upload class): the rule for a class-2 upload, a history envelope, of size bytes by
// deviceID of userID into g at now. It runs in the upload's transaction, under the community and
// group fences. Only a text group of a live history-capable channel takes one, never from a bot or
// a member under a timeout (sharerGate, through liveHistoryClaim, the check the claim, done and the
// history blob run too); the uploader may answer the channel's requests (mayShare: participation
// in a DM or group DM, share_history in a community channel, ruling R76) and this device holds a
// live claim in the channel. The envelope then spends the claim's daily volume by its size, the
// bytes the instance stores (429 past history.share_bytes_per_day). It is never checked for
// send_messages nor slowed. Every refusal is 403, fail closed.
func (p PostPolicy) CheckHistoryTx(ctx context.Context, tx store.Repository, g store.GroupRow, userID, deviceID id.ID, size uint64, now int64) error {
	if g.Kind != GroupText {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	ch, err := tx.GetChannel(ctx, g.TargetID)
	if errors.Is(err, store.ErrNotFound) {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	if err != nil {
		return err
	}
	claim, err := liveHistoryClaim(ctx, tx, ch, userID, deviceID, now)
	if err != nil {
		return err
	}
	return spendHistoryBytes(ctx, tx, p.History, ch, userID, claim, size, now)
}

// CheckCallStateTx is the delivery service's ds.CallStatePolicy (wire 10, protocol/02 § Upload
// class): the rule for a class-6 upload, a call-state message, by deviceID of userID into g. The
// class table holds it to call groups, and Sounds decides it (a live call, not a Bot, nobody in a
// timeout in a community's call, the device's limit). Every refusal is 403 but the limit's 429, fail
// closed.
func (p PostPolicy) CheckCallStateTx(ctx context.Context, tx store.Repository, g store.GroupRow, userID, deviceID id.ID, _ int64) error {
	if !ds.ClassAllowed(g.Kind, ds.UploadClassCallState) || p.Sounds == nil {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	return p.Sounds.CheckCallState(ctx, tx, g, userID, deviceID)
}

// Check decides one upload of class by userID into g at now (unix seconds). It remains available
// to callers that are not accepting a message. DS upload paths call CheckTx while holding the
// community and group row fences.
//
// Every upload names its class: the route refuses the two-element legacy body web3.7 accepted
// (web3.8 S1). A group whose channel is gone is refused for every class (fail closed). The wait is
// read from the user's durable mark, which Upload raises on every accepted class-0 post, so a
// pruned post still holds it.
func (p PostPolicy) Check(ctx context.Context, g store.GroupRow, userID id.ID, class uint8, now int64) error {
	return p.check(ctx, p.Repo, p.Resolver, g, userID, class, now)
}

// CheckTx runs the upload policy against the caller's locked transaction. The
// channel permissions, bot eligibility and slowmode mark therefore describe the
// same serialized state that the accepted message updates.
func (p PostPolicy) CheckTx(ctx context.Context, tx store.Repository, g store.GroupRow, userID id.ID, class uint8, now int64) error {
	return p.check(ctx, tx, NewResolver(tx), g, userID, class, now)
}

func (p PostPolicy) check(ctx context.Context, repo store.Repository, resolver *Resolver, g store.GroupRow, userID id.ID, class uint8, now int64) error {
	// bot is the community's ready Bot: a managed Bot of another community, or one not ready, is refused below.
	bot := false
	if g.CommunityID == nil {
		bot, err := botaccess.IsBotUser(ctx, repo, userID)
		if err != nil {
			return err
		}
		if bot {
			return server.Errorf(server.CodeForbidden, "managed bots cannot post outside their community")
		}
	} else {
		binding, managed, err := botaccess.ForUserCommunity(ctx, repo, userID, *g.CommunityID)
		if err != nil {
			if errors.Is(err, botaccess.ErrIneligible) {
				return server.Errorf(server.CodeForbidden, "managed bot installation is not eligible for this community")
			}
			return err
		}
		if managed && (binding.State != store.BotInstallationReady || binding.CommunityID != *g.CommunityID) {
			return server.Errorf(server.CodeForbidden, "managed bot installation is not ready for sends")
		}
		bot = managed
	}
	// The class table (wire 8, plan rulings R2 and R3): any other class in a group of a given kind is
	// refused, so a class 0 to 2 into a call group is too, and class 5 outside an assets group.
	if !ds.ClassAllowed(g.Kind, class) {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	switch class {
	case ds.UploadClassCallState:
		// Only CheckCallStateTx decides a call-state message: its limit is per device, which this
		// rule is not told.
		return server.Errorf(server.CodeForbidden, "missing permission")
	case ds.UploadClassSoundPlay:
		if p.Sounds == nil {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
		undo, err := p.Sounds.CheckPlay(ctx, repo, g, userID)
		if err != nil {
			return err
		}
		// Only a stored play keeps the cooldown mark (ruling R12): the upload undoes it when its
		// transaction does not commit, and a check outside an upload stores nothing.
		if !ds.OnUploadRollback(ctx, undo) {
			undo()
		}
		return nil
	case ds.UploadClassSoundStop:
		if p.Sounds == nil {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
		return p.Sounds.CheckStop(ctx, repo, g, userID)
	case ds.UploadClassAsset:
		if p.Sounds == nil {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
		return p.Sounds.CheckAsset(ctx, repo, g, userID)
	}
	if g.Kind != GroupText || g.CommunityID == nil {
		return nil
	}
	ch, err := repo.GetChannel(ctx, g.TargetID)
	if errors.Is(err, store.ErrNotFound) {
		// Fail closed (SB1 fix round 1): a deleted channel's group that is still open takes no
		// upload of any class. The delivery service also refuses a closed group outright.
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	if err != nil {
		return err
	}
	if resolver == nil {
		resolver = NewResolver(repo)
	}
	if _, err := repo.GetMemberTimeout(ctx, *g.CommunityID, userID, now); err == nil {
		return server.Errorf(server.CodeForbidden, "member is timed out")
	} else if !errors.Is(err, store.ErrNotFound) {
		return err
	}
	bits, err := resolver.Resolve(ctx, userID, ch)
	if err != nil {
		return err
	}
	if class == 1 {
		return nil
	}
	// The releases channel (Task 16): only the community's ready Bot posts there, whatever anyone else's bits.
	// Classes 1 and 2 are untouched, so reactions, pins and history sharing still work.
	if class == 0 && isReleasesChannel(ch) && !bot {
		return server.Errorf(server.CodeForbidden, "only the Bot posts in the releases channel")
	}
	if !bits.Has(PermSendMessages) {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	if ch.SlowmodeSeconds == 0 || bits.Has(PermBypassSlowmode) {
		return nil
	}
	last, err := repo.LastClassZeroUploadAt(ctx, ch.ID, userID)
	if errors.Is(err, store.ErrNotFound) {
		return nil
	}
	if err != nil {
		return err
	}
	return slowmodeWait(ch.SlowmodeSeconds, last, now)
}
