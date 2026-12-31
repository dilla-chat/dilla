package store_test

import (
	"bytes"
	"context"
	"errors"
	"math"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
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

// seedSoundRef writes a blob and uploader's confirmed reference of asset kind kind to it.
func seedSoundRef(ctx context.Context, t *testing.T, repo store.Repository, community, uploader id.ID, sum [32]byte, kind uint8) {
	t.Helper()
	if err := repo.PutBlob(ctx, store.BlobRow{BlobID: sum[:], Size: 7, StorageRef: "fs:x", Created: 1}); err != nil {
		t.Fatalf("PutBlob: %v", err)
	}
	if _, err := repo.PutCommunityBlobRef(ctx, store.CommunityBlobRef{BlobID: sum, CommunityID: community, UploaderUser: uploader,
		UploaderDevice: id.New(), Kind: kind, Size: 7, CreatedAt: 5}); err != nil {
		t.Fatalf("PutCommunityBlobRef: %v", err)
	}
	if err := repo.ConfirmCommunityBlobRef(ctx, community, sum, 6); err != nil {
		t.Fatalf("ConfirmCommunityBlobRef: %v", err)
	}
}

func sameEdit(a, b store.AssetEdit) bool {
	return a.Community == b.Community && a.Blob == b.Blob && a.Rev == b.Rev && a.EditorUser == b.EditorUser &&
		a.EditorDevice == b.EditorDevice && a.EditedAt == b.EditedAt && bytes.Equal(a.Sealed, b.Sealed)
}

// A sound's edit on both engines: one row per reference, replaced only by an edit made on the stored rev; the
// list is per community and kind, by blob_id; an edit goes with its reference, however that goes.
func TestAssetEditStore(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid, other := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo)
			ada, mira := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			horn, rim, emoji := [32]byte(digest(0xe2)), [32]byte(digest(0xe1)), [32]byte(digest(0xe3))
			seedSoundRef(ctx, t, repo, cid, ada, horn, 0)
			seedSoundRef(ctx, t, repo, cid, ada, rim, 0)
			seedSoundRef(ctx, t, repo, cid, ada, emoji, 3)
			seedSoundRef(ctx, t, repo, other, ada, horn, 0)
			edit := func(c id.ID, sum [32]byte, by id.ID, at int64, sealed string) store.AssetEdit {
				return store.AssetEdit{Community: c, Blob: sum, EditorUser: by, EditorDevice: id.New(), EditedAt: at, Sealed: []byte(sealed)}
			}
			list := func(c id.ID, kind uint8) []store.AssetEdit {
				t.Helper()
				rows, err := repo.ListAssetEdits(ctx, c, kind)
				if err != nil {
					t.Fatalf("ListAssetEdits: %v", err)
				}
				return rows
			}
			first := edit(cid, horn, ada, 1_000, "first")
			if _, err := repo.PutAssetEdit(ctx, first, 1); !errors.Is(err, store.ErrConflict) {
				t.Fatalf("an edit on rev 1 of an unedited sound = %v, want ErrConflict", err)
			}
			if rev, err := repo.PutAssetEdit(ctx, first, 0); err != nil || rev != 1 {
				t.Fatalf("the first edit = %d, %v; want 1", rev, err)
			}
			second := edit(cid, horn, mira, 2_000, "second")
			for _, stale := range []uint64{0, 2, math.MaxInt64, math.MaxInt64 + 1, math.MaxUint64} {
				if _, err := repo.PutAssetEdit(ctx, second, stale); !errors.Is(err, store.ErrConflict) {
					t.Fatalf("an edit on rev %d of a sound at rev 1 = %v, want ErrConflict", stale, err)
				}
			}
			first.Rev = 1
			if rows := list(cid, 0); len(rows) != 1 || !sameEdit(rows[0], first) {
				t.Fatalf("after refused edits the list = %+v, want the first alone", rows)
			}
			if rev, err := repo.PutAssetEdit(ctx, second, 1); err != nil || rev != 2 {
				t.Fatalf("the second edit = %d, %v; want 2", rev, err)
			}
			if _, err := repo.PutAssetEdit(ctx, edit(cid, rim, ada, 3_000, "rim"), 0); err != nil {
				t.Fatal(err)
			}
			if _, err := repo.PutAssetEdit(ctx, edit(other, horn, ada, 4_000, "other"), 0); err != nil {
				t.Fatal(err)
			}
			second.Rev = 2
			if rows := list(cid, 0); len(rows) != 2 || rows[0].Blob != rim || !sameEdit(rows[1], second) {
				t.Fatalf("the list = %+v, want both sounds by blob_id, the second edit whole", rows)
			}
			if rows := list(cid, 3); len(rows) != 0 {
				t.Fatalf("the list of kind 3 = %+v, want none", rows)
			}

			// 16 at once on one rev: one lands.
			var wg sync.WaitGroup
			errs := make([]error, 16)
			for i := range errs {
				wg.Go(func() { _, errs[i] = repo.PutAssetEdit(ctx, edit(cid, horn, mira, 5_000, "race"), 2) })
			}
			wg.Wait()
			landed := 0
			for _, err := range errs {
				if err == nil {
					landed++
				} else if !errors.Is(err, store.ErrConflict) {
					t.Fatalf("a racing edit = %v, want ErrConflict", err)
				}
			}
			if landed != 1 {
				t.Fatalf("%d of 16 racing edits landed, want 1", landed)
			}

			// The delete of one reference, and the purge of a blob, take their edits.
			if err := repo.DeleteCommunityBlobRef(ctx, cid, horn); err != nil {
				t.Fatal(err)
			}
			if rows := list(cid, 0); len(rows) != 1 || rows[0].Blob != rim {
				t.Fatalf("after the reference went the list = %+v, want the other sound's edit", rows)
			}
			if rows := list(other, 0); len(rows) != 1 {
				t.Fatalf("the other community's edit went too: %+v", rows)
			}
			if _, err := repo.PutAssetEdit(ctx, second, 0); err == nil {
				t.Fatal("an edit without its reference was stored")
			}
			if _, err := repo.DeleteAllBlobRefs(ctx, horn[:]); err != nil {
				t.Fatal(err)
			}
			if rows := list(other, 0); len(rows) != 0 {
				t.Fatalf("a purge left an edit: %+v", rows)
			}
			// The same sound added again starts without an edit.
			seedSoundRef(ctx, t, repo, cid, ada, horn, 0)
			if rev, err := repo.PutAssetEdit(ctx, first, 0); err != nil || rev != 1 {
				t.Fatalf("the first edit of a sound added again = %d, %v; want 1", rev, err)
			}
		})
	}
}
