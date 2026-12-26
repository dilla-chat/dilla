package api

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"errors"
	"math"
	"net/http"
	"strconv"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

const moderationRemovalPageLimit = 250

type moderationRemovalAPI struct{ deps Deps }

type moderationRemovalRequest struct {
	_         struct{} `cbor:",toarray"`
	Proof     []byte
	Signature []byte
}

type moderationRemovalResponse struct {
	_        struct{} `cbor:",toarray"`
	ActionID id.ID
	Revision uint64
}

type moderationRemovalPageResponse struct {
	_            struct{} `cbor:",toarray"`
	Rows         [][]any
	NextRevision uint64
}

func registerModerationRemovals(mux *server.Mux, d Deps) {
	h := &moderationRemovalAPI{deps: d}
	mux.SocketAuthed("POST /v1/groups/{group}/moderation/removals", socketMeter(d.Sessions, d.Limiter, dsClassWrite), http.HandlerFunc(h.accept))
	mux.SocketAuthed("GET /v1/groups/{group}/moderation/removals", socketMeter(d.Sessions, d.Limiter, dsClassRead), http.HandlerFunc(h.list))
}

func (h *moderationRemovalAPI) accept(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	groupID, err := server.PathID(r, "group")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	var body moderationRemovalRequest
	if err := server.DecodeBody(w, r, 512, &body); err != nil {
		server.WriteError(w, err)
		return
	}
	if len(body.Signature) != ed25519.SignatureSize {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "signature must be 64 bytes"))
		return
	}
	proof, err := protocol.DecodeRemovalProof(body.Proof)
	if err != nil {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "invalid removal proof"))
		return
	}
	s, err := enrolledSession(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if err := requireBotWire(s.WireVersion); err != nil {
		server.WriteError(w, err)
		return
	}
	group, err := h.deps.Repo.GetGroup(r.Context(), groupID)
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, notFound(err)))
		return
	}
	if group.ClosedAt != nil || group.Kind != GroupText || group.CommunityID == nil {
		server.WriteError(w, notFound(store.ErrNotFound))
		return
	}
	communityID := *group.CommunityID
	// A moderation action in a channel needs the actor to see that channel. This comes before anything else is said
	// about the group: every answer below would tell a private channel's group from one that does not exist.
	if _, err := removalChannel(r.Context(), h.deps.Repo, group, s.UserID); err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	_, requestNowUnix, err := h.clockNow()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if err := protocol.ValidateRemovalContext(proof, communityID, groupID, s.UserID, s.DeviceID, requestNowUnix); errors.Is(err, protocol.ErrContext) {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "removal proof does not match this session and group"))
		return
	} else if err != nil && !errors.Is(err, protocol.ErrExpired) {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "invalid removal proof context"))
		return
	}
	device, err := h.deps.Repo.GetDevice(r.Context(), s.DeviceID)
	if err := refuseRow(err, device.UserID != s.UserID || device.RevokedAt != nil || device.QuarantinedAt != nil || len(device.DSKPub) != ed25519.PublicKeySize,
		server.Errorf(server.CodeUnauthenticated, "registered session device unavailable")); err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	preimage, err := protocol.RemovalPreimage(proof)
	if err != nil || !protocol.VerifyRemovalSignature(device.DSKPub, preimage, body.Signature) {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, "invalid removal signature"))
		return
	}
	// An exact replay returns the immutable original receipt even after the
	// acceptance window has expired or the actor's role has since changed. The
	// actor still has to see the channel (removalChannel above).
	prior, priorErr := h.deps.Repo.GetModerationRemoval(r.Context(), groupID, proof.RequestID)
	if priorErr == nil {
		if bytes.Equal(prior.Proof, body.Proof) && bytes.Equal(prior.Signature, body.Signature) {
			writeRemovalResult(w, prior)
			return
		}
		server.WriteError(w, removalConflict())
		return
	}
	if !errors.Is(priorErr, store.ErrNotFound) {
		server.WriteError(w, h.deps.storeError(r, priorErr))
		return
	}
	if r.URL.Query().Get("receipt_only") == "1" {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "moderation receipt not found"))
		return
	}
	_, nowUnix, err := h.clockNow()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if protocol.ValidateRemovalContext(proof, communityID, groupID, s.UserID, s.DeviceID, nowUnix) != nil {
		server.WriteError(w, server.Errorf(server.CodeRemovalProofExpired, "removal proof has expired or exceeds the acceptance window"))
		return
	}
	if user, err := h.deps.Repo.GetUser(r.Context(), s.UserID); err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	} else if user.Kind == 1 {
		// A Bot never removes a member's message: the route is a human moderator's (Bot v2 final review I1).
		server.WriteError(w, botRemovalRefused())
		return
	}
	actionID := id.New()
	var accepted store.ModerationRemovalRow
	created := false
	err = h.deps.Repo.Tx(r.Context(), func(tx store.Repository) error {
		if err := tx.LockCommunity(r.Context(), communityID); err != nil {
			return notFound(err)
		}
		lockedGroup, err := tx.GetGroup(r.Context(), groupID)
		if err != nil {
			return notFound(err)
		}
		if lockedGroup.ClosedAt != nil || lockedGroup.Kind != GroupText || lockedGroup.CommunityID == nil || *lockedGroup.CommunityID != communityID {
			return notFound(store.ErrNotFound)
		}
		prior, err := tx.GetModerationRemoval(r.Context(), groupID, proof.RequestID)
		if err == nil {
			if !bytes.Equal(prior.Proof, body.Proof) || !bytes.Equal(prior.Signature, body.Signature) {
				return removalConflict()
			}
			accepted = prior
			return nil
		}
		if !errors.Is(err, store.ErrNotFound) {
			return err
		}
		lockedDevice, err := tx.GetDevice(r.Context(), s.DeviceID)
		if err := refuseRow(err, lockedDevice.UserID != s.UserID || lockedDevice.RevokedAt != nil || lockedDevice.QuarantinedAt != nil ||
			!bytes.Equal(lockedDevice.DSKPub, device.DSKPub) || !protocol.VerifyRemovalSignature(lockedDevice.DSKPub, preimage, body.Signature),
			server.Errorf(server.CodeUnauthenticated, "registered session device unavailable")); err != nil {
			return err
		}
		actorUser, err := tx.GetUser(r.Context(), s.UserID)
		if err != nil {
			return err
		}
		if actorUser.Kind == 1 {
			return botRemovalRefused()
		}
		targetUser, err := authorizeMessageRemoval(r, tx, communityID, lockedGroup, s.UserID, proof.TargetSequence)
		if err != nil {
			return err
		}
		now, nowUnix, err := h.clockNow()
		if err != nil {
			return err
		}
		if protocol.ValidateRemovalContext(proof, communityID, groupID, s.UserID, s.DeviceID, nowUnix) != nil {
			return server.Errorf(server.CodeRemovalProofExpired, "removal proof has expired or exceeds the acceptance window")
		}
		if err := requireListedSigner(r.Context(), tx, lockedDevice, nowUnix); err != nil {
			return err
		}
		accepted, err = tx.AcceptModerationRemoval(r.Context(), store.ModerationRemovalRow{
			RequestID: proof.RequestID, ActionID: actionID, CommunityID: communityID, GroupID: groupID,
			TargetSequence: proof.TargetSequence, Proof: append([]byte(nil), body.Proof...),
			Signature: append([]byte(nil), body.Signature...), AcceptedAt: now,
		})
		if err != nil {
			return notFound(err)
		}
		created = true
		event := protocol.Event{ID: actionID, CommunityID: communityID, Timestamp: nowUnix, Kind: protocol.EventModeration,
			Data: []any{actionID, proof.RequestID, s.UserID, s.DeviceID, targetUser, groupID, proof.TargetSequence, uint64(4), nil}}
		_, err = tx.AppendBotStructuralEvent(r.Context(), event)
		return err
	})
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	if created && h.deps.MessageDeleted != nil {
		h.deps.MessageDeleted(groupID, proof.TargetSequence, accepted.AcceptedAt)
	}
	writeRemovalResult(w, accepted)
}

// clockNow is the instance's time in Unix seconds, signed and unsigned: the time a removal is judged at and stamped
// with. A clock at 0 or before is refused, because clients refuse an acceptance time of 0.
func (h *moderationRemovalAPI) clockNow() (int64, uint64, error) {
	now := h.deps.Clock.Now().Unix()
	unsigned, ok := checkedUint64(now)
	if !ok || now == 0 {
		return 0, 0, server.Errorf(server.CodeUnavailable, "server clock is invalid")
	}
	return now, unsigned, nil
}

// removalChannel is the channel g's messages are in, for an actor who may see it: g's target, a live channel of g's
// community that the actor can view with the channel's overwrites applied (Resolver.Require, the check every channel
// route makes, visibleIn). Anything else is the 404 an unknown group gets, byte for byte, so the route does not tell a
// private channel's group from no group: the actor is not a member of the community, an overwrite takes the channel
// from them, the channel is gone, or it is another community's. The owner and an administrator see every channel.
func removalChannel(ctx context.Context, repo store.Repository, g store.GroupRow, actor id.ID) (store.ChannelRow, error) {
	ch, err := repo.GetChannel(ctx, g.TargetID)
	if err != nil {
		return ch, notFound(err)
	}
	if g.CommunityID == nil || ch.CommunityID == nil || *ch.CommunityID != *g.CommunityID {
		return ch, notFound(store.ErrNotFound)
	}
	return ch, notFound(NewResolver(repo).Require(ctx, actor, ch, PermViewChannel))
}

// authorizeMessageRemoval decides one removal inside the transaction that holds the community lock, and answers the
// user whose message it is. The actor must still see the group's channel (removalChannel: 404 otherwise, for someone
// who is not a member too) and hold manage_messages in that channel, as ResolveChannel resolves it: a channel's deny
// removes the right there, its allow grants it there, and the owner and an administrator hold it everywhere (403
// otherwise). The rank rule is the community's: the uploader's highest role is below the actor's. A message that
// retention has pruned is decided the same way, from what its fingerprint row says of it (store.FindMessage); a message
// whose uploader is not known any more is 404, never accepted without the rank rule.
func authorizeMessageRemoval(r *http.Request, repo store.Repository, communityID id.ID, group store.GroupRow, actorID id.ID, targetSeq uint64) (id.ID, error) {
	ch, err := removalChannel(r.Context(), repo, group, actorID)
	if err != nil {
		return id.ID{}, err
	}
	if targetSeq == 0 || targetSeq > math.MaxInt64 {
		return id.ID{}, server.Errorf(server.CodeInvalidRequest, "invalid target sequence")
	}
	actor, err := LoadSnapshot(r.Context(), repo, communityID, actorID, &ch.ID)
	if err != nil {
		return id.ID{}, err
	}
	if !actor.ResolveChannel(actorID).Has(PermManageMessages) {
		return id.ID{}, server.Errorf(server.CodeForbidden, "manage messages permission required")
	}
	message, err := store.FindMessage(r.Context(), repo, group.GroupID, targetSeq)
	if err != nil {
		return id.ID{}, notFound(err)
	}
	if message.DeletedAt != nil {
		return id.ID{}, notFound(store.ErrNotFound)
	}
	author, err := message.Author(r.Context(), repo)
	if err != nil {
		return id.ID{}, notFound(err)
	}
	actorTop, _ := actor.Highest(actorID)
	targetTop := uint64(0)
	if _, memberErr := repo.GetMember(r.Context(), communityID, author); memberErr == nil {
		target, err := LoadSnapshot(r.Context(), repo, communityID, author, nil)
		if err != nil {
			return id.ID{}, err
		}
		targetTop, _ = target.Highest(author)
	} else if !errors.Is(memberErr, store.ErrNotFound) {
		return id.ID{}, memberErr
	}
	if actorTop <= targetTop {
		return id.ID{}, server.Errorf(server.CodeForbidden, "target is not below the moderator in the community hierarchy")
	}
	return author, nil
}

func botRemovalRefused() error {
	return server.Errorf(server.CodeForbidden, "a Bot cannot remove messages")
}

func (h *moderationRemovalAPI) list(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	groupID, err := server.PathID(r, "group")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	after, limit, err := parseModerationRemovalQuery(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	s, err := enrolledSession(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	group, err := h.deps.Repo.GetGroup(r.Context(), groupID)
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, notFound(err)))
		return
	}
	if group.Kind != GroupText || group.CommunityID == nil {
		server.WriteError(w, notFound(store.ErrNotFound))
		return
	}
	members, err := h.deps.Repo.ListMembers(r.Context(), groupID)
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	member := false
	for _, m := range members {
		if m.DeviceID == s.DeviceID && m.UserID == s.UserID {
			member = true
			break
		}
	}
	if !member {
		// The answer an unknown group gets, byte for byte: the route does not tell a community's text group, a private
		// channel's included, from no group.
		server.WriteError(w, notFound(store.ErrNotFound))
		return
	}
	// Every current group member needs the proof feed to recover permanent local
	// tombstones. The group leaf check above is the same authorization boundary as
	// message history; bot capability gates remain on accepting removals.
	page, err := h.deps.Repo.ListModerationRemovals(r.Context(), groupID, after, limit)
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	rows := make([][]any, 0, len(page.Rows))
	for _, row := range page.Rows {
		acceptedAt, ok := checkedUint64(row.AcceptedAt)
		if !ok {
			server.WriteError(w, server.Unavailable(1000, "stored moderation removal has an invalid timestamp"))
			return
		}
		rows = append(rows, []any{row.Revision, row.Proof, row.Signature, acceptedAt})
	}
	if err := server.EncodeBody(w, http.StatusOK, moderationRemovalPageResponse{Rows: rows, NextRevision: page.NextRevision}); err != nil {
		h.deps.logf(r, "api: encode moderation removal page", "err", err)
	}
}

func writeRemovalResult(w http.ResponseWriter, row store.ModerationRemovalRow) {
	if err := server.EncodeBody(w, http.StatusOK, moderationRemovalResponse{ActionID: row.ActionID, Revision: row.Revision}); err != nil {
		server.WriteError(w, err)
	}
}

func removalConflict() *server.Error {
	return server.Errorf(server.CodeCommitConflict, "request id was already used for another removal")
}

func parseModerationRemovalQuery(r *http.Request) (uint64, int32, error) {
	query := r.URL.Query()
	for key, values := range query {
		if key != "after" && key != "limit" || len(values) != 1 {
			return 0, 0, server.Errorf(server.CodeInvalidRequest, "invalid moderation removal query")
		}
	}
	after := uint64(0)
	if values, ok := query["after"]; ok {
		value, err := strconv.ParseUint(values[0], 10, 64)
		if err != nil || value > math.MaxInt64 {
			return 0, 0, server.Errorf(server.CodeInvalidRequest, "invalid removal cursor")
		}
		after = value
	}
	limit := uint64(100)
	if values, ok := query["limit"]; ok {
		value, err := strconv.ParseUint(values[0], 10, 64)
		if err != nil || value < 1 || value > moderationRemovalPageLimit {
			return 0, 0, server.Errorf(server.CodeInvalidRequest, "limit must be between 1 and 250")
		}
		limit = value
	}
	pageSize, ok := checkedInt32(limit)
	if !ok {
		return 0, 0, server.Errorf(server.CodeInvalidRequest, "limit exceeds the supported range")
	}
	return after, pageSize, nil
}
