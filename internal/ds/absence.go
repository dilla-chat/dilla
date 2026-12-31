package ds

import (
	"context"
	"maps"
	"slices"
	"sync"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// BackInCall is asked, outside every group lock, which of absent are certain to be back in the call of
// groupID: in its room now, on the membership the row names, and allowed to be there.
type BackInCall func(ctx context.Context, groupID id.ID, absent []store.MemberRow) []id.ID

// absences is, by call group and leaf, the memberships whose Remove was asked for only because the device was out of
// the call's room (ProposeRemoveOfMember). It is in memory: after a restart such a Remove is issued again like any
// other.
type absences struct {
	mu     sync.Mutex
	groups map[id.ID]map[uint32]absence
	asked  uint64
}

// absence is one of them. asked is another number each time the Remove is asked for.
type absence struct {
	device     id.ID
	addedEpoch uint64
	asked      uint64
}

func (a *absences) note(groupID id.ID, leaf uint32, device id.ID, addedEpoch uint64) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.groups == nil {
		a.groups = map[id.ID]map[uint32]absence{}
	}
	if a.groups[groupID] == nil {
		a.groups[groupID] = map[uint32]absence{}
	}
	a.asked++
	a.groups[groupID][leaf] = absence{device: device, addedEpoch: addedEpoch, asked: a.asked}
}

// has reports whether the Remove of leaf was asked for by absence alone.
func (a *absences) has(groupID id.ID, leaf uint32) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	_, ok := a.groups[groupID][leaf]
	return ok
}

func (a *absences) of(groupID id.ID) map[uint32]absence {
	a.mu.Lock()
	defer a.mu.Unlock()
	return maps.Clone(a.groups[groupID])
}

// drop is called when leaf's Remove is asked for by another reason (askRemoveLocked), or is settled.
func (a *absences) drop(groupID id.ID, leaf uint32) {
	a.mu.Lock()
	defer a.mu.Unlock()
	delete(a.groups[groupID], leaf)
	if len(a.groups[groupID]) == 0 {
		delete(a.groups, groupID)
	}
}

func (a *absences) dropGroup(groupID id.ID) {
	a.mu.Lock()
	defer a.mu.Unlock()
	delete(a.groups, groupID)
}

// returned is the absences, by leaf, whose Remove has run out and whose device is back in the call. The group's lock
// is not held, as the answer comes from the SFU.
func (d *DS) returned(ctx context.Context, groupID id.ID) (map[uint32]absence, error) {
	absent := d.absences.of(groupID)
	if d.opts.BackInCall == nil || len(absent) == 0 {
		return nil, nil
	}
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if err != nil {
		return nil, err
	}
	rows, err := d.opts.Store.ListProposals(ctx, groupID, row.Epoch, true)
	if err != nil {
		return nil, err
	}
	var ask []store.MemberRow
	for _, r := range rows {
		if !isInstanceRemove(r) || !d.ranOut(r) {
			continue
		}
		if a, ok := absent[*r.TargetLeaf]; ok {
			ask = append(ask, store.MemberRow{GroupID: groupID, LeafIndex: *r.TargetLeaf, DeviceID: a.device, AddedEpoch: a.addedEpoch})
		}
	}
	if len(ask) == 0 {
		return nil, nil
	}
	back := d.opts.BackInCall(ctx, groupID, ask)
	maps.DeleteFunc(absent, func(_ uint32, a absence) bool { return !slices.Contains(back, a.device) })
	return absent, nil
}

// settleReturnedLocked ends the voided Removes of the devices that are back, with the group's lock held. Members may
// hold such a Remove and commit it still, so its row stays, with a TTL of 0 by which nothing issues it again. One
// that was asked for again since the question is not settled, and neither is that of a device which may not stay.
func (d *DS) settleReturnedLocked(ctx context.Context, groupID id.ID, epoch uint64, back map[uint32]absence) error {
	if len(back) == 0 {
		return nil
	}
	rows, err := d.opts.Store.ListProposals(ctx, groupID, epoch, true)
	if err != nil {
		return err
	}
	now := d.absences.of(groupID)
	for _, r := range rows {
		if !isInstanceRemove(r) || r.VoidAt == nil || r.TTL == 0 {
			continue
		}
		a, ok := back[*r.TargetLeaf]
		if !ok || now[*r.TargetLeaf] != a || r.TargetDevice == nil || *r.TargetDevice != a.device {
			continue
		}
		if stays, err := d.mayStayLocked(ctx, groupID, a.device); err != nil {
			return err
		} else if !stays {
			continue
		}
		r.TTL = 0
		if err := d.opts.Store.ReissueProposal(ctx, r.Ref, r); err != nil {
			return err
		}
		d.absences.drop(groupID, *r.TargetLeaf)
	}
	return nil
}

// mayStayLocked reports whether the device could be added to the group now: it is live and listed, and its account
// has access. No answer is a no, and the error is the context's alone.
func (d *DS) mayStayLocked(ctx context.Context, groupID, deviceID id.ID) (bool, error) {
	stays, err := d.addStillEligible(ctx, groupID, store.ProposalRow{TargetDevice: &deviceID})
	if err != nil {
		if ctx.Err() != nil {
			return false, ctx.Err()
		}
		d.log().Warn("whether a device that is back in its call may stay has no answer; its Remove is issued again",
			"group", groupID.String()[:8], "err", err)
		return false, nil
	}
	return stays, nil
}

func isInstanceRemove(r store.ProposalRow) bool {
	return r.Origin == 0 && mlswasi.ProposalKind(r.Kind) == mlswasi.ProposalRemove && r.TargetLeaf != nil
}

func (d *DS) ranOut(r store.ProposalRow) bool {
	return r.VoidAt != nil || d.now() >= r.IssuedAt+int64(r.TTL) //nolint:gosec // G115: a proposal TTL in seconds, at most a few days
}
