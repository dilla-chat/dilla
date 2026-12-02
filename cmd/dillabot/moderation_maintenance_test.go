//go:build linux

package main

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/id"
)

type purgeFake struct {
	removed int
	err     error
}

func (f purgeFake) PurgeExpiredResumable(context.Context) (int, error) {
	return f.removed, f.err
}

func TestMaintainModerationEvidenceReportsRemovedCount(t *testing.T) {
	var output bytes.Buffer
	logger := slog.New(slog.NewTextHandler(&output, nil))
	installation := id.New()
	if err := maintainModerationEvidence(context.Background(), logger, installation, purgeFake{removed: 4}); err != nil {
		t.Fatalf("maintenance error = %v", err)
	}
	line := output.String()
	if !strings.Contains(line, "removed_records=4") || !strings.Contains(line, installation.String()) {
		t.Fatalf("success diagnostic omits bounded result or installation: %q", line)
	}
}

func TestMaintainModerationEvidenceDoesNotLogBackendError(t *testing.T) {
	var output bytes.Buffer
	logger := slog.New(slog.NewTextHandler(&output, nil))
	backendErr := errors.New("backend detail with sensitive payload")
	if err := maintainModerationEvidence(context.Background(), logger, id.New(), purgeFake{err: backendErr}); !errors.Is(err, backendErr) {
		t.Fatalf("maintenance error = %v, want wrapped backend error", err)
	}
	line := output.String()
	if !strings.Contains(line, "stage=retention_purge") || strings.Contains(line, "sensitive payload") {
		t.Fatalf("failure diagnostic is missing stage or leaked backend error: %q", line)
	}
}

// oldHelperNative is helper state of a dilla-bot-core that predates the voice cases: area 8 (the purge cursors) works,
// area 10 (the voice cases) is refused as invalid, as protocol/10 answers an unknown area.
type oldHelperNative struct{ binding native.Binding }

func (n oldHelperNative) Binding() native.Binding { return n.binding }

func (oldHelperNative) StateGet(_ context.Context, area uint64, _ []byte) (native.StateValue, error) {
	if area == 10 {
		return native.StateValue{}, &helper.StatusError{Status: 1}
	}
	return native.StateValue{}, nil
}

func (oldHelperNative) StateScan(_ context.Context, area uint64, _ []byte, _ uint64) (native.StatePage, error) {
	if area == 10 {
		return native.StatePage{}, &helper.StatusError{Status: 1}
	}
	return native.StatePage{}, nil
}

func (oldHelperNative) StateTransaction(_ context.Context, _ id.ID, changes []native.StateChange) ([]uint64, error) {
	for _, c := range changes {
		if c.Area == 10 {
			return nil, &helper.StatusError{Status: 1}
		}
	}
	return []uint64{1}, nil
}

// Final review I4: a new Bot paired with an older helper that refuses the voice area must not fail every reconcile
// pass: the voice cases are unsupported there, so their purge warns once and removes nothing, and the automatic
// cases' purge still counts.
func TestAnOlderHelperThatRefusesTheVoiceAreaDoesNotFailMaintenance(t *testing.T) {
	var output bytes.Buffer
	logger := slog.New(slog.NewTextHandler(&output, nil))
	installation := id.New()
	voiceSink, err := service.NewVoiceCaseSink(oldHelperNative{binding: native.Binding{Instance: id.New(), Community: id.New(),
		Installation: installation}}, time.Now)
	if err != nil {
		t.Fatal(err)
	}
	for run := range 2 {
		purgers := moderationPurgers{purgeFake{removed: 2}, voiceCasePurger{sink: voiceSink, logger: logger, installation: installation}}
		if err := maintainModerationEvidence(context.Background(), logger, installation, purgers); err != nil {
			t.Fatalf("run %d: maintenance error = %v, want none on an older helper", run, err)
		}
	}
	if got := strings.Count(output.String(), "bot voice cases unsupported by the helper"); got != 1 {
		t.Fatalf("the unsupported voice area was warned %d times over two runs, want once: %q", got, output.String())
	}
	if got := strings.Count(output.String(), "removed_records=2"); got != 2 {
		t.Fatalf("the automatic cases' purge was reported %d times, want both runs: %q", got, output.String())
	}
}
