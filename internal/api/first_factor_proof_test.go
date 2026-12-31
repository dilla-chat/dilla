package api_test

import (
	"context"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
)

// An account without a factor can confirm its first one with the password. This server takes that proof and does not ask
// for it: TestAnAccountWithoutAFactorAddsItsFirst is the same without one.

func provePassword(t *testing.T, h http.Handler, d api.Deps, token, password string) *httptest.ResponseRecorder {
	t.Helper()
	d.Clock.(*clock.Fake).Advance(time.Second) // nobody types faster, and the route takes one a second
	return sendPassword(t, h, token, password)
}

func sendPassword(t *testing.T, h http.Handler, token, password string) *httptest.ResponseRecorder {
	t.Helper()
	return postCBORAuth(h, "/v1/auth/stepup/first", cborBody(t, []any{password}), token)
}

// afterReset is an account that had factors until its host reset them. Its session goes on.
func afterReset(t *testing.T, h http.Handler, d api.Deps) *settled {
	t.Helper()
	s := settle(t, h, d)
	if err := ops.ResetFactors(t.Context(), d.Repo, nil, s.user.ID, d.Clock.Now().Unix()); err != nil {
		t.Fatalf("ResetFactors: %v", err)
	}
	return s
}

func TestThePasswordConfirmsAFirstFactor(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for factor, add := range map[string]func(*testing.T, *settled, string){
			"an authenticator": func(t *testing.T, s *settled, proof string) { enrolTOTPWith(t, h, d, s.token, proof) },
			"a passkey": func(t *testing.T, s *settled, proof string) {
				enrolPasskeyWith(t, h, s.token, newVirtualAuthenticator(t, d.Domain, true), proof)
			},
		} {
			t.Run(engine+", "+factor, func(t *testing.T) {
				s := afterReset(t, h, d)
				refusedWith(t, "a wrong password", provePassword(t, h, d, s.token, "wrong"), "E_STEP_UP")
				proof := stepUpToken(t, provePassword(t, h, d, s.token, s.password))
				add(t, s, proof)
				if u, err := repo.GetUser(t.Context(), s.user.ID); err != nil || u.FactorOwed {
					t.Errorf("the account still owes a factor (%v)", err)
				}
				if _, ok := d.StepUps.SpendForFirstFactor(proof, sessionHash(t, d, s.token), signInOf(t, d, s.user.ID)); ok {
					t.Error("the proof was not used up")
				}
			})
		}
	}
}

// signInOf is how the account signs in now, which a proof is bound to.
func signInOf(t *testing.T, d api.Deps, user id.ID) [32]byte {
	t.Helper()
	digest, err := d.SignInForTest(t.Context(), user)
	if err != nil {
		t.Fatalf("SignInForTest: %v", err)
	}
	return digest
}

// Once there is a factor the password is worth nothing again, right or wrong, and is not even looked at.
func TestAnAccountWithAFactorDoesNotProveThePassword(t *testing.T) {
	hashed := &atomic.Int64{}
	h, d := newTestAPIFull(t, nil, func(d *api.Deps) { d.Hasher = hashCounter{n: hashed} })
	u, _, token := seedAPISession(t, d)
	pw := seedPassword(t, d, u, "correct horse battery staple")
	enrolTOTP(t, h, d, token)
	hashed.Store(0)
	free := config.Default().Auth.Lockout.FreeAttempts
	for range free + 2 {
		refusedWith(t, "the right password", provePassword(t, h, d, token, pw), "E_STEP_UP_FACTOR")
		refusedWith(t, "a wrong password", provePassword(t, h, d, token, "wrong"), "E_STEP_UP_FACTOR")
	}
	if n := hashed.Load(); n != 0 {
		t.Errorf("%d hashes were computed, want none", n)
	}
}

func TestAnAccountWithoutAPasswordHasNoneToProve(t *testing.T) {
	h, d := newPasskeyAPI(t)
	u, _, token := seedAPISession(t, d)
	owe(t, d, u.ID)
	if res := provePassword(t, h, d, token, "anything"); res.Code != http.StatusBadRequest || errorCode(t, res) != "E_INVALID_REQUEST" {
		t.Errorf("no password = %d (%x), want 400 E_INVALID_REQUEST", res.Code, res.Body.Bytes())
	}
}

// Somebody with a kept session must not find the password out here.
func TestGuessesAtThePasswordForAFirstFactorAreCounted(t *testing.T) {
	h, d := newPasskeyAPI(t)
	s := afterReset(t, h, d)
	free := config.Default().Auth.Lockout.FreeAttempts
	refusedWith(t, "a wrong password", provePassword(t, h, d, s.token, "wrong"), "E_STEP_UP")
	for range free {
		provePassword(t, h, d, s.token, "wrong")
	}
	if res := provePassword(t, h, d, s.token, s.password); res.Code != http.StatusTooManyRequests {
		t.Errorf("the right password after %d wrong ones = %d, want 429", free+1, res.Code)
	}
}

// The proof is for a first factor and nothing else, and no other proof stands in for it.
func TestAProofForAFirstFactorIsForNothingElse(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d := newTestAPIFullWithRepo(t, repo, nil, func(d *api.Deps) { d.StepUps = api.NewStepUps(d.Clock, time.Minute) })
			owner, _, token := seedAPISession(t, d) // without a factor, and not marked as owing one
			password := seedPassword(t, d, owner, "correct horse battery staple")
			proof := stepUpToken(t, provePassword(t, h, d, token, password))
			confirms := stepUpToken(t, stepUpBody(t, h, token, stepUpPassword, password, actDeletion)) // before there is a server to own
			hash, digest := sessionHash(t, d, token), signInOf(t, d, owner.ID)

			body := botInstallationWith(t, h, token, proof)
			refusedWith(t, "the Bot's installation", putCBORAuth(h, "/v1/communities/"+seedBotCommunity(t, d, owner.ID).String()+"/bot", body, token), "E_STEP_UP")
			if err := prove(t, d, token, proof); err == nil {
				t.Error("it confirms a deletion")
			}
			if _, ok := d.StepUps.Valid(proof, hash, digest); ok {
				t.Error("it counts for a change to the sign-in")
			}
			for what, other := range map[string]string{
				"a proof for a change":     issueStepUp(t, d, owner.ID, hash),
				"a proof for the deletion": confirms,
			} {
				if _, ok := d.StepUps.SpendForFirstFactor(other, hash, digest); ok {
					t.Errorf("%s stands in for it", what)
				}
			}
			if _, ok := d.StepUps.SpendForFirstFactor(proof, []byte("another session"), digest); ok {
				t.Error("another session can use it")
			}
			if user, ok := d.StepUps.SpendForFirstFactor(proof, hash, digest); !ok || user != owner.ID {
				t.Error("it is no longer good for what it was made for")
			}
			if _, ok := d.StepUps.SpendForFirstFactor(proof, hash, digest); ok {
				t.Error("it can be used twice")
			}
		})
	}
}

// Two devices have both proved the password, or the password is changed after one has: what was begun with the older proof
// adds nothing.
func TestAFirstFactorBegunWithAnOlderProofIsRefused(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for what, meanwhile := range map[string]func(*testing.T, *settled){
			"another device was first": func(t *testing.T, s *settled) {
				enrolPasskeyWith(t, h, s.token, newVirtualAuthenticator(t, d.Domain, true), stepUpToken(t, provePassword(t, h, d, s.token, s.password)))
			},
			"the password was changed": func(t *testing.T, s *settled) { seedPassword(t, d, s.user, "another horse battery staple") },
			"nothing happened":         nil,
		} {
			t.Run(engine+", "+what, func(t *testing.T) {
				s := afterReset(t, h, d)
				proof := stepUpToken(t, provePassword(t, h, d, s.token, s.password))
				ceremony, options := ceremonyAndOptions(t, postCBORAuth(h, "/v1/auth/passkey/register/begin", cborBody(t, []any{proof}), s.token).Body.Bytes())
				if meanwhile != nil {
					meanwhile(t, s)
				}
				before, err := repo.ListWebauthnCredentials(t.Context(), s.user.ID, d.Domain)
				if err != nil {
					t.Fatalf("ListWebauthnCredentials: %v", err)
				}
				res := postCBORAuth(h, "/v1/auth/passkey/register/finish",
					cborBody(t, []any{ceremony, newVirtualAuthenticator(t, d.Domain, true).register(t, options), "Mine"}), s.token)
				if meanwhile == nil {
					if res.Code != http.StatusOK {
						t.Fatalf("the control = %d (%x), want 200", res.Code, res.Body.Bytes())
					}
					return
				}
				refusedWith(t, "the finish", res, "E_STEP_UP")
				after, err := repo.ListWebauthnCredentials(t.Context(), s.user.ID, d.Domain)
				if err != nil || len(after) != len(before) {
					t.Errorf("%d passkeys, want %d (%v)", len(after), len(before), err)
				}
			})
		}
	}
}

// twoSlots computes two hashes at a time, as the real hasher does with its number, and refuses the next. The held password
// keeps its slot until release is closed.
type twoSlots struct {
	testHasher
	slots, taken, release chan struct{}
	held                  string
}

func (h twoSlots) Verify(ctx context.Context, pw, phc string) (bool, bool, error) {
	select {
	case h.slots <- struct{}{}:
	default:
		return false, false, server.RateLimited(1000)
	}
	defer func() { <-h.slots }()
	if pw == h.held {
		h.taken <- struct{}{}
		<-h.release
	}
	return h.testHasher.Verify(ctx, pw, phc)
}

// A right password costs a hash as well. One account that sends it without end takes one slot, and other people sign in.
func TestRightPasswordsDoNotKeepOthersOut(t *testing.T) {
	hasher := twoSlots{held: "correct horse battery staple",
		slots: make(chan struct{}, 2), taken: make(chan struct{}, 8), release: make(chan struct{})}
	h, d := newTestAPIFull(t, nil, func(d *api.Deps) { d.Hasher = hasher })
	u, _, token := seedAPISession(t, d)
	seedPassword(t, d, u, hasher.held)
	other, _, otherToken := seedAPISession(t, d)
	password := seedPassword(t, d, other, "another horse battery staple")

	answers := make(chan int, 4)
	for range cap(answers) {
		go func() { answers <- sendPassword(t, h, token, hasher.held).Code }()
	}
	inHand, refused := 0, 0
	for inHand+refused < cap(answers) {
		select {
		case <-hasher.taken:
			inHand++
		case code := <-answers:
			refused++
			if code != http.StatusTooManyRequests {
				t.Errorf("one of many = %d, want 429", code)
			}
		case <-time.After(20 * time.Second):
			t.Fatal("the requests hang")
		}
	}
	if code, _ := login(t, h, other.Username, password); code != http.StatusOK {
		t.Errorf("another person's sign-in = %d with %d hashes in hand, want 200", code, inHand)
	}
	if code := sendPassword(t, h, otherToken, password).Code; code != http.StatusCreated {
		t.Errorf("another person's proof = %d, want 201", code)
	}
	close(hasher.release)
	if inHand != 1 {
		t.Errorf("%d hashes at once for one account, want 1", inHand)
	}
	for range inHand {
		if code := <-answers; code != http.StatusCreated {
			t.Errorf("the one that was taken = %d, want 201", code)
		}
	}
	if code := provePassword(t, h, d, token, hasher.held).Code; code != http.StatusCreated {
		t.Errorf("a second later = %d, want 201", code)
	}
}

// A page that sends a proof believes that it counts. One that is used up, or of another session, is refused and begins nothing.
func TestAFirstFactorWithABadProofIsRefused(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, _ := newPasskeyAPIOn(t, repo, "", false, nil)
		for _, route := range []string{"/v1/auth/totp/enroll", "/v1/auth/passkey/register/begin"} {
			t.Run(engine+", "+route, func(t *testing.T) {
				s, other := afterReset(t, h, d), afterReset(t, h, d)
				begin := func(proof any) *httptest.ResponseRecorder {
					return postCBORAuth(h, route, cborBody(t, []any{proof}), s.token)
				}
				proof := stepUpToken(t, provePassword(t, h, d, s.token, s.password))
				if res := begin(proof); res.Code != http.StatusOK {
					t.Fatalf("a good proof = %d (%x), want 200", res.Code, res.Body.Bytes())
				}
				refusedWith(t, "a proof that is used up", begin(proof), "E_STEP_UP")
				refusedWith(t, "another session's", begin(stepUpToken(t, provePassword(t, h, d, other.token, other.password))), "E_STEP_UP")
				refusedWith(t, "an empty one", begin(""), "E_STEP_UP")
				if res := begin(nil); res.Code != http.StatusOK {
					t.Errorf("none at all = %d (%x), want 200", res.Code, res.Body.Bytes())
				}
			})
		}
	}
}
