package gateway

import (
	"testing"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/id"
)

// Part C: op 13 account_changed reaches every connection of the user's other devices, unsequenced
// (n = 0, not replayed), and never the writing device's own connection or another user's.
func TestAccountChangedReachesOnlyTheUsersOtherDevices(t *testing.T) {
	h := newHarness(t)
	user := id.New()
	writer, laptop, phone, stranger := id.New(), id.New(), id.New(), id.New()
	for _, c := range []*conn{
		h.connectAs(t, user, writer), h.connectAs(t, user, laptop), h.connectAs(t, user, phone),
		h.connectAs(t, id.New(), stranger),
	} {
		h.drainReady(t, c)
	}

	p, err := payload(uint64(5), uint64(3))
	if err != nil {
		t.Fatal(err)
	}
	h.gw.DeliverUserExcept(user, writer, Frame{Op: OpAccountChanged, Payload: p})
	for _, device := range []id.ID{laptop, phone} {
		in := h.waitFrame(t, device)
		if in.Op != OpAccountChanged || in.GroupID != nil || len(in.Payload) != 2 {
			t.Fatalf("device %s got op %d group %v payload %d elements, want account_changed [kind, version]", device, in.Op, in.GroupID, len(in.Payload))
		}
		var kind, version uint64
		if cbor.Unmarshal(in.Payload[0], &kind) != nil || cbor.Unmarshal(in.Payload[1], &version) != nil || kind != 5 || version != 3 {
			t.Fatalf("device %s got [%d, %d], want [5, 3]", device, kind, version)
		}
	}
	// The writer and the stranger got nothing: the next frame each sees is a marker sent after.
	marker, err := payload("marker")
	if err != nil {
		t.Fatal(err)
	}
	for _, device := range []id.ID{writer, stranger} {
		h.gw.DeliverDevice(device, Frame{Op: OpTyping, Payload: marker})
		if in := h.waitFrame(t, device); in.Op != OpTyping {
			t.Fatalf("device %s saw op %d before the marker, want nothing before it", device, in.Op)
		}
	}
	if opLabel(OpAccountChanged) != "account_changed" {
		t.Fatalf("op 13 is named %q", opLabel(OpAccountChanged))
	}
}
