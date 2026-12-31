package ds_test

// How long a KeyPackage must have left (store.KeyPackageTakeable, store.KeyPackageStocked).

import (
	"bytes"
	"context"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// lasting is one more package of the device s is of, with left until its lifetime ends.
func (h *dsHarness) lasting(s dstest.KeyPackageSpec, left time.Duration, lastResort bool) []byte {
	s.InitKey, s.EncryptionKey = dstest.NewHPKEKey(), dstest.NewHPKEKey()
	s.NotAfter, s.LastResort = h.clk.Now().Add(left), lastResort
	return s.Bytes()
}

func TestAPublishedKeyPackageHasAWeekLeft(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		session := h.sessionOf(t, s.Device)
		short, long := 7*day-time.Minute, 7*day+time.Minute
		if _, err := h.ds.PublishKeyPackages(ctx, session, [][]byte{h.lasting(s, short, false)}, nil); !hasRule(err, "key_package") {
			t.Errorf("an ordinary one with less = %v, want E_COMMIT_INVALID/key_package", err)
		}
		if _, err := h.ds.PublishKeyPackages(ctx, session, nil, h.lasting(s, short, true)); !hasRule(err, "key_package") {
			t.Errorf("a last-resort one with less = %v, want E_COMMIT_INVALID/key_package", err)
		}
		if n, err := h.ds.PublishKeyPackages(ctx, session, [][]byte{h.lasting(s, long, false)}, h.lasting(s, long, true)); err != nil || n != 2 {
			t.Errorf("with more = (%d, %v), want both stored", n, err)
		}
	})
}

// A device tops up when the count it is told falls below the threshold (every app from alpha.42), so a
// stock that has grown old is told as gone while it can still be taken, and the full set the device
// then publishes finds room.
func TestADeviceWhoseStockHasGrownOldRefillsIt(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		session := h.sessionOf(t, s.Device)
		stock := func(left time.Duration) (packages [][]byte) {
			for range ds.DefaultPolicy().MaxKeyPackagesPerDevice {
				packages = append(packages, h.lasting(s, left, false))
			}
			return packages
		}
		count := func(ordinary uint64, lastResort bool) {
			t.Helper()
			if n, last, err := h.ds.KeyPackageCount(ctx, session); err != nil || n != ordinary || last != lastResort {
				t.Fatalf("the device is told (%d, %v, %v), want (%d, %v)", n, last, err, ordinary, lastResort)
			}
		}
		full := uint64(ds.DefaultPolicy().MaxKeyPackagesPerDevice)
		if _, err := h.ds.PublishKeyPackages(ctx, session, stock(30*day), h.lasting(s, 30*day, true)); err != nil {
			t.Fatalf("the first set: %v", err)
		}
		count(full, true)
		h.clk.Advance(24 * day)
		count(0, false)
		if _, err := h.ds.TakeKeyPackage(ctx, session, s.Device); err != nil {
			t.Fatalf("an old package can still be taken: %v", err)
		}
		if _, err := h.ds.PublishKeyPackages(ctx, session, stock(30*day), h.lasting(s, 30*day, true)); err != nil {
			t.Fatalf("the set that replaces it: %v", err)
		}
		count(full, true)
	})
}

// A package about to end is passed over for the next one, last resort or not: an Add stays outstanding
// for up to a day.
func TestAKeyPackageAboutToEndIsNotTaken(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		h.putDirectoryPackage(t, s.Device, h.lasting(s, 24*time.Hour, false), 0, 24*time.Hour)
		h.putDirectoryPackage(t, s.Device, h.lasting(s, 24*time.Hour, true), 1, 24*time.Hour)
		if _, err := h.ds.TakeKeyPackage(ctx, h.sessionOf(t, s.Device), s.Device); err == nil {
			t.Error("a package with a day left was taken")
		}
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err == nil {
			t.Fatal("a package with a day left was proposed")
		}
		next := h.lasting(s, 26*time.Hour, false)
		h.putDirectoryPackage(t, s.Device, next, 0, 26*time.Hour)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
			t.Fatalf("ProposeAdd: %v", err)
		}
		if row := h.liveAddOf(t, reg.GroupID, s.Device); row == nil || !bytes.Equal(row.KeyPackage, next) {
			t.Fatal("the package with time left is not the one proposed")
		}
	})
}

// The one-minute sweep voids an Add that members can no longer commit, without waiting for a commit.
func TestTheSweepVoidsAnAddWhoseDeviceIsGone(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		var devices []id.ID
		for range 2 {
			s := dstest.NewKeyPackageSpec(h.clk.Now())
			h.enrolSpec(t, s)
			h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 30*day)
			if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
				t.Fatalf("ProposeAdd: %v", err)
			}
			devices = append(devices, s.Device)
		}
		if err := h.repo.RevokeDevice(ctx, devices[1], h.clk.Now().Unix()); err != nil {
			t.Fatalf("RevokeDevice: %v", err)
		}
		if _, err := ds.SweepProposalsForTest(h.ds, ctx); err != nil {
			t.Fatalf("the sweep: %v", err)
		}
		if h.liveAddOf(t, reg.GroupID, devices[0]) == nil {
			t.Error("the honest Add was voided")
		}
		if h.liveAddOf(t, reg.GroupID, devices[1]) != nil {
			t.Error("the revoked device's Add stands")
		}
	})
}

// managedBot makes the device s is of a Bot of a new community, and returns its session.
func (h *dsHarness) managedBot(t *testing.T, s dstest.KeyPackageSpec) (ds.Session, id.ID) {
	t.Helper()
	ctx, now := context.Background(), h.clk.Now().Unix()
	inst, err := h.wasm.Acquire(ctx)
	if err != nil {
		t.Fatalf("Acquire: %v", err)
	}
	info, err := inst.ValidateKeyPackage(ctx, s.Bytes())
	inst.Release()
	if err != nil {
		t.Fatalf("ValidateKeyPackage: %v", err)
	}
	runtime := store.BotRuntimeRow{ID: id.New(), TokenHash: bytes.Repeat([]byte{1}, 32), Created: now, Rotated: now}
	installation := store.BotInstallationRow{ID: id.New(), CommunityID: id.New(), RuntimeID: &runtime.ID,
		UserID: &s.User, DeviceID: &s.Device, State: store.BotInstallationJoining, Revision: 1, ApprovedBy: s.User,
		ApprovedAt: now, CredentialVerifiedAt: &now, Created: now, Updated: now}
	for _, err := range []error{
		h.repo.CreateUser(ctx, store.UserRow{ID: s.User, Username: "bot" + s.User.String()[:10], Display: "Bot", Kind: 1,
			UMKPub: s.Identity.UMKPub, SSKPub: s.Identity.SSKPub, SigUMKSSK: s.Identity.SigUMKSSK, Created: now}),
		h.repo.CreateDevice(ctx, store.DeviceRow{ID: s.Device, UserID: s.User, DSKPub: s.DSKPub(),
			CredentialBlob: info.Credential, VerifiedAt: &now, LastSeen: now, Created: now}),
		h.repo.CreateCommunity(ctx, store.CommunityRow{ID: installation.CommunityID, Owner: s.User, Name: "bot-stock",
			PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}),
		h.repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: installation.CommunityID, UserID: s.User, Joined: now}),
		h.repo.CreateBotRuntime(ctx, runtime),
		h.repo.CreateBotInstallation(ctx, installation),
	} {
		if err != nil {
			t.Fatal(err)
		}
	}
	session := auth.Session{UserID: s.User, DeviceID: s.Device, Scope: auth.ScopeEnrolled, WireVersion: 10}
	session.Bot = &auth.BotSessionBinding{InstallationID: installation.ID, CommunityID: installation.CommunityID,
		State: store.BotInstallationJoining}
	return session, installation.ID
}

// A Bot's old set is accepted and the Bot is not told of it. What the directory holds has an end all the
// same: twice the limit, so that a full set still fits beside a full one that has grown old.
func TestABotsOldSetsAreBounded(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		session, installation := h.managedBot(t, s)
		publish := func(left time.Duration) error {
			var packages []any
			for range ds.DefaultPolicy().MaxKeyPackagesPerDevice {
				packages = append(packages, h.lasting(s, left, false))
			}
			upload, err := cborx.Marshal([]any{packages, nil})
			if err != nil {
				t.Fatal(err)
			}
			_, _, err = h.ds.PublishBotKeyPackages(ctx, session, installation, id.New(), 1, upload)
			return err
		}
		full := int64(ds.DefaultPolicy().MaxKeyPackagesPerDevice)
		holds := func(want int64) {
			t.Helper()
			if n, err := h.repo.CountKeyPackages(ctx, s.Device, h.clk.Now().Unix()); err != nil || n != want {
				t.Fatalf("the directory holds (%d, %v), want %d", n, err, want)
			}
		}
		tooMany := func(left time.Duration) {
			t.Helper()
			var refusal *ds.Error
			if err := publish(left); !errors.As(err, &refusal) || refusal.Code != "E_TOO_LARGE" {
				t.Fatalf("one more set = %v, want E_TOO_LARGE", err)
			}
		}
		for range 2 {
			if err := publish(6 * day); err != nil {
				t.Fatalf("an old set: %v", err)
			}
		}
		inventory, err := h.ds.ManagedBotKeyPackageInventory(ctx, session, installation)
		if err != nil || inventory.OrdinaryActiveCount != 0 {
			t.Fatalf("the Bot is told of (%d, %v), want none", inventory.OrdinaryActiveCount, err)
		}
		for range 3 {
			tooMany(6 * day)
		}
		holds(2 * full)

		h.clk.Advance(6*day + time.Minute)
		if err := publish(6 * day); err != nil {
			t.Fatalf("an old set, once the others have ended: %v", err)
		}
		if err := publish(30 * day); err != nil {
			t.Fatalf("the full set that replaces it: %v", err)
		}
		holds(2 * full)
		tooMany(6 * day)
	})
}

// A host may start before it has set its clock. What looks not yet valid then is neither deleted nor withdrawn.
func TestAClockThatIsBehindCostsNoKeyPackage(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		waiting, next := dstest.NewKeyPackageSpec(h.clk.Now()), dstest.NewKeyPackageSpec(h.clk.Now())
		waiting.NotBefore, next.NotBefore = h.clk.Now().Add(-time.Hour), h.clk.Now().Add(-time.Hour)
		for _, s := range []dstest.KeyPackageSpec{waiting, next} {
			h.enrolSpec(t, s)
			h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 30*day)
		}
		h.putDirectoryPackage(t, next.Device, h.lasting(next, 30*day, true), 1, 30*day)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, waiting.Device, id.New()); err != nil {
			t.Fatalf("ProposeAdd: %v", err)
		}
		h.clk.Advance(-2 * day)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, next.Device, id.New()); err != nil || h.liveAddOf(t, reg.GroupID, next.Device) != nil {
			t.Errorf("got %v, want no Add with a package that is not valid yet", err)
		}
		if _, err := ds.SweepProposalsForTest(h.ds, ctx); err != nil {
			t.Fatalf("SweepProposals: %v", err)
		}
		if h.liveAddOf(t, reg.GroupID, waiting.Device) == nil {
			t.Error("the outstanding Add was withdrawn")
		}
		h.clk.Advance(2 * day)
		if n, lastResort := h.stock(t, next.Device); n != 1 || !lastResort {
			t.Errorf("the directory holds (%d, %v) afterwards, want (1, true)", n, lastResort)
		}
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, next.Device, id.New()); err != nil || h.liveAddOf(t, reg.GroupID, next.Device) == nil {
			t.Errorf("ProposeAdd with the clock set: %v, want the Add", err)
		}
	})
}
