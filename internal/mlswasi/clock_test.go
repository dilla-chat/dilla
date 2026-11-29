package mlswasi

import (
	"context"
	"regexp"
	"strconv"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/testkit/fixturetime"
)

// gap-33 §4.3: wazero calls the walltime closure on every clock_time_get, so a clock advanced
// after instantiation is seen by the guest without rebuilding the pool. That is what makes
// invariant 6's "KeyPackage lifetime not expired" clause testable at all.
//
// The clock starts at fixturetime.Anchor, a fixed instant inside the committed KeyPackage's
// lifetime, not at the wall clock: the package's lifetime is signed into it, and a wall-clock
// start fails this test on every date after the fixture expires.
func TestAnAdvancedWalltimeExpiresAKeyPackageWithoutRebuildingThePool(t *testing.T) {
	ctx := context.Background()
	now := fixturetime.Anchor()
	r, err := New(ctx, loadWasm(t), Options{
		PoolSize: 1,
		CacheDir: sharedCacheDir(t),
		Now:      func() time.Time { return now },
	})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	t.Cleanup(func() { _ = r.Close(context.Background()) })

	inst, err := r.Acquire(ctx)
	if err != nil {
		t.Fatalf("Acquire: %v", err)
	}
	defer inst.Release()

	kp := loadKeyPackageFixture(t)
	info, err := inst.ValidateKeyPackage(ctx, kp)
	if err != nil {
		t.Fatalf("ValidateKeyPackage at the fixture's own time: %v", err)
	}
	if len(info.KPRef) != 32 {
		t.Fatalf("KPRef = %d bytes, want 32", len(info.KPRef))
	}
	if len(info.SignatureKey) != 32 {
		t.Fatalf("SignatureKey = %d bytes, want the leaf's 32-byte Ed25519 key (ABI v4)", len(info.SignatureKey))
	}
	if len(info.Credential) == 0 || len(info.Credential) > 8192 {
		t.Fatalf("Credential = %d bytes, want 1..8192 bytes of the validated leaf identity", len(info.Credential))
	}

	// One second past not_after, on the same instance.
	now = time.Unix(int64(info.NotAfter)+1, 0)
	if _, err := inst.ValidateKeyPackage(ctx, kp); err == nil {
		t.Fatal("ValidateKeyPackage must refuse a KeyPackage whose lifetime has passed")
	}
}

// guestNow is the `now` OpenMLS reports in a lifetime refusal (LifetimeError(Expired { not_after,
// now }) or NotValidYet { not_before, now }): the guest's clock_time_get, in Unix seconds.
var guestNow = regexp.MustCompile(`\bnow: (\d+)\b`)

// With Options.Now unset the guest sees the host's real wall clock (WithSysWalltime), not wazero's
// default fake that starts near the Unix epoch. The committed KeyPackage is the probe, and the
// test holds on any date: inside the package's lifetime the guest accepts it, which no clock near
// the epoch would; outside it the guest's refusal names the time it saw, which must be the wall
// clock's. It used to require the acceptance alone, and so failed for good once the fixture
// expired.
func TestNowDefaultsToTheSystemWalltime(t *testing.T) {
	ctx := context.Background()
	r, err := New(ctx, loadWasm(t), Options{PoolSize: 1, CacheDir: sharedCacheDir(t)})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	t.Cleanup(func() { _ = r.Close(context.Background()) })

	inst, err := r.Acquire(ctx)
	if err != nil {
		t.Fatalf("Acquire: %v", err)
	}
	defer inst.Release()

	before := time.Now().Unix()
	info, err := inst.ValidateKeyPackage(ctx, loadKeyPackageFixture(t))
	after := time.Now().Unix()
	if err == nil {
		if uint64(before) >= info.NotAfter {
			t.Fatalf("the guest accepted a KeyPackage that expired at %d while the wall clock read %d: "+
				"with Options.Now unset it must see the real clock", info.NotAfter, before)
		}
		return
	}
	m := guestNow.FindStringSubmatch(err.Error())
	if m == nil {
		t.Fatalf("with Options.Now unset the guest refused the committed KeyPackage for a reason "+
			"other than its lifetime: %v", err)
	}
	seen, perr := strconv.ParseInt(m[1], 10, 64)
	if perr != nil {
		t.Fatalf("now in %q: %v", err, perr)
	}
	if seen < before-1 || seen > after+1 {
		t.Fatalf("with Options.Now unset the guest saw now = %d, want the wall clock (%d..%d): %v",
			seen, before, after, err)
	}
	t.Logf("the wall clock is outside the fixture's lifetime; the guest's refusal carries it: %v", err)
}
