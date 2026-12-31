package dillad

import (
	"context"
	"log/slog"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
)

// removalsLimit is how long Shutdown waits for the Removes of deleted accounts. The gateway's farewell to the apps comes
// after them and needs what is left of the grace.
const removalsLimit = 5 * time.Second

// removals is the work that follows a deletion, beside the request or the tick that ended the account.
type removals struct {
	inFlight api.InFlight
	stopping context.Context
	stop     context.CancelFunc
}

func newRemovals() *removals {
	r := &removals{}
	r.stopping, r.stop = context.WithCancel(context.Background())
	return r
}

// run runs work on a goroutine, on a context that also ends when finish cuts it short.
func (r *removals) run(ctx context.Context, work func(ctx context.Context)) {
	r.inFlight.Go(ctx, func(ctx context.Context) {
		ctx, cancel := context.WithCancel(ctx)
		defer cancel()
		defer context.AfterFunc(r.stopping, cancel)()
		work(ctx)
	})
}

// finish waits for the work for removalsLimit and then cuts it short. After the restart the delivery service's sweep
// proposes what is left, so this is no error.
func (r *removals) finish(ctx context.Context, log *slog.Logger) {
	defer r.stop()
	wait := func() error {
		limited, cancel := context.WithTimeout(ctx, removalsLimit)
		defer cancel()
		return r.inFlight.Wait(limited)
	}
	if wait() == nil {
		return
	}
	log.InfoContext(ctx, "the Removes of deleted accounts are not all proposed; the sweep proposes the rest after the start")
	r.stop()
	_ = wait() // it ends at its next step, before the store closes
}
