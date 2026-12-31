package api_test

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"github.com/pquerna/otp/totp"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// settled is an account with a password, an authenticator, backup codes and a passkey.
type settled struct {
	h         http.Handler
	d         api.Deps
	user      store.UserRow
	token     string
	password  string
	secret    string
	codes     []string
	passkey   *virtualAuthenticator
	passkeyID []byte
}

func settle(t *testing.T, h http.Handler, d api.Deps) *settled {
	t.Helper()
	return settleWith(t, h, d, true)
}

func settleWith(t *testing.T, h http.Handler, d api.Deps, password bool) *settled {
	t.Helper()
	s := &settled{h: h, d: d}
	s.user, _, s.token = seedAPISession(t, d)
	if password {
		s.password = seedPassword(t, d, s.user, "correct horse battery staple")
	}
	s.secret, s.codes = enrolTOTP(t, h, d, s.token)
	s.newPasskey(t)
	return s
}

// change is a step-up for changing how one signs in: with the passkey, or with the authenticator while there is none.
func (s *settled) change(t *testing.T) string {
	t.Helper()
	if s.passkey == nil {
		return codeStepUp(t, s.h, s.d, s.token)
	}
	return stepUpToken(t, passkeyStepUp(t, s.h, s.token, s.passkey))
}

// The ways to confirm the deletion.

func (s *settled) byPassword(t *testing.T) string {
	t.Helper()
	return stepUpToken(t, stepUpBody(t, s.h, s.token, stepUpPassword, s.password, actDeletion))
}

func (s *settled) byCode(t *testing.T) string {
	t.Helper()
	advance(t, s.d, 30*time.Second) // a code works once
	code, err := totp.GenerateCode(s.secret, s.d.Clock.Now())
	if err != nil {
		t.Fatalf("GenerateCode: %v", err)
	}
	return stepUpToken(t, stepUpBody(t, s.h, s.token, stepUpTOTP, code, actDeletion))
}

func (s *settled) byBackupCode(t *testing.T) string {
	t.Helper()
	code := s.codes[0]
	s.codes = s.codes[1:]
	return stepUpToken(t, stepUpBody(t, s.h, s.token, stepUpBackup, code, actDeletion))
}

func (s *settled) byPasskey(t *testing.T) string {
	t.Helper()
	return stepUpToken(t, passkeyStepUp(t, s.h, s.token, s.passkey, actDeletion))
}

// The ways to change how the account signs in, each confirmed with a factor that it has.

func (s *settled) newCodes(t *testing.T) {
	t.Helper()
	s.codes = codesOf(t, newCodes(s.h, s.token, s.change(t)))
}

func (s *settled) newPasskey(t *testing.T) {
	t.Helper()
	step := s.change(t)
	s.passkey = newVirtualAuthenticator(t, s.d.Domain, true)
	s.passkeyID, _ = enrolPasskeyWith(t, s.h, s.token, s.passkey, step)
}

func (s *settled) removePasskey(t *testing.T) {
	t.Helper()
	if res := removeFactor(s.h, s.token, s.change(t), 1, s.passkeyID); res.Code != http.StatusNoContent {
		t.Fatalf("factors/remove = %d (%x), want 204", res.Code, res.Body.Bytes())
	}
	s.passkey, s.passkeyID = nil, nil
}

func (s *settled) removeTOTP(t *testing.T) {
	t.Helper()
	if res := removeFactor(s.h, s.token, s.change(t), 0, nil); res.Code != http.StatusNoContent {
		t.Fatalf("factors/remove = %d (%x), want 204", res.Code, res.Body.Bytes())
	}
}

func (s *settled) newTOTP(t *testing.T) {
	t.Helper()
	s.removeTOTP(t)
	s.secret, _ = enrolTOTPWith(t, s.h, s.d, s.token, s.change(t))
}

func (s *settled) newPassword(t *testing.T) {
	t.Helper()
	next := s.password + "!"
	body, err := cborx.Marshal([]any{s.password, next, s.change(t)})
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	if res := postCBORAuth(s.h, "/v1/auth/password", body, s.token); res.Code != http.StatusNoContent {
		t.Fatalf("auth/password = %d (%x), want 204", res.Code, res.Body.Bytes())
	}
	s.password = next
}

// tooNewUntil is the time named by the refusal of a factor added too short a time ago; ok is false for another answer.
func tooNewUntil(err error) (from time.Time, ok bool) {
	var e *server.Error
	if !errors.As(err, &e) || e.Code != server.CodeFactorTooNew || e.Status() != http.StatusForbidden || len(e.Extra) != 1 {
		return time.Time{}, false
	}
	unix, ok := e.Extra[0].(uint64)
	return time.Unix(int64(unix), 0), ok
}

// resetFirst is add on an account whose factors the host has just reset: there a session is enough for it.
func resetFirst(add func(*settled, *testing.T)) func(*settled, *testing.T) {
	return func(s *settled, t *testing.T) {
		t.Helper()
		if err := ops.ResetFactors(t.Context(), s.d.Repo, nil, s.user.ID, s.d.Clock.Now().Unix()); err != nil {
			t.Fatalf("ResetFactors: %v", err)
		}
		s.token = secondSession(t, s.d, s.user) // signed in with the password, on a device that never held a factor
		add(s, t)
	}
}

func firstPasskey(s *settled, t *testing.T) {
	t.Helper()
	s.passkey = newVirtualAuthenticator(t, s.d.Domain, true)
	s.passkeyID = enrolPasskey(t, s.h, s.token, s.passkey)
}

func firstTOTP(s *settled, t *testing.T) {
	t.Helper()
	s.secret, s.codes = enrolTOTP(t, s.h, s.d, s.token)
}

// TestAFactorMadeWithThePasswordDoesNotConfirmADeletion: after a reset by the host, somebody who knows the password can
// make themselves a second factor with it. For three days it does not count, which gives the person time to notice. The
// same holds for one that was added with another factor.
func TestAFactorMadeWithThePasswordDoesNotConfirmADeletion(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for name, c := range map[string]struct {
			add     func(*settled, *testing.T)
			confirm func(*settled, *testing.T) string
		}{
			"a new passkey":                          {(*settled).newPasskey, (*settled).byPasskey},
			"a new authenticator":                    {(*settled).newTOTP, (*settled).byCode},
			"after a reset, the first passkey":       {resetFirst(firstPasskey), (*settled).byPasskey},
			"after a reset, the first authenticator": {resetFirst(firstTOTP), (*settled).byCode},
		} {
			t.Run(engine+", "+name, func(t *testing.T) {
				s := settle(t, h, d)
				advance(t, d, api.DeletionFactorAge)
				added := d.Clock.Now()
				c.add(s, t)
				password, factor := s.byPassword(t), c.confirm(s, t)
				from, ok := tooNewUntil(prove(t, d, s.token, password, factor))
				if !ok || !from.Equal(added.Add(api.DeletionFactorAge)) {
					t.Errorf("used at once, it counts from %v (%v), want E_FACTOR_TOO_NEW and %v", from, ok, added.Add(api.DeletionFactorAge))
				}
				if err := prove(t, d, s.token, factor); !isCode(err, server.CodeStepUp) {
					t.Errorf("without the password the answer is %v, want E_STEP_UP: who has not proved both halves is told nothing about the factor", err)
				}

				advance(t, d, from.Sub(d.Clock.Now())-time.Minute)
				password, factor = s.byPassword(t), c.confirm(s, t)
				if _, ok := tooNewUntil(prove(t, d, s.token, password, factor)); !ok {
					t.Error("it counts before the time the refusal named")
				}
				advance(t, d, from.Sub(d.Clock.Now()))
				if err := prove(t, d, s.token, password, factor); err != nil {
					t.Errorf("at the time the refusal named the same tokens answer %v", err)
				}
			})
		}
	}
}

// TestABackupCodeThatIsTooNewIsNotUsedUp: a backup code works once, so the step-up says that the set is too new instead of
// taking a code of it. Only a right code gets that answer: a wrong one is a wrong secret, whatever the age of the set.
func TestABackupCodeThatIsTooNewIsNotUsedUp(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
			s := settle(t, h, d)
			advance(t, d, api.DeletionFactorAge)
			from := d.Clock.Now().Add(api.DeletionFactorAge)
			s.newCodes(t)
			code := s.codes[0]
			try := func(secret string, act uint64) *httptest.ResponseRecorder {
				return stepUpBody(t, h, s.token, stepUpBackup, secret, act)
			}
			left := func(want int) {
				t.Helper()
				if n, err := repo.CountRecoveryCodes(t.Context(), s.user.ID); err != nil || int(n) != want {
					t.Errorf("%d backup codes are left (%v), want %d", n, err, want)
				}
			}
			for range 6 { // more than the free wrong guesses: a right code is none
				rec := try(code, actDeletion)
				var body []any
				if err := cborx.Unmarshal(rec.Body.Bytes(), &body); err != nil || rec.Code != http.StatusForbidden ||
					len(body) != 4 || body[0] != "E_FACTOR_TOO_NEW" || body[3] != uint64(from.Unix()) {
					t.Fatalf("a code of the new set = %d %v (%v), want 403 E_FACTOR_TOO_NEW and %d", rec.Code, body, err, from.Unix())
				}
			}
			left(len(s.codes))
			refusedStepUp(t, "a wrong code", try("wrong", actDeletion))
			left(len(s.codes))

			// For another act the set is not too new, and a used code is a wrong secret, not a new one.
			stepUpToken(t, try(s.codes[1], 0))
			refusedStepUp(t, "a used code", try(s.codes[1], actDeletion))
			left(len(s.codes) - 1)

			advance(t, d, from.Sub(d.Clock.Now()))
			if err := prove(t, d, s.token, s.byPassword(t), stepUpToken(t, try(code, actDeletion))); err != nil {
				t.Errorf("at the time the refusal named the same code answers %v", err)
			}
			left(len(s.codes) - 2)
		})
	}
}

// TestAnOldFactorCountsBesideANewOne: the wait is for the factor that is used, not for the account.
func TestAnOldFactorCountsBesideANewOne(t *testing.T) {
	h, d := newPasskeyAPI(t)
	s := settle(t, h, d)
	advance(t, d, api.DeletionFactorAge)
	s.newCodes(t)
	if err := prove(t, d, s.token, s.byPassword(t), s.byPasskey(t)); err != nil {
		t.Errorf("an old passkey beside new backup codes: %v", err)
	}
	s.newPasskey(t)
	if err := prove(t, d, s.token, s.byPassword(t), s.byCode(t)); err != nil {
		t.Errorf("an old authenticator beside a new passkey: %v", err)
	}
}

// Without a password the factor is the whole proof, and the same wait holds for it.
func TestANewFactorOnAnAccountWithoutAPassword(t *testing.T) {
	h, d := newPasskeyAPI(t)
	_, _, token := seedAPISession(t, d)
	old := newVirtualAuthenticator(t, d.Domain, true)
	enrolPasskey(t, h, token, old)
	advance(t, d, api.DeletionFactorAge)
	added := newVirtualAuthenticator(t, d.Domain, true)
	enrolPasskeyWith(t, h, token, added, stepUpToken(t, passkeyStepUp(t, h, token, old)))

	fromNew := stepUpToken(t, passkeyStepUp(t, h, token, added, actDeletion))
	if _, ok := tooNewUntil(prove(t, d, token, fromNew)); !ok {
		t.Error("the new passkey confirms the deletion at once")
	}
	fromOld := stepUpToken(t, passkeyStepUp(t, h, token, old, actDeletion))
	if err := prove(t, d, token, fromNew, fromOld); err != nil {
		t.Errorf("the old passkey, given with the new one: %v", err)
	}
}

// TestAnAuthenticatorCountsFromItsConfirmation: the row of an authenticator keeps the time of the first secret that was
// ever begun, so an enrolment that somebody left unfinished long ago would make a new one look old.
func TestAnAuthenticatorCountsFromItsConfirmation(t *testing.T) {
	h, d := newPasskeyAPI(t)
	user, _, token := seedAPISession(t, d)
	pw := seedPassword(t, d, user, "correct horse battery staple")
	s := &settled{h: h, d: d, user: user, token: token, password: pw}
	firstPasskey(s, t)
	begun, _ := cborx.Marshal([]any{s.change(t)})
	if res := postCBORAuth(h, "/v1/auth/totp/enroll", begun, token); res.Code != http.StatusOK {
		t.Fatalf("totp/enroll = %d (%x), want 200", res.Code, res.Body.Bytes())
	}
	advance(t, d, api.DeletionFactorAge)

	s.secret, _ = enrolTOTPWith(t, h, d, token, s.change(t))
	if _, ok := tooNewUntil(prove(t, d, token, s.byPassword(t), s.byCode(t))); !ok {
		t.Error("a new authenticator confirms the deletion at once, because an old enrolment was never finished")
	}
}

// TestAYoungAccountCountsAllItsFactors: who has just signed up can delete the account again.
func TestAYoungAccountCountsAllItsFactors(t *testing.T) {
	h, d := newPasskeyAPI(t)
	s := settle(t, h, d)
	advance(t, d, api.DeletionFactorAge-d.Clock.Now().Sub(time.Unix(s.user.Created, 0))-time.Minute)
	s.newCodes(t)
	s.newPasskey(t)
	s.byBackupCode(t) // counts, so it is taken
	password, passkey := s.byPassword(t), s.byPasskey(t)
	advance(t, d, time.Minute)
	if _, ok := tooNewUntil(prove(t, d, s.token, password, passkey)); !ok {
		t.Error("the account is not young any more, and its new passkey counts")
	}
	d.Clock.(*clock.Fake).Advance(-time.Second)
	if err := prove(t, d, s.token, password, passkey); err != nil {
		t.Errorf("a second before, all factors count: %v", err)
	}
}

// TestAnAccountFromTheFutureIsNotYoung: the server's clock ran ahead when the account was made, or it starts far back
// before the time service has corrected it. That must not make every factor count.
func TestAnAccountFromTheFutureIsNotYoung(t *testing.T) {
	for name, c := range map[string]struct {
		created time.Duration // from now
		counts  bool
	}{
		"made this second":             {0, true},
		"made a second from now":       {time.Second, false},
		"made thirty days from now":    {30 * 24 * time.Hour, false},
		"made just within the wait":    {-api.DeletionFactorAge + time.Second, true},
		"made as long ago as the wait": {-api.DeletionFactorAge, false},
	} {
		t.Run(name, func(t *testing.T) {
			p := newDeletionProof()
			now := p.clk.Now()
			factor, _ := p.s.IssueForDeletion(p.user, p.session, api.DeletionProof{Half: api.ProvedFactor, Added: now.Unix()})
			err := p.s.SpendForDeletion([]string{p.token(api.ProvedPassword), factor}, p.user, p.session,
				api.DeletionAccount{Created: now.Add(c.created).Unix(), HasPassword: true})
			if c.counts && err != nil {
				t.Errorf("a new factor on this account answers %v, want it to count", err)
			}
			if from, ok := tooNewUntil(err); !c.counts && (!ok || !from.Equal(now.Add(api.DeletionFactorAge))) {
				t.Errorf("a new factor on this account answers %v, want E_FACTOR_TOO_NEW from %v", err, now.Add(api.DeletionFactorAge))
			}
		})
	}
}

// TestAProofDiesWhenTheSignInChanges: who changes how the account signs in, from whichever device, takes away what
// somebody at another device had already confirmed.
func TestAProofDiesWhenTheSignInChanges(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for name, c := range map[string]struct {
			change func(*settled, *testing.T)
			dead   bool
		}{
			"the password changes":            {(*settled).newPassword, true},
			"the authenticator goes":          {(*settled).removeTOTP, true},
			"the authenticator is replaced":   {(*settled).newTOTP, true},
			"a passkey is added":              {(*settled).newPasskey, true},
			"a passkey goes":                  {(*settled).removePasskey, true},
			"the backup codes are replaced":   {(*settled).newCodes, true},
			"nothing changes":                 {func(*settled, *testing.T) {}, false},
			"a backup code is used elsewhere": {func(s *settled, t *testing.T) { s.byBackupCode(t) }, false},
			"a code is used elsewhere":        {func(s *settled, t *testing.T) { s.byCode(t) }, false},
			"the passkey is used elsewhere":   {func(s *settled, t *testing.T) { s.byPasskey(t) }, false},
		} {
			t.Run(engine+", "+name, func(t *testing.T) {
				s := settle(t, h, d)
				advance(t, d, api.DeletionFactorAge)
				proofs := []string{s.byPassword(t), s.byPasskey(t)}
				elsewhere := *s
				elsewhere.token = secondSession(t, d, s.user)
				c.change(&elsewhere, t)
				err := prove(t, d, s.token, proofs...)
				if c.dead && !isCode(err, server.CodeStepUp) || !c.dead && err != nil {
					t.Errorf("the proofs answer %v, want dead = %v", err, c.dead)
				}
			})
		}
	}
}

// noCodesSeen is a store whose backup codes work but are not listed: the state of an account that gets its codes between
// the two reads of a step-up.
type noCodesSeen struct {
	store.Repository
	now *atomic.Bool
}

func (r noCodesSeen) ListRecoveryCodes(ctx context.Context, user id.ID) ([]store.RecoveryCodeRow, error) {
	if r.now.Load() {
		return nil, nil
	}
	return r.Repository.ListRecoveryCodes(ctx, user)
}

func TestAFactorOfUnknownAgeIsNew(t *testing.T) {
	unseen := &atomic.Bool{}
	h, d, _ := newPasskeyAPIOn(t, noCodesSeen{newAPIRepo(t), unseen}, "", false, nil)
	s := settle(t, h, d)
	unseen.Store(true)
	advance(t, d, api.DeletionFactorAge)
	if _, ok := tooNewUntil(prove(t, d, s.token, s.byPassword(t), s.byBackupCode(t))); !ok {
		t.Error("a backup code from a set that the step-up did not see confirms the deletion")
	}
}
