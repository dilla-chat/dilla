package server

import (
	"context"
	"log/slog"
	"slices"
	"strings"

	"go.uber.org/zap"

	"github.com/dilla-chat/dilla/internal/obs"
)

// CertLogger is the logger certmagic and acmez get: log, without what a client chose. Every certmagic value that takes a
// Logger must be given it, because certmagic's own default writes to stderr past the redactor.
//
// certmagic logs the host name of a client's hello, on a failed ACME challenge at ERROR, and its error repeats it. hosts
// are the names this instance holds certificates for: the hello's name becomes "known host" or "unknown host", a name
// under any other key stays only when it is one of hosts, and a line about an unknown one loses its error's text.
//
// What it cannot reach is certmagic's file storage, which logs a stale, empty or unrefreshable lock file with the
// package's own logger: the storage path and the instance's own name, nothing of a client's.
func CertLogger(log *slog.Logger, hosts []string) *zap.Logger {
	if log == nil {
		return obs.ZapLogger(nil)
	}
	return obs.ZapLogger(slog.New(certLog{next: log.Handler(), hosts: hosts}).With("component", "certmagic"))
}

type certLog struct {
	next    slog.Handler
	hosts   []string
	unknown bool // a bound attribute names an unknown host
}

const (
	knownHost   = "known host"
	unknownHost = "unknown host"
	withheld    = "withheld: it may name the host the client asked for"
)

func (c certLog) Enabled(ctx context.Context, l slog.Level) bool { return c.next.Enabled(ctx, l) }

func (c certLog) Handle(ctx context.Context, r slog.Record) error {
	attrs := make([]slog.Attr, 0, r.NumAttrs())
	r.Attrs(func(a slog.Attr) bool {
		attrs = append(attrs, a)
		return true
	})
	attrs, _ = c.clean(attrs)
	out := slog.NewRecord(r.Time, r.Level, r.Message, r.PC)
	out.AddAttrs(attrs...)
	return c.next.Handle(ctx, out)
}

func (c certLog) WithAttrs(attrs []slog.Attr) slog.Handler {
	attrs, unknown := c.clean(attrs)
	return certLog{next: c.next.WithAttrs(attrs), hosts: c.hosts, unknown: unknown}
}

func (c certLog) WithGroup(name string) slog.Handler {
	return certLog{next: c.next.WithGroup(name), hosts: c.hosts, unknown: c.unknown}
}

func (c certLog) clean(attrs []slog.Attr) ([]slog.Attr, bool) {
	unknown := c.unknown
	out := make([]slog.Attr, 0, len(attrs))
	for _, a := range attrs {
		switch a.Key {
		case "remote_port":
			continue
		case "server_name", "sni", "identifier", "subject", "name", "original", "domain", "dns_name":
			host := a.Value.String()
			known := slices.ContainsFunc(c.hosts, func(own string) bool { return strings.EqualFold(own, host) })
			switch {
			case host == "":
			case !known:
				a, unknown = slog.String(a.Key, unknownHost), true
			case a.Key == "server_name" || a.Key == "sni":
				a = slog.String(a.Key, knownHost)
			default:
				a = obs.OwnAddr(a.Key, host) // in acme_ip mode the name is the instance's own address
			}
		}
		out = append(out, a)
	}
	if unknown {
		for i, a := range out {
			if _, isErr := a.Value.Any().(error); isErr || a.Key == "error" {
				out[i] = slog.String(a.Key, withheld)
			}
		}
	}
	return out, unknown
}
