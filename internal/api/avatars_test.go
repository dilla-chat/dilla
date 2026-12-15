package api_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// avatarCap is a user avatar reference's stored-ciphertext cap and server icon's (kind 1), 3 MB.
const avatarCap = 3_145_728

func ownAvatarURL(sum [32]byte) string { return "/v1/accounts/me/avatar/" + hex.EncodeToString(sum[:]) }

func avatarListURL(user id.ID) string { return "/v1/users/" + user.String() + "/avatar" }

func avatarBlobURL(user id.ID, sum [32]byte) string {
	return avatarListURL(user) + "/" + hex.EncodeToString(sum[:])
}

// putAvatar uploads body as tok's picture.
func (a *assetEnv) putAvatar(tok string, body []byte) (int, []byte) {
	a.t.Helper()
	return a.DoRaw(http.MethodPut, ownAvatarURL(sha256.Sum256(body)), tok, "application/octet-stream", body)
}

// mustAvatar uploads a fresh n-byte picture as tok, confirms it when confirm is set, and answers its blob id.
func (a *assetEnv) mustAvatar(tok string, n int, confirm bool) [32]byte {
	a.t.Helper()
	body, sum := randomSound(a.t, n)
	if status, raw := a.putAvatar(tok, body); status != http.StatusCreated {
		a.t.Fatalf("PUT avatar = %d (%x), want 201", status, raw)
	}
	if confirm {
		if status, raw := a.Do(http.MethodPost, ownAvatarURL(sum)+"/confirm", tok, nil); status != http.StatusNoContent {
			a.t.Fatalf("confirm avatar = %d (%x), want 204", status, raw)
		}
	}
	return sum
}

// avatarListRow is one element of GET /v1/users/{user_id}/avatar.
type avatarListRow struct {
	_         struct{} `cbor:",toarray"`
	BlobID    []byte
	Confirmed uint64
	Created   uint64
}

func listAvatars(t *testing.T, a *assetEnv, tok string, owner id.ID) []avatarListRow {
	t.Helper()
	status, raw := a.Do(http.MethodGet, avatarListURL(owner), tok, nil)
	if status != http.StatusOK {
		t.Fatalf("avatar list = %d %x, want 200", status, raw)
	}
	var rows []avatarListRow
	if err := cborx.Unmarshal(raw, &rows); err != nil {
		t.Fatalf("decode the avatar list: %v (%x)", err, raw)
	}
	return rows
}

// botMember is a managed Bot account with one device, a member of a's community.
func (a *assetEnv) botMember() string {
	a.t.Helper()
	uid := id.New()
	u := newAPITestUser(uid, "bot"+uid.String()[:6], a.Clk.Now().Unix())
	u.Kind = 1
	if err := a.Repo.CreateUser(a.t.Context(), u); err != nil {
		a.t.Fatal(err)
	}
	dev := id.New()
	d := newAPITestDevice(dev, uid, a.Clk.Now().Unix())
	d.DSKPub = uniqueAPITestDSK(a.t)
	if err := a.Repo.CreateDevice(a.t.Context(), d); err != nil {
		a.t.Fatal(err)
	}
	if err := a.Repo.PutMember(a.t.Context(), store.MemberOfCommunityRow{CommunityID: a.cid, UserID: uid, Joined: 1}); err != nil {
		a.t.Fatal(err)
	}
	tok := "bot-" + uid.String()
	a.sess[tok] = auth.Session{UserID: uid, DeviceID: dev, Scope: auth.ScopeEnrolled}
	return tok
}

// dm seeds a live DM (kind 3 for two people, 4 for more) holding users, as POST /v1/dms leaves it.
func (a *assetEnv) dm(users ...id.ID) id.ID {
	a.t.Helper()
	kind := api.ChannelDM
	if len(users) > 2 {
		kind = api.ChannelGroupDM
	}
	now := a.Clk.Now().Unix()
	ch := store.ChannelRow{ID: id.New(), Kind: kind, Name: "dm", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
	if err := a.Repo.CreateChannel(a.t.Context(), ch); err != nil {
		a.t.Fatal(err)
	}
	for _, u := range users {
		if err := a.Repo.PutChannelMember(a.t.Context(), ch.ID, u, now); err != nil {
			a.t.Fatal(err)
		}
	}
	return ch.ID
}

// post records that user posted in the DM ch, as an accepted class-0 upload into its text group leaves it:
// the message fingerprint naming the uploading session's user.
func (a *assetEnv) post(ch, user id.ID) {
	a.t.Helper()
	class := uint8(0)
	seq := uint64(a.Clk.Now().UnixNano())
	a.Clk.Advance(1)
	if err := a.Repo.PutFingerprint(a.t.Context(), store.FingerprintRow{GroupID: id.New(), Seq: seq, ChannelID: ch, Epoch: 1,
		UploaderDevice: id.New(), CommitmentC: make([]byte, 32), FrankingTag: make([]byte, 32), RecvTS: a.Clk.Now().Unix(),
		FrankingKeyID: id.New(), UploaderUser: user, Class: &class}); err != nil {
		a.t.Fatalf("PutFingerprint: %v", err)
	}
}

func TestUserAvatarPutConfirmListGet(t *testing.T) {
	a := newAssetEnv(t)
	_, memberTok := a.member("member")
	body, sum := randomSound(t, 300)
	status, raw := a.putAvatar(a.tok, body)
	if status != http.StatusCreated {
		t.Fatalf("PUT = %d %x, want 201", status, raw)
	}
	var answer []any
	if err := cborx.Unmarshal(raw, &answer); err != nil || len(answer) != 2 || !bytes.Equal(answer[0].([]byte), sum[:]) || answer[1] != uint64(300) {
		t.Fatalf("PUT answer = %v (%v), want [blob_id, 300]", answer, err)
	}
	if status, raw := a.putAvatar(a.tok, body); status != http.StatusOK {
		t.Fatalf("a repeat PUT = %d %x, want 200", status, raw)
	}
	created := a.Clk.Now().Unix()
	// Pending: a co-member sees no picture yet, which is the same 404 as no picture at all.
	if status, _ := a.Do(http.MethodGet, avatarListURL(a.owner), memberTok, nil); status != http.StatusNotFound {
		t.Fatalf("a co-member's list before the confirm = %d, want 404", status)
	}
	a.Clk.Advance(7_000_000_000) // 7 s
	if status, raw := a.Do(http.MethodPost, ownAvatarURL(sum)+"/confirm", a.tok, nil); status != http.StatusNoContent || len(raw) != 0 {
		t.Fatalf("confirm = %d %x, want 204", status, raw)
	}
	rows := listAvatars(t, a, memberTok, a.owner)
	if len(rows) != 1 || !bytes.Equal(rows[0].BlobID, sum[:]) || rows[0].Confirmed != uint64(created+7) || rows[0].Created != uint64(created) {
		t.Fatalf("list = %+v, want [[blob, %d, %d]]", rows, created+7, created)
	}
	resp := a.Request(t, http.MethodGet, avatarBlobURL(a.owner, sum), memberTok, nil, nil)
	got, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if resp.StatusCode != http.StatusOK || !bytes.Equal(got, body) {
		t.Fatalf("GET = %d, %d bytes; want 200 and the uploaded bytes", resp.StatusCode, len(got))
	}
	ranged := a.Request(t, http.MethodGet, avatarBlobURL(a.owner, sum), memberTok, map[string]string{"Range": "bytes=2-5"}, nil)
	part, _ := io.ReadAll(ranged.Body)
	ranged.Body.Close()
	if ranged.StatusCode != http.StatusPartialContent || !bytes.Equal(part, body[2:6]) {
		t.Fatalf("ranged GET = %d %x, want 206 and bytes 2..5", ranged.StatusCode, part)
	}
	head := a.Request(t, http.MethodHead, avatarBlobURL(a.owner, sum), memberTok, nil, nil)
	none, _ := io.ReadAll(head.Body)
	head.Body.Close()
	if head.StatusCode != http.StatusOK || len(none) != 0 {
		t.Fatalf("HEAD = %d with %d body bytes, want 200 and none", head.StatusCode, len(none))
	}
	if status, raw := a.Do(http.MethodDelete, ownAvatarURL(sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE = %d %x, want 204", status, raw)
	}
	if status, raw := a.Do(http.MethodDelete, ownAvatarURL(sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("a repeat DELETE = %d %x, want 204", status, raw)
	}
	if row, err := a.Repo.GetBlob(t.Context(), sum[:]); err != nil || row.UnrefSince == nil {
		t.Fatalf("after the delete the blob = %+v (%v), want it marked unreferenced", row, err)
	}
	if status, _ := a.Do(http.MethodGet, avatarBlobURL(a.owner, sum), memberTok, nil); status != http.StatusNotFound {
		t.Fatalf("GET after the delete = %d, want 404", status)
	}
}

func TestUserAvatarReadRuleSharesCommunity(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	sum := a.mustAvatar(memberTok, 64, true)
	// The owner reads the member's picture, and the member their own.
	for _, tok := range []string{a.tok, memberTok} {
		if rows := listAvatars(t, a, tok, member); len(rows) != 1 || !bytes.Equal(rows[0].BlobID, sum[:]) {
			t.Fatalf("list = %+v, want the member's picture", rows)
		}
		if status, _ := a.Do(http.MethodGet, avatarBlobURL(member, sum), tok, nil); status != http.StatusOK {
			t.Fatalf("GET = %d, want 200", status)
		}
	}
}

func TestUserAvatarReadRuleSharesDM(t *testing.T) {
	a := newAssetEnv(t)
	friend, friendTok := a.NewUser("friend")
	ch := a.dm(a.owner, friend)
	sum := a.mustAvatar(a.tok, 64, true)
	// Opened, and only the friend has posted: not yet.
	a.post(ch, friend)
	if status, _ := a.Do(http.MethodGet, avatarListURL(a.owner), friendTok, nil); status != http.StatusNotFound {
		t.Fatalf("a DM contact's list before the owner posted = %d, want 404", status)
	}
	// The owner posted in the DM: the friend reads the picture.
	a.post(ch, a.owner)
	if rows := listAvatars(t, a, friendTok, a.owner); len(rows) != 1 || !bytes.Equal(rows[0].BlobID, sum[:]) {
		t.Fatalf("a DM contact's list = %+v, want the picture", rows)
	}
	if status, _ := a.Do(http.MethodGet, avatarBlobURL(a.owner, sum), friendTok, nil); status != http.StatusOK {
		t.Fatalf("a DM contact's GET = %d, want 200", status)
	}
}

func TestUserAvatarReadRuleEdges(t *testing.T) {
	cases := []struct {
		name string
		// setup prepares the owner's picture and answers the requester's token.
		setup func(a *assetEnv) (tok string, sum [32]byte)
	}{
		{"shares nothing", func(a *assetEnv) (string, [32]byte) {
			_, tok := a.NewUser("stranger")
			return tok, a.mustAvatar(a.tok, 64, true)
		}},
		{"last shared community deleted", func(a *assetEnv) (string, [32]byte) {
			_, tok := a.member("member")
			sum := a.mustAvatar(a.tok, 64, true)
			if err := a.Repo.SoftDeleteCommunity(a.t.Context(), a.cid, a.Clk.Now().Unix()); err != nil {
				a.t.Fatal(err)
			}
			return tok, sum
		}},
		{"removed from the only group DM", func(a *assetEnv) (string, [32]byte) {
			removed, tok := a.NewUser("removed")
			other, _ := a.NewUser("other")
			ch := a.dm(a.owner, removed, other)
			a.post(ch, a.owner)
			sum := a.mustAvatar(a.tok, 64, true)
			if err := a.Repo.DeleteChannelMember(a.t.Context(), ch, removed); err != nil {
				a.t.Fatal(err)
			}
			return tok, sum
		}},
		{"a stranger opened a DM and the owner never posted", func(a *assetEnv) (string, [32]byte) {
			stranger, tok := a.NewUser("stranger")
			a.dm(stranger, a.owner)
			return tok, a.mustAvatar(a.tok, 64, true)
		}},
		{"only the stranger posted in the DM", func(a *assetEnv) (string, [32]byte) {
			stranger, tok := a.NewUser("stranger")
			ch := a.dm(stranger, a.owner)
			a.post(ch, stranger)
			return tok, a.mustAvatar(a.tok, 64, true)
		}},
		{"owner deleted", func(a *assetEnv) (string, [32]byte) {
			_, tok := a.member("member")
			sum := a.mustAvatar(a.tok, 64, true)
			if err := a.Repo.TombstoneUser(a.t.Context(), a.owner, a.Clk.Now().Unix()); err != nil {
				a.t.Fatal(err)
			}
			return tok, sum
		}},
		{"owner disabled", func(a *assetEnv) (string, [32]byte) {
			_, tok := a.member("member")
			sum := a.mustAvatar(a.tok, 64, true)
			at := a.Clk.Now().Unix()
			if err := a.Repo.SetUserDisabled(a.t.Context(), a.owner, &at); err != nil {
				a.t.Fatal(err)
			}
			return tok, sum
		}},
		{"requester is a Bot", func(a *assetEnv) (string, [32]byte) {
			return a.botMember(), a.mustAvatar(a.tok, 64, true)
		}},
		{"owner has no picture", func(a *assetEnv) (string, [32]byte) {
			_, tok := a.member("member")
			_, sum := randomSound(a.t, 64)
			return tok, sum
		}},
	}
	// The reference answer: a stranger asking about a user who does not exist at all.
	ref := newAssetEnv(t)
	_, strangerTok := ref.NewUser("stranger")
	nobody := id.New()
	_, nothing := randomSound(t, 64)
	wantListStatus, wantList := ref.Do(http.MethodGet, avatarListURL(nobody), strangerTok, nil)
	wantBlobStatus, wantBlob := ref.Do(http.MethodGet, avatarBlobURL(nobody, nothing), strangerTok, nil)
	if wantListStatus != http.StatusNotFound || wantBlobStatus != http.StatusNotFound || ref.ErrCode(wantList) != "E_NOT_FOUND" {
		t.Fatalf("the reference answers = %d %x, %d %x; want 404 E_NOT_FOUND", wantListStatus, wantList, wantBlobStatus, wantBlob)
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			a := newAssetEnv(t)
			tok, sum := c.setup(a)
			if status, body := a.Do(http.MethodGet, avatarListURL(a.owner), tok, nil); status != http.StatusNotFound || !bytes.Equal(body, wantList) {
				t.Fatalf("list = %d %x, want 404 %x", status, body, wantList)
			}
			if status, body := a.Do(http.MethodGet, avatarBlobURL(a.owner, sum), tok, nil); status != http.StatusNotFound || !bytes.Equal(body, wantBlob) {
				t.Fatalf("GET = %d %x, want 404 %x", status, body, wantBlob)
			}
			head := a.Request(t, http.MethodHead, avatarBlobURL(a.owner, sum), tok, nil, nil)
			head.Body.Close()
			if head.StatusCode != http.StatusNotFound {
				t.Fatalf("HEAD = %d, want 404", head.StatusCode)
			}
		})
	}
}

func TestUserAvatarOwnerListShowsPending(t *testing.T) {
	a := newAssetEnv(t)
	_, memberTok := a.member("member")
	live := a.mustAvatar(a.tok, 64, true)
	a.Clk.Advance(3_000_000_000)
	pending := a.mustAvatar(a.tok, 64, false)
	own := listAvatars(t, a, a.tok, a.owner)
	if len(own) != 2 || !bytes.Equal(own[0].BlobID, pending[:]) || own[0].Confirmed != 0 || own[0].Created != uint64(a.Clk.Now().Unix()) ||
		!bytes.Equal(own[1].BlobID, live[:]) || own[1].Confirmed == 0 {
		t.Fatalf("the owner's list = %+v, want the pending one first with confirmed_ts 0, then the live one", own)
	}
	theirs := listAvatars(t, a, memberTok, a.owner)
	if len(theirs) != 1 || !bytes.Equal(theirs[0].BlobID, live[:]) {
		t.Fatalf("a co-member's list = %+v, want only the confirmed picture", theirs)
	}
	if status, _ := a.Do(http.MethodGet, avatarBlobURL(a.owner, pending), memberTok, nil); status != http.StatusNotFound {
		t.Fatalf("a co-member's GET of a pending picture = %d, want 404", status)
	}
	if status, _ := a.Do(http.MethodGet, avatarBlobURL(a.owner, pending), a.tok, nil); status != http.StatusOK {
		t.Fatalf("the owner's GET of their pending picture = %d, want 200", status)
	}
	// The owner clears the stale pending reference and uploads anew at the cap.
	if status, _ := a.Do(http.MethodDelete, ownAvatarURL(pending), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE of the pending reference = %d, want 204", status)
	}
	a.mustAvatar(a.tok, 64, false)
}

func TestUserAvatarCaps(t *testing.T) {
	t.Run("Content-Length over 3 MB is refused unread", func(t *testing.T) {
		a := newAssetEnv(t)
		body, sum := randomSound(t, avatarCap+1)
		counter := &readCounter{r: bytes.NewReader(body)}
		req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, ownAvatarURL(sum), counter)
		req.ContentLength = avatarCap + 1
		req.Header.Set("Content-Type", "application/octet-stream")
		rec := a.serveDirect(a.tok, req)
		if rec.Code != http.StatusRequestEntityTooLarge || a.ErrCode(rec.Body.Bytes()) != "E_TOO_LARGE" {
			t.Fatalf("PUT announcing %d bytes = %d, want 413 E_TOO_LARGE", avatarCap+1, rec.Code)
		}
		if n := counter.read(); n != 0 {
			t.Fatalf("the handler read %d body bytes before refusing", n)
		}
		ok, _ := randomSound(t, avatarCap)
		if status, raw := a.putAvatar(a.tok, ok); status != http.StatusCreated {
			t.Fatalf("PUT of exactly %d bytes = %d %x, want 201", avatarCap, status, raw)
		}
	})
	t.Run("a hash mismatch is 422", func(t *testing.T) {
		a := newAssetEnv(t)
		wrong := sha256.Sum256([]byte("other"))
		status, raw := a.DoRaw(http.MethodPut, ownAvatarURL(wrong), a.tok, "application/octet-stream", []byte("ciphertext"))
		if status != http.StatusUnprocessableEntity || a.ErrCode(raw) != "E_INVALID_REQUEST" {
			t.Fatalf("PUT with a wrong digest = %d %x, want 422 E_INVALID_REQUEST", status, raw)
		}
		if n, err := a.Repo.CountUserAvatarRefs(t.Context(), a.owner); err != nil || n != 0 {
			t.Fatalf("a refused upload left %d references (%v)", n, err)
		}
	})
	t.Run("a third live reference is 409", func(t *testing.T) {
		a := newAssetEnv(t)
		first := a.mustAvatar(a.tok, 64, true)
		a.mustAvatar(a.tok, 64, false)
		body, _ := randomSound(t, 64)
		if status, raw := a.putAvatar(a.tok, body); status != http.StatusConflict || a.ErrCode(raw) != "E_ASSET_LIMIT" {
			t.Fatalf("a third PUT = %d %x, want 409 E_ASSET_LIMIT", status, raw)
		}
		// The owner's re-PUT of a held reference takes no new place.
		if status, raw := a.putAvatar(a.tok, mustBytesOf(t, a, first)); status != http.StatusOK {
			t.Fatalf("re-PUT of a held reference at the cap = %d %x, want 200", status, raw)
		}
		// Another user's two places are their own.
		_, otherTok := a.member("other")
		a.mustAvatar(otherTok, 64, false)
	})
	t.Run("the quota counts a picture", func(t *testing.T) {
		a := newAssetEnvWith(t, func(c *config.Blobs) { c.QuotaBytesPerUser = 100 })
		a.mustAvatar(a.tok, 60, true)
		if used, err := a.Repo.UserBlobBytes(t.Context(), a.owner); err != nil || used != 60 {
			t.Fatalf("UserBlobBytes = %d (%v), want 60", used, err)
		}
		body, _ := randomSound(t, 60)
		if status, raw := a.putAvatar(a.tok, body); status != http.StatusInsufficientStorage || a.ErrCode(raw) != "E_STORAGE_FULL" {
			t.Fatalf("PUT past the quota = %d %x, want 507 E_STORAGE_FULL", status, raw)
		}
	})
	t.Run("the upload meter is spent", func(t *testing.T) {
		a := newAssetEnvWith(t, func(c *config.Blobs) { c.UploadsPerMinute = 1 })
		a.mustAvatar(a.tok, 60, false)
		body, _ := randomSound(t, 60)
		if status, raw := a.putAvatar(a.tok, body); status != http.StatusTooManyRequests || a.ErrCode(raw) != "E_RATE_LIMITED" {
			t.Fatalf("a second PUT in the minute = %d %x, want 429 E_RATE_LIMITED", status, raw)
		}
	})
	t.Run("two racing PUTs at one live take one place", func(t *testing.T) {
		a := newAssetEnv(t)
		a.mustAvatar(a.tok, 64, true)
		bodies := [][]byte{}
		for range 2 {
			b, _ := randomSound(t, 128)
			bodies = append(bodies, b)
		}
		statuses := make([]int, 2)
		codes := make([]string, 2)
		var wg sync.WaitGroup
		start := make(chan struct{})
		for i := range 2 {
			wg.Go(func() {
				<-start
				req, err := http.NewRequestWithContext(t.Context(), http.MethodPut, a.Srv.URL+ownAvatarURL(sha256.Sum256(bodies[i])), bytes.NewReader(bodies[i]))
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
				statuses[i] = resp.StatusCode
				if resp.StatusCode == http.StatusConflict {
					codes[i] = errCodeOf(t, raw)
				}
			})
		}
		close(start)
		wg.Wait()
		slices.Sort(statuses)
		if statuses[0] != http.StatusCreated || statuses[1] != http.StatusConflict || !slices.Contains(codes, "E_ASSET_LIMIT") {
			t.Fatalf("racing PUTs = %v %v, want one 201 and one 409 E_ASSET_LIMIT", statuses, codes)
		}
		if n, err := a.Repo.CountUserAvatarRefs(t.Context(), a.owner); err != nil || n != 2 {
			t.Fatalf("references = %d (%v), want 2", n, err)
		}
	})
}

func TestUserAvatarChangeNotifiesSharedCommunities(t *testing.T) {
	a := newAssetEnv(t)
	inA, _ := a.member("in-a")
	other := createCommunity(t, a.env, a.tok)
	inB, inBTok := a.NewUser("in-b")
	joinCommunity(t, a.env, other, inBTok)
	friend, _ := a.NewUser("friend")
	a.dm(a.owner, friend)
	stranger, _ := a.NewUser("stranger")
	sum := a.mustAvatar(a.tok, 64, false)
	a.gw.reset()

	if status, _ := a.Do(http.MethodPost, ownAvatarURL(sum)+"/confirm", a.tok, nil); status != http.StatusNoContent {
		t.Fatal("confirm failed")
	}
	if got := a.gw.seen[inA]; len(got) != 1 || got[0] != a.cid {
		t.Fatalf("the first community's member was told %v, want [%s]", got, a.cid)
	}
	if got := a.gw.seen[inB]; len(got) != 1 || got[0] != other {
		t.Fatalf("the second community's member was told %v, want [%s]", got, other)
	}
	if n := a.gw.count(a.owner); n != 2 {
		t.Fatalf("the owner was told %d times, want once per community", n)
	}
	for _, u := range []id.ID{friend, stranger} {
		if n := a.gw.count(u); n != 0 {
			t.Fatalf("a DM-only contact or a stranger was told %d times, want none", n)
		}
	}
	a.gw.reset()
	if status, _ := a.Do(http.MethodDelete, ownAvatarURL(sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatal("delete failed")
	}
	if a.gw.count(inA) != 1 || a.gw.count(inB) != 1 || a.gw.count(friend) != 0 || a.gw.count(stranger) != 0 {
		t.Fatalf("after the delete: %v, want one frame each to the communities' members and none to the others", a.gw.seen)
	}
	a.gw.reset()
	if status, _ := a.Do(http.MethodDelete, ownAvatarURL(sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatal("a repeat delete failed")
	}
	if a.gw.count(inA) != 0 {
		t.Fatal("a delete of nothing sent op 54")
	}
	_, never := randomSound(t, 8)
	if status, raw := a.Do(http.MethodPost, ownAvatarURL(never)+"/confirm", a.tok, nil); status != http.StatusNotFound || a.ErrCode(raw) != "E_NOT_FOUND" {
		t.Fatalf("confirm of no reference = %d %x, want 404", status, raw)
	}
	if a.gw.count(inA) != 0 {
		t.Fatal("a refused confirm sent op 54")
	}
}

// No avatar route logs a user, device or blob id at any level, on a success or a refusal.
func TestUserAvatarLogsNoIds(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	_, stranger := a.NewUser("stranger")
	sum := a.mustAvatar(a.tok, 64, true)
	a.Do(http.MethodGet, avatarListURL(a.owner), memberTok, nil)
	a.Do(http.MethodGet, avatarListURL(a.owner), stranger, nil) // refused
	a.Do(http.MethodGet, avatarBlobURL(a.owner, sum), memberTok, nil)
	a.Do(http.MethodGet, avatarBlobURL(a.owner, sum), stranger, nil) // refused
	body, wrong := randomSound(t, 32)
	wrong[0] ^= 1
	a.DoRaw(http.MethodPut, ownAvatarURL(wrong), a.tok, "application/octet-stream", body) // hash mismatch
	a.mustAvatar(a.tok, 64, false)
	third, _ := randomSound(t, 64)
	a.putAvatar(a.tok, third) // refused at the cap
	other := a.mustAvatar(memberTok, 64, true)
	// A reference whose file is gone: the GET logs a storage fault.
	if err := a.Blobs.Delete(other[:]); err != nil {
		t.Fatal(err)
	}
	a.Do(http.MethodGet, avatarBlobURL(member, other), a.tok, nil)
	a.Do(http.MethodDelete, ownAvatarURL(other), memberTok, nil)
	logs := string(a.logs.Bytes())
	if !strings.Contains(logs, "avatar route failed") {
		t.Fatalf("the storage fault was not logged at all: %s", logs)
	}
	for _, leak := range []string{a.owner.String(), member.String(), a.sess[a.tok].DeviceID.String(), a.sess[memberTok].DeviceID.String(),
		hex.EncodeToString(sum[:]), hex.EncodeToString(other[:]), hex.EncodeToString(wrong[:])} {
		if strings.Contains(logs, leak) {
			t.Fatalf("the log carries an id %s: %s", leak, logs)
		}
	}
}

func TestAssetKindIcon(t *testing.T) {
	a := newAssetEnv(t)
	member, memberTok := a.member("member")
	a.setEveryone(api.PermViewChannel)
	iconURL := func(sum [32]byte) string { return assetURL(a.cid, sum) + "?kind=1" }
	body, sum := randomSound(t, 64)
	if status, raw := a.DoRaw(http.MethodPut, iconURL(sum), memberTok, "application/octet-stream", body); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("an icon PUT without manage_community = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	a.grantRole(member, api.PermManageCommunity)
	if status, raw := a.DoRaw(http.MethodPut, iconURL(sum), memberTok, "application/octet-stream", body); status != http.StatusCreated {
		t.Fatalf("an icon PUT with manage_community = %d %x, want 201", status, raw)
	}
	big, bigSum := randomSound(t, avatarCap+1)
	counter := &readCounter{r: bytes.NewReader(big)}
	req := httptest.NewRequestWithContext(t.Context(), http.MethodPut, iconURL(bigSum), counter)
	req.ContentLength = avatarCap + 1
	req.Header.Set("Content-Type", "application/octet-stream")
	if rec := a.serveDirect(a.tok, req); rec.Code != http.StatusRequestEntityTooLarge || counter.read() != 0 {
		t.Fatalf("an icon announcing %d bytes = %d after reading %d, want 413 unread", avatarCap+1, rec.Code, counter.read())
	}
	full, fullSum := randomSound(t, avatarCap)
	if status, raw := a.DoRaw(http.MethodPut, iconURL(fullSum), a.tok, "application/octet-stream", full); status != http.StatusCreated {
		t.Fatalf("an icon of exactly %d bytes = %d %x, want 201", avatarCap, status, raw)
	}
	third, thirdSum := randomSound(t, 64)
	if status, raw := a.DoRaw(http.MethodPut, iconURL(thirdSum), a.tok, "application/octet-stream", third); status != http.StatusConflict || a.ErrCode(raw) != "E_ASSET_LIMIT" {
		t.Fatalf("a third icon = %d %x, want 409 E_ASSET_LIMIT", status, raw)
	}
	// Sounds are counted apart: the icon cap leaves a sound's place free.
	a.mustPut(a.tok, 64)
	if status, raw := a.Do(http.MethodDelete, assetURL(a.cid, sum), a.tok, nil); status != http.StatusNoContent {
		t.Fatalf("a manager's DELETE of another's icon = %d %x, want 204", status, raw)
	}
	rows, err := a.Repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var icons []store.AuditRow
	for _, r := range rows {
		if r.Action == "community.icon" {
			icons = append(icons, r)
		}
	}
	if len(icons) != 1 || icons[0].Actor == nil || *icons[0].Actor != a.owner || icons[0].Target != member.String() || icons[0].Detail != "" {
		t.Fatalf("community.icon audit rows = %+v, want one naming the owner and the uploader", icons)
	}
	status, raw := a.Do(http.MethodGet, "/v1/communities/"+a.cid.String()+"/assets?kind=1", memberTok, nil)
	var listed []assetListRow
	if status != http.StatusOK || cborx.Unmarshal(raw, &listed) != nil || len(listed) != 1 || !bytes.Equal(listed[0].BlobID, fullSum[:]) {
		t.Fatalf("the icon list = %d %+v, want the remaining icon", status, listed)
	}
}

func TestCommunityAssetRoutesRefuseKind2(t *testing.T) {
	a := newAssetEnv(t)
	body, sum := randomSound(t, 64)
	if status, raw := a.DoRaw(http.MethodPut, assetURL(a.cid, sum)+"?kind=2", a.tok, "application/octet-stream", body); status != http.StatusBadRequest || a.ErrCode(raw) != "E_INVALID_REQUEST" {
		t.Fatalf("PUT ?kind=2 = %d %x, want 400 E_INVALID_REQUEST", status, raw)
	}
	if status, raw := a.Do(http.MethodGet, "/v1/communities/"+a.cid.String()+"/assets?kind=2", a.tok, nil); status != http.StatusBadRequest || a.ErrCode(raw) != "E_INVALID_REQUEST" {
		t.Fatalf("list ?kind=2 = %d %x, want 400 E_INVALID_REQUEST", status, raw)
	}
	if _, err := a.Repo.GetCommunityBlobRef(t.Context(), a.cid, sum); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("a refused kind-2 PUT wrote a reference")
	}
}

// readCounting records the reads the avatar read rule makes.
type readCounting struct {
	store.Repository
	reads []string
}

func (r *readCounting) GetUser(ctx context.Context, user id.ID) (store.UserRow, error) {
	r.reads = append(r.reads, "GetUser")
	return r.Repository.GetUser(ctx, user)
}

func (r *readCounting) UsersShareCommunityOrDM(ctx context.Context, requester, owner id.ID) (bool, error) {
	r.reads = append(r.reads, "UsersShareCommunityOrDM")
	return r.Repository.UsersShareCommunityOrDM(ctx, requester, owner)
}

// Every refusal of a reader who shares nothing with the owner, or is a Bot, makes the same reads whether
// the owner exists, is deleted or is live, so the response time does not tell whether a user id exists.
func TestUserAvatarRefusalsCostTheSameReads(t *testing.T) {
	a := newAssetEnv(t)
	stranger, _ := a.NewUser("stranger")
	gone, _ := a.NewUser("gone")
	if err := a.Repo.TombstoneUser(t.Context(), gone, a.Clk.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	bot := a.sess[a.botMember()].UserID
	want := []string{"GetUser", "UsersShareCommunityOrDM"}
	for name, pair := range map[string][2]id.ID{
		"a live owner who shares nothing": {stranger, a.owner},
		"an owner who does not exist":     {stranger, id.New()},
		"a deleted owner":                 {stranger, gone},
		"a Bot reader of a co-member":     {bot, a.owner},
	} {
		repo := &readCounting{Repository: a.Repo}
		err := api.MayReadAvatarForTest(t.Context(), repo, pair[0], pair[1])
		var se *server.Error
		if !errors.As(err, &se) || se.Code != server.CodeNotFound {
			t.Fatalf("%s: %v, want 404", name, err)
		}
		if !slices.Equal(repo.reads, want) {
			t.Fatalf("%s: reads %v, want %v", name, repo.reads, want)
		}
	}
}

// A Bot account has no profile picture: every write route answers 403 E_FORBIDDEN and leaves no reference.
func TestUserAvatarWritesRefuseBot(t *testing.T) {
	a := newAssetEnv(t)
	botTok := a.botMember()
	bot := a.sess[botTok].UserID
	body, sum := randomSound(t, 64)
	if status, raw := a.putAvatar(botTok, body); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("a Bot's PUT = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	if status, raw := a.Do(http.MethodPost, ownAvatarURL(sum)+"/confirm", botTok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("a Bot's confirm = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	if status, raw := a.Do(http.MethodDelete, ownAvatarURL(sum), botTok, nil); status != http.StatusForbidden || a.ErrCode(raw) != "E_FORBIDDEN" {
		t.Fatalf("a Bot's DELETE = %d %x, want 403 E_FORBIDDEN", status, raw)
	}
	if n, err := a.Repo.CountUserAvatarRefs(t.Context(), bot); err != nil || n != 0 {
		t.Fatalf("the Bot holds %d references (%v), want none", n, err)
	}
	if _, err := a.Repo.GetBlob(t.Context(), sum[:]); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("the refused PUT stored the bytes (%v)", err)
	}
}
