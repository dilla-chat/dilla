package sqlite

import (
	"context"
	"errors"
	"math"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite/sqlitedb"
)

// The soundboard's community blob references (00065_community_blob_refs.sql, store.CommunityAssets).

var errBlobIDSize = errors.New("store: a community blob reference names a blob id that is not 32 bytes")

func communityBlobRef(row sqlitedb.CommunityBlobRefs) (store.CommunityBlobRef, error) {
	if len(row.BlobID) != 32 {
		return store.CommunityBlobRef{}, errBlobIDSize
	}
	ref := store.CommunityBlobRef{
		CommunityID: row.CommunityID, UploaderUser: row.UploaderUser, UploaderDevice: row.UploaderDevice,
		Kind: uint8(row.Kind), Size: row.Size, CreatedAt: row.CreatedAt, ConfirmedAt: ptrInt64(row.ConfirmedAt),
	}
	copy(ref.BlobID[:], row.BlobID)
	return ref, nil
}

func communityBlobRefs(rows []sqlitedb.CommunityBlobRefs) ([]store.CommunityBlobRef, error) {
	out := make([]store.CommunityBlobRef, 0, len(rows))
	for _, row := range rows {
		ref, err := communityBlobRef(row)
		if err != nil {
			return nil, err
		}
		out = append(out, ref)
	}
	return out, nil
}

func (r *Repo) PutCommunityBlobRef(ctx context.Context, ref store.CommunityBlobRef) (bool, error) {
	n, err := r.w.PutCommunityBlobRef(ctx, sqlitedb.PutCommunityBlobRefParams{
		BlobID: ref.BlobID[:], CommunityID: ref.CommunityID, Kind: int64(ref.Kind), UploaderUser: ref.UploaderUser,
		UploaderDevice: ref.UploaderDevice, Size: ref.Size, CreatedAt: ref.CreatedAt,
	})
	if err != nil {
		return false, wrap(err)
	}
	return n == 1, nil
}

func (r *Repo) CountCommunityBlobRefs(ctx context.Context, community id.ID, kind uint8) (int, error) {
	n, err := r.r.CountCommunityBlobRefs(ctx, sqlitedb.CountCommunityBlobRefsParams{CommunityID: community, Kind: int64(kind)})
	return int(n), wrap(err)
}

func (r *Repo) GetCommunityBlobRef(ctx context.Context, community id.ID, blob [32]byte) (store.CommunityBlobRef, error) {
	row, err := r.r.GetCommunityBlobRef(ctx, sqlitedb.GetCommunityBlobRefParams{CommunityID: community, BlobID: blob[:]})
	if err != nil {
		return store.CommunityBlobRef{}, wrap(err)
	}
	return communityBlobRef(row)
}

func (r *Repo) ConfirmCommunityBlobRef(ctx context.Context, community id.ID, blob [32]byte, now int64) error {
	n, err := r.w.ConfirmCommunityBlobRef(ctx, sqlitedb.ConfirmCommunityBlobRefParams{At: now, CommunityID: community, BlobID: blob[:]})
	if err != nil {
		return wrap(err)
	}
	if n == 0 {
		return store.ErrNotFound
	}
	return nil
}

func (r *Repo) DeleteCommunityBlobRef(ctx context.Context, community id.ID, blob [32]byte) error {
	return wrap(r.w.DeleteCommunityBlobRef(ctx, sqlitedb.DeleteCommunityBlobRefParams{CommunityID: community, BlobID: blob[:]}))
}

func (r *Repo) ListCommunityBlobRefs(ctx context.Context, community id.ID, kind uint8) ([]store.CommunityBlobRef, error) {
	rows, err := r.r.ListCommunityBlobRefs(ctx, sqlitedb.ListCommunityBlobRefsParams{CommunityID: community, Kind: int64(kind)})
	if err != nil {
		return nil, wrap(err)
	}
	return communityBlobRefs(rows)
}

func (r *Repo) ListPendingCommunityBlobRefs(ctx context.Context, before int64, limit int32) ([]store.CommunityBlobRef, error) {
	rows, err := r.r.ListPendingCommunityBlobRefs(ctx, sqlitedb.ListPendingCommunityBlobRefsParams{Before: before, MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return communityBlobRefs(rows)
}

func (r *Repo) ListCommunityBlobRefsOfDeletedCommunities(ctx context.Context, limit int32) ([]store.CommunityBlobRef, error) {
	rows, err := r.r.ListCommunityBlobRefsOfDeletedCommunities(ctx, sqlitedb.ListCommunityBlobRefsOfDeletedCommunitiesParams{MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return communityBlobRefs(rows)
}

// Asset edits (00072_asset_edits.sql, store.CommunityAssets).

func (r *Repo) PutAssetEdit(ctx context.Context, e store.AssetEdit, base uint64) (uint64, error) {
	if base >= math.MaxInt64 {
		return 0, store.ErrConflict // no stored rev has a successor there
	}
	var n int64
	var err error
	if base == 0 {
		n, err = r.w.InsertAssetEdit(ctx, sqlitedb.InsertAssetEditParams{
			CommunityID: e.Community, BlobID: e.Blob[:], EditorUser: e.EditorUser, EditorDevice: e.EditorDevice,
			EditedAt: e.EditedAt, Sealed: e.Sealed,
		})
	} else {
		n, err = r.w.ReplaceAssetEdit(ctx, sqlitedb.ReplaceAssetEditParams{
			CommunityID: e.Community, BlobID: e.Blob[:], EditorUser: e.EditorUser, EditorDevice: e.EditorDevice,
			EditedAt: e.EditedAt, Sealed: e.Sealed, Base: int64(base),
		})
	}
	if err != nil {
		return 0, wrap(err)
	}
	if n == 0 {
		return 0, store.ErrConflict
	}
	return base + 1, nil
}

func (r *Repo) ListAssetEdits(ctx context.Context, community id.ID, kind uint8) ([]store.AssetEdit, error) {
	rows, err := r.r.ListAssetEdits(ctx, sqlitedb.ListAssetEditsParams{CommunityID: community, Kind: int64(kind)})
	if err != nil {
		return nil, wrap(err)
	}
	out := make([]store.AssetEdit, 0, len(rows))
	for _, row := range rows {
		if len(row.BlobID) != 32 {
			return nil, errBlobIDSize
		}
		out = append(out, store.AssetEdit{
			Community: row.CommunityID, Blob: [32]byte(row.BlobID), Rev: uint64(row.Rev),
			EditorUser: row.EditorUser, EditorDevice: row.EditorDevice, EditedAt: row.EditedAt, Sealed: row.Sealed,
		})
	}
	return out, nil
}

// Profile pictures' user blob references (00069_user_avatar_refs.sql, store.UserAvatars).

func userAvatarRef(row sqlitedb.UserAvatarRefs) (store.UserAvatarRef, error) {
	if len(row.BlobID) != 32 {
		return store.UserAvatarRef{}, errBlobIDSize
	}
	ref := store.UserAvatarRef{
		UserID: row.UserID, UploaderDevice: row.UploaderDevice, Size: row.Size, CreatedAt: row.CreatedAt,
		ConfirmedAt: ptrInt64(row.ConfirmedAt),
	}
	copy(ref.BlobID[:], row.BlobID)
	return ref, nil
}

func userAvatarRefs(rows []sqlitedb.UserAvatarRefs) ([]store.UserAvatarRef, error) {
	out := make([]store.UserAvatarRef, 0, len(rows))
	for _, row := range rows {
		ref, err := userAvatarRef(row)
		if err != nil {
			return nil, err
		}
		out = append(out, ref)
	}
	return out, nil
}

// LockUserAvatars reads the live account row inside the write transaction. SQLite needs no row lock: the
// transaction is BEGIN IMMEDIATE on the one-connection write pool, so it already excludes every other writer.
func (r *Repo) LockUserAvatars(ctx context.Context, user id.ID) error {
	if !r.inTx {
		return errors.New("store: LockUserAvatars outside a transaction")
	}
	_, err := r.w.LockUserAvatars(ctx, sqlitedb.LockUserAvatarsParams{UserID: user})
	return wrap(err)
}

func (r *Repo) PutUserAvatarRef(ctx context.Context, ref store.UserAvatarRef) (bool, error) {
	n, err := r.w.PutUserAvatarRef(ctx, sqlitedb.PutUserAvatarRefParams{
		BlobID: ref.BlobID[:], UserID: ref.UserID, UploaderDevice: ref.UploaderDevice, Size: ref.Size, CreatedAt: ref.CreatedAt,
	})
	if err != nil {
		return false, wrap(err)
	}
	return n == 1, nil
}

func (r *Repo) CountUserAvatarRefs(ctx context.Context, user id.ID) (int, error) {
	n, err := r.r.CountUserAvatarRefs(ctx, sqlitedb.CountUserAvatarRefsParams{UserID: user})
	return int(n), wrap(err)
}

func (r *Repo) GetUserAvatarRef(ctx context.Context, user id.ID, blob [32]byte) (store.UserAvatarRef, error) {
	row, err := r.r.GetUserAvatarRef(ctx, sqlitedb.GetUserAvatarRefParams{UserID: user, BlobID: blob[:]})
	if err != nil {
		return store.UserAvatarRef{}, wrap(err)
	}
	return userAvatarRef(row)
}

func (r *Repo) ConfirmUserAvatarRef(ctx context.Context, user id.ID, blob [32]byte, now int64) error {
	n, err := r.w.ConfirmUserAvatarRef(ctx, sqlitedb.ConfirmUserAvatarRefParams{At: now, UserID: user, BlobID: blob[:]})
	if err != nil {
		return wrap(err)
	}
	if n == 0 {
		return store.ErrNotFound
	}
	return nil
}

func (r *Repo) DeleteUserAvatarRef(ctx context.Context, user id.ID, blob [32]byte) error {
	return wrap(r.w.DeleteUserAvatarRef(ctx, sqlitedb.DeleteUserAvatarRefParams{UserID: user, BlobID: blob[:]}))
}

func (r *Repo) ListUserAvatarRefs(ctx context.Context, user id.ID, withPending bool) ([]store.UserAvatarRef, error) {
	var rows []sqlitedb.UserAvatarRefs
	var err error
	if withPending {
		rows, err = r.r.ListOwnUserAvatarRefs(ctx, sqlitedb.ListOwnUserAvatarRefsParams{UserID: user})
	} else {
		rows, err = r.r.ListUserAvatarRefs(ctx, sqlitedb.ListUserAvatarRefsParams{UserID: user})
	}
	if err != nil {
		return nil, wrap(err)
	}
	return userAvatarRefs(rows)
}

func (r *Repo) ListPendingUserAvatarRefs(ctx context.Context, before int64, limit int32) ([]store.UserAvatarRef, error) {
	rows, err := r.r.ListPendingUserAvatarRefs(ctx, sqlitedb.ListPendingUserAvatarRefsParams{Before: before, MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return userAvatarRefs(rows)
}

func (r *Repo) ListUserAvatarRefsOfGoneUsers(ctx context.Context, limit int32) ([]store.UserAvatarRef, error) {
	rows, err := r.r.ListUserAvatarRefsOfGoneUsers(ctx, sqlitedb.ListUserAvatarRefsOfGoneUsersParams{MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return userAvatarRefs(rows)
}

func (r *Repo) UsersShareCommunityOrDM(ctx context.Context, requester, owner id.ID) (bool, error) {
	n, err := r.r.UsersShareCommunityOrDM(ctx, sqlitedb.UsersShareCommunityOrDMParams{Requester: requester, Owner: owner})
	if err != nil {
		return false, wrap(err)
	}
	return n > 0, nil
}
