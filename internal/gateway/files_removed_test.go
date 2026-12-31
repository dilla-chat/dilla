package gateway

import (
	"errors"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// Op 23 files_removed is a one-element frame of a group, sequenced and replayed; a client op 23 is E_FRAME_TYPE.
func TestFilesRemovedIsAGroupsReplayedServerFrame(t *testing.T) {
	spec := opSpecs[OpFilesRemoved]
	if OpFilesRemoved != 23 || spec.elements != 1 || spec.fromClient || !spec.grouped || !spec.replayable || !spec.notToBots {
		t.Fatalf("op %d's catalogue entry = %+v, want op 23: one element, server-to-client, grouped, replayable, not to Bots", OpFilesRemoved, spec)
	}
	if opLabel(OpFilesRemoved) != "files_removed" {
		t.Fatalf("op 23 is named %q", opLabel(OpFilesRemoved))
	}
	for op, other := range opSpecs {
		if other.notToBots && op != OpFilesRemoved {
			t.Errorf("op %d is kept from Bots too", op)
		}
	}
	p, err := FilesRemovedPayload(3)
	if err != nil {
		t.Fatal(err)
	}
	group := id.New()
	client, err := cborx.MarshalFrame(uint64(OpFilesRemoved), 1, &group, p)
	if err != nil {
		t.Fatal(err)
	}
	var fe *FrameError
	if _, err := Decode(client, 16384); !errors.As(err, &fe) || fe.Code != "E_FRAME_TYPE" {
		t.Fatalf("a client op 23 = %v, want E_FRAME_TYPE", err)
	}
}

// sequencedFrame reads one frame from sink, with its group, and its sequence number.
func sequencedFrame(t *testing.T, sink *recordingSink) (Inbound, uint64) {
	t.Helper()
	select {
	case raw := <-sink.frames:
		in, err := decodeAny(raw)
		var elements []cbor.RawMessage
		var n uint64
		if err != nil || cborx.Unmarshal(raw, &elements) != nil || len(elements) != 4 ||
			cborx.Unmarshal(elements[1], &n) != nil || cborx.Unmarshal(elements[2], &in.GroupID) != nil {
			t.Fatalf("frame %x: %v", raw, err)
		}
		return in, n
	case <-time.After(2 * time.Second):
		t.Fatal("no frame")
		return Inbound{}, 0
	}
}

// An older Bot ends its connection on an opcode it does not know, so the managed Bot's connection gets no files_removed
// although its device is in the group. Its sequence numbers have no gap by it.
func TestFilesRemovedFrameSkipsBots(t *testing.T) {
	h := newHarness(t)
	person, bot, group := id.New(), id.New(), id.New()
	personConn := h.connect(t, person)
	botConn := h.connectBot(t, bot, nil)
	botSink := h.sink(botConn)
	h.drainReady(t, personConn)
	_, ready := sequencedFrame(t, botSink)
	h.gw.SetGroupMembers(group, []id.ID{person, bot})

	removed, err := FilesRemovedPayload(3)
	if err != nil {
		t.Fatal(err)
	}
	deleted, err := MessageDeletedPayload(7, 9)
	if err != nil {
		t.Fatal(err)
	}
	h.gw.DeliverGroup(group, Frame{Op: OpFilesRemoved, GroupID: &group, Payload: removed, Replay: true})
	h.gw.DeliverGroup(group, Frame{Op: OpMessageDeleted, GroupID: &group, Payload: deleted, Replay: true})

	first, n := sequencedFrame(t, h.sink(personConn))
	var revision uint64
	if first.Op != OpFilesRemoved || n == 0 || first.GroupID == nil || *first.GroupID != group || len(first.Payload) != 1 ||
		cborx.Unmarshal(first.Payload[0], &revision) != nil || revision != 3 {
		t.Fatalf("the member's first frame = %+v at n %d, want files_removed [3] with a sequence number", first, n)
	}
	if second, next := sequencedFrame(t, h.sink(personConn)); second.Op != OpMessageDeleted || next != n+1 {
		t.Fatalf("the member's second frame = op %d at n %d, want message.deleted at n %d", second.Op, next, n+1)
	}
	if only, next := sequencedFrame(t, botSink); only.Op != OpMessageDeleted || next != ready+1 {
		t.Fatalf("the Bot's first frame = op %d at n %d, want message.deleted at n %d", only.Op, next, ready+1)
	}
	if !botConn.isBot {
		t.Fatal("the connection is not the managed Bot's, so this test shows nothing")
	}
}
