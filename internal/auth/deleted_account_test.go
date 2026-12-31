package auth_test

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"net/http/httptest"
	"strconv"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// A device that proves its key hears that its account was deleted. Nobody else hears it, and a device that was removed
// before the deletion does not either.

const (
	saysDeleted  = "401 E_ACCOUNT_DELETED"
	saysRefused  = "401 E_UNAUTHENTICATED"
	saysDisabled = "403 E_FORBIDDEN"
)

// onDeletion is a store with a clock, and the sessions over both.
type onDeletion struct {
	*auth.Sessions
	repo store.Repository
	clk  *clock.Fake
}

func eachDeletion(t *testing.T, run func(t *testing.T, d onDeletion)) {
	eachRaceEngine(t, func(t *testing.T, e raceEngine) {
		clk := clock.NewFake(time.Date(2026, 12, 28, 12, 0, 0, 0, time.UTC))
		s := auth.NewSessions(e.repo, clk, config.Default().Auth.Session, id.New(), 7)
		s.DeviceLists, s.Assertions = newStaticLister(), newFakeAssertions()
		run(t, onDeletion{s, e.repo, clk})
	})
}

func (d onDeletion) deletes(t *testing.T, user id.ID) {
	t.Helper()
	if _, err := ops.DeleteAccount(t.Context(), d.repo, user, d.clk.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
}

// says is the refusal's status and code, and its body on the wire.
func says(t *testing.T, err error) (string, string) {
	t.Helper()
	e := refusal(t, err)
	w := httptest.NewRecorder()
	server.WriteError(w, err)
	if e.Code == server.CodeAccountDeleted && e.Detail != "" {
		t.Errorf("the answer has a detail: %q", e.Detail)
	}
	return strconv.Itoa(w.Code) + " " + string(e.Code), w.Body.String()
}

func (d onDeletion) hears(t *testing.T, device id.ID, key ed25519.PrivateKey, want string) {
	t.Helper()
	for _, p := range []auth.Purpose{auth.PurposeSession, auth.PurposeRenew, auth.PurposeProvisional} {
		_, err := establishOnce(t, d.Sessions, device, key, p)
		if got, _ := says(t, err); got != want {
			t.Errorf("purpose %d: %s, want %s", p, got, want)
		}
	}
}

func TestADeviceOfADeletedAccountIsToldSo(t *testing.T) {
	eachDeletion(t, func(t *testing.T, d onDeletion) {
		user, device, key := seedDevice(t, d.repo)
		d.deletes(t, user)
		d.hears(t, device, key, saysDeleted)
		d.clk.Advance(90 * 24 * time.Hour)
		d.hears(t, device, key, saysDeleted)

		// A server up to 0.6.0 left the devices of a deleted account as they were. The pass that finishes such a deletion
		// revokes them later.
		user, device, key = seedDevice(t, d.repo)
		if err := d.repo.TombstoneUser(t.Context(), user, d.clk.Now().Unix()); err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		d.hears(t, device, key, saysDeleted)
		d.clk.Advance(time.Hour)
		d.deletes(t, user)
		d.hears(t, device, key, saysDeleted)
	})
}

func TestADeviceRemovedBeforeTheDeletionIsNotTold(t *testing.T) {
	eachDeletion(t, func(t *testing.T, d onDeletion) {
		user, device, key := seedDevice(t, d.repo)
		if err := d.RevokeDevice(t.Context(), device); err != nil {
			t.Fatalf("RevokeDevice: %v", err)
		}
		d.clk.Advance(time.Second)
		d.deletes(t, user)
		d.hears(t, device, key, saysRefused)
	})
}

func TestADisabledAccountIsNotCalledDeleted(t *testing.T) {
	eachDeletion(t, func(t *testing.T, d onDeletion) {
		user, device, key := seedDevice(t, d.repo)
		if err := d.RevokeUser(t.Context(), user); err != nil {
			t.Fatalf("RevokeUser: %v", err)
		}
		d.hears(t, device, key, saysDisabled)
		// Disabled first and then deleted is deleted.
		d.clk.Advance(time.Hour)
		d.deletes(t, user)
		d.hears(t, device, key, saysDeleted)
	})
}

// A Bot's runtime knows the refusals it has always had, and has nobody to tell.
func TestADeletedBotHearsWhatItAlwaysDid(t *testing.T) {
	eachDeletion(t, func(t *testing.T, d onDeletion) {
		now := d.clk.Now().Unix()
		pub, key, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			t.Fatal(err)
		}
		bot := store.UserRow{ID: id.New(), Username: "bot" + id.New().String()[:8], Kind: 1,
			UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: now}
		device := store.DeviceRow{ID: id.New(), UserID: bot.ID, DSKPub: pub, CredentialBlob: []byte{1}, LastSeen: now, Created: now}
		if err := errors.Join(d.repo.CreateUser(t.Context(), bot), d.repo.CreateDevice(t.Context(), device),
			d.repo.RevokeDevice(t.Context(), device.ID, now), d.repo.TombstoneUser(t.Context(), bot.ID, now)); err != nil {
			t.Fatalf("seed: %v", err)
		}
		d.hears(t, device.ID, key, saysRefused)
	})
}

// Somebody who has a device id and not its key must not learn that it was revoked, or that its account is deleted, or
// that there is such a device at all.
func TestADeletedAccountIsNoOracle(t *testing.T) {
	eachDeletion(t, func(t *testing.T, d onDeletion) {
		gone, deleted, deletedKey := seedDevice(t, d.repo)
		d.deletes(t, gone)
		_, removed, _ := seedDevice(t, d.repo)
		if err := d.RevokeDevice(t.Context(), removed); err != nil {
			t.Fatalf("RevokeDevice: %v", err)
		}
		_, live, _ := seedDevice(t, d.repo)
		reg, stranger := newRegistration(t)
		devices := map[string]id.ID{"a deleted account's": deleted, "a removed": removed, "a live": live}

		for _, p := range []auth.Purpose{auth.PurposeSession, auth.PurposeRenew, auth.PurposeProvisional} {
			_, err := establishOnce(t, d.Sessions, id.New(), stranger, p)
			unknown, body := says(t, err)
			if unknown != saysRefused {
				t.Fatalf("an unknown device hears %s", unknown)
			}
			for name, device := range devices {
				_, err := establishOnce(t, d.Sessions, device, stranger, p)
				if got, raw := says(t, err); got != unknown || raw != body {
					t.Errorf("purpose %d: %s device hears %s %q, an unknown one %s %q", p, name, got, raw, unknown, body)
				}
			}
		}
		// The same with a login that nobody was given.
		ask := func(device id.ID) string {
			own := reg
			own.DeviceID = device
			_, err := registerWith(t, d.Sessions, own, stranger, "nobody's")
			_, body := says(t, err)
			return body
		}
		body := ask(id.New())
		for name, device := range devices {
			if got := ask(device); got != body {
				t.Errorf("with a login: %s device hears %q, an unknown one %q", name, got, body)
			}
		}

		// Nor does a proof that was seen before, or one made for something else, count for one.
		nonce, _, err := d.Challenge(t.Context(), deleted)
		if err != nil {
			t.Fatalf("Challenge: %v", err)
		}
		req := signed(t, d.Sessions, deleted, nonce, auth.PurposeSession, deletedKey)
		if _, err := d.Establish(context.Background(), req); refusal(t, err).Code != server.CodeAccountDeleted {
			t.Fatalf("the device itself: %v", err)
		}
		if _, err := d.Establish(context.Background(), req); refusal(t, err).Code != server.CodeUnauthenticated {
			t.Errorf("the same proof again: %v", err)
		}
		if nonce, _, err = d.Challenge(t.Context(), deleted); err != nil {
			t.Fatalf("Challenge: %v", err)
		}
		req = signed(t, d.Sessions, deleted, nonce, auth.PurposeSession, deletedKey)
		req.Purpose = auth.PurposeRenew
		if _, err := d.Renew(context.Background(), req); refusal(t, err).Code != server.CodeUnauthenticated {
			t.Errorf("a proof for another purpose: %v", err)
		}
	})
}
