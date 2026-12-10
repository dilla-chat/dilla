package api_test

// Part C wave 4 (Task 20): history requests (protocol/09 § History). A device that gains a channel
// raises one request in the commit that adds it to the channel's text group (ds.Options.Joins, the
// seam internal/ds tests); the channel's other members who hold share_history are told by op 22;
// exactly one sharer device claims it, within the channel's claim limit and its own daily limits, and
// reports it done. The joiner's device reads its state. The bundle itself is the sharer's (Task 23):
// nothing here carries content.

import (
	"bytes"
	"context"
	"errors"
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
	"github.com/dilla-chat/dilla/internal/server"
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
	// limits are the [history] limits the routes were built with.
	limits api.HistoryLimits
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

// A device created after its person gained the channel, beside a sibling device that still holds a
// leaf of the group, is a new device of a member: the sibling has the history, and nothing is
// raised (Task 12 raises a request only for a returning device, one with no live sibling leaf).
func TestANewDeviceBesideALiveSiblingRaisesNoRequest(t *testing.T) {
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

// Task 12 (alpha.30, Jonas 2026-12-10 "Yes, share up to depth"): a member returning on a new
// device, with no other live device holding a leaf of a community channel's group, raises exactly one
// request per channel they can read, though their membership predates the device and, for a channel
// made after they joined, the group. The old device is revoked with its leaves not yet removed: a
// revoked leaf is no live sibling. The request is listed, claimable and kept by the sweep.
func TestAReturningDeviceRaisesOneRequest(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ctx := t.Context()
	mia, phone, _ := x.member("mia")
	x.seedLeaf(x.group, phone) // mia's phone, in the group since before Task 20
	x.Clk.Advance(24 * time.Hour)
	later, _, status := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, "senare")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	laterGroup := seedTextGroup(t, x.env, later, x.cid) // younger than mia's membership
	hidden, _, status := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, "dolt")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	if err := x.Repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: hidden, TargetKind: 1, TargetID: mia,
		Deny: uint64(api.PermReadHistory)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	hiddenGroup := seedTextGroup(t, x.env, hidden, x.cid)
	x.seedLeaf(laterGroup, phone)
	x.seedLeaf(hiddenGroup, phone)
	x.Clk.Advance(60 * 24 * time.Hour)
	if err := x.Repo.RevokeDevice(ctx, phone, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
	laptop, laptopTok := x.device(mia)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, laptop)
	x.commit(laterGroup, 3, laptop)
	x.commit(hiddenGroup, 3, laptop)

	rows := x.requests()
	if len(rows) != 2 {
		t.Fatalf("%d requests, want one per channel mia can read: %+v", len(rows), rows)
	}
	now := x.Clk.Now().Unix()
	got := map[id.ID]store.HistoryRequestRow{}
	for _, r := range rows {
		if r.JoinerUser != mia || r.JoinerDevice != laptop || r.MembershipAdded != now || r.Created != now ||
			r.State != store.HistoryRequestOpen {
			t.Fatalf("request = %+v, want an open request of mia's laptop keyed at now %d", r, now)
		}
		got[r.ChannelID] = r
	}
	if _, ok := got[x.ch]; !ok {
		t.Fatalf("no request in the first channel: %+v", rows)
	}
	if r, ok := got[later]; !ok || r.GroupID != laterGroup {
		t.Fatalf("no request in the younger channel's group: %+v", rows)
	}
	if n := len(x.gw.told(x.owner)); n != 2 {
		t.Fatalf("the owner was told %d times, want twice", n)
	}
	if open := x.listOpen(x.ownerTok); len(open) != 2 {
		t.Fatalf("the owner lists %d requests, want 2", len(open))
	}
	if err := x.h.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := len(x.requests()); n != 2 {
		t.Fatalf("%d requests after the sweep, want the 2 kept", n)
	}
	r := got[x.ch]
	if status, body := x.claim(r.RequestID, x.ownerTok); status != http.StatusOK {
		t.Fatalf("the owner's claim = %d (%x), want 200", status, body)
	}
	if status, st := x.state(r.RequestID, laptopTok); status != http.StatusOK || st.State != uint64(store.HistoryRequestClaimed) || st.DepthDays != 30 {
		t.Fatalf("the laptop reads its request: %d %+v, want 200, claimed, depth 30", status, st)
	}
}

// Task 12 (ruling T12-c): a channel made after mia joined, its group founded with her existing
// phone in its first commit. She holds no other leaf of the new group, but her device is older than
// the group: she is a founding member, not returning, and nothing is raised; nobody is told.
func TestFoundingMembersOfANewChannelRaiseNothing(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	_, phone, _ := x.member("mia")
	x.seedLeaf(x.group, phone)
	x.Clk.Advance(24 * time.Hour)
	fresh, _, status := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, "ny")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	x.Clk.Advance(time.Second) // the creator's client registers the group after the channel exists
	freshGroup := seedTextGroup(t, x.env, fresh, x.cid)
	x.Clk.Advance(time.Minute)
	x.commit(freshGroup, 1, x.sess[x.ownerTok].DeviceID, phone)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a founding Add raised %+v", rows)
	}
	if n := len(x.gw.told(x.owner)); n != 0 {
		t.Fatalf("the owner was told %d times, want never", n)
	}
}

// privateChat is groupDM for either private kind: a DM (two participants) or a group DM.
func (x *historyEnv) privateChat(kind uint8, participants ...id.ID) (id.ID, id.ID) {
	x.t.Helper()
	ctx := x.t.Context()
	now := x.Clk.Now().Unix()
	ch := id.New()
	if err := x.Repo.CreateChannel(ctx, store.ChannelRow{ID: ch, Kind: kind, Mode: api.ModeE2EE,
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

// Task 12: a returning device of a DM or group DM raises nothing. There the sharer's proof of
// newness (history_joined_at, JOINER_NOT_NEW) is the protection, and an existing participant is not
// new.
func TestAReturningDeviceGetsNoRequestInADM(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ctx := t.Context()
	alice, aliceTok := x.NewUser("alice")
	bob, bobTok := x.NewUser("bob")
	carol, carolTok := x.NewUser("carol")
	aliceDevice, bobDevice, carolDevice := x.sess[aliceTok].DeviceID, x.sess[bobTok].DeviceID, x.sess[carolTok].DeviceID
	groupDM, groupDMGroup := x.privateChat(api.ChannelGroupDM, alice, bob)
	_, dmGroup := x.privateChat(api.ChannelDM, alice, carol)
	x.seedLeaf(groupDMGroup, aliceDevice, bobDevice)
	x.seedLeaf(dmGroup, aliceDevice, carolDevice)
	x.Clk.Advance(time.Hour)
	// Carol joins the group DM later: her device raises the usual request.
	if err := x.Repo.PutChannelMember(ctx, groupDM, carol, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
	x.commit(groupDMGroup, 1, carolDevice)
	first := x.onlyRequest()
	x.Clk.Advance(30 * 24 * time.Hour)
	// Bob and carol come back on new devices; their old ones are revoked.
	for _, d := range []id.ID{bobDevice, carolDevice} {
		if err := x.Repo.RevokeDevice(ctx, d, x.Clk.Now().Unix()); err != nil {
			t.Fatalf("RevokeDevice: %v", err)
		}
	}
	bobNew, _ := x.device(bob)
	carolNew, _ := x.device(carol)
	x.Clk.Advance(time.Minute)
	x.commit(groupDMGroup, 2, bobNew, carolNew)
	x.commit(dmGroup, 1, carolNew)
	if r := x.onlyRequest(); r.RequestID != first.RequestID {
		t.Fatalf("a returning device in a DM or group DM raised %+v", r)
	}
}

// Task 12: a returning device's fingerprint window starts at the later of the depth and the member's
// real membership start: rows from before mia joined the community are never served to it.
func TestAReturningDevicesWindowStopsAtTheMembershipStart(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits()) // depth 30
	ctx := t.Context()
	day := int64(24 * 60 * 60)
	sam, samDevice, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	x.Clk.Advance(20 * 24 * time.Hour)
	mia, phone, _ := x.member("mia")
	start := x.Clk.Now().Unix()
	x.seedLeaf(x.group, phone)
	x.Clk.Advance(10 * 24 * time.Hour)
	if err := x.Repo.RevokeDevice(ctx, phone, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
	laptop, laptopTok := x.device(mia)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, laptop)
	r := x.onlyRequest()
	if r.JoinerDevice != laptop || r.Created-30*day >= start {
		t.Fatalf("request = %+v; the case needs the depth to reach before mia's start %d", r, start)
	}
	if status, body := x.claim(r.RequestID, samTok); status != http.StatusOK {
		t.Fatalf("claim = %d (%x)", status, body)
	}
	x.print(x.group, 1, 2, sam, samDevice, start-day, 0) // inside the depth, before mia joined
	x.print(x.group, 2, 3, sam, samDevice, start-1, 0)
	x.print(x.group, 3, 4, sam, samDevice, start, 0) // her membership's first second
	x.print(x.group, 4, 5, sam, samDevice, r.Created-60, 0)
	if status, rows := x.fingerprints(r.RequestID, x.group, laptopTok, ""); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{3, 4}) {
		t.Fatalf("depth 30: %d %v, want seqs 3 and 4", status, seqsOf(rows))
	}
	if err := x.Repo.SetChannelHistoryPolicy(ctx, x.ch, -1, x.owner, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	if status, rows := x.fingerprints(r.RequestID, x.group, laptopTok, ""); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{3, 4}) {
		t.Fatalf("all history: %d %v, want seqs 3 and 4", status, seqsOf(rows))
	}
}

// Task 12: a returning device raises one request per membership. Its resyncs, the request done, and
// a later commit of the device again raise nothing more; nobody is told again.
func TestAResyncOfAReturningDeviceRaisesNothingMore(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	ctx := t.Context()
	mia, phone, _ := x.member("mia")
	x.seedLeaf(x.group, phone)
	x.Clk.Advance(24 * time.Hour)
	if err := x.Repo.RevokeDevice(ctx, phone, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
	laptop, _ := x.device(mia)
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, laptop)
	first := x.onlyRequest()
	for epoch := uint64(8); epoch < 11; epoch++ {
		x.Clk.Advance(time.Minute)
		x.commit(x.group, epoch, laptop)
	}
	if r := x.onlyRequest(); r.RequestID != first.RequestID {
		t.Fatalf("the request is %s after the resyncs, want the first %s", r.RequestID, first.RequestID)
	}
	if status, body := x.claim(first.RequestID, x.ownerTok); status != http.StatusOK {
		t.Fatalf("claim = %d (%x)", status, body)
	}
	if status, _ := x.Do(http.MethodPost, requestPath(first.RequestID, "done"), x.ownerTok, []any{uint64(10)}); status != http.StatusNoContent {
		t.Fatalf("done = %d", status)
	}
	x.Clk.Advance(time.Hour)
	x.commit(x.group, 11, laptop)
	if rows := x.requests(); len(rows) != 0 {
		t.Fatalf("a resync after the share raised %+v", rows)
	}
	if n := len(x.gw.told(x.owner)); n != 1 {
		t.Fatalf("the owner was told %d times, want once", n)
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
	x := historyBlobEnv(t, limits)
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
	// A share stores part and reports done with a size of its own choosing (Task 21): only the bytes
	// the instance stored count, never the reported ones.
	share := func(rid id.ID, part []byte, reported uint64) {
		t.Helper()
		if status, body := x.claim(rid, samTok); status != http.StatusOK {
			t.Fatalf("claim = %d (%x)", status, body)
		}
		if status, body := x.putHistoryPart(x.ch, rid, samTok, part); status != http.StatusCreated {
			t.Fatalf("history part = %d (%x)", status, body)
		}
		if status, _ := x.Do(http.MethodPost, requestPath(rid, "done"), samTok, []any{reported}); status != http.StatusNoContent {
			t.Fatalf("done = %d", status)
		}
	}
	// The bytes: 1000 stored in one share fill the day, whatever the claimant reported.
	start := x.Clk.Now()
	share(rows[0].RequestID, randomPart(t, 1000), 1)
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
	// A day after the first share, sam shares again, reporting far more than the day's volume, which
	// spends nothing; the count of shares then holds at three. The one-byte parts differ by
	// construction: equal bytes would be a re-PUT of a stored part (200, not 201), which random single
	// bytes were about one run in eighty-five.
	x.Clk.Advance(start.Add(24 * time.Hour).Sub(x.Clk.Now()))
	share(rows[2].RequestID, []byte{2}, 1<<40)
	share(rows[3].RequestID, []byte{3}, 1<<40)
	x.Clk.Advance(time.Minute)
	share(rows[4].RequestID, []byte{4}, 0)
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

// ------------------------------------------------------------------ Task 21: the fingerprint route

// fingerprintRow is one row of GET /v1/history/requests/{id}/fingerprints: [seq, epoch,
// uploader_user, uploader_device, C, T, recv_ts] (ruling R78).
type fingerprintRow struct {
	_              struct{} `cbor:",toarray"`
	Seq            uint64
	Epoch          uint64
	UploaderUser   id.ID
	UploaderDevice id.ID
	C              []byte
	T              []byte
	RecvTS         uint64
}

func fingerprintsPath(rid, group id.ID, query string) string {
	p := requestPath(rid, "fingerprints") + "?group=" + group.String()
	if query != "" {
		p += "&" + query
	}
	return p
}

// fingerprints GETs the route as tok and answers the status and, on 200, the rows, each checked to
// be exactly seven elements.
func (x *historyEnv) fingerprints(rid, group id.ID, tok, query string) (int, []fingerprintRow) {
	x.t.Helper()
	status, body := x.Do(http.MethodGet, fingerprintsPath(rid, group, query), tok, nil)
	if status != http.StatusOK {
		return status, nil
	}
	var raw [][]cbor.RawMessage
	mustUnmarshal(x.t, body, &raw)
	for i, r := range raw {
		if len(r) != 7 {
			x.t.Fatalf("fingerprint row %d has %d elements, want 7", i, len(r))
		}
	}
	var out []fingerprintRow
	mustUnmarshal(x.t, body, &out)
	return status, out
}

// print stores the fingerprint row an upload into group at seq and epoch by user's device at recv
// writes, with its class.
func (x *historyEnv) print(group id.ID, seq, epoch uint64, user, device id.ID, recv int64, class uint8) {
	x.t.Helper()
	c := class
	if err := x.Repo.PutFingerprint(x.t.Context(), store.FingerprintRow{
		GroupID: group, Seq: seq, ChannelID: x.ch, Epoch: epoch, UploaderDevice: device,
		CommitmentC: bytes.Repeat([]byte{byte(seq)}, 32), FrankingTag: bytes.Repeat([]byte{byte(seq + 100)}, 32),
		RecvTS: recv, FrankingKeyID: id.New(), UploaderUser: user, Class: &c,
	}); err != nil {
		x.t.Fatalf("PutFingerprint: %v", err)
	}
}

func seqsOf(rows []fingerprintRow) []uint64 {
	out := []uint64{}
	for _, r := range rows {
		out = append(out, r.Seq)
	}
	return out
}

// A claimed request with a sharer: mia's phone joined at epoch 7, sam holds share_history and has
// claimed it. Answers the request and the people.
type fingerprintFixture struct {
	rid                 id.ID
	mia, sam            id.ID
	miaPhone, samDevice id.ID
	miaTok, samTok      string
	joined              int64
}

func (x *historyEnv) claimedRequest() fingerprintFixture {
	x.t.Helper()
	var f fingerprintFixture
	f.sam, f.samDevice, f.samTok = x.member("sam")
	x.grantRole(f.sam, "sharers", 2, api.PermShareHistory)
	f.mia, f.miaPhone, f.miaTok = x.member("mia")
	x.Clk.Advance(time.Minute)
	x.commit(x.group, 7, f.miaPhone)
	r := x.onlyRequest()
	f.rid, f.joined = r.RequestID, r.Created
	if status, body := x.claim(f.rid, f.samTok); status != http.StatusOK {
		x.t.Fatalf("claim = %d (%x)", status, body)
	}
	return f
}

// Only the joiner's own device reads the fingerprints of its request, and only once the request is
// claimed or done: an open request, another device of the joiner, the sharer, a member, a stranger
// and no session are refused; a group that is not the channel's is 404, and a malformed one 400.
// Each row is the seven values of ruling R78, the uploading user among them.
func TestOnlyTheJoinerReadsFingerprints(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	sam, samDevice, samTok := x.member("sam")
	x.grantRole(sam, "sharers", 2, api.PermShareHistory)
	mia, phone, miaTok := x.member("mia")
	_, laptopTok := x.device(mia)
	_, _, patTok := x.member("pat")
	_, strangerTok := x.NewUser("stranger")
	x.Clk.Advance(time.Minute)
	sent := x.Clk.Now().Unix() - 30
	x.print(x.group, 1, 3, sam, samDevice, sent, 0)
	x.commit(x.group, 7, phone)
	r := x.onlyRequest()
	if status, _ := x.fingerprints(r.RequestID, x.group, miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("the joiner reads an open request's fingerprints: %d, want 404", status)
	}
	if status, body := x.claim(r.RequestID, samTok); status != http.StatusOK {
		t.Fatalf("claim = %d (%x)", status, body)
	}
	status, rows := x.fingerprints(r.RequestID, x.group, miaTok, "")
	if status != http.StatusOK || len(rows) != 1 {
		t.Fatalf("the joiner reads %d %+v, want 200 and the one row", status, rows)
	}
	if got := rows[0]; got.Seq != 1 || got.Epoch != 3 || got.UploaderUser != sam || got.UploaderDevice != samDevice ||
		!bytes.Equal(got.C, bytes.Repeat([]byte{1}, 32)) || !bytes.Equal(got.T, bytes.Repeat([]byte{101}, 32)) ||
		got.RecvTS != uint64(sent) {
		t.Fatalf("the row = %+v, want seq 1, epoch 3, sam on his device, C, T and recv_ts %d", got, sent)
	}
	for name, tok := range map[string]string{"the joiner's other device": laptopTok, "the sharer": samTok,
		"a member": patTok, "a stranger": strangerTok, "the owner": x.ownerTok} {
		if status, _ := x.fingerprints(r.RequestID, x.group, tok, ""); status != http.StatusNotFound {
			t.Fatalf("%s reads the fingerprints: %d, want 404", name, status)
		}
	}
	if status, _ := x.fingerprints(r.RequestID, x.group, "", ""); status != http.StatusUnauthorized {
		t.Fatalf("no session reads the fingerprints: %d, want 401", status)
	}
	if status, _ := x.fingerprints(id.New(), x.group, miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("an unknown request: %d, want 404", status)
	}
	other, _, created := newChannel(t, x.env, x.cid, x.ownerTok, 0, 0, 0, "annat")
	if created != http.StatusCreated {
		t.Fatalf("create channel = %d", created)
	}
	if status, _ := x.fingerprints(r.RequestID, seedTextGroup(t, x.env, other, x.cid), miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("another channel's group: %d, want 404", status)
	}
	if status, _ := x.fingerprints(r.RequestID, id.New(), miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("an unknown group: %d, want 404", status)
	}
	if status, _ := x.Do(http.MethodGet, requestPath(r.RequestID, "fingerprints")+"?group=zz", miaTok, nil); status != http.StatusBadRequest {
		t.Fatalf("a malformed group: %d, want 400", status)
	}
	if status, _ := x.Do(http.MethodGet, requestPath(r.RequestID, "fingerprints"), miaTok, nil); status != http.StatusBadRequest {
		t.Fatalf("no group: %d, want 400", status)
	}
	if status, _ := x.Do(http.MethodPost, requestPath(r.RequestID, "done"), samTok, []any{uint64(10)}); status != http.StatusNoContent {
		t.Fatalf("done = %d", status)
	}
	if status, rows := x.fingerprints(r.RequestID, x.group, miaTok, ""); status != http.StatusOK || len(rows) != 1 {
		t.Fatalf("the joiner reads a done request's fingerprints: %d %+v, want 200 and the row", status, rows)
	}
	// A joiner who lost the channel reads nothing.
	if err := x.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: mia,
		Deny: uint64(api.PermReadHistory)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if status, _ := x.fingerprints(r.RequestID, x.group, miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("a joiner without read_history: %d, want 404", status)
	}
}

// The rows stop at the channel's depth, counted back from the request (join time − depth; all for
// the policy −1), never reach the join commit's epoch, and page by from and limit.
func TestFingerprintsStopAtTheDepth(t *testing.T) {
	x := newHistoryEnv(t, api.DefaultHistoryLimits())
	if err := x.Repo.SetChannelHistoryPolicy(t.Context(), x.ch, 7, x.owner, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	f := x.claimedRequest()
	day := int64(24 * 60 * 60)
	x.print(x.group, 1, 4, f.sam, f.samDevice, f.joined-7*day-1, 0) // past the depth
	x.print(x.group, 2, 5, f.sam, f.samDevice, f.joined-7*day, 0)   // the depth's first second
	x.print(x.group, 3, 6, f.sam, f.samDevice, f.joined-1, 1)
	x.print(x.group, 4, 7, f.sam, f.samDevice, f.joined, 0) // the join commit's epoch
	x.print(x.group, 5, 8, f.sam, f.samDevice, f.joined+60, 0)
	if status, rows := x.fingerprints(f.rid, x.group, f.miaTok, ""); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{2, 3}) {
		t.Fatalf("depth 7: %d %v, want seqs 2 and 3", status, seqsOf(rows))
	}
	if status, rows := x.fingerprints(f.rid, x.group, f.miaTok, "from=3"); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{3}) {
		t.Fatalf("from 3: %d %v, want seq 3", status, seqsOf(rows))
	}
	if status, rows := x.fingerprints(f.rid, x.group, f.miaTok, "limit=1"); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{2}) {
		t.Fatalf("limit 1: %d %v, want seq 2", status, seqsOf(rows))
	}
	if err := x.Repo.SetChannelHistoryPolicy(t.Context(), x.ch, -1, x.owner, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	if status, rows := x.fingerprints(f.rid, x.group, f.miaTok, ""); status != http.StatusOK || !slices.Equal(seqsOf(rows), []uint64{1, 2, 3}) {
		t.Fatalf("all: %d %v, want seqs 1 to 3", status, seqsOf(rows))
	}
	if err := x.Repo.SetChannelHistoryPolicy(t.Context(), x.ch, 0, x.owner, x.Clk.Now().Unix()); err != nil {
		t.Fatalf("SetChannelHistoryPolicy: %v", err)
	}
	if status, _ := x.fingerprints(f.rid, x.group, f.miaTok, ""); status != http.StatusNotFound {
		t.Fatalf("history off: %d, want 404", status)
	}
}

// The rows are served after the ciphertext is gone: retention deleted the message, and the joiner
// still reads its fingerprint.
func TestFingerprintsOutliveTheCiphertext(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := newHistoryEnvOn(t, repo, api.DefaultHistoryLimits())
			ctx := t.Context()
			sam, samDevice, samTok := x.member("sam")
			x.grantRole(sam, "sharers", 2, api.PermShareHistory)
			_, phone, miaTok := x.member("mia")
			x.Clk.Advance(time.Minute)
			sent := x.Clk.Now().Unix() - 60
			class := uint8(0)
			if err := x.Repo.PutAppMessage(ctx, store.AppMessageRow{GroupID: x.group, Seq: 1, Epoch: 3, UploaderDevice: samDevice,
				Blob: []byte("ct"), CommitmentC: bytes.Repeat([]byte{1}, 32), FrankingTag: bytes.Repeat([]byte{101}, 32),
				Size: 2, Created: sent, FrankingKeyID: id.New(), Class: &class}); err != nil {
				t.Fatalf("PutAppMessage: %v", err)
			}
			x.print(x.group, 1, 3, sam, samDevice, sent, 0)
			x.commit(x.group, 7, phone)
			r := x.onlyRequest()
			if status, body := x.claim(r.RequestID, samTok); status != http.StatusOK {
				t.Fatalf("claim = %d (%x)", status, body)
			}
			if _, err := x.Repo.PruneAppMessages(ctx, x.group, 1, 0, x.Clk.Now().Unix()); err != nil {
				t.Fatalf("PruneAppMessages: %v", err)
			}
			if _, err := x.Repo.GetAppMessage(ctx, x.group, 1); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("the message survived retention: %v", err)
			}
			if status, rows := x.fingerprints(r.RequestID, x.group, miaTok, ""); status != http.StatusOK || len(rows) != 1 ||
				rows[0].Seq != 1 || rows[0].UploaderUser != sam {
				t.Fatalf("after retention the joiner reads %d %+v, want the message's row", status, rows)
			}
		})
	}
}

// Ruling R80: a history envelope (class 2) is never shared, so its row is left out: it must not
// read as a gap on the joiner.
func TestFingerprintsLeaveOutHistoryEnvelopes(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := newHistoryEnvOn(t, repo, api.DefaultHistoryLimits())
			f := x.claimedRequest()
			x.print(x.group, 1, 3, f.sam, f.samDevice, f.joined-60, 0)
			x.print(x.group, 2, 3, f.sam, f.samDevice, f.joined-50, 2)
			x.print(x.group, 3, 4, f.sam, f.samDevice, f.joined-40, 1)
			if status, rows := x.fingerprints(f.rid, x.group, f.miaTok, ""); status != http.StatusOK ||
				!slices.Equal(seqsOf(rows), []uint64{1, 3}) {
				t.Fatalf("the joiner reads %d %v, want seqs 1 and 3 without the history envelope", status, seqsOf(rows))
			}
		})
	}
}

// ------------------------------------------------------------------ Task 21: class 2's rule

// checkHistory asks the production post policy about a class-2 upload of size bytes by tok's device
// into group, in a transaction, as the delivery service does.
func (x *historyEnv) checkHistory(group id.ID, tok string, size uint64) error {
	x.t.Helper()
	ctx := x.t.Context()
	g, err := x.Repo.GetGroup(ctx, group)
	if err != nil {
		x.t.Fatalf("GetGroup: %v", err)
	}
	s := x.sess[tok]
	p := api.PostPolicy{Repo: x.Repo, Resolver: api.NewResolver(x.Repo), History: x.limits}
	return x.Repo.Tx(ctx, func(tx store.Repository) error {
		return p.CheckHistoryTx(ctx, tx, g, s.UserID, s.DeviceID, size, x.Clk.Now().Unix())
	})
}

func wantRefused(t *testing.T, label string, err error, status int, code server.Code) {
	t.Helper()
	wantPolicyRefusal(t, label, err, status, code)
}

// A class-2 upload in a community channel needs share_history and a live claim by this device in
// the channel; it spends the claim's daily volume by its measured size. In a DM or group DM it needs
// participation and a live claim (ruling R76).
func TestClassTwoNeedsALiveClaim(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			limits := api.DefaultHistoryLimits()
			limits.ShareBytesPerDay = 1000
			limits.ClaimSeconds = 7200
			x := newHistoryEnvOn(t, repo, limits)
			ctx := t.Context()
			sam, _, samTok := x.member("sam")
			x.grantRole(sam, "sharers", 2, api.PermShareHistory)
			_, samLaptopTok := x.device(sam)
			ola, _, olaTok := x.member("ola")
			x.grantRole(ola, "sharers-too", 3, api.PermShareHistory)
			_, _, patTok := x.member("pat")
			_, phone, miaTok := x.member("mia")
			x.Clk.Advance(time.Minute)
			x.commit(x.group, 7, phone)
			rid := x.onlyRequest().RequestID
			for name, tok := range map[string]string{"a sharer without a claim": samTok, "a member": patTok, "the joiner": miaTok} {
				wantRefused(t, name, x.checkHistory(x.group, tok, 10), http.StatusForbidden, server.CodeForbidden)
			}
			if status, body := x.claim(rid, samTok); status != http.StatusOK {
				t.Fatalf("claim = %d (%x)", status, body)
			}
			if err := x.checkHistory(x.group, samTok, 400); err != nil {
				t.Fatalf("the claimant's envelope: %v", err)
			}
			wantRefused(t, "the claimant's other device", x.checkHistory(x.group, samLaptopTok, 10), http.StatusForbidden, server.CodeForbidden)
			wantRefused(t, "another sharer", x.checkHistory(x.group, olaTok, 10), http.StatusForbidden, server.CodeForbidden)
			if u, err := x.Repo.HistoryShareUsage(ctx, x.ch, sam, 0); err != nil || u.Bytes != 400 {
				t.Fatalf("usage = %+v, %v; want the 400 bytes measured", u, err)
			}
			// Past the day's volume: 429 with the wait until the claim is a day old, and nothing spent.
			x.Clk.Advance(time.Hour)
			err := x.checkHistory(x.group, samTok, 601)
			wantRefused(t, "past the volume", err, http.StatusTooManyRequests, server.CodeRateLimited)
			if u, _ := x.Repo.HistoryShareUsage(ctx, x.ch, sam, 0); u.Bytes != 400 {
				t.Fatalf("a refused envelope spent: %d bytes", u.Bytes)
			}
			if err := x.checkHistory(x.group, samTok, 600); err != nil {
				t.Fatalf("up to the volume: %v", err)
			}
			// A call group of the channel takes no history envelope.
			call := seedGroupOfKind(t, x.env, x.ch, x.cid, 1)
			wantRefused(t, "a call group", x.checkHistory(call, samTok, 1), http.StatusForbidden, server.CodeForbidden)
			// Without share_history in the channel the claim is not enough.
			if err := x.Repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: x.ch, TargetKind: 1, TargetID: sam,
				Deny: uint64(api.PermShareHistory)}); err != nil {
				t.Fatalf("PutOverwrite: %v", err)
			}
			wantRefused(t, "without share_history", x.checkHistory(x.group, samTok, 0), http.StatusForbidden, server.CodeForbidden)
			// The claim lapses: refused.
			if err := x.Repo.DeleteOverwrite(ctx, x.ch, 1, sam); err != nil {
				t.Fatalf("DeleteOverwrite: %v", err)
			}
			if err := x.checkHistory(x.group, samTok, 0); err != nil {
				t.Fatalf("share_history again: %v", err)
			}
			x.Clk.Advance(time.Duration(limits.ClaimSeconds) * time.Second)
			wantRefused(t, "a lapsed claim", x.checkHistory(x.group, samTok, 0), http.StatusForbidden, server.CodeForbidden)

			// A group DM: a participant with a live claim, without share_history.
			alice, aliceTok := x.NewUser("alice")
			bob, bobTok := x.NewUser("bob")
			carol, carolTok := x.NewUser("carol")
			_, daveTok := x.NewUser("dave")
			dm, dmGroup := x.groupDM(alice, bob)
			x.Clk.Advance(time.Minute)
			if err := x.Repo.PutChannelMember(ctx, dm, carol, x.Clk.Now().Unix()); err != nil {
				t.Fatalf("PutChannelMember: %v", err)
			}
			x.commit(dmGroup, 2, x.sess[carolTok].DeviceID)
			var dmReq id.ID
			for _, r := range x.requests() {
				if r.ChannelID == dm {
					dmReq = r.RequestID
				}
			}
			wantRefused(t, "a participant without a claim", x.checkHistory(dmGroup, aliceTok, 10), http.StatusForbidden, server.CodeForbidden)
			if status, body := x.claim(dmReq, bobTok); status != http.StatusOK {
				t.Fatalf("a participant's claim = %d (%x)", status, body)
			}
			if err := x.checkHistory(dmGroup, bobTok, 10); err != nil {
				t.Fatalf("the claimant participant's envelope: %v", err)
			}
			wantRefused(t, "a non-participant", x.checkHistory(dmGroup, daveTok, 10), http.StatusForbidden, server.CodeForbidden)
			if err := x.Repo.DeleteChannelMember(ctx, dm, bob); err != nil {
				t.Fatalf("DeleteChannelMember: %v", err)
			}
			wantRefused(t, "a claimant who left", x.checkHistory(dmGroup, bobTok, 10), http.StatusForbidden, server.CodeForbidden)
		})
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
