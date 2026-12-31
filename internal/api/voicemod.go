package api

import (
	"context"
	"errors"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/fxamacker/cbor/v2"
	"github.com/livekit/protocol/livekit"

	botaccess "github.com/dilla-chat/dilla/internal/bot/access"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/sfu"
	"github.com/dilla-chat/dilla/internal/store"
)

// Voice moderation actions: voice_moderation_events.action, and the same numbers on the Bot's feed.
const (
	VoiceModMute       uint8 = 1
	VoiceModUnmute     uint8 = 2
	VoiceModDeafen     uint8 = 3
	VoiceModUndeafen   uint8 = 4
	VoiceModMove       uint8 = 5
	VoiceModDisconnect uint8 = 6
)

// Voice moderation flags of GET /v1/communities/{id}/voice-moderation.
const (
	voiceModFlagMuted    uint64 = 1
	voiceModFlagDeafened uint64 = 2
)

// VoiceModerationFeed is told when a community's voice moderation feed gained events (the Bot's
// feed hook). It runs after the commit and must not block.
type VoiceModerationFeed interface {
	VoiceModerationChanged(community id.ID)
}

// WithVoiceModerationFeed sets who is told of new voice moderation events and returns h. nil tells
// nobody.
func (h *Calls) WithVoiceModerationFeed(f VoiceModerationFeed) *Calls {
	h.voiceFeed = f
	return h
}

func (h *Calls) registerVoiceModeration(mux *server.Mux) {
	mux.Socket("GET /v1/communities/{id}/voice-moderation", http.HandlerFunc(h.voiceModerationList))
	mux.Socket("PUT /v1/communities/{id}/voice-moderation/{user_id}", http.HandlerFunc(h.voiceModerationPut))
	mux.Socket("POST /v1/channels/{id}/voice/{user_id}/move", http.HandlerFunc(h.voiceMove))
	mux.Socket("POST /v1/channels/{id}/voice/{user_id}/disconnect", http.HandlerFunc(h.voiceDisconnect))
}

// voiceModerationReq is PUT …/voice-moderation/{user_id}'s body: [muted, deafened], each 0 or 1.
type voiceModerationReq struct {
	_        struct{} `cbor:",toarray"`
	Muted    uint64
	Deafened uint64
}

// voiceModerationEntry is one element of the GET answer: [user_id, flags].
type voiceModerationEntry struct {
	_      struct{} `cbor:",toarray"`
	UserID id.ID
	Flags  uint64
}

// voiceModerationPut sets a member's server mute and deafen. It needs mute_members at community
// level (the role permission without channel overwrites, as moderate resolves it) and a role above
// the target's; nobody acts on the owner or on themselves. The flags follow the member into every
// channel, so no channel's allow grants the right. A channel's overwrites can only take it away:
// the request is refused while the target sits in a voice channel the actor can view and that
// denies the actor mute_members (channelDeniesMute). That is read last, once the body, the
// community-wide permission and the rank have passed, and never for a channel hidden from the
// actor, so the answer does not tell where the target is; a room that has to be read and that the
// SFU cannot list is 503 E_UNAVAILABLE (callUnlisted). Each flag that changed is one feed event
// and one audit_log row, in the transaction that writes the row; after the commit the target's live
// call grants are recomputed and pushed, and the community is nudged with op 54 so clients re-read
// the list. Moderator state never rides op 50 voice_state.
func (h *Calls) voiceModerationPut(w http.ResponseWriter, r *http.Request) {
	m, err := moderate(r, h.repo, PermMuteMembers)
	if err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	var req voiceModerationReq
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if req.Muted > 1 || req.Deafened > 1 {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "the body is [muted, deafened], each 0 or 1"))
		return
	}
	if _, err := h.repo.GetMember(r.Context(), m.community, m.target); err != nil {
		h.voiceModerationFail(w, r, notFound(err))
		return
	}
	if err := outranks(r.Context(), h.repo, m.snap, m.session.UserID, m.target, m.community); err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	if err := h.channelDeniesMute(r.Context(), m); err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	now := h.clk.Now().Unix()
	next := store.VoiceModerationRow{CommunityID: m.community, UserID: m.target, ByUser: m.session.UserID,
		Muted: req.Muted == 1, Deafened: req.Deafened == 1, Updated: now}
	changed := false
	if err := h.repo.Tx(r.Context(), func(tx store.Repository) error {
		changed = false
		if err := tx.LockCommunity(r.Context(), m.community); err != nil {
			return notFound(err)
		}
		if err := stillModerates(r.Context(), tx, m, PermMuteMembers); err != nil {
			return err
		}
		if _, err := tx.GetMember(r.Context(), m.community, m.target); err != nil {
			return notFound(err)
		}
		old, err := tx.GetVoiceModeration(r.Context(), m.community, m.target)
		if err != nil && !errors.Is(err, store.ErrNotFound) {
			return err
		}
		var actions []uint8
		if old.Muted != next.Muted {
			actions = append(actions, voiceModPick(next.Muted, VoiceModMute, VoiceModUnmute))
		}
		if old.Deafened != next.Deafened {
			actions = append(actions, voiceModPick(next.Deafened, VoiceModDeafen, VoiceModUndeafen))
		}
		if len(actions) == 0 {
			return nil
		}
		changed = true
		for _, action := range actions {
			if _, err := tx.PutVoiceModerationEvent(r.Context(), store.VoiceModerationEventRow{
				EventID: id.New(), CommunityID: m.community, Actor: m.session.UserID, Target: m.target,
				Action: action, At: now,
			}); err != nil {
				return err
			}
			if err := tx.Audit(r.Context(), store.AuditRow{
				Actor: &m.session.UserID, Action: voiceModAuditAction(action), Target: m.target.String(),
				Detail: m.community.String(), At: now,
			}); err != nil {
				return err
			}
		}
		return tx.PutVoiceModeration(r.Context(), next)
	}); err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	if changed {
		ctx := afterCommit(r)
		h.RequestSync(ctx, m.community, &m.target, nil)
		h.afkNotify.Changed(ctx, m.community)
		if h.voiceFeed != nil {
			h.voiceFeed.VoiceModerationChanged(m.community)
		}
	}
	w.WriteHeader(http.StatusNoContent)
}

// callUnlisted is what a mute, a move and a disconnect answer while the SFU cannot list the room of
// a live call they have to read: 503 E_UNAVAILABLE with the retry delay a busy call answers (lock).
// The SFU is a dependency that is down for a moment; nothing was decided, cut or recorded, so the
// same request can be sent again. The SFU's own error is neither answered nor logged, because it
// names the room and a room's name holds its call's id: the log line says only that it happened.
func (h *Calls) callUnlisted(ctx context.Context) error {
	h.log.WarnContext(ctx, "voice moderation: the SFU could not list a live call's room")
	return server.Unavailable(uint64(callLockWait/time.Millisecond), "the call cannot be read right now; retry shortly")
}

// channelDeniesMute is the one thing a channel's overwrites do to a server mute, a server deafen
// and their undo: take the right away. It answers 403 "missing permission" while m's target has a
// device in the live call of a voice channel that m's actor can view and whose resolved permissions
// (Snapshot.ResolveChannel, with that channel's overwrites) leave the actor no mute_members, and nil
// otherwise. The caller has established the community-wide permission and the rank before it, so:
//
//   - a channel's allow grants nothing. With the community-wide permission, a channel without
//     mute_members is one whose overwrites deny it;
//   - a channel the actor cannot view is never asked and its room is never listed, so the answer,
//     its timing included, is the same wherever a hidden channel may hold the target;
//   - the SFU is asked only about a channel that does deny the actor, with the reads voiceCut makes
//     (liveCallOf, voiceDevicesOf). A room that cannot be listed then is 503 E_UNAVAILABLE
//     (callUnlisted), so nothing is decided on a guess. Without an SFU nobody is in a call.
//
// It runs before the transaction and not again under the community lock: the SFU cannot be asked
// there, and a deny that commits in between only refuses what was allowed a moment earlier. The
// permission and the rank, which grant, are checked again under the lock (stillModerates).
func (h *Calls) channelDeniesMute(ctx context.Context, m moderation) error {
	if h.sfu == nil {
		return nil
	}
	channels, err := h.repo.ListChannels(ctx, m.community)
	if err != nil {
		return err
	}
	afk, err := afkPointerOf(ctx, h.repo, m.community)
	if err != nil {
		return err
	}
	for _, ch := range channels {
		if ch.Kind != ChannelVoice {
			continue
		}
		// The snapshot moderate loaded, with this channel's half of LoadSnapshot added: the community's half does not
		// change from channel to channel.
		snap := m.snap
		if snap.Overwrite, err = h.repo.ListOverwrites(ctx, ch.ID); err != nil {
			return err
		}
		snap.AFK = afk.ChannelID != nil && *afk.ChannelID == ch.ID
		bits := snap.ResolveChannel(m.session.UserID)
		if !bits.Has(PermViewChannel) || bits.Has(PermMuteMembers) {
			continue
		}
		row, live, err := h.liveCallOf(ctx, ch, nil)
		if err != nil {
			return err
		}
		if !live || row.Ended != nil {
			continue
		}
		devs, err := h.voiceDevicesOf(ctx, row.LivekitRoom, m.target)
		if err != nil {
			return err
		}
		if len(devs) > 0 {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
	}
	return nil
}

// voiceModerationList answers a community member [[user_id, flags]…] by user id: flags 1 muted,
// 2 deafened. A caller who is not a member gets the 404 an unknown community gets.
func (h *Calls) voiceModerationList(w http.ResponseWriter, r *http.Request) {
	cid, _, _, err := h.afkMember(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	rows, err := h.repo.ListVoiceModeration(r.Context(), cid)
	if err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	out := make([]voiceModerationEntry, 0, len(rows))
	for _, row := range rows {
		var flags uint64
		if row.Muted {
			flags |= voiceModFlagMuted
		}
		if row.Deafened {
			flags |= voiceModFlagDeafened
		}
		out = append(out, voiceModerationEntry{UserID: row.UserID, Flags: flags})
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.ErrorContext(r.Context(), "encode the voice moderation list", "community", cid, "err", err)
	}
}

// voiceModerationFail writes err as the client's refusal; anything that is not a *server.Error is
// logged (ids and the error only) and reaches the client as E_INTERNAL.
func (h *Calls) voiceModerationFail(w http.ResponseWriter, r *http.Request, err error) {
	var se *server.Error
	if !errors.As(err, &se) {
		h.log.ErrorContext(r.Context(), "voice moderation", "err", err)
	}
	server.WriteError(w, err)
}

func voiceModPick(b bool, yes, no uint8) uint8 {
	if b {
		return yes
	}
	return no
}

// voiceModAuditAction is the audit_log action of a voice moderation action.
func voiceModAuditAction(action uint8) string {
	switch action {
	case VoiceModMute:
		return "voice.mute"
	case VoiceModUnmute:
		return "voice.unmute"
	case VoiceModDeafen:
		return "voice.deafen"
	case VoiceModMove:
		return "voice.move"
	case VoiceModDisconnect:
		return "voice.disconnect"
	default:
		return "voice.undeafen"
	}
}

// voiceModerationOf is dev's user's server mute and deafen in the community of row's call: false and
// false for a DM's or group DM's call (no roles, out of scope) and for a member with no row. A read
// error is returned, so each caller's existing error path fails closed.
func (h *Calls) voiceModerationOf(ctx context.Context, row store.VoiceSessionRow, dev id.ID) (muted, deafened bool, err error) {
	ch, err := h.repo.GetChannel(ctx, row.ChannelID)
	if errors.Is(err, store.ErrNotFound) {
		return false, false, nil // a deleted channel's call is over; every gate refuses it anyway
	}
	if err != nil {
		return false, false, err
	}
	dv, err := h.repo.GetDevice(ctx, dev)
	if err != nil {
		return false, false, err
	}
	return voiceModerationIn(ctx, h.repo, ch, dv.UserID)
}

// voiceModerationIn is user's server mute and deafen in ch's community; false and false for a
// channel of no community (a DM) and for a member with no row.
func voiceModerationIn(ctx context.Context, repo store.Repository, ch store.ChannelRow, user id.ID) (muted, deafened bool, err error) {
	if ch.CommunityID == nil {
		return false, false, nil
	}
	vm, err := repo.GetVoiceModeration(ctx, *ch.CommunityID, user)
	if errors.Is(err, store.ErrNotFound) {
		return false, false, nil
	}
	if err != nil {
		return false, false, err
	}
	return vm.Muted, vm.Deafened, nil
}

// moderatedGrant is the publish grant of speak, video and screen under a server mute and deafen: a
// muted or deafened member loses the microphone and a share's audio (Jonas, 2026-12-02: "Mute screen
// audio too"), keeping the camera and the shared picture; a deafened one also loses the right to
// subscribe. Callers apply restrictBotCallGrant after it, so a muted Bot cannot publish either.
func moderatedGrant(speak, video, screen, muted, deafened bool) *livekit.ParticipantPermission {
	p := sfu.PublishGrant(speak && !muted && !deafened, video, screen)
	if muted || deafened {
		p.CanPublishSources = slices.DeleteFunc(p.CanPublishSources, func(s livekit.TrackSource) bool {
			return s == livekit.TrackSource_SCREEN_SHARE_AUDIO
		})
		p.CanPublish = len(p.CanPublishSources) > 0
	}
	p.CanSubscribe = !deafened
	return p
}

// voiceMove is POST /v1/channels/{id}/voice/{user_id}/move [to_channel_id]: a moderator moves a
// member's devices from {id}'s live call to another voice channel of the community. The server
// cannot add a device to an encrypted call, so, as for the AFK sweep's move, it cuts each device
// with pending afkPendingModMoved naming the destination, and the client joins it.
func (h *Calls) voiceMove(w http.ResponseWriter, r *http.Request) { h.voiceCut(w, r, true) }

// voiceDisconnect is POST /v1/channels/{id}/voice/{user_id}/disconnect []: a moderator cuts a
// member's devices from {id}'s live call with pending afkPendingModDisconnected. Nothing stops a
// rejoin, and a stored server mute or deafen applies to it as before.
func (h *Calls) voiceDisconnect(w http.ResponseWriter, r *http.Request) { h.voiceCut(w, r, false) }

// voiceCut is the move and the disconnect. Who may: move_members in {id} (and, for a move, in the
// destination) as ResolveChannel resolves it, with overwrites, and the rank rule of outranks; both
// are checked again under the community lock before anything is cut. The member's devices are the
// ones {id}'s live room lists (404 when none, 503 E_UNAVAILABLE while the SFU cannot list the room:
// callUnlisted). A move is refused 409 E_CALL_FULL when the
// destination's live call is full, and 403 when the member could not view or connect there. Each
// device is cut as moveAFK cuts one; when at least one cut lands, one feed event and one audit row
// are written and the Bot's feed is told. A refused removal is answered as an error.
func (h *Calls) voiceCut(w http.ResponseWriter, r *http.Request, move bool) {
	ctx := r.Context()
	s, err := enrolledSession(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	fromID, err := server.PathID(r, "id")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	target, err := server.PathID(r, "user_id")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	toID, err := decodeVoiceCut(w, r, move)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	from, err := h.voiceModChannel(ctx, s.UserID, fromID)
	if err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	cid := *from.CommunityID
	var to store.ChannelRow
	if move {
		if to, err = h.voiceModChannel(ctx, s.UserID, toID); err != nil {
			h.voiceModerationFail(w, r, err)
			return
		}
		if *to.CommunityID != cid || to.ID == from.ID {
			server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "the destination is another voice channel of the same community"))
			return
		}
	}
	m := moderation{session: s, community: cid, target: target}
	if m.snap, err = LoadSnapshot(ctx, h.repo, cid, s.UserID, nil); err != nil {
		h.voiceModerationFail(w, r, notFound(err))
		return
	}
	if _, err := h.repo.GetMember(ctx, cid, target); err != nil {
		h.voiceModerationFail(w, r, notFound(err))
		return
	}
	if err := outranks(ctx, h.repo, m.snap, s.UserID, target, cid); err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	row, live, err := h.liveCallOf(ctx, from, nil)
	if err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	if !live || row.Ended != nil || h.sfu == nil {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "the member is not in this channel's call"))
		return
	}
	devs, err := h.voiceDevicesOf(ctx, row.LivekitRoom, target)
	if err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	if len(devs) == 0 {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "the member is not in this channel's call"))
		return
	}
	checks := []id.ID{from.ID}
	if move {
		if err := h.voiceMoveAllowed(ctx, target, to, devs[0]); err != nil {
			h.voiceModerationFail(w, r, err)
			return
		}
		checks = append(checks, to.ID)
	}
	if err := h.repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockCommunity(ctx, cid); err != nil {
			return notFound(err)
		}
		return stillMoves(ctx, tx, m, checks)
	}); err != nil {
		h.voiceModerationFail(w, r, err)
		return
	}
	reason, dest, action := uint64(afkPendingModDisconnected), (*id.ID)(nil), VoiceModDisconnect
	if move {
		reason, dest, action = afkPendingModMoved, &to.ID, VoiceModMove
	}
	// A move into the built-in AFK channel is the sweep's move (R-AW1: that channel hosts no call):
	// the cut user is marked away as the sweep marks one, decided here, so an admission of theirs
	// after this point wins (R-AW7).
	intoAFK := move && h.isAFKChannel(ctx, to)
	decided := h.afkDecision()
	cut, cutErr := 0, error(nil)
	for _, dev := range devs {
		if err := h.cutForModerator(ctx, cid, target, row.LivekitRoom, dev, reason, dest); err != nil {
			h.log.ErrorContext(ctx, "a moderator's cut of a device failed", "device", dev, "room", row.LivekitRoom, "err", err)
			cutErr = err
			continue
		}
		cut++
	}
	if cut == 0 {
		server.WriteError(w, server.Errorf(server.CodeInternal, "the SFU did not remove the member"))
		return
	}
	now := h.clk.Now().Unix()
	detail := cid.String() + " " + from.ID.String()
	if move {
		detail += " " + to.ID.String()
	}
	// The cut has happened: the away mark, the feed nudge and the records follow even when the
	// caller has gone. The mark and the nudge come first, so a cut into AFK whose records fail
	// still marks the member away (final wave, task 6 minor).
	rctx := afterCommit(r)
	if intoAFK {
		h.sweepMarkAway(rctx, afkTracked{community: cid, channel: from.ID, user: target, room: row.LivekitRoom}, devs[0], decided)
	}
	if h.voiceFeed != nil {
		h.voiceFeed.VoiceModerationChanged(cid)
	}
	if err := h.repo.Tx(rctx, func(tx store.Repository) error {
		if err := tx.LockCommunity(rctx, cid); err != nil {
			return err
		}
		if _, err := tx.PutVoiceModerationEvent(rctx, store.VoiceModerationEventRow{
			EventID: id.New(), CommunityID: cid, Actor: s.UserID, Target: target, ChannelID: from.ID,
			ToChannelID: dest, Action: action, At: now,
		}); err != nil {
			return err
		}
		return tx.Audit(rctx, store.AuditRow{
			Actor: &s.UserID, Action: voiceModAuditAction(action), Target: target.String(), Detail: detail, At: now,
		})
	}); err != nil {
		h.log.ErrorContext(ctx, "recording a moderator's voice action failed after its cut landed",
			"community", cid, "actor", s.UserID, "target", target, "devices", devs, "action", action, "err", err)
		server.WriteError(w, err)
		return
	}
	if cutErr != nil {
		server.WriteError(w, server.Errorf(server.CodeInternal, "the SFU did not remove every device of the member"))
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// decodeVoiceCut reads a move's [to_channel_id] or a disconnect's [].
func decodeVoiceCut(w http.ResponseWriter, r *http.Request, move bool) (id.ID, error) {
	var body []cbor.RawMessage
	if err := server.DecodeBody(w, r, maxCBORBody, &body); err != nil {
		return id.ID{}, err
	}
	if !move {
		if len(body) != 0 {
			return id.ID{}, server.Errorf(server.CodeInvalidRequest, "the body is []")
		}
		return id.ID{}, nil
	}
	var to id.ID
	if len(body) != 1 || cborx.Unmarshal(body[0], &to) != nil {
		return id.ID{}, server.Errorf(server.CodeInvalidRequest, "the body is [to_channel_id]")
	}
	return to, nil
}

// voiceModChannel is a channel the actor moves members in: one they can see (404 otherwise, as for
// an unknown one), a community voice channel (400 otherwise), where they hold move_members by
// ResolveChannel (403 otherwise).
func (h *Calls) voiceModChannel(ctx context.Context, actor, chID id.ID) (store.ChannelRow, error) {
	ch, err := h.repo.GetChannel(ctx, chID)
	if err != nil {
		return ch, notFound(err)
	}
	bits, err := h.res.Resolve(ctx, actor, ch)
	if err != nil {
		return ch, err
	}
	if !bits.Has(PermViewChannel) {
		return ch, server.Errorf(server.CodeNotFound, "no such object")
	}
	if ch.CommunityID == nil || ch.Kind != ChannelVoice {
		return ch, server.Errorf(server.CodeInvalidRequest, "this is not a community voice channel")
	}
	if !bits.Has(PermMoveMembers) {
		return ch, server.Errorf(server.CodeForbidden, "missing permission")
	}
	return ch, nil
}

// voiceDevicesOf is user's devices among room's participants (the base identity before "#"), each
// once, in the room's order. A room the SFU cannot list is callUnlisted's 503, and a device read
// that fails is returned, so nobody is muted or cut on a guess.
func (h *Calls) voiceDevicesOf(ctx context.Context, room string, user id.ID) ([]id.ID, error) {
	listCtx, cancel := sfuCtx(ctx)
	parts, err := h.sfu.Participants(listCtx, room)
	cancel()
	if err != nil {
		return nil, h.callUnlisted(ctx)
	}
	var out []id.ID
	for _, p := range parts {
		base, _, _ := strings.Cut(p.GetIdentity(), "#")
		dev, err := id.Parse(base)
		if err != nil || slices.Contains(out, dev) {
			continue
		}
		dv, err := h.repo.GetDevice(ctx, dev)
		if errors.Is(err, store.ErrNotFound) {
			continue
		}
		if err != nil {
			return nil, err
		}
		if dv.UserID == user {
			out = append(out, dev)
		}
	}
	return out, nil
}

// voiceMoveAllowed refuses a move the member could not follow: 409 E_BOT_NOT_MOVABLE for a managed
// Bot (R21: its runtime does not follow moved_to, so a move would only disconnect it; disconnect
// and mute stay open to moderators), 403 when they could not view or connect in to (the built-in
// AFK channel's grant counts), and 409 E_CALL_FULL when to's live call is full for dev. A user
// read that fails is returned, so nothing is cut on a guess.
func (h *Calls) voiceMoveAllowed(ctx context.Context, user id.ID, to store.ChannelRow, dev id.ID) error {
	bot, err := botaccess.IsBotUser(ctx, h.repo, user)
	if err != nil {
		return err
	}
	if bot {
		return server.Errorf(server.CodeBotNotMovable, "the managed Bot cannot be moved; disconnect it instead")
	}
	bits, err := h.res.Resolve(ctx, user, to)
	if err != nil {
		return err
	}
	if !bits.Has(PermViewChannel) || !bits.Has(PermConnect) {
		return server.Errorf(server.CodeForbidden, "the member cannot connect to the destination")
	}
	row, live, err := h.liveCallOf(ctx, to, nil)
	if err != nil {
		return err
	}
	if live && row.Ended == nil {
		fullCtx, cancel := sfuCtx(ctx)
		full := h.callFull(fullCtx, row.LivekitRoom, dev)
		cancel()
		if full {
			return server.Errorf(server.CodeCallFull, "the call is full")
		}
	}
	return nil
}

// stillMoves repeats voiceCut's checks inside tx, which holds the community row lock: the actor is
// still a member who holds move_members in each of channels, each still a voice channel of the
// community, and still outranks a target who is still a member.
func stillMoves(ctx context.Context, tx store.Repository, m moderation, channels []id.ID) error {
	if _, err := tx.GetMember(ctx, m.community, m.session.UserID); err != nil {
		return notFound(err)
	}
	if _, err := tx.GetMember(ctx, m.community, m.target); err != nil {
		return notFound(err)
	}
	for _, chID := range channels {
		ch, err := tx.GetChannel(ctx, chID)
		if err != nil {
			return notFound(err)
		}
		if ch.CommunityID == nil || *ch.CommunityID != m.community || ch.Kind != ChannelVoice {
			return server.Errorf(server.CodeNotFound, "no such object")
		}
		snap, err := LoadSnapshot(ctx, tx, m.community, m.session.UserID, &chID)
		if err != nil {
			return notFound(err)
		}
		if !snap.ResolveChannel(m.session.UserID).Has(PermMoveMembers) {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
	}
	snap, err := LoadSnapshot(ctx, tx, m.community, m.session.UserID, nil)
	if err != nil {
		return notFound(err)
	}
	return outranks(ctx, tx, snap, m.session.UserID, m.target, m.community)
}

// cutForModerator cuts dev from room as the AFK sweep cuts one (cutWithPending: the reason, with
// dest for a move, before the removal, put back if the removal fails), then tells the user's live
// connections (op 54).
func (h *Calls) cutForModerator(ctx context.Context, cid, user id.ID, room string, dev id.ID, reason uint64, dest *id.ID) error {
	if _, err := h.cutWithPending(ctx, room, dev, reason, dest, "", nil); err != nil {
		return err
	}
	h.afkNotify.ChangedTo(context.WithoutCancel(ctx), cid, []id.ID{user})
	return nil
}

// cutSinceMint reports whether a moderator moved or disconnected dev (afkPendingModMoved, afkPendingModDisconnected)
// after its latest admission to room: the token minted for that room, or a join or resume the /rtc gate let through
// with it. Such a token admits the device to that call no more, also as a resume, so that a client's own retry does not
// bring it back; a resume after the cut is refused, so none is recorded, and however many came before it the newest is
// kept. A token minted after the cut admits it: the person may come back by choosing to. The other reasons are not
// looked at: a takeover is also set on idle devices of the same person, and the AFK sweep's cut is the device's own. A
// device with no admission remembered (the members could not be read at its mint) is let in, as before.
func (h *Calls) cutSinceMint(room string, dev id.ID) bool {
	h.afkMu.Lock()
	p, ok := h.afkPending[dev]
	h.afkMu.Unlock()
	if !ok || !isModeratorCut(p.reason) || h.clk.Since(p.at) >= afkPendingTTL {
		return false
	}
	a, ok := h.latestAdmission(room, dev)
	return ok && p.at.After(a.at)
}

// isModeratorCut reports whether reason is a moderator's move or disconnect.
func isModeratorCut(reason uint64) bool {
	return reason == afkPendingModMoved || reason == afkPendingModDisconnected
}
