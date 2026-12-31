package store_test

import (
	"context"
	"errors"
	"reflect"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// seedGroup creates one open text group created at `created`.
func seedGroup(ctx context.Context, t *testing.T, repo store.Repository, created int64) store.GroupRow {
	t.Helper()
	g := store.GroupRow{
		GroupID: id.New(), Binding: []byte{0x80}, Kind: 0, TargetID: id.New(), Ciphersuite: 1,
		ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1,
		Created: created,
	}
	if err := repo.CreateGroup(ctx, g); err != nil {
		t.Fatalf("CreateGroup: %v", err)
	}
	return g
}

func appendHandshake(ctx context.Context, t *testing.T, repo store.Repository, g id.ID, seq uint64, created int64) {
	t.Helper()
	if err := repo.AppendHandshake(ctx, store.HandshakeRow{
		GroupID: g, Seq: seq, Epoch: 1, Kind: 1, Blob: []byte("commit"), Created: created,
	}); err != nil {
		t.Fatalf("AppendHandshake(%d): %v", seq, err)
	}
}

func putMessage(ctx context.Context, t *testing.T, repo store.Repository, g id.ID, seq uint64, created int64, expires *int64) {
	t.Helper()
	if err := repo.PutAppMessage(ctx, store.AppMessageRow{
		GroupID: g, Seq: seq, Epoch: 1, UploaderDevice: id.New(), Blob: []byte("ct"),
		FrankingTag: make([]byte, 32), Size: 2, Created: created, Expires: expires,
	}); err != nil {
		t.Fatalf("PutAppMessage(%d): %v", seq, err)
	}
}

func groupMarks(ctx context.Context, t *testing.T, repo store.Repository, g id.ID) (messages, handshakes uint64) {
	t.Helper()
	row, err := repo.GetGroup(ctx, g)
	if err != nil {
		t.Fatalf("GetGroup: %v", err)
	}
	return row.PrunedBelow, row.HandshakesPruned
}

// The MLS, Messages and Cursors methods the delivery service leans on, on BOTH engines: until the
// final review only the account and auth surface ran against Postgres in CI, so a Postgres-only
// defect in any of these surfaced — if at all — as a delivery-service symptom three packages away.
// Every assertion names what the delivery service relies on.
func TestMLSMessagesAndCursorsConformance(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			t.Run("NextSeq is dense and per group", func(t *testing.T) {
				a, b := seedGroup(ctx, t, repo, 1_000), seedGroup(ctx, t, repo, 1_000)
				for want := uint64(1); want <= 3; want++ {
					got, err := repo.NextSeq(ctx, a.GroupID)
					if err != nil || got != want {
						t.Fatalf("NextSeq(a) = %d, %v; want %d", got, err, want)
					}
				}
				if got, err := repo.NextSeq(ctx, b.GroupID); err != nil || got != 1 {
					t.Fatalf("NextSeq(b) = %d, %v; want 1, its own space", got, err)
				}
				row, err := repo.GetGroup(ctx, a.GroupID)
				if err != nil || row.Seq != 3 {
					t.Fatalf("GetGroup(a).Seq = %d, %v; want the high-water 3", row.Seq, err)
				}
			})

			t.Run("ReplaceMembers rewrites the leaves and GroupsForDevice follows", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				stay, leave := id.New(), id.New()
				member := func(leaf uint32, device id.ID, removed *uint64) store.MemberRow {
					return store.MemberRow{GroupID: g.GroupID, LeafIndex: leaf, UserID: id.New(),
						DeviceID: device, SignatureKey: make([]byte, 32), AddedEpoch: 1, RemovedEpoch: removed}
				}
				if err := repo.ReplaceMembers(ctx, g.GroupID, 1, []store.MemberRow{
					member(0, stay, nil), member(1, leave, nil),
				}); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}
				if ms, err := repo.ListMembers(ctx, g.GroupID); err != nil || len(ms) != 2 {
					t.Fatalf("ListMembers = %v, %v; want two leaves", ms, err)
				}
				removed := uint64(2)
				if err := repo.ReplaceMembers(ctx, g.GroupID, 2, []store.MemberRow{
					member(0, stay, nil), member(1, leave, &removed),
				}); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}
				// ListMembers is the CURRENT tree: a removed leaf is not in it.
				ms, err := repo.ListMembers(ctx, g.GroupID)
				if err != nil || len(ms) != 1 || ms[0].DeviceID != stay {
					t.Fatalf("ListMembers after the removal = %+v, %v; want the one current leaf", ms, err)
				}
				if gs, err := repo.GroupsForDevice(ctx, stay); err != nil || len(gs) != 1 || gs[0] != g.GroupID {
					t.Fatalf("GroupsForDevice(stay) = %v, %v", gs, err)
				}
				if gs, err := repo.GroupsForDevice(ctx, leave); err != nil || len(gs) != 0 {
					t.Fatalf("GroupsForDevice(removed) = %v, %v; want none", gs, err)
				}
			})

			t.Run("ListBarredMembers is the live leaves of quarantined or revoked devices and deleted accounts", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				user := seedUser(ctx, t, repo).ID
				fine, quarantined, revoked, gone := seedDevice(ctx, t, repo, user), seedDevice(ctx, t, repo, user),
					seedDevice(ctx, t, repo, user), seedDevice(ctx, t, repo, user)
				if err := repo.QuarantineDevice(ctx, quarantined, 2_000, "fork quorum"); err != nil {
					t.Fatalf("QuarantineDevice: %v", err)
				}
				for _, d := range []id.ID{revoked, gone} {
					if err := repo.RevokeDevice(ctx, d, 2_000); err != nil {
						t.Fatalf("RevokeDevice: %v", err)
					}
				}
				deleted := seedUser(ctx, t, repo).ID
				left := seedDevice(ctx, t, repo, deleted)
				if err := repo.TombstoneUser(ctx, deleted, 2_000); err != nil {
					t.Fatalf("TombstoneUser: %v", err)
				}
				removed := uint64(2)
				rows := []store.MemberRow{}
				for leaf, d := range []id.ID{fine, quarantined, revoked, gone, left} {
					owner := user
					if d == left {
						owner = deleted
					}
					m := store.MemberRow{GroupID: g.GroupID, LeafIndex: uint32(leaf), UserID: owner, DeviceID: d,
						SignatureKey: make([]byte, 32), AddedEpoch: 1}
					if d == gone {
						m.RemovedEpoch = &removed
					}
					rows = append(rows, m)
				}
				if err := repo.ReplaceMembers(ctx, g.GroupID, 2, rows); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}
				barred, err := repo.ListBarredMembers(ctx, g.GroupID)
				if err != nil || len(barred) != 3 || barred[0].DeviceID != quarantined || barred[0].LeafIndex != 1 ||
					barred[1].DeviceID != revoked || barred[1].LeafIndex != 2 ||
					barred[2].DeviceID != left || barred[2].LeafIndex != 4 {
					t.Fatalf("ListBarredMembers = %+v, %v; want the quarantined leaf 1, the revoked leaf 2 and the deleted account's leaf 4", barred, err)
				}
			})

			t.Run("ListUnwelcomedMembers is the live leaves whose own Add the commit kept", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				user := seedUser(ctx, t, repo).ID
				void := int64(1_500)
				var want id.ID
				var rows []store.MemberRow
				removed := uint64(5)
				for leaf, c := range []struct {
					added, epoch, ttl uint64
					origin            uint8
					removed           *uint64
					void              bool
				}{
					{added: 4, epoch: 3, void: true},                    // owed its Remove
					{added: 5, epoch: 3, void: true},                    // taken again since
					{added: 4, epoch: 3, ttl: 60, void: true},           // an Add that ran out, and a join of its own
					{added: 4, epoch: 3, origin: 1, void: true},         // no Add of the instance
					{added: 4, epoch: 3},                                // not withdrawn
					{added: 4, epoch: 3, void: true, removed: &removed}, // out
				} {
					d := seedDevice(ctx, t, repo, user)
					if leaf == 0 {
						want = d
					}
					rows = append(rows, store.MemberRow{GroupID: g.GroupID, LeafIndex: uint32(leaf), UserID: user, DeviceID: d,
						SignatureKey: make([]byte, 32), AddedEpoch: c.added, RemovedEpoch: c.removed})
					p := store.ProposalRow{GroupID: g.GroupID, Ref: d[:], Epoch: c.epoch, Kind: 1, TargetDevice: &d,
						Origin: c.origin, ActionID: id.New(), IssuedAt: 1_000, TTL: c.ttl}
					if c.void {
						p.VoidAt = &void
					}
					if err := repo.PutProposal(ctx, p); err != nil {
						t.Fatalf("PutProposal: %v", err)
					}
				}
				if err := repo.ReplaceMembers(ctx, g.GroupID, 5, rows); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}
				got, err := repo.ListUnwelcomedMembers(ctx, g.GroupID)
				if err != nil || len(got) != 1 || got[0].DeviceID != want {
					t.Fatalf("ListUnwelcomedMembers = %+v, %v; want leaf 0 alone", got, err)
				}
			})

			t.Run("what an Add reads of its group is what the whole reads answer", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				if err := repo.PutGroupState(ctx, g.GroupID, 4, []byte("state"), []byte("info"), []byte("tree")); err != nil {
					t.Fatalf("PutGroupState: %v", err)
				}
				if err := repo.MarkAllGroupsEpochUnknown(ctx, 2_000); err != nil {
					t.Fatalf("MarkAllGroupsEpochUnknown: %v", err)
				}
				if err := repo.PutQueuedState(ctx, g.GroupID, []byte("queued")); err != nil {
					t.Fatalf("PutQueuedState: %v", err)
				}
				whole, err := repo.GetGroup(ctx, g.GroupID)
				if err != nil || string(whole.PublicGroupState) != "queued" || string(whole.GroupInfoBlob) != "info" ||
					whole.Epoch != 4 || !whole.EpochUnknown {
					t.Fatalf("GetGroup = %+v, %v; want the new state and all else as it was", whole, err)
				}
				whole.PublicGroupState, whole.GroupInfoBlob = nil, nil
				if head, err := repo.GetGroupHead(ctx, g.GroupID); err != nil || !reflect.DeepEqual(head, whole) {
					t.Errorf("GetGroupHead = %+v, %v; want %+v", head, err, whole)
				}

				user := seedUser(ctx, t, repo).ID
				d, other := seedDevice(ctx, t, repo, user), seedDevice(ctx, t, repo, user)
				removed := uint64(4)
				rows := []store.MemberRow{
					{GroupID: g.GroupID, LeafIndex: 0, UserID: user, DeviceID: d, SignatureKey: make([]byte, 32), AddedEpoch: 1, RemovedEpoch: &removed},
					{GroupID: g.GroupID, LeafIndex: 1, UserID: user, DeviceID: d, SignatureKey: make([]byte, 32), AddedEpoch: 4},
					{GroupID: g.GroupID, LeafIndex: 2, UserID: user, DeviceID: other, SignatureKey: make([]byte, 32), AddedEpoch: 1, RemovedEpoch: &removed},
				}
				if err := repo.ReplaceMembers(ctx, g.GroupID, 4, rows); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}
				if m, err := repo.GetLiveLeaf(ctx, g.GroupID, d); err != nil || m.LeafIndex != 1 || m.AddedEpoch != 4 {
					t.Errorf("GetLiveLeaf = %+v, %v; want leaf 1", m, err)
				}
				if _, err := repo.GetLiveLeaf(ctx, g.GroupID, other); !errors.Is(err, store.ErrNotFound) {
					t.Errorf("GetLiveLeaf of a device that is out: %v, want ErrNotFound", err)
				}

				put := func(ref string, epoch uint64, target id.ID) store.ProposalRow {
					p := store.ProposalRow{GroupID: g.GroupID, Ref: []byte(ref), Epoch: epoch, Kind: 1, TargetDevice: &target,
						KeyPackage: []byte("kp"), ActionID: id.New(), IssuedAt: 1_000, TTL: 60}
					if err := repo.PutProposal(ctx, p); err != nil {
						t.Fatalf("PutProposal: %v", err)
					}
					return p
				}
				put("old", 3, d)
				want := []store.ProposalRow{put("live", 4, d), put("void", 4, d)}
				put("other", 4, other)
				at := int64(1_100)
				if err := repo.VoidProposal(ctx, g.GroupID, []byte("void"), at); err != nil {
					t.Fatalf("VoidProposal: %v", err)
				}
				want[1].VoidAt = &at
				if got, err := repo.ListDeviceProposals(ctx, g.GroupID, 4, d); err != nil || !reflect.DeepEqual(got, want) {
					t.Errorf("ListDeviceProposals = %+v, %v; want %+v", got, err, want)
				}
				if got, err := repo.GetProposal(ctx, g.GroupID, []byte("void")); err != nil || !reflect.DeepEqual(got, want[1]) {
					t.Errorf("GetProposal = %+v, %v; want %+v", got, err, want[1])
				}
				if _, err := repo.GetProposal(ctx, g.GroupID, []byte("none")); !errors.Is(err, store.ErrNotFound) {
					t.Errorf("GetProposal of no row: %v, want ErrNotFound", err)
				}
			})

			t.Run("ListGroupsOwedARemove is the open groups with a revoked device that no Remove stands for, deleted accounts first, then newest first", func(t *testing.T) {
				user, deleted := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
				if err := repo.TombstoneUser(ctx, deleted, 1); err != nil {
					t.Fatalf("TombstoneUser: %v", err)
				}
				leaf, live := uint32(0), int64(0)
				// at is when the device was revoked: far in the future, so that no other subtest's device comes between.
				owner := user
				group := func(at int64, change func(g *store.GroupRow)) (store.GroupRow, id.ID) {
					t.Helper()
					g := store.GroupRow{GroupID: id.New(), Binding: []byte{0x80}, TargetID: id.New(), Ciphersuite: 1, Epoch: 3,
						ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 1}
					if change != nil {
						change(&g)
					}
					if err := repo.CreateGroup(ctx, g); err != nil {
						t.Fatalf("CreateGroup: %v", err)
					}
					d := seedDevice(ctx, t, repo, owner)
					if at != live {
						if err := repo.RevokeDevice(ctx, d, at); err != nil {
							t.Fatalf("RevokeDevice: %v", err)
						}
					}
					if err := repo.ReplaceMembers(ctx, g.GroupID, 3, []store.MemberRow{{GroupID: g.GroupID, LeafIndex: leaf, UserID: owner,
						DeviceID: d, SignatureKey: make([]byte, 32), AddedEpoch: 1}}); err != nil {
						t.Fatalf("ReplaceMembers: %v", err)
					}
					return g, d
				}
				remove := func(g store.GroupRow, change func(p *store.ProposalRow)) {
					t.Helper()
					p := store.ProposalRow{GroupID: g.GroupID, Ref: []byte("remove"), Epoch: 3, Kind: 3, TargetLeaf: &leaf, ActionID: id.New(), IssuedAt: 1, TTL: 60} // 3: a Remove (mlswasi.ProposalRemove)
					if change != nil {
						change(&p)
					}
					if err := repo.PutProposal(ctx, p); err != nil {
						t.Fatalf("PutProposal: %v", err)
					}
				}
				const late = int64(4_000_000_000)
				older, _ := group(late, nil)
				newer, _ := group(late+9, func(g *store.GroupRow) { g.Kind = 1 })
				assets, _ := group(late+8, func(g *store.GroupRow) { g.Kind = 4 })
				void, _ := group(late+7, nil)
				remove(void, func(p *store.ProposalRow) { at := int64(5); p.VoidAt = &at })
				members, _ := group(late+6, nil)
				remove(members, func(p *store.ProposalRow) { p.Origin = 1 })
				lastEpoch, _ := group(late+5, nil)
				remove(lastEpoch, func(p *store.ProposalRow) { p.Epoch = 2 })
				otherLeaf, _ := group(late+4, nil)
				remove(otherLeaf, func(p *store.ProposalRow) { l := uint32(7); p.TargetLeaf = &l })
				owner = deleted
				goneFirst, _ := group(1, nil) // revoked before all the others
				goneNewer, _ := group(2, nil)
				owner = user
				want := []id.ID{goneNewer.GroupID, goneFirst.GroupID, newer.GroupID, assets.GroupID, void.GroupID, members.GroupID, lastEpoch.GroupID, otherLeaf.GroupID, older.GroupID}

				// None of these is owed one: a live device, a Remove that stands, a closed group, a group that has to heal
				// first, the two kinds the instance does not govern, a device that has left.
				group(live, nil)
				standing, _ := group(late+20, nil)
				remove(standing, nil)
				closed, _ := group(late+20, nil)
				if err := repo.CloseGroup(ctx, closed.GroupID, 1); err != nil {
					t.Fatalf("CloseGroup: %v", err)
				}
				group(late+20, func(g *store.GroupRow) { g.EpochUnknown = true })
				group(late+20, func(g *store.GroupRow) { g.Kind = 2 })
				group(late+20, func(g *store.GroupRow) { g.Kind = 3 })
				left, _ := group(late+20, nil)
				if err := repo.ReplaceMembers(ctx, left.GroupID, 4, nil); err != nil {
					t.Fatalf("ReplaceMembers: %v", err)
				}

				if got, err := repo.ListGroupsOwedARemove(ctx, 9); err != nil || !slices.Equal(got, want) {
					t.Fatalf("ListGroupsOwedARemove = %v, %v; want %v", got, err, want)
				}
				if got, err := repo.ListGroupsOwedARemove(ctx, 2); err != nil || !slices.Equal(got, want[:2]) {
					t.Fatalf("ListGroupsOwedARemove(2) = %v, %v; want those of the deleted account", got, err)
				}
			})

			t.Run("proposals: put, list live and void, reissue keeps the action", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				leaf := uint32(3)
				action := id.New()
				p := store.ProposalRow{GroupID: g.GroupID, Ref: []byte("ref-1"), Epoch: 0, Kind: 2,
					TargetLeaf: &leaf, Origin: 0, ActionID: action, IssuedAt: 1_000, TTL: 60}
				if err := repo.PutProposal(ctx, p); err != nil {
					t.Fatalf("PutProposal: %v", err)
				}
				if live, err := repo.ListProposals(ctx, g.GroupID, 0, false); err != nil || len(live) != 1 {
					t.Fatalf("ListProposals(live) = %v, %v", live, err)
				}
				fresh := p
				fresh.Ref, fresh.ActionID = []byte("ref-2"), id.New()
				if err := repo.ReissueProposal(ctx, []byte("ref-1"), fresh); err != nil {
					t.Fatalf("ReissueProposal: %v", err)
				}
				live, err := repo.ListProposals(ctx, g.GroupID, 0, false)
				if err != nil || len(live) != 1 || string(live[0].Ref) != "ref-2" || live[0].ActionID != action {
					t.Fatalf("after the reissue = %+v, %v; want ref-2 carrying the original action", live, err)
				}
				if err := repo.VoidProposal(ctx, g.GroupID, []byte("ref-2"), 2_000); err != nil {
					t.Fatalf("VoidProposal: %v", err)
				}
				if live, _ := repo.ListProposals(ctx, g.GroupID, 0, false); len(live) != 0 {
					t.Fatalf("a void proposal is still live: %+v", live)
				}
				all, err := repo.ListProposals(ctx, g.GroupID, 0, true)
				if err != nil || len(all) != 1 || all[0].VoidAt == nil || *all[0].VoidAt != 2_000 {
					t.Fatalf("ListProposals(all) = %+v, %v", all, err)
				}
				if err := repo.DeleteProposals(ctx, g.GroupID, [][]byte{[]byte("ref-2")}); err != nil {
					t.Fatalf("DeleteProposals: %v", err)
				}
				if all, _ := repo.ListProposals(ctx, g.GroupID, 0, true); len(all) != 0 {
					t.Fatalf("a deleted proposal is still listed: %+v", all)
				}
			})

			t.Run("welcomes: one payload, per-device rows, the epoch tree, delivery", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				sum := make([]byte, 32)
				copy(sum, id.New().String())
				if err := repo.PutWelcomePayload(ctx, store.WelcomePayloadRow{
					BlobSHA256: sum, GroupID: g.GroupID, Epoch: 4, Blob: []byte("welcome"), Created: 1_000,
				}); err != nil {
					t.Fatalf("PutWelcomePayload: %v", err)
				}
				if err := repo.PutEpochTree(ctx, store.EpochTreeRow{
					GroupID: g.GroupID, Epoch: 4, RatchetTree: []byte("tree"), TreeHash: make([]byte, 32), Created: 1_000,
				}); err != nil {
					t.Fatalf("PutEpochTree: %v", err)
				}
				alice, bob := id.New(), id.New()
				if err := repo.PutWelcomes(ctx, []store.WelcomeRow{
					{DeviceID: alice, GroupID: g.GroupID, Epoch: 4, CommitSeq: 9, BlobSHA256: sum, Created: 1_000, Expires: 5_000},
					{DeviceID: bob, GroupID: g.GroupID, Epoch: 4, CommitSeq: 9, BlobSHA256: sum, Created: 1_000, Expires: 5_000},
				}); err != nil {
					t.Fatalf("PutWelcomes: %v", err)
				}
				ws, err := repo.ListWelcomes(ctx, alice, 0, 10)
				if err != nil || len(ws) != 1 || string(ws[0].Blob) != "welcome" || string(ws[0].RatchetTree) != "tree" ||
					ws[0].CommitSeq != 9 {
					t.Fatalf("ListWelcomes(alice) = %+v, %v; want the payload joined to its epoch tree", ws, err)
				}
				if err := repo.DeleteWelcome(ctx, alice, ws[0].WelcomeID, 2_000); err != nil {
					t.Fatalf("DeleteWelcome: %v", err)
				}
				if ws, _ := repo.ListWelcomes(ctx, alice, 0, 10); len(ws) != 0 {
					t.Fatalf("an acknowledged Welcome is still pending: %+v", ws)
				}
				if ws, _ := repo.ListWelcomes(ctx, bob, 0, 10); len(ws) != 1 {
					t.Fatalf("bob's Welcome went with alice's acknowledgement: %+v", ws)
				}
				if n, err := repo.PruneWelcomes(ctx, 6_000); err != nil || n < 1 {
					t.Fatalf("PruneWelcomes = %d, %v; want the expired rows gone", n, err)
				}
				if ws, _ := repo.ListWelcomes(ctx, bob, 0, 10); len(ws) != 0 {
					t.Fatalf("an expired Welcome is still listed: %+v", ws)
				}
			})

			t.Run("MinCursor is the lowest eligible cursor", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				if floor, err := repo.MinCursor(ctx, g.GroupID, 0); err != nil || floor != 0 {
					t.Fatalf("MinCursor with no cursors = %d, %v; want 0", floor, err)
				}
				u := seedUser(ctx, t, repo)
				revoked := id.New()
				if err := repo.CreateDevice(ctx, store.DeviceRow{ID: revoked, UserID: u.ID,
					DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, Created: 1_000}); err != nil {
					t.Fatalf("CreateDevice: %v", err)
				}
				if err := repo.RevokeDevice(ctx, revoked, 1_500); err != nil {
					t.Fatalf("RevokeDevice: %v", err)
				}
				for _, c := range []struct {
					device  id.ID
					seq     uint64
					updated int64
				}{
					{id.New(), 7, 2_000}, // eligible, and the floor
					{id.New(), 9, 2_000}, // eligible
					{id.New(), 3, 100},   // idle past the horizon
					{revoked, 1, 2_000},  // revoked
				} {
					if err := repo.PutCursor(ctx, c.device, g.GroupID, c.seq, 1, c.updated); err != nil {
						t.Fatalf("PutCursor: %v", err)
					}
				}
				if floor, err := repo.MinCursor(ctx, g.GroupID, 1_000); err != nil || floor != 7 {
					t.Fatalf("MinCursor = %d, %v; want 7 (the idle and the revoked cursor do not hold it)", floor, err)
				}
			})

			// Who holds the floor (Task 10 and its two fix rounds, 2026-12-24). A current member
			// device holds it while it is SEEN OR ACKNOWLEDGING inside the horizon: its device's
			// last_seen is inside it, or its cursor row's `updated` is. It holds it at its cursor's
			// last_seq, or at 0 with no cursor row in the group. A cursor row whose devices row is
			// missing, or whose device is not a current member of the group, has only its own
			// `updated`. Each case adds one device to a group whose reader holds a fresh cursor at
			// 50, and its own cursor, when it has one, is at 3.
			const (
				horizon  = int64(1_000)
				inside   = int64(2_000)
				outside  = int64(100)
				noDevice = int64(-1)
			)
			type leaf int
			const (
				current   leaf = iota // a current leaf of this group
				removed               // a leaf of this group with removed_epoch set
				none                  // no leaf at all, which is what a committed Remove leaves
				elsewhere             // a current leaf of another group only
			)
			type floorCase struct {
				name        string
				lastSeen    int64 // devices.last_seen, or noDevice for no devices row
				revoked     bool
				disabled    bool  // the device's user is disabled
				leaf        leaf  // the zero value is a current member
				cursorAt    int64 // when its cursor in this group last moved; 0 is no cursor row
				cursorOther bool  // it holds a fresh cursor in another group
				sibling     bool  // another device of its user is a current member, reading at 50
				noReader    bool  // the group has no reader: this device is its only candidate
				want        uint64
			}
			var floorUser, floorDisabledUser store.UserRow
			// floorOf builds the case's rows in a group of its own and answers the group's floor.
			floorOf := func(t *testing.T, c floorCase) uint64 {
				t.Helper()
				if floorUser.ID == (id.ID{}) {
					floorUser, floorDisabledUser = seedUser(ctx, t, repo), seedUser(ctx, t, repo)
					at := int64(1_500)
					if err := repo.SetUserDisabled(ctx, floorDisabledUser.ID, &at); err != nil {
						t.Fatalf("SetUserDisabled: %v", err)
					}
				}
				g := seedGroup(ctx, t, repo, 1_000)
				other := seedGroup(ctx, t, repo, 1_000)
				if !c.noReader {
					if err := repo.PutCursor(ctx, id.New(), g.GroupID, 50, 1, inside); err != nil {
						t.Fatalf("PutCursor: %v", err)
					}
				}
				owner, member := floorUser.ID, id.New()
				if c.disabled {
					owner = floorDisabledUser.ID
				}
				if c.lastSeen != noDevice {
					row := store.DeviceRow{ID: member, UserID: owner, DSKPub: make([]byte, 32),
						CredentialBlob: []byte{1}, LastSeen: c.lastSeen, Created: 1}
					if c.revoked {
						at := int64(1_500)
						row.RevokedAt = &at
					}
					if err := repo.CreateDevice(ctx, row); err != nil {
						t.Fatalf("CreateDevice: %v", err)
					}
				}
				members := map[id.ID][]store.MemberRow{}
				if c.leaf != none {
					row := store.MemberRow{GroupID: g.GroupID, LeafIndex: 0, UserID: owner, DeviceID: member,
						SignatureKey: make([]byte, 32), AddedEpoch: 1}
					switch c.leaf {
					case removed:
						removedAt := uint64(2)
						row.RemovedEpoch = &removedAt
					case elsewhere:
						row.GroupID = other.GroupID
					}
					members[row.GroupID] = append(members[row.GroupID], row)
				}
				if c.sibling {
					// It is seen and its cursor is fresh, so it counts where the reader does and
					// moves no floor by itself.
					sibling := id.New()
					if err := repo.CreateDevice(ctx, store.DeviceRow{ID: sibling, UserID: owner, DSKPub: make([]byte, 32),
						CredentialBlob: []byte{1}, LastSeen: inside, Created: 1}); err != nil {
						t.Fatalf("CreateDevice for the sibling: %v", err)
					}
					members[g.GroupID] = append(members[g.GroupID], store.MemberRow{GroupID: g.GroupID, LeafIndex: 1,
						UserID: owner, DeviceID: sibling, SignatureKey: make([]byte, 32), AddedEpoch: 1})
					if err := repo.PutCursor(ctx, sibling, g.GroupID, 50, 1, inside); err != nil {
						t.Fatalf("PutCursor for the sibling: %v", err)
					}
				}
				for group, rows := range members {
					if err := repo.ReplaceMembers(ctx, group, 2, rows); err != nil {
						t.Fatalf("ReplaceMembers: %v", err)
					}
				}
				if c.cursorAt != 0 {
					if err := repo.PutCursor(ctx, member, g.GroupID, 3, 1, c.cursorAt); err != nil {
						t.Fatalf("PutCursor: %v", err)
					}
				}
				if c.cursorOther {
					if err := repo.PutCursor(ctx, member, other.GroupID, 9, 1, inside); err != nil {
						t.Fatalf("PutCursor in the other group: %v", err)
					}
				}
				floor, err := repo.MinCursor(ctx, g.GroupID, horizon)
				if err != nil {
					t.Fatalf("MinCursor: %v", err)
				}
				return floor
			}

			t.Run("MinCursor counts a current member that is seen or acknowledging", func(t *testing.T) {
				for _, c := range []floorCase{
					// No cursor row in the group: the member counts as 0 while its device is seen.
					{name: "seen, no cursor", lastSeen: inside, want: 0},
					{name: "no cursor in this group, a cursor in another group", lastSeen: inside, cursorOther: true, want: 0},
					{name: "last seen exactly at the horizon, no cursor", lastSeen: horizon, want: 0},
					{name: "last seen one second before the horizon, no cursor", lastSeen: horizon - 1, want: 50},
					{name: "unseen past the horizon", lastSeen: outside, want: 50},
					{name: "removed", lastSeen: inside, leaf: removed, want: 50},
					{name: "revoked", lastSeen: inside, revoked: true, want: 50},
					{name: "disabled user", lastSeen: inside, disabled: true, want: 50},
					{name: "no devices row", lastSeen: noDevice, want: 0},

					// A cursor row: the member holds the floor at its last_seq while EITHER its device
					// was seen or the cursor moved inside the horizon. Neither alone may drop it: in a
					// group silent for 90 days every cursor is idle, and a connection that outlives
					// the horizon acknowledges with a last_seen that is 90 days old.
					{name: "seen, an idle cursor", lastSeen: inside, cursorAt: outside, want: 3},
					{name: "seen, a fresh cursor", lastSeen: inside, cursorAt: inside, want: 3},
					{name: "a member with a fresh cursor and a stale last_seen still holds the floor", lastSeen: outside, cursorAt: inside, want: 3},
					{name: "unseen, an idle cursor", lastSeen: outside, cursorAt: outside, want: 50},
					{name: "last seen exactly at the horizon, an idle cursor", lastSeen: horizon, cursorAt: outside, want: 3},
					{name: "unseen, a cursor moved exactly at the horizon", lastSeen: outside, cursorAt: horizon, want: 3},
					{name: "last seen and cursor both one second before the horizon", lastSeen: horizon - 1, cursorAt: horizon - 1, want: 50},
					{name: "revoked, a fresh cursor", lastSeen: inside, revoked: true, cursorAt: inside, want: 50},
					{name: "disabled user, a fresh cursor", lastSeen: inside, disabled: true, cursorAt: inside, want: 50},

					// Acknowledging is per group: a cursor that moved in another group says nothing
					// about this one, for a member with an idle cursor here and for one with none.
					{name: "unseen, an idle cursor, a fresh cursor in another group", lastSeen: outside, cursorAt: outside, cursorOther: true, want: 50},
					{name: "unseen, no cursor, a fresh cursor in another group", lastSeen: outside, cursorOther: true, want: 50},

					// No reader: the member is the group's only candidate. Before fix round 1 nothing
					// here was counted and the floor was 0, which deletes nothing by cursor; now it
					// is the idle cursor, so this floor ROSE. "Never protects less" is a claim about
					// each counted row, not about every group's floor (MinCursor's comment says why
					// the rise reaches only rows the 30-day window has already deleted).
					{name: "seen, an idle cursor, the only device in the group", lastSeen: inside, cursorAt: outside, noReader: true, want: 3},

					// No devices row: the cursor's own `updated` decides, so an orphan does not hold the
					// floor for ever.
					{name: "no devices row, a fresh cursor", lastSeen: noDevice, cursorAt: inside, want: 3},
					{name: "no devices row, a cursor moved exactly at the horizon", lastSeen: noDevice, cursorAt: horizon, want: 3},
					{name: "no devices row, an idle cursor", lastSeen: noDevice, cursorAt: outside, want: 50},

					// Not a current member of this group: the cursor's own `updated` decides, and being
					// seen adds nothing. Nothing deletes a cursor row when its device leaves.
					{name: "not a member, seen, an idle cursor", lastSeen: inside, leaf: none, cursorAt: outside, want: 50},
					{name: "not a member, unseen, a fresh cursor", lastSeen: outside, leaf: none, cursorAt: inside, want: 3},
					{name: "removed, seen, an idle cursor", lastSeen: inside, leaf: removed, cursorAt: outside, want: 50},
					{name: "a member of another group only, seen, an idle cursor", lastSeen: inside, leaf: elsewhere, cursorAt: outside, want: 50},
					// Membership is the device's own leaf. A device that left keeps its cursor row and
					// can never move it again, so a leaf of another device of its user must not keep
					// that row counting for as long as the device stays connected.
					{name: "not a member, seen, an idle cursor, another device of its user is a member", lastSeen: inside, leaf: none, cursorAt: outside, sibling: true, want: 50},
				} {
					t.Run(c.name, func(t *testing.T) {
						if floor := floorOf(t, c); floor != c.want {
							t.Fatalf("MinCursor = %d; want %d", floor, c.want)
						}
					})
				}
			})

			// The invariant of fix round 2: the floor's rule changed twice on 2026-12-24, and no
			// change may protect LESS. Every device state is listed, the product of
			//
			//   leaf:    current, removed, none, elsewhere
			//   device:  no devices row, or a row that is fine, revoked or of a disabled user,
			//            each of them seen or unseen
			//   cursor:  none, fresh, idle
			//
			// which is 4 x 7 x 3 = 84 states. For each one the two earlier rules are written out
			// as they were: `first` is Task 10 as it merged (a cursor row by its own `updated`, a
			// cursorless member by last_seen), and `round1` is fix round 1 (a member with a devices
			// row by last_seen alone). A state either rule protected must be protected now, and
			// the rule protects nothing else.
			t.Run("MinCursor protects every device state an earlier rule protected", func(t *testing.T) {
				type device struct {
					name              string
					lastSeen          int64
					revoked, disabled bool
				}
				devices := []device{{name: "no devices row", lastSeen: noDevice}}
				for _, d := range []device{{name: "device"}, {name: "revoked device", revoked: true}, {name: "device of a disabled user", disabled: true}} {
					devices = append(devices,
						device{"seen " + d.name, inside, d.revoked, d.disabled},
						device{"unseen " + d.name, outside, d.revoked, d.disabled})
				}
				leaves := []struct {
					name string
					leaf leaf
				}{{"current leaf", current}, {"removed leaf", removed}, {"no leaf", none}, {"leaf elsewhere", elsewhere}}
				cursors := []struct {
					name string
					at   int64
				}{{"no cursor", 0}, {"fresh cursor", inside}, {"idle cursor", outside}}

				states := 0
				var gained, restored []string
				for _, l := range leaves {
					for _, d := range devices {
						for _, cur := range cursors {
							states++
							name := l.name + ", " + d.name + ", " + cur.name
							known := d.lastSeen != noDevice
							barred := d.revoked || d.disabled
							seen := d.lastSeen == inside
							member := l.leaf == current
							// A cursorless member counts by last_seen, or always with no devices row.
							cursorless := cur.at == 0 && member && !barred && (!known || seen)
							first := cursorless || cur.at == inside && !barred
							round1 := cursorless
							if cur.at != 0 && !barred {
								round1 = cur.at == inside
								if member && known {
									round1 = seen
								}
							}
							t.Run(name, func(t *testing.T) {
								floor := floorOf(t, floorCase{lastSeen: d.lastSeen, revoked: d.revoked,
									disabled: d.disabled, leaf: l.leaf, cursorAt: cur.at})
								at := uint64(3) // where the device holds the floor when it holds it
								if cur.at == 0 {
									at = 0
								}
								protected := floor == at
								if !protected && floor != 50 {
									t.Fatalf("MinCursor = %d; want the device's %d or the reader's 50", floor, at)
								}
								if first && !protected {
									t.Fatalf("MinCursor = %d: Task 10 as it merged protected this state at %d, "+
										"and the rule now does not", floor, at)
								}
								if round1 && !protected {
									t.Fatalf("MinCursor = %d: fix round 1 protected this state at %d, "+
										"and the rule now does not", floor, at)
								}
								if protected && !first && !round1 {
									t.Fatalf("MinCursor = %d: no earlier rule protected this state, "+
										"and nothing was meant to add it", floor)
								}
							})
							if round1 && !first {
								gained = append(gained, name)
							}
							if first && !round1 {
								restored = append(restored, name)
							}
						}
					}
				}
				if states != 84 {
					t.Fatalf("%d states listed, want 84", states)
				}
				// The two rules differ in two states. Fix round 1 added the first to Task 10's rule,
				// and dropped the second, which is the one round 2 exists to give back.
				if want := []string{"current leaf, seen device, idle cursor"}; !slices.Equal(gained, want) {
					t.Fatalf("the states only fix round 1 protected = %q; want %q", gained, want)
				}
				if want := []string{"current leaf, unseen device, fresh cursor"}; !slices.Equal(restored, want) {
					t.Fatalf("the states only Task 10 protected = %q; want %q", restored, want)
				}
			})

			t.Run("MarkAllGroupsEpochUnknown and SetGeneration", func(t *testing.T) {
				g := seedGroup(ctx, t, repo, 1_000)
				if err := repo.MarkAllGroupsEpochUnknown(ctx, 9_000); err != nil {
					t.Fatalf("MarkAllGroupsEpochUnknown: %v", err)
				}
				row, err := repo.GetGroup(ctx, g.GroupID)
				if err != nil || !row.EpochUnknown || row.HealDeadline == nil || *row.HealDeadline != 9_000 {
					t.Fatalf("after the restore mark = %+v, %v", row, err)
				}
				if err := repo.ClearEpochUnknown(ctx, g.GroupID); err != nil {
					t.Fatalf("ClearEpochUnknown: %v", err)
				}
				if row, _ := repo.GetGroup(ctx, g.GroupID); row.EpochUnknown || row.HealDeadline != nil {
					t.Fatalf("a healed group kept its flag or deadline: %+v", row)
				}

				// The instance row is one per database and the Postgres leg shares its database
				// across tests (TestRepositoryConformance asserts the generation it bumps), so
				// the generation is exercised inside a transaction that is rolled back.
				errRollback := errors.New("roll back")
				err = repo.Tx(ctx, func(tx store.Repository) error {
					in, err := tx.GetInstance(ctx)
					if errors.Is(err, store.ErrNotFound) {
						in = store.InstanceRow{InstanceID: id.New(), ExternalSenderKeyID: id.New(), KeyHistory: []byte{1},
							FrankingKeyID: id.New(), Generation: 1, PolicyVersion: 1, Created: 1}
						if err := tx.CreateInstance(ctx, in); err != nil {
							t.Errorf("CreateInstance: %v", err)
							return errRollback
						}
					} else if err != nil {
						t.Errorf("GetInstance: %v", err)
						return errRollback
					}
					target := in.Generation + 5
					if err := tx.SetGeneration(ctx, target); err != nil {
						t.Errorf("SetGeneration: %v", err)
					}
					if err := tx.SetGeneration(ctx, target-3); err != nil {
						t.Errorf("SetGeneration(lower): %v", err)
					}
					if got, err := tx.GetInstance(ctx); err != nil || got.Generation != target {
						t.Errorf("generation = %d, %v; want %d, monotone", got.Generation, err, target)
					}
					return errRollback
				})
				if !errors.Is(err, errRollback) {
					t.Fatalf("Tx: %v", err)
				}
			})
		})
	}
}

// Invariant 10's two high-waters record EXACTLY what retention deleted, per group and per stream,
// on both engines: the catch-up's E_PRUNED is decided against them (deviation B20's exact floor).
// A prune that deletes nothing moves nothing, a later prune never walks a mark back, and each
// DELIVERY trigger — the cursor floor and the delivery window — records the highest seq it took.
// An archival expiry deletes without moving the mark (Plan 2 task 8's retention ruling, see
// TestAnArchivalExpiryNeverRaisesThePrunedFloor).
func TestRetentionHighWatersRecordExactlyWhatWasDeleted(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			const day = int64(24 * 60 * 60)
			old, young := seedGroup(ctx, t, repo, 1_000), seedGroup(ctx, t, repo, 1_000)

			// Handshakes: seqs 2 and 5 are old, 9 is young; the other group's are all young.
			appendHandshake(ctx, t, repo, old.GroupID, 2, 1_000)
			appendHandshake(ctx, t, repo, old.GroupID, 5, 1_000)
			appendHandshake(ctx, t, repo, old.GroupID, 9, 40*day)
			appendHandshake(ctx, t, repo, young.GroupID, 3, 40*day)

			n, err := repo.PruneHandshakes(ctx, 10*day)
			if err != nil || n != 2 {
				t.Fatalf("PruneHandshakes = %d, %v; want the two old rows", n, err)
			}
			if _, hs := groupMarks(ctx, t, repo, old.GroupID); hs != 5 {
				t.Errorf("handshakes_pruned_through = %d, want 5, the highest seq deleted", hs)
			}
			if _, hs := groupMarks(ctx, t, repo, young.GroupID); hs != 0 {
				t.Errorf("a group that lost nothing has handshakes_pruned_through = %d, want 0", hs)
			}
			// Nothing more to delete: the mark stays where the deletion put it.
			if n, err := repo.PruneHandshakes(ctx, 10*day); err != nil || n != 0 {
				t.Fatalf("second PruneHandshakes = %d, %v", n, err)
			}
			if _, hs := groupMarks(ctx, t, repo, old.GroupID); hs != 5 {
				t.Errorf("an empty prune moved the mark to %d", hs)
			}

			// Messages: the cursor floor takes seq 3, the delivery window takes seq 4, an archival
			// expiry takes seq 8; seq 6 stays.
			expired := 50 * day
			putMessage(ctx, t, repo, young.GroupID, 3, 45*day, nil)
			putMessage(ctx, t, repo, young.GroupID, 4, 1_000, nil)
			putMessage(ctx, t, repo, young.GroupID, 6, 45*day, nil)
			putMessage(ctx, t, repo, young.GroupID, 8, 45*day, &expired)

			n, err = repo.PruneAppMessages(ctx, young.GroupID, 3, 10*day, 60*day)
			if err != nil || n != 3 {
				t.Fatalf("PruneAppMessages = %d, %v; want seqs 3, 4 and 8", n, err)
			}
			// 4, not 8: seq 6 survives, and a mark at 8 would refuse a catch-up from 5 with
			// E_PRUNED although everything it asks for that still exists is there.
			if msgs, _ := groupMarks(ctx, t, repo, young.GroupID); msgs != 4 {
				t.Errorf("pruned_below = %d, want 4, the highest seq a delivery trigger deleted", msgs)
			}
			rows, err := repo.ListAppMessages(ctx, young.GroupID, 0, 10)
			if err != nil || len(rows) != 1 || rows[0].Seq != 6 {
				t.Fatalf("survivors = %v, %v; want seq 6 alone", rows, err)
			}
			// A later prune under a lower floor deletes nothing and does not walk the mark back.
			if n, err := repo.PruneAppMessages(ctx, young.GroupID, 1, 10*day, 60*day); err != nil || n != 0 {
				t.Fatalf("second PruneAppMessages = %d, %v", n, err)
			}
			if msgs, _ := groupMarks(ctx, t, repo, young.GroupID); msgs != 4 {
				t.Errorf("pruned_below walked back to %d", msgs)
			}
			if msgs, _ := groupMarks(ctx, t, repo, old.GroupID); msgs != 0 {
				t.Errorf("a group whose messages were never pruned has pruned_below = %d", msgs)
			}
		})
	}
}

// The retention ruling of Plan 2 task 8: a per-message archival expiry must never create a hole
// below surviving seqs in the pruned floor. `expires` is not monotone in seq — a community that
// shortens its retention makes newer messages expire before older ones — so a floor raised to the
// highest seq an expiry took would stand ABOVE messages that still exist, and the catch-up would
// answer E_PRUNED for a range it can serve. The choice made: archival deletions are exempt from
// pruned_below. They remove rows; they never move the mark. A catch-up across an expired message
// simply does not return it — the policy deleted it for every device alike, and there is nothing a
// resync could recover.
func TestAnArchivalExpiryNeverRaisesThePrunedFloor(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			g := seedGroup(ctx, t, repo, 1_000)
			early := int64(1_500)
			// The NEWEST message expires first, the older two are retained indefinitely.
			putMessage(ctx, t, repo, g.GroupID, 1, 1_000, nil)
			putMessage(ctx, t, repo, g.GroupID, 2, 1_000, nil)
			putMessage(ctx, t, repo, g.GroupID, 3, 1_000, &early)

			n, err := repo.PruneAppMessages(ctx, g.GroupID, 0, 0, 2_000)
			if err != nil || n != 1 {
				t.Fatalf("PruneAppMessages = %d, %v; want the expired seq 3 alone", n, err)
			}
			if msgs, _ := groupMarks(ctx, t, repo, g.GroupID); msgs != 0 {
				t.Fatalf("pruned_below = %d after an archival expiry; seqs 1 and 2 survive below it", msgs)
			}
			rows, err := repo.ListAppMessages(ctx, g.GroupID, 1, 10)
			if err != nil || len(rows) != 2 || rows[0].Seq != 1 || rows[1].Seq != 2 {
				t.Fatalf("survivors = %v, %v; want seqs 1 and 2", rows, err)
			}

			// A delivery trigger in the same call still records exactly what IT took: the cursor
			// floor takes seq 1, an expiry takes seq 4, and the mark is 1 — seq 2 still survives.
			putMessage(ctx, t, repo, g.GroupID, 4, 1_000, &early)
			n, err = repo.PruneAppMessages(ctx, g.GroupID, 1, 0, 2_000)
			if err != nil || n != 2 {
				t.Fatalf("second PruneAppMessages = %d, %v; want seqs 1 and 4", n, err)
			}
			if msgs, _ := groupMarks(ctx, t, repo, g.GroupID); msgs != 1 {
				t.Fatalf("pruned_below = %d, want 1, the highest seq the cursor floor took", msgs)
			}
			rows, err = repo.ListAppMessages(ctx, g.GroupID, 2, 10)
			if err != nil || len(rows) != 1 || rows[0].Seq != 2 {
				t.Fatalf("survivors = %v, %v; want seq 2", rows, err)
			}
		})
	}
}
