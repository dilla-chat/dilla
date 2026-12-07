package client

import (
	"context"
	"net/http"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// maxReleaseTag is dillad's bound on a release tag (1 to 64 bytes).
const maxReleaseTag = 64

// releaseOutcomeGivenUp is the confirm's outcome for a post the Bot gave up (ruling R11); posted (0) is the default
// and is not sent.
const releaseOutcomeGivenUp uint64 = 1

// ConfirmReleasePost tells dillad the Bot posted one release post (event 0 published, 1 running) into channel, so
// dillad stops handing it over. The answer is 204, and a repeat of an already confirmed post is 204 too.
func (s *Session) ConfirmReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64) error {
	return s.settleReleasePost(ctx, community, channel, tag, event, []any{channel, tag, event})
}

// GiveUpReleasePost tells dillad the Bot gave one release post up: it can never be sent (every attempt was closed, or
// its receipt is unknown after a restore). dillad retires it without stamping it posted, so it is never handed over
// again and frees the running post held behind it (ruling R11). The answer is 204, also for a repeat.
func (s *Session) GiveUpReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64) error {
	return s.settleReleasePost(ctx, community, channel, tag, event, []any{channel, tag, event, releaseOutcomeGivenUp})
}

func (s *Session) settleReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64, fields []any) error {
	if s == nil || s.c == nil || s.token == "" || channel.IsZero() || len(tag) < 1 || len(tag) > maxReleaseTag || event > 1 {
		return ErrInvalidConfig
	}
	c, err := pathID(community)
	if err != nil {
		return err
	}
	body, err := cborx.Marshal(fields)
	if err != nil {
		return err
	}
	_, _, err = s.do(ctx, http.MethodPost, "bot-runtime/communities/"+c+"/release-posts", nil, body, MaxSmallBody, true)
	return err
}
