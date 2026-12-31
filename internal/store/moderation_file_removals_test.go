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

// The feed of file removals counts revisions of its own beside the message removals', takes several entries for one
// message, and gives an id out once on the whole instance. A transaction that fails leaves no row and no gap.
func TestTheFileRemovalFeedStandsApartFromTheMessageFeed(t *testing.T) {
	ctx := context.Background()
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newPrunedMessages(ctx, t, repo)
			other := id.New()
			if err := repo.CreateGroup(ctx, store.GroupRow{GroupID: other, Binding: []byte{0x80}, CommunityID: &f.community, TargetID: id.New(), Ciphersuite: 1, Epoch: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 100}); err != nil {
				t.Fatal(err)
			}
			row := func(group id.ID) store.ModerationRemovalRow {
				return store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(), CommunityID: f.community, GroupID: group,
					TargetSequence: f.pruned, Proof: bytes.Repeat([]byte{1}, 446), Signature: make([]byte, 64), AcceptedAt: 102}
			}
			abort := errors.New("rollback")
			accept := func(v store.ModerationRemovalRow, then error) (got store.ModerationRemovalRow, err error) {
				err = repo.Tx(ctx, func(tx store.Repository) error {
					var err error
					if got, err = tx.AcceptModerationFileRemoval(ctx, v); err != nil {
						return err
					}
					return then
				})
				return got, err
			}

			if err := repo.Tx(ctx, func(tx store.Repository) error {
				v := row(f.group)
				v.Proof = []byte{1}
				_, err := tx.AcceptModerationRemoval(ctx, v)
				return err
			}); err != nil {
				t.Fatalf("a message removal: %v", err)
			}
			messages, err := repo.ListModerationRemovals(ctx, f.group, 0, 10)
			if err != nil || len(messages.Rows) != 1 {
				t.Fatalf("the message feed = %+v, %v", messages, err)
			}

			first, err := accept(row(f.group), nil)
			if err != nil || first.Revision != 1 {
				t.Fatalf("the first file removal = %+v, %v; want revision 1", first, err)
			}
			if _, err := accept(row(f.group), abort); !errors.Is(err, abort) {
				t.Fatalf("the rolled back removal = %v", err)
			}
			second, err := accept(row(f.group), nil)
			if err != nil || second.Revision != 2 {
				t.Fatalf("a second removal from the same message = %+v, %v; want revision 2", second, err)
			}
			if elsewhere, err := accept(row(other), nil); err != nil || elsewhere.Revision != 1 {
				t.Fatalf("the first removal of another group = %+v, %v; want revision 1", elsewhere, err)
			}
			for what, group := range map[string]id.ID{"this group": f.group, "another group": other} {
				again := row(group)
				again.RequestID = first.RequestID
				if _, err := accept(again, nil); !errors.Is(err, store.ErrConflict) {
					t.Fatalf("a used id in %s = %v, want ErrConflict", what, err)
				}
			}
			long := row(f.group)
			long.Proof = append(long.Proof, 1)
			if _, err := accept(long, nil); !errors.Is(err, store.ErrConflict) {
				t.Fatalf("a proof of 447 bytes = %v, want ErrConflict", err)
			}
			if _, err := repo.AcceptModerationFileRemoval(ctx, row(f.group)); err == nil {
				t.Fatal("a file removal outside a transaction was taken")
			}

			page, err := repo.ListModerationFileRemovals(ctx, f.group, 0, 10)
			if err != nil || !reflect.DeepEqual(page, store.ModerationRemovalPage{Rows: []store.ModerationRemovalRow{first, second}, NextRevision: 2}) {
				t.Fatalf("the file feed = %+v, %v; want the two accepted removals", page, err)
			}
			if page, err := repo.ListModerationFileRemovals(ctx, f.group, 1, 1); err != nil || len(page.Rows) != 1 || page.Rows[0].Revision != 2 {
				t.Fatalf("the feed after revision 1 = %+v, %v", page, err)
			}
			if got, err := repo.GetModerationFileRemoval(ctx, f.group, second.RequestID); err != nil || !reflect.DeepEqual(got, second) {
				t.Fatalf("lookup = %+v, %v; want %+v", got, err, second)
			}
			if _, err := repo.GetModerationFileRemoval(ctx, other, second.RequestID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("lookup in another group = %v, want ErrNotFound", err)
			}
			if _, err := repo.GetModerationFileRemoval(ctx, f.group, messages.Rows[0].RequestID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("lookup of a message removal = %v, want ErrNotFound", err)
			}
			for _, want := range []store.ModerationRemovalRow{first, second} {
				if got, err := repo.GetModerationFileRemovalByRequest(ctx, want.RequestID); err != nil || !reflect.DeepEqual(got, want) {
					t.Fatalf("lookup by request = %+v, %v; want %+v", got, err, want)
				}
			}
			for what, request := range map[string]id.ID{"a message removal": messages.Rows[0].RequestID, "an unused id": id.New()} {
				if _, err := repo.GetModerationFileRemovalByRequest(ctx, request); !errors.Is(err, store.ErrNotFound) {
					t.Fatalf("lookup by the request of %s = %v, want ErrNotFound", what, err)
				}
			}
			if _, err := repo.GetModerationRemovalByRequest(ctx, first.RequestID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a file removal among the message removals = %v, want ErrNotFound", err)
			}
			if after, err := repo.ListModerationRemovals(ctx, f.group, 0, 10); err != nil || !reflect.DeepEqual(after, messages) {
				t.Fatalf("the message feed is %+v, %v; want it as it was, %+v", after, err, messages)
			}
		})
	}
}
