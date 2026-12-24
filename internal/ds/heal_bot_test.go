package ds_test

// heal_bot_test.go is Bot-channel rule R1 d on the heal replay (winter follow-ups Task 11, fix round 1: review finding
// I4 and Minor M8). A heal's tail may carry an external commit, and checkHealedExternalCommit is the delivery
// service's clause over one. The fixture holds no external commit (resync_test.go's header), so, as T2's key check in
// heal_reseed_test.go, the clause is asserted over the merged state it is defined on.

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"testing"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// fixtureAccount is a fixture member made an account of this instance.
type fixtureAccount struct {
	identity, key []byte
	device, user  id.ID
	// installation is the Bot's, for managedBotAt.
	installation store.BotInstallationRow
}

// enrolFixtureMember makes the fixture member at leaf an account of this instance of the given users.kind: its user
// with an SSK, its device registered under the key its leaf carries and holding that leaf's credential, and a signed
// device list that names it.
func (h *dsHarness) enrolFixtureMember(t *testing.T, groupID id.ID, leaf uint32, kind uint8, sskSeed byte) fixtureAccount {
	t.Helper()
	ctx := context.Background()
	identity, device, user := h.memberIdentity(t, groupID, leaf)
	key := h.memberLeafKey(t, groupID, leaf)
	ssk := testSSK(sskSeed)
	now := h.clk.Now().Unix()
	if err := h.repo.CreateUser(ctx, store.UserRow{
		ID: user, Username: "u" + user.String(), Display: "u" + user.String()[:8], Kind: kind,
		UMKPub: bytes.Repeat([]byte{1}, 32), SSKPub: ssk.Public().(ed25519.PublicKey), SigUMKSSK: bytes.Repeat([]byte{3}, 64), Created: now,
	}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	if err := h.repo.CreateDevice(ctx, store.DeviceRow{
		ID: device, UserID: user, DSKPub: key, CredentialBlob: identity, VerifiedAt: &now, LastSeen: now, Created: now,
	}); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	h.publishDeviceList(t, user, signedDeviceList(t, ssk, user, []listEntry{{DeviceID: device[:], DSKPub: key, AddedAt: 1}}))
	return fixtureAccount{identity: identity, key: key, device: device, user: user}
}

// managedBotAt makes the fixture member at leaf a managed Bot as enrolment leaves one: a Bot account whose device holds
// its leaf's credential as the verified one, with a ready installation in a community the Bot is a member of. Every
// clause invariant 4's Add clause asks of it then holds, so what a test sees refused is refused by the rule it names.
func (h *dsHarness) managedBotAt(t *testing.T, groupID id.ID, leaf uint32) fixtureAccount {
	t.Helper()
	ctx := context.Background()
	bot := h.enrolFixtureMember(t, groupID, leaf, 1, 0x62)
	now := h.clk.Now().Unix()
	community := id.New()
	if err := h.repo.CreateCommunity(ctx, store.CommunityRow{
		ID: community, Owner: bot.user, Name: "bot-heal", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now,
	}); err != nil {
		t.Fatalf("CreateCommunity: %v", err)
	}
	if err := h.repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: community, UserID: bot.user, Joined: now}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
	runtime := store.BotRuntimeRow{ID: id.New(), TokenHash: bytes.Repeat([]byte{5}, 32), Created: now, Rotated: now}
	if err := h.repo.CreateBotRuntime(ctx, runtime); err != nil {
		t.Fatalf("CreateBotRuntime: %v", err)
	}
	bot.installation = store.BotInstallationRow{
		ID: id.New(), CommunityID: community, RuntimeID: &runtime.ID, UserID: &bot.user, DeviceID: &bot.device,
		State: store.BotInstallationReady, Revision: 1, ApprovedBy: bot.user, ApprovedAt: now,
		CredentialVerifiedAt: &now, Created: now, Updated: now,
	}
	if err := h.repo.CreateBotInstallation(ctx, bot.installation); err != nil {
		t.Fatalf("CreateBotInstallation: %v", err)
	}
	return bot
}

// landedAt is the merged tree's view of an external commit's one new leaf.
func landedAt(identity, key []byte) mlswasi.GroupState {
	return mlswasi.GroupState{Members: []mlswasi.Member{{LeafIndex: 1_500, SignatureKey: key, CredentialIdentity: identity}}}
}

// I4, the join branch. A replayed external commit that removes no leaf is a join, and a managed Bot enters a text group
// through an Add's Welcome only: no shipped Bot ever made a text external join, so no honest tail holds one. The Bot
// here passes every clause an Add passes, the ACL included (a marked channel's), and is still refused. A person joining
// the same text group, and the same Bot joining a call group (the music join), replay as before.
func TestAHealCannotJoinABotToATextGroup(t *testing.T) {
	h := newDSHarness(t)
	reg, _ := h.mustRegister(t)
	ctx := context.Background()
	bot := h.managedBotAt(t, reg.GroupID, 1)
	human := h.enrolFixtureMember(t, reg.GroupID, 2, 0, 0x63)
	if human.user == bot.user {
		t.Fatal("the fixture's leaves 1 and 2 are one user's: the control needs a person who is not the Bot")
	}
	// The tree before the commit does not hold the joiner.
	nobody := map[uint32][2]id.ID{}

	_, err := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, nobody, landedAt(bot.identity, bot.key), nil)
	if !hasRule(err, "add_acl") {
		t.Fatalf("a Bot's replayed external join into a text group: got %v, want E_COMMIT_INVALID/add_acl", err)
	}
	device, err := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, nobody, landedAt(human.identity, human.key), nil)
	if err != nil || device != human.device {
		t.Fatalf("a person's replayed external join into a text group: %v, %v; want %s", device, err, human.device)
	}
	h.repo.markCall(reg.GroupID)
	device, err = ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, nobody, landedAt(bot.identity, bot.key), nil)
	if err != nil || device != bot.device {
		t.Fatalf("a Bot's replayed external join into a call group: %v, %v; want %s", device, err, bot.device)
	}
}

// ownLeafResync is a replayed external commit by the device at leaf that removes that leaf: the tree before it, and
// what it applied.
func ownLeafResync(who fixtureAccount, leaf uint32) (map[uint32][2]id.ID, []mlswasi.AppliedProposal) {
	return map[uint32][2]id.ID{leaf: {who.device, who.user}},
		[]mlswasi.AppliedProposal{{Kind: mlswasi.ProposalRemove, TargetLeaf: &leaf}}
}

// I4, the resync branch: a Bot's own-leaf resync that the live route accepted stays replayable. The live route
// (guardBotTextResync) asks the ACL and the installation's current state; the replay asks neither, since both describe
// now and the tail describes then. So the resync still replays after the channel was unmarked (the ACL refuses the Bot)
// and after the Bot was disabled (its installation admits no new leaf): refusing either would strand the heal of a
// group whose history is honest.
func TestAHealReplaysABotsOwnLeafResync(t *testing.T) {
	h := newDSHarness(t)
	reg, _ := h.mustRegister(t)
	ctx := context.Background()
	const leaf = 3
	bot := h.managedBotAt(t, reg.GroupID, leaf)
	before, applied := ownLeafResync(bot, leaf)
	replays := func(when string) {
		t.Helper()
		device, err := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, before, landedAt(bot.identity, bot.key), applied)
		if err != nil || device != bot.device {
			t.Fatalf("%s, a Bot's own-leaf resync in the tail: %v, %v; want %s", when, device, err, bot.device)
		}
	}
	replays("in a Bot channel")

	h.acl.forbid(bot.user)
	replays("after an unmark")

	disabled := bot.installation
	disabled.State, disabled.Revision = store.BotInstallationDisabled, bot.installation.Revision+1
	if err := h.repo.UpdateBotInstallation(ctx, disabled.ID, bot.installation.Revision, disabled); err != nil {
		t.Fatalf("UpdateBotInstallation: %v", err)
	}
	replays("after the Bot was disabled")
}

// M8: the replayed resync's new leaf carries the credential the Bot's installation verified, as the live route requires
// of it (checkExternalJoiner) and as every member rewrite requires of a Bot leaf. A Bot leaf under any other credential
// is refused with the joiner's rule.
func TestAHealRefusesABotResyncOnACredentialItsInstallationDidNotVerify(t *testing.T) {
	h := newDSHarness(t)
	reg, _ := h.mustRegister(t)
	ctx := context.Background()
	const leaf = 3
	bot := h.managedBotAt(t, reg.GroupID, leaf)
	before, applied := ownLeafResync(bot, leaf)
	// The same device and user under bytes the installation never verified.
	other := withCredentialKind(t, bot.identity, uint64(1))

	_, err := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, before, landedAt(other, bot.key), applied)
	if !hasRule(err, "external_joiner") {
		t.Fatalf("a Bot's replayed resync on an unverified credential: got %v, want E_COMMIT_INVALID/external_joiner", err)
	}
	device, err := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, before, landedAt(bot.identity, bot.key), applied)
	if err != nil || device != bot.device {
		t.Fatalf("the same resync on the verified credential: %v, %v; want %s", device, err, bot.device)
	}
}
