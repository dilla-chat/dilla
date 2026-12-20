package auth_test

import (
	"context"
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/go-jose/go-jose/v4"
	"github.com/pressly/goose/v3"
	"golang.org/x/oauth2"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

// newAuthRepo returns a repository over a migrated temporary database. It is
// the same shape newPasskeys builds its store half from, without the ceremony
// runner: the OIDC mapping test needs nothing but the two identity queries.
func newAuthRepo(t *testing.T) store.Repository {
	t.Helper()
	path := filepath.Join(t.TempDir(), "oidc.db")
	write, err := sqlite.OpenWrite(path)
	if err != nil {
		t.Fatalf("OpenWrite: %v", err)
	}
	p, err := goose.NewProvider(goose.DialectSQLite3, write, sqlitemigrations.FS)
	if err != nil {
		t.Fatalf("provider: %v", err)
	}
	if _, err := p.Up(context.Background()); err != nil {
		t.Fatalf("up: %v", err)
	}
	read, err := sqlite.OpenRead(path)
	if err != nil {
		t.Fatalf("OpenRead: %v", err)
	}
	repo := sqlite.New(write, read)
	t.Cleanup(func() { repo.Close() })
	return repo
}

// rsaKeys caches one generated key per size for the whole test binary: RSA key
// generation is slow, and no test depends on a key being fresh.
var rsaKeys struct {
	sync.Mutex
	bySize map[int]*rsa.PrivateKey
}

func testRSAKey(t *testing.T, bits int) *rsa.PrivateKey {
	t.Helper()
	rsaKeys.Lock()
	defer rsaKeys.Unlock()
	if k, ok := rsaKeys.bySize[bits]; ok {
		return k
	}
	k, err := rsa.GenerateKey(rand.Reader, bits)
	if err != nil {
		t.Fatalf("generate %d-bit key: %v", bits, err)
	}
	if k.N.BitLen() != bits {
		t.Fatalf("generated a %d-bit modulus, want %d", k.N.BitLen(), bits)
	}
	if rsaKeys.bySize == nil {
		rsaKeys.bySize = map[int]*rsa.PrivateKey{}
	}
	rsaKeys.bySize[bits] = k
	return k
}

// testECKey is a fresh P-256 key; EC generation is fast enough not to cache.
func testECKey(t *testing.T) *ecdsa.PrivateKey {
	t.Helper()
	k, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate P-256 key: %v", err)
	}
	return k
}

// fakeIDP serves a discovery document, a JWKS and a token endpoint, so the whole
// flow is exercised without a network. The token endpoint switches on the `code`
// form value, so one server serves the good case and the three refusals.
func fakeIDP(t *testing.T) *httptest.Server {
	t.Helper()
	srv, _ := fakeIDPCounted(t)
	return srv
}

// idpHits counts what the provider was actually asked for. Laziness cannot be
// asserted by timing: an issuer that refuses the connection returns instantly,
// so an EAGER constructor also finishes inside any deadline a test can set.
// Counting the discovery request is the only assertion that tells the two
// apart.
type idpHits struct{ discovery, token atomic.Int64 }

// fakeIDPCounted is fakeIDP with those counters.
func fakeIDPCounted(t *testing.T) (*httptest.Server, *idpHits) {
	t.Helper()
	return fakeIDPServing(t, nil)
}

// defaultJWKS is the set fakeIDP serves: every key it holds except the EC one,
// under the lower-case "keys" member.
func defaultJWKS(set map[string]string) string {
	return `{"keys":[` + strings.Join([]string{set["test"], set["oversized"], set["rsa1024"], set["rsa2047"]}, ",") + `]}`
}

// fakeIDPServing is fakeIDPCounted with the JWKS body built by jwks from the
// fake IdP's keys, each one marshalled as a JWK and filed under its kid:
// "test" (RSA 2048, the ordinary key), "oversized" (RSA 4097, beyond go-jose's
// bound), "rsa1024", "rsa2047" and "ec" (P-256). A nil jwks serves defaultJWKS.
func fakeIDPServing(t *testing.T, jwks func(set map[string]string) string) (*httptest.Server, *idpHits) {
	t.Helper()
	return fakeIDPServingStatus(t, jwks, http.StatusOK)
}

// fakeIDPServingStatus is fakeIDPServing answering the JWKS request with the
// given status code, the body as built by jwks.
func fakeIDPServingStatus(t *testing.T, jwks func(set map[string]string) string, jwksStatus int) (*httptest.Server, *idpHits) {
	t.Helper()
	if jwks == nil {
		jwks = defaultJWKS
	}
	hits := &idpHits{}
	key := testRSAKey(t, 2048)
	ecKey := testECKey(t)
	mux := http.NewServeMux()
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)

	signWith := func(t *testing.T, key *rsa.PrivateKey, kid, issuer, audience, nonce string) string {
		t.Helper()
		signer, err := jose.NewSigner(
			jose.SigningKey{Algorithm: jose.RS256, Key: key},
			(&jose.SignerOptions{}).WithType("JWT").WithHeader("kid", kid),
		)
		if err != nil {
			t.Fatalf("new signer: %v", err)
		}
		now := time.Now()
		claims := map[string]any{
			"iss": issuer, "aud": audience, "sub": "sub-123", "email": "jonas@example",
			"nonce": nonce, "iat": now.Unix(), "exp": now.Add(time.Hour).Unix(),
		}
		body, err := json.Marshal(claims)
		if err != nil {
			t.Fatalf("marshal claims: %v", err)
		}
		signed, err := signer.Sign(body)
		if err != nil {
			t.Fatalf("sign: %v", err)
		}
		raw, err := signed.CompactSerialize()
		if err != nil {
			t.Fatalf("serialize: %v", err)
		}
		return raw
	}
	sign := func(t *testing.T, issuer, audience, nonce string) string {
		t.Helper()
		return signWith(t, key, "test", issuer, audience, nonce)
	}
	// RSA keys below dilla's 2048-bit floor. Go's own floor is 1024 bits, so
	// without dilla's check both would verify a token.
	weak := map[string]*rsa.PrivateKey{"rsa1024": testRSAKey(t, 1024), "rsa2047": testRSAKey(t, 2047)}

	mux.HandleFunc("GET /.well-known/openid-configuration", func(w http.ResponseWriter, r *http.Request) {
		hits.discovery.Add(1)
		w.Header().Set("Content-Type", "application/json")
		fmt.Fprintf(w, `{"issuer":%q,"authorization_endpoint":%q,"token_endpoint":%q,"jwks_uri":%q,`+
			`"id_token_signing_alg_values_supported":["RS256","ES256"]}`,
			srv.URL, srv.URL+"/authorize", srv.URL+"/token", srv.URL+"/jwks")
	})
	// One byte past go-jose's 4096-bit parser bound (MaxRSAModulusBits): 4097 bits.
	oversizedModulus := make([]byte, 513)
	oversizedModulus[0] = 1
	mux.HandleFunc("GET /jwks", func(w http.ResponseWriter, r *http.Request) {
		good, err := json.Marshal(jose.JSONWebKey{Key: key.Public(), KeyID: "test", Algorithm: "RS256", Use: "sig"})
		if err != nil {
			t.Errorf("marshal jwk: %v", err)
			return
		}
		// The set also carries an RSA key beyond the parser bound under its own
		// kid. It must never become a verification key: a token naming it is
		// refused, and the good key beside it keeps working.
		oversized, err := json.Marshal(map[string]string{
			"kty": "RSA", "kid": "oversized", "alg": "RS256", "use": "sig",
			"n": base64.RawURLEncoding.EncodeToString(oversizedModulus), "e": "AQAB",
		})
		if err != nil {
			t.Errorf("marshal oversized jwk: %v", err)
			return
		}
		set := map[string]string{"test": string(good), "oversized": string(oversized)}
		for _, kid := range []string{"rsa1024", "rsa2047"} {
			small, err := json.Marshal(jose.JSONWebKey{Key: weak[kid].Public(), KeyID: kid, Algorithm: "RS256", Use: "sig"})
			if err != nil {
				t.Errorf("marshal %s jwk: %v", kid, err)
				return
			}
			set[kid] = string(small)
		}
		ec, err := json.Marshal(jose.JSONWebKey{Key: ecKey.Public(), KeyID: "ec", Algorithm: "ES256", Use: "sig"})
		if err != nil {
			t.Errorf("marshal ec jwk: %v", err)
			return
		}
		set["ec"] = string(ec)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(jwksStatus)
		_, _ = io.WriteString(w, jwks(set))
	})
	mux.HandleFunc("POST /token", func(w http.ResponseWriter, r *http.Request) {
		hits.token.Add(1)
		if err := r.ParseForm(); err != nil {
			http.Error(w, "bad form", http.StatusBadRequest)
			return
		}
		var idToken string
		switch r.Form.Get("code") {
		case "code-good":
			idToken = sign(t, srv.URL, "dilla", "nonce")
		case "code-wrong-aud":
			idToken = sign(t, srv.URL, "someone-else", "nonce")
		case "code-wrong-iss":
			idToken = sign(t, "https://evil.example", "dilla", "nonce")
		case "code-wrong-nonce":
			idToken = sign(t, srv.URL, "dilla", "not-the-nonce")
		case "code-ec":
			signer, err := jose.NewSigner(
				jose.SigningKey{Algorithm: jose.ES256, Key: ecKey},
				(&jose.SignerOptions{}).WithType("JWT").WithHeader("kid", "ec"),
			)
			if err != nil {
				t.Fatalf("new ec signer: %v", err)
			}
			now := time.Now()
			body, err := json.Marshal(map[string]any{
				"iss": srv.URL, "aud": "dilla", "sub": "sub-ec", "nonce": "nonce",
				"iat": now.Unix(), "exp": now.Add(time.Hour).Unix(),
			})
			if err != nil {
				t.Fatal(err)
			}
			signed, err := signer.Sign(body)
			if err != nil {
				t.Fatal(err)
			}
			if idToken, err = signed.CompactSerialize(); err != nil {
				t.Fatal(err)
			}
		case "code-rsa1024", "code-rsa2047":
			kid := strings.TrimPrefix(r.Form.Get("code"), "code-")
			idToken = signWith(t, weak[kid], kid, srv.URL, "dilla", "nonce")
		case "code-rsa1024-embedded":
			// Signed by the weak key, which the header carries as its own jwk,
			// under a kid the JWKS does not list.
			signer, err := jose.NewSigner(
				jose.SigningKey{Algorithm: jose.RS256, Key: weak["rsa1024"]},
				(&jose.SignerOptions{EmbedJWK: true}).WithType("JWT").WithHeader("kid", "rsa1024-embedded"),
			)
			if err != nil {
				t.Fatalf("new embedding signer: %v", err)
			}
			now := time.Now()
			body, err := json.Marshal(map[string]any{
				"iss": srv.URL, "aud": "dilla", "sub": "sub-123", "nonce": "nonce",
				"iat": now.Unix(), "exp": now.Add(time.Hour).Unix(),
			})
			if err != nil {
				t.Fatal(err)
			}
			signed, err := signer.Sign(body)
			if err != nil {
				t.Fatal(err)
			}
			if idToken, err = signed.CompactSerialize(); err != nil {
				t.Fatal(err)
			}
		case "code-private-jwk", "code-oversized-jwk", "code-oversized-jwks-kid":
			parts := strings.Split(sign(t, srv.URL, "dilla", "nonce"), ".")
			header := map[string]any{"alg": "RS256", "kid": "test", "typ": "JWT"}
			jwk := map[string]string{"kty": "RSA", "n": base64.RawURLEncoding.EncodeToString(key.N.Bytes()), "e": "AQAB"}
			switch r.Form.Get("code") {
			case "code-private-jwk":
				prime := make([]byte, 2048)
				prime[0], prime[len(prime)-1] = 0x80, 1
				jwk["p"] = base64.RawURLEncoding.EncodeToString(prime)
				header["jwk"] = jwk
			case "code-oversized-jwk":
				jwk["n"] = base64.RawURLEncoding.EncodeToString(oversizedModulus)
				header["jwk"] = jwk
			default: // no embedded key: the kid names the JWKS's oversized entry
				header["kid"] = "oversized"
			}
			rawHeader, err := json.Marshal(header)
			if err != nil {
				t.Fatal(err)
			}
			input := base64.RawURLEncoding.EncodeToString(rawHeader) + "." + parts[1]
			digest := sha256.Sum256([]byte(input))
			// Sign directly: the fixed JOSE signer correctly refuses these unsafe headers too.
			sig, err := rsa.SignPKCS1v15(rand.Reader, key, crypto.SHA256, digest[:])
			if err != nil {
				t.Fatal(err)
			}
			idToken = input + "." + base64.RawURLEncoding.EncodeToString(sig)
		default:
			http.Error(w, `{"error":"invalid_grant"}`, http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		fmt.Fprintf(w, `{"access_token":"at","token_type":"Bearer","expires_in":3600,"id_token":%q}`, idToken)
	})
	return srv, hits
}

func TestPKCEIsAlwaysS256AndTheVerifierIsSingleUse(t *testing.T) {
	c := config.Default().Auth.OIDC
	c.Enabled = true
	c.Issuer = "https://idp.example/app"
	c.ClientID = "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	o := auth.NewOIDC(c, "secret", clock.System())
	state, nonce, verifier := auth.NewVerifierAndState()
	if len(verifier) < 43 {
		t.Fatalf("verifier is %d characters; oauth2.GenerateVerifier produces 32 octets of randomness", len(verifier))
	}
	raw, err := o.AuthURLOffline(state, nonce, verifier) // no discovery needed
	if err != nil {
		t.Fatalf("AuthURL: %v", err)
	}
	u, err := url.Parse(raw)
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	q := u.Query()
	if q.Get("code_challenge_method") != "S256" {
		t.Fatalf("code_challenge_method = %q, want S256", q.Get("code_challenge_method"))
	}
	if q.Get("code_challenge") == "" || q.Get("code_challenge") == verifier {
		t.Fatal("the challenge is missing or is the verifier in the clear")
	}
	if q.Get("state") != state || q.Get("nonce") != nonce {
		t.Fatal("state or nonce is missing from the authorization URL")
	}
	if want := oauth2.S256ChallengeFromVerifier(verifier); q.Get("code_challenge") != want {
		t.Fatalf("challenge = %q, want %q", q.Get("code_challenge"), want)
	}
}

func TestStateCookieIsSecurePrefixedAndScopedToTheCallback(t *testing.T) {
	// __Secure-, not __Host-: RFC 6265bis §4.1.3.2 makes a browser REJECT a
	// __Host- cookie whose Path is not exactly "/", so __Host- plus a narrow
	// path is a cookie no client ever stores and an OIDC login that can never
	// complete. The narrow path is the property worth keeping (deviation ID10).
	c := auth.StateCookie("__Secure-dilla-oidc", "value", 300)
	if !strings.HasPrefix(c.Name, "__Secure-") {
		t.Fatalf("cookie name %q is not __Secure- prefixed", c.Name)
	}
	if strings.HasPrefix(c.Name, "__Host-") {
		t.Fatal("a __Host- cookie with a path other than / is rejected by every browser")
	}
	if !c.Secure {
		t.Fatal("the state cookie is not Secure; __Secure- requires it")
	}
	if c.Domain != "" {
		t.Fatal("the state cookie sets a Domain")
	}
	if c.Path != "/v1/auth/oidc/callback" {
		t.Fatalf("cookie path = %q; the state cookie is scoped to the callback route only", c.Path)
	}
	if !c.HttpOnly || c.SameSite != http.SameSiteLaxMode {
		t.Fatalf("cookie flags: HttpOnly=%v SameSite=%v; the callback is a cross-site top-level navigation, so Lax is the tightest that works",
			c.HttpOnly, c.SameSite)
	}
}

func TestIssuerAndAudienceMismatchesAreRefused(t *testing.T) {
	idp := fakeIDP(t)
	defer idp.Close()
	c := config.Default().Auth.OIDC
	c.Enabled = true
	c.Issuer = idp.URL
	c.ClientID = "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	o := auth.NewOIDC(c, "secret", clock.System())
	ctx := context.Background()

	if _, _, _, err := o.Exchange(ctx, "code-wrong-aud", "verifier", "nonce"); err == nil {
		t.Fatal("an id_token for another audience was accepted")
	}
	if _, _, _, err := o.Exchange(ctx, "code-wrong-iss", "verifier", "nonce"); err == nil {
		t.Fatal("an id_token from another issuer was accepted")
	}
	if _, _, _, err := o.Exchange(ctx, "code-wrong-nonce", "verifier", "nonce"); err == nil {
		t.Fatal("an id_token with a different nonce was accepted; Verify does not check the nonce for you")
	}
	issuer, subject, email, err := o.Exchange(ctx, "code-good", "verifier", "nonce")
	if err != nil {
		t.Fatalf("Exchange: %v", err)
	}
	if issuer != idp.URL || subject != "sub-123" || email != "jonas@example" {
		t.Fatalf("claims = %q/%q/%q", issuer, subject, email)
	}
}

func TestOIDCRejectsUnsafeEmbeddedRSAKeys(t *testing.T) {
	idp := fakeIDP(t)
	c := config.Default().Auth.OIDC
	c.Enabled, c.Issuer, c.ClientID = true, idp.URL, "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	o := auth.NewOIDC(c, "secret", clock.System())
	// dilla's own RSA check is only the 2048-bit floor (see
	// TestOIDCRefusesRSAKeysBelow2048Bits): go-jose refuses these keys while
	// parsing, and go-oidc only ever verifies with a key from the issuer's JWKS,
	// never with one embedded in the token. What is pinned here is that each is
	// refused, at the step that should refuse it, not the library's wording,
	// except through go-jose's exported sentinel (go-oidc wraps with %v, so
	// errors.Is cannot see it). go-jose v4.1.9 reports the modulus bound as
	// ErrUnsupportedKeyType; v4.1.6 said "modulus too large".
	for _, tc := range []struct{ code, step, reason string }{
		// The header's jwk is parsed with the JWT and refused there.
		{"code-private-jwk", "malformed jwt", "private parameters"},
		{"code-oversized-jwk", "malformed jwt", jose.ErrUnsupportedKeyType.Error()},
		// The JWKS's oversized entry is dropped when the set is parsed (go-oidc
		// skips an ErrUnsupportedKeyType key rather than fail the set), so no key
		// answers the kid and signature verification refuses the token.
		{"code-oversized-jwks-kid", "verify", "signature"},
	} {
		t.Run(tc.code, func(t *testing.T) {
			_, subject, _, err := o.Exchange(context.Background(), tc.code, "verifier", "nonce")
			if err == nil {
				t.Fatalf("a token carrying an unsafe RSA key was accepted (subject %q)", subject)
			}
			if !strings.Contains(err.Error(), tc.step) || !strings.Contains(err.Error(), tc.reason) {
				t.Fatalf("refused for the wrong reason: want %q and %q, got %v", tc.step, tc.reason, err)
			}
		})
	}
	if _, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil || subject != "sub-123" {
		t.Fatalf("ordinary signed login after refusals: subject=%q, error=%v", subject, err)
	}
}

// dilla's floor for an RSA verification key is 2048 bits, above Go's own 1024.
// A JWKS key below it is dropped from the set, as go-oidc drops a key it cannot
// parse, so a token naming it fails signature verification; no other key is
// tried in its place. A key embedded in the token header is never a
// verification key (go-oidc verifies only with JWKS keys), so a token signed by
// a weak key it carries itself fails the same way.
func TestOIDCRefusesRSAKeysBelow2048Bits(t *testing.T) {
	idp := fakeIDP(t)
	c := config.Default().Auth.OIDC
	c.Enabled, c.Issuer, c.ClientID = true, idp.URL, "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	o := auth.NewOIDC(c, "secret", clock.System())
	for _, code := range []string{"code-rsa1024", "code-rsa2047", "code-rsa1024-embedded"} {
		t.Run(code, func(t *testing.T) {
			_, subject, _, err := o.Exchange(context.Background(), code, "verifier", "nonce")
			if err == nil {
				t.Fatalf("a token signed by an RSA key below 2048 bits was accepted (subject %q)", subject)
			}
			if !strings.Contains(err.Error(), "verify") || !strings.Contains(err.Error(), "signature") {
				t.Fatalf("refused for the wrong reason: want a signature verification failure, got %v", err)
			}
		})
	}
	// The floor is inclusive: the fake IdP's ordinary key is exactly 2048 bits.
	if bits := testRSAKey(t, 2048).N.BitLen(); bits != 2048 {
		t.Fatalf("the ordinary key is %d bits, want 2048", bits)
	}
	if _, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil || subject != "sub-123" {
		t.Fatalf("a 2048-bit key login after the refusals: subject=%q, error=%v", subject, err)
	}
}

// newServedOIDC builds a client for a fake IdP whose JWKS body is jwks.
func newServedOIDC(t *testing.T, jwks func(set map[string]string) string) *auth.OIDC {
	t.Helper()
	idp, _ := fakeIDPServing(t, jwks)
	c := config.Default().Auth.OIDC
	c.Enabled, c.Issuer, c.ClientID = true, idp.URL, "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	return auth.NewOIDC(c, "secret", clock.System())
}

// encoding/json matches a struct field's name case-insensitively, and go-oidc
// decodes the JWKS into such a struct, so a set spelling its member "Keys" is
// read as the key set. The 2048-bit floor must hold for it all the same.
func TestOIDCFloorHoldsForACaseVariantKeysMember(t *testing.T) {
	for _, member := range []string{"Keys", "KEYS", "kEyS"} {
		t.Run(member, func(t *testing.T) {
			o := newServedOIDC(t, func(set map[string]string) string {
				return fmt.Sprintf(`{%q:[%s,%s]}`, member, set["rsa1024"], set["test"])
			})
			if _, subject, _, err := o.Exchange(context.Background(), "code-rsa1024", "verifier", "nonce"); err == nil {
				t.Fatalf("a 1024-bit key under %q verified a token (subject %q)", member, subject)
			}
			if _, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil || subject != "sub-123" {
				t.Fatalf("the 2048-bit key under %q: subject=%q, error=%v", member, subject, err)
			}
		})
	}
}

// When a set carries both "keys" and a case variant, encoding/json keeps the
// member it reads last. Whichever that is, the weak key is never usable.
func TestOIDCFloorHoldsWhenKeysAndACaseVariantAreBothPresent(t *testing.T) {
	// Both members carry the strong and the weak key, so whichever member is
	// read last, the weak key is dropped and the strong one stays.
	for name, doc := range map[string]string{
		"keys then Keys":           `{"keys":[%[2]s,%[1]s],"Keys":[%[2]s,%[1]s]}`,
		"Keys then keys":           `{"Keys":[%[2]s,%[1]s],"keys":[%[2]s,%[1]s]}`,
		"keys then Keys, reversed": `{"keys":[%[1]s,%[2]s],"Keys":[%[1]s,%[2]s]}`,
		"Keys then keys, reversed": `{"Keys":[%[1]s,%[2]s],"keys":[%[1]s,%[2]s]}`,
	} {
		t.Run(name, func(t *testing.T) {
			o := newServedOIDC(t, func(set map[string]string) string {
				return fmt.Sprintf(doc, set["test"], set["rsa1024"])
			})
			if _, subject, _, err := o.Exchange(context.Background(), "code-rsa1024", "verifier", "nonce"); err == nil {
				t.Fatalf("a 1024-bit key verified a token (subject %q)", subject)
			}
			if _, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil || subject != "sub-123" {
				t.Fatalf("the 2048-bit key: subject=%q, error=%v", subject, err)
			}
		})
	}
}

// A JWKS endpoint that answers with anything but 200 is passed through as it
// came, even with a body that is not a key set: go-oidc reports its own status
// error, and the login fails with it.
func TestOIDCPassesANon200KeySetThroughForGoOIDCToRefuse(t *testing.T) {
	for _, status := range []int{http.StatusInternalServerError, http.StatusNotFound, http.StatusServiceUnavailable} {
		t.Run(fmt.Sprint(status), func(t *testing.T) {
			idp, _ := fakeIDPServingStatus(t, func(set map[string]string) string {
				// Not JSON: dilla's filter would refuse this with its own
				// "auth: oidc key set" error if it ever read the body.
				return "upstream error, not a key set"
			}, status)
			c := config.Default().Auth.OIDC
			c.Enabled, c.Issuer, c.ClientID = true, idp.URL, "dilla"
			c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
			o := auth.NewOIDC(c, "secret", clock.System())
			_, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce")
			if err == nil {
				t.Fatalf("a login verified against a key set answered with status %d (subject %q)", status, subject)
			}
			if strings.Contains(err.Error(), "auth: oidc key set") {
				t.Fatalf("dilla's filter refused it instead of passing it through: %v", err)
			}
			if !strings.Contains(err.Error(), fmt.Sprint(status)) {
				t.Fatalf("go-oidc's error does not name status %d: %v", status, err)
			}
		})
	}
}

// A body that is not a JWKS is refused by dilla's own transport, never handed
// on as it came.
func TestOIDCRefusesAKeySetThatDoesNotDecode(t *testing.T) {
	for name, body := range map[string]string{
		"not json":       `not json`,
		"keys not array": `{"keys":"rsa1024"}`,
		"truncated":      `{"keys":[`,
	} {
		t.Run(name, func(t *testing.T) {
			o := newServedOIDC(t, func(map[string]string) string { return body })
			_, _, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce")
			if err == nil {
				t.Fatal("a login verified against a key set that does not decode")
			}
			if !strings.Contains(err.Error(), "auth: oidc key set") {
				t.Fatalf("refused, but not by dilla's key-set filter: %v", err)
			}
		})
	}
}

// The key set is read under a cap; a larger body is an error, even one whose
// keys are fine.
func TestOIDCRefusesAnOversizedKeySet(t *testing.T) {
	o := newServedOIDC(t, func(set map[string]string) string {
		return fmt.Sprintf(`{"keys":[%s],"pad":%q}`, set["test"], strings.Repeat("x", 1<<20))
	})
	_, _, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce")
	if err == nil {
		t.Fatal("a login verified against a key set larger than the cap")
	}
	if !strings.Contains(err.Error(), "auth: oidc key set") {
		t.Fatalf("refused, but not by dilla's key-set cap: %v", err)
	}
}

// An ordinary set mixing strong and weak keys keeps only the strong ones, and
// EC keys are not RSA keys: the floor leaves them alone.
func TestOIDCKeepsStrongRSAAndECKeys(t *testing.T) {
	o := newServedOIDC(t, func(set map[string]string) string {
		return fmt.Sprintf(`{"keys":[%s,%s,%s,%s]}`, set["rsa1024"], set["test"], set["ec"], set["rsa2047"])
	})
	for _, code := range []string{"code-rsa1024", "code-rsa2047"} {
		if _, subject, _, err := o.Exchange(context.Background(), code, "verifier", "nonce"); err == nil {
			t.Fatalf("%s: a weak key verified a token (subject %q)", code, subject)
		}
	}
	if _, subject, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil || subject != "sub-123" {
		t.Fatalf("RSA 2048 login: subject=%q, error=%v", subject, err)
	}
	if _, subject, _, err := o.Exchange(context.Background(), "code-ec", "verifier", "nonce"); err != nil || subject != "sub-ec" {
		t.Fatalf("EC P-256 login: subject=%q, error=%v", subject, err)
	}
}

func TestMappingIsBySubjectSoAChangedEmailDoesNotRemap(t *testing.T) {
	repo := newAuthRepo(t)
	ctx := context.Background()
	user := seedAuthUser(t, repo)
	if err := repo.PutOIDCIdentity(ctx, "https://idp.example/app", "sub-123", user, 1); err != nil {
		t.Fatalf("PutOIDCIdentity: %v", err)
	}
	got, err := repo.GetOIDCIdentity(ctx, "https://idp.example/app", "sub-123")
	if err != nil || got != user {
		t.Fatalf("GetOIDCIdentity = %s, %v", got, err)
	}
	// A different subject is a different identity even with the same email.
	if _, err := repo.GetOIDCIdentity(ctx, "https://idp.example/app", "sub-456"); err == nil {
		t.Fatal("a different subject resolved to an existing account")
	}
}

func TestDiscoveryIsLazySoADownIdPDoesNotBlockStartUp(t *testing.T) {
	// The assertion is a COUNT, not a deadline. `https://127.0.0.1:1/...` refuses
	// the connection instantly, so an eager NewOIDC returns far inside any
	// timeout and a timing test passes against the very constructor it exists
	// to catch. What LAZY means is that NewOIDC asks the identity provider
	// nothing at all.
	idp, hits := fakeIDPCounted(t)
	c := config.Default().Auth.OIDC
	c.Enabled = true
	c.Issuer = idp.URL
	c.ClientID = "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	ctx := context.Background()

	o := auth.NewOIDC(c, "secret", clock.System())
	if n := hits.discovery.Load(); n != 0 {
		t.Fatalf("NewOIDC fetched the discovery document %d times; construction must touch no network", n)
	}
	if _, err := o.AuthURL(ctx, "state", "nonce", "verifier"); err != nil {
		t.Fatalf("AuthURL: %v", err)
	}
	if n := hits.discovery.Load(); n != 1 {
		t.Fatalf("discovery ran %d times on first use, want exactly 1", n)
	}
	// And once for the life of the provider, not once per call: the cached provider
	// is the other half of the same property.
	if _, _, _, err := o.Exchange(ctx, "code-good", "verifier", "nonce"); err != nil {
		t.Fatalf("Exchange: %v", err)
	}
	if n := hits.discovery.Load(); n != 1 {
		t.Fatalf("discovery ran %d times across two calls, want exactly 1", n)
	}

	// The original shape of this test, kept: an issuer nothing answers on must
	// not hold the constructor either.
	down := c
	down.Issuer = "https://127.0.0.1:1/does-not-exist"
	done := make(chan struct{})
	go func() {
		auth.NewOIDC(down, "secret", clock.System())
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("NewOIDC blocked on discovery; it must be lazy")
	}
}

// A FAILED discovery is not cached: the first login's request was cancelled mid-discovery, and the
// next login still discovers and completes. With a sync.Once the first failure disabled OIDC until
// a restart. The provider the second call builds must also outlive the request that built it: its
// JWKS fetch during Exchange runs after that request's context is gone.
func TestAFailedDiscoveryIsRetriedOnTheNextLogin(t *testing.T) {
	idp, hits := fakeIDPCounted(t)
	c := config.Default().Auth.OIDC
	c.Enabled = true
	c.Issuer = idp.URL
	c.ClientID = "dilla"
	c.RedirectURL = "https://chat.example/v1/auth/oidc/callback"
	o := auth.NewOIDC(c, "secret", clock.System())

	cancelled, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := o.AuthURL(cancelled, "state", "nonce", "verifier"); err == nil {
		t.Fatal("a discovery under a cancelled request succeeded")
	}

	first, done := context.WithCancel(context.Background())
	if _, err := o.AuthURL(first, "state", "nonce", "verifier"); err != nil {
		t.Fatalf("the next login's discovery: %v — a failed discovery was cached", err)
	}
	done() // the request that discovered is over
	if _, _, _, err := o.Exchange(context.Background(), "code-good", "verifier", "nonce"); err != nil {
		t.Fatalf("Exchange after the discovering request ended: %v", err)
	}
	if n := hits.discovery.Load(); n != 1 {
		t.Fatalf("discovery ran %d times, want once: a success is cached", n)
	}
}

// The pending-login table is what the callback's anti-replay property rests on:
// the row is spent once, it is deleted BEFORE its expiry is examined, and an
// expired row cannot be told from one that was never there.
func TestAPendingLoginIsSpentOnceAndExpires(t *testing.T) {
	const ttl = 5 * time.Minute
	clk := clock.NewFake(time.Date(2026, 9, 24, 12, 0, 0, 0, time.UTC))
	c := config.Default().Auth.OIDC
	c.Enabled = true
	c.Issuer = "https://idp.example/app"
	c.ClientID = "dilla"
	o := auth.NewOIDC(c, "secret", clk)

	o.Stash("state-a", auth.Pending{Nonce: "n-a", Verifier: "v-a"}, ttl)
	got, ok := o.Spend("state-a")
	if !ok || got.Nonce != "n-a" || got.Verifier != "v-a" {
		t.Fatalf("Spend(state-a) = %+v, %v; want the stashed nonce and verifier", got, ok)
	}
	if n := o.PendingLenForTest(); n != 0 {
		t.Fatalf("%d rows left after the login was spent, want 0", n)
	}
	// The replay. A callback that arrives twice must find nothing the second
	// time, which is what keeps a captured authorization code from being
	// exchanged again.
	if got, ok := o.Spend("state-a"); ok {
		t.Fatalf("a replayed state was spent a second time: %+v", got)
	}
	if _, ok := o.Spend("never-stashed"); ok {
		t.Fatal("a state that was never stashed was spent")
	}

	// The expiry, and the delete that precedes it. Winding the clock back is
	// not something a caller can do, but it is the only way to SEE that the
	// expired row was removed rather than merely refused: if Spend checked the
	// expiry before deleting, the row would still be filed and would come back
	// to life the moment the deadline moved.
	o.Stash("state-b", auth.Pending{Nonce: "n-b", Verifier: "v-b"}, ttl)
	clk.Advance(ttl + time.Second)
	if _, ok := o.Spend("state-b"); ok {
		t.Fatal("an expired pending login was spent")
	}
	if n := o.PendingLenForTest(); n != 0 {
		t.Fatalf("%d rows left after an expired login was refused, want 0", n)
	}
	clk.Advance(-(ttl + time.Second))
	if _, ok := o.Spend("state-b"); ok {
		t.Fatal("an expired pending login survived the Spend that refused it")
	}

	// And the sweep: a login nobody ever came back for is not kept for the life
	// of the process, it goes on the next Stash.
	o.Stash("state-c", auth.Pending{Nonce: "n-c", Verifier: "v-c"}, ttl)
	clk.Advance(ttl + time.Second)
	o.Stash("state-d", auth.Pending{Nonce: "n-d", Verifier: "v-d"}, ttl)
	if n := o.PendingLenForTest(); n != 1 {
		t.Fatalf("%d rows filed, want 1: the abandoned login was not swept", n)
	}
	if _, ok := o.Spend("state-c"); ok {
		t.Fatal("the swept login was still spendable")
	}
	if got, ok := o.Spend("state-d"); !ok || got.Nonce != "n-d" {
		t.Fatalf("the sweep took the live login too: %+v, %v", got, ok)
	}
}
