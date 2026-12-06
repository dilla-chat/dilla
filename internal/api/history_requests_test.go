package api_test

// Part C wave 4 (Task 20): history requests (protocol/09 § History). A device that gains a channel
// raises one request in the commit that adds it to the channel's text group (ds.Options.Joins, the
// seam internal/ds tests); the channel's other members who hold share_history are told by op 22;
// exactly one sharer device claims it, within the channel's claim limit and its own daily limits, and
// reports it done. The joiner's device reads its state. The bundle itself is the sharer's (Task 23):
// nothing here carries content.

import (
	"context"
	"net/http"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// historyGW records op 22 by user.
type historyGW struct {
	mu     sync.Mutex
	frames map[id.ID][]gateway.Frame
}

func (g *historyGW) DeliverUser(u id.ID, f gateway.Frame) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.frames == nil {
		g.frames = map[id.ID][]gateway.Frame{}
	}
	g.frames[u] = append(g.frames[u], f)
}

func (g *historyGW) told(u id.ID) []gateway.Frame {
	g.mu.Lock()
	defer g.mu.Unlock()
	return slices.Clone(g.frames[u])
}

// historyEnv is a community with one end-to-end encrypted text channel and its text group, and the
// history request routes over it.
type historyEnv struct {
	*env
	t        *testing.T
	h        *api.HistoryRequests
	gw       *historyGW
	cid      id.ID
	ch       id.ID
	group    id.ID
	owner    id.ID
	ownerTok string
}

func newHistoryEnv(t *testing.T, limits api.HistoryLimits) *historyEnv {
	t.Helper()
	return newHistoryEnvOn(t, nil, limits)
}

// member creates a user with one device and joins it to the community.
func (x *historyEnv) member(name string) (id.ID, id.ID, string) {
	x.t.Helper()
	u, tok := x.NewUser(name)
	joinCommunity(x.t, x.env, x.cid, tok)
	return u, x.sess[tok].DeviceID, tok
}

// device gives user another device, created now, and a token for it.
func (x *historyEnv) device(user id.ID) (id.ID, string) {
	x.t.Helper()
	did := id.New()
	if err := x.Repo.CreateDevice(x.t.Context(), newAPITestDevice(did, user, x.Clk.Now().Unix())); err != nil {
		x.t.Fatalf("CreateDevice: %v", err)
	}
	tok := did.String()
	s := x.sess[user.String()]
	s.DeviceID = did
	x.sess[tok] = s
	return did, tok
}

// grantRole gives user a new role with allow, community-wide.
func (x *historyEnv) grantRole(user id.ID, name string, position uint64, allow api.Bits) id.ID {
	x.t.Helper()
	role := createRole(x.t, x.env, x.cid, x.ownerTok, name, position, allow)
	grant(x.t, x.env, x.cid, x.ownerTok, user, role, http.StatusNoContent)
	return role
}

// commit is one accepted commit of the group at epoch adding devices, as the delivery service makes
// it: the devices' leaves are written to mls_members (a device that already holds one keeps it),
// then JoinedTx runs in the same transaction, then JoinsCommitted after it. Every named device is
// handed to JoinedTx, even one that already held a leaf: the worst case of a re-sent Add.
func (x *historyEnv) commit(group id.ID, epoch uint64, devices ...id.ID) {
	x.t.Helper()
	x.commitWith(group, epoch, true, devices...)
}

// seedLeaf gives devices leaves of the group with no JoinedTx: members from before Task 20.
func (x *historyEnv) seedLeaf(group id.ID, devices ...id.ID) {
	x.t.Helper()
	x.commitWith(group, 0, false, devices...)
}

func (x *historyEnv) commitWith(group id.ID, epoch uint64, observe bool, devices ...id.ID) {
	x.t.Helper()
	ctx := context.Background()
	g, err := x.Repo.GetGroup(ctx, group)
	if err != nil {
		x.t.Fatalf("GetGroup: %v", err)
	}
	if err := x.Repo.Tx(ctx, func(tx store.Repository) error {
		members, err := tx.ListMembers(ctx, group)
		if err != nil {
			return err
		}
		held := map[id.ID]bool{}
		next := uint32(0)
		for _, m := range members {
			held[m.DeviceID] = true
			next = max(next, m.LeafIndex+1)
		}
		rows := make([]store.MemberRow, 0, len(devices))
		for _, d := range devices {
			dev, err := tx.GetDevice(ctx, d)
			if err != nil {
				return err
			}
			row := store.MemberRow{GroupID: group, LeafIndex: next, UserID: dev.UserID, DeviceID: d,
				SignatureKey: make([]byte, 32), AddedEpoch: epoch}
			rows = append(rows, row)
			if !held[d] {
				held[d] = true
				members = append(members, row)
				next++
			}
		}
		if err := tx.ReplaceMembers(ctx, group, epoch, members); err != nil {
			return err
		}
		if !observe {
			return nil
		}
		return x.h.JoinedTx(ctx, tx, g, epoch, rows)
	}); err != nil {
		x.t.Fatalf("commit: %v", err)
	}
	if observe {
		x.h.JoinsCommitted(ctx, g, epoch)
	}
}

// requests answers every pending (open or claimed) request.
func (x *historyEnv) requests() []store.HistoryRequestRow {
	x.t.Helper()
	rows, err := x.Repo.ListPendingHistoryRequests(context.Background(), id.ID{}, 1000)
	if err != nil {
		x.t.Fatalf("ListPendingHistoryRequests: %v", err)
	}
	return rows
}

// onlyRequest answers the one pending request.
func (x *historyEnv) onlyRequest() store.HistoryRequestRow {
	x.t.Helper()
	rows := x.requests()
	if len(rows) != 1 {
		x.t.Fatalf("%d pending requests, want 1: %+v", len(rows), rows)
	}
	return rows[0]
}

func requestPath(rid id.ID, leaf string) string {
	p := "/v1/history/requests/" + rid.String()
	if leaf != "" {
		p += "/" + leaf
	}
	return p
}

// claim POSTs a claim as tok and answers the status and body.
func (x *historyEnv) claim(rid id.ID, tok string) (int, []byte) {
	x.t.Helper()
	return x.Do(http.MethodPost, requestPath(rid, "claim"), tok, nil)
}

// openRequest is one row of GET /v1/history/requests.
type openRequest struct {
	_            struct{} `cbor:",toarray"`
	RequestID    id.ID
	ChannelID    id.ID
	JoinerUser   id.ID
	JoinerDevice id.ID
	JoinEpoch    uint64
	DepthDays    uint64
}

func (x *historyEnv) listOpen(tok string) []openRequest {
	x.t.Helper()
	status, body := x.Do(http.MethodGet, "/v1/history/requests", tok, nil)
	if status != http.StatusOK {
		x.t.Fatalf("GET /v1/history/requests = %d (%x)", status, body)
	}
	var out []openRequest
	mustUnmarshal(x.t, body, &out)
	return out
}

// requestState is GET /v1/history/requests/{id}.
type requestState struct {
	_              struct{} `cbor:",toarray"`
	State          uint64
	ClaimantUser   *id.ID
	ClaimantDevice *id.ID
	DepthDays      uint64
}

func (x *historyEnv) state(rid id.ID, tok string) (int, requestState) {
	x.t.Helper()
	status, body := x.Do(http.MethodGet, requestPath(rid, ""), tok, nil)
	var out requestState
	if status == http.StatusOK {
		mustUnmarshal(x.t, body, &out)
	}
	return status, out
}

func TestGainingAChannelRaisesARequestPerDevice(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, _ := x.member("mia")
	laptop, _ := x.device(mia)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone, laptop)

	rows := x.requests()
	if len(rows) != 2 {
		t.Fatalf("%d requests, want one per device: %+v", len(rows), rows)
	}
	for _, r := range rows {
		if r.ChannelID != x.ch || r.GroupID != x.group || r.JoinerUser != mia || r.JoinEpoch != 7 ||
			r.State != store.HistoryRequestOpen || r.Created != x.Clk.Now().Unix() {
			t.Fatalf("request = %+v, want an open request of mia in the channel at epoch 7", r)
		}
	}
	got := []id.ID{rows[0].JoinerDevice, rows[1].JoinerDevice}
	if !slices.Contains(got, phone) || !slices.Contains(got, laptop) {
		t.Fatalf("the requests name %v, want mia's phone %s and laptop %s", got, phone, laptop)
	}
	// The owner, who holds share_history, lists both with the channel's depth.
	open := x.listOpen(x.ownerTok)
	if len(open) != 2 {
		t.Fatalf("the owner lists %d requests, want 2", len(open))
	}
	for _, o := range open {
		if o.ChannelID != x.ch || o.JoinerUser != mia || o.JoinEpoch != 7 || o.DepthDays != 30 {
			t.Fatalf("listed %+v, want mia's request at epoch 7 with depth 30", o)
		}
	}
	// A channel whose history is off raises nothing.
	if status, _ := x.Do(http.MethodPut, historyPolicyPath(x.ch), x.ownerTok, []any{uint64(0)}); status != http.StatusNoContent {
		t.Fatalf("PUT history-policy 0 = %d, want 204", status)
	}
	ben, benPhone, _ := x.member("ben")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 8, benPhone)
	for _, r := range x.requests() {
		if r.JoinerUser == ben {
			t.Fatalf("a channel with history off raised %+v", r)
		}
	}
}

// A device created after its person gained the channel is a new device of a member: it restores
// from its own archive, and raises nothing.
func TestANewDeviceOfAMemberRaisesNoRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, _ := x.member("mia")
	x.commit(x.group, 7, phone)
	x.onlyRequest()
	x.Clk.Advance(time.Hour)
	tablet, _ := x.device(mia)
	x.commit(x.group, 8, tablet)
	if r := x.onlyRequest(); r.JoinerDevice != phone {
		t.Fatalf("the one request names %s, want the phone %s", r.JoinerDevice, phone)
	}
	// The same holds with a channel_members row (a private channel's, or a re-derived one's).
	if err := x.Repo.PutChannelMember(t.Context(), x.ch, mia, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	x.Clk.Advance(time.Hour)
	watch, _ := x.device(mia)
	x.commit(x.group, 9, watch)
	if n := len(x.requests()); n != 1 {
		t.Fatalf("%d requests after a newer device joined, want still 1", n)
	}
}

// The same device joining again under the same membership raises nothing more: a re-join, a heal's
// rewrite or a second commit of the same Adds. Leaving the community and coming back is a new
// membership and raises one.
func TestResyncAndRejoinRaiseNoSecondRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, miaTok := x.member("mia")
	x.commit(x.group, 7, phone)
	first := x.onlyRequest()
	for epoch := uint64(8); epoch < 11; epoch++ {
		x.Clk.Advance(time.Minute)
		x.commit(x.group, epoch, phone)
	}
	if r := x.onlyRequest(); r.RequestID != first.RequestID {
		t.Fatalf("the request is %s after the re-joins, want the first %s", r.RequestID, first.RequestID)
	}
	if got := len(x.gw.told(x.owner)); got != 1 {
		t.Fatalf("the owner was told %d times, want once", got)
	}
	// A new membership: mia leaves and joins again later.
	if status, body := x.Do(http.MethodPost, "/v1/communities/"+x.cid.String()+"/leave", miaTok, nil); status != http.StatusNoContent && status != http.StatusOK {
		t.Fatalf("leave = %d (%x)", status, body)
	}
	if err := x.h.Sweep(t.Context()); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := len(x.requests()); n != 0 {
		t.Fatalf("%d requests pending after mia left, want her request expired", n)
	}
	x.Clk.Advance(time.Hour)
	joinCommunity(t, x.env, x.cid, miaTok)
	x.commit(x.group, 12, phone)
	if r := x.onlyRequest(); r.RequestID == first.RequestID || r.JoinerUser != mia {
		t.Fatalf("after mia came back the request is %+v, want a new one", r)
	}
}

// Review Focus 1: a managed Bot never receives a bundle, so its join raises nothing, even with
// read_history in the channel.
func TestABotJoinRaisesNoRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ctx := t.Context()
	bot := id.New()
	row := newAPITestUser(bot, "bot", x.Clk.Now().Unix())
	row.Kind = 1
	if err := x.Repo.CreateUser(ctx, row); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	botDevice := id.New()
	botRow := newAPITestDevice(botDevice, bot, x.Clk.Now().Unix())
	botRow.DSKPub = uniqueAPITestDSK(t)
	if err := x.Repo.CreateDevice(ctx, botRow); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	x.Clk.Advance(time.Minute)
	if err := x.Repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: x.cid, UserID: bot, EpisodeID: id.New(),
		Joined: x.Clk.Now().Unix()}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
	if err := x.Repo.PutChannelMember(ctx, x.ch, bot, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	chRow := mustChannel(t, x.env, x.ch)
	bits, err := api.NewResolver(x.Repo).Resolve(ctx, bot, chRow)
	if err != nil || !bits.Has(api.PermReadHistory) {
		t.Fatalf("the Bot's bits = %b, %v; the case needs read_history", bits, err)
	}
	x.commit(x.group, 7, botDevice)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a Bot's join raised %+v", rows)
	}
}

// Review Focus 1: a joiner without read_history in the channel is never shared its history.
func TestAJoinerWithoutReadHistoryRaisesNoRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	mia, phone, _ := x.member("mia")
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: mia,
		Deny: uint64(api.PermReadHistory)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	bits, err := api.NewResolver(x.Repo).Resolve(t.Context(), mia, mustChannel(t, x.env, x.ch))
	if err != nil || !bits.Has(api.PermViewChannel) || bits.Has(api.PermReadHistory) {
		t.Fatalf("mia's bits = %b, %v; the case needs view_channel without read_history", bits, err)
	}
	x.commit(x.group, 7, phone)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a joiner without read_history raised %+v", rows)
	}
	if got := x.gw.told(x.owner); len(got) != 0 {
		t.Fatalf("the owner was told %d times of a request never raised", len(got))
	}
}

// Op 22 reaches the channel's members who hold share_history (the owner, an administrator and a
// role that grants it), once each, never the joiner, a plain member, or a holder the channel hides.
func TestOnlyShareHistoryHoldersAreSignalled(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ada, _, _ := x.member("ada")
	x.grantRole(ada, "admins", 3, api.PermAdministrator)
	sam, _, _ := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	pat, _, _ := x.member("pat")
	hidden, _, _ := x.member("hidden")
	x.grantRole(hidden, "hidden-sharers", 1, api.PermShareHistory)
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: hidden,
		Deny: uint64(api.PermViewChannel)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	// The joiner holds share_history too: she is not told of her own request.
	mia, phone, _ := x.member("mia")
	x.grantRole(mia, "mia-sharer", 4, api.PermShareHistory)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	r := x.onlyRequest()

	for _, u := range []id.ID{x.owner, ada, sam} {
		frames := x.gw.told(u)
		if len(frames) != 1 {
			t.Fatalf("sharer %s was told %d times, want once", u, len(frames))
		}
		f := frames[0]
		if f.Op != gateway.OpHistoryWanted || f.GroupID != nil || f.Replay {
			t.Fatalf("sharer %s got op %d group %v replay %v, want op 22, no group, not replayed", u, f.Op, f.GroupID, f.Replay)
		}
		var p []cbor.RawMessage
		if err := cborx.Unmarshal(f.Payload, &p); err != nil || len(p) != 5 {
			t.Fatalf("op 22 payload %x (%v), want five elements", f.Payload, err)
		}
		var rid, ch, user, device id.ID
		var epoch uint64
		mustUnmarshal(t, p[0], &rid)
		mustUnmarshal(t, p[1], &ch)
		mustUnmarshal(t, p[2], &user)
		mustUnmarshal(t, p[3], &device)
		mustUnmarshal(t, p[4], &epoch)
		if rid != r.RequestID || ch != x.ch || user != mia || device != phone || epoch != 7 {
			t.Fatalf("op 22 = [%s %s %s %s %d], want [%s %s %s %s 7]", rid, ch, user, device, epoch, r.RequestID, x.ch, mia, phone)
		}
	}
	for name, u := range map[string]id.ID{"the joiner": mia, "a plain member": pat, "a hidden sharer": hidden} {
		if got := x.gw.told(u); len(got) != 0 {
			t.Fatalf("%s was told %d times, want never", name, len(got))
		}
	}
}

func TestOneClaimantPerRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	sam, samDevice, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	ada, _, adaTok := x.member("ada")
	x.grantRole(ada, "admins", 3, api.PermAdministrator)
	_, _, patTok := x.member("pat")
	mia, phone, miaTok := x.member("mia")
	_, laptopTok := x.device(mia)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	rid := x.onlyRequest().RequestID

	// Before any claim the joiner's device reads it open; nobody else reads it at all.
	if status, st := x.state(rid, miaTok); status != http.StatusOK || st.State != 0 || st.ClaimantUser != nil || st.ClaimantDevice != nil || st.DepthDays != 30 {
		t.Fatalf("the joiner reads %d %+v, want 200 open with no claimant and depth 30", status, st)
	}
	for name, tok := range map[string]string{"the joiner's other device": laptopTok, "a sharer": samTok, "the owner": x.ownerTok} {
		if status, _ := x.state(rid, tok); status != http.StatusNotFound {
			t.Fatalf("%s reads the request: %d, want 404", name, status)
		}
	}
	// Without share_history: 403. The joiner: 403. An unknown request: 404.
	if status, _ := x.claim(rid, patTok); status != http.StatusForbidden {
		t.Fatalf("a member without share_history claims: %d, want 403", status)
	}
	if status, _ := x.claim(id.New(), samTok); status != http.StatusNotFound {
		t.Fatalf("an unknown request's claim = %d, want 404", status)
	}

	// Two sharers at once: exactly one wins.
	var wg sync.WaitGroup
	statuses := make([]int, 2)
	codes := make([]string, 2)
	for i, tok := range []string{samTok, adaTok} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			status, body := x.claim(rid, tok)
			statuses[i] = status
			if status != http.StatusOK {
				codes[i] = x.ErrCode(body)
			}
		}()
	}
	wg.Wait()
	slices.Sort(statuses)
	if statuses[0] != http.StatusOK || statuses[1] != http.StatusConflict || !slices.Contains(codes, "E_CONFLICT") {
		t.Fatalf("two racing claims = %v %v, want one 200 and one 409 E_CONFLICT", statuses, codes)
	}
	status, st := x.state(rid, miaTok)
	if status != http.StatusOK || st.State != 1 || st.ClaimantUser == nil || st.ClaimantDevice == nil {
		t.Fatalf("the joiner reads %d %+v after the claim, want claimed", status, st)
	}
	winnerTok, loserTok := samTok, adaTok
	if *st.ClaimantUser == ada {
		winnerTok, loserTok = adaTok, samTok
	} else if *st.ClaimantUser != sam || *st.ClaimantDevice != samDevice {
		t.Fatalf("the claimant is %s/%s, want sam's device or ada", *st.ClaimantUser, *st.ClaimantDevice)
	}
	// A claimed request is not listed as open.
	if open := x.listOpen(loserTok); len(open) != 0 {
		t.Fatalf("a claimed request is listed: %+v", open)
	}
	// Only the claimant reports it done.
	done := func(tok string, parts uint64) int {
		t.Helper()
		status, _ := x.Do(http.MethodPost, requestPath(rid, "done"), tok, []any{parts})
		return status
	}
	if got := done(loserTok, 10); got != http.StatusForbidden {
		t.Fatalf("a non-claimant's done = %d, want 403", got)
	}
	for name, body := range map[string]any{"empty": []any{}, "text": []any{"10"}, "two": []any{uint64(1), uint64(2)}} {
		if status, _ := x.Do(http.MethodPost, requestPath(rid, "done"), winnerTok, body); status != http.StatusBadRequest {
			t.Fatalf("a done with a %s body = %d, want 400", name, status)
		}
	}
	if got := done(winnerTok, 4096); got != http.StatusNoContent {
		t.Fatalf("the claimant's done = %d, want 204", got)
	}
	if status, st := x.state(rid, miaTok); status != http.StatusOK || st.State != 2 {
		t.Fatalf("the joiner reads %d %+v after done, want done", status, st)
	}
	if status, body := x.claim(rid, loserTok); status != http.StatusConflict || x.ErrCode(body) != "E_CONFLICT" {
		t.Fatalf("a claim of a done request = %d, want 409 E_CONFLICT", status)
	}
	if got := done(winnerTok, 1); got != http.StatusConflict {
		t.Fatalf("a second done = %d, want 409", got)
	}
}

// A claimant that goes quiet loses its claim when claim_seconds pass, and the request is open
// again for the next sharer; the quiet one can no longer report it done.
func TestAQuietClaimantLosesItsClaim(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	sam, _, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	_, phone, miaTok := x.member("mia")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	rid := x.onlyRequest().RequestID

	status, body := x.claim(rid, samTok)
	if status != http.StatusOK {
		t.Fatalf("sam's claim = %d (%x)", status, body)
	}
	var expires []uint64
	mustUnmarshal(t, body, &expires)
	if len(expires) != 1 || expires[0] != uint64(x.Clk.Now().Unix())+600 {
		t.Fatalf("claim = %v, want [now + 600]", expires)
	}
	x.Clk.Advance(599 * time.Second)
	if status, _ := x.claim(rid, x.ownerTok); status != http.StatusConflict {
		t.Fatalf("a claim one second before the lapse = %d, want 409", status)
	}
	if open := x.listOpen(x.ownerTok); len(open) != 0 {
		t.Fatalf("a live claim is listed open: %+v", open)
	}
	x.Clk.Advance(time.Second)
	if open := x.listOpen(x.ownerTok); len(open) != 1 || open[0].RequestID != rid {
		t.Fatalf("after the lapse the owner lists %+v, want the request", open)
	}
	if status, st := x.state(rid, miaTok); status != http.StatusOK || st.State != 0 || st.ClaimantUser != nil {
		t.Fatalf("after the lapse the joiner reads %d %+v, want open with no claimant", status, st)
	}
	if status, _ := x.claim(rid, x.ownerTok); status != http.StatusOK {
		t.Fatalf("the owner's claim after the lapse = %d, want 200", status)
	}
	if status, _ := x.Do(http.MethodPost, requestPath(rid, "done"), samTok, []any{uint64(10)}); status != http.StatusForbidden {
		t.Fatalf("the quiet claimant's done = %d, want 403", status)
	}
	if status, st := x.state(rid, miaTok); status != http.StatusOK || st.State != 1 || st.ClaimantUser == nil || *st.ClaimantUser != x.owner {
		t.Fatalf("the joiner reads %d %+v, want claimed by the owner", status, st)
	}
}

// At most max_claims_per_channel claims are live in a channel at once: the next sharer waits, told
// how long until the first live claim lapses, and claims once one is done.
func TestClaimsPastTheChannelLimitWait(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	var joiners []id.ID
	for _, name := range []string{"mia", "ben", "liv"} {
		_, d, _ := x.member(name)
		joiners = append(joiners, d)
	}
	sam, _, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	ada, _, adaTok := x.member("ada")
	x.grantRole(ada, "admins", 3, api.PermAdministrator)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, joiners...)
	rows := x.requests()
	if len(rows) != 3 {
		t.Fatalf("%d requests, want 3", len(rows))
	}
	if status, _ := x.claim(rows[0].RequestID, samTok); status != http.StatusOK {
		t.Fatalf("first claim = %d", status)
	}
	x.Clk.Advance(100 * time.Second)
	if status, _ := x.claim(rows[1].RequestID, adaTok); status != http.StatusOK {
		t.Fatalf("second claim = %d", status)
	}
	status, body := x.claim(rows[2].RequestID, x.ownerTok)
	if status != http.StatusTooManyRequests || x.ErrCode(body) != "E_RATE_LIMITED" {
		t.Fatalf("a third live claim in the channel = %d, want 429 E_RATE_LIMITED", status)
	}
	if wait := retryAfterOf(t, body); wait != 500_000 {
		t.Fatalf("retry_after_ms = %d, want 500000 (the first claim lapses in 500 s)", wait)
	}
	if status, _ := x.Do(http.MethodPost, requestPath(rows[0].RequestID, "done"), samTok, []any{uint64(100)}); status != http.StatusNoContent {
		t.Fatalf("done = %d", status)
	}
	if status, _ := x.claim(rows[2].RequestID, x.ownerTok); status != http.StatusOK {
		t.Fatalf("the third claim after one was done = %d, want 200", status)
	}
}

// A sharer's daily shares and bytes in a channel are bounded: past either, its next claim waits a
// day from its oldest counted claim, while another sharer still claims.
func TestTheDailyVolumeLimitHolds(t *testing.T) {
	limits := api.DefaultHistoryLimits()
	limits.MaxClaimsPerChannel = 10
	limits.SharesPerDay = 3
	limits.ShareBytesPerDay = 1000
	x := newHistoryEnv(t, limits)
	var joiners []id.ID
	for _, name := range []string{"mia", "ben", "liv", "ola", "kim"} {
		_, d, _ := x.member(name)
		joiners = append(joiners, d)
	}
	sam, _, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, joiners...)
	rows := x.requests()
	share := func(rid id.ID, bytes uint64) {
		t.Helper()
		if status, body := x.claim(rid, samTok); status != http.StatusOK {
			t.Fatalf("claim = %d (%x)", status, body)
		}
		if status, _ := x.Do(http.MethodPost, requestPath(rid, "done"), samTok, []any{bytes}); status != http.StatusNoContent {
			t.Fatalf("done = %d", status)
		}
	}
	// The bytes: 1000 in one share fill the day.
	start := x.Clk.Now()
	share(rows[0].RequestID, 1000)
	x.Clk.Advance(time.Hour)
	status, body := x.claim(rows[1].RequestID, samTok)
	if status != http.StatusTooManyRequests || x.ErrCode(body) != "E_RATE_LIMITED" {
		t.Fatalf("a claim past the daily bytes = %d, want 429 E_RATE_LIMITED", status)
	}
	if wait := retryAfterOf(t, body); wait != uint64((23 * time.Hour).Milliseconds()) {
		t.Fatalf("retry_after_ms = %d, want 23 h", wait)
	}
	// Another sharer is not held to sam's volume.
	if status, _ := x.claim(rows[1].RequestID, x.ownerTok); status != http.StatusOK {
		t.Fatalf("the owner's claim = %d, want 200", status)
	}
	// A day after the first share, sam shares again; the count of shares then holds at three.
	x.Clk.Advance(start.Add(24 * time.Hour).Sub(x.Clk.Now()))
	share(rows[2].RequestID, 1)
	share(rows[3].RequestID, 1)
	x.Clk.Advance(time.Minute)
	share(rows[4].RequestID, 1)
	_, d, _ := x.member("eva")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 8, d)
	var eva store.HistoryRequestRow
	for _, r := range x.requests() {
		if r.JoinerDevice == d {
			eva = r
		}
	}
	status, body = x.claim(eva.RequestID, samTok)
	if status != http.StatusTooManyRequests || x.ErrCode(body) != "E_RATE_LIMITED" {
		t.Fatalf("a fourth share in a day = %d, want 429 E_RATE_LIMITED", status)
	}
	if wait := retryAfterOf(t, body); wait != uint64((24*time.Hour - 2*time.Minute).Milliseconds()) {
		t.Fatalf("retry_after_ms = %d, want a day from the oldest share", wait)
	}
}

// A role granted to many people at once raises one request per device and channel, however the
// delivery service splits their Adds over commits, and however often a device appears in them.
func TestABulkRoleGrantRaisesOneRequestPerDeviceAndChannel(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ctx := t.Context()
	crew := createRole(t, x.env, x.cid, x.ownerTok, "crew", 1, 0)
	// Two private channels only the crew sees, each with its text group.
	var channels, groups []id.ID
	for _, name := range []string{"crew-a", "crew-b"} {
		ch, _, status := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, name)
		if status != http.StatusCreated {
			t.Fatalf("create %s = %d", name, status)
		}
		everyone := everyoneRoleOf(t, x.env, x.cid)
		for _, o := range []store.OverwriteRow{
			{ChannelID: ch, TargetKind: 0, TargetID: everyone, Deny: uint64(api.PermViewChannel)},
			{ChannelID: ch, TargetKind: 0, TargetID: crew, Allow: uint64(api.PermViewChannel | api.PermReadHistory)},
		} {
			if err := x.Repo.PutOverwrite(ctx, o); err != nil {
				t.Fatalf("PutOverwrite: %v", err)
			}
		}
		channels = append(channels, ch)
		groups = append(groups, seedTextGroup(t, x.env, ch, x.cid))
	}
	var users []id.ID
	var devices []id.ID
	for _, name := range []string{"mia", "ben", "liv"} {
		u, d, _ := x.member(name)
		d2, _ := x.device(u)
		users = append(users, u)
		devices = append(devices, d, d2)
	}
	x.Clk.Advance(time.Hour)
	for _, u := range users {
		grant(t, x.env, x.cid, x.ownerTok, u, crew, http.StatusNoContent)
	}
	// Each group's Adds land in two commits that overlap, then a third repeats one device.
	for _, g := range groups {
		x.commit(g, 10, devices[:4]...)
		x.commit(g, 11, devices[2:]...)
		x.commit(g, 12, devices[0])
	}
	rows := x.requests()
	seen := map[[2]id.ID]int{}
	for _, r := range rows {
		seen[[2]id.ID{r.ChannelID, r.JoinerDevice}]++
	}
	for _, ch := range channels {
		for _, d := range devices {
			if seen[[2]id.ID{ch, d}] != 1 {
				t.Fatalf("channel %s device %s has %d requests, want 1", ch, d, seen[[2]id.ID{ch, d}])
			}
		}
	}
	if len(rows) != len(channels)*len(devices) {
		t.Fatalf("%d requests, want %d", len(rows), len(channels)*len(devices))
	}
}

// The routes need an enrolled session and the share_history bit, channel by channel: a member who
// cannot see a channel never lists its requests, and the joiner never lists their own.
func TestHistoryRequestsAreListedOnlyToSharersOfTheirChannel(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	sam, _, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	_, _, patTok := x.member("pat")
	mia, phone, miaTok := x.member("mia")
	x.grantRole(mia, "mia-sharer", 3, api.PermShareHistory)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	if got := x.listOpen(samTok); len(got) != 1 {
		t.Fatalf("a sharer lists %d, want 1", len(got))
	}
	for name, tok := range map[string]string{"a plain member": patTok, "the joiner": miaTok} {
		if got := x.listOpen(tok); len(got) != 0 {
			t.Fatalf("%s lists %+v, want nothing", name, got)
		}
	}
	rid := x.onlyRequest().RequestID
	if status, _ := x.claim(rid, miaTok); status != http.StatusForbidden {
		t.Fatalf("the joiner's own claim = %d, want 403", status)
	}
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: sam,
		Deny: uint64(api.PermShareHistory)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if got := x.listOpen(samTok); len(got) != 0 {
		t.Fatalf("a sharer denied share_history in the channel lists %+v", got)
	}
	if status, _ := x.claim(rid, samTok); status != http.StatusForbidden {
		t.Fatalf("a claim without share_history in the channel = %d, want 403", status)
	}
	for _, p := range []string{"/v1/history/requests", requestPath(rid, "")} {
		if status, _ := x.Do(http.MethodGet, p, "", nil); status != http.StatusUnauthorized {
			t.Fatalf("GET %s without a session = %d, want 401", p, status)
		}
	}
}

// The sweep expires a request 30 days old, and one whose joiner lost the channel.
func TestTheSweepExpiresOldAndOrphanedRequests(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	_, phone, miaTok := x.member("mia")
	ben, benPhone, _ := x.member("ben")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, phone)
	x.Clk.Advance(time.Hour)
	x.commit(x.group, 8, benPhone)
	if n := len(x.requests()); n != 2 {
		t.Fatalf("%d requests, want 2", n)
	}
	// Ben loses the channel.
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: ben,
		Deny: uint64(api.PermViewChannel)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if err := x.h.Sweep(t.Context()); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if r := x.onlyRequest(); r.JoinerUser == ben {
		t.Fatalf("ben's request survived his losing the channel")
	}
	// Mia's is 30 days old a minute short of 30 days after it was raised... and then it is not.
	x.Clk.Advance(30*24*time.Hour - time.Hour - time.Second)
	if err := x.h.Sweep(t.Context()); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	rid := x.onlyRequest().RequestID
	x.Clk.Advance(2 * time.Second)
	if err := x.h.Sweep(t.Context()); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := len(x.requests()); n != 0 {
		t.Fatalf("%d requests after 30 days, want none", n)
	}
	if status, st := x.state(rid, miaTok); status != http.StatusOK || st.State != 3 {
		t.Fatalf("the joiner reads %d %+v, want expired", status, st)
	}
}

// everyoneRoleOf is the community's @everyone role, the one at position 0.
func everyoneRoleOf(t *testing.T, e *env, cid id.ID) id.ID {
	t.Helper()
	roles, err := e.Repo.ListRoles(t.Context(), cid)
	if err != nil {
		t.Fatalf("ListRoles: %v", err)
	}
	for _, r := range roles {
		if r.Position == 0 {
			return r.ID
		}
	}
	t.Fatal("no @everyone role")
	return id.ID{}
}
