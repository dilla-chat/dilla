package config_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/config"
)

// The releases channel plan, Task 14: [releases] feed_url is the signed releases feed dillad polls. It defaults to the
// pinned URL scripts/releases-feed.mjs publishes; an explicit "" turns the feature off; any other value must be
// https://.
const pinnedReleasesFeed = "https://dilla-chat.github.io/dilla/releases/releases.json"

// minimalTOML is resolved before any test changes directory.
var minimalTOML, _ = filepath.Abs(filepath.Join("testdata", "minimal.toml"))

func loadWithReleases(t *testing.T, table string) (*config.Config, error) {
	t.Helper()
	body, err := os.ReadFile(minimalTOML)
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	path := filepath.Join(dir, "dilla.toml")
	if err := os.WriteFile(path, append(body, []byte("\n"+table)...), 0o600); err != nil {
		t.Fatal(err)
	}
	writeSecrets(t, dir)
	t.Chdir(dir)
	return config.Load(path)
}

func TestTheReleasesFeedDefaultsToThePinnedURL(t *testing.T) {
	if got := config.Default().Releases.FeedURL; got != pinnedReleasesFeed {
		t.Fatalf("Default().Releases.FeedURL = %q", got)
	}
	c, err := loadWithReleases(t, "")
	if err != nil {
		t.Fatalf("Load: %v", err)
	}
	if c.Releases.FeedURL != pinnedReleasesFeed {
		t.Fatalf("a file without [releases] reads %q", c.Releases.FeedURL)
	}
}

func TestAnEmptyFeedURLTurnsTheFeatureOff(t *testing.T) {
	c, err := loadWithReleases(t, "[releases]\nfeed_url = \"\"\n")
	if err != nil {
		t.Fatalf("Load: %v", err)
	}
	if c.Releases.FeedURL != "" {
		t.Fatalf("an explicit empty feed_url reads %q", c.Releases.FeedURL)
	}
}

func TestAPlainHTTPFeedURLIsRefused(t *testing.T) {
	for _, bad := range []string{
		"http://dilla-chat.github.io/dilla/releases/releases.json",
		"HTTP://example.com/releases.json",
		"ftp://example.com/releases.json",
		"//example.com/releases.json",
		"releases.json",
		"https://",
		"https:///releases.json",
		"https://user:secret@example.com/releases.json",
		"https://example.com/releases.json#frag",
		"https://example.com/releases.json?x=1",
		" https://example.com/releases.json",
		"https://exa mple.com/releases.json",
	} {
		_, err := loadWithReleases(t, "[releases]\nfeed_url = \""+bad+"\"\n")
		if err == nil || !strings.Contains(err.Error(), "releases.feed_url") {
			t.Errorf("feed_url %q: err = %v, want a releases.feed_url refusal", bad, err)
		}
		if err != nil && strings.Contains(err.Error(), "secret") {
			t.Errorf("feed_url %q: the refusal echoes the URL: %v", bad, err)
		}
	}
	c, err := loadWithReleases(t, "[releases]\nfeed_url = \"https://mirror.example/dilla/releases.json\"\n")
	if err != nil {
		t.Fatalf("an https mirror: %v", err)
	}
	if c.Releases.FeedURL != "https://mirror.example/dilla/releases.json" {
		t.Fatalf("feed_url = %q", c.Releases.FeedURL)
	}
}

func TestAnUnknownReleasesKeyIsRefused(t *testing.T) {
	if _, err := loadWithReleases(t, "[releases]\nfeed = \"https://example.com\"\n"); err == nil {
		t.Fatal("an unknown [releases] key was accepted")
	}
}
