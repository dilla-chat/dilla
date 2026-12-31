package api_test

import (
	"context"
	"errors"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"sync"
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

// actDeletion is the third element of a step-up made for deleting the account.
const actDeletion uint64 = 1

// stepUpBody posts a step-up body as it is.
func stepUpBody(t *testing.T, h http.Handler, token string, elements ...any) *httptest.ResponseRecorder {
	t.Helper()
	body, err := cborx.Marshal(elements)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	return postCBORAuth(h, "/v1/auth/stepup", body, token)
}

func passkeyStepUp(t *testing.T, h http.Handler, token string, device *virtualAuthenticator, act ...any) *httptest.ResponseRecorder {
	t.Helper()
	ceremony, options := stepUpCeremony(t, h, token)
	body, err := cborx.Marshal(append([]any{ceremony, device.login(t, options)}, act...))
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	return postCBORAuth(h, "/v1/auth/stepup/passkey/finish", body, token)
}

// sessionHash is what a step-up of the session that token opens is bound to.
func sessionHash(t *testing.T, d api.Deps, token string) []byte {
	t.Helper()
	sess, err := d.Sessions.Resolve(t.Context(), token)
	if err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	return sess.TokenHash
}

// prove asks what the route of the deletion asks: do these tokens confirm it, in this session?
func prove(t *testing.T, d api.Deps, token string, tokens ...string) error {
	t.Helper()
	sess, err := d.Sessions.Resolve(t.Context(), token)
	if err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	_, err = d.ProveDeletion(t.Context(), sess, tokens)
	return err
}

// isCode reports whether err is the refusal with that code.
func isCode(err error, code server.Code) bool {
	var e *server.Error
	return errors.As(err, &e) && e.Code == code
}

func refusedStepUp(t *testing.T, what string, res *httptest.ResponseRecorder) {
	t.Helper()
	if res.Code != http.StatusForbidden || errorCode(t, res) != "E_STEP_UP" {
		t.Errorf("%s with a step-up for the deletion = %d (%x), want 403 E_STEP_UP", what, res.Code, res.Body.Bytes())
	}
}

// TestADeletionStepUpOpensNoOtherRoute: someone who is asked to confirm one act must not find that the confirmation was
// used for another. The token is refused at each route and is still good for the deletion afterwards. The control is an
// ordinary token at the same routes, in the older tests of each.
func TestADeletionStepUpOpensNoOtherRoute(t *testing.T) {
	h, deps := newPasskeyAPI(t)
	u, _, token := seedAPISession(t, deps)
	pw := seedPassword(t, deps, u, "correct horse battery staple")
	device := newVirtualAuthenticator(t, deps.Domain, true) // no authenticator: totp/enroll refuses a second one first
	credID := enrolPasskey(t, h, token, device)
	password := stepUpToken(t, stepUpBody(t, h, token, stepUpPassword, pw, actDeletion))
	factor := stepUpToken(t, passkeyStepUp(t, h, token, device, actDeletion))

	for _, tok := range []string{password, factor} {
		refusedStepUp(t, "factors/remove", removeFactor(h, token, tok, 1, credID))
		refusedStepUp(t, "recovery/codes", newCodes(h, token, tok))
		body, _ := cborx.Marshal([]any{tok})
		refusedStepUp(t, "totp/enroll", postCBORAuth(h, "/v1/auth/totp/enroll", body, token))
		refusedStepUp(t, "passkey/register/begin", postCBORAuth(h, "/v1/auth/passkey/register/begin", body, token))
	}
	if err := prove(t, deps, token, password, factor); err != nil {
		t.Errorf("the refused tokens no longer prove the deletion: %v", err)
	}
}

// The same for a first password on an account with a passkey only (Valid, before the hash).
func TestADeletionStepUpSetsNoFirstPassword(t *testing.T) {
	h, deps := newPasskeyAPI(t)
	_, _, token := seedAPISession(t, deps)
	device := newVirtualAuthenticator(t, deps.Domain, true)
	enrolPasskey(t, h, token, device)
	set := func(tok string) *httptest.ResponseRecorder {
		body, _ := cborx.Marshal([]any{nil, "correct horse battery staple", tok})
		return postCBORAuth(h, "/v1/auth/password", body, token)
	}
	refusedStepUp(t, "a first password", set(stepUpToken(t, passkeyStepUp(t, h, token, device, actDeletion))))
	if res := set(stepUpToken(t, passkeyStepUp(t, h, token, device))); res.Code != http.StatusNoContent {
		t.Fatalf("the control = %d (%x), want 204", res.Code, res.Body.Bytes())
	}
}

func TestADeletionStepUpInstallsNoBot(t *testing.T) {
	h, deps := newTestAPIWired(t, func(d *api.Deps) { d.StepUps = api.NewStepUps(d.Clock, time.Minute) })
	owner, _, token := seedAPISession(t, deps)
	community, hash := seedBotCommunity(t, deps, owner.ID), sessionHash(t, deps, token)
	body, _ := cborx.Marshal([]any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}})
	if res := postCBORAuth(h, "/v1/sessions/negotiate", body, token); res.Code != http.StatusOK {
		t.Fatalf("negotiate = %d (%x)", res.Code, res.Body.Bytes())
	}
	install := func(tok string) *httptest.ResponseRecorder {
		body, _ := cborx.Marshal([]any{id.New(), nil, uint64(16), tok})
		return putCBORAuth(h, "/v1/communities/"+community.String()+"/bot", body, token)
	}
	deletion, _ := deps.StepUps.IssueForDeletion(owner.ID, hash, api.DeletionProof{Half: api.ProvedFactor})
	refusedStepUp(t, "the Bot's installation", install(deletion))
	outdated := issueStepUp(t, deps, owner.ID, hash)
	seedPassword(t, deps, owner, "correct horse battery staple") // the account signs in otherwise now
	refusedStepUp(t, "the Bot's installation with a token from before a change", install(outdated))
	ordinary := issueStepUp(t, deps, owner.ID, hash)
	if res := install(ordinary); res.Code != http.StatusCreated {
		t.Fatalf("the control = %d (%x), want 201", res.Code, res.Body.Bytes())
	}
}

// TestABotIsNotInstalledWhileTheSignInChanges: the owner's change is written but not committed when the installation looks.
// It waits for that, and then the proof is from before the change.
func TestABotIsNotInstalledWhileTheSignInChanges(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d := newTestAPIFullWithRepo(t, repo, nil, func(d *api.Deps) { d.StepUps = api.NewStepUps(d.Clock, time.Minute) })
			owner, _, token := seedAPISession(t, d)
			community := seedBotCommunity(t, d, owner.ID)
			body := botInstallation(t, h, d, owner.ID, token)

			written, changed := make(chan struct{}), make(chan error, 1)
			go func() {
				changed <- repo.Tx(context.Background(), func(tx store.Repository) error {
					err := tx.LockUser(context.Background(), owner.ID) // auth.HoldCaller
					if err == nil {
						err = tx.PutRecoveryCodes(context.Background(), owner.ID, [][]byte{make([]byte, 32)}, d.Clock.Now().Unix())
					}
					close(written)
					time.Sleep(300 * time.Millisecond)
					return err
				})
			}()
			<-written
			res := putCBORAuth(h, "/v1/communities/"+community.String()+"/bot", body, token)
			if err := <-changed; err != nil {
				t.Fatalf("the change: %v", err)
			}
			refusedStepUp(t, "the Bot's installation", res)
		})
	}
}

// TestADeletionAndABotsInstallationDoNotDeadlock: both hold the person and then the server. The other way round, each could
// wait for the other.
func TestADeletionAndABotsInstallationDoNotDeadlock(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			h, d := newTestAPIFullWithRepo(t, repo, nil, func(d *api.Deps) { d.StepUps = api.NewStepUps(d.Clock, time.Minute) })
			installed := 0
			for range 40 {
				owner, _, token := seedAPISession(t, d)
				community := seedBotCommunity(t, d, owner.ID)
				body := botInstallation(t, h, d, owner.ID, token)
				start, deleted := make(chan struct{}), make(chan error, 1)
				go func() {
					<-start
					time.Sleep(rand.N(4 * time.Millisecond)) // in the middle of the installation, some of the time
					_, err := ops.DeleteAccount(context.Background(), repo, owner.ID, d.Clock.Now().Unix(), ops.DeleteAccountOptions{LeaveOwned: true})
					deleted <- err
				}()
				close(start)
				res := putCBORAuth(h, "/v1/communities/"+community.String()+"/bot", body, token)
				if err := <-deleted; err != nil {
					t.Fatalf("DeleteAccount: %v", err)
				}
				if res.Code >= http.StatusInternalServerError {
					t.Fatalf("the installation = %d (%x)", res.Code, res.Body.Bytes())
				}
				if res.Code == http.StatusCreated {
					installed++
				}
			}
			t.Logf("%d of 40 were installed before the deletion", installed)
		})
	}
}

// botInstallation is the request that installs a Bot, with its proof, once the session has said which wire it speaks.
func botInstallation(t *testing.T, h http.Handler, d api.Deps, owner id.ID, token string) []byte {
	t.Helper()
	return botInstallationWith(t, h, token, issueStepUp(t, d, owner, sessionHash(t, d, token)))
}

func botInstallationWith(t *testing.T, h http.Handler, token, proof string) []byte {
	t.Helper()
	body, _ := cborx.Marshal([]any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}})
	if res := postCBORAuth(h, "/v1/sessions/negotiate", body, token); res.Code != http.StatusOK {
		t.Fatalf("negotiate = %d (%x)", res.Code, res.Body.Bytes())
	}
	body, err := cborx.Marshal([]any{id.New(), nil, uint64(16), proof})
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	return body
}

// TestTheDeletionProofFromTheRoutes: each way to confirm, as the two routes mint it.
func TestTheDeletionProofFromTheRoutes(t *testing.T) {
	h, deps := newPasskeyAPI(t)
	u, _, token := seedAPISession(t, deps)
	pw := seedPassword(t, deps, u, "correct horse battery staple")
	secret, codes := enrolTOTP(t, h, deps, token)
	device := newVirtualAuthenticator(t, deps.Domain, true)
	enrolPasskeyWith(t, h, token, device, codeStepUp(t, h, deps, token))
	advance(t, deps, time.Minute)
	code, err := totp.GenerateCode(secret, deps.Clock.Now())
	if err != nil {
		t.Fatalf("GenerateCode: %v", err)
	}
	password := func() string { return stepUpToken(t, stepUpBody(t, h, token, stepUpPassword, pw, actDeletion)) }
	for name, factor := range map[string]func() string{
		"a code":        func() string { return stepUpToken(t, stepUpBody(t, h, token, stepUpTOTP, code, actDeletion)) },
		"a backup code": func() string { return stepUpToken(t, stepUpBody(t, h, token, stepUpBackup, codes[0], actDeletion)) },
		"a passkey":     func() string { return stepUpToken(t, passkeyStepUp(t, h, token, device, actDeletion)) },
	} {
		tok := factor()
		if prove(t, deps, token, tok) == nil {
			t.Errorf("%s alone proves the deletion of an account with a password", name)
		}
		if err := prove(t, deps, token, password(), tok); err != nil {
			t.Errorf("the password and %s do not prove the deletion: %v", name, err)
		}
	}
	if prove(t, deps, token, password()) == nil {
		t.Error("the password alone proves the deletion")
	}
}

type deletionProof struct {
	s       *api.StepUps
	clk     *clock.Fake
	user    id.ID
	session []byte
}

func newDeletionProof() deletionProof {
	clk := clock.NewFake(time.Date(2026, 12, 26, 12, 0, 0, 0, time.UTC))
	return deletionProof{api.NewStepUps(clk, api.StepUpTTL), clk, id.New(), []byte("the session's token hash")}
}

func (p deletionProof) token(half api.StepUpProof) string {
	tok, _ := p.s.IssueForDeletion(p.user, p.session, api.DeletionProof{Half: half})
	return tok
}

// spend spends tokens for an account that signs in now as it did when they were made, and whose factors are old enough.
func (p deletionProof) spend(tokens []string, hasPassword bool) error {
	return p.s.SpendForDeletion(tokens, p.user, p.session, api.DeletionAccount{HasPassword: hasPassword})
}

func TestTheDeletionProof(t *testing.T) {
	const password, factor = api.ProvedPassword, api.ProvedFactor
	for name, c := range map[string]struct {
		tokens      func(p deletionProof) []string
		hasPassword bool
		want        bool
	}{
		"password and factor":                 {func(p deletionProof) []string { return []string{p.token(password), p.token(factor)} }, true, true},
		"factor and password":                 {func(p deletionProof) []string { return []string{p.token(factor), p.token(password)} }, true, true},
		"factor, no password on the account":  {func(p deletionProof) []string { return []string{p.token(factor)} }, false, true},
		"nothing":                             {func(deletionProof) []string { return nil }, false, false},
		"a token nobody minted":               {func(deletionProof) []string { return []string{"x"} }, false, false},
		"password alone":                      {func(p deletionProof) []string { return []string{p.token(password)} }, true, false},
		"password alone, none on the account": {func(p deletionProof) []string { return []string{p.token(password)} }, false, false},
		"factor alone, with a password":       {func(p deletionProof) []string { return []string{p.token(factor)} }, true, false},
		"two factors":                         {func(p deletionProof) []string { return []string{p.token(factor), p.token(factor)} }, true, false},
		"two passwords":                       {func(p deletionProof) []string { return []string{p.token(password), p.token(password)} }, true, false},
		"the same token twice": {func(p deletionProof) []string {
			tok := p.token(factor)
			return []string{tok, tok}
		}, true, false},
		"the same factor twice, no password on the account": {func(p deletionProof) []string {
			tok := p.token(factor)
			return []string{tok, tok}
		}, false, false},
		"an ordinary token among them": {func(p deletionProof) []string {
			tok, _ := p.s.Issue(p.user, p.session, [32]byte{})
			return []string{p.token(password), p.token(factor), tok}
		}, true, false},
		"an ordinary token for the factor": {func(p deletionProof) []string {
			tok, _ := p.s.Issue(p.user, p.session, [32]byte{})
			return []string{p.token(password), tok}
		}, true, false},
		"another session's": {func(p deletionProof) []string {
			tok, _ := p.s.IssueForDeletion(p.user, []byte("another session's hash"), api.DeletionProof{Half: factor})
			return []string{p.token(password), tok}
		}, true, false},
		"another account's": {func(p deletionProof) []string {
			tok, _ := p.s.IssueForDeletion(id.New(), p.session, api.DeletionProof{Half: factor})
			return []string{p.token(password), tok}
		}, true, false},
		"one of the two expired": {func(p deletionProof) []string {
			old := p.token(password)
			p.clk.Advance(api.StepUpTTL - time.Second)
			late := p.token(factor)
			p.clk.Advance(2 * time.Second)
			return []string{old, late}
		}, true, false},
	} {
		t.Run(name, func(t *testing.T) {
			p := newDeletionProof()
			if err := p.spend(c.tokens(p), c.hasPassword); (err == nil) != c.want || err != nil && !isCode(err, server.CodeStepUp) {
				t.Errorf("the proof answers %v, want proved = %v or E_STEP_UP", err, c.want)
			}
		})
	}
}

// TestSpendAndValidRefuseADeletionToken: Valid answers a route before its costly work, so it must say no as Spend does.
func TestSpendAndValidRefuseADeletionToken(t *testing.T) {
	p := newDeletionProof()
	tok := p.token(api.ProvedFactor)
	if _, ok := p.s.Valid(tok, p.session, [32]byte{}); ok {
		t.Error("Valid takes a token for the deletion")
	}
	if _, ok := p.s.Spend(tok, p.session, [32]byte{}); ok {
		t.Error("Spend takes a token for the deletion")
	}
	if p.spend([]string{tok}, false) != nil {
		t.Error("the refusals spent the token")
	}
}

// TestAFailedDeletionProofSpendsNothing: who forgot one half confirms that half and not both again.
func TestAFailedDeletionProofSpendsNothing(t *testing.T) {
	p := newDeletionProof()
	password, ordinary := p.token(api.ProvedPassword), func() string { tok, _ := p.s.Issue(p.user, p.session, [32]byte{}); return tok }()
	for _, tokens := range [][]string{{password}, {password, password}, {password, ordinary}} {
		if p.spend(tokens, true) == nil {
			t.Fatalf("%d tokens without a factor proved the deletion", len(tokens))
		}
	}
	if p.spend([]string{password, p.token(api.ProvedFactor)}, true) != nil {
		t.Error("the password's token was spent by a proof that failed")
	}
	if _, ok := p.s.Spend(ordinary, p.session, [32]byte{}); !ok {
		t.Error("the ordinary token was spent by a proof that failed")
	}
}

func TestADeletionProofIsSpentOnce(t *testing.T) {
	p := newDeletionProof()
	tokens := []string{p.token(api.ProvedPassword), p.token(api.ProvedFactor)}
	var proved atomic.Int64
	var wg sync.WaitGroup
	start := make(chan struct{})
	for range 16 {
		wg.Go(func() {
			<-start
			if p.spend(tokens, true) == nil {
				proved.Add(1)
			}
		})
	}
	close(start)
	wg.Wait()
	if n := proved.Load(); n != 1 {
		t.Errorf("one proof was good for %d deletions, want 1", n)
	}
}

// TestAStepUpWithoutAnActIsAsBefore: the act left out, which is what every app sends today, and act 0 are the same. The
// password, which gives no token for either, is in TestThePasswordGivesNoTokenForAChange.
func TestAStepUpWithoutAnActIsAsBefore(t *testing.T) {
	for name, act := range map[string][]any{"left out": nil, "zero": {uint64(0)}} {
		t.Run(name, func(t *testing.T) {
			h, deps := newPasskeyAPI(t)
			u, _, token := seedAPISession(t, deps)
			seedPassword(t, deps, u, "correct horse battery staple")
			secret, _ := enrolTOTP(t, h, deps, token)
			device := newVirtualAuthenticator(t, deps.Domain, true)
			enrolPasskeyWith(t, h, token, device, codeStepUp(t, h, deps, token))
			byCode := func() string {
				t.Helper()
				advance(t, deps, 30*time.Second)
				code, err := totp.GenerateCode(secret, deps.Clock.Now())
				if err != nil {
					t.Fatalf("GenerateCode: %v", err)
				}
				return stepUpToken(t, stepUpBody(t, h, token, append([]any{stepUpTOTP, code}, act...)...))
			}

			fromPasskey := stepUpToken(t, passkeyStepUp(t, h, token, device, act...))
			if prove(t, deps, token, byCode(), fromPasskey) == nil {
				t.Fatal("two ordinary step-ups prove a deletion")
			}
			if res := newCodes(h, token, fromPasskey); res.Code != http.StatusOK {
				t.Errorf("new backup codes with the passkey's token = %d (%x), want 200", res.Code, res.Body.Bytes())
			}
			if res := removeFactor(h, token, byCode(), 0, nil); res.Code != http.StatusNoContent {
				t.Errorf("removing a factor with the code's token = %d (%x), want 204", res.Code, res.Body.Bytes())
			}
		})
	}
}

// TestAnUnknownActIsRefusedBeforeTheGuess: a later app's act costs its person nothing on this server.
func TestAnUnknownActIsRefusedBeforeTheGuess(t *testing.T) {
	h, deps := newPasskeyAPI(t)
	u, _, token := seedAPISession(t, deps)
	seedPassword(t, deps, u, "correct horse battery staple")
	_, codes := enrolTOTP(t, h, deps, token)
	device := newVirtualAuthenticator(t, deps.Domain, true)
	enrolPasskeyWith(t, h, token, device, codeStepUp(t, h, deps, token))

	ceremony, options := stepUpCeremony(t, h, token)
	response := device.login(t, options)
	finish := func(elements ...any) *httptest.ResponseRecorder {
		body, _ := cborx.Marshal(append([]any{ceremony, response}, elements...))
		return postCBORAuth(h, "/v1/auth/stepup/passkey/finish", body, token)
	}
	for range 10 { // more often than the ledgers let a wrong guess through
		for _, act := range []any{uint64(2), nil, "1", int64(-1)} {
			for what, res := range map[string]*httptest.ResponseRecorder{
				"a backup code":  stepUpBody(t, h, token, stepUpBackup, codes[0], act),
				"a wrong secret": stepUpBody(t, h, token, stepUpPassword, "wrong", act),
				"a passkey":      finish(act),
			} {
				if res.Code != http.StatusBadRequest || errorCode(t, res) != "E_INVALID_REQUEST" {
					t.Fatalf("%s with act %#v = %d (%x), want 400 E_INVALID_REQUEST", what, act, res.Code, res.Body.Bytes())
				}
			}
		}
	}
	for _, length := range [][]any{{stepUpBackup}, {stepUpBackup, codes[0], actDeletion, uint64(0)}} {
		if res := stepUpBody(t, h, token, length...); res.Code != http.StatusBadRequest {
			t.Errorf("a body of %d elements = %d, want 400", len(length), res.Code)
		}
	}
	if n, err := deps.Repo.CountRecoveryCodes(t.Context(), u.ID); err != nil || n != int64(len(codes)) {
		t.Errorf("%d backup codes are left (%v), want all %d", n, err, len(codes))
	}
	// Nothing was counted, and the ceremony is still there.
	stepUpToken(t, finish(actDeletion))
	stepUpToken(t, stepUpBody(t, h, token, stepUpBackup, codes[0], actDeletion))
}
