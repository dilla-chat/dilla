package ops

import (
	"context"
	"errors"
	"fmt"
	"slices"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

type DeleteAccountOptions struct {
	Actor *id.ID // nil: the operator
	// LeaveOwned deletes the account of an owner too. Without it an owner gets *OwnsCommunitiesError.
	LeaveOwned bool
	// OnlyDeleted refuses a live account with ErrNotDeleted: the caller finishes deletions and never begins one.
	OnlyDeleted bool
	// Check refuses the deletion with its error, and nothing is changed. It runs inside the transaction once everything is
	// held that the deletion waits for, the person's row and the devices, and before the account and its sessions go. What
	// it reads through tx about the sign-in cannot change before the commit.
	Check func(ctx context.Context, tx store.Repository) error
}

type DeleteAccountResult struct {
	Revoked     []id.ID // devices revoked by this call
	Communities []id.ID // memberships ended by this call
	Owned       []id.ID // communities left without an owner (LeaveOwned)
}

// OwnsCommunitiesError refuses to delete an owner's account. The text counts the communities; which ones they are is
// for the caller to show, not for a log.
type OwnsCommunitiesError struct{ Communities []id.ID }

func (e *OwnsCommunitiesError) Error() string {
	return fmt.Sprintf("the account owns communities (%d)", len(e.Communities))
}

// ErrBotAccount refuses to delete a managed Bot's account: that ends with its installation.
var ErrBotAccount = errors.New("a Bot's account is removed with its installation")

// ErrNotDeleted refuses to finish the deletion of an account that was never deleted (DeleteAccountOptions.OnlyDeleted).
var ErrNotDeleted = errors.New("the account is not deleted")

// errJoinedMeanwhile: a join committed while the deletion was waiting for the communities it knew of.
var errJoinedMeanwhile = errors.New("the account joined a community during its deletion")

// MayDeleteAccount returns what refuses the deletion of the account as things are: ErrBotAccount or an
// *OwnsCommunitiesError. A caller that asks the person for proofs asks this first. DeleteAccount decides, under its locks.
func MayDeleteAccount(ctx context.Context, repo store.Repository, uid id.ID) error {
	user, err := repo.GetUser(ctx, uid)
	if err != nil {
		return err
	}
	if user.Kind == 1 {
		return ErrBotAccount
	}
	communities, err := repo.ListCommunitiesForUser(ctx, uid)
	if err != nil {
		return err
	}
	var owned []id.ID
	for _, c := range communities {
		if c.Owner == uid {
			owned = append(owned, c.ID)
		}
	}
	if len(owned) > 0 {
		return &OwnsCommunitiesError{Communities: owned}
	}
	return nil
}

// DeleteAccount deletes an account in one transaction. On an account that is already deleted it finishes what is
// left (devices, memberships, sign-in secrets, personal traces, admin invites), keeps the first deleted_at and writes an audit row only if it changed
// something. A device it revokes gets now as its time, so never a time before deleted_at.
//
// The username stays taken, the signed device lists stay readable (what the devices signed must still check), and so
// do the person's rows in direct messages: the other people there keep the conversation. The leaves in the encrypted
// groups go after the commit, because the devices are revoked: the caller proposes that, or the sweep does. What stays
// in which table, and why, is the list in person_columns_test.go.
func DeleteAccount(ctx context.Context, repo store.Repository, uid id.ID, now int64, o DeleteAccountOptions) (DeleteAccountResult, error) {
	for {
		var res DeleteAccountResult
		err := repo.Tx(ctx, func(tx store.Repository) error {
			var err error
			res, err = deleteAccount(ctx, tx, uid, now, o)
			return err
		})
		switch {
		case err == nil:
			return res, nil
		case !errors.Is(err, errJoinedMeanwhile):
			return DeleteAccountResult{}, fmt.Errorf("ops: delete an account: %w", err)
		}
		// Once more, now with that community. Each turn needs a new join to succeed in a short moment.
	}
}

// deleteAccount is DeleteAccount inside tx. The order in which it takes locks is what keeps two transactions on
// Postgres from waiting for each other:
//
//  1. The person's row, with LockUser. No device can be added from here on. A ban or a join holds its community and
//     then writes a row that names the person; this lock lets that pass, where the stronger one would not.
//  2. The communities, in id order, as every deletion does.
//  3. The person's row, with the lock that nothing passes. It waits for what is being written about the person, such as
//     a join, and stops more from being written.
//  4. The devices. Everything that holds the person and a device takes the person first (auth, internal/ds), so they
//     come after 3: held before it, they block a transaction that 3 waits for.
//
// The caller's check comes after all of them. A change of the sign-in or a disabling waits for the person's row, but the
// revocation of a device holds only that device: a check before 4 would not see one that is under way. A plain sign-out holds
// neither, and one that commits after the check goes unseen (internal/api, ProveDeletion, says why that may be).
func deleteAccount(ctx context.Context, tx store.Repository, uid id.ID, now int64, o DeleteAccountOptions) (DeleteAccountResult, error) {
	var res, none DeleteAccountResult
	if err := tx.LockUser(ctx, uid); err != nil {
		return none, err
	}
	user, err := tx.GetUser(ctx, uid)
	if err != nil {
		return none, err
	}
	if user.Kind == 1 {
		return none, ErrBotAccount
	}
	if o.OnlyDeleted && user.DeletedAt == nil {
		return none, ErrNotDeleted
	}
	locked, owned, err := lockCommunitiesOf(ctx, tx, uid)
	if err != nil {
		return none, err
	}
	if len(owned) > 0 && !o.LeaveOwned {
		return none, &OwnsCommunitiesError{Communities: owned}
	}
	res.Owned = owned

	if err := tx.LockUserForDeviceRegistration(ctx, uid); err != nil {
		return none, err
	}
	current, err := tx.ListCommunitiesForUser(ctx, uid)
	if err != nil {
		return none, err
	}
	for _, c := range current {
		if !slices.Contains(locked, c.ID) {
			return none, errJoinedMeanwhile
		}
	}

	if res.Revoked, err = revokeLiveDevices(ctx, tx, uid, now); err != nil {
		return none, err
	}
	if o.Check != nil {
		if err := o.Check(ctx, tx); err != nil {
			return none, err
		}
	}
	if user.DeletedAt == nil {
		if err := tx.TombstoneUser(ctx, uid, now); err != nil {
			return none, err
		}
	}
	if user.DisabledAt == nil {
		if err := tx.SetUserDisabled(ctx, uid, &now); err != nil {
			return none, err
		}
	}
	sessions, err := tx.DeleteSessionsByUser(ctx, uid)
	if err != nil {
		return none, err
	}
	for _, community := range locked {
		was, err := EndMembership(ctx, tx, community, uid, now)
		if err != nil {
			return none, err
		}
		if was {
			res.Communities = append(res.Communities, community)
		}
	}
	secrets, err := tx.DeleteSignInSecrets(ctx, uid)
	if err != nil {
		return none, err
	}
	traces, err := tx.DeletePersonalTraces(ctx, uid)
	if err != nil {
		return none, err
	}
	// An invite that makes an instance admin is a way in, not a record: whoever got hold of an admin's account could have
	// made one. The person's other invites are the community's, and stay.
	invites, err := tx.RevokeAdminInvitesBy(ctx, uid, now)
	if err != nil {
		return none, err
	}
	if user.DeletedAt != nil && len(res.Revoked) == 0 && len(res.Communities) == 0 && sessions+secrets+traces+invites == 0 {
		return res, nil
	}
	return res, tx.Audit(ctx, store.AuditRow{
		Actor: o.Actor, Action: "user.delete", Target: uid.String(),
		Detail: fmt.Sprintf("%d devices, %d communities, %d sign-in secrets", len(res.Revoked), len(res.Communities), secrets), At: now,
	})
}

// lockCommunitiesOf locks the live communities the person is in, in id order, and returns them and those the person
// owns. The owner is read under the lock: a hand-over may have committed while this waited for it.
func lockCommunitiesOf(ctx context.Context, tx store.Repository, uid id.ID) (locked, owned []id.ID, err error) {
	communities, err := tx.ListCommunitiesForUser(ctx, uid) // by id
	if err != nil {
		return nil, nil, err
	}
	for _, c := range communities {
		err := tx.LockCommunity(ctx, c.ID)
		if errors.Is(err, store.ErrNotFound) {
			continue // deleted while this waited
		}
		if err != nil {
			return nil, nil, err
		}
		row, err := tx.GetCommunity(ctx, c.ID)
		if err != nil {
			return nil, nil, err
		}
		locked = append(locked, c.ID)
		if row.Owner == uid {
			owned = append(owned, c.ID)
		}
	}
	return locked, owned, nil
}
