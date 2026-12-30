package api_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/store"
)

const listFull = "the device list history is full: devices can only be revoked"

// listBench is one user with n devices who publishes lists through the route.
type listBench struct {
	listedUser
	h    http.Handler
	deps api.Deps
	last []byte
	next uint64
}

func newListBench(t *testing.T, repo store.Repository, n int) *listBench {
	t.Helper()
	h, deps := listAPIOver(t, repo, nil)
	return &listBench{listedUser: seedListedUser(t, deps, 0x5a, n), h: h, deps: deps, next: 1}
}

func (b *listBench) all() []apiListEntry {
	out := make([]apiListEntry, len(b.Devs))
	for i := range b.Devs {
		out[i] = entryOf(b.listedUser, i, nil)
	}
	return out
}

// put publishes the next version; an accepted one becomes the parent of the one after it.
func (b *listBench) put(t *testing.T, entries []apiListEntry) *httptest.ResponseRecorder {
	t.Helper()
	body, blob := signedListPut(t, b.SSK, b.User.ID, b.next, b.last, entries)
	rec := cborCall(t, b.h, http.MethodPut, "/v1/users/"+b.User.ID.String()+"/device-list", b.Tokens[0], body)
	if rec.Code == http.StatusNoContent {
		b.last, b.next = blob, b.next+1
	}
	return rec
}

// fill stores versions of size bytes straight into the store and then entries as the newest version,
// past the route and its limits.
func (b *listBench) fill(t *testing.T, versions uint64, size int, entries []apiListEntry) {
	t.Helper()
	store1 := func(v uint64, blob []byte) {
		t.Helper()
		if err := b.deps.Repo.PutDeviceList(context.Background(), store.DeviceListRow{UserID: b.User.ID, Version: v, Blob: blob,
			SSKSignature: make([]byte, 64), PrevHash: make([]byte, sha256.Size), Created: 1}); err != nil {
			t.Fatalf("PutDeviceList v%d: %v", v, err)
		}
	}
	for ; b.next < versions; b.next++ {
		store1(b.next, bytes.Repeat([]byte{1}, size))
	}
	_, b.last = signedListPut(t, b.SSK, b.User.ID, b.next, nil, entries)
	store1(b.next, b.last)
	b.next++
}

func onListEngines(t *testing.T, n int, run func(t *testing.T, b *listBench)) {
	t.Helper()
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) { run(t, newListBench(t, repo, n)) })
	}
}

func wantListStored(t *testing.T, rec *httptest.ResponseRecorder) {
	t.Helper()
	if rec.Code != http.StatusNoContent {
		t.Fatalf("PUT = %d %x, want 204", rec.Code, rec.Body.Bytes())
	}
}

func TestADeviceListNamesADeviceOnceAndUnderItsTier(t *testing.T) {
	onListEngines(t, 2, func(t *testing.T, b *listBench) {
		at := uint64(5)
		twice := append(b.all(), entryOf(b.listedUser, 1, &at))
		wantListRefusal(t, b.put(t, twice), http.StatusBadRequest, "E_INVALID_REQUEST", "a device list names each device once")
		otherTier := b.all()
		otherTier[1].Tier = 1
		wantListRefusal(t, b.put(t, otherTier), http.StatusBadRequest, "E_INVALID_REQUEST",
			"a device list gives a device another tier than it registered with")
		// A device that has not enrolled yet is listed as the list says.
		ahead := append(b.all(), apiListEntry{DeviceID: bytes.Repeat([]byte{7}, 16), DSKPub: bytes.Repeat([]byte{7}, 32), Tier: 1, AddedAt: 1})
		wantListStored(t, b.put(t, ahead))
	})
}

// A stored list with another tier can still have its devices revoked, one at a time.
func TestAListThatOnlyRevokesIsStoredWhateverTheTier(t *testing.T) {
	onListEngines(t, 3, func(t *testing.T, b *listBench) {
		entries := b.all()
		entries[1].Tier = 1
		b.fill(t, 1, 0, entries)
		at := uint64(5)
		entries[2].RevokedAt = &at
		wantListStored(t, b.put(t, entries))
		same := b.put(t, entries)
		wantListRefusal(t, same, http.StatusBadRequest, "E_INVALID_REQUEST", "a device list gives a device another tier than it registered with")
	})
}

// The history ends with room for one list per live device, so every device can be revoked and the
// whole stays under what a client reads.
func TestADeviceListHistoryKeepsRoomToRevoke(t *testing.T) {
	for _, c := range []struct {
		name     string
		versions uint64
		size     int
	}{
		{"versions", 997, 1},
		{"bytes", 4, (3 << 20) / 3},
	} {
		t.Run(c.name, func(t *testing.T) {
			onListEngines(t, 2, func(t *testing.T, b *listBench) {
				entries := b.all()
				b.fill(t, c.versions, c.size, entries)
				if c.name == "versions" {
					wantListStored(t, b.put(t, entries)) // version 998 leaves two, for two live devices
				}
				wantListRefusal(t, b.put(t, entries), http.StatusBadRequest, "E_INVALID_REQUEST", listFull)
				at := uint64(5)
				entries[1].RevokedAt = &at
				wantListStored(t, b.put(t, entries))
				entries[1].RevokedAt = nil
				wantListRefusal(t, b.put(t, entries), http.StatusBadRequest, "E_INVALID_REQUEST", listFull)
				entries[1].RevokedAt = &at
				entries[0].RevokedAt = &at
				wantListStored(t, b.put(t, entries))
				if c.name == "versions" && b.next-1 != 1_000 {
					t.Fatalf("the last version is %d, want 1000", b.next-1)
				}
			})
		})
	}
}
