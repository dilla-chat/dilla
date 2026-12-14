package desktopdownload_test

import (
	"crypto/ed25519"
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/desktopdownload"
)

const storePage = "https://apps.microsoft.com/detail/9MVL8G660SP7"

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
		"http":         "http://apps.microsoft.com/detail/9MVL8G660SP7",
		"other host":   "https://evil.example/detail/9MVL8G660SP7",
		"host suffix":  "https://apps.microsoft.com.evil.example/detail/9MVL8G660SP7",
		"userinfo":     "https://apps.microsoft.com@evil.example/detail/9MVL8G660SP7",
		"path suffix":  storePage + "/x",
		"query":        storePage + "?x=1",
		"lowercase id": "https://apps.microsoft.com/detail/9mvl8g660sp7",
		"lookalike":    "https://apps.mіcrosoft.com/detail/9MVL8G660SP7",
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
