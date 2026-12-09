package releasefeed_test

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/desktopdownload"
	"github.com/dilla-chat/dilla/internal/releasefeed"
)

// testdata/releases.json (+ .sig) is scripts/releases-feed.mjs's own `build` output under the THROWAWAY test key in
// testdata (testdata/gen.mjs rebuilds the same bytes), signed at fixtureSigned. The Go verifier must accept exactly
// what the signer emits.
var fixtureSigned = time.Date(2026, 12, 6, 12, 0, 0, 0, time.UTC)

func readFixture(t *testing.T, name string) []byte {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("testdata", name))
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func throwawayPublic(t *testing.T) ed25519.PublicKey {
	t.Helper()
	keys, err := desktopdownload.ParseKeys([]string{string(readFixture(t, "throwaway-test-key.pub.pem"))})
	if err != nil {
		t.Fatal(err)
	}
	return keys[0]
}

func throwawayPrivate(t *testing.T) ed25519.PrivateKey {
	t.Helper()
	block, _ := pem.Decode(readFixture(t, "throwaway-test-key.pem"))
	if block == nil {
		t.Fatal("throwaway-test-key.pem is not PEM")
	}
	parsed, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	return parsed.(ed25519.PrivateKey)
}

func fixture(t *testing.T) (feed, sig []byte, keys []ed25519.PublicKey) {
	t.Helper()
	return readFixture(t, "releases.json"), readFixture(t, "releases.json.sig"), []ed25519.PublicKey{throwawayPublic(t)}
}

func sign(priv ed25519.PrivateKey, feed []byte) []byte {
	return []byte(base64.StdEncoding.EncodeToString(ed25519.Sign(priv, feed)) + "\n")
}

// testEntry and testDoc mirror the signer's field order. Encoded with HTML escaping off, plain ASCII text comes out
// as JSON.stringify writes it, so a test can sign a hand-made document under the throwaway key and see Verify judge
// its content rather than its signature.
type testEntry struct {
	Tag         string `json:"tag"`
	Kind        string `json:"kind"`
	Version     string `json:"version"`
	Title       string `json:"title"`
	PublishedAt string `json:"publishedAt"`
	Body        string `json:"body"`
}

type testDoc struct {
	Format      int         `json:"format"`
	Channel     string      `json:"channel"`
	PublishedAt string      `json:"publishedAt"`
	ExpiresAt   string      `json:"expiresAt"`
	Releases    []testEntry `json:"releases"`
}

func serverEntry(n int) testEntry {
	return testEntry{
		Tag: fmt.Sprintf("v0.1.%d", n), Kind: "server", Version: fmt.Sprintf("0.1.%d", n), Title: fmt.Sprintf("v0.1.%d", n),
		PublishedAt: fixtureSigned.Add(-time.Duration(n+1) * time.Hour).Format("2006-01-02T15:04:05Z"), Body: "notes",
	}
}

func handDoc(entries int) testDoc {
	d := testDoc{
		Format: 1, Channel: "releases",
		PublishedAt: "2026-12-06T12:00:00.000Z", ExpiresAt: "2027-03-06T12:00:00.000Z",
	}
	for i := range entries {
		d.Releases = append(d.Releases, serverEntry(i))
	}
	return d
}

func encode(t *testing.T, v any) []byte {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes() // Encode ends in "\n", as the signer's canonical bytes do
}

// verifyHand signs doc's bytes under the throwaway key and verifies them an hour after fixtureSigned.
func verifyHand(t *testing.T, feed []byte) (releasefeed.Feed, error) {
	t.Helper()
	return releasefeed.Verify(feed, sign(throwawayPrivate(t), feed), []ed25519.PublicKey{throwawayPublic(t)}, fixtureSigned.Add(time.Hour))
}

func TestAValidFeedVerifies(t *testing.T) {
	feed, sig, keys := fixture(t)
	got, err := releasefeed.Verify(feed, sig, keys, fixtureSigned.Add(time.Hour))
	if err != nil {
		t.Fatalf("the signer's own feed does not verify: %v", err)
	}
	if !got.PublishedAt.Equal(fixtureSigned) || !got.ExpiresAt.Equal(fixtureSigned.Add(90*24*time.Hour)) {
		t.Fatalf("dates = %v, %v", got.PublishedAt, got.ExpiresAt)
	}
	want := []struct{ tag, kind, version, title string }{
		{"desktop-v0.2.0-alpha.29", "desktop", "0.2.0-alpha.29", "Desktop 0.2.0-alpha.29"},
		{"server-v0.2.0", "server", "0.2.0", "server-v0.2.0"},
		{"desktop-gpui-v0.2.0-alpha.14", "desktop", "0.2.0-alpha.14", "Desktop 0.2.0-alpha.14 \u2014 \"quotes\" & <tags>"},
		{"v0.1.0-gpui15", "server", "0.1.0-gpui15", "v0.1.0-gpui15"},
		{"v0.1.0-gpui14", "server", "0.1.0-gpui14", "v0.1.0-gpui14"},
		{"desktop-gpui-v0.2.0-alpha.13", "desktop", "0.2.0-alpha.13", "Desktop 0.2.0-alpha.13"},
	}
	if len(got.Releases) != len(want) {
		t.Fatalf("%d releases, want %d", len(got.Releases), len(want))
	}
	for i, w := range want {
		r := got.Releases[i]
		if r.Tag != w.tag || r.Kind != w.kind || r.Version != w.version || r.Title != w.title {
			t.Errorf("release %d = %q %q %q %q, want %+v", i, r.Tag, r.Kind, r.Version, r.Title, w)
		}
	}
	if got.Skipped != 0 {
		t.Errorf("skipped = %d, want 0: the signer lists only entries a reader keeps", got.Skipped)
	}
	if body := got.Releases[2].Body; body != "## What\u2019s new\n\n- a \\ backslash, a\ttab, a \u0001 control\n- <b>not html</b> & more\u2028line separator\n- \U0001F680 launch\n" {
		t.Errorf("body 0 = %q", body)
	}
	if cut := got.Releases[3].Body; len(cut) > 64<<10 || !strings.HasSuffix(cut, "\n\n\u2026") {
		t.Errorf("the cut body is %d bytes and ends %q", len(cut), cut[len(cut)-8:])
	}
	if got.Releases[4].Body != "" {
		t.Errorf("an empty body reads %q", got.Releases[4].Body)
	}
	if !got.Releases[3].PublishedAt.Equal(time.Date(2026, 12, 5, 21, 49, 41, 0, time.UTC)) {
		t.Errorf("entry publishedAt = %v", got.Releases[3].PublishedAt)
	}
	// The trailing newline of the .sig file is optional.
	if _, err := releasefeed.Verify(feed, bytes.TrimSuffix(sig, []byte("\n")), keys, fixtureSigned); err != nil {
		t.Errorf("a signature without its newline: %v", err)
	}
	// A hand-made document of the same shape verifies too: the helpers below judge content, not encoding.
	if _, err := verifyHand(t, encode(t, handDoc(3))); err != nil {
		t.Fatalf("hand-made control feed: %v", err)
	}
}

func TestAnUnsignedFeedIsIgnored(t *testing.T) {
	feed, sig, keys := fixture(t)
	now := fixtureSigned.Add(time.Hour)
	for name, s := range map[string][]byte{
		"nil":            nil,
		"empty":          {},
		"newline":        []byte("\n"),
		"not base64":     []byte(strings.Repeat("!", 86) + "==\n"),
		"short":          sig[:40],
		"two newlines":   append(append([]byte{}, sig...), '\n'),
		"zero signature": []byte(base64.StdEncoding.EncodeToString(make([]byte, 64)) + "\n"),
		"oversized":      bytes.Repeat([]byte("A"), 4096),
	} {
		if _, err := releasefeed.Verify(feed, s, keys, now); err == nil {
			t.Errorf("%s: a feed without a valid signature verified", name)
		}
	}
}

func TestATamperedFeedIsIgnored(t *testing.T) {
	feed, sig, keys := fixture(t)
	now := fixtureSigned.Add(time.Hour)
	for _, at := range []int{0, 10, len(feed) / 2, len(feed) - 3, len(feed) - 1} {
		bad := append([]byte{}, feed...)
		bad[at] ^= 0x01
		if _, err := releasefeed.Verify(bad, sig, keys, now); err == nil {
			t.Errorf("a feed with byte %d flipped verified", at)
		}
	}
	if _, err := releasefeed.Verify(append(append([]byte{}, feed...), ' '), sig, keys, now); err == nil {
		t.Error("a feed with a byte appended verified")
	}
	swapped := bytes.ReplaceAll(feed, []byte("v0.1.0-gpui14"), []byte("v0.1.0-gpui13"))
	if _, err := releasefeed.Verify(swapped, sig, keys, now); err == nil {
		t.Error("a feed with a tag rewritten verified")
	}
	badSig := append([]byte{}, sig...)
	badSig[5] ^= 0x01
	if _, err := releasefeed.Verify(feed, badSig, keys, now); err == nil {
		t.Error("a feed with its signature altered verified")
	}
}

func TestAnExpiredFeedIsIgnored(t *testing.T) {
	feed, sig, keys := fixture(t)
	expires := fixtureSigned.Add(90 * 24 * time.Hour)
	for name, tc := range map[string]struct {
		now time.Time
		ok  bool
	}{
		"just before expiry":                {expires.Add(-time.Second), true},
		"at expiry":                         {expires, false},
		"after expiry":                      {expires.Add(time.Hour), false},
		"published 4 minutes in the future": {fixtureSigned.Add(-4 * time.Minute), true},
		"published 6 minutes in the future": {fixtureSigned.Add(-6 * time.Minute), false},
		"published a year in the future":    {fixtureSigned.AddDate(-1, 0, 0), false},
	} {
		_, err := releasefeed.Verify(feed, sig, keys, tc.now)
		if tc.ok && err != nil {
			t.Errorf("%s: %v", name, err)
		}
		if !tc.ok && err == nil {
			t.Errorf("%s: verified", name)
		}
	}
	// The signer's own expiry is 90 days; at most 93 are accepted, and an expiry must follow publication.
	for expiry, ok := range map[string]bool{
		"2027-03-09T12:00:00.000Z": true,  // 93 days
		"2027-03-09T12:00:00.001Z": false, // over 93 days
		"2026-12-06T12:00:00.000Z": false, // expires as it is published
	} {
		d := handDoc(1)
		d.ExpiresAt = expiry
		_, err := verifyHand(t, encode(t, d))
		if ok != (err == nil) {
			t.Errorf("expiry %s: err = %v, want ok %v", expiry, err, ok)
		}
	}
}

func TestAFeedUnderAnUnpinnedKeyIsIgnored(t *testing.T) {
	feed, sig, _ := fixture(t)
	now := fixtureSigned.Add(time.Hour)
	other, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for name, keys := range map[string][]ed25519.PublicKey{
		"another key":         {other},
		"the release pins":    desktopdownload.PinnedKeys(),
		"no key":              nil,
		"a truncated key":     {throwawayPublic(t)[:16]},
		"an empty key":        {ed25519.PublicKey{}},
		"the key, then extra": {other, ed25519.PublicKey{1, 2, 3}},
	} {
		if _, err := releasefeed.Verify(feed, sig, keys, now); err == nil {
			t.Errorf("%s: the throwaway-signed feed verified", name)
		}
	}
	if _, err := releasefeed.Verify(feed, sig, []ed25519.PublicKey{other, throwawayPublic(t)}, now); err != nil {
		t.Errorf("any one pinned key verifies: %v", err)
	}
}

// Domain separation: the desktop update feeds are signed under the same metadata keys, so a desktop feed must never
// verify as the releases feed (and the releases feed never as a desktop feed).
func TestADesktopFeedNeverVerifiesAsTheReleasesFeed(t *testing.T) {
	keys := []ed25519.PublicKey{throwawayPublic(t)}
	desktopFeed, err := os.ReadFile(filepath.Join("..", "desktopdownload", "testdata", "gpui-feed", "desktop-alpha.json"))
	if err != nil {
		t.Fatal(err)
	}
	desktopSig, err := os.ReadFile(filepath.Join("..", "desktopdownload", "testdata", "gpui-feed", "desktop-alpha.json.sig"))
	if err != nil {
		t.Fatal(err)
	}
	// The real signed desktop fixture verifies as the desktop feed it is, then never as the releases feed.
	signedAt := time.Date(2026, 11, 16, 1, 0, 0, 0, time.UTC)
	if _, err := desktopdownload.Verify(desktopdownload.GPUIAlpha, desktopFeed, desktopSig, keys, signedAt); err != nil {
		t.Fatalf("control: the desktop fixture does not verify as a desktop feed: %v", err)
	}
	if _, err := releasefeed.Verify(desktopFeed, desktopSig, keys, signedAt); err == nil {
		t.Fatal("a signed desktop update feed verified as the releases feed")
	}
	// A desktop-shaped document that claims the releases channel, and a releases-shaped one that claims a desktop
	// channel, signed under the pinned key: both refused.
	desktopShaped := encode(t, map[string]any{
		"format": 1, "channel": "releases", "version": "0.2.0-alpha.1",
		"publishedAt": "2026-12-06T12:00:00.000Z", "expiresAt": "2027-03-06T12:00:00.000Z",
		"assets": []map[string]any{{"name": "dilla-0.2.0-alpha.1-linux-x64.AppImage", "size": 1, "sha512": "x"}},
	})
	if _, err := verifyHand(t, desktopShaped); err == nil {
		t.Error("a desktop-shaped document with channel releases verified")
	}
	for _, channel := range []string{"alpha", "beta", "", "Releases"} {
		d := handDoc(1)
		d.Channel = channel
		if _, err := verifyHand(t, encode(t, d)); err == nil {
			t.Errorf("a releases document of channel %q verified", channel)
		}
	}
	d := handDoc(1)
	d.Format = 2
	if _, err := verifyHand(t, encode(t, d)); err == nil {
		t.Error("format 2 verified")
	}
	// And the other way: the releases feed is no desktop feed.
	feed, sig, _ := fixture(t)
	for _, ch := range []desktopdownload.Channel{desktopdownload.Beta, desktopdownload.GPUIAlpha} {
		if _, err := desktopdownload.Verify(ch, feed, sig, keys, fixtureSigned.Add(time.Hour)); err == nil {
			t.Errorf("the releases feed verified as the %s desktop feed", ch.Name)
		}
	}
}

func TestMoreThanTwentyEntriesIsRefused(t *testing.T) {
	if releasefeed.MaxReleases != 20 {
		t.Fatalf("MaxReleases = %d", releasefeed.MaxReleases)
	}
	got, err := verifyHand(t, encode(t, handDoc(20)))
	if err != nil || len(got.Releases) != 20 {
		t.Fatalf("twenty entries: %d, %v", len(got.Releases), err)
	}
	if _, err := verifyHand(t, encode(t, handDoc(21))); err == nil {
		t.Fatal("twenty-one entries verified")
	}
}

// Every entry is checked as scripts/releases-feed.mjs's verify checks it.
func TestEveryEntryIsChecked(t *testing.T) {
	for name, tc := range map[string]struct {
		edit func(*testDoc)
		ok   bool
	}{
		"control":    {func(*testDoc) {}, true},
		"no entries": {func(d *testDoc) { d.Releases = []testEntry{} }, true},
		"a desktop entry": {func(d *testDoc) {
			d.Releases[0] = testEntry{"desktop-gpui-v1.2.3-alpha.1", "desktop", "1.2.3-alpha.1", "t", d.Releases[0].PublishedAt, ""}
		}, true},
		// An entry no rule of its kind knows is skipped, not refused (release split; TestVerifySkipsUnknownTagsAndKeepsTheRest).
		"server kind, desktop tag": {func(d *testDoc) { d.Releases[0].Tag = "desktop-gpui-v0.1.0" }, true},
		"desktop kind, server tag": {func(d *testDoc) { d.Releases[0].Kind = "desktop" }, true},
		"an unknown kind":          {func(d *testDoc) { d.Releases[0].Kind = "mobile" }, true},
		"a beta.5 tag": {func(d *testDoc) {
			d.Releases[0] = testEntry{"desktop-v0.1.0-beta.5", "desktop", "0.1.0-beta.5", "t", d.Releases[0].PublishedAt, ""}
		}, true},
		"a leading zero":          {func(d *testDoc) { d.Releases[0].Tag, d.Releases[0].Version = "v0.01.0", "0.01.0" }, true},
		"a version not the tag's": {func(d *testDoc) { d.Releases[0].Version = "0.1.9" }, false},
		"an empty title":          {func(d *testDoc) { d.Releases[0].Title = "" }, false},
		// The Bot refuses a kind 12 whose title is over MaxTitleBytes, so a longer one is never queued.
		"a title of 4 KiB":   {func(d *testDoc) { d.Releases[0].Title = strings.Repeat("t", releasefeed.MaxTitleBytes) }, true},
		"a title over 4 KiB": {func(d *testDoc) { d.Releases[0].Title = strings.Repeat("t", releasefeed.MaxTitleBytes+1) }, false},
		"a body of 64 KiB":   {func(d *testDoc) { d.Releases[0].Body = strings.Repeat("a", 64<<10) }, true},
		"a body over 64 KiB": {func(d *testDoc) { d.Releases[0].Body = strings.Repeat("a", 64<<10+1) }, false},
		"a duplicate tag":    {func(d *testDoc) { d.Releases[1] = d.Releases[0] }, false},
		"not newest first":   {func(d *testDoc) { d.Releases[0], d.Releases[1] = d.Releases[1], d.Releases[0] }, false},
		"a tie broken by tag": {func(d *testDoc) {
			d.Releases[1].PublishedAt = d.Releases[0].PublishedAt
			d.Releases[0], d.Releases[1] = d.Releases[1], d.Releases[0]
		}, true},
		"a tie in the wrong order":   {func(d *testDoc) { d.Releases[1].PublishedAt = d.Releases[0].PublishedAt }, false},
		"an entry date with millis":  {func(d *testDoc) { d.Releases[0].PublishedAt = "2026-12-06T11:00:00.000Z" }, true},
		"an entry date with offset":  {func(d *testDoc) { d.Releases[0].PublishedAt = "2026-12-06T11:00:00+00:00" }, false},
		"an entry date that is none": {func(d *testDoc) { d.Releases[0].PublishedAt = "yesterday" }, false},
		"a feed date with offset":    {func(d *testDoc) { d.PublishedAt = "2026-12-06T12:00:00.000+00:00" }, false},
	} {
		d := handDoc(3)
		tc.edit(&d)
		_, err := verifyHand(t, encode(t, d))
		if tc.ok != (err == nil) {
			t.Errorf("%s: err = %v, want ok %v", name, err, tc.ok)
		}
	}
}

// The signer refuses any document that is not exactly its canonical bytes; so does Verify, whatever is signed.
func TestOnlyTheCanonicalDocumentVerifies(t *testing.T) {
	good := string(encode(t, handDoc(2)))
	for name, feed := range map[string]string{
		"no trailing newline":   strings.TrimSuffix(good, "\n"),
		"pretty printed":        strings.Replace(good, `"format":1,`, "\"format\": 1,\n", 1),
		"keys reordered":        strings.Replace(good, `{"format":1,"channel":"releases",`, `{"channel":"releases","format":1,`, 1),
		"an extra field":        strings.Replace(good, `{"format":1,`, `{"format":1,"extra":true,`, 1),
		"a missing field":       strings.Replace(good, `"title":"v0.1.0",`, "", 1),
		"a duplicate key":       strings.Replace(good, `{"format":1,`, `{"format":1,"format":1,`, 1),
		"a key in another case": strings.Replace(good, `"tag":"v0.1.0"`, `"Tag":"v0.1.0"`, 1),
		"format 1.0":            strings.Replace(good, `"format":1,`, `"format":1.0,`, 1),
		"an escaped ASCII char": strings.Replace(good, `"body":"notes"`, `"body":"not\u0065s"`, 1),
		"an escaped slash":      strings.Replace(good, `"body":"notes"`, `"body":"not\/es"`, 1),
		"a lone surrogate":      strings.Replace(good, `"body":"notes"`, `"body":"\ud800"`, 1),
		"invalid UTF-8":         strings.Replace(good, `"body":"notes"`, "\"body\":\"no\xfftes\"", 1),
		"a null body":           strings.Replace(good, `"body":"notes"`, `"body":null`, 1),
		"releases null":         strings.Replace(good, `"releases":[`, `"releases":null,"x":[`, 1),
		"trailing data":         good + "{}\n",
	} {
		if feed == good {
			t.Fatalf("%s: the edit changed nothing", name)
		}
		if _, err := verifyHand(t, []byte(feed)); err == nil {
			t.Errorf("%s: verified", name)
		}
	}
	if _, err := verifyHand(t, []byte(good)); err != nil {
		t.Fatalf("control: %v", err)
	}
}

func TestAnOversizedFeedIsRefusedBeforeItIsRead(t *testing.T) {
	if releasefeed.MaxFeedBytes != 4<<20 {
		t.Fatalf("MaxFeedBytes = %d", releasefeed.MaxFeedBytes)
	}
	big := append(encode(t, handDoc(1)), bytes.Repeat([]byte(" "), releasefeed.MaxFeedBytes)...)
	if _, err := verifyHand(t, big); err == nil {
		t.Fatal("a feed over MaxFeedBytes verified")
	}
	if _, err := verifyHand(t, nil); err == nil {
		t.Fatal("an empty feed verified")
	}
}

// docOf is a hand-made feed of exactly these entries, in this order.
func docOf(entries ...testEntry) testDoc {
	d := handDoc(0)
	d.Releases = append([]testEntry{}, entries...)
	return d
}

// at is fixtureSigned less hours, as an entry date.
func at(hours int) string {
	return fixtureSigned.Add(-time.Duration(hours) * time.Hour).Format("2006-01-02T15:04:05Z")
}

func tagsOfFeed(f releasefeed.Feed) []string {
	out := make([]string, 0, len(f.Releases))
	for _, r := range f.Releases {
		out = append(out, r.Tag)
	}
	return out
}

// Release split: an entry of a kind this dillad does not know, or whose tag no rule of its kind matches, is skipped,
// so a newer signer can list releases an older dillad has no use for. The rest of the feed still verifies.
func TestVerifySkipsUnknownTagsAndKeepsTheRest(t *testing.T) {
	got, err := verifyHand(t, encode(t, docOf(
		testEntry{"server-v0.2.0", "server", "0.2.0", "server-v0.2.0", at(1), "notes"},
		testEntry{"mobile-v1.0.0", "server", "1.0.0", "mobile-v1.0.0", at(2), "notes"},
		testEntry{"mobile-v1.1.0", "mobile", "1.1.0", "mobile-v1.1.0", at(3), "notes"},
		testEntry{"desktop-gpui-v0.2.0-alpha.28", "desktop", "0.2.0-alpha.28", "Desktop", at(4), "notes"},
	)))
	if err != nil {
		t.Fatalf("a feed with unknown entries: %v", err)
	}
	if tags := tagsOfFeed(got); fmt.Sprint(tags) != "[server-v0.2.0 desktop-gpui-v0.2.0-alpha.28]" {
		t.Fatalf("releases = %q, want server-v0.2.0 and desktop-gpui-v0.2.0-alpha.28", tags)
	}
	if got.Skipped != 2 {
		t.Fatalf("skipped = %d, want 2", got.Skipped)
	}
	if got.Releases[0].Kind != "server" || got.Releases[0].Version != "0.2.0" || got.Releases[1].Kind != "desktop" {
		t.Fatalf("releases = %+v", got.Releases)
	}
	// Every tag format, old and new, is its kind's.
	for _, e := range []testEntry{
		{"v0.1.0-gpui17", "server", "0.1.0-gpui17", "t", at(1), ""},
		{"server-v0.2.0", "server", "0.2.0", "t", at(1), ""},
		{"server-v1.0.0", "server", "1.0.0", "t", at(1), ""},
		{"v0.1.1", "server", "0.1.1", "t", at(1), ""},
		{"server-v0.2.0-rc.1", "server", "0.2.0-rc.1", "t", at(1), ""},
		{"desktop-gpui-v0.2.0-alpha.28", "desktop", "0.2.0-alpha.28", "t", at(1), ""},
		{"desktop-v0.2.0-alpha.29", "desktop", "0.2.0-alpha.29", "t", at(1), ""},
		{"desktop-v0.2.0", "desktop", "0.2.0", "t", at(1), ""},
		{"desktop-v0.10.0", "desktop", "0.10.0", "t", at(1), ""},
		{"desktop-v1.0.0", "desktop", "1.0.0", "t", at(1), ""},
	} {
		got, err := verifyHand(t, encode(t, docOf(e)))
		if err != nil || len(got.Releases) != 1 || got.Releases[0].Tag != e.Tag || got.Releases[0].Version != e.Version {
			t.Errorf("%s: %+v, %v; want it listed", e.Tag, got.Releases, err)
		}
	}
	// A tag of the other kind, a tag no rule knows, or a version with a leading zero: skipped.
	for _, e := range []testEntry{
		{"desktop-v0.2.0-alpha.29", "server", "0.2.0-alpha.29", "t", at(1), ""},
		{"server-v0.2.0", "desktop", "0.2.0", "t", at(1), ""},
		{"desktop-gpui-v0.2.0", "server", "0.2.0", "t", at(1), ""},
		{"v0.2.0", "desktop", "0.2.0", "t", at(1), ""},
		{"desktop-v0.1.9", "desktop", "0.1.9", "t", at(1), ""},
		{"server-v0.01.0", "server", "0.01.0", "t", at(1), ""},
		// The server rules mirror ServerTag: v below 0.2.0 only, server-v from 0.2.0 on only.
		{"server-v0.1.1", "server", "0.1.1", "t", at(1), ""},
		{"server-v0.1.0-gpui17", "server", "0.1.0-gpui17", "t", at(1), ""},
		{"v0.2.0", "server", "0.2.0", "t", at(1), ""},
		{"v1.0.0", "server", "1.0.0", "t", at(1), ""},
		{"V0.2.0", "server", "0.2.0", "t", at(1), ""},
		{"server-v0.2.0", "", "0.2.0", "t", at(1), ""},
	} {
		got, err := verifyHand(t, encode(t, docOf(e)))
		if err != nil || len(got.Releases) != 0 {
			t.Errorf("%s (%q): %+v, %v; want it skipped", e.Tag, e.Kind, got.Releases, err)
		}
	}
}

// The feed's server rules and ServerTag agree: the tag ServerTag names for a release version is a server tag of that
// version, and the other prefix is none.
func TestServerTagIsTheFeedsServerTag(t *testing.T) {
	for _, v := range []string{"0.0.1", "0.1.0", "0.1.0-gpui17", "0.1.99", "0.2.0-alpha.1", "0.2.0", "0.10.3", "1.0.0", "12.3.4-rc.1"} {
		tag := releasefeed.ServerTag(v)
		got, err := verifyHand(t, encode(t, docOf(testEntry{tag, "server", v, "t", at(1), ""})))
		if err != nil || len(got.Releases) != 1 {
			t.Errorf("%s: ServerTag gives %s, which the feed reads as %+v, %v", v, tag, got.Releases, err)
		}
		other := "server-v" + v
		if tag == other {
			other = "v" + v
		}
		got, err = verifyHand(t, encode(t, docOf(testEntry{other, "server", v, "t", at(1), ""})))
		if err != nil || len(got.Releases) != 0 {
			t.Errorf("%s: the other prefix, %s, reads as %+v, %v; want it skipped", v, other, got.Releases, err)
		}
	}
}

// The order rule holds over the document, skipped entries included: a skipped entry between two out-of-order entries
// does not hide them, and an out-of-order skipped entry fails the feed too.
func TestVerifyOrderHoldsAcrossASkippedEntry(t *testing.T) {
	for name, d := range map[string]testDoc{
		"around a skipped entry": docOf(
			testEntry{"v0.1.1", "server", "0.1.1", "t", at(3), ""},
			testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(2), ""},
			testEntry{"v0.1.2", "server", "0.1.2", "t", at(1), ""},
		),
		"a skipped entry out of order": docOf(
			testEntry{"v0.1.2", "server", "0.1.2", "t", at(2), ""},
			testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(1), ""},
			testEntry{"v0.1.1", "server", "0.1.1", "t", at(3), ""},
		),
		"a tie broken against a skipped entry": docOf(
			testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(1), ""},
			testEntry{"v0.1.2", "server", "0.1.2", "t", at(1), ""},
		),
	} {
		_, err := verifyHand(t, encode(t, d))
		if err == nil || !strings.Contains(err.Error(), "newest first") {
			t.Errorf("%s: err = %v, want the newest-first error", name, err)
		}
	}
	// In order, the same entries verify.
	got, err := verifyHand(t, encode(t, docOf(
		testEntry{"v0.1.2", "server", "0.1.2", "t", at(1), ""},
		testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(2), ""},
		testEntry{"v0.1.1", "server", "0.1.1", "t", at(3), ""},
	)))
	if err != nil || fmt.Sprint(tagsOfFeed(got)) != "[v0.1.2 v0.1.1]" {
		t.Fatalf("in order: %q, %v", tagsOfFeed(got), err)
	}
}

// Every other rule still holds for a skipped entry: its title, body, date and tag are checked as any other's.
func TestASkippedEntryIsStillChecked(t *testing.T) {
	skipped := func(edit func(*testEntry)) testDoc {
		e := testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(2), ""}
		edit(&e)
		return docOf(testEntry{"v0.1.2", "server", "0.1.2", "t", at(1), ""}, e)
	}
	for name, d := range map[string]testDoc{
		"an empty title":      skipped(func(e *testEntry) { e.Title = "" }),
		"a title over 4 KiB":  skipped(func(e *testEntry) { e.Title = strings.Repeat("t", releasefeed.MaxTitleBytes+1) }),
		"a body over 64 KiB":  skipped(func(e *testEntry) { e.Body = strings.Repeat("a", 64<<10+1) }),
		"a date that is none": skipped(func(e *testEntry) { e.PublishedAt = "yesterday" }),
		"a repeated tag":      skipped(func(e *testEntry) { e.Tag = "v0.1.2" }),
	} {
		if _, err := verifyHand(t, encode(t, d)); err == nil {
			t.Errorf("%s: verified", name)
		}
	}
	e := testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(2), ""}
	if _, err := verifyHand(t, encode(t, docOf(e, e))); err == nil {
		t.Error("a repeated skipped tag verified")
	}
	if _, err := verifyHand(t, encode(t, skipped(func(*testEntry) {}))); err != nil {
		t.Fatalf("control: %v", err)
	}
}

// Electron's last beta, desktop-v0.1.0-beta.5, is never a GPUI desktop release: the desktop-v rule starts at 0.2.0.
func TestVerifyNeverListsElectronBetaAsDesktop(t *testing.T) {
	for _, e := range []testEntry{
		{"desktop-v0.1.0-beta.5", "desktop", "0.1.0-beta.5", "t", at(1), ""},
		{"desktop-v0.1.0", "desktop", "0.1.0", "t", at(1), ""},
		{"desktop-v0.0.9", "desktop", "0.0.9", "t", at(1), ""},
	} {
		got, err := verifyHand(t, encode(t, docOf(e)))
		if err != nil || len(got.Releases) != 0 {
			t.Errorf("%s: %+v, %v; want it skipped", e.Tag, got.Releases, err)
		}
	}
}

// Skipping never weakens the signature: it covers the whole document and is checked first, so a feed of only
// unknown entries is still refused unsigned, tampered or under another key.
func TestAFeedOfUnknownEntriesStillNeedsItsSignature(t *testing.T) {
	feed := encode(t, docOf(
		testEntry{"mobile-v1.0.0", "mobile", "1.0.0", "t", at(1), ""},
		testEntry{"desktop-v0.1.0-beta.5", "desktop", "0.1.0-beta.5", "t", at(2), ""},
	))
	keys := []ed25519.PublicKey{throwawayPublic(t)}
	now := fixtureSigned.Add(time.Hour)
	sig := sign(throwawayPrivate(t), feed)
	if got, err := releasefeed.Verify(feed, sig, keys, now); err != nil || len(got.Releases) != 0 {
		t.Fatalf("control: %+v, %v", got.Releases, err)
	}
	badSig := append([]byte{}, sig...)
	badSig[5] ^= 0x01
	tampered := bytes.Replace(feed, []byte("mobile-v1.0.0"), []byte("mobile-v1.0.1"), 1)
	_, other, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for name, tc := range map[string]struct{ feed, sig []byte }{
		"a bad signature":   {feed, badSig},
		"no signature":      {feed, nil},
		"a tampered feed":   {tampered, sig},
		"another key signs": {feed, sign(other, feed)},
	} {
		if _, err := releasefeed.Verify(tc.feed, tc.sig, keys, now); err == nil {
			t.Errorf("%s: verified", name)
		}
	}
}
