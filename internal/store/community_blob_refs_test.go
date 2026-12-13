package store_test

import (
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/store"
)

// Soundboard Task 5: a community's asset references on both engines. A repeat Put keeps the first
// row, counts and lists are per kind, the list runs by (created_at, blob_id), confirm is idempotent
// and ErrNotFound for no row, a community reference counts as a reference of its blob (the GC and
// quota see it), and a deleted community's references are listed for the sweeper.
func TestCommunityRefStore(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid := seedCommunity(ctx, t, repo)
			other := seedCommunity(ctx, t, repo)
			alice := seedUser(ctx, t, repo).ID
			laptop := seedDevice(ctx, t, repo, alice)
			sums := [][32]byte{[32]byte(digest(0xd3)), [32]byte(digest(0xd1)), [32]byte(digest(0xd2))}
			for _, s := range sums {
				if err := repo.PutBlob(ctx, store.BlobRow{BlobID: s[:], Size: 7, StorageRef: "fs:x", Created: 1}); err != nil {
					t.Fatalf("PutBlob: %v", err)
				}
			}
			put := func(c [16]byte, s [32]byte, kind uint8, at int64) bool {
				t.Helper()
				ok, err := repo.PutCommunityBlobRef(ctx, store.CommunityBlobRef{BlobID: s, CommunityID: c, UploaderUser: alice,
					UploaderDevice: laptop, Kind: kind, Size: 7, CreatedAt: at})
				if err != nil {
					t.Fatalf("PutCommunityBlobRef: %v", err)
				}
				return ok
			}
			if !put(cid, sums[0], 0, 100) || !put(cid, sums[1], 0, 100) || !put(cid, sums[2], 0, 50) {
				t.Fatal("a first Put reported no insert")
			}
			if put(cid, sums[0], 0, 999) {
				t.Fatal("a repeat Put reported an insert")
			}
			if !put(other, sums[0], 0, 10) {
				t.Fatal("another community's Put of the same bytes was refused")
			}
			if n, err := repo.CountCommunityBlobRefs(ctx, cid, 0); err != nil || n != 3 {
				t.Fatalf("CountCommunityBlobRefs = %d, %v; want 3", n, err)
			}
			if n, err := repo.CountCommunityBlobRefs(ctx, cid, 1); err != nil || n != 0 {
				t.Fatalf("CountCommunityBlobRefs kind 1 = %d, %v; want 0", n, err)
			}
			ref, err := repo.GetCommunityBlobRef(ctx, cid, sums[0])
			if err != nil || ref.CreatedAt != 100 || ref.ConfirmedAt != nil || ref.UploaderUser != alice || ref.UploaderDevice != laptop || ref.Size != 7 {
				t.Fatalf("GetCommunityBlobRef = %+v, %v; want the first, pending row", ref, err)
			}
			rows, err := repo.ListCommunityBlobRefs(ctx, cid, 0)
			if err != nil || len(rows) != 3 || rows[0].BlobID != sums[2] || rows[1].BlobID != sums[1] || rows[2].BlobID != sums[0] {
				t.Fatalf("ListCommunityBlobRefs = %+v, %v; want by created_at then blob_id", rows, err)
			}
			if err := repo.ConfirmCommunityBlobRef(ctx, cid, sums[0], 300); err != nil {
				t.Fatalf("ConfirmCommunityBlobRef: %v", err)
			}
			if err := repo.ConfirmCommunityBlobRef(ctx, cid, sums[0], 400); err != nil {
				t.Fatalf("ConfirmCommunityBlobRef again: %v", err)
			}
			if ref, _ := repo.GetCommunityBlobRef(ctx, cid, sums[0]); ref.ConfirmedAt == nil || *ref.ConfirmedAt != 300 {
				t.Fatalf("after two confirms: %+v; want the first confirm's time", ref)
			}
			if err := repo.ConfirmCommunityBlobRef(ctx, cid, [32]byte(digest(0xee)), 1); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("ConfirmCommunityBlobRef of no row = %v, want ErrNotFound", err)
			}
			pending, err := repo.ListPendingCommunityBlobRefs(ctx, 101, 10)
			if err != nil || len(pending) != 3 {
				t.Fatalf("ListPendingCommunityBlobRefs = %+v, %v; want the 3 unconfirmed rows before 101", pending, err)
			}
			if n, err := repo.CountBlobRefs(ctx, sums[0][:]); err != nil || n != 2 {
				t.Fatalf("CountBlobRefs = %d, %v; want both communities' references", n, err)
			}
			if ok, err := repo.UserReferencesBlob(ctx, alice, sums[1][:]); err != nil || !ok {
				t.Fatalf("UserReferencesBlob = %v, %v; want true", ok, err)
			}
			if used, err := repo.UserBlobBytes(ctx, alice); err != nil || used != 21 {
				t.Fatalf("UserBlobBytes = %d, %v; want the 3 distinct blobs, 21 bytes", used, err)
			}
			if err := repo.MarkBlobUnreferenced(ctx, sums[1][:], 500); err != nil {
				t.Fatal(err)
			}
			if row, _ := repo.GetBlob(ctx, sums[1][:]); row.UnrefSince != nil {
				t.Fatal("MarkBlobUnreferenced marked a blob a community references")
			}
			if err := repo.DeleteCommunityBlobRef(ctx, cid, sums[1]); err != nil {
				t.Fatal(err)
			}
			if _, err := repo.GetCommunityBlobRef(ctx, cid, sums[1]); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("after the delete: %v, want ErrNotFound", err)
			}
			if err := repo.SoftDeleteCommunity(ctx, other, 600); err != nil {
				t.Fatal(err)
			}
			gone, err := repo.ListCommunityBlobRefsOfDeletedCommunities(ctx, 10)
			if err != nil || len(gone) != 1 || gone[0].CommunityID != other {
				t.Fatalf("ListCommunityBlobRefsOfDeletedCommunities = %+v, %v; want the deleted community's one", gone, err)
			}
		})
	}
}
