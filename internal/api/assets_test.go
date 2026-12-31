package api_test

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// soundCap is asset kind 0's stored-ciphertext cap (protocol/09 § Server assets).
const soundCap = 2_097_152

// assetEnv mounts the community asset routes and the user avatar routes over a real blob directory, with a
// notifier that records every op 54 and a JSON logger that keeps every line, in a community the owner created.
type assetEnv struct {
	*env
	cid   id.ID
	owner id.ID
	tok   string
	gw    *changedGW
	logs  *lockedBuffer
}

// newAssetEnv has no upload meter, so a test may upload freely; newAssetEnvWith adjusts [blobs].
func newAssetEnv(t *testing.T) *assetEnv {
	t.Helper()
	return newAssetEnvWith(t, func(*config.Blobs) {})
}

func newAssetEnvWith(t *testing.T, set func(*config.Blobs)) *assetEnv {
	t.Helper()
	e, cid, tok := channelEnv(t)
	bs, err := blob.Open(t.TempDir(), "fs")
	if err != nil {
		t.Fatalf("blob.Open: %v", err)
	}
	t.Cleanup(func() { _ = bs.Close() })
	cfg := config.Default().Blobs
	cfg.UploadsPerMinute, cfg.UploadBytesPerDay = 0, 0
	set(&cfg)
	logs := &lockedBuffer{}
	log := slog.New(slog.NewJSONHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	gw := &changedGW{seen: map[id.ID][]id.ID{}}
	notify := api.NewStructureNotifier(gw, e.Repo, log)
	api.NewAssets(e.Repo, bs, cfg, e.Clk, log).WithNotifier(notify).Register(e.Mux)
	api.NewUserAvatars(e.Repo, bs, cfg, e.Clk, log).WithNotifier(notify).Register(e.Mux)
	api.NewBans(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	e.Blobs = bs
	return &assetEnv{env: e, cid: cid, owner: userOf(t, e, tok), tok: tok, gw: gw, logs: logs}
}

func assetURL(cid id.ID, sum [32]byte) string {
	return "/v1/communities/" + cid.String() + "/assets/" + hex.EncodeToString(sum[:])
}

func listURL(cid id.ID) string { return "/v1/communities/" + cid.String() + "/assets?kind=0" }

// randomSound is n random bytes, standing in for a sound's ciphertext, and their blob id.
func randomSound(t *testing.T, n int) ([]byte, [32]byte) {
	t.Helper()
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		t.Fatal(err)
	}
	return b, sha256.Sum256(b)
}

// put uploads body as a sound into a's community.
func (a *assetEnv) put(tok string, body []byte) (int, []byte) {
	a.t.Helper()
	sum := sha256.Sum256(body)
	return a.DoRaw(http.MethodPut, assetURL(a.cid, sum)+"?kind=0", tok, "application/octet-stream", body)
}

// mustPut uploads a fresh n-byte sound as tok and answers its blob id.
func (a *assetEnv) mustPut(tok string, n int) [32]byte {
	a.t.Helper()
	body, sum := randomSound(a.t, n)
	if status, raw := a.put(tok, body); status != http.StatusCreated {
		a.t.Fatalf("PUT = %d (%x), want 201", status, raw)
	}
	return sum
}

// member is a new user who joined a's community.
func (a *assetEnv) member(name string) (id.ID, string) {
	a.t.Helper()
	uid, tok := a.NewUser(name)
	joinCommunity(a.t, a.env, a.cid, tok)
	return uid, tok
}

// seedRefs writes n confirmed sound references by uploader straight to the store, blob rows included (no
// files: nothing reads them).
func (a *assetEnv) seedRefs(n int, uploader id.ID) [][32]byte {
	a.t.Helper()
	return a.seedKindRefs(n, uploader, 0)
}

// seedKindRefs is seedRefs for references of asset kind kind.
func (a *assetEnv) seedKindRefs(n int, uploader id.ID, kind uint8) [][32]byte {
	a.t.Helper()
	out := make([][32]byte, 0, n)
	for range n {
		_, sum := randomSound(a.t, 32)
		ctx := a.t.Context()
		now := a.Clk.Now().Unix()
		if err := a.Repo.PutBlob(ctx, store.BlobRow{BlobID: sum[:], Size: 32, StorageRef: "fs:x", Created: now}); err != nil {
			a.t.Fatal(err)
		}
		err := a.Repo.Tx(ctx, func(tx store.Repository) error {
			if _, err := tx.PutCommunityBlobRef(ctx, store.CommunityBlobRef{BlobID: sum, CommunityID: a.cid, UploaderUser: uploader,
				UploaderDevice: id.New(), Kind: kind, Size: 32, CreatedAt: now}); err != nil {
				return err
			}
			return tx.ConfirmCommunityBlobRef(ctx, a.cid, sum, now)
		})
		if err != nil {
			a.t.Fatal(err)
		}
		out = append(out, sum)
	}
	return out
}

// setEveryone rewrites the @everyone role's allow bits.
func (a *assetEnv) setEveryone(allow api.Bits) {
	a.t.Helper()
	role, err := a.Repo.GetRole(a.t.Context(), everyoneRoleOf(a.t, a.env, a.cid))
	if err != nil {
		a.t.Fatal(err)
	}
	role.Allow = uint64(allow)
	if err := a.Repo.PutRole(a.t.Context(), role); err != nil {
		a.t.Fatal(err)
	}
}

// grantRole gives user a new role holding allow.
func (a *assetEnv) grantRole(user id.ID, allow api.Bits) {
	a.t.Helper()
	role := store.RoleRow{ID: id.New(), CommunityID: a.cid, Name: "r" + id.New().String()[:6], Position: 10,
		Allow: uint64(allow), Created: a.Clk.Now().Unix()}
	if err := a.Repo.PutRole(a.t.Context(), role); err != nil {
		a.t.Fatal(err)
	}
	if err := a.Repo.PutMemberRole(a.t.Context(), a.cid, user, role.ID); err != nil {
		a.t.Fatal(err)
	}
}

// serveDirect hands req to the mux in process, as tok's session, without a network connection: a body
// reader the test controls sees exactly what the handler reads.
func (a *assetEnv) serveDirect(tok string, req *http.Request) *httptest.ResponseRecorder {
	a.t.Helper()
	req = req.WithContext(auth.WithSession(req.Context(), a.sess[tok]))
	rec := httptest.NewRecorder()
	a.Mux.ServeHTTP(rec, req)
	return rec
}

// readCounter counts the bytes the handler read from it.
type readCounter struct {
	mu sync.Mutex
	r  io.Reader
	n  int
}

func (c *readCounter) Read(p []byte) (int, error) {
	n, err := c.r.Read(p)
	c.mu.Lock()
	c.n += n
	c.mu.Unlock()
	return n, err
}

func (c *readCounter) read() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.n
}

func errCodeOf(t *testing.T, body []byte) string {
	t.Helper()
	var arr []cbor.RawMessage
	if err := cborx.Unmarshal(body, &arr); err != nil || len(arr) == 0 {
		t.Fatalf("error body is not a CBOR array: %v (%x)", err, body)
	}
	var code string
	if err := cborx.Unmarshal(arr[0], &code); err != nil {
		t.Fatal(err)
	}
	return code
}

func TestAssetPutNeedsManageSounds(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	a.setEveryone(api.PermViewChannel | api.PermUseSoundboard)
	body, _ := randomSound(t, 64)
	if status, raw := a.put(tok, body); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("PUT without manage_sounds = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	if n, err := a.Repo.CountCommunityBlobRefs(t.Context(), a.cid, 0); err != nil || n != 0 {
		t.Fatalf("a refused PUT left %d references (%v)", n, err)
	}
	a.grantRole(member, api.PermManageSounds)
	if status, raw := a.put(tok, body); status != http.StatusCreated {
		t.Fatalf("PUT with manage_sounds from a role = %d %x, want 201", status, raw)
	}
}

func TestAssetPutRefusesUnknownKind(t *testing.T) {
	a := newAssetEnv(t)
	body, sum := randomSound(t, 64)
	// Kind 3 (custom emoji) is served since wire 10; 4 is the first unknown kind.
	for _, q := range []string{"?kind=2", "?kind=4", "?kind=255", "?kind=256", "?kind=x", ""} {
		status, raw := a.DoRaw(http.MethodPut, assetURL(a.cid, sum)+q, a.tok, "application/octet-stream", body)
		if status != http.StatusBadRequest || a.ErrCode(raw) != "E_INVALID_REQUEST" {
			t.Fatalf("PUT %q = %d %x, want 400 E_INVALID_REQUEST", q, status, raw)
		}
	}
	if status, raw := a.Do(http.MethodGet, "/v1/communities/"+a.cid.String()+"/assets?kind=4", a.tok, nil); status != http.StatusBadRequest {
		t.Fatalf("list of kind 4 = %d %x, want 400", status, raw)
	}
}

func TestAssetPutCapOnContentLength(t *testing.T) {
	a := newAssetEnv(t)
	body, sum := randomSound(t, soundCap+1)
	counter := &readCounter{r: bytes.NewReader(body)}
	req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, assetURL(a.cid, sum)+"?kind=0", counter)
	req.ContentLength = soundCap + 1
	req.Header.Set("Content-Type", "application/octet-stream")
	rec := a.serveDirect(a.tok, req)
	if rec.Code != http.StatusRequestEntityTooLarge || a.ErrCode(rec.Body.Bytes()) != "E_TOO_LARGE" {
		t.Fatalf("PUT announcing %d bytes = %d, want 413 E_TOO_LARGE", soundCap+1, rec.Code)
	}
	if n := counter.read(); n != 0 {
		t.Fatalf("the handler read %d body bytes before refusing", n)
	}
	// Exactly the cap is fine.
	ok, okSum := randomSound(t, soundCap)
	if status, raw := a.DoRaw(http.MethodPut, assetURL(a.cid, okSum)+"?kind=0", a.tok, "application/octet-stream", ok); status != http.StatusCreated {
		t.Fatalf("PUT of exactly %d bytes = %d %x, want 201", soundCap, status, raw)
	}
}

func TestAssetPutCapOnBytesRead(t *testing.T) {
	a := newAssetEnv(t)
	body, sum := randomSound(t, soundCap+1)
	for _, announced := range []int64{100, -1} {
		req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, assetURL(a.cid, sum)+"?kind=0", bytes.NewReader(body))
		req.ContentLength = announced
		req.Header.Set("Content-Type", "application/octet-stream")
		rec := a.serveDirect(a.tok, req)
		if rec.Code != http.StatusRequestEntityTooLarge || a.ErrCode(rec.Body.Bytes()) != "E_TOO_LARGE" {
			t.Fatalf("PUT announcing %d and sending %d bytes = %d, want 413", announced, len(body), rec.Code)
		}
	}
	if _, err := a.Repo.GetBlob(t.Context(), sum[:]); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("an oversized upload wrote a row")
	}
}

func TestAssetPutHashMismatch(t *testing.T) {
	a := newAssetEnv(t)
	wrong := sha256.Sum256([]byte("other"))
	status, raw := a.DoRaw(http.MethodPut, assetURL(a.cid, wrong)+"?kind=0", a.tok, "application/octet-stream", []byte("ciphertext"))
	if status != http.StatusUnprocessableEntity || a.ErrCode(raw) != "E_INVALID_REQUEST" {
		t.Fatalf("PUT with a wrong digest = %d %x, want 422 E_INVALID_REQUEST", status, raw)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, wrong); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("a refused upload wrote a reference")
	}
}

// racePuts uploads n distinct sounds at once and answers how many were 201 and how many 409
// E_ASSET_LIMIT; anything else fails the test.
func racePuts(t *testing.T, a *assetEnv, n int) (created, limited int) {
	t.Helper()
	type result struct {
		status int
		body   []byte
	}
	bodies := make([][]byte, n)
	for i := range bodies {
		bodies[i], _ = randomSound(t, 128)
	}
	results := make([]result, n)
	var wg sync.WaitGroup
	start := make(chan struct{})
	for i := range n {
		wg.Go(func() {
			<-start
			sum := sha256.Sum256(bodies[i])
			req, err := http.NewRequestWithContext(t.Context(), http.MethodPut, a.Srv.URL+assetURL(a.cid, sum)+"?kind=0", bytes.NewReader(bodies[i]))
			if err != nil {
				return
			}
			req.Header.Set("Content-Type", "application/octet-stream")
			req.Header.Set("Authorization", "Bearer "+a.tok)
			resp, err := a.Srv.Client().Do(req)
			if err != nil {
				return
			}
			defer resp.Body.Close()
			raw, _ := io.ReadAll(resp.Body)
			results[i] = result{resp.StatusCode, raw}
		})
	}
	close(start)
	wg.Wait()
	for i, r := range results {
		switch {
		case r.status == http.StatusCreated:
			created++
		case r.status == http.StatusConflict && errCodeOf(t, r.body) == "E_ASSET_LIMIT":
			limited++
		default:
			t.Fatalf("racing PUT %d = %d %x, want 201 or 409 E_ASSET_LIMIT", i, r.status, r.body)
		}
	}
	return created, limited
}

func TestAsset48CapUnderConcurrency(t *testing.T) {
	a := newAssetEnv(t)
	seeded := a.seedRefs(48, a.owner)
	if created, limited := racePuts(t, a, 8); created != 0 || limited != 8 {
		t.Fatalf("at 48: %d created, %d limited; want 0 and 8", created, limited)
	}
	if err := a.Repo.DeleteCommunityBlobRef(t.Context(), a.cid, seeded[0]); err != nil {
		t.Fatal(err)
	}
	if created, limited := racePuts(t, a, 8); created != 1 || limited != 7 {
		t.Fatalf("at 47: %d created, %d limited; want 1 and 7", created, limited)
	}
	if n, err := a.Repo.CountCommunityBlobRefs(t.Context(), a.cid, 0); err != nil || n != 48 {
		t.Fatalf("references = %d (%v), want 48", n, err)
	}
}

func TestAssetPendingCountsTowardCap(t *testing.T) {
	a := newAssetEnv(t)
	a.seedRefs(47, a.owner)
	pending := a.mustPut(a.tok, 64)
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, pending); err != nil || ref.ConfirmedAt != nil {
		t.Fatalf("the 48th reference = %+v (%v), want pending", ref, err)
	}
	body, _ := randomSound(t, 64)
	if status, raw := a.put(a.tok, body); status != http.StatusConflict || a.ErrCode(raw) != "E_ASSET_LIMIT" {
		t.Fatalf("a 49th PUT beside a pending 48th = %d %x, want 409 E_ASSET_LIMIT", status, raw)
	}
	// The uploader's own re-PUT of the pending reference is no new place.
	if status, raw := a.put(a.tok, mustBytesOf(t, a, pending)); status != http.StatusOK {
		t.Fatalf("re-PUT of the caller's own reference at the cap = %d %x, want 200", status, raw)
	}
}

// emojiCap is asset kind 3's stored-ciphertext cap (protocol/09 § Server assets, wire 10).
const emojiCap = 262_144

// TestAssetKindEmoji: kind 3 (a custom emoji, wire 10) takes manage_community to add, 256 KiB a blob, 250
// references counting pending ones, and only a manage_community holder removes one, its uploader included;
// a manager's delete writes the community.emoji audit row.
func TestAssetKindEmoji(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	a.setEveryone(api.PermViewChannel)
	emojiURL := func(sum [32]byte) string { return assetURL(a.cid, sum) + "?kind=3" }
	body, sum := randomSound(t, 64)
	if status, raw := a.DoRaw(http.MethodPut, emojiURL(sum), memberTok, "application/octet-stream", body); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("an emoji PUT without manage_community = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	big, bigSum := randomSound(t, emojiCap+1)
	if status, raw := a.DoRaw(http.MethodPut, emojiURL(bigSum), a.tok, "application/octet-stream", big); status != http.StatusRequestEntityTooLarge {
		t.Fatalf("an emoji of %d bytes = %d %x, want 413", emojiCap+1, status, raw)
	}
	full, fullSum := randomSound(t, emojiCap)
	if status, raw := a.DoRaw(http.MethodPut, emojiURL(fullSum), a.tok, "application/octet-stream", full); status != http.StatusCreated {
		t.Fatalf("an emoji of exactly %d bytes = %d %x, want 201", emojiCap, status, raw)
	}
	// The member, made a manager, uploads one, which stays pending; then loses the right.
	managers := store.RoleRow{ID: id.New(), CommunityID: a.cid, Name: "managers", Position: 10,
		Allow: uint64(api.PermManageCommunity), Created: a.Clk.Now().Unix()}
	if err := a.Repo.PutRole(t.Context(), managers); err != nil {
		t.Fatal(err)
	}
	if err := a.Repo.PutMemberRole(t.Context(), a.cid, member, managers.ID); err != nil {
		t.Fatal(err)
	}
	if status, raw := a.DoRaw(http.MethodPut, emojiURL(sum), memberTok, "application/octet-stream", body); status != http.StatusCreated {
		t.Fatalf("an emoji PUT with manage_community = %d %x, want 201", status, raw)
	}
	// 248 more confirmed references make 250 with the two pending ones: the 251st is refused.
	a.seedKindRefs(248, a.owner, 3)
	if n, err := a.Repo.CountCommunityBlobRefs(t.Context(), a.cid, 3); err != nil || n != 250 {
		t.Fatalf("emoji references = %d (%v), want 250", n, err)
	}
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil || ref.ConfirmedAt != nil {
		t.Fatalf("the member's emoji = %+v (%v), want pending", ref, err)
	}
	extra, extraSum := randomSound(t, 64)
	if status, raw := a.DoRaw(http.MethodPut, emojiURL(extraSum), a.tok, "application/octet-stream", extra); status != http.StatusConflict || a.ErrCode(raw) != "E_ASSET_LIMIT" {
		t.Fatalf("a 251st emoji = %d %x, want 409 E_ASSET_LIMIT", status, raw)
	}
	// Sounds are counted apart: the emoji cap leaves a sound's place free.
	a.mustPut(a.tok, 64)
	// The uploader without manage_community may not remove their own emoji (a sound's uploader may).
	managers.Allow = 0
	if err := a.Repo.PutRole(t.Context(), managers); err != nil {
		t.Fatal(err)
	}
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), memberTok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("a non-manager's DELETE of their own emoji = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil {
		t.Fatalf("the refused DELETE removed the reference: %v", err)
	}
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("a manager's DELETE of another's emoji = %d %x, want 204", status, raw)
	}
	rows, err := a.Repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var emoji []store.AuditRow
	for _, r := range rows {
		if r.Action == "community.emoji" {
			emoji = append(emoji, r)
		}
	}
	if len(emoji) != 1 || emoji[0].Actor == nil || *emoji[0].Actor != a.owner || emoji[0].Target != member.String() || emoji[0].Detail != "" {
		t.Fatalf("community.emoji audit rows = %+v, want one naming the owner and the uploader", emoji)
	}
}

// mustBytesOf reads a stored blob's bytes back from the blob store.
func mustBytesOf(t *testing.T, a *assetEnv, sum [32]byte) []byte {
	t.Helper()
	f, _, err := a.Blobs.Get(sum[:])
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	b, err := io.ReadAll(f)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestAssetPutOverAnotherUsersReferenceIs409(t *testing.T) {
	a := newAssetEnv(t)
	_, tok := a.member("squatter")
	body, sum := randomSound(t, 64)
	if status, _ := a.put(a.tok, body); status != http.StatusCreated {
		t.Fatal("first PUT failed")
	}
	if status, raw := a.put(tok, body); status != http.StatusConflict || a.ErrCode(raw) != "E_NOT_UPLOADER" {
		t.Fatalf("another user's PUT of the same bytes = %d %x, want 409 E_NOT_UPLOADER", status, raw)
	}
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil || ref.UploaderUser != a.owner {
		t.Fatalf("the reference = %+v (%v), want the owner's", ref, err)
	}
}

func TestAssetConfirmOnlyUploader(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	_, stranger := a.NewUser("stranger")
	sum := a.mustPut(a.tok, 64)
	confirm := assetURL(a.cid, sum) + "/confirm"
	a.gw.reset()
	if status, raw := a.Do(http.MethodPost, confirm, memberTok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_NOT_UPLOADER" {
		t.Fatalf("confirm by another member = %d %x, want 403 E_NOT_UPLOADER", status, raw)
	}
	if status, raw := a.Do(http.MethodPost, confirm, stranger, nil); status != http.StatusNotFound || a.ErrCode(raw) != "E_NOT_FOUND" {
		t.Fatalf("confirm by a non-member = %d %x, want 404", status, raw)
	}
	_, other := randomSound(t, 8)
	if status, _ := a.Do(http.MethodPost, assetURL(a.cid, other)+"/confirm", a.tok, nil); status != http.StatusNotFound {
		t.Fatalf("confirm of no reference = %d, want 404", status)
	}
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil || ref.ConfirmedAt != nil {
		t.Fatalf("a refused confirm changed the reference: %+v (%v)", ref, err)
	}
	if a.gw.count(member) != 0 {
		t.Fatal("a refused confirm sent op 54")
	}
	phone := seedDevices(t, a.env, a.owner, 1)[0]
	phoneTok := "phone-" + a.owner.String()
	a.sess[phoneTok] = sessionFor(a.owner, phone)
	for _, by := range []string{phoneTok, a.tok} {
		if status, raw := a.Do(http.MethodPost, confirm, by, nil); status != http.StatusNoContent || len(raw) != 0 {
			t.Fatalf("confirm by the uploading user = %d (%x), want 204", status, raw)
		}
	}
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil || ref.ConfirmedAt == nil {
		t.Fatalf("after the confirm: %+v (%v), want confirmed", ref, err)
	}
	if a.gw.count(member) == 0 {
		t.Fatal("an accepted confirm sent no op 54 to the members")
	}
}

func TestAssetDeleteByManageSoundsHolderOfOthersRef(t *testing.T) {
	a := newAssetEnv(t)
	uploader, uploaderTok := a.member("uploader")
	manager, managerTok := a.member("manager")
	_, plainTok := a.member("plain")
	sum := a.mustPut(uploaderTok, 64)
	own := a.mustPut(uploaderTok, 64)
	a.setEveryone(api.PermViewChannel | api.PermUseSoundboard)
	a.grantRole(manager, api.PermManageSounds)
	a.gw.reset()

	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), plainTok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("DELETE of another's sound without manage_sounds = %d %x, want 403", status, raw)
	}
	if a.gw.count(manager) != 0 {
		t.Fatal("a refused delete sent op 54")
	}
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), managerTok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE by a manage_sounds holder = %d %x, want 204", status, raw)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the reference survived its delete: %v", err)
	}
	if row, err := a.Repo.GetBlob(t.Context(), sum[:]); err != nil || row.UnrefSince == nil {
		t.Fatalf("the blob = %+v (%v), want it marked unreferenced", row, err)
	}
	rows, err := a.Repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var audits []store.AuditRow
	for _, r := range rows {
		if r.Action == "sound.delete" {
			audits = append(audits, r)
		}
	}
	if len(audits) != 1 {
		t.Fatalf("sound.delete rows = %d, want 1: %+v", len(audits), rows)
	}
	got := audits[0]
	if got.Actor == nil || *got.Actor != manager || got.Target != uploader.String() {
		t.Fatalf("audit row = %+v, want actor %s and target the uploader %s", got, manager, uploader)
	}
	for _, leak := range []string{hex.EncodeToString(sum[:]), a.cid.String()} {
		if strings.Contains(got.Detail, leak) || strings.Contains(got.Target, leak) {
			t.Fatalf("the audit row carries an id: %+v", got)
		}
	}
	if got.Detail != "" {
		t.Fatalf("audit detail = %q, want none", got.Detail)
	}
	for _, u := range []id.ID{a.owner, uploader, manager} {
		if a.gw.count(u) != 1 {
			t.Fatalf("member %s was told %d times of the delete, want 1", u, a.gw.count(u))
		}
	}
	// The uploader removes their own sound without the bit.
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, own), uploaderTok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE of the uploader's own sound without manage_sounds = %d %x, want 204", status, raw)
	}
}

func TestAssetDeleteAlreadyGone204(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.mustPut(a.tok, 64)
	if status, _ := a.Do(http.MethodDelete, assetURL(a.cid, sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatal("first DELETE failed")
	}
	a.gw.reset()
	_, never := randomSound(t, 8)
	for _, s := range [][32]byte{sum, never} {
		if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, s), a.tok, nil); status != http.StatusNoContent {
			t.Fatalf("DELETE of an absent reference = %d %x, want 204", status, raw)
		}
	}
	if a.gw.count(a.owner) != 0 {
		t.Fatal("a delete of nothing sent op 54")
	}
	rows, err := a.Repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, r := range rows {
		if r.Action == "sound.delete" {
			n++
		}
	}
	if n != 1 {
		t.Fatalf("sound.delete rows = %d, want only the first delete's", n)
	}
}

func TestAssetRoutesRefuseTimedOut(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	theirs := a.mustPut(tok, 64)
	owners := a.mustPut(a.tok, 64)
	now := a.Clk.Now().Unix()
	if err := a.Repo.PutMemberTimeout(t.Context(), store.MemberTimeoutRow{CommunityID: a.cid, UserID: member, ByUser: a.owner,
		Created: now, Expires: now + 3600}); err != nil {
		t.Fatal(err)
	}
	body, _ := randomSound(t, 64)
	if status, raw := a.put(tok, body); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("PUT under a timeout = %d %x, want 403", status, raw)
	}
	if status, raw := a.Do(http.MethodPost, assetURL(a.cid, theirs)+"/confirm", tok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("confirm under a timeout = %d %x, want 403", status, raw)
	}
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, theirs), tok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("DELETE under a timeout = %d %x, want 403", status, raw)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, theirs); err != nil {
		t.Fatalf("a refused delete removed the reference: %v", err)
	}
	if status, _ := a.Do(http.MethodGet, assetURL(a.cid, owners), tok, nil); status != http.StatusOK {
		t.Fatalf("GET under a timeout = %d, want 200", status)
	}
	if status, _ := a.Do(http.MethodGet, listURL(a.cid), tok, nil); status != http.StatusOK {
		t.Fatalf("list under a timeout = %d, want 200", status)
	}
}

func TestAssetReadNonMember404LikeUnknownCommunity(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.mustPut(a.tok, 64)
	_, stranger := a.NewUser("stranger")
	unknown := id.New()
	for _, pair := range [][2]string{
		{assetURL(a.cid, sum), assetURL(unknown, sum)},
		{listURL(a.cid), listURL(unknown)},
	} {
		s1, b1 := a.Do(http.MethodGet, pair[0], stranger, nil)
		s2, b2 := a.Do(http.MethodGet, pair[1], a.tok, nil)
		if s1 != http.StatusNotFound || s2 != http.StatusNotFound || !bytes.Equal(b1, b2) {
			t.Fatalf("non-member %d %x, unknown community %d %x; want the same 404", s1, b1, s2, b2)
		}
	}
	head := a.Request(t, http.MethodHead, assetURL(a.cid, sum), stranger, nil, nil)
	head.Body.Close()
	if head.StatusCode != http.StatusNotFound {
		t.Fatalf("HEAD by a non-member = %d, want 404", head.StatusCode)
	}
	// A member asking for bytes the community holds no reference to gets the same 404.
	_, other := randomSound(t, 8)
	if status, raw := a.Do(http.MethodGet, assetURL(a.cid, other), a.tok, nil); status != http.StatusNotFound || a.ErrCode(raw) != "E_NOT_FOUND" {
		t.Fatalf("GET of no reference = %d %x, want 404", status, raw)
	}
}

// bot is a managed Bot account that is a member of a's community, and its session.
func (a *assetEnv) bot() string {
	t := a.t
	t.Helper()
	uid := id.New()
	u := newAPITestUser(uid, "bot", a.Clk.Now().Unix())
	u.Kind = 1
	if err := a.Repo.CreateUser(t.Context(), u); err != nil {
		t.Fatal(err)
	}
	dev := id.New()
	d := newAPITestDevice(dev, uid, a.Clk.Now().Unix())
	d.DSKPub = uniqueAPITestDSK(t)
	if err := a.Repo.CreateDevice(t.Context(), d); err != nil {
		t.Fatal(err)
	}
	if err := a.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: a.cid, UserID: uid, Joined: 1}); err != nil {
		t.Fatal(err)
	}
	botTok := "asset-bot"
	a.sess[botTok] = auth.Session{UserID: uid, DeviceID: dev, Scope: auth.ScopeEnrolled}
	return botTok
}

func TestAssetReadBot403or404(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.mustPut(a.tok, 64)
	botTok := a.bot()
	_, stranger := a.NewUser("stranger")
	for _, path := range []string{assetURL(a.cid, sum), listURL(a.cid)} {
		sb, bb := a.Do(http.MethodGet, path, botTok, nil)
		ss, bs := a.Do(http.MethodGet, path, stranger, nil)
		if sb != http.StatusNotFound || sb != ss || !bytes.Equal(bb, bs) {
			t.Fatalf("GET %s by the Bot = %d %x, by a non-member %d %x; want the same 404", path, sb, bb, ss, bs)
		}
	}
}

func TestAssetGetRange206(t *testing.T) {
	a := newAssetEnv(t)
	payload := []byte("0123456789abcdef")
	sum := sha256.Sum256(payload)
	if status, _ := a.put(a.tok, payload); status != http.StatusCreated {
		t.Fatal("PUT failed")
	}
	resp := a.Request(t, http.MethodGet, assetURL(a.cid, sum), a.tok, map[string]string{"Range": "bytes=2-5"}, nil)
	defer resp.Body.Close()
	got, _ := io.ReadAll(resp.Body)
	if resp.StatusCode != http.StatusPartialContent || string(got) != "2345" {
		t.Fatalf("ranged GET = %d %q, want 206 \"2345\"", resp.StatusCode, got)
	}
	if ct := resp.Header.Get("Content-Type"); ct != "application/octet-stream" {
		t.Fatalf("Content-Type = %q", ct)
	}
	full := a.Request(t, http.MethodGet, assetURL(a.cid, sum), a.tok, nil, nil)
	defer full.Body.Close()
	all, _ := io.ReadAll(full.Body)
	if full.StatusCode != http.StatusOK || !bytes.Equal(all, payload) {
		t.Fatalf("GET = %d, %d bytes", full.StatusCode, len(all))
	}
}

func TestAssetHeadNoBody(t *testing.T) {
	a := newAssetEnv(t)
	payload := []byte("a short sound")
	sum := sha256.Sum256(payload)
	if status, _ := a.put(a.tok, payload); status != http.StatusCreated {
		t.Fatal("PUT failed")
	}
	head := a.Request(t, http.MethodHead, assetURL(a.cid, sum), a.tok, nil, nil)
	defer head.Body.Close()
	body, _ := io.ReadAll(head.Body)
	if head.StatusCode != http.StatusOK || len(body) != 0 {
		t.Fatalf("HEAD = %d with %d body bytes, want 200 and none", head.StatusCode, len(body))
	}
	if cl := head.Header.Get("Content-Length"); cl != strconv.Itoa(len(payload)) {
		t.Fatalf("Content-Length = %q, want %d", cl, len(payload))
	}
	if etag := head.Header.Get("ETag"); etag != `"`+hex.EncodeToString(sum[:])+`"` {
		t.Fatalf("ETag = %q", etag)
	}
}

func TestAssetPurged410(t *testing.T) {
	a := newAssetEnv(t)
	payload, sum := randomSound(t, 64)
	if status, _ := a.put(a.tok, payload); status != http.StatusCreated {
		t.Fatal("PUT failed")
	}
	if _, err := blob.Purge(t.Context(), a.Repo, a.Blobs, blob.PurgeRequest{BlobID: sum[:], Reason: "takedown", By: a.owner,
		At: a.Clk.Now().Unix()}); err != nil {
		t.Fatalf("Purge: %v", err)
	}
	if status, raw := a.Do(http.MethodGet, assetURL(a.cid, sum), a.tok, nil); status != http.StatusGone || a.ErrCode(raw) != "E_PRUNED" {
		t.Fatalf("GET of purged bytes = %d %x, want 410 E_PRUNED", status, raw)
	}
	if status, raw := a.put(a.tok, payload); status != http.StatusGone || a.ErrCode(raw) != "E_PRUNED" {
		t.Fatalf("PUT of purged bytes = %d %x, want 410 E_PRUNED", status, raw)
	}
	if rows := listAssets(t, a, a.tok); len(rows) != 0 {
		t.Fatalf("the list still names a purged sound: %v", rows)
	}
}

// assetListRow is one element of GET …/assets?kind=0.
type assetListRow struct {
	_         struct{} `cbor:",toarray"`
	BlobID    []byte
	User      id.ID
	Device    id.ID
	Created   uint64
	Size      uint64
	Confirmed uint64
}

func listAssets(t *testing.T, a *assetEnv, tok string) []assetListRow {
	t.Helper()
	status, raw := a.Do(http.MethodGet, listURL(a.cid), tok, nil)
	if status != http.StatusOK {
		t.Fatalf("list = %d %x", status, raw)
	}
	var rows []assetListRow
	if err := cborx.Unmarshal(raw, &rows); err != nil {
		t.Fatalf("decode the list: %v (%x)", err, raw)
	}
	return rows
}

func TestAssetListSorted(t *testing.T) {
	a := newAssetEnv(t)
	_, tok := a.member("member")
	first := a.mustPut(a.tok, 10)
	a.Clk.Advance(5_000_000_000) // 5 s
	later := []([32]byte){a.mustPut(a.tok, 20), a.mustPut(tok, 30), a.mustPut(a.tok, 40)}
	if status, _ := a.Do(http.MethodPost, assetURL(a.cid, first)+"/confirm", a.tok, nil); status != http.StatusNoContent {
		t.Fatal("confirm failed")
	}
	rows := listAssets(t, a, tok)
	if len(rows) != 4 {
		t.Fatalf("list has %d rows, want 4", len(rows))
	}
	if !bytes.Equal(rows[0].BlobID, first[:]) || rows[0].Confirmed != 1 || rows[0].Size != 10 || rows[0].User != a.owner {
		t.Fatalf("first row = %+v, want the earliest, confirmed, 10 bytes, the owner's", rows[0])
	}
	if rows[0].Created != uint64(a.Clk.Now().Unix()-5) {
		t.Fatalf("created_ts = %d, want %d", rows[0].Created, a.Clk.Now().Unix()-5)
	}
	for i := 1; i < len(rows); i++ {
		prev, cur := rows[i-1], rows[i]
		if cur.Created < prev.Created || (cur.Created == prev.Created && bytes.Compare(cur.BlobID, prev.BlobID) <= 0) {
			t.Fatalf("rows %d and %d are out of order: %+v, %+v", i-1, i, prev, cur)
		}
		if cur.Confirmed != 0 {
			t.Fatalf("row %d is confirmed, want pending", i)
		}
	}
	seen := map[[32]byte]bool{}
	for _, r := range rows[1:] {
		seen[[32]byte(r.BlobID)] = true
	}
	for _, s := range later {
		if !seen[s] {
			t.Fatal("the list lost a later sound")
		}
	}
}

func TestAssetQuotaAndUploadMeterSpent(t *testing.T) {
	t.Run("quota", func(t *testing.T) {
		a := newAssetEnvWith(t, func(c *config.Blobs) { c.QuotaBytesPerUser = 100 })
		a.mustPut(a.tok, 60)
		if used, err := a.Repo.UserBlobBytes(t.Context(), a.owner); err != nil || used != 60 {
			t.Fatalf("UserBlobBytes = %d (%v), want 60: a sound counts against the uploader's quota", used, err)
		}
		body, _ := randomSound(t, 60)
		if status, raw := a.put(a.tok, body); status != http.StatusInsufficientStorage || a.ErrCode(raw) != "E_STORAGE_FULL" {
			t.Fatalf("PUT past the quota = %d %x, want 507 E_STORAGE_FULL", status, raw)
		}
	})
	t.Run("upload meter", func(t *testing.T) {
		a := newAssetEnvWith(t, func(c *config.Blobs) { c.UploadsPerMinute = 1 })
		a.mustPut(a.tok, 60)
		body, _ := randomSound(t, 60)
		if status, raw := a.put(a.tok, body); status != http.StatusTooManyRequests || a.ErrCode(raw) != "E_RATE_LIMITED" {
			t.Fatalf("a second PUT in the minute = %d %x, want 429 E_RATE_LIMITED", status, raw)
		}
	})
}

func TestLeaverReferencesStay(t *testing.T) {
	a := newAssetEnv(t)
	kicked, kickedTok := a.member("kicked")
	_, leaverTok := a.member("leaver")
	banned, bannedTok := a.member("banned")
	refs := []([32]byte){a.mustPut(kickedTok, 32), a.mustPut(leaverTok, 32), a.mustPut(bannedTok, 32)}
	base := "/v1/communities/" + a.cid.String()
	if status, raw := a.Do(http.MethodDelete, base+"/members/"+kicked.String(), a.tok, nil); status >= 300 {
		t.Fatalf("kick = %d %x", status, raw)
	}
	if status, raw := a.Do(http.MethodPost, base+"/leave", leaverTok, nil); status >= 300 {
		t.Fatalf("leave = %d %x", status, raw)
	}
	if status, raw := a.Do(http.MethodPut, base+"/bans/"+banned.String(), a.tok, []any{"spam", nil}); status >= 300 {
		t.Fatalf("ban = %d %x", status, raw)
	}
	for i, sum := range refs {
		if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil {
			t.Fatalf("reference %d is gone after its uploader left: %v", i, err)
		}
	}
	if rows := listAssets(t, a, a.tok); len(rows) != 3 {
		t.Fatalf("the list has %d rows, want the 3 leavers' sounds", len(rows))
	}
}

func TestDeletedAccountRefsStayAndLeaveQuota(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	sum := a.mustPut(tok, 60)
	if used, err := a.Repo.UserBlobBytes(t.Context(), member); err != nil || used != 60 {
		t.Fatalf("before: UserBlobBytes = %d (%v), want 60", used, err)
	}
	if err := a.Repo.TombstoneUser(t.Context(), member, a.Clk.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil {
		t.Fatalf("a deleted account's reference is gone: %v", err)
	}
	if used, err := a.Repo.UserBlobBytes(t.Context(), member); err != nil || used != 0 {
		t.Fatalf("after: UserBlobBytes = %d (%v), want 0", used, err)
	}
	if rows := listAssets(t, a, a.tok); len(rows) != 1 {
		t.Fatalf("the list has %d rows, want the deleted account's sound", len(rows))
	}
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("a manage_sounds holder's DELETE of it = %d %x, want 204", status, raw)
	}
}

// No asset route logs a community, blob or user id at any level, on a success or a refusal.
func TestAssetRoutesLogNoIds(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	_, stranger := a.NewUser("stranger")
	sum := a.mustPut(a.tok, 64)
	a.Do(http.MethodPost, assetURL(a.cid, sum)+"/confirm", memberTok, nil) // refused
	a.Do(http.MethodPost, assetURL(a.cid, sum)+"/confirm", a.tok, nil)
	a.Do(http.MethodGet, assetURL(a.cid, sum), memberTok, nil)
	a.Do(http.MethodGet, assetURL(a.cid, sum), stranger, nil) // refused
	a.Do(http.MethodGet, listURL(a.cid), memberTok, nil)
	a.Do(http.MethodGet, "/v1/communities/"+a.cid.String()+"/assets?kind=9", memberTok, nil) // refused
	body, wrong := randomSound(t, 32)
	wrong[0] ^= 1
	a.DoRaw(http.MethodPut, assetURL(a.cid, wrong)+"?kind=0", a.tok, "application/octet-stream", body) // hash mismatch
	a.Do(http.MethodDelete, assetURL(a.cid, sum), memberTok, nil)                                      // allowed: @everyone holds manage_sounds
	other := a.mustPut(memberTok, 64)
	// A reference whose file is gone: the GET logs a storage fault.
	if err := a.Blobs.Delete(other[:]); err != nil {
		t.Fatal(err)
	}
	a.Do(http.MethodGet, assetURL(a.cid, other), a.tok, nil)
	a.Do(http.MethodDelete, assetURL(a.cid, other), a.tok, nil)
	logs := string(a.logs.Bytes())
	if !strings.Contains(logs, "community asset route failed") {
		t.Fatalf("the storage fault was not logged at all: %s", logs)
	}
	for _, leak := range []string{a.cid.String(), hex.EncodeToString(sum[:]), hex.EncodeToString(other[:]),
		hex.EncodeToString(wrong[:]), a.owner.String(), member.String()} {
		if strings.Contains(logs, leak) {
			t.Fatalf("the log carries an id %s: %s", leak, logs)
		}
	}
}
