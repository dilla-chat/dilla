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
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

const moderationRemovalPageLimit = 250

// moderationRemovalAPI serves one kind of signed removal: it accepts them and lists its feed.
type moderationRemovalAPI struct {
	deps Deps
	kind removalKind
}

// removalKind is what sets the two signed removals apart, a message's (messageRemoval) and that of files of a message
// (fileRemoval). Everything else, the checks and their order above all, is the same code for both.
type removalKind struct {
	maxBody int64
	decode  func(proof []byte) (signedRemoval, error)
	// ofDeleted allows a target that is already deleted or removed.
	ofDeleted bool
	// apply does the removal and writes row to the kind's feed, in the transaction that made every shared check.
	apply    func(ctx context.Context, tx store.Repository, target removalTarget, proof signedRemoval, row store.ModerationRemovalRow) (store.ModerationRemovalRow, error)
	announce func(d Deps, row store.ModerationRemovalRow)
	get      func(repo store.ModerationRemovals, ctx context.Context, groupID, requestID id.ID) (store.ModerationRemovalRow, error)
	receipt  func(repo store.ModerationRemovals, ctx context.Context, requestID id.ID) (store.ModerationRemovalRow, error)
	page     func(repo store.ModerationRemovals, ctx context.Context, groupID id.ID, after uint64, limit int32) (store.ModerationRemovalPage, error)
}

// signedRemoval is a decoded proof of either kind: what both name, the bytes the device signed and, for a removal of
// files, their ids in ascending order.
type signedRemoval struct {
	protocol.RemovalProof
	preimage []byte
	files    [][]byte
}

// removalTarget is what a removal was allowed on: the channel, and whose message it is by the instance's own record.
type removalTarget struct {
	channel id.ID
	author  id.ID
}

var messageRemoval = removalKind{
	maxBody:  512,
	decode:   decodeMessageRemoval,
	apply:    applyMessageRemoval,
	announce: announceMessageRemoval,
	get:      store.ModerationRemovals.GetModerationRemoval,
	receipt:  store.ModerationRemovals.GetModerationRemovalByRequest,
	page:     store.ModerationRemovals.ListModerationRemovals,
}

func decodeMessageRemoval(raw []byte) (signedRemoval, error) {
	proof, err := protocol.DecodeRemovalProof(raw)
	if err != nil {
		return signedRemoval{}, err
	}
	preimage, err := protocol.RemovalPreimage(proof)
	return signedRemoval{RemovalProof: proof, preimage: preimage}, err
}

func applyMessageRemoval(ctx context.Context, tx store.Repository, target removalTarget, proof signedRemoval, row store.ModerationRemovalRow) (store.ModerationRemovalRow, error) {
	accepted, err := tx.AcceptModerationRemoval(ctx, row)
	if err != nil {
		return accepted, notFound(err)
	}
	at, ok := checkedUint64(row.AcceptedAt)
	if !ok {
		return accepted, clockInvalid()
	}
	_, err = tx.AppendBotStructuralEvent(ctx, protocol.Event{ID: row.ActionID, CommunityID: row.CommunityID, Timestamp: at, Kind: protocol.EventModeration,
		Data: []any{row.ActionID, proof.RequestID, proof.ActorUser, proof.ActorDevice, target.author, row.GroupID, proof.TargetSequence, uint64(4), nil}})
	return accepted, err
}

func announceMessageRemoval(d Deps, row store.ModerationRemovalRow) {
	if d.MessageDeleted != nil {
		d.MessageDeleted(row.GroupID, row.TargetSequence, row.AcceptedAt)
	}
}

type moderationRemovalRequest struct {
	_         struct{} `cbor:",toarray"`
	Proof     byteString
	Signature byteString
}

// byteString is a []byte that only a CBOR byte string decodes into, not an array of numbers or null.
type byteString []byte

func (b *byteString) UnmarshalCBOR(data []byte) error {
	if err := cborx.ExpectMajor(data, cborx.MajorBytes); err != nil {
		return err
	}
	return cborx.Unmarshal(data, (*[]byte)(b))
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
	messages := &moderationRemovalAPI{deps: d, kind: messageRemoval}
	mux.SocketAuthed("POST /v1/groups/{group}/moderation/removals", socketMeter(d.Sessions, d.Limiter, dsClassWrite), http.HandlerFunc(messages.accept))
	mux.SocketAuthed("GET /v1/groups/{group}/moderation/removals", socketMeter(d.Sessions, d.Limiter, dsClassRead), http.HandlerFunc(messages.list))
	files := &moderationRemovalAPI{deps: d, kind: fileRemoval}
	mux.SocketAuthed("POST /v1/groups/{group}/moderation/file-removals", socketMeter(d.Sessions, d.Limiter, dsClassWrite), http.HandlerFunc(files.accept))
	mux.SocketAuthed("GET /v1/groups/{group}/moderation/file-removals", socketMeter(d.Sessions, d.Limiter, dsClassRead), http.HandlerFunc(files.list))
}

func (h *moderationRemovalAPI) accept(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	groupID, err := server.PathID(r, "group")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	var body moderationRemovalRequest
	if err := server.DecodeBody(w, r, h.kind.maxBody, &body); err != nil {
		server.WriteError(w, err)
		return
	}
	if len(body.Signature) != ed25519.SignatureSize {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "signature must be 64 bytes"))
		return
	}
	proof, err := h.kind.decode(body.Proof)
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
	if err := protocol.ValidateRemovalContext(proof.RemovalProof, communityID, groupID, s.UserID, s.DeviceID, requestNowUnix); errors.Is(err, protocol.ErrContext) {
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
	if !protocol.VerifyRemovalSignature(device.DSKPub, proof.preimage, body.Signature) {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, "invalid removal signature"))
		return
	}
	// An exact replay returns the immutable original receipt even after the
	// acceptance window has expired or the actor's role has since changed. The
	// actor still has to see the channel (removalChannel above).
	prior, priorErr := h.kind.get(h.deps.Repo, r.Context(), groupID, proof.RequestID)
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
	if protocol.ValidateRemovalContext(proof.RemovalProof, communityID, groupID, s.UserID, s.DeviceID, nowUnix) != nil {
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
		prior, err := h.kind.get(tx, r.Context(), groupID, proof.RequestID)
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
			!bytes.Equal(lockedDevice.DSKPub, device.DSKPub) || !protocol.VerifyRemovalSignature(lockedDevice.DSKPub, proof.preimage, body.Signature),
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
		target, err := authorizeRemoval(r.Context(), tx, communityID, lockedGroup, s.UserID, proof.TargetSequence, h.kind.ofDeleted)
		if err != nil {
			return err
		}
		now, nowUnix, err := h.clockNow()
		if err != nil {
			return err
		}
		if protocol.ValidateRemovalContext(proof.RemovalProof, communityID, groupID, s.UserID, s.DeviceID, nowUnix) != nil {
			return server.Errorf(server.CodeRemovalProofExpired, "removal proof has expired or exceeds the acceptance window")
		}
		if err := requireListedSigner(r.Context(), tx, lockedDevice, nowUnix); err != nil {
			return err
		}
		accepted, err = h.kind.apply(r.Context(), tx, target, proof, store.ModerationRemovalRow{
			RequestID: proof.RequestID, ActionID: id.New(), CommunityID: communityID, GroupID: groupID,
			TargetSequence: proof.TargetSequence, Proof: append([]byte(nil), body.Proof...),
			Signature: append([]byte(nil), body.Signature...), AcceptedAt: now,
		})
		created = err == nil
		return err
	})
	if err != nil {
		server.WriteError(w, h.deps.storeError(r, err))
		return
	}
	if created {
		h.kind.announce(h.deps, accepted)
	}
	writeRemovalResult(w, accepted)
}

// clockNow is the instance's time in Unix seconds, signed and unsigned: the time a removal is judged at and stamped
// with. A clock at 0 or before is refused, because clients refuse an acceptance time of 0.
func (h *moderationRemovalAPI) clockNow() (int64, uint64, error) {
	now := h.deps.Clock.Now().Unix()
	unsigned, ok := checkedUint64(now)
	if !ok || now == 0 {
		return 0, 0, clockInvalid()
	}
	return now, unsigned, nil
}

func clockInvalid() error {
	return server.Errorf(server.CodeUnavailable, "server clock is invalid")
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

// authorizeRemoval decides one removal of a message or of its files inside the transaction that holds the community
// lock, and answers what it was allowed on. The actor must still see the group's channel (removalChannel: 404
// otherwise, for someone who is not a member too) and hold manage_messages in that channel, as ResolveChannel resolves
// it: a channel's deny removes the right there, its allow grants it there, and the owner and an administrator hold it
// everywhere (403 otherwise). The actor stands above the message's author (removalRank). A message that is already
// deleted is 404 unless ofDeleted. One that retention has pruned is decided the same way, from what its fingerprint row
// says of it (store.FindMessage); a message whose uploader is not known any more is 404, never accepted without the
// rank rule.
func authorizeRemoval(ctx context.Context, repo store.Repository, communityID id.ID, group store.GroupRow, actorID id.ID, targetSeq uint64, ofDeleted bool) (removalTarget, error) {
	ch, err := removalChannel(ctx, repo, group, actorID)
	if err != nil {
		return removalTarget{}, err
	}
	if targetSeq == 0 || targetSeq > math.MaxInt64 {
		return removalTarget{}, server.Errorf(server.CodeInvalidRequest, "invalid target sequence")
	}
	actor, err := LoadSnapshot(ctx, repo, communityID, actorID, &ch.ID)
	if err != nil {
		return removalTarget{}, err
	}
	if !actor.ResolveChannel(actorID).Has(PermManageMessages) {
		return removalTarget{}, server.Errorf(server.CodeForbidden, "manage messages permission required")
	}
	message, err := store.FindMessage(ctx, repo, group.GroupID, targetSeq)
	if err != nil {
		return removalTarget{}, notFound(err)
	}
	if message.DeletedAt != nil && !ofDeleted {
		return removalTarget{}, notFound(store.ErrNotFound)
	}
	author, err := message.Author(ctx, repo)
	if err != nil {
		return removalTarget{}, notFound(err)
	}
	authorTop, err := removalRank(ctx, repo, communityID, author)
	if err != nil {
		return removalTarget{}, notFound(err)
	}
	if actorTop, _ := actor.Highest(actorID); actorTop <= authorTop {
		return removalTarget{}, server.Errorf(server.CodeForbidden, "target is not below the moderator in the community hierarchy")
	}
	return removalTarget{channel: ch.ID, author: author}, nil
}

// removalRank is where user stands for the rank rule of both removals: the position of their highest role, the owner
// above every role. Somebody whose account is deleted, who may still have the member row and its roles, and somebody
// who is no member stand below everybody, at 0.
func removalRank(ctx context.Context, repo store.Repository, communityID, user id.ID) (uint64, error) {
	account, err := repo.GetUser(ctx, user)
	if err != nil {
		return 0, err
	}
	if account.DeletedAt != nil {
		return 0, nil
	}
	if _, err := repo.GetMember(ctx, communityID, user); errors.Is(err, store.ErrNotFound) {
		return 0, nil
	} else if err != nil {
		return 0, err
	}
	snap, err := LoadSnapshot(ctx, repo, communityID, user, nil)
	if err != nil {
		return 0, err
	}
	top, _ := snap.Highest(user)
	return top, nil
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
	page, err := h.kind.page(h.deps.Repo, r.Context(), groupID, after, limit)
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
