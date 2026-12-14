package desktopdownload

import "testing"

func TestValidStoreURL(t *testing.T) {
	const ok = "https://apps.microsoft.com/detail/9MVL8G660SP7"
	for _, tc := range []struct {
		name, in string
		want     bool
	}{
		{"the Store page", ok, true},
		{"empty", "", false},
		{"http", "http://apps.microsoft.com/detail/9MVL8G660SP7", false},
		{"other host", "https://apps.microsoft.com.evil.example/detail/9MVL8G660SP7", false},
		{"host as userinfo", "https://apps.microsoft.com@evil.example/detail/9MVL8G660SP7", false},
		{"userinfo", "https://user@apps.microsoft.com/detail/9MVL8G660SP7", false},
		{"other site", "https://evil.example/detail/9MVL8G660SP7", false},
		{"extra path", ok + "/", false},
		{"extra path segment", ok + "/x", false},
		{"query", ok + "?x=1", false},
		{"fragment", ok + "#x", false},
		{"port", "https://apps.microsoft.com:443/detail/9MVL8G660SP7", false},
		{"lowercase id", "https://apps.microsoft.com/detail/9mvl8g660sp7", false},
		{"short id", "https://apps.microsoft.com/detail/9MVL8G660SP", false},
		{"long id", "https://apps.microsoft.com/detail/9MVL8G660SP77", false},
		{"punctuation in id", "https://apps.microsoft.com/detail/9MVL8G660S-7", false},
		{"unicode lookalike in host", "https://apps.mіcrosoft.com/detail/9MVL8G660SP7", false},
		{"unicode lookalike in id", "https://apps.microsoft.com/detail/9MVL8G660SР7", false},
		{"fullwidth digit in id", "https://apps.microsoft.com/detail/９MVL8G660SP7", false},
		{"trailing space", ok + " ", false},
		{"newline", ok + "\n", false},
		{"leading space", " " + ok, false},
		{"uppercase scheme", "HTTPS://apps.microsoft.com/detail/9MVL8G660SP7", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := validStoreURL(tc.in); got != tc.want {
				t.Fatalf("validStoreURL(%q) = %v, want %v", tc.in, got, tc.want)
			}
		})
	}
}
