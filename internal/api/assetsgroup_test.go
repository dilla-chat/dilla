package api_test

// Soundboard Task 6: the community's assets group (MLS kind 4, spec § 1) on the instance. The route
// GET /v1/communities/{id}/assets-group, registration by any non-Bot member device through the real
// channel source, delivery service and wasm core (testkit/fixtures/registration's assets-* groups,
// bound to community 0x6a…), the batched Adds after it, and the Removes and Close that follow
// community membership.

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// assetsCommunity is the community the registration fixture's assets groups are bound to.
var assetsCommunity = func() id.ID {
	var c id.ID
	for i := range c {
		c[i] = 0x6a
	}
	return c
}()

// assetsGroupHarness is the real delivery service over the real channel source, with the
// registration fixture's creator a member (and the owner) of community 0x6a…, and the assets-group
// route mounted beside the delivery-service routes.
type assetsGroupHarness struct {
	*groupsAPI
	token string // the fixture creator's session
	logs  *lockedBuffer
}

func newAssetsGroupHarness(t *testing.T) *assetsGroupHarness {
	t.Helper()
	h := newGroupsAPIWith(t, func(repo store.Repository) ds.Channels { return api.StructureChannels{Repo: repo} })
	token := h.registrantToken(t)
	f := apiRegistrationData(t)
	ctx := context.Background()
	if err := h.deps.Repo.CreateCommunity(ctx, store.CommunityRow{
		ID: assetsCommunity, Owner: f.userID, Name: "sounds", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: 1,
	}); err != nil {
		t.Fatalf("CreateCommunity: %v", err)
	}
	if err := h.deps.Repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: assetsCommunity, UserID: f.userID, Joined: 1}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
	logs := &lockedBuffer{}
	// Behind the device-session middleware, as the composition root mounts every authenticated route. The route
	// is a socket route: the test serves the socket mux directly, past a guard that lets every call through (as
	// apitest's env does), so the handler's own answers are what the tests read.
	inner := server.NewMux()
	inner.SetSocketGuard(func(w http.ResponseWriter, r *http.Request, next http.Handler) { next.ServeHTTP(w, r) })
	api.NewAssetsGroup(h.deps.Repo, slog.New(slog.NewJSONHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))).Register(inner)
	h.mux.Handle("GET /v1/communities/{id}/assets-group", h.deps.Sessions.Middleware(inner.SocketMux(), auth.ScopeEnrolled))
	return &assetsGroupHarness{groupsAPI: h, token: token, logs: logs}
}

func assetsGroupPath(cid id.ID) string { return "/v1/communities/" + cid.String() + "/assets-group" }

// readAssetsGroup reads the route as token and answers its one element: the group id, or nil.
func (h *assetsGroupHarness) readAssetsGroup(t *testing.T, token string) *id.ID {
	t.Helper()
	res := h.do(t, http.MethodGet, assetsGroupPath(assetsCommunity), token, nil)
	if res.Code != http.StatusOK {
		t.Fatalf("GET assets-group = %d %x, want 200", res.Code, res.Body.Bytes())
	}
	var body []any
	if err := cborx.Unmarshal(res.Body.Bytes(), &body); err != nil || len(body) != 1 {
		t.Fatalf("assets-group body = %x (%v), want a one-element array", res.Body.Bytes(), err)
	}
	if body[0] == nil {
		return nil
	}
	raw, ok := body[0].([]byte)
	if !ok || len(raw) != 16 {
		t.Fatalf("assets-group element = %#v, want bstr16 or null", body[0])
	}
	var out id.ID
	copy(out[:], raw)
	return &out
}

func (h *assetsGroupHarness) register(t *testing.T, name string) (int, string) {
	t.Helper()
	body, _ := oneLeafBody(t, name)
	res := h.do(t, http.MethodPost, "/v1/groups", h.token, body)
	code := ""
	if res.Code != http.StatusCreated {
		code = errorCode(t, res)
	}
	return res.Code, code
}

func TestAssetsGroupRouteNullThenGroup(t *testing.T) {
	h := newAssetsGroupHarness(t)
	if got := h.readAssetsGroup(t, h.token); got != nil {
		t.Fatalf("before any registration the route names %s, want null", got)
	}
	if status, code := h.register(t, "assets-one-leaf-0"); status != http.StatusCreated {
		t.Fatalf("register the assets group = %d %s, want 201", status, code)
	}
	want := apiRegistrationData(t).groups["assets-one-leaf-0"].groupID
	if got := h.readAssetsGroup(t, h.token); got == nil || *got != want {
		t.Fatalf("after the registration the route names %v, want %s", got, want)
	}
	row, err := h.deps.Repo.GetGroup(context.Background(), want)
	if err != nil || row.Kind != api.GroupAssets || row.TargetID != assetsCommunity || row.CommunityID == nil || *row.CommunityID != assetsCommunity {
		t.Fatalf("the registered row = %+v (%v), want kind 4 on the community", row, err)
	}
	// A non-member and an unknown community get the same 404.
	stranger := h.session
	s1 := h.do(t, http.MethodGet, assetsGroupPath(assetsCommunity), stranger, nil)
	s2 := h.do(t, http.MethodGet, assetsGroupPath(id.New()), h.token, nil)
	if s1.Code != http.StatusNotFound || s2.Code != http.StatusNotFound || !bytes.Equal(s1.Body.Bytes(), s2.Body.Bytes()) {
		t.Fatalf("non-member %d %x, unknown community %d %x; want the same 404", s1.Code, s1.Body.Bytes(), s2.Code, s2.Body.Bytes())
	}
}

// Two member devices register an assets group at once: one gets 201, the other 409 E_GROUP_EXISTS,
// and the route names the winner.
func TestAssetsGroupCreateRace(t *testing.T) {
	h := newAssetsGroupHarness(t)
	names := []string{"assets-one-leaf-0", "assets-one-leaf-1"}
	statuses := make([]int, 2)
	codes := make([]string, 2)
	var wg sync.WaitGroup
	start := make(chan struct{})
	for i, name := range names {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			body, _ := oneLeafBody(t, name)
			res := h.do(t, http.MethodPost, "/v1/groups", h.token, body)
			statuses[i] = res.Code
			if res.Code != http.StatusCreated {
				var out []any
				if err := cborx.Unmarshal(res.Body.Bytes(), &out); err == nil && len(out) > 0 {
					codes[i], _ = out[0].(string)
				}
			}
		}()
	}
	close(start)
	wg.Wait()
	winner := -1
	for i := range names {
		switch {
		case statuses[i] == http.StatusCreated && winner == -1:
			winner = i
		case statuses[i] == http.StatusConflict && codes[i] == "E_GROUP_EXISTS":
		default:
			t.Fatalf("registrations = %v %v, want one 201 and one 409 E_GROUP_EXISTS", statuses, codes)
		}
	}
	if winner == -1 {
		t.Fatalf("registrations = %v %v, want one 201", statuses, codes)
	}
	want := apiRegistrationData(t).groups[names[winner]].groupID
	if got := h.readAssetsGroup(t, h.token); got == nil || *got != want {
		t.Fatalf("the route names %v, want the winner %s", got, want)
	}
	loser := apiRegistrationData(t).groups[names[1-winner]].groupID
	if _, err := h.deps.Repo.GetGroup(context.Background(), loser); err == nil {
		t.Fatal("the losing registration left a group row")
	}
}

// A community whose every channel is server-readable still gets an assets group: E_MODE_READABLE
// does not apply to kind 4 (spec § 1).
func TestAssetsGroupReadableCommunity(t *testing.T) {
	h := newAssetsGroupHarness(t)
	c := assetsCommunity
	if err := h.deps.Repo.CreateChannel(context.Background(), store.ChannelRow{
		ID: id.New(), CommunityID: &c, Kind: api.ChannelText, Mode: api.ModeReadable, Visibility: api.VisDiscoverable,
		Name: "lobby", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: 1,
	}); err != nil {
		t.Fatalf("CreateChannel: %v", err)
	}
	if status, code := h.register(t, "assets-one-leaf-0"); status != http.StatusCreated {
		t.Fatalf("register in a readable community = %d %s, want 201", status, code)
	}
}

// The binding shapes kind 4 refuses (target_id other than the community, media_version 1), and a
// registrant who is not a member of the community.
func TestAssetsGroupRefusesAWrongBindingOrANonMember(t *testing.T) {
	h := newAssetsGroupHarness(t)
	for _, name := range []string{"assets-wrong-target", "assets-media"} {
		if status, code := h.register(t, name); status != http.StatusBadRequest || code != "E_BINDING_INVALID" {
			t.Fatalf("register %s = %d %s, want 400 E_BINDING_INVALID", name, status, code)
		}
	}
	if err := h.deps.Repo.DeleteMember(context.Background(), assetsCommunity, apiRegistrationData(t).userID); err != nil {
		t.Fatalf("DeleteMember: %v", err)
	}
	if status, code := h.register(t, "assets-one-leaf-0"); status != http.StatusForbidden || code != "E_FORBIDDEN" {
		t.Fatalf("register by a non-member = %d %s, want 403 E_FORBIDDEN", status, code)
	}
}

// A Bot account never registers an assets group (the managed path's refusal is internal/ds's
// TestAssetsGroupBotRegistrationRefused): the registration ACL refuses a Bot member with
// ds.ErrNotEligible (403 E_FORBIDDEN), as it refuses a non-member, and admits a person who is a member.
func TestAssetsGroupBotRegistrationRefused(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	c := cid
	binding := ds.Binding{V: 1, CommunityID: &c, TargetID: cid, Kind: api.GroupAssets, PolicyVersion: 1, E2EEVersion: 1}
	source := api.StructureChannels{Repo: e.Repo}
	if err := source.MayRegister(t.Context(), userOf(t, e, ownerTok), binding); err != nil {
		t.Fatalf("the owner may not register: %v", err)
	}
	bot := seedBotMember(t, e, cid)
	if err := source.MayRegister(t.Context(), bot, binding); !errors.Is(err, ds.ErrNotEligible) {
		t.Fatalf("a Bot member's registration = %v, want ds.ErrNotEligible", err)
	}
	_, strangerTok := e.NewUser("stranger")
	if err := source.MayRegister(t.Context(), userOf(t, e, strangerTok), binding); !errors.Is(err, ds.ErrNotEligible) {
		t.Fatalf("a non-member's registration = %v, want ds.ErrNotEligible", err)
	}
	// A kind-4 binding with no community names no target.
	if err := source.MayRegister(t.Context(), userOf(t, e, ownerTok), ds.Binding{V: 1, TargetID: cid, Kind: api.GroupAssets}); !errors.Is(err, ds.ErrBindingTarget) {
		t.Fatalf("a kind-4 binding with no community = %v, want ds.ErrBindingTarget", err)
	}
	// The re-creation path while a heal is pending admits any member, not the owner alone.
	if err := source.MayRecreate(t.Context(), id.New(), binding); err != nil {
		t.Fatalf("MayRecreate for kind 4 = %v, want nil", err)
	}
}

// A Bot is never eligible for an assets group, so its join by external commit (and the GroupInfo
// and tree that join reads) is refused by invariant 4's check: ResolverACL.Eligible. A member whose
// account is a person's is eligible; a non-member, a member of a deleted community and the Bot are not.
func TestAssetsGroupBotExternalCommitRefused(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	owner := userOf(t, e, ownerTok)
	group := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	acl := api.ResolverACL{Repo: e.Repo}
	member, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	_, strangerTok := e.NewUser("stranger")
	stranger := userOf(t, e, strangerTok)
	bot := seedBotMember(t, e, cid)
	for _, c := range []struct {
		name string
		user id.ID
		want bool
	}{{"owner", owner, true}, {"member", member, true}, {"stranger", stranger, false}, {"bot", bot, false}} {
		if ok, err := acl.Eligible(t.Context(), group, c.user); err != nil || ok != c.want {
			t.Fatalf("%s eligible = %v (%v), want %v", c.name, ok, err, c.want)
		}
	}
	if err := e.Repo.SoftDeleteCommunity(t.Context(), cid, e.Clk.Now().Unix()); err != nil {
		t.Fatalf("SoftDeleteCommunity: %v", err)
	}
	if ok, err := acl.Eligible(t.Context(), group, member); err != nil || ok {
		t.Fatalf("a member of a deleted community eligible = %v (%v), want false", ok, err)
	}
}

// seedBotMember is a Bot account (kind 1) on one device, a member of cid with a ready installation.
func seedBotMember(t *testing.T, e *env, cid id.ID) id.ID {
	t.Helper()
	now := e.Clk.Now().Unix()
	uid := id.New()
	u := newAPITestUser(uid, "bot", now)
	u.Kind = 1
	if err := e.Repo.CreateUser(t.Context(), u); err != nil {
		t.Fatal(err)
	}
	dev := id.New()
	d := newAPITestDevice(dev, uid, now)
	d.DSKPub = uniqueAPITestDSK(t)
	if err := e.Repo.CreateDevice(t.Context(), d); err != nil {
		t.Fatal(err)
	}
	if err := e.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: cid, UserID: uid, Joined: now}); err != nil {
		t.Fatal(err)
	}
	if err := e.Repo.CreateBotInstallation(t.Context(), store.BotInstallationRow{
		ID: id.New(), CommunityID: cid, UserID: &uid, DeviceID: &dev, State: store.BotInstallationReady,
		Revision: 1, ApprovedBy: uid, ApprovedAt: now, Created: now, Updated: now,
	}); err != nil {
		t.Fatal(err)
	}
	return uid
}

// After the creator's registration every other eligible device is proposed for Add, at most 256 per
// commit, and no Bot device is among them: 300 member devices, one of them a Bot's.
func TestAssetsGroupAddsEveryOtherEligibleDeviceIn256Batches(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	owner := userOf(t, e, ownerTok)
	group := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	// The creator's device holds the group's one leaf already.
	creatorDevice := id.New()
	seedMemberDevice(t, e, group, owner, creatorDevice, 0)
	now := e.Clk.Now().Unix()
	var want []id.ID
	for i := range 298 {
		uid := id.New()
		if err := e.Repo.CreateUser(t.Context(), newAPITestUser(uid, "m"+string(rune('a'+i%26)), now)); err != nil {
			t.Fatal(err)
		}
		if err := e.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: cid, UserID: uid, Joined: now}); err != nil {
			t.Fatal(err)
		}
		dev := seedDevices(t, e, uid, 1)[0]
		seedKeyPackage(t, e, dev)
		want = append(want, dev)
	}
	// The owner's own other device (NewUser gave it one) is eligible too, once it has a KeyPackage.
	for _, d := range devicesOf(t, e, owner) {
		seedKeyPackage(t, e, d)
		want = append(want, d)
	}
	bot := seedBotMember(t, e, cid)
	botDevices := devicesOf(t, e, bot)
	for _, d := range botDevices {
		seedKeyPackage(t, e, d)
	}
	if n := len(want) + len(botDevices); n != 300 {
		t.Fatalf("seeded %d member devices, want 300", n)
	}

	dsvc := &recordingDS{}
	if err := api.SyncRegisteredGroup(t.Context(), e.Repo, dsvc, group, now); err != nil {
		t.Fatalf("SyncRegisteredGroup: %v", err)
	}
	var got []id.ID
	for _, a := range dsvc.Adds {
		if a.Group != group {
			t.Fatalf("an Add went to %s, want the assets group", a.Group)
		}
		got = append(got, a.Device)
	}
	slices.SortFunc(want, func(a, b id.ID) int { return bytes.Compare(a[:], b[:]) })
	slices.SortFunc(got, func(a, b id.ID) int { return bytes.Compare(a[:], b[:]) })
	if !slices.Equal(got, want) {
		t.Fatalf("Adds = %d devices, want the %d non-Bot devices other than the creator's leaf", len(got), len(want))
	}
	for _, d := range botDevices {
		if slices.Contains(got, d) {
			t.Fatal("a Bot device was proposed for Add")
		}
	}
	if dsvc.Commits != 2 {
		t.Fatalf("commit requests = %d, want 2 (256 + %d)", dsvc.Commits, len(want)-256)
	}
}

// Leave, kick, ban and revoke each propose a Remove of the user's (or the device's) leaves in the
// community's assets group.
func TestAssetsGroupRemovesOnLeaveKickBanRevoke(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	bans := &recordingDS{}
	api.NewBans(e.Repo, bans, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	group := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	kicked, kickedTok := e.NewUser("kicked")
	joinCommunity(t, e, cid, kickedTok)
	leaver, leaverTok := e.NewUser("leaver")
	joinCommunity(t, e, cid, leaverTok)
	banned, bannedTok := e.NewUser("banned")
	joinCommunity(t, e, cid, bannedTok)
	revoker, revokerTok := e.NewUser("revoker")
	joinCommunity(t, e, cid, revokerTok)
	kickedA, kickedB, leaverDev, bannedDev, revokedDev := id.New(), id.New(), id.New(), id.New(), id.New()
	seedMemberDevice(t, e, group, kicked, kickedA, 1)
	seedMemberDevice(t, e, group, kicked, kickedB, 2)
	seedMemberDevice(t, e, group, leaver, leaverDev, 3)
	seedMemberDevice(t, e, group, banned, bannedDev, 4)
	seedMemberDevice(t, e, group, revoker, revokedDev, 5)
	type rm = struct {
		Group id.ID
		Leaf  uint32
	}
	has := func(got []struct {
		Group id.ID
		Leaf  uint32
	}, want ...rm) bool {
		for _, w := range want {
			if !slices.Contains(got, w) {
				return false
			}
		}
		return true
	}

	if status, _ := e.Do(http.MethodDelete, "/v1/communities/"+cid.String()+"/members/"+kicked.String(), ownerTok, nil); status != http.StatusNoContent {
		t.Fatal("kick failed")
	}
	if got := e.DS.removes(); len(got) != 2 || !has(got, rm{group, 1}, rm{group, 2}) {
		t.Fatalf("Removes after the kick = %+v, want leaves 1 and 2 of the assets group", got)
	}
	if status, _ := e.Do(http.MethodPost, "/v1/communities/"+cid.String()+"/leave", leaverTok, []any{}); status != http.StatusNoContent {
		t.Fatal("leave failed")
	}
	if got := e.DS.removes(); len(got) != 3 || got[2] != (rm{group, 3}) {
		t.Fatalf("Removes after the leave = %+v, want one more for leaf 3", got)
	}
	if status, body := e.Do(http.MethodPut, "/v1/communities/"+cid.String()+"/bans/"+banned.String(), ownerTok, []any{"spam", nil}); status != http.StatusNoContent {
		t.Fatalf("ban = %d %x", status, body)
	}
	if got := bans.removes(); len(got) != 1 || got[0] != (rm{group, 4}) {
		t.Fatalf("Removes after the ban = %+v, want leaf 4 of the assets group", got)
	}
	revokes := &recordingDS{}
	if err := api.RemoveRevokedDevices(t.Context(), e.Repo, revokes, []id.ID{revokedDev}); err != nil {
		t.Fatalf("RemoveRevokedDevices: %v", err)
	}
	if dr := revokes.deviceRemoves(); len(dr) != 1 || dr[0].Group != group || dr[0].Device != revokedDev {
		t.Fatalf("Removes after the revoke = %+v, want the revoked device's leaf in the assets group", dr)
	}
}

// A PATCH that takes a channel out of end-to-end encryption closes its text group only; the
// community's assets group belongs to no channel and stays open (spec § 1, Mode changes).
func TestChannelModeChangeLeavesAssetsGroup(t *testing.T) {
	e, cid, tok := channelEnv(t)
	ch, _, _ := newChannel(t, e, cid, tok, 0, 0, 0, "secret")
	text := seedTextGroup(t, e, ch, cid)
	assets := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	if status, body := e.Do(http.MethodPatch, "/v1/channels/"+ch.String(), tok, []any{nil, nil, uint64(1), nil, nil, nil, nil}); status != http.StatusNoContent {
		t.Fatalf("PATCH mode=readable = %d (%x)", status, body)
	}
	if closed := e.DS.closed(); len(closed) != 1 || closed[0] != text {
		t.Fatalf("closed groups = %v, want the text group %s alone", closed, text)
	}
	if slices.Contains(e.DS.closed(), assets) {
		t.Fatal("the mode change closed the assets group")
	}
}

// Deleting the community closes its assets group with its channel groups.
func TestAssetsGroupClosedOnCommunityDelete(t *testing.T) {
	e, cid, tok := channelEnv(t)
	ch, _, _ := newChannel(t, e, cid, tok, 0, 0, 0, "secret")
	text := seedTextGroup(t, e, ch, cid)
	assets := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	if status, _ := e.Do(http.MethodDelete, "/v1/communities/"+cid.String(), tok, nil); status != http.StatusNoContent {
		t.Fatal("delete community failed")
	}
	closed := e.DS.closed()
	if !slices.Contains(closed, assets) || !slices.Contains(closed, text) {
		t.Fatalf("closed groups = %v, want the assets group %s and the text group %s", closed, assets, text)
	}
}

// Once the assets group is closed (the heal deadline passed, internal/ds's
// TestAssetsGroupClosedAfterHealDeadlineThenRecreated) the route answers null, and while an old
// group awaits its heal beside a re-created one the route names the re-created one.
func TestAssetsGroupRouteAfterCloseAndRecreation(t *testing.T) {
	e, cid, tok := channelEnv(t)
	logs := &lockedBuffer{}
	api.NewAssetsGroup(e.Repo, slog.New(slog.NewJSONHandler(logs, nil))).Register(e.Mux)
	read := func() *id.ID {
		t.Helper()
		status, body := e.Do(http.MethodGet, assetsGroupPath(cid), tok, nil)
		if status != http.StatusOK {
			t.Fatalf("GET assets-group = %d %x", status, body)
		}
		var out []any
		if err := cborx.Unmarshal(body, &out); err != nil || len(out) != 1 {
			t.Fatalf("body %x (%v)", body, err)
		}
		if out[0] == nil {
			return nil
		}
		raw, _ := out[0].([]byte)
		var g id.ID
		copy(g[:], raw)
		return &g
	}
	old := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	if got := read(); got == nil || *got != old {
		t.Fatalf("route = %v, want %s", got, old)
	}
	if err := e.Repo.MarkAllGroupsEpochUnknown(t.Context(), e.Clk.Now().Unix()+86_400); err != nil {
		t.Fatalf("MarkAllGroupsEpochUnknown: %v", err)
	}
	e.Clk.Advance(time.Second) // created strictly later
	recreated := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	if got := read(); got == nil || *got != recreated {
		t.Fatalf("route beside an unhealed group = %v, want the re-created %s", got, recreated)
	}
	for _, g := range []id.ID{old, recreated} {
		if err := e.Repo.CloseGroup(t.Context(), g, e.Clk.Now().Unix()); err != nil {
			t.Fatalf("CloseGroup: %v", err)
		}
	}
	if got := read(); got != nil {
		t.Fatalf("route after the close = %s, want null", got)
	}
}

// The route logs no community, group or user id at any level, on a success or a refusal.
func TestAssetsGroupRouteLogsNoIds(t *testing.T) {
	e, cid, tok := channelEnv(t)
	logs := &lockedBuffer{}
	api.NewAssetsGroup(e.Repo, slog.New(slog.NewJSONHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))).Register(e.Mux)
	group := seedGroupOfKind(t, e, cid, cid, api.GroupAssets)
	_, stranger := e.NewUser("stranger")
	bot := seedBotMember(t, e, cid)
	botTok := "assets-group-bot"
	e.sess[botTok] = auth.Session{UserID: bot, DeviceID: devicesOf(t, e, bot)[0], Scope: auth.ScopeEnrolled}
	e.Do(http.MethodGet, assetsGroupPath(cid), tok, nil)
	e.Do(http.MethodGet, assetsGroupPath(cid), stranger, nil)
	e.Do(http.MethodGet, assetsGroupPath(cid), botTok, nil)
	e.Do(http.MethodGet, "/v1/communities/not-an-id/assets-group", tok, nil)
	e.Do(http.MethodGet, assetsGroupPath(id.New()), tok, nil)
	out := string(logs.Bytes())
	for _, leak := range []string{cid.String(), group.String(), userOf(t, e, tok).String(), bot.String()} {
		if strings.Contains(out, leak) {
			t.Fatalf("the log carries an id %s: %s", leak, out)
		}
	}
}
