package ds

import (
	"bytes"
	"cmp"
	"context"
	"crypto/sha256"
	"errors"
	"math"
	"slices"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// A proposal that has gone out is in the queues of the clients until the epoch ends, also when the instance has
// withdrawn it: their next commit carries it. So an epoch with a withdrawn proposal is ended soon.
//
// While the KeyPackages are good, every device online is asked to commit, one after the other, and only then is one
// asked to come back by external commit: that carries no proposal and always ends the epoch, but the device skips
// what it has not read yet. Once a KeyPackage has ended, a device is asked to come back at once.

const (
	// withdrawnFor is how long a proposal has been withdrawn before the epoch's end is asked for: the same sweep
	// may issue it again. An epoch that holds as many Adds as a commit may carry is not given that time, because
	// nobody else can be added in it.
	withdrawnFor = time.Minute
	// epochEndStands is how long a device has to take up the question, and no other is asked.
	epochEndStands = 5 * time.Minute
	// epochEndPause is how long a device is left alone that took up neither question.
	epochEndPause = time.Hour
)

// epochEnds is the question that stands in each group. It is in memory: after a restart the first is asked
// again.
type epochEnds struct {
	mu     sync.Mutex
	groups map[id.ID]*epochEnd
}

type epochEnd struct {
	epoch  uint64
	device id.ID // that is asked now
	rejoin bool  // to come back by external commit, and not to commit
	at     time.Time
	open   bool // the device has not read the proposals since
	asked  map[id.ID]askedToEnd
	// packagesEnd is when the first of the withdrawn Adds' KeyPackages ends; packages tells their set from another
	// (setOf). It is zero if the guest refuses one of them.
	packagesEnd time.Time
	packages    [sha256.Size]byte
}

// askedToEnd is what one device was asked in this epoch.
type askedToEnd struct {
	commits, rejoins int
	at               time.Time
}

// of is the group's questions at epoch, with e.mu held.
func (e *epochEnds) of(groupID id.ID, epoch uint64) *epochEnd {
	g := e.groups[groupID]
	if g == nil || g.epoch != epoch {
		g = &epochEnd{epoch: epoch, asked: map[id.ID]askedToEnd{}}
		if e.groups == nil {
			e.groups = map[id.ID]*epochEnd{}
		}
		e.groups[groupID] = g
	}
	return g
}

func (e *epochEnds) forget(groupID id.ID) {
	e.mu.Lock()
	defer e.mu.Unlock()
	delete(e.groups, groupID)
}

// stands reports whether a device still has time to take up the last question.
func (e *epochEnds) stands(row store.GroupRow, now time.Time) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	g := e.of(row.GroupID, row.Epoch)
	return len(g.asked) > 0 && now.Sub(g.at).Abs() < epochEndStands
}

// endWithdrawnEpoch asks a device for the end of the epoch if a proposal of it was withdrawn. The instance's own
// Remove does not count: it keeps no client from a commit.
func (d *DS) endWithdrawnEpoch(ctx context.Context, row store.GroupRow) error {
	if d.opts.Gateway == nil || !hasLeafLife(row) {
		return nil
	}
	rows, err := d.opts.Store.ListProposals(ctx, row.GroupID, row.Epoch, true)
	if err != nil {
		return err
	}
	now := d.opts.Clock.Now()
	var packages [][]byte
	withdrawn := false
	full := countAdds(rows) >= d.opts.Policy.MaxAddsPerCommit
	for _, r := range rows {
		if r.VoidAt == nil || r.Origin == 0 && r.Kind != uint8(mlswasi.ProposalAdd) {
			continue
		}
		withdrawn = withdrawn || full || now.Sub(time.Unix(*r.VoidAt, 0)) >= withdrawnFor
		if len(r.KeyPackage) != 0 {
			packages = append(packages, r.KeyPackage)
		}
	}
	if !withdrawn {
		d.epochEnds.forget(row.GroupID)
		return nil
	}
	if d.epochEnds.stands(row, now) {
		return nil
	}
	leavingDevice, leavingLeaf := leaving(rows)
	online := slices.DeleteFunc(d.opts.Gateway.OnlineIn(row.GroupID), func(c gateway.OnlineDevice) bool {
		return c.IsBot || leavingDevice[c.DeviceID] || leavingLeaf[c.LeafIndex]
	})
	if len(online) == 0 {
		return nil
	}
	members, err := d.opts.Store.ListMembers(ctx, row.GroupID)
	if err != nil {
		return err
	}
	people := make(map[id.ID]id.ID, len(members))
	for _, m := range members {
		people[m.DeviceID] = m.UserID
	}
	ended, err := d.packageEnded(ctx, row, packages, now)
	if err != nil {
		return err
	}
	d.renewFirst(ctx, row.GroupID, row.Epoch, online)
	device, ok := d.epochEnds.next(row, online, people, ended, now)
	if !ok {
		return nil
	}
	return d.sendQuestion(row.GroupID, device, row.Epoch)
}

// countAdds is the number of instance Adds among an epoch's proposals: what the clients' next commit can carry.
func countAdds(rows []store.ProposalRow) int {
	n := 0
	for _, r := range rows {
		if r.Origin == 0 && r.Kind == uint8(mlswasi.ProposalAdd) {
			n++
		}
	}
	return n
}

// packageEnded reports whether one of the KeyPackages has ended, by a client's clock.
func (d *DS) packageEnded(ctx context.Context, row store.GroupRow, packages [][]byte, now time.Time) (bool, error) {
	if len(packages) == 0 {
		return false, nil
	}
	set := setOf(packages)
	d.epochEnds.mu.Lock()
	g := d.epochEnds.of(row.GroupID, row.Epoch)
	first, known := g.packagesEnd, g.packages == set
	d.epochEnds.mu.Unlock()
	if !known {
		first = time.Time{}
		for _, blob := range packages {
			var end time.Time // of one that the guest refuses: no client commits it
			err := d.withGuest(ctx, func(inst *mlswasi.Instance) error {
				info, err := inst.ValidateKeyPackage(ctx, blob)
				if err == nil {
					end = time.Unix(int64(min(info.NotAfter, math.MaxInt64)), 0)
				}
				return err
			})
			if err != nil && !coreRefused(err) && !errors.Is(err, errLeafRefused) {
				return false, err
			}
			if first.IsZero() || end.Before(first) {
				first = end
			}
			if end.IsZero() {
				break
			}
		}
		d.epochEnds.mu.Lock()
		g := d.epochEnds.of(row.GroupID, row.Epoch)
		g.packagesEnd, g.packages = first, set
		d.epochEnds.mu.Unlock()
	}
	return !now.Add(leafEndMargin).Before(first), nil
}

// setOf is a hash of the blobs, whatever their order.
func setOf(blobs [][]byte) [sha256.Size]byte {
	sums := make([][]byte, 0, len(blobs))
	for _, blob := range blobs {
		sum := sha256.Sum256(blob)
		sums = append(sums, sum[:])
	}
	slices.SortFunc(sums, bytes.Compare)
	return sha256.Sum256(slices.Concat(sums...))
}

// next is the device to ask now, if there is one to ask: among those that were asked least, one of the person who
// was asked longest ago. people is the person of each device, and ended that one of the withdrawn Adds' KeyPackages
// has ended.
func (e *epochEnds) next(row store.GroupRow, online []gateway.OnlineDevice, people map[id.ID]id.ID, ended bool, now time.Time) (id.ID, bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	g := e.of(row.GroupID, row.Epoch)
	personAt := map[id.ID]time.Time{}
	for device, a := range g.asked {
		if a.at.After(personAt[people[device]]) {
			personAt[people[device]] = a.at
		}
	}
	turns := func(a askedToEnd) int {
		if ended {
			return a.rejoins
		}
		return a.commits + a.rejoins
	}
	atOnce := 2 // a commit, and to come back
	if ended {
		atOnce = 1
	}
	online = slices.DeleteFunc(online, func(c gateway.OnlineDevice) bool {
		a := g.asked[c.DeviceID]
		return turns(a) >= atOnce && now.Sub(a.at).Abs() < epochEndPause
	})
	if len(online) == 0 {
		return id.ID{}, false
	}
	device := slices.MinFunc(online, func(a, b gateway.OnlineDevice) int {
		return cmp.Or(
			cmp.Compare(turns(g.asked[a.DeviceID]), turns(g.asked[b.DeviceID])),
			personAt[people[a.DeviceID]].Compare(personAt[people[b.DeviceID]]),
			g.asked[a.DeviceID].at.Compare(g.asked[b.DeviceID].at))
	}).DeviceID
	a := g.asked[device]
	g.device, g.at, g.open, g.rejoin = device, now, true, ended || a.commits > a.rejoins
	if g.rejoin {
		a.rejoins++
	} else {
		a.commits++
	}
	a.at = now
	g.asked[device] = a
	return device, true
}

// take is what the device that reads the proposals is asked, once a question.
func (e *epochEnds) take(groupID, device id.ID, epoch uint64, now time.Time) (asked, rejoin bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	g := e.groups[groupID]
	if g == nil || !g.open || g.epoch != epoch || g.device != device || now.Sub(g.at).Abs() >= epochEndStands {
		return false, false
	}
	g.open = false
	return true, g.rejoin
}
