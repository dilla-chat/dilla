package api

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"errors"
	"net/http"
	"net/netip"
	"slices"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// Assertions holds the short-lived, one-time enrolment assertions that carry a
// host login across to POST /v1/devices/{device_id}/sessions. An assertion is
// NOT a session token: it reaches exactly one endpoint, is spent on first use
// and lives only in memory, so a restart invalidates every in-flight login
// rather than leaving a second bearer credential in the database.
type Assertions struct {
	clk clock.Clock
	ttl time.Duration

	mu    sync.Mutex
	items map[string]assertion
}

type assertion struct {
	userID  id.ID
	needs   uint8
	expires time.Time
	// firstFactor marks an assertion a first-factor login issued, a password or an OIDC login (IssueFirstFactor): the
	// only kind a passkey finish may be bound to (PeekFirstFactor, wave B task 3; desktop merge review I1).
	firstFactor bool
	// password is the auth.PasswordMark of the password this login began with, nil when it began with none.
	password []byte
	// heldCode is the hash of the backup code that cleared the second factor of a login with a password that the host made.
	// It is not spent yet: POST /v1/auth/password/new spends it with the write of the new password. Such a login makes no
	// session (Spend).
	heldCode []byte
}

// The `needs` of protocol/09 § Second factors: what a login still owes before its assertion is
// complete.
const (
	needsNothing uint8 = 0 // complete
	needsCode    uint8 = 1 // a TOTP code (/totp/verify) or a backup code (/recovery/verify)
	needsPasskey uint8 = 2 // passkeys and no TOTP: a passkey login, or a backup code
)

// auth.Sessions spends an assertion on the pending path of POST
// /v1/devices/{device_id}/sessions through this interface — internal/api
// imports internal/auth, so the seam has to point this way. The assertion below
// is what keeps the two signatures from drifting apart.
var _ auth.AssertionSpender = (*Assertions)(nil)

func NewAssertions(clk clock.Clock, ttl time.Duration) *Assertions {
	return &Assertions{clk: clk, ttl: ttl, items: map[string]assertion{}}
}

func (a *Assertions) Issue(userID id.ID, needs uint8) string {
	return a.issue(assertion{userID: userID, needs: needs})
}

// IssueFirstFactor is Issue for a first-factor login's answer (a password or an OIDC login), marked so a passkey
// finish on the second step can be bound to it.
func (a *Assertions) IssueFirstFactor(userID id.ID, needs uint8) string {
	return a.issue(assertion{userID: userID, needs: needs, firstFactor: true})
}

// IssuePassword is IssueFirstFactor for a login with the password whose hash is phc.
func (a *Assertions) IssuePassword(userID id.ID, needs uint8, phc string) string {
	return a.issue(assertion{userID: userID, needs: needs, firstFactor: true, password: auth.PasswordMark(phc)})
}

// PasswordOf is auth.AssertionSpender's.
func (a *Assertions) PasswordOf(token string) (id.ID, []byte, bool, bool) {
	item, ok := a.peek(token)
	return item.userID, item.password, item.needs != needsNothing, ok
}

// peek is take without the spending.
func (a *Assertions) peek(token string) (assertion, bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	item, ok := a.items[token]
	if !ok || a.clk.Now().After(item.expires) {
		return assertion{}, false
	}
	return item, true
}

// PeekFirstFactor reports the account of a live assertion that a first-factor login issued and that still owes a
// factor, without spending it. Anything else (unknown, expired, spent, complete, not a first factor's) is false, alike.
func (a *Assertions) PeekFirstFactor(token string) (id.ID, bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	item, ok := a.items[token]
	if !ok || !item.firstFactor || item.needs == needsNothing || a.clk.Now().After(item.expires) {
		return id.ID{}, false
	}
	return item.userID, true
}

func (a *Assertions) issue(item assertion) string {
	raw := make([]byte, 32)
	if _, err := rand.Read(raw); err != nil {
		panic("api: crypto/rand failed: " + err.Error())
	}
	token := base64.RawURLEncoding.EncodeToString(raw)
	a.mu.Lock()
	defer a.mu.Unlock()
	a.sweepLocked()
	item.expires = a.clk.Now().Add(a.ttl)
	a.items[token] = item
	return token
}

// Spend consumes an assertion and reports whether it still owes anything: the
// auth.AssertionSpender view, for the session endpoint, which accepts only a
// complete assertion. One that holds an unspent backup code is not complete.
func (a *Assertions) Spend(token string) (id.ID, bool, bool) {
	item, ok := a.take(token)
	return item.userID, item.needs != needsNothing || item.heldCode != nil, ok
}

// SpendNeeds consumes an assertion and returns what it still owes. It deletes
// before it checks the expiry, so a replay of an expired token cannot be
// distinguished from a replay of a live one, and neither can be retried.
func (a *Assertions) SpendNeeds(token string) (id.ID, uint8, bool) {
	item, ok := a.take(token)
	return item.userID, item.needs, ok
}

// take is SpendNeeds with all that the assertion holds.
func (a *Assertions) take(token string) (assertion, bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	item, ok := a.items[token]
	if !ok {
		return assertion{}, false
	}
	delete(a.items, token)
	if a.clk.Now().After(item.expires) {
		return assertion{}, false
	}
	return item, true
}

// upgrade replaces an assertion that has cleared its second factor with a fresh
// one that has not, so the TOTP and recovery routes hand back something the
// session endpoint will accept. It keeps the mark of the password that the login began with, and a backup code that is not
// spent yet.
func (a *Assertions) upgrade(cleared assertion) string {
	return a.issue(assertion{userID: cleared.userID, needs: needsNothing, password: cleared.password, heldCode: cleared.heldCode})
}

func (a *Assertions) sweepLocked() {
	now := a.clk.Now()
	for k, v := range a.items {
		if now.After(v.expires) {
			delete(a.items, k)
		}
	}
}

// AssertionTTL is how long an enrolment assertion lives. It is deliberately
// short: the only thing it can do is establish one device session, and a client
// that has just logged in is already holding the next request.
const AssertionTTL = 5 * time.Minute

// The login_attempts.method column. The numbers are this file's, because no
// other file writes the column.
const (
	methodPassword uint8 = 0
	methodTOTP     uint8 = 1
	methodRecovery uint8 = 2
)

// classLogin is the §5.3 bucket every unauthenticated auth ceremony is on. The
// second-factor routes share its rate but not its keys: secondFactorKey
// prefixes the address, so a client that has just spent a login token on the
// password step is not refused the TOTP step that must follow it.
const classLogin = "login"

// classLoginFailed is the per-address FAILURE budget. RecordFailure is its one
// writer; PasswordLogin only peeks at it.
const classLoginFailed = "login_failed"

// classPasskeyBegin is the passkey login begin's own per-address bucket (wave B task 3, Jonas). A begin proves
// nothing and guesses nothing: it only mints a ceremony. The web sign-in opens one when the username field gains
// focus, so charging it to `login` let a page left open spend the address's password attempts. The finish still
// spends a `login` token and records a failure like a wrong password, so a passkey is no way around the login
// throttle.
const classPasskeyBegin = "passkey_begin"

// classPasskeyBeginNet meters the same begins per network (IPv4 /24, IPv6 /48), so an attacker spreading begins over
// one network's addresses meets one bucket (security review A2).
const classPasskeyBeginNet = "passkey_begin_net" //nolint:gosec // G101: a rate-limit class name, not a credential

func secondFactorKey(addr string) string { return "2fa\x00" + addr }

// passwordLoginRequest is [username(tstr), password(tstr)].
type passwordLoginRequest struct {
	_        struct{} `cbor:",toarray"`
	Username string
	Password string
}

// assertionRequest is the body both second-factor routes share:
// [assertion(tstr), code(tstr)].
type assertionRequest struct {
	_         struct{} `cbor:",toarray"`
	Assertion string
	Code      string
}

// PasswordLogin is POST /v1/auth/password/login →
// [assertion(tstr), needs(uint)] or [assertion(tstr), needs(uint), passkey(uint)]: what the login
// still owes (loginNeeds) and, only when it owes a factor, whether the account holds a passkey for
// this rp_id (1) or not (0), so the code step can offer a passkey that would work. The third element
// is written only after the password verified and only on an answer that already says a factor is
// owed: it is never an oracle on the account to anyone who has not passed the password.
//
// An unknown handle, a handle that fails normalisation, an account with no
// password credential and a wrong password are four different server-side facts
// and one client-visible answer. The Hasher burns a dummy Argon2id hash for the
// first three so they cost the same wall time as the fourth, and loginLedger
// gives the first three a failure ledger of their own so they accrue, and are
// refused by, the same lockout a real account does: a 429 that only real
// accounts can earn is an enumeration oracle on the status line.
func (d Deps) PasswordLogin(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Assertions == nil || d.Hasher == nil || d.Config == nil {
		d.logf(r, "api: the password login route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the password login route is not wired"))
		return
	}
	var req passwordLoginRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	ip := server.RealIP(r, d.Config.Server.TrustedProxyCIDRs)
	addrKey := server.RateKey(ip)

	// The standing gate, before a single byte of Argon2id is computed: the
	// attempt rate from this address. The `login_failed` bucket is NOT consulted
	// here, and the omission is deliberate — RateLimiter.Allow takes a token as
	// well as reporting, so checking it on arrival would meter every SUCCESSFUL
	// login on the failure bucket and spend an address's whole failure budget
	// on people who typed their password correctly. Failures reach it through
	// Throttle.RecordFailure, which is the one writer of that bucket.
	if ok, wait := d.Throttle.Allow(classLogin, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}

	// And the address's FAILURE budget, PEEKED rather than spent. This is the
	// gate that makes "fifty failures across fifty accounts from one address
	// still throttle that address" true: the `login` bucket above is keyed by
	// address and by handle spelling, so an attacker spreading guesses over
	// many handles empties no handle's bucket, and the per-account lockout
	// below never sees two failures on the same account either. Only the
	// address-wide failure ledger counts that attacker, and Peek is how a
	// bucket whose one writer is Throttle.RecordFailure can be read here
	// without charging a correct password for someone else's guesses.
	if ok, wait := d.Throttle.Peek(classLoginFailed, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}

	// The per-handle gate is keyed by the SPELLING, not by a user id, so an
	// account that exists and one that does not are metered identically and the
	// bucket is not itself an enumeration oracle.
	handle, herr := auth.NormalizeHandle(req.Username)
	spelling := req.Username
	if herr == nil {
		spelling = handle
		if ok, wait := d.Throttle.Allow(classLogin, "handle\x00"+handle); !ok {
			server.WriteError(w, server.RateLimitedAfter(wait))
			return
		}
	}

	var (
		user   store.UserRow
		found  bool
		stored store.PasswordRow
	)
	if herr == nil {
		u, err := d.Repo.GetUserByUsername(ctx, handle)
		switch {
		case err == nil && u.DisabledAt == nil:
			user, found = u, true
			if stored, err = d.Repo.GetPassword(ctx, u.ID); err != nil && !errors.Is(err, store.ErrNotFound) {
				server.WriteError(w, d.storeError(r, err))
				return
			}
		case err != nil && !errors.Is(err, store.ErrNotFound):
			server.WriteError(w, d.storeError(r, err))
			return
		}
	}

	// The standing lockout gate, before the credential is looked at. Reporting
	// a lockout on the way out of a failed verify does not enforce it: the
	// attacker whose sixth guess happens to be CORRECT while the account is
	// nominally locked would be logged in and handed an assertion. The ledger
	// key is the same shape whether the account exists or not, so this refusal
	// says nothing about which.
	ledger := loginLedger(user, found, spelling)
	if locked := d.Throttle.LockedFor(ledger); locked > 0 {
		server.WriteError(w, server.RateLimitedAfter(locked))
		return
	}

	ok, _, err := d.Hasher.Verify(ctx, req.Password, stored.PHC)
	if err != nil {
		// The only error a bounded Hasher returns is E_RATE_LIMITED, which the
		// client may retry; anything else is already a *server.Error.
		server.WriteError(w, err)
		return
	}
	// A password of the host whose time is over is a wrong one, at the same cost.
	if !ok || !found || stored.Expired(d.Clock.Now().Unix()) {
		d.recordAttempt(r, user, found, addrKey, methodPassword, false)
		server.WriteError(w, d.failure(ledger, ip))
		return
	}

	d.recordAttempt(r, user, true, addrKey, methodPassword, true)

	// Wave B task 3 fix round 1: the passkey flag comes from the same read of the credentials as `needs`, before the
	// assertion is issued, so the two cannot disagree.
	needs, passkey, terr := d.loginState(ctx, user.ID)
	if terr != nil {
		server.WriteError(w, d.storeError(r, terr))
		return
	}
	// A complete login clears the account's ledger, both the in-memory one the
	// lockout curve reads and the durable one the admin CLI reports. One that still
	// owes a factor does not: guesses at the code that follows accumulate on the
	// same ledger, and verifySecondFactor clears it once the code is right.
	if needs == needsNothing {
		d.Throttle.Clear(user.ID)
		if cerr := d.Repo.ClearLoginFailures(ctx, user.ID); cerr != nil {
			d.logf(r, "api: ClearLoginFailures", "err", cerr)
		}
	}
	answer := []any{d.Assertions.IssuePassword(user.ID, needs, stored.PHC), uint64(needs)}
	if needs != needsNothing {
		flag := uint64(0)
		if passkey {
			flag = 1
		}
		answer = append(answer, flag)
	}
	d.write(w, r, http.StatusOK, answer)
}

// rpID is the instance's relying party, auth.webauthn.rp_id: a passkey counts as a factor only
// under it.
func (d Deps) rpID() string {
	if d.Config == nil {
		return ""
	}
	return d.Config.Auth.WebAuthn.RPID
}

// holdsFactor is protocol/09 § Second factors' "holds a factor": a CONFIRMED TOTP secret, or at
// least one passkey registered for rpID. An unconfirmed TOTP row is a half-finished enrolment, and
// backup codes are not a factor. It is the one definition: the login rules, the step-up rule, the
// last-factor rule and require_mod_2fa all read it, inside their transaction where they write.
func holdsFactor(ctx context.Context, repo store.Repository, userID id.ID, rpID string) (bool, error) {
	t, err := repo.GetTOTP(ctx, userID)
	switch {
	case err == nil && t.ConfirmedAt != nil:
		return true, nil
	case err != nil && !errors.Is(err, store.ErrNotFound):
		return false, err
	}
	creds, err := repo.ListWebauthnCredentials(ctx, userID, rpID)
	if err != nil {
		return false, err
	}
	return len(creds) > 0, nil
}

// loginNeeds is what a password (or OIDC) login of the account still owes: a confirmed TOTP → 1
// (a code); else any passkey for this rp_id → 2 (a passkey login, or a backup code); else 0.
//
// It is one function because every route that ends a login has to make the same decision; one
// that answered differently would be a way around the factor the other enforces.
func (d Deps) loginNeeds(ctx context.Context, userID id.ID) (uint8, error) {
	needs, _, err := d.loginState(ctx, userID)
	return needs, err
}

// loginState is loginNeeds plus whether the account holds a passkey for this rp_id (the password
// login's third element, wave B task 3), both from one read of the credentials.
func (d Deps) loginState(ctx context.Context, userID id.ID) (uint8, bool, error) {
	t, err := d.Repo.GetTOTP(ctx, userID)
	confirmed := false
	switch {
	case err == nil && t.ConfirmedAt != nil:
		confirmed = true
	case err != nil && !errors.Is(err, store.ErrNotFound):
		return 0, false, err
	}
	creds, err := d.Repo.ListWebauthnCredentials(ctx, userID, d.rpID())
	if err != nil {
		return 0, false, err
	}
	passkey := len(creds) > 0
	switch {
	case confirmed:
		return needsCode, passkey, nil
	case passkey:
		return needsPasskey, true, nil
	default:
		return needsNothing, false, nil
	}
}

// loginLedger is the key a login attempt's failures are counted under. A found
// account uses its own id; a handle with no account behind it uses a
// deterministic pseudo-id derived from the spelling that was tried, so an
// unknown handle accrues — and is refused by — exactly the same lockout a real
// one does.
//
// That symmetry is the point. Keying only real accounts and answering plain
// E_UNAUTHENTICATED for the rest makes the fifth wrong password a 429 with a
// retry_after_ms for a handle that exists and a 401 with a null one for a handle
// that does not, on the status line and in the body, which hands an enumerator
// the whole user list four attempts in and wastes the dummy-hash equaliser.
//
// A pseudo-id colliding with a real user id is a 128-bit coincidence, and would
// cost a shared failure ledger rather than anything authenticating.
func loginLedger(user store.UserRow, found bool, spelling string) id.ID {
	if found {
		return user.ID
	}
	sum := sha256.Sum256([]byte("dilla/login-ledger\x00" + spelling))
	var v id.ID
	copy(v[:], sum[:])
	return v
}

// failure is the one refusal every wrong credential gets. When the ledger has
// crossed free_attempts the refusal carries the lockout as retry_after_ms —
// which tells a legitimate user how long to wait and tells an attacker only
// what the growing delay already told them. The ADDRESS half of the same call
// is what counts an attacker guessing a thousand handles from one address; it
// is the one writer of the login_failed bucket PasswordLogin peeks at.
func (d Deps) failure(ledger id.ID, ip netip.Addr) error {
	if locked := d.Throttle.RecordFailure(ledger, ip); locked > 0 {
		return server.RateLimitedAfter(locked)
	}
	return server.Errorf(server.CodeUnauthenticated, "")
}

// recordAttempt writes one login_attempts row. A failure for an unknown account
// is recorded with a NULL user_id, so the address is still countable.
func (d Deps) recordAttempt(r *http.Request, user store.UserRow, found bool, addr string, method uint8, ok bool) {
	row := store.LoginAttemptRow{IP: addr, Method: method, OK: ok, At: d.Clock.Now().Unix()}
	if found {
		uid := user.ID
		row.UserID = &uid
	}
	if err := d.Repo.RecordLoginAttempt(r.Context(), row); err != nil {
		d.logf(r, "api: RecordLoginAttempt", "err", err)
	}
}

// ChangePassword is POST /v1/auth/password: [old(tstr|null), new(tstr), stepup(tstr|null)?] → 204.
// The third element is optional; a two-element body is a null step-up.
//
// Like every change to how an account signs in, it needs a step-up token once
// the account holds a second factor: a stolen session, even together with the
// password, must not be enough to lock the owner out of their own account or to
// plant a second way in. The token is checked before anything else is looked at,
// so a bad one costs no guess and no Argon2 work, and it is spent after the new
// hash, so a wrong old password or a failed hash leaves it for the retry.
//
// Beside the token it asks for what the account can show. Where the account HAS
// a password, that is the old one; a request without any token is answered
// E_STEP_UP_FACTOR there and not E_STEP_UP, because an app from before this rule
// sends none and would ask for the password again and again. Where it has none —
// registered through a passkey or OIDC — it is the session's own freshness,
// checked before the token.
func (d Deps) ChangePassword(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	// Config carries the step-up window, so a nil one fails CLOSED for the same
	// reason DeleteMe's does: skipping the only gate a branch has because the
	// dependency that holds it is missing is fail-open, and a handler test built
	// without a Config would exercise no gate at all.
	if d.Hasher == nil || d.Throttle == nil || d.Config == nil {
		d.logf(r, "api: the password change route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the password change route is not wired"))
		return
	}
	var req struct {
		Old    *string
		New    string
		StepUp *string
	}
	if _, err := decodeWithOptional(w, r, "[old, new] or [old, new, stepup]", &req.Old, &req.New, &req.StepUp); err != nil {
		server.WriteError(w, err)
		return
	}
	// Measured before the old password or the step-up is checked: a short new password spends no guess
	// and no token. A stored password below the minimum still signs in; only the new one is measured.
	if err := newPasswordFits(req.New); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	stored, err := d.Repo.GetPassword(ctx, sess.UserID)
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if stored.PHC != "" {
		if req.Old == nil {
			server.WriteError(w, server.Errorf(server.CodeForbidden, "changing a password needs the old one"))
			return
		}
		// Guesses at the old password are counted on the step-up
		// ledgers (before the check, per account across addresses), never on the owner's login
		// ledger: a thief behind a stolen session neither guesses freely nor locks the owner out.
		//
		// The token is checked, not spent, before the guess is counted.
		if err := d.checkStepUp(ctx, sess, req.StepUp, factorRefusal()); err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
		try, gerr := d.stepUpGate(r, sess.UserID)
		if gerr != nil {
			server.WriteError(w, gerr)
			return
		}
		valid, _, verr := d.Hasher.Verify(ctx, *req.Old, stored.PHC)
		if verr != nil {
			try.cancel()
			server.WriteError(w, verr)
			return
		}
		if !valid || stored.Expired(d.Clock.Now().Unix()) {
			if locked := try.fail(d, r); locked > 0 {
				server.WriteError(w, server.RateLimitedAfter(locked))
				return
			}
			server.WriteError(w, server.Errorf(server.CodeForbidden, "the old password is wrong"))
			return
		}
		try.pass()
		if stored.ResetExpires != nil && req.New == *req.Old {
			server.WriteError(w, sameAsReset())
			return
		}
	} else {
		now := d.Clock.Now().Unix()
		row, serr := d.Repo.GetSessionByHash(ctx, sess.TokenHash, now)
		if serr != nil {
			server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
			return
		}
		if window := int64(d.Config.Auth.Session.ReauthWindow.Value().Seconds()); now-row.Created > window {
			server.WriteError(w, server.Errorf(server.CodeForbidden,
				"setting a first password needs a session established in the last %d seconds", window))
			return
		}
		// Checked, not spent, before the hash: a missing or bad token costs no Argon2 work (R33).
		if err := d.checkStepUp(ctx, sess, req.StepUp, stepUpRefusal()); err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
	}
	next, err := d.Hasher.Hash(ctx, req.New)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	// Spent after the hash, so a failed hash leaves the token for the retry. The spend is still
	// the decision: of two requests that both passed the check, the one that finds the token
	// spent is refused 403 E_STEP_UP. A store failure in ChangePasswordCredential after the spend
	// still spends it: the person steps up again.
	proof, err := d.requireStepUp(ctx, sess, req.StepUp)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	now := d.Clock.Now().Unix()
	var change int64
	// Task 11 (Q7): Settings → Sign-in says "Changed {relative}" from the change time, written with the hash in one statement.
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		// The step-up says the same for an account with a factor. Without one nothing else notices that the host reset the
		// password in between.
		if err := samePassword(ctx, tx, sess.UserID, stored, now); err != nil {
			return err
		}
		if err := tx.ChangePasswordCredential(ctx, sess.UserID, next, now); err != nil {
			return err
		}
		change, err = noteSignInChange(ctx, tx, sess, store.SignInPasswordChanged, nil, nil, now)
		return err
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.tellSignInChange(ctx, sess, change)
	d.Throttle.Clear(sess.UserID)
	d.noContent(w, r)
}

// samePassword refuses with 403 E_FORBIDDEN when the account's password is no longer stored, which a caller checked before
// its transaction, or when its time is over.
func samePassword(ctx context.Context, tx store.Repository, userID id.ID, stored store.PasswordRow, now int64) error {
	current, err := tx.GetPassword(ctx, userID)
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		return err
	}
	if current.PHC != stored.PHC || current.Expired(now) {
		return server.Errorf(server.CodeForbidden, "the old password is wrong")
	}
	return nil
}

// sameAsReset refuses the password that the host made as the new one: whoever ran the command knows it.
func sameAsReset() error {
	return server.Errorf(server.CodeInvalidRequest, "the new password is the one-time password")
}

// newPasswordRequest is [assertion(tstr), new(tstr)].
type newPasswordRequest struct {
	_         struct{} `cbor:",toarray"`
	Assertion string
	New       string
}

// NewPassword is POST /v1/auth/password/new: [assertion(tstr), new(tstr)] → [assertion(tstr)]. It is the step of a login
// with a password that the host made (E_NEW_PASSWORD): the person chooses one of their own, and the assertion in the answer
// makes the session. It takes only a login that owes no factor any more, so a one-time password alone changes nothing.
//
// The one-time password ends in this write and not before, so whoever loses the connection tries again with it. Of two
// logins that both hold it the first writes, and the other finds it gone and is refused as one that expired. A backup code
// that this login was made with is spent in the same write (VerifyRecovery).
func (d Deps) NewPassword(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Assertions == nil || d.Hasher == nil || d.Config == nil {
		d.logf(r, "api: the new password route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the new password route is not wired"))
		return
	}
	var req newPasswordRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	addrKey := server.RateKey(server.RealIP(r, d.Config.Server.TrustedProxyCIDRs))
	if ok, wait := d.Throttle.Allow(classLogin, secondFactorKey(addrKey)); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	if err := newPasswordFits(req.New); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	over := server.Errorf(server.CodeUnauthenticated, "")
	login, ok := d.Assertions.peek(req.Assertion)
	if !ok || login.needs != needsNothing || login.password == nil {
		server.WriteError(w, over)
		return
	}
	userID, mark := login.userID, login.password
	// still is what the transaction asks again.
	still := func(row store.PasswordRow, now int64) bool {
		return row.ResetExpires != nil && !row.Expired(now) && bytes.Equal(auth.PasswordMark(row.PHC), mark)
	}
	stored, err := d.Repo.GetPassword(ctx, userID)
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if !still(stored, d.Clock.Now().Unix()) {
		server.WriteError(w, over)
		return
	}
	next, err := d.hashOver(ctx, req.New, stored)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	now := d.Clock.Now().Unix()
	var change int64
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockUserForDeviceRegistration(ctx, userID); err != nil {
			return err
		}
		user, err := tx.GetUser(ctx, userID)
		if err != nil {
			return err
		}
		if user.DisabledAt != nil || user.DeletedAt != nil {
			return over
		}
		row, err := tx.GetPassword(ctx, userID)
		if err != nil {
			return err
		}
		if !still(row, now) {
			return over
		}
		if login.heldCode != nil {
			// Somebody may have used it or made new codes since it was checked: then this login has no second factor.
			if err := tx.ConsumeRecoveryCode(ctx, userID, login.heldCode, now); err != nil {
				return err
			}
		}
		if err := tx.ChangePasswordCredential(ctx, userID, next, now); err != nil {
			return err
		}
		// No device: this login has made no session yet.
		change, err = tx.AddSignInChange(ctx, store.SignInChangeRow{UserID: userID, Kind: store.SignInPasswordChanged, At: now})
		return err
	}); err != nil {
		if errors.Is(err, store.ErrNotFound) {
			err = over
		}
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.Assertions.take(req.Assertion)
	if login.heldCode != nil {
		// The end of a complete login, which VerifyRecovery could not say yet. Both the code and the one-time password are
		// spent, so nobody does this twice.
		d.Throttle.Clear(userID)
	}
	d.nudgeAccountChanged(ctx, userID, id.ID{}, accountChangedSignIn, uint64(change)) //nolint:gosec // G115: an id from 1 up
	d.write(w, r, http.StatusOK, []any{d.Assertions.upgrade(assertion{userID: userID, password: auth.PasswordMark(next)})})
}

// newPasswordFits measures a new password.
func newPasswordFits(password string) error {
	switch {
	case password == "":
		return server.Errorf(server.CodeInvalidRequest, "the new password is empty")
	case auth.PasswordTooShort(password):
		return server.Errorf(server.CodeInvalidRequest, "the new password is shorter than %d characters", auth.PasswordMinChars)
	}
	return nil
}

// hashOver hashes the password that takes the place of reset, a password that the host made, and refuses the same one.
func (d Deps) hashOver(ctx context.Context, password string, reset store.PasswordRow) (string, error) {
	same, _, err := d.Hasher.Verify(ctx, password, reset.PHC)
	if err != nil {
		return "", err
	}
	if same {
		return "", sameAsReset()
	}
	return d.Hasher.Hash(ctx, password)
}

// totpParams reads the instance's TOTP policy. The issuer falls back to the
// instance domain, because pquerna/otp refuses to mint a key without one and an
// operator who left auth.totp.issuer empty still gets a usable QR code.
func (d Deps) totpParams() auth.TOTPParams {
	c := d.Config.Auth.TOTP
	issuer := c.Issuer
	if issuer == "" {
		issuer = d.Domain
	}
	return auth.TOTPParams{Issuer: issuer, Period: c.Period, Skew: c.Skew,
		SecretSize: c.SecretSize, Digits: c.Digits, Algorithm: c.Algorithm}
}

// EnrollTOTP is POST /v1/auth/totp/enroll: [stepup(tstr|null)] →
// [secret(tstr), otpauth_url(tstr)].
//
// The row is written UNCONFIRMED (confirmed_at NULL): an enrolment nobody has
// proved they can compute codes for must never make the account's second factor
// mandatory, or a mistyped QR code locks the owner out. POST
// /v1/auth/totp/confirm is what sets confirmed_at.
//
// An account that already has a CONFIRMED authenticator is refused. totp_secrets
// is one row per user, so enrolling over a confirmed secret would overwrite it
// and clear confirmed_at — a stolen session token could turn the victim's second
// factor off by starting an enrolment it never finishes. Removing one is POST
// /v1/auth/factors/remove. The refusal is taken again under the user lock, so an
// enrol racing another device's confirm cannot overwrite the secret it confirmed.
//
// When the account already holds a factor the enrolment needs a step-up token
// (403 E_STEP_UP otherwise); when it holds none the token is ignored. Whether the
// begin carried a valid step-up, and which, is recorded for the confirm, which re-checks the
// rule under the user lock (the begin/confirm window).
//
// The secret is stored as its base32 TEXT in the BLOB column, which is the same
// spelling the otpauth URL carries and the one pquerna/otp validates against;
// nothing re-encodes it on the way back out.
func (d Deps) EnrollTOTP(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.Config == nil || d.StepUps == nil || d.enrolments == nil {
		d.logf(r, "api: the TOTP enrolment route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the TOTP enrolment route is not wired"))
		return
	}
	var req stepUpRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	if err := refuseConfirmedTOTP(ctx, d.Repo, sess.UserID); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	proof, err := d.requireStepUpToAdd(ctx, sess, req.StepUp)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	u, err := d.Repo.GetUser(ctx, sess.UserID)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	p := d.totpParams()
	secret, url, err := auth.GenerateTOTP(p.Issuer, u.Username+"@"+d.Domain, p)
	if err != nil {
		d.logf(r, "api: GenerateTOTP", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInternal, ""))
		return
	}
	now := d.Clock.Now().Unix()
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := auth.HoldCaller(ctx, tx, sess, d.Clock.Now().Unix()); err != nil {
			return err
		}
		if err := refuseConfirmedTOTP(ctx, tx, sess.UserID); err != nil {
			return err
		}
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		if err := tx.PutTOTP(ctx, store.TOTPRow{
			UserID: sess.UserID, Secret: []byte(secret), Digits: uint64(p.Digits), //nolint:gosec // G115: TOTP digits are 6 or 8
			Period: uint64(p.Period), Algorithm: p.Algorithm, Created: now,
		}); err != nil {
			return err
		}
		// Recorded under the lock, in the order the rows are written, and bound to this
		// secret: a confirm inherits this step-up only for the secret this enroll wrote, never
		// for one a racing enrolment put in the row since. A transaction that then fails to
		// commit leaves a record bound to a secret no row holds, which nothing can match.
		d.enrolments.record(totpEnrolment(sess.UserID), sess.UserID, proof, []byte(secret))
		return nil
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.write(w, r, http.StatusOK, []any{secret, url})
}

// refuseConfirmedTOTP is EnrollTOTP's 403 E_FORBIDDEN over a confirmed secret.
func refuseConfirmedTOTP(ctx context.Context, repo store.Repository, userID id.ID) error {
	existing, err := repo.GetTOTP(ctx, userID)
	switch {
	case err == nil && existing.ConfirmedAt != nil:
		return server.Errorf(server.CodeForbidden, "this account already has a confirmed authenticator")
	case err != nil && !errors.Is(err, store.ErrNotFound):
		return err
	}
	return nil
}

// ConfirmTOTP is POST /v1/auth/totp/confirm: [code(tstr)] → [backup_codes([tstr])].
//
// One transaction under the user lock: re-read the enrolment and check the code against it,
// re-check the step-up rule (a factor that appeared since an enrol that carried no step-up is 403
// E_STEP_UP, nothing written), confirm the row with the accepted counter consumed, clear
// factor_owed, and mint ten backup codes only when the account holds no unused one — re-minting on
// every confirm silently invalidated codes a person had already printed.
//
// No pending enrolment (none, or the row is already confirmed) is 404 E_NOT_FOUND; a code that
// does not match it is 400 E_INVALID_REQUEST.
func (d Deps) ConfirmTOTP(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.Config == nil || d.enrolments == nil {
		d.logf(r, "api: the TOTP confirm route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the TOTP confirm route is not wired"))
		return
	}
	var req struct {
		_    struct{} `cbor:",toarray"`
		Code string
	}
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	key := totpEnrolment(sess.UserID)
	var codes []string
	var change int64
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := auth.HoldCaller(ctx, tx, sess, d.Clock.Now().Unix()); err != nil {
			return err
		}
		row, err := tx.GetTOTP(ctx, sess.UserID)
		if err != nil {
			return err
		}
		if row.ConfirmedAt != nil {
			return server.Errorf(server.CodeNotFound, "there is no enrolment to confirm")
		}
		counter, ok := auth.ValidateTOTP(req.Code, string(row.Secret), rowParams(row, d.totpParams()), d.Clock.Now(), row.LastCounter)
		if !ok || counter <= row.LastCounter {
			return server.Errorf(server.CodeInvalidRequest, "the code does not match this secret")
		}
		// The enroll's step-up counts only for the secret that enroll wrote (M1).
		proof := d.enrolments.proof(key, sess.UserID, row.Secret)
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		now := d.Clock.Now().Unix()
		row.ConfirmedAt = &now
		row.LastCounter = counter
		if err := tx.PutTOTP(ctx, row); err != nil {
			return err
		}
		if change, err = noteSignInChange(ctx, tx, sess, store.SignInTOTPAdded, nil, nil, now); err != nil {
			return err
		}
		codes, err = d.settleFirstFactor(ctx, tx, sess.UserID, now)
		return err
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.enrolments.drop(key)
	d.tellSignInChange(ctx, sess, change)
	d.write(w, r, http.StatusOK, []any{stringsAny(codes)})
}

// rowParams is the enrolled policy: digits, period and algorithm come from the
// ROW, not from config, so changing auth.totp.* does not invalidate every
// authenticator already enrolled. Only the skew, which is a tolerance rather
// than part of the secret, comes from the current config.
func rowParams(row store.TOTPRow, current auth.TOTPParams) auth.TOTPParams {
	return auth.TOTPParams{
		Issuer: current.Issuer, Period: uint(row.Period), Skew: current.Skew,
		SecretSize: current.SecretSize, Digits: int(row.Digits), Algorithm: row.Algorithm, //nolint:gosec // G115: TOTP digits are 6 or 8
	}
}

// VerifyTOTP is POST /v1/auth/totp/verify: [assertion(tstr), code(tstr)] →
// [assertion(tstr)].
//
// ConsumeTOTPCounter, not the library, is the replay guard: pquerna/otp is
// stateless and accepts the same code at every offset inside the skew window
// for the whole of that window. The store's UPDATE fires only while the
// presented counter is strictly greater than the stored one, so a code accepted
// once writes zero rows the second time and the verify is refused even though
// the code is still "valid".
func (d Deps) VerifyTOTP(w http.ResponseWriter, r *http.Request) {
	// Only an assertion owing a code (needs 1): a needs-2 assertion's account had no confirmed
	// TOTP at login, and a TOTP confirmed since must not stand in for the passkey it owes.
	accept := func(needs uint8) bool { return needs == needsCode }
	d.verifySecondFactor(w, r, methodTOTP, accept, func(login *assertion, code string) error {
		ctx, userID := r.Context(), login.userID
		row, err := d.Repo.GetTOTP(ctx, userID)
		if err != nil {
			return err
		}
		if row.ConfirmedAt == nil {
			return store.ErrNotFound
		}
		counter, ok := auth.ValidateTOTP(code, string(row.Secret), rowParams(row, d.totpParams()), d.Clock.Now(), row.LastCounter)
		if !ok {
			return store.ErrNotFound
		}
		return d.Repo.ConsumeTOTPCounter(ctx, userID, counter)
	})
}

// errPasswordReplaced is a login on its way whose password is no longer the account's.
var errPasswordReplaced = errors.New("the password was replaced during the login")

// VerifyRecovery is POST /v1/auth/recovery/verify: [assertion, code] →
// [assertion]. ConsumeRecoveryCode's UPDATE — `used_at IS NULL` — is the
// single-use guard, exactly as the counter is TOTP's. A backup code clears an
// assertion owing either a code or a passkey (needs 1 or 2).
//
// After a password that the host made, the code is only checked here and spent with the new password (NewPassword): until
// then the login buys nothing, and an app that knows no E_NEW_PASSWORD would spend one code with each try. A login with a
// password that is no longer the account's makes no session, so its code is not looked at.
func (d Deps) VerifyRecovery(w http.ResponseWriter, r *http.Request) {
	accept := func(needs uint8) bool { return needs == needsCode || needs == needsPasskey }
	d.verifySecondFactor(w, r, methodRecovery, accept, func(login *assertion, code string) error {
		ctx, hash := r.Context(), auth.RecoveryCodeHash(code)
		held := errors.New("the code is right and stays unspent")
		err := d.Repo.Tx(ctx, func(tx store.Repository) error {
			row, err := tx.GetPassword(ctx, login.userID)
			if err != nil && !errors.Is(err, store.ErrNotFound) {
				return err
			}
			current := login.password == nil || bytes.Equal(auth.PasswordMark(row.PHC), login.password)
			if !current {
				return errPasswordReplaced
			}
			if err := tx.ConsumeRecoveryCode(ctx, login.userID, hash, d.Clock.Now().Unix()); err != nil {
				return err
			}
			if login.password != nil && row.ResetExpires != nil {
				return held // rolls the spending back
			}
			return nil
		})
		if errors.Is(err, held) {
			login.heldCode, err = hash, nil
		}
		return err
	})
}

// verifySecondFactor is the body both second-factor routes share: spend the
// assertion, run check, and on success hand back a fresh assertion that no
// longer needs a second factor.
//
// The assertion is spent BEFORE check runs, so a wrong code costs the client its
// assertion and a fresh password login. That is the point: without it the
// assertion is a bearer token an attacker may brute-force six digits against.
func (d Deps) verifySecondFactor(w http.ResponseWriter, r *http.Request, method uint8,
	accept func(needs uint8) bool, check func(*assertion, string) error) {
	if d.Throttle == nil || d.Assertions == nil || d.Config == nil {
		d.logf(r, "api: a second-factor route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the second-factor routes are not wired"))
		return
	}
	var req assertionRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ip := server.RealIP(r, d.Config.Server.TrustedProxyCIDRs)
	addrKey := server.RateKey(ip)
	if ok, wait := d.Throttle.Allow(classLogin, secondFactorKey(addrKey)); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	login, ok := d.Assertions.take(req.Assertion)
	userID := login.userID
	if !ok || !accept(login.needs) {
		// An unknown, expired, replayed or already-cleared assertion, or one owing
		// something this route cannot clear, is one answer: there is nothing here
		// a client can act on but "log in again".
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	// The guess is counted on the account ledger BEFORE the code is compared, in one step
	// with the lockout check (auth.Throttle.Begin), so a burst of assertions minted while the
	// account was unlocked cannot all reach the comparison, and a locked account is refused
	// before its code is looked at. The assertion is already spent.
	attempt, locked := d.Throttle.Begin(userID)
	if locked > 0 {
		server.WriteError(w, server.RateLimitedAfter(locked))
		return
	}
	if err := check(&login, req.Code); err != nil {
		if errors.Is(err, errPasswordReplaced) {
			attempt.Pass() // no guess: the code was not looked at
			server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
			return
		}
		if !errors.Is(err, store.ErrNotFound) && !errors.Is(err, store.ErrConflict) {
			// Undecided: a store failure is not a guess, and refunds only itself.
			attempt.Pass()
			server.WriteError(w, d.storeError(r, err))
			return
		}
		d.recordAttempt(r, store.UserRow{ID: userID}, true, addrKey, method, false)
		if locked := attempt.Fail(ip); locked > 0 {
			server.WriteError(w, server.RateLimitedAfter(locked))
			return
		}
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if login.heldCode != nil {
		// The code is still good, so it forgives no guess before it: one code would buy guesses without end.
		attempt.Pass()
	} else {
		// A complete login: the guess is refunded and the account's ledger cleared.
		attempt.Pass(userID)
	}
	d.recordAttempt(r, store.UserRow{ID: userID}, true, addrKey, method, true)
	d.write(w, r, http.StatusOK, []any{d.Assertions.upgrade(login)})
}

// Passkeys (protocol/09-http-api.md § Auth ceremonies).
//
// internal/auth owns the ceremonies; the four handlers below are the CBOR skin
// over them. `options` and `response` cross the wire as opaque `tstr`: they are
// the WebAuthn JSON navigator.credentials produces and consumes, and dillad
// neither re-encodes nor inspects them.

// ceremonyRequest is what the bodies of both finish routes begin with: ceremony_id(bstr16), response(tstr).
type ceremonyRequest struct {
	CeremonyID id.ID
	Response   string
}

// decodeWithOptional decodes a body whose last element may be left out, which is how a route gains an element that older
// apps do not send. It reports whether the last one was sent, also when it is null; a field
// that is left out keeps its value. shape names both forms for the refusal.
func decodeWithOptional(w http.ResponseWriter, r *http.Request, shape string, fields ...any) (sent bool, err error) {
	var body []cbor.RawMessage
	if err := server.DecodeBody(w, r, maxCBORBody, &body); err != nil {
		return false, err
	}
	if len(body) != len(fields)-1 && len(body) != len(fields) {
		return false, server.Errorf(server.CodeInvalidRequest, "the body is %s", shape)
	}
	for i, raw := range body {
		if err := cborx.Unmarshal(raw, fields[i]); err != nil {
			return false, server.Errorf(server.CodeInvalidRequest, "body element %d: %v", i, err)
		}
	}
	return len(body) == len(fields), nil
}

// methodPasskey is the login_attempts.method value of a passkey assertion. It
// follows recovery because this file is the only writer of that column and the
// three values above it are already spent; it is NOT the instance document's
// `auth_methods` numbering, which is a different enumeration in a different
// message and where 2, not 3, is the passkey.
const methodPasskey uint8 = 3

// passkeyFailureLedger is the account ledger a failed discoverable login is
// charged to. A discoverable ceremony never names an account, so there is no
// per-account lockout to earn and no handle to enumerate; the entry exists only
// because RecordFailure is also what charges the ADDRESS, which is the budget
// every unauthenticated ceremony in this file peeks at and the one an attacker
// spraying assertions empties. Nothing gates on this key.
var passkeyFailureLedger = loginLedger(store.UserRow{}, false, "\x00passkey")

// passkeys returns the ceremony runner, or the refusal a route answers when the
// instance has none. A nil Passkeys is not a composition bug: `passkey` may
// simply be absent from auth.methods, and go-webauthn refuses to build at all
// without an RPOrigins, so an instance that configured no relying party
// legitimately has nothing here.
func (d Deps) passkeys() (*auth.Passkeys, error) {
	if d.Passkeys == nil {
		return nil, notImplemented("passkeys are not enabled on this instance")
	}
	return d.Passkeys, nil
}

// BeginPasskeyRegistration is POST /v1/auth/passkey/register/begin:
// [stepup(tstr|null)] → [ceremony_id(bstr16), options(tstr)].
//
// The step-up rule is EnrollTOTP's, and what the begin carried is recorded under the ceremony id
// for the finish. The account's own credentials are excluded in the options. An account already
// holding MaxPasskeys passkeys for this rp_id is 409 E_INVALID_REQUEST, before any token is spent.
func (d Deps) BeginPasskeyRegistration(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if d.StepUps == nil || d.enrolments == nil {
		d.logf(r, "api: the passkey registration route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the passkey registration route is not wired"))
		return
	}
	var req stepUpRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if err := d.refuseAtPasskeyCap(r.Context(), d.Repo, sess.UserID); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	proof, err := d.requireStepUpToAdd(r.Context(), sess, req.StepUp)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	ceremonyID, options, err := p.BeginRegistration(r.Context(), sess.UserID)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.enrolments.record(passkeyEnrolment(ceremonyID), sess.UserID, proof, nil)
	d.write(w, r, http.StatusOK, []any{ceremonyID, string(options)})
}

// FinishPasskeyRegistration is POST /v1/auth/passkey/register/finish:
// [ceremony_id(bstr16), response(tstr), name(tstr)] → [cred_id(bstr), backup_codes([tstr])].
//
// `name` is checked first, so a refused name does not spend the ceremony. A ceremony this
// instance recorded as begun by another account is refused before it is taken, so the account
// that began it can still finish it; past a restart, when no record is left, the ceremony row's
// own user decides after the take. The credential is then written in ConfirmTOTP's one
// transaction under the user lock: the MaxPasskeys re-check (409), the step-up re-check, the
// insert, factor_owed cleared, backup codes minted only when none is unused.
func (d Deps) FinishPasskeyRegistration(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if d.Config == nil || d.enrolments == nil {
		d.logf(r, "api: the passkey registration route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the passkey registration route is not wired"))
		return
	}
	var req struct {
		_          struct{} `cbor:",toarray"`
		CeremonyID id.ID
		Response   string
		Name       string
	}
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if !validPasskeyName(req.Name) {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest,
			"name is 1-64 bytes of UTF-8 without control characters"))
		return
	}
	ctx := r.Context()
	key := passkeyEnrolment(req.CeremonyID)
	if owner, ok := d.enrolments.owner(key); ok && owner != sess.UserID {
		d.logf(r, "api: finish passkey registration", "err", "the ceremony was begun by another account")
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest,
			"the registration response was not accepted"))
		return
	}
	proof := d.enrolments.proof(key, sess.UserID, nil)
	d.enrolments.drop(key)
	row, err := p.FinishRegistration(ctx, req.CeremonyID, []byte(req.Response), req.Name)
	if err == nil && row.UserID != sess.UserID {
		err = errors.New("api: the ceremony was begun by another account")
	}
	if err != nil {
		// One answer for an unknown ceremony, an expired one, a replayed one, another
		// account's, and a response the authenticator got wrong: none of them is something a
		// client can act on but "start the ceremony again".
		d.logf(r, "api: finish passkey registration", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest,
			"the registration response was not accepted"))
		return
	}
	var codes []string
	var change int64
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		now := d.Clock.Now().Unix()
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := d.refuseAtPasskeyCap(ctx, tx, sess.UserID); err != nil {
			return err
		}
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		if err := tx.PutWebauthnCredential(ctx, row); err != nil {
			return err
		}
		if change, err = noteSignInChange(ctx, tx, sess, store.SignInPasskeyAdded, &row.Name, row.CredID, now); err != nil {
			return err
		}
		codes, err = d.settleFirstFactor(ctx, tx, sess.UserID, now)
		return err
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.tellSignInChange(ctx, sess, change)
	d.write(w, r, http.StatusOK, []any{row.CredID, stringsAny(codes)})
}

// MaxPasskeys is how many passkeys an account may hold for this rp_id: the bound the client's
// decode of GET /v1/auth/factors enforces.
const MaxPasskeys = 1024

// refuseAtPasskeyCap answers 409 E_INVALID_REQUEST when the account already holds MaxPasskeys
// passkeys for this rp_id.
func (d Deps) refuseAtPasskeyCap(ctx context.Context, repo store.Repository, userID id.ID) error {
	creds, err := repo.ListWebauthnCredentials(ctx, userID, d.rpID())
	if err != nil {
		return err
	}
	if len(creds) >= MaxPasskeys {
		return server.WithStatus(http.StatusConflict, server.Errorf(server.CodeInvalidRequest,
			"this account already holds %d passkeys", MaxPasskeys))
	}
	return nil
}

// validPasskeyName is register/finish's rule for `name`: 1-64 bytes of UTF-8, no control
// character.
func validPasskeyName(name string) bool {
	if len(name) == 0 || len(name) > 64 || !utf8.ValidString(name) {
		return false
	}
	for _, c := range name {
		if unicode.IsControl(c) {
			return false
		}
	}
	return true
}

// BeginPasskeyLogin is POST /v1/auth/passkey/login/begin:
// [] → [ceremony_id(bstr16), options(tstr)].
//
// It is unauthenticated and discoverable — no username is presented and none is
// revealed. It meters itself per address on its own `passkey_begin` bucket, not on
// `login` (wave B task 3): a begin guesses nothing, and the web sign-in opens one when
// the username field gains focus. The finish spends `login`. A network bucket (/24,
// /48) sits beside the address's; past either it answers 429. Past
// auth.webauthn.max_open_logins open discoverable ceremonies the oldest is evicted,
// so the table stays bounded and an honest begin still works.
func (d Deps) BeginPasskeyLogin(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Config == nil {
		d.logf(r, "api: the passkey login route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the passkey login route is not wired"))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ip := server.RealIP(r, d.Config.Server.TrustedProxyCIDRs)
	if ok, wait := d.Throttle.Allow(classPasskeyBegin, server.RateKey(ip)); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	// The network's bucket beside the address's (security review A2): many addresses of one /24 or /48 share it.
	if ok, wait := d.Throttle.Allow(classPasskeyBeginNet, server.RatePrefixKey(ip)); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	// Past auth.webauthn.max_open_logins the oldest open discoverable ceremony is evicted in the same transaction
	// (security review A1), so a fresh begin always works; the maintenance tick prunes expired ones.
	ceremonyID, options, err := p.BeginLogin(r.Context())
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.write(w, r, http.StatusOK, []any{ceremonyID, string(options)})
}

// FinishPasskeyLogin is POST /v1/auth/passkey/login/finish:
// [ceremony_id(bstr16), response(tstr)] → [assertion(tstr), needs(uint 0|1)].
//
// What the assertion is worth is decided by THIS assertion's UV flag, for the
// reason facts-auth.md §3.6 gives: a passkey is two factors only when user
// verification actually happened. With UV it is the whole login (needs 0).
// Without it — possible only where auth.webauthn.user_verification is not
// "required", because the library refuses a non-UV assertion outright there —
// it proved possession alone and owes a code (needs 1).
//
// A passkey this instance does not hold is 401 E_PASSKEY_UNKNOWN; every other
// failure is 401 E_UNAUTHENTICATED. Both charge the address. A step-up
// ceremony (kind 1 with a user) is refused like any other bad ceremony.
//
// The ceremony row is single-use in the store, so a replayed body finds no row
// and is refused before a signature is looked at.
func (d Deps) FinishPasskeyLogin(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Assertions == nil || d.Config == nil {
		d.logf(r, "api: the passkey login route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the passkey login route is not wired"))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	// [ceremony_id, response] or, on the code step (wave B task 3, Jonas), [ceremony_id, response, assertion]: the
	// first-factor (password or OIDC) login's held assertion the passkey must belong to.
	var req ceremonyRequest
	var bindTo string
	bound, err := decodeWithOptional(w, r, "[ceremony_id, response] or [ceremony_id, response, assertion]", &req.CeremonyID, &req.Response, &bindTo)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	ip := server.RealIP(r, d.Config.Server.TrustedProxyCIDRs)
	addrKey := server.RateKey(ip)
	if ok, wait := d.Throttle.Allow(classLogin, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	// The address's FAILURE budget, peeked rather than spent, for the same
	// reason PasswordLogin peeks it: taking a token here would meter every
	// successful login on the failure bucket.
	if ok, wait := d.Throttle.Peek(classLoginFailed, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	// The binding is checked before the ceremony runs: an unknown, expired, spent or complete assertion, or one no
	// first-factor login (a password or OIDC) issued, is refused like any failed passkey login, saying nothing about
	// which (and the ceremony is left for its own expiry).
	var boundTo *id.ID
	if bound {
		owner, ok := d.Assertions.PeekFirstFactor(bindTo)
		if !ok {
			d.recordAttempt(r, store.UserRow{}, false, addrKey, methodPasskey, false)
			d.Throttle.RecordFailure(passkeyFailureLedger, ip)
			server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
			return
		}
		boundTo = &owner
	}
	userID, uv, err := p.FinishLogin(ctx, req.CeremonyID, []byte(req.Response))
	if err != nil {
		d.logf(r, "api: finish passkey login", "err", err)
		d.recordAttempt(r, store.UserRow{}, false, addrKey, methodPasskey, false)
		// An absent ceremony (expired, evicted, spent, unknown) is the same 401 but no failure on the address: nothing
		// was guessed. A present ceremony with an assertion that does not verify is a failure, as a wrong password is.
		if !errors.Is(err, auth.ErrCeremonyGone) {
			d.Throttle.RecordFailure(passkeyFailureLedger, ip)
		}
		code := server.CodeUnauthenticated
		if errors.Is(err, auth.ErrPasskeyUnknown) {
			code = server.CodePasskeyUnknown
		}
		server.WriteError(w, server.Errorf(code, ""))
		return
	}
	// A passkey of another account than the first-factor login it is bound to signs in no one (fail closed): no assertion,
	// and the attempt counts as a failure.
	if boundTo != nil && *boundTo != userID {
		d.recordAttempt(r, store.UserRow{ID: userID}, true, addrKey, methodPasskey, false)
		d.Throttle.RecordFailure(passkeyFailureLedger, ip)
		server.WriteError(w, server.Errorf(server.CodePasskeyOtherAccount, ""))
		return
	}
	var login assertion // the first-factor login's, superseded by the passkey's: spent
	if boundTo != nil {
		login, _ = d.Assertions.take(bindTo)
	}
	needs := needsNothing
	if !uv {
		needs = needsCode
	}
	// The account's failed-login ledger is cleared only by a complete login. A presence-only
	// assertion still owes a code, and verifySecondFactor clears the ledger once that is given;
	// clearing it here would hand someone holding a PIN-less key a fresh lockout curve per login.
	if needs != needsNothing {
		if locked := d.Throttle.LockedFor(userID); locked > 0 {
			// It would owe a code the lockout forbids guessing: no assertion is issued.
			server.WriteError(w, server.RateLimitedAfter(locked))
			return
		}
	}
	if needs == needsNothing {
		d.Throttle.Clear(userID)
		if cerr := d.Repo.ClearLoginFailures(ctx, userID); cerr != nil {
			d.logf(r, "api: ClearLoginFailures", "err", cerr)
		}
	}
	d.recordAttempt(r, store.UserRow{ID: userID}, true, addrKey, methodPasskey, true)
	d.write(w, r, http.StatusOK, []any{d.Assertions.issue(assertion{userID: userID, needs: needs, password: login.password}), uint64(needs)})
}

// OIDC (protocol/09-http-api.md § Auth ceremonies).
//
// These two routes are the only ones in this package a BROWSER drives rather
// than a CBOR client: they are top-level navigations, so they answer 302 and
// carry their state in a cookie. internal/auth owns discovery, PKCE, the
// id_token verification and the pending-login table; the pair below is the
// HTTP skin over it.

// oidcStateCookie is the browser flow's cookie protocol/09 names (Deviation ID10: __Secure-, not
// __Host-). That flow is refused since Task 12; the callback still clears the cookie, so a browser
// that started a login before the upgrade keeps nothing.
const oidcStateCookie = "__Secure-dilla-oidc"

// oidcStateTTL is how long a started login may take to come back. It matches
// AssertionTTL for the same reason: a login leg nobody finished promptly is a
// login nobody is waiting on.
const oidcStateTTL = 5 * time.Minute

// methodOIDC is the login_attempts.method value of an OIDC assertion. It
// follows methodPasskey because this file is the only writer of that column; it
// is NOT the instance document's `auth_methods` numbering, where oidc is 3.
const methodOIDC uint8 = 4

// oidcFailureLedger is the account ledger a failed callback is charged to. The
// callback never names an account before the exchange succeeds, so there is no
// per-account lockout to earn; the entry exists only because RecordFailure is
// also what charges the ADDRESS. Nothing gates on this key.
var oidcFailureLedger = loginLedger(store.UserRow{}, false, "\x00oidc")

// oidcErrorCode is an error code as a log may carry it, from the callback's error parameter or the token endpoint's answer:
// one of the codes OAuth 2.0 (RFC 6749 4.1.2.1 and 5.2) and OpenID Connect Core (3.1.2.6) define, or "other". The browser
// or the provider chose the text, so it is never logged itself.
func oidcErrorCode(param string) string {
	switch param {
	case "invalid_client", "invalid_grant", "unsupported_grant_type":
		return param
	case "access_denied", "invalid_request", "unauthorized_client", "unsupported_response_type", "invalid_scope",
		"server_error", "temporarily_unavailable", "interaction_required", "login_required",
		"account_selection_required", "consent_required", "invalid_request_uri", "invalid_request_object",
		"request_not_supported", "request_uri_not_supported", "registration_not_supported":
		return param
	}
	return "other"
}

// oidc returns the login runner, or the refusal both routes answer when the
// instance has none. A nil OIDC is not a composition bug: auth.oidc.enabled
// defaults to false and most instances never configure an identity provider.
func (d Deps) oidc() (*auth.OIDC, error) {
	if d.OIDC == nil {
		return nil, notImplemented("oidc is not enabled on this instance")
	}
	return d.OIDC, nil
}

// StartOIDC is GET /v1/auth/oidc/start: 302 to the identity provider, PKCE
// S256, state cookie, for a desktop sign-in only (desktop_request and its
// desktop_ticket, from the /desktop-auth page). The browser flow, which handed
// its assertion to a browser client at https://<domain>/#assertion=, is refused
// (Task 12, Jonas 2026-11-26): dillad serves no browser client to land in.
//
// The state, the nonce and the verifier are minted here and the last two are
// kept server-side under the first, so the browser holds nothing but an opaque
// value it cannot use anywhere else. Discovery happens on this path — lazily,
// on first use — so an IdP that is down costs a refusal on this one route
// rather than a server that will not start.
func (d Deps) StartOIDC(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Config == nil {
		d.logf(r, "api: the oidc start route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the oidc start route is not wired"))
		return
	}
	o, err := d.oidc()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	desktopRequest := r.URL.Query().Get("desktop_request")
	if desktopRequest == "" {
		// Before the throttle and before discovery: a refused flow asks the identity provider nothing.
		server.WriteError(w, server.Errorf(server.CodeForbidden,
			"this server serves no browser client: sign in from Dilla desktop"))
		return
	}
	addrKey := server.RateKey(server.RealIP(r, d.Config.Server.TrustedProxyCIDRs))
	if ok, wait := d.Throttle.Allow(classLogin, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	state, nonce, verifier := auth.NewVerifierAndState()
	target, err := o.AuthURL(r.Context(), state, nonce, verifier)
	if err != nil {
		d.logf(r, "api: oidc authorization url", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInternal, "oidc discovery failed"))
		return
	}
	if d.desktopAuth == nil || !d.desktopAuth.ClaimOIDC(desktopRequest, r.URL.Query().Get("desktop_ticket")) {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, "desktop browser request unavailable"))
		return
	}
	o.Stash(state, auth.Pending{Nonce: nonce, Verifier: verifier, DesktopRequest: desktopRequest}, oidcStateTTL)
	http.SetCookie(w, auth.DesktopOIDCStateCookie(state, int(oidcStateTTL/time.Second)))
	http.Redirect(w, r, target, http.StatusFound)
}

// CallbackOIDC is GET /v1/auth/oidc/callback: it hands the one-time assertion
// to the pending desktop browser request (the desktop app collects it there)
// and 302s the browser to that request's done page. The assertion itself never
// travels in the redirect.
//
// The order is the security property. The cookie is cleared first, whatever
// happens next, so a failed callback leaves nothing a browser will replay. The
// state parameter is compared against the cookie in constant time, and the
// pending row is DELETED BEFORE the authorization code is spent, so a replayed
// callback finds no verifier and never reaches the token endpoint at all.
//
// The account is looked up by (issuer, subject), never by email: an address is
// something an identity provider lets a user change, and mapping on it would
// hand somebody else's account to whoever claimed a freed address.
func (d Deps) CallbackOIDC(w http.ResponseWriter, r *http.Request) {
	if d.Throttle == nil || d.Assertions == nil || d.Config == nil {
		d.logf(r, "api: the oidc callback route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the oidc callback route is not wired"))
		return
	}
	o, err := d.oidc()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	ip := server.RealIP(r, d.Config.Server.TrustedProxyCIDRs)
	addrKey := server.RateKey(ip)
	if ok, wait := d.Throttle.Allow(classLogin, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	// Peeked rather than spent, for the same reason every other ceremony in
	// this file peeks it: taking a token here would meter every successful
	// login on the failure bucket.
	if ok, wait := d.Throttle.Peek(classLoginFailed, addrKey); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	http.SetCookie(w, auth.StateCookie(oidcStateCookie, "", -1))
	http.SetCookie(w, auth.DesktopOIDCStateCookie("", -1))

	// One answer for a cancelled consent, a forged state, a replayed callback
	// and an id_token that did not verify: none of them is something a client
	// can act on but "start the login again".
	refuse := func(msg string, args ...any) {
		d.logf(r, msg, args...)
		d.recordAttempt(r, store.UserRow{}, false, addrKey, methodOIDC, false)
		d.Throttle.RecordFailure(oidcFailureLedger, ip)
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
	}
	q := r.URL.Query()
	if e := q.Get("error"); e != "" {
		refuse("api: oidc callback carried an error", "error", oidcErrorCode(e))
		return
	}
	// Only the desktop flow's cookie can finish a login (the browser flow is refused at the start
	// leg, Task 12); it is compared before the pending row is spent, so a callback carrying another
	// cookie consumes nothing.
	state := q.Get("state")
	browserCookie, browserErr := r.Cookie("__Secure-dilla-desktop-oidc")
	if state == "" || browserErr != nil || subtle.ConstantTimeCompare([]byte(browserCookie.Value), []byte(state)) != 1 {
		refuse("api: oidc callback state does not match the cookie")
		return
	}
	pend, ok := o.Spend(state)
	if !ok || pend.DesktopRequest == "" {
		refuse("api: oidc callback has no pending login")
		return
	}
	issuer, subject, _, err := o.Exchange(ctx, q.Get("code"), pend.Verifier, pend.Nonce)
	if err != nil {
		// Never the error's text: it quotes the provider's answer.
		step, status, code := auth.ExchangeFailure(err)
		if code != "" {
			code = oidcErrorCode(code)
		}
		refuse("api: oidc exchange", "step", step, "status", status, "error", code)
		return
	}
	userID, err := d.Repo.GetOIDCIdentity(ctx, issuer, subject)
	switch {
	case errors.Is(err, store.ErrNotFound):
		// No account is mapped to this subject. Creating one here is not
		// something this route can do on its own: users.umk_pub, ssk_pub and
		// sig_umk_ssk are NOT NULL and are the account's own key material,
		// which only the client holds — a server that invented them would be
		// inventing the identity the whole protocol is keyed on. So the
		// refusal is E_FORBIDDEN either way, and auto_create changes only the
		// detail and what is logged: turning it on says the operator wants
		// these logins to become accounts, and the client-completed
		// registration leg that spends one does not exist yet. The key is
		// therefore reserved: deviation ID19 and ruling 40 record that, and
		// config.OIDC.AutoCreate says so where an operator reads it.
		if !d.Config.Auth.OIDC.AutoCreate {
			server.WriteError(w, server.Errorf(server.CodeForbidden,
				"this instance does not create accounts from the identity provider"))
			return
		}
		d.logf(r, "api: oidc login has no account and auto_create needs a client-completed registration",
			"err_code", "no_mapped_account")
		server.WriteError(w, server.Errorf(server.CodeForbidden,
			"register first: an account carries key material only the client can generate"))
		return
	case err != nil:
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.Throttle.Clear(userID)
	if clearErr := d.Repo.ClearLoginFailures(ctx, userID); clearErr != nil {
		d.logf(r, "api: ClearLoginFailures", "err", clearErr)
	}
	d.recordAttempt(r, store.UserRow{ID: userID}, true, addrKey, methodOIDC, true)
	// An OIDC login is exactly as strong as the identity provider made it, and
	// dillad cannot tell from an id_token whether a second factor was involved.
	// So the assertion owes a factor whenever the account holds one, exactly as
	// after a password: a login path that walked past the account's own second
	// factor would be a downgrade of that factor, not a property of the provider.
	needs, terr := d.loginNeeds(ctx, userID)
	if terr != nil {
		server.WriteError(w, d.storeError(r, terr))
		return
	}
	// Bound to its first factor, as a password login's is: a passkey that finishes the second step must be this
	// account's (desktop merge review I1).
	assertion := d.Assertions.IssueFirstFactor(userID, needs)
	if d.desktopAuth == nil || d.desktopAuth.CompleteOIDC(pend.DesktopRequest, assertion, needs) != nil {
		// The request expired or was taken: the assertion reaches no one, so it is spent here rather than left live
		// until AssertionTTL (review M3).
		d.Assertions.SpendNeeds(assertion)
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, "desktop browser request expired"))
		return
	}
	w.Header().Set("Location", "../../../desktop-auth/"+pend.DesktopRequest+"/?done=1")
	w.WriteHeader(http.StatusFound)
}

// Second factors (protocol/09 § Second factors): step-up, the factor list, removal and fresh
// backup codes.

// StepUpTTL is how long a step-up token lives.
const StepUpTTL = 300 * time.Second

// StepUps holds the short-lived step-up tokens POST /v1/auth/stepup and its passkey twin mint, and
// the routes that change how an account signs in, or a Bot's installation, spend. A token is bound
// to the session that minted it (by the session token's hash), is single use and lives StepUpTTL;
// like an assertion it lives only in memory, so a restart asks the person to confirm again.
type StepUps struct {
	clk clock.Clock
	ttl time.Duration

	mu    sync.Mutex
	items map[string]stepUp
}

type stepUp struct {
	userID   id.ID
	session  []byte // the minting session's token hash
	expires  time.Time
	signIn   [32]byte       // how the account signed in then (DeletionAccount.SignIn); a deletion's is in its proof
	deletion *DeletionProof // set: good for deleting the account and for nothing else
	first    bool           // made with the password: good for adding a first factor and for nothing else
}

// DeletionProof is what a confirmation for deleting the account proved, which can take two of them.
type DeletionProof struct {
	Half   StepUpProof
	Added  int64    // when the factor was added; nothing for the password
	SignIn [32]byte // how the account signed in then (DeletionAccount.SignIn)
}

// DeletionAccount is what the proofs for deleting an account are measured against.
type DeletionAccount struct {
	Created     int64
	HasPassword bool
	// SignIn is a digest of the password, the authenticator, the passkeys and the backup codes. A proof is worth nothing
	// once one of them has changed, on whatever device: whoever changes the password because somebody else is at the
	// computer is safe from what that person has already confirmed.
	SignIn [32]byte
}

// countsNow refuses a factor that was added too short a time before now with E_FACTOR_TOO_NEW and the time from which it
// counts.
func (a DeletionAccount) countsNow(added int64, now time.Time) error {
	// An account from the future is not young: the clock was wrong then or is wrong now, and that opens nothing.
	created := time.Unix(a.Created, 0)
	young := !now.Before(created) && now.Before(created.Add(DeletionFactorAge))
	if counts := time.Unix(added, 0).Add(DeletionFactorAge); !young && now.Before(counts) {
		return server.FactorTooNew(counts.Unix())
	}
	return nil
}

// DeletionFactorAge is how long a factor must have been on the account before it counts for deleting it. After the host
// has reset an account's factors, any session it still has sets up the first new one, and nothing is asked for it, not even
// the password. Without this wait, whoever sits at a signed-in device and knows the password would have both halves of the
// proof. On an account younger than this, every factor counts.
const DeletionFactorAge = 72 * time.Hour

// StepUpProof is which half of a sign-in a step-up proved.
type StepUpProof uint8

const (
	ProvedPassword StepUpProof = iota
	ProvedFactor               // a code, a backup code or a passkey
)

func NewStepUps(clk clock.Clock, ttl time.Duration) *StepUps {
	return &StepUps{clk: clk, ttl: ttl, items: map[string]stepUp{}}
}

// Issue mints a token for userID bound to the session whose token hashes to sessHash and to how the
// account signs in (DeletionAccount.SignIn), and returns it with its expiry in unix seconds.
func (s *StepUps) Issue(userID id.ID, sessHash []byte, signIn [32]byte) (string, int64) {
	return s.mint(stepUp{userID: userID, session: sessHash, signIn: signIn})
}

// IssueForDeletion mints a token that only SpendForDeletion takes: a confirmation of one act is never good for another.
func (s *StepUps) IssueForDeletion(userID id.ID, sessHash []byte, proof DeletionProof) (string, int64) {
	return s.mint(stepUp{userID: userID, session: sessHash, deletion: &proof})
}

// IssueForFirstFactor mints a token that only SpendForFirstFactor takes. The password alone made it, so it must never count
// as a proof of a factor.
func (s *StepUps) IssueForFirstFactor(userID id.ID, sessHash []byte, signIn [32]byte) (string, int64) {
	return s.mint(stepUp{userID: userID, session: sessHash, signIn: signIn, first: true})
}

// mint stores item under a new token, with its own copy of the session's hash and the expiry of now.
func (s *StepUps) mint(item stepUp) (string, int64) {
	raw := make([]byte, 32)
	if _, err := rand.Read(raw); err != nil {
		panic("api: crypto/rand failed: " + err.Error())
	}
	token := base64.RawURLEncoding.EncodeToString(raw)
	item.session = append([]byte(nil), item.session...)
	item.expires = s.clk.Now().Add(s.ttl)
	s.mu.Lock()
	defer s.mu.Unlock()
	now := s.clk.Now()
	for k, v := range s.items {
		if now.After(v.expires) {
			delete(s.items, k)
		}
	}
	s.items[token] = item
	return token, item.expires.Unix()
}

// Spend consumes a token presented by the session whose token hashes to sessHash. The session is
// compared in constant time. A token presented by another session is refused and NOT consumed: it
// stays good for the session that minted it, which a holder of the other session cannot be. A token
// for deleting the account or for a first factor is refused in the same way, and stays good for that. A token made while
// the account signed in otherwise than signIn is refused too: whoever removes a stolen passkey is
// safe from what the thief has already confirmed with it.
func (s *StepUps) Spend(token string, sessHash []byte, signIn [32]byte) (id.ID, bool) {
	return s.spend(token, sessHash, signIn, false)
}

// SpendForFirstFactor is Spend for a token of IssueForFirstFactor, and for no other.
func (s *StepUps) SpendForFirstFactor(token string, sessHash []byte, signIn [32]byte) (id.ID, bool) {
	return s.spend(token, sessHash, signIn, true)
}

func (s *StepUps) spend(token string, sessHash []byte, signIn [32]byte, first bool) (id.ID, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	item, ok := s.items[token]
	if !ok || item.deletion != nil || item.first != first || item.signIn != signIn || subtle.ConstantTimeCompare(item.session, sessHash) != 1 {
		return id.ID{}, false
	}
	delete(s.items, token)
	if s.clk.Now().After(item.expires) {
		return id.ID{}, false
	}
	return item.userID, true
}

// Valid is Spend's lookup without the spend: whether the session whose token hashes to sessHash
// holds token, unexpired. It answers a route that must refuse a bad token before costly work;
// Spend, after that work, stays the decision, so of two requests that both found the token valid
// only one spends it.
func (s *StepUps) Valid(token string, sessHash []byte, signIn [32]byte) (id.ID, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	item, ok := s.items[token]
	if !ok || item.deletion != nil || item.first || item.signIn != signIn || subtle.ConstantTimeCompare(item.session, sessHash) != 1 || s.clk.Now().After(item.expires) {
		return id.ID{}, false
	}
	return item.userID, true
}

// SpendForDeletion consumes tokens when they are deletion tokens of this user and session, unexpired, each given once,
// made while the account signed in as it does now, and together prove the second factor and, on an account with a
// password, the password too. Else it refuses with E_STEP_UP. When all of that holds and only the factor was added too
// short a time ago, the refusal is E_FACTOR_TOO_NEW, with the time from which it counts.
//
// A refusal consumes nothing, so that someone who has confirmed one half does not have to do it again. One lock covers
// the check and the spending, so of two deletions with the same tokens one goes through.
func (s *StepUps) SpendForDeletion(tokens []string, userID id.ID, sessHash []byte, account DeletionAccount) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	now := s.clk.Now()
	spent := map[string]bool{}
	var password, factor bool
	var added int64 // of the oldest factor
	for _, token := range tokens {
		item, ok := s.items[token]
		if !ok || spent[token] || item.deletion == nil || item.userID != userID || item.deletion.SignIn != account.SignIn ||
			subtle.ConstantTimeCompare(item.session, sessHash) != 1 || now.After(item.expires) {
			return stepUpRefusal()
		}
		spent[token] = true
		switch {
		case item.deletion.Half == ProvedPassword:
			password = true
		case !factor || item.deletion.Added < added:
			factor, added = true, item.deletion.Added
		}
	}
	if !factor || account.HasPassword && !password {
		return stepUpRefusal()
	}
	if err := account.countsNow(added, now); err != nil {
		return err
	}
	for token := range spent {
		delete(s.items, token)
	}
	return nil
}

// signIn is how an account signs in, as far as the proofs of a step-up depend on it.
type signIn struct {
	account  DeletionAccount
	totp     int64            // when the authenticator was confirmed
	codes    int64            // when the backup codes were made: they come as one set
	passkeys map[string]int64 // credential id to when it was added
}

// holdsFactor is the function of that name, from what was read.
func (s signIn) holdsFactor() bool { return s.totp != 0 || len(s.passkeys) > 0 }

// signIn reads it through repo, which is the transaction for a caller that holds the person's row.
func (d Deps) signIn(ctx context.Context, repo store.Repository, userID id.ID) (signIn, error) {
	s := signIn{passkeys: map[string]int64{}}
	user, err := repo.GetUser(ctx, userID)
	if err != nil {
		return signIn{}, err
	}
	phc, err := repo.GetPasswordCredential(ctx, userID)
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		return signIn{}, err
	}
	s.account.Created, s.account.HasPassword = user.Created, phc != ""
	parts := []any{phc}
	totp, err := repo.GetTOTP(ctx, userID)
	switch {
	case err == nil && totp.ConfirmedAt != nil:
		// Not its created: that is when the first secret was stored, confirmed or not, and a later one keeps it.
		s.totp = *totp.ConfirmedAt
		parts = append(parts, totp.Secret, s.totp)
	case err != nil && !errors.Is(err, store.ErrNotFound):
		return signIn{}, err
	default:
		parts = append(parts, nil, nil)
	}
	keys, err := repo.ListWebauthnCredentials(ctx, userID, d.rpID())
	if err != nil {
		return signIn{}, err
	}
	ids := make([][]byte, 0, len(keys))
	for _, k := range keys {
		s.passkeys[string(k.CredID)] = k.Created
		ids = append(ids, k.CredID)
	}
	slices.SortFunc(ids, bytes.Compare)
	codes, err := repo.ListRecoveryCodes(ctx, userID)
	if err != nil {
		return signIn{}, err
	}
	hashes := make([][]byte, 0, len(codes))
	for _, c := range codes { // used ones too, so that using a code changes nothing here
		s.codes = max(s.codes, c.Created)
		hashes = append(hashes, c.Hash)
	}
	encoded, err := cborx.Marshal(append(parts, ids, hashes))
	if err != nil {
		return signIn{}, err
	}
	s.account.SignIn = sha256.Sum256(encoded)
	return s, nil
}

// enrolmentTTL is how long the record of an enrolment's begin is kept: a passkey ceremony's
// lifetime (auth's ceremonyTTL), and the same for a TOTP enrolment.
const enrolmentTTL = 5 * time.Minute

// enrolments remembers, per enrolment in flight, the proof its begin carried, so the confirm or
// finish can re-check the step-up rule under the user lock. A TOTP enrolment is keyed by
// its user (a new enrol replaces it), a passkey registration by its ceremony id. Memory only: a
// missing record — after a restart, or past enrolmentTTL — counts as not stepped up.
type enrolments struct {
	clk clock.Clock
	ttl time.Duration

	mu    sync.Mutex
	items map[string]enrolment
}

type enrolment struct {
	userID  id.ID
	proof   *signInProof // nil: begun without a step-up
	secret  [32]byte     // SHA-256 of the TOTP secret the enroll wrote; zero for a passkey
	expires time.Time
}

// secretHash is what a TOTP enrolment record is bound to; nil (a passkey's) is the zero hash.
func secretHash(secret []byte) [32]byte {
	if secret == nil {
		return [32]byte{}
	}
	return sha256.Sum256(secret)
}

func newEnrolments(clk clock.Clock, ttl time.Duration) *enrolments {
	return &enrolments{clk: clk, ttl: ttl, items: map[string]enrolment{}}
}

func totpEnrolment(userID id.ID) string        { return "totp\x00" + userID.String() }
func passkeyEnrolment(ceremonyID id.ID) string { return "passkey\x00" + ceremonyID.String() }

func (e *enrolments) record(key string, userID id.ID, proof *signInProof, secret []byte) {
	e.mu.Lock()
	defer e.mu.Unlock()
	now := e.clk.Now()
	for k, v := range e.items {
		if now.After(v.expires) {
			delete(e.items, k)
		}
	}
	e.items[key] = enrolment{userID: userID, proof: proof, secret: secretHash(secret), expires: now.Add(e.ttl)}
}

// proof is the proof with which userID began the enrolment under key for this secret (nil for a
// passkey), or nil when there was none or the record has expired.
func (e *enrolments) proof(key string, userID id.ID, secret []byte) *signInProof {
	e.mu.Lock()
	defer e.mu.Unlock()
	item, ok := e.items[key]
	if !ok || item.userID != userID || item.secret != secretHash(secret) || e.clk.Now().After(item.expires) {
		return nil
	}
	return item.proof
}

// owner is the account a live enrolment record under key was begun by.
func (e *enrolments) owner(key string) (id.ID, bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	item, ok := e.items[key]
	if !ok || e.clk.Now().After(item.expires) {
		return id.ID{}, false
	}
	return item.userID, true
}

func (e *enrolments) drop(key string) {
	e.mu.Lock()
	defer e.mu.Unlock()
	delete(e.items, key)
}

// stepUpRequest is the body of the two enrolment begins and of POST /v1/auth/recovery/codes:
// [stepup(tstr|null)].
type stepUpRequest struct {
	_      struct{} `cbor:",toarray"`
	StepUp *string
}

func stepUpRefusal() error {
	return server.Errorf(server.CodeStepUp, "a valid step-up token is required")
}

// factorRefusal answers who confirms a change to how the account signs in with the password and nothing else. It is the
// same for a right and a wrong password.
func factorRefusal() error {
	return server.Errorf(server.CodeStepUpFactor, "this needs a passkey, a code or a backup code; the password is not enough")
}

// signInProof is a token that was spent: how the account signed in when it was made and when it was
// spent (DeletionAccount.SignIn). The write it is for looks again, under the user lock.
type signInProof [32]byte

// spendStepUp spends token for sess, or answers 403 E_STEP_UP.
func (d Deps) spendStepUp(ctx context.Context, sess auth.Session, token *string) (*signInProof, error) {
	now, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil {
		return nil, err
	}
	return d.spendStepUpAs(now, sess, token)
}

func (d Deps) spendStepUpAs(now signIn, sess auth.Session, token *string) (*signInProof, error) {
	if token == nil {
		return nil, stepUpRefusal()
	}
	if uid, ok := d.StepUps.Spend(*token, sess.TokenHash, now.account.SignIn); !ok || uid != sess.UserID {
		return nil, stepUpRefusal()
	}
	proof := signInProof(now.account.SignIn)
	return &proof, nil
}

// requireStepUp is the step-up rule: when the account holds a factor a
// valid token is spent (403 E_STEP_UP otherwise) and its proof returned; when it holds none the
// token is ignored and left unspent, and there is no proof.
func (d Deps) requireStepUp(ctx context.Context, sess auth.Session, token *string) (*signInProof, error) {
	now, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil || !now.holdsFactor() {
		return nil, err
	}
	return d.spendStepUpAs(now, sess, token)
}

// requireStepUpToAdd is requireStepUp for the begin of an enrolment. An account that holds no factor may give the password's
// proof (StepUpFirstFactor). It is taken and used up, and the write is then bound to it. It is not required yet: the desktops
// that are out cannot ask for the password there, and the person would be stuck. One that is given and not good is refused:
// whoever sent it believes that it counts. The desktops that are out send none while a factor is owed.
func (d Deps) requireStepUpToAdd(ctx context.Context, sess auth.Session, token *string) (*signInProof, error) {
	now, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil {
		return nil, err
	}
	if now.holdsFactor() {
		return d.spendStepUpAs(now, sess, token)
	}
	if token == nil {
		return nil, nil
	}
	if uid, ok := d.StepUps.SpendForFirstFactor(*token, sess.TokenHash, now.account.SignIn); !ok || uid != sess.UserID {
		return nil, stepUpRefusal()
	}
	proof := signInProof(now.account.SignIn)
	return &proof, nil
}

// checkStepUp is requireStepUp without the spend: when the account holds a factor the token must
// be one Spend would accept (403 E_STEP_UP otherwise, or missing when there is none at all); when
// it holds none the token is ignored. A route that checks before costly work still spends with
// requireStepUp after it.
func (d Deps) checkStepUp(ctx context.Context, sess auth.Session, token *string, missing error) error {
	now, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil || !now.holdsFactor() {
		return err
	}
	if token == nil {
		return missing
	}
	if uid, ok := d.StepUps.Valid(*token, sess.TokenHash, now.account.SignIn); !ok || uid != sess.UserID {
		return stepUpRefusal()
	}
	return nil
}

// recheckStepUp is the same rule inside the transaction that writes, under the user lock. With a
// proof, the account must still sign in as it did when that was made. Without one, a factor that
// appeared since the begin or the check refuses the write. Both are E_STEP_UP.
func (d Deps) recheckStepUp(ctx context.Context, tx store.Repository, userID id.ID, proof *signInProof) error {
	now, err := d.signIn(ctx, tx, userID)
	if err != nil {
		return err
	}
	if proof == nil && now.holdsFactor() || proof != nil && *proof != signInProof(now.account.SignIn) {
		return stepUpRefusal()
	}
	return nil
}

// settleFirstFactor is the tail of every factor write, inside its transaction: the account no
// longer owes a factor, and when it holds no unused backup code it gets a fresh set, which is
// returned; otherwise nothing is minted and the printed codes keep working.
func (d Deps) settleFirstFactor(ctx context.Context, tx store.Repository, userID id.ID, now int64) ([]string, error) {
	if err := tx.SetFactorOwed(ctx, userID, false); err != nil {
		return nil, err
	}
	left, err := tx.CountRecoveryCodes(ctx, userID)
	if err != nil || left > 0 {
		return nil, err
	}
	codes, hashes := auth.GenerateRecoveryCodes(d.Config.Auth.TOTP.RecoveryCodes)
	if err := tx.PutRecoveryCodes(ctx, userID, hashes, now); err != nil {
		return nil, err
	}
	return codes, nil
}

// signInChangesListed is how many changes GET /v1/auth/factors lists.
const signInChangesListed = 100

// noteSignInChange writes down a change to how the caller's account signs in, in the transaction that makes it and under
// the lock auth.HoldCaller takes there. It returns the change's id for tellSignInChange, after the commit.
//
// There is no exception for the first factor of an account. A session alone is enough to add it, without the password, so
// after a reset, or once a start has marked the account as owing, it is what the person most has to hear of; and nothing
// here can tell a new account from those for certain.
func noteSignInChange(ctx context.Context, tx store.Repository, sess auth.Session, kind store.SignInChange, name *string, credID []byte, now int64) (int64, error) {
	return tx.AddSignInChange(ctx, store.SignInChangeRow{UserID: sess.UserID, Kind: kind, Name: name, DeviceID: &sess.DeviceID, Passkey: store.PasskeyMark(credID), At: now})
}

// tellSignInChange nudges the account's other devices to read the list, once the change is committed.
func (d Deps) tellSignInChange(ctx context.Context, sess auth.Session, change int64) {
	if change != 0 { // 0: an enrolment nobody confirmed was removed, which is no change
		d.nudgeAccountChanged(ctx, sess.UserID, sess.DeviceID, accountChangedSignIn, uint64(change)) //nolint:gosec // G115: an id from 1 up
	}
}

// settleOwedHolder clears the owed mark of an account that holds a usable factor and reports
// whether it did. The check and the write are one transaction under the user lock, which the
// operator reset takes too before it deletes the factors and sets the mark: a reset is wholly
// before the check (no factor, nothing cleared) or waits for the commit (and then sets the mark
// again), so it never ends with an owed account cleared.
func (d Deps) settleOwedHolder(ctx context.Context, userID id.ID) (bool, error) {
	settled := false
	err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockUserForDeviceRegistration(ctx, userID); err != nil {
			return err
		}
		u, err := tx.GetUser(ctx, userID)
		if err != nil || !u.FactorOwed {
			settled = err == nil
			return err
		}
		holds, err := holdsFactor(ctx, tx, userID, d.rpID())
		if err != nil || !holds {
			return err
		}
		if err := tx.SetFactorOwed(ctx, userID, false); err != nil {
			return err
		}
		settled = true
		return nil
	})
	return settled, err
}

// stringsAny is a []string as the CBOR array the wire carries ([] for none, never null).
func stringsAny(in []string) []any {
	out := make([]any, 0, len(in))
	for _, s := range in {
		out = append(out, s)
	}
	return out
}

// The step-up methods of POST /v1/auth/stepup.
const (
	stepUpPassword uint64 = 0
	stepUpTOTP     uint64 = 1
	stepUpBackup   uint64 = 2
)

// The acts of a step-up, its last element, which older apps leave out.
const (
	actSignIn   uint64 = 0 // a change to how one signs in
	actDeletion uint64 = 1 // deleting the account
)

// checkAct refuses an act this server does not know. act is nil when an app sent null.
func checkAct(act *uint64) error {
	if act == nil || *act > actDeletion {
		return server.Errorf(server.CodeInvalidRequest, "act is 0 (a change to how one signs in) or 1 (deleting the account)")
	}
	return nil
}

// ProveDeletion spends the tokens that confirm deleting the account of sess, or refuses as SpendForDeletion does.
//
// still is for the deletion's transaction, which begins later (ops.DeleteAccountOptions.Check). It refuses when the
// session has ended, the account is disabled, or the account no longer signs in as it did when the proofs were taken.
//
// One thing can go unseen: a plain sign-out of this device (Sessions.DeleteDeviceSessions) holds neither the person's row
// nor the device's, so it can commit between this look and the deletion's commit. That is accepted: this
// very request carries the password and the factor, proved for this deletion a few minutes ago at most. A revocation of the device is always seen.
func (d Deps) ProveDeletion(ctx context.Context, sess auth.Session, tokens []string) (still func(context.Context, store.Repository) error, err error) {
	proved, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil {
		return nil, err
	}
	if err := d.StepUps.SpendForDeletion(tokens, sess.UserID, sess.TokenHash, proved.account); err != nil {
		return nil, err
	}
	return func(ctx context.Context, tx store.Repository) error {
		if err := auth.HoldCaller(ctx, tx, sess, d.Clock.Now().Unix()); err != nil {
			return err
		}
		now, err := d.signIn(ctx, tx, sess.UserID)
		if err != nil {
			return err
		}
		if now.account.SignIn != proved.account.SignIn {
			return stepUpRefusal()
		}
		return nil
	}, nil
}

// signInFor reads how the account signs in, for a step-up. The routes call it before they check the secret, so that a change
// between the two makes the proof worthless and not the other way round.
//
// For a deletion it refuses who cannot delete the account at all, an owner or a Bot: a backup code works once and is not
// used up for a sure no. The caller learns nothing by it. It has the account's session, which shows the communities, and
// DeleteMe answers the same without a proof.
func (d Deps) signInFor(ctx context.Context, act uint64, userID id.ID) (signIn, error) {
	if act == actDeletion {
		if err := ops.MayDeleteAccount(ctx, d.Repo, userID); err != nil {
			return signIn{}, err
		}
	}
	return d.signIn(ctx, d.Repo, userID)
}

// issueStepUp answers a step-up that succeeded with a token for the act and nothing else. added is when the factor that
// proved it was added.
func (d Deps) issueStepUp(w http.ResponseWriter, r *http.Request, sess auth.Session, act uint64, half StepUpProof, added int64, before signIn) {
	var token string
	var expires int64
	if act == actDeletion {
		if half == ProvedFactor && added == 0 {
			added = d.Clock.Now().Unix() // it was added after signInFor looked
		}
		token, expires = d.StepUps.IssueForDeletion(sess.UserID, sess.TokenHash, DeletionProof{Half: half, Added: added, SignIn: before.account.SignIn})
	} else {
		token, expires = d.StepUps.Issue(sess.UserID, sess.TokenHash, before.account.SignIn)
	}
	d.write(w, r, http.StatusCreated, []any{token, uint64(expires)}) //nolint:gosec // G115: a unix time after 1970
}

// stepUpLedger is the failure ledger step-ups of userID are charged to. It is NOT the account's
// own (loginLedger's user id): a thief failing step-ups behind a stolen session must not lock the
// owner's password login.
//
// It is keyed by the account AND the client address (web3.6 review M2): the owner stepping up
// from elsewhere clears only the owner's own count, never a thief's.
func stepUpLedger(userID id.ID, addrKey string) id.ID {
	return loginLedger(store.UserRow{}, false, "\x00stepup"+userID.String()+"\x00"+addrKey)
}

// stepUpAccountLedger is the account-wide step-up ledger: every step-up guess at the account,
// from any address, is counted on it, so guesses spread over many addresses are capped per
// account. A success never clears it (it ages out over the observation window), so the owner's
// success cannot reset a thief's count either. The price: a thief can hold the owner's step-ups
// locked, for at most lockout_ceiling; the owner's login ledger is never touched.
func stepUpAccountLedger(userID id.ID) id.ID {
	return loginLedger(store.UserRow{}, false, "\x00stepup-acct"+userID.String())
}

// stepUpTry is one guess at a step-up secret in flight: counted on both step-up ledgers before
// the secret is checked (auth.Throttle.Begin), so concurrent guesses count against each other.
type stepUpTry struct {
	attempt *auth.Attempt
	address id.ID // the account+address ledger, the one a success clears
}

// stepUpGate is the standing refusal before a step-up secret is looked at: the address's failure
// budget, PEEKED as PasswordLogin peeks it, then the account-wide and the account+address step-up
// ledgers, checked and counted in one step.
func (d Deps) stepUpGate(r *http.Request, userID id.ID) (stepUpTry, error) {
	addrKey := server.RateKey(server.RealIP(r, d.Config.Server.TrustedProxyCIDRs))
	if ok, wait := d.Throttle.Peek(classLoginFailed, addrKey); !ok {
		return stepUpTry{}, server.RateLimitedAfter(wait)
	}
	address := stepUpLedger(userID, addrKey)
	attempt, locked := d.Throttle.Begin(stepUpAccountLedger(userID), address)
	if locked > 0 {
		return stepUpTry{}, server.RateLimitedAfter(locked)
	}
	return stepUpTry{attempt: attempt, address: address}, nil
}

// fail keeps the guess counted and charges the address; it reports the lockout the guess earned.
func (s stepUpTry) fail(d Deps, r *http.Request) time.Duration {
	return s.attempt.Fail(server.RealIP(r, d.Config.Server.TrustedProxyCIDRs))
}

// pass refunds the guess and clears the account+address ledger; the account-wide one ages out.
func (s stepUpTry) pass() { s.attempt.Pass(s.address) }

// cancel refunds a guess that was never decided (a store failure).
func (s stepUpTry) cancel() { s.attempt.Pass() }

// stepUpFailure charges a failed step-up and answers 403 E_STEP_UP, or 429 E_RATE_LIMITED once a
// step-up ledger is past its free attempts.
func (d Deps) stepUpFailure(r *http.Request, try stepUpTry) error {
	if locked := try.fail(d, r); locked > 0 {
		return server.RateLimitedAfter(locked)
	}
	return stepUpRefusal()
}

// StepUp is POST /v1/auth/stepup: [method(uint), secret(tstr), act(uint)?] → 201 [stepup(tstr), expires(uint)].
// Method 0 is the password, 1 a TOTP code (its counter consumed, as at /totp/verify), 2 a backup
// code (spent). The password confirms one half of a deletion (act 1) and nothing else: for a change
// to how one signs in it is 403 E_STEP_UP_FACTOR, before it is looked at. A wrong secret is 403
// E_STEP_UP; past the step-up ledger's free attempts every attempt, right or wrong, is 429 until the
// lockout runs out.
func (d Deps) StepUp(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.Config == nil || d.Throttle == nil || d.Hasher == nil || d.StepUps == nil {
		d.logf(r, "api: the step-up route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the step-up route is not wired"))
		return
	}
	var req struct {
		Method uint64
		Secret string
	}
	act := new(actSignIn)
	if _, err := decodeWithOptional(w, r, "[method, secret] or [method, secret, act]", &req.Method, &req.Secret, &act); err != nil {
		server.WriteError(w, err)
		return
	}
	if req.Method > stepUpBackup {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "method is 0, 1 or 2"))
		return
	}
	if err := checkAct(act); err != nil {
		server.WriteError(w, err)
		return
	}
	// Whoever sits at a signed-in device and knows the password would add a factor of their own with it. The refusal comes
	// before the guess is counted or a hash computed, so it tells nothing about the password and locks nobody out.
	if req.Method == stepUpPassword && *act == actSignIn {
		server.WriteError(w, factorRefusal())
		return
	}
	try, err := d.stepUpGate(r, sess.UserID)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	before, err := d.signInFor(ctx, *act, sess.UserID)
	if err != nil {
		try.cancel()
		server.WriteError(w, d.deletionError(r, err))
		return
	}
	var good bool
	if req.Method == stepUpBackup && *act == actDeletion {
		good, err = d.spendCodeForDeletion(ctx, sess.UserID, req.Secret)
	} else {
		good, err = d.checkStepUpSecret(ctx, sess.UserID, req.Method, req.Secret)
	}
	if err != nil {
		try.cancel() // a right code of a set that is too new is no wrong guess either
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if !good {
		server.WriteError(w, d.stepUpFailure(r, try))
		return
	}
	try.pass()
	switch req.Method {
	case stepUpPassword:
		d.issueStepUp(w, r, sess, *act, ProvedPassword, 0, before)
	case stepUpTOTP:
		d.issueStepUp(w, r, sess, *act, ProvedFactor, before.totp, before)
	default:
		d.issueStepUp(w, r, sess, *act, ProvedFactor, before.codes, before)
	}
}

// firstFactorProof is the bucket of StepUpFirstFactor, by account: one password a second. A right password is no guess and
// no ledger counts it, but it costs a hash, and somebody who sends it without end must not take the slots (Hasher) that
// other people sign in with. A person types slower than that. It is fixed: no operator needs another number.
var firstFactorProof = server.Class{Name: "first_factor_proof", PerSecond: 1, Burst: 1}

// StepUpFirstFactor is POST /v1/auth/stepup/first: [password(tstr)] or [password, new(tstr)] → 201 [stepup(tstr),
// expires(uint)]. The token begins the enrolment of an account's first factor (requireStepUpToAdd) and opens nothing else.
//
// new goes with a password that the host made, and only with that: such a password alone is 409 E_NEW_PASSWORD, and with new
// it is replaced here. So somebody who is signed in, owes a factor and forgot the password needs no sign-out.
//
// It is a route of its own because StepUp is answered on the gateway's socket, which an account that owes a factor does not
// get. An account that holds a factor gets no token, whatever the password, before a guess is counted or a hash computed. A
// wrong password counts as a guess at a step-up.
func (d Deps) StepUpFirstFactor(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.Config == nil || d.Throttle == nil || d.Hasher == nil || d.StepUps == nil || d.Limiter == nil {
		d.logf(r, "api: the step-up route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the step-up route is not wired"))
		return
	}
	var password, next string
	replace, err := decodeWithOptional(w, r, "[password] or [password, new]", &password, &next)
	if err == nil && replace {
		err = newPasswordFits(next)
	}
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	before, err := d.signIn(ctx, d.Repo, sess.UserID)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if before.holdsFactor() {
		server.WriteError(w, factorRefusal())
		return
	}
	if !before.account.HasPassword {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "this account has no password"))
		return
	}
	if ok, wait := d.Limiter.Allow(firstFactorProof, sess.UserID.String()); !ok {
		server.WriteError(w, server.RateLimitedAfter(wait))
		return
	}
	try, err := d.stepUpGate(r, sess.UserID)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	stored, good, err := d.checkPassword(ctx, sess.UserID, password)
	if err != nil {
		try.cancel()
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if !good {
		server.WriteError(w, d.stepUpFailure(r, try))
		return
	}
	try.pass()
	signIn := before.account.SignIn
	switch reset := stored.ResetExpires != nil; {
	case reset && !replace:
		server.WriteError(w, server.Errorf(server.CodeNewPassword, "choose a new password with it"))
		return
	case !reset && replace:
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "a new password goes with a one-time password only"))
		return
	case reset:
		if signIn, err = d.replaceReset(ctx, sess, stored, next); err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
	}
	token, expires := d.StepUps.IssueForFirstFactor(sess.UserID, sess.TokenHash, signIn)
	d.write(w, r, http.StatusCreated, []any{token, uint64(expires)}) //nolint:gosec // G115: a unix time after 1970
}

// replaceReset writes the password that the caller chose in the place of the host's, and answers how the account signs in
// from then on. Like the proof that hangs on it, it is refused for an account that holds a factor by then.
func (d Deps) replaceReset(ctx context.Context, sess auth.Session, stored store.PasswordRow, password string) ([32]byte, error) {
	phc, err := d.hashOver(ctx, password, stored)
	if err != nil {
		return [32]byte{}, err
	}
	now := d.Clock.Now().Unix()
	var change int64
	var after signIn
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := samePassword(ctx, tx, sess.UserID, stored, now); err != nil {
			if refusal := (*server.Error)(nil); errors.As(err, &refusal) {
				return stepUpRefusal()
			}
			return err
		}
		if err := tx.ChangePasswordCredential(ctx, sess.UserID, phc, now); err != nil {
			return err
		}
		if change, err = noteSignInChange(ctx, tx, sess, store.SignInPasswordChanged, nil, nil, now); err != nil {
			return err
		}
		if after, err = d.signIn(ctx, tx, sess.UserID); err == nil && after.holdsFactor() {
			return factorRefusal()
		}
		return err
	}); err != nil {
		return [32]byte{}, err
	}
	d.tellSignInChange(ctx, sess, change)
	return after.account.SignIn, nil
}

// spendCodeForDeletion spends a backup code, or answers E_FACTOR_TOO_NEW and leaves it unspent when the set is too new to
// confirm a deletion: a code works once, and this one would have bought nothing. The transaction spends it first and is
// rolled back, so that only somebody who has a right code hears how old the set is. False is a wrong or a used code.
func (d Deps) spendCodeForDeletion(ctx context.Context, userID id.ID, code string) (bool, error) {
	now, good := d.Clock.Now(), false
	err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		good = false
		err := tx.ConsumeRecoveryCode(ctx, userID, auth.RecoveryCodeHash(code), now.Unix())
		if errors.Is(err, store.ErrNotFound) {
			return nil
		}
		if err != nil {
			return err
		}
		s, err := d.signIn(ctx, tx, userID)
		if err != nil {
			return err
		}
		good = true
		return s.account.countsNow(s.codes, now)
	})
	return good && err == nil, err
}

// checkPassword reports whether secret is the account's password now, and what is stored.
func (d Deps) checkPassword(ctx context.Context, userID id.ID, secret string) (store.PasswordRow, bool, error) {
	row, err := d.Repo.GetPassword(ctx, userID)
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		return store.PasswordRow{}, false, err
	}
	// An account without a password still costs a (dummy) hash, as at login.
	ok, _, err := d.Hasher.Verify(ctx, secret, row.PHC)
	if err != nil {
		return store.PasswordRow{}, false, err
	}
	return row, ok && row.PHC != "" && !row.Expired(d.Clock.Now().Unix()), nil
}

// checkStepUpSecret reports whether secret proves the account by method. A store failure is an
// error; a wrong, absent or already-spent secret is false.
func (d Deps) checkStepUpSecret(ctx context.Context, userID id.ID, method uint64, secret string) (bool, error) {
	miss := func(err error) (bool, error) {
		if errors.Is(err, store.ErrNotFound) || errors.Is(err, store.ErrConflict) {
			return false, nil
		}
		return false, err
	}
	switch method {
	case stepUpPassword:
		// A password that the host made proves nothing here: whoever ran the command knows it too.
		row, ok, err := d.checkPassword(ctx, userID, secret)
		return ok && row.ResetExpires == nil, err
	case stepUpTOTP:
		row, err := d.Repo.GetTOTP(ctx, userID)
		if err != nil {
			return miss(err)
		}
		if row.ConfirmedAt == nil {
			return false, nil
		}
		counter, ok := auth.ValidateTOTP(secret, string(row.Secret), rowParams(row, d.totpParams()), d.Clock.Now(), row.LastCounter)
		if !ok {
			return false, nil
		}
		if err := d.Repo.ConsumeTOTPCounter(ctx, userID, counter); err != nil {
			return miss(err)
		}
		return true, nil
	default:
		if err := d.Repo.ConsumeRecoveryCode(ctx, userID, auth.RecoveryCodeHash(secret), d.Clock.Now().Unix()); err != nil {
			return miss(err)
		}
		return true, nil
	}
}

// BeginPasskeyStepUp is POST /v1/auth/stepup/passkey/begin: [] → [ceremony_id, options], over this
// account's credentials only, user verification required. An account without a passkey is 400.
func (d Deps) BeginPasskeyStepUp(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	var req struct {
		_ struct{} `cbor:",toarray"`
	}
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ceremonyID, options, err := p.BeginStepUp(r.Context(), sess.UserID)
	if errors.Is(err, auth.ErrNoPasskey) {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "this account holds no passkey"))
		return
	}
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.write(w, r, http.StatusOK, []any{ceremonyID, string(options)})
}

// FinishPasskeyStepUp is POST /v1/auth/stepup/passkey/finish: [ceremony_id, response, act(uint)?] → 201
// [stepup, expires]. A ceremony that is not this account's step-up (a discoverable login's, or
// another account's) and an assertion that does not verify are 403 E_STEP_UP, charged to the
// step-up ledger like a wrong secret.
func (d Deps) FinishPasskeyStepUp(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	p, err := d.passkeys()
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if d.Config == nil || d.Throttle == nil || d.StepUps == nil {
		d.logf(r, "api: the passkey step-up route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the passkey step-up route is not wired"))
		return
	}
	var req ceremonyRequest
	act := new(actSignIn)
	if _, err := decodeWithOptional(w, r, "[ceremony_id, response] or [ceremony_id, response, act]", &req.CeremonyID, &req.Response, &act); err != nil {
		server.WriteError(w, err)
		return
	}
	if err := checkAct(act); err != nil {
		server.WriteError(w, err)
		return
	}
	try, err := d.stepUpGate(r, sess.UserID)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	before, err := d.signInFor(r.Context(), *act, sess.UserID)
	if err != nil {
		try.cancel()
		server.WriteError(w, d.deletionError(r, err))
		return
	}
	passkey, err := p.FinishStepUp(r.Context(), req.CeremonyID, []byte(req.Response), sess.UserID)
	if err != nil {
		d.logf(r, "api: finish passkey step-up", "err", err)
		server.WriteError(w, d.stepUpFailure(r, try))
		return
	}
	try.pass()
	d.issueStepUp(w, r, sess, *act, ProvedFactor, before.passkeys[string(passkey)], before)
}

// Factors is GET /v1/auth/factors → [owed(uint), totp(uint|null), passkeys([[cred_id(bstr),
// name(tstr), created(uint), last_used(uint|null)]]), backup_codes_left(uint), password(uint),
// password_changed(uint|null)]. password_changed (Task 11) is when the password was last changed,
// null when unknown or there is none; an older client reads the first five elements.
// totp is the confirmed_at of a CONFIRMED secret, else null; passkeys are this rp_id's, by created.
//
// An account marked as owing a factor that holds a usable one is settled here (web3.6 review I2):
// owed means no usable factor is held, and the mark can outlive that (an rp_id changed and put
// back, before the restart whose reconcile clears it), leaving a forced set-up that cannot finish.
func (d Deps) Factors(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	ctx := r.Context()
	u, err := d.Repo.GetUser(ctx, sess.UserID)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if u.FactorOwed {
		settled, err := d.settleOwedHolder(ctx, sess.UserID)
		if err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
		u.FactorOwed = !settled
	}
	var totp any
	switch row, err := d.Repo.GetTOTP(ctx, sess.UserID); {
	case err == nil && row.ConfirmedAt != nil:
		totp = uint64(*row.ConfirmedAt) //nolint:gosec // G115: a unix time after 1970
	case err != nil && !errors.Is(err, store.ErrNotFound):
		server.WriteError(w, d.storeError(r, err))
		return
	}
	creds, err := d.Repo.ListWebauthnCredentials(ctx, sess.UserID, d.rpID())
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	passkeys := make([]any, 0, len(creds))
	for _, c := range creds {
		var lastUsed any
		if c.LastUsed != nil {
			lastUsed = uint64(*c.LastUsed) //nolint:gosec // G115: a unix time after 1970
		}
		passkeys = append(passkeys, []any{c.CredID, c.Name, uint64(c.Created), lastUsed}) //nolint:gosec // G115: a unix time after 1970
	}
	left, err := d.Repo.CountRecoveryCodes(ctx, sess.UserID)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	password := uint64(0)
	var changed any
	switch _, err := d.Repo.GetPasswordCredential(ctx, sess.UserID); {
	case err == nil:
		password = 1
		at, err := d.Repo.GetPasswordChangedAt(ctx, sess.UserID)
		if err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
		if at != nil {
			changed = uint64(*at) //nolint:gosec // G115: a unix time after 1970
		}
	case !errors.Is(err, store.ErrNotFound):
		server.WriteError(w, d.storeError(r, err))
		return
	}
	owed := uint64(0)
	if u.FactorOwed {
		owed = 1
	}
	rows, err := d.Repo.ListSignInChanges(ctx, sess.UserID, signInChangesListed)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	changes := make([]any, 0, len(rows))
	for _, c := range rows {
		var name, device, passkey any
		if c.Name != nil {
			name = *c.Name
		}
		if c.DeviceID != nil {
			device = *c.DeviceID
		}
		if c.Passkey != nil {
			passkey = c.Passkey
		}
		changes = append(changes, []any{uint64(c.ID), uint64(c.Kind), name, device, uint64(c.At), passkey}) //nolint:gosec // G115: an id from 1 up, a unix time after 1970
	}
	d.write(w, r, http.StatusOK, []any{owed, totp, passkeys, uint64(left), password, changed, changes}) //nolint:gosec // G115: a count
}

// The kinds of POST /v1/auth/factors/remove.
const (
	factorTOTP    uint64 = 0
	factorPasskey uint64 = 1
)

// RemoveFactor is POST /v1/auth/factors/remove: [stepup(tstr), kind(uint), cred_id(bstr|null)] →
// 204. The token is spent first (403 E_STEP_UP). Then, in one transaction under the user lock:
// the delete (a passkey the caller does not hold, or no TOTP, is 404 E_NOT_FOUND), the recount,
// and on zero factors a rollback with 409 E_INVALID_REQUEST. Two devices removing the last two
// factors at once serialize on the lock, and the second finds nothing left to stand on. Backup
// codes are not a factor and stay.
func (d Deps) RemoveFactor(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.StepUps == nil {
		d.logf(r, "api: the factor removal route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the factor removal route is not wired"))
		return
	}
	var req struct {
		_      struct{} `cbor:",toarray"`
		StepUp string
		Kind   uint64
		CredID []byte
	}
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	switch {
	case req.Kind == factorPasskey && len(req.CredID) == 0:
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "a passkey removal names its cred_id"))
		return
	case req.Kind > factorPasskey:
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "kind is 0 (totp) or 1 (passkey)"))
		return
	}
	ctx := r.Context()
	proof, err := d.spendStepUp(ctx, sess, &req.StepUp)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	var change int64
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		now := d.Clock.Now().Unix()
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		kind, name, credID, was := store.SignInTOTPRemoved, (*string)(nil), []byte(nil), true
		if req.Kind == factorTOTP {
			row, err := tx.GetTOTP(ctx, sess.UserID)
			if err != nil {
				return err
			}
			was = row.ConfirmedAt != nil // an enrolment nobody confirmed was never a way to sign in
			if err := tx.DeleteTOTP(ctx, sess.UserID); err != nil {
				return err
			}
		} else {
			kind, credID = store.SignInPasskeyRemoved, req.CredID
			switch row, err := tx.GetWebauthnCredential(ctx, req.CredID); {
			case err == nil:
				name = &row.Name
			case !errors.Is(err, store.ErrNotFound): // the delete below answers for one nobody holds
				return err
			}
			n, err := tx.DeleteWebauthnCredential(ctx, sess.UserID, req.CredID)
			if err != nil {
				return err
			}
			if n == 0 {
				return server.Errorf(server.CodeNotFound, "no such passkey")
			}
		}
		holds, err := holdsFactor(ctx, tx, sess.UserID, d.rpID())
		if err != nil {
			return err
		}
		if !holds {
			return server.WithStatus(http.StatusConflict,
				server.Errorf(server.CodeInvalidRequest, "this is the account's last second factor"))
		}
		if !was {
			return nil
		}
		change, err = noteSignInChange(ctx, tx, sess, kind, name, credID, now)
		return err
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.tellSignInChange(ctx, sess, change)
	d.noContent(w, r)
}

// RecoveryCodes is POST /v1/auth/recovery/codes: [stepup(tstr)] → [backup_codes([tstr])]. The
// token is spent first (403 E_STEP_UP); the fresh set replaces every earlier code, under the user
// lock.
func (d Deps) RecoveryCodes(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	if d.Config == nil || d.StepUps == nil {
		d.logf(r, "api: the backup codes route is not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the backup codes route is not wired"))
		return
	}
	var req stepUpRequest
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	proof, err := d.spendStepUp(ctx, sess, req.StepUp)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	codes, hashes := auth.GenerateRecoveryCodes(d.Config.Auth.TOTP.RecoveryCodes)
	var change int64
	if err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		now := d.Clock.Now().Unix()
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := d.recheckStepUp(ctx, tx, sess.UserID, proof); err != nil {
			return err
		}
		if err := tx.PutRecoveryCodes(ctx, sess.UserID, hashes, now); err != nil {
			return err
		}
		var err error
		change, err = noteSignInChange(ctx, tx, sess, store.SignInNewCodes, nil, nil, now)
		return err
	}); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	d.tellSignInChange(ctx, sess, change)
	d.write(w, r, http.StatusOK, []any{stringsAny(codes)})
}
