package gateway

import (
	"testing"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// `dillad admin user reset-password` runs in another process and can close or tell nothing. The sweep reads each session's
// row, and a reset that is new there is told once, to that device.
func TestASweepTellsADeviceThatItsPasswordWasReset(t *testing.T) {
	h := newSessionHarness(t)
	h.drainReady(t, h.conn)
	marker, err := payload("marker")
	if err != nil {
		t.Fatal(err)
	}
	now := h.clk.Now().Unix()
	first, second := now+3600, now+7200
	for _, step := range []struct {
		what  string
		reset *int64
		told  bool
	}{
		{"no reset", nil, false}, {"a reset", &first, true}, {"the same", &first, false}, {"a newer one", &second, true},
		{"a password of their own", nil, false}, {"a reset after that", &first, true},
	} {
		h.ledger.put(store.SessionRow{
			TokenHash: h.hash, DeviceID: h.device, UserID: id.New(), PasswordReset: step.reset,
			Created: now, Expires: now + 30*24*3600, IdleExpires: now + 30*24*3600,
		})
		h.gw.sweepSessions(t.Context())
		h.gw.DeliverDevice(h.device, Frame{Op: OpTyping, Payload: marker})
		in := h.waitFrame(t, h.device)
		if told := in.Op == OpAccountChanged; told != step.told {
			t.Fatalf("%s: told %v, want %v", step.what, told, step.told)
		}
		if !step.told {
			continue
		}
		var kind, version uint64
		if len(in.Payload) != 2 || cbor.Unmarshal(in.Payload[0], &kind) != nil || cbor.Unmarshal(in.Payload[1], &version) != nil || kind != 255 || version != 0 {
			t.Fatalf("%s: [%d, %d], want [255, 0]", step.what, kind, version)
		}
		if in := h.waitFrame(t, h.device); in.Op != OpTyping {
			t.Fatalf("%s: op %d after it, want the marker", step.what, in.Op)
		}
	}
}
