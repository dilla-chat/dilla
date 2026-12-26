package obs_test

import (
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"go.uber.org/zap"
	"go.uber.org/zap/zapcore"

	"github.com/dilla-chat/dilla/internal/obs"
)

// A library that logs through zap writes through the redactor: its fields are attributes, so the rules for keys, types and
// texts are the same ones.
func TestZapLoggerWritesThroughTheRedactor(t *testing.T) {
	out, row := logged(t, func(l *slog.Logger) {
		zl := obs.ZapLogger(l).Named("issuance").With(zap.String("remote_ip", "192.0.2.7"), zap.Namespace("inner"))
		zl.Warn("dial 192.0.2.7:443 failed", zap.Strings("contact", []string{"mailto:ops@example.org"}), zap.String("storage_key", "hunter2"),
			zap.Error(errors.New("read tcp 192.0.2.7:443: reset")), zap.Any("problem", struct{ Detail string }{"for ops@example.org"}),
			zap.Duration("took", 1500*time.Millisecond), zap.Int("attempt", 3), zap.Bool("staging", true), zap.Any("user_id", mustID(t, fullID)),
			zap.Stringer("peer", addrText("192.0.2.9")), zap.ByteString("stack", []byte("at 192.0.2.9")), zap.Skip(), zap.Error(nil))
	})
	for key, want := range map[string]any{
		"level": "WARN", "msg": "dial [addr] failed", "logger": "issuance", "remote_ip": "[addr]", "storage_key": "[redacted]",
		"error": "read tcp [addr]: reset", "problem": "{Detail:for [email]}", "took": float64(1500 * time.Millisecond), "attempt": float64(3),
		"staging": true, "user_id": fullID[:8], "peer": "[addr]", "stack": "at [addr]",
	} {
		if row[key] != want {
			t.Errorf("%s = %v, want %v", key, row[key], want)
		}
	}
	if contact, _ := row["contact"].([]any); len(contact) != 1 || contact[0] != "mailto:[email]" {
		t.Errorf("contact = %v", row["contact"])
	}
	for _, leak := range []string{"192.0.2", "ops@", "hunter2", fullID} {
		if strings.Contains(out, leak) {
			t.Errorf("%q reached the log: %s", leak, out)
		}
	}
	for level, want := range map[zapcore.Level]string{zap.DebugLevel: "DEBUG", zap.InfoLevel: "INFO", zap.ErrorLevel: "ERROR", zap.DPanicLevel: "ERROR"} {
		if _, row := logged(t, func(l *slog.Logger) { obs.ZapLogger(l).Log(level, "x") }); row["level"] != want {
			t.Errorf("%s arrives as %v, want %s", level, row["level"], want)
		}
	}
	if obs.ZapLogger(slog.New(slog.DiscardHandler)).Core().Enabled(zap.ErrorLevel) || obs.ZapLogger(nil).Core().Enabled(zap.ErrorLevel) {
		t.Error("a logger that discards says it is enabled")
	}
}

type addrText string

func (a addrText) String() string { return string(a) }
