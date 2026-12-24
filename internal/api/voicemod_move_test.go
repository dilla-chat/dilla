package api_test

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"
	"github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// moveEnv is pendingEnv (the owner's call in "voice" with the member's device in its room, the
// built-in AFK channel, op 54 recorded) with a second voice channel "stage", a moderator whose role
// (position 10) holds move_members, and a recording voice moderation feed.
type moveEnv struct {
	*pendingEnv
	to       id.ID
	mod      id.ID
	modTok   string
	modsRole id.ID
	feed     *countingVoiceFeed
}

type countingVoiceFeed struct{ n atomic.Int64 }

func (f *countingVoiceFeed) VoiceModerationChanged(id.ID) { f.n.Add(1) }

// newMoveEnv builds moveEnv; maxVoice is livekit.max_voice_participants (0 counts nothing).
func newMoveEnv(t *testing.T, maxVoice int) *moveEnv {
	t.Helper()
	return newMoveEnvOn(t, newEnv(t), maxVoice)
}

// newMoveEnvOn is newMoveEnv over e, whose repository the caller chose (newEnvOn: a test on both engines).
func newMoveEnvOn(t *testing.T, e *env, maxVoice int) *moveEnv {
	t.Helper()
	log := slog.New(slog.DiscardHandler)
	stub := &stubSFU{}
	calls := api.NewCalls(e.Repo, api.NewResolver(e.Repo), stub,
		api.CallsConfig{LiveKitURL: testLiveKitURL, MaxVoiceParticipants: maxVoice}, e.Clk, log)
	calls.Register(e.Mux)
	api.NewCommunities(e.Repo, e.DS, e.Clk, log).WithCalls(calls).Register(e.Mux)
	channels := api.NewChannels(e.Repo, e.DS, e.Clk, 10, log).WithCalls(calls)
	channels.Register(e.Mux)
	channels.RegisterMembers(e.Mux)
	registerRoles(e)
	_, ownerTok := e.NewUser("owner")
	cid := createCommunity(t, e, ownerTok)
	ch, _, status := newChannel(t, e, cid, ownerTok, 1 /* voice */, 1, 2, "voice")
	if status != http.StatusCreated {
		t.Fatalf("voice channel = %d", status)
	}
	to, _, status := newChannel(t, e, cid, ownerTok, 1 /* voice */, 1, 2, "stage")
	if status != http.StatusCreated {
		t.Fatalf("stage channel = %d", status)
	}
	group := seedCallGroup(t, e, ch, cid, callGroupEpoch)
	seedLeaf(t, e, group, deviceOf(t, e, ownerTok), 3, nil)
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", ownerTok, []any{}); status != http.StatusCreated {
		t.Fatalf("owner start = %d %x", status, body)
	}
	member, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	memberDev := deviceOf(t, e, memberTok)
	seedLeaf(t, e, group, memberDev, 3, nil)
	room := stub.minted()[0][0]
	stub.setPresent(room, &livekit.ParticipantInfo{Identity: deviceOf(t, e, ownerTok).String()},
		&livekit.ParticipantInfo{Identity: memberDev.String()})
	base := &membershipCallEnv{e: e, stub: stub, calls: calls, group: group, cid: cid, ch: ch, ownerTok: ownerTok,
		member: member, memberDev: memberDev, memberTok: memberTok, room: room}
	afk, _ := afkPointer(t, e, cid)
	if err := e.Repo.SetCommunityAFK(t.Context(), cid, store.CommunityAFK{ChannelID: &afk, TimeoutSeconds: 60}); err != nil {
		t.Fatal(err)
	}
	gw := &changedGW{seen: map[id.ID][]id.ID{}}
	calls.WithAFKNotify(api.NewStructureNotifier(gw, e.Repo, log))
	feed := &countingVoiceFeed{}
	calls.WithVoiceModerationFeed(feed)
	mod, modTok := e.NewUser("mod")
	joinCommunity(t, e, cid, modTok)
	mods := createRole(t, e, cid, ownerTok, "mods", 10, api.PermMoveMembers)
	grant(t, e, cid, ownerTok, mod, mods, http.StatusNoContent)
	return &moveEnv{pendingEnv: &pendingEnv{membershipCallEnv: base, afk: afk, gw: gw}, to: to, mod: mod,
		modTok: modTok, modsRole: mods, feed: feed}
}

func (m *moveEnv) move(user, to id.ID, tok string) (int, []byte) {
	return m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/voice/"+user.String()+"/move", tok, []any{to[:]})
}

func (m *moveEnv) disconnect(user id.ID, tok string) (int, []byte) {
	return m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/voice/"+user.String()+"/disconnect", tok, []any{})
}

// deny puts a user overwrite on ch that denies bits to user.
func (m *moveEnv) deny(t *testing.T, ch, user id.ID, bits api.Bits) {
	t.Helper()
	if err := m.e.Repo.PutOverwrite(t.Context(), store.OverwriteRow{
		ChannelID: ch, TargetKind: 1 /* user */, TargetID: user, Deny: uint64(bits),
	}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
}

func (m *moveEnv) undeny(t *testing.T, ch, user id.ID) {
	t.Helper()
	if err := m.e.Repo.DeleteOverwrite(t.Context(), ch, 1, user); err != nil {
		t.Fatalf("DeleteOverwrite: %v", err)
	}
}

func (m *moveEnv) nothingRemoved(t *testing.T, what string) {
	t.Helper()
	if devices, identities := m.stub.removals(); len(devices) != 0 || len(identities) != 0 {
		t.Fatalf("%s removed %v %v, want nothing", what, devices, identities)
	}
	if got := m.feed.n.Load(); got != 0 {
		t.Fatalf("%s told the feed %d times, want none", what, got)
	}
	if got := voiceAudit(t, m.e); len(got) != 0 {
		t.Fatalf("%s audited %+v, want nothing", what, got)
	}
}

// afkMovedTo is the AFK snapshot's pending (the fourth element) and moved_to (the sixth) as tok.
func afkMovedTo(t *testing.T, e *env, cid id.ID, tok string) (uint64, *id.ID) {
	t.Helper()
	status, body := e.Do(http.MethodGet, "/v1/communities/"+cid.String()+"/afk", tok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET afk = %d (%x)", status, body)
	}
	var raw []cbor.RawMessage
	mustUnmarshal(t, body, &raw)
	if len(raw) != 6 {
		t.Fatalf("AFK snapshot has %d elements, want 6 (%x)", len(raw), body)
	}
	var pending uint64
	var to *id.ID
	mustUnmarshal(t, raw[3], &pending)
	mustUnmarshal(t, raw[5], &to)
	return pending, to
}

func TestMoveNeedsMoveMembersInBothChannels(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.deny(t, m.to, m.mod, api.PermMoveMembers)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusForbidden {
		t.Fatalf("move_members denied in the target = %d %s, want 403", status, m.e.ErrCode(body))
	}
	m.undeny(t, m.to, m.mod)
	m.deny(t, m.ch, m.mod, api.PermMoveMembers)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusForbidden {
		t.Fatalf("move_members denied in the source = %d %s, want 403", status, m.e.ErrCode(body))
	}
	m.nothingRemoved(t, "a refused move")
	m.undeny(t, m.ch, m.mod)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move_members in both = %d %s, want 204", status, m.e.ErrCode(body))
	}
}

func TestDisconnectNeedsMoveMembersInTheSourceChannel(t *testing.T) {
	m := newMoveEnv(t, 0)
	_, plainTok := m.e.NewUser("plain")
	joinCommunity(t, m.e, m.cid, plainTok)
	if status, body := m.disconnect(m.member, plainTok); status != http.StatusForbidden {
		t.Fatalf("without move_members = %d %s, want 403", status, m.e.ErrCode(body))
	}
	m.deny(t, m.ch, m.mod, api.PermMoveMembers)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusForbidden {
		t.Fatalf("move_members denied in the source = %d %s, want 403", status, m.e.ErrCode(body))
	}
	m.nothingRemoved(t, "a refused disconnect")
	m.undeny(t, m.ch, m.mod)
	// Another channel's overwrite does not matter to a disconnect.
	m.deny(t, m.to, m.mod, api.PermMoveMembers)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move_members in the source = %d %s, want 204", status, m.e.ErrCode(body))
	}
	if !removedDevice(m.stub, m.room, m.memberDev) {
		t.Fatal("the disconnect did not cut the member's device")
	}
}

// As for kick and ban: nobody moves the owner, an equal role or themself.
func TestMoveAndDisconnectFollowTheRankRule(t *testing.T) {
	m := newMoveEnv(t, 0)
	peer, peerTok := m.e.NewUser("peer")
	joinCommunity(t, m.e, m.cid, peerTok)
	grant(t, m.e, m.cid, m.ownerTok, peer, m.modsRole, http.StatusNoContent)
	owner := userOf(t, m.e, m.ownerTok)
	peerDev := deviceOf(t, m.e, peerTok)
	modDev := deviceOf(t, m.e, m.modTok)
	m.stub.setPresent(m.room, &livekit.ParticipantInfo{Identity: deviceOf(t, m.e, m.ownerTok).String()},
		&livekit.ParticipantInfo{Identity: m.memberDev.String()}, &livekit.ParticipantInfo{Identity: peerDev.String()},
		&livekit.ParticipantInfo{Identity: modDev.String()})
	for _, c := range []struct {
		name   string
		target id.ID
	}{{"the owner", owner}, {"an equal role", peer}, {"oneself", m.mod}} {
		if status, body := m.move(c.target, m.to, m.modTok); status != http.StatusForbidden {
			t.Fatalf("move %s = %d %s, want 403", c.name, status, m.e.ErrCode(body))
		}
		if status, body := m.disconnect(c.target, m.modTok); status != http.StatusForbidden {
			t.Fatalf("disconnect %s = %d %s, want 403", c.name, status, m.e.ErrCode(body))
		}
	}
	m.nothingRemoved(t, "a refused rank")
}

func TestAMoveCutsTheDeviceAndItsSnapshotNamesTheDestination(t *testing.T) {
	m := newMoveEnv(t, 0)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move = %d %s", status, m.e.ErrCode(body))
	}
	if !removedDevice(m.stub, m.room, m.memberDev) {
		t.Fatal("the move did not cut the member's device")
	}
	if removedDevice(m.stub, m.room, deviceOf(t, m.e, m.ownerTok)) {
		t.Fatal("the move cut the owner too")
	}
	pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok)
	if pending != 4 || to == nil || *to != m.to {
		t.Fatalf("the moved device's snapshot = pending %d moved_to %v, want 4 and %s", pending, to, m.to)
	}
	if pending, to := afkMovedTo(t, m.e, m.cid, m.ownerTok); pending != 0 || to != nil {
		t.Fatalf("the owner's snapshot = pending %d moved_to %v, want 0 and null", pending, to)
	}
	if seen := m.gw.seen[m.member]; !slices.Contains(seen, m.cid) {
		t.Fatalf("the moved user was told %v, want op 54 for %s", seen, m.cid)
	}
	events, err := m.e.Repo.ListVoiceModerationEvents(t.Context(), m.cid, 0, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	if len(events) != 1 || events[0].Action != api.VoiceModMove || events[0].Actor != m.mod || events[0].Target != m.member ||
		events[0].ChannelID != m.ch || events[0].ToChannelID == nil || *events[0].ToChannelID != m.to {
		t.Fatalf("events = %+v, want one move from voice to stage", events)
	}
	audit := voiceAudit(t, m.e)
	want := m.cid.String() + " " + m.ch.String() + " " + m.to.String()
	if len(audit) != 1 || audit[0].Action != "voice.move" || audit[0].Actor == nil || *audit[0].Actor != m.mod ||
		audit[0].Target != m.member.String() || audit[0].Detail != want {
		t.Fatalf("audit = %+v, want one voice.move detailed %q", audit, want)
	}
	if got := m.feed.n.Load(); got != 1 {
		t.Fatalf("the feed was told %d times, want 1", got)
	}
	// An admission of the device clears the reason and its destination.
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 0 || to != nil {
		t.Fatalf("after an admission = pending %d moved_to %v, want 0 and null", pending, to)
	}
}

// Final review M2 (ruling R30): a move's destination is a fresh instruction, not a standing one. A
// device that reads its snapshot long after the move (a laptop that slept) learns it was moved but
// is not sent into a call it never asked for: past two minutes the snapshot reads plain reason 4.
func TestAStaleMoveNamesNoDestination(t *testing.T) {
	m := newMoveEnv(t, 0)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move = %d %s", status, m.e.ErrCode(body))
	}
	m.e.Clk.Advance(2*time.Minute - time.Second)
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 4 || to == nil || *to != m.to {
		t.Fatalf("a fresh move's snapshot = pending %d moved_to %v, want 4 and %s", pending, to, m.to)
	}
	m.e.Clk.Advance(2 * time.Second)
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 4 || to != nil {
		t.Fatalf("a stale move's snapshot = pending %d moved_to %v, want 4 and null", pending, to)
	}
}

// A removal the SFU refuses puts back what was pending, records nothing and is no success.
func TestAFailedMoveRestoresThePendingReasonAndRecordsNothing(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.stub.mu.Lock()
	m.stub.failRemovals = 1
	m.stub.mu.Unlock()
	if status, _ := m.move(m.member, m.to, m.modTok); status != http.StatusInternalServerError {
		t.Fatalf("move with a failing removal = %d, want 500", status)
	}
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 0 || to != nil {
		t.Fatalf("after a failed removal = pending %d moved_to %v, want 0 and null", pending, to)
	}
	if got := voiceAudit(t, m.e); len(got) != 0 {
		t.Fatalf("a failed move audited %+v", got)
	}
	if got := m.feed.n.Load(); got != 0 {
		t.Fatalf("a failed move told the feed %d times", got)
	}
}

func TestAMoveIntoAFullChannelIsRefusedAndCutsNothing(t *testing.T) {
	m := newMoveEnv(t, 2)
	group := seedCallGroup(t, m.e, m.to, m.cid, callGroupEpoch)
	seedLeaf(t, m.e, group, deviceOf(t, m.e, m.ownerTok), 3, nil)
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.to.String()+"/calls", m.ownerTok, []any{}); status != http.StatusCreated {
		t.Fatalf("owner start in stage = %d %s", status, m.e.ErrCode(body))
	}
	stage := m.stub.lastMint().Room
	m.stub.setPresent(stage, &livekit.ParticipantInfo{Identity: id.New().String()},
		&livekit.ParticipantInfo{Identity: id.New().String()})
	status, body := m.move(m.member, m.to, m.modTok)
	if status != http.StatusConflict || m.e.ErrCode(body) != "E_CALL_FULL" {
		t.Fatalf("move into a full call = %d %s, want 409 E_CALL_FULL", status, m.e.ErrCode(body))
	}
	m.nothingRemoved(t, "a move into a full call")
	if pending, _ := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 0 {
		t.Fatalf("a refused move left pending %d", pending)
	}
	// One place free: the move goes through.
	m.stub.setPresent(stage, &livekit.ParticipantInfo{Identity: id.New().String()})
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move into a call with room = %d %s", status, m.e.ErrCode(body))
	}
}

func TestAMoveWhereTheMemberCannotConnectIsRefused(t *testing.T) {
	m := newMoveEnv(t, 0)
	for _, bits := range []api.Bits{api.PermConnect, api.PermViewChannel} {
		m.deny(t, m.to, m.member, bits)
		if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusForbidden {
			t.Fatalf("the member denied %d in the target = %d %s, want 403", bits, status, m.e.ErrCode(body))
		}
		m.undeny(t, m.to, m.member)
	}
	m.nothingRemoved(t, "a move the member cannot follow")
	// The built-in AFK channel's grant counts: every member may connect there.
	if status, body := m.move(m.member, m.afk, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move into the AFK channel = %d %s, want 204", status, m.e.ErrCode(body))
	}
}

func TestAMoveOfSomeoneNotInTheCallIsNotFound(t *testing.T) {
	m := newMoveEnv(t, 0)
	other, otherTok := m.e.NewUser("other")
	joinCommunity(t, m.e, m.cid, otherTok)
	if status, body := m.move(other, m.to, m.modTok); status != http.StatusNotFound {
		t.Fatalf("move of a member not in the call = %d %s, want 404", status, m.e.ErrCode(body))
	}
	if status, body := m.disconnect(other, m.modTok); status != http.StatusNotFound {
		t.Fatalf("disconnect of a member not in the call = %d %s, want 404", status, m.e.ErrCode(body))
	}
	outsider, _ := m.e.NewUser("outsider")
	if status, body := m.move(outsider, m.to, m.modTok); status != http.StatusNotFound {
		t.Fatalf("move of a non-member = %d %s, want 404", status, m.e.ErrCode(body))
	}
	// A channel with no live call has nobody to move.
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.to.String()+"/voice/"+m.member.String()+"/disconnect",
		m.modTok, []any{}); status != http.StatusNotFound {
		t.Fatalf("disconnect from a channel with no call = %d %s, want 404", status, m.e.ErrCode(body))
	}
	if status, body := m.move(m.member, m.ch, m.modTok); status != http.StatusBadRequest {
		t.Fatalf("move into the same channel = %d %s, want 400", status, m.e.ErrCode(body))
	}
	m.nothingRemoved(t, "a move of nobody")
}

func TestADisconnectedMemberMayRejoinButStaysServerMuted(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.mustVoiceMod(t, m.member, 1, 0)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
		t.Fatalf("disconnect = %d %s", status, m.e.ErrCode(body))
	}
	if !removedDevice(m.stub, m.room, m.memberDev) {
		t.Fatal("the disconnect did not cut the member's device")
	}
	if pending, to := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 5 || to != nil {
		t.Fatalf("the disconnected device's snapshot = pending %d moved_to %v, want 5 and null", pending, to)
	}
	events, err := m.e.Repo.ListVoiceModerationEvents(t.Context(), m.cid, 0, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	last := events[len(events)-1]
	if last.Action != api.VoiceModDisconnect || last.ChannelID != m.ch || last.ToChannelID != nil || last.Target != m.member {
		t.Fatalf("the disconnect's event = %+v", last)
	}
	audit := voiceAudit(t, m.e)
	if i := slices.IndexFunc(audit, func(a store.AuditRow) bool { return a.Action == "voice.disconnect" }); i < 0 ||
		len(audit) != 2 || audit[i].Detail != m.cid.String()+" "+m.ch.String() || audit[i].Target != m.member.String() {
		t.Fatalf("audit = %+v, want voice.mute and one voice.disconnect detailed with the community and channel", audit)
	}
	if status, list := listVoiceMod(t, m.e, m.cid, m.memberTok); status != http.StatusOK || len(list) != 1 || list[0].Flags != 1 {
		t.Fatalf("voice moderation after the disconnect = %d %+v, want the mute kept", status, list)
	}
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", m.memberTok, []any{}); status != http.StatusOK {
		t.Fatalf("rejoin = %d %s, want 200", status, m.e.ErrCode(body))
	}
	if tok := m.stub.lastMint(); tok.Identity != m.memberDev.String() || hasMic(tok.Perm) {
		t.Fatalf("the rejoin token = %+v, want no microphone", tok)
	}
}

// The Bot is in scope: a moderator can disconnect it.
func TestTheBotCanBeDisconnected(t *testing.T) {
	e, ch, ownerTok, group, stub, _ := callEnvCalls(t, api.CallsConfig{LiveKitURL: testLiveKitURL})
	user, dev, token := readyCallBot(t, e, ch, group, ownerTok)
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", token, []any{}); status != http.StatusCreated {
		t.Fatalf("bot start = %d %s", status, e.ErrCode(body))
	}
	room := stub.lastMint().Room
	stub.setPresent(room, &livekit.ParticipantInfo{Identity: dev.String()})
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/voice/"+user.String()+"/disconnect", ownerTok,
		[]any{}); status != http.StatusNoContent {
		t.Fatalf("disconnect the Bot = %d %s", status, e.ErrCode(body))
	}
	if !removedDevice(stub, room, dev) {
		t.Fatal("the disconnect did not cut the Bot's device")
	}
}

// R21: the Bot's runtime does not follow moved_to, so a move of it is refused and changes nothing;
// a disconnect of it stays open (TestTheBotCanBeDisconnected).
func TestABotMoveIsRefusedAndRecordsNothing(t *testing.T) {
	e, ch, ownerTok, group, stub, _ := callEnvCalls(t, api.CallsConfig{LiveKitURL: testLiveKitURL})
	cid := ownerCommunityOf(t, e, ch)
	to, _, status := newChannel(t, e, cid, ownerTok, 1 /* voice */, 1, 2, "stage")
	if status != http.StatusCreated {
		t.Fatalf("stage channel = %d", status)
	}
	user, dev, token := readyCallBot(t, e, ch, group, ownerTok)
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", token, []any{}); status != http.StatusCreated {
		t.Fatalf("bot start = %d %s", status, e.ErrCode(body))
	}
	stub.setPresent(stub.lastMint().Room, &livekit.ParticipantInfo{Identity: dev.String()})
	status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/voice/"+user.String()+"/move", ownerTok, []any{to[:]})
	if status != http.StatusConflict || e.ErrCode(body) != "E_BOT_NOT_MOVABLE" {
		t.Fatalf("move the Bot = %d %s, want 409 E_BOT_NOT_MOVABLE", status, e.ErrCode(body))
	}
	if devices, identities := stub.removals(); len(devices) != 0 || len(identities) != 0 {
		t.Fatalf("a refused Bot move removed %v %v", devices, identities)
	}
	if got := voiceAudit(t, e); len(got) != 0 {
		t.Fatalf("a refused Bot move audited %+v", got)
	}
	if got, err := e.Repo.ListVoiceModerationEvents(t.Context(), cid, 0, 0, 100); err != nil || len(got) != 0 {
		t.Fatalf("a refused Bot move recorded %+v (%v)", got, err)
	}
}

// R-AW1: the AFK channel hosts no call, so a member moved there is not stranded trying to join one:
// the move marks them away as the sweep's move does, the snapshot names the AFK channel, and a
// start there stays refused.
func TestAMoveIntoTheAFKChannelMarksTheMemberAway(t *testing.T) {
	a := newAwayEnv(t)
	status, body := a.e.Do(http.MethodPost, "/v1/channels/"+a.ch.String()+"/voice/"+a.member.String()+"/move", a.ownerTok,
		[]any{a.afk[:]})
	if status != http.StatusNoContent {
		t.Fatalf("move into AFK = %d %s", status, a.e.ErrCode(body))
	}
	if !removedDevice(a.stub, a.room, a.memberDev) {
		t.Fatal("the move did not cut the member's device")
	}
	if pending, to := afkMovedTo(t, a.e, a.cid, a.memberTok); pending != 4 || to == nil || *to != a.afk {
		t.Fatalf("snapshot = pending %d moved_to %v, want 4 and the AFK channel", pending, to)
	}
	if !a.isAway(t, a.cid, a.member) {
		t.Fatalf("roster after the move = %v, want the member away", a.roster(t, a.cid))
	}
	if n := len(a.away.sent(a.cid, a.member)); n == 0 {
		t.Fatal("the AFK channel's audience heard no op 55 for the moved member")
	}
	if status, body := a.e.Do(http.MethodPost, "/v1/channels/"+a.afk.String()+"/calls", a.memberTok, []any{}); status != http.StatusForbidden {
		t.Fatalf("start in AFK after the move = %d %s, want 403", status, a.e.ErrCode(body))
	}
}

// recordFailRepo fails every write of a voice moderation event, in or out of a transaction.
type recordFailRepo struct{ store.Repository }

func (r recordFailRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(recordFailRepo{tx}) })
}

func (recordFailRepo) PutVoiceModerationEvent(context.Context, store.VoiceModerationEventRow) (int64, error) {
	return 0, errors.New("voice moderation record unavailable")
}

// Task 6 deferred minor (final wave): the cut into AFK has landed even when its records cannot be
// written, so the member is marked away regardless; only the answer reports the lost records.
func TestAMoveIntoTheAFKChannelMarksAwayEvenWhenItsRecordsFail(t *testing.T) {
	a := newAwayEnvRepo(t, func(r store.Repository) store.Repository { return recordFailRepo{r} })
	status, body := a.e.Do(http.MethodPost, "/v1/channels/"+a.ch.String()+"/voice/"+a.member.String()+"/move", a.ownerTok,
		[]any{a.afk[:]})
	if status != http.StatusInternalServerError {
		t.Fatalf("move into AFK with lost records = %d %s, want 500", status, a.e.ErrCode(body))
	}
	if !removedDevice(a.stub, a.room, a.memberDev) {
		t.Fatal("the move did not cut the member's device")
	}
	if !a.isAway(t, a.cid, a.member) {
		t.Fatalf("roster after the move = %v, want the member away", a.roster(t, a.cid))
	}
}

// A move does not lift a server deafen: the grant of the call the member joins next has neither
// subscribe, the microphone nor a share's audio.
func TestADeafenedMemberStaysDeafenedAfterAMove(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.mustVoiceMod(t, m.member, 0, 1)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move = %d %s", status, m.e.ErrCode(body))
	}
	group := seedCallGroup(t, m.e, m.to, m.cid, callGroupEpoch)
	seedLeaf(t, m.e, group, m.memberDev, 3, nil)
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.to.String()+"/calls", m.memberTok, []any{}); status != http.StatusCreated {
		t.Fatalf("join the destination = %d %s", status, m.e.ErrCode(body))
	}
	p := m.stub.lastMint()
	if p.Identity != m.memberDev.String() || p.Perm.GetCanSubscribe() || hasMic(p.Perm) ||
		hasSource(p.Perm, livekit.TrackSource_SCREEN_SHARE_AUDIO) {
		t.Fatalf("the destination's token = %+v, want no subscribe, no microphone and no screen audio", p)
	}
}

// An older client reads the first five elements as before and ignores the sixth.
func TestTheAFKSnapshotKeepsItsFirstFiveElements(t *testing.T) {
	m := newMoveEnv(t, 0)
	if status, body := m.move(m.member, m.to, m.modTok); status != http.StatusNoContent {
		t.Fatalf("move = %d %s", status, m.e.ErrCode(body))
	}
	status, body := m.e.Do(http.MethodGet, "/v1/communities/"+m.cid.String()+"/afk", m.memberTok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET afk = %d", status)
	}
	var raw []cbor.RawMessage
	mustUnmarshal(t, body, &raw)
	if len(raw) != 6 {
		t.Fatalf("snapshot has %d elements, want 6", len(raw))
	}
	var ch *id.ID
	var timeout, pending uint64
	var retired []cbor.RawMessage
	var away []awayEntry
	mustUnmarshal(t, raw[0], &ch)
	mustUnmarshal(t, raw[1], &timeout)
	mustUnmarshal(t, raw[2], &retired)
	mustUnmarshal(t, raw[3], &pending)
	mustUnmarshal(t, raw[4], &away)
	if ch == nil || *ch != m.afk || timeout != 60 || len(retired) != 0 || pending != 4 || len(away) != 0 {
		t.Fatalf("first five = %v %d %v %d %v, want the AFK channel, 60, [], 4, []", ch, timeout, retired, pending, away)
	}
}
