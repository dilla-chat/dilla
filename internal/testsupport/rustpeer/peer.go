//go:build linux

package rustpeer

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"syscall"
	"testing"
	"time"

	"golang.org/x/sys/unix"
)

const (
	// exchangeTimeout bounds a peer that is alive and does not answer. One that exits is reported at once.
	exchangeTimeout = 90 * time.Second
	pollInterval    = 5 * time.Millisecond
)

// Peer is a running native_bot_group_peer_fixture. The two sides exchange files in one directory: ready.cbor once, then
// request.cbor from Go and response.cbor from Rust. Both writers publish by rename, because both readers poll for the name.
type Peer struct {
	dir  string
	cmd  *exec.Cmd
	out  bytes.Buffer  // the peer's stdout and stderr; read it only after done is closed
	done chan struct{} // closed once the process is reaped
}

// Start runs the executable BuildFixture returned, over the directory dir, and stops it when the test ends.
func Start(t testing.TB, repoRoot, fixture, dir string) *Peer {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), fixture, "--exact", "bridge_public_cbor_peer", "--nocapture")
	cmd.Dir = repoRoot
	cmd.Env = append(os.Environ(), "DILLA_NATIVE_GROUP_FIXTURE_DIR="+dir)
	p, err := start(cmd, dir)
	if err != nil {
		t.Fatalf("start Rust peer fixture: %v", err)
	}
	t.Cleanup(p.stop)
	return p
}

func start(cmd *exec.Cmd, dir string) (*Peer, error) {
	p := &Peer{dir: dir, cmd: cmd, done: make(chan struct{})}
	cmd.Stdout, cmd.Stderr = &p.out, &p.out
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	cmd.WaitDelay = 2 * time.Second // a descendant that keeps the output pipe open must not hold Wait
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	go func() {
		defer close(p.done)
		// The group goes with its leader. It is signalled between the leader's exit and its reaping: until it is reaped,
		// no other process can get its number.
		pid := cmd.Process.Pid
		for errors.Is(unix.Waitid(unix.P_PID, pid, nil, unix.WEXITED|unix.WNOWAIT, nil), unix.EINTR) {
		}
		_ = unix.Kill(-pid, unix.SIGKILL)
		_ = cmd.Wait()
	}()
	return p, nil
}

// stop kills the peer, whose process group then goes with it (start), and waits until it is reaped.
func (p *Peer) stop() {
	_ = p.cmd.Process.Kill()
	<-p.done
}

// Ready waits for the peer's opening file and returns it.
func (p *Peer) Ready(t testing.TB) []byte {
	t.Helper()
	b, err := p.await(filepath.Join(p.dir, "ready.cbor"), exchangeTimeout)
	if err != nil {
		t.Fatalf("Rust peer fixture startup: %v", err)
	}
	return b
}

// Exchange sends one request and returns the peer's answer.
func (p *Peer) Exchange(t testing.TB, request []byte) []byte {
	t.Helper()
	b, err := p.exchange(request, exchangeTimeout)
	if err != nil {
		t.Fatalf("Rust peer fixture exchange: %v", err)
	}
	return b
}

func (p *Peer) exchange(request []byte, timeout time.Duration) ([]byte, error) {
	if err := publish(filepath.Join(p.dir, "request.cbor"), request); err != nil {
		return nil, err
	}
	response := filepath.Join(p.dir, "response.cbor")
	b, err := p.await(response, timeout)
	if err != nil {
		return nil, err
	}
	return b, os.Remove(response)
}

// publish makes path appear with all of its bytes. os.WriteFile creates the file before it writes it, and a peer that
// polled in between read a truncated request, panicked, and left the test waiting for an answer.
func publish(path string, data []byte) error {
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}

// await reads path once it exists. It fails when the peer has exited without writing it, or after timeout.
func (p *Peer) await(path string, timeout time.Duration) ([]byte, error) {
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	poll := time.NewTicker(pollInterval)
	defer poll.Stop()
	for {
		// Sampled before the read: the peer exits right after its last answer, which must still be found.
		exited := false
		select {
		case <-p.done:
			exited = true
		default:
		}
		b, err := os.ReadFile(path) //nolint:gosec // G304: a name in the test's own temporary directory
		if err == nil {
			return b, nil
		}
		if !errors.Is(err, os.ErrNotExist) {
			return nil, err
		}
		if exited {
			return nil, fmt.Errorf("the peer exited (%s) before writing %s: %s",
				p.cmd.ProcessState, filepath.Base(path), failure(p.out.Bytes()))
		}
		select {
		case <-p.done:
		case <-poll.C:
		case <-deadline.C:
			return nil, fmt.Errorf("timed out after %s waiting for %s; the peer is still running", timeout, filepath.Base(path))
		}
	}
}

var (
	panicPlace = regexp.MustCompile(`panicked at ([\w./-]+\.rs:\d+:\d+):\n([^\n]*)`)
	// panicKind is the message Rust's expect and unwrap give for an error whose kind the peer can meet: dilla-core's
	// CborError and MlsError, and std's io::Error (Os). A new kind reads "unrecognised" until it is added here.
	panicKind = regexp.MustCompile(`^[^:]*: (NonMinimalInt|IndefiniteOrReserved|MapForbidden|TagForbidden|FloatForbidden|` +
		`NegativeForbidden|SimpleForbidden|TrailingBytes|Truncated|InvalidUtf8|WrongArrayLen|WrongByteLen|TypeMismatch|` +
		`IntegerOverflow|TooDeep|Protocol|Storage|Tx|OpenMls|NeedsReload|NotFound|WelcomeLabel|Os)(?:$|\(| \{)`)
)

// failure names where the peer panicked and the kind of the error, and nothing else of its output: the peer holds MLS
// keys, and a panic message can carry whatever it failed on. Only a kind on panicKind's list is printed.
func failure(out []byte) string {
	place := panicPlace.FindSubmatch(out)
	if place == nil {
		return fmt.Sprintf("no panic in its output (%d bytes withheld)", len(out))
	}
	kind := "unrecognised"
	if m := panicKind.FindSubmatch(place[2]); m != nil {
		kind = string(m[1])
	}
	return "panicked at " + string(place[1]) + ": " + kind
}
