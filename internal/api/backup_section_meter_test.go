package api_test

// backup_section_meter_test.go pins controller ruling R11 (Part C wave 2, T7b): the account sections
// (backup kinds 4 to 7) spend a per-device daily budget of their own,
// blobs.section_bytes_per_device_per_day, not the state object's StateMeter. Every device's sync loop
// uploads its dirty sections on a fixed tick, compare-and-swap retries included; on the shared
// meter a busy loop could spend the budget the device's kind-1 state PUT needs, and that PUT is
// where revoking another device starts.

import (
	"net/http"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
)

// A device that has spent its whole section budget still PUTs its state object: the two budgets
// are separate, even with the state budget narrowed to the same 1000 bytes.
func TestExhaustingTheSectionBudgetDoesNotBlockTheStatePut(t *testing.T) {
	h, d := newTestAPIFull(t, func(c *config.Config) {
		c.Limits.Rate.ReadBurst, c.Limits.Rate.WriteBurst = 1000, 1000
		c.Blobs.SectionBytesPerDevicePerDay = 1000
	}, func(d *api.Deps) { d.StateMeter = api.NewStateMeter(d.Clock, 1000) })
	s := backupSessions(t, d)
	section := sealedObject(t, 700, 0xd1)
	wantVersioned(t, "a section within the budget", putFirst(t, h, "4", s.enrolled, section), http.StatusCreated, section, 1)
	wantRefusal(t, "a section past the budget", putFirst(t, h, "5", s.enrolled, sealedObject(t, 700, 0xd2)),
		http.StatusTooManyRequests, "E_RATE_LIMITED")
	state := sealedObject(t, 700, 0xd3)
	wantStored(t, "the same device's state PUT", putObject(t, h, "1", s.enrolled, state), http.StatusCreated, state)
}

// A section PUT past the budget is 429 E_RATE_LIMITED with Retry-After and retry_after_ms, refused
// before the body is read; waiting retry_after_ms is enough, and another device of the same user
// keeps its own budget meanwhile.
func TestASectionPastItsBudgetIsRateLimitedUntilRetryAfter(t *testing.T) {
	h, d, _ := newSyncAPI(t, func(c *config.Config) { c.Blobs.SectionBytesPerDevicePerDay = 1000 })
	s := backupSessions(t, d)
	_, tokB := sameUserDevice(t, d, s.user)
	first := sealedObject(t, 700, 0xe1)
	wantVersioned(t, "a section within the budget", putFirst(t, h, "6", s.enrolled, first), http.StatusCreated, first, 1)
	over := sealedObject(t, 700, 0xe2)
	rec := putOver(t, h, "6", s.enrolled, over, 1)
	wantRefusal(t, "a section past the budget", rec, http.StatusTooManyRequests, "E_RATE_LIMITED")
	if rec.Header().Get("Retry-After") == "" {
		t.Fatal("the refusal carries no Retry-After")
	}
	wait := retryAfterOf(t, rec.Body.Bytes())
	if wait == 0 {
		t.Fatal("the refusal's retry_after_ms is 0")
	}
	other := sealedObject(t, 700, 0xe3)
	wantVersioned(t, "another device's section", putFirst(t, h, "7", tokB, other), http.StatusCreated, other, 1)
	d.Clock.(*clock.Fake).Advance(time.Duration(wait) * time.Millisecond)
	wantVersioned(t, "the section after retry_after_ms", putOver(t, h, "6", s.enrolled, over, 1), http.StatusOK, over, 2)
}

// The state budget is unchanged: it is StateBytesPerDevicePerDay (64 MiB) by default, and sections
// spend none of it, so a device that uploaded sections still has every byte of it for state PUTs
// (three 322-byte state bodies fit a 1000-byte state budget, the fourth does not, exactly as with
// no section traffic).
func TestTheStateBudgetIsUnchangedBySectionTraffic(t *testing.T) {
	if api.StateBytesPerDevicePerDay != 64<<20 {
		t.Fatalf("StateBytesPerDevicePerDay = %d, want 64 MiB", api.StateBytesPerDevicePerDay)
	}
	h, d := newTestAPIFull(t, func(c *config.Config) {
		c.Limits.Rate.ReadBurst, c.Limits.Rate.WriteBurst = 1000, 1000
	}, func(d *api.Deps) { d.StateMeter = api.NewStateMeter(d.Clock, 1000) })
	s := backupSessions(t, d)
	for i, kind := range []string{"4", "5", "6", "7"} {
		section := sealedObject(t, 700, byte(0xf0+i))
		wantVersioned(t, "section "+kind, putFirst(t, h, kind, s.enrolled, section), http.StatusCreated, section, 1)
	}
	for i := 0; i < 3; i++ {
		state := sealedObject(t, 300, byte(0xf8+i))
		if rec := putObject(t, h, "1", s.enrolled, state); rec.Code != http.StatusOK && rec.Code != http.StatusCreated {
			t.Fatalf("state PUT %d after the sections = %d %x", i+1, rec.Code, rec.Body.Bytes())
		}
	}
	wantRefusal(t, "the fourth state PUT", putObject(t, h, "1", s.enrolled, sealedObject(t, 300, 0xfb)),
		http.StatusTooManyRequests, "E_RATE_LIMITED")
}
