package server

import (
	"bytes"
	"crypto/tls"
	"crypto/x509"
	"io"
	"log"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/obs"
)

type lockedBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

// net/http reports a failed TLS handshake with the client's address. It goes to the server's ErrorLog, and with none to
// the log package, which writes past dillad's redactor.
func TestATLSHandshakeFailureIsOneRedactedLine(t *testing.T) {
	var std, ours lockedBuffer
	old, flags := log.Writer(), log.Flags()
	log.SetOutput(&std)
	t.Cleanup(func() { log.SetOutput(old); log.SetFlags(flags) })

	ts := httptest.NewUnstartedServer(http.NotFoundHandler())
	ts.Config = NewHTTPServer(http.NotFoundHandler(), config.Default(), obs.NewLogger(config.Log{Format: "json"}, &ours))
	ts.StartTLS()
	defer ts.Close()

	c, err := (&net.Dialer{}).DialContext(t.Context(), "tcp", ts.Listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	client := tls.Client(c, &tls.Config{RootCAs: x509.NewCertPool(), ServerName: "chat.example.test", MinVersion: tls.VersionTLS12})
	if err := client.HandshakeContext(t.Context()); err == nil {
		t.Fatal("the handshake succeeded without the server's root")
	}
	_ = c.Close()
	for end := time.Now().Add(5 * time.Second); ours.String() == "" && std.String() == "" && time.Now().Before(end); {
		time.Sleep(5 * time.Millisecond)
	}
	if out := ours.String(); strings.Count(out, "\n") != 1 || !strings.Contains(out, `"msg":"http: TLS handshake error from [addr]: `) ||
		strings.Contains(out, "127.0.0.1") {
		t.Errorf("dillad's log: %q", out)
	}
	if std.String() != "" {
		t.Errorf("the log package got a line: %q", std.String())
	}
}

// pion builds its lines from the client's and the peer's addresses. The adapter masks them itself: this logger has no
// redactor.
func TestTheRelaysPionLinesCarryNoAddress(t *testing.T) {
	var out bytes.Buffer
	l := slogFactory{log: slog.New(slog.NewJSONHandler(&out, &slog.HandlerOptions{Level: slog.LevelDebug}))}.NewLogger("turn")
	client := &net.UDPAddr{IP: net.IPv4(192, 0, 2, 7), Port: 5123}
	peer := &net.UDPAddr{IP: net.ParseIP("2001:db8::7"), Port: 443}
	l.Infof("No Permission or Channel exists for %v on allocation %v", client, peer)
	l.Errorf("Failed to remove ChannelBind for %v %x %v", 0x4000, client, peer)
	l.Warnf("read: %v", &net.OpError{Op: "read", Net: "udp", Source: client, Addr: peer, Err: io.EOF})
	l.Debugf("plain %d", 7)
	l.Error("closing 192.0.2.7:5123")
	l.Info("i 192.0.2.7")
	l.Warn("w 192.0.2.7")
	l.Debug("d 192.0.2.7")
	got := out.String()
	for _, leak := range []string{"192.0.2", "2001:db8", "3139322e", "5123"} { // 3139322e is "192." as %x prints it
		if strings.Contains(got, leak) {
			t.Errorf("%q reached the log: %s", leak, got)
		}
	}
	for _, kept := range []string{"No Permission or Channel exists for [addr] on allocation [addr]", "read udp [addr]->[addr]: EOF", "plain 7", "closing [addr]"} {
		if !strings.Contains(got, kept) {
			t.Errorf("%q is missing: %s", kept, got)
		}
	}
}
