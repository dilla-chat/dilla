package obs_test

import (
	"errors"
	"log/slog"
	"regexp"
	"strconv"
	"strings"
	"testing"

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

// worstText is 1 MB of unit in runs that just fit under the redactor's cut, so that the most possible is masked.
func worstText(unit string) string {
	return strings.Repeat(strings.Repeat(unit, 15<<10/len(unit))+" ", 1<<20/(15<<10))
}

// A client can make a library put as much text as it likes into an error (LiveKit takes signalling messages of 2 MiB), so
// what one line costs has a bound: every text in it is cut before the masks read it. The mark a cut leaves counts the
// bytes it took from the text it was given. Nearly all of the 1 MB means that the masks had the 16 KiB before it at
// most; a cut that came after a mask would count fewer, since a mask shortens a text. TestEveryMaskIsLinear holds what
// the masks cost for that much. No clock is read here: a slow runner fails nothing.
func TestALongTextIsCutBeforeItIsMasked(t *testing.T) {
	const most = 16 << 10
	mark := regexp.MustCompile(`…\[(\d+) more bytes\]`)
	for name, unit := range crafted {
		long := worstText(unit)
		cut := func(where, out string, texts int) {
			t.Helper()
			marks := mark.FindAllStringSubmatch(out, -1)
			if len(marks) != texts {
				t.Errorf("%s: %d texts are cut in %s, want %d", name, len(marks), where, texts)
			}
			for _, m := range marks {
				if taken, err := strconv.Atoi(m[1]); err != nil || len(long)-taken > most {
					t.Errorf("%s: %d bytes were taken before the masks in %s, want all but %d of %d", name, taken, where, most, len(long))
				}
			}
			if len(out) > texts*most*5/4 {
				t.Errorf("%s: %s is %d bytes", name, where, len(out))
			}
		}
		// Seven texts. The two that are ids are shortened to their first characters and carry no mark.
		out, _ := logged(t, func(l *slog.Logger) {
			l.With("bound", long).Error(long, "s", long, "err", errors.New(long), "group_id", long, "room", long, "list", []string{long})
		})
		cut("the line", out, 5)
		cut("MaskAddrs", obs.MaskAddrs(long), 1)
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
	// Without a delimiter there is no place that is safe to cut at, so nothing is kept.
	if got := obs.Cut(strings.Repeat("å", 500), 801); got != "…[1000 more bytes]" {
		t.Errorf("Cut = %q", got)
	}
	for _, value := range []string{"203.0.113.77:51820", "[2001:db8:1:2:3:4:5:6]:443", "anna.andersson@mail.example.org", fullID} {
		for keep := 1; keep < len(value); keep++ {
			// The second stands behind a run longer than any address, email or id.
			for _, before := range []string{"peer ", "peer " + strings.Repeat("ab:-", 100)} {
				text := before + value + strings.Repeat(" z", 20<<10)
				if got := obs.Cut(text, len(before)+keep); !strings.HasPrefix(got, "peer …[") {
					t.Fatalf("cut %d bytes into %q: %q", keep, value, got)
				}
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

// The handler's own cut, at 16 KiB, at every place in an id, an email and an address: what is kept shows no more than the
// mask would.
func TestTheHandlersCutShowsNoHalfOfAValue(t *testing.T) {
	for _, value := range []string{fullID, "anna.andersson@mail.example.org", "203.0.113.77:51820", "2001:db8:1:2:3:4:5:6"} {
		for _, fill := range []string{"x ", "x:"} { // with and without a delimiter in front of the value
			for keep := 0; keep <= len(value); keep++ {
				before := strings.Repeat(fill, 8<<10)[keep:]
				_, row := logged(t, func(l *slog.Logger) { l.Info("x", "text", before+value+" and more") })
				got, _ := row["text"].(string)
				for _, leak := range []string{value[:min(9, len(value))], "anna", "203", "2001"} {
					if strings.Contains(got, leak) {
						t.Fatalf("%q cut after %d bytes behind %q: %q reached the log: …%s", value, keep, fill, leak, got[max(0, len(got)-80):])
					}
				}
			}
		}
	}
}
