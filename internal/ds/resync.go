package ds

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// ResyncRequest is POST /v1/groups/{id}/resync: [external_commit(bstr), group_info(bstr)].
type ResyncRequest struct {
	ExternalCommit []byte
	GroupInfo      []byte
}

// Resync is an own-leaf external commit: how a device that has fallen out of the epoch returns.
//
// R25 exempts it from invariant 5's freeze, with two guards. First, it is refused when the
// resyncing device is the target of an outstanding non-void instance Remove — otherwise a device
// the instance is evicting could re-add itself forever. Second, the instance re-issues its
// outstanding proposals for the new epoch immediately afterwards, so the freeze that was skipped
// is not lost.
//
// Resync takes the group lock ONCE, for the whole read-guard-commit sequence, which is why it
// calls `commitLocked` rather than `commit`.
//
// Reading the epoch with `d.epochOf` outside the lock and only then calling `d.commit` — which
// takes the lock itself and compares `c.Epoch != row.Epoch` — would let a commit landing between
// the two reads turn a valid resync into a spurious E_COMMIT_CONFLICT, and the device that is
// already out of the epoch is precisely the one that cannot recover from it. `guardResyncTarget`
// would read the group row unlocked too. Every read that feeds commit's epoch comparison happens
// under the same lock acquisition.
func (d *DS) Resync(ctx context.Context, s Session, groupID id.ID, r ResyncRequest) (CommitResult, error) {
	defer d.flushEvictions(ctx, groupID) // after the unlock below: defers run last-in, first-out
	unlock := d.lock(groupID)
	defer unlock()
	return d.resyncLocked(ctx, s, groupID, r)
}

func (d *DS) resyncLocked(ctx context.Context, s Session, groupID id.ID, r ResyncRequest) (CommitResult, error) {
	// A quarantined device neither resyncs nor rejoins (invariant 9; deviation B36's ruling).
	if err := d.refuseQuarantined(ctx, s.DeviceID); err != nil {
		return CommitResult{}, err
	}
	epoch, err := d.epochOf(ctx, groupID)
	if err != nil {
		return CommitResult{}, err
	}
	// A device that holds no leaf has nothing to resync: its external commit is a JOIN
	// (protocol/01 § Joining), which is gated by the channel ACL and is NOT exempt from
	// invariant 5's freeze — R25's exemption exists for "the device that has fallen out of the
	// epoch", and a joiner was never in it. Deviation B36.
	_, leafErr := d.leafOf(ctx, groupID, s.DeviceID)
	var noLeaf *Error
	if leafErr != nil && !errors.As(leafErr, &noLeaf) {
		return CommitResult{}, leafErr // the store failed; that is not an answer about the leaf
	}
	joining := leafErr != nil
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if err != nil {
		return CommitResult{}, err
	}
	// The access is asked for whoever holds a leaf too: one that lost it is owed a Remove, and
	// does not come back before that either.
	if joining || isGovernedGroupKind(row.Kind) {
		ok, err := d.opts.ACL.Eligible(ctx, groupID, s.UserID)
		if err != nil {
			return CommitResult{}, err
		}
		if !ok {
			// E_NOT_FOUND, as every read answers a device the ACL does not admit: a 403 would
			// say the group exists.
			return CommitResult{}, errNotFound("group")
		}
	}
	if err := guardBotTextResync(s, row, joining); err != nil {
		return CommitResult{}, err
	}
	// A closed group takes no commit at all (commit step 1b); it says so before guard 1, so the target
	// of a Remove that stood when the group closed (a call ended bots_only because only a Bot was
	// left to commit it) is told the call is over and registers a fresh group, instead of waiting on
	// E_REMOVE_PENDING for a Remove no commit can ever clear. Nothing more gets through: a closed
	// group refuses every commit. After the ACL's answer above, so a stranger learns nothing more.
	//
	// Unlike commit step 1/1b it also comes before the capability check (lockout review M2), and that
	// order is kept on purpose: commit step 1 checks the capability first because a stale-epoch
	// refusal returns the winning commit and outstanding refs, recovery bytes scoped to the group
	// capability. E_GROUP_CLOSED carries none of them, only that the caller's own call is over, which
	// a member or an eligible joiner may learn whatever its wire version; and commitPreflight runs no
	// capability check for an external commit before its own 1b either.
	if row.ClosedAt != nil {
		return CommitResult{}, errGroupClosed()
	}
	if err := d.guardResyncTarget(ctx, s, groupID, epoch); err != nil {
		return CommitResult{}, err
	}
	if err := d.requireGroupCapability(ctx, s, row); err != nil {
		return CommitResult{}, err
	}
	out, err := d.commitLocked(ctx, s, groupID, CommitRequest{
		Epoch:     epoch,
		Commit:    r.ExternalCommit,
		GroupInfo: r.GroupInfo,
	}, commitOptions{
		external:      true,
		skipFreeze:    !joining,
		joining:       joining,
		handshakeKind: handshakeExternalCommit,
	})
	if err != nil {
		return CommitResult{}, err
	}
	if joining {
		// A join the freeze admitted is invariant 5's nobody-online exception, whose re-issue
		// commit step (9) has already run (`reissueOmitted`). R25's belt-and-braces re-issue
		// below is the resync's own.
		return out, nil //nolint:nilerr // leafErr only records that the device holds no leaf, which is what makes this a join; the store failure case returned above
	}
	// R25's tail: whatever was outstanding is re-issued for the epoch the resync created, and a
	// committer is elected for it.
	//
	// `commitLocked` step (9) already ran `reissueOmitted` for the same epoch — every external
	// commit does — and each of ITS re-issues elects a committer of its own, so on the ordinary
	// path this call finds nothing and does nothing. It is still made, because `reissueOmitted` is
	// keyed on what the commit REFERENCED while this is keyed on what is still outstanding, and
	// because step (9) only LOGS its error: a proposal that survived both is one a freeze would
	// hold on to, and R25's promise is that a resync leaves the freeze intact.
	if err := d.reissueAll(ctx, groupID, out.Epoch); err != nil {
		return CommitResult{}, err
	}
	return out, nil
}

// guardBotTextResync is Bot-channel rule R1 d on POST /v1/groups/{id}/resync (winter follow-ups Task 11, S1). The
// rule's purpose: the managed Bot holds no key material for a text group's channel at a time when that channel is not
// a Bot channel it is in.
//
// What THIS route holds, for a managed Bot session on a text group:
//   - no leaf (a join by external commit): refused, however eligible the Bot is. A mark proposes an Add, and the Add's
//     Welcome is how the Bot comes into a group that already exists.
//   - a leaf held (an own-leaf resync): admitted only while the ACL still admits the Bot, as resyncLocked asks of
//     everybody. For a Bot in a text group that means its channel is still a Bot channel (api.ResolverACL), which
//     closes the window between an unmark and the sync's Remove of the Bot's leaf.
//
// Both refusals are the 404 every read answers a device the ACL does not admit. Human sessions are untouched, and so
// are call groups: the Bot joins a call by external commit (music).
//
// The rule is NOT "a Welcome is the Bot's only way into a text group" on every route. The other ways a Bot leaf comes
// to be in one, and what each holds:
//   - a member commit's Add: the commit-time ACL (checkAddedMember, add_acl; R1 b). This is the Welcome's route.
//   - the Bot's own registration of a channel's first text group: admitted with no Welcome, since the group starts at
//     the Bot's own leaf, but only for a Bot channel the Bot is in. The registration ACL asks the same ACL verdict for
//     the group it would create (api.StructureChannels.MayRegister; fix round 1, M7).
//   - a heal's replayed tail (checkHealedExternalCommit; fix round 1, I4): an Add passes the commit-time ACL as it is
//     replayed, and a Bot's external JOIN into a text group is refused as it is here. A Bot's own-leaf RESYNC is
//     replayed WITHOUT the ACL question this route asks: the tail is history, and refusing a resync this route
//     accepted before an unmark would strand the heal. So a heal can give the Bot back a leaf outside a Bot channel.
//   - a heal's reseed: every leaf's user passes the ACL as the tree is adopted (checkReseededLeaves).
//
// Whatever leaf the Bot holds outside a Bot channel (the replayed resync above, a commit in flight across an unmark)
// is proposed out by the membership sync (api.SyncGroupMembers; R1 c), and until that Remove is committed the Bot is a
// member like any other.
func guardBotTextResync(s Session, row store.GroupRow, joining bool) error {
	if s.Bot != nil && row.Kind == groupKindText && joining {
		return errNotFound("group")
	}
	return nil
}

// checkExternalCommitEpoch answers an external commit built for an epoch other than the group's
// before the commit is read. /resync takes no epoch from the client (the commit is compared with
// the group's own), so commitPreflight's one-commit-per-epoch check, which answers a stale member
// commit 409 E_COMMIT_CONFLICT, never fires here; without this the parse refuses a stale external
// commit as "structural" (openmls's WrongEpoch), a rule the client must not retry, although the
// commit was only built before another commit landed (two devices joining at once, a member's commit
// between the joiner's GroupInfo read and its upload). A stale one is rule "epoch", errCommitInvalid's
// timing contract: the client stages again on the group as it is now. No conflict metadata is
// returned: the uploader may hold no leaf. One for an epoch the group has not reached is
// "epoch_ahead", as commitPreflight answers it. A message whose framing this cannot read is left to
// the parse. It is commitLocked's step (2) for an external commit, so it runs after the membership
// answer and the closed-group answer (protocol/02: a closed group is 409 E_GROUP_CLOSED "before the
// epoch check"), and before the freeze and the parse.
func checkExternalCommitEpoch(msg []byte, groupEpoch uint64) *Error {
	epoch, ok := publicMessageEpoch(msg)
	if !ok || epoch == groupEpoch {
		return nil
	}
	if epoch > groupEpoch {
		return errCommitInvalid("epoch_ahead",
			fmt.Sprintf("the commit is for epoch %d; this instance is at %d", epoch, groupEpoch))
	}
	return errCommitInvalid("epoch", "the group changed while this commit was being prepared")
}

// publicMessageEpoch reads the epoch of an MLSMessage carrying a PublicMessage (RFC 9420 §6:
// uint16 version, uint16 wire_format = 1, then FramedContent's opaque group_id<V> and uint64
// epoch). The length is a §2.1.2 variable-length integer of 1, 2 or 4 bytes.
func publicMessageEpoch(msg []byte) (uint64, bool) {
	const mls10, publicMessage = 1, 1
	if len(msg) < 5 || binary.BigEndian.Uint16(msg) != mls10 || binary.BigEndian.Uint16(msg[2:]) != publicMessage {
		return 0, false
	}
	rest := msg[4:]
	var n, width int
	switch rest[0] >> 6 {
	case 0:
		n, width = int(rest[0]), 1
	case 1:
		if len(rest) < 2 {
			return 0, false
		}
		n, width = int(binary.BigEndian.Uint16(rest)&0x3fff), 2
	case 2:
		if len(rest) < 4 {
			return 0, false
		}
		n, width = int(binary.BigEndian.Uint32(rest)&0x3fffffff), 4
	default:
		return 0, false
	}
	rest = rest[width:]
	if len(rest) < n+8 {
		return 0, false
	}
	return binary.BigEndian.Uint64(rest[n:]), true
}

// guardResyncTarget refuses a resync — and a heal, which runs it at the restored epoch — by the
// target of an outstanding non-void instance Remove: by the device the Remove recorded, or by the
// leaf the device holds in mls_members. The refusal is 409 E_REMOVE_PENDING, "you are being removed"
// (errRemoveTarget): its own code, so a call client that rejoins while its leave's Remove stands
// waits for exactly this refusal and fails at once on any other 403 (the task 10 fix round).
func (d *DS) guardResyncTarget(ctx context.Context, s Session, groupID id.ID, epoch uint64) error {
	rows, err := d.opts.Store.ListProposals(ctx, groupID, epoch, false)
	if err != nil {
		return err
	}
	// The resyncing device may have no current leaf at all — that is the ordinary case, and why
	// it is resyncing — so a leaf lookup that fails is not an error here, only a clause that does
	// not apply.
	leaf, leafErr := d.leafOf(ctx, groupID, s.DeviceID)
	for _, p := range rows {
		if p.Origin != 0 || p.VoidAt != nil || p.Kind != uint8(mlswasi.ProposalRemove) {
			continue
		}
		if p.TargetDevice != nil && *p.TargetDevice == s.DeviceID {
			return errRemoveTarget()
		}
		if leafErr == nil && p.TargetLeaf != nil && *p.TargetLeaf == leaf {
			return errRemoveTarget()
		}
	}
	return nil
}

// checkExternalCommitScope is the third clause of invariant 4 for external commits: an external
// commit may Remove only the joiner's own previous leaf.
func (d *DS) checkExternalCommitScope(ctx context.Context, groupID id.ID, s Session, applied []mlswasi.AppliedProposal) error {
	for _, a := range applied {
		if a.Kind != mlswasi.ProposalRemove || a.TargetLeaf == nil {
			continue
		}
		device, err := d.deviceOfLeaf(ctx, groupID, *a.TargetLeaf)
		if err != nil {
			return err
		}
		if device != s.DeviceID {
			return errCommitInvalid("external_commit_remove_scope",
				"an external commit may only Remove the joining device's own previous leaf")
		}
	}
	return nil
}

// checkExternalCommitReplacesOwnLeaf is one device, one leaf (finding G1 of the second hardening
// review): an external commit by a device that already holds a leaf must remove every leaf that
// device holds, or the device ends with two leaves and the new one is a second identity beside the
// old. The device's leaves are the mls_members rows written from the pre-commit tree's own
// credentials, never anything the request names; the joiner is the session's device, which
// checkExternalJoiner then requires the new leaf to name. OpenMLS lets an external commit remove one
// leaf, so a device holding two can never pass. The core's public group applies the same rule in
// Process (`leaf_credentials_unchanged`), so this is the delivery service's own statement of it,
// under the joiner's rule name.
func (d *DS) checkExternalCommitReplacesOwnLeaf(ctx context.Context, groupID id.ID, s Session, applied []mlswasi.AppliedProposal) error {
	removed := make(map[uint32]struct{}, len(applied))
	for _, a := range applied {
		if a.Kind == mlswasi.ProposalRemove && a.TargetLeaf != nil {
			removed[*a.TargetLeaf] = struct{}{}
		}
	}
	members, err := d.opts.Store.ListMembers(ctx, groupID)
	if err != nil {
		return err
	}
	for _, m := range members {
		if m.RemovedEpoch != nil || m.DeviceID != s.DeviceID {
			continue
		}
		if _, ok := removed[m.LeafIndex]; !ok {
			return errCommitInvalid("external_joiner",
				"an external commit must remove the leaf its device already holds (one device, one leaf)")
		}
	}
	return nil
}

// reissueAll re-issues every non-void instance proposal still outstanding at the epoch the resync
// replaced, for the new one, and elects a committer for what it re-issued.
//
// It is the belt-and-braces half of R25's tail. `commitLocked` step (9) already ran
// `reissueOmitted` over the same rows, and every re-issue there goes through
// `storeInstanceProposal`, which ends in `RequestCommit` — so on the ordinary path this loop finds
// nothing, and its only remaining job is to catch the case where step (9) logged an error instead
// of finishing.
//
// THE ELECTION IS CONDITIONAL ON THE LOOP, and that is not a micro-optimisation. `RequestCommit`
// -> `beginRound` ADVANCES the round and picks the next untried candidate, so calling it for work
// nobody re-issued fires one extra round that skips past the lowest-index online device invariant
// 7 names, and invalidates the round the candidate step (9) just elected was told to ack.
func (d *DS) reissueAll(ctx context.Context, groupID id.ID, epoch uint64) error {
	if epoch == 0 {
		return nil
	}
	rows, err := d.opts.Store.ListProposals(ctx, groupID, epoch-1, false)
	if err != nil {
		return err
	}
	reissued := false
	var failed []error
	for _, r := range rows {
		if r.Origin != 0 || r.VoidAt != nil {
			continue
		}
		done, err := d.reissueOrDrop(ctx, groupID, r)
		if err != nil {
			failed = append(failed, err)
		}
		reissued = reissued || done
	}
	if reissued {
		failed = append(failed, d.RequestCommit(ctx, groupID))
	}
	return errors.Join(failed...)
}

// epochOf is the group's epoch as SQL holds it — R12's record. It is a hard error rather than a
// zero default: a zero epoch fed to commit's `c.Epoch != row.Epoch` comparison would answer
// E_COMMIT_CONFLICT for a group that does not exist, which is a refusal the client cannot act on.
func (d *DS) epochOf(ctx context.Context, groupID id.ID) (uint64, error) {
	row, err := d.opts.Store.GetGroup(ctx, groupID)
	if errors.Is(err, store.ErrNotFound) {
		return 0, errNotFound("group")
	}
	if err != nil {
		return 0, err
	}
	return row.Epoch, nil
}
