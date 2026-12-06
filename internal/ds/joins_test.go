package ds_test

// Part C wave 4 (Task 20): Options.Joins, the seam a history request is raised through. Every
// accepted commit hands the observer, inside its own transaction, the member rows of the devices it
// added (held no leaf of the group before it); after the transaction commits, JoinsCommitted hears
// the same group and epoch. A commit that adds nobody calls neither, an observer error refuses the
// commit, and a commit that rolls back is never reported.
//
// The committed fixtures hold no commit that adds a device and is accepted (TestACommitWhoseAddsAre
// AllListedPassesTheAddClause stops at the GroupInfo), so a member's row is taken out of mls_members
// before the self-update commits/09.mls: to the delivery service that device holds no leaf until the
// commit's member rewrite puts it back, which is exactly the shape of a device the commit added.

import (
	"context"
	"errors"
	"slices"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

type joinCall struct {
	group   store.GroupRow
	epoch   uint64
	devices []store.MemberRow
}

type recordingJoins struct {
	mu        sync.Mutex
	joined    []joinCall
	committed []joinCall
	// fail, when set, is what JoinedTx answers.
	fail error
	// write, when set, runs inside JoinedTx's transaction.
	write func(ctx context.Context, tx store.Repository) error
}

func (j *recordingJoins) JoinedTx(ctx context.Context, tx store.Repository, g store.GroupRow, epoch uint64, devices []store.MemberRow) error {
	j.mu.Lock()
	j.joined = append(j.joined, joinCall{group: g, epoch: epoch, devices: append([]store.MemberRow(nil), devices...)})
	fail, write := j.fail, j.write
	j.mu.Unlock()
	if write != nil {
		if err := write(ctx, tx); err != nil {
			return err
		}
	}
	return fail
}

func (j *recordingJoins) JoinsCommitted(_ context.Context, g store.GroupRow, epoch uint64) {
	j.mu.Lock()
	defer j.mu.Unlock()
	j.committed = append(j.committed, joinCall{group: g, epoch: epoch})
}

// restartWithJoins rebuilds the delivery service over the same store with a join observer.
func (h *dsHarness) restartWithJoins(j ds.JoinObserver) {
	h.t.Helper()
	if err := h.ds.Shutdown(context.Background()); err != nil {
		h.t.Fatalf("Shutdown: %v", err)
	}
	d, err := ds.New(ds.Options{
		Store: h.repo, Wasm: h.wasm, Gateway: h.gw, Clock: h.clk,
		Keys: testInstanceKeys(h.t), Policy: ds.DefaultPolicy(), Channels: h.channels,
		ACL: h.acl, Joins: j,
	})
	if err != nil {
		h.t.Fatalf("ds.New: %v", err)
	}
	h.t.Cleanup(func() { _ = d.Shutdown(context.Background()) })
	h.ds = d
}

// dropMemberRow takes one member that is not the session's device out of mls_members and answers it.
func dropMemberRow(t *testing.T, h *dsHarness, reg ds.RegisterResult, session auth.Session) store.MemberRow {
	t.Helper()
	ctx := context.Background()
	members, err := h.repo.ListMembers(ctx, reg.GroupID)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	var dropped store.MemberRow
	rest := make([]store.MemberRow, 0, len(members))
	for _, m := range members {
		if dropped.DeviceID.IsZero() && m.DeviceID != session.DeviceID {
			dropped = m
			continue
		}
		rest = append(rest, m)
	}
	if dropped.DeviceID.IsZero() {
		t.Fatal("the fixture group has no member besides the session's device")
	}
	if err := h.repo.ReplaceMembers(ctx, reg.GroupID, 6, rest); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	return dropped
}

func selfUpdateCommit(t *testing.T) ds.CommitRequest {
	return ds.CommitRequest{Epoch: 6, Commit: fixtureFile(t, "commits/09.mls"), GroupInfo: fixtureFile(t, "commits/09.group_info.mls")}
}

func TestACommitHandsTheDevicesItAddsToTheJoinObserver(t *testing.T) {
	h := newDSHarness(t)
	reg, session := h.mustRegister(t)
	joins := &recordingJoins{}
	h.restartWithJoins(joins)
	added := dropMemberRow(t, h, reg, session)

	result, err := h.ds.Commit(context.Background(), session, reg.GroupID, selfUpdateCommit(t))
	if err != nil {
		t.Fatalf("the commit was refused: %v", err)
	}
	joins.mu.Lock()
	defer joins.mu.Unlock()
	if len(joins.joined) != 1 {
		t.Fatalf("JoinedTx was called %d times, want once", len(joins.joined))
	}
	call := joins.joined[0]
	if call.group.GroupID != reg.GroupID || call.epoch != result.Epoch || len(call.devices) != 1 {
		t.Fatalf("JoinedTx heard group %s epoch %d devices %+v; want group %s epoch %d and the one added device",
			call.group.GroupID, call.epoch, call.devices, reg.GroupID, result.Epoch)
	}
	got := call.devices[0]
	if got.DeviceID != added.DeviceID || got.UserID != added.UserID || got.LeafIndex != added.LeafIndex || got.AddedEpoch != result.Epoch {
		t.Fatalf("JoinedTx heard %+v, want device %s of user %s at leaf %d added at epoch %d",
			got, added.DeviceID, added.UserID, added.LeafIndex, result.Epoch)
	}
	if len(joins.committed) != 1 || joins.committed[0].group.GroupID != reg.GroupID || joins.committed[0].epoch != result.Epoch {
		t.Fatalf("JoinsCommitted heard %+v, want group %s at epoch %d once", joins.committed, reg.GroupID, result.Epoch)
	}
}

// A commit that adds no device (every leaf's device held one before) tells the observer nothing: a
// self-update, and with it an own-leaf resync, which keeps its device.
func TestACommitThatAddsNobodyTellsTheJoinObserverNothing(t *testing.T) {
	h := newDSHarness(t)
	reg, session := h.mustRegister(t)
	joins := &recordingJoins{}
	h.restartWithJoins(joins)
	if _, err := h.ds.Commit(context.Background(), session, reg.GroupID, selfUpdateCommit(t)); err != nil {
		t.Fatalf("the commit was refused: %v", err)
	}
	joins.mu.Lock()
	defer joins.mu.Unlock()
	if len(joins.joined) != 0 || len(joins.committed) != 0 {
		t.Fatalf("a commit that added nobody reached the observer: joined %+v committed %+v", joins.joined, joins.committed)
	}
}

// What counts as added: an own-leaf resync (the device lands on another leaf as an external joiner)
// adds nobody, since its device held a leaf; a device that left and comes back is added again, and
// the history request's own unique key (store, api) is what keeps that from raising a second one.
func TestAResyncAddsNobodyAndARejoinAddsItsDevice(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	var state mlswasi.GroupState
	if err := ds.WithGroupForTest(h.ds, ctx, reg.GroupID, func(g *mlswasi.PublicGroup) error {
		var err error
		state, err = g.State(ctx)
		return err
	}); err != nil {
		t.Fatalf("State: %v", err)
	}
	full := slices.Clone(state.Members)
	var cred3 []byte
	for _, m := range full {
		if m.LeafIndex == 3 {
			cred3 = m.CredentialIdentity
		}
	}
	without := func(leaves ...uint32) []mlswasi.Member {
		return slices.DeleteFunc(slices.Clone(full), func(m mlswasi.Member) bool { return slices.Contains(leaves, m.LeafIndex) })
	}
	replace := func(epoch uint64, members []mlswasi.Member, joined ...uint32) []store.MemberRow {
		t.Helper()
		next := state
		next.Members, next.Epoch = members, epoch
		added, err := ds.AddedByReplaceForTest(h.ds, ctx, reg.GroupID, 0, next, joined...)
		if err != nil {
			t.Fatalf("replace at epoch %d: %v", epoch, err)
		}
		return added
	}
	// The resync: leaf 3's device lands on blank leaf 2.
	resynced := append(without(2, 3), mlswasi.Member{LeafIndex: 2, SignatureKey: make([]byte, 32), CredentialIdentity: cred3})
	if added := replace(state.Epoch+1, resynced, 2); len(added) != 0 {
		t.Fatalf("a resync added %+v, want nobody", added)
	}
	// The device leaves, then comes back at leaf 3.
	if added := replace(state.Epoch+2, without(2, 3)); len(added) != 0 {
		t.Fatalf("a removal added %+v, want nobody", added)
	}
	back := append(without(2, 3), mlswasi.Member{LeafIndex: 3, SignatureKey: make([]byte, 32), CredentialIdentity: cred3})
	added := replace(state.Epoch+3, back, 3)
	if len(added) != 1 || added[0].LeafIndex != 3 || added[0].AddedEpoch != state.Epoch+3 {
		t.Fatalf("a re-join added %+v, want leaf 3's device at epoch %d", added, state.Epoch+3)
	}
}

// JoinedTx runs in the commit's transaction: its error refuses the commit, and what it wrote goes
// with a commit that rolls back; neither is reported to JoinsCommitted.
func TestTheJoinObserverFailsClosedWithItsCommit(t *testing.T) {
	errObserver := errors.New("observer refused")
	for _, c := range []struct {
		name string
		fail error
		tx   string
		want error
	}{
		{name: "the observer fails", fail: errObserver, want: errObserver},
		{name: "the transaction fails", tx: "TxCommit", want: errInjected},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			reg, session := h.mustRegister(t)
			joins := &recordingJoins{fail: c.fail, write: func(ctx context.Context, tx store.Repository) error {
				return tx.PutSetting(ctx, "joined-in-tx", []byte{1}, 1)
			}}
			h.restartWithJoins(joins)
			dropMemberRow(t, h, reg, session)
			if c.tx != "" {
				h.failNextTx(c.tx)
			}
			if _, err := h.ds.Commit(context.Background(), session, reg.GroupID, selfUpdateCommit(t)); !errors.Is(err, c.want) {
				t.Fatalf("got %v, want %v", err, c.want)
			}
			group, err := h.repo.GetGroup(context.Background(), reg.GroupID)
			if err != nil || group.Epoch != 6 {
				t.Fatalf("the group is at epoch %d (%v) after the refused commit, want 6", group.Epoch, err)
			}
			if _, err := h.repo.GetSetting(context.Background(), "joined-in-tx"); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("the observer's write outlived the refused commit: %v", err)
			}
			joins.mu.Lock()
			defer joins.mu.Unlock()
			if len(joins.joined) != 1 {
				t.Fatalf("JoinedTx was called %d times, want once", len(joins.joined))
			}
			if len(joins.committed) != 0 {
				t.Fatalf("a refused commit reached JoinsCommitted: %+v", joins.committed)
			}
		})
	}
}
