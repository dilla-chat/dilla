package desktopdownload

import "testing"

func TestValidStoreURL(t *testing.T) {
	const ok = "https://apps.microsoft.com/detail/9ZZZZZZZZZZZ"
	for _, tc := range []struct {
		name, in string
		want     bool
	}{
		{"the Store page", ok, true},
		{"empty", "", false},
		{"http", "http://apps.microsoft.com/detail/9ZZZZZZZZZZZ", false},
		{"other host", "https://apps.microsoft.com.evil.example/detail/9ZZZZZZZZZZZ", false},
		{"host as userinfo", "https://apps.microsoft.com@evil.example/detail/9ZZZZZZZZZZZ", false},
		{"userinfo", "https://user@apps.microsoft.com/detail/9ZZZZZZZZZZZ", false},
		{"other site", "https://evil.example/detail/9ZZZZZZZZZZZ", false},
		{"extra path", ok + "/", false},
		{"extra path segment", ok + "/x", false},
		{"query", ok + "?x=1", false},
		{"fragment", ok + "#x", false},
		{"port", "https://apps.microsoft.com:443/detail/9ZZZZZZZZZZZ", false},
		{"lowercase id", "https://apps.microsoft.com/detail/9zzzzzzzzzzz", false},
		{"short id", "https://apps.microsoft.com/detail/9ZZZZZZZZZZ", false},
		{"long id", "https://apps.microsoft.com/detail/9ZZZZZZZZZZZ7", false},
		{"punctuation in id", "https://apps.microsoft.com/detail/9ZZZZZZZZZZ-", false},
		{"unicode lookalike in host", "https://apps.mіcrosoft.com/detail/9ZZZZZZZZZZZ", false},
		{"unicode lookalike in id", "https://apps.microsoft.com/detail/9ZZZZZZZZZZР", false},
		{"fullwidth digit in id", "https://apps.microsoft.com/detail/９ZZZZZZZZZZZ", false},
		{"trailing space", ok + " ", false},
		{"newline", ok + "\n", false},
		{"leading space", " " + ok, false},
		{"uppercase scheme", "HTTPS://apps.microsoft.com/detail/9ZZZZZZZZZZZ", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := validStoreURL(tc.in); got != tc.want {
				t.Fatalf("validStoreURL(%q) = %v, want %v", tc.in, got, tc.want)
			}
		})
	}
}
