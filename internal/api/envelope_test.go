package api_test

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// env9 builds an envelope of the given type with the given body and lists.
func env9(typ uint8, body string, atts []api.Attachment, prevs []api.Preview) []byte {
	e := []any{
		uint64(1), id.New(), uint64(typ), nil, nil, body,
		attsToAny(atts), prevsToAny(prevs), make([]byte, 32),
	}
	b, err := cborx.Marshal(e)
	if err != nil {
		panic(err)
	}
	return b
}

// envRef is env9 with reply_to naming a readable channel's seq (P2-D15): a
// big-endian uint64 in the low eight bytes, the high eight zero.
func envRef(typ uint8, body string, seq uint64) []byte {
	b, err := cborx.Marshal([]any{
		uint64(1), id.New(), uint64(typ), nil, seqRef(seq), body, []any{}, []any{}, bytes.Repeat([]byte{0x0b}, 32),
	})
	if err != nil {
		panic(err)
	}
	return b
}

func seqRef(seq uint64) id.ID {
	var ref id.ID
	binary.BigEndian.PutUint64(ref[8:], seq)
	return ref
}

func TestEveryTightenedLimitIsEnforced(t *testing.T) {
	big := func(n int) string { return strings.Repeat("a", n) }
	att := func(mime string, thumb int) api.Attachment {
		return api.Attachment{
			BlobID: make([]byte, 32), Key: make([]byte, 32), Nonce: make([]byte, 12),
			Size: 1, Mime: mime, Thumb: make([]byte, thumb),
		}
	}
	named := func(n int) api.Attachment { a := att("image/png", 0); a.Name = big(n); return a }
	prev := func(url, title, desc string, img int) api.Preview {
		return api.Preview{URL: url, Title: title, Description: desc, Image: make([]byte, img)}
	}
	ok := att("image/png", 8192)
	okPrev := prev("https://x", "t", "d", 16384)

	cases := []struct {
		name string
		b    []byte
		code string
	}{
		{"name 255 is allowed", env9(0, "hi", []api.Attachment{named(255)}, nil), ""},
		{"name 256 is refused", env9(0, "hi", []api.Attachment{named(256)}, nil), "E_ENVELOPE_LIMIT"},
		{"mime 255 is allowed", env9(0, "hi", []api.Attachment{att(big(255), 0)}, nil), ""},
		{"mime 256 is refused", env9(0, "hi", []api.Attachment{att(big(256), 0)}, nil), "E_ENVELOPE_LIMIT"},
		{"thumb 8192 is allowed", env9(0, "hi", []api.Attachment{ok}, nil), ""},
		{"thumb 8193 is refused", env9(0, "hi", []api.Attachment{att("image/png", 8193)}, nil), "E_ENVELOPE_LIMIT"},
		{"10 attachments are allowed", env9(0, "hi", []api.Attachment{ok, ok, ok, ok, ok, ok, ok, ok, ok, ok}, nil), ""},
		{"11 attachments are refused", env9(0, "hi", []api.Attachment{ok, ok, ok, ok, ok, ok, ok, ok, ok, ok, ok}, nil), "E_ENVELOPE_LIMIT"},
		{"2 previews are allowed", env9(0, "hi", nil, []api.Preview{okPrev, okPrev}), ""},
		{"3 previews are refused", env9(0, "hi", nil, []api.Preview{okPrev, okPrev, okPrev}), "E_ENVELOPE_LIMIT"},
		{"url 2048 is allowed", env9(0, "hi", nil, []api.Preview{prev(big(2048), "t", "d", 0)}), ""},
		{"url 2049 is refused", env9(0, "hi", nil, []api.Preview{prev(big(2049), "t", "d", 0)}), "E_ENVELOPE_LIMIT"},
		{"title 257 is refused", env9(0, "hi", nil, []api.Preview{prev("u", big(257), "d", 0)}), "E_ENVELOPE_LIMIT"},
		{"description 1025 is refused", env9(0, "hi", nil, []api.Preview{prev("u", "t", big(1025), 0)}), "E_ENVELOPE_LIMIT"},
		{"preview image 16385 is refused", env9(0, "hi", nil, []api.Preview{prev("u", "t", "d", 16385)}), "E_ENVELOPE_LIMIT"},
		{"body 4000 for type 0 is allowed", env9(0, big(4000), nil, nil), ""},
		{"body 16000 for type 0 is allowed", env9(0, big(16000), nil, nil), ""},
		{"body 16001 for type 0 is refused", env9(0, big(16001), nil, nil), "E_ENVELOPE_LIMIT"},
		{"body 4000 for an edit is allowed", envRef(1, big(4000), 1), ""},
		{"body 4001 for an edit is refused", envRef(1, big(4001), 1), "E_ENVELOPE_LIMIT"},
		{"body 32 for a reaction is allowed", envRef(3, big(32), 1), ""},
		{"body 33 for a reaction is refused", env9(3, big(33), nil, nil), "E_ENVELOPE_LIMIT"},
		{"a delete with a body is refused", env9(2, "x", nil, nil), "E_ENVELOPE_LIMIT"},
		{"a pin with a body is refused", env9(5, "x", nil, nil), "E_ENVELOPE_LIMIT"},
		{"an unpin with a body is refused", env9(6, "x", nil, nil), "E_ENVELOPE_LIMIT"},
		{"body 160 for a history envelope is allowed", histEnv(histBody160, []api.Attachment{histPart()}), ""},
		{"body 161 for a history envelope is refused", histEnv(histBody160+"0", []api.Attachment{histPart()}), "E_ENVELOPE_LIMIT"},
		{"body 3 for an opt-in is allowed", env9(8, "off", nil, nil), ""},
		{"body 4 for an opt-in is refused", env9(8, "offf", nil, nil), "E_ENVELOPE_LIMIT"},
		{"an unknown type is refused", env9(10, "", nil, nil), "E_ENVELOPE_TYPE"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := api.ParseEnvelope(tc.b)
			switch {
			case tc.code == "" && err != nil:
				t.Fatalf("ParseEnvelope: %v", err)
			case tc.code != "" && err == nil:
				t.Fatalf("ParseEnvelope accepted it; want %s", tc.code)
			case tc.code != "":
				if got := codeOf(err); got != tc.code {
					t.Fatalf("code = %s, want %s", got, tc.code)
				}
			}
		})
	}
}

func TestEnvelopeShapeIsRejected(t *testing.T) {
	short, _ := cborx.Marshal([]any{uint64(1), id.New(), uint64(0)})
	if _, err := api.ParseEnvelope(short); codeOf(err) != "E_ENVELOPE_SHAPE" {
		t.Fatalf("a 3-element envelope = %v", err)
	}
	long, _ := cborx.Marshal([]any{
		uint64(1), id.New(), uint64(0), nil, nil, "x", []any{}, []any{}, make([]byte, 32), "extra",
	})
	if _, err := api.ParseEnvelope(long); codeOf(err) != "E_ENVELOPE_SHAPE" {
		t.Fatalf("a 10-element envelope = %v", err)
	}
	badKF, _ := cborx.Marshal([]any{
		uint64(1), id.New(), uint64(0), nil, nil, "x", []any{}, []any{}, make([]byte, 31),
	})
	if _, err := api.ParseEnvelope(badKF); codeOf(err) != "E_ENVELOPE_SHAPE" {
		t.Fatalf("a 31-byte k_f = %v", err)
	}
}

// fxamacker/cbor decodes a CBOR array of small uints straight into a Go []byte,
// and a toarray struct decodes a SHORT array by zero-filling its tail. Neither
// may reach a stored envelope: every field's major type and every member's
// element count is checked.
func TestEnvelopeFieldShapesAreStrict(t *testing.T) {
	kf := make([]byte, 32)
	okAtt := func() []any {
		return []any{make([]byte, 32), make([]byte, 32), make([]byte, 12), uint64(1), "image/png", nil, nil, nil, ""}
	}
	arrayOf := func(n int) []any {
		out := make([]any, n)
		for i := range out {
			out[i] = uint64(0)
		}
		return out
	}
	withAtt := func(mutate func([]any)) []byte {
		a := okAtt()
		mutate(a)
		return mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x", []any{a}, []any{}, kf})
	}
	cases := map[string][]byte{
		"a v of 2":      mustMarshalEnv(t, []any{uint64(2), id.New(), uint64(0), nil, nil, "x", []any{}, []any{}, kf}),
		"a null msg_id": mustMarshalEnv(t, []any{uint64(1), nil, uint64(0), nil, nil, "x", []any{}, []any{}, kf}),
		"a 15-byte thread_id": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), make([]byte, 15), nil, "x",
			[]any{}, []any{}, kf}),
		"a text reply_to": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, "0123456789abcdef", "x",
			[]any{}, []any{}, kf}),
		"a k_f spelled as an array": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x",
			[]any{}, []any{}, arrayOf(32)}),
		"attachments that are not an array": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x",
			"none", []any{}, kf}),
		"a blob_id spelled as an array": withAtt(func(a []any) { a[0] = arrayOf(32) }),
		"a 31-byte blob_id":             withAtt(func(a []any) { a[0] = make([]byte, 31) }),
		"an 11-byte nonce":              withAtt(func(a []any) { a[2] = make([]byte, 11) }),
		"a bstr name":                   withAtt(func(a []any) { a[8] = []byte("x") }),
		"a bstr mime":                   withAtt(func(a []any) { a[4] = []byte("image/png") }),
		"a text w":                      withAtt(func(a []any) { a[5] = "1" }),
		"a thumb spelled as an array":   withAtt(func(a []any) { a[7] = arrayOf(4) }),
		"a three-element preview": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x",
			[]any{}, []any{[]any{"u", "t", "d"}}, kf}),
		"a bstr preview title": mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x",
			[]any{}, []any{[]any{"u", []byte("t"), "d", nil}}, kf}),
	}
	cases["an eight-element attachment"] = mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), nil, nil, "x",
		[]any{okAtt()[:8]}, []any{}, kf})
	for name, b := range cases {
		t.Run(name, func(t *testing.T) {
			if _, err := api.ParseEnvelope(b); codeOf(err) != "E_ENVELOPE_SHAPE" {
				t.Fatalf("ParseEnvelope = %v, want E_ENVELOPE_SHAPE", err)
			}
		})
	}
	// Null w, h, thumb and image are legal (protocol/04: uint|null, bstr|null).
	legal := mustMarshalEnv(t, []any{uint64(1), id.New(), uint64(0), id.New(), id.New(), "x",
		[]any{okAtt()}, []any{[]any{"u", "t", "d", nil}}, kf})
	e, err := api.ParseEnvelope(legal)
	if err != nil {
		t.Fatalf("a legal envelope with null optionals: %v", err)
	}
	if len(e.Attachments) != 1 || e.Attachments[0].W != nil || e.Attachments[0].Thumb != nil ||
		e.Attachments[0].Mime != "image/png" || len(e.Previews) != 1 || e.Previews[0].Image != nil ||
		e.ThreadID == nil || e.ReplyTo == nil {
		t.Fatalf("parsed = %+v", e)
	}
}

func mustMarshalEnv(t *testing.T, v []any) []byte {
	t.Helper()
	b, err := cborx.Marshal(v)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	return b
}

// The rejects protocol/04 lists are replayed against the parser AND the POST
// handler, so the Go validator and the vector corpus cannot drift.
func TestTheRejectVectorsAreRefused(t *testing.T) {
	path := filepath.Join(repoRoot(t), "protocol", "vectors", "envelope.json")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	var doc struct {
		Rejects []struct {
			Name  string `json:"name"`
			CBOR  string `json:"cbor"`
			Error string `json:"error"`
		} `json:"rejects"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("parse %s: %v", path, err)
	}
	// protocol/04 § Vectors: the delete tombstone Plan 1 shipped, the eight
	// interfaces.md §2.8 added, web-2b's four and Part C wave 4's two (a history
	// envelope with a reply_to, an opt-in neither on nor off) and Task 12's message
	// body one byte over 16000 — sixteen cases — and wire 9's three avatar records (a body over 1024 bytes, a padded
	// body, a reply_to): nineteen; and wire 10's four reaction bodies (69 bytes, upper-case hex, a one-byte name,
	// empty): twenty-three.
	if len(doc.Rejects) != 23 {
		t.Fatalf("rejects = %d, want 23 (protocol/04 § Vectors)", len(doc.Rejects))
	}
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	for _, rj := range doc.Rejects {
		t.Run(rj.Name, func(t *testing.T) {
			b, err := hex.DecodeString(rj.CBOR)
			if err != nil {
				t.Fatalf("hex: %v", err)
			}
			_, err = api.ParseEnvelope(b)
			if err == nil {
				t.Fatalf("accepted a reject vector; want %s", rj.Error)
			}
			if got := codeOf(err); got != rj.Error {
				t.Fatalf("code = %s, want %s", got, rj.Error)
			}
			status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", ownerTok, []any{b})
			if status != http.StatusBadRequest || e.ErrCode(body) != rj.Error {
				t.Fatalf("POST = %d %s, want 400 %s", status, e.ErrCode(body), rj.Error)
			}
		})
	}
	if rows, _ := e.Repo.ListReadableMessages(t.Context(), ch, 0, 100); len(rows) != 0 {
		t.Fatalf("%d reject vectors were stored", len(rows))
	}
}

func TestEditFromAnotherUserIsRefused(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	seq := postReadable(t, e, ch, ownerTok, env9(0, "hello", nil, nil))

	_, otherTok := e.NewUser("other")
	joinCommunity(t, e, cid, otherTok)
	status, body := e.Do(http.MethodPatch,
		fmt.Sprintf("/v1/channels/%s/messages/%d", ch, seq), otherTok,
		[]any{envRef(1, "edited", seq)})
	if status != http.StatusForbidden {
		t.Fatalf("edit by another user = %d", status)
	}
	if code := e.ErrCode(body); code != "E_FORBIDDEN" {
		t.Fatalf("code = %s", code)
	}
	// The author's own edit succeeds and stamps edited.
	if status, _ := e.Do(http.MethodPatch,
		fmt.Sprintf("/v1/channels/%s/messages/%d", ch, seq), ownerTok,
		[]any{envRef(1, "edited", seq)}); status != http.StatusNoContent {
		t.Fatal("the author could not edit")
	}
}

func TestPinRequiresThePermission(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	seq := postReadable(t, e, ch, ownerTok, env9(0, "hello", nil, nil))
	member, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	_ = member

	pin := envRef(5, "", seq)
	status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", memberTok, []any{pin})
	if status != http.StatusForbidden {
		t.Fatalf("pin without the permission = %d", status)
	}
	if code := e.ErrCode(body); code != "E_FORBIDDEN" {
		t.Fatalf("code = %s", code)
	}
	if status, _ := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", ownerTok, []any{pin}); status != http.StatusOK {
		t.Fatal("the owner could not pin")
	}
}

func TestMentionCountIsComputedAtWriteTime(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	a, _ := e.NewUser("mentioned")
	body := "hej <@" + a.String() + "> och <@" + a.String() + "> igen och <@everyone>"
	seq := postReadable(t, e, ch, ownerTok, env9(0, body, nil, nil))
	rows, err := e.Repo.ListReadableMessages(t.Context(), ch, seq, 1)
	if err != nil || len(rows) != 1 {
		t.Fatalf("ListReadableMessages: %d rows, %v", len(rows), err)
	}
	// Two distinct targets: the user (twice, counted once) and @everyone.
	if rows[0].MentionCount != 2 {
		t.Fatalf("mention_count = %d, want 2", rows[0].MentionCount)
	}
}

func TestReadStateRoundTrips(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	seq := postReadable(t, e, ch, ownerTok, env9(0, "hello", nil, nil))
	if status, _ := e.Do(http.MethodPut, "/v1/channels/"+ch.String()+"/read-state", ownerTok,
		[]any{seq}); status != http.StatusNoContent {
		t.Fatal("PUT read-state failed")
	}
	got, err := e.Repo.GetReadState(t.Context(), userOf(t, e, ownerTok), ch)
	if err != nil {
		t.Fatalf("GetReadState: %v", err)
	}
	if got != seq {
		t.Fatalf("read state = %d, want %d", got, seq)
	}
	// Moving it backwards is a no-op, not an error: a client with a stale tab
	// must not un-read a channel.
	if status, _ := e.Do(http.MethodPut, "/v1/channels/"+ch.String()+"/read-state", ownerTok,
		[]any{uint64(0)}); status != http.StatusNoContent {
		t.Fatal("PUT read-state backwards failed")
	}
	if got, _ := e.Repo.GetReadState(t.Context(), userOf(t, e, ownerTok), ch); got != seq {
		t.Fatalf("read state moved backwards to %d", got)
	}
}

// An edit re-franks: the tag is protocol/04's T over the NEW envelope's C, the
// editing device and the edit's time, under the current key, and the key id moves
// with it — a tag over bytes the instance no longer stores could never verify.
func TestAnEditRecomputesTheFrankingTag(t *testing.T) {
	f := newReadableFixture(t)
	e := f.e
	ch := readableChannel(t, e, f.cid, f.ownerTok)
	seq := postReadable(t, e, ch, f.ownerTok, env9(0, "first words", nil, nil))
	before, _ := e.Repo.ListReadableMessages(t.Context(), ch, seq, 1)

	e.Clk.Advance(90 * time.Second)
	edit := envWith(1, "second words", seqRef(seq), nil, nil)
	if status, body := e.Do(http.MethodPatch, fmt.Sprintf("/v1/channels/%s/messages/%d", ch, seq), f.ownerTok,
		[]any{edit}); status != http.StatusNoContent {
		t.Fatalf("PATCH = %d (%x)", status, body)
	}
	rows, _ := e.Repo.ListReadableMessages(t.Context(), ch, seq, 1)
	now := e.Clk.Now().Unix()
	c, err := api.Commitment(edit, make([]byte, 32))
	if err != nil {
		t.Fatalf("Commitment: %v", err)
	}
	keyID, key := f.keys.Current()
	want := api.Tag(key, ch, 0, seq, sessionDevice(t, e, f.ownerTok), c, now)
	r := rows[0]
	if !bytes.Equal(r.FrankingTag, want) || r.FrankingKeyID != keyID || !bytes.Equal(r.Envelope, edit) ||
		r.Body != "second words" || r.Edited == nil || *r.Edited != now || r.Created != before[0].Created {
		t.Fatalf("after edit = %+v; want tag %x at %d", r, want, now)
	}
	if bytes.Equal(r.FrankingTag, before[0].FrankingTag) {
		t.Fatal("the edit kept the original upload's tag")
	}
	frames := f.fan.delivered()
	payload := frames[len(frames)-1].frame.Payload
	if !bytes.Contains(payload, want) {
		t.Fatal("the edit's message.plain does not carry the new tag")
	}
}

// P2-D15's alias: a type-1 or type-2 envelope on POST names its target's seq in
// reply_to and lands in the same edit and delete as PATCH and DELETE.
func TestEditAndDeleteThroughTheEnvelopeAlias(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	_, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	seq := postReadable(t, e, ch, memberTok, env9(0, "original text", nil, nil))
	post := func(tok string, b []byte) (int, []byte) {
		return e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", tok, []any{b})
	}

	// Without a target, an edit or a delete is malformed.
	for _, typ := range []uint8{1, 2} {
		body := ""
		if typ == 1 {
			body = "x"
		}
		if status, b := post(memberTok, env9(typ, body, nil, nil)); status != http.StatusBadRequest || e.ErrCode(b) != "E_ENVELOPE_SHAPE" {
			t.Fatalf("a type-%d envelope with no reply_to = %d %s, want 400 E_ENVELOPE_SHAPE", typ, status, e.ErrCode(b))
		}
	}
	// A reply_to that is a msg_id, not a seq reference, is malformed on a readable channel.
	msgRef, _ := cborx.Marshal([]any{uint64(1), id.New(), uint64(1), nil, id.New(), "x", []any{}, []any{}, make([]byte, 32)})
	if status, b := post(memberTok, msgRef); status != http.StatusBadRequest || e.ErrCode(b) != "E_ENVELOPE_SHAPE" {
		t.Fatalf("an edit naming a msg_id = %d %s, want 400 E_ENVELOPE_SHAPE", status, e.ErrCode(b))
	}
	if status, b := post(ownerTok, envRef(1, "hijacked", seq)); status != http.StatusForbidden || e.ErrCode(b) != "E_FORBIDDEN" {
		t.Fatalf("an alias edit by another user = %d %s, want 403 E_FORBIDDEN", status, e.ErrCode(b))
	}
	if status, _ := post(memberTok, envRef(1, "x", seq+50)); status != http.StatusNotFound {
		t.Fatalf("an alias edit of an unknown seq = %d, want 404", status)
	}
	if status, b := post(memberTok, envRef(1, "corrected text", seq)); status != http.StatusNoContent {
		t.Fatalf("the author's alias edit = %d (%x)", status, b)
	}
	rows, _ := e.Repo.ListReadableMessages(t.Context(), ch, seq, 10)
	if len(rows) != 1 || rows[0].Body != "corrected text" || rows[0].Edited == nil {
		t.Fatalf("after the alias edit = %d rows, %+v (an edit is applied in place, not appended)", len(rows), rows)
	}

	if status, b := post(ownerTok, envRef(2, "", seq)); status != http.StatusForbidden || e.ErrCode(b) != "E_NOT_UPLOADER" {
		t.Fatalf("an alias delete by the owner = %d %s, want 403 E_NOT_UPLOADER", status, e.ErrCode(b))
	}
	if status, b := post(memberTok, envRef(2, "", seq)); status != http.StatusNoContent {
		t.Fatalf("the author's alias delete = %d (%x)", status, b)
	}
	rows, _ = e.Repo.ListReadableMessages(t.Context(), ch, seq, 10)
	if len(rows) != 1 || rows[0].Deleted == nil || len(rows[0].Envelope) != 0 {
		t.Fatalf("after the alias delete = %+v", rows)
	}
	if status, _ := post(memberTok, envRef(1, "revived", seq)); status != http.StatusNotFound {
		t.Fatalf("an alias edit of a deleted message = %d, want 404", status)
	}
}

// R29: delete-for-everyone is the uploader's alone. Holding manage_messages — or
// owning the community — does not let anyone else delete a readable message;
// moderator deletion needs a signed moderation event (follow-up card 2).
func TestOnlyTheUploaderDeletes(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	_, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	seq := postReadable(t, e, ch, memberTok, env9(0, "mine", nil, nil))
	path := fmt.Sprintf("/v1/channels/%s/messages/%d", ch, seq)
	if status, b := e.Do(http.MethodDelete, path, ownerTok, nil); status != http.StatusForbidden || e.ErrCode(b) != "E_NOT_UPLOADER" {
		t.Fatalf("the owner's delete of a member's message = %d %s, want 403 E_NOT_UPLOADER", status, e.ErrCode(b))
	}
	if status, _ := e.Do(http.MethodDelete, path, memberTok, nil); status != http.StatusNoContent {
		t.Fatalf("the uploader's delete = %d", status)
	}
}

// Reactions and pins are appended like messages, but neither a reaction's emoji
// nor a pin is search content and neither carries a mention count.
func TestReactionsArePostedAndNotIndexed(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	seq := postReadable(t, e, ch, ownerTok, env9(0, "hello", nil, nil))
	rseq := postReadable(t, e, ch, ownerTok, envRef(3, "<@everyone>", seq))
	rows, _ := e.Repo.ListReadableMessages(t.Context(), ch, rseq, 1)
	if len(rows) != 1 || rows[0].Body != "" || rows[0].MentionCount != 0 {
		t.Fatalf("reaction row = %+v", rows)
	}
}

// ---- Part C wave 4 (Task 22b): the history envelope (7) and the history opt-in (8) ----

const (
	histHexR = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a"
	histHexJ = "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b"
	histHexG = "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c"
	histBody = "v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17"
	// histBody160 is a legal body of exactly 160 bytes, protocol/04's type-7 limit.
	histBody160 = "v1 " + histHexR + " " + histHexJ + " " + histHexG +
		" 18446744073709551615 18446744073709551615 1000000000000000"
)

// histPart is one part as protocol/04 § History envelopes requires: the history
// mime, an empty name, and null w, h and thumb.
func histPart() api.Attachment {
	return api.Attachment{
		BlobID: make([]byte, 32), Key: make([]byte, 32), Nonce: make([]byte, 12),
		Size: 1, Mime: "application/vnd.dilla.history",
	}
}

func histEnv(body string, parts []api.Attachment) []byte {
	return env9(7, body, parts, nil)
}

// The core's rules (core/dilla-core/src/envelope/mod.rs, Envelope::validate),
// mirrored: a type 7 names nothing, carries 1 to 10 history parts and a body of
// HistoryBody's form; a type 8 names nothing, carries nothing, and says on or off.
func TestHistoryEnvelopesFollowTheirRules(t *testing.T) {
	if len(histBody160) != 160 {
		t.Fatalf("histBody160 is %d bytes", len(histBody160))
	}
	part := histPart()
	ten := []api.Attachment{part, part, part, part, part, part, part, part, part, part}
	patched := func(mut func(*api.Attachment)) []api.Attachment { p := histPart(); mut(&p); return []api.Attachment{p} }
	one := uint64(1)
	prev := api.Preview{URL: "https://x", Title: "t", Description: "d"}
	malformed := []string{
		"",
		"v2 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17 9",
		"v1  " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17 ",
		"v1 " + strings.ToUpper(histHexR) + " " + histHexJ + " " + histHexG + " 2 40 17",
		"v1 " + histHexR[:30] + " " + histHexJ + " " + histHexG + " 2 40 17",
		"v1 " + histHexR + "0a " + histHexJ + " " + histHexG + " 2 40 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 02 40 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " +2 40 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 40 2 17",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 0",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 18446744073709551616",
		"v1 " + histHexR + " " + histHexJ + " " + histHexG + " 2 40 1é",
		"v1\t" + histHexR + " " + histHexJ + " " + histHexG + " 2 40 17",
	}
	cases := []struct {
		name string
		b    []byte
		code string
	}{
		{"a history envelope with one part", histEnv(histBody, []api.Attachment{part}), ""},
		{"a history envelope with ten parts", histEnv(histBody, ten), ""},
		{"a history envelope of lo = hi = 0", histEnv("v1 "+histHexR+" "+histHexJ+" "+histHexG+" 0 0 1", []api.Attachment{part}), ""},
		{"an opt-in on", env9(8, "on", nil, nil), ""},
		{"an opt-in off", env9(8, "off", nil, nil), ""},
		{"a history envelope with no part", histEnv(histBody, nil), "E_ENVELOPE_SHAPE"},
		{"a history envelope with eleven parts", histEnv(histBody, append(ten, part)), "E_ENVELOPE_LIMIT"},
		{"a history envelope with a reply_to", envWith(7, histBody, seqRef(1), []api.Attachment{part}, nil), "E_ENVELOPE_SHAPE"},
		{"a history envelope with a thread_id", envThread(7, histBody, []api.Attachment{part}), "E_ENVELOPE_SHAPE"},
		{"a history envelope with a preview", env9(7, histBody, []api.Attachment{part}, []api.Preview{prev}), "E_ENVELOPE_SHAPE"},
		{"a part of another mime", histEnv(histBody, patched(func(a *api.Attachment) { a.Mime = "image/png" })), "E_ENVELOPE_SHAPE"},
		{"a part with a name", histEnv(histBody, patched(func(a *api.Attachment) { a.Name = "history.bin" })), "E_ENVELOPE_SHAPE"},
		{"a part with a width", histEnv(histBody, patched(func(a *api.Attachment) { a.W = &one })), "E_ENVELOPE_SHAPE"},
		{"a part with a height", histEnv(histBody, patched(func(a *api.Attachment) { a.H = &one })), "E_ENVELOPE_SHAPE"},
		{"a part with a thumbnail", histEnv(histBody, patched(func(a *api.Attachment) { a.Thumb = make([]byte, 16) })), "E_ENVELOPE_SHAPE"},
		{"a part with an empty thumbnail", histEnv(histBody, patched(func(a *api.Attachment) { a.Thumb = []byte{} })), "E_ENVELOPE_SHAPE"},
		{"a history body over the limit is a limit first", histEnv(strings.Repeat("v", 161), []api.Attachment{part}), "E_ENVELOPE_LIMIT"},
		{"an opt-in with a reply_to", envWith(8, "on", seqRef(1), nil, nil), "E_ENVELOPE_SHAPE"},
		{"an opt-in with a thread_id", envThread(8, "on", nil), "E_ENVELOPE_SHAPE"},
		{"an opt-in with a part", env9(8, "on", []api.Attachment{part}, nil), "E_ENVELOPE_SHAPE"},
		{"an opt-in with a preview", env9(8, "on", nil, []api.Preview{prev}), "E_ENVELOPE_SHAPE"},
		{"an opt-in of true is a limit first", env9(8, "true", nil, nil), "E_ENVELOPE_LIMIT"},
	}
	for i, body := range malformed {
		if len(body) > 160 {
			t.Fatalf("malformed body %d is %d bytes", i, len(body))
		}
		cases = append(cases, struct {
			name string
			b    []byte
			code string
		}{fmt.Sprintf("malformed history body %d", i), histEnv(body, []api.Attachment{part}), "E_ENVELOPE_SHAPE"})
	}
	for _, body := range []string{"", "On", "yes", "of", "no"} {
		cases = append(cases, struct {
			name string
			b    []byte
			code string
		}{fmt.Sprintf("an opt-in of %q", body), env9(8, body, nil, nil), "E_ENVELOPE_SHAPE"})
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			e, err := api.ParseEnvelope(tc.b)
			if tc.code == "" {
				if err != nil {
					t.Fatalf("ParseEnvelope: %v", err)
				}
				if e.MentionCount != 0 {
					t.Fatalf("a history envelope counted %d mentions", e.MentionCount)
				}
				return
			}
			if got := codeOf(err); got != tc.code {
				t.Fatalf("code = %s (%v), want %s", got, err, tc.code)
			}
		})
	}
}

// Wire 9 (protocol/04 § History envelopes): a type 9 names nothing, carries
// nothing, and its body is 1 to 1 024 bytes of canonical unpadded base64url,
// the core's Envelope::validate rule.
func TestEnvelopeAvatarRecordShape(t *testing.T) {
	att := api.Attachment{BlobID: make([]byte, 32), Key: make([]byte, 32), Nonce: make([]byte, 12), Size: 1, Mime: "image/png", Name: "a.png"}
	prev := api.Preview{URL: "https://x", Title: "t", Description: "d"}
	// encode_op(Remove{asset_id: [1; 16], kind: 2, user: [2; 16]}), in base64url.
	body := "gwEBg1ABAQEBAQEBAQEBAQEBAQEBAlACAgICAgICAgICAgICAgIC"
	cases := []struct {
		name string
		b    []byte
		code string
	}{
		{"an avatar record", env9(9, body, nil, nil), ""},
		{"a body of 1 024 bytes", env9(9, strings.Repeat("A", 1024), nil, nil), ""},
		{"a body over 1 024 bytes", env9(9, strings.Repeat("A", 1028), nil, nil), "E_ENVELOPE_LIMIT"},
		{"with a reply_to", envWith(9, body, seqRef(1), nil, nil), "E_ENVELOPE_SHAPE"},
		{"with a thread_id", envThread(9, body, nil), "E_ENVELOPE_SHAPE"},
		{"with an attachment", env9(9, body, []api.Attachment{att}, nil), "E_ENVELOPE_SHAPE"},
		{"with a preview", env9(9, body, nil, []api.Preview{prev}), "E_ENVELOPE_SHAPE"},
		{"an empty body", env9(9, "", nil, nil), "E_ENVELOPE_SHAPE"},
		{"a padded body", env9(9, "Zg==", nil, nil), "E_ENVELOPE_SHAPE"},
		{"standard base64", env9(9, "a+b/", nil, nil), "E_ENVELOPE_SHAPE"},
		{"non-zero unused bits", env9(9, "Zh", nil, nil), "E_ENVELOPE_SHAPE"},
		{"a line break", env9(9, "Zm9v\nYmFy", nil, nil), "E_ENVELOPE_SHAPE"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			e, err := api.ParseEnvelope(tc.b)
			if tc.code == "" {
				if err != nil {
					t.Fatalf("ParseEnvelope: %v", err)
				}
				if e.Type != api.EnvAvatarRecord || e.MentionCount != 0 {
					t.Fatalf("type %d, %d mentions", e.Type, e.MentionCount)
				}
				return
			}
			if got := codeOf(err); got != tc.code {
				t.Fatalf("code = %s (%v), want %s", got, err, tc.code)
			}
		})
	}
	if !api.SenderAllows(api.EnvAvatarRecord, 1024, 0) || api.SenderAllows(api.EnvAvatarRecord, 1025, 1) {
		t.Fatal("SenderAllows does not bound a type 9 at 1 024 bytes")
	}
}

// Wire 10 (protocol/04 § Custom emoji): a reaction body is a Unicode emoji of 1
// to 32 bytes or exactly one <:name:id> token of at most 68, the core's
// reaction_body_ok, case for case.
func TestEnvelopeReactionToken(t *testing.T) {
	const hexID = "0123456789abcdef0123456789abcdef"
	unicode32 := strings.Repeat("\U0001f44d", 8)
	token68 := "<:" + strings.Repeat("n", 32) + ":" + hexID + ">"
	token69 := "<:" + strings.Repeat("n", 33) + ":" + hexID + ">"
	if len(unicode32) != 32 || len(token68) != 68 || len(token69) != 69 {
		t.Fatalf("lengths %d %d %d", len(unicode32), len(token68), len(token69))
	}
	cases := []struct {
		name, body, code string
	}{
		{"a 32-byte Unicode emoji", unicode32, ""},
		{"a 33-byte Unicode body", unicode32 + "a", "E_ENVELOPE_LIMIT"},
		{"a 68-byte token (32-byte name)", token68, ""},
		{"a token", "<:party_blob:" + hexID + ">", ""},
		{"a 69-byte token", token69, "E_ENVELOPE_LIMIT"},
		{"a 69-byte plain body", strings.Repeat("a", 69), "E_ENVELOPE_LIMIT"},
		{"a 40-byte plain body", strings.Repeat("a", 40), "E_ENVELOPE_LIMIT"},
		{"<:x", "<:x", "E_ENVELOPE_SHAPE"},
		{"an upper-case hex token", "<:party:0123456789ABCDEF0123456789abcdef>", "E_ENVELOPE_SHAPE"},
		{"a one-byte name", "<:p:" + hexID + ">", "E_ENVELOPE_SHAPE"},
		{"a non-ASCII name", "<:pärty:" + hexID + ">", "E_ENVELOPE_SHAPE"},
		{"a space in the token", "<: party:" + hexID + ">", "E_ENVELOPE_SHAPE"},
		{"a short id", "<:party:0123>", "E_ENVELOPE_SHAPE"},
		{"an empty body", "", "E_ENVELOPE_SHAPE"},
	}
	for _, typ := range []uint8{api.EnvReactionAdd, api.EnvReactionRemove} {
		for _, tc := range cases {
			t.Run(fmt.Sprintf("type %d %s", typ, tc.name), func(t *testing.T) {
				e, err := api.ParseEnvelope(envWith(typ, tc.body, seqRef(1), nil, nil))
				if tc.code == "" {
					if err != nil {
						t.Fatalf("ParseEnvelope: %v", err)
					}
					if e.Body != tc.body || e.MentionCount != 0 {
						t.Fatalf("body %q, %d mentions", e.Body, e.MentionCount)
					}
					return
				}
				if got := codeOf(err); got != tc.code {
					t.Fatalf("code = %s (%v), want %s", got, err, tc.code)
				}
			})
		}
	}
	// A message carries a token, or text that only looks like one, in its body freely.
	if _, err := api.ParseEnvelope(env9(api.EnvMessage, "<:x", nil, nil)); err != nil {
		t.Fatalf("a message body <:x: %v", err)
	}
	// The sender rule follows: 68 bytes from anyone, never 69.
	if !api.SenderAllows(api.EnvReactionAdd, 68, 0) || api.SenderAllows(api.EnvReactionRemove, 69, 1) {
		t.Fatal("SenderAllows does not bound a reaction at 68 bytes")
	}
}

// Every case in protocol/vectors/envelope.json, the history envelope and the
// opt-in among them, parses: the Go receiver and the core accept the same set.
func TestTheEnvelopeVectorCasesParse(t *testing.T) {
	path := filepath.Join(repoRoot(t), "protocol", "vectors", "envelope.json")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	var doc struct {
		Cases []struct {
			Name string `json:"name"`
			CBOR string `json:"cbor"`
		} `json:"cases"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("parse %s: %v", path, err)
	}
	// Eight since Releases Task 12 added a type 0 at the Bot's 16 000 bytes; nine since wire 9's avatar record; ten
	// since wire 10's reaction of one custom emoji token.
	if len(doc.Cases) != 10 {
		t.Fatalf("cases = %d, want 10 (protocol/04 § Vectors)", len(doc.Cases))
	}
	types := map[uint8]bool{}
	for _, c := range doc.Cases {
		b, err := hex.DecodeString(c.CBOR)
		if err != nil {
			t.Fatalf("%s: hex: %v", c.Name, err)
		}
		e, err := api.ParseEnvelope(b)
		if err != nil {
			t.Fatalf("%s: ParseEnvelope: %v", c.Name, err)
		}
		types[e.Type] = true
	}
	if !types[api.EnvHistory] || !types[api.EnvHistoryOptIn] {
		t.Fatalf("the vectors' types = %v, want a type 7 and a type 8 among them", types)
	}
}

// protocol/04 § Envelope, the sender rule: envelope.json's `sender_limits` rows,
// [sender_kind, type, body_len, accepted], answered by api.SenderAllows. The core
// (vectors::run_envelope) and the TS reference (senderAllows) run the same rows.
func TestTheSenderLimitVectorsHold(t *testing.T) {
	path := filepath.Join(repoRoot(t), "protocol", "vectors", "envelope.json")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	var doc struct {
		SenderLimits [][4]uint64 `json:"sender_limits"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("parse %s: %v", path, err)
	}
	if len(doc.SenderLimits) != 5 {
		t.Fatalf("sender_limits = %d rows, want 5", len(doc.SenderLimits))
	}
	for _, row := range doc.SenderLimits {
		kind, typ, n, accepted := row[0], row[1], row[2], row[3] == 1
		if got := api.SenderAllows(uint8(typ), int(n), uint8(kind)); got != accepted {
			t.Fatalf("kind %d type %d %d bytes: allowed = %v, want %v", kind, typ, n, got, accepted)
		}
	}
}

// A server-readable channel keeps the member's 4 000 bytes for a type 0
// (protocol/04 § Envelope): the Bot's 16 000 is for its end-to-end encrypted posts.
func TestTheReadablePostRefusesABodyOver4000(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", ownerTok,
		[]any{env9(0, strings.Repeat("a", 4001), nil, nil)})
	if status != http.StatusBadRequest || e.ErrCode(body) != "E_ENVELOPE_LIMIT" {
		t.Fatalf("POST = %d %s, want 400 E_ENVELOPE_LIMIT", status, e.ErrCode(body))
	}
	postReadable(t, e, ch, ownerTok, env9(0, strings.Repeat("a", 4000), nil, nil))
}

// The readable PATCH, which takes a type 0 as well as a type 1, keeps the same
// 4 000 bytes: ParseEnvelope now admits a type 0 of 16 000 (Task 12 fix round 2).
func TestTheReadablePatchRefusesABodyOver4000(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	seq := postReadable(t, e, ch, ownerTok, env9(0, "hello", nil, nil))
	path := fmt.Sprintf("/v1/channels/%s/messages/%d", ch, seq)
	status, body := e.Do(http.MethodPatch, path, ownerTok,
		[]any{env9(0, strings.Repeat("a", 4001), nil, nil)})
	if status != http.StatusBadRequest || e.ErrCode(body) != "E_ENVELOPE_LIMIT" {
		t.Fatalf("PATCH 4001 = %d %s, want 400 E_ENVELOPE_LIMIT", status, e.ErrCode(body))
	}
	if status, body := e.Do(http.MethodPatch, path, ownerTok,
		[]any{env9(0, strings.Repeat("a", 4000), nil, nil)}); status != http.StatusNoContent {
		t.Fatalf("PATCH 4000 = %d %s, want 204", status, e.ErrCode(body))
	}
}

// A readable channel's instance stores what it can show; a history envelope or
// an opt-in is never shown, so the readable POST refuses both before anything is
// stored (protocol/09 § Readable channels).
func TestTheReadablePostRefusesHistoryEnvelopes(t *testing.T) {
	e, cid, ownerTok := readableEnv(t)
	ch := readableChannel(t, e, cid, ownerTok)
	for name, b := range map[string][]byte{
		"a history envelope": histEnv(histBody, []api.Attachment{histPart()}),
		"an opt-in":          env9(8, "on", nil, nil),
		"an avatar record":   env9(9, "Zg", nil, nil),
	} {
		t.Run(name, func(t *testing.T) {
			status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", ownerTok, []any{b})
			if status != http.StatusBadRequest || e.ErrCode(body) != "E_ENVELOPE_TYPE" {
				t.Fatalf("POST = %d %s, want 400 E_ENVELOPE_TYPE", status, e.ErrCode(body))
			}
		})
	}
	if rows, _ := e.Repo.ListReadableMessages(t.Context(), ch, 0, 100); len(rows) != 0 {
		t.Fatalf("%d history envelopes were stored", len(rows))
	}
}

// envThread is env9 with thread_id set.
func envThread(typ uint8, body string, atts []api.Attachment) []byte {
	b, err := cborx.Marshal([]any{
		uint64(1), id.New(), uint64(typ), id.New(), nil, body, attsToAny(atts), []any{}, make([]byte, 32),
	})
	if err != nil {
		panic(err)
	}
	return b
}

// envWith is env9 with reply_to set.
func envWith(typ uint8, body string, replyTo id.ID, atts []api.Attachment, prevs []api.Preview) []byte {
	b, err := cborx.Marshal([]any{
		uint64(1), id.New(), uint64(typ), nil, replyTo, body, attsToAny(atts), prevsToAny(prevs), make([]byte, 32),
	})
	if err != nil {
		panic(err)
	}
	return b
}

// L-CORE-30 (web-2b task 1): a type 1..6 envelope names its target and carries no files, as
// protocol/04 requires of every receiver. Attacker statement: only the envelope's own sender can
// build one that fails, so the refusal is never something one member can do to another.
func TestFoldTypesNameATargetAndCarryNoFiles(t *testing.T) {
	att := api.Attachment{BlobID: make([]byte, 32), Key: make([]byte, 32), Nonce: make([]byte, 12), Size: 1, Mime: "image/png", Name: "map.png"}
	prev := api.Preview{URL: "https://x", Title: "t", Description: "d"}
	bodies := map[uint8]string{1: "fixed", 2: "", 3: "👍", 4: "👍", 5: "", 6: ""}
	for typ := uint8(1); typ <= 6; typ++ {
		body := bodies[typ]
		cases := []struct {
			name string
			b    []byte
			code string
		}{
			{"no reply_to", env9(typ, body, nil, nil), "E_ENVELOPE_SHAPE"},
			{"with a target", envWith(typ, body, seqRef(1), nil, nil), ""},
			{"with an attachment", envWith(typ, body, seqRef(1), []api.Attachment{att}, nil), "E_ENVELOPE_SHAPE"},
			{"with a preview", envWith(typ, body, seqRef(1), nil, []api.Preview{prev}), "E_ENVELOPE_SHAPE"},
		}
		for _, tc := range cases {
			t.Run(fmt.Sprintf("type %d %s", typ, tc.name), func(t *testing.T) {
				_, err := api.ParseEnvelope(tc.b)
				if tc.code == "" {
					if err != nil {
						t.Fatalf("ParseEnvelope: %v", err)
					}
					return
				}
				if got := codeOf(err); got != tc.code {
					t.Fatalf("code = %s (%v), want %s", got, err, tc.code)
				}
			})
		}
	}
	if _, err := api.ParseEnvelope(env9(0, "hi", []api.Attachment{att}, nil)); err != nil {
		t.Fatalf("a type-0 message with a file: %v", err)
	}
	if _, err := api.ParseEnvelope(env9(2, "x", nil, nil)); codeOf(err) != "E_ENVELOPE_LIMIT" {
		t.Fatalf("a type-2 envelope with a body = %v, want E_ENVELOPE_LIMIT (the body limit is checked first)", err)
	}
}
