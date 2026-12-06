package api_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"net/http"
	"net/http/httptest"
	"reflect"
	"slices"
	"strconv"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// newBackupAPI is newTestAPIWithConfig with the device buckets opened wide, so a test that makes
// many requests from one device measures the routes and not the meter; the meter test narrows them.
func newBackupAPI(t *testing.T, tune func(*config.Config)) (http.Handler, api.Deps) {
	t.Helper()
	return newTestAPIWithConfig(t, func(c *config.Config) {
		c.Limits.Rate.ReadBurst, c.Limits.Rate.WriteBurst = 1000, 1000
		if tune != nil {
			tune(c)
		}
	})
}

// backupTokens are three live sessions of one device of one user, each established through the
// real challenge-and-signature path: enrolled, pending (a host-login assertion spent on an
// existing device, protocol/02 item 2) and provisional (purpose 2).
type backupTokens struct {
	user                           store.UserRow
	device                         store.DeviceRow
	enrolled, pending, provisional string
}

func backupSessions(t *testing.T, d api.Deps) backupTokens {
	t.Helper()
	ctx := t.Context()
	u, dev, priv := seedAPIDevice(t, d)
	establish := func(p auth.Purpose, login []byte, want auth.Scope) string {
		t.Helper()
		nonce, _, err := d.Sessions.Challenge(ctx, dev.ID)
		if err != nil {
			t.Fatalf("Challenge: %v", err)
		}
		pre := auth.SessionPreimage(d.Sessions.InstanceID(), dev.ID, nonce, p)
		tok, err := d.Sessions.Establish(ctx, auth.EstablishRequest{
			DeviceID: dev.ID, Nonce: nonce, Purpose: p, Sig: ed25519.Sign(priv, pre), Login: login,
		})
		if err != nil {
			t.Fatalf("Establish(purpose %d): %v", p, err)
		}
		if tok.Scope != want {
			t.Fatalf("Establish(purpose %d) scope = %d, want %d", p, tok.Scope, want)
		}
		return tok.Token
	}
	return backupTokens{
		user:        u,
		device:      dev,
		enrolled:    establish(auth.PurposeSession, nil, auth.ScopeEnrolled),
		pending:     establish(auth.PurposeSession, []byte(d.Assertions.Issue(u.ID, 0)), auth.ScopePending),
		provisional: establish(auth.PurposeProvisional, nil, auth.ScopeProvisional),
	}
}

// sealedObject is a stored header object of protocol/06 ("Header"): [1, nonce(12), ciphertext].
// The bytes are not a real AEAD output: the instance cannot open one and never tries.
func sealedObject(t *testing.T, ctLen int, fill byte) []byte {
	t.Helper()
	return mustCBOR(t, []any{uint64(1), bytes.Repeat([]byte{fill}, 12), bytes.Repeat([]byte{fill ^ 0xff}, ctLen)})
}

// rootObject is a 103-byte root object: the 70-byte plaintext [1, umk_priv, ssk_priv] sealed
// under AES-256-GCM is 86 bytes of ciphertext.
func rootObject(t *testing.T, fill byte) []byte {
	t.Helper()
	b := sealedObject(t, 86, fill)
	if len(b) != 103 {
		t.Fatalf("root fixture is %d bytes, want 103", len(b))
	}
	return b
}

func objectID(object []byte) []byte {
	sum := sha256.Sum256(object)
	return sum[:]
}

func backupReq(t *testing.T, h http.Handler, method, path, token string, body []byte) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequestWithContext(t.Context(), method, path, bytes.NewReader(body))
	if body != nil {
		req.Header.Set("Content-Type", "application/cbor")
	}
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func putObject(t *testing.T, h http.Handler, kind, token string, object []byte) *httptest.ResponseRecorder {
	t.Helper()
	return backupReq(t, h, http.MethodPut, "/v1/backups/"+kind+"/0", token, mustCBOR(t, []any{object}))
}

func cborArray(t *testing.T, rec *httptest.ResponseRecorder) []any {
	t.Helper()
	var out []any
	if err := cborx.Unmarshal(rec.Body.Bytes(), &out); err != nil {
		t.Fatalf("decode %d body: %v", rec.Code, err)
	}
	return out
}

// wantRefusal asserts the status and protocol/02's error code.
func wantRefusal(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, code string) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s = %d, want %d; body %x", what, rec.Code, status, rec.Body.Bytes())
	}
	if got := errorCode(t, rec); got != code {
		t.Fatalf("%s code = %s, want %s", what, got, code)
	}
}

// wantStored asserts a PUT's answer: the status and [SHA-256(object), len(object)].
func wantStored(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, object []byte) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s = %d, want %d; body %x", what, rec.Code, status, rec.Body.Bytes())
	}
	if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{objectID(object), uint64(len(object))}) {
		t.Fatalf("%s body = %v, want [blob_id, %d]", what, out, len(object))
	}
}

// L-HTTP-50, F3, Q27: the root object is written once. A repeat of the same bytes is 200 and
// changes nothing; different bytes are 409 and the first root stays. Attacker: only the
// account's own enrolled session reaches this route and it names no user. A stolen enrolled
// session can upload a junk root before the owner's first upload; the owner's first PUT gets 409,
// then the client fetches and compares the stored root and raises E_ROOT_MISMATCH.
func TestTheRootObjectIsWrittenOnce(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	ctx := t.Context()
	now := d.Clock.Now().Unix()
	a, b := rootObject(t, 0x11), rootObject(t, 0x22)

	wantStored(t, "PUT of the first root", putObject(t, h, "0", s.enrolled, a), http.StatusCreated, a)
	wantStored(t, "PUT of the same root again", putObject(t, h, "0", s.enrolled, a), http.StatusOK, a)
	wantRefusal(t, "PUT of a different root", putObject(t, h, "0", s.enrolled, b), http.StatusConflict, "E_INVALID_REQUEST")

	rec := backupReq(t, h, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil)
	if rec.Code != http.StatusOK {
		t.Fatalf("GET root = %d", rec.Code)
	}
	if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{a, uint64(now)}) {
		t.Fatalf("GET root = %v, want the first root and its creation time", out)
	}
	rows, err := d.Repo.ListBackups(ctx, s.user.ID, 0)
	if err != nil || len(rows) != 1 || !bytes.Equal(rows[0].BlobID, objectID(a)) {
		t.Fatalf("root rows = %+v, %v; want one row naming the first root", rows, err)
	}
	if row, err := d.Repo.GetBlob(ctx, objectID(a)); err != nil || row.UnrefSince != nil || row.Size != 103 {
		t.Fatalf("the root's blobs row = %+v, %v; want 103 bytes, not marked", row, err)
	}
	// The refused bytes were written before the refusal: they are an orphan, marked so the sweeper
	// collects them after blobs.gc_grace, and kept on disk until then.
	orphan, err := d.Repo.GetBlob(ctx, objectID(b))
	if err != nil || orphan.UnrefSince == nil || *orphan.UnrefSince != now {
		t.Fatalf("the refused root's blobs row = %+v, %v; want it marked unreferenced at %d", orphan, err, now)
	}
	if _, err := d.Blobs.Stat(objectID(b)); err != nil {
		t.Fatalf("the orphan file: %v", err)
	}
	// Another user's root is that user's own.
	other := backupSessions(t, d)
	c := rootObject(t, 0x33)
	wantStored(t, "another user's first root", putObject(t, h, "0", other.enrolled, c), http.StatusCreated, c)
}

// L-HTTP-50 kind 1 and architect ruling 2: the state object is replaced by every PUT. Changed by
// BACKUPS-RECOVERY-01 as amended (it asserted the replaced bytes were marked unreferenced and kept
// for blobs.gc_grace): the bytes it replaced are deleted at once, row and file, when nothing else
// names them, so replacements cannot pile up on disk; bytes stored again are simply stored anew.
// Attacker (L-HTTP-50, ruling 28): kind 1 is replaceable by any enrolled session of the user, a
// stolen one included. It cannot brick recovery: the recovering device treats a state object it
// cannot open as pins = [] and rewrites it with its own re-seal (L-CORE-26 step 3, task 3), so the
// worst a stolen session does is lose pins — none exist on browsers in web-2a. It cannot replace
// the root (409) and gains nothing from reading either object (AEAD under K_header and K_backup).
func TestTheStateObjectIsReplacedAndTheOldBytesDeleted(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	ctx := t.Context()
	clk := d.Clock.(*clock.Fake)
	s1, s2 := sealedObject(t, 400, 0x31), sealedObject(t, 500, 0x32)

	wantStored(t, "PUT of the first state", putObject(t, h, "1", s.enrolled, s1), http.StatusCreated, s1)
	wantStored(t, "PUT of the same state again", putObject(t, h, "1", s.enrolled, s1), http.StatusOK, s1)
	if row, err := d.Repo.GetBlob(ctx, objectID(s1)); err != nil || row.UnrefSince != nil {
		t.Fatalf("s1 after a repeat = %+v, %v; want it not marked", row, err)
	}

	gone := func(what string, object []byte) {
		t.Helper()
		if _, err := d.Repo.GetBlob(ctx, objectID(object)); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("%s: blobs row err %v, want ErrNotFound", what, err)
		}
		if _, err := d.Blobs.Stat(objectID(object)); !errors.Is(err, blob.ErrNotFound) {
			t.Fatalf("%s: file err %v, want blob.ErrNotFound", what, err)
		}
	}
	clk.Advance(time.Minute)
	replacedAt := clk.Now().Unix()
	wantStored(t, "PUT of a second state", putObject(t, h, "1", s.enrolled, s2), http.StatusOK, s2)
	gone("the replaced state", s1)
	if row, err := d.Repo.GetBlob(ctx, objectID(s2)); err != nil || row.UnrefSince != nil {
		t.Fatalf("the new state's blobs row = %+v, %v; want it not marked", row, err)
	}
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/1/0", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{s2, uint64(replacedAt)}) {
		t.Fatalf("GET state = %d %v, want the second state stored at %d", rec.Code, out, replacedAt)
	}

	clk.Advance(time.Hour)
	wantStored(t, "PUT of the first state once more", putObject(t, h, "1", s.enrolled, s1), http.StatusOK, s1)
	if row, err := d.Repo.GetBlob(ctx, objectID(s1)); err != nil || row.UnrefSince != nil {
		t.Fatalf("s1 stored again = %+v, %v; want it stored and not marked", row, err)
	}
	if _, err := d.Blobs.Stat(objectID(s1)); err != nil {
		t.Fatalf("s1 stored again: file %v", err)
	}
	gone("s2 replaced", s2)
	if rows, err := d.Repo.ListBackups(ctx, s.user.ID, 1); err != nil || len(rows) != 1 || !bytes.Equal(rows[0].BlobID, objectID(s1)) {
		t.Fatalf("state rows = %+v, %v; want one row naming s1", rows, err)
	}
}

// L-HTTP-51, -52, -57 and protocol/02 item 4: a pending session reaches the two reads and nothing
// that writes. Attacker: a stolen host password yields at most a pending session, which reads
// two objects sealed under keys derived from a 260-bit recovery key and can write neither.
func TestThePendingSessionReachesTheTwoReadsOnly(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	now := uint64(d.Clock.Now().Unix())
	root, state := rootObject(t, 0x41), sealedObject(t, 300, 0x42)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	wantStored(t, "PUT state", putObject(t, h, "1", s.enrolled, state), http.StatusCreated, state)

	rec := backupReq(t, h, http.MethodGet, "/v1/backups", s.pending, nil)
	if rec.Code != http.StatusOK {
		t.Fatalf("pending GET /v1/backups = %d, want 200", rec.Code)
	}
	want := []any{
		[]any{uint64(0), uint64(0), uint64(103), now},
		[]any{uint64(1), uint64(0), uint64(len(state)), now},
	}
	if out := cborArray(t, rec); !reflect.DeepEqual(out, want) {
		t.Fatalf("GET /v1/backups = %v, want %v", out, want)
	}
	for path, object := range map[string][]byte{"/v1/backups/0/0": root, "/v1/backups/1/0": state} {
		rec := backupReq(t, h, http.MethodGet, path, s.pending, nil)
		if rec.Code != http.StatusOK {
			t.Fatalf("pending GET %s = %d, want 200", path, rec.Code)
		}
		if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{object, now}) {
			t.Fatalf("pending GET %s = %v", path, out)
		}
	}

	other := sealedObject(t, 64, 0x43)
	wantRefusal(t, "pending PUT state", putObject(t, h, "1", s.pending, other), http.StatusForbidden, "E_FORBIDDEN")
	wantRefusal(t, "pending DELETE", backupReq(t, h, http.MethodDelete, "/v1/backups/1/0", s.pending, nil), http.StatusForbidden, "E_FORBIDDEN")
	rec = backupReq(t, h, http.MethodGet, "/v1/backups/1/0", s.enrolled, nil)
	if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{state, now}) {
		t.Fatalf("the state after a refused pending PUT = %v, want it unchanged", out)
	}
	for _, path := range []string{"/v1/backups", "/v1/backups/0/0"} {
		wantRefusal(t, "provisional GET "+path, backupReq(t, h, http.MethodGet, path, s.provisional, nil),
			http.StatusForbidden, "E_PROVISIONAL_OUTSIDE_PAIRING")
		wantRefusal(t, "GET "+path+" without a token", backupReq(t, h, http.MethodGet, path, "", nil),
			http.StatusUnauthorized, "E_UNAUTHENTICATED")
	}

	// Self-scoped: another user's sessions see only their own (nothing).
	stranger := backupSessions(t, d)
	rec = backupReq(t, h, http.MethodGet, "/v1/backups", stranger.pending, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || len(out) != 0 {
		t.Fatalf("a stranger's GET /v1/backups = %d %v, want 200 []", rec.Code, out)
	}
	wantRefusal(t, "a stranger's GET root", backupReq(t, h, http.MethodGet, "/v1/backups/0/0", stranger.enrolled, nil),
		http.StatusNotFound, "E_NOT_FOUND")
}

// L-HTTP-50, -52, Q27: kinds 0 and 1 exist at chunk 0 only. Changed by Part C wave 1: kinds 2 to 7
// are served too (TestBackupKindsTwoToSevenAreServed), and a kind 2 chunk is never chunk 0, so the
// paths below stay 404, as do a kind past 7 and every non-canonical number.
func TestOnlyKindsZeroAndOneAtChunkZeroExist(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	wantRefusal(t, "GET root before any PUT", backupReq(t, h, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil),
		http.StatusNotFound, "E_NOT_FOUND")
	rec := backupReq(t, h, http.MethodGet, "/v1/backups", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || out == nil || len(out) != 0 {
		t.Fatalf("GET /v1/backups with none = %d %v, want 200 []", rec.Code, out)
	}
	body := mustCBOR(t, []any{rootObject(t, 0x51)})
	for _, path := range []string{
		"/v1/backups/2/0", "/v1/backups/0/1", "/v1/backups/1/7", "/v1/backups/00/0",
		"/v1/backups/x/0", "/v1/backups/0/-1", "/v1/backups/1/00",
		"/v1/backups/8/0", "/v1/backups/3/1", "/v1/backups/2/01", "/v1/backups/2/-1",
		"/v1/backups/2/9223372036854775808", "/v1/backups/9/0", "/v1/backups/+2/1",
	} {
		wantRefusal(t, "PUT "+path, backupReq(t, h, http.MethodPut, path, s.enrolled, body), http.StatusNotFound, "E_NOT_FOUND")
		wantRefusal(t, "GET "+path, backupReq(t, h, http.MethodGet, path, s.enrolled, nil), http.StatusNotFound, "E_NOT_FOUND")
	}
	for kind := range int32(3) {
		if rows, err := d.Repo.ListBackups(t.Context(), s.user.ID, kind); err != nil || len(rows) != 0 {
			t.Fatalf("kind %d rows = %+v, %v; want none", kind, rows, err)
		}
	}
}

// L-HTTP-53, Q27: DELETE is mounted and answers 501 E_INTERNAL with an empty detail. Changed by
// Part C wave 1: a kind 2 chunk is deleted (TestDeletingAnotherUsersChunkIsNotFound); every other
// kind stays 501.
func TestDeletingABackupIsNotServed(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	now := uint64(d.Clock.Now().Unix())
	root := rootObject(t, 0x61)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	for _, path := range []string{"/v1/backups/0/0", "/v1/backups/1/0", "/v1/backups/3/0", "/v1/backups/7/0"} {
		rec := backupReq(t, h, http.MethodDelete, path, s.enrolled, nil)
		wantRefusal(t, "DELETE "+path, rec, http.StatusNotImplemented, "E_INTERNAL")
		if out := cborArray(t, rec); len(out) < 2 || out[1] != "" {
			t.Fatalf("DELETE %s detail = %v, want empty", path, out)
		}
	}
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil)
	if rec.Code != http.StatusOK {
		t.Fatalf("GET root after DELETE = %d, want 200", rec.Code)
	}
	if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{root, now}) {
		t.Fatalf("the root after DELETE = %v, want it unchanged", out)
	}
}

// L-HTTP-50: the body caps and the stored-object shape. Each refusal stores nothing.
func TestTheBodyCapsAndTheObjectShape(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	ctx := t.Context()

	// 257-byte object, 261-byte body: over the root cap of 256.
	wantRefusal(t, "a root body over 256 bytes", putObject(t, h, "0", s.enrolled, sealedObject(t, 240, 0x71)),
		http.StatusRequestEntityTooLarge, "E_TOO_LARGE")
	// 1,048,620-byte object, 1,048,626-byte body: under the state cap of 1,048,640.
	big := sealedObject(t, 1_048_600, 0x72)
	wantStored(t, "a state body under the cap", putObject(t, h, "1", s.enrolled, big), http.StatusCreated, big)
	// 1,048,660-byte object, 1,048,666-byte body: over it.
	wantRefusal(t, "a state body over 1,048,640 bytes", putObject(t, h, "1", s.enrolled, sealedObject(t, 1_048_640, 0x73)),
		http.StatusRequestEntityTooLarge, "E_TOO_LARGE")

	nonce, ct := bytes.Repeat([]byte{1}, 12), bytes.Repeat([]byte{2}, 32)
	for name, c := range map[string]struct {
		kind string
		body []byte
	}{
		"a root of 102 bytes":                 {"0", mustCBOR(t, []any{sealedObject(t, 85, 0x74)})},
		"a root of 104 bytes":                 {"0", mustCBOR(t, []any{sealedObject(t, 87, 0x75)})},
		"version 2":                           {"1", mustCBOR(t, []any{mustCBOR(t, []any{uint64(2), nonce, ct})})},
		"an 11-byte nonce":                    {"1", mustCBOR(t, []any{mustCBOR(t, []any{uint64(1), nonce[:11], ct})})},
		"a 13-byte nonce":                     {"1", mustCBOR(t, []any{mustCBOR(t, []any{uint64(1), append(bytes.Clone(nonce), 1), ct})})},
		"a 15-byte ciphertext":                {"1", mustCBOR(t, []any{mustCBOR(t, []any{uint64(1), nonce, ct[:15]})})},
		"four elements":                       {"1", mustCBOR(t, []any{mustCBOR(t, []any{uint64(1), nonce, ct, uint64(0)})})},
		"an object that is not an array":      {"1", mustCBOR(t, []any{bytes.Repeat([]byte{0x01}, 40)})},
		"an object with a trailing byte":      {"1", mustCBOR(t, []any{append(sealedObject(t, 32, 0x76), 0x00)})},
		"the bare object as the body":         {"1", sealedObject(t, 32, 0x77)},
		"a body element that is not a bstr":   {"1", mustCBOR(t, []any{[]any{uint64(1)}})},
		"two body elements":                   {"1", mustCBOR(t, []any{sealedObject(t, 32, 0x78), sealedObject(t, 32, 0x79)})},
		"a body that is a bstr, not an array": {"1", mustCBOR(t, sealedObject(t, 32, 0x7a))},
	} {
		t.Run(name, func(t *testing.T) {
			wantRefusal(t, name, backupReq(t, h, http.MethodPut, "/v1/backups/"+c.kind+"/0", s.enrolled, c.body),
				http.StatusBadRequest, "E_INVALID_REQUEST")
		})
	}

	req := httptest.NewRequestWithContext(ctx, http.MethodPut, "/v1/backups/0/0", bytes.NewReader(mustCBOR(t, []any{rootObject(t, 0x7b)})))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+s.enrolled)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	wantRefusal(t, "a JSON Content-Type", rec, http.StatusUnsupportedMediaType, "E_INVALID_REQUEST")

	if rows, err := d.Repo.ListBackups(ctx, s.user.ID, 0); err != nil || len(rows) != 0 {
		t.Fatalf("root rows after refusals = %+v, %v; want none", rows, err)
	}
	if rows, err := d.Repo.ListBackups(ctx, s.user.ID, 1); err != nil || len(rows) != 1 || !bytes.Equal(rows[0].BlobID, objectID(big)) {
		t.Fatalf("state rows = %+v, %v; want only the accepted one", rows, err)
	}
}

// L-HTTP-50: backup bytes count against blobs.store_max_bytes (and, by boundary ruling 2, against
// the uploader's quota: TestBackupsCountTowardTheUploadersQuota). Attacker: another user can fill
// the instance store with attachments (each bounded by quota_bytes_per_user) and so fail an honest
// user's upload; the client keeps its objects and retries.
func TestBackupsCountAgainstTheInstanceStore(t *testing.T) {
	h, d := newBackupAPI(t, func(c *config.Config) {
		c.Blobs.StoreMaxBytes = 200
	})
	s := backupSessions(t, d)
	ctx := t.Context()
	root := rootObject(t, 0x81)
	wantStored(t, "a 103-byte root under a 200-byte store", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)

	state := sealedObject(t, 120, 0x82) // 137 bytes: 103 + 137 > 200
	wantRefusal(t, "a state that overflows the store", putObject(t, h, "1", s.enrolled, state), http.StatusInsufficientStorage, "E_STORAGE_FULL")
	if _, err := d.Repo.GetBlob(ctx, objectID(state)); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the refused state's blobs row: %v, want ErrNotFound", err)
	}
	if _, err := d.Blobs.Stat(objectID(state)); !errors.Is(err, blob.ErrNotFound) {
		t.Fatalf("the refused state's file: %v, want blob.ErrNotFound", err)
	}
	wantRefusal(t, "GET the refused state", backupReq(t, h, http.MethodGet, "/v1/backups/1/0", s.enrolled, nil), http.StatusNotFound, "E_NOT_FOUND")

	wantStored(t, "the stored root again (no new bytes)", putObject(t, h, "0", s.enrolled, root), http.StatusOK, root)
	small := sealedObject(t, 60, 0x83) // 77 bytes: 103 + 77 <= 200
	wantStored(t, "a state that fits", putObject(t, h, "1", s.enrolled, small), http.StatusCreated, small)
}

// Boundary ruling 2 (task 6 scan): backup objects count toward the uploader's
// blobs.quota_bytes_per_user with their attachments, each distinct blob once, and a refusal is the
// blob route's 507 E_STORAGE_FULL. A replaced state object leaves the count with its row, so
// replacing it at the quota nets out. Attacker: before this, backups counted only against the
// instance-wide store_max_bytes, so one user could fill the instance through state replacements
// alone; now each user's own quota bounds what their sessions store. Only the user's own enrolled
// sessions reach the route, so no one can spend another user's quota.
func TestBackupsCountTowardTheUploadersQuota(t *testing.T) {
	h, d := newBackupAPI(t, func(c *config.Config) {
		c.Blobs.QuotaBytesPerUser = 240
	})
	s := backupSessions(t, d)
	ctx := t.Context()
	used := func(what string, want int64) {
		t.Helper()
		if n, err := d.Repo.UserBlobBytes(ctx, s.user.ID); err != nil || n != want {
			t.Fatalf("%s: UserBlobBytes = %d, %v; want %d", what, n, err, want)
		}
	}
	root := rootObject(t, 0x91)
	wantStored(t, "a root under the quota", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	used("after the root", 103)
	s1 := sealedObject(t, 120, 0x92) // 137 bytes: 103 + 137 = 240, exactly the quota
	wantStored(t, "a state that reaches the quota", putObject(t, h, "1", s.enrolled, s1), http.StatusCreated, s1)
	used("at the quota", 240)

	s2 := sealedObject(t, 120, 0x93) // the same size: the replacement nets out
	wantStored(t, "a same-size replacement at the quota", putObject(t, h, "1", s.enrolled, s2), http.StatusOK, s2)
	used("after a replacement", 240)

	big := sealedObject(t, 121, 0x94) // 138 bytes: 103 + 138 > 240
	wantRefusal(t, "a replacement past the quota", putObject(t, h, "1", s.enrolled, big), http.StatusInsufficientStorage, "E_STORAGE_FULL")
	used("after the refusal", 240)
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/1/0", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || len(out) != 2 || !bytes.Equal(out[0].([]byte), s2) {
		t.Fatalf("the state after a refused replacement = %d %v, want s2 unchanged", rec.Code, out)
	}
	// The refused bytes were written before the exact check: an orphan, marked for the sweeper and
	// counted toward nobody's quota.
	if row, err := d.Repo.GetBlob(ctx, objectID(big)); err != nil || row.UnrefSince == nil {
		t.Fatalf("the refused state's blobs row = %+v, %v; want it marked unreferenced", row, err)
	}

	// Another user at zero is under the quota; the first user's objects are not theirs.
	other := backupSessions(t, d)
	wantStored(t, "another user's root", putObject(t, h, "0", other.enrolled, rootObject(t, 0x95)), http.StatusCreated, rootObject(t, 0x95))
	if n, err := d.Repo.UserBlobBytes(ctx, other.user.ID); err != nil || n != 103 {
		t.Fatalf("the other user's count = %d, %v; want 103", n, err)
	}

	// A user whose quota is already spent is refused even a root.
	full, fd := newBackupAPI(t, func(c *config.Config) {
		c.Blobs.QuotaBytesPerUser = 102
	})
	fs := backupSessions(t, fd)
	wantRefusal(t, "a root over the quota", putObject(t, full, "0", fs.enrolled, rootObject(t, 0x96)), http.StatusInsufficientStorage, "E_STORAGE_FULL")
	if rows, err := fd.Repo.ListBackups(ctx, fs.user.ID, 0); err != nil || len(rows) != 0 {
		t.Fatalf("root rows after a quota refusal = %+v, %v; want none", rows, err)
	}
}

// BACKUPS-RECOVERY-01, the quota half: the quota check for a state replacement is the delta over
// the object it replaces, so a replacement no larger than its predecessor never fails it, even for
// a user already at or past the quota (an operator lowered it, or attachments filled it). Before the
// fix the whole user count was checked after the upsert, so such a user could not re-seal the state
// object at all — and revoking another device starts with that PUT. A larger replacement is still
// held to the quota.
func TestAStateReplacementNoLargerThanItsPredecessorNeverFailsTheQuota(t *testing.T) {
	h, d := newBackupAPI(t, func(c *config.Config) {
		c.Blobs.QuotaBytesPerUser = 240
	})
	s := backupSessions(t, d)
	root := rootObject(t, 0xd1)
	wantStored(t, "the root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	s1 := sealedObject(t, 120, 0xd2) // 137 bytes: 103 + 137 = 240, exactly the quota
	wantStored(t, "a state at the quota", putObject(t, h, "1", s.enrolled, s1), http.StatusCreated, s1)

	d.Config.Blobs.QuotaBytesPerUser = 200 // the user is now 40 bytes past it
	s2 := sealedObject(t, 120, 0xd3)       // the same size
	wantStored(t, "an equal-size replacement past the quota", putObject(t, h, "1", s.enrolled, s2), http.StatusOK, s2)
	s3 := sealedObject(t, 100, 0xd4) // smaller
	wantStored(t, "a smaller replacement past the quota", putObject(t, h, "1", s.enrolled, s3), http.StatusOK, s3)
	s4 := sealedObject(t, 101, 0xd5) // one byte larger than its predecessor, and 103 + 118 > 200
	wantRefusal(t, "a larger replacement past the quota", putObject(t, h, "1", s.enrolled, s4), http.StatusInsufficientStorage, "E_STORAGE_FULL")
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/1/0", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || len(out) != 2 || !bytes.Equal(out[0].([]byte), s3) {
		t.Fatalf("the state after a refused larger replacement = %d %v, want s3 unchanged", rec.Code, out)
	}

	// A larger replacement that fits is admitted as before.
	d.Config.Blobs.QuotaBytesPerUser = 240
	wantStored(t, "a larger replacement under the quota", putObject(t, h, "1", s.enrolled, s4), http.StatusOK, s4)
}

// wantNothingStored asserts that a refused PUT left no row, no blobs row and no file for object.
func wantNothingStored(t *testing.T, d api.Deps, user store.UserRow, kind int32, object []byte) {
	t.Helper()
	ctx := t.Context()
	if rows, err := d.Repo.ListBackups(ctx, user.ID, kind); err != nil || len(rows) != 0 {
		t.Fatalf("kind %d rows = %+v, %v; want none", kind, rows, err)
	}
	if _, err := d.Repo.GetBlob(ctx, objectID(object)); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the refused object's blobs row: %v, want ErrNotFound", err)
	}
	if _, err := d.Blobs.Stat(objectID(object)); !errors.Is(err, blob.ErrNotFound) {
		t.Fatalf("the refused object's file: %v, want blob.ErrNotFound", err)
	}
}

// Boundary ruling 1 (task 6 scan): an administrator's purge tombstones a blob id, and every route
// that stores bytes under their hash refuses those bytes again with the blob route's 410 E_PRUNED;
// without it, content addressing would let anyone holding the purged ciphertext re-upload it as a
// backup object and get the same name back. Attacker: only an enrolled session of the uploader
// reaches the route, and the refusal is about the bytes, not the user: no honest client's backup
// object is the hash of content an administrator removed.
func TestAPurgedBlobCannotBeStoredAsABackup(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	root, state := rootObject(t, 0xc1), sealedObject(t, 200, 0xc2)
	for _, object := range [][]byte{root, state} {
		if err := d.Repo.PutBlobTombstone(t.Context(), objectID(object), "takedown", s.user.ID, d.Clock.Now().Unix()); err != nil {
			t.Fatalf("PutBlobTombstone: %v", err)
		}
	}
	wantRefusal(t, "PUT of a purged root", putObject(t, h, "0", s.enrolled, root), http.StatusGone, "E_PRUNED")
	wantNothingStored(t, d, s.user, 0, root)
	wantRefusal(t, "PUT of a purged state", putObject(t, h, "1", s.enrolled, state), http.StatusGone, "E_PRUNED")
	wantNothingStored(t, d, s.user, 1, state)
}

// purgeAfterFirstCheck is the repository the backup handler reads through, with an administrator's
// purge committing right after the handler's first tombstone read: the bytes were not purged when
// the request arrived and are by the time its row would be written.
type purgeAfterFirstCheck struct {
	store.Repository
	by   store.UserRow
	at   int64
	done bool
}

func (p *purgeAfterFirstCheck) GetBlobTombstone(ctx context.Context, blobID []byte) (bool, error) {
	tomb, err := p.Repository.GetBlobTombstone(ctx, blobID)
	if !p.done {
		p.done = true
		if perr := p.PutBlobTombstone(ctx, blobID, "takedown", p.by.ID, p.at); perr != nil {
			return false, perr
		}
	}
	return tomb, err
}

// Boundary ruling 1, the transaction half: a purge that commits between the first check and the
// transaction that records the object is honoured there too, as the blob route's fix wave I9 does,
// and the bytes the request wrote are removed.
func TestABackupRacingAPurgeOfTheSameBytesLeavesNothing(t *testing.T) {
	_, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	racing := &purgeAfterFirstCheck{Repository: d.Repo, by: s.user, at: d.Clock.Now().Unix()}
	d.Repo = racing
	m := server.NewMux()
	api.Register(m, d)
	state := sealedObject(t, 200, 0xc3)
	wantRefusal(t, "PUT racing a purge", putObject(t, m, "1", s.enrolled, state), http.StatusGone, "E_PRUNED")
	if !racing.done {
		t.Fatal("the handler never read the tombstone before the transaction; the race was not run")
	}
	wantNothingStored(t, d, s.user, 1, state)
}

// L-HTTP common rule: the four routes spend the device session's read and write buckets.
func TestTheBackupRoutesSpendTheDeviceBuckets(t *testing.T) {
	h, d := newTestAPIWithConfig(t, func(c *config.Config) {
		c.Limits.Rate.WriteBurst, c.Limits.Rate.ReadBurst = 1, 1
	})
	s := backupSessions(t, d)
	root := rootObject(t, 0x91)
	wantStored(t, "the first PUT", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	wantRefusal(t, "a second PUT", putObject(t, h, "1", s.enrolled, sealedObject(t, 32, 0x92)), http.StatusTooManyRequests, "E_RATE_LIMITED")
	wantRefusal(t, "a DELETE", backupReq(t, h, http.MethodDelete, "/v1/backups/0/0", s.enrolled, nil), http.StatusTooManyRequests, "E_RATE_LIMITED")
	if rec := backupReq(t, h, http.MethodGet, "/v1/backups", s.pending, nil); rec.Code != http.StatusOK {
		t.Fatalf("the first GET = %d, want 200", rec.Code)
	}
	wantRefusal(t, "a second GET", backupReq(t, h, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil), http.StatusTooManyRequests, "E_RATE_LIMITED")
}

// Requirement 10: a composition root that forgot the blob store refuses rather than half-writes.
func TestAnUnwiredBackupStoreFailsClosed(t *testing.T) {
	_, d := newBackupAPI(t, nil)
	d.Blobs = nil
	m := server.NewMux()
	api.Register(m, d)
	s := backupSessions(t, d)
	wantRefusal(t, "PUT without a store", putObject(t, m, "0", s.enrolled, rootObject(t, 0xa1)), http.StatusInternalServerError, "E_INTERNAL")
	if rows, err := d.Repo.ListBackups(t.Context(), s.user.ID, 0); err != nil || len(rows) != 0 {
		t.Fatalf("rows after an unwired PUT = %+v, %v; want none", rows, err)
	}
	wantRefusal(t, "GET root without a store", backupReq(t, m, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil), http.StatusInternalServerError, "E_INTERNAL")
	rec := backupReq(t, m, http.MethodGet, "/v1/backups", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || len(out) != 0 {
		t.Fatalf("GET /v1/backups without a store = %d %v, want 200 []", rec.Code, out)
	}
}

// L-HTTP-52: a row whose bytes are gone is a server fault, never a 404 that would tell the client
// to upload a new root.
func TestAStoredObjectThatCannotBeReadIsAServerFault(t *testing.T) {
	h, d := newBackupAPI(t, nil)
	s := backupSessions(t, d)
	root := rootObject(t, 0xb1)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	if err := d.Blobs.Delete(objectID(root)); err != nil {
		t.Fatalf("Delete: %v", err)
	}
	wantRefusal(t, "GET a root whose file is gone", backupReq(t, h, http.MethodGet, "/v1/backups/0/0", s.enrolled, nil),
		http.StatusInternalServerError, "E_INTERNAL")
}

// ---------------------------------------------------------------- Part C wave 1: kinds 2 to 7

// accountChangedFake records the op 13 nudges PUT /v1/backups hands the gateway.
type accountChangedFake struct {
	mu    sync.Mutex
	calls []accountChangedCall
}

type accountChangedCall struct {
	user, except id.ID
	frame        gateway.Frame
}

func (f *accountChangedFake) DeliverUserExcept(user, except id.ID, fr gateway.Frame) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls = append(f.calls, accountChangedCall{user: user, except: except, frame: fr})
}

func (f *accountChangedFake) taken() []accountChangedCall {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := f.calls
	f.calls = nil
	return out
}

// newSyncAPI is newBackupAPI with the op 13 gateway fake wired.
func newSyncAPI(t *testing.T, tune func(*config.Config)) (http.Handler, api.Deps, *accountChangedFake) {
	t.Helper()
	gw := &accountChangedFake{}
	h, d := newTestAPIFull(t, func(c *config.Config) {
		c.Limits.Rate.ReadBurst, c.Limits.Rate.WriteBurst = 1000, 1000
		if tune != nil {
			tune(c)
		}
	}, func(d *api.Deps) { d.AccountChanged = gw })
	return h, d, gw
}

// sameUserDevice adds a second device to the user and answers it with an enrolled session.
func sameUserDevice(t *testing.T, d api.Deps, user store.UserRow) (store.DeviceRow, string) {
	t.Helper()
	ctx := t.Context()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	now := d.Clock.Now().Unix()
	dev := store.DeviceRow{ID: id.New(), UserID: user.ID, DSKPub: pub, CredentialBlob: []byte{1}, VerifiedAt: &now, LastSeen: now, Created: now}
	if err := d.Repo.CreateDevice(ctx, dev); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	nonce, _, err := d.Sessions.Challenge(ctx, dev.ID)
	if err != nil {
		t.Fatalf("Challenge: %v", err)
	}
	pre := auth.SessionPreimage(d.Sessions.InstanceID(), dev.ID, nonce, auth.PurposeSession)
	tok, err := d.Sessions.Establish(ctx, auth.EstablishRequest{DeviceID: dev.ID, Nonce: nonce, Purpose: auth.PurposeSession, Sig: ed25519.Sign(priv, pre)})
	if err != nil {
		t.Fatalf("Establish: %v", err)
	}
	return dev, tok.Token
}

// putWith is a backup PUT carrying one precondition header (none when name is empty).
func putWith(t *testing.T, h http.Handler, path, token string, object []byte, name, value string) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, path, bytes.NewReader(mustCBOR(t, []any{object})))
	req.Header.Set("Content-Type", "application/cbor")
	req.Header.Set("Authorization", "Bearer "+token)
	if name != "" {
		req.Header.Set(name, value)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func putFirst(t *testing.T, h http.Handler, kind, token string, object []byte) *httptest.ResponseRecorder {
	t.Helper()
	return putWith(t, h, "/v1/backups/"+kind+"/0", token, object, "If-None-Match", "*")
}

func putOver(t *testing.T, h http.Handler, kind, token string, object []byte, version uint64) *httptest.ResponseRecorder {
	t.Helper()
	return putWith(t, h, "/v1/backups/"+kind+"/0", token, object, "If-Match", `"`+strconv.FormatUint(version, 10)+`"`)
}

// wantVersioned asserts a kinds 2 to 7 PUT's answer: [SHA-256(object), len(object), version].
func wantVersioned(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, object []byte, version uint64) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s = %d, want %d; body %x", what, rec.Code, status, rec.Body.Bytes())
	}
	if out := cborArray(t, rec); !reflect.DeepEqual(out, []any{objectID(object), uint64(len(object)), version}) {
		t.Fatalf("%s body = %v, want [blob_id, %d, %d]", what, out, len(object), version)
	}
}

// wantConflict asserts 409 E_BACKUP_CONFLICT whose extra element is the stored version.
func wantConflict(t *testing.T, what string, rec *httptest.ResponseRecorder, current uint64) {
	t.Helper()
	wantRefusal(t, what, rec, http.StatusConflict, "E_BACKUP_CONFLICT")
	if out := cborArray(t, rec); len(out) != 4 || out[2] != nil || out[3] != current {
		t.Fatalf("%s body = %v, want [code, detail, null, %d]", what, out, current)
	}
}

// Every kind round-trips. A chunk (kind 2) is addressed by its device; a section (kinds 3 to 7)
// is the user's own at chunk 0. GET of kinds 2 to 7 answers [object, created, version]; kinds 0
// and 1 keep their two elements; kind 8 is not a kind.
func TestBackupKindsTwoToSevenAreServed(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	now := uint64(d.Clock.Now().Unix())
	dev := s.device.ID.String()

	chunk := sealedObject(t, 4<<20, 0x20) // the largest chunk: 4 MiB of ciphertext fits the 4 MiB + 1 KiB cap
	wantVersioned(t, "PUT chunk 1", putWith(t, h, "/v1/backups/2/1", s.enrolled, chunk, "", ""), http.StatusCreated, chunk, 1)
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/2/1?device="+dev, s.pending, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{chunk, now, uint64(1)}) {
		t.Fatalf("GET chunk 1 = %d, %d elements; want 200 [object, created, 1]", rec.Code, len(out))
	}
	wantRefusal(t, "a chunk over 4 MiB + 1 KiB", putWith(t, h, "/v1/backups/2/2", s.enrolled, sealedObject(t, 4<<20+1024, 0x21), "", ""),
		http.StatusRequestEntityTooLarge, "E_TOO_LARGE")

	caps := map[string]int{"3": 1 << 20, "4": 256 << 10, "5": 256 << 10, "6": 256 << 10, "7": 256 << 10}
	for kind := 3; kind <= 7; kind++ {
		k := strconv.Itoa(kind)
		// Ciphertext of exactly the kind's nominal size fits: the array, bstr heads and nonce add
		// under the 64 bytes each cap allows beyond it. 64 more bytes of ciphertext do not.
		object := sealedObject(t, caps[k], byte(0x30+kind))
		wantVersioned(t, "PUT kind "+k, putFirst(t, h, k, s.enrolled, object), http.StatusCreated, object, 1)
		rec := backupReq(t, h, http.MethodGet, "/v1/backups/"+k+"/0", s.pending, nil)
		if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{object, now, uint64(1)}) {
			t.Fatalf("GET kind %s = %d, %d elements; want 200 [object, created, 1]", k, rec.Code, len(out))
		}
		wantRefusal(t, "kind "+k+" over its cap", putOver(t, h, k, s.enrolled, sealedObject(t, caps[k]+64, byte(0x40+kind)), 1),
			http.StatusRequestEntityTooLarge, "E_TOO_LARGE")
	}
	root, state := rootObject(t, 0x28), sealedObject(t, 64, 0x29)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	wantStored(t, "PUT state", putObject(t, h, "1", s.enrolled, state), http.StatusCreated, state)
	for path, object := range map[string][]byte{"/v1/backups/0/0": root, "/v1/backups/1/0": state} {
		rec := backupReq(t, h, http.MethodGet, path, s.enrolled, nil)
		if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{object, now}) {
			t.Fatalf("GET %s = %d %v, want the two-element answer", path, rec.Code, out)
		}
	}
	for _, path := range []string{"/v1/backups/8/0", "/v1/backups/8/1"} {
		wantRefusal(t, "PUT "+path, putWith(t, h, path, s.enrolled, state, "If-None-Match", "*"), http.StatusNotFound, "E_NOT_FOUND")
		wantRefusal(t, "GET "+path, backupReq(t, h, http.MethodGet, path, s.enrolled, nil), http.StatusNotFound, "E_NOT_FOUND")
	}
	// A chunk is read by its device: a GET with none, or with a malformed one, is refused, and a
	// section takes none.
	wantRefusal(t, "GET a chunk with no device", backupReq(t, h, http.MethodGet, "/v1/backups/2/1", s.enrolled, nil),
		http.StatusBadRequest, "E_INVALID_REQUEST")
	wantRefusal(t, "GET a chunk with a malformed device", backupReq(t, h, http.MethodGet, "/v1/backups/2/1?device=XYZ", s.enrolled, nil),
		http.StatusBadRequest, "E_INVALID_REQUEST")
	wantRefusal(t, "GET a chunk with an uppercase device", backupReq(t, h, http.MethodGet, "/v1/backups/2/1?device="+"ABCDEF"+dev[6:], s.enrolled, nil),
		http.StatusBadRequest, "E_INVALID_REQUEST")
	wantRefusal(t, "GET a section naming a device", backupReq(t, h, http.MethodGet, "/v1/backups/4/0?device="+dev, s.enrolled, nil),
		http.StatusBadRequest, "E_INVALID_REQUEST")
	wantRefusal(t, "PUT a chunk naming a device", putWith(t, h, "/v1/backups/2/3?device="+dev, s.enrolled, state, "", ""),
		http.StatusBadRequest, "E_INVALID_REQUEST")
}

// Kinds 3 to 7 are compare-and-swap: no precondition is 428; If-None-Match: * on a stored section
// and If-Match of another version are 409 E_BACKUP_CONFLICT carrying the stored version. A
// replacement answers the stored version plus one, and the bytes it replaced are deleted at once.
func TestASectionWriteNeedsAPrecondition(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	ctx := t.Context()
	a, b, c := sealedObject(t, 300, 0x51), sealedObject(t, 310, 0x52), sealedObject(t, 320, 0x53)

	wantRefusal(t, "a section PUT with no precondition", putWith(t, h, "/v1/backups/4/0", s.enrolled, a, "", ""),
		http.StatusPreconditionRequired, "E_INVALID_REQUEST")
	for _, hv := range [][2]string{
		{"If-Match", "1"}, {"If-Match", `"x"`}, {"If-Match", `"01"`}, {"If-Match", "*"}, {"If-None-Match", `"1"`},
		{"If-Match", `W/"1"`}, {"If-Match", `"18446744073709551616"`}, {"If-Match", `""`}, {"If-Match", `"-1"`},
	} {
		wantRefusal(t, hv[0]+": "+hv[1], putWith(t, h, "/v1/backups/4/0", s.enrolled, a, hv[0], hv[1]),
			http.StatusBadRequest, "E_INVALID_REQUEST")
	}
	// Both headers at once are refused, whatever either says.
	both := httptest.NewRequestWithContext(t.Context(), http.MethodPut, "/v1/backups/4/0", bytes.NewReader(mustCBOR(t, []any{a})))
	both.Header.Set("Content-Type", "application/cbor")
	both.Header.Set("Authorization", "Bearer "+s.enrolled)
	both.Header.Set("If-Match", `"1"`)
	both.Header.Set("If-None-Match", "*")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, both)
	wantRefusal(t, "If-Match and If-None-Match together", rec, http.StatusBadRequest, "E_INVALID_REQUEST")
	wantConflict(t, "If-Match on a section never written", putOver(t, h, "4", s.enrolled, a, 1), 0)
	wantNothingStored(t, d, s.user, 4, a)

	wantVersioned(t, "the first write", putFirst(t, h, "4", s.enrolled, a), http.StatusCreated, a, 1)
	wantConflict(t, "If-None-Match: * on a stored section", putFirst(t, h, "4", s.enrolled, b), 1)
	wantConflict(t, "If-Match of a version not stored", putOver(t, h, "4", s.enrolled, b, 2), 1)
	if _, err := d.Blobs.Stat(objectID(b)); !errors.Is(err, blob.ErrNotFound) {
		t.Fatalf("a refused section's bytes: %v, want them removed", err)
	}
	wantVersioned(t, "If-Match of the stored version", putOver(t, h, "4", s.enrolled, b, 1), http.StatusOK, b, 2)
	if _, err := d.Repo.GetBlob(ctx, objectID(a)); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the replaced section's blobs row: %v, want ErrNotFound", err)
	}
	if _, err := d.Blobs.Stat(objectID(a)); !errors.Is(err, blob.ErrNotFound) {
		t.Fatalf("the replaced section's file: %v, want blob.ErrNotFound", err)
	}
	wantConflict(t, "the old version again", putOver(t, h, "4", s.enrolled, c, 1), 2)
	// Sections are separate: kind 5 starts at its own first write.
	wantVersioned(t, "kind 5's first write", putFirst(t, h, "5", s.enrolled, c), http.StatusCreated, c, 1)
	if row, err := d.Repo.GetBackup(ctx, s.user.ID, 4, id.ID{}, 0); err != nil || row.Version != 2 || !bytes.Equal(row.BlobID, objectID(b)) {
		t.Fatalf("kind 4 = %+v, %v; want b at version 2", row, err)
	}
}

// Two devices race one section from the same version: exactly one wins with the next version, the
// other is 409 with it, and of the objects only the winner's is left on disk. Eight rounds, on
// both engines (DILLA_TEST_PG adds Postgres, where the users-row lock is what serialises them).
func TestTwoDevicesRacingOneSectionOneWins(t *testing.T) {
	engines := map[string]store.Repository{"sqlite": newAPIRepo(t)}
	if pg, ok := policyEngines(t)["postgres"]; ok {
		engines["postgres"] = pg
	}
	for engine, repo := range engines {
		t.Run(engine, func(t *testing.T) {
			gw := &accountChangedFake{}
			h, d := newTestAPIFullWithRepo(t, repo, func(c *config.Config) {
				c.Limits.Rate.ReadBurst, c.Limits.Rate.WriteBurst = 1000, 1000
			}, func(d *api.Deps) { d.AccountChanged = gw })
			s := backupSessions(t, d)
			_, other := sameUserDevice(t, d, s.user)
			stored := sealedObject(t, 200, 0x60)
			wantVersioned(t, "the first write", putFirst(t, h, "6", s.enrolled, stored), http.StatusCreated, stored, 1)
			gw.taken()
			for round := uint64(1); round <= 8; round++ {
				objects := [2][]byte{sealedObject(t, 210, byte(2*round)), sealedObject(t, 220, byte(2*round+1))}
				tokens := [2]string{s.enrolled, other}
				var recs [2]*httptest.ResponseRecorder
				var wg sync.WaitGroup
				for i := range 2 {
					wg.Go(func() {
						req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, "/v1/backups/6/0", bytes.NewReader(mustCBOR(t, []any{objects[i]})))
						req.Header.Set("Content-Type", "application/cbor")
						req.Header.Set("Authorization", "Bearer "+tokens[i])
						req.Header.Set("If-Match", `"`+strconv.FormatUint(round, 10)+`"`)
						recs[i] = httptest.NewRecorder()
						h.ServeHTTP(recs[i], req)
					})
				}
				wg.Wait()
				win, lose := 0, 1
				if recs[0].Code != http.StatusOK {
					win, lose = 1, 0
				}
				wantVersioned(t, "the winner", recs[win], http.StatusOK, objects[win], round+1)
				wantConflict(t, "the loser", recs[lose], round+1)
				for what, object := range map[string][]byte{"the replaced object": stored, "the loser's object": objects[lose]} {
					if _, err := d.Blobs.Stat(objectID(object)); !errors.Is(err, blob.ErrNotFound) {
						t.Fatalf("round %d: %s is still on disk: %v", round, what, err)
					}
				}
				if _, err := d.Blobs.Stat(objectID(objects[win])); err != nil {
					t.Fatalf("round %d: the winner's object: %v", round, err)
				}
				if row, err := d.Repo.GetBackup(t.Context(), s.user.ID, 6, id.ID{}, 0); err != nil || row.Version != round+1 || !bytes.Equal(row.BlobID, objectID(objects[win])) {
					t.Fatalf("round %d: kind 6 = %+v, %v; want the winner at version %d", round, row, err, round+1)
				}
				if calls := gw.taken(); len(calls) != 1 {
					t.Fatalf("round %d: %d nudges, want one for the winner", round, len(calls))
				}
				stored = objects[win]
			}
		})
	}
}

// A chunk is insert-only per (user, writing device, chunk_seq): the same bytes again are 200,
// different bytes 409 E_INVALID_REQUEST with the first kept. Another device of the user writes
// its own chunk 1, and any device of the user reads either; another user's device is not found.
func TestAChunkIsInsertOnlyPerDevice(t *testing.T) {
	h, d, gw := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	devB, tokB := sameUserDevice(t, d, s.user)
	stranger := backupSessions(t, d)
	now := uint64(d.Clock.Now().Unix())
	a, b := sealedObject(t, 500, 0x71), sealedObject(t, 600, 0x72)

	wantVersioned(t, "A's chunk 1", putWith(t, h, "/v1/backups/2/1", s.enrolled, a, "", ""), http.StatusCreated, a, 1)
	wantVersioned(t, "A's chunk 1 again", putWith(t, h, "/v1/backups/2/1", s.enrolled, a, "", ""), http.StatusOK, a, 1)
	wantRefusal(t, "other bytes as A's chunk 1", putWith(t, h, "/v1/backups/2/1", s.enrolled, b, "", ""),
		http.StatusConflict, "E_INVALID_REQUEST")
	wantVersioned(t, "B's chunk 1", putWith(t, h, "/v1/backups/2/1", tokB, b, "", ""), http.StatusCreated, b, 1)
	// A chunk write takes no precondition; one that carries a header is still insert-only.
	wantVersioned(t, "A's chunk 2 with If-None-Match", putWith(t, h, "/v1/backups/2/2", s.enrolled, b, "If-None-Match", "*"), http.StatusCreated, b, 1)

	for _, c := range []struct {
		device id.ID
		token  string
		object []byte
	}{{s.device.ID, tokB, a}, {devB.ID, s.enrolled, b}, {s.device.ID, s.enrolled, a}} {
		rec := backupReq(t, h, http.MethodGet, "/v1/backups/2/1?device="+c.device.String(), c.token, nil)
		if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{c.object, now, uint64(1)}) {
			t.Fatalf("GET chunk 1 of %s = %d, want 200 with its bytes", c.device, rec.Code)
		}
	}
	wantRefusal(t, "a stranger reading A's chunk", backupReq(t, h, http.MethodGet, "/v1/backups/2/1?device="+s.device.ID.String(), stranger.enrolled, nil),
		http.StatusNotFound, "E_NOT_FOUND")
	wantRefusal(t, "A reading a chunk A's device never wrote", backupReq(t, h, http.MethodGet, "/v1/backups/2/9?device="+s.device.ID.String(), s.enrolled, nil),
		http.StatusNotFound, "E_NOT_FOUND")
	if calls := gw.taken(); len(calls) != 0 {
		t.Fatalf("chunk writes nudged %d times, want none (op 13 is for kinds 3 to 7)", len(calls))
	}
}

// GET /v1/backups keeps its shape for alpha.9's strict decoder: kinds 0 and 1 only, four elements
// each, whatever kinds 2 to 7 hold.
func TestTheLegacyListStillListsOnlyRootAndState(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	now := uint64(d.Clock.Now().Unix())
	root, state := rootObject(t, 0x81), sealedObject(t, 90, 0x82)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	wantStored(t, "PUT state", putObject(t, h, "1", s.enrolled, state), http.StatusCreated, state)
	wantVersioned(t, "PUT chunk", putWith(t, h, "/v1/backups/2/1", s.enrolled, sealedObject(t, 80, 0x83), "", ""), http.StatusCreated, sealedObject(t, 80, 0x83), 1)
	for kind := 3; kind <= 7; kind++ {
		object := sealedObject(t, 70, byte(0x84+kind))
		wantVersioned(t, "PUT kind "+strconv.Itoa(kind), putFirst(t, h, strconv.Itoa(kind), s.enrolled, object), http.StatusCreated, object, 1)
	}
	rec := backupReq(t, h, http.MethodGet, "/v1/backups", s.enrolled, nil)
	want := []any{
		[]any{uint64(0), uint64(0), uint64(103), now},
		[]any{uint64(1), uint64(0), uint64(len(state)), now},
	}
	if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, want) {
		t.Fatalf("GET /v1/backups = %d %v, want only the root and the state", rec.Code, out)
	}
}

// GET /v1/backups/index is a socket route (enrolled or pending) answering [rows, next]: kinds 2 to
// 7 as [kind, device_id, chunk_seq, size, created, version], by kind, then device, then chunk, and
// next null when the page holds the last row.
func TestTheIndexListsArchiveAndSections(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	devB, tokB := sameUserDevice(t, d, s.user)
	clk := d.Clock.(*clock.Fake)
	t0 := uint64(clk.Now().Unix())
	m := muxOf(t, h)
	if !slices.Contains(m.SocketPatterns(), "GET /v1/backups/index") || slices.Contains(m.Patterns(), "GET /v1/backups/index") {
		t.Fatal("GET /v1/backups/index is not a socket-only route")
	}

	rec := backupReq(t, h, http.MethodGet, "/v1/backups/index", s.pending, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{[]any{}, nil}) {
		t.Fatalf("the index with nothing stored = %d %v, want 200 [[], null]", rec.Code, out)
	}
	root := rootObject(t, 0x91)
	wantStored(t, "PUT root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	chunks := map[string][]byte{"A1": sealedObject(t, 40, 0x92), "A2": sealedObject(t, 41, 0x93), "B1": sealedObject(t, 42, 0x94)}
	putWith(t, h, "/v1/backups/2/2", s.enrolled, chunks["A2"], "", "")
	putWith(t, h, "/v1/backups/2/1", tokB, chunks["B1"], "", "")
	putWith(t, h, "/v1/backups/2/1", s.enrolled, chunks["A1"], "", "")
	manifest, settings := sealedObject(t, 50, 0x95), sealedObject(t, 51, 0x96)
	putFirst(t, h, "3", s.enrolled, manifest)
	clk.Advance(time.Minute)
	settings2 := sealedObject(t, 52, 0x97)
	putFirst(t, h, "4", tokB, settings)
	wantVersioned(t, "settings again", putOver(t, h, "4", s.enrolled, settings2, 1), http.StatusOK, settings2, 2)

	first, second := s.device.ID, devB.ID
	firstA := true
	if bytes.Compare(first[:], second[:]) > 0 {
		first, second, firstA = second, first, false
	}
	type entry struct {
		dev  id.ID
		seq  uint64
		name string
	}
	order := []entry{{first, 1, "A1"}, {first, 2, "A2"}, {second, 1, "B1"}}
	if !firstA {
		order = []entry{{first, 1, "B1"}, {second, 1, "A1"}, {second, 2, "A2"}}
	}
	var want []any
	for _, e := range order {
		want = append(want, []any{uint64(2), e.dev[:], e.seq, uint64(len(chunks[e.name])), t0, uint64(1)})
	}
	want = append(want,
		[]any{uint64(3), make([]byte, 16), uint64(0), uint64(len(manifest)), t0, uint64(1)},
		[]any{uint64(4), make([]byte, 16), uint64(0), uint64(len(settings2)), t0 + 60, uint64(2)},
	)
	for _, tok := range []string{s.enrolled, s.pending, tokB} {
		rec := backupReq(t, h, http.MethodGet, "/v1/backups/index", tok, nil)
		if out := cborArray(t, rec); rec.Code != http.StatusOK || !reflect.DeepEqual(out, []any{want, nil}) {
			t.Fatalf("the index = %d %v,\nwant [%v, null]", rec.Code, out, want)
		}
	}
	stranger := backupSessions(t, d)
	if out := cborArray(t, backupReq(t, h, http.MethodGet, "/v1/backups/index", stranger.enrolled, nil)); !reflect.DeepEqual(out, []any{[]any{}, nil}) {
		t.Fatalf("a stranger's index = %v, want [[], null]", out)
	}
	wantRefusal(t, "a provisional index", backupReq(t, h, http.MethodGet, "/v1/backups/index", s.provisional, nil),
		http.StatusForbidden, "E_PROVISIONAL_OUTSIDE_PAIRING")
}

// seedIndexRows stores n chunk rows of the user directly (blob rows included), with the given
// values for every one: the paging tests need more rows than are sensible to upload.
func seedIndexRows(t *testing.T, d api.Deps, user, device id.ID, n int, size, created, version, firstSeq uint64) {
	t.Helper()
	ctx := t.Context()
	err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		for i := range n {
			blobID := objectID([]byte("chunk " + strconv.Itoa(i) + " " + device.String()))
			if err := tx.PutBlob(ctx, store.BlobRow{BlobID: blobID, Size: size, StorageRef: "fs:x", Created: 1}); err != nil {
				return err
			}
			if err := tx.PutBackup(ctx, store.BackupRow{UserID: user, Kind: 2, DeviceID: device, ChunkSeq: firstSeq + uint64(i),
				BlobID: blobID, Created: int64(created), Version: version}); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		t.Fatalf("seed %d chunk rows: %v", n, err)
	}
}

// indexPage reads one page of the index after the cursor (nil for the first) and answers its rows
// and its next cursor.
func indexPage(t *testing.T, h http.Handler, token string, after []any) ([]any, []any) {
	t.Helper()
	path := "/v1/backups/index"
	if after != nil {
		path += "?after_kind=" + strconv.FormatUint(after[0].(uint64), 10) + "&after_device=" + hex.EncodeToString(after[1].([]byte)) +
			"&after_seq=" + strconv.FormatUint(after[2].(uint64), 10)
	}
	rec := backupReq(t, h, http.MethodGet, path, token, nil)
	out := cborArray(t, rec)
	if rec.Code != http.StatusOK || len(out) != 2 {
		t.Fatalf("GET %s = %d %v, want 200 [rows, next]", path, rec.Code, out)
	}
	rows, _ := out[0].([]any)
	next, _ := out[1].([]any)
	if out[1] != nil && len(next) != 3 {
		t.Fatalf("GET %s next = %v, want null or [kind, device_id, chunk_seq]", path, out[1])
	}
	return rows, next
}

// The index is paged at api.BackupIndexPage rows: one row more gives two pages, the first full with
// a next cursor naming its last row, the second holding the one left and next null; nothing is
// lost or repeated and the order holds across the boundary, the section after the chunks.
func TestTheIndexIsPaged(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	devB, _ := sameUserDevice(t, d, s.user)
	first, second := s.device.ID, devB.ID
	if bytes.Compare(first[:], second[:]) > 0 {
		first, second = second, first
	}
	// The boundary falls inside the second device's chunks.
	seedIndexRows(t, d, s.user.ID, first, api.BackupIndexPage-2, 100, 1, 1, 1)
	seedIndexRows(t, d, s.user.ID, second, 2, 100, 1, 1, 1)
	section := sealedObject(t, 60, 0xd1)
	wantVersioned(t, "a section", putFirst(t, h, "5", s.enrolled, section), http.StatusCreated, section, 1)

	rows, next := indexPage(t, h, s.pending, nil)
	if len(rows) != api.BackupIndexPage || next == nil {
		t.Fatalf("the first page = %d rows, next %v; want %d and a cursor", len(rows), next, api.BackupIndexPage)
	}
	last := rows[len(rows)-1].([]any)
	if !reflect.DeepEqual(next, last[:3]) {
		t.Fatalf("next = %v, want the last row's key %v", next, last[:3])
	}
	more, end := indexPage(t, h, s.pending, next)
	if len(more) != 1 || end != nil {
		t.Fatalf("the second page = %d rows, next %v; want 1 and null", len(more), end)
	}
	type key struct {
		kind uint64
		dev  string
		seq  uint64
	}
	seen := map[key]bool{}
	var prev key
	for i, r := range append(rows, more...) {
		row := r.([]any)
		k := key{row[0].(uint64), hex.EncodeToString(row[1].([]byte)), row[2].(uint64)}
		if seen[k] {
			t.Fatalf("row %d %v is listed twice", i, k)
		}
		seen[k] = true
		if i > 0 && (k.kind < prev.kind || k.kind == prev.kind && (k.dev < prev.dev || k.dev == prev.dev && k.seq <= prev.seq)) {
			t.Fatalf("row %d %v is out of order after %v", i, k, prev)
		}
		prev = k
	}
	if len(seen) != api.BackupIndexPage+1 || prev.kind != 5 {
		t.Fatalf("%d distinct rows ending at kind %d, want %d ending at the section", len(seen), prev.kind, api.BackupIndexPage+1)
	}
	// A cursor is all three parameters, well formed, or none.
	dev := first.String()
	for _, q := range []string{
		"?after_kind=2", "?after_kind=2&after_device=" + dev, "?after_kind=9&after_device=" + dev + "&after_seq=1",
		"?after_kind=2&after_device=XYZ&after_seq=1", "?after_kind=2&after_device=" + dev + "&after_seq=01",
		"?after_kind=2&after_device=" + "ABCDEF" + dev[6:] + "&after_seq=1",
		"?after_kind=2&after_kind=2&after_device=" + dev + "&after_seq=1",
	} {
		wantRefusal(t, "the cursor "+q, backupReq(t, h, http.MethodGet, "/v1/backups/index"+q, s.enrolled, nil),
			http.StatusBadRequest, "E_INVALID_REQUEST")
	}
}

// A full page of maximal rows (every number at its widest encoding) fits the gateway's frame with a
// wide margin, so the index never produces a frame that would take the connection down.
func TestAFullIndexPageFitsTheFrame(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	const widest = 1<<63 - 1
	seedIndexRows(t, d, s.user.ID, s.device.ID, api.BackupIndexPage+1, widest, widest, widest, widest-uint64(api.BackupIndexPage)-1)
	frameBudget := d.Config.MaxFrameBytes()
	if frameBudget == 0 {
		frameBudget = 197120 // the gateway's default (gateway.Options.MaxFrameBytes) when the config is not derived
	}
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/index", s.enrolled, nil)
	out := cborArray(t, rec)
	if rows, _ := out[0].([]any); rec.Code != http.StatusOK || len(out) != 2 || len(rows) != api.BackupIndexPage || out[1] == nil {
		t.Fatalf("a full page = %d, want 200 with %d rows and a cursor", rec.Code, api.BackupIndexPage)
	}
	// The response frame adds [id, status, body] and the frame's own [op, n, group, payload] heads:
	// well under 64 bytes. Half the budget is the margin asked of a page.
	t.Logf("a full page of maximal rows: %d bytes of body, frame budget %d", rec.Body.Len(), frameBudget)
	if size := uint64(rec.Body.Len()) + 64; size > frameBudget/2 {
		t.Fatalf("a full page of maximal rows is %d bytes with framing, over half the %d-byte frame budget", size, frameBudget)
	}
}

// A committed PUT of kinds 3 to 7 sends op 13 account_changed [kind, version] to the user's other
// devices, never the writing one; a refused write, a chunk, the root and the state object do not.
func TestASectionWriteNudgesOnlyTheOtherDevices(t *testing.T) {
	h, d, gw := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	_, tokB := sameUserDevice(t, d, s.user)
	nudged := func(what string, kind, version uint64) {
		t.Helper()
		calls := gw.taken()
		if len(calls) != 1 {
			t.Fatalf("%s: %d nudges, want 1", what, len(calls))
		}
		c := calls[0]
		var payload []uint64
		if err := cborx.Unmarshal(c.frame.Payload, &payload); err != nil {
			t.Fatalf("%s: payload: %v", what, err)
		}
		if c.user != s.user.ID || c.except != s.device.ID || c.frame.Op != gateway.OpAccountChanged || c.frame.Replay ||
			c.frame.GroupID != nil || !reflect.DeepEqual(payload, []uint64{kind, version}) {
			t.Fatalf("%s: nudge %+v payload %v, want op 13 [%d, %d] to the user's devices but the writer's", what, c, payload, kind, version)
		}
	}
	quiet := func(what string) {
		t.Helper()
		if calls := gw.taken(); len(calls) != 0 {
			t.Fatalf("%s: %d nudges, want none", what, len(calls))
		}
	}
	a, b := sealedObject(t, 60, 0xa1), sealedObject(t, 61, 0xa2)
	putFirst(t, h, "5", s.enrolled, a)
	nudged("the first read-marker write", 5, 1)
	putOver(t, h, "5", s.enrolled, b, 1)
	nudged("a read-marker replacement", 5, 2)
	wantConflict(t, "a stale write", putOver(t, h, "5", s.enrolled, a, 1), 2)
	quiet("a refused write")
	putWith(t, h, "/v1/backups/5/0", s.enrolled, a, "", "")
	quiet("a write with no precondition")
	putWith(t, h, "/v1/backups/2/1", s.enrolled, a, "", "")
	quiet("a chunk")
	putObject(t, h, "0", s.enrolled, rootObject(t, 0xa3))
	putObject(t, h, "1", s.enrolled, b)
	quiet("the root and the state object")
	// The other device's write nudges the first device and skips its own.
	putFirst(t, h, "7", tokB, a)
	calls := gw.taken()
	if len(calls) != 1 || calls[0].except == s.device.ID || calls[0].user != s.user.ID {
		t.Fatalf("B's write nudged %+v, want one nudge skipping B", calls)
	}
}

// DELETE /v1/backups/2/{chunk_seq}?device= removes a chunk of the session's own user, from any of
// its devices, and frees its bytes at once; another user's chunk is not found and stays.
func TestDeletingAnotherUsersChunkIsNotFound(t *testing.T) {
	h, d, _ := newSyncAPI(t, nil)
	s := backupSessions(t, d)
	devB, tokB := sameUserDevice(t, d, s.user)
	stranger := backupSessions(t, d)
	ctx := t.Context()
	mine, theirs := sealedObject(t, 70, 0xb1), sealedObject(t, 71, 0xb2)
	wantVersioned(t, "B's chunk", putWith(t, h, "/v1/backups/2/1", tokB, mine, "", ""), http.StatusCreated, mine, 1)
	wantVersioned(t, "a stranger's chunk", putWith(t, h, "/v1/backups/2/1", stranger.enrolled, theirs, "", ""), http.StatusCreated, theirs, 1)

	path := "/v1/backups/2/1?device=" + stranger.device.ID.String()
	wantRefusal(t, "deleting a stranger's chunk", backupReq(t, h, http.MethodDelete, path, s.enrolled, nil), http.StatusNotFound, "E_NOT_FOUND")
	if _, err := d.Repo.GetBackup(ctx, stranger.user.ID, 2, stranger.device.ID, 1); err != nil {
		t.Fatalf("the stranger's chunk after the refusal: %v", err)
	}
	if _, err := d.Blobs.Stat(objectID(theirs)); err != nil {
		t.Fatalf("the stranger's bytes after the refusal: %v", err)
	}
	// A DELETE path is read as PUT and GET read it: a malformed kind or chunk is 404, not 501.
	for _, path := range []string{"/v1/backups/02/1", "/v1/backups/8/0", "/v1/backups/2/0", "/v1/backups/2/01", "/v1/backups/4/1"} {
		wantRefusal(t, "DELETE "+path, backupReq(t, h, http.MethodDelete, path+"?device="+devB.ID.String(), s.enrolled, nil),
			http.StatusNotFound, "E_NOT_FOUND")
	}
	wantRefusal(t, "deleting with no device", backupReq(t, h, http.MethodDelete, "/v1/backups/2/1", s.enrolled, nil), http.StatusBadRequest, "E_INVALID_REQUEST")
	wantRefusal(t, "a pending delete", backupReq(t, h, http.MethodDelete, "/v1/backups/2/1?device="+devB.ID.String(), s.pending, nil),
		http.StatusForbidden, "E_FORBIDDEN")

	// A deletes B's chunk: same user, any device.
	rec := backupReq(t, h, http.MethodDelete, "/v1/backups/2/1?device="+devB.ID.String(), s.enrolled, nil)
	if rec.Code != http.StatusNoContent {
		t.Fatalf("deleting the user's own chunk = %d %x, want 204", rec.Code, rec.Body.Bytes())
	}
	if _, err := d.Repo.GetBackup(ctx, s.user.ID, 2, devB.ID, 1); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the deleted chunk's row: %v, want ErrNotFound", err)
	}
	if _, err := d.Repo.GetBlob(ctx, objectID(mine)); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the deleted chunk's blobs row: %v, want ErrNotFound", err)
	}
	if _, err := d.Blobs.Stat(objectID(mine)); !errors.Is(err, blob.ErrNotFound) {
		t.Fatalf("the deleted chunk's file: %v, want blob.ErrNotFound", err)
	}
	wantRefusal(t, "deleting it again", backupReq(t, h, http.MethodDelete, "/v1/backups/2/1?device="+devB.ID.String(), s.enrolled, nil),
		http.StatusNotFound, "E_NOT_FOUND")
}

// Kinds 4 to 7 spend the writing device's daily section budget (SectionMeter,
// blobs.section_bytes_per_device_per_day; ruling R11); kinds 2 and 3 spend the user's upload
// budget, as the root does.
func TestSectionsSpendTheDeviceBudgetAndTheArchiveTheUploadBudget(t *testing.T) {
	_, d, _ := newSyncAPI(t, func(c *config.Config) {
		c.Blobs.UploadBytesPerDay = 2000
		c.Blobs.SectionBytesPerDevicePerDay = 1000
	})
	m := server.NewMux()
	api.Register(m, d)
	s := backupSessions(t, d)
	_, tokB := sameUserDevice(t, d, s.user)
	section := sealedObject(t, 700, 0xc1)
	wantVersioned(t, "a section within the device budget", putFirst(t, m, "4", s.enrolled, section), http.StatusCreated, section, 1)
	wantRefusal(t, "a section past the device budget", putOver(t, m, "4", s.enrolled, sealedObject(t, 700, 0xc2), 1),
		http.StatusTooManyRequests, "E_RATE_LIMITED")
	// Another device of the user keeps its own budget.
	next := sealedObject(t, 700, 0xc3)
	wantVersioned(t, "another device's section", putOver(t, m, "4", tokB, next, 1), http.StatusOK, next, 2)

	chunk := sealedObject(t, 1200, 0xc4)
	wantVersioned(t, "a chunk within the upload budget", putWith(t, m, "/v1/backups/2/1", s.enrolled, chunk, "", ""), http.StatusCreated, chunk, 1)
	wantRefusal(t, "a manifest past the upload budget", putFirst(t, m, "3", tokB, sealedObject(t, 1200, 0xc5)),
		http.StatusTooManyRequests, "E_RATE_LIMITED")
}

// archiveUsed asserts the user's archive count (kinds 2 and 3) and their blob-quota count (every
// other kind and their attachments).
func archiveUsed(t *testing.T, d api.Deps, user id.ID, what string, archive, blobs int64) {
	t.Helper()
	ctx := t.Context()
	if n, err := d.Repo.UserArchiveBytes(ctx, user); err != nil || n != archive {
		t.Fatalf("%s: UserArchiveBytes = %d, %v; want %d", what, n, err, archive)
	}
	if n, err := d.Repo.UserBlobBytes(ctx, user); err != nil || n != blobs {
		t.Fatalf("%s: UserBlobBytes = %d, %v; want %d", what, n, err, blobs)
	}
}

// wantArchiveFull asserts 507 E_STORAGE_FULL whose extra elements are the user's stored archive
// bytes and the quota: [code, detail, null, used, quota].
func wantArchiveFull(t *testing.T, what string, rec *httptest.ResponseRecorder, used, quota uint64) {
	t.Helper()
	wantRefusal(t, what, rec, http.StatusInsufficientStorage, "E_STORAGE_FULL")
	if out := cborArray(t, rec); len(out) != 5 || out[2] != nil || out[3] != used || out[4] != quota {
		t.Fatalf("%s body = %v, want [code, detail, null, %d, %d]", what, out, used, quota)
	}
}

// Part C wave 3: the archive (kinds 2 and 3) counts against backups.archive_quota_bytes_per_user
// and not against blobs.quota_bytes_per_user, and the other kinds the other way round. Attacker:
// before this, a device's archive writer shared the attachment quota, so a user's history backup
// could fill it and refuse their attachments and their state object (the revocation path); now
// each has a quota of its own, and only the user's own enrolled sessions spend either.
func TestArchiveBytesCountAgainstTheArchiveQuota(t *testing.T) {
	h, d, _ := newSyncAPI(t, func(c *config.Config) {
		c.Blobs.QuotaBytesPerUser = 300
		c.Backups.ArchiveQuotaBytesPerUser = 2000
	})
	s := backupSessions(t, d)
	_, tokB := sameUserDevice(t, d, s.user)
	chunk := sealedObject(t, 600, 0xe1) // larger than the whole blob quota
	wantVersioned(t, "a chunk past the blob quota", putWith(t, h, "/v1/backups/2/1", s.enrolled, chunk, "", ""), http.StatusCreated, chunk, 1)
	archiveUsed(t, d, s.user.ID, "after a chunk", int64(len(chunk)), 0)
	other := sealedObject(t, 500, 0xe2) // another device's chunk counts toward the same user
	wantVersioned(t, "B's chunk", putWith(t, h, "/v1/backups/2/1", tokB, other, "", ""), http.StatusCreated, other, 1)
	manifest := sealedObject(t, 400, 0xe3)
	wantVersioned(t, "the manifest", putFirst(t, h, "3", s.enrolled, manifest), http.StatusCreated, manifest, 1)
	archived := int64(len(chunk) + len(other) + len(manifest))
	archiveUsed(t, d, s.user.ID, "after two chunks and the manifest", archived, 0)

	// The other kinds spend the blob quota and leave the archive's alone.
	root, state := rootObject(t, 0xe4), sealedObject(t, 120, 0xe5)
	wantStored(t, "the root", putObject(t, h, "0", s.enrolled, root), http.StatusCreated, root)
	wantStored(t, "the state", putObject(t, h, "1", s.enrolled, state), http.StatusCreated, state)
	archiveUsed(t, d, s.user.ID, "after root and state", archived, int64(len(root)+len(state)))
	wantRefusal(t, "a section past the blob quota", putFirst(t, h, "4", s.enrolled, sealedObject(t, 100, 0xe6)),
		http.StatusInsufficientStorage, "E_STORAGE_FULL")
	archiveUsed(t, d, s.user.ID, "after the refused section", archived, int64(len(root)+len(state)))

	// Off (0): the archive is bounded only by the instance.
	d.Config.Backups.ArchiveQuotaBytesPerUser = 0
	big := sealedObject(t, 3000, 0xe7)
	wantVersioned(t, "a chunk with the quota off", putWith(t, h, "/v1/backups/2/2", s.enrolled, big, "", ""), http.StatusCreated, big, 1)
	archiveUsed(t, d, s.user.ID, "with the quota off", archived+int64(len(big)), int64(len(root)+len(state)))
}

// An archive write that would take the user past the archive quota is 507 E_STORAGE_FULL naming
// [used, quota], and nothing is recorded: a new chunk is refused, and so is a manifest replacement
// larger than its predecessor; one no larger is still admitted past the quota, as the state
// object's is, so a device can always drop chunks from the manifest.
func TestAnArchiveOverQuotaIsRefusedAndNamesTheUsage(t *testing.T) {
	h, d, _ := newSyncAPI(t, func(c *config.Config) {
		c.Backups.ArchiveQuotaBytesPerUser = 1000
	})
	s := backupSessions(t, d)
	ctx := t.Context()
	first := sealedObject(t, 400, 0xf1)
	wantVersioned(t, "a chunk under the quota", putWith(t, h, "/v1/backups/2/1", s.enrolled, first, "", ""), http.StatusCreated, first, 1)
	manifest := sealedObject(t, 300, 0xf2)
	wantVersioned(t, "a manifest under the quota", putFirst(t, h, "3", s.enrolled, manifest), http.StatusCreated, manifest, 1)
	used := uint64(len(first) + len(manifest))

	over := sealedObject(t, 1000-int(used), 0xf3) // its overhead takes it past
	wantArchiveFull(t, "a chunk past the quota", putWith(t, h, "/v1/backups/2/2", s.enrolled, over, "", ""), used, 1000)
	if _, err := d.Repo.GetBackup(ctx, s.user.ID, 2, s.device.ID, 2); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the refused chunk's row: %v, want ErrNotFound", err)
	}
	archiveUsed(t, d, s.user.ID, "after the refused chunk", int64(used), 0)

	bigger := sealedObject(t, 1000-len(first), 0xf4)
	wantArchiveFull(t, "a larger manifest past the quota", putOver(t, h, "3", s.enrolled, bigger, 1), used, 1000)
	rec := backupReq(t, h, http.MethodGet, "/v1/backups/3/0", s.enrolled, nil)
	if out := cborArray(t, rec); rec.Code != http.StatusOK || len(out) != 3 || !bytes.Equal(out[0].([]byte), manifest) || out[2] != uint64(1) {
		t.Fatalf("the manifest after a refused replacement = %d %v, want version 1 unchanged", rec.Code, out)
	}

	// An operator lowers the quota under the user's archive: a manifest no larger than its
	// predecessor is still admitted, a new chunk is not.
	d.Config.Backups.ArchiveQuotaBytesPerUser = 500
	smaller := sealedObject(t, 200, 0xf5)
	wantVersioned(t, "a smaller manifest past the quota", putOver(t, h, "3", s.enrolled, smaller, 1), http.StatusOK, smaller, 2)
	used = uint64(len(first) + len(smaller))
	wantArchiveFull(t, "a small chunk past a lowered quota", putWith(t, h, "/v1/backups/2/3", s.enrolled, sealedObject(t, 40, 0xf6), "", ""), used, 500)
}

// The archive quota is inclusive: a write that takes the user to exactly the quota is admitted, and
// the next byte is refused (the check is used > quota).
func TestAnArchiveExactlyAtTheQuotaIsAdmitted(t *testing.T) {
	h, d, _ := newSyncAPI(t, func(c *config.Config) {
		c.Backups.ArchiveQuotaBytesPerUser = 1000
	})
	s := backupSessions(t, d)
	first, second := sealedObject(t, 482, 0x51), sealedObject(t, 482, 0x52)
	if len(first)+len(second) != 1000 {
		t.Fatalf("fixtures are %d bytes together, want exactly the quota", len(first)+len(second))
	}
	wantVersioned(t, "the first chunk", putWith(t, h, "/v1/backups/2/1", s.enrolled, first, "", ""), http.StatusCreated, first, 1)
	wantVersioned(t, "a chunk reaching exactly the quota", putWith(t, h, "/v1/backups/2/2", s.enrolled, second, "", ""), http.StatusCreated, second, 1)
	archiveUsed(t, d, s.user.ID, "at the quota", 1000, 0)
	wantArchiveFull(t, "any chunk past it", putWith(t, h, "/v1/backups/2/3", s.enrolled, sealedObject(t, 40, 0x53), "", ""), 1000, 1000)
}

// DELETE of a chunk frees its bytes from the archive quota at once, so a device over the quota
// makes room by deleting its oldest chunks and the next chunk is admitted.
func TestDeletingAChunkFreesItsQuota(t *testing.T) {
	h, d, _ := newSyncAPI(t, func(c *config.Config) {
		c.Backups.ArchiveQuotaBytesPerUser = 1000
	})
	s := backupSessions(t, d)
	oldest, newer := sealedObject(t, 500, 0xa1), sealedObject(t, 400, 0xa2)
	wantVersioned(t, "the oldest chunk", putWith(t, h, "/v1/backups/2/1", s.enrolled, oldest, "", ""), http.StatusCreated, oldest, 1)
	wantVersioned(t, "a newer chunk", putWith(t, h, "/v1/backups/2/2", s.enrolled, newer, "", ""), http.StatusCreated, newer, 1)
	next := sealedObject(t, 300, 0xa3)
	used := uint64(len(oldest) + len(newer))
	wantArchiveFull(t, "the next chunk past the quota", putWith(t, h, "/v1/backups/2/3", s.enrolled, next, "", ""), used, 1000)

	rec := backupReq(t, h, http.MethodDelete, "/v1/backups/2/1?device="+s.device.ID.String(), s.enrolled, nil)
	if rec.Code != http.StatusNoContent {
		t.Fatalf("deleting the oldest chunk = %d %x, want 204", rec.Code, rec.Body.Bytes())
	}
	archiveUsed(t, d, s.user.ID, "after the delete", int64(len(newer)), 0)
	wantVersioned(t, "the next chunk after the delete", putWith(t, h, "/v1/backups/2/3", s.enrolled, next, "", ""), http.StatusCreated, next, 1)
	archiveUsed(t, d, s.user.ID, "after the next chunk", int64(len(newer)+len(next)), 0)
}
