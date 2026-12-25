package obs_test

import (
	"errors"
	"io"
	"log/slog"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/obs"
)

// BenchmarkLogLine is the cost of one line through the logger. "request" is server.RequestLog's line, which every
// HTTP request writes: it is the one that has to stay cheap.
func BenchmarkLogLine(b *testing.B) {
	log := obs.NewLogger(config.Log{Level: "info", Format: "json"}, io.Discard)
	user, group := id.New(), id.New()
	plain := errors.New("sqlite: database is locked (5) (SQLITE_BUSY)")
	addressed := errors.New("read tcp 192.0.2.7:5123->198.51.100.4:443: read: connection reset by peer")
	stack := strings.Repeat("net/http.(*conn).serve(0xc000170000, {0x1a2b3c0, 0xc0000b8000})\n\t/usr/local/go/src/net/http/server.go:2092 +0x5d0\n", 20)
	for name, line := range map[string]func(){
		"request": func() {
			log.Info("http", "method", "GET", "route", "GET /v1/communities/{id}/members/{user_id}", "status", 200,
				"bytes", int64(5120), "duration_ms", int64(12))
		},
		"ids":       func() { log.Info("group", "group", group, "user", user, "epoch", uint64(7)) },
		"id_string": func() { log.Info("group", "group_id", group.String()) },
		"error":     func() { log.Error("api: store fault", "err", plain) },
		"address":   func() { log.Error("api: network fault", "err", addressed) },
		"stack":     func() { log.Error("panic in handler", slog.String("stack", stack)) },
	} {
		b.Run(name, func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				line()
			}
		})
	}
}

// BenchmarkWorstText is the most one text of a line can cost: 1 MB that the masks have to try at every place.
func BenchmarkWorstText(b *testing.B) {
	log := obs.NewLogger(config.Log{Level: "info", Format: "json"}, io.Discard)
	for name, unit := range crafted {
		err := errors.New(strings.Repeat(unit, 1<<20/len(unit)))
		b.Run(name, func(b *testing.B) {
			for b.Loop() {
				log.Error("x", "err", err)
			}
		})
	}
}
