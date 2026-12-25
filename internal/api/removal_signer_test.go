package api_test

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha512"
	"log/slog"
	"math/big"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// What every member's client checks of an accepted removal's signer (core/dilla-core/src/client/removals.rs
// verify_entry_with_list). A client that refuses one entry reads that channel no more, so the instance accepts none
// that they would refuse.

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
				got := f.remove(t, mod, group, 1)
				if c.taken {
					f.removed(t, "the removal", got, group, 1)
					if n := f.feedLength(t, group); n != 1 {
						t.Fatalf("the feed holds %d entries, want 1", n)
					}
					return
				}
				f.refused(t, "the removal", got, http.StatusBadRequest, codeInvalidRequest, detailSignerTime, group, 1)
				if n := f.feedLength(t, group); n != 0 {
					t.Fatalf("the feed holds %d entries after a refusal, want 0", n)
				}
				if logs.Len() != 0 {
					t.Fatalf("the refusal logged %q, want nothing", logs)
				}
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
		f.refused(t, "a removal by an account with no list", f.remove(t, mod, group, 1),
			http.StatusBadRequest, codeInvalidRequest, detailSignerTime, group, 1)
		if n := f.feedLength(t, group); n != 0 {
			t.Fatalf("the feed holds %d entries after a refusal, want 0", n)
		}
	})
}

// Clients verify strictly (ed25519-dalek verify_strict): a signature whose R has small order passes Go's ed25519.Verify
// and is refused by every member. Whoever holds the device key can make one.
func TestARemovalSignatureMembersRefuseIsRefused(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newRemovalFixture(t, repo)
		_, group := f.textChannel(t, "general")
		preimage, err := protocol.RemovalPreimage(protocol.RemovalProof{RequestID: id.New(), ActorUser: f.owner.user.ID,
			ActorDevice: f.owner.dev.ID, CommunityID: f.cid, GroupID: group, TargetSequence: 1,
			Expires: uint64(f.deps.Clock.Now().Unix() + 20)})
		if err != nil {
			t.Fatal(err)
		}
		signature := identityRSignature(f.owner.key, preimage)
		if !ed25519.Verify(f.owner.dev.DSKPub, preimage, signature) {
			t.Fatal("the crafted signature does not pass ed25519.Verify, so this test shows nothing")
		}
		body, err := cborx.Marshal([]any{preimage[len(removalDomainPrefix):], signature})
		if err != nil {
			t.Fatal(err)
		}
		f.refused(t, "a removal whose signature has a small-order R", doCBORAuth(f.h, http.MethodPost, removalPath(group), body, f.owner.token),
			http.StatusUnauthorized, "E_UNAUTHENTICATED", "invalid removal signature", group, 1)
		if n := f.feedLength(t, group); n != 0 {
			t.Fatalf("the feed holds %d entries after a refusal, want 0", n)
		}
	})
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
		f.removed(t, "the removal once the store is back", f.remove(t, f.owner, group, 1), group, 1)
	})
}

// identityRSignature signs message with key and R = the identity point (nonce 0): S = SHA-512(R || A || message) * a.
func identityRSignature(key ed25519.PrivateKey, message []byte) []byte {
	number := func(le []byte) *big.Int {
		be := slices.Clone(le)
		slices.Reverse(be)
		return new(big.Int).SetBytes(be)
	}
	secret := sha512.Sum512(key.Seed())
	secret[0] &= 248
	secret[31] = secret[31]&63 | 64
	r := make([]byte, 32)
	r[0] = 1
	k := sha512.Sum512(slices.Concat(r, key.Public().(ed25519.PublicKey), message))
	order, _ := new(big.Int).SetString("7237005577332262213973186563042994240857116359379907606001950938285454250989", 10)
	s := new(big.Int).Mul(number(k[:]), number(secret[:32]))
	le := s.Mod(s, order).FillBytes(make([]byte, 32))
	slices.Reverse(le)
	return slices.Concat(r, le)
}
