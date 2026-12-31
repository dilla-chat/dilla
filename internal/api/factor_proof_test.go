package api_test

import (
	"bytes"
	"context"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"github.com/pquerna/otp/totp"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// A change to how an account signs in is confirmed with a factor the account has, never with the password alone.

// codeStepUp is a step-up for such a change by the next code of the account's authenticator, as the store holds it.
func codeStepUp(t *testing.T, h http.Handler, d api.Deps, token string) string {
	t.Helper()
	sess, err := d.Sessions.Resolve(t.Context(), token)
	if err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	row, err := d.Repo.GetTOTP(t.Context(), sess.UserID)
	if err != nil || row.ConfirmedAt == nil {
		t.Fatalf("this account has no authenticator to step up with (%v)", err)
	}
	advance(t, d, 30*time.Second) // a code works once
	code, err := totp.GenerateCode(string(row.Secret), d.Clock.Now())
	if err != nil {
		t.Fatalf("GenerateCode: %v", err)
	}
	return stepUp(t, h, token, stepUpTOTP, code)
}

// issueStepUp is such a token without a factor: for the tests of what takes one.
func issueStepUp(t *testing.T, d api.Deps, user id.ID, sessHash []byte) string {
	t.Helper()
	token, err := d.IssueStepUpForTest(t.Context(), user, sessHash)
	if err != nil {
		t.Fatalf("IssueStepUpForTest: %v", err)
	}
	return token
}

// hashCounter counts what is computed for a password, right or wrong, new or old.
type hashCounter struct {
	testHasher
	n *atomic.Int64
}

func (h hashCounter) Hash(ctx context.Context, pw string) (string, error) {
	h.n.Add(1)
	return h.testHasher.Hash(ctx, pw)
}

func (h hashCounter) Verify(ctx context.Context, pw, phc string) (bool, bool, error) {
	h.n.Add(1)
	return h.testHasher.Verify(ctx, pw, phc)
}

// refusedWith fails unless res is 403 with that code.
func refusedWith(t *testing.T, what string, res *httptest.ResponseRecorder, code string) {
	t.Helper()
	if res.Code != http.StatusForbidden || errorCode(t, res) != code {
		t.Errorf("%s = %d (%x), want 403 %s", what, res.Code, res.Body.Bytes(), code)
	}
}

// changePassword posts the body as it is.
func changePassword(t *testing.T, h http.Handler, token string, elements ...any) *httptest.ResponseRecorder {
	t.Helper()
	return postCBORAuth(h, "/v1/auth/password", cborBody(t, elements), token)
}

func TestThePasswordGivesNoTokenForAChange(t *testing.T) {
	h, d := newPasskeyAPI(t)
	s := settle(t, h, d)
	for name, act := range map[string][]any{"act left out": nil, "act 0": {uint64(0)}} {
		refusedWith(t, "the right password, "+name, stepUpBody(t, h, s.token, append([]any{stepUpPassword, s.password}, act...)...), "E_STEP_UP_FACTOR")
	}
	// One half of the proof for a deletion is still the password.
	stepUpToken(t, stepUpBody(t, h, s.token, stepUpPassword, s.password, actDeletion))
}

// TestTheRefusalSaysNothingAboutThePassword: the refusal comes before the password is looked at, so nobody can try
// passwords here, and nothing they do locks the person out of a real confirmation.
func TestTheRefusalSaysNothingAboutThePassword(t *testing.T) {
	hashed := &atomic.Int64{}
	free := config.Default().Auth.Lockout.FreeAttempts
	h, d := newTestAPIFull(t, func(c *config.Config) { c.Limits.Rate.LoginFailedBurst = free + 1 },
		func(d *api.Deps) { d.Hasher = hashCounter{n: hashed} })
	u, _, token := seedAPISession(t, d)
	pw := seedPassword(t, d, u, "correct horse battery staple")
	_, codes := enrolTOTP(t, h, d, token)
	_, _, bare := seedAPISession(t, d) // no password at all
	hashed.Store(0)

	want := stepUpRaw(h, token, stepUpPassword, pw)
	refusedWith(t, "the right password", want, "E_STEP_UP_FACTOR")
	for range 2 * (free + 1) { // more often than a guess is let through, on any of the ledgers
		for what, res := range map[string]*httptest.ResponseRecorder{
			"the right password":  stepUpRaw(h, token, stepUpPassword, pw),
			"a wrong password":    stepUpRaw(h, token, stepUpPassword, "wrong"),
			"an empty password":   stepUpRaw(h, token, stepUpPassword, ""),
			"no password to have": stepUpRaw(h, bare, stepUpPassword, "wrong"),
		} {
			if res.Code != want.Code || !bytes.Equal(res.Body.Bytes(), want.Body.Bytes()) {
				t.Fatalf("%s = %d (%x), want the same answer as for the right one: %d (%x)", what, res.Code, res.Body.Bytes(), want.Code, want.Body.Bytes())
			}
		}
	}
	if n := hashed.Load(); n != 0 {
		t.Errorf("the refusals computed %d hashes, want none", n)
	}
	// All free guesses are still there, and not one more.
	for i := range free {
		refusedWith(t, "a wrong backup code", stepUpRaw(h, token, stepUpBackup, "wrong"), "E_STEP_UP")
		if t.Failed() {
			t.Fatalf("at guess %d of %d: the refusals were counted", i+1, free)
		}
	}
	if res := stepUpRaw(h, token, stepUpBackup, codes[0]); res.Code != http.StatusCreated {
		t.Errorf("the right code after %d wrong ones = %d, want 201", free, res.Code)
	}
}

// The ways to confirm a change with a factor.
var changeFactors = map[string]func(*settled, *testing.T) string{
	"a code": func(s *settled, t *testing.T) string { return codeStepUp(t, s.h, s.d, s.token) },
	"a backup code": func(s *settled, t *testing.T) string {
		code := s.codes[0]
		s.codes = s.codes[1:]
		return stepUp(t, s.h, s.token, stepUpBackup, code)
	},
	"a passkey": func(s *settled, t *testing.T) string {
		return stepUpToken(t, passkeyStepUp(t, s.h, s.token, s.passkey))
	},
}

func TestEachFactorConfirmsEachChange(t *testing.T) {
	const next = "another horse battery staple"
	begin := func(t *testing.T, s *settled, route, tok string) *httptest.ResponseRecorder {
		return postCBORAuth(s.h, route, cborBody(t, []any{tok}), s.token)
	}
	changes := map[string]struct {
		noPassword bool
		prepare    func(*testing.T, *settled)
		do         func(*testing.T, *settled, string) *httptest.ResponseRecorder
		want       int
	}{
		"enrol an authenticator": {
			// An account has one at most, so the old one goes first, and with it the way to confirm this with a code.
			prepare: func(t *testing.T, s *settled) { s.removeTOTP(t) },
			do: func(t *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return begin(t, s, "/v1/auth/totp/enroll", tok)
			},
			want: http.StatusOK,
		},
		"register a passkey": {
			do: func(t *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return begin(t, s, "/v1/auth/passkey/register/begin", tok)
			},
			want: http.StatusOK,
		},
		"remove a factor": {
			do: func(_ *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return removeFactor(s.h, s.token, tok, 1, s.passkeyID)
			},
			want: http.StatusNoContent,
		},
		"new backup codes": {
			do: func(_ *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return newCodes(s.h, s.token, tok)
			},
			want: http.StatusOK,
		},
		"a first password": {
			noPassword: true,
			do: func(t *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return changePassword(t, s.h, s.token, nil, next, tok)
			},
			want: http.StatusNoContent,
		},
		"a changed password": {
			do: func(t *testing.T, s *settled, tok string) *httptest.ResponseRecorder {
				return changePassword(t, s.h, s.token, s.password, next, tok)
			},
			want: http.StatusNoContent,
		},
	}
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for change, c := range changes {
			for factor, confirm := range changeFactors {
				if change == "enrol an authenticator" && factor == "a code" {
					continue
				}
				t.Run(engine+", "+change+" with "+factor, func(t *testing.T) {
					s := settleWith(t, h, d, !c.noPassword)
					if c.prepare != nil {
						c.prepare(t, s)
					}
					tok := confirm(s, t)
					if res := c.do(t, s, tok); res.Code != c.want {
						t.Fatalf("answered %d (%x), want %d", res.Code, res.Body.Bytes(), c.want)
					}
					refusedWith(t, "the same token again", newCodes(h, s.token, tok), "E_STEP_UP")
				})
			}
		}
	}
}

func TestAChangedPasswordNeedsAFactor(t *testing.T) {
	const next = "another horse battery staple"
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			hashed := &atomic.Int64{}
			h, d := newTestAPIFullWithRepo(t, repo, func(c *config.Config) { c.Limits.Rate.LoginBurst = 1000 },
				func(d *api.Deps) { d.Hasher = hashCounter{n: hashed} })
			u, _, token := seedAPISession(t, d)
			pw := seedPassword(t, d, u, "correct horse battery staple")
			secret, codes := enrolTOTP(t, h, d, token)
			_, _, strangers := seedAPISession(t, d)
			_, strangersCodes := enrolTOTP(t, h, d, strangers)
			backup := func(token string) string {
				t.Helper()
				code := codes[0]
				codes = codes[1:]
				return stepUp(t, h, token, stepUpBackup, code)
			}
			spent := backup(token)
			codes = codesOf(t, newCodes(h, token, spent))
			code, err := totp.GenerateCode(secret, d.Clock.Now())
			if err != nil {
				t.Fatalf("GenerateCode: %v", err)
			}

			for name, c := range map[string]struct {
				appended []any
				code     string
			}{
				"two elements":                  {nil, "E_STEP_UP_FACTOR"},
				"a null token":                  {[]any{nil}, "E_STEP_UP_FACTOR"},
				"a token nobody made":           {[]any{"x"}, "E_STEP_UP"},
				"a spent token":                 {[]any{spent}, "E_STEP_UP"},
				"a token of another device":     {[]any{backup(secondSession(t, d, u))}, "E_STEP_UP"},
				"a token of another account":    {[]any{stepUp(t, h, strangers, stepUpBackup, strangersCodes[0])}, "E_STEP_UP"},
				"the factor's for a deletion":   {[]any{stepUpToken(t, stepUpBody(t, h, token, stepUpTOTP, code, actDeletion))}, "E_STEP_UP"},
				"the password's for a deletion": {[]any{stepUpToken(t, stepUpBody(t, h, token, stepUpPassword, pw, actDeletion))}, "E_STEP_UP"},
			} {
				hashed.Store(0)
				for _, old := range []string{pw, "not the password"} { // the answer does not tell them apart
					refusedWith(t, name, changePassword(t, h, token, append([]any{old, next}, c.appended...)...), c.code)
				}
				if n := hashed.Load(); n != 0 {
					t.Errorf("%s: the refusal computed %d hashes, want none", name, n)
				}
				if status, _ := login(t, h, u.Username, pw); status != http.StatusOK {
					t.Errorf("%s: the old password signs in with %d, want 200", name, status)
				}
			}
			if row, err := d.Repo.GetPasswordChangedAt(t.Context(), u.ID); err != nil || row != nil {
				t.Errorf("a refused change is on record at %v (%v)", row, err)
			}

			good := backup(token)
			if res := changePassword(t, h, token, pw, next, good); res.Code != http.StatusNoContent {
				t.Fatalf("the control = %d (%x), want 204", res.Code, res.Body.Bytes())
			}
			if status, _ := login(t, h, u.Username, pw); status != http.StatusUnauthorized {
				t.Errorf("the old password after the change = %d, want 401", status)
			}
			refusedWith(t, "the token again", changePassword(t, h, token, next, pw, good), "E_STEP_UP")
		})
	}
}

func TestAWrongOldPasswordSpendsNoToken(t *testing.T) {
	const next = "another horse battery staple"
	h, d := newTestAPIWithConfig(t, func(c *config.Config) { c.Limits.Rate.LoginFailedBurst = 1000 })
	free := d.Config.Auth.Lockout.FreeAttempts
	account := func() (pw, token, step string) {
		u, _, token := seedAPISession(t, d)
		pw = seedPassword(t, d, u, "correct horse battery staple")
		enrolTOTP(t, h, d, token)
		return pw, token, codeStepUp(t, h, d, token)
	}

	pw, token, step := account()
	for range 3 * (free + 1) { // no guess, so none is counted
		refusedWith(t, "a wrong password without a token", changePassword(t, h, token, "wrong", next), "E_STEP_UP_FACTOR")
	}
	for range free {
		refusedWith(t, "a wrong password", changePassword(t, h, token, "wrong", next, step), "E_FORBIDDEN")
	}
	if res := changePassword(t, h, token, pw, next, step); res.Code != http.StatusNoContent {
		t.Errorf("the right password with the same token = %d (%x), want 204", res.Code, res.Body.Bytes())
	}

	// One guess more, and the right one is not looked at either. The token outlives that.
	pw, token, step = account()
	for range free + 1 {
		changePassword(t, h, token, "wrong", next, step)
	}
	if res := changePassword(t, h, token, pw, next, step); res.Code != http.StatusTooManyRequests {
		t.Errorf("the right password after %d wrong ones = %d, want 429", free+1, res.Code)
	}
	codesOf(t, newCodes(h, token, step))
}

// TestAPasswordChangeLooksForAFactorAgainUnderTheLock: the account had no factor when the request was checked and has
// one when it writes.
func TestAPasswordChangeLooksForAFactorAgainUnderTheLock(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, hook := newPasskeyAPIOn(t, repo, "", true, nil)
		for name, first := range map[string]bool{"a first password": true, "a changed password": false} {
			t.Run(engine+", "+name, func(t *testing.T) {
				u, _, token := seedAPISession(t, d)
				var old any
				if !first {
					old = seedPassword(t, d, u, "correct horse battery staple")
				}
				before, _ := repo.GetPasswordCredential(t.Context(), u.ID)
				hook.arm(func() { seedCredentialAt(t, d, u.ID, 1) })
				refusedWith(t, "the change", changePassword(t, h, token, old, "another horse battery staple", nil), "E_STEP_UP")
				if after, _ := repo.GetPasswordCredential(t.Context(), u.ID); after != before {
					t.Error("the refused change wrote the password")
				}
			})
		}
	}
}

func TestAnAccountWithoutAFactorAddsItsFirst(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for state, account := range map[string]func(*testing.T) (store.UserRow, string){
			"after the sign-up": func(t *testing.T) (store.UserRow, string) {
				u, _, token := seedAPISession(t, d)
				seedPassword(t, d, u, "correct horse battery staple")
				owe(t, d, u.ID)
				return u, token
			},
			"after a reset by the host": func(t *testing.T) (store.UserRow, string) {
				s := settle(t, h, d)
				if err := ops.ResetFactors(t.Context(), repo, nil, s.user.ID, d.Clock.Now().Unix()); err != nil {
					t.Fatalf("ResetFactors: %v", err)
				}
				return s.user, s.token
			},
		} {
			for factor, add := range map[string]func(*testing.T, string){
				"an authenticator": func(t *testing.T, token string) { enrolTOTP(t, h, d, token) },
				"a passkey": func(t *testing.T, token string) {
					enrolPasskey(t, h, token, newVirtualAuthenticator(t, d.Domain, true))
				},
			} {
				t.Run(engine+", "+state+", "+factor, func(t *testing.T) {
					u, token := account(t)
					add(t, token)
					if row, err := repo.GetUser(t.Context(), u.ID); err != nil || row.FactorOwed {
						t.Errorf("the account still owes a factor (%v)", err)
					}
					// The next one takes the first.
					refusedStepUp(t, "a second factor", postCBORAuth(h, "/v1/auth/passkey/register/begin", cborBody(t, []any{nil}), token))
				})
			}
		}
	}
}

// TestAProofDoesNotOutliveTheWayItWasMade: somebody confirms with a factor, then the owner changes how the account signs in
// on another device. Neither the token nor what was begun with it changes anything after that.
func TestAProofDoesNotOutliveTheWayItWasMade(t *testing.T) {
	const next = "another horse battery staple"
	raw := func(t *testing.T, s *settled, route string, elements ...any) *httptest.ResponseRecorder {
		return postCBORAuth(s.h, route, cborBody(t, elements), s.token)
	}
	// begun opens an enrolment and returns the request that completes it.
	begun := func(t *testing.T, s *settled, route, tok string) []any {
		t.Helper()
		res := raw(t, s, route, tok)
		if res.Code != http.StatusOK {
			t.Fatalf("%s = %d (%x), want 200", route, res.Code, res.Body.Bytes())
		}
		var out []any
		if err := cborx.Unmarshal(res.Body.Bytes(), &out); err != nil || len(out) != 2 {
			t.Fatalf("%s: %v (%v)", route, out, err)
		}
		return out
	}
	noTOTP := func(t *testing.T, s *settled) { s.removeTOTP(t) }
	// Each one makes its token when it is called and returns the request that would use it.
	uses := map[string]struct {
		prepare func(*testing.T, *settled)
		take    func(*testing.T, *settled) func() *httptest.ResponseRecorder
	}{
		"the token begins a passkey": {nil, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			tok := s.change(t)
			return func() *httptest.ResponseRecorder { return raw(t, s, "/v1/auth/passkey/register/begin", tok) }
		}},
		"the token begins an authenticator": {noTOTP, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			tok := s.change(t)
			return func() *httptest.ResponseRecorder { return raw(t, s, "/v1/auth/totp/enroll", tok) }
		}},
		"the token makes new codes": {nil, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			tok := s.change(t)
			return func() *httptest.ResponseRecorder { return newCodes(s.h, s.token, tok) }
		}},
		"the token removes a factor": {nil, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			tok := s.change(t)
			return func() *httptest.ResponseRecorder { return removeFactor(s.h, s.token, tok, 1, s.passkeyID) }
		}},
		"the token changes the password": {nil, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			tok := s.change(t)
			return func() *httptest.ResponseRecorder { return changePassword(t, s.h, s.token, s.password, next, tok) }
		}},
		"a passkey begun with it is finished": {nil, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			ceremony, options := ceremonyAndOptions(t, raw(t, s, "/v1/auth/passkey/register/begin", s.change(t)).Body.Bytes())
			response := newVirtualAuthenticator(t, s.d.Domain, true).register(t, options)
			return func() *httptest.ResponseRecorder {
				return raw(t, s, "/v1/auth/passkey/register/finish", ceremony, response, "Another")
			}
		}},
		"an authenticator begun with it is confirmed": {noTOTP, func(t *testing.T, s *settled) func() *httptest.ResponseRecorder {
			secret, _ := begun(t, s, "/v1/auth/totp/enroll", s.change(t))[0].(string)
			return func() *httptest.ResponseRecorder {
				code, err := totp.GenerateCode(secret, s.d.Clock.Now())
				if err != nil {
					t.Fatalf("GenerateCode: %v", err)
				}
				return raw(t, s, "/v1/auth/totp/confirm", code)
			}
		}},
	}
	// What the owner does on another device. An account keeps a factor through each of them.
	owner := map[string]func(*settled, *testing.T){
		"removes the factor it was made with": func(s *settled, t *testing.T) {
			s.newPasskeyBeside(t)
			s.removePasskey(t)
		},
		"makes new backup codes": (*settled).newCodes,
		"changes the password":   (*settled).newPassword,
		"adds a factor":          (*settled).newPasskeyBeside,
		"asks the host for a reset": func(s *settled, t *testing.T) {
			if err := ops.ResetFactors(t.Context(), s.d.Repo, nil, s.user.ID, s.d.Clock.Now().Unix()); err != nil {
				t.Fatalf("ResetFactors: %v", err)
			}
			firstPasskey(s, t)
		},
		"does nothing": nil,
	}
	for engine, repo := range policyEngines(t) {
		h, d, hook := newPasskeyAPIOn(t, repo, "", true, nil)
		for what, use := range uses {
			for change, do := range owner {
				for when, between := range map[string]bool{"before the request": false, "between its check and its write": true} {
					if between && what == "the token begins a passkey" {
						continue // its transaction writes the ceremony alone; the finish is the one that counts
					}
					t.Run(engine+", "+what+", the owner "+change+" "+when, func(t *testing.T) {
						s := settle(t, h, d)
						if use.prepare != nil {
							use.prepare(t, s)
						}
						request := use.take(t, s)
						if do == nil {
							if res := request(); res.Code != http.StatusOK && res.Code != http.StatusNoContent {
								t.Fatalf("the control = %d (%x)", res.Code, res.Body.Bytes())
							}
							return
						}
						elsewhere := *s
						elsewhere.token = secondSession(t, d, s.user)
						if between {
							hook.arm(func() { do(&elsewhere, t) })
						} else {
							do(&elsewhere, t)
						}
						before := changesOf(t, h, s.token)
						res := request()
						if what == "an authenticator begun with it is confirmed" && change == "asks the host for a reset" {
							if res.Code != http.StatusNotFound { // the reset took the secret as well
								t.Errorf("the request = %d (%x), want 404", res.Code, res.Body.Bytes())
							}
						} else {
							refusedWith(t, "the request", res, "E_STEP_UP")
						}
						if after := changesOf(t, h, s.token); !between && len(after) != len(before) {
							t.Errorf("the refused request is listed: %v", after[0])
						}
					})
				}
			}
		}
	}
}

// newPasskeyBeside adds a passkey and goes on using the one the account had.
func (s *settled) newPasskeyBeside(t *testing.T) {
	t.Helper()
	enrolPasskeyWith(t, s.h, s.token, newVirtualAuthenticator(t, s.d.Domain, true), s.change(t))
}
