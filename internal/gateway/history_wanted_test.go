package gateway

import (
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/cborx"
)

// Part C wave 4 (Task 20): op 22 history_wanted is a five-element, ungrouped, never-replayed server
// frame, encoded with n = 0 whatever n is passed; a client op 22 is E_FRAME_TYPE.
func TestHistoryWantedIsAFiveElementServerFrameNeverReplayed(t *testing.T) {
	spec, ok := opSpecs[OpHistoryWanted]
	if !ok || OpHistoryWanted != 22 {
		t.Fatalf("op 22 is %d in the catalogue: %v", OpHistoryWanted, ok)
	}
	if spec.elements != 5 || spec.fromClient || spec.grouped || spec.replayable {
		t.Fatalf("op 22's catalogue entry = %+v, want five elements, server-to-client, ungrouped, not replayable", spec)
	}
	if opLabel(OpHistoryWanted) != "history_wanted" {
		t.Fatalf("op 22 is named %q", opLabel(OpHistoryWanted))
	}
	p, err := payload([]byte{1}, []byte{2}, []byte{3}, []byte{4}, uint64(9))
	if err != nil {
		t.Fatal(err)
	}
	b, err := Encode(Frame{Op: OpHistoryWanted, Payload: p}, 41)
	if err != nil {
		t.Fatalf("Encode: %v", err)
	}
	var elems []any
	if err := cborx.Unmarshal(b, &elems); err != nil || len(elems) != 4 || elems[1] != uint64(0) || elems[2] != nil {
		t.Fatalf("encoded op 22 = %v (%v), want [22, 0, null, payload]", elems, err)
	}
	client, err := cborx.MarshalFrame(uint64(OpHistoryWanted), 1, nil, p)
	if err != nil {
		t.Fatal(err)
	}
	var fe *FrameError
	if _, err := Decode(client, 16384); !errors.As(err, &fe) || fe.Code != "E_FRAME_TYPE" {
		t.Fatalf("a client op 22 = %v, want E_FRAME_TYPE", err)
	}
}
