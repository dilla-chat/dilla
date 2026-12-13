package ds_test

// Soundboard Task 6: the delivery service's side of a community's assets group (MLS kind 4, spec
// § 1). Registration takes the binding shape target_id = community_id, media_version 0, with the
// instance as the one external sender, one live group per community (E_GROUP_EXISTS), no channel
// mode rule; the Bot never registers one; member proposals follow the text-group policy; the
// reconcile sweep covers kind 4; archival retention skips it; and a group closed at its heal deadline
// makes room for a new registration.

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
)

const kindAssets = 4

// assetsFixtureCommunity is the community the registration fixture's assets groups name.
func assetsFixtureCommunity() id.ID {
	var c id.ID
	for i := range c {
		c[i] = 0x6a
	}
	return c
}

// execSQL runs one statement on the harness's database file, as the reconcile kind test does.
func (h *dsHarness) execSQL(t *testing.T, stmt string, args ...any) {
	t.Helper()
	db, err := sqlite.OpenWrite(h.path)
	if err != nil {
		t.Fatalf("sqlite.OpenWrite: %v", err)
	}
	defer func() { _ = db.Close() }()
	if _, err := db.ExecContext(context.Background(), stmt, args...); err != nil {
		t.Fatalf("%s: %v", stmt, err)
	}
}

// asAssetsGroup turns the seeded 1,500-leaf fixture group into the stored shape of community 0x6a…'s
// assets group: what the delivery service reads (the row's kind, community and target) is what a
// kind-4 registration writes.
func (h *dsHarness) asAssetsGroup(t *testing.T, groupID id.ID) {
	t.Helper()
	c := assetsFixtureCommunity()
	owner := id.New()
	h.account(t, owner, id.New())
	h.assetsCommunityOf(t, owner)
	h.execSQL(t, `UPDATE mls_groups SET kind = ?, community_id = ?, target_id = ? WHERE group_id = ?`,
		kindAssets, c[:], c[:], groupID[:])
}

// registrationProposals is the fixture group's member proposals by name (proposals_hex), each by the
// creator's leaf at the creation epoch.
func registrationProposals(t *testing.T, name string) map[string][]byte {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(registrationFixtureDir, "manifest.json"))
	if err != nil {
		t.Fatal(err)
	}
	var m struct {
		Groups []struct {
			Name      string            `json:"name"`
			Proposals map[string]string `json:"proposals_hex"`
		} `json:"groups"`
	}
	if err := json.Unmarshal(raw, &m); err != nil {
		t.Fatal(err)
	}
	for _, g := range m.Groups {
		if g.Name != name {
			continue
		}
		out := map[string][]byte{}
		for k, v := range g.Proposals {
			b, err := hex.DecodeString(v)
			if err != nil {
				t.Fatal(err)
			}
			out[k] = b
		}
		return out
	}
	t.Fatalf("the registration fixture has no group %q", name)
	return nil
}

// assetsRegistrant is honestRegistrant with community 0x6a… stored, owned by the registrant: a kind-4
// registration takes the community's lock, as every community-bound one does.
func (h *dsHarness) assetsRegistrant(t *testing.T) auth.Session {
	t.Helper()
	s := h.honestRegistrant(t)
	h.assetsCommunityOf(t, s.UserID)
	return s
}

// assetsCommunityOf stores community 0x6a… owned by owner, unless it is there already.
func (h *dsHarness) assetsCommunityOf(t *testing.T, owner id.ID) {
	t.Helper()
	ctx := context.Background()
	if _, err := h.repo.GetCommunity(ctx, assetsFixtureCommunity()); err == nil {
		return
	}
	if err := h.repo.CreateCommunity(ctx, store.CommunityRow{
		ID: assetsFixtureCommunity(), Owner: owner, Name: "sounds", PolicyJSON: []byte(`{}`), PolicyVersion: 1,
		Created: h.clk.Now().Unix(),
	}); err != nil {
		t.Fatalf("CreateCommunity: %v", err)
	}
}

// registerAssets registers the fixture's group name as the assets registrant.
func (h *dsHarness) registerAssets(t *testing.T, name string) (ds.RegisterResult, auth.Session) {
	t.Helper()
	s := h.assetsRegistrant(t)
	got, err := h.ds.Register(context.Background(), registration(t, name, s))
	if err != nil {
		t.Fatalf("Register %s: %v", name, err)
	}
	return got, s
}

func dsErrCode(err error) string {
	var dsErr *ds.Error
	if errors.As(err, &dsErr) {
		return dsErr.Code
	}
	return ""
}

func TestAssetsGroupRegistersOnItsCommunity(t *testing.T) {
	h := newDSHarness(t)
	got, s := h.registerAssets(t, "assets-one-leaf-0")
	row, err := h.repo.GetGroup(context.Background(), got.GroupID)
	if err != nil {
		t.Fatalf("GetGroup: %v", err)
	}
	c := assetsFixtureCommunity()
	if row.Kind != kindAssets || row.TargetID != c || row.CommunityID == nil || *row.CommunityID != c || row.MediaVersion != 0 || row.CallID != nil {
		t.Fatalf("the registered row = %+v, want kind 4 on community %s", row, c)
	}
	members, err := h.repo.ListMembers(context.Background(), got.GroupID)
	if err != nil || len(members) != 1 || members[0].DeviceID != s.DeviceID {
		t.Fatalf("members = %+v (%v), want the registering device alone", members, err)
	}
	// The registration ACL was asked about the kind-4 binding.
	if n := len(h.channels.asked); n == 0 || h.channels.asked[n-1].binding.Kind != kindAssets {
		t.Fatalf("MayRegister was asked %+v, want the kind-4 binding", h.channels.asked)
	}
}

// The binding shapes kind 4 refuses, and the instance as its one external sender (as for text).
func TestAssetsGroupBindingShapeAndExternalSender(t *testing.T) {
	h := newDSHarness(t)
	s := h.honestRegistrant(t)
	for _, name := range []string{"assets-wrong-target", "assets-media"} {
		_, err := h.ds.Register(context.Background(), registration(t, name, s))
		if dsErrCode(err) != "E_BINDING_INVALID" {
			t.Fatalf("register %s = %v, want E_BINDING_INVALID", name, err)
		}
	}
	if p := ds.ExternalSendersProblemForTest(h.ds, kindAssets, nil); p == "" {
		t.Fatal("an assets group with no external sender passes the external-sender rule")
	}
	if n := h.countRows(t, "mls_groups"); n != 0 {
		t.Fatalf("refused registrations wrote %d group rows", n)
	}
}

// A community whose channels are all readable still gets an assets group: the channel mode rule
// is not asked about kind 4, even for a target the channel source would call readable.
func TestAssetsGroupReadableCommunity(t *testing.T) {
	h := newDSHarness(t)
	h.channels.modes[assetsFixtureCommunity()] = [2]uint8{2, 1} // discoverable, readable
	if _, err := h.ds.Register(context.Background(), registration(t, "assets-one-leaf-0", h.assetsRegistrant(t))); err != nil {
		t.Fatalf("register in a readable community: %v", err)
	}
}

// One live assets group per community: a second registration is 409 E_GROUP_EXISTS.
func TestAssetsGroupSecondRegistrationIsGroupExists(t *testing.T) {
	h := newDSHarness(t)
	_, s := h.registerAssets(t, "assets-one-leaf-0")
	_, err := h.ds.Register(context.Background(), registration(t, "assets-one-leaf-1", s))
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_GROUP_EXISTS" || dsErr.Status != 409 {
		t.Fatalf("a second assets group = %v, want 409 E_GROUP_EXISTS", err)
	}
}

// The managed Bot never registers an assets group: refused before any receipt lookup or write, like
// a kind-3 binding.
func TestAssetsGroupBotRegistrationRefused(t *testing.T) {
	h := newDSHarness(t)
	installation := id.New()
	c := assetsFixtureCommunity()
	binding, err := cborx.Marshal(ds.Binding{V: 1, InstanceID: id.New(), CommunityID: &c, TargetID: c, Kind: kindAssets, PolicyVersion: 1, E2EEVersion: 1})
	if err != nil {
		t.Fatal(err)
	}
	reg := ds.RegisterRequest{GroupID: id.New(), Binding: binding, GroupInfo: []byte{1}, RatchetTree: []byte{2}}
	body, err := cborx.Marshal([]any{reg.GroupID, reg.Binding, reg.GroupInfo, reg.RatchetTree})
	if err != nil {
		t.Fatal(err)
	}
	_, _, err = h.ds.RegisterWithBotReceipt(context.Background(), ds.BotRegisterRequest{
		Session:        auth.Session{Scope: auth.ScopeEnrolled, Bot: &auth.BotSessionBinding{InstallationID: installation, State: store.BotInstallationReady}},
		InstallationID: installation, OperationID: id.New(), ExpectedGeneration: 1, RegistrationBody: body, Registration: reg,
	})
	var refusal *ds.Error
	if !errors.As(err, &refusal) || refusal.Code != "E_FORBIDDEN" || !bytes.Contains([]byte(refusal.Detail), []byte("assets groups")) {
		t.Fatalf("a Bot's kind-4 registration = %v, want E_FORBIDDEN", err)
	}
	if n := h.countRows(t, "bot_group_registration_receipts"); n != 0 {
		t.Fatalf("the refusal wrote %d receipts", n)
	}
}

// Member proposals follow the text-group policy: a member may Remove its own leaf; a member Add,
// GroupContextExtensions, ReInit and PreSharedKey are refused, and nothing of them is stored.
func TestAssetsGroupMemberMayRemoveOnlyOwnLeaf(t *testing.T) {
	h := newDSHarness(t)
	got, s := h.registerAssets(t, "assets-one-leaf-0")
	proposals := registrationProposals(t, "assets-one-leaf-0")
	ctx := context.Background()
	for _, name := range []string{"add", "gce", "psk", "reinit"} {
		blob, ok := proposals[name]
		if !ok {
			t.Fatalf("the fixture has no %q proposal", name)
		}
		if _, err := h.ds.Proposal(ctx, s, got.GroupID, 0, blob); err == nil {
			t.Fatalf("a member %s proposal into the assets group was accepted", name)
		} else if code := dsErrCode(err); code != "E_FORBIDDEN" && code != "E_COMMIT_INVALID" {
			t.Fatalf("a member %s proposal = %v, want a refusal", name, err)
		}
	}
	if rows := h.proposals(t, got.GroupID, false); len(rows) != 0 {
		t.Fatalf("refused member proposals left %d rows", len(rows))
	}
	if _, err := h.ds.Proposal(ctx, s, got.GroupID, 0, proposals["remove"]); err != nil {
		t.Fatalf("a member's Remove of its own leaf: %v", err)
	}
}

// A ban applied without the Remove walk (its second half lost) is caught by the reconcile sweep: in
// an assets group the rule is "the community no longer admits the user".
func TestAssetsGroupSweepRemovesStaleLeaf(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	h.asAssetsGroup(t, reg.GroupID)
	// Every other leaf holder is still admitted (the harness ACL admits a group's own members).
	banned := h.memberSession(t, reg.GroupID, 1)
	h.acl.forbid(banned.UserID)
	n, err := ds.ReconcileLeavesForTest(h.ds, ctx)
	if err != nil {
		t.Fatalf("reconcile: %v", err)
	}
	if n == 0 || len(h.instanceRemovesOf(t, reg.GroupID, 1)) != 1 {
		t.Fatalf("the reconcile proposed %d Removes (%d of the banned leaf), want one of leaf 1", n,
			len(h.instanceRemovesOf(t, reg.GroupID, 1)))
	}
}

// Kind 4 is exempt from archival retention: rows with `expires` passed survive Sweep, while the same
// rows in a text group go. Delivery retention is unchanged: past 30 days they go in kind 4 too.
func TestAssetsGroupExemptFromArchivalRetention(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	g := h.group(t)
	var seqs []uint64
	for range 2 {
		res, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
		if err != nil {
			t.Fatalf("Upload: %v", err)
		}
		seqs = append(seqs, res.Seq)
	}
	for _, seq := range seqs {
		h.setExpires(t, g, seq, h.clk.Now().Add(time.Hour))
	}
	h.asAssetsGroup(t, g.id)
	h.clk.Advance(2 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	rows, err := h.repo.ListAppMessages(ctx, g.id, 0, 10)
	if err != nil {
		t.Fatalf("ListAppMessages: %v", err)
	}
	if len(rows) != 2 {
		t.Fatalf("an assets group kept %d of 2 expired rows after Sweep, want both", len(rows))
	}
	// The guard is the kind: the same rows in a text group are an archival deletion.
	h.execSQL(t, `UPDATE mls_groups SET kind = 0 WHERE group_id = ?`, g.id[:])
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if rows, _ := h.repo.ListAppMessages(ctx, g.id, 0, 10); len(rows) != 0 {
		t.Fatalf("a text group kept %d expired rows, want none", len(rows))
	}

	// Delivery retention: a fresh row in an assets group goes after 30 days, whatever its expiry.
	h.execSQL(t, `UPDATE mls_groups SET kind = ? WHERE group_id = ?`, kindAssets, g.id[:])
	res, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), h.message(t, g, g.Epoch()), 0)
	if err != nil {
		t.Fatalf("Upload into the assets group: %v", err)
	}
	h.setExpires(t, g, res.Seq, h.clk.Now().Add(100*24*time.Hour))
	h.clk.Advance(31 * 24 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if rows, _ := h.repo.ListAppMessages(ctx, g.id, 0, 10); len(rows) != 0 {
		t.Fatalf("an assets group kept %d rows past delivery retention, want none", len(rows))
	}
}

// An assets group whose heal did not land by its deadline is closed by the sweep; a new
// registration by a non-Bot member device is then accepted.
func TestAssetsGroupClosedAfterHealDeadlineThenRecreated(t *testing.T) {
	ctx := context.Background()
	h := newDSHarness(t)
	reg, _ := h.mustRegister(t)
	h.asAssetsGroup(t, reg.GroupID)
	s := h.assetsRegistrant(t)
	if _, err := h.ds.Register(ctx, registration(t, "assets-one-leaf-0", s)); dsErrCode(err) != "E_GROUP_EXISTS" {
		t.Fatalf("a registration beside the live assets group = %v, want E_GROUP_EXISTS", err)
	}
	if err := h.repo.MarkAllGroupsEpochUnknown(ctx, h.clk.Now().Add(24*time.Hour).Unix()); err != nil {
		t.Fatalf("MarkAllGroupsEpochUnknown: %v", err)
	}
	h.clk.Advance(25 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	row, err := h.repo.GetGroup(ctx, reg.GroupID)
	if err != nil || row.ClosedAt == nil {
		t.Fatalf("the unhealed assets group = %+v (%v), want closed", row, err)
	}
	if open, err := h.repo.GroupsForTarget(ctx, assetsFixtureCommunity(), kindAssets); err != nil || len(open) != 0 {
		t.Fatalf("open assets groups after the close = %d (%v), want none", len(open), err)
	}
	if _, err := h.ds.Register(ctx, registration(t, "assets-one-leaf-0", s)); err != nil {
		t.Fatalf("re-creating the closed assets group: %v", err)
	}
}
