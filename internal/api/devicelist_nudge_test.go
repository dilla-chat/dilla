package api_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"net/http"
	"net/http/httptest"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/gateway/sockettest"
	"github.com/dilla-chat/dilla/internal/id"
)

// lateGateway lets the API be built before the gateway that needs its sessions.
type lateGateway struct{ api.AccountChangedGateway }

// protocol/02, op 13 kind 1: an accepted device-list publish tells the user's other connected
// devices the stored version; the publishing device hears nothing, and a refused publish tells
// nobody.
func TestAPublishedDeviceListNudgesTheUsersOtherDevices(t *testing.T) {
	late := &lateGateway{}
	rt := wasiCore(t)
	h, deps := newTestAPIWithRepository(t, newAPIRepo(t), func(d *api.Deps) {
		d.DeviceLists = ds.NewDeviceLists(d.Repo, rt)
		d.AccountChanged = late
	})
	gw := gateway.New(gateway.Options{
		Store: deps.Repo, Auth: deps.Sessions, Clock: deps.Clock, Log: deps.Log,
		WireVersions: []uint64{auth.WireVersion}, E2EEVersions: []uint64{1}, MediaVersions: []uint64{1},
		FramesPerSecond: 1 << 20, FrameBurst: 1 << 20,
	})
	late.AccountChangedGateway = gw
	srv := httptest.NewServer(gw.Handler())
	t.Cleanup(srv.Close)
	t.Cleanup(func() { _ = gw.Shutdown(context.Background()) })

	lu := seedListedUser(t, deps, 0x5a, 3)
	path := "/v1/users/" + lu.User.ID.String() + "/device-list"
	entries := []apiListEntry{entryOf(lu, 0, nil), entryOf(lu, 1, nil), entryOf(lu, 2, nil)}
	a, b, c := sockettest.Dial(t, srv.URL, lu.Tokens[0]), sockettest.Dial(t, srv.URL, lu.Tokens[1]),
		sockettest.Dial(t, srv.URL, lu.Tokens[2])
	// A connection's frames are ordered, so once the marker has arrived everything sent before it has too.
	nudges := func(client *sockettest.Client, device id.ID) [][]uint64 {
		t.Helper()
		gw.DeliverDevice(device, gateway.Frame{Op: gateway.OpTyping, Payload: []byte{0x80}})
		if !waitFor(5*time.Second, func() bool { return len(client.Pushed(gateway.OpTyping)) > 0 }) {
			t.Fatal("the marker never arrived")
		}
		var out [][]uint64
		for _, raw := range client.Pushed(gateway.OpAccountChanged) {
			var p []uint64
			if err := cborx.Unmarshal(raw, &p); err != nil {
				t.Fatalf("payload %x: %v", raw, err)
			}
			out = append(out, p)
		}
		return out
	}
	put := func(body []any, want int) {
		t.Helper()
		if rec := cborCall(t, h, http.MethodPut, path, lu.Tokens[1], body); rec.Code != want {
			t.Fatalf("PUT = %d %x, want %d", rec.Code, rec.Body.Bytes(), want)
		}
	}

	body1, blob1 := signedListPut(t, lu.SSK, lu.User.ID, 1, nil, entries)
	forged, _ := signedListPut(t, ed25519.NewKeyFromSeed(bytes.Repeat([]byte{0x77}, 32)), lu.User.ID, 1, nil, entries)
	stale, _ := signedListPut(t, lu.SSK, lu.User.ID, 2, blob1, entries)
	put(forged, http.StatusBadRequest)
	put(stale, http.StatusConflict)
	put(body1, http.StatusNoContent)
	put(body1, http.StatusConflict)

	want := []uint64{1, 1}
	for i, client := range []*sockettest.Client{a, c} {
		got := nudges(client, lu.Devs[2*i].ID)
		if len(got) != 1 || !slices.Equal(got[0], want) {
			t.Fatalf("other device %d got op 13 %v, want exactly [%v]", i, got, want)
		}
	}
	if got := nudges(b, lu.Devs[1].ID); len(got) != 0 {
		t.Fatalf("the publishing device got op 13 %v, want nothing", got)
	}
}
