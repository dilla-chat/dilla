//go:build linux

package main

import (
	"context"
	"errors"
	"log/slog"
	"sync"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/id"
)

type expiredEvidencePurger interface {
	PurgeExpiredResumable(context.Context) (int, error)
}

// maintainModerationEvidence reports the bounded result of one resumable purge
// page. Errors are kept out of logs because backend diagnostics may contain
// details about encrypted state.
func maintainModerationEvidence(ctx context.Context, logger *slog.Logger, installation id.ID, purger expiredEvidencePurger) error {
	removed, err := purger.PurgeExpiredResumable(ctx)
	if err != nil {
		logger.Error("bot moderation evidence retention maintenance failed", "installation_id", installation.String(), "stage", "retention_purge")
		return err
	}
	logger.Info("bot moderation evidence retention maintenance complete", "installation_id", installation.String(), "removed_records", removed)
	return nil
}

// moderationPurgers runs each purger's one bounded page in turn (the automatic cases with their evidence, then the voice
// cases, through voiceCasePurger) and reports the records removed in all; a failure stops the run, the counts so far kept.
type moderationPurgers []expiredEvidencePurger

func (p moderationPurgers) PurgeExpiredResumable(ctx context.Context) (int, error) {
	total := 0
	for _, purger := range p {
		removed, err := purger.PurgeExpiredResumable(ctx)
		total += removed
		if err != nil {
			return total, err
		}
	}
	return total, nil
}

// voiceCasePurger is a VoiceCaseSink's purge as moderationPurgers runs it. A helper that refuses the voice state area
// for good (an older dilla-bot-core answers invalid for area 10: permanentVoiceRefusal) keeps no voice cases, so there
// is nothing to purge: the purge warns once per installation and removes nothing, and the reconcile pass does not fail
// on it every time (final review I4). Every other failure is the purge's as before.
type voiceCasePurger struct {
	sink         expiredEvidencePurger
	logger       *slog.Logger
	installation id.ID
}

// voicePurgeUnsupported holds the installations whose helper was found to refuse the voice area (one warning each).
var voicePurgeUnsupported sync.Map

func (p voiceCasePurger) PurgeExpiredResumable(ctx context.Context) (int, error) {
	removed, err := p.sink.PurgeExpiredResumable(ctx)
	var refused *helper.StatusError
	if errors.As(err, &refused) && permanentVoiceRefusal(refused.Status) {
		if _, warned := voicePurgeUnsupported.LoadOrStore(p.installation, struct{}{}); !warned {
			p.logger.Warn("bot voice cases unsupported by the helper; their purge is skipped",
				"installation_id", p.installation.String(), "status", refused.Status)
		}
		return 0, nil
	}
	return removed, err
}
