package api_test

import (
	"context"
	"errors"
	"net/http"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// TestADeletionLooksAgainUnderTheLock: the proofs are good, and then, before the deletion has the person's row, something
// they stood on changes. The person who changes the password in fright is in time as long as nothing is deleted.
func TestADeletionLooksAgainUnderTheLock(t *testing.T) {
	const phc = "$argon2id$v=19$m=8,t=1,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA"
	type change func(ctx context.Context, repo store.Repository, user, community id.ID, now int64) error
	for name, c := range map[string]struct {
		change change
		status int
		code   string
		noHold bool // the request does not hold the person's row
	}{
		"nothing": {func(context.Context, store.Repository, id.ID, id.ID, int64) error { return nil }, http.StatusNoContent, "", false},
		"the password is changed": {func(ctx context.Context, repo store.Repository, user, _ id.ID, now int64) error {
			return repo.ChangePasswordCredential(ctx, user, phc, now)
		}, http.StatusForbidden, "E_STEP_UP", false},
		"the backup codes are replaced": {func(ctx context.Context, repo store.Repository, user, _ id.ID, now int64) error {
			return repo.PutRecoveryCodes(ctx, user, [][]byte{make([]byte, 32)}, now)
		}, http.StatusForbidden, "E_STEP_UP", false},
		"the operator resets the factors": {func(ctx context.Context, repo store.Repository, user, _ id.ID, _ int64) error {
			return errors.Join(repo.DeleteTOTP(ctx, user), repo.DeleteWebauthnCredentialsByUser(ctx, user), repo.SetFactorOwed(ctx, user, true))
		}, http.StatusForbidden, "E_STEP_UP", false},
		"the sessions are ended": {func(ctx context.Context, repo store.Repository, user, _ id.ID, _ int64) error {
			_, err := repo.DeleteSessionsByUser(ctx, user)
			return err
		}, http.StatusUnauthorized, "E_UNAUTHENTICATED", false},
		"another device revokes this one": {func(ctx context.Context, repo store.Repository, user, _ id.ID, now int64) error { // auth.Sessions.RevokeDevice
			devices, err := repo.ListDevicesByUser(ctx, user)
			if err != nil {
				return err
			}
			err = repo.RevokeDevice(ctx, devices[0].ID, now)
			_, gone := repo.DeleteSessionsByDevice(ctx, devices[0].ID)
			return errors.Join(err, gone)
		}, http.StatusUnauthorized, "E_UNAUTHENTICATED", true},
		"the operator disables the account": {func(ctx context.Context, repo store.Repository, user, _ id.ID, now int64) error {
			return repo.SetUserDisabled(ctx, user, &now)
		}, http.StatusUnauthorized, "E_UNAUTHENTICATED", false},
		"a community is handed to the person": {func(ctx context.Context, repo store.Repository, user, community id.ID, _ int64) error {
			return repo.SetCommunityOwner(ctx, community, user)
		}, http.StatusForbidden, "E_FORBIDDEN", false},
	} {
		// The change is there when the deletion begins, or it is not committed yet and the deletion has to wait for it.
		for when, underWay := range map[string]bool{"before": false, "under way": true} {
			t.Run(name+", "+when, func(t *testing.T) {
				for engine, repo := range policyEngines(t) {
					t.Run(engine, func(t *testing.T) {
						h, d, hook := newPasskeyAPIOn(t, repo, "", true, nil)
						s := settle(t, h, d)
						community := seedBotCommunity(t, d, newOwner(t, d))
						now := d.Clock.Now().Unix()
						if err := repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: community, UserID: s.user.ID, Joined: now}); err != nil {
							t.Fatalf("PutMember: %v", err)
						}
						advance(t, d, api.DeletionFactorAge)
						tokens := []string{s.byPassword(t), s.byCode(t)}
						closed := 0
						d.Sessions.OnRevoke = func(id.ID) { closed++ }

						done := make(chan error, 1)
						hook.arm(func() {
							held := make(chan struct{})
							go func() {
								done <- repo.Tx(context.Background(), func(tx store.Repository) error {
									var err error
									if !c.noHold {
										err = tx.LockUser(context.Background(), s.user.ID) // auth.HoldCaller
									}
									if err == nil {
										err = c.change(context.Background(), tx, s.user.ID, community, d.Clock.Now().Unix())
									}
									close(held)
									if underWay {
										time.Sleep(200 * time.Millisecond)
									}
									return err
								})
							}()
							<-held
							if !underWay {
								done <- <-done // committed
							}
						})
						rec := deleteMe(t, h, s.token, tokens...)
						if err := <-done; err != nil {
							t.Fatalf("the change: %v", err)
						}

						user, err := repo.GetUser(t.Context(), s.user.ID)
						if err != nil {
							t.Fatalf("GetUser: %v", err)
						}
						if c.code == "" {
							if rec.Code != c.status || user.DeletedAt == nil || closed == 0 {
								t.Fatalf("the control = %d (%x), deleted %v", rec.Code, rec.Body.Bytes(), user.DeletedAt != nil)
							}
							return
						}
						if rec.Code != c.status || errorCode(t, rec) != c.code {
							t.Errorf("the deletion = %d (%x), want %d %s", rec.Code, rec.Body.Bytes(), c.status, c.code)
						}
						if user.DeletedAt != nil {
							t.Error("the account is deleted")
						}
						if closed != 0 {
							t.Error("the refused deletion closed connections")
						}
						devices, err := repo.ListDevicesByUser(t.Context(), s.user.ID)
						if err != nil || len(devices) == 0 || (devices[0].RevokedAt != nil) != c.noHold {
							t.Errorf("a device is gone or revoked (%d devices, %v)", len(devices), err)
						}
						if _, err := repo.GetMember(t.Context(), community, s.user.ID); err != nil {
							t.Errorf("the membership: %v", err)
						}
					})
				}
			})
		}
	}
}

func newOwner(t *testing.T, d api.Deps) id.ID {
	t.Helper()
	owner, _, _ := seedAPISession(t, d)
	return owner.ID
}
