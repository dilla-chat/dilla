package music_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"sort"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	music "github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/encode"
)

// v0.1.0-bot2.4: the playback-ended line carries a fixed verdict decided inside the Bot, never the duration.

// positionPlayback is a pausable playback that reports a fixed position at its end.
type positionPlayback struct {
	supervisorPlayback
	positionMS int64
}

func (p *positionPlayback) Pause()            {}
func (p *positionPlayback) Resume() error     { return nil }
func (p *positionPlayback) PositionMS() int64 { return p.positionMS }

type positionStarter struct {
	itemStarter
	positionMS int64
}

func (s *positionStarter) Start(ctx context.Context, t music.Track) (music.Playback, error) {
	_ = music.StartStage(ctx, "published", nil)
	p := &positionPlayback{supervisorPlayback: supervisorPlayback{done: make(chan struct{})}, positionMS: s.positionMS}
	s.mu.Lock()
	s.playbacks[t.ID] = &p.supervisorPlayback
	s.mu.Unlock()
	return p, nil
}

func TestPlaybackEndVerdicts(t *testing.T) {
	const duration = int64(98000)
	cases := []struct {
		name     string
		position int64
		err      error
		detail   string
		advances bool
	}{
		{"a stream cut at the duration minus 1 s is the end", duration - 1000, fmt.Errorf("%w: Ogg packet", encode.ErrInvalidOpus), "eof", true},
		{"a deadline near the end stays invalid", duration - 1000, context.DeadlineExceeded, "invalid", false},
		{"an unclassified error near the end stays invalid", duration - 1000, errors.New("encoder stopped"), "invalid", false},
		{"a clean end is eof", duration - 1000, nil, "eof", true},
		{"an early error is invalid", duration / 2, fmt.Errorf("%w: Ogg packet", encode.ErrInvalidOpus), "invalid", false},
		{"a cancelled end", duration / 2, context.Canceled, "cancelled", false},
		{"a connection end", duration / 2, music.ErrConnectionEnded, "connection", false},
		{"a helper end", duration / 2, helper.ErrClosed, "helper", false},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			track := fixtureTrack("first")
			track.DurationMS = duration
			next := fixtureTrack("second")
			seed := music.InitialState()
			seed.Current = &track
			seed.Queue = []music.Track{next}
			r := newFailedTrackRig(t, seed)
			starter := &positionStarter{itemStarter: *newItemStarter(), positionMS: c.position}
			sup, err := music.NewSupervisor(r.ctx, r.channel, r.store, starter, music.WithPlaybackLog(slog.New(slog.NewJSONHandler(r.log, nil))),
				music.WithSkippedTrack(func(_ context.Context, skips []music.SkippedTrack) {
					r.mu.Lock()
					defer r.mu.Unlock()
					for _, skip := range skips {
						r.skipped = append(r.skipped, skip.Track.ID)
					}
				}))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = sup.Close() })
			if _, err := sup.Apply(r.ctx, sup.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
				t.Fatal(err)
			}
			starter.end(t, "first", c.err)
			waitFor(t, "the end line", func() bool { return len(r.log.rows(t, "bot music playback ended")) == 1 })
			row := r.log.rows(t, "bot music playback ended")[0]
			if row["detail"] != c.detail {
				t.Fatalf("detail = %v, want %s (%v)", row["detail"], c.detail, row)
			}
			if c.advances {
				if _, has := row["error_class"]; has && c.err != nil {
					t.Fatalf("a normal end carries error_class: %v", row)
				}
				waitFor(t, "the successor", func() bool { s := sup.State(); return s.Current != nil && s.Current.ID == "second" })
				if skipped := r.skippedItems(); len(skipped) != 0 {
					t.Fatalf("a normal end removed %v as failed", skipped)
				}
			}
			for key, value := range row {
				lower := strings.ToLower(key)
				if strings.Contains(lower, "duration") || strings.Contains(lower, "elapsed") || strings.Contains(lower, "position") {
					t.Fatalf("the end line carries %s=%v", key, value)
				}
			}
			if key, found := secretIn(logRows(t, r.log), []string{"98000", "97000", "49000"}); found {
				t.Fatalf("a log line carries a duration in attribute %q", key)
			}
		})
	}
}

// logRows decodes every JSON line the log holds, whatever its msg.
func logRows(t *testing.T, l *lockedLog) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(l.String()), "\n") {
		if line == "" {
			continue
		}
		var row map[string]any
		if err := json.Unmarshal([]byte(line), &row); err != nil {
			t.Fatal(err)
		}
		out = append(out, row)
	}
	return out
}

// secretIn reports the first attribute key whose value contains a secret. It skips the top-level time (a timestamp's
// nanoseconds can spell a duration by chance) and walks nested objects and arrays, keys in sorted order.
func secretIn(rows []map[string]any, secrets []string) (key string, found bool) {
	for _, row := range rows {
		if k, ok := secretInValue("", row, secrets, true); ok {
			return k, true
		}
	}
	return "", false
}

func secretInValue(key string, v any, secrets []string, top bool) (string, bool) {
	switch x := v.(type) {
	case map[string]any:
		keys := make([]string, 0, len(x))
		for k := range x {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			if top && k == "time" {
				continue
			}
			if hit, ok := secretInValue(k, x[k], secrets, false); ok {
				return hit, true
			}
		}
	case []any:
		for _, e := range x {
			if hit, ok := secretInValue(key, e, secrets, false); ok {
				return hit, true
			}
		}
	default:
		if containsAny(fmt.Sprint(v), secrets) {
			return key, true
		}
	}
	return "", false
}

func containsAny(s string, secrets []string) bool {
	for _, secret := range secrets {
		if strings.Contains(s, secret) {
			return true
		}
	}
	return false
}

// #221: release run 46872306598 failed on a playback start line whose timestamp's nanoseconds spelled 49000.
func TestPrivacyCheckIgnoresTimestamps(t *testing.T) {
	rows := []map[string]any{
		{"time": "2026-12-02T12:59:40.54900034Z", "level": "INFO", "msg": "bot music playback start", "item_id": "second"},
		{"time": "2026-12-02T10:49:00.098000123+01:00", "msg": "bot music playback ended"},
	}
	if key, found := secretIn(rows, []string{"98000", "97000", "49000"}); found {
		t.Fatalf("the timestamp matched through %q", key)
	}
}

func TestSecretInFindsADurationAttribute(t *testing.T) {
	cases := []struct {
		name string
		row  map[string]any
		key  string
	}{
		{"number", map[string]any{"time": "2026-12-02T10:49:00+01:00", "duration_ms": 98000.0}, "duration_ms"},
		{"nested", map[string]any{"track": map[string]any{"len": "97000"}}, "len"},
		{"message", map[string]any{"msg": "took 49000"}, "msg"},
		{"array", map[string]any{"parts": []any{"1", "98000"}}, "parts"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			key, found := secretIn([]map[string]any{c.row}, []string{"98000", "97000", "49000"})
			if !found || key != c.key {
				t.Fatalf("secretIn = %q, %v; want %q, true", key, found, c.key)
			}
		})
	}
}
