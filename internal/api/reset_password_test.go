package api_test

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/pquerna/otp/totp"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// A host resets a forgotten password (ops.ResetPassword). The one-time password is good for 24 hours, and for nothing but
// choosing a new one.

const (
	oneTime = "the one-time password"
	chosen  = "a password of their own"
)

// forgot is somebody with a device, a password, an authenticator, backup codes and a passkey.
type forgot struct {
	*settled
	dev store.DeviceRow
	key ed25519.PrivateKey
}

// wantsNewPassword is 409 E_NEW_PASSWORD. Not 403: the desktop up to alpha.51 takes every 403 of the session route for an
// account with too many devices, and tells the person to remove one.
func wantsNewPassword(t *testing.T, what string, res *httptest.ResponseRecorder) {
	t.Helper()
	if res.Code != http.StatusConflict || errorCode(t, res) != "E_NEW_PASSWORD" {
		t.Errorf("%s = %d (%x), want 409 E_NEW_PASSWORD", what, res.Code, res.Body.Bytes())
	}
}

func forgotten(t *testing.T, h http.Handler, d api.Deps) *forgot {
	t.Helper()
	f := &forgot{settled: &settled{h: h, d: d}}
	f.user, f.dev, f.key = seedAPIDevice(t, d)
	f.token = sessionOf(t, h, d, f.dev, f.key)
	f.password = seedPassword(t, d, f.user, "correct horse battery staple")
	f.secret, f.codes = enrolTOTP(t, h, d, f.token)
	f.newPasskey(t)
	return f
}

// sessionOf is a session that the device makes itself with its key.
func sessionOf(t *testing.T, h http.Handler, d api.Deps, dev store.DeviceRow, key ed25519.PrivateKey) string {
	t.Helper()
	res := postCBOR(h, "/v1/devices/"+dev.ID.String()+"/sessions", establishBody(t, h, d, dev.ID, key, nil, nil))
	if res.Code != http.StatusCreated {
		t.Fatalf("a session = %d (%x), want 201", res.Code, res.Body.Bytes())
	}
	token, _ := decodeArray(t, res)[0].(string)
	return token
}

func decodeArray(t *testing.T, res *httptest.ResponseRecorder) []any {
	t.Helper()
	var out []any
	if err := cborx.Unmarshal(res.Body.Bytes(), &out); err != nil || len(out) == 0 {
		t.Fatalf("the answer is %x (%v), want an array", res.Body.Bytes(), err)
	}
	return out
}

func resetTo(t *testing.T, d api.Deps, u store.UserRow, password string) {
	t.Helper()
	phc, err := d.Hasher.Hash(t.Context(), password)
	if err != nil {
		t.Fatalf("Hash: %v", err)
	}
	if err := ops.ResetPassword(t.Context(), d.Repo, u.ID, phc, d.Clock.Now().Unix()); err != nil {
		t.Fatalf("ResetPassword: %v", err)
	}
}

// signIn is the session route with a login's assertion.
func (f *forgot) signIn(t *testing.T, assertion string) *httptest.ResponseRecorder {
	t.Helper()
	reg := []any{f.dev.ID, f.dev.DSKPub, uint64(1), uint64(1), bytes.Repeat([]byte{0}, 10)}
	return postCBOR(f.h, "/v1/devices/"+f.dev.ID.String()+"/sessions", establishBody(t, f.h, f.d, f.dev.ID, f.key, reg, []byte(assertion)))
}

// byPasswordLogin signs in up to the second factor.
func (f *forgot) byPasswordLogin(t *testing.T, password string) string {
	t.Helper()
	advance(t, f.d, time.Second)
	status, out := login(t, f.h, f.user.Username, password)
	if status != http.StatusOK {
		t.Fatalf("the password = %d, want 200", status)
	}
	assertion, _ := out[0].(string)
	return assertion
}

func (f *forgot) code(t *testing.T) string {
	t.Helper()
	advance(t, f.d, 30*time.Second)
	code, err := totp.GenerateCode(f.secret, f.d.Clock.Now())
	if err != nil {
		t.Fatalf("GenerateCode: %v", err)
	}
	return code
}

func assertionOf(t *testing.T, res *httptest.ResponseRecorder) string {
	t.Helper()
	if res.Code != http.StatusOK {
		t.Fatalf("answered %d (%x), want 200", res.Code, res.Body.Bytes())
	}
	assertion, _ := decodeArray(t, res)[0].(string)
	return assertion
}

// The second steps of a sign-in.
var secondSteps = map[string]func(*testing.T, *forgot, string) string{
	"a code": func(t *testing.T, f *forgot, assertion string) string {
		return assertionOf(t, postCBOR(f.h, "/v1/auth/totp/verify", cborBody(t, []any{assertion, f.code(t)})))
	},
	"a backup code": func(t *testing.T, f *forgot, assertion string) string {
		code := f.codes[0]
		f.codes = f.codes[1:]
		return assertionOf(t, postCBOR(f.h, "/v1/auth/recovery/verify", cborBody(t, []any{assertion, code})))
	},
	"a passkey": func(t *testing.T, f *forgot, assertion string) string {
		ceremony, options := ceremonyAndOptions(t, postCBOR(f.h, "/v1/auth/passkey/login/begin", cborBody(t, []any{})).Body.Bytes())
		return assertionOf(t, postCBOR(f.h, "/v1/auth/passkey/login/finish", cborBody(t, []any{ceremony, f.passkey.login(t, options), assertion})))
	},
}

func (f *forgot) signInWith(t *testing.T, password string) string {
	t.Helper()
	return secondSteps["a code"](t, f, f.byPasswordLogin(t, password))
}

func choose(t *testing.T, h http.Handler, assertion, password string) *httptest.ResponseRecorder {
	t.Helper()
	return postCBOR(h, "/v1/auth/password/new", cborBody(t, []any{assertion, password}))
}

func refusedLogin(t *testing.T, what string, h http.Handler, d api.Deps, u store.UserRow, password string) {
	t.Helper()
	advance(t, d, time.Minute) // past the short lockout of the refusals before
	if status, _ := login(t, h, u.Username, password); status != http.StatusUnauthorized {
		t.Errorf("%s = %d, want 401", what, status)
	}
}

func resetEngines(t *testing.T, run func(*testing.T, http.Handler, api.Deps, store.Repository, *beforeTx)) {
	t.Helper()
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, hook := newPasskeyAPIOn(t, repo, "", true, func(c *config.Config) {
				c.Limits.Rate.LoginBurst, c.Limits.Rate.LoginFailedBurst = 1000, 1000
			})
			run(t, h, d, repo, hook)
		})
	}
}

func TestAResetPasswordSignsInOnceAndIsChangedFirst(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		for step, second := range secondSteps {
			t.Run(step, func(t *testing.T) {
				f := forgotten(t, h, d)
				resetTo(t, d, f.user, oneTime)
				refusedLogin(t, "the old password", h, d, f.user, f.password)

				first := f.byPasswordLogin(t, oneTime)
				if res := choose(t, h, first, chosen); res.Code != http.StatusUnauthorized {
					t.Fatalf("a new password before the factor = %d (%x), want 401", res.Code, res.Body.Bytes())
				}
				assertion := second(t, f, first)
				wantsNewPassword(t, "a session", f.signIn(t, assertion))
				wantsNewPassword(t, "a session again", f.signIn(t, assertion)) // it is not used up
				for what, bad := range map[string]string{"empty": "", "short": "short", "the one-time one": oneTime} {
					if res := choose(t, h, assertion, bad); res.Code != http.StatusBadRequest || errorCode(t, res) != "E_INVALID_REQUEST" {
						t.Errorf("a new password that is %s = %d (%x), want 400", what, res.Code, res.Body.Bytes())
					}
				}

				before := len(changesOf(t, h, f.token))
				next := assertionOf(t, choose(t, h, assertion, chosen))
				if res := f.signIn(t, next); res.Code != http.StatusCreated {
					t.Fatalf("the session after it = %d (%x), want 201", res.Code, res.Body.Bytes())
				}
				after := changesOf(t, h, f.token)
				if row, _ := after[0].([]any); len(after) != before+1 || row[1] != uint64(5) || row[3] != nil {
					t.Errorf("listed as %v, want a changed password without a device", after[0])
				}
				if res := choose(t, h, assertion, "yet another password"); res.Code != http.StatusUnauthorized {
					t.Errorf("the used assertion = %d, want 401", res.Code)
				}
				refusedLogin(t, "the one-time password again", h, d, f.user, oneTime)
				refusedLogin(t, "the old password", h, d, f.user, f.password)
				if res := f.signIn(t, f.signInWith(t, chosen)); res.Code != http.StatusCreated {
					t.Errorf("a sign-in with the new password = %d (%x), want 201", res.Code, res.Body.Bytes())
				}
				if row, err := repo.GetPassword(t.Context(), f.user.ID); err != nil || row.ResetExpires != nil {
					t.Errorf("the account still has a one-time password (%v)", err)
				}
			})
		}
	})
}

// verifyCode is the second step with a backup code.
func (f *forgot) verifyCode(t *testing.T, assertion, code string) *httptest.ResponseRecorder {
	t.Helper()
	return postCBOR(f.h, "/v1/auth/recovery/verify", cborBody(t, []any{assertion, code}))
}

// An app that knows no E_NEW_PASSWORD tries again and again, and a person has ten codes: a backup code is spent with the
// new password and not before.
func TestABackupCodeIsSpentWithTheNewPassword(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		left := func() int64 {
			t.Helper()
			n, err := repo.CountRecoveryCodes(t.Context(), f.user.ID)
			if err != nil {
				t.Fatalf("CountRecoveryCodes: %v", err)
			}
			return n
		}
		resetTo(t, d, f.user, oneTime)
		all, code := left(), f.codes[0]
		var tries []string
		for range 3 {
			assertion := assertionOf(t, f.verifyCode(t, f.byPasswordLogin(t, oneTime), code))
			wantsNewPassword(t, "a session", f.signIn(t, assertion))
			tries = append(tries, assertion)
		}
		if n := left(); n != all {
			t.Fatalf("%d codes are left of %d before a new password", n, all)
		}

		// All of them at once: one writes, and the code is gone with it.
		status := make(chan int, len(tries))
		for i, assertion := range tries {
			body := cborBody(t, []any{assertion, chosen + string(rune('0'+i))})
			go func() { status <- postCBOR(h, "/v1/auth/password/new", body).Code }()
		}
		count := map[int]int{}
		for range tries {
			count[<-status]++
		}
		if count[http.StatusOK] != 1 || count[http.StatusUnauthorized] != len(tries)-1 {
			t.Fatalf("the answers are %v, want one 200 and else 401", count)
		}
		if n := left(); n != all-1 {
			t.Errorf("%d codes are left of %d, want one less", n, all)
		}
		for _, assertion := range tries {
			if res := f.signIn(t, assertion); res.Code != http.StatusUnauthorized {
				t.Errorf("a session with a used login = %d, want 401", res.Code)
			}
		}
		resetTo(t, d, f.user, "the next one-time password")
		if res := f.verifyCode(t, f.byPasswordLogin(t, "the next one-time password"), code); res.Code != http.StatusUnauthorized {
			t.Errorf("the spent code = %d, want 401", res.Code)
		}
	})
}

// A login with a password that was replaced on its way makes no session, so its backup code is not looked at: a right one is
// not spent for nothing, and whoever knows the old password tests none.
func TestABackupCodeAfterAReplacedPasswordIsNotLookedAt(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		for what, replace := range map[string]func(*testing.T, *forgot){
			"reset": func(t *testing.T, f *forgot) { resetTo(t, d, f.user, oneTime) },
			"reset twice": func(t *testing.T, f *forgot) {
				resetTo(t, d, f.user, oneTime)
				resetTo(t, d, f.user, "the second one-time")
			},
			"changed": func(t *testing.T, f *forgot) {
				resetTo(t, d, f.user, oneTime)
				assertionOf(t, choose(t, h, f.signInWith(t, oneTime), chosen))
			},
		} {
			t.Run(what, func(t *testing.T) {
				f := forgotten(t, h, d)
				var logins []string
				for range 12 {
					logins = append(logins, f.byPasswordLogin(t, f.password))
				}
				replace(t, f)
				before, err := repo.CountRecoveryCodes(t.Context(), f.user.ID)
				if err != nil {
					t.Fatal(err)
				}
				wrong := strings.Repeat("A", len(f.codes[0]))
				for i, login := range logins {
					code := wrong
					if i%2 == 1 {
						code = f.codes[0]
					}
					if res := f.verifyCode(t, login, code); res.Code != http.StatusUnauthorized {
						t.Fatalf("code %d = %d (%x), want 401", i, res.Code, res.Body.Bytes())
					}
				}
				if n, err := repo.CountRecoveryCodes(t.Context(), f.user.ID); err != nil || n != before {
					t.Errorf("%d codes are left of %d (%v)", n, before, err)
				}
				if _, locked := d.Throttle.Begin(f.user.ID); locked > 0 {
					t.Errorf("the account waits %v for codes that nobody looked at", locked)
				}
			})
		}
	})
}

// A finished sign-in forgets the wrong codes before it, and this one is finished with the new password.
func TestTheNewPasswordForgetsTheWrongCodesBefore(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		// guess gives wrong codes until the account waits, or n of them, and says how many it took.
		guess := func(t *testing.T, f *forgot, password string, n int) int {
			t.Helper()
			for i := range n {
				first := f.byPasswordLogin(t, password)
				if res := f.verifyCode(t, first, strings.Repeat("A", len(f.codes[0]))); res.Code == http.StatusTooManyRequests {
					return i
				}
			}
			return n
		}
		fresh := forgotten(t, h, d)
		most := guess(t, fresh, fresh.password, 40)
		if most < 2 || most == 40 {
			t.Fatalf("an account waits after %d wrong codes", most)
		}
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		guess(t, f, oneTime, most-1)
		held := assertionOf(t, f.verifyCode(t, f.byPasswordLogin(t, oneTime), f.codes[0]))
		if res := choose(t, h, held, "short"); res.Code != http.StatusBadRequest {
			t.Fatalf("a short password = %d, want 400", res.Code)
		}
		assertionOf(t, choose(t, h, held, chosen))
		if n := guess(t, f, chosen, most); n != most {
			t.Errorf("the account waits after %d wrong codes, want %d as after any sign-in", n, most)
		}
	})
}

// A login through an outside provider owes no new password, also while the account has a one-time one: the code is spent
// at once and the login makes its session.
func TestABackupCodeAfterAnotherLoginIsSpentAtOnce(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		all, err := repo.CountRecoveryCodes(t.Context(), f.user.ID)
		if err != nil {
			t.Fatal(err)
		}
		assertion := assertionOf(t, f.verifyCode(t, d.Assertions.IssueFirstFactor(f.user.ID, 1), f.codes[0]))
		if n, err := repo.CountRecoveryCodes(t.Context(), f.user.ID); err != nil || n != all-1 {
			t.Errorf("%d codes are left of %d (%v), want one less", n, all, err)
		}
		if res := f.signIn(t, assertion); res.Code != http.StatusCreated {
			t.Errorf("the session = %d (%x), want 201", res.Code, res.Body.Bytes())
		}
	})
}

// A code that somebody used in between buys no new password.
func TestABackupCodeThatIsGoneBuysNoNewPassword(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		for what, gone := range map[string]func(*testing.T, *forgot) error{
			"used": func(t *testing.T, f *forgot) error {
				return repo.ConsumeRecoveryCode(t.Context(), f.user.ID, auth.RecoveryCodeHash(f.codes[0]), 1)
			},
			"replaced": func(t *testing.T, f *forgot) error { return repo.DeleteRecoveryCodes(t.Context(), f.user.ID) },
		} {
			t.Run(what, func(t *testing.T) {
				f := forgotten(t, h, d)
				resetTo(t, d, f.user, oneTime)
				assertion := assertionOf(t, f.verifyCode(t, f.byPasswordLogin(t, oneTime), f.codes[0]))
				if err := gone(t, f); err != nil {
					t.Fatal(err)
				}
				if res := choose(t, h, assertion, chosen); res.Code != http.StatusUnauthorized {
					t.Errorf("a new password = %d (%x), want 401", res.Code, res.Body.Bytes())
				}
				if row, err := repo.GetPassword(t.Context(), f.user.ID); err != nil || row.ResetExpires == nil {
					t.Errorf("the password was changed (%v)", err)
				}
				if res := f.signIn(t, assertion); res.Code == http.StatusCreated {
					t.Error("it makes a session")
				}
			})
		}
	})
}

// A right code that is not spent takes no wrong one off the count, else one code would buy guesses without end.
func TestAnUnspentBackupCodeForgivesNoGuess(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		wrong := strings.Repeat("A", len(f.codes[0]))
		for guess := range 40 {
			advance(t, d, time.Second)
			status, out := login(t, h, f.user.Username, oneTime)
			if status == http.StatusTooManyRequests {
				return // the account waits
			}
			first, _ := out[0].(string)
			code, want := wrong, http.StatusUnauthorized
			if guess%2 == 1 {
				code, want = f.codes[0], http.StatusOK
			}
			switch res := f.verifyCode(t, first, code); res.Code {
			case want:
			case http.StatusTooManyRequests:
				return
			default:
				t.Fatalf("guess %d = %d, want %d", guess, res.Code, want)
			}
		}
		t.Error("twenty wrong codes with right ones between them, and the account does not wait")
	})
}

// Whoever has typed the old password and waits at the second step gets no session after the reset.
func TestAResetEndsASignInWithTheOldPassword(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		for step, second := range secondSteps {
			for _, when := range []string{"before the second step", "after it"} {
				t.Run(step+", "+when, func(t *testing.T) {
					f := forgotten(t, h, d)
					assertion := f.byPasswordLogin(t, f.password)
					if when == "after it" {
						assertion = second(t, f, assertion)
					}
					resetTo(t, d, f.user, oneTime)
					if when != "after it" && step == "a backup code" {
						// It is over at once: TestABackupCodeAfterAReplacedPasswordIsNotLookedAt.
						if res := f.verifyCode(t, assertion, f.codes[0]); res.Code != http.StatusUnauthorized {
							t.Errorf("the code = %d (%x), want 401", res.Code, res.Body.Bytes())
						}
					} else if when != "after it" {
						assertion = second(t, f, assertion)
					}
					if res := choose(t, h, assertion, chosen); res.Code != http.StatusUnauthorized {
						t.Errorf("a new password = %d, want 401", res.Code)
					}
					if res := f.signIn(t, assertion); res.Code != http.StatusUnauthorized {
						t.Errorf("a session = %d (%x), want 401", res.Code, res.Body.Bytes())
					}
				})
			}
		}
	})
}

func TestAResetPasswordEndsAfter24Hours(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		row, err := repo.GetPassword(t.Context(), f.user.ID)
		if err != nil || row.ResetExpires == nil || *row.ResetExpires != d.Clock.Now().Add(24*time.Hour).Unix() {
			t.Fatalf("it ends at %v (%v), want 24 hours from now", row.ResetExpires, err)
		}
		advance(t, d, 24*time.Hour-2*time.Second)
		half := f.byPasswordLogin(t, oneTime) // one second is left
		advance(t, d, time.Second)
		status, _ := login(t, h, f.user.Username, oneTime)
		if status != http.StatusUnauthorized {
			t.Errorf("after 24 hours it signs in with %d, want 401", status)
		}
		// Who came in with it in time and was too slow with the rest has to ask again.
		done := secondSteps["a backup code"](t, f, half)
		if res := choose(t, h, done, chosen); res.Code != http.StatusUnauthorized {
			t.Errorf("a new password after 24 hours = %d, want 401", res.Code)
		}
		if res := f.signIn(t, done); res.Code != http.StatusUnauthorized {
			t.Errorf("a session after 24 hours = %d, want 401", res.Code)
		}

		// Nobody can tell from outside that there was a reset.
		body := func(password string) []byte {
			advance(t, d, time.Hour)
			return postCBOR(h, "/v1/auth/password/login", cborBody(t, []any{f.user.Username, password})).Body.Bytes()
		}
		if expired, wrong := body(oneTime), body("wrong"); !bytes.Equal(expired, wrong) {
			t.Errorf("expired answers %x and wrong %x", expired, wrong)
		}
		// The account still has a password: a first one cannot be set with a session alone.
		f.token = sessionOf(t, h, d, f.dev, f.key)
		if res := changePassword(t, h, f.token, nil, chosen, f.change(t)); res.Code != http.StatusForbidden {
			t.Errorf("a first password = %d (%x), want 403", res.Code, res.Body.Bytes())
		}
		refusedWith(t, "the expired one as the old password", changePassword(t, h, f.token, oneTime, chosen, f.change(t)), "E_FORBIDDEN")
	})
}

func TestOnlyTheNewestResetWorks(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		half := f.signInWith(t, oneTime)
		resetTo(t, d, f.user, "the second one-time password")
		refusedLogin(t, "the first one", h, d, f.user, oneTime)
		if res := choose(t, h, half, chosen); res.Code != http.StatusUnauthorized {
			t.Errorf("a new password from the first one = %d, want 401", res.Code)
		}
		assertionOf(t, choose(t, h, f.signInWith(t, "the second one-time password"), chosen))
	})
}

// Two people hold the one-time password. One of them chooses, and the other finds it gone.
func TestOfTwoSignInsWithAResetPasswordOneChooses(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, hook *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		one, two := f.signInWith(t, oneTime), f.signInWith(t, oneTime)
		// Two writes after both were checked.
		hook.arm(func() { assertionOf(t, choose(t, h, two, "what the other one chose")) })
		if res := choose(t, h, one, chosen); res.Code != http.StatusUnauthorized {
			t.Errorf("the second choice = %d (%x), want 401", res.Code, res.Body.Bytes())
		}
		refusedLogin(t, "what the second one chose", h, d, f.user, chosen)
		f.signInWith(t, "what the other one chose")
	})
}

// The host resets while the person's new password is on its way: the newer of the two holds, and never the old one.
func TestAResetWhileANewPasswordIsWritten(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, hook *beforeTx) {
		const second = "the second one-time password"
		for what, write := range map[string]func(*testing.T, *forgot) (func() *httptest.ResponseRecorder, string){
			"at a sign-in": func(t *testing.T, f *forgot) (func() *httptest.ResponseRecorder, string) {
				resetTo(t, d, f.user, oneTime)
				done := f.signInWith(t, oneTime)
				return func() *httptest.ResponseRecorder { return choose(t, h, done, chosen) }, oneTime
			},
			"in the settings": func(t *testing.T, f *forgot) (func() *httptest.ResponseRecorder, string) {
				step := f.change(t)
				return func() *httptest.ResponseRecorder { return changePassword(t, h, f.token, f.password, chosen, step) }, f.password
			},
		} {
			t.Run(what, func(t *testing.T) {
				f := forgotten(t, h, d)
				do, old := write(t, f)
				hook.arm(func() { resetTo(t, d, f.user, second) })
				if res := do(); res.Code < 400 {
					t.Errorf("a password chosen with the older one = %d, want a refusal", res.Code)
				}
				refusedLogin(t, "the older password", h, d, f.user, old)
				refusedLogin(t, "the one that came too late", h, d, f.user, chosen)
				f.byPasswordLogin(t, second)
			})
		}
		// Without a factor there is no step-up that would notice.
		t.Run("in the settings, without a factor", func(t *testing.T) {
			u, _, token := seedAPISession(t, d)
			pw := seedPassword(t, d, u, "correct horse battery staple")
			hook.arm(func() { resetTo(t, d, u, second) })
			if res := changePassword(t, h, token, pw, chosen); res.Code != http.StatusForbidden {
				t.Errorf("a change with the older password = %d, want 403", res.Code)
			}
			refusedLogin(t, "the one that came too late", h, d, u, chosen)
		})
	})
}

func TestAResetPasswordProvesNothingElse(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		refusedWith(t, "a change", stepUpRaw(h, f.token, stepUpPassword, oneTime), "E_STEP_UP_FACTOR")
		refusedWith(t, "a deletion", stepUpBody(t, h, f.token, stepUpPassword, oneTime, actDeletion), "E_STEP_UP")
	})
}

// Somebody who is still signed in takes it as the old password.
func TestAResetPasswordIsTheOldOneInTheSettings(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		resetTo(t, d, f.user, oneTime)
		refusedWith(t, "without a factor", changePassword(t, h, f.token, oneTime, chosen), "E_STEP_UP_FACTOR")
		refusedWith(t, "the forgotten one", changePassword(t, h, f.token, f.password, chosen, f.change(t)), "E_FORBIDDEN")
		if res := changePassword(t, h, f.token, oneTime, oneTime, f.change(t)); res.Code != http.StatusBadRequest {
			t.Errorf("the one-time one as the new one = %d, want 400", res.Code)
		}
		if res := changePassword(t, h, f.token, oneTime, chosen, f.change(t)); res.Code != http.StatusNoContent {
			t.Fatalf("the change = %d (%x), want 204", res.Code, res.Body.Bytes())
		}
		if row, err := repo.GetPassword(t.Context(), f.user.ID); err != nil || row.ResetExpires != nil {
			t.Errorf("the new password would end (%v)", err)
		}
		if res := f.signIn(t, f.signInWith(t, chosen)); res.Code != http.StatusCreated {
			t.Errorf("a sign-in with it = %d (%x), want 201", res.Code, res.Body.Bytes())
		}
	})
}

// Somebody who is still signed in, owes a factor and has forgotten the password.
func TestAResetPasswordConfirmsAFirstFactorWithANewOne(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		prove := func(t *testing.T, s *settled, elements ...any) *httptest.ResponseRecorder {
			t.Helper()
			advance(t, d, time.Second)
			return postCBORAuth(h, "/v1/auth/stepup/first", cborBody(t, elements), s.token)
		}
		s := afterReset(t, h, d)
		if res := prove(t, s, s.password, chosen); res.Code != http.StatusBadRequest {
			t.Errorf("a new password beside one that is no one-time one = %d, want 400", res.Code)
		}
		resetTo(t, d, s.user, oneTime)
		refusedWith(t, "the forgotten one", prove(t, s, s.password), "E_STEP_UP")
		refusedWith(t, "the forgotten one with a new one", prove(t, s, s.password, chosen), "E_STEP_UP")
		wantsNewPassword(t, "the one-time one alone", prove(t, s, oneTime))
		for what, bad := range map[string]string{"empty": "", "short": "short", "the one-time one": oneTime} {
			if res := prove(t, s, oneTime, bad); res.Code != http.StatusBadRequest {
				t.Errorf("a new password that is %s = %d (%x), want 400", what, res.Code, res.Body.Bytes())
			}
		}
		proof := stepUpToken(t, prove(t, s, oneTime, chosen))
		if row, err := repo.GetPassword(t.Context(), s.user.ID); err != nil || row.ResetExpires != nil {
			t.Errorf("the account still has a one-time password (%v)", err)
		}
		refusedWith(t, "the one-time one again", prove(t, s, oneTime, "yet another password"), "E_STEP_UP")
		enrolTOTPWith(t, h, d, s.token, proof)
		rows := changesOf(t, h, s.token)
		var kinds []any
		for _, r := range rows[:3] {
			row, _ := r.([]any)
			kinds = append(kinds, row[1])
		}
		if !reflect.DeepEqual(kinds, []any{uint64(0), uint64(5), uint64(7)}) {
			t.Errorf("listed as %v, want the authenticator, the password and the reset", kinds)
		}

		// After 24 hours it is a wrong password here as well.
		s = afterReset(t, h, d)
		resetTo(t, d, s.user, oneTime)
		advance(t, d, 24*time.Hour)
		refusedWith(t, "an expired one", prove(t, s, oneTime, chosen), "E_STEP_UP")
	})
}

// An account without a factor owes one, and its sign-in changes the password first as well.
func TestAResetPasswordWithoutASecondFactor(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		f := &forgot{settled: &settled{h: h, d: d}}
		f.user, f.dev, f.key = seedAPIDevice(t, d)
		seedPassword(t, d, f.user, "correct horse battery staple")
		resetTo(t, d, f.user, oneTime)
		assertion := f.byPasswordLogin(t, oneTime)
		wantsNewPassword(t, "a session", f.signIn(t, assertion))
		if res := f.signIn(t, assertionOf(t, choose(t, h, assertion, chosen))); res.Code != http.StatusCreated {
			t.Errorf("the session = %d (%x), want 201", res.Code, res.Body.Bytes())
		}
	})
}

// A new device signs in the same way: its registration waits for the new password too, and is not spent by the refusal.
func TestANewDeviceChoosesAPasswordFirst(t *testing.T) {
	h, d, _ := newPasskeyAPIOn(t, newAPIRepo(t), "", false, nil)
	f := forgotten(t, h, d)
	resetTo(t, d, f.user, oneTime)
	assertion := f.signInWith(t, oneTime)
	pub, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("GenerateKey: %v", err)
	}
	device := id.New()
	reg := []any{device, []byte(pub), uint64(1), uint64(1), bytes.Repeat([]byte{0}, 10)}
	listerOf(t, d).list(f.user.ID, f.dev)
	enter := func(assertion string) *httptest.ResponseRecorder {
		return postCBOR(h, "/v1/devices/"+device.String()+"/sessions", establishBody(t, h, d, device, key, reg, []byte(assertion)))
	}
	wantsNewPassword(t, "the registration", enter(assertion))
	if _, err := d.Repo.GetDevice(t.Context(), device); err == nil {
		t.Error("the refused registration left a device")
	}
	if res := enter(assertionOf(t, choose(t, h, assertion, chosen))); res.Code != http.StatusCreated {
		t.Errorf("the registration after it = %d (%x), want 201", res.Code, res.Body.Bytes())
	}
}

func TestGuessesAtAResetPasswordAreCounted(t *testing.T) {
	h, d, _ := newPasskeyAPIOn(t, newAPIRepo(t), "", false, func(c *config.Config) { c.Limits.Rate.LoginBurst = 1000 })
	f := forgotten(t, h, d)
	resetTo(t, d, f.user, oneTime)
	for range d.Config.Auth.Lockout.FreeAttempts + 1 {
		login(t, h, f.user.Username, "wrong")
	}
	if status, _ := login(t, h, f.user.Username, oneTime); status != http.StatusTooManyRequests {
		t.Errorf("the one-time password after too many guesses = %d, want 429", status)
	}
}

// Nobody can tell a one-time password or a new one from the log.
func TestNoPasswordOfAResetIsLogged(t *testing.T) {
	log := &bytes.Buffer{}
	_, d, hook := newPasskeyAPIOn(t, newAPIRepo(t), "", true, nil)
	d.Log = slog.New(slog.NewTextHandler(log, nil))
	m := server.NewMux()
	api.Register(m, d)
	h := viaSocket(t, m, d)
	f := forgotten(t, h, d)
	resetTo(t, d, f.user, oneTime)
	done := f.signInWith(t, oneTime)
	f.signIn(t, done)
	hook.arm(func() { resetTo(t, d, f.user, oneTime+" 2") })
	choose(t, h, done, chosen)
	choose(t, h, f.signInWith(t, oneTime+" 2"), chosen)
	for _, secret := range []string{oneTime, chosen, done} {
		if strings.Contains(log.String(), secret) {
			t.Error("the log names a secret")
		}
	}
}

// The route of the new password is no way around the step-up of Change password.
func TestTheRouteAfterASignInTakesNoPasswordOfTheirOwn(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, repo store.Repository, _ *beforeTx) {
		f := forgotten(t, h, d)
		before, err := repo.GetPassword(t.Context(), f.user.ID)
		if err != nil {
			t.Fatalf("GetPassword: %v", err)
		}
		assertion := f.signInWith(t, f.password)
		if res := choose(t, h, assertion, chosen); res.Code != http.StatusUnauthorized {
			t.Errorf("a new password after a sign-in with their own = %d, want 401", res.Code)
		}
		if after, err := repo.GetPassword(t.Context(), f.user.ID); err != nil || after.PHC != before.PHC {
			t.Errorf("the password changed (%v)", err)
		}
		if res := f.signIn(t, assertion); res.Code != http.StatusCreated {
			t.Errorf("the session = %d, want 201", res.Code)
		}
	})
}

// An expired one-time password costs a guess wherever a wrong one does.
func TestAnExpiredResetPasswordIsAGuess(t *testing.T) {
	resetEngines(t, func(t *testing.T, h http.Handler, d api.Deps, _ store.Repository, _ *beforeTx) {
		counted := func(what, code string, try func() *httptest.ResponseRecorder) {
			t.Helper()
			for range d.Config.Auth.Lockout.FreeAttempts {
				if res := try(); res.Code == http.StatusTooManyRequests {
					return // the last free one may say so itself
				} else if got := refusalCode(t, res); got != code {
					t.Fatalf("%s = %d %s, want %s", what, res.Code, got, code)
				}
			}
			if res := try(); res.Code != http.StatusTooManyRequests {
				t.Errorf("%s after all free attempts = %d, want 429", what, res.Code)
			}
		}
		owing := afterReset(t, h, d)
		f := forgotten(t, h, d)
		resetTo(t, d, owing.user, oneTime)
		resetTo(t, d, f.user, oneTime)
		advance(t, d, 24*time.Hour)
		counted("a first factor", "E_STEP_UP", func() *httptest.ResponseRecorder { return provePassword(t, h, d, owing.token, oneTime) })
		change := f.change(t)
		counted("a changed password", "E_FORBIDDEN", func() *httptest.ResponseRecorder {
			return changePassword(t, h, f.token, oneTime, chosen, change)
		})
	})
}
