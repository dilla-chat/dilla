package api_test

import (
	"context"
	"errors"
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

// A member in no call is decided community-wide, as every server mute and deafen was before the
// permission became the channel's (honest labels Task 9; moderation_per_channel_test.go has the
// member in a call): the bit granted only through a channel overwrite does not count, the bit on a
// role does.
func TestServerMuteOfAMemberInNoCallNeedsMuteMembersCommunityWide(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	registerRoles(m.e)
	// Only the owner is in the call.
	m.stub.setPresent(m.room, &livekit.ParticipantInfo{Identity: deviceOf(t, m.e, m.ownerTok).String()})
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

// A deafened member who holds no sharing slot has nothing to publish and may not subscribe.
func TestAServerDeafenedMembersGrantHasNoMicrophoneAndNoSubscribe(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 0, 1)
	if p := m.memberPerm(t); p.GetCanPublish() || len(p.GetCanPublishSources()) != 0 || p.GetCanSubscribe() {
		t.Fatalf("deafened member's grant = %v, want no publish and no subscribe", p)
	}
}

func hasSource(p *livekit.ParticipantPermission, src livekit.TrackSource) bool {
	return slices.Contains(p.GetCanPublishSources(), src)
}

// Jonas, 2026-12-02 ("Mute screen audio too"): a server mute or deafen also blocks a share's audio;
// the shared picture stays. Mute pushed live to a sharer (the reconcile push), and deafen applied
// before the share (the share's own push, grantFor).
func TestAServerMutedOrDeafenedSharerKeepsThePictureButNotItsAudio(t *testing.T) {
	put := func(t *testing.T, l *leaseEnv, muted, deafened uint64) {
		t.Helper()
		cid := ownerCommunityOf(t, l.e, l.ch)
		if status, body := putVoiceMod(l.e, cid, l.owner, l.ownerTok, muted, deafened); status != http.StatusNoContent {
			t.Fatalf("PUT [%d,%d] = %d %s", muted, deafened, status, l.e.ErrCode(body))
		}
		l.calls.ProcessQueueForTest(t.Context())
	}
	check := func(t *testing.T, p *livekit.ParticipantPermission, subscribe bool) {
		t.Helper()
		if !p.GetCanPublish() || !hasSource(p, livekit.TrackSource_SCREEN_SHARE) || hasSource(p, livekit.TrackSource_SCREEN_SHARE_AUDIO) ||
			hasSource(p, livekit.TrackSource_MICROPHONE) || p.GetCanSubscribe() != subscribe {
			t.Fatalf("grant = %v, want the screen without its audio or the microphone, subscribe %v", p, subscribe)
		}
	}
	t.Run("muted while sharing", func(t *testing.T) {
		l := newLeaseEnv(t, 1, 1)
		if status := l.share(0); status != http.StatusNoContent {
			t.Fatalf("share = %d", status)
		}
		if p := l.stub.lastPerms()[l.devs[0].String()]; !hasSource(p, livekit.TrackSource_SCREEN_SHARE_AUDIO) {
			t.Fatalf("the share's grant before the mute = %v, want the screen's audio", p)
		}
		put(t, l, 1, 0)
		check(t, l.stub.lastPerms()[l.devs[0].String()], true)
	})
	t.Run("deafened, then shares", func(t *testing.T) {
		l := newLeaseEnv(t, 1, 1)
		put(t, l, 0, 1)
		if status := l.share(0); status != http.StatusNoContent {
			t.Fatalf("share = %d", status)
		}
		check(t, l.stub.lastPerms()[l.devs[0].String()], false)
	})
}

// R18: a penalised device (or one in the AFK channel) is listen-only, but a server deafen still
// takes subscribing away there: the penalty is client-triggerable, so it must not bypass the deafen.
func TestAPenalisedDeafenedMemberIsAdmittedWithoutSubscribe(t *testing.T) {
	f := newEventsFixture(t, api.CallsConfig{})
	member, memberDev, _ := joinedMember(t, f.e, f.ch, f.group, "member")
	f.stub.setPresent(f.room, &livekit.ParticipantInfo{Identity: f.dev.String()}, &livekit.ParticipantInfo{Identity: memberDev.String()})
	f.send(t, webhook.EventParticipantJoined, memberDev.String(), nil)
	f.send(t, webhook.EventTrackPublished, memberDev.String(), &livekit.TrackInfo{Sid: "TR_none",
		Type: livekit.TrackType_AUDIO, Source: livekit.TrackSource_MICROPHONE, Encryption: livekit.Encryption_NONE})
	cid := ownerCommunityOf(t, f.e, f.ch)
	if status, body := putVoiceMod(f.e, cid, member, f.tok, 0, 1); status != http.StatusNoContent {
		t.Fatalf("PUT [0,1] = %d %s", status, f.e.ErrCode(body))
	}
	f.calls.ProcessQueueForTest(t.Context())
	p, err := f.calls.AdmitRoom(t.Context(), f.room, memberDev)
	if err != nil {
		t.Fatalf("AdmitRoom: %v", err)
	}
	if p.GetCanPublish() || p.GetCanSubscribe() {
		t.Fatalf("a penalised, deafened member's admission = %v, want neither publish nor subscribe", p)
	}
	if live := f.stub.lastPerms()[memberDev.String()]; live == nil || live.GetCanSubscribe() || live.GetCanPublish() {
		t.Fatalf("a penalised, deafened member's live grant = %v, want neither publish nor subscribe", live)
	}
}

// voiceModFailRepo fails every read of the voice moderation row.
type voiceModFailRepo struct{ store.Repository }

func (voiceModFailRepo) GetVoiceModeration(context.Context, id.ID, id.ID) (store.VoiceModerationRow, error) {
	return store.VoiceModerationRow{}, errors.New("voice moderation read unavailable")
}

// R19: a grant push that cannot read the server mute and deafen fails fully closed (no publish, no
// subscribe) and is a pending repair, so a deafened member never hears through a store failure.
func TestAReconcileThatCannotReadVoiceModerationPushesNothing(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 0, 1)
	repo := voiceModFailRepo{m.e.Repo}
	if err := api.SyncCallGrants(t.Context(), repo, api.NewResolver(repo), m.stub, m.calls, m.cid, &m.member, &m.ch); err == nil {
		t.Fatal("SyncCallGrants with a failing voice moderation read answered no error")
	}
	if p := m.memberPerm(t); p.GetCanPublish() || p.GetCanSubscribe() || len(p.GetCanPublishSources()) != 0 {
		t.Fatalf("the fallback push = %v, want nothing at all", p)
	}
	if m.calls.PendingRepairs() == 0 {
		t.Fatal("the failed push left no pending repair")
	}
}

// groupFailRepo fails every read of the call group, so reconcile cannot tell a leaf.
type groupFailRepo struct{ store.Repository }

func (groupFailRepo) GetGroup(context.Context, id.ID) (store.GroupRow, error) {
	return store.GroupRow{}, errors.New("group read unavailable")
}

// Final review I5: every reconcile fallback of a store error fails fully closed, as R19's does: a
// deafened member whose call leaf cannot be read must not keep subscribing through the failure.
func TestAReconcileThatCannotReadTheLeafPushesNothing(t *testing.T) {
	m := newMembershipCallEnvWithoutLoop(t)
	m.mustVoiceMod(t, m.member, 0, 1)
	repo := groupFailRepo{m.e.Repo}
	if err := api.SyncCallGrants(t.Context(), repo, api.NewResolver(repo), m.stub, m.calls, m.cid, &m.member, &m.ch); err == nil {
		t.Fatal("SyncCallGrants with a failing group read answered no error")
	}
	if p := m.memberPerm(t); p.GetCanPublish() || p.GetCanSubscribe() || len(p.GetCanPublishSources()) != 0 {
		t.Fatalf("the fallback push = %v, want nothing at all", p)
	}
	if m.calls.PendingRepairs() == 0 {
		t.Fatal("the failed push left no pending repair")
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
