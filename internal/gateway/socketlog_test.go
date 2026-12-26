package gateway

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/coder/websocket"

	"github.com/dilla-chat/dilla/internal/id"
)

// resetSocket is the server's end of a real WebSocket whose client then resets its TCP connection, and the client's
// address.
func resetSocket(t *testing.T) (sink, string) {
	t.Helper()
	accepted := make(chan *websocket.Conn, 1)
	done := make(chan struct{})
	ts := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		c, err := websocket.Accept(w, r, nil)
		if err != nil {
			t.Error(err)
			return
		}
		accepted <- c
		<-done // the connection lives as long as its handler
	}))
	t.Cleanup(ts.Close)
	t.Cleanup(func() { close(done) })
	var tcp *net.TCPConn
	client := &http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, network, addr string) (net.Conn, error) {
		c, err := (&net.Dialer{}).DialContext(ctx, network, addr)
		if err == nil {
			tcp = c.(*net.TCPConn)
		}
		return c, err
	}}}
	if _, _, err := websocket.Dial(t.Context(), ts.URL, &websocket.DialOptions{HTTPClient: client}); err != nil { //nolint:bodyclose // websocket.Dial documents that the handshake response body never needs closing
		t.Fatal(err)
	}
	peer := tcp.LocalAddr().String()
	s := newLimitedWSSink(<-accepted, 1024)
	_ = tcp.SetLinger(0)
	_ = tcp.Close()
	return s, peer
}

// The gateway's two socket lines name the error's kind. The error's own text names both addresses, which this test
// checks first: it is the reason for the rule.
func TestASocketErrorIsLoggedByItsKind(t *testing.T) {
	probe, peer := resetSocket(t)
	if _, _, err := probe.read(t.Context()); err == nil || !strings.Contains(err.Error(), peer) {
		t.Fatalf("a reset socket's read = %v, want an error naming %s", err, peer)
	}

	// Without the redactor, so that what is checked is what the gateway passes on.
	var logs syncBuffer
	log := slog.New(slog.NewJSONHandler(&logs, nil))

	h := newHarness(t)
	h.gw.opts.Log = log
	c := h.connect(t, id.New())
	reader, readPeer := resetSocket(t)
	h.gw.readLoop(t.Context(), c, reader)
	if out := logs.String(); !strings.Contains(out, `"msg":"gateway: read loop ended","err":"reset"`) || strings.Contains(out, readPeer) {
		t.Errorf("read loop: %s", out)
	}

	writeSink, writePeer := resetSocket(t)
	w := buildWriter(writeSink, writerLimits{Frames: 4, Bytes: 1 << 20, Deadline: 5 * time.Second}, h.clk, log)
	for range 100 { // the reset may arrive after the first write
		if !w.writeOne(queued{raw: []byte{0x80}, at: h.clk.Now(), size: 1}) {
			break
		}
		time.Sleep(10 * time.Millisecond)
	}
	if out := logs.String(); !strings.Contains(out, `"reason":"write: `) || strings.Contains(out, writePeer) || strings.Contains(out, "127.0.0.1") {
		t.Errorf("writer: %s", out)
	}
}

func TestSocketErrorKinds(t *testing.T) {
	op := func(err error) error {
		return fmt.Errorf("failed to read frame: %w", &net.OpError{Op: "read", Net: "tcp",
			Source: &net.TCPAddr{IP: net.IPv4(192, 0, 2, 1), Port: 443}, Addr: &net.TCPAddr{IP: net.IPv4(192, 0, 2, 7), Port: 5123}, Err: err})
	}
	for _, tc := range []struct {
		err  error
		want string
	}{
		{context.DeadlineExceeded, "timeout"}, {op(os.ErrDeadlineExceeded), "timeout"}, {op(syscall.ETIMEDOUT), "timeout"},
		{op(os.NewSyscallError("read", syscall.ECONNRESET)), "reset"}, {op(os.NewSyscallError("write", syscall.EPIPE)), "reset"},
		{io.EOF, "closed"}, {op(net.ErrClosed), "closed"}, {context.Canceled, "closed"},
		{fmt.Errorf("read: %w", websocket.CloseError{Code: websocket.StatusGoingAway, Reason: "from 192.0.2.7"}), "closed 1001"},
		{fmt.Errorf("read: %w: %w", websocket.ErrMessageTooBig, errors.New("limit 5 from 192.0.2.7")), "too_large"},
		{errors.New("anything 192.0.2.7"), "other"},
	} {
		if got := socketErrorKind(tc.err); got != tc.want {
			t.Errorf("%v = %q, want %q", tc.err, got, tc.want)
		}
	}
}
