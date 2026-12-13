package sqlite

import (
	"context"
	"errors"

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
		Kind: uint8(row.Kind), Size: row.Size, CreatedAt: row.CreatedAt, ConfirmedAt: ptrInt64(row.ConfirmedAt), //nolint:gosec // G115: kind is CHECKed to 0..255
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
