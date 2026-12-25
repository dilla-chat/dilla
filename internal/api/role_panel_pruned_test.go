package api_test

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The refusals of the panel action this file expects.
const (
	detailNotThisDevices = "reaction event is not an accepted message from this device"
	detailNotThisGroup   = "accepted reaction is not from this open channel group"
	detailNotOffered     = "emoji is not mapped by this panel"
	detailNotApproved    = "panel role is no longer approved for self-service"
)

const (
	panelSeq   = uint64(9)
	panelEmoji = "🎨"
)

// panelFixture is an E2EE channel with a registered role panel of the community's Bot that offers one role, and two
// members, the actor and another, who each hold a leaf in the channel's group.
type panelFixture struct {
	e                   *env
	cid, channel, group id.ID
	ownerTok            string
	role                id.ID
	actor, other        id.ID
	actorTok            string
	device, otherDevice id.ID
	seq                 uint64
}

func newPanelFixture(t *testing.T, repo store.Repository) *panelFixture {
	t.Helper()
	e := newEnvOn(t, repo)
	log := slog.New(slog.DiscardHandler)
	api.NewCommunities(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewChannels(e.Repo, e.DS, e.Clk, 10, log).Register(e.Mux)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", log).Register(e.Mux)
	owner, ownerTok := e.NewUser("panel-owner")
	f := &panelFixture{e: e, ownerTok: ownerTok, cid: createCommunity(t, e, ownerTok), seq: 100}
	f.role = createRole(t, e, f.cid, ownerTok, "pickable", 2, api.PermViewChannel)
	f.approve(t, f.role)
	f.channel, f.group = f.textChannel(t, "panel")
	var otherTok string
	f.actor, f.actorTok = e.NewUser("panel-actor")
	f.other, otherTok = e.NewUser("panel-other")
	joinCommunity(t, e, f.cid, f.actorTok)
	joinCommunity(t, e, f.cid, otherTok)
	f.device, f.otherDevice = e.sess[f.actorTok].DeviceID, e.sess[otherTok].DeviceID
	f.seat(t, f.group)

	botID, botDevice, installationID := id.New(), id.New(), id.New()
	now := e.Clk.Now().Unix()
	f.must(t, repo.CreateUser(t.Context(), store.UserRow{ID: botID, Username: "panel-bot", Display: "Panel Bot", Kind: 1,
		UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}))
	f.must(t, repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: f.cid, UserID: botID, Joined: now}))
	f.must(t, repo.CreateDevice(t.Context(), store.DeviceRow{ID: botDevice, UserID: botID, DSKPub: append([]byte{1}, make([]byte, 31)...),
		CredentialBlob: []byte{1}, VerifiedAt: &now, Created: now, LastSeen: now}))
	f.must(t, repo.CreateBotInstallation(t.Context(), store.BotInstallationRow{ID: installationID, CommunityID: f.cid, UserID: &botID,
		DeviceID: &botDevice, State: store.BotInstallationReady, Revision: 1, Capabilities: 1 << 2, ApprovedBy: owner, ApprovedAt: now,
		CredentialVerifiedAt: &now, Created: now, Updated: now}))
	requestID := id.New()
	seedAcceptedRolePanelBotSend(t, e, installationID, botID, botDevice, f.cid, f.group, requestID, id.New(), panelSeq)
	if status, body := e.Do(http.MethodPut, "/v1/communities/"+f.cid.String()+"/role-panels", ownerTok,
		[]any{requestID, f.channel, panelSeq, []any{[]any{panelEmoji, f.role}}}); status != http.StatusOK {
		t.Fatalf("register the panel = %d (%x), want 200", status, body)
	}
	return f
}

func (f *panelFixture) must(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

// approve makes roles the community's whole self-role policy.
func (f *panelFixture) approve(t *testing.T, roles ...any) {
	t.Helper()
	if status, body := f.e.Do(http.MethodPut, "/v1/communities/"+f.cid.String()+"/self-roles/policy", f.ownerTok,
		[]any{id.New(), append([]any{}, roles...)}); status != http.StatusOK {
		t.Fatalf("configure the self-role policy = %d (%x), want 200", status, body)
	}
}

func (f *panelFixture) textChannel(t *testing.T, name string) (channel, group id.ID) {
	t.Helper()
	channel = id.New()
	f.must(t, f.e.Repo.CreateChannel(t.Context(), store.ChannelRow{ID: channel, CommunityID: &f.cid, Kind: api.ChannelText,
		Mode: api.ModeE2EE, Visibility: api.VisPrivate, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Name: name,
		Created: f.e.Clk.Now().Unix()}))
	return channel, seedTextGroup(t, f.e, channel, f.cid)
}

// seat gives the actor's and the other member's device a leaf in group.
func (f *panelFixture) seat(t *testing.T, group id.ID) {
	t.Helper()
	f.must(t, f.e.Repo.ReplaceMembers(t.Context(), group, 0, []store.MemberRow{
		{GroupID: group, LeafIndex: 0, UserID: f.actor, DeviceID: f.device, SignatureKey: make([]byte, 32)},
		{GroupID: group, LeafIndex: 1, UserID: f.other, DeviceID: f.otherDevice, SignatureKey: append([]byte{1}, make([]byte, 31)...)},
	}))
}

// event stores an uploaded message of group, with its fingerprint row, as the delivery service does.
func (f *panelFixture) event(t *testing.T, group, channel, device, user id.ID, class *uint8) uint64 {
	t.Helper()
	f.seq++
	now := f.e.Clk.Now().Unix()
	f.must(t, f.e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{GroupID: group, Seq: f.seq, UploaderDevice: device,
		Blob: []byte{1}, FrankingTag: make([]byte, 32), Created: now, Class: class}))
	f.must(t, f.e.Repo.PutFingerprint(t.Context(), store.FingerprintRow{GroupID: group, Seq: f.seq, ChannelID: channel,
		UploaderDevice: device, CommitmentC: make([]byte, 32), FrankingTag: make([]byte, 32), RecvTS: now, UploaderUser: user, Class: class}))
	return f.seq
}

// own is a reaction event of the actor's device in the panel's group.
func (f *panelFixture) own(t *testing.T) uint64 {
	t.Helper()
	return f.event(t, f.group, f.channel, f.device, f.actor, classOf(1))
}

// prune removes every message row of group through seq; the fingerprint rows stay.
func (f *panelFixture) prune(t *testing.T, group id.ID, seq uint64) {
	t.Helper()
	_, err := f.e.Repo.PruneAppMessages(t.Context(), group, seq, 0, 0)
	f.must(t, err)
	if _, err := f.e.Repo.GetAppMessage(t.Context(), group, seq); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("message %d after the prune: %v, want ErrNotFound", seq, err)
	}
}

func (f *panelFixture) act(t *testing.T, group id.ID, seq uint64, emoji string, enabled uint64) (int, []byte) {
	t.Helper()
	return f.e.Do(http.MethodPost, fmt.Sprintf("/v1/communities/%s/role-panels/%s/%d/reaction", f.cid, f.channel, panelSeq),
		f.actorTok, []any{group, seq, emoji, enabled})
}

func (f *panelFixture) holds(t *testing.T) bool {
	t.Helper()
	held, err := f.e.Repo.ListMemberRoles(t.Context(), f.cid, f.actor)
	f.must(t, err)
	return slices.Contains(held, f.role)
}

func (f *panelFixture) accepted(t *testing.T, what string, seq, enabled uint64) {
	t.Helper()
	if status, body := f.act(t, f.group, seq, panelEmoji, enabled); status != http.StatusNoContent {
		t.Fatalf("%s = %d (%x), want 204", what, status, body)
	}
	if held := f.holds(t); held != (enabled == 1) {
		t.Fatalf("after %s the actor holds the role: %v", what, held)
	}
}

func (f *panelFixture) refused(t *testing.T, what string, group id.ID, seq uint64, emoji, detail string) {
	t.Helper()
	before := f.holds(t)
	status, body := f.act(t, group, seq, emoji, 1)
	if status != http.StatusForbidden {
		t.Fatalf("%s = %d (%x), want 403", what, status, body)
	}
	if _, got := refusal(t, body); got != detail {
		t.Fatalf("%s is refused with %q, want %q", what, got, detail)
	}
	if f.holds(t) != before {
		t.Fatalf("%s changed the actor's role", what)
	}
}

// Retention can prune a reaction event before the device's panel action, sent again after a lost answer or an offline
// spell, reaches the instance. Both halves still count: the reaction grants the role and its removal takes it away.
func TestAPanelActionOutlivesItsPrunedReactionEvent(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		on, off := f.own(t), f.own(t)
		f.prune(t, f.group, off)
		f.accepted(t, "a pruned reaction", on, 1)
		f.accepted(t, "a pruned reaction, sent again", on, 1)
		f.accepted(t, "a pruned removal of the reaction", off, 0)
		// A row that migration 00061 backfilled after its device was gone names no user; the device's owner answers.
		unnamed := f.event(t, f.group, f.channel, f.device, id.ID{}, classOf(1))
		f.prune(t, f.group, unnamed)
		f.accepted(t, "a pruned reaction whose row names no user", unnamed, 1)
		// Withdrawing the approval stops new grants, not the member's own removal.
		undo := f.own(t)
		f.prune(t, f.group, undo)
		f.approve(t)
		f.accepted(t, "a pruned removal after the approval was withdrawn", undo, 0)
	})
}

// What a message row must show, the fingerprint row of a pruned one must show too.
func TestAPanelActionIsRefusedForAnotherPrunedMessage(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		secondDevice := id.New()
		f.must(t, repo.CreateDevice(t.Context(), newAPITestDevice(secondDevice, f.actor, f.e.Clk.Now().Unix())))
		for _, c := range []struct {
			what         string
			device, user id.ID
			class        *uint8
		}{
			{"another member's reaction", f.otherDevice, f.other, classOf(1)},
			{"a row that names another user", f.device, f.other, classOf(1)},
			{"a reaction of the actor's other device", secondDevice, f.actor, classOf(1)},
			{"a text message", f.device, f.actor, classOf(0)},
			{"a history message", f.device, f.actor, classOf(2)},
			{"a message of no known class", f.device, f.actor, nil},
		} {
			t.Run(c.what, func(t *testing.T) {
				seq := f.event(t, f.group, f.channel, c.device, c.user, c.class)
				f.prune(t, f.group, seq)
				f.refused(t, c.what, f.group, seq, panelEmoji, detailNotThisDevices)
			})
		}
		t.Run("another channel's reaction", func(t *testing.T) {
			channel, group := f.textChannel(t, "elsewhere")
			f.seat(t, group)
			seq := f.event(t, group, channel, f.device, f.actor, classOf(1))
			f.prune(t, group, seq)
			f.refused(t, "another channel's reaction, by its own group", group, seq, panelEmoji, detailNotThisGroup)
			f.refused(t, "another channel's reaction, by the panel's group", f.group, seq, panelEmoji, detailNotThisDevices)
		})
		t.Run("a message with neither row", func(t *testing.T) {
			f.refused(t, "a message with neither row", f.group, f.seq+1, panelEmoji, detailNotThisDevices)
		})
	})
}

// While the message row is there it decides. Once it is pruned, a moderator's removal is still on record and refuses;
// the author's own delete is not, so that event counts again (protocol/10 names it).
func TestAPanelActionOfADeletedReactionEvent(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		now := f.e.Clk.Now().Unix()
		removed := f.own(t)
		f.must(t, repo.Tx(t.Context(), func(tx store.Repository) error {
			_, err := tx.AcceptModerationRemoval(t.Context(), store.ModerationRemovalRow{RequestID: id.New(), ActionID: id.New(),
				CommunityID: f.cid, GroupID: f.group, TargetSequence: removed, Proof: []byte{1}, Signature: make([]byte, 64), AcceptedAt: now})
			return err
		}))
		deleted := f.own(t)
		f.must(t, repo.TombstoneAppMessage(t.Context(), f.group, deleted, now))
		f.refused(t, "a removed reaction event", f.group, removed, panelEmoji, detailNotThisDevices)
		f.refused(t, "a reaction event its author deleted", f.group, deleted, panelEmoji, detailNotThisDevices)
		f.prune(t, f.group, deleted)
		f.refused(t, "a removed reaction event, pruned", f.group, removed, panelEmoji, detailNotThisDevices)
		f.accepted(t, "a reaction event its author deleted, pruned", deleted, 1)
	})
}

// storeFault names one read that fails: the read, the object it is of (zero for any) and how many such reads pass first.
type storeFault struct {
	read string
	of   id.ID
	skip int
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

func (s faultyStore) GetDevice(ctx context.Context, device id.ID) (store.DeviceRow, error) {
	return faulty(s, "device", device, func() (store.DeviceRow, error) { return s.Repository.GetDevice(ctx, device) })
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

// The device drops its stored action on a 403 or a 404 and sends it again on a 500, so a store that fails for a moment
// must not answer a refusal: the role change would be lost.
func TestAPanelActionIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPanelFixture(t, faultyStore{repo, fault})
		owner := f.e.sess[f.ownerTok].UserID
		panel, err := repo.GetRolePanel(t.Context(), f.channel, panelSeq)
		f.must(t, err)
		seq := f.event(t, f.group, f.channel, f.device, id.ID{}, classOf(1)) // names no user, so the device is read too
		f.prune(t, f.group, seq)
		for _, c := range []struct {
			what  string
			fault storeFault
		}{
			{"the channel", storeFault{read: "channel"}},
			{"the group", storeFault{read: "group"}},
			{"the group again, under its lock", storeFault{read: "group", skip: 1}},
			{"the message row", storeFault{read: "message row"}},
			{"the fingerprint row", storeFault{read: "fingerprint row"}},
			{"the removal", storeFault{read: "removal"}},
			{"the device", storeFault{read: "device"}},
			{"the Bot installation", storeFault{read: "installation"}},
			{"the Bot user", storeFault{read: "user", of: panel.AuthorID}},
			{"the Bot's send", storeFault{read: "send operation"}},
			{"the Bot's send attempt", storeFault{read: "send attempt"}},
			{"the approver's roles", storeFault{read: "roles held", of: owner}},
			{"the approved role", storeFault{read: "role"}},
			{"the Bot's own role", storeFault{read: "active installation"}},
		} {
			t.Run(c.what, func(t *testing.T) {
				*fault = c.fault
				status, body := f.act(t, f.group, seq, panelEmoji, 1)
				*fault = storeFault{}
				if status != http.StatusInternalServerError {
					t.Errorf("an action while the store cannot read %s = %d (%x), want 500", c.what, status, body)
				}
				if f.holds(t) {
					t.Errorf("an action while the store cannot read %s granted the role", c.what)
					f.must(t, repo.RemoveReactionRoleGrant(t.Context(), store.ReactionRoleGrant{CommunityID: f.cid, UserID: f.actor,
						RoleID: f.role, ChannelID: f.channel, MessageSeq: panelSeq, Reaction: panelEmoji}))
				}
			})
		}
		f.accepted(t, "the same action once the store is back", seq, 1)
	})
}

// A pruned event proves the reaction, not the panel: what the panel offers now decides.
func TestAPrunedReactionGrantsOnlyWhatThePanelStillOffers(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPanelFixture(t, repo)
		seq := f.own(t)
		f.prune(t, f.group, seq)
		f.refused(t, "an emoji the panel does not map", f.group, seq, "🎭", detailNotOffered)
		f.approve(t)
		f.refused(t, "a role no longer offered", f.group, seq, panelEmoji, detailNotApproved)
	})
}
