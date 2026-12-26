package api

import (
	"errors"
	"fmt"
	"log/slog"
	"net/http"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// MemberWarnings serves human-authenticated warning actions. The reason is
// intentionally absent from this request and from server storage; encrypted
// case delivery is a separate client-to-Bot interaction.
type MemberWarnings struct {
	repo store.Repository
	clk  clock.Clock
	log  *slog.Logger
}

func NewMemberWarnings(repo store.Repository, clk clock.Clock, log *slog.Logger) *MemberWarnings {
	return &MemberWarnings{repo: repo, clk: clk, log: log}
}

func (h *MemberWarnings) Register(mux *server.Mux) {
	mux.Socket("POST /v1/communities/{id}/members/{user_id}/warning", http.HandlerFunc(h.post))
}

type warningPostReq struct {
	_         struct{} `cbor:",toarray"`
	RequestID id.ID
}

func (h *MemberWarnings) post(w http.ResponseWriter, r *http.Request) {
	// The permission is checked below, after the receipt: a retry whose first answer was lost is told what that request
	// did, whatever permission the moderator lost since. A 403 therefore means that nothing was recorded for the caller;
	// a 404 does not, since someone who is no member any more gets it before the receipt is looked for.
	m, err := moderate(r, h.repo, 0)
	if err != nil {
		h.fail(w, r, err)
		return
	}
	var req warningPostReq
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if req.RequestID.IsZero() {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "request_id is required"))
		return
	}
	now := h.clk.Now().Unix()
	if now <= 0 {
		server.WriteError(w, server.Errorf(server.CodeUnavailable, "server clock is unavailable"))
		return
	}
	nowUnix, ok := checkedUint64(now)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnavailable, "server clock is unavailable"))
		return
	}
	var actionID id.ID
	var revision uint64
	var acceptedAt int64
	if err := h.repo.Tx(r.Context(), func(tx store.Repository) error {
		if err := tx.LockCommunity(r.Context(), m.community); err != nil {
			return notFound(err)
		}
		prior, priorErr := tx.GetManualWarningAction(r.Context(), m.community, req.RequestID)
		if priorErr != nil && !errors.Is(priorErr, store.ErrNotFound) {
			return priorErr
		}
		if priorErr == nil && prior.ActorUserID == m.session.UserID && prior.ActorDeviceID == m.session.DeviceID && prior.TargetUserID == m.target {
			actionID, revision, acceptedAt = prior.ActionID, prior.Revision, prior.AcceptedAt
			return nil
		}
		if err := stillModerates(r.Context(), tx, m, PermModerateMembers); err != nil {
			return err
		}
		if priorErr == nil {
			return botConflict("warning request id was used for a different action")
		}
		if _, err := tx.GetMember(r.Context(), m.community, m.target); err != nil {
			return notFound(err)
		}
		actionID = id.New()
		event, err := tx.AppendBotStructuralEvent(r.Context(), protocol.Event{ID: actionID, CommunityID: m.community,
			Timestamp: nowUnix, Kind: protocol.EventModeration,
			Data: []any{actionID, req.RequestID, m.session.UserID, m.session.DeviceID, m.target, nil, nil, uint64(0), nil}})
		if err != nil {
			return err
		}
		revision = event.Sequence
		acceptedAt = now
		if err := tx.PutManualWarningAction(r.Context(), store.ManualWarningActionRow{CommunityID: m.community, RequestID: req.RequestID,
			ActionID: actionID, ActorUserID: m.session.UserID, ActorDeviceID: m.session.DeviceID, TargetUserID: m.target,
			Revision: revision, AcceptedAt: acceptedAt}); err != nil {
			return err
		}
		return tx.Audit(r.Context(), store.AuditRow{Actor: &m.session.UserID, Action: "member.warn", Target: m.target.String(),
			Detail: fmt.Sprintf("%s %s %s", m.community, actionID, req.RequestID), At: now})
	}); err != nil {
		h.fail(w, r, err)
		return
	}
	acceptedAtUnix, ok := checkedUint64(acceptedAt)
	if !ok {
		server.WriteError(w, server.Unavailable(1000, "stored warning has an invalid timestamp"))
		return
	}
	_ = server.WriteCBOR(w, http.StatusOK, []any{req.RequestID, actionID, revision, acceptedAtUnix})
}

// fail answers err. A store fault is a 500 that says nothing to the caller, so it is logged here.
func (h *MemberWarnings) fail(w http.ResponseWriter, r *http.Request, err error) {
	var refused *server.Error
	if !errors.As(err, &refused) {
		h.log.ErrorContext(r.Context(), "warn a member", "err", err)
	}
	server.WriteError(w, err)
}
