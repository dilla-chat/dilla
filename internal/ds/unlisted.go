package ds

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// A device may hold a leaf only while its person's newest signed list names it as it is. An Add is issued by
// that rule, and of all that an Add is judged by it is the one that ListBarredMembers and the ACL do not
// cover: keys and credentials do not change after the device was enrolled. The leaf of a device that the list
// no longer names is owed a Remove, and the reconcile is its lasting source: it reads the store alone, so
// neither a failure after a commit, nor a restart, nor a heal loses it.
//
// Such a leaf may be older than this rule, and its device in use. If the list is from before the instance judged
// leaves by it and the device still has an enrolled session, the leaf is only counted, and judged again once a day. It
// goes when the session has ended.
//
// Once a list names the device again, it is added again like any other. In a DM the last device of a person
// goes too, unlike one whose leaf has ended (removeEndedLocked): the person's own list has struck it.

const (
	// unlistedAge is how long the lists of a group's members are not read again. A leaf that is new in the
	// group is judged by the next reconcile.
	unlistedAge = 24 * time.Hour
	// unlistedReads is after how many lists one sweep begins no further group.
	unlistedReads = 200
)

// ListsJudgedSinceKey is the instance setting that says since when leaves are judged by the device lists: the
// decimal Unix time of the first reconcile that did.
const ListsJudgedSinceKey = "device_lists_judged_since"

// listsRead is up to where the lists of each group's members were read. It is in memory: after a restart they
// are read once more, unlistedReads a sweep.
type listsRead struct {
	mu     sync.Mutex
	since  int64 // ListsJudgedSinceKey, zero until it was read
	groups map[id.ID]listsReadAt
}

type listsReadAt struct {
	epoch uint64
	full  time.Time // when every member's list was read
	// again is the devices that are judged at each reconcile: they were unlisted and may still hold a leaf, or
	// there was no answer.
	again []id.ID
}

func (r *listsRead) of(groupID id.ID) (listsReadAt, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	at, ok := r.groups[groupID]
	return at, ok
}

// fullAt is when every list of the group was read, zero if never.
func (r *listsRead) fullAt(groupID id.ID) time.Time {
	at, _ := r.of(groupID)
	return at.full
}

func (r *listsRead) put(groupID id.ID, at listsReadAt) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.groups == nil {
		r.groups = map[id.ID]listsReadAt{}
	}
	r.groups[groupID] = at
}

func (r *listsRead) forget(groupID id.ID) {
	r.mu.Lock()
	defer r.mu.Unlock()
	delete(r.groups, groupID)
}

// userLists keeps the entries of the lists one sweep has read. A device may have been listed since, so whoever
// proposes a Remove by it asks stillUnlisted first.
type userLists map[id.ID][]auth.ListedDevice

// unlistedLeaves is the group's live leaves whose device its person's list does not name as it is. It judges
// those that are new since the last time, and all of them once a day.
func (d *DS) unlistedLeaves(ctx context.Context, row store.GroupRow, lists userLists) ([]store.MemberRow, error) {
	if !isGovernedGroupKind(row.Kind) || row.EpochUnknown || d.opts.DeviceLists == nil {
		return nil, nil
	}
	now := d.opts.Clock.Now()
	last, known := d.listsRead.of(row.GroupID)
	all := !known || now.Sub(last.full).Abs() >= unlistedAge
	if !all && last.epoch == row.Epoch && len(last.again) == 0 {
		return nil, nil
	}
	members, err := d.opts.Store.ListMembers(ctx, row.GroupID)
	if err != nil {
		return nil, err
	}
	unlisted, unanswered, inUse, err := d.judgeListed(ctx, slices.DeleteFunc(members, func(m store.MemberRow) bool {
		return !all && m.AddedEpoch <= last.epoch && !slices.Contains(last.again, m.DeviceID)
	}), lists)
	if err != nil {
		return nil, err
	}
	at := listsReadAt{epoch: row.Epoch, full: last.full}
	if all {
		at.full = now
	}
	for _, m := range slices.Concat(unlisted, unanswered) {
		at.again = append(at.again, m.DeviceID)
	}
	d.listsRead.put(row.GroupID, at)
	if inUse > 0 {
		d.log().Info("leaves of devices that their list does not name are left while their session lasts",
			"group", row.GroupID.String()[:8], "leaves", inUse)
	}
	return unlisted, nil
}

// stillUnlisted is those of the unlisted members whose device is unlisted by the list as it is now. It is asked
// with the group's lock held, right before the Removes.
func (d *DS) stillUnlisted(ctx context.Context, unlisted []store.MemberRow) ([]store.MemberRow, error) {
	still, _, _, err := d.judgeListed(ctx, unlisted, userLists{})
	return still, err
}

// judgeListed is which of the members' devices are not listed, for which there is no answer now, and how many are
// not listed but still in use. A list that is missing or does not verify says nothing about a device, and nobody is
// removed for it. A read that fails leaves its own member unanswered; err is the context's alone.
func (d *DS) judgeListed(ctx context.Context, members []store.MemberRow, lists userLists) (unlisted, unanswered []store.MemberRow, inUse int, err error) {
	failed := func(m store.MemberRow, err error) {
		d.log().Error("reading whether a member's device is listed failed; the next reconcile tries it again",
			"group", m.GroupID.String()[:8], "err", err)
		unanswered = append(unanswered, m)
	}
	for _, m := range members {
		if m.RemovedEpoch != nil {
			continue
		}
		if ctx.Err() != nil {
			return nil, nil, 0, ctx.Err()
		}
		device, err := d.opts.Store.GetDevice(ctx, m.DeviceID)
		if errors.Is(err, store.ErrNotFound) {
			continue // nothing to judge it by
		}
		if err != nil {
			failed(m, err)
			continue
		}
		entries, read := lists[device.UserID]
		if !read {
			entries, err = d.opts.DeviceLists.Entries(ctx, nil, device.UserID)
			if ctx.Err() != nil {
				return nil, nil, 0, ctx.Err()
			}
			if errors.Is(err, ErrDeviceListUnavailable) {
				unanswered = append(unanswered, m)
				continue
			}
			if err != nil {
				entries = nil
			}
			lists[device.UserID] = entries
		}
		if entries == nil || auth.ListedForClients(entries, device.ID, device.DSKPub, device.Tier) {
			continue
		}
		used, err := d.inUseSinceBefore(ctx, device)
		if err != nil {
			failed(m, err)
			continue
		}
		if used {
			inUse++
		} else {
			unlisted = append(unlisted, m)
		}
	}
	return unlisted, unanswered, inUse, nil
}

// inUseSinceBefore reports whether an unlisted device has an enrolled session, and its person's newest list is from
// before leaves were judged by it.
func (d *DS) inUseSinceBefore(ctx context.Context, device store.DeviceRow) (bool, error) {
	since, err := d.listsJudgedSince(ctx)
	if err != nil {
		return false, err
	}
	list, err := d.opts.Store.GetDeviceList(ctx, device.UserID)
	if err != nil || list.Created >= since {
		return false, err
	}
	return d.opts.Store.DeviceHasSession(ctx, device.ID, uint8(auth.ScopeEnrolled), d.now())
}

// listsJudgedSince is ListsJudgedSinceKey, which the first call sets.
func (d *DS) listsJudgedSince(ctx context.Context) (int64, error) {
	d.listsRead.mu.Lock()
	defer d.listsRead.mu.Unlock()
	if d.listsRead.since != 0 {
		return d.listsRead.since, nil
	}
	raw, err := d.opts.Store.GetSetting(ctx, ListsJudgedSinceKey)
	if errors.Is(err, store.ErrNotFound) {
		now := d.now()
		raw = strconv.AppendInt(nil, now, 10)
		err = d.opts.Store.PutSetting(ctx, ListsJudgedSinceKey, raw, now)
	}
	if err != nil {
		return 0, err
	}
	since, err := strconv.ParseInt(string(raw), 10, 64)
	if err != nil {
		return 0, fmt.Errorf("ds: %s is not a time", ListsJudgedSinceKey)
	}
	d.listsRead.since = since
	return since, nil
}
