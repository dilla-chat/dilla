package api

import (
	"net/http"
	"strconv"

	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// A channel's history policy (Part C wave 4, protocol/09 § Channels): how many days back a device
// holding PermShareHistory reaches when it shares the channel's history with a newcomer. The
// server stores and serves it; the sharing client enforces it. A channel with no stored row reads
// store.HistoryPolicyDefaultDays (30), a DM or group DM too, where history flows only with every
// member's opt-in and no one manages the depth.

// historyDepthAll is the stored depth_days -1: every message the sharer holds, up to the bundle cap.
// dilla's CBOR subset has no negative integers (protocol/00 § Encodings), so on the wire "all" is
// historyDepthAllWire, the largest 32-bit day count, and the store keeps -1.
const (
	historyDepthAll     int64  = -1
	historyDepthAllWire uint64 = 1<<32 - 1
)

// registerHistoryPolicy mounts GET and PUT /v1/channels/{id}/history-policy as socket routes, as
// the other channel routes are.
func (c *Channels) registerHistoryPolicy(mux *server.Mux) {
	mux.Socket("GET /v1/channels/{id}/history-policy", http.HandlerFunc(c.getHistoryPolicy))
	mux.Socket("PUT /v1/channels/{id}/history-policy", http.HandlerFunc(c.putHistoryPolicy))
}

// historyDepth reads a wire depth_days, an unsigned integer: 0 (off), 7, 30 or historyDepthAllWire
// (all), and answers the stored depth. Anything else, a negative integer included (the decoder
// refuses it before this), is not a depth.
func historyDepth(v any) (int64, bool) {
	n, ok := v.(uint64)
	switch {
	case !ok:
		return 0, false
	case n == historyDepthAllWire:
		return historyDepthAll, true
	case n == 0 || n == 7 || n == 30:
		return int64(n), true
	}
	return 0, false
}

// historyDepthWire is the wire form of a stored depth.
func historyDepthWire(depth int64) uint64 {
	if depth == historyDepthAll {
		return historyDepthAllWire
	}
	return uint64(depth) //nolint:gosec // G115: a stored depth is -1, 0, 7 or 30 (the table's CHECK)
}

// getHistoryPolicy is GET /v1/channels/{id}/history-policy -> 200 [depth_days(uint)]. It needs
// view_channel, as GET /v1/channels/{id} does: a caller who cannot view the channel gets 404.
func (c *Channels) getHistoryPolicy(w http.ResponseWriter, r *http.Request) {
	row, _, err := c.visible(r)
	if err != nil {
		c.fail(w, r, "read history policy", err)
		return
	}
	depth, err := c.repo.GetChannelHistoryPolicy(r.Context(), row.ID)
	if err != nil {
		c.fail(w, r, "read history policy", err)
		return
	}
	if err := server.EncodeBody(w, http.StatusOK, []uint64{historyDepthWire(depth)}); err != nil {
		c.log.Error("encode history policy", "err", err)
	}
}

// putHistoryPolicy is PUT /v1/channels/{id}/history-policy [depth_days] -> 204. It needs
// manage_channels in that channel, overwrites applied, and is checked again under the community
// row lock; a DM or group DM has no manager and is 403, and a voice channel or a category, which
// carries no text history, is 400. Any depth other than 0, 7, 30 or historyDepthAllWire is 400.
// A change is announced as op 54 community_changed after the commit.
func (c *Channels) putHistoryPolicy(w http.ResponseWriter, r *http.Request) {
	current, s, err := c.manageable(r, c.repo)
	if err != nil {
		c.fail(w, r, "set history policy", err)
		return
	}
	if current.Kind != ChannelText {
		// R74: a voice channel or a category carries no text history to share. The wrong channel
		// kind is 400 E_INVALID_REQUEST, as the other channel routes answer it; GET still reads.
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "only a text channel has a history policy"))
		return
	}
	var body []any
	if err := server.DecodeBody(w, r, maxCBORBody, &body); err != nil {
		server.WriteError(w, err)
		return
	}
	var depth int64
	ok := len(body) == 1
	if ok {
		depth, ok = historyDepth(body[0])
	}
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "the body is [depth_days], depth_days 0, 7, 30 or 4294967295 (all)"))
		return
	}
	now := c.clk.Now().Unix()
	if err := c.repo.Tx(r.Context(), func(tx store.Repository) error {
		if err := c.lockManageable(r, tx, current); err != nil {
			return err
		}
		if err := requireCommunityWire(r.Context(), tx, s.WireVersion, current.CommunityID); err != nil {
			return err
		}
		if err := tx.SetChannelHistoryPolicy(r.Context(), current.ID, depth, s.UserID, now); err != nil {
			return err
		}
		if depth == 0 {
			// History off: the channel's open and claimed history requests are no longer wanted
			// (protocol/09 § History).
			if _, err := tx.ExpireChannelHistoryRequests(r.Context(), current.ID); err != nil {
				return err
			}
		}
		return tx.Audit(r.Context(), store.AuditRow{
			Actor: &s.UserID, Action: "channel.update", Target: current.ID.String(),
			Detail: "history.depth:" + strconv.FormatInt(depth, 10), At: now,
		})
	}); err != nil {
		c.fail(w, r, "set history policy", err)
		return
	}
	c.announce(r, current)
	w.WriteHeader(http.StatusNoContent)
}
