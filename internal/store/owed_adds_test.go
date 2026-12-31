package store_test

import (
	"context"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The rows kept for a Remove owed to a device taken in without a Welcome go once nothing is owed, a bounded number at a
// time, on both engines; every other row stays.
func TestSettledOwedAddsAreDeleted(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			g := seedGroup(ctx, t, repo, 1_000)
			owed, settled, again := id.New(), id.New(), id.New()
			// owed holds the leaf its Add brought in; settled's is gone; again holds a leaf of a later membership.
			removed := uint64(7)
			member := func(leaf uint32, device id.ID, added uint64, removed *uint64) store.MemberRow {
				return store.MemberRow{GroupID: g.GroupID, LeafIndex: leaf, UserID: id.New(), DeviceID: device,
					SignatureKey: make([]byte, 32), AddedEpoch: added, RemovedEpoch: removed}
			}
			if err := repo.ReplaceMembers(ctx, g.GroupID, 8, []store.MemberRow{
				member(0, owed, 6, nil), member(1, settled, 6, &removed), member(2, again, 8, nil),
			}); err != nil {
				t.Fatalf("ReplaceMembers: %v", err)
			}
			void := int64(1_500)
			put := func(ref string, device id.ID, kind uint8, ttl uint64, voidAt *int64) {
				t.Helper()
				if err := repo.PutProposal(ctx, store.ProposalRow{GroupID: g.GroupID, Ref: []byte(ref), Epoch: 5, Kind: kind,
					TargetDevice: &device, ActionID: id.New(), IssuedAt: 1_000, TTL: ttl, VoidAt: voidAt}); err != nil {
					t.Fatalf("PutProposal(%s): %v", ref, err)
				}
			}
			put("owed", owed, 1, 0, &void)
			put("settled", settled, 1, 0, &void)
			put("again", again, 1, 0, &void)
			put("an Add that runs", settled, 1, 30, &void)
			put("a live Add", settled, 1, 0, nil)
			put("a Remove of TTL 0", settled, 3, 0, &void)
			refs := func() map[string]bool {
				t.Helper()
				rows, err := repo.ListProposals(ctx, g.GroupID, 5, true)
				if err != nil {
					t.Fatalf("ListProposals: %v", err)
				}
				out := map[string]bool{}
				for _, r := range rows {
					out[string(r.Ref)] = true
				}
				return out
			}
			if n, err := repo.DeleteSettledOwedAdds(ctx, 1); err != nil || n != 1 {
				t.Fatalf("a limit of 1: %d, %v", n, err)
			}
			if n, err := repo.DeleteSettledOwedAdds(ctx, 100); err != nil || n != 1 {
				t.Fatalf("the rest: %d, %v; want 1", n, err)
			}
			left := refs()
			for _, ref := range []string{"settled", "again"} {
				if left[ref] {
					t.Errorf("the row %q is kept", ref)
				}
			}
			for _, ref := range []string{"owed", "an Add that runs", "a live Add", "a Remove of TTL 0"} {
				if !left[ref] {
					t.Errorf("the row %q is deleted", ref)
				}
			}
			if err := repo.CloseGroup(ctx, g.GroupID, 2_000); err != nil {
				t.Fatalf("CloseGroup: %v", err)
			}
			if n, err := repo.DeleteSettledOwedAdds(ctx, 100); err != nil || n != 1 || refs()["owed"] {
				t.Fatalf("after the close: %d, %v; want the owed row deleted", n, err)
			}
		})
	}
}
