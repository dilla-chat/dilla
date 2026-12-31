package api_test

import (
	"bytes"
	"context"
	"net/http"
	"net/http/httptest"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// deleteMe sends DELETE /v1/accounts/me with the bearer token and these step-up tokens.
func deleteMe(t *testing.T, h http.Handler, token string, stepups ...string) *httptest.ResponseRecorder {
	t.Helper()
	body, err := cborx.Marshal([]any{append([]string{}, stepups...)})
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	return deleteMeRaw(h, token, body)
}

func deleteMeRaw(h http.Handler, token string, body []byte) *httptest.ResponseRecorder {
	req := httptest.NewRequestWithContext(context.Background(), http.MethodDelete, "/v1/accounts/me", bytes.NewReader(body))
	req.Header.Set("Content-Type", "application/cbor")
	req.Header.Set("Authorization", "Bearer "+token)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

// stays checks that the refused deletion changed nothing: the account's row is as before and the session still works.
func stays(t *testing.T, h http.Handler, d api.Deps, before store.UserRow, token string) {
	t.Helper()
	after, err := d.Repo.GetUser(t.Context(), before.ID)
	if err != nil {
		t.Fatalf("GetUser: %v", err)
	}
	if after.DeletedAt != nil || after.DisabledAt != nil || !bytes.Equal(after.UMKPub, before.UMKPub) {
		t.Error("the refused deletion changed the account")
	}
	if rec := doAuth(h, http.MethodGet, "/v1/accounts/me", token); rec.Code != http.StatusOK {
		t.Errorf("the session answers %d after the refused deletion, want 200", rec.Code)
	}
}

func goneAccount(t *testing.T, d api.Deps, user id.ID) {
	t.Helper()
	row, err := d.Repo.GetUser(t.Context(), user)
	if err != nil {
		t.Fatalf("GetUser: %v", err)
	}
	if row.DeletedAt == nil || row.DisabledAt == nil {
		t.Errorf("the account is not deleted and disabled: %+v", row)
	}
}

// watched is an account old enough to be deleted, on an API that tells the test what follows a deletion.
type watched struct {
	*settled
	closed []id.ID // the devices whose connections were closed
	told   []ops.DeleteAccountResult
}

func watch(t *testing.T) *watched {
	t.Helper()
	w := &watched{}
	_, d := newPasskeyAPI(t)
	d.Sessions.OnRevoke = func(device id.ID) { w.closed = append(w.closed, device) }
	d.AfterAccountDeleted = func(ctx context.Context, user id.ID, res ops.DeleteAccountResult) {
		if ctx.Done() != nil || user != w.user.ID {
			t.Errorf("what follows the deletion got the account %v and a context the caller can end: %v", user, ctx.Done() != nil)
		}
		w.told = append(w.told, res)
	}
	m := server.NewMux()
	api.Register(m, d)
	w.settled = settle(t, viaSocket(t, m, d), d)
	advance(t, d, api.DeletionFactorAge)
	return w
}

// DELETE /v1/accounts/me keeps the username reserved (R36), and takes the account's devices, sessions and memberships
// with it. The sockets hear of each device, and what follows the commit gets the same result.
func TestDeletingAnAccountRevokesItsDevicesAndMemberships(t *testing.T) {
	w := watch(t)
	ctx, d := t.Context(), w.d
	secondSession(t, d, w.user)
	owner, _, _ := seedAPISession(t, d)
	community := seedBotCommunity(t, d, owner.ID)
	if err := d.Repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: community, UserID: w.user.ID, Joined: d.Clock.Now().Unix()}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
	var devices []id.ID
	rows, err := d.Repo.ListDevicesByUser(ctx, w.user.ID)
	if err != nil || len(rows) != 2 {
		t.Fatalf("the account has %d devices (%v), want 2", len(rows), err)
	}
	for _, row := range rows {
		devices = append(devices, row.ID)
	}

	if rec := deleteMe(t, w.h, w.token, w.byPassword(t), w.byCode(t)); rec.Code != http.StatusNoContent {
		t.Fatalf("DELETE /v1/accounts/me = %d, want 204 (body %x)", rec.Code, rec.Body.Bytes())
	}
	goneAccount(t, d, w.user.ID)
	if row, err := d.Repo.GetUserByUsername(ctx, w.user.Username); err != nil || row.ID != w.user.ID {
		t.Errorf("the username is not reserved: %v", err)
	}
	sorted := func(ids []id.ID) []id.ID {
		return slices.SortedFunc(slices.Values(ids), func(a, b id.ID) int { return bytes.Compare(a[:], b[:]) })
	}
	if !slices.Equal(sorted(w.closed), sorted(devices)) {
		t.Errorf("the connections of %v were closed, want %v", w.closed, devices)
	}
	for _, dev := range devices {
		if row, err := d.Repo.GetDevice(ctx, dev); err != nil || row.RevokedAt == nil {
			t.Errorf("a device is not revoked (%v)", err)
		}
		if n, err := d.Repo.CountSessionsByDevice(ctx, dev); err != nil || n != 0 {
			t.Errorf("%d sessions of a device are left (%v)", n, err)
		}
	}
	if left, err := d.Repo.ListCommunitiesForUser(ctx, w.user.ID); err != nil || len(left) != 0 {
		t.Errorf("still a member of %d communities (%v)", len(left), err)
	}
	if len(w.told) != 1 || !slices.Equal(sorted(w.told[0].Revoked), sorted(devices)) || !slices.Equal(w.told[0].Communities, []id.ID{community}) {
		t.Errorf("what follows the deletion got %+v", w.told)
	}
	if rows, err := d.Repo.ListAudit(ctx, 0, 10); err != nil || len(rows) != 1 || rows[0].Action != "user.delete" || rows[0].Actor == nil || *rows[0].Actor != w.user.ID {
		t.Errorf("the audit log is %+v (%v), want one deletion, by the person", rows, err)
	}
}

// refusedDeletion checks the refusal, and that it changed nothing and told nobody.
func (w *watched) refusedDeletion(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, code string) {
	t.Helper()
	if rec.Code != status || errorCode(t, rec) != code {
		t.Errorf("a deletion with %s = %d (%x), want %d %s", what, rec.Code, rec.Body.Bytes(), status, code)
	}
	if len(w.closed)+len(w.told) != 0 {
		t.Errorf("the deletion refused with %s closed connections or told the groups", what)
	}
	stays(t, w.h, w.d, w.user, w.token)
}

// A session is not a proof, however new it is: this one was established this second.
func TestAFreshSessionAloneDeletesNothing(t *testing.T) {
	w := watch(t)
	w.token = secondSession(t, w.d, w.user)
	w.refusedDeletion(t, "a new session alone", deleteMe(t, w.h, w.token), http.StatusForbidden, "E_STEP_UP")
}

func TestAPasswordAloneDeletesNothing(t *testing.T) {
	w := watch(t)
	password, factor := w.byPassword(t), w.byCode(t)
	for what, tokens := range map[string][]string{
		"the password alone": {password}, "the code alone": {factor}, "the password twice": {password, password},
	} {
		w.refusedDeletion(t, what, deleteMe(t, w.h, w.token, tokens...), http.StatusForbidden, "E_STEP_UP")
	}
	if rec := deleteMe(t, w.h, w.token, password, factor); rec.Code != http.StatusNoContent {
		t.Fatalf("a deletion with both = %d (%x), want 204", rec.Code, rec.Body.Bytes())
	}
	goneAccount(t, w.d, w.user.ID)
}

// A passkey added just now is no second proof yet, whatever confirmed it. The app gets the time to name.
func TestADeletionWithAFactorThatIsTooNew(t *testing.T) {
	w := watch(t)
	from := w.d.Clock.Now().Add(api.DeletionFactorAge).Unix()
	w.newPasskey(t)
	rec := deleteMe(t, w.h, w.token, w.byPassword(t), w.byPasskey(t))
	w.refusedDeletion(t, "a new passkey", rec, http.StatusForbidden, "E_FACTOR_TOO_NEW")
	var body []any
	if err := cborx.Unmarshal(rec.Body.Bytes(), &body); err != nil || len(body) != 4 || body[3] != uint64(from) {
		t.Errorf("the refusal is %v (%v), want its fourth element %d", body, err, from)
	}
}

func TestAnAccountWithoutAPasswordDeletesWithItsFactor(t *testing.T) {
	for name, factor := range map[string]func(t *testing.T, h http.Handler, d api.Deps, u store.UserRow, token string) string{
		"a passkey": func(t *testing.T, h http.Handler, d api.Deps, _ store.UserRow, token string) string {
			device := newVirtualAuthenticator(t, d.Domain, true)
			enrolPasskey(t, h, token, device)
			return stepUpToken(t, passkeyStepUp(t, h, token, device, actDeletion))
		},
		"signed up through a provider, with a code": func(t *testing.T, h http.Handler, d api.Deps, u store.UserRow, token string) string {
			if err := d.Repo.PutOIDCIdentity(t.Context(), "https://login.example", "sub-123", u.ID, d.Clock.Now().Unix()); err != nil {
				t.Fatalf("PutOIDCIdentity: %v", err)
			}
			s := &settled{h: h, d: d, user: u, token: token}
			s.secret, _ = enrolTOTP(t, h, d, token)
			return s.byCode(t)
		},
	} {
		t.Run(name, func(t *testing.T) {
			h, deps := newPasskeyAPI(t)
			u, _, token := seedAPISession(t, deps)
			if rec := deleteMe(t, h, token, factor(t, h, deps, u, token)); rec.Code != http.StatusNoContent {
				t.Fatalf("the deletion = %d (%x), want 204", rec.Code, rec.Body.Bytes())
			}
			goneAccount(t, deps, u.ID)
		})
	}
}

// The proofs are what counts, not the age of the sign-in: nobody has to sign in again to delete the account.
func TestAnOldSessionWithBothProofsDeletes(t *testing.T) {
	w := watch(t)
	advance(t, w.d, w.d.Config.Auth.Session.ReauthWindow.Value()+time.Second)
	if rec := deleteMe(t, w.h, w.token, w.byPassword(t), w.byPasskey(t)); rec.Code != http.StatusNoContent {
		t.Fatalf("the deletion = %d (%x), want 204", rec.Code, rec.Body.Bytes())
	}
	goneAccount(t, w.d, w.user.ID)
}

// 0.6.0 took the request without a body. Such a client gets a plain refusal, as does anything else that is not the list
// of tokens.
func TestADeletionWithoutABodyIsRefused(t *testing.T) {
	w := watch(t)
	tokens := []string{w.byPassword(t), w.byCode(t)}
	for name, body := range map[string][]byte{
		"no body": nil, "an empty list": cborBody(t, []any{}), "the bare tokens": cborBody(t, tokens),
		"three tokens": cborBody(t, []any{append(slices.Clone(tokens), "more")}),
	} {
		w.refusedDeletion(t, name, deleteMeRaw(w.h, w.token, body), http.StatusBadRequest, "E_INVALID_REQUEST")
	}
	if rec := deleteMe(t, w.h, w.token, tokens...); rec.Code != http.StatusNoContent {
		t.Errorf("the refused requests spent the tokens: %d (%x)", rec.Code, rec.Body.Bytes())
	}
}

// An owner is refused with the words of a refused leave, stays signed in and keeps the proofs: once the community is
// handed over, the same ones delete the account.
func TestAnOwnerCannotDeleteTheAccount(t *testing.T) {
	w := watch(t)
	tokens := []string{w.byPassword(t), w.byCode(t)}
	community := seedBotCommunity(t, w.d, w.user.ID)
	rec := deleteMe(t, w.h, w.token, tokens...)
	w.refusedDeletion(t, "a community of their own", rec, http.StatusForbidden, "E_FORBIDDEN")
	if !bytes.Contains(rec.Body.Bytes(), []byte("the owner must transfer ownership or delete the community")) {
		t.Errorf("the refusal says %q, want the words of a refused leave", rec.Body.Bytes())
	}
	if err := w.d.Repo.SoftDeleteCommunity(t.Context(), community, w.d.Clock.Now().Unix()); err != nil {
		t.Fatalf("SoftDeleteCommunity: %v", err)
	}
	if rec := deleteMe(t, w.h, w.token, tokens...); rec.Code != http.StatusNoContent {
		t.Errorf("the refusal spent the proofs: %d (%x)", rec.Code, rec.Body.Bytes())
	}
}

// An owner who asks to confirm the deletion is told no before the secret is looked at. A backup code works once, so it
// must not be used up for that, and a right secret is not told from a wrong one.
func TestAnOwnerSpendsNoSecretOnADeletion(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
			s := settle(t, h, d)
			community := seedBotCommunity(t, d, s.user.ID)
			code := s.codes[0]
			for what, rec := range map[string]*httptest.ResponseRecorder{
				"the password":       stepUpBody(t, h, s.token, stepUpPassword, s.password, actDeletion),
				"a wrong password":   stepUpBody(t, h, s.token, stepUpPassword, "wrong", actDeletion),
				"a backup code":      stepUpBody(t, h, s.token, stepUpBackup, code, actDeletion),
				"a wrong code":       stepUpBody(t, h, s.token, stepUpBackup, "wrong", actDeletion),
				"a passkey":          passkeyStepUp(t, h, s.token, s.passkey, actDeletion),
				"one more wrong one": stepUpBody(t, h, s.token, stepUpPassword, "wrong", actDeletion),
			} {
				if rec.Code != http.StatusForbidden || errorCode(t, rec) != "E_FORBIDDEN" ||
					!bytes.Contains(rec.Body.Bytes(), []byte("the owner must transfer ownership or delete the community")) {
					t.Errorf("a step-up for the deletion with %s = %d (%x), want the owner's refusal", what, rec.Code, rec.Body.Bytes())
				}
			}
			left, err := repo.CountRecoveryCodes(t.Context(), s.user.ID)
			if err != nil || int(left) != len(s.codes) {
				t.Errorf("%d backup codes are left (%v), want all %d", left, err, len(s.codes))
			}
			// Another act is as before.
			s.change(t)

			if err := repo.SoftDeleteCommunity(t.Context(), community, d.Clock.Now().Unix()); err != nil {
				t.Fatalf("SoftDeleteCommunity: %v", err)
			}
			stepUpToken(t, stepUpBody(t, h, s.token, stepUpBackup, code, actDeletion))
		})
	}
}

// Without the token store the route refuses: there is nothing that could check a proof.
func TestADeletionIsRefusedWhenNoProofCanBeChecked(t *testing.T) {
	_, deps := newTestAPI(t)
	u, _, token := seedAPISession(t, deps)
	sess, err := deps.Sessions.Resolve(t.Context(), token)
	if err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	req := httptest.NewRequestWithContext(auth.WithSession(t.Context(), sess), http.MethodDelete, "/v1/accounts/me", bytes.NewReader(cborBody(t, []any{[]string{"x"}})))
	req.Header.Set("Content-Type", "application/cbor")
	rec := httptest.NewRecorder()
	deps.DeleteMe(rec, req)
	if rec.Code != http.StatusInternalServerError {
		t.Errorf("the deletion = %d, want 500", rec.Code)
	}
	if row, err := deps.Repo.GetUser(t.Context(), u.ID); err != nil || row.DeletedAt != nil {
		t.Errorf("the account changed (%v)", err)
	}
}

// A Bot has no proofs to give, so the refusal says why at once.
func TestABotCannotDeleteItsAccount(t *testing.T) {
	_, deps := newTestAPIWired(t, func(d *api.Deps) { d.StepUps = api.NewStepUps(d.Clock, api.StepUpTTL) })
	bot := store.UserRow{ID: id.New(), Username: "a-bot", Display: "Bot", Kind: 1, UMKPub: make([]byte, 32), SSKPub: make([]byte, 32),
		SigUMKSSK: make([]byte, 64), Created: deps.Clock.Now().Unix()}
	if err := deps.Repo.CreateUser(t.Context(), bot); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	req := httptest.NewRequestWithContext(auth.WithSession(t.Context(), auth.Session{UserID: bot.ID, Scope: auth.ScopeEnrolled}), http.MethodDelete,
		"/v1/accounts/me", bytes.NewReader(cborBody(t, []any{[]string{}})))
	req.Header.Set("Content-Type", "application/cbor")
	rec := httptest.NewRecorder()
	deps.DeleteMe(rec, req)
	if rec.Code != http.StatusForbidden || errorCode(t, rec) != "E_FORBIDDEN" {
		t.Errorf("the deletion = %d (%x), want 403 E_FORBIDDEN", rec.Code, rec.Body.Bytes())
	}
}

// The answer as an app reads it: the same status as for a removed device, and a code that says why.
func TestADeviceOfADeletedAccountIsToldSoOnTheWire(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d := newTestAPIFullWithRepo(t, repo, nil, nil)
			user, dev, priv := seedAPIDevice(t, d)
			if _, err := ops.DeleteAccount(t.Context(), repo, user.ID, d.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			rec := postCBOR(h, "/v1/devices/"+dev.ID.String()+"/sessions", establishBody(t, h, d, dev.ID, priv, nil, nil))
			var body []any
			if err := cborx.Unmarshal(rec.Body.Bytes(), &body); err != nil || len(body) != 3 {
				t.Fatalf("the refusal is %x (%v)", rec.Body.Bytes(), err)
			}
			if rec.Code != http.StatusUnauthorized || body[0] != "E_ACCOUNT_DELETED" || body[1] != "" || body[2] != nil {
				t.Errorf("a device of a deleted account = %d %v, want 401 [E_ACCOUNT_DELETED, \"\", null]", rec.Code, body)
			}
		})
	}
}
