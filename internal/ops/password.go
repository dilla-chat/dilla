package ops

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// PasswordResetLife is how long a password that the host made works.
const PasswordResetLife = 24 * time.Hour

// ErrNoPassword is ResetPassword's refusal for an account that never had a password. Making one would add a way in.
var ErrNoPassword = errors.New("the account has no password")

// ResetPassword puts phc, the hash of a one-time password, in the place of uid's own (protocol/09 § Admin). The old one
// stops at once, and so does an earlier one-time password. All that this one does is let the person choose a new password,
// after the second factor.
//
// It takes the user lock that every write of a password takes, so of a new password on its way and this one the later
// holds. The audit row and the change that the person's devices show are written with it. The sessions stay: that somebody
// forgot a password says nothing against their devices, and a device makes itself a new session with its key anyway.
func ResetPassword(ctx context.Context, repo store.Repository, uid id.ID, phc string, now int64) error {
	err := repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockUserForDeviceRegistration(ctx, uid); err != nil {
			return err
		}
		user, err := tx.GetUser(ctx, uid)
		if err != nil {
			return err
		}
		if user.DeletedAt != nil { // nothing would delete what is written about the person now
			return store.ErrNotFound
		}
		switch err := tx.ResetPasswordCredential(ctx, uid, phc, now, now+int64(PasswordResetLife/time.Second)); {
		case errors.Is(err, store.ErrNotFound):
			return ErrNoPassword
		case err != nil:
			return err
		}
		if _, err := tx.AddSignInChange(ctx, store.SignInChangeRow{UserID: uid, Kind: store.SignInPasswordReset, At: now}); err != nil {
			return err
		}
		return tx.Audit(ctx, store.AuditRow{Action: "user.password_reset", Target: uid.String(), At: now})
	})
	if err != nil {
		return fmt.Errorf("ops: reset the password of %s: %w", uid, err)
	}
	return nil
}
