package api_test

import (
	"net/http"
	"testing"
	"time"
)

// start mints the member a token for the call in m.ch.
func (m *moveEnv) start(t *testing.T) {
	t.Helper()
	if status, body := m.e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", m.memberTok, []any{}); status != http.StatusOK {
		t.Fatalf("start = %d %s", status, m.e.ErrCode(body))
	}
}

// A moderator's move or disconnect holds: a token minted before it admits the device to that call no more, also as a
// resume. A token minted after it does, so the person may come back by choosing to.
func TestATokenFromBeforeAModeratorsCutAdmitsNobody(t *testing.T) {
	for _, c := range []struct {
		name string
		cut  func(m *moveEnv) (int, []byte)
	}{
		{"disconnect", func(m *moveEnv) (int, []byte) { return m.disconnect(m.member, m.modTok) }},
		{"move", func(m *moveEnv) (int, []byte) { return m.move(m.member, m.to, m.modTok) }},
	} {
		t.Run(c.name, func(t *testing.T) {
			m := newMoveEnv(t, 0)
			m.start(t)
			if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
				t.Fatalf("before the cut: %v", err)
			}
			m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
			m.e.Clk.Advance(time.Second)
			if status, body := c.cut(m); status != http.StatusNoContent {
				t.Fatalf("%s = %d %s", c.name, status, m.e.ErrCode(body))
			}
			m.e.Clk.Advance(time.Second)
			if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); codeOf(err) != "E_FORBIDDEN" {
				t.Fatalf("the token from before the cut: %v, want E_FORBIDDEN", err)
			}
			if pending, _ := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 4 && pending != 5 {
				t.Fatalf("after the refusal the snapshot says %d, want the cut's reason still", pending)
			}
			m.start(t)
			if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
				t.Fatalf("a token minted after the cut: %v, want it admitted", err)
			}
		})
	}
}

// Only a moderator's move or disconnect is looked at. A cut for another reason, here the person's own choice of AFK,
// lets the token they hold in again.
func TestATokenFromBeforeAnotherCutStillAdmits(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.start(t)
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	m.e.Clk.Advance(time.Second)
	if status, body := m.e.Do(http.MethodPut, "/v1/communities/"+m.cid.String()+"/afk/away", m.memberTok, []any{}); status != http.StatusNoContent {
		t.Fatalf("away = %d %s", status, m.e.ErrCode(body))
	}
	if pending, _ := afkMovedTo(t, m.e, m.cid, m.memberTok); pending != 2 {
		t.Fatalf("the snapshot says %d, want 2 (the person chose AFK)", pending)
	}
	m.e.Clk.Advance(time.Second)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
		t.Fatalf("the token from before the person's own cut: %v, want it admitted", err)
	}
}

// However often the device resumed before the cut, the token it holds is from before it.
func TestManyResumesDoNotMakeAnOldTokenNew(t *testing.T) {
	m := newMoveEnv(t, 0)
	m.start(t)
	m.calls.Admitted(t.Context(), m.room, m.memberDev, false)
	for range 6 {
		m.e.Clk.Advance(time.Second)
		if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); err != nil {
			t.Fatal(err)
		}
		m.calls.Admitted(t.Context(), m.room, m.memberDev, true)
	}
	m.e.Clk.Advance(time.Second)
	if status, body := m.disconnect(m.member, m.modTok); status != http.StatusNoContent {
		t.Fatalf("disconnect = %d %s", status, m.e.ErrCode(body))
	}
	m.e.Clk.Advance(time.Second)
	if _, err := m.calls.AdmitRoom(t.Context(), m.room, m.memberDev); codeOf(err) != "E_FORBIDDEN" {
		t.Fatalf("after six resumes the old token: %v, want E_FORBIDDEN", err)
	}
}
