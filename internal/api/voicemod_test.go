package api_test

import (
	"log/slog"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/livekit/protocol/auth"
	"github.com/livekit/protocol/livekit"
	"github.com/livekit/protocol/webhook"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/sfu"
	"github.com/dilla-chat/dilla/internal/store"
)

// putVoiceMod is PUT /v1/communities/{cid}/voice-moderation/{target} [muted, deafened] as tok.
func putVoiceMod(e *env, cid, target id.ID, tok string, muted, deafened uint64) (int, []byte) {
	return e.Do(http.MethodPut, "/v1/communities/"+cid.String()+"/voice-moderation/"+target.String(), tok,
		[]any{muted, deafened})
}

// mustVoiceMod is putVoiceMod that requires 204 and then runs the sync the PUT queued, on this
// goroutine (the env has no retry loop), so the grant push has landed when it returns.
func (m *membershipCallEnv) mustVoiceMod(t *testing.T, target id.ID, muted, deafened uint64) {
	t.Helper()
	if status, body := putVoiceMod(m.e, m.cid, target, m.ownerTok, muted, deafened); status != http.StatusNoContent {
		t.Fatalf("PUT [%d,%d] = %d %s", muted, deafened, status, m.e.ErrCode(body))
	}
	m.calls.ProcessQueueForTest(t.Context())
}

func (m *membershipCallEnv) memberPerm(t *testing.T) *livekit.ParticipantPermission {
	t.Helper()
	p := m.stub.lastPerms()[m.memberDev.String()]
	if p == nil {
		t.Fatal("no permission was pushed for the member's device")
	}
	return p
}

type voiceModEntry struct {
	_      struct{} `cbor:",toarray"`
	UserID id.ID
	Flags  uint64
}

func listVoiceMod(t *testing.T, e *env, cid id.ID, tok string) (int, []voiceModEntry) {
	t.Helper()
	status, body := e.Do(http.MethodGet, "/v1/communities/"+cid.String()+"/voice-moderation", tok, nil)
	var out []voiceModEntry
	if status == http.StatusOK {
		mustUnmarshal(t, body, &out)
	}
	return status, out
}

func registerRoles(e *env) {
	api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
}

// Server mute and deafen need mute_members at community level: the bit granted only through a
// channel overwrite does not count, the bit on a role does.
func TestServerMuteNeedsMuteMembersCommunityWide(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	registerRoles(m.e)
	mod, modTok := m.e.NewUser("mod")
	joinCommunity(t, m.e, m.cid, modTok)
	// A role above the member's (none), without the bit: outranks passes, so a 403 is the permission's.
	plainRole := createRole(t, m.e, m.cid, m.ownerTok, "plain", 10, api.PermViewChannel)
	grant(t, m.e, m.cid, m.ownerTok, mod, plainRole, http.StatusNoContent)
	if err := m.e.Repo.PutOverwrite(t.Context(), store.OverwriteRow{
		ChannelID: m.ch, TargetKind: 1 /* user */, TargetID: mod, Allow: uint64(api.PermMuteMembers),
	}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if status, body := putVoiceMod(m.e, m.cid, m.member, modTok, 1, 0); status != http.StatusForbidden {
		t.Fatalf("mute_members through a channel overwrite only = %d %s, want 403", status, m.e.ErrCode(body))
	}
	muteRole := createRole(t, m.e, m.cid, m.ownerTok, "mutes", 11, api.PermMuteMembers)
	grant(t, m.e, m.cid, m.ownerTok, mod, muteRole, http.StatusNoContent)
	if status, body := putVoiceMod(m.e, m.cid, m.member, modTok, 1, 0); status != http.StatusNoContent {
		t.Fatalf("mute_members through a role = %d %s, want 204", status, m.e.ErrCode(body))
	}
}

// As for kick and ban: an equal role, the owner and oneself are refused.
func TestServerMuteNeedsAHigherRole(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	registerRoles(m.e)
	mods := createRole(t, m.e, m.cid, m.ownerTok, "mods", 10, api.PermMuteMembers)
	mod, modTok := m.e.NewUser("mod")
	joinCommunity(t, m.e, m.cid, modTok)
	grant(t, m.e, m.cid, m.ownerTok, mod, mods, http.StatusNoContent)
	peer, peerTok := m.e.NewUser("peer")
	joinCommunity(t, m.e, m.cid, peerTok)
	grant(t, m.e, m.cid, m.ownerTok, peer, mods, http.StatusNoContent)
	owner := userOf(t, m.e, m.ownerTok)
	for _, c := range []struct {
		name   string
		target id.ID
	}{{"an equal role", peer}, {"the owner", owner}, {"oneself", mod}} {
		for _, body := range [][2]uint64{{1, 0}, {0, 1}, {0, 0}} {
			if status, raw := putVoiceMod(m.e, m.cid, c.target, modTok, body[0], body[1]); status != http.StatusForbidden {
				t.Fatalf("%s %v = %d %s, want 403", c.name, body, status, m.e.ErrCode(raw))
			}
		}
	}
	if status, body := putVoiceMod(m.e, m.cid, owner, m.ownerTok, 1, 0); status != http.StatusForbidden {
		t.Fatalf("the owner on themselves = %d %s, want 403", status, m.e.ErrCode(body))
	}
	if status, body := putVoiceMod(m.e, m.cid, m.member, modTok, 1, 0); status != http.StatusNoContent {
		t.Fatalf("a higher role on a member = %d %s, want 204", status, m.e.ErrCode(body))
	}
}

func TestAServerMutedMembersGrantHasNoMicrophone(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 1, 0)
	if p := m.memberPerm(t); hasMic(p) || !p.GetCanSubscribe() {
		t.Fatalf("muted member's grant = %v, want no microphone and subscribe", p)
	}
}

func TestAServerDeafenedMembersGrantNeitherPublishesNorSubscribes(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 0, 1)
	if p := m.memberPerm(t); p.GetCanPublish() || len(p.GetCanPublishSources()) != 0 || p.GetCanSubscribe() {
		t.Fatalf("deafened member's grant = %v, want no publish and no subscribe", p)
	}
}

// Undeafening restores subscribing and lifts the mute deafen implied, unless a server mute stands.
func TestUndeafenLiftsTheMuteUnlessAServerMuteStands(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 1, 1)
	if p := m.memberPerm(t); hasMic(p) || p.GetCanSubscribe() {
		t.Fatalf("[1,1] grant = %v", p)
	}
	m.mustVoiceMod(t, m.member, 1, 0)
	if p := m.memberPerm(t); hasMic(p) || !p.GetCanSubscribe() {
		t.Fatalf("[1,1] to [1,0] grant = %v, want no microphone and subscribe", p)
	}
	m.mustVoiceMod(t, m.member, 0, 0)
	if p := m.memberPerm(t); !hasMic(p) || !p.GetCanSubscribe() {
		t.Fatalf("[1,0] to [0,0] grant = %v, want the microphone back", p)
	}
	m.mustVoiceMod(t, m.member, 0, 1)
	m.mustVoiceMod(t, m.member, 0, 0)
	if p := m.memberPerm(t); !hasMic(p) || !p.GetCanSubscribe() {
		t.Fatalf("[0,1] to [0,0] grant = %v, want the microphone and subscribe", p)
	}
}

// R2: a token minted before the mute does not bring the microphone back on a rejoin. The /rtc gate
// (AdmitRoom) answers no microphone, which refuses the old token's microphone, and a new start
// mints without it.
func TestARejoinTokenOfAMutedMemberHasNoMicrophone(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", m.memberTok, []any{}); status != http.StatusOK {
		t.Fatalf("member start = %d %s", status, m.e.ErrCode(body))
	}
	old := m.stub.lastMint()
	if old.Identity != m.memberDev.String() || !hasMic(old.Perm) {
		t.Fatalf("the token before the mute = %+v, want the member's microphone", old)
	}
	m.mustVoiceMod(t, m.member, 1, 0)
	p, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev)
	if err != nil {
		t.Fatalf("AdmitRoom: %v", err)
	}
	if hasMic(p) || !p.GetCanSubscribe() {
		t.Fatalf("AdmitRoom after the mute = %v, want no microphone and subscribe", p)
	}
	v := &auth.VideoGrant{Room: m.room, RoomJoin: true}
	v.UpdateFromPermission(old.Perm)
	if err := sfu.TokenWithin(&auth.ClaimGrants{Video: v}, p, true); err == nil {
		t.Fatal("the /rtc gate admitted the pre-mute token's microphone")
	}
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", m.memberTok, []any{}); status != http.StatusOK {
		t.Fatalf("member start after the mute = %d %s", status, m.e.ErrCode(body))
	}
	if again := m.stub.lastMint(); again.Identity != m.memberDev.String() || hasMic(again.Perm) || !again.Perm.GetCanSubscribe() {
		t.Fatalf("the token after the mute = %+v, want no microphone", again)
	}
}

// The row hangs off the community, not the membership: leaving and rejoining keeps the mute.
func TestAServerMuteSurvivesLeavingAndRejoiningTheCommunity(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 1, 0)
	if status, body := m.e.Do(http.MethodPost, "/v1/communities/"+m.cid.String()+"/leave", m.memberTok, nil); status != http.StatusNoContent {
		t.Fatalf("leave = %d %s", status, m.e.ErrCode(body))
	}
	m.calls.ProcessQueueForTest(t.Context())
	joinCommunity(t, m.e, m.cid, m.memberTok)
	status, list := listVoiceMod(t, m.e, m.cid, m.memberTok)
	if status != http.StatusOK || len(list) != 1 || list[0].UserID != m.member || list[0].Flags != 1 {
		t.Fatalf("list after leave and rejoin = %d %+v, want [[member, 1]]", status, list)
	}
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", m.memberTok, []any{}); status != http.StatusOK {
		t.Fatalf("member start after rejoining = %d %s", status, m.e.ErrCode(body))
	}
	if tok := m.stub.lastMint(); tok.Identity != m.memberDev.String() || hasMic(tok.Perm) {
		t.Fatalf("the token after rejoining = %+v, want no microphone", tok)
	}
}

func TestTheVoiceModerationListNamesFlags(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	if status, list := listVoiceMod(t, m.e, m.cid, m.memberTok); status != http.StatusOK || len(list) != 0 {
		t.Fatalf("empty list = %d %+v", status, list)
	}
	m.mustVoiceMod(t, m.member, 1, 1)
	if status, list := listVoiceMod(t, m.e, m.cid, m.memberTok); status != http.StatusOK || len(list) != 1 ||
		list[0].UserID != m.member || list[0].Flags != 3 {
		t.Fatalf("list after [1,1] = %d %+v, want [[member, 3]]", status, list)
	}
	m.mustVoiceMod(t, m.member, 0, 1)
	if _, list := listVoiceMod(t, m.e, m.cid, m.ownerTok); len(list) != 1 || list[0].Flags != 2 {
		t.Fatalf("list after [0,1] = %+v, want flags 2", list)
	}
	_, outsiderTok := m.e.NewUser("outsider")
	if status, _ := listVoiceMod(t, m.e, m.cid, outsiderTok); status != http.StatusNotFound {
		t.Fatalf("a non-member's list = %d, want 404", status)
	}
	outsider, _ := m.e.NewUser("outsider2")
	if status, body := putVoiceMod(m.e, m.cid, outsider, m.ownerTok, 1, 0); status != http.StatusNotFound {
		t.Fatalf("muting a non-member = %d %s, want 404", status, m.e.ErrCode(body))
	}
	if status, body := putVoiceMod(m.e, m.cid, m.member, m.ownerTok, 2, 0); status != http.StatusBadRequest {
		t.Fatalf("a flag of 2 = %d %s, want 400", status, m.e.ErrCode(body))
	}
}

func voiceAudit(t *testing.T, e *env) []store.AuditRow {
	t.Helper()
	rows, err := e.Repo.ListAudit(t.Context(), 0, 1000)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	var out []store.AuditRow
	for _, r := range rows {
		if strings.HasPrefix(r.Action, "voice.") {
			out = append(out, r)
		}
	}
	return out
}

func TestEveryChangeIsAuditedAndRecordedOnce(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	owner := userOf(t, m.e, m.ownerTok)
	m.mustVoiceMod(t, m.member, 1, 1)
	audit := voiceAudit(t, m.e)
	var actions []string
	for _, a := range audit {
		actions = append(actions, a.Action)
		if a.Actor == nil || *a.Actor != owner || a.Target != m.member.String() || a.Detail != m.cid.String() {
			t.Fatalf("audit row = %+v", a)
		}
	}
	slices.Sort(actions)
	if !slices.Equal(actions, []string{"voice.deafen", "voice.mute"}) {
		t.Fatalf("audit actions = %v, want voice.mute and voice.deafen", actions)
	}
	events, err := m.e.Repo.ListVoiceModerationEvents(t.Context(), m.cid, 0, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	if len(events) != 2 || events[0].Action != api.VoiceModMute || events[1].Action != api.VoiceModDeafen {
		t.Fatalf("events = %+v, want mute then deafen", events)
	}
	for _, ev := range events {
		if ev.Actor != owner || ev.Target != m.member || ev.ChannelID != (id.ID{}) || ev.ToChannelID != nil {
			t.Fatalf("event = %+v", ev)
		}
	}
	m.mustVoiceMod(t, m.member, 1, 1)
	if got := voiceAudit(t, m.e); len(got) != 2 {
		t.Fatalf("an unchanged PUT audited again: %+v", got)
	}
	if got, _ := m.e.Repo.ListVoiceModerationEvents(t.Context(), m.cid, 0, 0, 100); len(got) != 2 {
		t.Fatalf("an unchanged PUT recorded again: %+v", got)
	}
	m.mustVoiceMod(t, m.member, 0, 1)
	if got := voiceAudit(t, m.e); len(got) != 3 || !slices.ContainsFunc(got, func(a store.AuditRow) bool { return a.Action == "voice.unmute" }) {
		t.Fatalf("audit after [0,1] = %+v, want voice.unmute added", got)
	}
}

// R9: moderator state never rides op 50 voice_state (alpha.8 drops a frame whose flags exceed 31).
func TestVoiceStateFlagsNeverCarryModeratorBits(t *testing.T) {
	f := newEventsFixture(t, api.CallsConfig{})
	member, memberDev, _ := joinedMember(t, f.e, f.ch, f.group, "member")
	f.stub.setPresent(f.room, &livekit.ParticipantInfo{Identity: f.dev.String()}, &livekit.ParticipantInfo{Identity: memberDev.String()})
	f.send(t, webhook.EventParticipantJoined, f.dev.String(), nil)
	f.send(t, webhook.EventParticipantJoined, memberDev.String(), nil)
	cid := ownerCommunityOf(t, f.e, f.ch)
	if status, body := putVoiceMod(f.e, cid, member, f.tok, 1, 1); status != http.StatusNoContent {
		t.Fatalf("PUT [1,1] = %d %s", status, f.e.ErrCode(body))
	}
	f.calls.ProcessQueueForTest(t.Context())
	// A join after the mute is announced too.
	f.send(t, webhook.EventParticipantJoined, memberDev.String(), nil)
	parts := f.events.Participants(f.callID)
	if len(parts) != 2 {
		t.Fatalf("participants = %+v, want the owner and the member", parts)
	}
	for _, p := range parts {
		if p.Flags > 31 {
			t.Fatalf("participant %+v carries flags above 31", p)
		}
	}
	for _, fr := range f.gw.all() {
		if fr.Flags > 31 {
			t.Fatalf("voice_state frame %+v carries flags above 31", fr)
		}
	}
	if p := f.stub.lastPerms()[memberDev.String()]; p == nil || hasMic(p) || p.GetCanSubscribe() {
		t.Fatalf("the member's grant after [1,1] = %v", p)
	}
}

// R7: the Bot is in scope, so a moderator can silence its music: a server-muted Bot's grant has no
// microphone, live and at its next admission.
func TestAServerMutedBotHasNoMicrophone(t *testing.T) {
	e, ch, ownerTok, group, stub, calls := callEnvCalls(t, api.CallsConfig{LiveKitURL: testLiveKitURL})
	user, dev, token := readyCallBot(t, e, ch, group, ownerTok)
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", token, []any{}); status != http.StatusCreated {
		t.Fatalf("bot start = %d %s", status, e.ErrCode(body))
	}
	assertBotPublishOnly(t, stub.lastMint().Perm, true)
	room := stub.lastMint().Room
	stub.setPresent(room, &livekit.ParticipantInfo{Identity: dev.String()})
	cid := ownerCommunityOf(t, e, ch)
	if status, body := putVoiceMod(e, cid, user, ownerTok, 1, 0); status != http.StatusNoContent {
		t.Fatalf("mute the Bot = %d %s", status, e.ErrCode(body))
	}
	calls.ProcessQueueForTest(t.Context())
	assertBotPublishOnly(t, stub.lastPerms()[dev.String()], false)
	p, err := calls.AdmitRoom(t.Context(), room, dev)
	if err != nil {
		t.Fatal(err)
	}
	assertBotPublishOnly(t, p, false)
	if status, body := putVoiceMod(e, cid, user, ownerTok, 0, 0); status != http.StatusNoContent {
		t.Fatalf("unmute the Bot = %d %s", status, e.ErrCode(body))
	}
	calls.ProcessQueueForTest(t.Context())
	assertBotPublishOnly(t, stub.lastPerms()[dev.String()], true)
}
