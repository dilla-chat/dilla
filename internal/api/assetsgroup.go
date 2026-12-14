package api

import (
	"context"
	"errors"
	"log/slog"
	"net/http"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// AssetsGroup serves GET /v1/communities/{id}/assets-group (wire 8, spec § 1): the id of the
// community's one assets group (kind 4), or null while it has none. A client that reads null
// creates the group with POST /v1/groups. The route answers members only; a non-member, an
// unknown or deleted community and a managed Bot account get the same 404, since the Bot is never
// in an assets group. It is a socket route, like the reference list (the app reads it with its socket
// up), and it logs no community, group or user id at any level: an error names the route and the code only.
type AssetsGroup struct {
	repo store.Repository
	log  *slog.Logger
}

// NewAssetsGroup wires the route over repo.
func NewAssetsGroup(repo store.Repository, log *slog.Logger) *AssetsGroup {
	return &AssetsGroup{repo: repo, log: log}
}

func (a *AssetsGroup) Register(mux *server.Mux) {
	mux.Socket("GET /v1/communities/{id}/assets-group", http.HandlerFunc(a.get))
}

func (a *AssetsGroup) get(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		a.fail(w, r, err)
		return
	}
	cid, err := server.PathID(r, "id")
	if err != nil {
		a.fail(w, r, err)
		return
	}
	ctx := r.Context()
	if _, err := assetMemberBits(ctx, a.repo, cid, s.UserID); err != nil {
		a.fail(w, r, err)
		return
	}
	if err := requireCommunityWire(ctx, a.repo, s.WireVersion, &cid); err != nil {
		a.fail(w, r, err)
		return
	}
	group, err := assetsGroupOf(ctx, a.repo, cid)
	if err != nil {
		a.fail(w, r, err)
		return
	}
	var out any // null while the community has no open assets group
	if group != nil {
		out = group[:]
	}
	if err := server.EncodeBody(w, http.StatusOK, []any{out}); err != nil {
		a.log.Warn("assets group route failed", "route", "get", "err_code", "encode")
	}
}

// fail answers err, logging an unexpected one by the route and a code only: never an id or the
// error text, which may carry one.
func (a *AssetsGroup) fail(w http.ResponseWriter, r *http.Request, err error) {
	var se *server.Error
	if !errors.As(err, &se) {
		a.log.ErrorContext(r.Context(), "assets group route failed", "route", "get", "err_code", "internal")
	}
	server.WriteError(w, err)
}

// assetsGroupOf is the community's open assets group: the open kind-4 group whose target is the
// community, or nil when there is none (never created, or closed: invariant 11's heal deadline, the
// community's deletion). The delivery service registers at most one per community; the one exception
// is a re-creation while the old group still awaits its heal, and then the newer group, the one
// whose epoch the instance knows, is the answer.
func assetsGroupOf(ctx context.Context, repo store.Repository, community id.ID) (*id.ID, error) {
	groups, err := repo.GroupsForTarget(ctx, community, GroupAssets)
	if err != nil {
		return nil, err
	}
	var pick *store.GroupRow
	for i := range groups { // oldest first
		g := &groups[i]
		if g.CommunityID == nil || *g.CommunityID != community {
			continue
		}
		if pick == nil || !g.EpochUnknown || pick.EpochUnknown {
			pick = g
		}
	}
	if pick == nil {
		return nil, nil
	}
	out := pick.GroupID
	return &out, nil
}
