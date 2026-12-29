package ds

import (
	"context"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
)

// watchdogInterval is the tick, and never a non-positive duration: time.NewTicker panics on one,
// inside a goroutine Start cannot recover from. New already fills every unset Policy field from
// DefaultPolicy (normalisePolicy), so this is the second belt rather than the first.
func (d *DS) watchdogInterval() time.Duration {
	if d.opts.Policy.WatchdogInterval <= 0 {
		return DefaultPolicy().WatchdogInterval
	}
	return d.opts.Policy.WatchdogInterval
}

// runWatchdog ticks every WatchdogInterval (2 s) and advances every overdue election.
func (d *DS) runWatchdog(ctx context.Context) {
	ticker := time.NewTicker(d.watchdogInterval())
	defer ticker.Stop()
	for {
		select {
		case <-d.stop:
			return
		case <-ctx.Done():
			return
		case <-ticker.C:
			d.RunWatchdogOnce(ctx)
		}
	}
}

// RunWatchdogOnce advances every election whose deadline has passed. It is exported so a test
// driving a clock.Fake can run exactly one tick rather than waiting on wall time. The test host
// calls it beside the ticker of Start, so passes take turns (watchdogMu); the clock is read under
// the lock, and a pass that waited sees the rounds the one before it replaced.
func (d *DS) RunWatchdogOnce(ctx context.Context) {
	d.watchdogMu.Lock()
	defer d.watchdogMu.Unlock()
	now := d.opts.Clock.Now()
	type overdue struct {
		groupID   id.ID
		candidate id.ID
		acked     bool
		round     uint64
		epoch     uint64
		resting   bool
	}
	var due []overdue

	d.elections.mu.Lock()
	for groupID, e := range d.elections.m {
		if e.candidate == (id.ID{}) || (!e.resting && now.Sub(e.sentAt) < d.watchdogInterval()) {
			continue
		}
		due = append(due, overdue{
			groupID: groupID, candidate: e.candidate, acked: e.acked,
			round: e.round, epoch: e.epoch, resting: e.resting,
		})
	}
	d.elections.mu.Unlock()

	for _, o := range due {
		// A ROUND THAT WAS WON is not a round that was lost. The election is charged nowhere else,
		// so this is the one place that distinction is made: an accepted Commit clears the group's
		// election (commit step (8b)), and where the watchdog's tick beats that clear — the window
		// between the next proposal's row and its own RequestCommit, which spans DeliverGroup's
		// fan-out to every member — the group's epoch has already moved past the one the round was
		// elected for. Either way the candidate committed exactly what it was told to commit, and
		// is owed no delay.
		row, err := d.opts.Store.GetGroup(ctx, o.groupID)
		if err != nil {
			d.log().Error("reading the group of an overdue election failed",
				"group", o.groupID.String()[:8], "err", err)
			continue
		}
		if row.Epoch != o.epoch {
			d.clearElection(o.groupID)
			if d.opts.Metrics != nil {
				d.opts.Metrics.ElectionRounds.WithLabelValues("won").Inc()
			}
			// Whatever is outstanding at the NEW epoch gets a fresh election, from round one of a
			// fresh rotation.
			if err := d.RequestCommit(ctx, o.groupID); err != nil {
				d.log().Error("re-electing after a won round failed",
					"group", o.groupID.String()[:8], "err", err)
			}
			continue
		}
		if o.resting {
			// Asked on every tick, not only when a delay ends: a device that has come online since
			// is asked at once.
			if err := d.RequestCommit(ctx, o.groupID); err != nil {
				d.log().Error("watchdog re-election failed",
					"group", o.groupID.String()[:8], "err", err)
			}
			continue
		}
		lost := 0
		if o.acked {
			lost = d.chargeLostRound(o.groupID, o.candidate, o.round)
		}
		if o.acked && lost >= d.opts.Policy.MaxLostRounds {
			// A device is never put out of the group for this, for slow is all it is known to be. One
			// that knows its state is broken does not acknowledge and resyncs by itself, and one that
			// does not know it finds out at the next commit of another. It is asked again after a
			// delay, and the others online are asked meanwhile.
			if !d.keepCommitter(o.groupID, o.candidate, o.round, now) {
				continue // a commit or a newer round has replaced this one
			}
			if d.opts.Metrics != nil {
				d.opts.Metrics.ElectionRounds.WithLabelValues("kept").Inc()
			}
			if err := d.RequestCommit(ctx, o.groupID); err != nil {
				d.log().Error("watchdog re-election failed",
					"group", o.groupID.String()[:8], "err", err)
			}
			continue
		}
		if d.opts.Metrics != nil {
			label := "unacked"
			if o.acked {
				label = "lost"
			}
			d.opts.Metrics.ElectionRounds.WithLabelValues(label).Inc()
		}
		if err := d.RequestCommit(ctx, o.groupID); err != nil {
			d.log().Error("watchdog re-election failed",
				"group", o.groupID.String()[:8], "err", err)
		}
	}
}

// chargeLostRound charges one ACKNOWLEDGED-and-lost round and returns the running count. The
// round is named, so a round that has already been superseded between the two passes of
// RunWatchdogOnce — by a proposal's own RequestCommit, say — is not charged twice and is not
// charged to a candidate that is no longer the one that acknowledged.
func (d *DS) chargeLostRound(groupID, deviceID id.ID, round uint64) int {
	d.elections.mu.Lock()
	defer d.elections.mu.Unlock()
	e, ok := d.elections.m[groupID]
	if !ok || e.round != round || e.candidate != deviceID || !e.acked {
		return 0
	}
	e.lost[deviceID]++
	return e.lost[deviceID]
}

// keepCommitter starts a kept device's delay: it is not asked again before the delay is over. The
// delay doubles each time, from one watchdog interval to a minute.
func (d *DS) keepCommitter(groupID, deviceID id.ID, round uint64, now time.Time) bool {
	d.elections.mu.Lock()
	defer d.elections.mu.Unlock()
	e, ok := d.elections.m[groupID]
	if !ok || e.round != round || e.candidate != deviceID || e.resting {
		return false
	}
	delay := min(max(2*e.kept[deviceID].delay, d.watchdogInterval()), time.Minute)
	e.kept[deviceID] = keptDevice{delay: delay, until: now.Add(delay)}
	e.resting = true // until the next beginRound, so that the round is not charged again
	delete(e.lost, deviceID)
	return true
}

func (d *DS) lostRounds(groupID, deviceID id.ID) int {
	d.elections.mu.Lock()
	defer d.elections.mu.Unlock()
	if e, ok := d.elections.m[groupID]; ok {
		return e.lost[deviceID]
	}
	return 0
}

// endDelay ends a kept device's delay when its commit left out the proposal ref: the device did commit,
// only for proposals that are out of date by now. It is asked again at the next tick, and its next delay
// is a first one. A proposal does this once for a device: one that leaves out the same proposal every
// time, because its own check refuses it, would otherwise be asked every few seconds until it expires.
func (d *DS) endDelay(groupID, deviceID id.ID, ref []byte) {
	d.elections.mu.Lock()
	defer d.elections.mu.Unlock()
	e, ok := d.elections.m[groupID]
	if !ok || e.missed[deviceID][string(ref)] {
		return
	}
	if e.missed[deviceID] == nil {
		e.missed[deviceID] = map[string]bool{}
	}
	e.missed[deviceID][string(ref)] = true
	delete(e.kept, deviceID)
}

// runSweeper voids expired proposals and prunes retention on one ticker: both are lazy evaluations
// at decision points, so one minute of granularity is enough and a test can call the sweep
// directly.
//
// Task 26 replaced the bare `sweepProposals` call with `Sweep`, which runs invariant 6's TTL sweep
// and then both halves of invariant 10's retention on the same tick. A test drives it by calling
// `Sweep` against a clock.Fake rather than by waiting on this wall-clock ticker.
func (d *DS) runSweeper(ctx context.Context) {
	ticker := time.NewTicker(time.Minute)
	defer ticker.Stop()
	for {
		select {
		case <-d.stop:
			return
		case <-ctx.Done():
			return
		case <-ticker.C:
			if _, err := d.Sweep(ctx); err != nil {
				d.log().Error("sweep failed", "err", err)
			}
		}
	}
}

// runCallSweeper runs sweepCallProposals every Policy.ProposalSweepInterval. It reads the DS's
// clock, which is the wall clock in production, so a test drives it with clock.Fake.Advance.
func (d *DS) runCallSweeper(ctx context.Context) {
	for {
		t := d.opts.Clock.NewTimer(d.opts.Policy.ProposalSweepInterval)
		select {
		case <-d.stop:
			t.Stop()
			return
		case <-ctx.Done():
			t.Stop()
			return
		case <-t.C():
			if _, err := d.sweepCallProposals(ctx); err != nil {
				d.log().Error("call proposal sweep failed", "err", err)
			}
		}
	}
}
