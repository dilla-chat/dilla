//go:build dilla_testhost

package main

import (
	"context"
	"io"
	"net/http"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/dillad/dilladtest"
	"github.com/dilla-chat/dilla/internal/releasefeed"
)

// The seam's feed is what the poller verifies: fetched over its TLS server with the client it hands dillad, and
// verified under the key it hands dillad, newest first, at the host's time.
func TestTheTestFeedVerifiesUnderItsOwnKey(t *testing.T) {
	f := newReleasesSeam().(*releasesFeed)
	f.version = "1.2.0"
	var ho dilladtest.HostOptions
	if err := f.apply(&ho); err != nil {
		t.Fatal(err)
	}
	defer f.close()
	if ho.Version != "1.2.0" || len(ho.ReleasesFeedKeys) != 1 || ho.ReleasesFeedClient == nil {
		t.Fatalf("host options: %+v", ho)
	}
	now := time.Now().Truncate(time.Second)
	const notes = "## Fixes\n\n- <b> & \"quotes\""
	entries := []feedEntry{
		{Tag: "server-v1.1.0", Kind: "server", Version: "1.1.0", Title: "dilla 1.1.0", PublishedAt: now.Add(-time.Hour).Unix(), Body: notes},
		{Tag: "desktop-gpui-v0.9.0", Kind: "desktop", Version: "0.9.0", Title: "dilla desktop 0.9.0", PublishedAt: now.Unix(), Body: ""},
	}
	if err := f.publish(entries, now); err != nil {
		t.Fatal(err)
	}
	get := func(url string) []byte {
		req, _ := http.NewRequestWithContext(context.Background(), http.MethodGet, url, nil)
		resp, err := ho.ReleasesFeedClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = resp.Body.Close() }()
		b, _ := io.ReadAll(resp.Body)
		return b
	}
	feed, err := releasefeed.Verify(get(ho.ReleasesFeedURL), get(ho.ReleasesFeedURL+".sig"), ho.ReleasesFeedKeys, now)
	if err != nil {
		t.Fatal(err)
	}
	if len(feed.Releases) != 2 || feed.Releases[0].Tag != "desktop-gpui-v0.9.0" || feed.Releases[1].Body != notes {
		t.Fatalf("feed: %+v", feed.Releases)
	}
}
