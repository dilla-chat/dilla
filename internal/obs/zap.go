package obs

import (
	"context"
	"io"
	"log/slog"

	"go.uber.org/zap"
	"go.uber.org/zap/zapcore"
)

// ZapLogger is l for a library that only takes a zap logger. Each zap field becomes a slog attribute under its own key,
// so the redactor's rules for keys, types and texts apply to it. Without one such a library writes to stderr with zap's
// own encoder, past the redactor. A nil l discards everything.
func ZapLogger(l *slog.Logger) *zap.Logger {
	if l == nil {
		return zap.NewNop()
	}
	// ErrorOutput is where zap reports that a line could not be written: stderr unless it is set.
	return zap.New(zapCore{l.Handler()}, zap.ErrorOutput(zapcore.AddSync(io.Discard)))
}

type zapCore struct{ h slog.Handler }

func (c zapCore) Enabled(l zapcore.Level) bool {
	return c.h.Enabled(context.Background(), slogLevel(l))
}

func (c zapCore) With(fields []zapcore.Field) zapcore.Core {
	return zapCore{c.h.WithAttrs(zapAttrs(fields))}
}

func (c zapCore) Check(e zapcore.Entry, ce *zapcore.CheckedEntry) *zapcore.CheckedEntry {
	if c.Enabled(e.Level) {
		return ce.AddCore(e, c)
	}
	return ce
}

func (c zapCore) Write(e zapcore.Entry, fields []zapcore.Field) error {
	r := slog.NewRecord(e.Time, slogLevel(e.Level), e.Message, e.Caller.PC)
	if e.LoggerName != "" {
		r.AddAttrs(slog.String("logger", e.LoggerName))
	}
	r.AddAttrs(zapAttrs(fields)...)
	return c.h.Handle(context.Background(), r)
}

func (zapCore) Sync() error { return nil }

func slogLevel(l zapcore.Level) slog.Level {
	switch {
	case l < zapcore.InfoLevel:
		return slog.LevelDebug
	case l == zapcore.InfoLevel:
		return slog.LevelInfo
	case l == zapcore.WarnLevel:
		return slog.LevelWarn
	}
	return slog.LevelError
}

// zapAttrs is fields as attributes. A namespace is left out: its fields stand beside the others.
func zapAttrs(fields []zapcore.Field) []slog.Attr {
	out := make([]slog.Attr, 0, len(fields))
	for _, f := range fields {
		switch f.Type {
		case zapcore.SkipType, zapcore.NamespaceType:
			continue
		case zapcore.ErrorType, zapcore.ReflectType:
			out = append(out, slog.Any(f.Key, f.Interface)) // as it is, for the redactor to read by its type
			continue
		default:
		}
		// zap's own reading of the field, which is one value under its key, or several for an inlined object.
		m := zapcore.NewMapObjectEncoder()
		f.AddTo(m)
		for key, v := range m.Fields {
			if list, ok := v.([]any); ok {
				v = textList(list)
			}
			out = append(out, slog.Any(key, v))
		}
	}
	return out
}

// textList is list as a []string when it holds only strings, which the redactor cleans one by one.
func textList(list []any) any {
	out := make([]string, len(list))
	for i, v := range list {
		s, ok := v.(string)
		if !ok {
			return list
		}
		out[i] = s
	}
	return out
}
