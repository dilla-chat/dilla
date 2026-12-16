package api

import (
	"context"
	"errors"
	"log/slog"
	"net/http"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// userAvatarKind is asset kind 2's caps, a user's profile picture: at most two live references per user
// (the current picture and the one replacing it), each at most 3 MB. It is user-scoped, so it is not in
// assetKinds and the community routes refuse it.
var userAvatarKind = assetKind{MaxBytes: 3_145_728, MaxCount: 2}

// UserAvatars serves the user avatar reference routes of protocol/09 § Accounts and devices: a user's
// content-addressed blobs holding their sealed profile picture, over the same blob store, quota and upload
// meter as the community asset routes. The owner writes them; the owner, and anyone who shares a live
// community or DM with them, reads them (mayReadAvatar). The reference list is a socket route; the bodies,
// the confirm and the delete stay on HTTP.
type UserAvatars struct{ refRoutes }

// NewUserAvatars wires the routes over one blob store and the [blobs] configuration.
func NewUserAvatars(repo store.Repository, bs *blob.Store, cfg config.Blobs, clk clock.Clock, log *slog.Logger) *UserAvatars {
	return &UserAvatars{newRefRoutes(repo, bs, cfg, clk, log, "avatar route failed")}
}

// WithUploadMeter makes the routes spend m, the per-user budget the channel blob routes spend too.
func (a *UserAvatars) WithUploadMeter(m *UploadMeter) *UserAvatars {
	if m != nil {
		a.meter = m
	}
	return a
}

// WithNotifier sends op 54 community_changed for every community the owner is in after an accepted
// confirm or delete, so the members re-read the owner's list. A DM gets no notice.
func (a *UserAvatars) WithNotifier(n *StructureNotifier) *UserAvatars {
	a.notify = n
	return a
}

func (a *UserAvatars) Register(mux *server.Mux) {
	mux.HandleFunc("PUT /v1/accounts/me/avatar/{blob_id}", a.put)
	mux.HandleFunc("POST /v1/accounts/me/avatar/{blob_id}/confirm", a.confirm)
	mux.HandleFunc("DELETE /v1/accounts/me/avatar/{blob_id}", a.delete)
	// ServeMux routes HEAD to the GET handler; http.ServeContent writes no body for a HEAD.
	mux.HandleFunc("GET /v1/users/{user_id}/avatar/{blob_id}", a.get)
	mux.Socket("GET /v1/users/{user_id}/avatar", http.HandlerFunc(a.list))
}

// errNoAvatar is every refused read's answer, so a refusal does not tell whether the picture exists.
func errNoAvatar() error { return server.Errorf(server.CodeNotFound, "no such object") }

// mayReadAvatar is the avatar read rule, checked on every read: the owner always passes. Anyone else
// passes when they are not a Bot account, the two share a live community or a live DM the owner has posted
// in (UsersShareCommunityOrDM), and the owner's account is neither deleted nor disabled. Every refusal is
// the same 404. The share query runs for every reader, before the owner's row is read, so a stranger and a
// Bot cost the same two reads whether the owner exists or not, and the timing tells nothing either.
func mayReadAvatar(ctx context.Context, repo store.Repository, requester, owner id.ID) error {
	if requester == owner {
		return nil
	}
	reader, err := repo.GetUser(ctx, requester)
	if err != nil {
		return notFound(err)
	}
	shared, err := repo.UsersShareCommunityOrDM(ctx, requester, owner)
	if err != nil {
		return err
	}
	if reader.Kind == 1 || !shared {
		return errNoAvatar()
	}
	user, err := repo.GetUser(ctx, owner)
	if err != nil {
		return notFound(err)
	}
	if user.DeletedAt != nil || user.DisabledAt != nil {
		return errNoAvatar()
	}
	return nil
}

// ownTarget parses {blob_id} of an /accounts/me route for an enrolled session. A Bot account has no
// profile picture: it gets 403 before the path is parsed or the blob store is touched.
func (a *UserAvatars) ownTarget(r *http.Request) (auth.Session, [32]byte, error) {
	var blobID [32]byte
	s, err := enrolledSession(r)
	if err != nil {
		return s, blobID, err
	}
	u, err := a.repo.GetUser(r.Context(), s.UserID)
	if err != nil {
		return s, blobID, notFound(err)
	}
	if u.Kind == 1 {
		return s, blobID, server.Errorf(server.CodeForbidden, "a Bot account has no profile picture")
	}
	raw, err := server.PathDigest(r, "blob_id")
	if err != nil {
		return s, blobID, err
	}
	copy(blobID[:], raw)
	return s, blobID, nil
}

// put is PUT /v1/accounts/me/avatar/{blob_id}: raw ciphertext in, `201 [blob_id, size]` when the bytes
// were new or `200` when they were already stored. The caller gains a pending reference unless they already
// held it. The caps are putRef's: 413 over 3 MB, 409 E_ASSET_LIMIT at two live references, the count
// checked again with the insert under the caller's avatar lock.
func (a *UserAvatars) put(w http.ResponseWriter, r *http.Request) {
	a.uploadDeadline(w)
	const route = "put"
	s, blobID, err := a.ownTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	user := s.UserID
	a.putRef(w, r, route, s, blobID, refScope{
		kind:  userAvatarKind,
		limit: server.Errorf(server.CodeAssetLimit, "you already hold %d pictures", userAvatarKind.MaxCount),
		held: func(ctx context.Context, repo store.Repository) (bool, error) {
			_, err := repo.GetUserAvatarRef(ctx, user, blobID)
			if errors.Is(err, store.ErrNotFound) {
				return false, nil
			}
			return err == nil, err
		},
		count: func(ctx context.Context, repo store.Repository) (int, error) {
			return repo.CountUserAvatarRefs(ctx, user)
		},
		lock: func(ctx context.Context, tx store.Repository, _ int64) error {
			return notFound(tx.LockUserAvatars(ctx, user))
		},
		insert: func(ctx context.Context, tx store.Repository, n, now int64) error {
			_, err := tx.PutUserAvatarRef(ctx, store.UserAvatarRef{
				BlobID: blobID, UserID: user, UploaderDevice: s.DeviceID, Size: n, CreatedAt: now,
			})
			return err
		},
	})
}

// changed sends op 54 for every live community owner is in, after the commit of r's change.
func (a *UserAvatars) changed(r *http.Request, owner id.ID) {
	if a.notify == nil {
		return
	}
	ctx := afterCommit(r)
	communities, err := a.repo.ListCommunitiesForUser(ctx, owner)
	if err != nil {
		a.log.ErrorContext(ctx, a.msg, "route", "notify", "err_code", "list")
		return
	}
	for _, c := range communities {
		a.notify.Changed(ctx, c.ID)
	}
}

// confirm is POST /v1/accounts/me/avatar/{blob_id}/confirm: the owner, from any of their devices, says
// the reference is in use, so the pending sweep leaves it alone and co-members see it. 404 when the caller
// holds no such reference. An accepted confirm sends op 54 to every community the owner is in.
func (a *UserAvatars) confirm(w http.ResponseWriter, r *http.Request) {
	const route = "confirm"
	s, blobID, err := a.ownTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	if err := refuseTombstoned(ctx, a.repo, blobID[:]); err != nil {
		a.fail(w, r, route, err)
		return
	}
	now := a.clk.Now().Unix()
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		// The blob lock the pending sweep takes too, so a confirm cannot lose to a sweep that listed the
		// reference before it.
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		return notFound(tx.ConfirmUserAvatarRef(ctx, s.UserID, blobID, now))
	})
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	a.changed(r, s.UserID)
	w.WriteHeader(http.StatusNoContent)
}

// delete is DELETE /v1/accounts/me/avatar/{blob_id}: it removes the caller's reference, never the bytes;
// the last reference anywhere marks the blob unreferenced for the sweeper. An already absent reference is
// a success and sends nothing; an accepted delete sends op 54 to every community the owner is in.
func (a *UserAvatars) delete(w http.ResponseWriter, r *http.Request) {
	const route = "delete"
	s, blobID, err := a.ownTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	now := a.clk.Now().Unix()
	var deleted bool
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		if _, err := tx.GetUserAvatarRef(ctx, s.UserID, blobID); errors.Is(err, store.ErrNotFound) {
			return nil // already deleted
		} else if err != nil {
			return err
		}
		if err := tx.DeleteUserAvatarRef(ctx, s.UserID, blobID); err != nil {
			return err
		}
		deleted = true
		return tx.MarkBlobUnreferenced(ctx, blobID[:], now)
	})
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if deleted {
		a.changed(r, s.UserID)
	}
	w.WriteHeader(http.StatusNoContent)
}

// readTarget parses {user_id} for an enrolled session and applies the read rule.
func (a *UserAvatars) readTarget(r *http.Request) (auth.Session, id.ID, error) {
	s, err := enrolledSession(r)
	if err != nil {
		return s, id.ID{}, err
	}
	owner, err := server.PathID(r, "user_id")
	if err != nil {
		return s, owner, err
	}
	return s, owner, mayReadAvatar(r.Context(), a.repo, s.UserID, owner)
}

// list is GET /v1/users/{user_id}/avatar: the owner's confirmed references,
// `[[blob_id, confirmed_ts, created_ts]]` by confirmed_ts, then blob_id. The owner's own list holds their
// pending references too, first, with confirmed_ts 0, so a device can clear one a crashed upload left. A
// reader who may see no reference gets the read rule's 404, so no picture and no right to see one look
// the same.
func (a *UserAvatars) list(w http.ResponseWriter, r *http.Request) {
	const route = "list"
	s, owner, err := a.readTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	own := s.UserID == owner
	refs, err := a.repo.ListUserAvatarRefs(r.Context(), owner, own)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if len(refs) == 0 && !own {
		a.fail(w, r, route, errNoAvatar())
		return
	}
	out := make([]any, 0, len(refs))
	for _, ref := range refs {
		confirmed := uint64(0)
		if ref.ConfirmedAt != nil {
			confirmed = uint64(max(*ref.ConfirmedAt, 0))
		}
		out = append(out, []any{ref.BlobID[:], confirmed, uint64(max(ref.CreatedAt, 0))})
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		a.log.Warn(a.msg, "route", route, "err_code", "encode")
	}
}

// get is GET (and HEAD) /v1/users/{user_id}/avatar/{blob_id}: the ciphertext, `206` for a Range. 404 under
// the read rule, and to a reader the read rule admits whenever the owner holds no such reference (a pending
// one counts for the owner only), even if the bytes exist; 410 for bytes an instance administrator purged.
func (a *UserAvatars) get(w http.ResponseWriter, r *http.Request) {
	const route = "get"
	s, owner, err := a.readTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	raw, err := server.PathDigest(r, "blob_id")
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	blobID := [32]byte(raw)
	ctx := r.Context()
	if err := refuseTombstoned(ctx, a.repo, blobID[:]); err != nil {
		a.fail(w, r, route, err)
		return
	}
	ref, err := a.repo.GetUserAvatarRef(ctx, owner, blobID)
	if err != nil {
		a.fail(w, r, route, notFound(err))
		return
	}
	if ref.ConfirmedAt == nil && s.UserID != owner {
		a.fail(w, r, route, errNoAvatar())
		return
	}
	f, _, err := a.store.Get(blobID[:])
	if errors.Is(err, blob.ErrNotFound) {
		// A reference with no file is a storage fault; the owner can PUT the identical bytes again.
		a.log.WarnContext(ctx, a.msg, "route", route, "err_code", "missing")
		server.WriteError(w, errNoAvatar())
		return
	}
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	defer func() { _ = f.Close() }() // read-only: a close error loses nothing
	serveCiphertext(w, r, blobID[:], f)
}
