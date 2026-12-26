//go:build linux

package rustpeer

import (
	"bytes"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

// startScript runs a shell script in the peer's place, with the exchange directory as $1.
func startScript(t *testing.T, script string) *Peer {
	t.Helper()
	dir := t.TempDir()
	p, err := start(exec.CommandContext(t.Context(), "/bin/sh", "-c", script, "peer", dir), dir)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.stop)
	return p
}

// A poller must never see a request that is there but not whole. os.WriteFile rewrites the file under its name, which a
// handle on the old file shows; a rename leaves the old file as it was.
func TestARequestIsPublishedWhole(t *testing.T) {
	path := filepath.Join(t.TempDir(), "request.cbor")
	if err := os.WriteFile(path, []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	old, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = old.Close() }()
	if err := publish(path, []byte("new request")); err != nil {
		t.Fatal(err)
	}
	if b, err := io.ReadAll(old); err != nil || string(b) != "old" {
		t.Fatalf("the published file was written in place: the old handle reads %q (%v)", b, err)
	}
	if b, err := os.ReadFile(path); err != nil || string(b) != "new request" {
		t.Fatalf("published request = %q (%v)", b, err)
	}
}

func TestAPeerThatPanicsFailsTheExchangeAtOnce(t *testing.T) {
	p := startScript(t, `while [ ! -e "$1/request.cbor" ]; do sleep 0.01; done
printf "\nthread 'bridge' (7) panicked at core/tests/peer.rs:88:10:\nfixture request: Truncated(SECRETBYTES)\nnote: SECRETNOTE\n" >&2
exit 101`)
	begin := time.Now()
	_, err := p.exchange([]byte{0x80}, time.Minute)
	if err == nil {
		t.Fatal("an exchange with a dead peer succeeded")
	}
	if took := time.Since(begin); took > 30*time.Second {
		t.Fatalf("a dead peer was noticed after %s", took)
	}
	if !strings.Contains(err.Error(), "exit status 101") || !strings.HasSuffix(err.Error(), "panicked at core/tests/peer.rs:88:10: Truncated") {
		t.Fatalf("the failure does not say how the peer died: %v", err)
	}
	if strings.Contains(err.Error(), "SECRET") {
		t.Fatalf("the failure repeats the peer's output: %v", err)
	}
}

// The fixture exits right after its last answer.
func TestAnAnswerIsReadFromAPeerThatHasExited(t *testing.T) {
	p := startScript(t, `printf answer > "$1/tmp" && mv "$1/tmp" "$1/response.cbor"`)
	<-p.done
	if b, err := p.exchange([]byte{0x80}, time.Minute); err != nil || !bytes.Equal(b, []byte("answer")) {
		t.Fatalf("exchange = %q, %v", b, err)
	}
}

// The child ignores SIGTERM and holds the fifo open before it reports ready. It ends by itself after a minute, so that
// not even an interrupted run leaves it behind.
func TestStopKillsThePeersProcessGroup(t *testing.T) {
	p := startScript(t, `sh -c 'trap "" TERM; mkfifo "$1/fifo"; exec 3<>"$1/fifo"; touch "$1/ready.cbor"
exec timeout --foreground -s KILL 60 cat <&3' child "$1" & wait`)
	// A non-blocking open for writing succeeds only while the child has the fifo open.
	childAlive := func() bool {
		f, err := os.OpenFile(filepath.Join(p.dir, "fifo"), os.O_WRONLY|syscall.O_NONBLOCK, 0)
		if err != nil {
			return false
		}
		_ = f.Close()
		return true
	}
	t.Cleanup(func() {
		if childAlive() { // then its group exists too, so the number is still the peer's
			_ = syscall.Kill(-p.cmd.Process.Pid, syscall.SIGKILL)
		}
	})
	p.Ready(t)
	if !childAlive() {
		t.Fatal("the child does not hold the fifo")
	}
	p.stop()
	deadline := time.Now().Add(10 * time.Second)
	for childAlive() {
		if time.Now().After(deadline) {
			t.Fatal("a child of the peer survived stop")
		}
		time.Sleep(pollInterval)
	}
}

func TestAPanicIsReportedByPlaceAndKnownKindOnly(t *testing.T) {
	const at = "thread 'bridge' (7) panicked at core/tests/peer.rs:88:10:\n"
	for message, want := range map[string]string{
		"fixture request [op, cbor]: Truncated":                "Truncated",
		"fixture request: WrongArrayLen { expected: 2 }":       "WrongArrayLen",
		"open: Storage(Sqlite(secret))":                        "Storage",
		"message: Attack at dawn":                              "unrecognised",
		"key: QmFzZTY0c2VjcmV0":                                "unrecognised",
		"key: QmFzZTY0c2VjcmV0(":                               "unrecognised",
		"message: Truncated at dawn":                           "unrecognised",
		"message: x: Truncated":                                "unrecognised",
		"expected a KeyPackage, got Welcome(Welcome { a: 1 })": "unrecognised",
		"": "unrecognised",
	} {
		if got := failure([]byte(at + message + "\nnote: Truncated\n")); got != "panicked at core/tests/peer.rs:88:10: "+want {
			t.Errorf("failure(%q) = %q, want the kind %s", message, got, want)
		}
	}
	if got := failure([]byte("SECRET")); got != "no panic in its output (6 bytes withheld)" {
		t.Errorf("failure of an output with no panic = %q", got)
	}
}
