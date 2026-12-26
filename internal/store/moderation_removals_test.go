package store_test

import (
	"bytes"
	"context"
	"errors"
	"reflect"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestModerationRemovalReceiptAndFeedAreDurableAndAtomic(t *testing.T) {
	ctx := context.Background()
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			community := seedCommunity(ctx, t, repo)
			user := seedUser(ctx, t, repo)
			device := store.DeviceRow{ID: id.New(), UserID: user.ID, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, Tier: 0, SignerTier: 0, Created: 100, LastSeen: 100}
			if err := repo.CreateDevice(ctx, device); err != nil {
				t.Fatal(err)
			}
			group := id.New()
			if err := repo.CreateGroup(ctx, store.GroupRow{GroupID: group, Binding: []byte{0x80}, Kind: 0, CommunityID: &community, TargetID: id.New(), Ciphersuite: 1, Epoch: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 100}); err != nil {
				t.Fatal(err)
			}
			message := store.AppMessageRow{GroupID: group, Seq: 1, UploaderDevice: device.ID, Blob: []byte("ciphertext"), FrankingTag: make([]byte, 32), Created: 101, FrankingKeyID: id.New()}
			if err := repo.PutAppMessage(ctx, message); err != nil {
				t.Fatal(err)
			}
			message.Seq = 2
			if err := repo.PutAppMessage(ctx, message); err != nil {
				t.Fatal(err)
			}
			v := store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(), CommunityID: community, GroupID: group, TargetSequence: 1, Proof: []byte{1, 2}, Signature: make([]byte, 64), AcceptedAt: 102}
			var got store.ModerationRemovalRow
			if err := repo.Tx(ctx, func(tx store.Repository) error {
				var err error
				got, err = tx.AcceptModerationRemoval(ctx, v)
				return err
			}); err != nil || got.Revision != 1 {
				t.Fatalf("accept = %+v, %v", got, err)
			}
			row, err := repo.GetAppMessage(ctx, group, 1)
			if err != nil || row.DeletedAt == nil || len(row.Blob) != 0 {
				t.Fatalf("target after accept = %+v, %v", row, err)
			}
			page, err := repo.ListModerationRemovals(ctx, group, 0, 10)
			if err != nil || len(page.Rows) != 1 || page.Rows[0].Revision != 1 || page.NextRevision != 1 {
				t.Fatalf("feed = %+v, %v", page, err)
			}
			byRequest, err := repo.GetModerationRemovalByRequest(ctx, v.RequestID)
			if err != nil || byRequest.ActionID != got.ActionID || byRequest.GroupID != group || byRequest.Revision != got.Revision {
				t.Fatalf("lookup by accepted request = %+v, %v", byRequest, err)
			}
			if _, err := repo.GetModerationRemovalByRequest(ctx, id.New()); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("unknown removal request = %v", err)
			}
			if _, err := repo.AcceptModerationRemoval(ctx, v); err == nil {
				t.Fatal("accept outside transaction succeeded")
			}
			abort := errors.New("rollback")
			v.RequestID = id.New()
			v.TargetSequence = 2
			if err := repo.Tx(ctx, func(tx store.Repository) error {
				if _, err := tx.AcceptModerationRemoval(ctx, v); err != nil {
					return err
				}
				return abort
			}); !errors.Is(err, abort) {
				t.Fatalf("rollback = %v", err)
			}
			page, err = repo.ListModerationRemovals(ctx, group, 0, 10)
			if err != nil || len(page.Rows) != 1 || page.NextRevision != 1 {
				t.Fatalf("rolled back feed = %+v, %v", page, err)
			}
		})
	}
}

// A removal whose target retention has pruned is accepted from the fingerprint row the prune leaves, once. A target
// the instance holds nothing of, and one that is already a tombstone, are ErrNotFound and take no revision.
func TestAModerationRemovalOfAPrunedMessageNeedsItsFingerprint(t *testing.T) {
	ctx := context.Background()
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newPrunedMessages(ctx, t, repo)
			accept := func(seq uint64) (store.ModerationRemovalRow, error) {
				var got store.ModerationRemovalRow
				err := repo.Tx(ctx, func(tx store.Repository) error {
					var err error
					got, err = tx.AcceptModerationRemoval(ctx, store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(),
						CommunityID: f.community, GroupID: f.group, TargetSequence: seq, Proof: []byte{1, 2},
						Signature: make([]byte, 64), AcceptedAt: 102})
					return err
				})
				return got, err
			}
			if _, err := accept(f.noFingerprint); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a removal of a pruned message with no fingerprint = %v, want ErrNotFound", err)
			}
			if _, err := accept(f.tombstone); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a removal of a tombstone that has a fingerprint = %v, want ErrNotFound", err)
			}
			got, err := accept(f.pruned)
			if err != nil || got.Revision != 1 {
				t.Fatalf("a removal of a pruned message = %+v, %v; want revision 1", got, err)
			}
			if _, err := accept(f.pruned); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a second removal of a pruned message = %v, want ErrNotFound", err)
			}
			page, err := repo.ListModerationRemovals(ctx, f.group, 0, 10)
			if err != nil || len(page.Rows) != 1 || page.Rows[0].TargetSequence != f.pruned || page.Rows[0].ActionID != got.ActionID {
				t.Fatalf("feed = %+v, %v; want the one accepted removal", page, err)
			}
			if _, err := repo.GetAppMessage(ctx, f.group, f.pruned); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("the removal wrote a message row: %v", err)
			}
		})
	}
}

// FindMessage answers the same origin before and after the prune, the class included, and says which row it read.
func TestFindMessageAnswersFromEitherRow(t *testing.T) {
	ctx := context.Background()
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newPrunedMessages(ctx, t, repo)
			if _, err := store.FindMessage(ctx, repo, f.group, f.noFingerprint); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a pruned message with no fingerprint = %v, want ErrNotFound", err)
			}
			if got, err := store.FindMessage(ctx, repo, f.group, f.tombstone); err != nil || got.Pruned || got.DeletedAt == nil {
				t.Fatalf("a tombstone = %+v, %v; want its delete, from the message row", got, err)
			}
			reaction := uint8(1)
			for i, class := range []*uint8{nil, &reaction} {
				seq := f.tombstone + 1 + uint64(i)
				row := fingerprintOf(f.group, f.channel, seq, 105)
				row.UploaderDevice, row.UploaderUser, row.Class = f.device.ID, f.device.UserID, class
				if err := repo.PutAppMessage(ctx, store.AppMessageRow{GroupID: f.group, Seq: seq, Epoch: row.Epoch, UploaderDevice: row.UploaderDevice,
					Blob: []byte("ciphertext"), CommitmentC: row.CommitmentC, FrankingTag: row.FrankingTag, Created: row.RecvTS, FrankingKeyID: row.FrankingKeyID, Class: class}); err != nil {
					t.Fatal(err)
				}
				if err := repo.PutFingerprint(ctx, row); err != nil {
					t.Fatal(err)
				}
				var origins []store.MessageOrigin
				for _, pruned := range []bool{false, true} {
					if pruned {
						if _, err := repo.PruneAppMessages(ctx, f.group, seq, 0, 0); err != nil {
							t.Fatal(err)
						}
					}
					got, err := store.FindMessage(ctx, repo, f.group, seq)
					if err != nil || got.Pruned != pruned || !reflect.DeepEqual(got.Class, class) || got.DeletedAt != nil {
						t.Fatalf("message %d, pruned %v = %+v, %v", seq, pruned, got, err)
					}
					if author, err := got.Author(ctx, repo); err != nil || author != f.device.UserID {
						t.Fatalf("message %d, pruned %v: author %v, %v; want %v", seq, pruned, author, err, f.device.UserID)
					}
					origins = append(origins, got)
				}
				a, b := origins[0], origins[1]
				if a.GroupID != b.GroupID || a.Seq != b.Seq || a.Epoch != b.Epoch || a.UploaderDevice != b.UploaderDevice || a.RecvTS != b.RecvTS ||
					a.FrankingKeyID != b.FrankingKeyID || !bytes.Equal(a.CommitmentC, b.CommitmentC) || !bytes.Equal(a.FrankingTag, b.FrankingTag) {
					t.Fatalf("message %d differs once pruned: %+v, then %+v", seq, a, b)
				}
			}
		})
	}
}

// prunedMessages is a text group whose first two messages were pruned: one stored without a fingerprint row, one with.
// The third is a tombstone the prune has not reached, with its fingerprint row.
type prunedMessages struct {
	community, channel, group        id.ID
	device                           store.DeviceRow
	noFingerprint, pruned, tombstone uint64
}

func newPrunedMessages(ctx context.Context, t *testing.T, repo store.Repository) prunedMessages {
	t.Helper()
	f := prunedMessages{community: seedCommunity(ctx, t, repo), channel: id.New(), group: id.New(), noFingerprint: 1, pruned: 2, tombstone: 3}
	f.device = store.DeviceRow{ID: id.New(), UserID: seedUser(ctx, t, repo).ID, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, Created: 100, LastSeen: 100}
	for _, err := range []error{
		repo.CreateDevice(ctx, f.device),
		repo.CreateChannel(ctx, store.ChannelRow{ID: f.channel, CommunityID: &f.community, Name: "general", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: 100}),
		repo.CreateGroup(ctx, store.GroupRow{GroupID: f.group, Binding: []byte{0x80}, Kind: 0, CommunityID: &f.community, TargetID: f.channel, Ciphersuite: 1, Epoch: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 100}),
	} {
		if err != nil {
			t.Fatal(err)
		}
	}
	for seq := f.noFingerprint; seq <= f.tombstone; seq++ {
		row := fingerprintOf(f.group, f.channel, seq, 101)
		row.UploaderDevice = f.device.ID
		if err := repo.PutAppMessage(ctx, store.AppMessageRow{GroupID: f.group, Seq: seq, Epoch: row.Epoch, UploaderDevice: row.UploaderDevice, Blob: []byte("ciphertext"), CommitmentC: row.CommitmentC, FrankingTag: row.FrankingTag, Created: row.RecvTS, FrankingKeyID: row.FrankingKeyID}); err != nil {
			t.Fatal(err)
		}
		if seq == f.noFingerprint {
			continue
		}
		if err := repo.PutFingerprint(ctx, row); err != nil {
			t.Fatal(err)
		}
	}
	if err := repo.TombstoneAppMessage(ctx, f.group, f.tombstone, 101); err != nil {
		t.Fatal(err)
	}
	if n, err := repo.PruneAppMessages(ctx, f.group, f.pruned, 0, 0); err != nil || n != 2 {
		t.Fatalf("PruneAppMessages = %d, %v; want 2", n, err)
	}
	return f
}
