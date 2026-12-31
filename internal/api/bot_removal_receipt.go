package api

import (
	"net/http"

	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// A bot can attach encrypted evidence only after resolving an accepted,
// immutable human action. These endpoints, one for each kind of removal, return
// structural receipt data only.
func (d Deps) registerBotRemovalReceipt(m *server.Mux) {
	m.SocketAuthed("GET /v1/bot-runtime/installations/{installation}/moderation/removals/{request}", botSocketChain(d.Sessions, d.Limiter, "GET /v1/bot-runtime/installations/{installation}/moderation/removals/{request}"), d.botRemovalReceipt(messageRemoval))
	m.SocketAuthed("GET /v1/bot-runtime/installations/{installation}/moderation/file-removals/{request}", botSocketChain(d.Sessions, d.Limiter, "GET /v1/bot-runtime/installations/{installation}/moderation/file-removals/{request}"), d.botRemovalReceipt(fileRemoval))
}

func (d Deps) botRemovalReceipt(kind removalKind) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { d.getBotRemovalReceipt(w, r, kind) })
}

func (d Deps) getBotRemovalReceipt(w http.ResponseWriter, r *http.Request, kind removalKind) {
	w.Header().Set("Cache-Control", "no-store")
	s, ok := session(r)
	if !ok || s.Bot == nil || s.Bot.State != store.BotInstallationReady {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "ready Bot session required"))
		return
	}
	if err := requireBotWire(s.WireVersion); err != nil {
		server.WriteError(w, err)
		return
	}
	installationID, err := server.PathID(r, "installation")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	requestID, err := server.PathID(r, "request")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if installationID != s.Bot.InstallationID || s.Bot.CommunityID.IsZero() {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "Bot session does not own installation"))
		return
	}
	installation, err := d.Repo.GetActiveBotInstallationByCommunity(r.Context(), s.Bot.CommunityID)
	if err := refuseRow(err, installation.ID != installationID || installation.State != store.BotInstallationReady ||
		installation.RemovedAt != nil || installation.UserID == nil || *installation.UserID != s.UserID ||
		installation.DeviceID == nil || *installation.DeviceID != s.DeviceID ||
		uint64(installation.Capabilities)&botCapRemoval == 0 || uint64(s.Bot.Capabilities)&botCapRemoval == 0,
		server.Errorf(server.CodeForbidden, "Removal-capable Bot installation required")); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	row, err := kind.receipt(d.Repo, r.Context(), requestID)
	if err == nil && row.CommunityID != installation.CommunityID {
		// Another server's removal: the answer is that of an id nobody used.
		err = store.ErrNotFound
	}
	if err != nil {
		server.WriteError(w, d.storeError(r, notFound(err)))
		return
	}
	proof, err := kind.decode(row.Proof)
	if err != nil || row.RequestID != requestID ||
		proof.RequestID != row.RequestID || proof.CommunityID != row.CommunityID || proof.GroupID != row.GroupID ||
		proof.TargetSequence != row.TargetSequence || row.ActionID.IsZero() || row.Revision == 0 || row.AcceptedAt <= 0 {
		server.WriteError(w, server.Errorf(server.CodeForbidden, "accepted removal receipt is unavailable"))
		return
	}
	if err := server.EncodeBody(w, http.StatusOK, []any{row.ActionID, row.CommunityID, row.GroupID,
		proof.ActorUser, proof.ActorDevice, row.TargetSequence, row.Revision, uint64(row.AcceptedAt)}); err != nil {
		server.WriteError(w, err)
	}
}
