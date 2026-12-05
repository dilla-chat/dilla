package api

import (
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
)

// Final review Minor 10: a section budget of zero or less (a Config built by hand, which Validate
// never saw) never leaves the account sections unmetered: the meter takes the default budget.
func TestAZeroSectionBudgetMetersAtTheDefault(t *testing.T) {
	want := float64(config.Default().Blobs.SectionBytesPerDevicePerDay)
	for _, budget := range []int64{0, -1} {
		m := NewSectionMeter(clock.NewFake(time.Unix(1_790_000_000, 0).UTC()), budget)
		if m.perDay != want {
			t.Fatalf("budget %d: the meter's daily budget is %v, want the default %v", budget, m.perDay, want)
		}
		device := id.New()
		if _, err := m.begin(device, int64(want)); err != nil {
			t.Fatalf("budget %d: the whole default budget is refused: %v", budget, err)
		}
		if _, err := m.begin(device, 1<<20); err == nil {
			t.Fatalf("budget %d: a section past the default budget is let through: unmetered", budget)
		}
	}
}
