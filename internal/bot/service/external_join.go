package service

// Shared by the two external joins a Bot makes: the own-leaf resync of a text group (text_resync.go) and the music
// call-group join (cmd/dillabot/music_call_join.go). One implementation each (Task 11 review, M6).

import (
	"context"
	"errors"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// GroupPageReader reads one page of a group's handshakes or messages (client.Session.GroupPage).
type GroupPageReader interface {
	GroupPage(ctx context.Context, group id.ID, kind string, from, limit uint64) (client.Page, error)
}

// GroupLeafHeld probes whether the server still counts this device's leaf in group, by a member-only read of one
// handshake:
//   - served, or answered E_PRUNED (the server checks membership before it answers a pruned read): the leaf is held;
//   - 404 E_NOT_FOUND: the leaf is gone;
//   - anything else is the probe's own failure and proves nothing.
//
// Both callers need exactly this rule, so it takes no parameter. A text group's catch-up forgets the group on the same
// 404 E_NOT_FOUND (membership_reconcile.go), and the server sends E_PRUNED with 410 only.
func GroupLeafHeld(ctx context.Context, reader GroupPageReader, group id.ID) (bool, error) {
	_, err := reader.GroupPage(ctx, group, "handshakes", 1, 1)
	if err == nil {
		return true, nil
	}
	var apiErr *client.APIError
	if errors.As(err, &apiErr) {
		if apiErr.Status == 404 && apiErr.Code == "E_NOT_FOUND" {
			return false, nil
		}
		// E_PRUNED is returned only after the member check succeeds.
		if apiErr.Code == "E_PRUNED" {
			return true, nil
		}
	}
	return false, err
}

// DecodeExternalJoin decodes a staged external join as the helper keeps it with its intent
// (native.GroupIntentResult.Result): [commit, group_info], both non-empty. The answer owns its bytes.
func DecodeExternalJoin(body []byte) (native.GroupExternalJoinResult, error) {
	var row []any
	if len(body) == 0 || cborx.Unmarshal(body, &row) != nil || len(row) != 2 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	commit, ok := row[0].([]byte)
	if !ok || len(commit) == 0 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	info, ok := row[1].([]byte)
	if !ok || len(info) == 0 {
		return native.GroupExternalJoinResult{}, client.ErrProtocol
	}
	return native.GroupExternalJoinResult{Commit: append([]byte(nil), commit...), GroupInfo: append([]byte(nil), info...)}, nil
}
