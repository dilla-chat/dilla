package api_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestMountedBotSendRouteRejectsMalformedBodyAndHumanActor(t *testing.T) {
	h := newGroupsAPI(t)
	path := "/v1/groups/" + h.groupID.String() + "/bot/messages"
	bad := h.do(t, http.MethodPost, path, h.session, []byte{0x9f, 0xff})
	if bad.Code != http.StatusBadRequest {
		t.Fatalf("malformed mounted Bot send body = %d, want 400", bad.Code)
	}

	body, err := cborx.Marshal([]any{id.New(), id.New(), nil, uint64(1), uint64(1), bytes.Repeat([]byte{0x44}, 40), uint64(1)})
	if err != nil {
		t.Fatal(err)
	}
	resp := h.do(t, http.MethodPost, path, h.session, body)
	if resp.Code != http.StatusForbidden {
		t.Fatalf("human session reached managed Bot send = %d, want 403", resp.Code)
	}
}

// readyBotSession seeds a ready managed Bot installation, its account, device, community and one
// community text group, and a bearer session bound to it that has negotiated nothing yet.
func readyBotSession(t *testing.T, h *groupsAPI) (token string, communityID, groupID id.ID) {
	t.Helper()
	ctx := context.Background()
	now := h.deps.Clock.Now().Unix()
	owner, _, _ := seedAPIDevice(t, h.deps)
	communityID = id.New()
	if err := h.deps.Repo.CreateCommunity(ctx, store.CommunityRow{ID: communityID, Owner: owner.ID, Name: "mounted-bot-send", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
		t.Fatal(err)
	}
	botID, deviceID, installationID, runtimeID := id.New(), id.New(), id.New(), id.New()
	verified := now
	if err := h.deps.Repo.CreateUser(ctx, store.UserRow{ID: botID, Username: "bot" + botID.String()[:8], Display: "Bot", Kind: 1, UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}); err != nil {
		t.Fatal(err)
	}
	if err := h.deps.Repo.CreateDevice(ctx, store.DeviceRow{ID: deviceID, UserID: botID, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, VerifiedAt: &verified, Created: now, LastSeen: now}); err != nil {
		t.Fatal(err)
	}
	if err := h.deps.Repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: communityID, UserID: botID, Joined: now}); err != nil {
		t.Fatal(err)
	}
	if err := h.deps.Repo.CreateBotRuntime(ctx, store.BotRuntimeRow{ID: runtimeID, TokenHash: bytes.Repeat([]byte{0x27}, 32), Created: now, Rotated: now}); err != nil {
		t.Fatal(err)
	}
	if err := h.deps.Repo.CreateBotInstallation(ctx, store.BotInstallationRow{ID: installationID, CommunityID: communityID, RuntimeID: &runtimeID, UserID: &botID, DeviceID: &deviceID, State: store.BotInstallationReady, Revision: 1, ApprovedBy: owner.ID, ApprovedAt: now, CredentialVerifiedAt: &verified, Created: now, Updated: now}); err != nil {
		t.Fatal(err)
	}
	groupID = id.New()
	targetID := id.New()
	if err := h.deps.Repo.CreateGroup(ctx, store.GroupRow{GroupID: groupID, Binding: []byte{0x80}, Kind: 0, CommunityID: &communityID, TargetID: targetID, Ciphersuite: 1, Epoch: 4, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now}); err != nil {
		t.Fatal(err)
	}
	// The group's channel is a Bot channel (Task 17 fix round 2, M2: dillad takes Bot posts into no other).
	markBotChannel(t, h.deps, communityID, targetID, owner.ID)
	token = "mounted-ready-bot-session"
	if err := h.deps.Repo.CreateSession(ctx, store.SessionRow{TokenHash: auth.TokenHash(token), DeviceID: deviceID, UserID: botID, Scope: uint8(auth.ScopeEnrolled), Created: now, Expires: now + 3600, IdleExpires: now + 3600}); err != nil {
		t.Fatal(err)
	}
	if err := h.deps.Repo.CreateBotSessionBinding(ctx, store.BotSessionBindingRow{TokenHash: auth.TokenHash(token), InstallationID: installationID, UserID: botID, DeviceID: deviceID, Created: now}); err != nil {
		t.Fatal(err)
	}
	return token, communityID, groupID
}

func TestMountedReadyBotSendReceiptAndResolveReachScopedDS(t *testing.T) {
	h := newGroupsAPI(t)
	ctx := context.Background()
	token, communityID, groupID := readyBotSession(t, h)
	if err := h.deps.Sessions.RecordCapabilities(ctx, auth.TokenHash(token), auth.WireVersion, 1, 1); err != nil {
		t.Fatal(err)
	}
	instance, err := h.deps.Repo.GetInstance(ctx)
	if err != nil {
		t.Fatal(err)
	}
	operationID, attemptID := id.New(), id.New()
	ciphertext := []byte{0x80}
	post := h.do(t, http.MethodPost, "/v1/groups/"+groupID.String()+"/bot/messages", token,
		mustCBOR(t, []any{operationID, attemptID, nil, instance.Generation, uint64(4), ciphertext, uint64(1)}))
	if post.Code != http.StatusForbidden || errorCode(t, post) != "E_LEAF_NOT_CURRENT" {
		t.Fatalf("ready Bot POST = %d %x, want DS current-leaf refusal", post.Code, post.Body.Bytes())
	}
	lookup := h.do(t, http.MethodGet, "/v1/communities/"+communityID.String()+"/bot/receipts/"+operationID.String()+"?attempt="+attemptID.String(), token, nil)
	if lookup.Code != http.StatusNotFound || errorCode(t, lookup) != "E_NOT_FOUND" {
		t.Fatalf("ready Bot receipt GET = %d %x, want scoped missing-receipt 404", lookup.Code, lookup.Body.Bytes())
	}
	ciphertextHash := sha256.Sum256(ciphertext)
	resolve := h.do(t, http.MethodPost, "/v1/communities/"+communityID.String()+"/bot/receipts/"+operationID.String()+"/resolve", token,
		mustCBOR(t, []any{attemptID, nil, groupID, instance.Generation, uint64(4), uint64(1), ciphertextHash[:]}))
	if resolve.Code != http.StatusForbidden || errorCode(t, resolve) != "E_LEAF_NOT_CURRENT" {
		t.Fatalf("ready Bot resolve POST = %d %x, want DS current-leaf refusal", resolve.Code, resolve.Body.Bytes())
	}
}

// Bot v2 Task 1: a managed Bot negotiates wire 6 like every other client, and a Bot still offering
// wire 3 is told to update instead of being admitted.
func TestBotSessionNegotiatesWire7(t *testing.T) {
	h := newGroupsAPI(t)
	token, _, groupID := readyBotSession(t, h)
	instance, err := h.deps.Repo.GetInstance(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	old := h.do(t, http.MethodPost, "/v1/sessions/negotiate", token, mustCBOR(t, []any{[]any{uint64(3)}, []any{uint64(1)}, []any{uint64(1)}}))
	if old.Code != http.StatusUpgradeRequired || errorCode(t, old) != "E_UPGRADE_REQUIRED" {
		t.Fatalf("Bot wire 3 negotiation = %d %x, want 426 E_UPGRADE_REQUIRED", old.Code, old.Body.Bytes())
	}
	send := func() *httptest.ResponseRecorder {
		return h.do(t, http.MethodPost, "/v1/groups/"+groupID.String()+"/bot/messages", token,
			mustCBOR(t, []any{id.New(), id.New(), nil, instance.Generation, uint64(4), []byte{0x80}, uint64(1)}))
	}
	if refused := send(); refused.Code != http.StatusUpgradeRequired || errorCode(t, refused) != "E_UPGRADE_REQUIRED" {
		t.Fatalf("un-negotiated Bot POST = %d %x, want 426 E_UPGRADE_REQUIRED", refused.Code, refused.Body.Bytes())
	}
	// A Bot session that negotiated wire 5 before the upgrade (only the store can still write one).
	if err := h.deps.Repo.SetSessionVersions(context.Background(), auth.TokenHash(token), 5, 1, 1); err != nil {
		t.Fatal(err)
	}
	if refused := send(); refused.Code != http.StatusUpgradeRequired || errorCode(t, refused) != "E_UPGRADE_REQUIRED" {
		t.Fatalf("stored wire 5 Bot POST = %d %x, want 426 E_UPGRADE_REQUIRED", refused.Code, refused.Body.Bytes())
	}
	current := h.do(t, http.MethodPost, "/v1/sessions/negotiate", token, mustCBOR(t, []any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}}))
	if current.Code != http.StatusOK {
		t.Fatalf("Bot wire 10 negotiation = %d %x, want 200", current.Code, current.Body.Bytes())
	}
	var selected []uint64
	if err := cborx.Unmarshal(current.Body.Bytes(), &selected); err != nil || len(selected) != 3 || selected[0] != 10 {
		t.Fatalf("Bot negotiated %v (%v), want wire 10", selected, err)
	}
	if post := send(); post.Code != http.StatusForbidden || errorCode(t, post) != "E_LEAF_NOT_CURRENT" {
		t.Fatalf("wire 6 Bot POST = %d %x, want the delivery service's current-leaf refusal", post.Code, post.Body.Bytes())
	}
}

// markBotChannel creates channel as a live end-to-end text channel of community if it does not exist, and marks it.
func markBotChannel(t *testing.T, d api.Deps, community, channel, by id.ID) {
	t.Helper()
	ctx := context.Background()
	now := d.Clock.Now().Unix()
	if _, err := d.Repo.GetChannel(ctx, channel); err != nil {
		if err := d.Repo.CreateChannel(ctx, store.ChannelRow{ID: channel, CommunityID: &community, Kind: api.ChannelText, Mode: api.ModeE2EE,
			Visibility: api.VisPrivate, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := d.Repo.MarkBotChannel(ctx, store.BotChannelRow{ChannelID: channel, CommunityID: community, MarkedAt: now, MarkedBy: by}); err != nil {
		t.Fatal(err)
	}
}

// Task 17 fix round 2 (M2): dillad's own check beside the Bot's send gate. A Bot post into a channel group (kind 0)
// whose channel is not a Bot channel is 409 E_NOT_BOT_CHANNEL before the delivery service sees it; marked, it reaches
// the delivery service again.
func TestBotPostIntoAChannelThatIsNotABotChannelIs409(t *testing.T) {
	h := newGroupsAPI(t)
	ctx := context.Background()
	token, communityID, groupID := readyBotSession(t, h)
	if err := h.deps.Sessions.RecordCapabilities(ctx, auth.TokenHash(token), auth.WireVersion, 1, 1); err != nil {
		t.Fatal(err)
	}
	instance, err := h.deps.Repo.GetInstance(ctx)
	if err != nil {
		t.Fatal(err)
	}
	group, err := h.deps.Repo.GetGroup(ctx, groupID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := h.deps.Repo.UnmarkBotChannel(ctx, communityID, group.TargetID); err != nil {
		t.Fatal(err)
	}
	post := func() *httptest.ResponseRecorder {
		return h.do(t, http.MethodPost, "/v1/groups/"+groupID.String()+"/bot/messages", token,
			mustCBOR(t, []any{id.New(), id.New(), nil, instance.Generation, uint64(4), []byte{0x80}, uint64(1)}))
	}
	if rec := post(); rec.Code != http.StatusConflict || errorCode(t, rec) != "E_NOT_BOT_CHANNEL" {
		t.Fatalf("a Bot post into an unmarked channel = %d %x, want 409 E_NOT_BOT_CHANNEL", rec.Code, rec.Body.Bytes())
	}
	owner, err := h.deps.Repo.GetCommunity(ctx, communityID)
	if err != nil {
		t.Fatal(err)
	}
	markBotChannel(t, h.deps, communityID, group.TargetID, owner.Owner)
	if rec := post(); rec.Code == http.StatusConflict {
		t.Fatalf("a Bot post into a marked channel = %d %x, want the delivery service's answer", rec.Code, rec.Body.Bytes())
	}
}
