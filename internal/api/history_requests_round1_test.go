package api_test

// Task 20 fix round 1: the trigger raises only for a person who did not already have the channel
// (I1), DMs and group DMs raise requests their participants answer (I2, ruling R76), the claim's
// limits hold under concurrency (M1), a lapsed claim still counts (M4), history off ends the
// channel's requests (M3), and a regained channel's old request is not claimable (M7).

import (
	"context"
	"log/slog"
	"net/http"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// I1: a long-time member's old device, without a leaf, is added by the server after a role edit
// re-derived the channel (stamping a fresh channel_members row): she already had the channel, so
// nothing is raised and nobody is told.
func TestARoleEditThenAnAddOfAnOldDeviceRaisesNothing(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, _ := x.member("mia")
	laptop, _ := x.device(mia)
	x.seedLeaf(x.group, phone) // mia's phone has been in the group since before Task 20
	x.Clk.Advance(24 * time.Hour)
	role := createRole(t, x.env, x.cid, x.ownerTok, "temp", 1, 0)
	if status, body := x.Do(http.MethodDelete, "/v1/roles/"+role.String(), x.ownerTok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE role = %d (%x)", status, body)
	}
	added, err := x.Repo.GetChannelMemberAdded(t.Context(), x.ch, mia)
	if err != nil || added != x.Clk.Now().Unix() {
		t.Fatalf("the role edit's re-derivation stamped mia at %d, %v; the case needs a fresh row", added, err)
	}
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 9, laptop)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("an old device of a long-time member raised %+v", rows)
	}
	if got := x.gw.told(x.owner); len(got) != 0 {
		t.Fatalf("the owner was told %d times", len(got))
	}
}

// I1: a device created before a re-derivation, and first added after it, is a device of someone
// who already had the channel: it raises nothing, though it is older than the re-stamped row.
func TestADeviceCreatedBeforeAReDerivationRaisesNothing(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, _ := x.member("mia")
	x.seedLeaf(x.group, phone)
	x.Clk.Advance(time.Hour)
	tablet, _ := x.device(mia) // a new device, after mia had the channel
	x.Clk.Advance(time.Hour)
	if err := api.MaterialiseChannelMembers(t.Context(), x.Repo, x.DS, mustChannel(t, x.env, x.ch), x.Clk.Now().Unix()); err != nil {
		t.Fatalf("MaterialiseChannelMembers: %v", err)
	}
	x.Clk.Advance(time.Hour)
	x.commit(x.group, 9, tablet)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a device created before the re-derivation raised %+v", rows)
	}
	// A request's membership is pinned: a re-derivation after a genuine join leaves it claimable.
	_, benPhone, _ := x.member("ben")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 10, benPhone)
	r := x.onlyRequest()
	x.Clk.Advance(time.Hour)
	if err := api.MaterialiseChannelMembers(t.Context(), x.Repo, x.DS, mustChannel(t, x.env, x.ch), x.Clk.Now().Unix()); err != nil {
		t.Fatalf("MaterialiseChannelMembers: %v", err)
	}
	if status, body := x.claim(r.RequestID, x.ownerTok); status != http.StatusOK {
		t.Fatalf("ben's request after a re-derivation: claim = %d (%x), want 200", status, body)
	}
}

// groupDM is a group DM of the participants, with its text group, created now.
func (x *historyEnv) groupDM(participants ...id.ID) (id.ID, id.ID) {
	x.t.Helper()
	ctx := x.t.Context()
	now := x.Clk.Now().Unix()
	ch := id.New()
	if err := x.Repo.CreateChannel(ctx, store.ChannelRow{ID: ch, Kind: api.ChannelGroupDM, Mode: api.ModeE2EE,
		Visibility: api.VisPrivate, SettingsJSON: []byte("{}"), HostPolicyVersion: 1, Created: now}); err != nil {
		x.t.Fatalf("CreateChannel: %v", err)
	}
	for _, u := range participants {
		if err := x.Repo.PutChannelMember(ctx, ch, u, now); err != nil {
			x.t.Fatalf("PutChannelMember: %v", err)
		}
	}
	g := store.GroupRow{GroupID: id.New(), Binding: []byte{0x80}, Kind: 0, TargetID: ch, Ciphersuite: 1,
		ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now}
	if err := x.Repo.CreateGroup(ctx, g); err != nil {
		x.t.Fatalf("CreateGroup: %v", err)
	}
	return ch, g.GroupID
}

// I2 (ruling R76): a person added to a group DM raises a request; every other participant is told
// and may claim it, without share_history; a non-participant cannot see it. The founding
// participants raise nothing: they had the conversation from its start.
func TestAGroupDMAddRaisesARequestItsParticipantsAnswer(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	alice, aliceTok := x.NewUser("alice")
	bob, bobTok := x.NewUser("bob")
	carol, carolTok := x.NewUser("carol")
	_, daveTok := x.NewUser("dave")
	ch, group := x.groupDM(alice, bob)
	x.Clk.Advance(time.Minute)
	x.commit(group, 1, x.sess[bobTok].DeviceID)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a founding participant raised %+v", rows)
	}
	x.Clk.Advance(time.Hour)
	if err := x.Repo.PutChannelMember(t.Context(), ch, carol, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	carolDevice := x.sess[carolTok].DeviceID
	x.commit(group, 2, carolDevice)
	r := x.onlyRequest()
	if r.ChannelID != ch || r.JoinerUser != carol || r.JoinerDevice != carolDevice {
		t.Fatalf("request = %+v, want carol's device in the group DM", r)
	}
	for _, u := range []id.ID{alice, bob} {
		if got := x.gw.told(u); len(got) != 1 || got[0].Op != gateway.OpHistoryWanted {
			t.Fatalf("participant %s was told %d times, want once", u, len(got))
		}
	}
	if got := x.gw.told(carol); len(got) != 0 {
		t.Fatalf("the joiner was told of her own request")
	}
	if open := x.listOpen(aliceTok); len(open) != 1 || open[0].RequestID != r.RequestID || open[0].DepthDays != 30 {
		t.Fatalf("alice lists %+v, want carol's request at depth 30", open)
	}
	if open := x.listOpen(daveTok); len(open) != 0 {
		t.Fatalf("a non-participant lists %+v", open)
	}
	if status, _ := x.claim(r.RequestID, daveTok); status != http.StatusNotFound {
		t.Fatalf("a non-participant's claim = %d, want 404", status)
	}
	if status, _ := x.claim(r.RequestID, carolTok); status != http.StatusForbidden {
		t.Fatalf("the joiner's claim = %d, want 403", status)
	}
	if status, body := x.claim(r.RequestID, bobTok); status != http.StatusOK {
		t.Fatalf("a participant's claim = %d (%x), want 200", status, body)
	}
	if status, _ := x.Do(http.MethodPost, requestPath(r.RequestID, "done"), bobTok, []any{uint64(10)}); status != http.StatusNoContent {
		t.Fatalf("done = %d", status)
	}
	// A group DM whose policy is off raises nothing.
	if err := x.Repo.SetChannelHistoryPolicy(t.Context(), ch, 0, alice, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	erin, erinTok := x.NewUser("erin")
	x.Clk.Advance(time.Minute)
	if err := x.Repo.PutChannelMember(t.Context(), ch, erin, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	x.commit(group, 3, x.sess[erinTok].DeviceID)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a group DM with history off raised %+v", rows)
	}
}

// M1: claims at the channel limit, all at once, never pass it, on either engine. Eight sharers
// race for eight open requests with max_claims_per_channel 2: exactly two win, and the others are
// told to wait.
func TestConcurrentClaimsAtTheLimitNeverExceedIt(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := newHistoryEnvOn(t, repo, api.DefaultHistoryLimits())
			const n = 8
			var joiners []id.ID
			var sharerToks []string
			for i := range n {
				_, d, _ := x.member("joiner" + string(rune('a'+i)))
				joiners = append(joiners, d)
				u, _, tok := x.member("sharer" + string(rune('a'+i)))
				x.grantRole(u, "sharer"+string(rune('a'+i)), uint64(2+i), api.PermShareHistory)
				sharerToks = append(sharerToks, tok)
			}
			x.Clk.Advance(time.Minute)
			x.commit(x.group, 7, joiners...)
			rows := x.requests()
			if len(rows) != n {
				t.Fatalf("%d requests, want %d", len(rows), n)
			}
			var wg sync.WaitGroup
			statuses := make([]int, n)
			start := make(chan struct{})
			for i := range n {
				wg.Add(1)
				go func() {
					defer wg.Done()
					<-start
					statuses[i], _ = x.claim(rows[i].RequestID, sharerToks[i])
				}()
			}
			close(start)
			wg.Wait()
			won := 0
			for _, s := range statuses {
				switch s {
				case http.StatusOK:
					won++
				case http.StatusTooManyRequests:
				default:
					t.Fatalf("a racing claim = %d, want 200 or 429 (%v)", s, statuses)
				}
			}
			live, _, err := x.Repo.CountLiveHistoryClaims(context.Background(), x.ch, x.Clk.Now().Unix())
			if won != 2 || live != 2 {
				t.Fatalf("%d claims won and %d are live (%v), want exactly 2", won, live, err)
			}
		})
	}
}

// M4: a claim that lapsed still counts toward its claimant's daily shares.
func TestALapsedClaimStillCountsTowardTheDailyShares(t *testing.T) {
	limits := api.DefaultHistoryLimits()
	limits.SharesPerDay = 2
	x := newHistoryEnv(t, limits)
	var joiners []id.ID
	for _, name := range []string{"mia", "ben", "liv"} {
		_, d, _ := x.member(name)
		joiners = append(joiners, d)
	}
	sam, _, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, joiners...)
	rows := x.requests()
	for _, r := range rows[:2] {
		if status, _ := x.claim(r.RequestID, samTok); status != http.StatusOK {
			t.Fatalf("claim = %d", status)
		}
		x.Clk.Advance(601 * time.Second) // the claim lapses
		if err := x.h.Sweep(t.Context()); err != nil {
			t.Fatalf("Sweep: %v", err)
		}
	}
	status, body := x.claim(rows[2].RequestID, samTok)
	if status != http.StatusTooManyRequests || x.ErrCode(body) != "E_RATE_LIMITED" {
		t.Fatalf("a third claim after two lapsed ones = %d, want 429", status)
	}
}

// M3: switching a channel's history off expires its open and claimed requests, a claim of one is
// refused, and the joiner who lost the channel no longer reads theirs.
func TestHistoryOffEndsTheChannelsRequests(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	_, phone, miaTok := x.member("mia")
	ben, benPhone, benTok := x.member("ben")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone, benPhone)
	var miaReq, benReq id.ID
	for _, r := range x.requests() {
		if r.JoinerDevice == phone {
			miaReq = r.RequestID
		} else {
			benReq = r.RequestID
		}
	}
	// Ben loses the channel: his device no longer reads his request, though the sweep has not run.
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: ben,
		Deny: uint64(api.PermViewChannel)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if status, _ := x.state(benReq, benTok); status != http.StatusNotFound {
		t.Fatalf("a joiner who lost the channel reads his request: %d, want 404", status)
	}
	if status, _ := x.Do(http.MethodPut, historyPolicyPath(x.ch), x.ownerTok, []any{uint64(0)}); status != http.StatusNoContent {
		t.Fatalf("PUT history-policy 0 = %d", status)
	}
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("history off left %d requests pending", len(rows))
	}
	if status, st := x.state(miaReq, miaTok); status != http.StatusOK || st.State != 3 {
		t.Fatalf("mia reads %d %+v, want expired", status, st)
	}
	if status, _ := x.claim(miaReq, x.ownerTok); status != http.StatusConflict {
		t.Fatalf("a claim with history off = %d, want 409", status)
	}
}

// M3: a claim made when the policy is off, of a request the switch did not expire (it raced the
// switch), is refused and expires it.
func TestAClaimRechecksTheChannelsPolicy(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	_, phone, _ := x.member("mia")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	r := x.onlyRequest()
	if err := x.Repo.SetChannelHistoryPolicy(t.Context(), x.ch, 0, x.owner, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	if status, body := x.claim(r.RequestID, x.ownerTok); status != http.StatusConflict || x.ErrCode(body) != "E_CONFLICT" {
		t.Fatalf("a claim with history off = %d, want 409 E_CONFLICT", status)
	}
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("the refused request is still pending: %+v", rows)
	}
}

// M7: a private channel lost and regained is a new membership: the old membership's request is no
// longer claimable.
func TestARegainedChannelsOldRequestIsNotClaimable(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	crew := createRole(t, x.env, x.cid, x.ownerTok, "crew", 1, 0)
	ch, _, status := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, "crew")
	if status != http.StatusCreated {
		t.Fatalf("create = %d", status)
	}
	for _, o := range []store.OverwriteRow{
		{ChannelID: ch, TargetKind: 0, TargetID: everyoneRoleOf(t, x.env, x.cid), Deny: uint64(api.PermViewChannel)},
		{ChannelID: ch, TargetKind: 0, TargetID: crew, Allow: uint64(api.PermViewChannel | api.PermReadHistory)},
	} {
		if err := x.Repo.PutOverwrite(t.Context(), o); err != nil {
			t.Fatalf("PutOverwrite: %v", err)
		}
	}
	group := seedTextGroup(t, x.env, ch, x.cid)
	mia, phone, _ := x.member("mia")
	x.Clk.Advance(time.Minute)
	grant(t, x.env, x.cid, x.ownerTok, mia, crew, http.StatusNoContent)
	x.commit(group, 3, phone)
	old := x.onlyRequest()
	// Mia loses the crew role and gets it back an hour later.
	x.Clk.Advance(time.Hour)
	if status, _ := x.Do(http.MethodDelete, "/v1/communities/"+x.cid.String()+"/members/"+mia.String()+"/roles/"+crew.String(), x.ownerTok, nil); status != http.StatusNoContent {
		t.Fatalf("revoke = %d", status)
	}
	x.Clk.Advance(time.Hour)
	grant(t, x.env, x.cid, x.ownerTok, mia, crew, http.StatusNoContent)
	if status, body := x.claim(old.RequestID, x.ownerTok); status != http.StatusConflict {
		t.Fatalf("the old membership's request: claim = %d (%x), want 409", status, body)
	}
}

// newHistoryEnvOn is newHistoryEnv over repo; nil is the harness's own SQLite file.
func newHistoryEnvOn(t *testing.T, repo store.Repository, limits api.HistoryLimits) *historyEnv {
	t.Helper()
	e := newEnv(t)
	if repo != nil {
		e.Repo = repo
	}
	log := slog.New(slog.DiscardHandler)
	api.NewCommunities(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewChannels(e.Repo, e.DS, e.Clk, 10, log).Register(e.Mux)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", log).WithDS(e.DS).Register(e.Mux)
	x := &historyEnv{env: e, t: t, gw: &historyGW{}, limits: limits}
	x.h = api.NewHistoryRequests(e.Repo, x.gw, e.Clk, limits, log)
	x.h.Register(e.Mux)
	x.owner, x.ownerTok = e.NewUser("owner")
	x.cid = createCommunity(t, e, x.ownerTok)
	ch, _, status := newChannel(t, e, x.cid, x.ownerTok, 0, 0, 0, "allmänt")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	x.ch = ch
	x.group = seedTextGroup(t, e, ch, x.cid)
	return x
}
