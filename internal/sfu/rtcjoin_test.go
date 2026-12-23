package sfu

import (
	"bytes"
	"compress/gzip"
	"encoding/base64"
	"errors"
	"net/http"
	"net/url"
	"testing"

	"github.com/livekit/protocol/livekit"
	"google.golang.org/protobuf/proto"
)

// The /rtc gate admits exactly the signalling protocols dilla's clients speak: 17 (server-sdk-go) and
// 18 (livekit-client 2.26.3, and the desktop's livekit 0.11.0 Rust SDK, livekit-signaling 0.2.0).
// A neighbour of either, and a value that does not parse, is refused before LiveKit labels a metric.
func TestCheckClientAdmitsExactlyTheProtocolsDillaClientsSpeak(t *testing.T) {
	if ClientProtocols() != [2]int32{17, 18} {
		t.Fatalf("ClientProtocols() = %v, want [17 18]", ClientProtocols())
	}
	for _, p := range []int32{17, 18} {
		if err := (Join{Protocol: p}).CheckClient(); err != nil {
			t.Errorf("protocol %d refused: %v", p, err)
		}
	}
	for _, p := range []int32{0, 16, 19, -17} {
		if err := (Join{Protocol: p}).CheckClient(); !errors.Is(err, ErrClientProtocol) {
			t.Errorf("protocol %d: got %v, want ErrClientProtocol", p, err)
		}
	}
	// The v0 query form: an unparsable `protocol` reads as 0, which is refused.
	for _, raw := range []string{"17", "18", "seventeen", "17.0", "", "99999999999"} {
		j, err := ReadJoin(url.Values{"protocol": {raw}})
		if err != nil {
			t.Fatalf("ReadJoin(%q): %v", raw, err)
		}
		admitted := j.CheckClient() == nil
		if want := raw == "17" || raw == "18"; admitted != want {
			t.Errorf("protocol=%q admitted %v, want %v", raw, admitted, want)
		}
	}
	// The v1 SDK enum: the Rust SDK (the desktop) and the JS SDK (the web client) are LiveKit's own
	// values; a value the enum does not name is refused.
	for _, sdk := range []livekit.ClientInfo_SDK{livekit.ClientInfo_RUST, livekit.ClientInfo_JS, livekit.ClientInfo_GO} {
		if err := (Join{Protocol: 18, SDK: sdk}).CheckClient(); err != nil {
			t.Errorf("sdk %v refused: %v", sdk, err)
		}
	}
	if err := (Join{Protocol: 18, SDK: 999}).CheckClient(); !errors.Is(err, ErrClientProtocol) {
		t.Errorf("sdk 999: got %v, want ErrClientProtocol", err)
	}
}

// LiveKit 1.14 decodes the wrapped join request and the join request inside it against a decode
// budget (utils.UnmarshalProtoBounded at http.DefaultMaxHeaderBytes): a join request with more
// fields than the budget is refused with a 400, even when it fits the size bounds. ReadJoin applies
// the same budget, so the gate refuses what LiveKit would, before it records an admission. A gzip
// payload of 200 000 empty track requests decompresses to about 600 KB, under the size bound, and is
// over the 131 072-field budget; ten of them pass.
func TestReadJoinRefusesAJoinRequestOverLiveKitsDecodeBudget(t *testing.T) {
	wrap := func(tracks int) url.Values {
		jr := &livekit.JoinRequest{Reconnect: true, ClientInfo: &livekit.ClientInfo{Protocol: 17}}
		for range tracks {
			jr.AddTrackRequests = append(jr.AddTrackRequests, &livekit.AddTrackRequest{})
		}
		inner, err := proto.Marshal(jr)
		if err != nil {
			t.Fatal(err)
		}
		var buf bytes.Buffer
		zw := gzip.NewWriter(&buf)
		if _, err := zw.Write(inner); err != nil {
			t.Fatal(err)
		}
		if err := zw.Close(); err != nil {
			t.Fatal(err)
		}
		if len(inner) >= http.DefaultMaxHeaderBytes {
			t.Fatalf("the join request is %d bytes, past the size bound the test is not about", len(inner))
		}
		outer, err := proto.Marshal(&livekit.WrappedJoinRequest{Compression: livekit.WrappedJoinRequest_GZIP, JoinRequest: buf.Bytes()})
		if err != nil {
			t.Fatal(err)
		}
		return url.Values{"join_request": {base64.URLEncoding.EncodeToString(outer)}}
	}
	j, err := ReadJoin(wrap(10))
	if err != nil || !j.Resume || j.Protocol != 17 {
		t.Fatalf("ReadJoin(10 tracks) = %+v, %v; want a protocol-17 resume", j, err)
	}
	if _, err := ReadJoin(wrap(200_000)); !errors.Is(err, ErrBadJoinRequest) {
		t.Fatalf("ReadJoin(200 000 tracks) = %v, want ErrBadJoinRequest", err)
	}
}
