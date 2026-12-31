package ops_test

import (
	"context"
	"errors"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// These tests let a deletion meet other transactions on Postgres, where rows are locked one by one and two transactions
// that take them in different orders end in a deadlock error. SQLite has one writer, so there they cannot meet.

func TestDeleteAccountOnPostgres(t *testing.T) {
	checkDeleteAccount(t, newPostgresOpsHarness(t))
}

// waiting is how many transactions of this test's database wait for a lock.
func (h *opsHarness) waiting(t *testing.T) (n int) {
	t.Helper()
	if err := h.write.QueryRowContext(t.Context(),
		`SELECT COUNT(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'`).Scan(&n); err != nil {
		t.Errorf("pg_stat_activity: %v", err)
	}
	return n
}

// until waits for ok, and reports whether it came true.
func until(t *testing.T, ok func() bool) bool {
	t.Helper()
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); time.Sleep(2 * time.Millisecond) {
		if ok() {
			return true
		}
	}
	return false
}

type deletion struct {
	res ops.DeleteAccountResult
	err error
}

// deletionMeets starts another transaction, lets it do first, starts the deletion of l, waits until the deletion waits
// for a lock of the other, and lets the other do then and commit.
func deletionMeets(t *testing.T, h *opsHarness, l leaver, first, then func(tx store.Repository) error) (deletion, error) {
	t.Helper()
	done := make(chan deletion, 1)
	started := false
	other := h.Repo.Tx(t.Context(), func(tx store.Repository) error {
		if err := first(tx); err != nil {
			return err
		}
		started = true
		go func() {
			res, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{Actor: &l.id})
			done <- deletion{res, err}
		}()
		if !until(t, func() bool { return h.waiting(t) > 0 }) {
			return errors.New("the deletion never waited for the other transaction")
		}
		return then(tx)
	})
	if !started {
		t.Fatalf("the other transaction did not start: %v", other)
	}
	return <-done, other
}

// TestADeletionAndABanDoNotDeadlock: a ban holds the community and then writes a row that names the person. The deletion
// holds the person's row and waits for that community, so its lock must let the ban's row through.
func TestADeletionAndABanDoNotDeadlock(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	from, now := l.homes[0].community, h.Clock.Now().Unix()

	d, ban := deletionMeets(t, h, l, func(tx store.Repository) error {
		return tx.LockCommunity(t.Context(), from)
	}, func(tx store.Repository) error {
		if err := tx.PutBan(t.Context(), store.BanRow{CommunityID: from, UserID: l.id, ByUser: l.otherOwner, Created: now}); err != nil {
			return err
		}
		_, err := ops.EndMembership(t.Context(), tx, from, l.id, now)
		return err
	})
	if d.err != nil || ban != nil {
		t.Fatalf("the deletion: %v; the ban: %v; want both to succeed", d.err, ban)
	}
	if want := []id.ID{l.homes[1].community}; !slices.Equal(d.res.Communities, want) {
		t.Errorf("the deletion ended %v, want %v: the ban ended the other", d.res.Communities, want)
	}
	if n := len(l.homes[0].events(t, h)); n != 1 {
		t.Errorf("the Bot is told %d times that they left, want once", n)
	}
}

// handOver is what POST /v1/communities/{id}/owner does after it has locked the community (internal/api, transfer).
func handOver(t *testing.T, tx store.Repository, community, to id.ID) error {
	t.Helper()
	if _, err := tx.GetMember(t.Context(), community, to); err != nil {
		return err
	}
	return tx.SetCommunityOwner(t.Context(), community, to)
}

// TestADeletionSeesAHandOverThatCommitsMeanwhile: the community is handed to the person while their deletion waits for
// it. The owner read before the lock would say that they own nothing, and the community would be left to nobody.
func TestADeletionSeesAHandOverThatCommitsMeanwhile(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	community := l.homes[1].community
	before := l.account(t, h)

	d, transfer := deletionMeets(t, h, l, func(tx store.Repository) error {
		return tx.LockCommunity(t.Context(), community)
	}, func(tx store.Repository) error { return handOver(t, tx, community, l.id) })
	if transfer != nil {
		t.Fatalf("the hand-over: %v", transfer)
	}
	var owns *ops.OwnsCommunitiesError
	if !errors.As(d.err, &owns) || !slices.Equal(owns.Communities, []id.ID{community}) {
		t.Fatalf("DeleteAccount = %v, want an OwnsCommunitiesError that names the community", d.err)
	}
	l.unchanged(t, h, before)
}

// TestAHandOverToAnAccountBeingDeletedIsRefused is the other order: the deletion holds the community, the hand-over
// waits and then finds no such member.
func TestAHandOverToAnAccountBeingDeletedIsRefused(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	community := l.homes[0].community
	transfer := make(chan error, 1)
	repo := lockedCommunityRepo{h.Repo, sync.OnceFunc(func() {
		go func() {
			transfer <- h.Repo.Tx(t.Context(), func(tx store.Repository) error {
				if err := tx.LockCommunity(t.Context(), community); err != nil {
					return err
				}
				return handOver(t, tx, community, l.id)
			})
		}()
		if !until(t, func() bool { return h.waiting(t) > 0 }) {
			t.Error("the hand-over never waited for the deletion")
		}
	})}
	if _, err := ops.DeleteAccount(t.Context(), repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if err := <-transfer; !errors.Is(err, store.ErrNotFound) {
		t.Errorf("the hand-over = %v, want ErrNotFound", err)
	}
	if row, err := h.Repo.GetCommunity(t.Context(), community); err != nil || row.Owner != l.otherOwner {
		t.Errorf("the community belongs to %s (%v), want its owner unchanged", row.Owner, err)
	}
}

// lockedCommunityRepo runs hook inside the deletion's transaction each time it has locked a community.
type lockedCommunityRepo struct {
	store.Repository
	hook func()
}

func (r lockedCommunityRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(lockedCommunityRepo{tx, r.hook}) })
}

func (r lockedCommunityRepo) LockCommunity(ctx context.Context, community id.ID) error {
	if err := r.Repository.LockCommunity(ctx, community); err != nil {
		return err
	}
	r.hook()
	return nil
}

// TestADeletionEndsAJoinThatCommitsMeanwhile: a join has written its member row and not committed, so the deletion's
// list of communities does not show it. The deletion waits for it and takes that membership too.
func TestADeletionEndsAJoinThatCommitsMeanwhile(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	joined := seedHome(t, h, l.otherOwner)
	d, join := deletionMeets(t, h, l, func(tx store.Repository) error {
		if err := tx.LockCommunity(t.Context(), joined.community); err != nil {
			return err
		}
		return tx.PutMember(t.Context(), store.MemberOfCommunityRow{
			CommunityID: joined.community, UserID: l.id, EpisodeID: joined.episode, Joined: 1,
		})
	}, func(store.Repository) error { return nil })
	if d.err != nil || join != nil {
		t.Fatalf("the deletion: %v; the join: %v; want both to succeed", d.err, join)
	}
	if !slices.Contains(d.res.Communities, joined.community) || len(d.res.Communities) != 3 {
		t.Errorf("the deletion ended %v, want the joined community among three", d.res.Communities)
	}
	if left := communitiesOf(t, h, l.id); len(left) != 0 {
		t.Errorf("still a member of %v", left)
	}
	if n := len(deleteRows(t, h, l.id)); n != 1 {
		t.Errorf("%d audit rows, want 1", n)
	}
}

// TestADeletionAndADeviceListDoNotDeadlock: PUT /v1/users/{id}/device-list (internal/api) writes the list, a row that
// names the person, and then revokes the devices the list no longer trusts. The deletion must not hold a device while it
// waits for that row's transaction.
func TestADeletionAndADeviceListDoNotDeadlock(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	now := h.Clock.Now().Unix()
	d, list := deletionMeets(t, h, l, func(tx store.Repository) error {
		return tx.PutDeviceList(t.Context(), store.DeviceListRow{
			UserID: l.id, Version: 99, Blob: []byte{1}, SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: now,
		})
	}, func(tx store.Repository) error {
		if err := tx.RevokeDevice(t.Context(), l.devices[1], now); err != nil {
			return err
		}
		_, err := tx.DeleteSessionsByDevice(t.Context(), l.devices[1])
		return err
	})
	if d.err != nil || list != nil {
		t.Fatalf("the deletion: %v; the device list: %v; want both to succeed", d.err, list)
	}
	if after := l.account(t, h); after.Sessions != 0 || slices.Contains(d.res.Revoked, l.devices[1]) {
		t.Errorf("%d sessions outlive the account; the deletion revoked %v, want the device of the list left out", after.Sessions, d.res.Revoked)
	}
}

// TestTwoDeletionsMeet: two people who share both communities, and one person deleted twice. Each deletion stops at its
// first community until the other has one too or waits for a lock: with two orders each would then hold what the other
// needs.
func TestTwoDeletionsMeet(t *testing.T) {
	h := newPostgresOpsHarness(t)
	l := seedLeaver(t, h)
	friend, _ := seedFactorUserNamed(t, h, "friend")
	for _, c := range l.homes {
		c.episode = id.New()
		c.settle(t, h, friend, true)
	}
	deleteBoth := func(a, b id.ID) [2]deletion {
		var out [2]deletion
		var wg, atFirst sync.WaitGroup
		atFirst.Add(2)
		both := make(chan struct{})
		go func() { atFirst.Wait(); close(both) }()
		for i, uid := range []id.ID{a, b} {
			arrive := sync.OnceFunc(func() {
				atFirst.Done()
				until(t, func() bool {
					select {
					case <-both:
						return true
					default:
						return h.waiting(t) > 0
					}
				})
			})
			wg.Go(func() {
				defer arrive() // a deletion without communities has none to stop at
				res, err := ops.DeleteAccount(t.Context(), lockedCommunityRepo{h.Repo, arrive}, uid, h.Clock.Now().Unix(), ops.DeleteAccountOptions{})
				out[i] = deletion{res, err}
			})
		}
		wg.Wait()
		return out
	}

	for i, d := range deleteBoth(l.id, friend) {
		if d.err != nil || len(d.res.Communities) != 2 {
			t.Errorf("deletion %d of two people: %+v, %v; want both communities left", i, d.res, d.err)
		}
	}

	twice := seedLeaverAgain(t, h, l)
	devices := 0
	for i, d := range deleteBoth(twice, twice) {
		if d.err != nil {
			t.Errorf("deletion %d of one person: %v", i, d.err)
		}
		devices += len(d.res.Revoked)
	}
	if n := len(deleteRows(t, h, twice)); devices != 2 || n != 1 {
		t.Errorf("one person deleted twice at once: %d devices revoked and %d audit rows, want 2 and 1", devices, n)
	}
}

// seedLeaverAgain is one more person in l's communities.
func seedLeaverAgain(t *testing.T, h *opsHarness, l leaver) id.ID {
	t.Helper()
	uid, _ := seedFactorUserNamed(t, h, "again")
	for _, c := range l.homes {
		c.episode = id.New()
		c.settle(t, h, uid, true)
	}
	return uid
}
