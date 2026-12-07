package client

import (
	"context"
	"net/http"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// maxReleaseTag is dillad's bound on a release tag (1 to 64 bytes).
const maxReleaseTag = 64

// ConfirmReleasePost tells dillad the Bot posted one release post (event 0 published, 1 running) into channel, so
// dillad stops handing it over. The answer is 204, and a repeat of an already confirmed post is 204 too.
func (s *Session) ConfirmReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64) error {
	if s == nil || s.c == nil || s.token == "" || channel.IsZero() || len(tag) < 1 || len(tag) > maxReleaseTag || event > 1 {
		return ErrInvalidConfig
	}
	c, err := pathID(community)
	if err != nil {
		return err
	}
	body, err := cborx.Marshal([]any{channel, tag, event})
	if err != nil {
		return err
	}
	_, _, err = s.do(ctx, http.MethodPost, "bot-runtime/communities/"+c+"/release-posts", nil, body, MaxSmallBody, true)
	return err
}
