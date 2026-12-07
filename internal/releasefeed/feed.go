// Package releasefeed reads the signed releases feed (releases channel plan, Task 14; spec
// docs/superpowers/specs/2026-12-06-releases-channel-design.md): the newest 20 dilla server and desktop releases,
// with their notes, which CI signs (scripts/releases-feed.mjs) and publishes beside the desktop update feeds. dillad
// polls it while a community has the releases channel on, and the Bot posts the notes.
//
// Verify accepts exactly what the signer emits: the detached Ed25519 signature over the exact bytes under a pinned
// release metadata key (the keys the desktop update feeds are signed under), checked before anything is parsed; then
// the document must be byte for byte the signer's canonical form (JSON.stringify of format 1, channel "releases", its
// fields in the signer's order, then "\n"). Domain separation from the desktop feeds, which share the key: their
// channel is "beta" or "alpha" and their fields differ, so neither verifies as the other.
package releasefeed

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"strconv"
	"time"
	"unicode/utf8"
)

const (
	// MaxFeedBytes bounds the feed document (scripts/releases-feed.mjs MAX_FEED_BYTES).
	MaxFeedBytes = 4 << 20
	// MaxReleases is the most entries a feed may list.
	MaxReleases = 20
	// MaxBodyBytes bounds one entry's notes (preflight P13): the signer cuts a longer body at a character and ends it
	// in "\n\n…", so a post still fits the gateway's frame.
	MaxBodyBytes = 64 << 10
	// MaxTitleBytes bounds one entry's title. It is the Bot's own bound on a kind 12 title (cmd/dillabot feed.go
	// maxReleaseTitle is this constant), so a feed entry the Bot would refuse is refused here and never queued
	// (scripts/releases-feed.mjs MAX_TITLE_BYTES is the same value).
	MaxTitleBytes = 4 << 10

	maxSignatureBytes = 128
	clockSkew         = 5 * time.Minute
	maxValidity       = 93 * 24 * time.Hour
	channel           = "releases"
)

// Release is one verified entry. Kind is "server" (tag v<Version>) or "desktop" (tag desktop-gpui-v<Version>).
type Release struct {
	Tag, Kind, Version, Title, Body string
	PublishedAt                     time.Time
}

// Feed is a verified feed: its dates and its releases, newest first.
type Feed struct {
	PublishedAt, ExpiresAt time.Time
	Releases               []Release
}

// version is the signer's VERSION: X.Y.Z without leading zeros, then an optional prerelease of dot-separated
// [0-9A-Za-z-] identifiers.
const version = `((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)`

var (
	tagPatterns = map[string]*regexp.Regexp{
		"server":  regexp.MustCompile(`^v` + version + `$`),
		"desktop": regexp.MustCompile(`^desktop-gpui-v` + version + `$`),
	}
	signaturePattern = regexp.MustCompile(`^[A-Za-z0-9+/]{86}==$`)
	utcPattern       = regexp.MustCompile(`^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,9})?Z$`)
)

// entry and document hold the fields in the signer's order (DOC_KEYS, ENTRY_KEYS); canonical re-encodes them.
type entry struct {
	Tag         string `json:"tag"`
	Kind        string `json:"kind"`
	Version     string `json:"version"`
	Title       string `json:"title"`
	PublishedAt string `json:"publishedAt"`
	Body        string `json:"body"`
}

type document struct {
	Format      int     `json:"format"`
	Channel     string  `json:"channel"`
	PublishedAt string  `json:"publishedAt"`
	ExpiresAt   string  `json:"expiresAt"`
	Releases    []entry `json:"releases"`
}

// Errors carry no feed text: a caller may log them.
var (
	errNoKey     = errors.New("releasefeed: no pinned metadata key")
	errSize      = errors.New("releasefeed: feed size out of bounds")
	errSigFormat = errors.New("releasefeed: malformed feed signature")
	errSignature = errors.New("releasefeed: feed signature does not verify under the pinned keys")
	errDocument  = errors.New("releasefeed: feed document is not the canonical releases format 1")
	errDates     = errors.New("releasefeed: feed is expired or its dates are invalid")
	errTooMany   = fmt.Errorf("releasefeed: feed lists more than %d releases", MaxReleases)
)

// Verify checks a feed and its detached signature (base64, one optional trailing newline) under any of keys at now.
// It refuses a bad, missing or unpinned signature; a document other than the signer's canonical bytes; a format other
// than 1 or a channel other than "releases"; a publication more than 5 minutes in the future, an expiry at or before
// now or before publication, or one more than 93 days after it; more than MaxReleases entries; and an entry whose
// kind is not server or desktop, whose tag is not its kind's, whose version is not its tag's, whose title is empty or
// over MaxTitleBytes, whose body is over MaxBodyBytes or not UTF-8, which repeats a tag, or which is out of the
// newest-first order.
func Verify(feed, sig []byte, keys []ed25519.PublicKey, now time.Time) (Feed, error) {
	if len(keys) == 0 {
		return Feed{}, errNoKey
	}
	if len(feed) == 0 || len(feed) > MaxFeedBytes {
		return Feed{}, errSize
	}
	if len(sig) > maxSignatureBytes {
		return Feed{}, errSigFormat
	}
	text := bytes.TrimSuffix(sig, []byte("\n"))
	if !signaturePattern.Match(text) {
		return Feed{}, errSigFormat
	}
	raw, err := base64.StdEncoding.Strict().DecodeString(string(text))
	if err != nil || len(raw) != ed25519.SignatureSize {
		return Feed{}, errSigFormat
	}
	signed := false
	for _, key := range keys {
		if len(key) == ed25519.PublicKeySize && ed25519.Verify(key, feed, raw) {
			signed = true
			break
		}
	}
	if !signed {
		return Feed{}, errSignature
	}

	if !utf8.Valid(feed) {
		return Feed{}, errDocument
	}
	var doc document
	if err := json.Unmarshal(feed, &doc); err != nil || doc.Releases == nil {
		return Feed{}, errDocument
	}
	if !bytes.Equal(canonical(doc), feed) {
		return Feed{}, errDocument
	}
	if doc.Format != 1 || doc.Channel != channel {
		return Feed{}, errDocument
	}
	published, ok := parseUTC(doc.PublishedAt)
	expires, ok2 := parseUTC(doc.ExpiresAt)
	if !ok || !ok2 || published.After(now.Add(clockSkew)) || !expires.After(now) || !expires.After(published) ||
		expires.Sub(published) > maxValidity {
		return Feed{}, errDates
	}
	if len(doc.Releases) > MaxReleases {
		return Feed{}, errTooMany
	}
	out := Feed{PublishedAt: published, ExpiresAt: expires, Releases: make([]Release, 0, len(doc.Releases))}
	tags := map[string]bool{}
	for i, e := range doc.Releases {
		pattern, known := tagPatterns[e.Kind]
		if !known {
			return Feed{}, fmt.Errorf("releasefeed: entry %d: unknown kind", i)
		}
		match := pattern.FindStringSubmatch(e.Tag)
		if match == nil || match[1] != e.Version {
			return Feed{}, fmt.Errorf("releasefeed: entry %d: tag or version is not a %s release", i, e.Kind)
		}
		if tags[e.Tag] {
			return Feed{}, fmt.Errorf("releasefeed: entry %d repeats a tag", i)
		}
		tags[e.Tag] = true
		if e.Title == "" || len(e.Title) > MaxTitleBytes || !utf8.ValidString(e.Title) {
			return Feed{}, fmt.Errorf("releasefeed: entry %d: invalid title", i)
		}
		if len(e.Body) > MaxBodyBytes || !utf8.ValidString(e.Body) {
			return Feed{}, fmt.Errorf("releasefeed: entry %d: body is over 64 KiB or not UTF-8", i)
		}
		at, ok := parseUTC(e.PublishedAt)
		if !ok {
			return Feed{}, fmt.Errorf("releasefeed: entry %d: publishedAt is not a UTC timestamp", i)
		}
		if i > 0 && !newestFirst(out.Releases[i-1], at, e.Tag) {
			return Feed{}, errors.New("releasefeed: feed releases are not newest first")
		}
		out.Releases = append(out.Releases, Release{
			Tag: e.Tag, Kind: e.Kind, Version: e.Version, Title: e.Title, Body: e.Body, PublishedAt: at,
		})
	}
	return out, nil
}

// newestFirst is the signer's byNewest order: by publication, newest first, in whole milliseconds as Date.parse reads
// it, then by tag, descending.
func newestFirst(prev Release, at time.Time, tag string) bool {
	p, n := prev.PublishedAt.UnixMilli(), at.UnixMilli()
	if p != n {
		return p > n
	}
	return prev.Tag > tag
}

func parseUTC(value string) (time.Time, bool) {
	if !utcPattern.MatchString(value) {
		return time.Time{}, false
	}
	t, err := time.Parse(time.RFC3339Nano, value)
	if err != nil {
		return time.Time{}, false
	}
	return t, true
}

// canonical is the signer's canonical bytes for doc: JSON.stringify(doc) + "\n". It is written out by hand because
// encoding/json escapes what JSON.stringify does not (U+2028, U+2029, and <, > and & unless told otherwise).
func canonical(doc document) []byte {
	var b bytes.Buffer
	b.WriteString(`{"format":`)
	b.WriteString(strconv.Itoa(doc.Format))
	b.WriteString(`,"channel":`)
	writeString(&b, doc.Channel)
	b.WriteString(`,"publishedAt":`)
	writeString(&b, doc.PublishedAt)
	b.WriteString(`,"expiresAt":`)
	writeString(&b, doc.ExpiresAt)
	b.WriteString(`,"releases":[`)
	for i, e := range doc.Releases {
		if i > 0 {
			b.WriteByte(',')
		}
		for j, kv := range [...][2]string{
			{"tag", e.Tag}, {"kind", e.Kind}, {"version", e.Version},
			{"title", e.Title}, {"publishedAt", e.PublishedAt}, {"body", e.Body},
		} {
			if j == 0 {
				b.WriteByte('{')
			} else {
				b.WriteByte(',')
			}
			writeString(&b, kv[0])
			b.WriteByte(':')
			writeString(&b, kv[1])
		}
		b.WriteByte('}')
	}
	b.WriteString("]}\n")
	return b.Bytes()
}

// writeString writes s as JSON.stringify quotes a well-formed string: \" and \\, the short escapes \b \f \n \r \t,
// \u00xx (lower-case hex) for the other control characters, and every other character as itself. A string that came
// from invalid UTF-8 or a lone surrogate holds U+FFFD after decoding, so it re-encodes differently and is refused.
func writeString(b *bytes.Buffer, s string) {
	const hex = "0123456789abcdef"
	b.WriteByte('"')
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch c {
		case '"':
			b.WriteString(`\"`)
		case '\\':
			b.WriteString(`\\`)
		case '\b':
			b.WriteString(`\b`)
		case '\f':
			b.WriteString(`\f`)
		case '\n':
			b.WriteString(`\n`)
		case '\r':
			b.WriteString(`\r`)
		case '\t':
			b.WriteString(`\t`)
		default:
			if c < 0x20 {
				b.WriteString(`\u00`)
				b.WriteByte(hex[c>>4])
				b.WriteByte(hex[c&0xf])
			} else {
				b.WriteByte(c)
			}
		}
	}
	b.WriteByte('"')
}
