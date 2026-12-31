package ops_test

import (
	"errors"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestResetPasswordReplacesThePasswordAndKeepsTheRest(t *testing.T) {
	h := newOpsHarness(t)
	ctx := t.Context()
	uid, devices := seedFactorUser(t, h)
	now := h.Clock.Now().Unix()
	if err := h.Repo.PutPasswordCredential(ctx, uid, "their own", now-10); err != nil {
		t.Fatalf("PutPasswordCredential: %v", err)
	}
	for i, phc := range []string{"the first", "the second"} {
		at := now + int64(i)
		if err := ops.ResetPassword(ctx, h.Repo, uid, phc, at); err != nil {
			t.Fatalf("ResetPassword: %v", err)
		}
		row, err := h.Repo.GetPassword(ctx, uid)
		if err != nil || row.PHC != phc || row.ResetExpires == nil || *row.ResetExpires != at+24*3600 {
			t.Errorf("stored %+v (%v), want %s for 24 hours", row, err, phc)
		}
	}
	if at, err := h.Repo.GetPasswordChangedAt(ctx, uid); err != nil || at != nil {
		t.Errorf("the reset counts as a change by the person: %v (%v)", at, err)
	}
	for _, d := range devices {
		if n, err := h.Repo.CountSessionsByDevice(ctx, d); err != nil || n != 1 {
			t.Errorf("device %s keeps %d sessions (%v), want 1", d, n, err)
		}
	}
	if u, err := h.Repo.GetUser(ctx, uid); err != nil || u.FactorOwed {
		t.Errorf("the account owes a factor (%v)", err)
	}
	if _, err := h.Repo.GetTOTP(ctx, uid); err != nil {
		t.Errorf("the reset took the authenticator: %v", err)
	}
	changes, err := h.Repo.ListSignInChanges(ctx, uid, 10)
	if err != nil || len(changes) != 2 || changes[0].Kind != store.SignInPasswordReset || changes[0].DeviceID != nil || changes[0].At != now+1 {
		t.Errorf("listed %+v (%v), want two resets by the host", changes, err)
	}
	audit, err := h.Repo.ListAudit(ctx, 0, 100)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	rows := slices.DeleteFunc(audit, func(a store.AuditRow) bool { return a.Action != "user.password_reset" })
	if len(rows) != 2 || rows[0].Target != uid.String() || rows[0].Actor != nil || rows[0].Detail != "" {
		t.Errorf("audited as %+v, want two rows that name the account and nothing else", rows)
	}
	// A password that the person chooses has no end.
	if err := h.Repo.ChangePasswordCredential(ctx, uid, "chosen", now+2); err != nil {
		t.Fatalf("ChangePasswordCredential: %v", err)
	}
	if row, err := h.Repo.GetPassword(ctx, uid); err != nil || row.ResetExpires != nil {
		t.Errorf("the chosen password ends at %v (%v)", row.ResetExpires, err)
	}
}

func TestResetPasswordRefusesAnAccountWithoutOne(t *testing.T) {
	h := newOpsHarness(t)
	uid, _ := seedFactorUser(t, h)
	now := h.Clock.Now().Unix()
	if err := ops.ResetPassword(t.Context(), h.Repo, uid, "x", now); !errors.Is(err, ops.ErrNoPassword) {
		t.Errorf("without a password: %v, want ErrNoPassword", err)
	}
	if _, err := h.Repo.GetPassword(t.Context(), uid); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("the refusal left a password (%v)", err)
	}
	if err := ops.ResetPassword(t.Context(), h.Repo, id.New(), "x", now); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("an unknown account: %v, want ErrNotFound", err)
	}
	if err := h.Repo.PutPasswordCredential(t.Context(), uid, "their own", now); err != nil {
		t.Fatalf("PutPasswordCredential: %v", err)
	}
	if err := h.Repo.TombstoneUser(t.Context(), uid, now); err != nil {
		t.Fatalf("TombstoneUser: %v", err)
	}
	if err := ops.ResetPassword(t.Context(), h.Repo, uid, "x", now); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("a deleted account: %v, want ErrNotFound", err)
	}
	if rows, err := h.Repo.ListAudit(t.Context(), 0, 100); err != nil || slices.ContainsFunc(rows, func(a store.AuditRow) bool { return a.Action == "user.password_reset" }) {
		t.Errorf("a refused reset is audited (%v)", err)
	}
}
