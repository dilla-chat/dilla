package api_test

import (
	"context"
	"errors"
	"net/http"
	"reflect"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// Every change to how an account signs in is written down, listed at GET /v1/auth/factors and told to the account's other
// devices.

// changesWatch is the gateway: it takes each nudge, with the change that the store has for it at that moment.
type changesWatch struct {
	t     *testing.T
	repo  store.Repository
	calls []accountChangedCall
	found []bool
}

func (w *changesWatch) DeliverUserExcept(user, except id.ID, fr gateway.Frame) {
	rows, err := w.repo.ListSignInChanges(w.t.Context(), user, 100)
	var payload []uint64
	if err == nil {
		err = cborx.Unmarshal(fr.Payload, &payload)
	}
	w.calls = append(w.calls, accountChangedCall{user: user, except: except, frame: fr})
	w.found = append(w.found, err == nil && len(rows) > 0 && len(payload) == 2 && uint64(rows[0].ID) == payload[1])
}

// failingCommit undoes the next transaction after everything in it has worked.
type failingCommit struct {
	store.Repository
	next bool
}

func (f *failingCommit) Tx(ctx context.Context, fn func(store.Repository) error) error {
	fail := f.next
	f.next = false
	return f.Repository.Tx(ctx, func(tx store.Repository) error {
		if err := fn(tx); err != nil || !fail {
			return err
		}
		return errors.New("the commit failed")
	})
}

func changesAPI(t *testing.T, repo store.Repository) (http.Handler, api.Deps, *changesWatch, *failingCommit) {
	t.Helper()
	commit := &failingCommit{Repository: repo}
	_, d, _ := newPasskeyAPIOn(t, commit, "", false, nil)
	watch := &changesWatch{t: t, repo: repo}
	d.AccountChanged = watch
	m := server.NewMux()
	api.Register(m, d)
	return viaSocket(t, m, d), d, watch, commit
}

// changesOf is the seventh element of GET /v1/auth/factors.
func changesOf(t *testing.T, h http.Handler, token string) []any {
	t.Helper()
	changes, ok := getFactors(t, h, token)[6].([]any)
	if !ok {
		t.Fatal("the seventh element is no list")
	}
	return changes
}

func whoseDevice(t *testing.T, d api.Deps, token string) id.ID {
	t.Helper()
	sess, err := d.Sessions.Resolve(t.Context(), token)
	if err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	return sess.DeviceID
}

func TestEveryChangeIsListedOnce(t *testing.T) {
	const next = "another horse battery staple"
	wants := func(status int, res int) func(*testing.T) {
		return func(t *testing.T) {
			t.Helper()
			if res != status {
				t.Fatalf("answered %d, want %d", res, status)
			}
		}
	}
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, watch, commit := changesAPI(t, repo)
			s := settle(t, h, d)
			device := whoseDevice(t, d, s.token)
			watch.calls = nil
			before := changesOf(t, h, s.token)
			var added []byte
			for _, c := range []struct {
				what string
				kind uint64
				name any
				do   func(*testing.T)
			}{
				{"the authenticator is removed", 1, nil, s.removeTOTP},
				{"an authenticator is added", 0, nil, func(t *testing.T) { enrolTOTPWith(t, h, d, s.token, s.change(t)) }},
				{"new backup codes", 4, nil, s.newCodes},
				{"a second passkey", 2, "My passkey", s.newPasskey},
				{"it is removed", 3, "My passkey", s.removePasskey},
				{"the password is changed", 5, nil, func(t *testing.T) {
					wants(http.StatusNoContent, changePassword(t, h, s.token, s.password, next, codeStepUp(t, h, d, s.token)).Code)(t)
				}},
			} {
				from := d.Clock.Now().Unix()
				c.do(t)
				after := changesOf(t, h, s.token)
				if len(after) != len(before)+1 || !reflect.DeepEqual(after[1:], before) {
					t.Fatalf("%s: the list went from %v to %v, want one change more, at the top", c.what, before, after)
				}
				row, _ := after[0].([]any)
				if len(row) != 6 || row[1] != c.kind || row[2] != c.name || !reflect.DeepEqual(row[3], device[:]) {
					t.Fatalf("%s: listed as %v, want [id, %d, %v, the device, at, the passkey]", c.what, row, c.kind, c.name)
				}
				if at, _ := row[4].(uint64); int64(at) < from || int64(at) > d.Clock.Now().Unix() {
					t.Errorf("%s: at %v, want between %d and %d", c.what, row[4], from, d.Clock.Now().Unix())
				}
				if len(watch.calls) != 1 {
					t.Errorf("%s: %d nudges, want 1", c.what, len(watch.calls))
				}
				// The mark of the passkey tells which one was removed, when two have one name.
				if c.kind == 2 {
					listed, _ := getFactors(t, h, s.token)[2].([]any)
					last, _ := listed[len(listed)-1].([]any)
					credID, _ := last[0].([]byte)
					added = store.PasskeyMark(credID)
				}
				var want any
				if c.kind == 2 || c.kind == 3 {
					want = added
				}
				if !reflect.DeepEqual(row[5], want) {
					t.Errorf("%s: the passkey is %v, want %v", c.what, row[5], want)
				}
				before, watch.calls = after, nil
			}

			// What does not happen is not listed, and nobody hears of it.
			account := func(t *testing.T) *settled { return settle(t, h, d) }
			for what, prepare := range map[string]func(*testing.T) (token string, attempt func(*testing.T)){
				"the last factor": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					a.removeTOTP(t)
					step := a.change(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusConflict, removeFactor(h, a.token, step, 1, a.passkeyID).Code)(t)
					}
				},
				"a wrong code": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					a.removeTOTP(t)
					step := a.change(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusOK, postCBORAuth(h, "/v1/auth/totp/enroll", cborBody(t, []any{step}), a.token).Code)(t)
						wants(http.StatusBadRequest, postCBORAuth(h, "/v1/auth/totp/confirm", cborBody(t, []any{"wrong"}), a.token).Code)(t)
					}
				},
				"an enrolment nobody confirmed": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					a.removeTOTP(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusOK, postCBORAuth(h, "/v1/auth/totp/enroll", cborBody(t, []any{a.change(t)}), a.token).Code)(t)
						wants(http.StatusNoContent, removeFactor(h, a.token, a.change(t), 0, nil).Code)(t)
					}
				},
				"a full list of passkeys": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					res := postCBORAuth(h, "/v1/auth/passkey/register/begin", cborBody(t, []any{a.change(t)}), a.token)
					wants(http.StatusOK, res.Code)(t)
					ceremony, options := ceremonyAndOptions(t, res.Body.Bytes())
					if err := repo.Tx(t.Context(), func(tx store.Repository) error {
						for i := 1; i < api.MaxPasskeys; i++ {
							if err := tx.PutWebauthnCredential(t.Context(), store.WebauthnCredentialRow{
								CredID: append([]byte{byte(i >> 8), byte(i)}, a.user.ID[:]...), UserID: a.user.ID, RPID: d.Domain,
								PublicKey: []byte{1}, Flags: []byte{1}, Name: "one of many", Created: 1,
							}); err != nil {
								return err
							}
						}
						return nil
					}); err != nil {
						t.Fatal(err)
					}
					return a.token, func(t *testing.T) {
						body := cborBody(t, []any{ceremony, newVirtualAuthenticator(t, d.Domain, true).register(t, options), "One more"})
						wants(http.StatusConflict, postCBORAuth(h, "/v1/auth/passkey/register/finish", body, a.token).Code)(t)
					}
				},
				"a passkey of somebody else": func(t *testing.T) (string, func(*testing.T)) {
					a, other := account(t), account(t)
					step := a.change(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusNotFound, removeFactor(h, a.token, step, 1, other.passkeyID).Code)(t)
					}
				},
				"a wrong old password": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					step := a.change(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusForbidden, changePassword(t, h, a.token, "wrong", next, step).Code)(t)
					}
				},
				"no proof of a factor": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					return a.token, func(t *testing.T) {
						wants(http.StatusForbidden, newCodes(h, a.token, "x").Code)(t)
						wants(http.StatusForbidden, removeFactor(h, a.token, "x", 0, nil).Code)(t)
						wants(http.StatusForbidden, changePassword(t, h, a.token, a.password, next).Code)(t)
					}
				},
				"a commit that fails": func(t *testing.T) (string, func(*testing.T)) {
					a := account(t)
					return a.token, func(t *testing.T) {
						for _, change := range []func(string) int{
							func(step string) int { return newCodes(h, a.token, step).Code },
							func(step string) int { return removeFactor(h, a.token, step, 1, a.passkeyID).Code },
							func(step string) int { return changePassword(t, h, a.token, a.password, next, step).Code },
						} {
							step := a.change(t)
							commit.next = true
							wants(http.StatusInternalServerError, change(step))(t)
						}
					}
				},
			} {
				t.Run(what, func(t *testing.T) {
					token, attempt := prepare(t)
					before := changesOf(t, h, token)
					watch.calls = nil
					attempt(t)
					if after := changesOf(t, h, token); !reflect.DeepEqual(after, before) {
						t.Errorf("the list went from %v to %v, want no change", before, after)
					}
					if len(watch.calls) != 0 {
						t.Errorf("%d nudges, want none", len(watch.calls))
					}
				})
			}
		})
	}
}

// The newest hundred, and nobody else's.
func TestTheListOfChangesHoldsTheNewestHundred(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, _, _ := changesAPI(t, repo)
			u, _, token := seedAPISession(t, d)
			_, _, other := seedAPISession(t, d)
			var newest int64
			for i := range int64(103) {
				var err error
				if newest, err = repo.AddSignInChange(t.Context(), store.SignInChangeRow{UserID: u.ID, Kind: store.SignInNewCodes, At: 1000 - i}); err != nil {
					t.Fatal(err)
				}
			}
			changes := changesOf(t, h, token)
			if len(changes) != 100 {
				t.Fatalf("%d changes listed, want 100", len(changes))
			}
			for i, c := range changes { // by id and not by the time, which a wrong clock can turn back
				if row, _ := c.([]any); row[0] != uint64(newest)-uint64(i) {
					t.Fatalf("place %d is %v, want the change %d", i, row, uint64(newest)-uint64(i))
				}
			}
			if changes := changesOf(t, h, other); len(changes) != 0 {
				t.Errorf("somebody else reads %d of them", len(changes))
			}
		})
	}
}

// TestTheFirstFactorOfAnAccountIsListedAndTold: an account without a factor takes its first one by the password alone, so
// nothing may keep that quiet, however the account came to have none and whatever the list still holds.
func TestTheFirstFactorOfAnAccountIsListedAndTold(t *testing.T) {
	const day = 24 * time.Hour
	person := func(t *testing.T, d api.Deps) (store.UserRow, string) {
		t.Helper()
		u, _, token := seedAPISession(t, d)
		seedPassword(t, d, u, "correct horse battery staple")
		return u, token
	}
	atAStart := func(t *testing.T, d api.Deps, repo store.Repository) {
		t.Helper()
		if _, err := repo.MarkFactorOwedWithoutFactor(t.Context(), d.Domain); err != nil {
			t.Fatalf("MarkFactorOwedWithoutFactor: %v", err)
		}
	}
	for engine, repo := range policyEngines(t) {
		h, d, watch, _ := changesAPI(t, repo)
		for name, account := range map[string]func(*testing.T) (store.UserRow, string){
			"a new account": func(t *testing.T) (store.UserRow, string) {
				u, token := person(t, d)
				owe(t, d, u.ID)
				return u, token
			},
			"after a reset that is pruned": func(t *testing.T) (store.UserRow, string) {
				s := settle(t, h, d)
				if err := ops.ResetFactors(t.Context(), repo, nil, s.user.ID, d.Clock.Now().Unix()); err != nil {
					t.Fatalf("ResetFactors: %v", err)
				}
				advance(t, d, 91*day)
				if _, err := repo.PruneSignInChanges(t.Context(), d.Clock.Now().Add(-90*day).Unix()); err != nil {
					t.Fatalf("PruneSignInChanges: %v", err)
				}
				_, token := sameUserDevice(t, d, s.user) // the old session is over
				return s.user, token
			},
			"after a reset before the upgrade": func(t *testing.T) (store.UserRow, string) {
				s := settle(t, h, d)
				if err := ops.ResetFactors(t.Context(), repo, nil, s.user.ID, d.Clock.Now().Unix()); err != nil {
					t.Fatalf("ResetFactors: %v", err)
				}
				// That server had no list, so there is no row of the reset.
				if _, err := repo.PruneSignInChanges(t.Context(), d.Clock.Now().Unix()+1); err != nil {
					t.Fatalf("PruneSignInChanges: %v", err)
				}
				return s.user, s.token
			},
			"an older account, marked at a start": func(t *testing.T) (store.UserRow, string) {
				u, token := person(t, d)
				atAStart(t, d, repo)
				return u, token
			},
			"marked at a start after the rp_id changed": func(t *testing.T) (store.UserRow, string) {
				u, token := person(t, d)
				if err := repo.PutWebauthnCredential(t.Context(), store.WebauthnCredentialRow{
					CredID: u.ID[:], UserID: u.ID, RPID: "old.example", PublicKey: []byte{1}, Flags: []byte{1}, Name: "old", Created: 1,
				}); err != nil {
					t.Fatal(err)
				}
				atAStart(t, d, repo)
				return u, token
			},
		} {
			for factor, add := range firstFactors(h, d) {
				t.Run(engine+", "+name+", "+factor, func(t *testing.T) {
					u, token := account(t)
					device := whoseDevice(t, d, token)
					if row, err := repo.GetUser(t.Context(), u.ID); err != nil || !row.FactorOwed {
						t.Fatalf("the account owes no factor (%v)", err)
					}
					if before := changesOf(t, h, token); len(before) != 0 {
						t.Fatalf("%v is listed before the first factor, want nothing", before)
					}
					watch.calls, watch.found = nil, nil
					add(t, token)
					if out := getFactors(t, h, token); out[3] != uint64(10) {
						t.Fatalf("%v backup codes came with it, want 10", out[3])
					}
					after := changesOf(t, h, token)
					if len(after) != 1 { // and none for the backup codes
						t.Fatalf("listed as %v, want one change", after)
					}
					kind := map[string]uint64{"an authenticator": 0, "a passkey": 2}[factor]
					row, _ := after[0].([]any)
					if row[1] != kind || !reflect.DeepEqual(row[3], device[:]) {
						t.Errorf("listed as %v, want kind %d and the device", row, kind)
					}
					// The gateway skips the device that did it, which on a new account is the only one.
					if len(watch.calls) != 1 || !watch.found[0] || watch.calls[0].user != u.ID || watch.calls[0].except != device {
						t.Errorf("nudged %+v, want the account's devices but the one that did it, once", watch.calls)
					}
				})
			}
		}
	}
}

// firstFactors adds a factor to an account that has none.
func firstFactors(h http.Handler, d api.Deps) map[string]func(*testing.T, string) {
	return map[string]func(*testing.T, string){
		"an authenticator": func(t *testing.T, token string) { enrolTOTP(t, h, d, token) },
		"a passkey": func(t *testing.T, token string) {
			enrolPasskey(t, h, token, newVirtualAuthenticator(t, d.Domain, true))
		},
	}
}

func TestAResetIsListedAndSoIsTheFactorAfterIt(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		h, d, watch, _ := changesAPI(t, repo)
		for factor, add := range firstFactors(h, d) {
			t.Run(engine+", "+factor, func(t *testing.T) {
				s := settle(t, h, d)
				before := changesOf(t, h, s.token)
				watch.calls = nil
				now := d.Clock.Now().Unix()
				if err := ops.ResetFactors(t.Context(), repo, nil, s.user.ID, now); err != nil {
					t.Fatalf("ResetFactors: %v", err)
				}
				after := changesOf(t, h, s.token)
				if len(after) != len(before)+1 || !reflect.DeepEqual(after[1:], before) {
					t.Fatalf("the list went from %v to %v, want the reset at the top", before, after)
				}
				if row, _ := after[0].([]any); !reflect.DeepEqual(row[1:], []any{uint64(6), nil, nil, uint64(now), nil}) {
					t.Errorf("the reset is listed as %v, want [id, 6, null, null, %d, null]", row, now)
				}
				if len(watch.calls) != 0 {
					t.Errorf("%d nudges for the reset, want none: it closes the connections", len(watch.calls))
				}
				before = changesOf(t, h, s.token)
				add(t, s.token)
				after = changesOf(t, h, s.token)
				if len(after) != len(before)+1 {
					t.Fatalf("the list went from %v to %v, want the new factor and not its backup codes", before, after)
				}
				if row, _ := after[0].([]any); !slices.Contains([]any{uint64(0), uint64(2)}, row[1]) {
					t.Errorf("the factor after the reset is listed as %v", row)
				}
				if len(watch.calls) != 1 {
					t.Errorf("%d nudges for the factor after the reset, want 1", len(watch.calls))
				}
			})
		}
	}
}

func TestTheOtherDevicesAreNudgedAfterTheCommit(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d, watch, _ := changesAPI(t, repo)
			s := settle(t, h, d)
			settle(t, h, d) // another account, which is told nothing
			watch.calls, watch.found = nil, nil
			s.removeTOTP(t)
			enrolTOTPWith(t, h, d, s.token, s.change(t))
			s.newCodes(t)
			s.newPasskey(t)
			s.removePasskey(t)
			if res := changePassword(t, h, s.token, s.password, "another horse battery staple", codeStepUp(t, h, d, s.token)); res.Code != http.StatusNoContent {
				t.Fatalf("the password = %d", res.Code)
			}
			changes := changesOf(t, h, s.token)
			if len(watch.calls) != 6 {
				t.Fatalf("%d nudges, want 6", len(watch.calls))
			}
			for i, c := range watch.calls {
				row, _ := changes[len(watch.calls)-1-i].([]any)
				var payload []uint64
				if err := cborx.Unmarshal(c.frame.Payload, &payload); err != nil {
					t.Fatal(err)
				}
				if c.frame.Op != gateway.OpAccountChanged || c.frame.Replay || c.frame.GroupID != nil || len(payload) != 2 || payload[0] != 255 || payload[1] != row[0] {
					t.Errorf("nudge %d is %+v with %v, want op 13 [255, %v]", i, c.frame, payload, row[0])
				}
				if c.user != s.user.ID || c.except != whoseDevice(t, d, s.token) {
					t.Errorf("nudge %d goes to %s but %s, want the account's devices but the one that did it", i, c.user, c.except)
				}
				if !watch.found[i] {
					t.Errorf("nudge %d was sent before the store had the change", i)
				}
			}
		})
	}
}

func TestAPendingSessionReadsNoChanges(t *testing.T) {
	h, d, _, _ := changesAPI(t, newAPIRepo(t))
	s := backupSessions(t, d)
	if _, err := d.Repo.AddSignInChange(t.Context(), store.SignInChangeRow{UserID: s.user.ID, Kind: store.SignInFactorsReset, At: 1}); err != nil {
		t.Fatal(err)
	}
	if changes := changesOf(t, h, s.enrolled); len(changes) != 1 {
		t.Fatalf("the control reads %d changes, want 1", len(changes))
	}
	for what, token := range map[string]string{"a pending session": s.pending, "a provisional session": s.provisional} {
		if res := getAuth(h, "/v1/auth/factors", token); res.Code != http.StatusForbidden {
			t.Errorf("%s reads the factors with %d, want 403", what, res.Code)
		}
	}
	if res := getAuth(h, "/v1/auth/factors", ""); res.Code != http.StatusUnauthorized {
		t.Errorf("nobody reads the factors with %d, want 401", res.Code)
	}
}
