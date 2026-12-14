// Package desktopdownload answers /download/<platform> on a desktop-only instance
// (`dillad serve --desktop-downloads`): it reads one desktop channel's signed update feed
// from GitHub Pages (`--desktop-downloads-channel`: Beta, the Electron beta.5 feed, or
// GPUIAlpha, the native GPUI client's feed), verifies it under the metadata keys the desktop
// app pins (the former Electron shell's release-trust.json, tag desktop-v0.1.0-beta.5), and
// redirects to that release's asset for the platform. Both feeds are signed under the same key;
// the document's channel field and version form keep them apart, in both directions, and so does
// the format: Beta reads format 1, GPUIAlpha format 2 (release split, Task 7), whose document
// carries its release tag. The redirect URL is built from the verified version, the expected asset
// name and, in format 2, the verified tag, which must name that version (desktop-gpui-v<version>,
// or desktop-v<version> from 0.2.0 on); it is never otherwise taken from the feed's text. Anything
// that does not verify gets a 503 page that links to the releases page instead.
package desktopdownload

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"io"
	"log/slog"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	// ReleasesPage is where a person goes when no verified download can be offered.
	ReleasesPage = "https://github.com/dilla-chat/dilla/releases"
	// downloadBase is the only host and path a redirect may point at; the verified tag (format
	// 2) or the channel's tag prefix and the verified version (format 1) follow it.
	downloadBase = "https://github.com/dilla-chat/dilla/releases/download/"

	maxFeedBytes      = 1 << 20
	maxSignatureBytes = 128
	// CacheTTL keeps a verified feed; NegativeTTL keeps a failure, so an outage is not hammered.
	CacheTTL    = 10 * time.Minute
	NegativeTTL = 30 * time.Second
)

// Channel is one desktop release line: the feed it is read from, its document format and the
// channel field it must carry, the release tag prefix (format 1) and version form its redirects
// use, and the /download/<platform> table, each mapped to the asset suffix the release publishes
// (dilla-<version>-<suffix>). There is no macOS Intel build on either channel.
type Channel struct {
	// Name is the feed document's channel field, exactly.
	Name string
	// FeedURL is the channel's signed metadata; FeedURL+".sig" is its detached signature.
	FeedURL string
	// Format is the only document format the channel reads: 1 (beta.5's; 0 means 1) or 2 (the
	// document carries its release tag).
	Format int
	// TagPrefix is the release tag before the version in format 1:
	// releases/download/<TagPrefix><version>/. Format 2 uses the document's verified tag instead.
	TagPrefix string
	// Version is the only version form the channel accepts.
	Version *regexp.Regexp
	// Platforms maps /download/<platform> to the asset suffix.
	Platforms map[string]string
}

var (
	// Beta is the Electron beta.5 line (`--desktop-downloads-channel=beta`, the default), read
	// from the feed the beta.5 updater reads.
	Beta = Channel{
		Name:      "beta",
		FeedURL:   "https://dilla-chat.github.io/dilla/beta/desktop-beta.json",
		Format:    1,
		TagPrefix: "desktop-v",
		Version:   regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-beta\.(0|[1-9][0-9]*)$`),
		Platforms: map[string]string{
			"linux-appimage": "linux-x64.AppImage",
			"linux-deb":      "linux-x64.deb",
			"linux-rpm":      "linux-x64.rpm",
			"linux-aur":      "linux-x64.aur.tar.gz",
			"mac-arm64":      "mac-arm64.dmg",
			"win-x64":        "win-x64.exe",
		},
	}
	// GPUIAlpha is the native GPUI client's alpha line (`--desktop-downloads-channel=gpui-alpha`):
	// format-2 documents with channel "alpha" whose tag (desktop-gpui-v<version>, or desktop-v<version>
	// from 0.2.0 on) the redirects use (scripts/desktop-gpui-feed.mjs), beta's platforms plus the
	// Linux tarball, and the Inno Setup installer on Windows.
	GPUIAlpha = Channel{
		Name:    "alpha",
		FeedURL: "https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json",
		Format:  2,
		Version: regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-alpha\.(0|[1-9][0-9]*)$`),
		Platforms: map[string]string{
			"linux-appimage": "linux-x64.AppImage",
			"linux-deb":      "linux-x64.deb",
			"linux-rpm":      "linux-x64.rpm",
			"linux-aur":      "linux-x64.aur.tar.gz",
			"linux-tar":      "linux-x64.tar.gz",
			"mac-arm64":      "mac-arm64.dmg",
			"win-x64":        "win-x64-setup.exe",
		},
	}
)

// ChannelNamed returns the channel a `--desktop-downloads-channel` value selects: beta or
// gpui-alpha. The flag names the release line; the channel's Name is the feed's own field, so
// gpui-alpha reads documents marked "alpha".
func ChannelNamed(flag string) (Channel, error) {
	switch flag {
	case "beta":
		return Beta, nil
	case "gpui-alpha":
		return GPUIAlpha, nil
	}
	return Channel{}, fmt.Errorf("unknown desktop download channel %q (want beta or gpui-alpha)", flag)
}

// orBeta is the channel itself, or Beta for the zero Channel, so a zero Options behaves as it
// did before channels existed.
func (ch Channel) orBeta() Channel {
	if ch.Name == "" {
		return Beta
	}
	return ch
}

// format is the channel's document format; 0 is format 1.
func (ch Channel) format() int {
	if ch.Format == 0 {
		return 1
	}
	return ch.Format
}

// tagNamesVersion reports whether tag is the GPUI desktop release tag of version, as
// internal/releasefeed's desktop rules read tags: desktop-gpui-v<version> for any version, or
// desktop-v<version> from 0.2.0 on by X.Y (a 0.2.0 pre-release counts; beta.5's Electron
// desktop-v0.1.0-beta.5 never does).
func tagNamesVersion(tag, version string) bool {
	if tag == "desktop-gpui-v"+version {
		return true
	}
	if tag != "desktop-v"+version {
		return false
	}
	m := versionLine.FindStringSubmatch(version)
	if m == nil {
		return false
	}
	minor, err := strconv.ParseUint(m[2], 10, 64)
	return m[1] != "0" || (err == nil && minor >= 2)
}

var (
	// versionLine reads a canonical version's major and minor (no leading zeros).
	versionLine      = regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.`)
	signaturePattern = regexp.MustCompile(`^[A-Za-z0-9+/]{86}==$`)
	timePattern      = regexp.MustCompile(`^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,9})?Z$`)
)

// Feed is the part of a verified release document this package uses.
type Feed struct {
	Version   string
	ExpiresAt time.Time
	channel   Channel
	// tag is the verified format-2 release tag; empty in format 1.
	tag    string
	assets map[string]int
	// WindowsStore is the Microsoft Store page the signed feed names for Windows, or "". Only a
	// format-2 document's value that passes validStoreURL is kept; anything else reads as absent.
	WindowsStore string
	// storeRejected is the fixed reason a present windowsStore value was dropped ("type" or
	// "shape"), never the value itself; "" when it was absent or accepted.
	storeRejected string
}

const storeURLPrefix = "https://apps.microsoft.com/detail/"

// validStoreURL reports whether s is exactly storeURLPrefix plus 12 characters from [0-9A-Z].
// The check is byte-wise, so no userinfo, port, path, query, fragment, lowercase or non-ASCII
// lookalike passes: the redirect never follows an arbitrary feed-provided URL.
func validStoreURL(s string) bool {
	id, ok := strings.CutPrefix(s, storeURLPrefix)
	if !ok || len(id) != 12 {
		return false
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		if (c < '0' || c > '9') && (c < 'A' || c > 'Z') {
			return false
		}
	}
	return true
}

type document struct {
	Format  int    `json:"format"`
	Version string `json:"version"`
	// Tag is format 2's release tag; nil when absent. A format-1 document's tag is not read.
	Tag         *string `json:"tag"`
	Channel     string  `json:"channel"`
	PublishedAt string  `json:"publishedAt"`
	ExpiresAt   string  `json:"expiresAt"`
	// WindowsStore is read raw so a value of the wrong type never fails the feed; it is used only
	// when it is a string that passes validStoreURL.
	WindowsStore json.RawMessage `json:"windowsStore"`
	Assets       []struct {
		Name string `json:"name"`
	} `json:"assets"`
}

// Verify checks the detached Ed25519 signature (base64, one optional trailing newline) over the
// exact feed bytes under any of keys, then the document: ch's format, ch's channel field, ch's
// version form, in format 2 a tag that names the version (tagNamesVersion), a publication not in
// the future and an expiry after now, at most 93 days after it. The zero Channel is Beta.
func Verify(ch Channel, feed, signature []byte, keys []ed25519.PublicKey, now time.Time) (Feed, error) {
	ch = ch.orBeta()
	if len(keys) == 0 {
		return Feed{}, errors.New("no pinned desktop metadata key")
	}
	if len(feed) == 0 || len(feed) > maxFeedBytes {
		return Feed{}, errors.New("feed size out of bounds")
	}
	sig := strings.TrimSuffix(string(signature), "\n")
	if !signaturePattern.MatchString(sig) {
		return Feed{}, errors.New("malformed feed signature")
	}
	raw, err := base64.StdEncoding.DecodeString(sig)
	if err != nil || len(raw) != ed25519.SignatureSize {
		return Feed{}, errors.New("malformed feed signature")
	}
	valid := false
	for _, key := range keys {
		if len(key) == ed25519.PublicKeySize && ed25519.Verify(key, feed, raw) {
			valid = true
			break
		}
	}
	if !valid {
		return Feed{}, errors.New("feed signature does not verify under the pinned keys")
	}
	var doc document
	if err := json.Unmarshal(feed, &doc); err != nil {
		return Feed{}, fmt.Errorf("feed document: %w", err)
	}
	if doc.Format != ch.format() || doc.Channel != ch.Name || !ch.Version.MatchString(doc.Version) {
		return Feed{}, fmt.Errorf("feed format, channel or version is not a %s release", ch.Name)
	}
	tag := ""
	if ch.format() == 2 {
		// The error never names the tag.
		if doc.Tag == nil || !tagNamesVersion(*doc.Tag, doc.Version) {
			return Feed{}, errors.New("feed tag does not name its version")
		}
		tag = *doc.Tag
	}
	published, err := parseUTC(doc.PublishedAt)
	if err != nil {
		return Feed{}, err
	}
	expires, err := parseUTC(doc.ExpiresAt)
	if err != nil {
		return Feed{}, err
	}
	if published.After(now.Add(5*time.Minute)) || !expires.After(now) || !expires.After(published) || expires.Sub(published) > 93*24*time.Hour {
		return Feed{}, errors.New("feed is expired or its dates are invalid")
	}
	f := Feed{Version: doc.Version, ExpiresAt: expires, channel: ch, tag: tag, assets: map[string]int{}}
	for _, a := range doc.Assets {
		f.assets[a.Name]++
	}
	if ch.format() == 2 && len(doc.WindowsStore) > 0 && string(doc.WindowsStore) != "null" {
		var link string
		switch {
		case json.Unmarshal(doc.WindowsStore, &link) != nil:
			f.storeRejected = "type"
		case !validStoreURL(link):
			f.storeRejected = "shape"
		default:
			f.WindowsStore = link
		}
	}
	return f, nil
}

func parseUTC(value string) (time.Time, error) {
	if !timePattern.MatchString(value) {
		return time.Time{}, errors.New("feed date is not a UTC timestamp")
	}
	t, err := time.Parse(time.RFC3339Nano, value)
	if err != nil {
		return time.Time{}, fmt.Errorf("feed date: %w", err)
	}
	return t, nil
}

// AssetURL is the release download for platform: dilla-<version>-<suffix> under the verified tag
// (format 2) or the channel's <TagPrefix><version> (format 1), when the verified feed lists
// exactly that asset once.
func (f Feed) AssetURL(platform string) (string, error) {
	ch := f.channel.orBeta()
	suffix, ok := ch.Platforms[platform]
	if !ok {
		return "", errors.New("unknown platform")
	}
	if !ch.Version.MatchString(f.Version) {
		return "", errors.New("unverified version")
	}
	name := "dilla-" + f.Version + "-" + suffix
	if f.assets[name] != 1 {
		return "", fmt.Errorf("the feed does not list %s exactly once", name)
	}
	if ch.format() == 2 {
		if !tagNamesVersion(f.tag, f.Version) {
			return "", errors.New("unverified tag")
		}
		return downloadBase + f.tag + "/" + name, nil
	}
	return downloadBase + ch.TagPrefix + f.Version + "/" + name, nil
}

// Options configure a Handler; the zero value reads Beta's feed under the pinned keys.
type Options struct {
	// Channel is the release line served; the zero value is Beta.
	Channel Channel
	// FeedURL replaces the channel's FeedURL (tests).
	FeedURL string
	Client  *http.Client
	Keys    []ed25519.PublicKey
	Now     func() time.Time
	// Log receives one fixed-reason line when a verified feed's windowsStore value is rejected.
	// Nil logs nothing.
	Log *slog.Logger
}

// Handler serves GET /download/{platform}.
type Handler struct {
	channel Channel
	feedURL string
	client  *http.Client
	keys    []ed25519.PublicKey
	now     func() time.Time
	log     *slog.Logger

	mu        sync.Mutex
	feed      *Feed
	feedUntil time.Time
	failUntil time.Time
}

// New returns a Handler over the channel feed.
func New(o Options) *Handler {
	h := &Handler{channel: o.Channel.orBeta(), feedURL: o.FeedURL, client: o.Client, keys: o.Keys, now: o.Now, log: o.Log}
	if h.feedURL == "" {
		h.feedURL = h.channel.FeedURL
	}
	if h.client == nil {
		h.client = &http.Client{Timeout: 10 * time.Second}
	}
	// No redirect is followed: GitHub Pages serves the feed itself.
	client := *h.client
	client.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	h.client = &client
	if h.keys == nil {
		h.keys = PinnedKeys()
	}
	if h.now == nil {
		h.now = time.Now
	}
	return h
}

func (h *Handler) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	platform := r.PathValue("platform")
	if _, ok := h.channel.Platforms[platform]; !ok {
		http.NotFound(w, r)
		return
	}
	feed, err := h.current(r.Context())
	if err == nil {
		var location string
		if platform == "win-x64" && feed.WindowsStore != "" {
			w.Header().Set("Cache-Control", "no-store")
			w.Header().Set("Location", feed.WindowsStore)
			w.WriteHeader(http.StatusFound)
			return
		}
		if location, err = feed.AssetURL(platform); err == nil {
			w.Header().Set("Cache-Control", "no-store")
			w.Header().Set("Location", location)
			w.WriteHeader(http.StatusFound)
			return
		}
	}
	unavailable(w)
}

// current returns the cached verified feed, or fetches and verifies it again. A failure is kept
// for NegativeTTL; a cached feed is used only while it has not expired.
func (h *Handler) current(ctx context.Context) (Feed, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	now := h.now()
	if h.feed != nil && now.Before(h.feedUntil) && now.Before(h.feed.ExpiresAt) {
		return *h.feed, nil
	}
	if now.Before(h.failUntil) {
		return Feed{}, errors.New("desktop feed recently unavailable")
	}
	feed, err := h.fetch(ctx, now)
	if err != nil {
		h.feed = nil
		h.failUntil = now.Add(NegativeTTL)
		return Feed{}, err
	}
	h.feed, h.feedUntil = &feed, now.Add(CacheTTL)
	return feed, nil
}

func (h *Handler) fetch(ctx context.Context, now time.Time) (Feed, error) {
	// Detached from the request: one person closing the tab does not fail the shared fetch.
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 15*time.Second)
	defer cancel()
	feed, err := h.get(ctx, h.feedURL, maxFeedBytes)
	if err != nil {
		return Feed{}, err
	}
	sig, err := h.get(ctx, h.feedURL+".sig", maxSignatureBytes)
	if err != nil {
		return Feed{}, err
	}
	verified, err := Verify(h.channel, feed, sig, h.keys, now)
	if err == nil && verified.storeRejected != "" && h.log != nil {
		// The reason only: the value is never logged.
		h.log.WarnContext(ctx, "desktop feed windowsStore rejected", "reason", verified.storeRejected)
	}
	return verified, err
}

func (h *Handler) get(ctx context.Context, url string, limit int64) ([]byte, error) {
	if !strings.HasPrefix(url, "https://") {
		return nil, errors.New("the desktop feed must be fetched over HTTPS")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	resp, err := h.client.Do(req)
	if err != nil {
		return nil, err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("desktop feed answered %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(body)) > limit {
		return nil, errors.New("desktop feed response too large")
	}
	return body, nil
}

var unavailablePage = []byte(`<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Download unavailable</title>
<link rel="stylesheet" href="/desktop-download.css">
</head>
<body>
<main>
<h1>Download unavailable</h1>
<p>This server cannot confirm the current desktop release right now. Try again in a minute, or download Dilla from the <a href="` + html.EscapeString(ReleasesPage) + `" rel="noreferrer">releases page</a>.</p>
<p><a href="/download">Back to downloads</a></p>
</main>
</body>
</html>
`)

func unavailable(w http.ResponseWriter) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Retry-After", "60")
	w.WriteHeader(http.StatusServiceUnavailable)
	_, _ = io.Copy(w, bytes.NewReader(unavailablePage))
}
