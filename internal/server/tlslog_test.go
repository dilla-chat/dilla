package server_test

import (
	"bytes"
	"context"
	"crypto/tls"
	"errors"
	"net"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"go.uber.org/zap"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/obs"
	"github.com/dilla-chat/dilla/internal/server"
)

const (
	ownHost    = "chat.example.test"
	clientHost = "sent-by-the-client.example.net"
)

// certmagic logs through zap, by default to the process's stderr, which it takes when the program starts: past the
// redactor, with the client's address and the host name the client asked for. Whoever can reach port 443 can make it.
// This runs dillad's TLS listener in a process of its own, sends it handshakes that offer only acme-tls/1, and reads
// everything that process wrote.
func TestAFailedACMEHandshakeIsLoggedThroughTheRedactor(t *testing.T) {
	if os.Getenv("DILLA_TEST_ACME_LOG") != "" {
		serveACMEHandshakes(t)
		return
	}
	cmd := exec.CommandContext(t.Context(), os.Args[0], "-test.run=^TestAFailedACMEHandshakeIsLoggedThroughTheRedactor$")
	cmd.Env = append(os.Environ(), "DILLA_TEST_ACME_LOG=1")
	var stdout, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &stdout, &stderr
	if err := cmd.Run(); err != nil {
		t.Fatalf("%v\n%s%s", err, stdout.String(), stderr.String())
	}
	if stderr.Len() > 0 {
		t.Errorf("written to stderr past dillad's logger: %s", stderr.String())
	}
	out := stdout.String()
	if n := strings.Count(out, `"msg":"tls-alpn challenge"`); n != 2 {
		t.Errorf("%d lines for two failed challenges: %s", n, out)
	}
	for _, want := range []string{`"server_name":"unknown host"`, `"server_name":"known host"`, `"remote_addr":"[addr]"`, `"component":"certmagic"`} {
		if !strings.Contains(out, want) {
			t.Errorf("%s is missing: %s", want, out)
		}
	}
	for _, leak := range []string{"127.0.0.1", clientHost, strings.ToUpper(clientHost), "SENT-BY"} {
		if strings.Contains(out, leak) {
			t.Errorf("%q reached the log: %s", leak, out)
		}
	}
}

// serveACMEHandshakes is the child: dillad's log goes to stdout, so whatever is on stderr went past it.
func serveACMEHandshakes(t *testing.T) {
	log := obs.NewLogger(config.Log{Level: "debug", Format: "json"}, os.Stdout)
	_, cfg, err := server.BuildTLS(t.Context(), config.TLS{
		Mode: config.TLSModeACMETLSALPN, Email: "ops@example.test", Agreed: true, StorageDir: t.TempDir(),
	}, []string{ownHost}, log)
	if err != nil {
		t.Fatal(err)
	}
	raw, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	dm := server.NewDemux(raw, cfg, 5*time.Second)
	go dm.Serve()
	defer func() { _ = dm.Close() }()
	for _, host := range []string{strings.ToUpper(clientHost), ownHost} {
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		c, err := (&tls.Dialer{Config: &tls.Config{ServerName: host, NextProtos: []string{"acme-tls/1"}, MinVersion: tls.VersionTLS12}}).
			DialContext(ctx, "tcp", raw.Addr().String())
		cancel()
		if err == nil {
			_ = c.Close()
			t.Fatal("a challenge nobody started was answered")
		}
	}
}

// The lines certmagic writes while it obtains a certificate, with the fields its source gives them (acmeissuer.go,
// acmeclient.go and account.go of v0.25.6): the operator's contact address is masked, and the instance's own name, which the
// operator needs in order to know which certificate the line is about, stays.
func TestIssuanceLinesMaskTheContactAddress(t *testing.T) {
	var out bytes.Buffer
	log := server.CertLogger(obs.NewLogger(config.Log{Level: "debug", Format: "json"}, &out), []string{ownHost})
	contact := []string{"mailto:ops@example.test"}
	log.Info("creating new account because no account for configured email is known to us",
		zap.String("email", "ops@example.test"), zap.String("ca", "https://ca.example.test/directory"), zap.Error(errors.New("open x: no such file")))
	log.Info("using ACME account", zap.String("account_id", "https://ca.example.test/acct/1"), zap.Strings("account_contact", contact))
	log.Info("new ACME account registered", zap.Strings("contact", contact), zap.String("status", "valid"))
	log.Named("obtain").Info("certificate obtained successfully", zap.String("identifier", ownHost), zap.String("issuer", "ca"))
	log.Named("obtain").Error("could not get certificate from issuer", zap.String("identifier", ownHost),
		zap.Error(errors.New("HTTP 400: contact ops@example.test: "+ownHost+" at 192.0.2.7 refused")))
	got := out.String()
	for _, want := range []string{`"email":"[email]"`, `"account_contact":["mailto:[email]"]`, `"contact":["mailto:[email]"]`, `"identifier":"` + ownHost + `"`,
		`"logger":"obtain"`, `"error":"HTTP 400: contact [email]: ` + ownHost + ` at [addr] refused"`} {
		if !strings.Contains(got, want) {
			t.Errorf("%s is missing: %s", want, got)
		}
	}
	if strings.Contains(got, "ops@") || strings.Contains(got, "192.0.2") {
		t.Errorf("an address reached the log: %s", got)
	}
}

// Whatever a line of certmagic's binds or carries of the client's hello, the host the client asked for does not follow.
func TestAHostTheClientChoseIsLoggedAsAClass(t *testing.T) {
	var out bytes.Buffer
	log := server.CertLogger(obs.NewLogger(config.Log{Level: "debug", Format: "json"}, &out), []string{ownHost})
	bound := log.Named("handshake").With(zap.String("server_name", clientHost), zap.String("remote_ip", "192.0.2.7"), zap.String("remote_port", "5123"))
	bound.Error("renewing certificate", zap.Error(errors.New("no certificate for "+clientHost)))
	log.Debug("no matching certificate", zap.String("identifier", clientHost), zap.String("sni", clientHost), zap.String("subject", ownHost))
	log.Error("by a CA that names it", zap.String("sni", strings.ToUpper(ownHost)), zap.Error(errors.New("kept")))
	got := out.String()
	if strings.Contains(got, "sent-by") || strings.Contains(got, "192.0.2") || strings.Contains(got, "5123") {
		t.Errorf("the client's hello reached the log: %s", got)
	}
	for _, want := range []string{`"server_name":"unknown host"`, `"identifier":"unknown host"`, `"sni":"unknown host"`, `"subject":"` + ownHost + `"`,
		`"sni":"known host"`, `"error":"kept"`, `"error":"withheld: it may name the host the client asked for"`} {
		if !strings.Contains(got, want) {
			t.Errorf("%s is missing: %s", want, got)
		}
	}
}
