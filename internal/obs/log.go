// Package obs is dillad's observability: a redacting JSON logger, the
// Prometheus registry and the two health endpoints.
//
// The redactor exists because dillad handles bearer tokens, password hashes,
// TOTP secrets and DSNs, and a log line is the easiest place in the system to
// leak one. A secret is replaced by KEY rather than by value, at any depth,
// because the value of a secret is exactly what we cannot pattern-match on.
// What does have a shape is handled by VALUE, whatever its key: an identifier
// is cut to its first eight hex characters, and a network address and an email
// address are masked in every string, error text and message, each of which is
// cut to 16 KiB first (mask.go).
package obs

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"log/slog"
	"reflect"
	"regexp"
	"strconv"
	"strings"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
)

// secretKeys is matched case-insensitively against the whole attribute key and
// against its last underscore-separated word, so `api_key`, `dsn` and
// `session_token` are all caught.
//
// "code" is deliberately NOT in this list: slog.String("code", "E_NOT_FOUND") is
// the natural way to log a refusal, and redacting it would make every refusal
// log useless. The secret-carrying spellings are named individually instead.
var secretKeys = []string{"token", "password", "secret", "dsn", "phc", "nonce", "sig", "key",
	"invite_code", "recovery_code", "backup_code", "otp_code", "verifier"}

const redacted = "[redacted]"

type redactingHandler struct{ inner slog.Handler }

func (h redactingHandler) Enabled(ctx context.Context, l slog.Level) bool {
	return h.inner.Enabled(ctx, l)
}

func (h redactingHandler) Handle(ctx context.Context, r slog.Record) error {
	out := slog.NewRecord(r.Time, r.Level, scrub(r.Message), r.PC)
	r.Attrs(func(a slog.Attr) bool {
		out.AddAttrs(clean(a))
		return true
	})
	return h.inner.Handle(ctx, out)
}

func (h redactingHandler) WithAttrs(attrs []slog.Attr) slog.Handler {
	cleaned := make([]slog.Attr, 0, len(attrs))
	for _, a := range attrs {
		cleaned = append(cleaned, clean(a))
	}
	return redactingHandler{inner: h.inner.WithAttrs(cleaned)}
}

func (h redactingHandler) WithGroup(name string) slog.Handler {
	return redactingHandler{inner: h.inner.WithGroup(name)}
}

func clean(a slog.Attr) slog.Attr {
	// Resolve FIRST. A slog.LogValuer is expanded by the handler AFTER the
	// redactor has run, so an unresolved one carries whatever it wants straight
	// into the log — including a group with a token in it. Resolve follows the
	// chain and slog caps the depth.
	if a.Value.Kind() == slog.KindLogValuer {
		a.Value = a.Value.Resolve()
	}
	if isSecret(a.Key) {
		return slog.String(a.Key, redacted) // a group too: what is in it is the secret
	}
	if a.Value.Kind() == slog.KindGroup {
		inner := a.Value.Group()
		out := make([]slog.Attr, 0, len(inner))
		for _, sub := range inner {
			out = append(out, clean(sub))
		}
		return slog.Attr{Key: a.Key, Value: slog.GroupValue(out...)}
	}
	if short, ok := shortID(a.Value); ok {
		return slog.String(a.Key, short)
	}
	// An *_id, and the call routes' own spellings of a device and a call id (SFU-9), as a string or a
	// Stringer, and a LiveKit room "<call id>-<seconds>-<random>".
	if strings.HasSuffix(a.Key, "_id") || callIDKeys[a.Key] {
		if s, ok := idText(a.Value); ok {
			return slog.String(a.Key, prefix8(scrub(s)))
		}
	}
	if a.Key == "room" {
		if s, ok := idText(a.Value); ok {
			// Scrubbed as a whole: the first "-" may stand inside an email.
			call, rest, found := strings.Cut(scrub(s), "-")
			if found {
				return slog.String(a.Key, prefix8(call)+"-"+rest)
			}
			return slog.String(a.Key, prefix8(call))
		}
	}
	switch a.Value.Kind() {
	case slog.KindString:
		// Rebuilt only when it changed, so an ordinary string costs one pass and no allocation.
		s := a.Value.String()
		if clean := scrub(s); clean != s {
			return slog.String(a.Key, clean)
		}
	case slog.KindAny:
		a.Value = cleanAny(a.Value)
	default: // a number, a bool, a time or a duration
	}
	return a
}

// shortID is the eight-character form of a value that is an identifier by its type: id.ID, a pointer to one, and any
// other 16 bytes, text of that length included: too much is cut rather than too little. The characters are the first eight of id.ID's own String, which is the form the API, the CLI and
// every *_id string use.
func shortID(v slog.Value) (string, bool) {
	if v.Kind() != slog.KindAny {
		return "", false
	}
	switch x := v.Any().(type) {
	case id.ID:
		return hex.EncodeToString(x[:4]), true
	case *id.ID:
		if x == nil {
			return "", false
		}
		return hex.EncodeToString(x[:4]), true
	case []byte:
		if len(x) != id.Size {
			return "", false
		}
		return hex.EncodeToString(x[:4]), true
	}
	rv := reflect.ValueOf(v.Any())
	if rv.Kind() != reflect.Array || rv.Len() != id.Size || rv.Type().Elem().Kind() != reflect.Uint8 {
		return "", false
	}
	var head [4]byte
	reflect.Copy(reflect.ValueOf(&head).Elem(), rv)
	return hex.EncodeToString(head[:]), true
}

// cleanAny is v as it may be logged. slog's handlers write such a value with their own encoder, which the redactor
// cannot see into, so the redactor looks at the texts that encoder could write (the value's own text, its fields, its
// JSON form). A value whose texts need no change is passed on as it is; any other is logged as its
// cleaned text. A secret inside a struct is not recognised: that is why config.Redacted() exists and why
// TestConfigDoesNotImplementLogValuerByAccident forbids Config from resolving itself into one.
func cleanAny(v slog.Value) slog.Value {
	switch x := v.Any().(type) {
	case nil:
		return v
	case config.OwnAddr:
		return slog.StringValue(string(x))
	case []id.ID:
		short := make([]string, len(x))
		for i, one := range x {
			short[i] = hex.EncodeToString(one[:4])
		}
		return slog.AnyValue(short)
	case []string:
		clean := make([]string, len(x))
		changed := false
		for i, one := range x {
			clean[i] = scrub(one)
			changed = changed || clean[i] != one
		}
		if !changed {
			return v
		}
		return slog.AnyValue(clean)
	case error:
		// fmt, not x.Error(): it survives a typed nil pointer, whose Error may panic.
		return cleanText(v, fmt.Sprint(x))
	case []byte:
		return cleanText(v, string(x))
	}
	switch reflect.TypeOf(v.Any()).Kind() {
	case reflect.Struct, reflect.Map, reflect.Slice, reflect.Array, reflect.Pointer, reflect.String:
	default: // a number or a bool, whatever its String method calls it
		return v
	}
	text := fmt.Sprintf("%+v", v.Any())
	clean := cleanText(v, text)
	if clean.Kind() != slog.KindAny {
		return clean
	}
	// Behind a String method, or a pointer in a field, the JSON form can say more than the text.
	b, err := json.Marshal(v.Any())
	if err == nil {
		if clean = cleanText(v, string(b)); clean.Kind() != slog.KindAny {
			return clean
		}
	}
	if short := sixteenNumbers.ReplaceAllStringFunc(text, shortNumbers); short != text {
		return slog.AnyValue(hiddenID{text: short, json: b})
	}
	return v
}

// sixteenNumbers is how fmt prints an id in an unexported field, whose String method it cannot call.
var sixteenNumbers = regexp.MustCompile(`\[(?:\d{1,3} ){15}\d{1,3}\]`)

func shortNumbers(s string) string {
	var short strings.Builder
	for _, n := range strings.Fields(strings.Trim(s, "[]"))[:4] {
		v, err := strconv.ParseUint(n, 10, 8)
		if err != nil {
			return s // sixteen numbers, but not bytes
		}
		fmt.Fprintf(&short, "%02x", v)
	}
	return short.String()
}

// hiddenID is a value with an id in an unexported field: its text with the id cut, for the text format, and its JSON
// form, which leaves that field out, as it was.
type hiddenID struct {
	text string
	json []byte
}

func (h hiddenID) MarshalText() ([]byte, error) { return []byte(h.text), nil }

func (h hiddenID) MarshalJSON() ([]byte, error) {
	if h.json == nil {
		return json.Marshal(h.text)
	}
	return h.json, nil
}

// cleanText is v when text, a form of it, needs no change, and the cleaned text otherwise.
func cleanText(v slog.Value, text string) slog.Value {
	if clean := scrub(text); clean != text {
		return slog.StringValue(clean)
	}
	return v
}

// OwnAddr logs an address of the instance itself: one the operator configured or the host carries, such as the bind
// address at start-up. It is the only way an address reaches the log unmasked, so never give it a client's.
func OwnAddr(key, addr string) slog.Attr {
	return slog.Any(key, config.OwnAddr(addr))
}

// callIDKeys are the keys the call routes log a device or a call id under without the _id suffix.
var callIDKeys = map[string]bool{"identity": true, "device": true, "call": true}

// idText is v's text when it is a string or a fmt.Stringer.
func idText(v slog.Value) (string, bool) {
	if v.Kind() == slog.KindString {
		return v.String(), true
	}
	if v.Kind() == slog.KindAny {
		if s, ok := v.Any().(fmt.Stringer); ok {
			return s.String(), true
		}
	}
	return "", false
}

func isSecret(key string) bool {
	k := strings.ToLower(key)
	for _, s := range secretKeys {
		if k == s || strings.HasSuffix(k, "_"+s) || strings.HasPrefix(k, s+"_") {
			return true
		}
	}
	return false
}

// prefix8 logs an identifier as its first eight hex characters: enough to
// correlate two lines, not enough to enumerate a group's membership out of a
// log shipped to someone else's collector.
func prefix8(s string) string {
	if len(s) <= 8 {
		return s
	}
	return s[:8]
}

// StdLogger is l for code that only takes the standard library's logger, above all http.Server.ErrorLog: without one,
// net/http writes "http: TLS handshake error from <client address>" to stderr past the redactor. Every line arrives at
// WARN, because the standard logger has no levels: net/http's "panic serving" is a WARN too, and a filter on ERROR does not
// show it. A nil l discards them.
func StdLogger(l *slog.Logger) *log.Logger {
	if l == nil {
		return log.New(io.Discard, "", 0)
	}
	return slog.NewLogLogger(l.Handler(), slog.LevelWarn)
}

// NewLogger returns the configured logger. The redactor wraps the handler, so
// every call site — including third-party code handed this logger — is covered.
func NewLogger(c config.Log, w io.Writer) *slog.Logger {
	var level slog.Level
	if err := level.UnmarshalText([]byte(c.Level)); err != nil {
		level = slog.LevelInfo
	}
	opts := &slog.HandlerOptions{Level: level, AddSource: c.AddSource}
	var h slog.Handler
	if c.Format == "text" {
		h = slog.NewTextHandler(w, opts)
	} else {
		h = slog.NewJSONHandler(w, opts)
	}
	return slog.New(redactingHandler{inner: h})
}
