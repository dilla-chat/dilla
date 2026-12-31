package api_test

import (
	"log/slog"
	"net/http"
	"testing"
	"time"

	"github.com/livekit/protocol/livekit"
	"github.com/livekit/protocol/webhook"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
)

// cutsOf counts the SFU removals of the member's device from the call's room.
func (m *moveEnv) cutsOf() int {
	n := 0
	for _, r := range deviceRemovals(m.stub) {
		if r[0] == m.room && r[1] == m.memberDev.String() {
			n++
		}
	}
	return n
}

// The /rtc gate let the device's join through just before a moderator's cut, and LiveKit lets it in only after the cut
// found nobody to remove: the join is cut again. A join with a token minted after the cut stays.
func TestAJoinThatTheGatePassedBeforeACutIsCutWhenItLands(t *testing.T) {
	m := newMoveEnv(t, 0)
	events := api.NewCallEvents(m.e.Repo, api.NewResolver(m.e.Repo), &callDS{repo: m.e.Repo}, m.stub, m.calls, &voiceGW{},
		m.e.Clk, slog.New(slog.DiscardHandler))
	joined := func() {
		t.Helper()
		events.Handle(t.Context(), &livekit.WebhookEvent{Event: webhook.EventParticipantJoined, Id: "EV_" + id.New().String(),
			Room: &livekit.Room{Name: m.room}, Participant: &livekit.ParticipantInfo{Identity: m.memberDev.String()}})
		events.FlushAnnouncements()
	}
	m.start(t)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
		t.Fatal(err)
	}
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	m.e.Clk.Advance(time.Second)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
		t.Fatalf("disconnect = %d %s", status, m.e.ErrCode(body))
	}
	before := m.cutsOf()
	joined()
	if got := m.cutsOf() - before; got != 1 {
		t.Fatalf("the join that landed after the cut was cut %d times, want once", got)
	}
	m.e.Clk.Advance(time.Second)
	m.start(t)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
		t.Fatal(err)
	}
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	before = m.cutsOf()
	joined()
	if got := m.cutsOf() - before; got != 0 {
		t.Fatalf("a join with a token minted after the cut was cut %d times, want none", got)
	}
}

// The cut lands between the gate's check and its record of the admission (the proxy's own checks): the record does not
// count as a token from after the cut, the reason stays, and the join is cut again when it lands.
func TestACutBetweenTheGateAndItsRecordStillHolds(t *testing.T) {
	m := newMoveEnv(t, 0)
	events := api.NewCallEvents(m.e.Repo, api.NewResolver(m.e.Repo), &callDS{repo: m.e.Repo}, m.stub, m.calls, &voiceGW{},
		m.e.Clk, slog.New(slog.DiscardHandler))
	m.start(t)
	m.e.Clk.Advance(time.Second)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
		t.Fatal(err)
	}
	m.e.Clk.Advance(time.Second)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
		t.Fatalf("disconnect = %d %s", status, m.e.ErrCode(body))
	}
	m.e.Clk.Advance(time.Second)
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	if pending, _ := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 5 {
		t.Fatalf("after the record the snapshot says %d, want 5 still", pending)
	}
	before := m.cutsOf()
	events.Handle(t.Context(), &livekit.WebhookEvent{Event: webhook.EventParticipantJoined, Id: "EV_" + id.New().String(),
		Room: &livekit.Room{Name: m.room}, Participant: &livekit.ParticipantInfo{Identity: m.memberDev.String()}})
	events.FlushAnnouncements()
	if got := m.cutsOf() - before; got != 1 {
		t.Fatalf("the join was cut %d times when it landed, want once", got)
	}
}

// The cut lands while the gate's admission is being recorded, after the record: it is newer than the record, so its
// reason stays and the join is cut again when it lands.
func TestACutWhileTheAdmissionIsRecordedStillHolds(t *testing.T) {
	m := newMoveEnv(t, 0)
	events := api.NewCallEvents(m.e.Repo, api.NewResolver(m.e.Repo), &callDS{repo: m.e.Repo}, m.stub, m.calls, &voiceGW{},
		m.e.Clk, slog.New(slog.DiscardHandler))
	m.start(t)
	m.e.Clk.Advance(time.Second)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
		t.Fatal(err)
	}
	m.calls.SetAFKHookForTest(func(stage string) {
		if stage != "admitted" {
			return
		}
		m.calls.SetAFKHookForTest(nil)
		m.e.Clk.Advance(time.Second)
		if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
			t.Errorf("disconnect = %d %s", status, m.e.ErrCode(body))
		}
	})
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	if pending, _ := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 5 {
		t.Fatalf("after the record the snapshot says %d, want 5 still", pending)
	}
	before := m.cutsOf()
	events.Handle(t.Context(), &livekit.WebhookEvent{Event: webhook.EventParticipantJoined, Id: "EV_" + id.New().String(),
		Room: &livekit.Room{Name: m.room}, Participant: &livekit.ParticipantInfo{Identity: m.memberDev.String()}})
	events.FlushAnnouncements()
	if got := m.cutsOf() - before; got != 1 {
		t.Fatalf("the join was cut %d times when it landed, want once", got)
	}
}
