package gatewayclient

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/cborx"
)

// The instance sends files_removed to no Bot, but another one might: the Bot takes the frame for what it is, one with
// a sequence number that it counts and acknowledges, and never as a fault that ends its connection.
func TestBotDropsFilesRemoved(t *testing.T) {
	group := make([]byte, 16)
	group[0] = 1
	frame := func(n uint64, group any, payload ...any) []byte {
		t.Helper()
		raw, err := cborx.Marshal([]any{uint64(23), n, group, payload})
		if err != nil {
			t.Fatal(err)
		}
		return raw
	}
	got, err := DecodeServerFrame(frame(12, group, uint64(3)), MaxGatewayFrameBytes)
	if err != nil {
		t.Fatalf("files_removed ends the Bot's connection: %v", err)
	}
	if got.Op != opFilesRemoved || got.N != 12 || got.MessageDeleted != nil || got.MessageCT != nil || got.MessagePlain != nil {
		t.Fatalf("files_removed decodes to %+v, want its opcode and sequence number and nothing to act on", got)
	}
	c := &Client{events: make(chan Delivery, 1), streamID: 1, state: resumeState{ack: 11}, ackAvailable: make(map[uint64][32]byte)}
	if queued, err := c.enqueueEvent(got, []byte{1}); err != nil || !queued {
		t.Fatalf("files_removed is not counted: %t, %v", queued, err)
	}
	if err := (<-c.events).Ack(); err != nil {
		t.Fatalf("acknowledge files_removed: %v", err)
	}
	for what, raw := range map[string][]byte{
		"revision 0":         frame(12, group, uint64(0)),
		"no sequence number": frame(0, group, uint64(3)),
		"no group":           frame(12, nil, uint64(3)),
		"two elements":       frame(12, group, uint64(3), uint64(4)),
	} {
		if _, err := DecodeServerFrame(raw, MaxGatewayFrameBytes); err == nil {
			t.Errorf("files_removed with %s was accepted", what)
		}
	}
}
