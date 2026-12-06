package api

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// History requests (Part C wave 4, protocol/09 § History). A device that gains an end-to-end
// encrypted community text channel raises one request, in the transaction of the commit that adds
// it to the channel's text group (ds.Options.Joins). The channel's members who hold share_history
// are told by op 22 history_wanted after that commit; one of their devices claims the request,
// seals a bundle of what it holds (Task 23) and reports it done. The server carries no content: a
// request is ids, an epoch and a state.
//
// A request is raised only when every one of these holds, and otherwise nothing is written:
//   - the group is a text group of a community text channel in E2EE mode (a DM's participants hold
//     no share_history: no one could answer);
//   - the channel's history policy is not 0 (off);
//   - the joiner is not a Bot, and holds view_channel and read_history in the channel;
//   - the device existed when its person gained the channel: devices.created at or before the
//     membership start (a new device of a member restores from its own archive instead).
//
// The membership start is channel_members.added when the person has a row for the channel (a
// private channel's, or one a later re-derivation wrote), else community_members.joined: a public
// channel's audience is derived from the roles and is not materialised. (channel, device,
// membership start) is unique, so a resync, a heal, a re-sent Add or a bulk grant split over
// several commits raises one request, and leaving and joining again raises a new one.

// HistoryLimits are the [history] settings.
type HistoryLimits struct {
	// ClaimSeconds is how long a claim lasts before the request is open again.
	ClaimSeconds int64
	// MaxClaimsPerChannel bounds the live claims in one channel at once.
	MaxClaimsPerChannel int64
	// SharesPerDay and ShareBytesPerDay bound one sharer's claims, and the bytes it reported done, in
	// one channel over the last 24 hours.
	SharesPerDay     int64
	ShareBytesPerDay int64
}

// DefaultHistoryLimits is the shipped [history] section.
func DefaultHistoryLimits() HistoryLimits {
	return HistoryLimits{ClaimSeconds: 600, MaxClaimsPerChannel: 2, SharesPerDay: 20, ShareBytesPerDay: 256 << 20}
}

// historyRequestTTL is how long a request waits for a sharer before the sweep expires it.
const historyRequestTTL = 30 * 24 * time.Hour

// historyListMax bounds one GET /v1/history/requests answer; historyScanPage is the page it reads.
const (
	historyListMax  = 100
	historyScanPage = 256
)

// HistoryGateway is the gateway surface op 22 needs.
type HistoryGateway interface {
	DeliverUser(userID id.ID, f gateway.Frame)
}

// HistoryRequests raises, signals and serves history requests. It is the delivery service's
// ds.JoinObserver and ds.JoinCommitObserver.
type HistoryRequests struct {
	repo   store.Repository
	gw     HistoryGateway
	clk    clock.Clock
	limits HistoryLimits
	log    *slog.Logger
}

// NewHistoryRequests builds the history request service. gw may be nil: nobody is told.
func NewHistoryRequests(repo store.Repository, gw HistoryGateway, clk clock.Clock, limits HistoryLimits, log *slog.Logger) *HistoryRequests {
	return &HistoryRequests{repo: repo, gw: gw, clk: clk, limits: limits, log: log}
}

// Register mounts the four routes as socket routes (protocol/09 § History).
func (h *HistoryRequests) Register(mux *server.Mux) {
	mux.Socket("GET /v1/history/requests", http.HandlerFunc(h.list))
	mux.Socket("GET /v1/history/requests/{id}", http.HandlerFunc(h.get))
	mux.Socket("POST /v1/history/requests/{id}/claim", http.HandlerFunc(h.claim))
	mux.Socket("POST /v1/history/requests/{id}/done", http.HandlerFunc(h.done))
}

// historyChannel answers the channel a group's commit may raise requests in, and whether it may.
func historyChannel(ctx context.Context, tx store.Repository, g store.GroupRow) (store.ChannelRow, bool, error) {
	if g.Kind != 0 || g.CommunityID == nil {
		return store.ChannelRow{}, false, nil
	}
	ch, err := tx.GetChannel(ctx, g.TargetID)
	if errors.Is(err, store.ErrNotFound) {
		return store.ChannelRow{}, false, nil
	}
	if err != nil {
		return store.ChannelRow{}, false, err
	}
	if ch.CommunityID == nil || ch.Kind != ChannelText || !TextGroupAllowed(ch) {
		return store.ChannelRow{}, false, nil
	}
	return ch, true, nil
}

// membershipStart is when user gained the channel (the package comment), and whether they hold it
// at all: false when they are not a member of its community.
func membershipStart(ctx context.Context, repo store.Repository, ch store.ChannelRow, user id.ID) (int64, bool, error) {
	member, err := repo.GetMember(ctx, *ch.CommunityID, user)
	if errors.Is(err, store.ErrNotFound) {
		return 0, false, nil
	}
	if err != nil {
		return 0, false, err
	}
	added, err := repo.GetChannelMemberAdded(ctx, ch.ID, user)
	switch {
	case errors.Is(err, store.ErrNotFound):
		return member.Joined, true, nil
	case err != nil:
		return 0, false, err
	}
	// A row older than the community membership is a stale one of an earlier membership.
	return max(added, member.Joined), true, nil
}

// JoinedTx is ds.JoinObserver: it raises the requests of the devices a commit of g to epoch
// added, inside the commit's transaction. An error fails the commit.
func (h *HistoryRequests) JoinedTx(ctx context.Context, tx store.Repository, g store.GroupRow, epoch uint64, devices []store.MemberRow) error {
	ch, ok, err := historyChannel(ctx, tx, g)
	if err != nil || !ok {
		return err
	}
	depth, err := tx.GetChannelHistoryPolicy(ctx, ch.ID)
	if err != nil {
		return err
	}
	if depth == 0 {
		return nil
	}
	res := NewResolver(tx)
	now := h.clk.Now().Unix()
	users := map[id.ID]joinerVerdict{}
	for _, m := range devices {
		v, seen := users[m.UserID]
		if !seen {
			v, err = h.verdictOf(ctx, tx, res, ch, m.UserID)
			if err != nil {
				return err
			}
			users[m.UserID] = v
		}
		if !v.ok {
			continue
		}
		dev, err := tx.GetDevice(ctx, m.DeviceID)
		if errors.Is(err, store.ErrNotFound) {
			continue
		}
		if err != nil {
			return err
		}
		if dev.UserID != m.UserID || dev.Created > v.start {
			continue
		}
		if _, err := tx.PutHistoryRequest(ctx, store.HistoryRequestRow{
			RequestID: id.New(), ChannelID: ch.ID, GroupID: g.GroupID, JoinerUser: m.UserID,
			JoinerDevice: m.DeviceID, JoinEpoch: epoch, MembershipAdded: v.start, Created: now,
		}); err != nil {
			return err
		}
	}
	return nil
}

// joinerVerdict is whether a joiner may be shared the channel's history, and their membership start.
type joinerVerdict struct {
	ok    bool
	start int64
}

// verdictOf answers whether user may be shared the channel's history, and their membership
// start.
func (h *HistoryRequests) verdictOf(ctx context.Context, tx store.Repository, res *Resolver, ch store.ChannelRow, user id.ID) (joinerVerdict, error) {
	var v joinerVerdict
	u, err := tx.GetUser(ctx, user)
	if errors.Is(err, store.ErrNotFound) {
		return v, nil
	}
	if err != nil {
		return v, err
	}
	if u.Kind == 1 { // a managed Bot never receives a bundle
		return v, nil
	}
	bits, err := res.Resolve(ctx, user, ch)
	if err != nil {
		return v, err
	}
	if !bits.Has(PermViewChannel | PermReadHistory) {
		return v, nil
	}
	start, member, err := membershipStart(ctx, tx, ch, user)
	if err != nil || !member {
		return v, err
	}
	v.ok, v.start = true, start
	return v, nil
}

// JoinsCommitted is ds.JoinCommitObserver: after the commit, op 22 tells the channel's members who
// hold share_history of each request the commit raised, never the joiner. A failure is logged with
// a count: the request stays listed for GET /v1/history/requests.
func (h *HistoryRequests) JoinsCommitted(ctx context.Context, g store.GroupRow, epoch uint64) {
	if h.gw == nil {
		return
	}
	reqs, err := h.repo.ListJoinHistoryRequests(ctx, g.GroupID, epoch)
	if err != nil {
		h.log.WarnContext(ctx, "history requests: list raised", "err_code", "store")
		return
	}
	if len(reqs) == 0 {
		return
	}
	ch, ok, err := historyChannel(ctx, h.repo, g)
	if err != nil || !ok {
		return
	}
	sharers, err := h.sharers(ctx, ch)
	if err != nil {
		h.log.WarnContext(ctx, "history requests: resolve sharers", "err_code", "store", "requests", len(reqs))
		return
	}
	told := 0
	for _, r := range reqs {
		payload, err := cborx.Marshal([]any{r.RequestID, r.ChannelID, r.JoinerUser, r.JoinerDevice, r.JoinEpoch})
		if err != nil {
			continue
		}
		for _, u := range sharers {
			if u == r.JoinerUser {
				continue
			}
			h.gw.DeliverUser(u, gateway.Frame{Op: gateway.OpHistoryWanted, Payload: payload})
			told++
		}
	}
	h.log.DebugContext(ctx, "history requests signalled", "requests", len(reqs), "frames", told)
}

// sharers is every user who may view the channel and holds share_history in it.
func (h *HistoryRequests) sharers(ctx context.Context, ch store.ChannelRow) ([]id.ID, error) {
	eligible, err := EligibleUsers(ctx, h.repo, ch)
	if err != nil {
		return nil, err
	}
	res := NewResolver(h.repo)
	var out []id.ID
	for _, u := range eligible {
		bits, err := res.Resolve(ctx, u, ch)
		if err != nil {
			return nil, err
		}
		if bits.Has(PermViewChannel | PermShareHistory) {
			out = append(out, u)
		}
	}
	return out, nil
}

// historyRow is one listed request: [request_id, channel_id, joiner_user, joiner_device,
// join_epoch, depth_days].
type historyRow struct {
	_            struct{} `cbor:",toarray"`
	RequestID    id.ID
	ChannelID    id.ID
	JoinerUser   id.ID
	JoinerDevice id.ID
	JoinEpoch    uint64
	DepthDays    uint64
}

// list is GET /v1/history/requests -> 200 [[request_id, channel_id, joiner_user, joiner_device,
// join_epoch, depth_days]]: the open requests (a lapsed claim's included) in channels where the
// caller holds share_history, not the caller's own, at most historyListMax of them.
func (h *HistoryRequests) list(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	now := h.clk.Now().Unix()
	res := NewResolver(h.repo)
	type chanVerdict struct {
		ok    bool
		depth int64
	}
	verdicts := map[id.ID]chanVerdict{}
	out := []historyRow{}
	var after id.ID
	for len(out) < historyListMax {
		page, err := h.repo.ListOpenHistoryRequests(ctx, now, after, historyScanPage)
		if err != nil {
			h.fail(w, r, "list history requests", err)
			return
		}
		for _, req := range page {
			if req.JoinerUser == s.UserID || len(out) >= historyListMax {
				continue
			}
			v, seen := verdicts[req.ChannelID]
			if !seen {
				v = chanVerdict{}
				ch, err := h.repo.GetChannel(ctx, req.ChannelID)
				if err == nil && ch.DeletedAt == nil {
					bits, rerr := res.Resolve(ctx, s.UserID, ch)
					if rerr != nil {
						h.fail(w, r, "list history requests", rerr)
						return
					}
					if bits.Has(PermViewChannel | PermShareHistory) {
						depth, derr := h.repo.GetChannelHistoryPolicy(ctx, ch.ID)
						if derr != nil {
							h.fail(w, r, "list history requests", derr)
							return
						}
						v = chanVerdict{ok: depth != 0, depth: depth}
					}
				} else if err != nil && !errors.Is(err, store.ErrNotFound) {
					h.fail(w, r, "list history requests", err)
					return
				}
				verdicts[req.ChannelID] = v
			}
			if v.ok {
				out = append(out, historyRow{RequestID: req.RequestID, ChannelID: req.ChannelID, JoinerUser: req.JoinerUser,
					JoinerDevice: req.JoinerDevice, JoinEpoch: req.JoinEpoch, DepthDays: historyDepthWire(v.depth)})
			}
		}
		if len(page) < historyScanPage {
			break
		}
		after = page[len(page)-1].RequestID
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.Error("encode history requests", "err_code", "encode")
	}
}

// sharerRequest reads the request the path names for a sharer: 404 when it is unknown or its
// channel is gone or hidden from the caller, 403 to the joiner and to a caller without
// share_history in the channel.
func (h *HistoryRequests) sharerRequest(r *http.Request) (store.HistoryRequestRow, store.ChannelRow, error) {
	s, err := enrolledSession(r)
	if err != nil {
		return store.HistoryRequestRow{}, store.ChannelRow{}, err
	}
	rid, err := server.PathID(r, "id")
	if err != nil {
		return store.HistoryRequestRow{}, store.ChannelRow{}, err
	}
	req, err := h.repo.GetHistoryRequest(r.Context(), rid)
	if err != nil {
		return req, store.ChannelRow{}, notFound(err)
	}
	ch, err := h.repo.GetChannel(r.Context(), req.ChannelID)
	if err != nil {
		return req, ch, notFound(err)
	}
	if ch.DeletedAt != nil {
		return req, ch, server.Errorf(server.CodeNotFound, "no such object")
	}
	bits, err := NewResolver(h.repo).Resolve(r.Context(), s.UserID, ch)
	if err != nil {
		return req, ch, err
	}
	if !bits.Has(PermViewChannel) {
		return req, ch, server.Errorf(server.CodeNotFound, "no such object")
	}
	if req.JoinerUser == s.UserID {
		return req, ch, server.Errorf(server.CodeForbidden, "a request is answered by another member")
	}
	if !bits.Has(PermShareHistory) {
		return req, ch, server.Errorf(server.CodeForbidden, "missing permission")
	}
	return req, ch, nil
}

// joinerHolds answers whether the request's joiner still holds the channel under the membership
// the request was raised for, with read_history.
func (h *HistoryRequests) joinerHolds(ctx context.Context, res *Resolver, ch store.ChannelRow, req store.HistoryRequestRow) (bool, error) {
	if ch.DeletedAt != nil || ch.CommunityID == nil {
		return false, nil
	}
	member, err := h.repo.GetMember(ctx, *ch.CommunityID, req.JoinerUser)
	if errors.Is(err, store.ErrNotFound) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if member.Joined > req.MembershipAdded {
		return false, nil // the joiner left and came back: a newer membership has its own request
	}
	bits, err := res.Resolve(ctx, req.JoinerUser, ch)
	if err != nil {
		return false, err
	}
	return bits.Has(PermViewChannel | PermReadHistory), nil
}

// claim is POST /v1/history/requests/{id}/claim -> 200 [claim_expires]. 409 E_CONFLICT when
// another device holds a live claim, or the request is done or expired (a joiner who lost the
// channel expires it here); 429 E_RATE_LIMITED, with retry_after_ms, past max_claims_per_channel
// live claims in the channel or past the caller's daily shares or bytes in it.
func (h *HistoryRequests) claim(w http.ResponseWriter, r *http.Request) {
	req, ch, err := h.sharerRequest(r)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	s, _ := enrolledSession(r)
	ctx := r.Context()
	now := h.clk.Now().Unix()
	if req.State == store.HistoryRequestDone || req.State == store.HistoryRequestExpired ||
		(req.State == store.HistoryRequestClaimed && req.ClaimExpires != nil && *req.ClaimExpires > now) {
		server.WriteError(w, server.Errorf(server.CodeConflict, "the request is claimed, done or expired"))
		return
	}
	holds, err := h.joinerHolds(ctx, NewResolver(h.repo), ch, req)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	if !holds {
		if err := h.repo.ExpireHistoryRequest(ctx, req.RequestID); err != nil {
			h.fail(w, r, "claim history request", err)
			return
		}
		server.WriteError(w, server.Errorf(server.CodeConflict, "the joiner no longer holds the channel"))
		return
	}
	live, firstExpiry, err := h.repo.CountLiveHistoryClaims(ctx, ch.ID, now)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	if live >= h.limits.MaxClaimsPerChannel {
		server.WriteError(w, server.RateLimitedAfter(time.Duration(firstExpiry-now)*time.Second))
		return
	}
	usage, err := h.repo.HistoryShareUsage(ctx, ch.ID, s.UserID, now-86400+1)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	if usage.Shares >= h.limits.SharesPerDay || usage.Bytes >= h.limits.ShareBytesPerDay {
		server.WriteError(w, server.RateLimitedAfter(time.Duration(usage.Oldest+86400-now)*time.Second))
		return
	}
	expires := now + h.limits.ClaimSeconds
	ok, err := h.repo.ClaimHistoryRequest(ctx, req.RequestID, s.UserID, s.DeviceID, now, expires)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeConflict, "another device claimed the request"))
		return
	}
	if err := server.EncodeBody(w, http.StatusOK, []uint64{uint64(expires)}); err != nil { //nolint:gosec // G115: a unix second now
		h.log.Error("encode history claim", "err_code", "encode")
	}
}

// done is POST /v1/history/requests/{id}/done [parts_bytes] -> 204, from the claimant device of a
// claim that has not lapsed. 403 from any other device; 409 E_CONFLICT when the request is done or
// expired, or the caller's own claim lapsed.
func (h *HistoryRequests) done(w http.ResponseWriter, r *http.Request) {
	var body []any
	if err := server.DecodeBody(w, r, maxCBORBody, &body); err != nil {
		server.WriteError(w, err)
		return
	}
	parts, ok := uint64(0), len(body) == 1
	if ok {
		parts, ok = body[0].(uint64)
	}
	if !ok || parts > 1<<62 {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "the body is [parts_bytes(uint)]"))
		return
	}
	req, _, err := h.sharerRequest(r)
	if err != nil {
		h.fail(w, r, "finish history request", err)
		return
	}
	s, _ := enrolledSession(r)
	now := h.clk.Now().Unix()
	mine := req.ClaimantDevice != nil && *req.ClaimantDevice == s.DeviceID
	switch {
	case req.State == store.HistoryRequestDone || req.State == store.HistoryRequestExpired:
		server.WriteError(w, server.Errorf(server.CodeConflict, "the request is done or expired"))
		return
	case !mine:
		server.WriteError(w, server.Errorf(server.CodeForbidden, "only the claimant device reports a request done"))
		return
	}
	finished, err := h.repo.FinishHistoryRequest(r.Context(), req.RequestID, s.DeviceID, parts, now)
	if err != nil {
		h.fail(w, r, "finish history request", err)
		return
	}
	if !finished {
		server.WriteError(w, server.Errorf(server.CodeConflict, "the claim lapsed"))
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// requestStateRow is [state, claimant_user|null, claimant_device|null, depth_days].
type requestStateRow struct {
	_              struct{} `cbor:",toarray"`
	State          uint64
	ClaimantUser   *id.ID
	ClaimantDevice *id.ID
	DepthDays      uint64
}

// get is GET /v1/history/requests/{id} -> 200 [state, claimant_user|null, claimant_device|null,
// depth_days], for the joiner's device only: any other caller gets 404. A lapsed claim reads open.
func (h *HistoryRequests) get(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	rid, err := server.PathID(r, "id")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	req, err := h.repo.GetHistoryRequest(r.Context(), rid)
	if err != nil {
		h.fail(w, r, "read history request", notFound(err))
		return
	}
	if req.JoinerUser != s.UserID || req.JoinerDevice != s.DeviceID {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no such object"))
		return
	}
	depth, err := h.repo.GetChannelHistoryPolicy(r.Context(), req.ChannelID)
	if err != nil {
		h.fail(w, r, "read history request", err)
		return
	}
	out := requestStateRow{State: uint64(req.State), DepthDays: historyDepthWire(depth)}
	if req.State == store.HistoryRequestClaimed && req.ClaimExpires != nil && *req.ClaimExpires > h.clk.Now().Unix() {
		out.ClaimantUser, out.ClaimantDevice = req.ClaimantUser, req.ClaimantDevice
	} else if req.State == store.HistoryRequestClaimed {
		out.State = uint64(store.HistoryRequestOpen)
	} else if req.State == store.HistoryRequestDone {
		out.ClaimantUser, out.ClaimantDevice = req.ClaimantUser, req.ClaimantDevice
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.Error("encode history request", "err_code", "encode")
	}
}

// Sweep reopens lapsed claims, expires requests older than 30 days, and expires every pending
// request whose joiner lost the channel (left the community, lost view_channel or read_history,
// or the channel is gone). Logs carry counts only.
func (h *HistoryRequests) Sweep(ctx context.Context) error {
	now := h.clk.Now()
	reopened, err := h.repo.ReopenLapsedHistoryClaims(ctx, now.Unix())
	if err != nil {
		return err
	}
	aged, err := h.repo.ExpireHistoryRequests(ctx, now.Add(-historyRequestTTL).Unix())
	if err != nil {
		return err
	}
	res := NewResolver(h.repo)
	channels := map[id.ID]*store.ChannelRow{}
	var orphaned int
	var after id.ID
	for {
		page, err := h.repo.ListPendingHistoryRequests(ctx, after, historyScanPage)
		if err != nil {
			return err
		}
		for _, req := range page {
			ch, seen := channels[req.ChannelID]
			if !seen {
				row, err := h.repo.GetChannel(ctx, req.ChannelID)
				switch {
				case errors.Is(err, store.ErrNotFound):
				case err != nil:
					return err
				default:
					ch = &row
				}
				channels[req.ChannelID] = ch
			}
			holds := false
			if ch != nil {
				if holds, err = h.joinerHolds(ctx, res, *ch, req); err != nil {
					return err
				}
			}
			if !holds {
				if err := h.repo.ExpireHistoryRequest(ctx, req.RequestID); err != nil {
					return err
				}
				orphaned++
			}
		}
		if len(page) < historyScanPage {
			break
		}
		after = page[len(page)-1].RequestID
	}
	if reopened+aged > 0 || orphaned > 0 {
		h.log.InfoContext(ctx, "history requests swept", "reopened", reopened, "aged", aged, "orphaned", orphaned)
	}
	return nil
}

// fail writes err; an unexpected one is logged with its kind only.
func (h *HistoryRequests) fail(w http.ResponseWriter, r *http.Request, what string, err error) {
	var se *server.Error
	if !errors.As(err, &se) {
		h.log.ErrorContext(r.Context(), what, "err_code", "internal")
	}
	server.WriteError(w, err)
}
