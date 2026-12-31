package dillad_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/coder/websocket"
	"github.com/pquerna/otp/totp"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/gateway/sockettest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
)

// goneMember is a person whose one device holds a leaf in real encrypted groups: the text group of a channel, the assets
// group of its community and a direct message. The groups are those of testkit/fixtures/registration, which decides the
// ids. A friend owns the community and is the other side of the direct message.
type goneMember struct {
	srv         *dillad.Server
	http        *httptest.Server
	logs        *recordLog
	user        id.ID
	device      id.ID
	token       string
	friendToken string
	community   id.ID
	groups      map[string]id.ID
	secret      string
}

const (
	goneText   = "community-one-leaf"
	goneAssets = "assets-one-leaf-0"
	goneDM     = "one-leaf-0"
)

func seedGoneMember(t *testing.T) *goneMember { return seedGoneMemberOn(t, "sqlite") }

// seedGoneMemberOn is seedGoneMember on SQLite or, when engine is "postgres", on a fresh Postgres database.
// The instance reads and writes through wrap's repository when there is one.
func seedGoneMemberOn(t *testing.T, engine string, wrap ...func(store.Repository) store.Repository) *goneMember {
	t.Helper()
	raw, err := os.ReadFile("../../testkit/fixtures/registration/manifest.json")
	if err != nil {
		t.Fatal(err)
	}
	var fixture struct {
		User   string `json:"user_id_hex"`
		Device string `json:"device_id_hex"`
		Groups []struct {
			Name      string `json:"name"`
			ID        string `json:"group_id_hex"`
			Binding   string `json:"binding_hex"`
			GroupInfo string `json:"group_info_hex"`
			Tree      string `json:"ratchet_tree_hex"`
		} `json:"groups"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatal(err)
	}
	parse := func(s string) id.ID {
		t.Helper()
		v, err := id.Parse(s)
		if err != nil {
			t.Fatal(err)
		}
		return v
	}
	same := func(b byte) id.ID { return id.ID(bytes.Repeat([]byte{b}, 16)) }
	instance, textChannel, dm := same(0x11), same(0x69), same(0x67)
	sender := dstest.FixtureSenderKey()

	g := &goneMember{logs: &recordLog{}, user: parse(fixture.User), device: parse(fixture.Device), community: same(0x6a),
		groups: map[string]id.ID{}, secret: "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"}
	cfg, code := testConfigOf(t, instance, ed25519.NewKeyFromSeed(sender[:]))
	var repo store.Repository // nil: the instance opens the SQLite database itself
	if engine == "postgres" {
		repo = postgresCopyOf(t, cfg.DB.Path)
	}
	for _, w := range wrap {
		if repo == nil {
			write, err := sqlite.OpenWrite(cfg.DB.Path)
			if err != nil {
				t.Fatal(err)
			}
			read, err := sqlite.OpenRead(cfg.DB.Path)
			if err != nil {
				t.Fatal(err)
			}
			opened := sqlite.New(write, read)
			t.Cleanup(func() { _ = opened.Close() })
			repo = opened
		}
		repo = w(repo)
	}
	g.srv, err = dillad.New(context.Background(), dillad.Options{
		Config: cfg, Repo: repo, Clock: clock.NewFake(time.Now().Truncate(time.Second)), Wasm: sharedRuntime(t), Log: slog.New(g.logs),
	})
	if err != nil {
		t.Fatalf("dillad.New: %v", err)
	}
	t.Cleanup(func() { _ = g.srv.Shutdown(context.Background()) })
	g.http = httptest.NewServer(g.srv.Handler())
	t.Cleanup(g.http.Close)
	g.friendToken = namedAccount(t, g.srv, code, "friend")

	ctx, now := t.Context(), g.srv.Now().Unix()
	repo = g.srv.Repo()
	friend, err := repo.GetUserByUsername(ctx, "friend")
	if err != nil {
		t.Fatal(err)
	}
	pub, priv, err := ed25519.GenerateKey(nil)
	if err != nil {
		t.Fatal(err)
	}
	must := func(what string, err error) {
		t.Helper()
		if err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	must("CreateUser", repo.CreateUser(ctx, store.UserRow{ID: g.user, Username: "leaver", Display: "Leaver", UMKPub: make([]byte, 32),
		SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}))
	must("PutTOTP", repo.PutTOTP(ctx, store.TOTPRow{UserID: g.user, Secret: []byte(g.secret), Digits: 6, Period: 30, Algorithm: "SHA1",
		ConfirmedAt: &now, Created: now}))
	must("CreateDevice", repo.CreateDevice(ctx, store.DeviceRow{ID: g.device, UserID: g.user, DSKPub: pub, CredentialBlob: []byte{1},
		VerifiedAt: &now, LastSeen: now, Created: now}))
	must("CreateCommunity", repo.CreateCommunity(ctx, store.CommunityRow{ID: g.community, Owner: friend.ID, Name: "fika",
		PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}))
	must("PutRole", repo.PutRole(ctx, store.RoleRow{ID: id.New(), CommunityID: g.community, Name: "@everyone",
		Allow: uint64(api.PermViewChannel | api.PermSendMessages), Created: now}))
	must("CreateChannel", repo.CreateChannel(ctx, store.ChannelRow{ID: textChannel, CommunityID: &g.community, Kind: api.ChannelText,
		Name: "planering", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}))
	must("CreateChannel", repo.CreateChannel(ctx, store.ChannelRow{ID: dm, Kind: api.ChannelDM, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}))
	for _, u := range []id.ID{g.user, friend.ID} {
		must("PutMember", repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: g.community, UserID: u, Joined: now}))
		must("PutChannelMember", repo.PutChannelMember(ctx, dm, u, now))
	}

	row, err := repo.GetInstance(ctx)
	must("GetInstance", err)
	for _, f := range fixture.Groups {
		if f.Name != goneText && f.Name != goneAssets && f.Name != goneDM {
			continue
		}
		unhex := func(s string) []byte {
			b, err := hex.DecodeString(s)
			must("DecodeString", err)
			return b
		}
		g.groups[f.Name] = parse(f.ID)
		must("SeedGroup", dstest.SeedGroup(ctx, g.srv.DS(), repo, sharedRuntime(t), row.ExternalSenderKeyID, now, dstest.Group{
			GroupID: g.groups[f.Name], Binding: unhex(f.Binding), GroupInfo: unhex(f.GroupInfo), RatchetTree: unhex(f.Tree),
		}))
	}

	nonce, _, err := g.srv.Sessions().Challenge(ctx, g.device)
	must("Challenge", err)
	session, err := g.srv.Sessions().Establish(ctx, auth.EstablishRequest{DeviceID: g.device, Nonce: nonce, Purpose: auth.PurposeSession,
		Sig: ed25519.Sign(priv, auth.SessionPreimage(instance, g.device, nonce, auth.PurposeSession))})
	must("Establish", err)
	g.token = session.Token
	return g
}

// delete deletes the account over the person's own connection, confirmed with a code: the account has no password. The
// answer arrives, and then the connection ends as a revoked session's does.
func (g *goneMember) delete(t *testing.T) {
	t.Helper()
	conn := sockettest.Dial(t, g.http.URL+"/gateway", g.token)
	do := func(method, route string, want int, body ...any) []byte {
		t.Helper()
		encoded, err := cborx.Marshal(body)
		if err != nil {
			t.Fatal(err)
		}
		resp, err := conn.Do(method, route, encoded, nil)
		if err != nil || resp.Status != want {
			t.Fatalf("%s %s = %d (%v, %x), want %d", method, route, resp.Status, err, resp.Body, want)
		}
		return resp.Body
	}
	code, err := totp.GenerateCode(g.secret, g.srv.Now())
	if err != nil {
		t.Fatal(err)
	}
	var stepUp []any
	if err := cborx.Unmarshal(do(http.MethodPost, "/v1/auth/stepup", http.StatusCreated, uint64(1), code, uint64(1)), &stepUp); err != nil {
		t.Fatal(err)
	}
	do(http.MethodDelete, "/v1/accounts/me", http.StatusNoContent, []any{stepUp[0]})
	select {
	case <-conn.Done():
	case <-time.After(10 * time.Second):
		t.Fatal("the deleted account's connection stays open")
	}
	if got := conn.CloseStatus(); got != websocket.StatusCode(gateway.CloseSessionRevoked) {
		t.Errorf("the deleted account's connection ended with %d, want %d", got, gateway.CloseSessionRevoked)
	}
}

// removes is how many Removes of the person's device stand in the group.
func (g *goneMember) removes(t *testing.T, group id.ID) int {
	t.Helper()
	row, err := g.srv.Repo().GetGroup(t.Context(), group)
	if err != nil {
		t.Fatal(err)
	}
	proposals, err := g.srv.Repo().ListProposals(t.Context(), group, row.Epoch, false)
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, p := range proposals {
		if p.Kind == uint8(mlswasi.ProposalRemove) && p.TargetDevice != nil && *p.TargetDevice == g.device {
			n++
		}
	}
	return n
}

// A deleted account's devices leave the encrypted groups and its communities at once: no sweep has run here. The others
// re-read the member list, and the person's connections end.
func TestADeletedAccountsLeavesAreProposedForRemovalAtOnce(t *testing.T) {
	g := seedGoneMember(t)
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	friends := dialReady(t, ctx, g.http, g.friendToken)

	g.delete(t)
	payload, ok := nextOp(ctx, friends, 54)
	if !ok || len(payload) != 1 {
		t.Fatalf("the friend's connection got %#v (%v), want community_changed", payload, ok)
	}
	if got, _ := payload[0].([]byte); !bytes.Equal(got, g.community[:]) {
		t.Errorf("community_changed names %x, want %x", payload[0], g.community[:])
	}
	if err := g.srv.DrainHooks(ctx); err != nil {
		t.Fatalf("DrainHooks: %v", err)
	}
	for name, group := range g.groups {
		if n := g.removes(t, group); n != 1 {
			t.Errorf("%s holds %d Removes of the device, want 1", name, n)
		}
	}
}

// The commit is the deletion: when a group cannot take the Remove, the answer is the same, the log says which group and
// device, and the delivery service's sweep proposes the Remove later. The other groups are not held up.
func TestADeletionIsAnsweredWhenTheRemovesFail(t *testing.T) {
	g := seedGoneMember(t)
	ctx, repo, broken := t.Context(), g.srv.Repo(), g.groups[goneText]
	row, err := repo.GetGroup(ctx, broken)
	if err != nil {
		t.Fatal(err)
	}
	put := func(blob []byte) {
		t.Helper()
		if err := repo.PutGroupState(ctx, broken, row.Epoch, blob, row.GroupInfoBlob, row.TreeHash); err != nil {
			t.Fatal(err)
		}
	}
	put([]byte("not a group"))

	g.delete(t)
	if err := g.srv.DrainHooks(ctx); err != nil {
		t.Fatalf("DrainHooks: %v", err)
	}
	if !g.logs.has(slog.LevelError, "proposing a revoked device's Remove failed",
		map[string]string{"user": g.user.String(), "group": broken.String(), "device": g.device.String()}) {
		t.Errorf("the failed Remove is not logged with its ids: %q", g.logs.messages())
	}
	if n := g.removes(t, broken); n != 0 {
		t.Fatalf("the broken group holds %d Removes", n)
	}
	if n := g.removes(t, g.groups[goneDM]); n != 1 {
		t.Errorf("the direct message holds %d Removes, want 1", n)
	}

	put(row.PublicGroupState)
	if _, err := g.srv.DS().Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := g.removes(t, broken); n != 1 {
		t.Errorf("after the sweep the group holds %d Removes, want 1", n)
	}
}

// postgresCopyOf is a fresh Postgres database with the instance and the invites of the SQLite database at path.
func postgresCopyOf(t *testing.T, path string) store.Repository {
	t.Helper()
	db, err := sqlite.OpenRead(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = db.Close() }()
	from, pg := sqlite.New(db, db), freshPostgres(t)
	row, err := from.GetInstance(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	invites, err := from.ListInvites(t.Context(), nil)
	if err != nil {
		t.Fatal(err)
	}
	if err := pg.CreateInstance(t.Context(), row); err != nil {
		t.Fatal(err)
	}
	for _, invite := range invites {
		if err := pg.CreateInvite(t.Context(), invite); err != nil {
			t.Fatal(err)
		}
	}
	return pg
}

// otherGroups adds n open text groups that nobody is owed a Remove in. Their ids are lower than those of the fixture's
// groups, so the sweep's walk through all groups comes to them first.
func (g *goneMember) otherGroups(t *testing.T, n int) {
	t.Helper()
	if err := g.srv.Repo().Tx(t.Context(), func(tx store.Repository) error {
		for i := range n {
			gid := id.ID{1, byte(i >> 8), byte(i)}
			if err := tx.CreateGroup(t.Context(), store.GroupRow{GroupID: gid, Binding: []byte{0x80}, TargetID: gid, Ciphersuite: 1,
				ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 1}); err != nil {
				return err
			}
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
}

// Another process deletes the account, as `dillad admin user delete` does with these options (cmd/dillad tests the
// command itself). The first sweep after it proposes the person's device out of every group, on an instance with a
// thousand others.
func TestTheFirstSweepAfterADeletionElsewhereProposesTheRemoves(t *testing.T) {
	for _, engine := range postEngines(t) {
		t.Run(engine, func(t *testing.T) {
			g := seedGoneMemberOn(t, engine)
			g.otherGroups(t, 1000)
			if _, err := ops.DeleteAccount(t.Context(), g.srv.Repo(), g.user, g.srv.Now().Unix(), ops.DeleteAccountOptions{LeaveOwned: true}); err != nil {
				t.Fatal(err)
			}
			if _, err := g.srv.DS().Sweep(t.Context()); err != nil {
				t.Fatalf("Sweep: %v", err)
			}
			for name, group := range g.groups {
				if n := g.removes(t, group); n != 1 {
					t.Errorf("%s holds %d Removes of the device after the first sweep, want 1", name, n)
				}
			}
		})
	}
}

// The pass proposes the Removes of an account that server 0.6.0 deleted itself, also of a device that was revoked then.
// No sweep of the delivery service has run here.
func TestThePassProposesTheRemovesOfAnAccountThat060Deleted(t *testing.T) {
	for _, engine := range postEngines(t) {
		t.Run(engine, func(t *testing.T) {
			g := seedGoneMemberOn(t, engine)
			ctx, repo := t.Context(), g.srv.Repo()
			// The device also has leaves where nothing can be proposed: in a call that ended and in a group that has to heal
			// first. A closed group keeps its member rows.
			for i, change := range []func(*store.GroupRow){
				func(row *store.GroupRow) { row.Kind, row.ClosedAt = 1, &row.Created },
				func(row *store.GroupRow) { row.EpochUnknown = true },
			} {
				gid := id.ID{2, byte(i)}
				row := store.GroupRow{GroupID: gid, Binding: []byte{0x80}, TargetID: gid, Ciphersuite: 1, ExternalSenderKeyID: id.New(),
					E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 1}
				change(&row)
				if err := errors.Join(repo.CreateGroup(ctx, row), repo.ReplaceMembers(ctx, gid, 0, []store.MemberRow{
					{GroupID: gid, UserID: g.user, DeviceID: g.device, SignatureKey: make([]byte, 32)},
				})); err != nil {
					t.Fatal(err)
				}
			}
			g.deleteAs060(t)
			dillad.Sweep(ctx, g.srv)
			wait, cancel := context.WithTimeout(ctx, 20*time.Second)
			defer cancel()
			if err := g.srv.DrainHooks(wait); err != nil {
				t.Fatalf("DrainHooks: %v", err)
			}
			for name, group := range g.groups {
				if n := g.removes(t, group); n != 1 {
					t.Errorf("%s holds %d Removes of the device, want 1", name, n)
				}
			}
			for _, line := range g.logs.messages() {
				if strings.HasPrefix(line, slog.LevelError.String()) {
					t.Errorf("the pass logged an error: %s", line)
				}
			}
		})
	}
}

// deleteAs060 leaves the account as server 0.6.0 left a deleted one, two hours ago.
func (g *goneMember) deleteAs060(t *testing.T) {
	t.Helper()
	ctx, repo, at := t.Context(), g.srv.Repo(), g.srv.Now().Add(-2*time.Hour).Unix()
	if err := errors.Join(repo.RevokeDevice(ctx, g.device, at), repo.TombstoneUser(ctx, g.user, at), repo.SetUserDisabled(ctx, g.user, &at)); err != nil {
		t.Fatal(err)
	}
}

// heldRepo holds the first step of the Removes, reading the groups of a device, until release is closed or the
// caller's context ends.
type heldRepo struct {
	store.Repository
	entered, release chan struct{}
}

func (r *heldRepo) GroupsForDevice(ctx context.Context, device id.ID) ([]id.ID, error) {
	r.entered <- struct{}{}
	select {
	case <-r.release:
		return r.Repository.GroupsForDevice(ctx, device)
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

// shutDownDuringThePass is an instance that is told to stop while the pass's Removes are held.
func shutDownDuringThePass(t *testing.T) (g *goneMember, held *heldRepo, stopped chan error) {
	t.Helper()
	held = &heldRepo{entered: make(chan struct{}, 8), release: make(chan struct{})}
	g = seedGoneMemberOn(t, "sqlite", func(repo store.Repository) store.Repository {
		held.Repository = repo
		return held
	})
	g.deleteAs060(t)
	dillad.Sweep(t.Context(), g.srv)
	select {
	case <-held.entered:
	case <-time.After(20 * time.Second):
		t.Fatal("the pass proposes nothing")
	}
	stopped = make(chan error, 1)
	go func() { stopped <- g.srv.Shutdown(context.Background()) }()
	return g, held, stopped
}

// Shutdown waits for the Removes that the maintenance tick has started: they need the delivery service and the store.
func TestShutdownWaitsForTheRemovesOfThePass(t *testing.T) {
	g, held, stopped := shutDownDuringThePass(t)
	select {
	case err := <-stopped:
		t.Fatalf("Shutdown did not wait for the Removes (%v)", err)
	case <-time.After(time.Second):
	}
	close(held.release)
	select {
	case err := <-stopped:
		if err != nil {
			t.Errorf("Shutdown: %v", err)
		}
	case <-time.After(20 * time.Second):
		t.Fatal("Shutdown does not end")
	}
	for name, group := range g.groups {
		if n := g.removes(t, group); n != 1 {
			t.Errorf("%s holds %d Removes of the device, want 1", name, n)
		}
	}
}

// It does not wait for long: the gateway's farewell to the apps needs what is left of the grace, and the sweep proposes
// the rest after the restart. So this is no error, neither of the shutdown nor in the log.
func TestShutdownGivesUpOnRemovesThatTakeTooLong(t *testing.T) {
	g, _, stopped := shutDownDuringThePass(t)
	select {
	case err := <-stopped:
		if err != nil {
			t.Errorf("Shutdown: %v", err)
		}
	case <-time.After(15 * time.Second): // half of the default grace
		t.Fatal("Shutdown gives the Removes the whole grace")
	}
	for _, line := range g.logs.messages() {
		if strings.HasPrefix(line, slog.LevelError.String()) {
			t.Errorf("logged an error: %s", line)
		}
	}
}

// The maintenance tick finishes an account that server 0.6.0 deleted, and the others in its community hear of it.
func TestTheTickFinishesAnAccountThat060Deleted(t *testing.T) {
	g := seedGoneMember(t)
	ctx, repo, at := t.Context(), g.srv.Repo(), g.srv.Now().Add(-2*time.Hour).Unix()
	if err := errors.Join(repo.TombstoneUser(ctx, g.user, at), repo.SetUserDisabled(ctx, g.user, &at)); err != nil {
		t.Fatal(err)
	}
	wait, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	friends := dialReady(t, wait, g.http, g.friendToken)

	dillad.Sweep(ctx, g.srv)
	if payload, ok := nextOp(wait, friends, 54); !ok || len(payload) != 1 {
		t.Errorf("the friend's connection got %#v (%v), want community_changed", payload, ok)
	}
	if _, err := repo.GetTOTP(ctx, g.user); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("the authenticator is still there: %v", err)
	}
	if _, err := repo.GetMember(ctx, g.community, g.user); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("the membership is still there: %v", err)
	}
}
