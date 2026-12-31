package ops_test

import (
	"bytes"
	"context"
	"errors"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

const (
	leaverIssuer  = "https://login.example"
	leaverSubject = "leaver-subject"
)

// leaver is a person with everything a deletion has to end: two devices, the first revoked an hour before now, a signed
// device list, two communities, one direct message, every kind of sign-in secret and what the instance noted about them.
type leaver struct {
	id         id.ID
	devices    []id.ID // the first was revoked earlier
	revokedAt  int64   // … at this time
	homes      []home  // in id order
	dm         id.ID
	closed     home // a community that was deleted while the person was in it
	ceremony   id.ID
	otherOwner id.ID
}

func seedLeaver(t *testing.T, h *opsHarness) leaver {
	t.Helper()
	ctx := t.Context()
	var l leaver
	l.id, l.devices = seedFactorUserNamed(t, h, "leaver")
	l.otherOwner, _ = seedFactorUserNamed(t, h, "stays")
	l.revokedAt = h.Clock.Now().Unix()
	l.ceremony, l.dm = id.New(), id.New()
	home1, home2 := seedHome(t, h, l.otherOwner), seedHome(t, h, l.otherOwner)
	home1.settle(t, h, l.id, true)
	home2.settle(t, h, l.id, true)
	l.homes = []home{home1, home2}
	slices.SortFunc(l.homes, func(a, b home) int { return bytes.Compare(a.community[:], b.community[:]) })
	l.closed = seedHome(t, h, l.id)
	l.closed.settle(t, h, l.id, true)
	if err := h.Repo.SoftDeleteCommunity(ctx, l.closed.community, l.revokedAt); err != nil {
		t.Fatalf("SoftDeleteCommunity: %v", err)
	}
	l.leaveTraces(t, h)
	for what, err := range map[string]error{
		"RevokeDevice":          h.Repo.RevokeDevice(ctx, l.devices[0], l.revokedAt),
		"PutPasswordCredential": h.Repo.PutPasswordCredential(ctx, l.id, "phc", l.revokedAt),
		"PutOIDCIdentity":       h.Repo.PutOIDCIdentity(ctx, leaverIssuer, leaverSubject, l.id, l.revokedAt),
		"PutCeremony": h.Repo.PutCeremony(ctx, store.CeremonyRow{
			ID: l.ceremony, UserID: &l.id, SessionJSON: "{}", Created: l.revokedAt, Expires: l.revokedAt + 86400,
		}),
		"PutDeviceList": h.Repo.PutDeviceList(ctx, store.DeviceListRow{
			UserID: l.id, Version: 1, Blob: []byte{1}, SSKSignature: make([]byte, 64), PrevHash: make([]byte, 32), Created: l.revokedAt,
		}),
		"CreateChannel": h.Repo.CreateChannel(ctx, store.ChannelRow{
			ID: l.dm, Kind: 3, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: l.revokedAt,
		}),
	} {
		if err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	for _, u := range []id.ID{l.id, l.otherOwner} {
		if err := h.Repo.PutChannelMember(ctx, l.dm, u, l.revokedAt); err != nil {
			t.Fatalf("PutChannelMember: %v", err)
		}
	}
	h.Clock.Advance(time.Hour)
	return l
}

// account is everything of the person that a deletion can change, read back through the store.
type account struct {
	User         store.UserRow
	Revoked      map[id.ID]int64 // device to its revoked_at, 0 for a live one
	Sessions     int64
	Communities  []id.ID
	Homes        []rows
	Secrets      []string
	Held         map[string]int // rows of the deleted columns
	AdminInvites int            // the person's invites that make an admin and still work
	DeleteRows   int            // user.delete rows in the audit log
}

func (l leaver) account(t *testing.T, h *opsHarness) account {
	t.Helper()
	ctx := t.Context()
	var a account
	var err error
	if a.User, err = h.Repo.GetUser(ctx, l.id); err != nil {
		t.Fatalf("GetUser: %v", err)
	}
	devices, err := h.Repo.ListDevicesByUser(ctx, l.id)
	if err != nil {
		t.Fatalf("ListDevicesByUser: %v", err)
	}
	a.Revoked = map[id.ID]int64{}
	for _, d := range devices {
		a.Revoked[d.ID] = 0
		if d.RevokedAt != nil {
			a.Revoked[d.ID] = *d.RevokedAt
		}
		n, err := h.Repo.CountSessionsByDevice(ctx, d.ID)
		if err != nil {
			t.Fatalf("CountSessionsByDevice: %v", err)
		}
		a.Sessions += n
	}
	a.Communities = communitiesOf(t, h, l.id)
	for _, c := range l.homes {
		a.Homes = append(a.Homes, c.rows(t, h))
	}
	a.Secrets = l.secrets(t, h)
	a.Held = l.held(t, h, deletedColumns)
	invites, err := h.Repo.ListInvites(ctx, nil)
	if err != nil {
		t.Fatalf("ListInvites: %v", err)
	}
	for _, i := range invites {
		if i.CreatedBy != nil && *i.CreatedBy == l.id && i.GrantsAdmin == 1 && i.RevokedAt == nil {
			a.AdminInvites++
		}
	}
	a.DeleteRows = len(deleteRows(t, h, l.id))
	return a
}

func communitiesOf(t *testing.T, h *opsHarness, user id.ID) []id.ID {
	t.Helper()
	list, err := h.Repo.ListCommunitiesForUser(t.Context(), user)
	if err != nil {
		t.Fatalf("ListCommunitiesForUser: %v", err)
	}
	var out []id.ID
	for _, c := range list {
		out = append(out, c.ID)
	}
	return out
}

// secrets names each kind of sign-in secret the person still has.
func (l leaver) secrets(t *testing.T, h *opsHarness) []string {
	t.Helper()
	ctx := t.Context()
	var held []string
	note := func(what string, has bool, err error) {
		t.Helper()
		if err != nil && !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("%s: %v", what, err)
		}
		if has && err == nil {
			held = append(held, what)
		}
	}
	_, err := h.Repo.GetPasswordCredential(ctx, l.id)
	note("password", true, err)
	_, err = h.Repo.GetTOTP(ctx, l.id)
	note("totp", true, err)
	codes, err := h.Repo.CountRecoveryCodes(ctx, l.id)
	note("backup codes", codes > 0, err)
	keys, err := h.Repo.ListWebauthnCredentials(ctx, l.id, "dilla.test")
	note("passkey", len(keys) > 0, err)
	_, err = h.Repo.GetWebauthnUserHandle(ctx, "dilla.test", l.id)
	note("passkey handle", true, err)
	open, err := h.Repo.CountOpenCeremonies(ctx, &l.id, h.Clock.Now().Unix())
	note("open ceremony", open > 0, err)
	_, err = h.Repo.GetOIDCIdentity(ctx, leaverIssuer, leaverSubject)
	note("outside identity", true, err)
	return held
}

func deleteRows(t *testing.T, h *opsHarness, user id.ID) []store.AuditRow {
	t.Helper()
	audit, err := h.Repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	return slices.DeleteFunc(audit, func(a store.AuditRow) bool {
		return a.Action != "user.delete" || a.Target != user.String()
	})
}

// unchanged fails the test if anything of the person differs from before.
func (l leaver) unchanged(t *testing.T, h *opsHarness, before account) {
	t.Helper()
	if after := l.account(t, h); !reflect.DeepEqual(after, before) {
		t.Errorf("a refused deletion changed the account:\n before %+v\n after  %+v", before, after)
	}
}

func TestDeleteAccountRevokesLeavesAndPurges(t *testing.T) {
	checkDeleteAccount(t, newOpsHarness(t))
}

// checkDeleteAccount is the whole deletion, on the engine of h.
func checkDeleteAccount(t *testing.T, h *opsHarness) {
	t.Helper()
	ctx := t.Context()
	l := seedLeaver(t, h)
	if held := l.secrets(t, h); len(held) != 7 {
		t.Fatalf("the person starts with %v, want all seven kinds of secret", held)
	}
	now := h.Clock.Now().Unix()

	res, err := ops.DeleteAccount(ctx, h.Repo, l.id, now, ops.DeleteAccountOptions{Actor: &l.id})
	if err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	want := ops.DeleteAccountResult{Revoked: []id.ID{l.devices[1]}, Communities: []id.ID{l.homes[0].community, l.homes[1].community}}
	if !reflect.DeepEqual(res, want) {
		t.Errorf("result %+v, want %+v", res, want)
	}

	after := l.account(t, h)
	if u := after.User; u.DeletedAt == nil || *u.DeletedAt != now || u.DisabledAt == nil || u.Display != "" {
		t.Errorf("the account is not a tombstone: %+v", u)
	}
	if wantDevices := map[id.ID]int64{l.devices[0]: l.revokedAt, l.devices[1]: now}; !reflect.DeepEqual(after.Revoked, wantDevices) {
		t.Errorf("devices revoked at %v, want %v", after.Revoked, wantDevices)
	}
	if after.Sessions != 0 || len(after.Communities) != 0 || len(after.Secrets) != 0 {
		t.Errorf("left behind: %d sessions, communities %v, secrets %v", after.Sessions, after.Communities, after.Secrets)
	}
	for i, got := range after.Homes {
		if got != (rows{events: 1}) { // the one event tells the Bot that they left
			t.Errorf("community %d holds %+v, want only the leave event", i, got)
		}
	}
	if members, err := h.Repo.ListChannelMembers(ctx, l.dm); err != nil || !slices.Contains(members, l.id) || len(members) != 2 {
		t.Errorf("the direct message holds %v (%v), want both people: the other one keeps the conversation", members, err)
	}
	if u, err := h.Repo.GetUserByUsername(ctx, "leaver"); err != nil || u.ID != l.id {
		t.Errorf("the username is free again (%v)", err)
	}
	if list, err := h.Repo.GetDeviceList(ctx, l.id); err != nil || list.Version != 1 {
		t.Errorf("the signed device list is gone (%v): what the devices signed must still check", err)
	}
	if audit := deleteRows(t, h, l.id); len(audit) != 1 || audit[0].Actor == nil || *audit[0].Actor != l.id || audit[0].At != now {
		t.Errorf("audit rows %+v, want one by the person", audit)
	}

	// Nobody else loses anything.
	other := leaver{id: l.otherOwner}.account(t, h)
	if other.User.DeletedAt != nil || other.Sessions != 2 {
		t.Errorf("another account changed: %+v", other)
	}
}

// TestDeleteAccountTakesADeviceAddedJustBefore: the devices are read inside the transaction. Read before it, a device
// that someone adds in between would outlive the account.
func TestDeleteAccountTakesADeviceAddedJustBefore(t *testing.T) {
	h := newOpsHarness(t)
	l := seedLeaver(t, h)
	late := id.New()
	repo := hookedRepo{Repository: h.Repo, hook: func(ctx context.Context) {
		if err := h.Repo.CreateDevice(ctx, store.DeviceRow{
			ID: late, UserID: l.id, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, LastSeen: 1, Created: 1,
		}); err != nil {
			t.Errorf("CreateDevice: %v", err)
		}
	}}
	res, err := ops.DeleteAccount(t.Context(), repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{})
	if err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if !slices.Contains(res.Revoked, late) {
		t.Errorf("revoked %v, want the late device %s among them", res.Revoked, late)
	}
	if row, err := h.Repo.GetDevice(t.Context(), late); err != nil || row.RevokedAt == nil {
		t.Errorf("the late device is live: %+v (%v)", row, err)
	}
}

func TestDeleteAccountRefusesAnOwner(t *testing.T) {
	h := newOpsHarness(t)
	l := seedLeaver(t, h)
	owned := l.homes[1].community // the last one looked at
	if err := h.Repo.SetCommunityOwner(t.Context(), owned, l.id); err != nil {
		t.Fatalf("SetCommunityOwner: %v", err)
	}
	before := l.account(t, h)

	var owns *ops.OwnsCommunitiesError
	if err := ops.MayDeleteAccount(t.Context(), h.Repo, l.id); !errors.As(err, &owns) || !slices.Equal(owns.Communities, []id.ID{owned}) {
		t.Errorf("MayDeleteAccount = %v, want an OwnsCommunitiesError that names %s", err, owned)
	}
	res, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{Actor: &l.id})
	if !errors.As(err, &owns) || !slices.Equal(owns.Communities, []id.ID{owned}) {
		t.Fatalf("DeleteAccount = %v, want an OwnsCommunitiesError that names %s", err, owned)
	}
	if !reflect.DeepEqual(res, ops.DeleteAccountResult{}) {
		t.Errorf("a refusal reports %+v", res)
	}
	if text := err.Error(); strings.Contains(text, l.id.String()) || strings.Contains(text, owned.String()) {
		t.Errorf("the error's text names an id: %q", text)
	}
	l.unchanged(t, h, before)
}

func TestDeleteAccountCanLeaveOwnedCommunities(t *testing.T) {
	h := newOpsHarness(t)
	l := seedLeaver(t, h)
	owned := l.homes[0].community
	if err := h.Repo.SetCommunityOwner(t.Context(), owned, l.id); err != nil {
		t.Fatalf("SetCommunityOwner: %v", err)
	}
	res, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{LeaveOwned: true})
	if err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if !slices.Equal(res.Owned, []id.ID{owned}) || len(res.Communities) != 2 {
		t.Errorf("owned %v and left %v, want %s owned and both left", res.Owned, res.Communities, owned)
	}
	if left := communitiesOf(t, h, l.id); len(left) != 0 {
		t.Errorf("still a member of %v", left)
	}
	if audit := deleteRows(t, h, l.id); len(audit) != 1 || audit[0].Actor != nil {
		t.Errorf("audit rows %+v, want one by the operator", audit)
	}
}

// TestDeleteAccountFinishesAnEarlierDeletion: an account that a server before this one deleted has devices, member rows
// and secrets still. The same call ends them; the time of the deletion stays, and a call with nothing to do is not
// written down.
func TestDeleteAccountFinishesAnEarlierDeletion(t *testing.T) {
	h := newOpsHarness(t)
	l := seedLeaver(t, h)
	first := h.Clock.Now().Unix()
	if err := h.Repo.Tx(t.Context(), func(tx store.Repository) error {
		if err := tx.TombstoneUser(t.Context(), l.id, first); err != nil {
			return err
		}
		return tx.SetUserDisabled(t.Context(), l.id, &first)
	}); err != nil {
		t.Fatalf("the earlier deletion: %v", err)
	}
	h.Clock.Advance(time.Hour)
	now := h.Clock.Now().Unix()

	res, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, now, ops.DeleteAccountOptions{LeaveOwned: true})
	if err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if !slices.Equal(res.Revoked, []id.ID{l.devices[1]}) || len(res.Communities) != 2 {
		t.Errorf("result %+v, want the live device and both communities", res)
	}
	after := l.account(t, h)
	if *after.User.DeletedAt != first || *after.User.DisabledAt != first {
		t.Errorf("deleted_at %d and disabled_at %d moved from %d", *after.User.DeletedAt, *after.User.DisabledAt, first)
	}
	if after.Revoked[l.devices[1]] != now || after.Sessions != 0 || len(after.Secrets) != 0 || len(after.Held) != 0 || after.AdminInvites != 0 || after.DeleteRows != 1 {
		t.Errorf("not finished: %+v", after)
	}

	h.Clock.Advance(time.Hour)
	res, err = ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{LeaveOwned: true})
	if err != nil || !reflect.DeepEqual(res, ops.DeleteAccountResult{}) {
		t.Errorf("a call with nothing left to do = %+v, %v", res, err)
	}
	l.unchanged(t, h, after)

	// A password alone is something to remove, and what was removed is on record.
	if err := h.Repo.PutPasswordCredential(t.Context(), l.id, "phc", 1); err != nil {
		t.Fatalf("PutPasswordCredential: %v", err)
	}
	if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	rows := deleteRows(t, h, l.id)
	if n := len(l.account(t, h).Secrets); n != 0 || len(rows) != 2 {
		t.Errorf("a password was left: now %d secrets and %d audit rows, want 0 and 2", n, len(rows))
	} else if rows[0].Detail == rows[1].Detail {
		t.Errorf("both rows say %q", rows[0].Detail)
	}

	// So is an admin invite.
	if err := h.Repo.CreateInvite(t.Context(), store.InviteRow{
		ID: id.New(), CodeHash: l.inviteHash(3), CreatedBy: &l.id, GrantsAdmin: 1, MaxUses: 1, Created: now, ExpiresAt: now + 86400,
	}); err != nil {
		t.Fatalf("CreateInvite: %v", err)
	}
	if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
		t.Fatalf("DeleteAccount: %v", err)
	}
	if a := l.account(t, h); a.AdminInvites != 0 || a.DeleteRows != 3 {
		t.Errorf("an admin invite was left: now %d of them and %d audit rows, want 0 and 3", a.AdminInvites, a.DeleteRows)
	}
}

func TestDeleteAccountRefusesABot(t *testing.T) {
	h := newOpsHarness(t)
	l := leaver{id: id.New()}
	if err := h.Repo.CreateUser(t.Context(), store.UserRow{
		ID: l.id, Username: "bot", Display: "bot", Kind: 1,
		UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: 1,
	}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	before := l.account(t, h)
	if err := ops.MayDeleteAccount(t.Context(), h.Repo, l.id); !errors.Is(err, ops.ErrBotAccount) {
		t.Errorf("MayDeleteAccount of a Bot = %v, want ErrBotAccount", err)
	}
	if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, 2, ops.DeleteAccountOptions{LeaveOwned: true}); !errors.Is(err, ops.ErrBotAccount) {
		t.Fatalf("DeleteAccount of a Bot = %v, want ErrBotAccount", err)
	}
	l.unchanged(t, h, before)
}

func TestDeleteAccountOfAnUnknownUserIsNotFound(t *testing.T) {
	h := newOpsHarness(t)
	unknown := id.New()
	_, err := ops.DeleteAccount(t.Context(), h.Repo, unknown, 1, ops.DeleteAccountOptions{})
	if !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("DeleteAccount = %v, want ErrNotFound", err)
	}
	if n := len(deleteRows(t, h, unknown)); n != 0 {
		t.Errorf("%d audit rows for nobody", n)
	}
}

var errStep = errors.New("this step fails")

// stepRepo hands DeleteAccount a transaction whose write number failAt fails. It counts the writes.
type stepRepo struct {
	store.Repository
	failAt int
	writes *int
}

func (r stepRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error {
		return fn(stepRepo{Repository: tx, failAt: r.failAt, writes: r.writes})
	})
}

func (r stepRepo) step(write func() error) error {
	*r.writes++
	if *r.writes == r.failAt {
		return errStep
	}
	return write()
}

func (r stepRepo) RevokeDevice(ctx context.Context, d id.ID, at int64) error {
	return r.step(func() error { return r.Repository.RevokeDevice(ctx, d, at) })
}

func (r stepRepo) TombstoneUser(ctx context.Context, u id.ID, at int64) error {
	return r.step(func() error { return r.Repository.TombstoneUser(ctx, u, at) })
}

func (r stepRepo) SetUserDisabled(ctx context.Context, u id.ID, at *int64) error {
	return r.step(func() error { return r.Repository.SetUserDisabled(ctx, u, at) })
}

func (r stepRepo) DeleteSessionsByUser(ctx context.Context, u id.ID) (n int64, err error) {
	err = r.step(func() error { n, err = r.Repository.DeleteSessionsByUser(ctx, u); return err })
	return n, err
}

func (r stepRepo) DeleteMember(ctx context.Context, c, u id.ID) error {
	return r.step(func() error { return r.Repository.DeleteMember(ctx, c, u) })
}

func (r stepRepo) DeleteSignInSecrets(ctx context.Context, u id.ID) (n int64, err error) {
	err = r.step(func() error { n, err = r.Repository.DeleteSignInSecrets(ctx, u); return err })
	return n, err
}

func (r stepRepo) DeletePersonalTraces(ctx context.Context, u id.ID) (n int64, err error) {
	err = r.step(func() error { n, err = r.Repository.DeletePersonalTraces(ctx, u); return err })
	return n, err
}

func (r stepRepo) RevokeAdminInvitesBy(ctx context.Context, u id.ID, at int64) (n int64, err error) {
	err = r.step(func() error { n, err = r.Repository.RevokeAdminInvitesBy(ctx, u, at); return err })
	return n, err
}

func (r stepRepo) Audit(ctx context.Context, a store.AuditRow) error {
	return r.step(func() error { return r.Repository.Audit(ctx, a) })
}

// TestADeletionThatFailsAtAnyStepChangesNothing: one device, the tombstone, the disabling, the sessions, two
// memberships, the secrets, the traces, the admin invites and the audit row are ten writes. Whichever fails, the account is as it was.
func TestADeletionThatFailsAtAnyStepChangesNothing(t *testing.T) {
	h := newOpsHarness(t)
	l := seedLeaver(t, h)
	before := l.account(t, h)
	const steps = 10
	for failAt := 1; failAt <= steps; failAt++ {
		writes := 0
		res, err := ops.DeleteAccount(t.Context(), stepRepo{h.Repo, failAt, &writes}, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{})
		if !errors.Is(err, errStep) || !reflect.DeepEqual(res, ops.DeleteAccountResult{}) {
			t.Fatalf("write %d failed, and DeleteAccount = %+v, %v", failAt, res, err)
		}
		if strings.Contains(err.Error(), l.id.String()) {
			t.Errorf("the error's text names the person: %q", err)
		}
		l.unchanged(t, h, before)
	}
	writes := 0
	if _, err := ops.DeleteAccount(t.Context(), stepRepo{h.Repo, 0, &writes}, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil || writes != steps {
		t.Fatalf("the control: %v after %d writes, want none failed and %d writes", err, writes, steps)
	}
}
