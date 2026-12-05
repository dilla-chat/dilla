package api_test

import (
	"net/http"
	"testing"
	"time"

	"github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The managed Bot is never moved to AFK and never listed as away: it sends no activity reports, so
// the idle timer would cut it mid-music.

// botMember adds a managed-Bot account (kind 1) with one device to the community and the call's room.
func botMember(t *testing.T, p *pendingEnv) (id.ID, id.ID, string) {
	t.Helper()
	uid := id.New()
	u := newAPITestUser(uid, "afkbot", p.e.Clk.Now().Unix())
	u.Kind = 1
	if err := p.e.Repo.CreateUser(t.Context(), u); err != nil {
		t.Fatal(err)
	}
	dev := id.New()
	d := newAPITestDevice(dev, uid, p.e.Clk.Now().Unix())
	d.DSKPub = uniqueAPITestDSK(t)
	if err := p.e.Repo.CreateDevice(t.Context(), d); err != nil {
		t.Fatal(err)
	}
	if err := p.e.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: p.cid, UserID: uid, Joined: 1}); err != nil {
		t.Fatal(err)
	}
	tok := "afk-bot-tok"
	p.e.sess[tok] = auth.Session{UserID: uid, DeviceID: dev, Scope: auth.ScopeEnrolled}
	p.stub.setPresent(p.room, &livekit.ParticipantInfo{Identity: dev.String()})
	return uid, dev, tok
}

func TestAFKSweepNeverMovesTheBotButStillMovesAMember(t *testing.T) {
	p := newPendingEnv(t)
	_, botDev, _ := botMember(t, p)
	p.stub.setPresent(p.room, &livekit.ParticipantInfo{Identity: botDev.String()},
		&livekit.ParticipantInfo{Identity: p.memberDev.String()})
	p.calls.Admitted(t.Context(), p.room, botDev, false)
	p.calls.Admitted(t.Context(), p.room, p.memberDev, false)
	p.e.Clk.Advance(61 * time.Second)
	p.calls.SweepAFK(t.Context())
	if !removedDevice(p.stub, p.room, p.memberDev) {
		t.Fatal("the idle member was not moved")
	}
	if removedDevice(p.stub, p.room, botDev) {
		t.Fatal("the managed Bot was moved to AFK")
	}
	p.e.Clk.Advance(time.Hour)
	p.calls.SweepAFK(t.Context())
	if removedDevice(p.stub, p.room, botDev) {
		t.Fatal("the managed Bot was moved to AFK later")
	}
}

func TestAFKNeverMarksTheBotAwayButStillMarksAMember(t *testing.T) {
	a := newAwayEnv(t)
	bot, botDev, botTok := botMember(t, a.pendingEnv)
	path := "/v1/communities/" + a.cid.String() + "/afk/away"
	if status, body := a.e.Do(http.MethodPut, path, botTok, []any{}); status != http.StatusNoContent {
		t.Fatalf("Bot PUT away = %d (%x)", status, body)
	}
	if a.isAway(t, a.cid, bot) {
		t.Fatal("PUT away listed the Bot as away")
	}
	if removedDevice(a.stub, a.room, botDev) {
		t.Fatal("PUT away cut the Bot")
	}
	a.calls.MarkAwayForTest(t.Context(), a.cid, bot)
	if a.isAway(t, a.cid, bot) {
		t.Fatal("a mark listed the Bot as away")
	}
	if status, _ := a.e.Do(http.MethodPut, path, a.memberTok, []any{}); status != http.StatusNoContent {
		t.Fatalf("member PUT away = %d", status)
	}
	if !a.isAway(t, a.cid, a.member) {
		t.Fatal("a normal member was not marked away")
	}
}
