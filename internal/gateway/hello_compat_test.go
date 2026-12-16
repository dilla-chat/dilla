package gateway

import (
	"bytes"
	"errors"
	"net/http"
	"testing"

	"github.com/coder/websocket"
	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// alpha37Hello is the shipped wire-7 desktop's hello decoder (desktop-v0.2.0-alpha.37,
// clients/desktop/dilla-client/src/gateway/mod.rs HelloInfo::from_payload at cc849532e), kept
// exactly as strict: nine elements or a shape error. A shape error there is teardown(UNDECODABLE),
// a network-style retry, so the client would never reach its version check.
func alpha37Hello(p []cbor.RawMessage) (wire []uint64, err error) {
	if len(p) != 9 {
		return nil, errors.New("shape")
	}
	uints := func(raw cbor.RawMessage) ([]uint64, error) {
		var elems []cbor.RawMessage
		if cborx.ExpectMajor(raw, cborx.MajorArray) != nil || cborx.Unmarshal(raw, &elems) != nil {
			return nil, errors.New("shape")
		}
		out := make([]uint64, 0, len(elems))
		for _, e := range elems {
			v, err := rawUint(e)
			if err != nil {
				return nil, err
			}
			out = append(out, v)
		}
		return out, nil
	}
	for _, i := range []int{0, 1, 2} {
		if _, err := uints(p[i]); err != nil {
			return nil, err
		}
	}
	for _, i := range []int{3, 4, 6, 7, 8} {
		if _, err := rawUint(p[i]); err != nil {
			return nil, err
		}
	}
	var instance []byte
	if cborx.ExpectMajor(p[5], cborx.MajorBytes) != nil || cborx.Unmarshal(p[5], &instance) != nil {
		return nil, errors.New("shape")
	}
	return uints(p[0])
}

// alpha37Refusal is alpha.37's on_hello decision for its WIRE_PREFERENCE [7]: "upgrade" when every
// offered wire is newer (Refusal::UpgradeRequired, the "Update dilla" banner), "outdated" when every
// one is older, "" when it shares one.
func alpha37Refusal(offered []uint64) string {
	const own = 7
	newer, older := len(offered) > 0, len(offered) > 0
	for _, v := range offered {
		if v == own {
			return ""
		}
		newer = newer && v > own
		older = older && v < own
	}
	switch {
	case newer:
		return "upgrade"
	case older:
		return "outdated"
	default:
		return "unsupported"
	}
}

// Soundboard final review C1: a wire-8 dillad's hello must still decode in the shipped alpha.37
// desktop, whose decoder takes exactly nine elements, so that it reaches the version check and
// shows "Update dilla" instead of reconnecting forever. The hello is read off a real connection,
// and HelloPayload is pinned to the committed frames.json bytes the desktop's own tests read.
func TestAWireSevenDesktopDecodesTheWire8HelloAndIsAskedToUpdate(t *testing.T) {
	g := New(Options{WireVersions: []uint64{auth.WireVersion}, E2EEVersions: []uint64{1}, MediaVersions: []uint64{1}})
	c, ctx := dialGateway(t, g, &websocket.DialOptions{
		HTTPHeader:   http.Header{"Authorization": []string{"Bearer nobody"}},
		Subprotocols: []string{"dilla.v1"},
	})
	in := readWS(t, ctx, c)
	if in.Op != OpHello {
		t.Fatalf("first frame op %d, want hello", in.Op)
	}
	wire, err := alpha37Hello(in.Payload)
	if err != nil {
		t.Fatalf("alpha.37's strict decoder refused dillad's hello (%d elements): %v", len(in.Payload), err)
	}
	if auth.WireVersion != 10 || len(wire) != 1 || wire[0] != auth.WireVersion {
		t.Fatalf("hello offers wire %v, want [%d]", wire, auth.WireVersion)
	}
	if got := alpha37Refusal(wire); got != "upgrade" {
		t.Fatalf("alpha.37 decides %q on a wire-8 hello, want the update prompt", got)
	}

	// The committed vector is HelloPayload's own bytes, so the desktop's pinned decoder test
	// (dilla-client gateway::tests) reads what dillad sends.
	v := loadFrameVectors(t)
	var vector []byte
	for _, cs := range v.Cases {
		if cs.Name == "hello" {
			vector = mustHex(t, cs.Payload)
		}
	}
	instance := id.ID{}
	for i := range instance {
		instance[i] = 0x01
	}
	got, err := HelloPayload([]uint64{auth.WireVersion}, []uint64{1}, []uint64{1}, 30000, 131584, instance, 1, 300, 300)
	if err != nil {
		t.Fatal(err)
	}
	if vector == nil || !bytes.Equal(got, vector) {
		t.Fatalf("HelloPayload = %x, frames.json hello = %x", got, vector)
	}
}
