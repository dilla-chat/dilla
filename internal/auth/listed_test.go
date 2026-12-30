package auth_test

import (
	"bytes"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/id"
)

// A device is judged by the first entry of its id, the one every client reads: not revoked, and under
// the device's key and tier.
func TestListedForClientsReadsTheFirstEntryOfADevice(t *testing.T) {
	device, key, other := id.New(), bytes.Repeat([]byte{1}, 32), bytes.Repeat([]byte{2}, 32)
	own := auth.ListedDevice{DeviceID: device, DSKPub: key, Tier: 1}
	revoked := own
	revoked.Revoked = true
	native := own
	native.Tier = 0
	for _, c := range []struct {
		name    string
		entries []auth.ListedDevice
		want    bool
	}{
		{"named", []auth.ListedDevice{entry(id.New(), other), own}, true},
		{"named again under another key", []auth.ListedDevice{own, {DeviceID: device, DSKPub: other, Tier: 1}}, true},
		{"no entries", nil, false},
		{"another device under the key", []auth.ListedDevice{{DeviceID: id.New(), DSKPub: key, Tier: 1}}, false},
		{"another key", []auth.ListedDevice{{DeviceID: device, DSKPub: other, Tier: 1}}, false},
		{"another key first", []auth.ListedDevice{{DeviceID: device, DSKPub: other, Tier: 1}, own}, false},
		{"revoked", []auth.ListedDevice{revoked}, false},
		{"revoked first", []auth.ListedDevice{revoked, own}, false},
		{"another tier", []auth.ListedDevice{native}, false},
		{"another tier first", []auth.ListedDevice{native, own}, false},
	} {
		if got := auth.ListedForClients(c.entries, device, key, 1); got != c.want {
			t.Errorf("%s: %v, want %v", c.name, got, c.want)
		}
	}
}

// A device that its user's list gives another tier gets no enrolled session, and it is never revoked for
// it, however old it is: a list that is put right makes it whole again.
func TestADeviceListedUnderAnotherTierIsRefusedAndNotRevoked(t *testing.T) {
	s, repo, clk := newSessions(t)
	a := newFakeAssertions()
	s.Assertions = a
	user, device, priv := seedDevice(t, repo)
	lister := listerOf(t, s)
	otherTier := browserEntry(device, pubOf(priv)) // the row's tier is native
	lister.list(user, otherTier)
	tok, err := establishOnce(t, s, device, priv, auth.PurposeSession)
	if err != nil || tok.Scope != auth.ScopePending {
		t.Fatalf("scope %d, err %v; want pending", tok.Scope, err)
	}
	clk.Advance(25 * time.Hour)
	if _, err := s.Resolve(t.Context(), tok.Token); err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	for _, p := range []auth.Purpose{auth.PurposeSession, auth.PurposeProvisional} {
		if _, err := establishOnce(t, s, device, priv, p); err != nil {
			t.Fatalf("purpose %d: %v", p, err)
		}
	}
	// Another device's registration sweeps the user's rows.
	reg, regPriv := newRegistration(t)
	if _, err := registerWith(t, s, reg, regPriv, a.issue(user)); err != nil {
		t.Fatalf("registration: %v", err)
	}
	wantLive(t, repo, "the device", device, true)
	lister.list(user, entry(device, pubOf(priv)))
	if tok, err = establishOnce(t, s, device, priv, auth.PurposeSession); err != nil || tok.Scope != auth.ScopeEnrolled {
		t.Fatalf("once the list is right: scope %d, err %v; want enrolled", tok.Scope, err)
	}
}
