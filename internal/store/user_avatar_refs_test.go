package store_test

import (
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// Profile pictures Task 2: a user's avatar references on both engines. A repeat Put keeps the first row,
// the count holds pending and confirmed alike, the list shows confirmed references by (confirmed_at,
// blob_id) and the owner's list adds the pending ones first, confirm is idempotent and ErrNotFound for no
// row, an avatar reference counts as a reference of its blob (the GC and the quota see it, a deleted
// account's excluded from the quota), the pending and gone-account listings feed the sweeper, the purge
// removes the references, and the read rule sees a live shared community or DM and nothing else.
func TestUserAvatarRefs(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			alice := seedUser(ctx, t, repo).ID
			bob := seedUser(ctx, t, repo).ID
			laptop := seedDevice(ctx, t, repo, alice)
			sums := [][32]byte{[32]byte(digest(0xa3)), [32]byte(digest(0xa1)), [32]byte(digest(0xa2))}
			for _, s := range sums {
				if err := repo.PutBlob(ctx, store.BlobRow{BlobID: s[:], Size: 9, StorageRef: "fs:x", Created: 1}); err != nil {
					t.Fatalf("PutBlob: %v", err)
				}
			}
			put := func(user id.ID, s [32]byte, at int64) bool {
				t.Helper()
				ok, err := repo.PutUserAvatarRef(ctx, store.UserAvatarRef{BlobID: s, UserID: user, UploaderDevice: laptop,
					Size: 9, CreatedAt: at})
				if err != nil {
					t.Fatalf("PutUserAvatarRef: %v", err)
				}
				return ok
			}
			if !put(alice, sums[0], 100) || !put(alice, sums[1], 100) {
				t.Fatal("a first Put reported no insert")
			}
			if put(alice, sums[0], 999) {
				t.Fatal("a repeat Put reported an insert")
			}
			if !put(bob, sums[0], 10) {
				t.Fatal("another user's Put of the same bytes was refused")
			}
			if n, err := repo.CountUserAvatarRefs(ctx, alice); err != nil || n != 2 {
				t.Fatalf("CountUserAvatarRefs = %d, %v; want 2", n, err)
			}
			ref, err := repo.GetUserAvatarRef(ctx, alice, sums[0])
			if err != nil || ref.CreatedAt != 100 || ref.ConfirmedAt != nil || ref.UserID != alice || ref.UploaderDevice != laptop || ref.Size != 9 {
				t.Fatalf("GetUserAvatarRef = %+v, %v; want the first, pending row", ref, err)
			}
			if _, err := repo.GetUserAvatarRef(ctx, alice, sums[2]); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("GetUserAvatarRef of no row = %v, want ErrNotFound", err)
			}
			if rows, err := repo.ListUserAvatarRefs(ctx, alice, false); err != nil || len(rows) != 0 {
				t.Fatalf("ListUserAvatarRefs before a confirm = %+v, %v; want none", rows, err)
			}
			if err := repo.ConfirmUserAvatarRef(ctx, alice, sums[0], 300); err != nil {
				t.Fatalf("ConfirmUserAvatarRef: %v", err)
			}
			if err := repo.ConfirmUserAvatarRef(ctx, alice, sums[0], 400); err != nil {
				t.Fatalf("ConfirmUserAvatarRef again: %v", err)
			}
			if ref, _ := repo.GetUserAvatarRef(ctx, alice, sums[0]); ref.ConfirmedAt == nil || *ref.ConfirmedAt != 300 {
				t.Fatalf("after two confirms: %+v; want the first confirm's time", ref)
			}
			if err := repo.ConfirmUserAvatarRef(ctx, alice, sums[2], 1); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("ConfirmUserAvatarRef of no row = %v, want ErrNotFound", err)
			}
			rows, err := repo.ListUserAvatarRefs(ctx, alice, false)
			if err != nil || len(rows) != 1 || rows[0].BlobID != sums[0] {
				t.Fatalf("ListUserAvatarRefs = %+v, %v; want the confirmed one only", rows, err)
			}
			own, err := repo.ListUserAvatarRefs(ctx, alice, true)
			if err != nil || len(own) != 2 || own[0].BlobID != sums[1] || own[0].ConfirmedAt != nil || own[1].BlobID != sums[0] {
				t.Fatalf("ListUserAvatarRefs with pending = %+v, %v; want the pending one first", own, err)
			}
			// Two confirmed in the same second sort by blob_id.
			if err := repo.ConfirmUserAvatarRef(ctx, alice, sums[1], 300); err != nil {
				t.Fatal(err)
			}
			if rows, _ := repo.ListUserAvatarRefs(ctx, alice, false); len(rows) != 2 || rows[0].BlobID != sums[1] || rows[1].BlobID != sums[0] {
				t.Fatalf("same-second confirms = %+v; want by blob_id", rows)
			}
			if pending, err := repo.ListPendingUserAvatarRefs(ctx, 101, 10); err != nil || len(pending) != 1 || pending[0].UserID != bob {
				t.Fatalf("ListPendingUserAvatarRefs = %+v, %v; want bob's one unconfirmed row", pending, err)
			}
			if pending, err := repo.ListPendingUserAvatarRefs(ctx, 10, 10); err != nil || len(pending) != 0 {
				t.Fatalf("ListPendingUserAvatarRefs before its creation = %+v, %v; want none", pending, err)
			}
			if n, err := repo.CountBlobRefs(ctx, sums[0][:]); err != nil || n != 2 {
				t.Fatalf("CountBlobRefs = %d, %v; want both users' references", n, err)
			}
			if ok, err := repo.UserReferencesBlob(ctx, alice, sums[1][:]); err != nil || !ok {
				t.Fatalf("UserReferencesBlob = %v, %v; want true", ok, err)
			}
			if ok, err := repo.UserReferencesBlob(ctx, bob, sums[1][:]); err != nil || ok {
				t.Fatalf("UserReferencesBlob of another's picture = %v, %v; want false", ok, err)
			}
			if used, err := repo.UserBlobBytes(ctx, alice); err != nil || used != 18 {
				t.Fatalf("UserBlobBytes = %d, %v; want the 2 distinct blobs, 18 bytes", used, err)
			}
			if err := repo.MarkBlobUnreferenced(ctx, sums[1][:], 500); err != nil {
				t.Fatal(err)
			}
			if row, _ := repo.GetBlob(ctx, sums[1][:]); row.UnrefSince != nil {
				t.Fatal("MarkBlobUnreferenced marked a blob a picture references")
			}
			if err := repo.DeleteUserAvatarRef(ctx, alice, sums[1]); err != nil {
				t.Fatal(err)
			}
			if err := repo.DeleteUserAvatarRef(ctx, alice, sums[1]); err != nil {
				t.Fatalf("a second delete = %v, want nil", err)
			}
			if _, err := repo.GetUserAvatarRef(ctx, alice, sums[1]); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("after the delete: %v, want ErrNotFound", err)
			}
			if err := repo.MarkBlobUnreferenced(ctx, sums[1][:], 500); err != nil {
				t.Fatal(err)
			}
			if collectable, err := repo.ListCollectableBlobs(ctx, 501, 10); err != nil || len(collectable) != 1 || [32]byte(collectable[0].BlobID) != sums[1] {
				t.Fatalf("ListCollectableBlobs = %+v, %v; want the one no picture references", collectable, err)
			}

			// The sweeper's gone accounts: deleted and disabled alike.
			if gone, err := repo.ListUserAvatarRefsOfGoneUsers(ctx, 10); err != nil || len(gone) != 0 {
				t.Fatalf("ListUserAvatarRefsOfGoneUsers with every account live = %+v, %v", gone, err)
			}
			at := int64(600)
			if err := repo.SetUserDisabled(ctx, bob, &at); err != nil {
				t.Fatal(err)
			}
			if gone, err := repo.ListUserAvatarRefsOfGoneUsers(ctx, 10); err != nil || len(gone) != 1 || gone[0].UserID != bob {
				t.Fatalf("ListUserAvatarRefsOfGoneUsers = %+v, %v; want the disabled account's one", gone, err)
			}
			if err := repo.TombstoneUser(ctx, alice, 700); err != nil {
				t.Fatal(err)
			}
			if gone, err := repo.ListUserAvatarRefsOfGoneUsers(ctx, 10); err != nil || len(gone) != 2 {
				t.Fatalf("ListUserAvatarRefsOfGoneUsers = %+v, %v; want the deleted and the disabled account's", gone, err)
			}
			if used, err := repo.UserBlobBytes(ctx, alice); err != nil || used != 0 {
				t.Fatalf("UserBlobBytes of a deleted account = %d, %v; want 0", used, err)
			}
			if n, err := repo.DeleteAllBlobRefs(ctx, sums[0][:]); err != nil || n != 2 {
				t.Fatalf("DeleteAllBlobRefs = %d, %v; want both users' references", n, err)
			}
			if n, err := repo.CountBlobRefs(ctx, sums[0][:]); err != nil || n != 0 {
				t.Fatalf("CountBlobRefs after the purge = %d, %v", n, err)
			}
		})
	}
}

// The read rule's query: a shared live community, or a shared live DM the owner (the second argument) has
// posted in; never a DM only opened or only the requester posted in, a deleted one, a DM the user was
// removed from, or a community channel's members.
func TestUsersShareCommunityOrDM(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			alice := seedUser(ctx, t, repo).ID
			bob := seedUser(ctx, t, repo).ID
			carol := seedUser(ctx, t, repo).ID
			shares := func(a, b id.ID) bool {
				t.Helper()
				ok, err := repo.UsersShareCommunityOrDM(ctx, a, b)
				if err != nil {
					t.Fatalf("UsersShareCommunityOrDM: %v", err)
				}
				return ok
			}
			if shares(alice, bob) {
				t.Fatal("two strangers share a place")
			}
			cid := seedCommunity(ctx, t, repo)
			for _, u := range []id.ID{alice, bob} {
				if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: cid, UserID: u, Joined: 1}); err != nil {
					t.Fatal(err)
				}
			}
			// A community channel's channel_members rows are no DM.
			text := channelIn(cid, 0, 0, 0, "text", 0)
			if err := repo.CreateChannel(ctx, text); err != nil {
				t.Fatal(err)
			}
			for _, u := range []id.ID{alice, carol} {
				if err := repo.PutChannelMember(ctx, text.ID, u, 1); err != nil {
					t.Fatal(err)
				}
			}
			if !shares(alice, bob) || !shares(bob, alice) {
				t.Fatal("two members of a live community share no place")
			}
			if shares(alice, carol) {
				t.Fatal("a community channel's member list counted as a DM")
			}
			if err := repo.SoftDeleteCommunity(ctx, cid, 5); err != nil {
				t.Fatal(err)
			}
			if shares(alice, bob) {
				t.Fatal("a deleted community still counts")
			}
			dm := store.ChannelRow{ID: id.New(), Kind: 3, Name: "dm", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: 1}
			dmGroup := id.New()
			if err := repo.CreateChannel(ctx, dm); err != nil {
				t.Fatal(err)
			}
			for _, u := range []id.ID{alice, carol} {
				if err := repo.PutChannelMember(ctx, dm.ID, u, 1); err != nil {
					t.Fatal(err)
				}
			}
			// carol is the owner: anyone can open a DM with a known user id, so the DM counts only once
			// carol has posted in it.
			seq := uint64(0)
			post := func(user id.ID, class *uint8) {
				t.Helper()
				seq++
				if err := repo.PutFingerprint(ctx, store.FingerprintRow{GroupID: dmGroup, Seq: seq, ChannelID: dm.ID, Epoch: 1,
					UploaderDevice: id.New(), CommitmentC: make([]byte, 32), FrankingTag: make([]byte, 32), RecvTS: int64(seq),
					FrankingKeyID: id.New(), UploaderUser: user, Class: class}); err != nil {
					t.Fatalf("PutFingerprint: %v", err)
				}
			}
			postClass, otherClass := uint8(0), uint8(1)
			if shares(alice, carol) {
				t.Fatal("an open DM the owner never posted in counts")
			}
			post(alice, &postClass)
			if shares(alice, carol) {
				t.Fatal("a DM only the requester posted in counts for the owner's picture")
			}
			if !shares(carol, alice) {
				t.Fatal("a DM alice posted in does not admit carol to alice's picture")
			}
			post(carol, &otherClass)
			if shares(alice, carol) {
				t.Fatal("the owner's non-post upload (class 1) counted as a post")
			}
			post(carol, &postClass)
			if !shares(alice, carol) {
				t.Fatal("a live DM the owner posted in shares no place")
			}
			if err := repo.DeleteChannelMember(ctx, dm.ID, carol); err != nil {
				t.Fatal(err)
			}
			if shares(alice, carol) {
				t.Fatal("a removed DM member still counts")
			}
			if err := repo.PutChannelMember(ctx, dm.ID, carol, 2); err != nil {
				t.Fatal(err)
			}
			if err := repo.DeleteChannel(ctx, dm.ID, 9); err != nil {
				t.Fatal(err)
			}
			if shares(alice, carol) {
				t.Fatal("a deleted DM still counts")
			}
		})
	}
}

// The DM arm on its own, over the partial index message_fingerprints_owner_posts (class 0 or NULL): the
// owner's legacy fingerprint with no class admits the co-member, a class-1 one does not.
func TestUsersShareDMLegacyPost(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			owner := seedUser(ctx, t, repo).ID
			peer := seedUser(ctx, t, repo).ID
			dm := store.ChannelRow{ID: id.New(), Kind: 3, Name: "dm", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: 1}
			if err := repo.CreateChannel(ctx, dm); err != nil {
				t.Fatal(err)
			}
			for _, u := range []id.ID{owner, peer} {
				if err := repo.PutChannelMember(ctx, dm.ID, u, 1); err != nil {
					t.Fatal(err)
				}
			}
			group := id.New()
			seq := uint64(0)
			post := func(class *uint8) {
				t.Helper()
				seq++
				if err := repo.PutFingerprint(ctx, store.FingerprintRow{GroupID: group, Seq: seq, ChannelID: dm.ID, Epoch: 1,
					UploaderDevice: id.New(), CommitmentC: make([]byte, 32), FrankingTag: make([]byte, 32), RecvTS: int64(seq),
					FrankingKeyID: id.New(), UploaderUser: owner, Class: class}); err != nil {
					t.Fatalf("PutFingerprint: %v", err)
				}
			}
			shares := func() bool {
				t.Helper()
				ok, err := repo.UsersShareCommunityOrDM(ctx, peer, owner)
				if err != nil {
					t.Fatalf("UsersShareCommunityOrDM: %v", err)
				}
				return ok
			}
			other := uint8(1)
			post(&other)
			if shares() {
				t.Fatal("the owner's class-1 fingerprint admitted the co-member")
			}
			post(nil)
			if !shares() {
				t.Fatal("the owner's legacy fingerprint with no class did not admit the co-member")
			}
		})
	}
}
