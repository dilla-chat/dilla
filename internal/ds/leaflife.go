package ds

import (
	"cmp"
	"context"
	"errors"
	"math"
	"slices"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/access"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// THE LIFE OF A LEAF. A leaf that came in by a KeyPackage, or with the group's creation, has a lifetime.
// Once it has ended, clients up to desktop 0.2.0-alpha.51 join no group that holds it, neither by a Welcome
// nor by an external commit; the members do not notice. The device's own commit writes its leaf anew,
// without a lifetime, unless the commit carries nothing but Adds.
//
// So the instance
//   - asks a device to commit whose leaf ends soon or has ended (askForRenewal);
//   - lets that device commit first when a commit is needed anyway (renewFirst);
//   - removes a leaf that has ended, when somebody wants to join and its device is away or did not renew it
//     for a day, or when the device has been away for long. The Bot does not commit: it is removed and
//     added again (removeEndedLocked).

const (
	// leafRenewal is how long before its leaf ends a device is asked.
	leafRenewal = 45 * 24 * time.Hour
	// leafEndMargin is how long before its end a leaf counts as ended: a client reads its own clock.
	leafEndMargin = time.Hour
	// botLeafRenewal is how long before its leaf ends the Bot is removed and added again.
	botLeafRenewal = 7 * 24 * time.Hour
	// comesBackWithin is how long a KeyPackage of the Bot must still be good when it is removed. It may be as
	// old as the leaf: the Add that takes it has the Bot publish a new one, for the day after.
	comesBackWithin = 2 * 24 * time.Hour
	// awayAtLeast is how long a device had no connection when its ended leaf is removed for somebody who wants
	// to join: longer than a reconnect, or a restart of the server.
	awayAtLeast = 10 * time.Minute
	// awayBeforeRemoval is how long a device has been away when its ended leaf is removed though nobody
	// wants to join.
	awayBeforeRemoval = gateway.GoneKept
	// leafLifeAge is how long what was read of a group is used within one epoch.
	leafLifeAge = 24 * time.Hour
	// joinWanted is how long a read of the GroupInfo counts as somebody who wants to join.
	joinWanted = time.Hour
	// renewalStands is how long a device has to take up the question.
	renewalStands = 5 * time.Minute
	// renewalPause is how long after a question the next device of the group is asked, unless its leaf has
	// ended and somebody wants to join: every member receives the commit, which in a group that rarely has
	// one is 80 bytes a leaf.
	renewalPause = time.Hour
	// renewalTries is how often a device is asked on successive days before it is asked once a week.
	renewalTries = 3
	// endedAtMost is how long after an ended leaf first stood in somebody's way it is removed, whatever its
	// device does: one that works renews within minutes of being asked.
	endedAtMost = 24 * time.Hour
	// maxEndedRemovals bounds the ended leaves taken out of one group at a time, and those of unlisted devices.
	maxEndedRemovals = 64
)

// What one sweep does: the groups it walks over, the trees it reads, and the devices it asks.
const (
	leafLifePage  = 64
	leafLifeReads = 8
	leafLifeAsks  = 8
)

// leafLives is what the instance knows of the groups' leaves. It is in memory: after a restart it is read
// again, and a device may be asked once more.
type leafLives struct {
	mu     sync.Mutex
	after  id.ID // where the sweep's walk goes on
	groups map[id.ID]*leafLife
}

type leafLife struct {
	epoch  uint64
	readAt time.Time
	ends   map[uint32]uint64 // by leaf index, for those that end within leafRenewal and leafLifeAge
	wanted time.Time         // when a GroupInfo was last read while a leaf had ended
	ask    renewalAsk
	asked  map[id.ID]renewalRecord
	// inTheWay is the ended leaves that somebody met who wanted to join, by leaf index. A restart begins their
	// day anew.
	inTheWay map[uint32]endedLeaf
}

// endedLeaf is one of them; its end tells it from a later leaf at the same index.
type endedLeaf struct {
	end   uint64
	since time.Time
}

// renewalAsk is the one question that stands in a group.
type renewalAsk struct {
	device id.ID
	epoch  uint64
	at     time.Time
}

// renewalRecord is how often a device was asked in a group: tries counts the questions it took up, missed
// those since that it did not.
type renewalRecord struct {
	at            time.Time
	tries, missed int
}

// next is when the device may be asked again: a day after a question it took up, a week after some of
// them, and sooner after one that did not reach it.
func (r renewalRecord) next() time.Time {
	switch {
	case r.missed > 0:
		return r.at.Add(min(renewalStands<<min(r.missed, 10), 24*time.Hour))
	case r.tries == 0:
		return time.Time{}
	case r.tries < renewalTries:
		return r.at.Add(24 * time.Hour)
	default:
		return r.at.Add(7 * 24 * time.Hour)
	}
}

func (l *leafLives) of(groupID id.ID) *leafLife { // mu is held
	if l.groups == nil {
		l.groups = map[id.ID]*leafLife{}
	}
	g, ok := l.groups[groupID]
	if !ok {
		g = &leafLife{asked: map[id.ID]renewalRecord{}}
		l.groups[groupID] = g
	}
	return g
}

// endsBy reports whether a leaf that ends at end has ended at the time by.
func endsBy(end uint64, by time.Time) bool {
	return by.Unix() >= 0 && end <= uint64(by.Unix()) //nolint:gosec // G115: checked
}

// knownLeafEnds is what the last read found, while it still holds.
func (d *DS) knownLeafEnds(groupID id.ID, epoch uint64) (map[uint32]uint64, bool) {
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	g := d.leafLives.of(groupID)
	if g.readAt.IsZero() || g.epoch != epoch || d.opts.Clock.Now().Sub(g.readAt).Abs() >= leafLifeAge {
		return nil, false
	}
	return g.ends, true
}

// leafEndsOf reads when the group's leaves end, once an epoch and leafLifeAge. The map is not written to
// after it was made.
func (d *DS) leafEndsOf(ctx context.Context, groupID id.ID, epoch uint64) (map[uint32]uint64, error) {
	if ends, ok := d.knownLeafEnds(groupID, epoch); ok {
		return ends, nil
	}
	var state mlswasi.GroupState
	if err := d.withGroup(ctx, groupID, func(g *mlswasi.PublicGroup) (err error) {
		state, err = g.State(ctx)
		return err
	}); err != nil {
		return nil, err
	}
	now := d.opts.Clock.Now()
	ends := map[uint32]uint64{}
	for _, m := range state.Members {
		if m.NotAfter != nil && endsBy(*m.NotAfter, now.Add(leafRenewal+leafLifeAge)) {
			ends[m.LeafIndex] = *m.NotAfter
		}
	}
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	g := d.leafLives.of(groupID)
	g.epoch, g.readAt, g.ends = state.Epoch, now, ends
	return ends, nil
}

// renewFirst orders an election's candidates: the devices whose leaf ends soon or has ended come first,
// the earliest of them at the head, and the others keep their order. A device that does not commit is not
// asked twice before the others: that is beginRound's.
func (d *DS) renewFirst(ctx context.Context, groupID id.ID, epoch uint64, candidates []gateway.OnlineDevice) {
	if len(candidates) < 2 {
		return
	}
	ends, err := d.leafEndsOf(ctx, groupID, epoch)
	if err != nil {
		d.log().Error("reading when a group's leaves end failed; the election goes on without it",
			"group", groupID.String()[:8], "err", err)
		return
	}
	orderByLeafEnd(candidates, ends, d.opts.Clock.Now())
}

func orderByLeafEnd(candidates []gateway.OnlineDevice, ends map[uint32]uint64, now time.Time) {
	soon := now.Add(leafRenewal)
	end := func(c gateway.OnlineDevice) uint64 {
		if e, ok := ends[c.LeafIndex]; ok && endsBy(e, soon) && !c.IsBot {
			return e
		}
		return math.MaxUint64
	}
	slices.SortStableFunc(candidates, func(a, b gateway.OnlineDevice) int { return cmp.Compare(end(a), end(b)) })
}

// hasLeafLife reports whether a group outlives its leaves. A call does not, and a pairing or interaction
// group is its members' own.
func hasLeafLife(row store.GroupRow) bool {
	return row.ClosedAt == nil && !row.EpochUnknown && (row.Kind == groupKindText || row.Kind == groupKindAssets)
}

// sweepLeafLives looks after the next page of open groups. The first walk after a start reads
// leafLifeReads trees a sweep; later ones read a tree once a day or after a commit.
func (d *DS) sweepLeafLives(ctx context.Context) {
	if d.opts.Gateway == nil {
		return
	}
	d.leafLives.mu.Lock()
	after := d.leafLives.after
	d.leafLives.mu.Unlock()
	groups, err := d.opts.Store.ListOpenGroups(ctx, after, leafLifePage)
	if err != nil {
		d.log().Error("listing the groups whose leaves may end failed", "err", err)
		return
	}
	reads, asks := 0, 0
	for _, g := range groups {
		if !hasLeafLife(g) {
			after = g.GroupID
			continue
		}
		if _, known := d.knownLeafEnds(g.GroupID, g.Epoch); !known {
			reads++
		}
		if reads > leafLifeReads || asks >= leafLifeAsks {
			break // from this group on at the next sweep
		}
		unlock := d.lock(g.GroupID)
		asked, err := d.tendLeavesLocked(ctx, g.GroupID)
		unlock()
		if ctx.Err() != nil {
			return
		}
		if err != nil {
			d.log().Error("looking after a group's leaves failed", "group", g.GroupID.String()[:8], "err", err)
		}
		if asked {
			asks++
		}
		after = g.GroupID
	}
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	if len(groups) < leafLifePage && (len(groups) == 0 || after == groups[len(groups)-1].GroupID) {
		after = id.ID{}
		for groupID, g := range d.leafLives.groups { // closed since
			if d.opts.Clock.Now().Sub(g.readAt).Abs() > 3*leafLifeAge {
				delete(d.leafLives.groups, groupID)
			}
		}
	}
	d.leafLives.after = after
}

// joinerReads is called when a device reads the GroupInfo, which is how a join begins; a resync begins so
// too and needs the same. If a leaf has ended, the group is looked after now and not at the next sweep. A
// tree that was not read yet is read. It answers whether it took the group's lock.
func (d *DS) joinerReads(ctx context.Context, row store.GroupRow) bool {
	if d.opts.Gateway == nil || !hasLeafLife(row) {
		return false
	}
	if ends, known := d.knownLeafEnds(row.GroupID, row.Epoch); known && !d.someEnded(ends) {
		return false
	}
	unlock := d.lock(row.GroupID)
	defer unlock()
	row, err := d.opts.Store.GetGroup(ctx, row.GroupID) // the group may have moved on
	if err != nil {
		return true // the caller meets the same
	}
	ends, err := d.leafEndsOf(ctx, row.GroupID, row.Epoch)
	if err == nil {
		if !d.someEnded(ends) {
			return true
		}
		d.leafLives.mu.Lock()
		d.leafLives.of(row.GroupID).wanted = d.opts.Clock.Now()
		d.leafLives.mu.Unlock()
		_, err = d.tendLeavesLocked(ctx, row.GroupID)
	}
	if err != nil {
		d.log().Error("looking after a group's leaves for a device that joins failed",
			"group", row.GroupID.String()[:8], "err", err)
	}
	return true
}

func (d *DS) someEnded(ends map[uint32]uint64) bool {
	by := d.opts.Clock.Now().Add(leafEndMargin)
	for _, end := range ends {
		if endsBy(end, by) {
			return true
		}
	}
	return false
}

// tendLeavesLocked does what one group is owed now, with its lock held: the Removes, whose commit renews
// the leaf that ends first, or else a question. It answers whether it asked.
func (d *DS) tendLeavesLocked(ctx context.Context, groupID id.ID) (asked bool, err error) {
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if err != nil || !hasLeafLife(row) {
		return false, err
	}
	ends, err := d.leafEndsOf(ctx, groupID, row.Epoch)
	if err != nil || len(ends) == 0 {
		return false, err
	}
	outstanding, err := d.opts.Store.ListProposals(ctx, groupID, row.Epoch, false)
	if err != nil {
		return false, err
	}
	if slices.ContainsFunc(outstanding, func(p store.ProposalRow) bool { return p.Origin == 0 && p.VoidAt == nil }) {
		return false, nil // somebody commits already
	}
	d.leafLives.mu.Lock()
	wanted := d.opts.Clock.Now().Sub(d.leafLives.of(groupID).wanted).Abs() < joinWanted
	d.leafLives.mu.Unlock()
	release := d.suppressElections(groupID)
	removed, err := d.removeEndedLocked(ctx, row, ends, wanted)
	release()
	if removed > 0 {
		return false, errors.Join(err, d.RequestCommit(ctx, groupID))
	}
	if err != nil {
		return false, err
	}
	return d.askForRenewal(row, ends, wanted)
}

// askForRenewal asks the device online whose leaf ends first to commit, one device of a group at a time. No
// proposal is outstanding: Proposals answers that device with an item that asks for nothing.
func (d *DS) askForRenewal(row store.GroupRow, ends map[uint32]uint64, wanted bool) (bool, error) {
	now := d.opts.Clock.Now()
	online := slices.DeleteFunc(d.opts.Gateway.OnlineIn(row.GroupID), func(c gateway.OnlineDevice) bool {
		end, ok := ends[c.LeafIndex]
		return !ok || c.IsBot || !endsBy(end, now.Add(leafRenewal))
	})
	orderByLeafEnd(online, ends, now)
	reconnected := map[id.ID]time.Time{}
	for _, c := range online {
		reconnected[c.DeviceID] = d.opts.Gateway.LastGone(c.DeviceID)
	}

	d.leafLives.mu.Lock()
	g := d.leafLives.of(row.GroupID)
	// Of those whose leaf has ended the device asked longest ago goes first, so that one that never renews does
	// not keep the others waiting.
	slices.SortStableFunc(online, func(a, b gateway.OnlineDevice) int {
		if by := now.Add(leafEndMargin); !endsBy(ends[a.LeafIndex], by) || !endsBy(ends[b.LeafIndex], by) {
			return 0 // the end of a leaf decides
		}
		return g.asked[a.DeviceID].at.Compare(g.asked[b.DeviceID].at)
	})
	since := now.Sub(g.ask.at).Abs()
	paused := since < renewalPause && g.asked[g.ask.device].missed == 0 // it was taken up
	at := slices.IndexFunc(online, func(c gateway.OnlineDevice) bool {
		record := g.asked[c.DeviceID]
		again := record.missed > 0 && reconnected[c.DeviceID].After(record.at) // the app was started anew
		return (again || !now.Before(record.next())) &&
			(!paused || wanted && endsBy(ends[c.LeafIndex], now.Add(leafEndMargin)))
	})
	if g.ask.epoch == row.Epoch && since < renewalStands {
		at = -1 // that question stands
	}
	if at < 0 {
		d.leafLives.mu.Unlock()
		return false, nil
	}
	device := online[at].DeviceID
	record := g.asked[device]
	record.at = now
	record.missed++ // until it reads the proposals
	g.asked[device] = record
	g.ask = renewalAsk{device: device, epoch: row.Epoch, at: now}
	d.leafLives.mu.Unlock()

	if err := d.sendQuestion(row.GroupID, device, row.Epoch); err != nil {
		return false, err
	}
	return true, nil
}

// renewalRef is the ref of the item that askForRenewal's device is given. No proposal has it.
var renewalRef = make([]byte, 32)

// renewalItem is that item for the device that is asked, once a question. Its blob is no message, so a
// client finds nothing in it to commit and commits an empty queue; without an item it would not commit.
func (d *DS) renewalItem(groupID, deviceID id.ID, epoch uint64) (Proposal, bool) {
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	g, ok := d.leafLives.groups[groupID]
	now := d.opts.Clock.Now()
	if !ok || g.ask.device != deviceID || g.ask.epoch != epoch || now.Sub(g.ask.at).Abs() >= renewalStands {
		return Proposal{}, false
	}
	record := g.asked[deviceID]
	if record.missed > 0 {
		record.missed = 0
		record.tries++
		g.asked[deviceID] = record
	}
	return commitItem(groupID, epoch), true
}

// commitItem is the item that asks for a commit and names no proposal.
func commitItem(groupID id.ID, epoch uint64) Proposal {
	return Proposal{Row: store.ProposalRow{GroupID: groupID, Epoch: epoch, Ref: renewalRef}, Blob: []byte{}}
}

// removeEndedLocked proposes the Removes a group is owed for its ended leaves, and answers how many. The
// caller holds the lock and elects. A member must be online that can commit and stays.
//
// Whose leaf goes is endedLeafGoes' rule, the device unseen for the longest at first: so of a person's leaves
// in a DM the one in use is the last. The device comes back by itself: when it connects, or at once if it is
// connected (tellEndedLeaves). The Bot is queued to be added again, which the commit of its Remove sets off
// (drainSlice); once a day, and only while it has a KeyPackage to come back with.
func (d *DS) removeEndedLocked(ctx context.Context, row store.GroupRow, ends map[uint32]uint64, wanted bool) (int, error) {
	now := d.opts.Clock.Now()
	inTheWay := d.inTheWay(row.GroupID, ends, wanted, now)
	members, online, err := d.stayingMembers(ctx, row)
	if err != nil {
		return 0, err
	}
	ended := func(leaf uint32) bool {
		end, ok := ends[leaf]
		return ok && endsBy(end, now.Add(leafEndMargin))
	}
	committer, renewed := false, false // somebody online, and one whose own leaf has not ended
	for _, c := range online {
		committer = committer || !c.IsBot
		renewed = renewed || !c.IsBot && !ended(c.LeafIndex)
	}
	if !committer {
		return 0, nil
	}
	leavesOf := map[id.ID]int{}
	seen := map[id.ID]time.Time{}
	var ending []store.MemberRow
	for _, m := range members {
		leavesOf[m.UserID]++
		if end, ok := ends[m.LeafIndex]; !ok || !endsBy(end, now.Add(botLeafRenewal)) {
			continue
		}
		device, err := d.opts.Store.GetDevice(ctx, m.DeviceID)
		if err != nil && !errors.Is(err, store.ErrNotFound) {
			return 0, err
		}
		// Written once a day. The gateway knows the minute, but not from before a restart: two devices of a
		// person that were last seen within a day of each other may then come in the wrong order.
		seen[m.DeviceID] = time.Unix(device.LastSeen, 0)
		if d.opts.Gateway.Online(m.DeviceID) {
			seen[m.DeviceID] = now
		} else if gone := d.opts.Gateway.LastGone(m.DeviceID); gone.After(seen[m.DeviceID]) {
			seen[m.DeviceID] = gone
		}
		ending = append(ending, m)
	}
	slices.SortStableFunc(ending, func(a, b store.MemberRow) int {
		return seen[a.DeviceID].Compare(seen[b.DeviceID])
	})
	n := 0
	for _, m := range ending {
		if n == maxEndedRemovals {
			break
		}
		user, err := d.opts.Store.GetUser(ctx, m.UserID)
		if err != nil && !errors.Is(err, store.ErrNotFound) {
			return n, err
		}
		isBot := user.Kind != 0
		if isBot {
			if back, err := d.hasOrdinaryKeyPackage(ctx, m.DeviceID, now.Add(comesBackWithin)); err != nil {
				return n, err
			} else if !back || !d.mayRejoin(row.GroupID, m.DeviceID, now) {
				continue
			}
			if err := d.opts.Store.QueuePendingJoins(ctx, row.GroupID, []id.ID{m.DeviceID}, d.now()); err != nil {
				return n, err
			}
		} else {
			since, met := inTheWay[m.LeafIndex]
			connected := d.opts.Gateway.Online(m.DeviceID)
			if !ended(m.LeafIndex) || connected && !renewed || !endedLeafGoes(connected,
				now.Sub(d.opts.Gateway.LastConnected(m.DeviceID)), now.Sub(seen[m.DeviceID]),
				wanted, met && now.Sub(since) >= endedAtMost,
				row.Kind == groupKindText && row.CommunityID == nil && leavesOf[m.UserID] == 1) {
				continue
			}
		}
		if _, err := d.askRemoveLocked(ctx, row.GroupID, row.Epoch, m.LeafIndex, &m.DeviceID, id.New(), nil); err != nil {
			return n, err
		}
		if isBot {
			d.noteRejoin(row.GroupID, m.DeviceID, now)
		}
		leavesOf[m.UserID]--
		n++
	}
	return n, nil
}

// stayingMembers is the group's members, and those of them that are online, without whom an outstanding Remove
// takes out or whose device is barred, which is owed one. A member's own Remove counts only for who is online: no
// commit has to take it, so the instance's own must still be possible beside it.
func (d *DS) stayingMembers(ctx context.Context, row store.GroupRow) ([]store.MemberRow, []gateway.OnlineDevice, error) {
	members, err := d.opts.Store.ListMembers(ctx, row.GroupID)
	if err != nil {
		return nil, nil, err
	}
	barred, err := d.opts.Store.ListBarredMembers(ctx, row.GroupID)
	if err != nil {
		return nil, nil, err
	}
	outstanding, err := d.opts.Store.ListProposals(ctx, row.GroupID, row.Epoch, false)
	if err != nil {
		return nil, nil, err
	}
	going, mayGo := map[uint32]bool{}, map[uint32]bool{}
	for _, m := range barred {
		going[m.LeafIndex] = true
	}
	for _, p := range outstanding {
		if p.TargetLeaf != nil && mlswasi.ProposalKind(p.Kind) == mlswasi.ProposalRemove {
			going[*p.TargetLeaf] = going[*p.TargetLeaf] || isInstanceRemoveOf(p, *p.TargetLeaf)
			mayGo[*p.TargetLeaf] = true
		}
	}
	return slices.DeleteFunc(members, func(m store.MemberRow) bool { return going[m.LeafIndex] }),
		slices.DeleteFunc(d.opts.Gateway.OnlineIn(row.GroupID),
			func(c gateway.OnlineDevice) bool { return going[c.LeafIndex] || mayGo[c.LeafIndex] }), nil
}

// endedLeavesGoing is the people's devices whose ended leaf the instance removes in this epoch, for
// tellEndedLeaves. It is read from the Removes and the tree, so a restart in between changes nothing. A Remove
// that has run out counts, for a member that has read it may commit it still. A device that is barred or has
// lost access is removed for that, and is not among them.
func (d *DS) endedLeavesGoing(ctx context.Context, row store.GroupRow) ([]id.ID, error) {
	if d.opts.Gateway == nil || !hasLeafLife(row) {
		return nil, nil
	}
	rows, err := d.opts.Store.ListProposals(ctx, row.GroupID, row.Epoch, true)
	if err != nil {
		return nil, err
	}
	rows = slices.DeleteFunc(rows, func(p store.ProposalRow) bool {
		return p.Origin != 0 || mlswasi.ProposalKind(p.Kind) != mlswasi.ProposalRemove || p.TargetLeaf == nil || p.TargetDevice == nil
	})
	if len(rows) == 0 {
		return nil, nil
	}
	ends, err := d.leafEndsOf(ctx, row.GroupID, row.Epoch)
	if err != nil {
		return nil, err
	}
	var going []id.ID
	for _, p := range rows {
		end, ok := ends[*p.TargetLeaf]
		if !ok || !endsBy(end, d.opts.Clock.Now().Add(leafEndMargin)) || slices.Contains(going, *p.TargetDevice) {
			continue
		}
		if ok, err := d.joinsAnew(ctx, row.GroupID, *p.TargetDevice); err != nil {
			return going, err
		} else if ok {
			going = append(going, *p.TargetDevice)
		}
	}
	return going, nil
}

// joinsAnew reports whether the device, once it is out of the group, may come back and does so by itself: a
// person's, in good standing and with access.
func (d *DS) joinsAnew(ctx context.Context, groupID, deviceID id.ID) (bool, error) {
	device, err := d.opts.Store.GetDevice(ctx, deviceID)
	if err != nil {
		return false, err
	}
	if device.RevokedAt != nil || device.QuarantinedAt != nil {
		return false, nil
	}
	if bot, err := access.IsBotUser(ctx, d.opts.Store, device.UserID); err != nil || bot {
		return false, err
	}
	return d.opts.ACL.Eligible(ctx, groupID, device.UserID)
}

// tellHealedAway is tellEndedLeaves for a heal that moved the group on from epoch. The commits that removed the
// devices may be of several epochs, whose Removes the store does not have, so the reason is not asked.
func (d *DS) tellHealedAway(ctx context.Context, groupID id.ID, epoch uint64, members memberView) {
	if d.opts.Gateway == nil {
		return
	}
	var told []id.ID
	for _, device := range members.gone {
		ok, err := d.joinsAnew(ctx, groupID, device)
		if err != nil {
			d.log().Error("reading whether a healed group's former member may join again failed; it is not told",
				"group", groupID.String()[:8], "err", err)
		} else if ok {
			told = append(told, device)
		}
	}
	d.tellEndedLeaves(groupID, epoch, told, members.leaves)
}

// tellEndedLeaves is called after a commit was stored, with the epoch it ended, endedLeavesGoing as it was
// before, and the leaves that are left. A device whose ended leaf the commit removed is asked once more, if it
// is connected: it hears nothing else, for the commit goes to those that stayed. It reads the proposals, is
// told that it is no member, and joins again at once. A device that is not connected, or loses its connection
// before it has read this, learns it from the ready of a new connection, and a resumed one gets none.
func (d *DS) tellEndedLeaves(groupID id.ID, epoch uint64, ended []id.ID, leaves map[id.ID]uint32) {
	for _, device := range ended {
		if _, stayed := leaves[device]; stayed {
			continue
		}
		d.opts.Gateway.DenyResume(device) // before the frame, as it wants
		if err := d.sendQuestion(groupID, device, epoch); err != nil {
			d.log().Error("telling a device that its ended leaf was removed failed",
				"group", groupID.String()[:8], "err", err)
		}
	}
}

// sendQuestion asks the device for a commit that nothing outstanding needs.
func (d *DS) sendQuestion(groupID, device id.ID, epoch uint64) error {
	payload, err := gateway.CommitNeededPayload(
		epoch, nil, uint64(d.opts.Policy.CommitDeadline/time.Millisecond), 0) //nolint:gosec // G115: a non-negative duration in milliseconds
	if err != nil {
		return err
	}
	d.opts.Gateway.DeliverDevice(device, gateway.Frame{
		Op: gateway.OpMLSCommitNeeded, GroupID: &groupID, Payload: payload,
	})
	return nil
}

// inTheWay is since when each of the leaves that have ended has kept somebody out who wanted to join, with
// now for those that begin to if somebody wants to. A leaf that was renewed or removed is forgotten.
func (d *DS) inTheWay(groupID id.ID, ends map[uint32]uint64, wanted bool, now time.Time) map[uint32]time.Time {
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	g := d.leafLives.of(groupID)
	since := map[uint32]time.Time{}
	for leaf, end := range ends {
		if at, ok := g.inTheWay[leaf]; ok && at.end == end {
			since[leaf] = at.since
		} else if wanted && endsBy(end, now.Add(leafEndMargin)) {
			since[leaf] = now
		}
	}
	g.inTheWay = map[uint32]endedLeaf{}
	for leaf, at := range since {
		g.inTheWay[leaf] = endedLeaf{end: ends[leaf], since: at}
	}
	return since
}

// mayRejoin reports whether the Bot was not removed to be added again for a day.
func (d *DS) mayRejoin(groupID, bot id.ID, now time.Time) bool {
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	return now.Sub(d.leafLives.of(groupID).asked[bot].at).Abs() >= 24*time.Hour
}

// noteRejoin notes that the Bot is removed to be added again.
func (d *DS) noteRejoin(groupID, bot id.ID, now time.Time) {
	d.leafLives.mu.Lock()
	defer d.leafLives.mu.Unlock()
	d.leafLives.of(groupID).asked[bot] = renewalRecord{at: now}
}

// endedLeafGoes is the rule for the ended leaf of a person's device. gone is since when the device has no
// connection, as far as this run of the server knows, and seen since when it was last seen at all. overdue is
// that the leaf has kept somebody out for endedAtMost. A person's last leaf in a DM goes only when the device
// has been away for long, for nobody else keeps for them what is sent.
func endedLeafGoes(connected bool, gone, seen time.Duration, wanted, overdue, lastInDM bool) bool {
	away := !connected && gone >= awayAtLeast
	if away && seen >= awayBeforeRemoval {
		return true
	}
	return !lastInDM && (away && wanted || overdue)
}

// removeEndedBeside is removeEndedLocked for a slice of Adds: one commit carries both. The Adds are out, so
// a failure is logged; the sweeper comes back to it.
func (d *DS) removeEndedBeside(ctx context.Context, groupID id.ID) {
	if d.opts.Gateway == nil {
		return
	}
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if err == nil && hasLeafLife(row) {
		var ends map[uint32]uint64
		if ends, err = d.leafEndsOf(ctx, groupID, row.Epoch); err == nil && len(ends) > 0 {
			_, err = d.removeEndedLocked(ctx, row, ends, true)
		}
	}
	if err != nil {
		d.log().Error("removing ended leaves beside an Add failed", "group", groupID.String()[:8], "err", err)
	}
}
