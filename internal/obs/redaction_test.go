package obs_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/netip"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/obs"
)

const (
	fullID  = "0123456789abcdef0123456789abcdef"
	otherID = "fedcba9876543210fedcba9876543210"
)

func mustID(t *testing.T, s string) id.ID {
	t.Helper()
	v, err := id.Parse(s)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

// logged is the one JSON line write makes through dillad's logger, whole and decoded.
func logged(t *testing.T, write func(*slog.Logger)) (string, map[string]any) {
	t.Helper()
	var buf bytes.Buffer
	write(obs.NewLogger(config.Log{Level: "debug", Format: "json"}, &buf))
	out := strings.TrimSpace(buf.String())
	var row map[string]any
	if err := json.Unmarshal([]byte(out), &row); err != nil {
		t.Fatalf("not one JSON line: %v: %s", err, out)
	}
	return out, row
}

// sixteen is an id type that is not id.ID and has no String method.
type sixteen [16]byte

// lazyID is an id behind a slog.LogValuer.
type lazyID struct{ v id.ID }

func (l lazyID) LogValue() slog.Value { return slog.AnyValue(l.v) }

type member struct{ User id.ID }

// private holds an id where fmt cannot call its String method.
type private struct {
	user id.ID
	name string
}

// The text format writes a struct by its fields, unexported ones too, and fmt prints an id there as sixteen numbers.
func TestAnIDInAnUnexportedFieldIsCutToo(t *testing.T) {
	for _, format := range []string{"text", "json"} {
		var buf bytes.Buffer
		obs.NewLogger(config.Log{Format: format}, &buf).Info("x", "who", private{user: mustID(t, fullID), name: "kept"})
		if out := buf.String(); strings.Contains(out, "1 35 69") || format == "text" && !strings.Contains(out, "{user:01234567 name:kept}") {
			t.Errorf("%s: %s", format, out)
		}
	}
}

// An identifier is its first eight hex characters whatever its type, its key and its depth: the same eight the API's
// and the CLI's 32-character form begins with, and the same eight a string under an *_id key is cut to.
func TestAnIdentifierIsShortWhateverItsTypeKeyOrDepth(t *testing.T) {
	v := mustID(t, fullID)
	out, row := logged(t, func(l *slog.Logger) {
		l.With("bound", v).Info("ids", "user", v, "device_id", &v, "raw", [16]byte(v), "slice", v[:], "named", sixteen(v), "lazy", lazyID{v},
			"user_string", v.String(), "group_id", v.String(), "devices", []id.ID{v, mustID(t, otherID)}, "none", []id.ID{},
			"in_a_struct", member{v}, "nobody", (*id.ID)(nil),
			slog.Group("inner", slog.Any("actor", v), slog.Group("deeper", slog.Any("target", v))))
	})
	for _, k := range []string{"bound", "user", "device_id", "raw", "slice", "named", "lazy", "user_string", "group_id"} {
		if row[k] != fullID[:8] {
			t.Errorf("%s = %v, want %s", k, row[k], fullID[:8])
		}
	}
	if got := fmt.Sprint(row["devices"], row["none"], row["nobody"]); got != "[01234567 fedcba98] [] <nil>" {
		t.Errorf("devices, none, nobody = %s", got)
	}
	inner, _ := row["inner"].(map[string]any)
	deeper, _ := inner["deeper"].(map[string]any)
	if inner["actor"] != fullID[:8] || deeper["target"] != fullID[:8] {
		t.Errorf("grouped ids = %v", inner)
	}
	if strings.Contains(out, fullID[:9]) || strings.Contains(out, "1,35,69") {
		t.Errorf("a full identifier reached the log: %s", out)
	}
}

// realNetError is the error a server's read of a client's reset connection gives: a *net.OpError with both addresses. It comes with the client's address.
func realNetError(t *testing.T) (string, error) {
	t.Helper()
	ln, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = ln.Close() }()
	c, err := (&net.Dialer{}).DialContext(t.Context(), "tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	peer := c.LocalAddr().String()
	s, err := ln.Accept()
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	_ = c.(*net.TCPConn).SetLinger(0)
	_ = c.Close()
	_ = s.SetReadDeadline(time.Now().Add(5 * time.Second))
	_, err = s.Read(make([]byte, 1))
	var op *net.OpError
	if !errors.As(err, &op) || !strings.Contains(err.Error(), peer) {
		t.Fatalf("the read gave %v, not an OpError naming %s", err, peer)
	}
	return peer, err
}

func TestARealNetworkErrorIsLoggedWithoutItsAddresses(t *testing.T) {
	peer, err := realNetError(t)
	out, _ := logged(t, func(l *slog.Logger) {
		l.Warn("as a value", "err", err, "text", err.Error(), "wrapped", fmt.Errorf("gateway: %w", err))
	})
	if strings.Contains(out, "127.0.0.1") || strings.Contains(out, peer) {
		t.Errorf("a peer address reached the log: %s", out)
	}
	if strings.Count(out, "read tcp [addr]->[addr]: read: connection reset by peer") != 3 {
		t.Errorf("the rest of the error's text is gone: %s", out)
	}
}

// quietAddr is a struct whose text hides the address its JSON form carries.
type quietAddr struct{ Remote string }

func (quietAddr) String() string { return "peer" }

func TestAddressesAreMaskedInEveryShape(t *testing.T) {
	out, _ := logged(t, func(l *slog.Logger) {
		l.Error("accept from 192.0.2.7:5123 failed",
			"err", errors.New("read tcp 192.0.2.7:5123->[2001:db8::1]:443: i/o timeout"),
			"text", "198.51.100.4", "v6", "2001:db8::7", "mapped", "::ffff:203.0.113.7", "zone", "fe80::1%eth0",
			"full", "2001:db8:1:2:3:4:5:6", "addr", netip.MustParseAddr("192.0.2.9"),
			"port", netip.MustParseAddrPort("[2001:db8::9]:443"), "tcp", &net.TCPAddr{IP: net.ParseIP("192.0.2.10"), Port: 9},
			"list", []string{"192.0.2.11", "kept"}, "errs", []error{errors.New("dial 192.0.2.12:1")},
			"map", map[string]string{"peer": "192.0.2.13"}, "quiet", quietAddr{"192.0.2.14"})
	})
	for _, leak := range []string{"192.0.2", "198.51.100", "203.0.113", "2001:", "db8", "fe80", "eth0", "ffff", "5123", ":443"} {
		if strings.Contains(out, leak) {
			t.Errorf("%q reached the log: %s", leak, out)
		}
	}
	for _, kept := range []string{"accept from [addr] failed", "read tcp [addr]->[addr]: i/o timeout", "kept"} {
		if !strings.Contains(out, kept) {
			t.Errorf("%q is missing: %s", kept, out)
		}
	}
}

// An error's text can carry an id or a digest in hex ("revoked device … in group …"): a run of 32 or more hex
// characters keeps its first eight.
func TestALongHexRunIsCut(t *testing.T) {
	digest := fullID + otherID
	out, row := logged(t, func(l *slog.Logger) {
		l.Error("group "+fullID, "err", fmt.Errorf("revoked device %s in group %s, digest %s", fullID, otherID, digest))
	})
	if row["msg"] != "group 01234567" || row["err"] != "revoked device 01234567 in group fedcba98, digest 01234567" {
		t.Errorf("hex runs are not cut to eight characters: %s", out)
	}
}

func TestSecretKeysStayRedactedWhateverTheirValue(t *testing.T) {
	out, row := logged(t, func(l *slog.Logger) {
		l.Info("x", "token", "hunter2", "session_token", mustID(t, fullID), "key", []byte("hunter2"), "secret", errors.New("hunter2"),
			slog.Group("password", "value", "hunter2"))
	})
	for _, k := range []string{"token", "session_token", "key", "secret", "password"} {
		if row[k] != "[redacted]" {
			t.Errorf("%s = %v", k, row[k])
		}
	}
	if strings.Contains(out, "hunter2") || strings.Contains(out, fullID[:8]) {
		t.Errorf("a secret reached the log: %s", out)
	}
}

type state uint8

func (s state) String() string { return "state-" + fmt.Sprint(uint8(s)) }

// What is not an address and not an id is untouched, byte for byte, in both formats.
func TestOrdinaryValuesAreUntouched(t *testing.T) {
	at := time.Date(2026, 12, 25, 10, 22, 31, 0, time.UTC)
	attrs := []any{
		"version", "0.5.4", "tag", "server-v0.5.4", "duration", "1.5s", "clock", "10:22:31", "bracketed", "[10:22:31]",
		"stamp", "2026-12-25T10:22:31Z", "route", "GET /v1/communities/{id}/members/{user_id}", "path", "std::io::Error at core::default::def",
		"scope", "[youtube:search]", "ratio", "1:2:3:4", "commit", "8455c2ecb", "sentence", "a: b: c: d. e. f.",
		"code", "E_NOT_FOUND", "n", 12, "u", uint64(7), "f", 1.25, "ok", true, "took", 1500 * time.Millisecond, "at", at,
		"err", errors.New("sqlite: database is locked (5)"), "eof", io.EOF, "nil", nil, "names", []string{"a", "b"},
		"counts", map[string]int{"a": 1}, "enum", state(3), "bytes", []byte("abc"), "shape", struct{ A, B int }{1, 2},
	}
	for _, format := range []string{"json", "text"} {
		var want, got bytes.Buffer
		opts := &slog.HandlerOptions{ReplaceAttr: func(_ []string, a slog.Attr) slog.Attr { return a }}
		var plain slog.Handler = slog.NewJSONHandler(&want, opts)
		if format == "text" {
			plain = slog.NewTextHandler(&want, opts)
		}
		r := slog.NewRecord(at, slog.LevelInfo, "started 0.5.4 at 10:22:31", 0)
		r.Add(attrs...)
		if err := plain.Handle(context.Background(), r); err != nil {
			t.Fatal(err)
		}
		if err := obs.NewLogger(config.Log{Format: format}, &got).Handler().Handle(context.Background(), r); err != nil {
			t.Fatal(err)
		}
		if got.String() != want.String() {
			t.Errorf("%s:\n got %s\nwant %s", format, got.String(), want.String())
		}
	}
}

// nilError panics when a typed nil pointer is asked for its text.
type nilError struct{ msg string }

func (e *nilError) Error() string { return e.msg }

func TestATypedNilErrorDoesNotPanicTheLogger(t *testing.T) {
	var e *nilError
	out, _ := logged(t, func(l *slog.Logger) { l.Error("x", "err", e) })
	if !strings.Contains(out, `"msg":"x"`) {
		t.Errorf("the line is lost: %s", out)
	}
}

// The instance's own addresses are an operator's to read: they are logged through OwnAddr, or config.Redacted. The same
// address under the same key without it is masked, so the exception is the call's and not the key's.
func TestTheInstancesOwnAddressIsKeptOnlyWhenTheCallSaysSo(t *testing.T) {
	c := config.Default()
	c.Server.Listen = "192.0.2.1:443"
	_, row := logged(t, func(l *slog.Logger) {
		l.With(obs.OwnAddr("bound", "192.0.2.1:3478")).Info("starting", obs.OwnAddr("relay_ip", "2001:db8::1"),
			"node_ip", "192.0.2.1", slog.Any("config", c.Redacted()))
	})
	cfg, _ := row["config"].(map[string]any)
	if row["bound"] != "192.0.2.1:3478" || row["relay_ip"] != "2001:db8::1" || cfg["listen"] != "192.0.2.1:443" {
		t.Errorf("an own address was masked: %v", row)
	}
	if row["node_ip"] != "[addr]" {
		t.Errorf("an address that no call vouches for was kept: %v", row)
	}
}

func TestStdLoggerWritesThroughTheRedactor(t *testing.T) {
	out, row := logged(t, func(l *slog.Logger) {
		obs.StdLogger(l).Printf("http: TLS handshake error from %s: EOF", "192.0.2.7:5123")
	})
	if row["msg"] != "http: TLS handshake error from [addr]: EOF" || row["level"] != "WARN" {
		t.Errorf("line = %s", out)
	}
	obs.StdLogger(nil).Print("nobody reads this")
}

func TestMaskAddrs(t *testing.T) {
	for in, want := range map[string]string{
		"192.0.2.7": "[addr]", "192.0.2.7:5123": "[addr]", "from 192.0.2.7:5123: EOF": "from [addr]: EOF",
		"[2001:db8::1]:443": "[addr]", "[fe80::1%eth0]:443": "[addr]", "[fe80::1%br-lan]:443": "[addr]", "::1": "[addr]", "peer=2001:db8::1,": "peer=[addr],",
		"2001:db8::1:51820": "[addr]", "[::ffff:192.0.2.1]:80": "[addr]", "[192.0.2.7:5123]": "[[addr]]",
		"udp4 192.0.2.7:5123-198.51.100.4:3478": "udp4 [addr]-[addr]", "192.0.2.7.": "[addr].",
		"2001:db8:1:2:3:4:5:6": "[addr]", "core::default 192.0.2.7": "core::default [addr]", "1.2.3.4": "[addr]",
		"0.5.4": "0.5.4", "v0.5.4-rc.1": "v0.5.4-rc.1", "1.5s": "1.5s", "10:22:31": "10:22:31", "[10:22:31]": "[10:22:31]",
		"std::io::Error": "std::io::Error", "core::default": "core::default", "a::": "[addr]", "::": "::", "": "",
		"2026-12-25T10:22:31.123+01:00": "2026-12-25T10:22:31.123+01:00", "GET /v1/communities/{id}": "GET /v1/communities/{id}",
	} {
		if got := obs.MaskAddrs(in); got != want {
			t.Errorf("MaskAddrs(%q) = %q, want %q", in, got, want)
		}
	}
}

// The pass that decides whether the pattern runs never decides against an address the pattern would find.
func FuzzMaskAddrs(f *testing.F) {
	f.Add("read tcp ", byte(7), uint16(5123), ": EOF")
	f.Fuzz(func(t *testing.T, before string, last byte, port uint16, after string) {
		for _, a := range []netip.Addr{netip.AddrFrom4([4]byte{192, 0, 2, last}),
			netip.AddrFrom16([16]byte{0x20, 1, 0xd, 0xb8, 15: last}), netip.AddrFrom16([16]byte{0x20, 1, 0xd, 0xb8, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, last})} {
			addr := netip.AddrPortFrom(a, port).String()
			if got := obs.MaskAddrs(before + addr + after); strings.Contains(got, a.String()) && !strings.Contains(before+after, a.String()) {
				t.Errorf("%q: the address is still in %q", before+addr+after, got)
			}
		}
	})
}
