package ds_test

import (
	"context"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/ds"
)

// The count holds no guest while it reads the store: whoever needs one meanwhile gets it, however slow the store is.
func TestTheCountOfLeavesHoldsNoGuestWhileItReads(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		reg, _ := h.mustRegister(t)
		if err := ds.EvictStateForTest(h.ds, context.Background(), reg.GroupID); err != nil {
			t.Fatal(err)
		}
		reads := 0
		hook := func() {
			if reads++; reads > 20 {
				return
			}
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			defer cancel()
			for range h.wasm.PoolSize() {
				inst, err := h.wasm.Acquire(ctx)
				if err != nil {
					t.Errorf("read %d: a guest is held: %v", reads, err)
					reads = 20
					return
				}
				defer inst.Release()
			}
		}
		h.repo.deviceReadHook.Store(&hook)
		began := time.Now()
		n, _, err := ds.CountLeavesForTest(h.ds, context.Background(), reg.GroupID)
		if err != nil {
			t.Fatalf("the count: %v", err)
		}
		if reads == 0 {
			t.Fatal("the count read no device")
		}
		t.Logf("%d devices counted, %d device reads, %s", n, reads, time.Since(began))
	})
}
