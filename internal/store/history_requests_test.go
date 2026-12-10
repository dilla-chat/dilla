package store_test

// Part C wave 4 (Task 20): history_requests, one row per device that gained a channel and wants its
// history, claimed by one sharer (protocol/09 § History). Every case runs on both engines.

import (
	"context"
	"errors"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// historyRequestFixture is one text channel, a joiner with a channel_members row added at 100, and
// two sharers.
type historyRequestFixture struct {
	channel, joiner, device, alice, bob id.ID
}

func newHistoryRequestFixture(ctx context.Context, t *testing.T, repo store.Repository) historyRequestFixture {
	t.Helper()
	f := historyRequestFixture{channel: seedChannel(ctx, t, repo)}
	f.joiner = seedUser(ctx, t, repo).ID
	f.device = seedDevice(ctx, t, repo, f.joiner)
	f.alice = seedUser(ctx, t, repo).ID
	f.bob = seedUser(ctx, t, repo).ID
	if err := repo.PutChannelMember(ctx, f.channel, f.joiner, 100); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	return f
}

func (f historyRequestFixture) request(group id.ID, epoch uint64) store.HistoryRequestRow {
	return store.HistoryRequestRow{
		RequestID: id.New(), ChannelID: f.channel, GroupID: group, JoinerUser: f.joiner, JoinerDevice: f.device,
		JoinEpoch: epoch, MembershipAdded: 100, Created: 1000,
	}
}

func mustPutRequest(ctx context.Context, t *testing.T, repo store.Repository, r store.HistoryRequestRow) {
	t.Helper()
	inserted, err := repo.PutHistoryRequest(ctx, r)
	if err != nil || !inserted {
		t.Fatalf("PutHistoryRequest = %v, %v; want inserted", inserted, err)
	}
}

func mustGetRequest(ctx context.Context, t *testing.T, repo store.Repository, rid id.ID) store.HistoryRequestRow {
	t.Helper()
	got, err := repo.GetHistoryRequest(ctx, rid)
	if err != nil {
		t.Fatalf("GetHistoryRequest: %v", err)
	}
	return got
}

// A request round-trips, a second one for the same device and membership is not inserted, and the
// unique key is per membership: a later membership of the same device raises its own.
func TestHistoryRequestsRoundTripAndAreUniquePerMembership(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			f := newHistoryRequestFixture(ctx, t, repo)
			if added, err := repo.GetChannelMemberAdded(ctx, f.channel, f.joiner); err != nil || added != 100 {
				t.Fatalf("GetChannelMemberAdded = %d, %v; want 100", added, err)
			}
			if _, err := repo.GetChannelMemberAdded(ctx, f.channel, f.alice); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("GetChannelMemberAdded of a non-member = %v, want ErrNotFound", err)
			}
			group := id.New()
			r := f.request(group, 7)
			mustPutRequest(ctx, t, repo, r)
			got := mustGetRequest(ctx, t, repo, r.RequestID)
			if got.ChannelID != f.channel || got.GroupID != group || got.JoinerUser != f.joiner || got.JoinerDevice != f.device ||
				got.JoinEpoch != 7 || got.MembershipAdded != 100 || got.Created != 1000 || got.State != store.HistoryRequestOpen ||
				got.ClaimantUser != nil || got.ClaimantDevice != nil || got.ClaimExpires != nil || got.Claimed != nil || got.PartsBytes != nil {
				t.Fatalf("round trip = %+v, want %+v open and unclaimed", got, r)
			}
			// A resync, a heal or a re-join of the same device under the same membership raises nothing.
			again := f.request(group, 9)
			if inserted, err := repo.PutHistoryRequest(ctx, again); err != nil || inserted {
				t.Fatalf("a second request for the same membership = %v, %v; want not inserted", inserted, err)
			}
			if _, err := repo.GetHistoryRequest(ctx, again.RequestID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("the refused request was stored: %v", err)
			}
			// A later membership is a new request.
			later := f.request(group, 12)
			later.MembershipAdded = 500
			mustPutRequest(ctx, t, repo, later)
			// ListJoinHistoryRequests answers the open requests of one join epoch.
			rows, err := repo.ListJoinHistoryRequests(ctx, group, 7)
			if err != nil || len(rows) != 1 || rows[0].RequestID != r.RequestID {
				t.Fatalf("ListJoinHistoryRequests(7) = %+v, %v; want the one request", rows, err)
			}
			if rows, err := repo.ListJoinHistoryRequests(ctx, group, 9); err != nil || len(rows) != 0 {
				t.Fatalf("ListJoinHistoryRequests(9) = %+v, %v; want none", rows, err)
			}
			if _, err := repo.GetHistoryRequest(ctx, id.New()); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("an unknown request = %v, want ErrNotFound", err)
			}
		})
	}
}

// Exactly one of many racing claims wins; a claim that has not lapsed is not taken over, one that
// has is, and only the claimant whose claim is live finishes the request.
func TestOneClaimantPerRequestInTheStore(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			f := newHistoryRequestFixture(ctx, t, repo)
			r := f.request(id.New(), 3)
			mustPutRequest(ctx, t, repo, r)

			var wins sync.WaitGroup
			results := make([]bool, 8)
			devices := make([]id.ID, len(results))
			for i := range results {
				devices[i] = id.New()
				wins.Add(1)
				go func() {
					defer wins.Done()
					ok, err := repo.ClaimHistoryRequest(ctx, r.RequestID, f.alice, devices[i], 2000, 2600)
					if err != nil {
						t.Errorf("claim %d: %v", i, err)
					}
					results[i] = ok
				}()
			}
			wins.Wait()
			winner := -1
			for i, ok := range results {
				if ok {
					if winner >= 0 {
						t.Fatalf("claims %d and %d both won", winner, i)
					}
					winner = i
				}
			}
			if winner < 0 {
				t.Fatal("no claim won")
			}
			got := mustGetRequest(ctx, t, repo, r.RequestID)
			if got.State != store.HistoryRequestClaimed || got.ClaimantUser == nil || *got.ClaimantUser != f.alice ||
				got.ClaimantDevice == nil || *got.ClaimantDevice != devices[winner] ||
				got.Claimed == nil || *got.Claimed != 2000 || got.ClaimExpires == nil || *got.ClaimExpires != 2600 {
				t.Fatalf("claimed row = %+v", got)
			}
			// Live claim: bob cannot take it, and it is not listed as open.
			if ok, err := repo.ClaimHistoryRequest(ctx, r.RequestID, f.bob, id.New(), 2599, 3199); err != nil || ok {
				t.Fatalf("a claim over a live claim = %v, %v; want refused", ok, err)
			}
			if rows, err := repo.ListOpenHistoryRequests(ctx, 2599, id.ID{}, 100); err != nil || len(rows) != 0 {
				t.Fatalf("open requests under a live claim = %+v, %v; want none", rows, err)
			}
			// A device that is not the claimant cannot finish it.
			if ok, err := repo.FinishHistoryRequest(ctx, r.RequestID, id.New(), 10, 2500); err != nil || ok {
				t.Fatalf("a non-claimant's done = %v, %v; want refused", ok, err)
			}
			// At 2600 the claim has lapsed: it is open again, its claimant cannot finish it, and bob claims it.
			if rows, err := repo.ListOpenHistoryRequests(ctx, 2600, id.ID{}, 100); err != nil || len(rows) != 1 {
				t.Fatalf("open requests after the claim lapsed = %+v, %v; want the request", rows, err)
			}
			if ok, err := repo.FinishHistoryRequest(ctx, r.RequestID, devices[winner], 10, 2600); err != nil || ok {
				t.Fatalf("a lapsed claimant's done = %v, %v; want refused", ok, err)
			}
			bobDevice := id.New()
			if ok, err := repo.ClaimHistoryRequest(ctx, r.RequestID, f.bob, bobDevice, 2600, 3200); err != nil || !ok {
				t.Fatalf("a claim over a lapsed claim = %v, %v; want it taken", ok, err)
			}
			if ok, err := repo.FinishHistoryRequest(ctx, r.RequestID, bobDevice, 4096, 3199); err != nil || !ok {
				t.Fatalf("the claimant's done = %v, %v; want it done", ok, err)
			}
			got = mustGetRequest(ctx, t, repo, r.RequestID)
			if got.State != store.HistoryRequestDone || got.PartsBytes == nil || *got.PartsBytes != 4096 || *got.ClaimantUser != f.bob {
				t.Fatalf("done row = %+v", got)
			}
			// A done request is never claimed again, nor finished twice.
			if ok, err := repo.ClaimHistoryRequest(ctx, r.RequestID, f.alice, id.New(), 9000, 9600); err != nil || ok {
				t.Fatalf("a claim of a done request = %v, %v; want refused", ok, err)
			}
			if ok, err := repo.FinishHistoryRequest(ctx, r.RequestID, bobDevice, 1, 3199); err != nil || ok {
				t.Fatalf("a second done = %v, %v; want refused", ok, err)
			}
		})
	}
}

// The counts the claim limits read: a channel's live claims and their first expiry, and one sharer's
// claims and bytes since a time.
func TestHistoryClaimCountsAndShareUsage(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			f := newHistoryRequestFixture(ctx, t, repo)
			group := id.New()
			var rs []store.HistoryRequestRow
			for i := range 4 {
				r := f.request(group, 3)
				r.JoinerDevice = seedDevice(ctx, t, repo, f.joiner)
				r.MembershipAdded = 100 + int64(i)
				mustPutRequest(ctx, t, repo, r)
				rs = append(rs, r)
			}
			if n, first, err := repo.CountLiveHistoryClaims(ctx, f.channel, 0); err != nil || n != 0 || first != 0 {
				t.Fatalf("no claims = %d, %d, %v", n, first, err)
			}
			aliceDevice := id.New()
			claim := func(r store.HistoryRequestRow, user, device id.ID, now, expires int64) {
				t.Helper()
				if ok, err := repo.ClaimHistoryRequest(ctx, r.RequestID, user, device, now, expires); err != nil || !ok {
					t.Fatalf("claim = %v, %v", ok, err)
				}
				if err := repo.PutHistoryClaim(ctx, r.RequestID, f.channel, user, device, now); err != nil {
					t.Fatalf("PutHistoryClaim: %v", err)
				}
			}
			claim(rs[0], f.alice, aliceDevice, 1000, 1600)
			claim(rs[1], f.alice, aliceDevice, 1100, 1700)
			claim(rs[2], f.bob, id.New(), 1200, 1800)
			if n, first, err := repo.CountLiveHistoryClaims(ctx, f.channel, 1599); err != nil || n != 3 || first != 1600 {
				t.Fatalf("live claims at 1599 = %d, %d, %v; want 3, first 1600", n, first, err)
			}
			if n, first, err := repo.CountLiveHistoryClaims(ctx, f.channel, 1600); err != nil || n != 2 || first != 1700 {
				t.Fatalf("live claims at 1600 = %d, %d, %v; want 2, first 1700", n, first, err)
			}
			if n, _, err := repo.CountLiveHistoryClaims(ctx, seedChannel(ctx, t, repo), 0); err != nil || n != 0 {
				t.Fatalf("another channel's claims = %d, %v; want 0", n, err)
			}
			// Task 21: a device's live claim in the channel is its oldest unlapsed one.
			if r, err := repo.GetLiveHistoryClaim(ctx, f.channel, aliceDevice, 1599); err != nil || r.RequestID != rs[0].RequestID {
				t.Fatalf("alice's live claim at 1599 = %+v, %v; want her first", r, err)
			}
			if r, err := repo.GetLiveHistoryClaim(ctx, f.channel, aliceDevice, 1600); err != nil || r.RequestID != rs[1].RequestID {
				t.Fatalf("alice's live claim at 1600 = %+v, %v; want her second", r, err)
			}
			if _, err := repo.GetLiveHistoryClaim(ctx, f.channel, aliceDevice, 1700); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("alice's live claim at 1700 = %v, want ErrNotFound", err)
			}
			// Task 21: the bytes are the ones charged to the claims, never the ones reported done.
			if ok, err := repo.ChargeHistoryClaim(ctx, rs[0].RequestID, aliceDevice, 1000, 200); err != nil || !ok {
				t.Fatalf("charge = %v, %v", ok, err)
			}
			for range 2 {
				if ok, err := repo.ChargeHistoryClaim(ctx, rs[1].RequestID, aliceDevice, 1100, 150); err != nil || !ok {
					t.Fatalf("charge = %v, %v", ok, err)
				}
			}
			if ok, err := repo.ChargeHistoryClaim(ctx, rs[1].RequestID, aliceDevice, 1000, 1); err != nil || ok {
				t.Fatalf("a charge to no claim record = %v, %v; want false", ok, err)
			}
			if ok, err := repo.FinishHistoryRequest(ctx, rs[1].RequestID, aliceDevice, 5000, 1500); err != nil || !ok {
				t.Fatalf("done = %v, %v", ok, err)
			}
			u, err := repo.HistoryShareUsage(ctx, f.channel, f.alice, 0)
			if err != nil || u.Shares != 2 || u.Bytes != 500 || u.Oldest != 1000 {
				t.Fatalf("alice's usage = %+v, %v; want 2 shares, 500 bytes, oldest 1000", u, err)
			}
			u, err = repo.HistoryShareUsage(ctx, f.channel, f.alice, 1001)
			if err != nil || u.Shares != 1 || u.Bytes != 300 || u.Oldest != 1100 {
				t.Fatalf("alice's usage since 1001 = %+v, %v; want 1 share, 300 bytes, oldest 1100", u, err)
			}
			if u, err := repo.HistoryShareUsage(ctx, f.channel, id.New(), 0); err != nil || u != (store.HistoryShareUsage{}) {
				t.Fatalf("a stranger's usage = %+v, %v; want none", u, err)
			}
			// M4: a claim that lapses and is reopened still counts toward its claimant's shares.
			if n, err := repo.ReopenLapsedHistoryClaims(ctx, 1600); err != nil || n != 1 {
				t.Fatalf("reopen = %d, %v; want alice's first claim", n, err)
			}
			if u, err := repo.HistoryShareUsage(ctx, f.channel, f.alice, 0); err != nil || u.Shares != 2 || u.Oldest != 1000 {
				t.Fatalf("alice's usage after her claim lapsed = %+v, %v; want still 2 shares from 1000", u, err)
			}
			if n, err := repo.PruneHistoryClaims(ctx, 1100); err != nil || n != 1 {
				t.Fatalf("PruneHistoryClaims(1100) = %d, %v; want the claim at 1000", n, err)
			}
			if u, err := repo.HistoryShareUsage(ctx, f.channel, f.alice, 0); err != nil || u.Shares != 1 || u.Oldest != 1100 {
				t.Fatalf("alice's usage after the prune = %+v, %v", u, err)
			}
			// The membership count is any state; the channel expiry takes only open and claimed ones.
			if n, err := repo.CountMembershipHistoryRequests(ctx, f.channel, f.joiner, 101); err != nil || n != 1 {
				t.Fatalf("CountMembershipHistoryRequests = %d, %v; want 1", n, err)
			}
			if n, err := repo.CountMembershipHistoryRequests(ctx, f.channel, f.joiner, 99); err != nil || n != 0 {
				t.Fatalf("CountMembershipHistoryRequests of another membership = %d, %v", n, err)
			}
			// Task 12: a device's requests in the channel from a membership start on, in any state.
			if n, err := repo.CountDeviceHistoryRequests(ctx, f.channel, rs[0].JoinerDevice, 100); err != nil || n != 1 {
				t.Fatalf("CountDeviceHistoryRequests(100) = %d, %v; want the first device's one", n, err)
			}
			if n, err := repo.CountDeviceHistoryRequests(ctx, f.channel, rs[0].JoinerDevice, 101); err != nil || n != 0 {
				t.Fatalf("CountDeviceHistoryRequests(101) = %d, %v; want none from a later start", n, err)
			}
			if n, err := repo.CountDeviceHistoryRequests(ctx, f.channel, id.New(), 0); err != nil || n != 0 {
				t.Fatalf("CountDeviceHistoryRequests of another device = %d, %v; want none", n, err)
			}
			if n, err := repo.ExpireChannelHistoryRequests(ctx, f.channel); err != nil || n != 3 {
				t.Fatalf("ExpireChannelHistoryRequests = %d, %v; want the three not done", n, err)
			}
			if got := mustGetRequest(ctx, t, repo, rs[1].RequestID); got.State != store.HistoryRequestDone {
				t.Fatalf("the done request was expired: %d", got.State)
			}
			// The channel lock needs a transaction, and takes one.
			if err := repo.LockHistoryChannel(ctx, f.channel); err == nil {
				t.Fatal("LockHistoryChannel outside a transaction succeeded")
			}
			if err := repo.Tx(ctx, func(tx store.Repository) error { return tx.LockHistoryChannel(ctx, f.channel) }); err != nil {
				t.Fatalf("LockHistoryChannel in a transaction: %v", err)
			}
		})
	}
}

// The sweep's statements: a request older than the cut-off expires, a lapsed claim is reopened, the
// pending requests are listed for the joiner re-check, and one request expires on its own.
func TestHistoryRequestsExpireAndLapsedClaimsReopen(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			f := newHistoryRequestFixture(ctx, t, repo)
			group := id.New()
			old := f.request(group, 1)
			old.Created = 10
			mustPutRequest(ctx, t, repo, old)
			fresh := f.request(group, 2)
			fresh.JoinerDevice = seedDevice(ctx, t, repo, f.joiner)
			mustPutRequest(ctx, t, repo, fresh)
			lapsed := f.request(group, 3)
			lapsed.JoinerDevice = seedDevice(ctx, t, repo, f.joiner)
			mustPutRequest(ctx, t, repo, lapsed)
			if ok, err := repo.ClaimHistoryRequest(ctx, lapsed.RequestID, f.alice, id.New(), 1000, 1600); err != nil || !ok {
				t.Fatalf("claim = %v, %v", ok, err)
			}
			done := f.request(group, 4)
			done.JoinerDevice = seedDevice(ctx, t, repo, f.joiner)
			done.Created = 10
			mustPutRequest(ctx, t, repo, done)
			doneDevice := id.New()
			if ok, err := repo.ClaimHistoryRequest(ctx, done.RequestID, f.alice, doneDevice, 1000, 1600); err != nil || !ok {
				t.Fatalf("claim = %v, %v", ok, err)
			}
			if ok, err := repo.FinishHistoryRequest(ctx, done.RequestID, doneDevice, 1, 1001); err != nil || !ok {
				t.Fatalf("done = %v, %v", ok, err)
			}

			if n, err := repo.ExpireHistoryRequests(ctx, 500); err != nil || n != 1 {
				t.Fatalf("ExpireHistoryRequests(500) = %d, %v; want the old one", n, err)
			}
			if got := mustGetRequest(ctx, t, repo, old.RequestID); got.State != store.HistoryRequestExpired {
				t.Fatalf("the old request is in state %d, want expired", got.State)
			}
			if got := mustGetRequest(ctx, t, repo, done.RequestID); got.State != store.HistoryRequestDone {
				t.Fatalf("a done request was expired: state %d", got.State)
			}
			if n, err := repo.ReopenLapsedHistoryClaims(ctx, 1599); err != nil || n != 0 {
				t.Fatalf("reopen at 1599 = %d, %v; want none", n, err)
			}
			if n, err := repo.ReopenLapsedHistoryClaims(ctx, 1600); err != nil || n != 1 {
				t.Fatalf("reopen at 1600 = %d, %v; want the lapsed claim", n, err)
			}
			if got := mustGetRequest(ctx, t, repo, lapsed.RequestID); got.State != store.HistoryRequestOpen || got.ClaimantUser != nil ||
				got.ClaimantDevice != nil || got.ClaimExpires != nil || got.Claimed != nil {
				t.Fatalf("the reopened request = %+v, want open and unclaimed", got)
			}

			// The sweep re-checks each pending request's joiner (internal/api): the listing is every open
			// or claimed request, in id order and paged, never a done or expired one.
			pending, err := repo.ListPendingHistoryRequests(ctx, id.ID{}, 100)
			if err != nil || len(pending) != 2 {
				t.Fatalf("ListPendingHistoryRequests = %+v, %v; want the open and the reopened request", pending, err)
			}
			for _, r := range pending {
				if r.RequestID != fresh.RequestID && r.RequestID != lapsed.RequestID {
					t.Fatalf("ListPendingHistoryRequests listed %s", r.RequestID)
				}
			}
			if page, err := repo.ListPendingHistoryRequests(ctx, pending[0].RequestID, 100); err != nil || len(page) != 1 || page[0].RequestID != pending[1].RequestID {
				t.Fatalf("the page after %s = %+v, %v; want the other one", pending[0].RequestID, page, err)
			}
			again := fresh
			if err := repo.ExpireHistoryRequest(ctx, again.RequestID); err != nil {
				t.Fatalf("ExpireHistoryRequest: %v", err)
			}
			if got := mustGetRequest(ctx, t, repo, again.RequestID); got.State != store.HistoryRequestExpired {
				t.Fatalf("ExpireHistoryRequest left state %d", got.State)
			}
			// The rows go with their channel row (the purge of a tombstoned channel deletes it).
			rawMu.Lock()
			raw := rawWriteDBs[repo]
			rawMu.Unlock()
			del := `DELETE FROM channels WHERE id = ?`
			if engine == "postgres" {
				del = `DELETE FROM channels WHERE id = $1`
			}
			if _, err := raw.ExecContext(ctx, del, f.channel); err != nil {
				t.Fatalf("delete the channel: %v", err)
			}
			if _, err := repo.GetHistoryRequest(ctx, again.RequestID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a request outlived its channel: %v", err)
			}
		})
	}
}
