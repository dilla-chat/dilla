package api_test

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha512"
	"log/slog"
	"math/big"
	"net/http"
	"net/http/httptest"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The instance judges a removal's signer at acceptance by the comparisons of core/dilla-core/src/client/removals.rs
// verify_entry_with_list: the device's entry in the newest stored list, its key, its two times and the strict signature.
// It cannot check the user key a client has pinned, or a list published later.

const (
	codeInvalidRequest = "E_INVALID_REQUEST"
	detailSignerTime   = "the signed device list does not name this device as valid now"
)

// publishList stores entries as the next version of user's device list, signed by the shared test SSK.
func publishList(t *testing.T, d api.Deps, user id.ID, entries ...apiListEntry) {
	t.Helper()
	var prev []byte
	version := uint64(1)
	if head, err := d.Repo.GetDeviceList(t.Context(), user); err == nil {
		prev, version = head.Blob, head.Version+1
	}
	put, blob := signedListPut(t, testSSK, user, version, prev, entries)
	if err := d.Repo.PutDeviceList(t.Context(), store.DeviceListRow{UserID: user, Version: version, Blob: blob,
		SSKSignature: put[2].([]byte), PrevHash: put[3].([]byte), Created: d.Clock.Now().Unix()}); err != nil {
		t.Fatalf("PutDeviceList: %v", err)
	}
}

// listEntryOf is dev's entry in its user's list, added at `added` and revoked at `revoked` (nil: not revoked).
func listEntryOf(dev store.DeviceRow, added int64, revoked *uint64) apiListEntry {
	return apiListEntry{DeviceID: dev.ID[:], DSKPub: dev.DSKPub, Tier: uint64(dev.Tier), AddedAt: uint64(added), RevokedAt: revoked}
}

// feedLength is how many removals the group's feed holds.
func (f *removalFixture) feedLength(t *testing.T, group id.ID) int {
	t.Helper()
	page, err := f.deps.Repo.ListModerationRemovals(t.Context(), group, 0, 100)
	if err != nil {
		t.Fatalf("ListModerationRemovals: %v", err)
	}
	return len(page.Rows)
}

// nothingRecorded returns a check that no removal of the group was recorded since: no feed row, no structural event and
// no deletion notification. The check ends with a removal by the owner that takes the feed's first revision, so the
// feed's head had not moved either.
func (f *removalFixture) nothingRecorded(t *testing.T, group id.ID) func(*testing.T) {
	t.Helper()
	events, notified := f.recorded(t)
	return func(t *testing.T) {
		t.Helper()
		if n := f.feedLength(t, group); n != 0 {
			t.Fatalf("the feed holds %d entries after a refusal, want 0", n)
		}
		if e, n := f.recorded(t); e != events || n != notified {
			t.Fatalf("a refusal recorded %d events and %d notifications, want none", e-events, n-notified)
		}
		f.firstRevision(t, f.remove(t, f.owner, group, 1), group)
	}
}

// firstRevision fails unless rec accepted the removal of group's message 1 as the feed's revision 1.
func (f *removalFixture) firstRevision(t *testing.T, rec *httptest.ResponseRecorder, group id.ID) {
	t.Helper()
	f.removed(t, "the next removal", rec, group, 1)
	var receipt []any
	if err := cborx.Unmarshal(rec.Body.Bytes(), &receipt); err != nil || len(receipt) != 2 || receipt[1] != uint64(1) {
		t.Fatalf("the next removal's receipt = %v, %v; want revision 1", receipt, err)
	}
}

func TestARemovalNeedsASignerItsMembersAccept(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		logs := &bytes.Buffer{}
		f := newRemovalFixtureWired(t, repo, func(d *api.Deps) { d.Log = slog.New(slog.NewTextHandler(logs, nil)) })
		mods := f.role(t, "mods", 5, api.PermManageMessages)
		now := f.deps.Clock.Now().Unix()
		at := func(s int64) *uint64 { v := uint64(s); return &v }
		otherKey := func(dev store.DeviceRow) apiListEntry {
			e := listEntryOf(dev, 1, nil)
			e.DSKPub = bytes.Repeat([]byte{7}, 32)
			return e
		}
		for _, c := range []struct {
			what    string
			entries func(store.DeviceRow) []apiListEntry
			taken   bool
		}{
			{"added a second after the acceptance", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{listEntryOf(d, now+1, nil)} }, false},
			{"added in the acceptance second", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{listEntryOf(d, now, nil)} }, true},
			{"revoked before the acceptance", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{listEntryOf(d, 1, at(now-1))} }, false},
			{"revoked in the acceptance second", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{listEntryOf(d, 1, at(now))} }, false},
			{"revoked a second after the acceptance", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{listEntryOf(d, 1, at(now+1))} }, true},
			{"not in the list", func(store.DeviceRow) []apiListEntry {
				return []apiListEntry{listEntryOf(store.DeviceRow{ID: id.New(), DSKPub: bytes.Repeat([]byte{7}, 32)}, 1, nil)}
			}, false},
			{"listed under another key", func(d store.DeviceRow) []apiListEntry { return []apiListEntry{otherKey(d)} }, false},
			{"named twice, the first entry refused", func(d store.DeviceRow) []apiListEntry {
				return []apiListEntry{listEntryOf(d, now+1, nil), listEntryOf(d, 1, nil)}
			}, false},
			{"named twice, the first entry valid", func(d store.DeviceRow) []apiListEntry {
				return []apiListEntry{listEntryOf(d, 1, nil), listEntryOf(d, now+1, nil)}
			}, true},
		} {
			t.Run(c.what, func(t *testing.T) {
				_, group := f.textChannel(t, "general")
				mod := f.member(t, mods)
				publishList(t, f.deps, mod.user.ID, c.entries(mod.dev)...)
				logs.Reset()
				unrecorded := f.nothingRecorded(t, group)
				got := f.remove(t, mod, group, 1)
				if c.taken {
					f.removed(t, "the removal", got, group, 1)
					if n := f.feedLength(t, group); n != 1 {
						t.Fatalf("the feed holds %d entries, want 1", n)
					}
					return
				}
				f.refused(t, "the removal", got, http.StatusBadRequest, codeInvalidRequest, detailSignerTime, group, 1)
				if logs.Len() != 0 {
					t.Fatalf("the refusal logged %q, want nothing", logs)
				}
				unrecorded(t)
			})
		}
	})
}

// The head decides, as for a client that reads the feed: an older list that named the device does not count.
func TestARemovalIsJudgedByTheNewestDeviceList(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		_, group := f.textChannel(t, "general")
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		now := f.deps.Clock.Now().Unix()
		// The fixture's first list names the device as valid. The head does not.
		publishList(t, f.deps, mod.user.ID, listEntryOf(mod.dev, now+60, nil))
		body := f.proofOf(t, mod, group, 1)
		_, other := f.textChannel(t, "other")
		unrecorded := f.nothingRecorded(t, other)
		f.refused(t, "a removal in another channel", f.remove(t, mod, other, 1),
			http.StatusBadRequest, codeInvalidRequest, detailSignerTime, other, 1)
		unrecorded(t)
		f.refused(t, "a removal before the head's added_at", doCBORAuth(f.h, http.MethodPost, removalPath(group), body, mod.token),
			http.StatusBadRequest, codeInvalidRequest, detailSignerTime, group, 1)
		publishList(t, f.deps, mod.user.ID, listEntryOf(mod.dev, now, nil))
		accepted := doCBORAuth(f.h, http.MethodPost, removalPath(group), body, mod.token)
		f.removed(t, "the same proof once the head names the device", accepted, group, 1)
		// A receipt is an answer about the past: a later list does not take it away.
		publishList(t, f.deps, mod.user.ID, listEntryOf(mod.dev, now+60, nil))
		if again := doCBORAuth(f.h, http.MethodPost, removalPath(group), body, mod.token); again.Code != http.StatusOK ||
			!bytes.Equal(again.Body.Bytes(), accepted.Body.Bytes()) {
			t.Fatalf("an exact replay after a new list = %d %x, want the receipt", again.Code, again.Body.Bytes())
		}
	})
}

func TestARemovalNeedsAPublishedDeviceList(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		_, group := f.textChannel(t, "general")
		u, d, k, tok := seedKeyedSession(t, f.deps)
		mod := removalActor{user: u, dev: d, key: k, token: tok}
		f.join(t, mod)
		if err := repo.PutMemberRole(t.Context(), f.cid, u.ID, f.role(t, "mods", 5, api.PermManageMessages)); err != nil {
			t.Fatalf("PutMemberRole: %v", err)
		}
		unrecorded := f.nothingRecorded(t, group)
		f.refused(t, "a removal by an account with no list", f.remove(t, mod, group, 1),
			http.StatusBadRequest, codeInvalidRequest, detailSignerTime, group, 1)
		unrecorded(t)
	})
}

// Clients verify strictly (ed25519-dalek verify_strict): a signature whose R or key has small order passes Go's
// ed25519.Verify and is refused by every member. Whoever holds a device can make one.
func TestARemovalSignatureMembersRefuseIsRefused(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		weak := f.weakKeyDevice(t)
		for _, c := range []struct {
			what  string
			actor removalActor
			sign  func(ed25519.PrivateKey, []byte) []byte
		}{
			{"a small-order R", f.owner, identityRSignature},
			{"a small-order key", weak, identityKeySignature},
		} {
			t.Run(c.what, func(t *testing.T) {
				_, group := f.textChannel(t, "general")
				preimage, err := protocol.RemovalPreimage(protocol.RemovalProof{RequestID: id.New(), ActorUser: c.actor.user.ID,
					ActorDevice: c.actor.dev.ID, CommunityID: f.cid, GroupID: group, TargetSequence: 1,
					Expires: uint64(f.deps.Clock.Now().Unix() + 20)})
				if err != nil {
					t.Fatal(err)
				}
				signature := c.sign(c.actor.key, preimage)
				if !ed25519.Verify(c.actor.dev.DSKPub, preimage, signature) {
					t.Fatal("the crafted signature does not pass ed25519.Verify, so this test shows nothing")
				}
				body, err := cborx.Marshal([]any{preimage[len(removalDomainPrefix):], signature})
				if err != nil {
					t.Fatal(err)
				}
				unrecorded := f.nothingRecorded(t, group)
				f.refused(t, "the removal", doCBORAuth(f.h, http.MethodPost, removalPath(group), body, c.actor.token),
					http.StatusUnauthorized, "E_UNAUTHENTICATED", "invalid removal signature", group, 1)
				unrecorded(t)
			})
		}
	})
}

// weakKeyDevice is a second device of the owner whose key is the identity point, listed and with a live session. Its
// key field is any key pair: identityKeySignature makes signatures for the identity out of it.
func (f *removalFixture) weakKeyDevice(t *testing.T) removalActor {
	t.Helper()
	ctx, now := t.Context(), f.deps.Clock.Now().Unix()
	dev := store.DeviceRow{ID: id.New(), UserID: f.owner.user.ID, DSKPub: append([]byte{1}, make([]byte, 31)...),
		CredentialBlob: []byte{1}, VerifiedAt: &now, LastSeen: now, Created: now}
	if err := f.deps.Repo.CreateDevice(ctx, dev); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	publishList(t, f.deps, f.owner.user.ID, listEntryOf(f.owner.dev, now, nil), listEntryOf(dev, now, nil))
	nonce, _, err := f.deps.Sessions.Challenge(ctx, dev.ID)
	if err != nil {
		t.Fatalf("Challenge: %v", err)
	}
	pre := auth.SessionPreimage(f.deps.Sessions.InstanceID(), dev.ID, nonce, auth.PurposeSession)
	tok, err := f.deps.Sessions.Establish(ctx, auth.EstablishRequest{DeviceID: dev.ID, Nonce: nonce,
		Purpose: auth.PurposeSession, Sig: identityKeySignature(f.owner.key, pre)})
	if err != nil {
		t.Fatalf("Establish: %v", err)
	}
	if err := f.deps.Repo.SetSessionVersions(ctx, auth.TokenHash(tok.Token), auth.WireVersion, 1, 1); err != nil {
		t.Fatal(err)
	}
	return removalActor{user: f.owner.user, dev: dev, key: f.owner.key, token: tok.Token}
}

// A list the store cannot read says nothing about the signer: 500, which a client sends again.
func TestARemovalIsNotRefusedForAFailedDeviceListRead(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newRemovalFixture(t, faultyStore{repo, fault})
		_, group := f.textChannel(t, "general")
		*fault = storeFault{read: "device list", of: f.owner.user.ID}
		got := f.remove(t, f.owner, group, 1)
		*fault = storeFault{}
		if got.Code != http.StatusInternalServerError || strings.Contains(got.Body.String(), errStoreFault.Error()) {
			t.Fatalf("a removal while the list cannot be read = %d %x, want 500 without the cause", got.Code, got.Body.Bytes())
		}
		if events, notified := f.recorded(t); events != 0 || notified != 0 || f.feedLength(t, group) != 0 {
			t.Fatalf("a failed removal recorded %d events and %d notifications", events, notified)
		}
		f.firstRevision(t, f.remove(t, f.owner, group, 1), group)
	})
}

// A stored list that does not decode is the instance's fault, not the signer's: 500, logged without an id.
func TestARemovalIsNotRefusedForAnUnreadableDeviceList(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		logs := &bytes.Buffer{}
		f := newRemovalFixtureWired(t, repo, func(d *api.Deps) { d.Log = slog.New(slog.NewTextHandler(logs, nil)) })
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		badEntries, err := cborx.Marshal([]any{uint64(1), mod.user.ID, uint64(3), make([]byte, 32), []any{uint64(1)}, make([]byte, 64)})
		if err != nil {
			t.Fatal(err)
		}
		// In order: the head is the highest version, and the fixture's own list is version 1.
		for i, blob := range [][]byte{{1}, badEntries} {
			version := uint64(i) + 2
			_, group := f.textChannel(t, "general")
			if err := repo.PutDeviceList(t.Context(), store.DeviceListRow{UserID: mod.user.ID, Version: version, Blob: blob,
				SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: 1}); err != nil {
				t.Fatalf("PutDeviceList: %v", err)
			}
			logs.Reset()
			unrecorded := f.nothingRecorded(t, group)
			if got := f.remove(t, mod, group, 1); got.Code != http.StatusInternalServerError {
				t.Fatalf("a removal while the stored list does not decode = %d %x, want 500", got.Code, got.Body.Bytes())
			}
			if line := logs.String(); !strings.Contains(line, "a stored device list does not decode") ||
				strings.Contains(line, mod.user.ID.String()) || strings.Contains(line, mod.dev.ID.String()) || strings.Contains(line, group.String()) {
				t.Fatalf("the log is %q, want the cause and no id", line)
			}
			unrecorded(t)
		}
	})
}

// steppingClock answers the removal route's own readings with steps, one each, and every other one with the clock under
// it: the socket transport reads the clock too.
type steppingClock struct {
	clock.Clock
	steps []int64
}

func (c *steppingClock) Now() time.Time {
	if _, file, _, _ := runtime.Caller(1); len(c.steps) == 0 || !strings.HasSuffix(file, "/moderation_removal.go") {
		return c.Clock.Now()
	}
	now := c.steps[0]
	c.steps = c.steps[1:]
	return time.Unix(now, 0)
}

// Clients refuse an acceptance time of 0. No read of the clock may let one through, the stamped one (the last) included.
func TestARemovalIsNotAcceptedAtTimeZero(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		clk := &steppingClock{}
		f := newRemovalFixtureWired(t, repo, func(d *api.Deps) { clk.Clock = d.Clock; d.Clock = clk })
		mod := f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
		publishList(t, f.deps, mod.user.ID, listEntryOf(mod.dev, 0, nil))
		for _, steps := range [][]int64{{5, 5, 0}, {5, 5, -1}, {5, 0}, {0}} {
			_, group := f.textChannel(t, "general")
			preimage, err := protocol.RemovalPreimage(protocol.RemovalProof{RequestID: id.New(), ActorUser: mod.user.ID,
				ActorDevice: mod.dev.ID, CommunityID: f.cid, GroupID: group, TargetSequence: 1, Expires: 20})
			if err != nil {
				t.Fatal(err)
			}
			body, err := cborx.Marshal([]any{preimage[len(removalDomainPrefix):], ed25519.Sign(mod.key, preimage)})
			if err != nil {
				t.Fatal(err)
			}
			unrecorded := f.nothingRecorded(t, group)
			clk.steps = slices.Clone(steps)
			got := doCBORAuth(f.h, http.MethodPost, removalPath(group), body, mod.token)
			if len(clk.steps) != 0 {
				t.Fatalf("%v: %d clock readings were not used", steps, len(clk.steps))
			}
			f.refused(t, "a removal at a clock of 0", got, http.StatusServiceUnavailable, "E_UNAVAILABLE", "server clock is invalid", group, 1)
			unrecorded(t)
		}
	})
}

// identityRSignature signs message with key and R = the identity point (nonce 0): S = SHA-512(R || A || message) * a.
func identityRSignature(key ed25519.PrivateKey, message []byte) []byte {
	r := append([]byte{1}, make([]byte, 31)...)
	k := sha512.Sum512(slices.Concat(r, key.Public().(ed25519.PublicKey), message))
	return slices.Concat(r, scalarBytes(new(big.Int).Mul(littleEndian(k[:]), secretScalar(key))))
}

// identityKeySignature is a signature of any message under the identity point as the public key: [S]B = R, for which
// key's own pair serves.
func identityKeySignature(key ed25519.PrivateKey, _ []byte) []byte {
	return slices.Concat(key.Public().(ed25519.PublicKey), scalarBytes(secretScalar(key)))
}

func secretScalar(key ed25519.PrivateKey) *big.Int {
	secret := sha512.Sum512(key.Seed())
	secret[0] &= 248
	secret[31] = secret[31]&63 | 64
	return littleEndian(secret[:32])
}

func littleEndian(b []byte) *big.Int {
	be := slices.Clone(b)
	slices.Reverse(be)
	return new(big.Int).SetBytes(be)
}

// scalarBytes is n modulo the order of the base point, as a signature's S.
func scalarBytes(n *big.Int) []byte {
	order, _ := new(big.Int).SetString("7237005577332262213973186563042994240857116359379907606001950938285454250989", 10)
	le := new(big.Int).Mod(n, order).FillBytes(make([]byte, 32))
	slices.Reverse(le)
	return le
}
