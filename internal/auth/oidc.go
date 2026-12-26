package auth

import (
	"bytes"
	"context"
	"crypto/rsa"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"sync"
	"time"

	"github.com/coreos/go-oidc/v3/oidc"
	"github.com/go-jose/go-jose/v4"
	"golang.org/x/oauth2"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
)

// OIDC is the optional host-login path. Discovery is LAZY: oidc.NewProvider
// fetches the issuer's well-known document, and doing that at start-up means a
// down IdP keeps dillad from serving anything at all — including the endpoints
// that would let an operator turn OIDC off.
type OIDC struct {
	cfg    config.OIDC
	secret string
	clk    clock.Clock

	discMu   sync.Mutex
	provider *oidc.Provider        // nil until a discovery SUCCEEDS; a failure is never cached
	verifier *oidc.IDTokenVerifier // built with provider, over the one JWKS cache it keeps

	mu      sync.Mutex
	pending map[string]pendingLogin
}

// Pending is the half of a login the start leg keeps and the callback leg
// spends: the nonce the id_token must carry, and the PKCE verifier the token
// endpoint must be given. The `state` is not a field because state IS the key
// these are filed under, and the browser carries it in the state cookie.
type Pending struct{ Nonce, Verifier, DesktopRequest string }

type pendingLogin struct {
	p       Pending
	expires time.Time
}

// Stash files one in-flight login under its state. The map lives here rather
// than in internal/api because api.Deps is copied by value per route and is
// declared to gain exactly one field for OIDC; a per-process map behind a
// pointer is the only place both routes can reach the same rows.
func (o *OIDC) Stash(state string, p Pending, ttl time.Duration) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.pending == nil {
		o.pending = map[string]pendingLogin{}
	}
	o.sweepLocked()
	o.pending[state] = pendingLogin{p: p, expires: o.clk.Now().Add(ttl)}
}

// Spend removes and returns the login filed under state. It deletes BEFORE it
// checks the expiry, exactly as an enrolment assertion does, so a replay of an
// expired login cannot be told from a replay of a live one and neither can be
// retried — and so the callback handler can delete the row before it spends the
// authorization code.
func (o *OIDC) Spend(state string) (Pending, bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	row, ok := o.pending[state]
	if !ok {
		return Pending{}, false
	}
	delete(o.pending, state)
	if o.clk.Now().After(row.expires) {
		return Pending{}, false
	}
	return row.p, true
}

// PendingLenForTest reports how many in-flight logins are filed. It exists for
// the same reason Passkeys.CredentialsForTest does: the table is unexported
// state, and "the row was DELETED, not merely refused" and "the sweep dropped
// the abandoned login" are the two properties a test cannot otherwise see —
// both Spend paths answer false either way.
func (o *OIDC) PendingLenForTest() int {
	o.mu.Lock()
	defer o.mu.Unlock()
	return len(o.pending)
}

func (o *OIDC) sweepLocked() {
	now := o.clk.Now()
	for k, v := range o.pending {
		if now.After(v.expires) {
			delete(o.pending, k)
		}
	}
}

func NewOIDC(c config.OIDC, clientSecret string, clk clock.Clock) *OIDC {
	return &OIDC{cfg: c, secret: clientSecret, clk: clk}
}

// discoveryTimeout bounds one discovery attempt, and every JWKS fetch the provider makes later.
const discoveryTimeout = 30 * time.Second

// discover fetches the issuer's discovery document once it can, and keeps only a SUCCESS: a
// sync.Once cached the first answer for the life of the process, so one IdP outage, or one login
// whose request was cancelled mid-discovery, disabled OIDC until a restart. The provider keeps the
// context it was built with for its later JWKS fetches, so it is built on one that no request's
// cancellation reaches, with a client timeout in place of the request's deadline.
//
// The id_token verifier is built here too, once, so its JWKS cache lives as long as the provider.
// Its key set fetches through minRSAKeyTransport, which drops RSA keys below minRSAModulusBits.
func (o *OIDC) discover(ctx context.Context) (*oidc.Provider, *oidc.IDTokenVerifier, error) {
	o.discMu.Lock()
	defer o.discMu.Unlock()
	if o.provider != nil {
		return o.provider, o.verifier, nil
	}
	if err := ctx.Err(); err != nil {
		return nil, nil, fmt.Errorf("auth: oidc discovery for %s: %w", o.cfg.Issuer, err)
	}
	detached := context.WithoutCancel(ctx)
	base := oidc.ClientContext(detached, &http.Client{Timeout: discoveryTimeout})
	p, err := oidc.NewProvider(base, o.cfg.Issuer)
	if err != nil {
		return nil, nil, fmt.Errorf("auth: oidc discovery for %s: %w", o.cfg.Issuer, err)
	}
	keys := oidc.ClientContext(detached, &http.Client{
		Timeout: discoveryTimeout, Transport: minRSAKeyTransport{base: http.DefaultTransport},
	})
	o.provider = p
	o.verifier = p.VerifierContext(keys, &oidc.Config{ClientID: o.cfg.ClientID})
	return p, o.verifier, nil
}

// minRSAModulusBits is the smallest RSA key dilla verifies an id_token with. Go's own floor is
// 1024 bits (the rsa1024min godebug) and go-jose bounds only the top (4096); every major identity
// provider signs with 2048 bits or more.
const minRSAModulusBits = 2048

// maxKeySetBytes caps the JWKS body minRSAKeyTransport reads. A real key set is a few kilobytes;
// a larger body is refused, not truncated.
const maxKeySetBytes = 1 << 20

// minRSAKeyTransport carries the key set's JWKS fetches and drops every RSA key smaller than
// minRSAModulusBits from the set before go-oidc reads it. That is the same fate go-oidc gives a key
// it cannot parse: the key is not in the set, so a token naming it fails signature verification and
// no other key is tried in its place. Each key is parsed by go-jose, the parser go-oidc itself uses,
// so the size checked is the size of the key that would have been used.
//
// It fails closed. The set is decoded exactly as go-oidc decodes it (see jwkSet), and go-oidc is
// handed a freshly built document holding only the filtered keys, never the bytes the issuer sent:
// forwarding those let a member spelled "Keys", which encoding/json also reads as the key set, carry
// a weak key past a filter that looked up "keys" alone. A body that does not decode, or is larger
// than maxKeySetBytes, is an error. A non-200 answer passes through for go-oidc to refuse, as it
// does without this transport.
//
// It is the only path an RSA key enters by: go-oidc verifies only with keys from the JWKS, never
// with a jwk embedded in the token header, which go-jose parses but nothing uses.
type minRSAKeyTransport struct{ base http.RoundTripper }

func (t minRSAKeyTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	resp, err := t.base.RoundTrip(req)
	if err != nil || resp.StatusCode != http.StatusOK {
		return resp, err
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxKeySetBytes+1))
	_ = resp.Body.Close()
	if err != nil {
		return nil, fmt.Errorf("auth: oidc key set: read: %w", err)
	}
	if len(body) > maxKeySetBytes {
		return nil, fmt.Errorf("auth: oidc key set: larger than %d bytes", maxKeySetBytes)
	}
	kept, err := dropSmallRSAKeys(body)
	if err != nil {
		return nil, fmt.Errorf("auth: oidc key set: %w", err)
	}
	resp.Body = io.NopCloser(bytes.NewReader(kept))
	resp.ContentLength = int64(len(kept))
	resp.Header.Del("Content-Length")
	return resp, nil
}

// jwkSet is the shape go-oidc decodes a JWKS into (jwkJSON.UnmarshalJSON in its jwks.go): a struct
// whose one field is tagged "keys". encoding/json matches that name case-insensitively, and when a
// document carries several case variants ("keys", "Keys", ...) the member read last wins. Decoding
// through the same struct with the same package is what makes the keys filtered here the keys
// go-oidc would have used, whichever member that is.
type jwkSet struct {
	Keys []json.RawMessage `json:"keys"`
}

// dropSmallRSAKeys decodes a JWKS as go-oidc does and builds a new document, {"keys":[...]} and
// nothing else, without the RSA keys below minRSAModulusBits. A key go-jose cannot parse is kept
// as it came, for go-oidc to skip or refuse exactly as it would have.
func dropSmallRSAKeys(body []byte) ([]byte, error) {
	var set jwkSet
	if err := json.Unmarshal(body, &set); err != nil {
		return nil, fmt.Errorf("decode: %w", err)
	}
	kept := make([]json.RawMessage, 0, len(set.Keys))
	for _, raw := range set.Keys {
		var jwk jose.JSONWebKey
		if err := json.Unmarshal(raw, &jwk); err == nil {
			var bits int
			switch k := jwk.Key.(type) {
			case *rsa.PublicKey:
				bits = k.N.BitLen()
			case *rsa.PrivateKey:
				bits = k.N.BitLen()
			}
			if bits != 0 && bits < minRSAModulusBits {
				continue
			}
		}
		kept = append(kept, raw)
	}
	out, err := json.Marshal(jwkSet{Keys: kept})
	if err != nil {
		return nil, fmt.Errorf("encode: %w", err)
	}
	return out, nil
}

func (o *OIDC) oauthConfig(p *oidc.Provider) oauth2.Config {
	return oauth2.Config{
		ClientID: o.cfg.ClientID, ClientSecret: o.secret, RedirectURL: o.cfg.RedirectURL,
		Endpoint: p.Endpoint(), Scopes: o.cfg.Scopes,
	}
}

// NewVerifierAndState mints the three one-time values a login needs.
func NewVerifierAndState() (string, string, string) {
	return oauth2.GenerateVerifier(), oauth2.GenerateVerifier(), oauth2.GenerateVerifier()
}

// AuthURL builds the authorization URL with PKCE S256 and the nonce.
func (o *OIDC) AuthURL(ctx context.Context, state, nonce, verifier string) (string, error) {
	p, _, err := o.discover(ctx)
	if err != nil {
		return "", err
	}
	cfg := o.oauthConfig(p)
	return cfg.AuthCodeURL(state, oauth2.S256ChallengeOption(verifier), oidc.Nonce(nonce)), nil
}

// AuthURLOffline builds the same URL from the configured authorization endpoint
// without discovery, for tests and for an operator-supplied endpoint override.
func (o *OIDC) AuthURLOffline(state, nonce, verifier string) (string, error) {
	if o.cfg.Issuer == "" {
		return "", errors.New("auth: oidc issuer is empty")
	}
	cfg := oauth2.Config{
		ClientID: o.cfg.ClientID, ClientSecret: o.secret, RedirectURL: o.cfg.RedirectURL,
		Endpoint: oauth2.Endpoint{AuthURL: o.cfg.Issuer + "/authorize", TokenURL: o.cfg.Issuer + "/token"},
		Scopes:   o.cfg.Scopes,
	}
	return cfg.AuthCodeURL(state, oauth2.S256ChallengeOption(verifier), oidc.Nonce(nonce)), nil
}

// Exchange spends the code and the verifier and verifies the id_token. Three
// checks are the caller's, not the library's: state (done by the handler),
// nonce (below) and the single use of the verifier (the handler deletes the
// state row before calling this).
func (o *OIDC) Exchange(ctx context.Context, code, verifier, nonce string) (string, string, string, error) {
	p, idVerifier, err := o.discover(ctx)
	if err != nil {
		return "", "", "", &exchangeError{"discovery", err}
	}
	cfg := o.oauthConfig(p)
	tok, err := cfg.Exchange(ctx, code, oauth2.VerifierOption(verifier))
	if err != nil {
		return "", "", "", &exchangeError{"token", fmt.Errorf("auth: oidc exchange: %w", err)}
	}
	raw, ok := tok.Extra("id_token").(string)
	if !ok || raw == "" {
		return "", "", "", &exchangeError{"no_id_token", errors.New("auth: oidc response carried no id_token")}
	}
	idToken, err := idVerifier.Verify(ctx, raw)
	if err != nil {
		return "", "", "", &exchangeError{"verify", fmt.Errorf("auth: verify id_token: %w", err)}
	}
	if idToken.Nonce != nonce {
		return "", "", "", &exchangeError{"nonce", errors.New("auth: id_token nonce mismatch")}
	}
	var claims struct {
		Email string `json:"email"`
	}
	if err := idToken.Claims(&claims); err != nil {
		return "", "", "", &exchangeError{"claims", fmt.Errorf("auth: id_token claims: %w", err)}
	}
	return idToken.Issuer, idToken.Subject, claims.Email, nil
}

// StateCookie builds the retired browser flow's state cookie. dillad no longer
// sets it: the callback only clears it (MaxAge -1), so a browser still holding
// one from before the browser client was dropped loses it.
//
// The prefix is __Secure-, not __Host-. RFC 6265bis §4.1.3.2 requires a
// __Host--prefixed cookie to have Path=/ and no Domain, and a browser REJECTS
// the Set-Cookie outright otherwise — so __Host- together with the narrow path
// below would be a cookie no client ever stores, and every OIDC login would
// fail at the callback with no state to compare. __Secure- keeps the part that
// matters here (the cookie is only ever sent over HTTPS) and leaves the path
// free, and the value is single-use and server-verified regardless.
// Deviation ID10.
func StateCookie(name, value string, maxAge int) *http.Cookie {
	return &http.Cookie{
		Name: name, Value: value, Path: "/v1/auth/oidc/callback",
		MaxAge: maxAge, Secure: true, HttpOnly: true, SameSite: http.SameSiteLaxMode,
	}
}

// DesktopOIDCStateCookie is the one cookie dillad sets, and it exists only
// between the desktop OIDC start leg and the callback. It uses the browser's
// default path so an instance hosted under a reverse-proxy prefix keeps the
// proof on its own OIDC directory. The callback compares it with the state and
// finishes only a pending desktop ceremony.
func DesktopOIDCStateCookie(value string, maxAge int) *http.Cookie {
	return &http.Cookie{Name: "__Secure-dilla-desktop-oidc", Value: value, MaxAge: maxAge, Secure: true, HttpOnly: true, SameSite: http.SameSiteLaxMode}
}

// exchangeError is a failed Exchange with the step it failed at, a fixed word.
type exchangeError struct {
	step string
	err  error
}

func (e *exchangeError) Error() string { return e.err.Error() }
func (e *exchangeError) Unwrap() error { return e.err }

// ExchangeFailure is what a log may say of an error of Exchange, whose text quotes the provider's answer: the step that
// failed, and for a refusal of the token endpoint its status and its error code. That code is the provider's own text:
// the caller checks it against the codes it knows.
func ExchangeFailure(err error) (step string, status int, code string) {
	step = "unknown"
	var failed *exchangeError
	if errors.As(err, &failed) {
		step = failed.step
	}
	var refused *oauth2.RetrieveError
	if errors.As(err, &refused) {
		code = refused.ErrorCode
		if refused.Response != nil {
			status = refused.Response.StatusCode
		}
	}
	return step, status, code
}
