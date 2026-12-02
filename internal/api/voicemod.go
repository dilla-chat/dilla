package api

import (
	"context"
	"errors"
	"net/http"
	"slices"

	"github.com/livekit/protocol/livekit"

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
// the target's; nobody acts on the owner or on themselves. Each flag that changed is one feed event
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

// voiceModAuditAction is the audit_log action of a mute or deafen change.
func voiceModAuditAction(action uint8) string {
	switch action {
	case VoiceModMute:
		return "voice.mute"
	case VoiceModUnmute:
		return "voice.unmute"
	case VoiceModDeafen:
		return "voice.deafen"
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
