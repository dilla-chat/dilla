package obs_test

import (
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/obs"
)

// crafted are texts that make a backtracking or rescanning mask slow: each is one long run the pattern has to try at
// every place. The first is the one a call member could send in an SDP.
var crafted = map[string]string{
	"groups":   "1:",
	"colons":   ":",
	"doubled":  "1::",
	"brackets": "[1:1:1:1:1",
	"zones":    "::1%a",
	"dots":     "1.1.1.1.",
	"emails":   "a@a.aa.1.1",
	"ats":      "a@",
	"locals":   "a.",
	"hex":      "0123456789abcdef",
	"plain":    "x ",
}

// A client can make a library put as much text as it likes into an error (LiveKit takes signalling messages of 2 MiB), so
// what one line costs has a bound. One text of 1 MB takes at most 5 ms here (BenchmarkWorstText) and a line of seven of
// them 30 ms; under the race detector 700 ms, which is what the limit is for. The mask this replaced took seconds for
// 64 KB and grew with the square: minutes for this test.
func TestALongTextIsCutBeforeItIsMasked(t *testing.T) {
	const limit = 2 * time.Second
	for name, unit := range crafted {
		long := strings.Repeat(unit, 1<<20/len(unit))
		start := time.Now()
		out, _ := logged(t, func(l *slog.Logger) {
			l.With("bound", long).Error(long, "s", long, "err", errors.New(long), "group_id", long, "room", long, "list", []string{long})
		})
		if took := time.Since(start); took > limit {
			t.Errorf("%s: a line of 1 MB texts took %s", name, took)
		}
		if len(out) > 8*20<<10 {
			t.Errorf("%s: the line is %d bytes", name, len(out))
		}
		start = time.Now()
		obs.MaskAddrs(long)
		if took := time.Since(start); took > limit {
			t.Errorf("%s: MaskAddrs took %s for 1 MB", name, took)
		}
	}
}

// A cut text says so and by how much, and the cut never leaves the first half of an address, an email or an id behind.
func TestCut(t *testing.T) {
	if got := obs.Cut("short", 5); got != "short" {
		t.Errorf("Cut = %q", got)
	}
	if got := obs.Cut("one two three", 9); got != "one two …[5 more bytes]" {
		t.Errorf("Cut = %q", got)
	}
	// Nothing to go back to within reach: the cut falls between two characters.
	if got, want := obs.Cut(strings.Repeat("å", 500), 801), strings.Repeat("å", 400)+"…[200 more bytes]"; got != want {
		t.Errorf("Cut = %q", got)
	}
	for _, value := range []string{"203.0.113.77:51820", "[2001:db8:1:2:3:4:5:6]:443", "anna.andersson@mail.example.org", fullID} {
		for keep := 1; keep < len(value); keep++ {
			const before = "peer "
			text := before + value + strings.Repeat(" z", 20<<10)
			if got := obs.Cut(text, len(before)+keep); !strings.HasPrefix(got, before+"…[") {
				t.Fatalf("cut %d bytes into %q: %q", keep, value, got)
			}
		}
	}
	_, row := logged(t, func(l *slog.Logger) { l.Info("x", "text", strings.Repeat("word ", 10<<10)) })
	if s, _ := row["text"].(string); !strings.HasSuffix(s, " more bytes]") {
		t.Errorf("a cut value does not say so: …%s", s[max(0, len(s)-40):])
	}
}

func TestEmailsAreMasked(t *testing.T) {
	for in, want := range map[string]string{
		"anna@example.org":                    "[email]",
		"mailto:anna@example.org":             "mailto:[email]",
		"[mailto:anna.b+x@mail.example.org]":  "[mailto:[email]]",
		"contact <anna@example.org>, retry.":  "contact <[email]>, retry.",
		`{"email":"anna@example.org"}`:        `{"email":"[email]"}`,
		"anna@example.org.":                   "[email].",
		"?login=anna%40example.org&x=1":       "?login=[email]&x=1",
		"åsa@exempel.example":                 "[email]",
		"anna@sub.xn--exmple-cua.org: denied": "[email]: denied",
		// A password in a URL with a dotted host looks like the start of an email, and is better gone too.
		"postgres://dilla:hunter2@db.example.org:5432/dilla": "postgres://dilla:[email]:5432/dilla",
		// Not an email: a host without a dot, a user at an address, an scp-style git remote, a module version, a unit.
		"failed to connect to `user=dilla database=dilla`: dilla@localhost: refused": "failed to connect to `user=dilla database=dilla`: dilla@localhost: refused",
		"dilla@192.0.2.7: refused":                   "dilla@[addr]: refused",
		"git@github.com:dilla-chat/dilla.git":        "git@github.com:dilla-chat/dilla.git",
		"golang.org/x/net@v0.30.0/http2":             "golang.org/x/net@v0.30.0/http2",
		"github.com/a/b@v0.0.0-20240101-abcdefabcde": "github.com/a/b@v0.0.0-20240101-abcdefabcde",
		"dillabot@main.service: start":               "dillabot@main.service: start",
		"@everyone and a @ b.org, x@":                "@everyone and a @ b.org, x@",
	} {
		_, row := logged(t, func(l *slog.Logger) { l.Error(in, "s", in, "err", errors.New(in), "list", []string{in}) })
		if row["msg"] != want || row["s"] != want || row["err"] != want || row["list"].([]any)[0] != want {
			t.Errorf("%q\n got %v\nwant %q", in, row, want)
		}
	}
}
