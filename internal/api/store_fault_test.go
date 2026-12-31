package api_test

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"math"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// A route's refusal says something about the caller or the object. A store that fails for a moment says neither, so it
// is a 500, which a client sends again. These tests fail one read of a route at a time.

// storeFault names one read that fails: the read, the object it is of (zero for any), how many such reads pass first and
// the error, errStoreFault when nil.
type storeFault struct {
	read string
	of   id.ID
	skip int
	err  error
}

// faultyStore fails the read its fault names, inside transactions too. The zero fault fails nothing.
type faultyStore struct {
	store.Repository
	fault *storeFault
}

var errStoreFault = errors.New("the store is away")

// faulty answers next's row, or the fault when this is the read it names.
func faulty[T any](s faultyStore, read string, of id.ID, next func() (T, error)) (T, error) {
	if s.fault.read == read && (s.fault.of.IsZero() || s.fault.of == of) {
		if s.fault.skip == 0 {
			var none T
			if s.fault.err != nil {
				return none, s.fault.err
			}
			return none, errStoreFault
		}
		s.fault.skip--
	}
	return next()
}

func (s faultyStore) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return s.Repository.Tx(ctx, func(tx store.Repository) error { return fn(faultyStore{tx, s.fault}) })
}

func (s faultyStore) GetAppMessage(ctx context.Context, group id.ID, seq uint64) (store.AppMessageRow, error) {
	return faulty(s, "message row", group, func() (store.AppMessageRow, error) { return s.Repository.GetAppMessage(ctx, group, seq) })
}

func (s faultyStore) ListFingerprints(ctx context.Context, group id.ID, from uint64, since int64, limit int32) ([]store.FingerprintRow, error) {
	return faulty(s, "fingerprint row", group, func() ([]store.FingerprintRow, error) {
		return s.Repository.ListFingerprints(ctx, group, from, since, limit)
	})
}

func (s faultyStore) GetModerationRemovalOfMessage(ctx context.Context, group id.ID, seq uint64) (store.ModerationRemovalRow, error) {
	return faulty(s, "removal", group, func() (store.ModerationRemovalRow, error) {
		return s.Repository.GetModerationRemovalOfMessage(ctx, group, seq)
	})
}

func (s faultyStore) GetModerationRemovalByRequest(ctx context.Context, request id.ID) (store.ModerationRemovalRow, error) {
	return faulty(s, "removal by request", request, func() (store.ModerationRemovalRow, error) {
		return s.Repository.GetModerationRemovalByRequest(ctx, request)
	})
}

func (s faultyStore) GetModerationFileRemovalByRequest(ctx context.Context, request id.ID) (store.ModerationRemovalRow, error) {
	return faulty(s, "file removal by request", request, func() (store.ModerationRemovalRow, error) {
		return s.Repository.GetModerationFileRemovalByRequest(ctx, request)
	})
}

func (s faultyStore) GetManualWarningAction(ctx context.Context, cid, request id.ID) (store.ManualWarningActionRow, error) {
	return faulty(s, "warning", request, func() (store.ManualWarningActionRow, error) {
		return s.Repository.GetManualWarningAction(ctx, cid, request)
	})
}

func (s faultyStore) GetDevice(ctx context.Context, device id.ID) (store.DeviceRow, error) {
	return faulty(s, "device", device, func() (store.DeviceRow, error) { return s.Repository.GetDevice(ctx, device) })
}

func (s faultyStore) GetDeviceList(ctx context.Context, user id.ID) (store.DeviceListRow, error) {
	return faulty(s, "device list", user, func() (store.DeviceListRow, error) { return s.Repository.GetDeviceList(ctx, user) })
}

func (s faultyStore) GetChannel(ctx context.Context, channel id.ID) (store.ChannelRow, error) {
	return faulty(s, "channel", channel, func() (store.ChannelRow, error) { return s.Repository.GetChannel(ctx, channel) })
}

func (s faultyStore) GetGroup(ctx context.Context, group id.ID) (store.GroupRow, error) {
	return faulty(s, "group", group, func() (store.GroupRow, error) { return s.Repository.GetGroup(ctx, group) })
}

func (s faultyStore) GetUser(ctx context.Context, user id.ID) (store.UserRow, error) {
	return faulty(s, "user", user, func() (store.UserRow, error) { return s.Repository.GetUser(ctx, user) })
}

func (s faultyStore) GetRole(ctx context.Context, role id.ID) (store.RoleRow, error) {
	return faulty(s, "role", role, func() (store.RoleRow, error) { return s.Repository.GetRole(ctx, role) })
}

func (s faultyStore) ListMemberRoles(ctx context.Context, cid, user id.ID) ([]id.ID, error) {
	return faulty(s, "roles held", user, func() ([]id.ID, error) { return s.Repository.ListMemberRoles(ctx, cid, user) })
}

func (s faultyStore) GetBotInstallation(ctx context.Context, installation id.ID) (store.BotInstallationRow, error) {
	return faulty(s, "installation", installation, func() (store.BotInstallationRow, error) { return s.Repository.GetBotInstallation(ctx, installation) })
}

func (s faultyStore) GetActiveBotInstallationByCommunity(ctx context.Context, cid id.ID) (store.BotInstallationRow, error) {
	return faulty(s, "active installation", cid, func() (store.BotInstallationRow, error) {
		return s.Repository.GetActiveBotInstallationByCommunity(ctx, cid)
	})
}

func (s faultyStore) LockBotSendOperation(ctx context.Context, installation, operation id.ID) (store.BotSendOperationRow, error) {
	return faulty(s, "send operation", installation, func() (store.BotSendOperationRow, error) {
		return s.Repository.LockBotSendOperation(ctx, installation, operation)
	})
}

func (s faultyStore) GetBotSendAttempt(ctx context.Context, installation, operation, attempt id.ID) (store.BotSendAttemptRow, error) {
	return faulty(s, "send attempt", installation, func() (store.BotSendAttemptRow, error) {
		return s.Repository.GetBotSendAttempt(ctx, installation, operation, attempt)
	})
}

func (s faultyStore) GetMember(ctx context.Context, cid, user id.ID) (store.MemberOfCommunityRow, error) {
	return faulty(s, "membership", user, func() (store.MemberOfCommunityRow, error) { return s.Repository.GetMember(ctx, cid, user) })
}

func (s faultyStore) GroupsForTarget(ctx context.Context, target id.ID, kind uint8) ([]store.GroupRow, error) {
	return faulty(s, "groups", target, func() ([]store.GroupRow, error) { return s.Repository.GroupsForTarget(ctx, target, kind) })
}

func (s faultyStore) LockGroup(ctx context.Context, group id.ID) error {
	_, err := faulty(s, "group lock", group, func() (struct{}, error) { return struct{}{}, s.Repository.LockGroup(ctx, group) })
	return err
}

func (s faultyStore) ListChannelMembers(ctx context.Context, channel id.ID) ([]id.ID, error) {
	return faulty(s, "audience", channel, func() ([]id.ID, error) { return s.Repository.ListChannelMembers(ctx, channel) })
}

// The join role policy is an interface of its own, which the routes ask the store for.
func (s faultyStore) SetBotJoinRolePolicy(ctx context.Context, installation, role, approver id.ID, at int64) error {
	return s.Repository.(store.BotJoinRolePolicy).SetBotJoinRolePolicy(ctx, installation, role, approver, at)
}

func (s faultyStore) GetBotJoinRolePolicy(ctx context.Context, installation id.ID) (store.BotJoinRolePolicyRow, error) {
	return faulty(s, "join policy", installation, func() (store.BotJoinRolePolicyRow, error) {
		return s.Repository.(store.BotJoinRolePolicy).GetBotJoinRolePolicy(ctx, installation)
	})
}

// faultCase is one read of a route, named for the failure text.
type faultCase struct {
	what  string
	fault storeFault
}

// eachFault makes request once per case, each time with that one read failing, and wants a 500 and unchanged to hold.
func eachFault(t *testing.T, fault *storeFault, cases []faultCase, request func(*testing.T) (int, []byte), unchanged func(*testing.T)) {
	t.Helper()
	for _, c := range cases {
		t.Run(c.what, func(t *testing.T) {
			*fault = c.fault
			status, body := request(t)
			*fault = storeFault{}
			if status != http.StatusInternalServerError {
				t.Errorf("while the store cannot read %s the answer is %d (%x), want 500", c.what, status, body)
			}
			unchanged(t)
		})
	}
}

func TestRegisteringAPanelIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		owner := f.e.sess[f.ownerTok].UserID
		second := createRole(t, f.e, f.cid, f.ownerTok, "second", 1, api.PermViewChannel)
		f.approve(t, f.role, second)
		offers := func(t *testing.T, role id.ID) {
			t.Helper()
			options, err := repo.ListRolePanelOptions(t.Context(), f.channel, panelSeq)
			if err != nil || len(options) != 1 || options[0].RoleID != role {
				t.Errorf("the panel offers %+v, %v; want one option for role %v", options, err, role)
			}
		}
		eachFault(t, fault, []faultCase{
			{"the channel", storeFault{read: "channel"}},
			{"the installation", storeFault{read: "active installation"}},
			{"the Bot user", storeFault{read: "user", of: f.bot}},
			{"the Bot's membership", storeFault{read: "membership", of: f.bot}},
			{"the approver's roles", storeFault{read: "roles held", of: owner, skip: 1}},
			{"the role, for the approver", storeFault{read: "role", skip: 1}},
			{"the Bot's own role, for the approver", storeFault{read: "active installation", skip: 2}},
		}, func(t *testing.T) (int, []byte) { return f.register(t, second) }, func(t *testing.T) { offers(t, f.role) })
		if status, body := f.register(t, second); status != http.StatusOK {
			t.Fatalf("the registration once the store is back = %d (%x), want 200", status, body)
		}
		offers(t, second)
	})
}

func TestSelectingASelfRoleIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		choose := func(t *testing.T) (int, []byte) {
			return f.e.Do(http.MethodPut, "/v1/communities/"+f.cid.String()+"/self-roles/"+f.role.String(), f.actorTok, []any{id.New(), uint64(1)})
		}
		eachFault(t, fault, []faultCase{
			{"the approver's roles", storeFault{read: "roles held", of: f.e.sess[f.ownerTok].UserID}},
			{"the role", storeFault{read: "role"}},
			{"the Bot's own role", storeFault{read: "active installation"}},
		}, choose, func(t *testing.T) {
			if f.holds(t) {
				t.Error("the role was granted")
			}
		})
		if status, body := choose(t); status != http.StatusNoContent || !f.holds(t) {
			t.Fatalf("the choice once the store is back = %d (%x), want 204 and the role", status, body)
		}
	})
}

// The list leaves out a role that is gone, not one that the store failed to read.
func TestTheSelfRoleListIsWholeOrAnError(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		second := createRole(t, f.e, f.cid, f.ownerTok, "second", 1, api.PermViewChannel)
		f.approve(t, f.role, second)
		list := func(t *testing.T) (int, []byte) {
			return f.e.Do(http.MethodGet, "/v1/communities/"+f.cid.String()+"/self-roles", f.actorTok, nil)
		}
		listed := func(t *testing.T) int {
			t.Helper()
			status, body := list(t)
			var rows []cbor.RawMessage
			if status != http.StatusOK || cborx.Unmarshal(body, &rows) != nil {
				t.Fatalf("the list = %d (%x), want 200 and rows", status, body)
			}
			return len(rows)
		}
		eachFault(t, fault, []faultCase{{"a role", storeFault{read: "role", of: second}}}, list, func(*testing.T) {})
		*fault = storeFault{read: "role", of: second, err: store.ErrNotFound}
		if n := listed(t); n != 1 {
			t.Errorf("with one role gone the list has %d, want 1", n)
		}
		*fault = storeFault{}
		if n := listed(t); n != 2 {
			t.Errorf("the list has %d roles, want 2", n)
		}
	})
}

func TestTheBotJoinRoleIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		path := "/v1/communities/" + f.cid.String() + "/bot-join-role"
		read := func(t *testing.T) (int, []byte) { return f.e.Do(http.MethodGet, path, f.ownerTok, nil) }
		set := func(t *testing.T) (int, []byte) {
			return f.e.Do(http.MethodPut, path, f.ownerTok, []any{id.New(), f.role, f.installation})
		}
		cases := []faultCase{
			{"the installation", storeFault{read: "active installation"}},
			{"the Bot user", storeFault{read: "user", of: f.bot}},
			{"the Bot's membership", storeFault{read: "membership", of: f.bot}},
		}
		t.Run("read", func(t *testing.T) { eachFault(t, fault, cases, read, func(*testing.T) {}) })
		t.Run("set", func(t *testing.T) {
			eachFault(t, fault, cases, set, func(t *testing.T) {
				if _, err := repo.(store.BotJoinRolePolicy).GetBotJoinRolePolicy(t.Context(), f.installation); !errors.Is(err, store.ErrNotFound) {
					t.Errorf("the policy = %v, want ErrNotFound", err)
				}
			})
		})
		if status, body := set(t); status != http.StatusOK {
			t.Fatalf("setting it once the store is back = %d (%x), want 200", status, body)
		}
		if status, body := read(t); status != http.StatusOK {
			t.Fatalf("reading it once the store is back = %d (%x), want 200", status, body)
		}
	})
}

// joinGrantFixture is a ready Bot with a session, a member it welcomes and a role that a manager approved for it. Only
// the handlers read through the faulty store; the session check does not.
type joinGrantFixture struct {
	h                                         http.Handler
	repo                                      store.Repository
	fault                                     *storeFault
	cid, manager, target, bot, device, runner id.ID
	installation, role                        id.ID
	token, ownerToken                         string
	owner                                     id.ID
	logs                                      *bytes.Buffer
	lists                                     *catalogLists
}

func newJoinGrantFixture(t *testing.T, repo store.Repository) *joinGrantFixture {
	t.Helper()
	f := &joinGrantFixture{repo: repo, fault: &storeFault{}, cid: id.New(), manager: id.New(), target: id.New(), bot: id.New(),
		device: id.New(), runner: id.New(), installation: id.New(), role: id.New(), token: "join-grant-fault-session",
		logs: &bytes.Buffer{}, lists: &catalogLists{entries: map[id.ID][]mlswasi.DeviceListEntry{}}}
	h, deps := newTestAPIFullWithRepo(t, repo, nil, func(d *api.Deps) {
		d.Repo, d.Log = faultyStore{d.Repo, f.fault}, slog.New(slog.NewTextHandler(f.logs, nil))
		d.DeviceLists = f.lists
	})
	f.h = h
	owner, _, ownerToken := seedAPISession(t, deps)
	f.owner, f.ownerToken = owner.ID, ownerToken
	ctx, now := t.Context(), deps.Clock.Now().Unix()
	managers := id.New()
	for _, err := range []error{
		repo.CreateCommunity(ctx, store.CommunityRow{ID: f.cid, Owner: owner.ID, Name: "c", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}),
		repo.CreateUser(ctx, newAPITestUser(f.manager, "fault-manager", now)),
		repo.CreateUser(ctx, newAPITestUser(f.target, "fault-target", now)),
		repo.CreateUser(ctx, store.UserRow{ID: f.bot, Username: "fault-bot", Display: "Bot", Kind: 1, UMKPub: make([]byte, 32),
			SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}),
		repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: f.cid, UserID: f.manager, Joined: now}),
		repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: f.cid, UserID: f.target, Joined: now}),
		repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: f.cid, UserID: f.bot, Joined: now}),
		repo.PutRole(ctx, store.RoleRow{ID: id.New(), CommunityID: f.cid, Name: "@everyone", Allow: uint64(api.PermViewChannel), Created: now}),
		repo.PutRole(ctx, store.RoleRow{ID: f.role, CommunityID: f.cid, Name: "joiner", Position: 1, Allow: uint64(api.PermViewChannel), Created: now}),
		repo.PutRole(ctx, store.RoleRow{ID: managers, CommunityID: f.cid, Name: "managers", Position: 10, Allow: uint64(api.PermManageRoles), Created: now}),
		repo.PutMemberRole(ctx, f.cid, f.manager, managers),
		repo.CreateDevice(ctx, store.DeviceRow{ID: f.device, UserID: f.bot, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, VerifiedAt: &now, Created: now, LastSeen: now}),
		repo.CreateBotRuntime(ctx, store.BotRuntimeRow{ID: f.runner, TokenHash: bytes.Repeat([]byte{0x27}, 32), Created: now, Rotated: now}),
		repo.CreateBotInstallation(ctx, store.BotInstallationRow{ID: f.installation, CommunityID: f.cid, RuntimeID: &f.runner, UserID: &f.bot, DeviceID: &f.device,
			State: store.BotInstallationReady, Revision: 1, Capabilities: 1 << 2, ApprovedBy: owner.ID, ApprovedAt: now, CredentialVerifiedAt: &now, Created: now, Updated: now}),
		repo.CreateSession(ctx, store.SessionRow{TokenHash: auth.TokenHash(f.token), DeviceID: f.device, UserID: f.bot, Scope: uint8(auth.ScopeEnrolled),
			Created: now, Expires: now + 3600, IdleExpires: now + 3600}),
		repo.CreateBotSessionBinding(ctx, store.BotSessionBindingRow{TokenHash: auth.TokenHash(f.token), InstallationID: f.installation, UserID: f.bot, DeviceID: f.device, Created: now}),
		deps.Sessions.RecordCapabilities(ctx, auth.TokenHash(f.token), auth.WireVersion, 1, 1),
	} {
		if err != nil {
			t.Fatal(err)
		}
	}
	return f
}

// join takes the installation back to joining, with everything the instance asks for before it is ready.
func (f *joinGrantFixture) join(t *testing.T) {
	t.Helper()
	f.lists.entries[f.bot] = []mlswasi.DeviceListEntry{{DeviceID: f.device[:], DSKPub: make([]byte, 32)}}
	if err := f.repo.Tx(t.Context(), func(tx store.Repository) error {
		row, err := tx.GetBotInstallation(t.Context(), f.installation)
		if err != nil {
			return err
		}
		row.State, row.RoleID = store.BotInstallationJoining, &f.role
		row.Revision++
		return errors.Join(tx.UpdateBotInstallation(t.Context(), row.ID, row.Revision-1, row),
			tx.PutDeviceList(t.Context(), store.DeviceListRow{UserID: f.bot, Version: 1, Blob: []byte{1}, SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: 1}),
			tx.PutKeyPackages(t.Context(), f.device, []store.KeyPackageRow{{DeviceID: f.device, KPRef: make([]byte, 32), Blob: []byte{1}, Expires: math.MaxInt64, Created: 1}}))
	}); err != nil {
		t.Fatal(err)
	}
}

// approve sets role as the join role, approved by the manager.
func (f *joinGrantFixture) approve(t *testing.T) {
	t.Helper()
	if err := f.repo.Tx(t.Context(), func(tx store.Repository) error {
		if err := tx.LockCommunity(t.Context(), f.cid); err != nil {
			return err
		}
		return tx.(store.BotJoinRolePolicy).SetBotJoinRolePolicy(t.Context(), f.installation, f.role, f.manager, 1)
	}); err != nil {
		t.Fatal(err)
	}
}

func (f *joinGrantFixture) grant(t *testing.T) (int, []byte) {
	t.Helper()
	rec := postCBORAuth(f.h, "/v1/communities/"+f.cid.String()+"/bot/join-role-grants",
		mustCBOR(t, []any{id.New(), f.target, mustMemberEpisode(t, f.repo, f.cid, f.target)}), f.token)
	return rec.Code, rec.Body.Bytes()
}

func (f *joinGrantFixture) ungranted(t *testing.T) {
	t.Helper()
	if held, err := f.repo.ListMemberRoles(t.Context(), f.cid, f.target); err != nil || slices.Contains(held, f.role) {
		t.Errorf("the member holds %v, %v; want no join role", held, err)
	}
}

// The Bot takes a 403 or a 404 for its answer, and a new member would stay without their role.
func TestABotsJoinRoleGrantIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newJoinGrantFixture(t, repo)
		t.Run("without a policy", func(t *testing.T) {
			eachFault(t, f.fault, []faultCase{
				{"the member", storeFault{read: "membership", of: f.target}},
				{"the policy", storeFault{read: "join policy"}},
			}, f.grant, f.ungranted)
			if status, body := f.grant(t); status != http.StatusNoContent {
				t.Fatalf("a grant with no policy = %d (%x), want 204", status, body)
			}
		})
		f.approve(t)
		eachFault(t, f.fault, []faultCase{
			{"the installation", storeFault{read: "active installation"}},
			{"the Bot's membership", storeFault{read: "membership", of: f.bot}},
			{"the member", storeFault{read: "membership", of: f.target}},
			{"the policy", storeFault{read: "join policy"}},
			{"the approver", storeFault{read: "user", of: f.manager}},
			{"the approver's membership", storeFault{read: "membership", of: f.manager}},
			{"the approver's roles", storeFault{read: "roles held", of: f.manager}},
			{"the role", storeFault{read: "role"}},
			{"the Bot's own role", storeFault{read: "active installation", skip: 1}},
		}, f.grant, f.ungranted)
		if status, body := f.grant(t); status != http.StatusOK {
			t.Fatalf("the grant once the store is back = %d (%x), want 200", status, body)
		}
	})
}

func TestABotsMemberEpisodeIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newJoinGrantFixture(t, repo)
		read := func(*testing.T) (int, []byte) {
			rec := getAuth(f.h, "/v1/communities/"+f.cid.String()+"/bot/members/"+f.target.String()+"/episode", f.token)
			return rec.Code, rec.Body.Bytes()
		}
		eachFault(t, f.fault, []faultCase{
			{"the installation", storeFault{read: "active installation"}},
			{"the Bot's membership", storeFault{read: "membership", of: f.bot}},
			{"the member", storeFault{read: "membership", of: f.target}},
		}, read, func(*testing.T) {})
		if status, body := read(t); status != http.StatusOK {
			t.Fatalf("the read once the store is back = %d (%x), want 200", status, body)
		}
	})
}

// The Bot's receipt reads and its enrolment, and the Bot's name, are not refused for a store fault either, and the fault
// leaves a line in the log.
func TestTheBotsOwnRoutesAreNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newJoinGrantFixture(t, repo)
		if err := repo.Tx(t.Context(), func(tx store.Repository) error {
			row, err := tx.GetBotInstallation(t.Context(), f.installation)
			if err != nil {
				return err
			}
			row.Capabilities = 0xFF
			row.Revision++
			if err := tx.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: f.cid, UserID: f.owner, Joined: 1}); err != nil {
				return err
			}
			return tx.UpdateBotInstallation(t.Context(), row.ID, row.Revision-1, row)
		}); err != nil {
			t.Fatal(err)
		}
		if rec := postCBORAuth(f.h, "/v1/sessions/negotiate", mustCBOR(t, []any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}}), f.ownerToken); rec.Code != http.StatusOK {
			t.Fatalf("negotiate = %d", rec.Code)
		}
		runtime := "/v1/bot-runtime/installations/" + f.installation.String()
		ask := func(method, path string, body any, token string) func(*testing.T) (int, []byte) {
			return func(t *testing.T) (int, []byte) {
				f.logs.Reset()
				var raw []byte
				if body != nil {
					raw = mustCBOR(t, body)
				}
				rec := doCBORAuth(f.h, method, path, raw, token)
				return rec.Code, rec.Body.Bytes()
			}
		}
		logged := func(t *testing.T) {
			if line := f.logs.String(); !strings.Contains(line, errStoreFault.Error()) {
				t.Errorf("the log is %q, want the store's fault", line)
			}
		}
		active, removal, warning := storeFault{read: "active installation"}, storeFault{read: "removal by request"}, storeFault{read: "warning"}
		for _, c := range []struct {
			name   string
			do     func(*testing.T) (int, []byte)
			faults []faultCase
		}{
			{"removal receipt", ask(http.MethodGet, runtime+"/moderation/removals/"+id.New().String(), nil, f.token), []faultCase{{"the installation", active}, {"the removal", removal}}},
			{"file removal receipt", ask(http.MethodGet, runtime+"/moderation/file-removals/"+id.New().String(), nil, f.token), []faultCase{{"the installation", active}, {"the removal", storeFault{read: "file removal by request"}}}},
			{"warning receipt", ask(http.MethodGet, runtime+"/moderation/warnings/"+id.New().String(), nil, f.token), []faultCase{{"the installation", active}, {"the warning", warning}}},
			{"credential", ask(http.MethodPut, runtime+"/credential", []any{id.New(), uint64(1), []byte{1}}, f.token), []faultCase{{"the installation", storeFault{read: "installation"}}}},
			{"ready", ask(http.MethodPost, runtime+"/ready", []any{id.New(), uint64(1)}, f.token), []faultCase{{"the installation", storeFault{read: "installation"}}}},
			{"the Bot's name", ask(http.MethodPatch, "/v1/communities/"+f.cid.String()+"/bot/profile", []any{"New name"}, f.ownerToken), []faultCase{
				{"the Bot user", storeFault{read: "user", of: f.bot}}, {"the Bot's membership", storeFault{read: "membership", of: f.bot}}}},
		} {
			t.Run(c.name, func(t *testing.T) { eachFault(t, f.fault, c.faults, c.do, logged) })
		}
		// The approver is read last, once nothing else holds a joining installation back.
		f.join(t)
		ready := ask(http.MethodPost, runtime+"/ready", []any{id.New(), uint64(3)}, f.token)
		t.Run("ready, the approver", func(t *testing.T) {
			eachFault(t, f.fault, []faultCase{{"the approver", storeFault{read: "user", of: f.owner}}}, ready, logged)
		})
		if status, body := ready(t); status != http.StatusOK {
			t.Errorf("ready once the store answers = %d (%x), want 200", status, body)
		}
		// A row that is not there is still refused.
		for _, kind := range []string{"removals", "warnings"} {
			if status, body := ask(http.MethodGet, runtime+"/moderation/"+kind+"/"+id.New().String(), nil, f.token)(t); status != http.StatusNotFound {
				t.Errorf("a missing receipt of %s = %d (%x), want 404", kind, status, body)
			}
		}
	})
}

// A reaction on a panel in a server-readable channel is posted with its role change or not at all: a fault undoes the
// message, its sequence and its slow-mode time, so the same post can be sent again. What a missing row says is not a
// fault: the panel is no longer one, and the reaction is ordinary.
func TestAReadablePanelReactionIsPostedWithItsRoleOrNotAtAll(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixtureIn(t, faultyStore{repo, fault}, api.ModeReadable, slog.New(slog.DiscardHandler))
		owner := f.e.sess[f.ownerTok].UserID
		react := func(t *testing.T, typ uint64) (int, []byte) {
			return f.e.Do(http.MethodPost, "/v1/channels/"+f.channel.String()+"/messages", f.actorTok,
				[]any{readableReactionEnvelope(t, typ, panelSeq, panelEmoji)})
		}
		state := func(t *testing.T) (seq uint64, posts int, last int64) {
			t.Helper()
			ch, err := repo.GetChannel(t.Context(), f.channel)
			f.must(t, err)
			rows, err := repo.ListReadableMessages(t.Context(), f.channel, 0, 100)
			f.must(t, err)
			last, err = repo.LastReadableMessageAt(t.Context(), f.channel, f.actor)
			if err != nil && !errors.Is(err, store.ErrNotFound) {
				t.Fatal(err)
			}
			return ch.Seq, len(rows), last
		}
		send := []faultCase{
			{"the groups", storeFault{read: "groups"}},
			{"the Bot's send", storeFault{read: "send operation"}},
			{"the group lock", storeFault{read: "group lock"}},
			{"the group", storeFault{read: "group"}},
			{"the Bot's send attempt", storeFault{read: "send attempt"}},
			{"the message row", storeFault{read: "message row"}},
		}
		approval := []faultCase{
			{"the installation", storeFault{read: "installation"}},
			{"the Bot user", storeFault{read: "user", of: f.bot}},
			{"the approver's roles", storeFault{read: "roles held", of: owner}},
			{"the role", storeFault{read: "role"}},
			{"the Bot's own role", storeFault{read: "active installation"}},
		}
		seq, posts, last := state(t)
		eachFault(t, fault, slices.Concat(send, approval), func(t *testing.T) (int, []byte) { return react(t, 3) }, func(t *testing.T) {
			if s, p, l := state(t); s != seq || p != posts || l != last || f.holds(t) {
				t.Errorf("sequence %d, %d posts, last post at %d, role %v; want %d, %d, %d and no role", s, p, l, f.holds(t), seq, posts, last)
			}
		})
		if status, body := react(t, 3); status != http.StatusOK {
			t.Fatalf("the reaction once the store is back = %d (%x), want 200", status, body)
		}
		if s, p, _ := state(t); s != seq+1 || p != posts+1 || !f.holds(t) {
			t.Fatalf("sequence %d, %d posts, role %v; want %d, %d and the role", s, p, f.holds(t), seq+1, posts+1)
		}
		// Taking the reaction back reads the Bot's send too; a fault there keeps role and reaction.
		f.e.Clk.Advance(time.Minute)
		eachFault(t, fault, send, func(t *testing.T) (int, []byte) { return react(t, 4) }, func(t *testing.T) {
			if s, p, _ := state(t); s != seq+1 || p != posts+1 || !f.holds(t) {
				t.Errorf("sequence %d, %d posts, role %v; want %d, %d and the role", s, p, f.holds(t), seq+1, posts+1)
			}
		})
		if status, body := react(t, 4); status != http.StatusOK || f.holds(t) {
			t.Fatalf("taking it back once the store is back = %d (%x), role %v; want 200 and no role", status, body, f.holds(t))
		}
		for _, gone := range []faultCase{
			{"the installation", storeFault{read: "installation"}},
			{"the Bot user", storeFault{read: "user", of: f.bot}},
			{"the Bot's send", storeFault{read: "send operation"}},
			{"the group", storeFault{read: "group"}},
			{"the approver's roles", storeFault{read: "roles held", of: owner}},
			{"the role", storeFault{read: "role"}},
		} {
			t.Run("gone: "+gone.what, func(t *testing.T) {
				f.e.Clk.Advance(time.Minute)
				_, before, _ := state(t)
				*fault = gone.fault
				fault.err = store.ErrNotFound
				status, body := react(t, 3)
				*fault = storeFault{}
				if _, after, _ := state(t); status != http.StatusOK || after != before+1 || f.holds(t) {
					t.Errorf("a reaction with %s gone = %d (%x), %d posts, role %v; want 200, %d and no role", gone.what, status, body, after, f.holds(t), before+1)
				}
			})
		}
	})
}

// committedThenGone cancels the request as soon as its transaction has committed, as a client that hangs up does.
type committedThenGone struct {
	store.Repository
	gone *func()
}

func (s committedThenGone) Tx(ctx context.Context, fn func(store.Repository) error) error {
	err := s.Repository.Tx(ctx, fn)
	if err == nil && *s.gone != nil {
		(*s.gone)()
	}
	return err
}

// A role changed by a panel opens or closes private channels. That follows the commit, so a request that is cancelled
// by then must not leave the channel's audience behind.
func TestAPanelsRoleChangeReachesTheChannelsAfterTheRequestIsGone(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		gone := func() {}
		f := newPanelFixture(t, committedThenGone{repo, &gone})
		f.e.Mux.SetSocketGuard(func(w http.ResponseWriter, r *http.Request, next http.Handler) {
			ctx, cancel := context.WithCancel(r.Context())
			defer cancel()
			gone = cancel
			next.ServeHTTP(w, r.WithContext(ctx))
			gone = func() {}
		})
		secret, _ := f.textChannel(t, "secret")
		overwrite(t, repo, secret, 0, f.everyone(t), 0, api.PermViewChannel)
		overwrite(t, repo, secret, 0, f.role, api.PermViewChannel, 0)
		sees := func() bool {
			members, err := repo.ListChannelMembers(t.Context(), secret)
			f.must(t, err)
			return slices.Contains(members, f.actor)
		}
		f.accepted(t, "a reaction", f.own(t), 1)
		if !sees() {
			t.Fatal("the role was granted and the member is not in its channel")
		}
		second := createRole(t, f.e, f.cid, f.ownerTok, "second", 1, api.PermViewChannel)
		f.approve(t, f.role, second)
		if status, body := f.register(t, second); status != http.StatusOK || f.holds(t) {
			t.Fatalf("offering another role = %d (%x), holds the first: %v; want 200 and no", status, body, f.holds(t))
		}
		if sees() {
			t.Fatal("the role was withdrawn and the member is still in its channel")
		}
	})
}

func (f *panelFixture) everyone(t *testing.T) id.ID {
	t.Helper()
	roles, err := f.e.Repo.ListRoles(t.Context(), f.cid)
	f.must(t, err)
	for _, role := range roles {
		if role.Position == 0 {
			return role.ID
		}
	}
	t.Fatal("no @everyone")
	return id.ID{}
}

// A role change whose channels could not be brought in step is logged by what failed, never by whom or where.
func TestARoleChangesLogNamesNobody(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		logs, fault := &bytes.Buffer{}, &storeFault{}
		f := newPanelFixtureIn(t, faultyStore{repo, fault}, api.ModeE2EE, slog.New(slog.NewTextHandler(logs, nil)))
		choose := func(enabled uint64) (int, []byte) {
			return f.e.Do(http.MethodPut, "/v1/communities/"+f.cid.String()+"/self-roles/"+f.role.String(), f.actorTok, []any{id.New(), enabled})
		}
		for _, c := range []struct {
			line string
			do   func() (int, []byte)
		}{
			{"sync channel eligibility after reaction role", func() (int, []byte) { return f.act(t, f.group, f.own(t), panelEmoji, 1) }},
			{"sync channel eligibility after self role", func() (int, []byte) { return choose(1) }},
			{"sync channel eligibility after self role policy", func() (int, []byte) {
				return f.e.Do(http.MethodPut, "/v1/communities/"+f.cid.String()+"/self-roles/policy", f.ownerTok, []any{id.New(), []any{}})
			}},
		} {
			logs.Reset()
			*fault = storeFault{read: "audience"}
			status, body := c.do()
			*fault = storeFault{}
			if status/100 != 2 {
				t.Fatalf("%s: the request = %d (%x), want success", c.line, status, body)
			}
			line := logs.String()
			if !strings.Contains(line, `msg="`+c.line+`"`) || !strings.Contains(line, errStoreFault.Error()) {
				t.Errorf("the log is %q, want %q and its cause", line, c.line)
			}
			for _, who := range []id.ID{f.cid, f.actor, f.channel, f.role} {
				if strings.Contains(line, who.String()) {
					t.Errorf("the log names an id: %q", line)
				}
			}
		}
	})
}

// A 500 of the removal routes leaves a line that says what failed.
func TestARemovalRoutesStoreFaultIsLogged(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		logs, fault := &bytes.Buffer{}, &storeFault{}
		f := newRemovalFixtureWired(t, faultyStore{repo, fault}, func(d *api.Deps) { d.Log = slog.New(slog.NewTextHandler(logs, nil)) })
		_, group := f.textChannel(t, "general")
		for _, c := range []struct {
			what string
			do   func() *httptest.ResponseRecorder
		}{
			{"a removal", func() *httptest.ResponseRecorder { return f.remove(t, f.owner, group, 1) }},
			{"the removals feed", func() *httptest.ResponseRecorder { return getAuth(f.h, removalPath(group), f.owner.token) }},
		} {
			logs.Reset()
			*fault = storeFault{read: "group"}
			rec := c.do()
			*fault = storeFault{}
			if rec.Code != http.StatusInternalServerError || !strings.Contains(logs.String(), errStoreFault.Error()) || strings.Contains(logs.String(), group.String()) {
				t.Errorf("%s while the store cannot read the group = %d, log %q; want 500 and a line with the cause and no id", c.what, rec.Code, logs.String())
			}
		}
	})
}
