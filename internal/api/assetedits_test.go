package api_test

import (
	"bytes"
	"encoding/hex"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func editURL(cid id.ID, sum [32]byte) string { return assetURL(cid, sum) + "/edit" }

func editsURL(cid id.ID) string { return "/v1/communities/" + cid.String() + "/asset-edits?kind=0" }

// edit sends one edit of sum on base as tok; 284 bytes is what a client seals (protocol/04 § Asset edit).
func (a *assetEnv) edit(tok string, sum [32]byte, base uint64, sealed []byte) (int, []byte) {
	a.t.Helper()
	return a.Do(http.MethodPut, editURL(a.cid, sum), tok, []any{base, sealed})
}

func sealedEdit(b byte) []byte { return bytes.Repeat([]byte{b}, 284) }

// wantRev fails unless the answer is 200 [rev].
func wantRev(t *testing.T, status int, raw []byte, rev uint64) {
	t.Helper()
	var got []uint64
	if status != http.StatusOK || cborx.Unmarshal(raw, &got) != nil || len(got) != 1 || got[0] != rev {
		t.Fatalf("the edit = %d %x, want 200 [%d]", status, raw, rev)
	}
}

func (a *assetEnv) wantRefused(status int, raw []byte, wantStatus int, wantCode string) {
	a.t.Helper()
	if status != wantStatus || a.ErrCode(raw) != wantCode {
		a.t.Fatalf("the edit = %d %x, want %d %s", status, raw, wantStatus, wantCode)
	}
}

// assetEditRow is one element of GET …/asset-edits?kind=0.
type assetEditRow struct {
	_      struct{} `cbor:",toarray"`
	BlobID []byte
	Rev    uint64
	User   id.ID
	Device id.ID
	Edited uint64
	Sealed []byte
}

func (a *assetEnv) edits(tok string) []assetEditRow {
	a.t.Helper()
	status, raw := a.Do(http.MethodGet, editsURL(a.cid), tok, nil)
	if status != http.StatusOK {
		a.t.Fatalf("the edit list = %d %x", status, raw)
	}
	var rows []assetEditRow
	if err := cborx.Unmarshal(raw, &rows); err != nil {
		a.t.Fatalf("decode the edit list: %v (%x)", err, raw)
	}
	return rows
}

// sound is a confirmed sound of uploader's.
func (a *assetEnv) sound(uploader id.ID) [32]byte {
	a.t.Helper()
	return a.seedRefs(1, uploader)[0]
}

// withoutManageSounds leaves @everyone the bits a member needs, so only a role or the upload gives the right.
func (a *assetEnv) withoutManageSounds() {
	a.t.Helper()
	a.setEveryone(api.PermViewChannel | api.PermUseSoundboard)
}

func (a *assetEnv) audits(action string) []store.AuditRow {
	a.t.Helper()
	rows, err := a.Repo.ListAudit(a.t.Context(), 0, 100)
	if err != nil {
		a.t.Fatal(err)
	}
	var out []store.AuditRow
	for _, r := range rows {
		if r.Action == action {
			out = append(out, r)
		}
	}
	return out
}

// The uploader edits their own sound without the bit, and the list serves the sealed bytes as they came, with
// the session's user and device and the time in seconds; a second edit replaces the first.
func TestAssetEditByUploader(t *testing.T) {
	a := newAssetEnv(t)
	uploader, tok := a.member("uploader")
	_, reader := a.member("reader")
	sums := [][32]byte{a.sound(uploader), a.sound(uploader)}
	a.withoutManageSounds()
	if rows := a.edits(reader); len(rows) != 0 {
		t.Fatalf("edits before any edit: %+v", rows)
	}
	status, raw := a.edit(tok, sums[0], 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	status, raw = a.edit(tok, sums[1], 0, sealedEdit(2))
	wantRev(t, status, raw, 1)
	a.Clk.Advance(5 * time.Second)
	status, raw = a.edit(tok, sums[0], 1, sealedEdit(3))
	wantRev(t, status, raw, 2)
	rows := a.edits(reader)
	if len(rows) != 2 || bytes.Compare(rows[0].BlobID, rows[1].BlobID) >= 0 {
		t.Fatalf("the list = %+v, want both sounds by blob_id", rows)
	}
	now := uint64(a.Clk.Now().Unix())
	for _, r := range rows {
		want := assetEditRow{BlobID: sums[1][:], Rev: 1, Edited: now - 5, Sealed: sealedEdit(2)}
		if bytes.Equal(r.BlobID, sums[0][:]) {
			want = assetEditRow{BlobID: sums[0][:], Rev: 2, Edited: now, Sealed: sealedEdit(3)}
		}
		if !bytes.Equal(r.BlobID, want.BlobID) || r.Rev != want.Rev || r.Edited != want.Edited || !bytes.Equal(r.Sealed, want.Sealed) ||
			r.User != uploader || r.Device != a.sess[tok].DeviceID {
			t.Fatalf("row = %+v, want %+v by the session's user and device", r, want)
		}
	}
}

func TestAssetEditByManageSoundsHolder(t *testing.T) {
	a := newAssetEnv(t)
	uploader, _ := a.member("uploader")
	manager, tok := a.member("manager")
	sum := a.sound(uploader)
	a.withoutManageSounds()
	a.grantRole(manager, api.PermManageSounds)
	status, raw := a.edit(tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	if rows := a.edits(tok); len(rows) != 1 || rows[0].User != manager {
		t.Fatalf("the list = %+v, want the manager's edit", rows)
	}
	if ref, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); err != nil || ref.UploaderUser != uploader {
		t.Fatalf("the reference after the edit = %+v (%v), want still the uploader's", ref, err)
	}
}

func TestAssetEditRefusedForOthers(t *testing.T) {
	a := newAssetEnv(t)
	_, tok := a.member("plain")
	_, stranger := a.NewUser("stranger")
	sum := a.sound(a.owner)
	a.withoutManageSounds()
	a.gw.reset()
	status, raw := a.edit(tok, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusForbidden, "E_FORBIDDEN")
	status, raw = a.edit(stranger, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusNotFound, "E_NOT_FOUND")
	if rows := a.edits(a.tok); len(rows) != 0 {
		t.Fatalf("a refused edit was stored: %+v", rows)
	}
	if n := a.gw.count(a.owner); n != 0 {
		t.Fatalf("a refused edit sent op 54 %d times", n)
	}
}

func TestAssetEditRefusedTimedOut(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	sum := a.sound(member)
	now := a.Clk.Now().Unix()
	if err := a.Repo.PutMemberTimeout(t.Context(), store.MemberTimeoutRow{CommunityID: a.cid, UserID: member, ByUser: a.owner,
		Created: now, Expires: now + 3600}); err != nil {
		t.Fatal(err)
	}
	status, raw := a.edit(tok, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusForbidden, "E_FORBIDDEN")
	// Reading stays open to them.
	if rows := a.edits(tok); len(rows) != 0 {
		t.Fatalf("a refused edit was stored: %+v", rows)
	}
	a.Clk.Advance(2 * time.Hour)
	status, raw = a.edit(tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
}

// A Bot meets the 404 of every asset route, as a non-member does, on the edit and on the list.
func TestAssetEditRefusedFromBot(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.sound(a.owner)
	bot := a.bot()
	status, raw := a.edit(bot, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusNotFound, "E_NOT_FOUND")
	if status, _ := a.Do(http.MethodGet, editsURL(a.cid), bot, nil); status != http.StatusNotFound {
		t.Fatalf("the edit list to the Bot = %d, want 404", status)
	}
	if rows := a.edits(a.tok); len(rows) != 0 {
		t.Fatalf("a refused edit was stored: %+v", rows)
	}
}

func TestAssetEditConflict(t *testing.T) {
	a := newAssetEnv(t)
	ada, adaTok := a.member("ada")
	_, miraTok := a.member("mira")
	sum := a.sound(ada)
	status, raw := a.edit(adaTok, sum, 3, sealedEdit(9))
	a.wantRefused(status, raw, http.StatusConflict, "E_CONFLICT")
	status, raw = a.edit(adaTok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	a.gw.reset()
	for _, base := range []uint64{0, 2, 1<<63 - 1, 1 << 63, 1<<64 - 1} {
		status, raw = a.edit(miraTok, sum, base, sealedEdit(2))
		a.wantRefused(status, raw, http.StatusConflict, "E_CONFLICT")
	}
	if rows := a.edits(miraTok); len(rows) != 1 || rows[0].User != ada || rows[0].Rev != 1 || !bytes.Equal(rows[0].Sealed, sealedEdit(1)) {
		t.Fatalf("after the conflicts the list = %+v, want the first edit untouched", rows)
	}
	if n := a.gw.count(ada); n != 0 {
		t.Fatalf("a refused edit sent op 54 %d times", n)
	}
	if n := len(a.audits("sound.edit")); n != 1 {
		t.Fatalf("sound.edit rows = %d, want the accepted edit's alone", n)
	}
}

func TestAssetEditUnderConcurrency(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.sound(a.owner)
	type answer struct {
		status int
		raw    []byte
	}
	answers := make([]answer, 16)
	var wg sync.WaitGroup
	start := make(chan struct{})
	for i := range answers {
		wg.Go(func() {
			<-start
			answers[i].status, answers[i].raw = a.edit(a.tok, sum, 0, sealedEdit(byte(i+1)))
		})
	}
	close(start)
	wg.Wait()
	won := -1
	for i, got := range answers {
		if got.status == http.StatusOK {
			if won >= 0 {
				t.Fatalf("edits %d and %d on one rev were both stored", won, i)
			}
			won = i
			wantRev(t, got.status, got.raw, 1)
			continue
		}
		a.wantRefused(got.status, got.raw, http.StatusConflict, "E_CONFLICT")
	}
	if won < 0 {
		t.Fatal("none of 16 edits was stored")
	}
	if rows := a.edits(a.tok); len(rows) != 1 || !bytes.Equal(rows[0].Sealed, sealedEdit(byte(won+1))) {
		t.Fatalf("the list = %+v, want the bytes of the edit that was answered 200", rows)
	}
}

// Only a confirmed sound takes an edit. What is not there is 404 before anybody's right is judged, so the
// uploader of a removed sound never reads that they may not edit.
func TestAssetEditOnlyConfirmedSounds(t *testing.T) {
	a := newAssetEnv(t)
	_, tok := a.member("member")
	pending := a.mustPut(tok, 64)
	a.withoutManageSounds()
	_, never := randomSound(t, 8)
	for _, sum := range [][32]byte{pending, never} {
		status, raw := a.edit(tok, sum, 0, sealedEdit(1))
		a.wantRefused(status, raw, http.StatusNotFound, "E_NOT_FOUND")
	}
	for _, kind := range []uint8{1, 3} {
		status, raw := a.edit(a.tok, a.seedKindRefs(1, a.owner, kind)[0], 0, sealedEdit(1))
		a.wantRefused(status, raw, http.StatusBadRequest, "E_INVALID_REQUEST")
	}
	for _, q := range []string{"?kind=1", "?kind=2", "?kind=3", "?kind=x", ""} {
		status, raw := a.Do(http.MethodGet, "/v1/communities/"+a.cid.String()+"/asset-edits"+q, a.tok, nil)
		a.wantRefused(status, raw, http.StatusBadRequest, "E_INVALID_REQUEST")
	}
	if status, _ := a.Do(http.MethodPost, assetURL(a.cid, pending)+"/confirm", tok, nil); status != http.StatusNoContent {
		t.Fatal("confirm failed")
	}
	status, raw := a.edit(tok, pending, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
}

func TestAssetEditTooLarge(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.sound(a.owner)
	for _, n := range []int{513, 5_000} {
		status, raw := a.edit(a.tok, sum, 0, make([]byte, n))
		a.wantRefused(status, raw, http.StatusRequestEntityTooLarge, "E_TOO_LARGE")
	}
	for _, bad := range []any{
		[]any{uint64(0), []byte{}}, []any{uint64(0), nil}, []any{nil, sealedEdit(1)}, []any{uint64(0)},
		[]any{uint64(0), sealedEdit(1), uint64(1)}, []any{uint64(0), "text"}, []any{int64(-1), sealedEdit(1)},
	} {
		status, raw := a.Do(http.MethodPut, editURL(a.cid, sum), a.tok, bad)
		a.wantRefused(status, raw, http.StatusBadRequest, "E_INVALID_REQUEST")
	}
	if status, _ := a.DoRaw(http.MethodPut, editURL(a.cid, sum), a.tok, "application/json", []byte("[]")); status != http.StatusUnsupportedMediaType {
		t.Fatalf("an edit of another content type = %d, want 415", status)
	}
	if rows := a.edits(a.tok); len(rows) != 0 {
		t.Fatalf("a refused edit was stored: %+v", rows)
	}
	status, raw := a.edit(a.tok, sum, 0, make([]byte, 512))
	wantRev(t, status, raw, 1)
}

// slowBody is a request body whose first byte arrives after wait has run.
type slowBody struct {
	io.Reader
	wait func()
}

func (b *slowBody) Read(p []byte) (int, error) {
	if b.wait != nil {
		b.wait()
		b.wait = nil
	}
	return b.Reader.Read(p)
}

// A client that is slow to send its body does not date its edit back: the timeout, edited_ts and the audit row all
// go by the time of the write.
func TestAssetEditIsDatedWhenItIsWritten(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	sum := a.sound(member)
	began := a.Clk.Now().Unix()
	if err := a.Repo.PutMemberTimeout(t.Context(), store.MemberTimeoutRow{CommunityID: a.cid, UserID: member, ByUser: a.owner,
		Created: began, Expires: began + 60}); err != nil {
		t.Fatal(err)
	}
	raw, err := cborx.Marshal([]any{uint64(0), sealedEdit(1)})
	if err != nil {
		t.Fatal(err)
	}
	// Straight into the handler, so the clock moves in the handler's own read of the body.
	body := &slowBody{Reader: bytes.NewReader(raw), wait: func() { a.Clk.Advance(90 * time.Second) }}
	req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, editURL(a.cid, sum), body)
	req.Header.Set("Content-Type", "application/cbor")
	req.Header.Set("Authorization", "Bearer "+tok)
	rec := httptest.NewRecorder()
	a.Srv.Config.Handler.ServeHTTP(rec, req)
	wantRev(t, rec.Code, rec.Body.Bytes(), 1)
	if rows := a.edits(tok); len(rows) != 1 || rows[0].Edited != uint64(began)+90 {
		t.Fatalf("the list = %+v, want the edit dated 90 s after the request began (%d)", rows, began)
	}
	if rows := a.audits("sound.edit"); len(rows) != 1 || rows[0].At != began+90 {
		t.Fatalf("audit rows = %+v, want one, 90 s after the request began (%d)", rows, began)
	}
}

// A community with a Bot needs a session of its wire version: 426 after the caller's right, before the conflict,
// and on the list.
func TestAssetEditNeedsTheCommunitysWire(t *testing.T) {
	a := newAssetEnv(t)
	_, plain := a.member("plain")
	sum := a.sound(a.owner)
	a.withoutManageSounds()
	seedBotMember(t, a.env, a.cid)
	status, raw := a.edit(plain, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusForbidden, "E_FORBIDDEN")
	for _, base := range []uint64{0, 7} {
		status, raw = a.edit(a.tok, sum, base, sealedEdit(1))
		a.wantRefused(status, raw, http.StatusUpgradeRequired, "E_UPGRADE_REQUIRED")
	}
	status, raw = a.Do(http.MethodGet, editsURL(a.cid), a.tok, nil)
	a.wantRefused(status, raw, http.StatusUpgradeRequired, "E_UPGRADE_REQUIRED")
	s := a.sess[a.tok]
	s.WireVersion = auth.WireVersion
	a.sess[a.tok] = s
	if rows := a.edits(a.tok); len(rows) != 0 {
		t.Fatalf("a refused edit was stored: %+v", rows)
	}
	status, raw = a.edit(a.tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
}

// 20 edit requests at once per user, refused ones included, and one more every 3 s; another user has their own.
func TestAssetEditRateLimit(t *testing.T) {
	a := newAssetEnv(t)
	_, other := a.member("other")
	sum := a.sound(a.owner)
	for rev := range uint64(19) {
		status, raw := a.edit(a.tok, sum, rev, sealedEdit(1))
		wantRev(t, status, raw, rev+1)
	}
	status, raw := a.edit(a.tok, sum, 0, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusConflict, "E_CONFLICT")
	status, raw = a.edit(a.tok, sum, 19, sealedEdit(1))
	a.wantRefused(status, raw, http.StatusTooManyRequests, "E_RATE_LIMITED")
	status, raw = a.edit(other, sum, 19, sealedEdit(2))
	wantRev(t, status, raw, 20)
	a.Clk.Advance(3 * time.Second)
	status, raw = a.edit(a.tok, sum, 20, sealedEdit(1))
	wantRev(t, status, raw, 21)
}

func TestAssetEditGoesWithItsReference(t *testing.T) {
	a := newAssetEnv(t)
	sum := a.sound(a.owner)
	status, raw := a.edit(a.tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE = %d %x", status, raw)
	}
	if rows := a.edits(a.tok); len(rows) != 0 {
		t.Fatalf("the edit outlived its reference: %+v", rows)
	}
	status, raw = a.edit(a.tok, sum, 1, sealedEdit(2))
	a.wantRefused(status, raw, http.StatusNotFound, "E_NOT_FOUND")
}

func TestAssetEditSurvivesItsEditor(t *testing.T) {
	a := newAssetEnv(t)
	gone, goneTok := a.member("gone")
	_, leaverTok := a.member("leaver")
	sums := [][32]byte{a.sound(a.owner), a.sound(a.owner)}
	for i, tok := range []string{goneTok, leaverTok} {
		status, raw := a.edit(tok, sums[i], 0, sealedEdit(1))
		wantRev(t, status, raw, 1)
	}
	if err := a.Repo.TombstoneUser(t.Context(), gone, a.Clk.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	if status, raw := a.Do(http.MethodPost, "/v1/communities/"+a.cid.String()+"/leave", leaverTok, nil); status >= 300 {
		t.Fatalf("leave = %d %x", status, raw)
	}
	if rows := a.edits(a.tok); len(rows) != 2 {
		t.Fatalf("the list = %+v, want the edits of the deleted account and of the leaver", rows)
	}
	status, raw := a.edit(a.tok, sums[0], 1, sealedEdit(2))
	wantRev(t, status, raw, 2)
}

func TestAssetEditsListNonMember404(t *testing.T) {
	a := newAssetEnv(t)
	_, stranger := a.NewUser("stranger")
	s1, b1 := a.Do(http.MethodGet, editsURL(a.cid), stranger, nil)
	s2, b2 := a.Do(http.MethodGet, editsURL(id.New()), a.tok, nil)
	if s1 != http.StatusNotFound || s2 != http.StatusNotFound || !bytes.Equal(b1, b2) {
		t.Fatalf("non-member %d %x, unknown community %d %x; want the same 404", s1, b1, s2, b2)
	}
}

func TestAssetEditTellsTheCommunity(t *testing.T) {
	a := newAssetEnv(t)
	member, _ := a.member("member")
	sum := a.sound(a.owner)
	a.gw.reset()
	status, raw := a.edit(a.tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	for _, u := range []id.ID{a.owner, member} {
		if n := a.gw.count(u); n != 1 {
			t.Fatalf("member %s was told %d times of the edit, want 1", u, n)
		}
	}
}

func TestAssetEditAudit(t *testing.T) {
	a := newAssetEnv(t)
	uploader, _ := a.member("uploader")
	sum := a.sound(uploader)
	status, raw := a.edit(a.tok, sum, 0, sealedEdit(1))
	wantRev(t, status, raw, 1)
	rows := a.audits("sound.edit")
	if len(rows) != 1 {
		t.Fatalf("sound.edit rows = %d, want 1", len(rows))
	}
	if r := rows[0]; r.Actor == nil || *r.Actor != a.owner || r.Target != uploader.String() || r.Detail != "" {
		t.Fatalf("audit row = %+v, want the actor, the uploader as its target and no detail", r)
	}
}

func TestAssetEditRoutesLogNoIds(t *testing.T) {
	a := newAssetEnv(t)
	member, tok := a.member("member")
	_, stranger := a.NewUser("stranger")
	sum := a.sound(a.owner)
	sealed := sealedEdit(0xc5)
	a.edit(a.tok, sum, 0, sealed)
	a.edit(tok, sum, 0, sealed)                // a conflict
	a.edit(stranger, sum, 0, sealed)           // refused
	a.edit(a.tok, sum, 1, make([]byte, 5_000)) // too large
	a.Do(http.MethodGet, editsURL(a.cid), tok, nil)
	a.Do(http.MethodGet, editsURL(a.cid), stranger, nil)
	// A storage fault on both routes: the log says the route and a code.
	if err := a.Repo.Close(); err != nil {
		t.Fatal(err)
	}
	a.edit(a.tok, sum, 1, sealed)
	a.Do(http.MethodGet, editsURL(a.cid), a.tok, nil)
	logs := string(a.logs.Bytes())
	for _, route := range []string{`"route":"edit"`, `"route":"edits"`} {
		if !strings.Contains(logs, route) {
			t.Fatalf("the storage fault of %s was not logged: %s", route, logs)
		}
	}
	for _, leak := range []string{a.cid.String(), hex.EncodeToString(sum[:]), a.owner.String(), member.String(),
		a.sess[a.tok].DeviceID.String(), "c5c5c5", "xcXF", "/v1/communities/"} {
		if strings.Contains(logs, leak) {
			t.Fatalf("the log carries %s: %s", leak, logs)
		}
	}
}
