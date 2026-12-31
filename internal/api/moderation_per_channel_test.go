package api_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"sync/atomic"
	"testing"

	"github.com/fxamacker/cbor/v2"
	"github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The three moderation permissions a channel's permission grid shows, and what a channel's settings do to each (honest
// labels, Task 9):
//
//   - manage_messages acts on one message in one channel, so it is decided for that channel: a deny removes the right
//     there, an allow grants it there, and a channel the moderator cannot view gives nothing.
//   - move_members is decided for the channels a move starts and ends in, the same way.
//   - mute_members sets a flag that follows the member into every channel, so only the community-wide permission
//     grants it. A channel can only take it away: while the member sits in a voice channel the moderator can view and
//     that denies them the permission. A channel's allow grants nothing, and a channel hidden from the moderator is
//     never asked, so the answer does not tell where the member is.
//
// The owner and an administrator keep every right everywhere. Every test runs on SQLite and, when DILLA_TEST_PG names
// a server, on Postgres.

// onEachEngine runs test once per engine policyEngines offers, each over a migrated repository of its own.
func onEachEngine(t *testing.T, test func(t *testing.T, repo store.Repository)) {
	t.Helper()
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) { test(t, repo) })
	}
}

// overwrite puts ch's overwrite for a role (kind 0) or a member (kind 1).
func overwrite(t *testing.T, repo store.Repository, ch id.ID, kind uint8, target id.ID, allow, deny api.Bits) {
	t.Helper()
	if err := repo.PutOverwrite(t.Context(), store.OverwriteRow{
		ChannelID: ch, TargetKind: kind, TargetID: target, Allow: uint64(allow), Deny: uint64(deny),
	}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
}

// noOverwrite removes ch's overwrite for the role or member.
func noOverwrite(t *testing.T, repo store.Repository, ch id.ID, kind uint8, target id.ID) {
	t.Helper()
	if err := repo.DeleteOverwrite(t.Context(), ch, kind, target); err != nil {
		t.Fatalf("DeleteOverwrite: %v", err)
	}
}

// refusal is an error body's code and detail.
func refusal(t *testing.T, body []byte) (code, detail string) {
	t.Helper()
	var arr []cbor.RawMessage
	if err := cborx.Unmarshal(body, &arr); err != nil || len(arr) < 2 {
		t.Fatalf("error body %x: %v", body, err)
	}
	mustUnmarshal(t, arr[0], &code)
	mustUnmarshal(t, arr[1], &detail)
	return code, detail
}

// The refusals the three routes answer, by their detail: the tests tell a permission's refusal from the rank's.
const (
	detailNoPermission  = "missing permission"
	detailNoManage      = "manage messages permission required"
	detailRank          = "the target holds a role at or above yours"
	detailOwner         = "the owner cannot be moderated"
	detailRemovalRank   = "target is not below the moderator in the community hierarchy"
	detailNoSuchObject  = "no such object"
	codeForbidden       = "E_FORBIDDEN"
	codeNotFound        = "E_NOT_FOUND"
	overwriteOfARole    = uint8(0)
	overwriteOfAMember  = uint8(1)
	removalDomainPrefix = "dilla moderation removal v1"
)

// ---- manage_messages: POST /v1/groups/{group}/moderation/removals ----

// removalActor is an account with one device, its signing key and a live session.
type removalActor struct {
	user  store.UserRow
	dev   store.DeviceRow
	key   ed25519.PrivateKey
	token string
}

// removalFixture is a community whose @everyone may view its channels, and an author who holds no role and whose
// device sent the first message of every channel the fixture makes.
type removalFixture struct {
	h         http.Handler
	deps      api.Deps
	cid       id.ID
	everyone  id.ID
	owner     removalActor
	authorDev id.ID
	notified  *int // MessageDeleted calls
}

func newRemovalFixture(t *testing.T, repo store.Repository) *removalFixture {
	t.Helper()
	return newRemovalFixtureWired(t, repo, nil)
}

// newRemovalFixtureWired is newRemovalFixture with one more hook into the routes' dependencies.
func newRemovalFixtureWired(t *testing.T, repo store.Repository, wire func(*api.Deps)) *removalFixture {
	t.Helper()
	return newRemovalFixtureIn(t, repo, id.New(), wire)
}

// newRemovalFixtureIn is newRemovalFixtureWired for a community of a given id.
func newRemovalFixtureIn(t *testing.T, repo store.Repository, cid id.ID, wire func(*api.Deps)) *removalFixture {
	t.Helper()
	notified := new(int)
	h, deps := newTestAPIFullWithRepo(t, repo, nil, func(d *api.Deps) {
		d.MessageDeleted = func(id.ID, uint64, int64) { *notified++ }
		if wire != nil {
			wire(d)
		}
	})
	f := &removalFixture{h: h, deps: deps, cid: cid, everyone: id.New(), notified: notified}
	ctx, now := t.Context(), deps.Clock.Now().Unix()
	f.owner = f.account(t)
	if err := repo.CreateCommunity(ctx, store.CommunityRow{ID: f.cid, Owner: f.owner.user.ID, Name: "c",
		PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
		t.Fatalf("CreateCommunity: %v", err)
	}
	if err := repo.PutRole(ctx, store.RoleRow{ID: f.everyone, CommunityID: f.cid, Name: "@everyone",
		Allow: uint64(api.DefaultEveryoneAllow), Created: now}); err != nil {
		t.Fatalf("PutRole: %v", err)
	}
	f.join(t, f.owner)
	author := f.account(t)
	f.join(t, author)
	f.authorDev = author.dev.ID
	return f
}

// account is a new account that is not a member of the community yet. Its device list names its one device.
func (f *removalFixture) account(t *testing.T) removalActor {
	t.Helper()
	u, d, k, tok := seedKeyedSession(t, f.deps)
	publishList(t, f.deps, u.ID, listEntryOf(d, d.Created, nil))
	return removalActor{user: u, dev: d, key: k, token: tok}
}

func (f *removalFixture) join(t *testing.T, a removalActor) {
	t.Helper()
	if err := f.deps.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: f.cid, UserID: a.user.ID,
		Joined: f.deps.Clock.Now().Unix()}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
}

// role is a new role of the community at position with allow.
func (f *removalFixture) role(t *testing.T, name string, position uint64, allow api.Bits) id.ID {
	t.Helper()
	role := id.New()
	if err := f.deps.Repo.PutRole(t.Context(), store.RoleRow{ID: role, CommunityID: f.cid, Name: name, Position: position,
		Allow: uint64(allow), Created: f.deps.Clock.Now().Unix()}); err != nil {
		t.Fatalf("PutRole: %v", err)
	}
	return role
}

// member is a new member of the community holding role.
func (f *removalFixture) member(t *testing.T, role id.ID) removalActor {
	t.Helper()
	a := f.account(t)
	f.join(t, a)
	if err := f.deps.Repo.PutMemberRole(t.Context(), f.cid, a.user.ID, role); err != nil {
		t.Fatalf("PutMemberRole: %v", err)
	}
	return a
}

// textChannel is a new text channel of the community and its text group, holding the author's message at seq 1.
func (f *removalFixture) textChannel(t *testing.T, name string) (channel, group id.ID) {
	t.Helper()
	ctx, now := t.Context(), f.deps.Clock.Now().Unix()
	channel, group = id.New(), id.New()
	if err := f.deps.Repo.CreateChannel(ctx, store.ChannelRow{ID: channel, CommunityID: &f.cid, Kind: api.ChannelText,
		Name: name, SettingsJSON: []byte("{}"), HostPolicyVersion: 1, Created: now}); err != nil {
		t.Fatalf("CreateChannel: %v", err)
	}
	if err := f.deps.Repo.CreateGroup(ctx, store.GroupRow{GroupID: group, Binding: []byte{0x80}, Kind: api.GroupText,
		CommunityID: &f.cid, TargetID: channel, Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1,
		MediaVersion: 1, PolicyVersion: 1, Created: now}); err != nil {
		t.Fatalf("CreateGroup: %v", err)
	}
	f.message(t, group, 1, f.authorDev)
	return channel, group
}

// message stores one message of group at seq, uploaded by dev.
func (f *removalFixture) message(t *testing.T, group id.ID, seq uint64, dev id.ID) {
	t.Helper()
	if err := f.deps.Repo.PutAppMessage(t.Context(), store.AppMessageRow{GroupID: group, Seq: seq, UploaderDevice: dev,
		Blob: []byte("ciphertext"), FrankingTag: make([]byte, 32), Created: f.deps.Clock.Now().Unix(),
		FrankingKeyID: f.deps.Instance.FrankingKeyID}); err != nil {
		t.Fatalf("PutAppMessage: %v", err)
	}
}

// proofOf is a's signed removal proof of group's message seq under a new request id: the request body.
func (f *removalFixture) proofOf(t *testing.T, a removalActor, group id.ID, seq uint64) []byte {
	t.Helper()
	proof := protocol.RemovalProof{RequestID: id.New(), ActorUser: a.user.ID, ActorDevice: a.dev.ID, CommunityID: f.cid,
		GroupID: group, TargetSequence: seq, Expires: uint64(f.deps.Clock.Now().Unix() + 20)}
	unsigned, err := protocol.RemovalPreimage(proof)
	if err != nil {
		t.Fatalf("RemovalPreimage: %v", err)
	}
	body, err := cborx.Marshal([]any{unsigned[len(removalDomainPrefix):], ed25519.Sign(a.key, unsigned)})
	if err != nil {
		t.Fatalf("cborx.Marshal: %v", err)
	}
	return body
}

func removalPath(group id.ID) string { return "/v1/groups/" + group.String() + "/moderation/removals" }

// remove posts a's signed removal of group's message seq.
func (f *removalFixture) remove(t *testing.T, a removalActor, group id.ID, seq uint64) *httptest.ResponseRecorder {
	t.Helper()
	return doCBORAuth(f.h, http.MethodPost, removalPath(group), f.proofOf(t, a, group, seq), a.token)
}

// refused fails unless rec is status with the code and detail, and group's message seq is still there.
func (f *removalFixture) refused(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, code, detail string, group id.ID, seq uint64) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s = %d %x, want %d", what, rec.Code, rec.Body.Bytes(), status)
	}
	if gotCode, gotDetail := refusal(t, rec.Body.Bytes()); gotCode != code || gotDetail != detail {
		t.Fatalf("%s = %s %q, want %s %q", what, gotCode, gotDetail, code, detail)
	}
	if row, err := f.deps.Repo.GetAppMessage(t.Context(), group, seq); err != nil || row.DeletedAt != nil {
		t.Fatalf("%s: the message is %+v, %v; want it intact", what, row, err)
	}
}

// removed fails unless rec is 200 and group's message seq is a tombstone.
func (f *removalFixture) removed(t *testing.T, what string, rec *httptest.ResponseRecorder, group id.ID, seq uint64) {
	t.Helper()
	if rec.Code != http.StatusOK {
		t.Fatalf("%s = %d %x, want 200", what, rec.Code, rec.Body.Bytes())
	}
	if row, err := f.deps.Repo.GetAppMessage(t.Context(), group, seq); err != nil || row.DeletedAt == nil {
		t.Fatalf("%s: the message is %+v, %v; want a tombstone", what, row, err)
	}
}

// recorded is how many removals the community recorded: its moderation events, and the deletion notifications sent.
func (f *removalFixture) recorded(t *testing.T) (events, notified int) {
	t.Helper()
	page, err := f.deps.Repo.ListBotStructuralEvents(t.Context(), f.cid, 0, 100)
	if err != nil {
		t.Fatalf("ListBotStructuralEvents: %v", err)
	}
	return len(page.Events), *f.notified
}

func TestAChannelDenyRemovesManageMessagesThere(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		mod := f.member(t, mods)
		support, supportGroup := f.textChannel(t, "support")
		_, generalGroup := f.textChannel(t, "general")
		// The role holds manage_messages in the whole server; #support denies it to the role.
		overwrite(t, repo, support, overwriteOfARole, mods, 0, api.PermManageMessages)
		f.refused(t, "a removal where the channel denies the role manage_messages", f.remove(t, mod, supportGroup, 1),
			http.StatusForbidden, codeForbidden, detailNoManage, supportGroup, 1)
		if events, notified := f.recorded(t); events != 0 || notified != 0 {
			t.Fatalf("a refused removal recorded %d events and %d notifications", events, notified)
		}
		// A deny of the member alone does the same.
		noOverwrite(t, repo, support, overwriteOfARole, mods)
		overwrite(t, repo, support, overwriteOfAMember, mod.user.ID, 0, api.PermManageMessages)
		f.refused(t, "a removal where the channel denies the member manage_messages", f.remove(t, mod, supportGroup, 1),
			http.StatusForbidden, codeForbidden, detailNoManage, supportGroup, 1)
		// The deny is #support's: the same moderator still removes a message in #general.
		f.removed(t, "a removal in a channel with no deny", f.remove(t, mod, generalGroup, 1), generalGroup, 1)
		// Without the deny the role's permission is back in #support.
		noOverwrite(t, repo, support, overwriteOfAMember, mod.user.ID)
		f.removed(t, "a removal once the deny is gone", f.remove(t, mod, supportGroup, 1), supportGroup, 1)
	})
}

func TestAChannelAllowGrantsManageMessagesThere(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		// A role above the author's (none) without the permission: the rank passes, so a 403 is the permission's.
		helpers := f.role(t, "helpers", 5, 0)
		helper := f.member(t, helpers)
		support, supportGroup := f.textChannel(t, "support")
		_, generalGroup := f.textChannel(t, "general")
		f.refused(t, "a removal without manage_messages", f.remove(t, helper, supportGroup, 1),
			http.StatusForbidden, codeForbidden, detailNoManage, supportGroup, 1)
		// #support allows the role manage_messages.
		overwrite(t, repo, support, overwriteOfARole, helpers, api.PermManageMessages, 0)
		// The allow is #support's: it grants nothing in #general.
		f.refused(t, "a removal in a channel the allow does not name", f.remove(t, helper, generalGroup, 1),
			http.StatusForbidden, codeForbidden, detailNoManage, generalGroup, 1)
		f.removed(t, "a removal where the channel allows the role manage_messages", f.remove(t, helper, supportGroup, 1),
			supportGroup, 1)
		// Nothing else about the action changed: one moderation event of the removal, one notification.
		page, err := repo.ListBotStructuralEvents(t.Context(), f.cid, 0, 100)
		if err != nil || len(page.Events) != 1 || page.Events[0].Kind != protocol.EventModeration ||
			len(page.Events[0].Data) != 9 || page.Events[0].Data[7] != uint64(4) {
			t.Fatalf("the removal's events = %+v, %v; want one moderation event of action 4", page, err)
		}
		if *f.notified != 1 {
			t.Fatalf("the removal sent %d notifications, want 1", *f.notified)
		}
		// An allow of the member alone grants it too.
		lone := f.member(t, helpers)
		bugs, bugsGroup := f.textChannel(t, "bugs")
		overwrite(t, repo, bugs, overwriteOfAMember, lone.user.ID, api.PermManageMessages, 0)
		f.removed(t, "a removal where the channel allows the member manage_messages", f.remove(t, lone, bugsGroup, 1),
			bugsGroup, 1)
	})
}

// The coordinator's ruling on the Task 2 security review: a moderation action in a channel needs the moderator to see
// that channel. Before it the route asked for server membership, the server-wide permission and the rank only.
func TestAModeratorCannotRemoveAMessageInAChannelTheyCannotView(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		mod := f.member(t, mods)
		staffRole := f.role(t, "staff", 6, 0)
		staff, staffGroup := f.textChannel(t, "staff")
		// #staff is private: @everyone is denied the view and the staff role is given it. The moderator is not staff.
		overwrite(t, repo, staff, overwriteOfARole, f.everyone, 0, api.PermViewChannel)
		overwrite(t, repo, staff, overwriteOfARole, staffRole, api.PermViewChannel, 0)
		f.refused(t, "a removal in a channel the moderator cannot view", f.remove(t, mod, staffGroup, 1),
			http.StatusNotFound, codeNotFound, detailNoSuchObject, staffGroup, 1)
		if events, notified := f.recorded(t); events != 0 || notified != 0 {
			t.Fatalf("a refused removal recorded %d events and %d notifications", events, notified)
		}
		if page, err := repo.ListModerationRemovals(t.Context(), staffGroup, 0, 10); err != nil || len(page.Rows) != 0 {
			t.Fatalf("a refused removal stored %+v, %v", page, err)
		}
		// Even an allow of manage_messages there gives nothing to someone who cannot view the channel.
		overwrite(t, repo, staff, overwriteOfAMember, mod.user.ID, api.PermManageMessages, 0)
		f.refused(t, "a removal by an allow in a channel the moderator cannot view", f.remove(t, mod, staffGroup, 1),
			http.StatusNotFound, codeNotFound, detailNoSuchObject, staffGroup, 1)
		// A moderator who can view it removes the message.
		noOverwrite(t, repo, staff, overwriteOfAMember, mod.user.ID)
		if err := repo.PutMemberRole(t.Context(), f.cid, mod.user.ID, staffRole); err != nil {
			t.Fatalf("PutMemberRole: %v", err)
		}
		f.removed(t, "a removal once the moderator can view the channel", f.remove(t, mod, staffGroup, 1), staffGroup, 1)
	})
}

// The answer for a group whose channel the caller cannot view is the answer for a group that does not exist, byte for
// byte, whatever else is wrong with the request: the route is no way to learn that a private channel's group exists.
func TestRemovalInAnUnviewableChannelAnswersAsIfItDidNotExist(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		staff, staffGroup := f.textChannel(t, "staff")
		overwrite(t, repo, staff, overwriteOfARole, f.everyone, 0, api.PermViewChannel)
		_, openGroup := f.textChannel(t, "general")
		outsider := f.account(t) // not a member of the community
		unknown := id.New()

		post := func(group id.ID, query string, body []byte, a removalActor) *httptest.ResponseRecorder {
			return doCBORAuth(f.h, http.MethodPost, removalPath(group)+query, body, a.token)
		}
		same := func(what string, got, want *httptest.ResponseRecorder) {
			t.Helper()
			if got.Code != want.Code || !bytes.Equal(got.Body.Bytes(), want.Body.Bytes()) {
				t.Fatalf("%s = %d %x, want the unknown group's %d %x", what, got.Code, got.Body.Bytes(), want.Code, want.Body.Bytes())
			}
		}
		// What an unknown group answers a well-formed, well-signed request.
		missing := post(unknown, "", f.proofOf(t, mod, unknown, 1), mod)
		if code, detail := refusal(t, missing.Body.Bytes()); missing.Code != http.StatusNotFound || code != codeNotFound || detail != detailNoSuchObject {
			t.Fatalf("an unknown group = %d %s %q, want 404 %s %q", missing.Code, code, detail, codeNotFound, detailNoSuchObject)
		}
		same("a valid removal in a channel the moderator cannot view", post(staffGroup, "", f.proofOf(t, mod, staffGroup, 1), mod), missing)
		same("a receipt lookup there", post(staffGroup, "?receipt_only=1", f.proofOf(t, mod, staffGroup, 1), mod), missing)
		// Each of these is told apart from an unknown group once the caller may see the channel (the checks below), so
		// none of them may run for a caller who may not: a proof of another group, a signature that does not verify
		// and a message that is not there.
		same("a proof of another group there", post(staffGroup, "", f.proofOf(t, mod, openGroup, 1), mod), missing)
		same("a bad signature there", post(staffGroup, "", badSignatureOf(f.proofOf(t, mod, staffGroup, 1)), mod), missing)
		same("a message that does not exist there", post(staffGroup, "", f.proofOf(t, mod, staffGroup, 99), mod), missing)
		// Someone who is not a member of the server sees no channel of it.
		same("a valid removal by a non-member", post(openGroup, "", f.proofOf(t, outsider, openGroup, 1), outsider), missing)
		same("a bad signature by a non-member", post(openGroup, "", badSignatureOf(f.proofOf(t, outsider, openGroup, 1)), outsider), missing)
		// The same requests in a channel the moderator may view are answered for what they are.
		if rec := post(openGroup, "", f.proofOf(t, mod, staffGroup, 1), mod); rec.Code != http.StatusForbidden {
			t.Fatalf("a proof of another group in a viewable channel = %d %x, want 403", rec.Code, rec.Body.Bytes())
		}
		if rec := post(openGroup, "", badSignatureOf(f.proofOf(t, mod, openGroup, 1)), mod); rec.Code != http.StatusUnauthorized {
			t.Fatalf("a bad signature in a viewable channel = %d %x, want 401", rec.Code, rec.Body.Bytes())
		}
		// Nothing was removed or recorded by any of it.
		for _, group := range []id.ID{staffGroup, openGroup} {
			if row, err := repo.GetAppMessage(t.Context(), group, 1); err != nil || row.DeletedAt != nil {
				t.Fatalf("the message is %+v, %v; want it intact", row, err)
			}
		}
		if events, notified := f.recorded(t); events != 0 || notified != 0 {
			t.Fatalf("the refused removals recorded %d events and %d notifications", events, notified)
		}
	})
}

// An exact replay is no exception to the view requirement (protocol/07, protocol/10): the receipt of an accepted
// removal is handed back only to an actor who still sees the channel. Once the view is gone, the same bytes get the
// unknown group's answer, with and without receipt_only, so a moderator shut out of a channel cannot use a proof
// they kept to learn that its group is still there. The removal itself stands.
func TestAReplayAfterTheActorLostTheViewAnswersAsAnUnknownGroup(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		support, group := f.textChannel(t, "support")
		unknown := id.New()
		post := func(g id.ID, query string, body []byte) *httptest.ResponseRecorder {
			return doCBORAuth(f.h, http.MethodPost, removalPath(g)+query, body, mod.token)
		}
		queries := []string{"", "?receipt_only=1"}
		body := f.proofOf(t, mod, group, 1)
		first := post(group, "", body)
		f.removed(t, "the removal", first, group, 1)
		// While the moderator sees the channel, the same bytes return the first receipt.
		for _, query := range queries {
			if again := post(group, query, body); again.Code != http.StatusOK || !bytes.Equal(again.Body.Bytes(), first.Body.Bytes()) {
				t.Fatalf("an exact replay%s by an actor who sees the channel = %d %x, want the receipt 200 %x",
					query, again.Code, again.Body.Bytes(), first.Body.Bytes())
			}
		}
		// The channel is taken from the moderator.
		overwrite(t, repo, support, overwriteOfAMember, mod.user.ID, 0, api.PermViewChannel)
		for _, query := range queries {
			missing := post(unknown, query, f.proofOf(t, mod, unknown, 1))
			if code, detail := refusal(t, missing.Body.Bytes()); missing.Code != http.StatusNotFound || code != codeNotFound || detail != detailNoSuchObject {
				t.Fatalf("an unknown group%s = %d %s %q, want 404 %s %q", query, missing.Code, code, detail, codeNotFound, detailNoSuchObject)
			}
			got := post(group, query, body)
			if got.Code != missing.Code || !bytes.Equal(got.Body.Bytes(), missing.Body.Bytes()) {
				t.Fatalf("an exact replay%s after the actor lost the view = %d %x, want the unknown group's %d %x",
					query, got.Code, got.Body.Bytes(), missing.Code, missing.Body.Bytes())
			}
			for _, header := range []string{"Content-Type", "Cache-Control"} {
				if g, w := got.Header().Get(header), missing.Header().Get(header); g != w {
					t.Fatalf("an exact replay%s after the actor lost the view has %s %q, want the unknown group's %q", query, header, g, w)
				}
			}
		}
		// The removal stands, recorded once: the tombstone, its row, one event and one notification.
		if row, err := repo.GetAppMessage(t.Context(), group, 1); err != nil || row.DeletedAt == nil {
			t.Fatalf("after the refused replays the message is %+v, %v; want the tombstone kept", row, err)
		}
		if page, err := repo.ListModerationRemovals(t.Context(), group, 0, 10); err != nil || len(page.Rows) != 1 {
			t.Fatalf("after the refused replays the group's removals are %+v, %v; want the one accepted", page, err)
		}
		if events, notified := f.recorded(t); events != 1 || notified != 1 {
			t.Fatalf("the removal and its replays recorded %d events and %d notifications, want 1 and 1", events, notified)
		}
		// The receipt was withheld, not lost: with the view back the same bytes return it again.
		noOverwrite(t, repo, support, overwriteOfAMember, mod.user.ID)
		if again := post(group, "", body); again.Code != http.StatusOK || !bytes.Equal(again.Body.Bytes(), first.Body.Bytes()) {
			t.Fatalf("an exact replay once the view is back = %d %x, want the receipt 200 %x", again.Code, again.Body.Bytes(), first.Body.Bytes())
		}
	})
}

// The feed beside the removal route keeps the same silence. A community text group the caller's device holds no leaf
// in, a private channel's included, answers as an unknown group does: to an account that is not a member of the
// community and to a member alike.
func TestTheRemovalsFeedAnswersATextGroupTheCallerIsNotInAsAnUnknownGroup(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		staff, staffGroup := f.textChannel(t, "staff")
		overwrite(t, repo, staff, overwriteOfARole, f.everyone, 0, api.PermViewChannel)
		_, openGroup := f.textChannel(t, "general")
		member := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		outsider := f.account(t) // not a member of the community
		feed := func(group id.ID, a removalActor) *httptest.ResponseRecorder {
			return doCBORAuth(f.h, http.MethodGet, removalPath(group), nil, a.token)
		}
		for _, caller := range []struct {
			what string
			a    removalActor
		}{{"an account that is not a member", outsider}, {"a member whose device holds no leaf", member}} {
			missing := feed(id.New(), caller.a)
			if code, detail := refusal(t, missing.Body.Bytes()); missing.Code != http.StatusNotFound || code != codeNotFound || detail != detailNoSuchObject {
				t.Fatalf("the feed of an unknown group, to %s = %d %s %q, want 404 %s %q", caller.what, missing.Code, code, detail, codeNotFound, detailNoSuchObject)
			}
			for _, group := range []struct {
				what string
				id   id.ID
			}{{"a private channel's text group", staffGroup}, {"an open channel's text group", openGroup}} {
				got := feed(group.id, caller.a)
				if got.Code != missing.Code || !bytes.Equal(got.Body.Bytes(), missing.Body.Bytes()) {
					t.Fatalf("the feed of %s, to %s = %d %x, want the unknown group's %d %x",
						group.what, caller.what, got.Code, got.Body.Bytes(), missing.Code, missing.Body.Bytes())
				}
				for _, header := range []string{"Content-Type", "Cache-Control"} {
					if g, w := got.Header().Get(header), missing.Header().Get(header); g != w {
						t.Fatalf("the feed of %s, to %s has %s %q, want the unknown group's %q", group.what, caller.what, header, g, w)
					}
				}
			}
		}
		// A device that holds a leaf in the group reads its feed.
		if err := repo.ReplaceMembers(t.Context(), openGroup, 0, []store.MemberRow{{GroupID: openGroup, UserID: member.user.ID,
			DeviceID: member.dev.ID, SignatureKey: member.dev.DSKPub}}); err != nil {
			t.Fatalf("ReplaceMembers: %v", err)
		}
		if got := feed(openGroup, member); got.Code != http.StatusOK {
			t.Fatalf("the feed of a group the caller's device is in = %d %x, want 200", got.Code, got.Body.Bytes())
		}
	})
}

// badSignatureOf is a removal request body with one bit of its signature flipped (the body's last byte).
func badSignatureOf(body []byte) []byte {
	out := bytes.Clone(body)
	out[len(out)-1] ^= 1
	return out
}

// ---- mute_members: PUT /v1/communities/{id}/voice-moderation/{user_id} ----

// newVoiceEnv is moveEnv on repo: the owner's call in "voice" (m.ch) with the member's device in its room, a second
// voice channel "stage" (m.to) with no call, and a moderator (m.mod) whose role at position 10 holds move_members.
func newVoiceEnv(t *testing.T, repo store.Repository) *moveEnv {
	t.Helper()
	return newMoveEnvOn(t, newEnvOn(t, repo), 0)
}

// present sets who the SFU lists in room, by device.
func (m *moveEnv) present(room string, devs ...id.ID) {
	parts := make([]*livekit.ParticipantInfo, 0, len(devs))
	for _, dev := range devs {
		parts = append(parts, &livekit.ParticipantInfo{Identity: dev.String()})
	}
	m.stub.setPresent(room, parts...)
}

// callIn starts the owner's call in the voice channel ch and returns its room.
func (m *moveEnv) callIn(t *testing.T, ch id.ID) string {
	t.Helper()
	group := seedCallGroup(t, m.e, ch, m.cid, callGroupEpoch)
	seedLeaf(t, m.e, group, deviceOf(t, m.e, m.ownerTok), 3, nil)
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", m.ownerTok, []any{}); status != http.StatusCreated {
		t.Fatalf("owner start = %d %s", status, m.e.ErrCode(body))
	}
	return m.stub.lastMint().Room
}

// moderator is a new member holding a new role at position with allow.
func (m *moveEnv) moderator(t *testing.T, name string, position uint64, allow api.Bits) (user id.ID, tok string, role id.ID) {
	t.Helper()
	user, tok = m.e.NewUser(name)
	joinCommunity(t, m.e, m.cid, tok)
	role = createRole(t, m.e, m.cid, m.ownerTok, name+"s", position, allow)
	grant(t, m.e, m.cid, m.ownerTok, user, role, http.StatusNoContent)
	return user, tok, role
}

// muteRefused fails unless a PUT [muted, deafened] on target as tok is 403 with detail.
func (m *moveEnv) muteRefused(t *testing.T, what string, target id.ID, tok string, muted, deafened uint64, detail string) {
	t.Helper()
	status, body := putVoiceMod(m.e, m.cid, target, tok, muted, deafened)
	if status != http.StatusForbidden {
		t.Fatalf("%s = %d %x, want 403", what, status, body)
	}
	if code, got := refusal(t, body); code != codeForbidden || got != detail {
		t.Fatalf("%s = %s %q, want %s %q", what, code, got, codeForbidden, detail)
	}
}

// muted fails unless a PUT [muted, deafened] on target as tok is 204.
func (m *moveEnv) muted(t *testing.T, what string, target id.ID, tok string, muted, deafened uint64) {
	t.Helper()
	if status, body := putVoiceMod(m.e, m.cid, target, tok, muted, deafened); status != http.StatusNoContent {
		t.Fatalf("%s = %d %s, want 204", what, status, m.e.ErrCode(body))
	}
}

// flagsOf is the voice moderation list as the owner reads it: each listed member's flags.
func (m *moveEnv) flagsOf(t *testing.T) map[id.ID]uint64 {
	t.Helper()
	status, list := listVoiceMod(t, m.e, m.cid, m.ownerTok)
	if status != http.StatusOK {
		t.Fatalf("the voice moderation list = %d", status)
	}
	out := map[id.ID]uint64{}
	for _, entry := range list {
		out[entry.UserID] = entry.Flags
	}
	return out
}

func TestAChannelDenyRemovesMuteMembersThere(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		m := newVoiceEnv(t, repo)
		// The moderator's second role holds mute_members in the whole server.
		muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
		grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
		// The member sits in "voice". That channel denies the role mute_members.
		overwrite(t, repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
		m.muteRefused(t, "a mute where the member's channel denies the role mute_members", m.member, m.modTok, 1, 0, detailNoPermission)
		m.muteRefused(t, "a deafen there", m.member, m.modTok, 0, 1, detailNoPermission)
		m.nothingRemoved(t, "a refused mute")
		if flags := m.flagsOf(t); len(flags) != 0 {
			t.Fatalf("a refused mute stored %v", flags)
		}
		// A deny of the member alone does the same.
		noOverwrite(t, repo, m.ch, overwriteOfARole, muters)
		overwrite(t, repo, m.ch, overwriteOfAMember, m.mod, 0, api.PermMuteMembers)
		m.muteRefused(t, "a mute where the member's channel denies the moderator mute_members", m.member, m.modTok, 1, 0, detailNoPermission)
		// A deny in a channel the member is not in changes nothing.
		noOverwrite(t, repo, m.ch, overwriteOfAMember, m.mod)
		overwrite(t, repo, m.to, overwriteOfARole, muters, 0, api.PermMuteMembers)
		m.muted(t, "a mute where only another channel denies it", m.member, m.modTok, 1, 0)
		// The deny in the member's channel refuses the undo as well.
		overwrite(t, repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
		m.muteRefused(t, "an unmute where the member's channel denies the role mute_members", m.member, m.modTok, 0, 0, detailNoPermission)
		if flags := m.flagsOf(t); flags[m.member] != 1 {
			t.Fatalf("after a refused unmute the flags are %v, want the mute kept", flags)
		}
		// A member in two calls: one channel's deny is enough.
		noOverwrite(t, repo, m.ch, overwriteOfARole, muters)
		stage := m.callIn(t, m.to)
		m.present(stage, m.memberDev)
		m.muteRefused(t, "an unmute of a member who is also in a channel that denies it", m.member, m.modTok, 0, 0, detailNoPermission)
		// Out of every call no channel decides: the role's server-wide permission does, as before.
		overwrite(t, repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
		m.present(stage)
		m.present(m.room, deviceOf(t, m.e, m.ownerTok))
		m.muted(t, "an unmute of a member in no call", m.member, m.modTok, 0, 0)
	})
}

// A server mute follows the member into every channel, so a channel-scoped right must not set one: only the
// community-wide permission does, as before this task.
func TestAChannelAllowDoesNotGrantMuteMembers(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		m := newVoiceEnv(t, repo)
		// The moderator's role (position 10) is above the member's (none) and holds no mute_members: the rank passes,
		// so a 403 is the permission's.
		m.muteRefused(t, "a mute without mute_members", m.member, m.modTok, 1, 0, detailNoPermission)
		// "voice", where the member sits, allows the moderator mute_members, and then their role too.
		overwrite(t, repo, m.ch, overwriteOfAMember, m.mod, api.PermMuteMembers, 0)
		m.muteRefused(t, "a mute by a channel's allow of the moderator", m.member, m.modTok, 1, 0, detailNoPermission)
		m.muteRefused(t, "a deafen by a channel's allow of the moderator", m.member, m.modTok, 0, 1, detailNoPermission)
		overwrite(t, repo, m.ch, overwriteOfARole, m.modsRole, api.PermMuteMembers, 0)
		m.muteRefused(t, "a mute by a channel's allow of the moderator's role", m.member, m.modTok, 1, 0, detailNoPermission)
		m.nothingRemoved(t, "a refused mute")
		if flags := m.flagsOf(t); len(flags) != 0 {
			t.Fatalf("a refused mute stored %v", flags)
		}
		// The allow does not lift a flag either.
		m.muted(t, "the owner's mute", m.member, m.ownerTok, 1, 0)
		m.muteRefused(t, "an unmute by a channel's allow", m.member, m.modTok, 0, 0, detailNoPermission)
		m.muted(t, "the owner's unmute", m.member, m.ownerTok, 0, 0)
		noOverwrite(t, repo, m.ch, overwriteOfAMember, m.mod)
		noOverwrite(t, repo, m.ch, overwriteOfARole, m.modsRole)
		// The community-wide permission, from a role, grants it.
		muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
		grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
		before := m.feed.n.Load()
		m.muted(t, "a mute with mute_members from a role", m.member, m.modTok, 1, 0)
		// Nothing else about the action changed: the stored flag, one event that names no channel, one audit row
		// detailed with the community, the Bot's feed told once, and the member's grant without the microphone.
		if flags := m.flagsOf(t); len(flags) != 1 || flags[m.member] != 1 {
			t.Fatalf("flags after the mute = %v, want the member muted", flags)
		}
		events, err := repo.ListVoiceModerationEvents(t.Context(), m.cid, 0, 0, 100)
		if err != nil || len(events) != 3 || events[2].Action != api.VoiceModMute || events[2].Actor != m.mod ||
			events[2].Target != m.member || events[2].ChannelID != (id.ID{}) || events[2].ToChannelID != nil {
			t.Fatalf("events = %+v, %v; want the owner's two and one mute by the moderator that names no channel", events, err)
		}
		audit := voiceAudit(t, m.e)
		mine := slices.DeleteFunc(slices.Clone(audit), func(a store.AuditRow) bool { return a.Actor == nil || *a.Actor != m.mod })
		if len(audit) != 3 || len(mine) != 1 || mine[0].Action != "voice.mute" || mine[0].Target != m.member.String() ||
			mine[0].Detail != m.cid.String() {
			t.Fatalf("audit = %+v, want the owner's two and one voice.mute by the moderator detailed with the community", audit)
		}
		if got := m.feed.n.Load() - before; got != 1 {
			t.Fatalf("the feed was told %d times by the mute, want 1", got)
		}
		m.calls.ProcessQueueForTest(t.Context())
		if p := m.memberPerm(t); hasMic(p) {
			t.Fatalf("the muted member's grant = %v, want no microphone", p)
		}
		// Where a channel denies the role, an allow of the member there undoes that deny and no more: the resolver
		// applies the member's overwrite after the roles', and the right is still the community-wide one.
		overwrite(t, repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
		m.muteRefused(t, "an unmute where the channel denies the role", m.member, m.modTok, 0, 0, detailNoPermission)
		overwrite(t, repo, m.ch, overwriteOfAMember, m.mod, api.PermMuteMembers, 0)
		m.muted(t, "an unmute where the channel denies the role and allows the member", m.member, m.modTok, 0, 0)
	})
}

// muteProbe is one caller's request about the member, and what it leaves behind is undone by the owner.
type muteProbe struct {
	what            string
	tok             string
	muted, deafened uint64
}

// No presence oracle: the answer to a mute never depends on whether the member sits in a channel hidden from the
// caller. A hidden channel is not asked at all, whatever its overwrites say, so the same caller gets the same status
// and body with the member in one and with the member in no call.
func TestAMuteAnswerDoesNotRevealPresenceInAChannelTheCallerCannotView(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		m := newVoiceEnv(t, repo)
		// A moderator with the community-wide permission, a peer of theirs (the rank refuses), and a member without it.
		muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
		grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
		_, plainTok, _ := m.moderator(t, "plain", 12, 0)
		// "voice" is private to the member, so nobody else but the owner can view it. Inside it the overwrites say
		// everything a hidden channel could: a deny of mute_members for the moderator's role, an allow for the member
		// without the permission.
		everyone := everyoneRoleOf(t, m.e, m.cid)
		overwrite(t, repo, m.ch, overwriteOfARole, everyone, 0, api.PermViewChannel)
		overwrite(t, repo, m.ch, overwriteOfAMember, m.member, api.PermViewChannel, 0)
		overwrite(t, repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
		ownerDev := deviceOf(t, m.e, m.ownerTok)
		hidden := func() { m.present(m.room, ownerDev, m.memberDev) }
		nowhere := func() { m.present(m.room, ownerDev) }
		reset := func() {
			t.Helper()
			m.muted(t, "the owner's reset", m.member, m.ownerTok, 0, 0)
		}
		for _, probe := range []muteProbe{
			{"a mute by a moderator with the permission", m.modTok, 1, 0},
			{"a deafen by a moderator with the permission", m.modTok, 0, 1},
			{"an unmute by a moderator with the permission", m.modTok, 0, 0},
			{"a mute by a member without the permission", plainTok, 1, 0},
			{"a mute by the member of themself", m.memberTok, 1, 0},
		} {
			hidden()
			inStatus, inBody := putVoiceMod(m.e, m.cid, m.member, probe.tok, probe.muted, probe.deafened)
			reset()
			nowhere()
			outStatus, outBody := putVoiceMod(m.e, m.cid, m.member, probe.tok, probe.muted, probe.deafened)
			reset()
			if inStatus != outStatus || !bytes.Equal(inBody, outBody) {
				t.Fatalf("%s = %d %x with the member in a hidden channel and %d %x with the member in no call; want the same answer",
					probe.what, inStatus, inBody, outStatus, outBody)
			}
		}
		// The permission still works there: the moderator's mute of a member in a channel hidden from them lands, as it
		// did before this task. Refusing it would be the oracle.
		hidden()
		m.muted(t, "a mute of a member in a channel hidden from the moderator", m.member, m.modTok, 1, 0)
		// An allow in the hidden channel grants the member without the permission nothing.
		overwrite(t, repo, m.ch, overwriteOfAMember, userOf(t, m.e, plainTok), api.PermMuteMembers, 0)
		m.muteRefused(t, "an unmute by an allow in a hidden channel", m.member, plainTok, 0, 0, detailNoPermission)
	})
}

// The SFU is asked where the member is only for a channel that denies the caller: an ordinary mute needs no listing,
// and when a deny does depend on it, a room that cannot be listed changes nothing rather than deciding on a guess.
func TestAMuteWhoseCallCannotBeListedChangesNothing(t *testing.T) {
	m := newMoveEnv(t, 0)
	muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
	grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
	m.listFails(errors.New("stub SFU: the room cannot be listed"))
	// No channel denies the moderator: nothing is listed, so the failing SFU does not matter.
	m.muted(t, "a mute no channel denies, while no room can be listed", m.member, m.modTok, 1, 0)
	m.muted(t, "the unmute", m.member, m.modTok, 0, 0)
	audited := len(voiceAudit(t, m.e))
	// "voice" denies the moderator: whether the member is there decides, and it cannot be read.
	overwrite(t, m.e.Repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
	// The SFU is a dependency that is down for a moment, not a fault of the request: 503 with a retry delay.
	m.unlisted(t, "a mute a channel may deny, while its room cannot be listed", func() (int, []byte) {
		return putVoiceMod(m.e, m.cid, m.member, m.modTok, 1, 0)
	})
	// Where the member is gets read last. A request the body, the permission or the rank refuses is answered
	// for that, and never reaches the room that cannot be listed.
	if status, body := putVoiceMod(m.e, m.cid, m.member, m.modTok, 2, 0); status != http.StatusBadRequest {
		t.Fatalf("a flag of 2 = %d %x, want 400", status, body)
	}
	peer, peerTok := m.e.NewUser("peer")
	joinCommunity(t, m.e, m.cid, peerTok)
	grant(t, m.e, m.cid, m.ownerTok, peer, muters, http.StatusNoContent)
	m.muteRefused(t, "a mute of a member with the same role", peer, m.modTok, 1, 0, detailRank)
	_, plainTok, _ := m.moderator(t, "plain", 12, 0)
	m.muteRefused(t, "a mute without the permission", m.member, plainTok, 1, 0, detailNoPermission)
	if got := len(voiceAudit(t, m.e)); got != audited {
		t.Fatalf("a mute that could not be decided audited %d more rows", got-audited)
	}
	if flags := m.flagsOf(t); len(flags) != 0 {
		t.Fatalf("a mute that could not be decided stored %v", flags)
	}
	// The retry, once the room can be listed, gets the channel's answer: the member is there, so the deny refuses.
	m.listFails(nil)
	m.muteRefused(t, "the same mute once the room can be listed", m.member, m.modTok, 1, 0, detailNoPermission)
}

// unlisted fails unless act answers 503 E_UNAVAILABLE with a retry delay: what a mute or a move answers while the SFU
// cannot list the room it has to read.
func (m *moveEnv) unlisted(t *testing.T, what string, act func() (int, []byte)) {
	t.Helper()
	status, body := act()
	if status != http.StatusServiceUnavailable || m.e.ErrCode(body) != "E_UNAVAILABLE" || retryAfterOf(t, body) == 0 {
		t.Fatalf("%s = %d %x, want 503 E_UNAVAILABLE with retry_after_ms", what, status, body)
	}
}

// listFails makes every listing of a room by the stub SFU fail with err (nil: list again).
func (m *moveEnv) listFails(err error) {
	m.stub.mu.Lock()
	defer m.stub.mu.Unlock()
	m.stub.listFail = err
}

// A channel hidden from the caller is never asked, so its room is never listed (protocol/09 "A channel's deny"). With
// an SFU that can list no room, a mute of a member who sits in a hidden channel that denies the caller lands all the
// same, and the SFU was not asked about any room. Listing that room would be an oracle by itself, whatever was done
// with the answer: a round trip to the SFU, and a failure, that depend on a hidden channel's call.
func TestAMuteNeverListsTheRoomOfAChannelHiddenFromTheCaller(t *testing.T) {
	m := newMoveEnv(t, 0)
	muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
	grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
	// "voice" holds the member (newMoveEnv), is private to the member and denies the moderator's role.
	everyone := everyoneRoleOf(t, m.e, m.cid)
	overwrite(t, m.e.Repo, m.ch, overwriteOfARole, everyone, 0, api.PermViewChannel)
	overwrite(t, m.e.Repo, m.ch, overwriteOfAMember, m.member, api.PermViewChannel, 0)
	overwrite(t, m.e.Repo, m.ch, overwriteOfARole, muters, 0, api.PermMuteMembers)
	m.listFails(errors.New("stub SFU: the room cannot be listed"))
	before := len(m.stub.listedRooms())
	m.muted(t, "a mute of a member in a hidden channel, while no room can be listed", m.member, m.modTok, 1, 0)
	m.muted(t, "the deafen there", m.member, m.modTok, 1, 1)
	m.muted(t, "the undo there", m.member, m.modTok, 0, 0)
	if listed := m.stub.listedRooms()[before:]; len(listed) != 0 {
		t.Fatalf("a mute of a member in a channel hidden from the moderator listed %d rooms, want none", len(listed))
	}
	// The same channel is asked once the moderator can view it: it denies them, so whether the member is there
	// decides, and that cannot be read. This is what tells the mutes above passed for the view, not for the setup.
	overwrite(t, m.e.Repo, m.ch, overwriteOfAMember, m.mod, api.PermViewChannel, 0)
	m.unlisted(t, "a mute once the moderator views the denying channel, while its room cannot be listed", func() (int, []byte) {
		return putVoiceMod(m.e, m.cid, m.member, m.modTok, 1, 0)
	})
	if listed := m.stub.listedRooms()[before:]; len(listed) != 1 || listed[0] != m.room {
		t.Fatalf("a mute a viewable channel may deny listed %d rooms, want the channel's one", len(listed))
	}
	if flags := m.flagsOf(t); len(flags) != 0 {
		t.Fatalf("after the undo and a mute that could not be decided the flags are %v, want none", flags)
	}
}

// ---- move_members: POST /v1/channels/{id}/voice/{user_id}/move and /disconnect ----

// The move routes already answered a channel the caller cannot view as they answer an unknown one (voiceModChannel);
// this pins it for the source and for a move's destination.
func TestMoveInAnUnviewableChannelAnswersAsIfItDidNotExist(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		m := newVoiceEnv(t, repo)
		everyone := everyoneRoleOf(t, m.e, m.cid)
		unknown := id.New()
		moveFrom := func(from, to id.ID) (int, []byte) {
			return m.e.Do(http.MethodPost, "/v1/channels/"+from.String()+"/voice/"+m.member.String()+"/move", m.modTok, []any{to[:]})
		}
		disconnectFrom := func(from id.ID) (int, []byte) {
			return m.e.Do(http.MethodPost, "/v1/channels/"+from.String()+"/voice/"+m.member.String()+"/disconnect", m.modTok, []any{})
		}
		wantStatus, want := moveFrom(m.ch, unknown)
		if code, detail := refusal(t, want); wantStatus != http.StatusNotFound || code != codeNotFound || detail != detailNoSuchObject {
			t.Fatalf("a move into an unknown channel = %d %s %q, want 404 %s %q", wantStatus, code, detail, codeNotFound, detailNoSuchObject)
		}
		same := func(what string, status int, body []byte) {
			t.Helper()
			if status != wantStatus || !bytes.Equal(body, want) {
				t.Fatalf("%s = %d %x, want the unknown channel's %d %x", what, status, body, wantStatus, want)
			}
		}
		// The destination is private to the member; the moderator holds move_members in the whole server.
		overwrite(t, repo, m.to, overwriteOfARole, everyone, 0, api.PermViewChannel)
		overwrite(t, repo, m.to, overwriteOfAMember, m.member, api.PermViewChannel, 0)
		status, body := moveFrom(m.ch, m.to)
		same("a move into a channel the moderator cannot view", status, body)
		// The source is private to the member.
		noOverwrite(t, repo, m.to, overwriteOfARole, everyone)
		overwrite(t, repo, m.ch, overwriteOfARole, everyone, 0, api.PermViewChannel)
		overwrite(t, repo, m.ch, overwriteOfAMember, m.member, api.PermViewChannel, 0)
		status, body = moveFrom(m.ch, m.to)
		same("a move out of a channel the moderator cannot view", status, body)
		status, body = disconnectFrom(m.ch)
		same("a disconnect in a channel the moderator cannot view", status, body)
		status, body = disconnectFrom(unknown)
		same("a disconnect in an unknown channel", status, body)
		m.nothingRemoved(t, "a refused move")
	})
}

// A move and a disconnect read the room's list to know which devices to cut. While the SFU cannot give it they answer
// as the mute does, 503 with a retry delay, and cut and record nothing; the same request lands once the room can be
// listed.
func TestAMoveWhoseCallCannotBeListedIsUnavailable(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.listFails(errors.New("stub SFU: the room cannot be listed"))
	m.unlisted(t, "a move while the call's room cannot be listed", func() (int, []byte) { return m.move(m.member, m.to, m.modTok) })
	m.unlisted(t, "a disconnect while the call's room cannot be listed", func() (int, []byte) { return m.disconnect(m.member, m.modTok) })
	m.nothingRemoved(t, "a move whose call could not be listed")
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 0 || to != nil {
		t.Fatalf("after a move whose call could not be listed = pending %d moved_to %v, want 0 and null", pending, to)
	}
	// A request the path, the channel or the rank refuses is still answered for that.
	if status, body := m.move(m.member, id.New(), m.modTok); status != http.StatusNotFound {
		t.Fatalf("a move into an unknown channel = %d %x, want 404", status, body)
	}
	if status, body := m.disconnect(userOf(t, m.e, m.ownerTok), m.modTok); status != http.StatusForbidden {
		t.Fatalf("a disconnect of the owner = %d %x, want 403", status, body)
	}
	m.listFails(nil)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("the same move once the room can be listed = %d %s, want 204", status, m.e.ErrCode(body))
	}
}

// ---- the rank rule and the administrator, for all three ----

// A right a channel grants is still bound by the role order: its holder acts only on members whose highest role is
// below their own, never on the owner and never on themself.
func TestTheRoleOrderRuleStillHoldsPerChannel(t *testing.T) {
	t.Run("manage messages", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			f := newRemovalFixture(t, repo)
			helpers := f.role(t, "helpers", 5, 0)
			helper, peer := f.member(t, helpers), f.member(t, helpers)
			senior := f.member(t, f.role(t, "seniors", 6, 0))
			support, group := f.textChannel(t, "support")
			overwrite(t, repo, support, overwriteOfARole, helpers, api.PermManageMessages, 0)
			f.message(t, group, 2, peer.dev.ID)
			f.message(t, group, 3, senior.dev.ID)
			f.message(t, group, 4, f.owner.dev.ID)
			f.message(t, group, 5, helper.dev.ID)
			for _, c := range []struct {
				what string
				seq  uint64
			}{{"a member with the same role", 2}, {"a member with a higher role", 3}, {"the owner", 4}, {"the moderator", 5}} {
				f.refused(t, "a removal of a message by "+c.what, f.remove(t, helper, group, c.seq),
					http.StatusForbidden, codeForbidden, detailRemovalRank, group, c.seq)
			}
			f.removed(t, "a removal of a message by a member below", f.remove(t, helper, group, 1), group, 1)
		})
	})
	t.Run("mute members", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			m := newVoiceEnv(t, repo)
			// The moderator's highest role (position 11) holds mute_members. A peer holds the same role, a senior a
			// higher one, and everyone sits in "voice", which denies nobody.
			muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
			grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
			peer, peerTok := m.e.NewUser("peer")
			joinCommunity(t, m.e, m.cid, peerTok)
			grant(t, m.e, m.cid, m.ownerTok, peer, muters, http.StatusNoContent)
			senior, seniorTok, _ := m.moderator(t, "senior", 12, 0)
			owner := userOf(t, m.e, m.ownerTok)
			m.present(m.room, deviceOf(t, m.e, m.ownerTok), m.memberDev, deviceOf(t, m.e, peerTok), deviceOf(t, m.e, seniorTok),
				deviceOf(t, m.e, m.modTok))
			m.muteRefused(t, "a mute of a member with the same role", peer, m.modTok, 1, 0, detailRank)
			m.muteRefused(t, "a mute of a member with a higher role", senior, m.modTok, 1, 0, detailRank)
			m.muteRefused(t, "a mute of the owner", owner, m.modTok, 1, 0, detailOwner)
			m.muteRefused(t, "a mute of oneself", m.mod, m.modTok, 1, 0, detailRank)
			m.nothingRemoved(t, "a mute the rank refuses")
			m.muted(t, "a mute of a member below", m.member, m.modTok, 1, 0)
		})
	})
	t.Run("move members", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			m := newVoiceEnv(t, repo)
			// A moderator whose role holds no move_members: both channels allow it to them.
			chanmod, chanmodTok, role := m.moderator(t, "chanmod", 12, 0)
			peer, peerTok := m.e.NewUser("peer")
			joinCommunity(t, m.e, m.cid, peerTok)
			grant(t, m.e, m.cid, m.ownerTok, peer, role, http.StatusNoContent)
			for _, ch := range []id.ID{m.ch, m.to} {
				overwrite(t, repo, ch, overwriteOfAMember, chanmod, api.PermMoveMembers, 0)
			}
			owner := userOf(t, m.e, m.ownerTok)
			m.present(m.room, deviceOf(t, m.e, m.ownerTok), m.memberDev, deviceOf(t, m.e, peerTok), deviceOf(t, m.e, chanmodTok))
			for _, c := range []struct {
				what   string
				target id.ID
				detail string
			}{{"a member with the same role", peer, detailRank}, {"the owner", owner, detailOwner}, {"oneself", chanmod, detailRank}} {
				for name, act := range map[string]func(id.ID) (int, []byte){
					"move":       func(u id.ID) (int, []byte) { return m.move(u, m.to, chanmodTok) },
					"disconnect": func(u id.ID) (int, []byte) { return m.disconnect(u, chanmodTok) },
				} {
					status, body := act(c.target)
					if status != http.StatusForbidden {
						t.Fatalf("a %s of %s = %d %x, want 403", name, c.what, status, body)
					}
					if code, detail := refusal(t, body); code != codeForbidden || detail != c.detail {
						t.Fatalf("a %s of %s = %s %q, want %s %q", name, c.what, code, detail, codeForbidden, c.detail)
					}
				}
			}
			m.nothingRemoved(t, "a move the rank refuses")
			if status, body := m.move(m.member, m.to, chanmodTok); status != http.StatusNoContent {
				t.Fatalf("a move of a member below = %d %s, want 204", status, m.e.ErrCode(body))
			}
		})
	})
}

// The owner and an administrator hold every permission in every channel: no overwrite takes a moderation right from
// them, and none hides a channel from them.
func TestAnAdministratorKeepsEveryModerationRightInEveryChannel(t *testing.T) {
	const taken = api.PermViewChannel | api.PermManageMessages | api.PermMuteMembers | api.PermMoveMembers
	t.Run("manage messages", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			f := newRemovalFixture(t, repo)
			admins := f.role(t, "admins", 9, api.PermAdministrator)
			admin := f.member(t, admins)
			staff, group := f.textChannel(t, "staff")
			f.message(t, group, 2, f.authorDev)
			// Every overwrite that could take the channel or the right: from @everyone, the role, the administrator
			// and the owner.
			overwrite(t, repo, staff, overwriteOfARole, f.everyone, 0, taken)
			overwrite(t, repo, staff, overwriteOfARole, admins, 0, taken)
			overwrite(t, repo, staff, overwriteOfAMember, admin.user.ID, 0, taken)
			overwrite(t, repo, staff, overwriteOfAMember, f.owner.user.ID, 0, taken)
			f.removed(t, "an administrator's removal in a channel that denies them everything", f.remove(t, admin, group, 1), group, 1)
			f.removed(t, "the owner's removal in a channel that denies them everything", f.remove(t, f.owner, group, 2), group, 2)
		})
	})
	t.Run("mute and move members", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			m := newVoiceEnv(t, repo)
			admin, adminTok, admins := m.moderator(t, "admin", 20, api.PermAdministrator)
			owner := userOf(t, m.e, m.ownerTok)
			everyone := everyoneRoleOf(t, m.e, m.cid)
			// The member keeps the view of both channels, so a move's destination admits them; everyone else, the
			// administrator's role, the administrator and the owner are denied the view and the rights in both.
			for _, ch := range []id.ID{m.ch, m.to} {
				overwrite(t, repo, ch, overwriteOfARole, everyone, 0, taken)
				overwrite(t, repo, ch, overwriteOfARole, admins, 0, taken)
				overwrite(t, repo, ch, overwriteOfAMember, admin, 0, taken)
				overwrite(t, repo, ch, overwriteOfAMember, owner, 0, taken)
				overwrite(t, repo, ch, overwriteOfAMember, m.member, api.PermViewChannel|api.PermConnect, 0)
			}
			m.muted(t, "an administrator's mute in a channel that denies them everything", m.member, adminTok, 1, 0)
			m.muted(t, "the owner's unmute in a channel that denies them everything", m.member, m.ownerTok, 0, 0)
			if status, body := m.move(m.member, m.to, adminTok); status != http.StatusNoContent {
				t.Fatalf("an administrator's move between channels that deny them everything = %d %s, want 204", status, m.e.ErrCode(body))
			}
			if status, body := m.disconnect(m.member, m.ownerTok); status != http.StatusNoContent {
				t.Fatalf("the owner's disconnect in a channel that denies them everything = %d %s, want 204", status, m.e.ErrCode(body))
			}
		})
	})
}

// ---- under the community lock ----

// A change that commits after a route's checks and before its transaction is seen: a removal takes the view of the
// channel and the channel's permission again inside the transaction, under the community lock, and a mute its
// community-wide permission (beforeTx is that change).
func TestAModerationRightIsCheckedAgainUnderTheLock(t *testing.T) {
	t.Run("manage messages", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			// Only the routes read through the hooked repository: the session middleware keeps the plain one, so the
			// first transaction after arming is the removal's.
			hooked := &beforeTx{Repository: repo}
			f := newRemovalFixtureWired(t, repo, func(d *api.Deps) { d.Repo = hooked })
			mods := f.role(t, "mods", 5, api.PermManageMessages)
			mod := f.member(t, mods)
			support, group := f.textChannel(t, "support")
			ran := 0
			// The channel is taken from the moderator between the route's first look and its transaction.
			hooked.arm(func() {
				ran++
				overwrite(t, repo, support, overwriteOfAMember, mod.user.ID, 0, api.PermViewChannel)
			})
			f.refused(t, "a removal whose channel was hidden before the transaction", f.remove(t, mod, group, 1),
				http.StatusNotFound, codeNotFound, detailNoSuchObject, group, 1)
			// The channel's allow is withdrawn in the same window.
			helpers := f.role(t, "helpers", 4, 0)
			helper := f.member(t, helpers)
			overwrite(t, repo, support, overwriteOfARole, helpers, api.PermManageMessages, 0)
			hooked.arm(func() {
				ran++
				noOverwrite(t, repo, support, overwriteOfARole, helpers)
			})
			f.refused(t, "a removal whose allow was withdrawn before the transaction", f.remove(t, helper, group, 1),
				http.StatusForbidden, codeForbidden, detailNoManage, group, 1)
			if ran != 2 {
				t.Fatalf("the changes ran %d times, want once before each transaction", ran)
			}
			if events, notified := f.recorded(t); events != 0 || notified != 0 {
				t.Fatalf("the refused removals recorded %d events and %d notifications", events, notified)
			}
		})
	})
	t.Run("mute members", func(t *testing.T) {
		onEachEngine(t, func(t *testing.T, repo store.Repository) {
			hooked := &beforeTx{Repository: repo}
			m := newMoveEnvOn(t, newEnvOn(t, hooked), 0)
			muters := createRole(t, m.e, m.cid, m.ownerTok, "muters", 11, api.PermMuteMembers)
			grant(t, m.e, m.cid, m.ownerTok, m.mod, muters, http.StatusNoContent)
			ran := 0
			// The role that gives the community-wide permission is taken from the moderator before the transaction.
			hooked.arm(func() {
				ran++
				if err := repo.DeleteMemberRole(t.Context(), m.cid, m.mod, muters); err != nil {
					t.Errorf("DeleteMemberRole: %v", err)
				}
			})
			m.muteRefused(t, "a mute whose permission was withdrawn before the transaction", m.member, m.modTok, 1, 0, detailNoPermission)
			if ran != 1 {
				t.Fatalf("the change ran %d times, want once before the transaction", ran)
			}
			m.nothingRemoved(t, "a mute refused under the lock")
			if flags := m.flagsOf(t); len(flags) != 0 {
				t.Fatalf("a mute refused under the lock stored %v", flags)
			}
		})
	})
}

// rolesReads counts the reads of a community's roles.
type rolesReads struct {
	store.Repository
	n *atomic.Int64
}

func (s rolesReads) ListRoles(ctx context.Context, cid id.ID) ([]store.RoleRow, error) {
	s.n.Add(1)
	return s.Repository.ListRoles(ctx, cid)
}

// What a mute reads of the community and its actor does not grow with the voice channels: each adds its own overwrites
// alone.
func TestAMuteReadsTheCommunitysRolesOnceForAllItsChannels(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		reads := &atomic.Int64{}
		m := newVoiceEnv(t, rolesReads{repo, reads})
		// Muted already: the requests that are compared change nothing, so they only read.
		cost := func(muted uint64) int64 {
			before := reads.Load()
			m.muted(t, "the owner's mute", m.member, m.ownerTok, muted, 0)
			return reads.Load() - before
		}
		cost(1)
		few := cost(1)
		for range 20 {
			channel := id.New()
			if err := repo.CreateChannel(t.Context(), store.ChannelRow{ID: channel, CommunityID: &m.cid, Kind: api.ChannelVoice, Name: "more",
				SettingsJSON: []byte("{}"), HostPolicyVersion: 1, Created: m.e.Clk.Now().Unix()}); err != nil {
				t.Fatal(err)
			}
		}
		if many := cost(1); many != few {
			t.Fatalf("a mute read the roles %d times with 20 more voice channels, %d without them", many, few)
		}
	})
}
