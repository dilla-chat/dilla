package desktopdownload_test

import (
	"bytes"
	"crypto/ed25519"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/desktopdownload"
)

const storePage = "https://apps.microsoft.com/detail/9ZZZZZZZZZZZ"

func alphaWin(t *testing.T, mutate func(map[string]any)) http.Handler {
	t.Helper()
	pub, priv := newKey(t)
	feed := alphaDoc(mutate)
	return channelHandler(t, desktopdownload.GPUIAlpha, &served{feed: feed, sig: sign(priv, feed)}, []ed25519.PublicKey{pub})
}

const alphaBase = "https://github.com/dilla-chat/dilla/releases/download/desktop-gpui-v" + alphaVersion + "/dilla-" + alphaVersion + "-"

func TestWinX64RedirectsToStoreWhenFeedNamesIt(t *testing.T) {
	h := alphaWin(t, func(d map[string]any) { d["windowsStore"] = storePage })
	rec := get(h, "/download/win-x64")
	if rec.Code != http.StatusFound || rec.Header().Get("Location") != storePage || rec.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("win-x64: %d %q", rec.Code, rec.Header().Get("Location"))
	}
	rec = get(h, "/download/linux-appimage")
	if rec.Code != http.StatusFound || rec.Header().Get("Location") != alphaBase+"linux-x64.AppImage" {
		t.Fatalf("linux-appimage: %d %q", rec.Code, rec.Header().Get("Location"))
	}
}

func TestWinX64ServesAssetWithoutStoreField(t *testing.T) {
	h := alphaWin(t, nil)
	rec := get(h, "/download/win-x64")
	if rec.Code != http.StatusFound || rec.Header().Get("Location") != alphaBase+"win-x64-setup.exe" {
		t.Fatalf("win-x64: %d %q", rec.Code, rec.Header().Get("Location"))
	}
}

func TestForeignStoreURLIsIgnored(t *testing.T) {
	for name, value := range map[string]any{
		"http":         "http://apps.microsoft.com/detail/9ZZZZZZZZZZZ",
		"other host":   "https://evil.example/detail/9ZZZZZZZZZZZ",
		"host suffix":  "https://apps.microsoft.com.evil.example/detail/9ZZZZZZZZZZZ",
		"userinfo":     "https://apps.microsoft.com@evil.example/detail/9ZZZZZZZZZZZ",
		"path suffix":  storePage + "/x",
		"query":        storePage + "?x=1",
		"lowercase id": "https://apps.microsoft.com/detail/9zzzzzzzzzzz",
		"lookalike":    "https://apps.mіcrosoft.com/detail/9ZZZZZZZZZZZ",
		"empty":        "",
		"number":       12,
		"object":       map[string]any{"a": 1},
		"null":         nil,
	} {
		t.Run(name, func(t *testing.T) {
			h := alphaWin(t, func(d map[string]any) { d["windowsStore"] = value })
			rec := get(h, "/download/win-x64")
			if rec.Code != http.StatusFound || rec.Header().Get("Location") != alphaBase+"win-x64-setup.exe" {
				t.Fatalf("win-x64: %d %q", rec.Code, rec.Header().Get("Location"))
			}
		})
	}
}

func TestBetaChannelIgnoresStoreField(t *testing.T) {
	pub, priv := newKey(t)
	feed := feedDoc(func(d map[string]any) { d["windowsStore"] = storePage })
	h := channelHandler(t, desktopdownload.Beta, &served{feed: feed, sig: sign(priv, feed)}, []ed25519.PublicKey{pub})
	rec := get(h, "/download/win-x64")
	want := "https://github.com/dilla-chat/dilla/releases/download/desktop-v" + version + "/dilla-" + version + "-win-x64.exe"
	if rec.Code != http.StatusFound || rec.Header().Get("Location") != want {
		t.Fatalf("beta win-x64: %d %q", rec.Code, rec.Header().Get("Location"))
	}
}

func TestRejectedStoreValueLogsTheReasonNeverTheValue(t *testing.T) {
	for name, tc := range map[string]struct {
		value  any
		reason string
	}{
		"shape": {"https://evil.example/detail/9ZZZZZZZZZZZ", "reason=shape"},
		"type":  {12, "reason=type"},
	} {
		t.Run(name, func(t *testing.T) {
			pub, priv := newKey(t)
			feed := alphaDoc(func(d map[string]any) { d["windowsStore"] = tc.value })
			var buf bytes.Buffer
			log := slog.New(slog.NewTextHandler(&buf, nil))
			srv := feedServerFor(t, &served{feed: feed, sig: sign(priv, feed)})
			ch := desktopdownload.GPUIAlpha
			ch.FeedURL = srv.URL + "/dilla/feed.json"
			h := desktopdownload.New(desktopdownload.Options{Channel: ch, Client: srv.Client(), Keys: []ed25519.PublicKey{pub}, Now: func() time.Time { return now }, Log: log})
			mux := http.NewServeMux()
			mux.Handle("GET /download/{platform}", h)
			if rec := get(mux, "/download/win-x64"); rec.Header().Get("Location") != alphaBase+"win-x64-setup.exe" {
				t.Fatalf("win-x64: %d %q", rec.Code, rec.Header().Get("Location"))
			}
			out := buf.String()
			if !strings.Contains(out, "windowsStore rejected") || !strings.Contains(out, tc.reason) {
				t.Fatalf("log lacks the reason: %q", out)
			}
			if strings.Contains(out, "evil") || strings.Contains(out, "9ZZZ") {
				t.Fatalf("log names the value: %q", out)
			}
		})
	}
}

func feedServerFor(t *testing.T, s *served) *httptest.Server {
	t.Helper()
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, ".sig") {
			_, _ = w.Write(s.sig)
			return
		}
		_, _ = w.Write(s.feed)
	}))
	t.Cleanup(srv.Close)
	return srv
}
