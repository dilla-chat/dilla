package ds

import (
	"context"
	"slices"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// reconcilePage is how many open groups one sweep tick reconciles. The sweeper ticks every minute
// and the reconcile asks the ACL once per distinct user of each group, so it walks the open groups
// a page per tick, resuming where the last tick stopped, rather than the whole instance every
// minute.
const reconcilePage = 64

// reconcileOwedFirst is how many of them can be groups that are known to owe a revoked device its Remove. The rest is
// for the walk: a group that cannot take its Remove stays on that list, and must not stop the walk. Half each, so that the
// walk, which alone finds a member who lost access, is never more than twice as slow.
const reconcileOwedFirst = 32

// reconcileLeaves is the backstop for a membership change whose Removes were never issued (fix
// wave C3). A kick, a ban or a leave commits first and proposes its Removes afterwards; if that
// second half dies — a crash, a fault in the middle of the loop — nothing else re-drives it: the
// ACL gates only Adds and joins, commit and upload check only leaf currency, and the inactivity
// sweep skips active devices.
//
// Each tick begins with the groups of deleted accounts and then of the devices revoked last (ListGroupsOwedARemove). This is how a deletion or a
// revocation by another process, such as `dillad admin user delete`, reaches its groups in the first tick after it, however many
// groups the instance has. What they are owed is decided below, as for every other group.
//
// Then the tick takes the next page of open text, call and assets
// groups (an assets group's rule: the community no longer admits the user, spec § 1) and,
// in each, proposes an instance Remove for every live leaf whose user the ACL no longer admits and
// that no outstanding INSTANCE Remove already targets. A member's own Remove of the leaf does not
// count: a member proposal never stands in for an instance proposal.
//
// A group the ACL admits nobody to is left alone: it is the leftover of a deleted channel whose
// Close was lost, and emptying it leaf by leaf would only queue Removes nobody could commit.
// An epoch-unknown group is skipped too: it heals first.
//
// THE BARRED DEVICES (R-2 of the DS re-review). In every open text and call group (DMs included), a
// live leaf whose DEVICE is quarantined or revoked, or whose account is deleted, is owed an instance
// Remove whatever the ACL says of its user, and this pass is the durable source of it. Pairing and interaction groups carry no
// external sender (protocol/01 § External senders), so their members reject an instance Remove and
// the guest refuses to issue one: they are not asked (M-1 of the integration re-review), and their
// own members remove a revoked device (01, member Removes: a device revocation). A fork quorum
// fires once and proposes once; nothing proposes a revoked device's removal at all (revocation closes its sockets and cuts it
// from calls, and the user-level ACL still admits its user); and a heal can drop a restored
// Remove whose re-issue failed, or orphan it in a crash before the carry. One query per group
// (ListBarredMembers), and the Remove is bound to the device and deduped like every other.
//
// THE UNLISTED DEVICES. A live leaf whose device its person's newest list does not name as it is, is owed one
// too (unlisted.go), at most maxEndedRemovals of them in one commit.
func (d *DS) reconcileLeaves(ctx context.Context) (int, error) {
	d.reconcileMu.Lock()
	after := d.reconcileAfter
	d.reconcileMu.Unlock()

	owed, err := d.opts.Store.ListGroupsOwedARemove(ctx, reconcileOwedFirst)
	if err != nil {
		return 0, err
	}
	page := reconcilePage - len(owed)
	groups, err := d.opts.Store.ListOpenGroups(ctx, after, int32(page)) //nolint:gosec // G115: 32 to 64
	if err != nil {
		return 0, err
	}
	next := id.ID{} // a short page wraps the walk back to the start
	if len(groups) == page {
		next = groups[len(groups)-1].GroupID
	}
	if _, err := d.listsJudgedSince(ctx); err != nil { // the first reconcile sets it
		return 0, err
	}
	lists := userLists{}
	// Those whose lists were read longest ago come first: unlistedReads may not reach all of a page.
	slices.SortStableFunc(groups, func(a, b store.GroupRow) int {
		return d.listsRead.fullAt(a.GroupID).Compare(d.listsRead.fullAt(b.GroupID))
	})
	// The groups owed a Remove first, without a read of their lists, then the walk's page. The owed list is no check
	// of its own: it only brings those groups forward, and the walk, which reads the lists, reaches them too.
	type dueGroup struct {
		id       id.ID
		unlisted []store.MemberRow
	}
	due := make([]dueGroup, 0, len(owed)+len(groups))
	for _, g := range owed {
		due = append(due, dueGroup{id: g})
	}
	for _, g := range groups {
		if g.EpochUnknown || !isGovernedGroupKind(g.Kind) {
			continue
		}
		// Without the group's lock: reading a large group's lists takes a while.
		var unlisted []store.MemberRow
		if len(lists) < unlistedReads {
			if unlisted, err = d.unlistedLeaves(ctx, g, lists); err != nil {
				d.log().Error("reading the device lists of a group's members failed",
					"group", g.GroupID.String()[:8], "err", err)
			}
		}
		due = append(due, dueGroup{id: g.GroupID, unlisted: unlisted})
	}
	proposed := 0
	for _, g := range due {
		groupID := g.id
		unlock := d.lock(groupID)
		// Every group in due is one the instance governs: ListGroupsOwedARemove lists only those, and the walk's are
		// filtered above.
		n, err := d.reconcileGroupLocked(ctx, groupID, true, g.unlisted)
		unlock()
		proposed += n
		if err != nil {
			if ctx.Err() != nil {
				return proposed, ctx.Err()
			}
			d.log().Error("reconciling a group's leaves with its ACL failed",
				"group", groupID.String()[:8], "err", err)
		}
	}
	d.reconcileMu.Lock()
	d.reconcileAfter = next
	d.reconcileMu.Unlock()
	return proposed, nil
}

// leafHoldersEligible is the ACL's verdict for every user holding a live leaf in members: one
// question per group from a BatchACL, one per distinct user otherwise.
func (d *DS) leafHoldersEligible(ctx context.Context, groupID id.ID, members []store.MemberRow) (map[id.ID]bool, error) {
	var users []id.ID
	seen := map[id.ID]bool{}
	for _, m := range members {
		if m.RemovedEpoch == nil && !seen[m.UserID] {
			seen[m.UserID] = true
			users = append(users, m.UserID)
		}
	}
	return d.eligibleUsers(ctx, groupID, users)
}

// reconcileGroupLocked is reconcileLeaves for one text, call or assets group, with its lock held. It first
// voids the outstanding Adds no commit could carry (VoidIneligibleAdds), so
// the Removes it issues land in a group that can commit them, proposes a Remove for every leaf
// whose user the ACL no longer admits, one for every leaf whose device is quarantined or
// revoked, and one for each of unlisted. Without acl (a pairing or interaction group, which carries no external sender) it
// proposes nothing. It elects one committer for the whole batch.
func (d *DS) reconcileGroupLocked(ctx context.Context, groupID id.ID, acl bool, unlisted []store.MemberRow) (int, error) {
	if !acl {
		return 0, nil
	}
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if err != nil {
		return 0, err
	}
	if row.ClosedAt != nil || row.EpochUnknown {
		return 0, nil
	}
	targets, err := d.opts.Store.ListBarredMembers(ctx, groupID)
	if err != nil {
		return 0, err
	}
	owed, err := d.aclRemovesOwed(ctx, groupID)
	if err != nil {
		return 0, err // cannot answer: remove nobody
	}
	// Those over the bound follow once a commit has taken these.
	unlisted, err = d.stillUnlisted(ctx, unlisted[:min(len(unlisted), maxEndedRemovals)])
	if err != nil {
		return 0, err
	}
	targets = slices.Concat(targets, owed, unlisted)
	if len(targets) == 0 {
		return 0, nil
	}
	// A leaf with a non-void INSTANCE Remove outstanding gets no second one, which would leave the first
	// unreferenced (askRemoveLocked). A member's own self-Remove is not counted. It is not mandatory for a commit,
	// freezes nothing and elects nobody, so a member who lost access and keeps one posted would
	// otherwise never be removed; the instance's Remove is issued on top of it, OpenMLS keeps the
	// later of two Removes of one leaf, and the commit applies the instance's.
	release := d.suppressElections(groupID)
	proposed := 0
	for _, m := range targets {
		// Bound to the device the read named; the read was under this lock, so it still holds the
		// leaf, and the binding is what lets a voided Remove of it be re-armed (DS-1).
		asked, err := d.askRemoveLocked(ctx, groupID, row.Epoch, m.LeafIndex, &m.DeviceID, id.New(), nil)
		if err != nil {
			if ctx.Err() != nil {
				release()
				return proposed, ctx.Err()
			}
			d.log().Warn("a reconcile Remove was refused", "group", groupID.String()[:8],
				"leaf", m.LeafIndex, "err", err)
			continue
		}
		if !asked {
			continue // one stands: a leaf both barred and ineligible is proposed once
		}
		d.log().Info("reconcile: proposed a Remove for a leaf whose device is barred or whose user lost access",
			"group", groupID.String()[:8], "leaf", m.LeafIndex)
		proposed++
	}
	release()
	if proposed > 0 {
		if err := d.RequestCommit(ctx, groupID); err != nil {
			d.log().Error("electing a committer for reconcile Removes failed",
				"group", groupID.String()[:8], "err", err)
		}
	}
	return proposed, nil
}

// aclRemovesOwed is the leaves of a text or call group whose user the ACL no longer admits, after
// voiding the outstanding Adds no commit could carry. A group the ACL admits nobody to owes none:
// it is the leftover of a deleted channel whose Close was lost.
func (d *DS) aclRemovesOwed(ctx context.Context, groupID id.ID) ([]store.MemberRow, error) {
	if _, err := d.voidIneligibleAddsLocked(ctx, groupID); err != nil {
		return nil, err
	}
	members, err := d.opts.Store.ListMembers(ctx, groupID)
	if err != nil {
		return nil, err
	}
	eligible, err := d.leafHoldersEligible(ctx, groupID, members)
	if err != nil {
		return nil, err
	}
	anyEligible := false
	for _, ok := range eligible {
		anyEligible = anyEligible || ok
	}
	if !anyEligible {
		return nil, nil
	}
	var owed []store.MemberRow
	for _, m := range members {
		if m.RemovedEpoch == nil && !eligible[m.UserID] {
			owed = append(owed, m)
		}
	}
	return owed, nil
}
