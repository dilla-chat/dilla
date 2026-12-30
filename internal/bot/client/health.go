package client

import (
	"context"
	"errors"
	"net/http"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
)

// HealthReport is what the Bot tells dillad about itself (PUT /v1/bot-runtime/health): whether its own command path
// answered the last probe, when it probed, its backlog, and since when commands fail. See internal/bot/health.
type HealthReport struct {
	ProbeOK       bool
	ProbeAt       time.Time
	QueueDepth    uint64
	OldestWaitMS  uint64
	MusicStartP95 uint64
	FailingSince  *time.Time
	// FailedCommands is the commands that failed since the previous report. It is sent as a seventh element only when it
	// is not zero, so a healthy Bot's report is the six elements every dillad reads.
	FailedCommands uint32
	// StoredTextKept says that text an older Bot stored of its channels' messages could not all be cleared. It is sent
	// as an eighth element, 1, only when it is so.
	StoredTextKept bool
}

// healthBody encodes the report: [probe_ok, probe_at, queue_depth, oldest_wait_ms, music_start_p95_ms, failing_since|null]
// and, when commands failed or old text is left, failed_commands; then, when old text is left, 1.
func healthBody(r HealthReport) ([]byte, error) {
	var ok, probeAt uint64
	if r.ProbeOK {
		ok = 1
	}
	if r.ProbeAt.Unix() > 0 {
		probeAt = uint64(r.ProbeAt.Unix()) //nolint:gosec // checked positive
	}
	var failing any
	if r.FailingSince != nil && r.FailingSince.Unix() > 0 {
		failing = uint64(r.FailingSince.Unix()) //nolint:gosec // checked positive
	}
	fields := []any{ok, probeAt, r.QueueDepth, r.OldestWaitMS, r.MusicStartP95, failing}
	if r.FailedCommands > 0 || r.StoredTextKept {
		fields = append(fields, uint64(r.FailedCommands))
	}
	if r.StoredTextKept {
		fields = append(fields, uint64(1))
	}
	return cborx.Marshal(fields)
}

// ReportHealth sends one health report. dillad judges it (degraded after two failed probes, a command waiting over
// 10 s or a queue growing for 60 s; offline when the reports stop for 150 s). A dillad from before the eighth element
// refuses a report that has it, which then goes again without.
func (s *Session) ReportHealth(ctx context.Context, r HealthReport) error {
	if s == nil || s.c == nil || s.token == "" {
		return ErrInvalidConfig
	}
	body, err := healthBody(r)
	if err != nil {
		return err
	}
	_, _, err = s.do(ctx, http.MethodPut, "bot-runtime/health", nil, body, MaxSmallBody, true)
	var refused *APIError
	if r.StoredTextKept && errors.As(err, &refused) && refused.Status == http.StatusBadRequest {
		r.StoredTextKept = false
		return s.ReportHealth(ctx, r)
	}
	return err
}
