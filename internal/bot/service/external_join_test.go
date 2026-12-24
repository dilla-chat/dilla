package service

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

type leafProbe struct {
	err   error
	reads []string
}

func (p *leafProbe) GroupPage(_ context.Context, _ id.ID, kind string, from, limit uint64) (client.Page, error) {
	if from == 1 && limit == 1 {
		p.reads = append(p.reads, kind)
	}
	return client.Page{}, p.err
}

// GroupLeafHeld is the one leaf probe of the text resync (TestALeafGoneOnTheProbeForgetsTheGroup) and of the music
// call join (cmd/dillabot, TestMusicCallResumeForgetsOnlyDefinitivelyRemovedLeaf). Both need the same rule, so the
// probe takes no parameter; this table is that rule.
func TestGroupLeafHeld(t *testing.T) {
	for _, tc := range []struct {
		name    string
		err     error
		held    bool
		wantErr bool
	}{
		{name: "served", held: true},
		{name: "pruned: only a member's read is answered so", err: &client.APIError{Status: 410, Code: "E_PRUNED"}, held: true},
		{name: "pruned, whatever the status", err: &client.APIError{Status: 409, Code: "E_PRUNED"}, held: true},
		{name: "the leaf is gone", err: &client.APIError{Status: 404, Code: "E_NOT_FOUND"}},
		{name: "a 404 that is not the server's E_NOT_FOUND proves nothing", err: &client.APIError{Status: 404, Code: "E_HTTP_ERROR"}, wantErr: true},
		{name: "forbidden proves nothing", err: &client.APIError{Status: 403, Code: "E_FORBIDDEN"}, wantErr: true},
		{name: "unavailable proves nothing", err: &client.APIError{Status: 503, Code: "E_UNAVAILABLE"}, wantErr: true},
		{name: "a failed request proves nothing", err: errors.New("request failed"), wantErr: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			probe := &leafProbe{err: tc.err}
			held, err := GroupLeafHeld(context.Background(), probe, membershipID(4))
			if held != tc.held || (err != nil) != tc.wantErr {
				t.Fatalf("held %v, error %v; want held %v, an error %v", held, err, tc.held, tc.wantErr)
			}
			if tc.wantErr && !errors.Is(err, tc.err) {
				t.Fatalf("error %v, want the probe's own failure", err)
			}
			if len(probe.reads) != 1 || probe.reads[0] != "handshakes" {
				t.Fatalf("reads %v, want one handshake from sequence 1", probe.reads)
			}
		})
	}
}

// native.DecodeExternalJoin is the one decoder of a staged external join (Task 14): the native layer's own calls, the
// text resync's resume (TestAResyncLostReplyResumesTheSameIntent) and the music call join's all read the body there.
func TestTheOneDecoderOfAStagedExternalJoin(t *testing.T) {
	encode := func(v any) []byte {
		b, err := cborx.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	body := encode([]any{[]byte{0xC0, 1}, []byte{0x61, 2}})
	got, err := native.DecodeExternalJoin(body)
	if err != nil || !bytes.Equal(got.Commit, []byte{0xC0, 1}) || !bytes.Equal(got.GroupInfo, []byte{0x61, 2}) {
		t.Fatalf("decoded %+v, %v", got, err)
	}
	for name, bad := range map[string][]byte{
		"empty":               nil,
		"not CBOR":            {0xFF},
		"one element":         encode([]any{[]byte{1}}),
		"three elements":      encode([]any{[]byte{1}, []byte{2}, []byte{3}}),
		"an empty commit":     encode([]any{[]byte{}, []byte{2}}),
		"an empty info":       encode([]any{[]byte{1}, []byte{}}),
		"a commit as text":    encode([]any{"commit", []byte{2}}),
		"an info as a number": encode([]any{[]byte{1}, uint64(2)}),
	} {
		t.Run(name, func(t *testing.T) {
			if got, err := native.DecodeExternalJoin(bad); err == nil {
				t.Fatalf("decoded %+v, want an error", got)
			}
		})
	}
}
