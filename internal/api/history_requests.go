package api

import (
	"context"
	"errors"
	"log/slog"
	"math"
	"net/http"
	"time"

	botaccess "github.com/dilla-chat/dilla/internal/bot/access"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// History requests (Part C wave 4, protocol/09 § History). A person who gains an end-to-end
// encrypted text channel they did not already have raises one request per device, in the
// transaction of the commit that adds the device to the channel's text group (ds.Options.Joins).
// The members who may answer are told by op 22 history_wanted after that commit; one of their
// devices claims the request, seals a bundle of what it holds (Task 23) and reports it done. The
// server carries no content: a request is ids, an epoch and a state.
//
// Who may answer: in a community channel, the members who hold view_channel and share_history; in
// a DM or group DM (ruling R76), every current participant but the joiner; in both, never a managed
// Bot nor a member under a timeout in the community (sharerGate). The server cannot read
// the participants' opt-ins (envelope type 8 is end-to-end encrypted): the sharing client enforces
// that every member opted in (T25).
//
// A request is raised for device D of person U only when every one of these holds:
//   - the group is the text group of a community text channel, a DM or a group DM, in E2EE mode,
//     and the channel's history policy is not 0 (off; a channel with no row reads 30);
//   - U is not a Bot, and holds view_channel and read_history in the channel;
//   - U's membership start (below) is no earlier than the group's creation: someone who held the
//     channel before its group existed (a re-created group, a switch to E2EE) already had it;
//   - U gained the channel with this membership: no other device of U held a leaf of the group
//     before this commit, or this membership already raised a request (a sibling device joining
//     later);
//   - D existed when U gained the channel: devices.created at or before the membership start (a new
//     device of a member beside a live sibling has the history there, or restores from its own
//     archive).
//
// A returning device (Task 12, alpha.30; Jonas 2026-12-10, "Yes, share up to depth") is the
// exception to the last three rules: in a community text channel (never a DM or group DM, where
// the sharer's proof of newness, history_joined_at, is the protection), when U holds view_channel
// and read_history and no unrevoked device of U other than those this commit added holds a leaf of
// the group, D (unrevoked, not quarantined, created after the group) raises one request though U's
// membership predates the group or D. A device older than the group is a founding member's of a new
// channel, never returning, and raises nothing (ruling T12-c). It is keyed at the commit's time (membership_added = created), so it never collides
// with the membership's own key, and is raised only while no request of D in the channel is keyed
// at or after the membership start: a resync or a re-sent Add raises nothing more. It holds while U
// keeps a membership that started no later than the request, and its fingerprint window never
// reaches before that start. An account that predates archives has no other way back to its
// history; the cost Jonas accepted is that a stolen password and second factor that enrol a device
// get the same.
//
// The membership start is the person's channel_members.added when they hold a row for the channel,
// taken no earlier than their community membership; else, for a community channel, when they joined
// the community. A community channel whose audience is derived from the roles has no row for a
// joiner, so the commit that raises the first request writes one at the start: a later re-derivation
// (MaterialiseChannelMembers, which stamps a missing row with its own time) then leaves it as it is,
// and a lost and regained channel gets a fresh row and so a fresh start. (channel, device,
// membership start) is unique, so a resync, a heal, a re-sent Add or a bulk grant split over several
// commits raises one request, and leaving and joining again raises a new one.

// HistoryLimits are the [history] settings.
type HistoryLimits struct {
	// ClaimSeconds is how long a claim lasts before the request is open again.
	ClaimSeconds int64
	// MaxClaimsPerChannel bounds the live claims in one channel at once.
	MaxClaimsPerChannel int64
	// SharesPerDay and ShareBytesPerDay bound one sharer's claims, and the bytes the instance measured
	// on them (history envelopes and history blobs, Task 21; never the parts_bytes reported done), in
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

// historyClaimRetention is how long a claim record is kept for the daily share count.
const historyClaimRetention = 48 * time.Hour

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
	mux.Socket("GET /v1/history/requests/{id}/fingerprints", http.HandlerFunc(h.fingerprints))
}

// liveHistoryClaim answers the live claim deviceID of userID holds in ch at now, for a history
// envelope or a history blob (Task 21): ch must be history-capable, the user not under a timeout in
// its community, allowed to answer its requests (mayShare, ruling R76), and the device the claimant
// of a claim in it that has not lapsed. Any refusal is 403.
func liveHistoryClaim(ctx context.Context, tx store.Repository, ch store.ChannelRow, userID, deviceID id.ID, now int64) (store.HistoryRequestRow, error) {
	if err := maySendHistory(ctx, tx, ch, userID, now); err != nil {
		return store.HistoryRequestRow{}, err
	}
	claim, err := tx.GetLiveHistoryClaim(ctx, ch.ID, deviceID, now)
	if errors.Is(err, store.ErrNotFound) {
		return store.HistoryRequestRow{}, errNoHistoryClaim()
	}
	if err != nil {
		return store.HistoryRequestRow{}, err
	}
	return claim, heldClaim(claim, ch, userID, deviceID, now)
}

// requestHistoryClaim is liveHistoryClaim for the one request rid names: it must be in ch and
// claimed by deviceID of userID, with a claim that has not lapsed at now.
func requestHistoryClaim(ctx context.Context, tx store.Repository, ch store.ChannelRow, rid, userID, deviceID id.ID, now int64) (store.HistoryRequestRow, error) {
	if err := maySendHistory(ctx, tx, ch, userID, now); err != nil {
		return store.HistoryRequestRow{}, err
	}
	claim, err := tx.GetHistoryRequest(ctx, rid)
	if errors.Is(err, store.ErrNotFound) {
		return store.HistoryRequestRow{}, errNoHistoryClaim()
	}
	if err != nil {
		return store.HistoryRequestRow{}, err
	}
	return claim, heldClaim(claim, ch, userID, deviceID, now)
}

// maySendHistory is nil when userID may send ch's history at now: ch is history-capable, the user
// passes sharerGate, and may answer its requests (mayShare).
func maySendHistory(ctx context.Context, tx store.Repository, ch store.ChannelRow, userID id.ID, now int64) error {
	if !historyCapable(ch) {
		return errNoHistoryClaim()
	}
	if err := sharerGate(ctx, tx, ch, userID, now); err != nil {
		return err
	}
	bits, err := NewResolver(tx).Resolve(ctx, userID, ch)
	if err != nil {
		return err
	}
	if !mayShare(ch, bits) {
		return errNoHistoryClaim()
	}
	return nil
}

// sharerGate is the one check of who may act as a sharer that every history-sharing path runs on
// top of mayShare: the claim and done (sharerRequest), the history blob and the history envelope
// (maySendHistory). A managed Bot never shares history (R74): share_history is clamped off its
// community bits, but a DM's participants answer by participation alone, and a Bot session is kept
// off these routes only by the session middleware. A member under a timeout in the channel's
// community shares nothing until it ends: the resolved bits do not carry the timeout. Both refusals
// are 403 E_FORBIDDEN, as the sibling post policy answers. A path that writes runs it again inside
// its transaction, under lockSharerTx, so a timeout landing after the first check still refuses
// the write. The list and op 22 tell only the members it passes (sharerRefusal).
func sharerGate(ctx context.Context, tx store.Repository, ch store.ChannelRow, userID id.ID, now int64) error {
	refusal, err := sharerRefusal(ctx, tx, ch, userID, now)
	if err != nil {
		return err
	}
	if refusal != nil {
		return refusal
	}
	return nil
}

// sharerRefusal is sharerGate's verdict apart from a store failure: the refusal, or nil when
// userID passes.
func sharerRefusal(ctx context.Context, repo store.Repository, ch store.ChannelRow, userID id.ID, now int64) (*server.Error, error) {
	bot, err := botaccess.IsBotUser(ctx, repo, userID)
	if err != nil {
		return nil, err
	}
	if bot {
		return server.Errorf(server.CodeForbidden, "missing permission"), nil
	}
	if ch.CommunityID == nil {
		return nil, nil
	}
	_, err = repo.GetMemberTimeout(ctx, *ch.CommunityID, userID, now)
	switch {
	case err == nil:
		return server.Errorf(server.CodeForbidden, "member is timed out"), nil
	case errors.Is(err, store.ErrNotFound):
		return nil, nil
	default:
		return nil, err
	}
}

// lockSharerTx takes the locks a sharer's write holds in tx: the community's row first, the one a
// timeout's write holds (so the gate's read of the timeouts cannot be overtaken before the commit),
// then the channel's history lock, the one claim, a history PUT and the blob sweep take. Every
// history path takes them in this order.
func lockSharerTx(ctx context.Context, tx store.Repository, ch store.ChannelRow) error {
	if ch.CommunityID != nil {
		if err := tx.LockCommunity(ctx, *ch.CommunityID); err != nil {
			return notFound(err) // a community deleted under us
		}
	}
	return notFound(tx.LockHistoryChannel(ctx, ch.ID))
}

// heldClaim is nil when claim is a request of ch that deviceID of userID holds at now.
func heldClaim(claim store.HistoryRequestRow, ch store.ChannelRow, userID, deviceID id.ID, now int64) error {
	if claim.ChannelID != ch.ID || claim.State != store.HistoryRequestClaimed ||
		claim.ClaimantUser == nil || *claim.ClaimantUser != userID ||
		claim.ClaimantDevice == nil || *claim.ClaimantDevice != deviceID ||
		claim.ClaimExpires == nil || *claim.ClaimExpires <= now || claim.Claimed == nil {
		return errNoHistoryClaim()
	}
	return nil
}

func errNoHistoryClaim() *server.Error {
	return server.Errorf(server.CodeForbidden, "no live history claim")
}

// spendHistoryBytes charges size bytes, measured by the instance, to claim and holds userID's
// bytes shared in ch over the last day to limits.ShareBytesPerDay: past it, 429 E_RATE_LIMITED with
// the wait until the oldest counted claim is a day old. It charges first and then reads the sum, so
// the claim row's lock orders two charges to one claim; a refusal returns an error and the caller's
// transaction rolls the charge back.
func spendHistoryBytes(ctx context.Context, tx store.Repository, limits HistoryLimits, ch store.ChannelRow, userID id.ID, claim store.HistoryRequestRow, size uint64, now int64) error {
	if size > math.MaxInt64/2 {
		return server.RateLimitedAfter(24 * time.Hour)
	}
	ok, err := tx.ChargeHistoryClaim(ctx, claim.RequestID, *claim.ClaimantDevice, *claim.Claimed, size)
	if err != nil {
		return err
	}
	if !ok {
		return server.Errorf(server.CodeForbidden, "no live history claim")
	}
	usage, err := tx.HistoryShareUsage(ctx, ch.ID, userID, now-86400+1)
	if err != nil {
		return err
	}
	if usage.Bytes > limits.ShareBytesPerDay {
		return server.RateLimitedAfter(time.Duration(max(usage.Oldest+86400-now, 1)) * time.Second)
	}
	return nil
}

// historyFingerprintsMax bounds one fingerprints answer.
const historyFingerprintsMax = 1000

// fingerprintItem is one row of the fingerprints answer (ruling R78).
type fingerprintItem struct {
	_              struct{} `cbor:",toarray"`
	Seq            uint64
	Epoch          uint64
	UploaderUser   id.ID
	UploaderDevice id.ID
	C              []byte
	T              []byte
	RecvTS         uint64
}

// fingerprints is GET /v1/history/requests/{id}/fingerprints?group=<hex>&from=<seq>&limit=<n> ->
// 200 [[seq, epoch, uploader_user, uploader_device, C, T, recv_ts]] (Task 21, protocol/09 §
// History): the fingerprint rows a shared bundle is checked against, for the joiner's own device
// only, while its request is claimed (not lapsed) or done and the joiner still holds the membership
// it was raised for; any other caller, and a channel whose policy is 0, gets 404. group is the
// request's group, bounded below the join commit's epoch, or an earlier text group of the channel
// that closed before the request; anything else is 404, a malformed or missing one 400. Rows start
// at the channel's depth counted back from the request (all of them for −1), for a returning
// device's request (Task 12) never before the joiner's membership start, from seq `from`, at
// most limit (1 to 1000, default 1000) in seq order, and leave out history envelopes (class 2,
// ruling R80). The rows outlive the ciphertext: retention never removes them.
func (h *HistoryRequests) fingerprints(w http.ResponseWriter, r *http.Request) {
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
	ctx := r.Context()
	now := h.clk.Now().Unix()
	missing := server.Errorf(server.CodeNotFound, "no such object")
	req, err := h.repo.GetHistoryRequest(ctx, rid)
	if err != nil {
		h.fail(w, r, "read history fingerprints", notFound(err))
		return
	}
	live := req.State == store.HistoryRequestClaimed && req.ClaimExpires != nil && *req.ClaimExpires > now
	if req.JoinerUser != s.UserID || req.JoinerDevice != s.DeviceID || (!live && req.State != store.HistoryRequestDone) {
		server.WriteError(w, missing)
		return
	}
	ch, err := h.repo.GetChannel(ctx, req.ChannelID)
	if err != nil {
		h.fail(w, r, "read history fingerprints", notFound(err))
		return
	}
	holds, start, err := h.joinerHolds(ctx, NewResolver(h.repo), ch, req)
	if err != nil {
		h.fail(w, r, "read history fingerprints", err)
		return
	}
	if !holds {
		server.WriteError(w, missing)
		return
	}
	depth, err := h.repo.GetChannelHistoryPolicy(ctx, ch.ID)
	if err != nil {
		h.fail(w, r, "read history fingerprints", err)
		return
	}
	if depth == 0 {
		server.WriteError(w, missing)
		return
	}
	gid, err := id.Parse(r.URL.Query().Get("group"))
	if err != nil {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "group must be a group id"))
		return
	}
	g, err := h.repo.GetGroup(ctx, gid)
	if err != nil {
		h.fail(w, r, "read history fingerprints", notFound(err))
		return
	}
	var below uint64
	switch {
	case g.Kind != GroupText || g.TargetID != ch.ID:
		server.WriteError(w, missing)
		return
	case gid == req.GroupID:
		below = req.JoinEpoch
	case g.ClosedAt != nil && *g.ClosedAt <= req.Created:
		below = math.MaxUint64
	default:
		server.WriteError(w, missing)
		return
	}
	since := int64(math.MinInt64)
	if depth > 0 {
		since = req.Created - depth*86400
	}
	if returningRequest(ch, req, start) {
		// Task 12: a returning device's window never reaches before its person's real membership
		// start. A newcomer's request (keyed at that start) keeps the depth before the join.
		since = max(since, start)
	}
	limit := min(max(queryLimit(r, "limit", historyFingerprintsMax), 1), historyFingerprintsMax)
	rows, err := h.repo.ListHistoryFingerprints(ctx, gid, queryFrom(r, "from"), since, below, limit)
	if err != nil {
		h.fail(w, r, "read history fingerprints", err)
		return
	}
	out := make([]fingerprintItem, 0, len(rows))
	for _, f := range rows {
		out = append(out, fingerprintItem{Seq: f.Seq, Epoch: f.Epoch, UploaderUser: f.UploaderUser, UploaderDevice: f.UploaderDevice,
			C: f.CommitmentC, T: f.FrankingTag, RecvTS: uint64(max(f.RecvTS, 0))})
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.Error("encode history fingerprints", "err_code", "encode")
	}
}

// isPrivateChannel reports whether ch is a DM or a group DM: its participants answer its requests.
func isPrivateChannel(ch store.ChannelRow) bool {
	return ch.CommunityID == nil && (ch.Kind == ChannelDM || ch.Kind == ChannelGroupDM)
}

// communityChannel reports whether ch is a community text channel, never a DM or group DM: only
// there is a device returning (Task 12, the package comment).
func communityChannel(ch store.ChannelRow) bool {
	return ch.CommunityID != nil && ch.Kind == ChannelText
}

// returningRequest reports whether req is a returning device's (Task 12): a community channel's,
// keyed at its own creation (MembershipAdded == Created), after start, the membership start the
// joiner holds now. A membership's own request is keyed at that start instead.
func returningRequest(ch store.ChannelRow, req store.HistoryRequestRow, start int64) bool {
	return communityChannel(ch) && req.MembershipAdded == req.Created && start < req.MembershipAdded
}

// historyCapable reports whether ch is a channel whose history can be shared: a live E2EE
// community text channel, DM or group DM.
func historyCapable(ch store.ChannelRow) bool {
	if !TextGroupAllowed(ch) {
		return false
	}
	return isPrivateChannel(ch) || (ch.CommunityID != nil && ch.Kind == ChannelText)
}

// mayShare reports whether bits let their holder answer the channel's requests.
func mayShare(ch store.ChannelRow, bits Bits) bool {
	if isPrivateChannel(ch) {
		return bits.Has(PermViewChannel)
	}
	return bits.Has(PermViewChannel | PermShareHistory)
}

// historyChannel answers the channel a group's commit may raise requests in, and whether it may.
func historyChannel(ctx context.Context, tx store.Repository, g store.GroupRow) (store.ChannelRow, bool, error) {
	if g.Kind != 0 {
		return store.ChannelRow{}, false, nil
	}
	ch, err := tx.GetChannel(ctx, g.TargetID)
	if errors.Is(err, store.ErrNotFound) {
		return store.ChannelRow{}, false, nil
	}
	if err != nil {
		return store.ChannelRow{}, false, err
	}
	return ch, historyCapable(ch), nil
}

// membershipStart is when user gained the channel (the package comment), whether they hold a
// membership at all, and whether it came from a channel_members row.
func membershipStart(ctx context.Context, repo store.Repository, ch store.ChannelRow, user id.ID) (start int64, member, fromRow bool, err error) {
	added, err := repo.GetChannelMemberAdded(ctx, ch.ID, user)
	switch {
	case errors.Is(err, store.ErrNotFound):
	case err != nil:
		return 0, false, false, err
	default:
		fromRow = true
	}
	if ch.CommunityID == nil {
		return added, fromRow, fromRow, nil
	}
	m, err := repo.GetMember(ctx, *ch.CommunityID, user)
	if errors.Is(err, store.ErrNotFound) {
		return 0, false, false, nil
	}
	if err != nil {
		return 0, false, false, err
	}
	if !fromRow {
		return m.Joined, true, false, nil
	}
	// A row older than the community membership is a stale one of an earlier membership.
	return max(added, m.Joined), true, true, nil
}

// joinerVerdict is whether a joiner may be shared the channel's history, and their membership start.
type joinerVerdict struct {
	ok      bool
	start   int64
	fromRow bool
	// returning is a returning device's person (Task 12, the package comment).
	returning bool
}

// verdictOf answers whether user may be shared the channel's history, and their membership start.
func verdictOf(ctx context.Context, tx store.Repository, res *Resolver, ch store.ChannelRow, user id.ID) (joinerVerdict, error) {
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
	start, member, fromRow, err := membershipStart(ctx, tx, ch, user)
	if err != nil || !member {
		return v, err
	}
	return joinerVerdict{ok: true, start: start, fromRow: fromRow}, nil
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
	added := make(map[id.ID]bool, len(devices))
	for _, m := range devices {
		added[m.DeviceID] = true
	}
	// The people who held a leaf before this commit: a device of theirs that this commit did not add
	// is still a member.
	current, err := tx.ListMembers(ctx, g.GroupID)
	if err != nil {
		return err
	}
	heldBefore := map[id.ID]bool{}
	for _, m := range current {
		if !added[m.DeviceID] {
			heldBefore[m.UserID] = true
		}
	}
	// The people whose unrevoked device, not one this commit added, holds a leaf: a live sibling.
	// Only a community channel's joiners are looked at (a returning device, the package comment).
	liveBefore := map[id.ID]bool{}
	if communityChannel(ch) {
		joiners := make(map[id.ID]bool, len(devices))
		for _, m := range devices {
			joiners[m.UserID] = true
		}
		for _, m := range current {
			if added[m.DeviceID] || !joiners[m.UserID] || liveBefore[m.UserID] {
				continue
			}
			dev, err := tx.GetDevice(ctx, m.DeviceID)
			switch {
			case errors.Is(err, store.ErrNotFound):
			case err != nil:
				return err
			case dev.RevokedAt == nil:
				liveBefore[m.UserID] = true
			}
		}
	}
	res := NewResolver(tx)
	now := h.clk.Now().Unix()
	users := map[id.ID]joinerVerdict{}
	for _, m := range devices {
		v, seen := users[m.UserID]
		if !seen {
			v, err = verdictOf(ctx, tx, res, ch, m.UserID)
			if err != nil {
				return err
			}
			// Task 12: a person who may be shared the channel's history, holding no live sibling leaf
			// of its group, is returning: their device made after the group raises a request though
			// they held the channel before the group or the device existed. Never in a DM or group DM.
			v.returning = v.ok && communityChannel(ch) && !liveBefore[m.UserID]
			if v.ok && v.start < g.Created {
				v.ok = false // the person held the channel before its group existed
			}
			if v.ok && isPrivateChannel(ch) && v.start <= ch.Created {
				// A founding participant of a DM or group DM (their row is stamped with the
				// conversation's creation): they had it from its start, whatever second its group
				// was registered in.
				v.ok = false
			}
			if v.ok && heldBefore[m.UserID] {
				// Another device of theirs already had the group: only a sibling of a membership that
				// raised a request joins it.
				n, err := tx.CountMembershipHistoryRequests(ctx, ch.ID, m.UserID, v.start)
				if err != nil {
					return err
				}
				v.ok = n > 0
			}
			users[m.UserID] = v
		}
		if !v.ok && !v.returning {
			continue
		}
		dev, err := tx.GetDevice(ctx, m.DeviceID)
		if errors.Is(err, store.ErrNotFound) {
			continue
		}
		if err != nil {
			return err
		}
		if dev.UserID != m.UserID {
			continue
		}
		key := v.start
		switch {
		case v.ok && dev.Created <= v.start:
			// The device existed when the person gained the channel: the membership's request.
		case v.returning && dev.Created > g.Created && dev.RevokedAt == nil && dev.QuarantinedAt == nil:
			// A returning device: one made after the group existed (ruling T12-c; a device older
			// than the group is a founding member's of a new channel and raises nothing). One
			// request per device and membership, keyed at now (so it never collides with the
			// membership's own key). A resync or a re-sent Add finds it, in any state, and raises
			// nothing more.
			n, err := tx.CountDeviceHistoryRequests(ctx, ch.ID, m.DeviceID, v.start)
			if err != nil {
				return err
			}
			if n > 0 {
				continue
			}
			key = now
		default:
			continue
		}
		if !v.fromRow {
			// Pin the membership start (the package comment); PutChannelMember keeps an existing row.
			if err := tx.PutChannelMember(ctx, ch.ID, m.UserID, v.start); err != nil {
				return err
			}
			v.fromRow = true
			users[m.UserID] = v
		}
		if _, err := tx.PutHistoryRequest(ctx, store.HistoryRequestRow{
			RequestID: id.New(), ChannelID: ch.ID, GroupID: g.GroupID, JoinerUser: m.UserID,
			JoinerDevice: m.DeviceID, JoinEpoch: epoch, MembershipAdded: key, Created: now,
		}); err != nil {
			return err
		}
	}
	return nil
}

// JoinsCommitted is ds.JoinCommitObserver: after the commit, op 22 tells the members who may answer
// (sharers: never a Bot, never a member under a timeout) of each request the commit raised, never
// the joiner. A failure is logged with a count: the
// request stays listed for GET /v1/history/requests.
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
	sharers, err := h.sharers(ctx, ch, h.clk.Now().Unix())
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

// sharers is every user who may answer the channel's requests at now (mayShare, and sharerGate
// passes: no Bot, no member under a timeout).
func (h *HistoryRequests) sharers(ctx context.Context, ch store.ChannelRow, now int64) ([]id.ID, error) {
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
		if !mayShare(ch, bits) {
			continue
		}
		refusal, err := sharerRefusal(ctx, h.repo, ch, u, now)
		if err != nil {
			return nil, err
		}
		if refusal == nil {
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
// join_epoch, depth_days]]: the open requests (a lapsed claim's included) in channels the caller
// may answer (mayShare, and sharerGate passes: no Bot, no timeout) whose policy is not 0, not the
// caller's own, at most historyListMax.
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
				if err == nil && historyCapable(ch) {
					bits, rerr := res.Resolve(ctx, s.UserID, ch)
					if rerr != nil {
						h.fail(w, r, "list history requests", rerr)
						return
					}
					refusal, gerr := sharerRefusal(ctx, h.repo, ch, s.UserID, now)
					if gerr != nil {
						h.fail(w, r, "list history requests", gerr)
						return
					}
					if mayShare(ch, bits) && refusal == nil {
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
// channel is gone or hidden from the caller, 403 to the joiner, to a caller who may not answer it
// (mayShare) and to one sharerGate refuses (a Bot, a member under a timeout).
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
	if !historyCapable(ch) {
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
	if !mayShare(ch, bits) {
		return req, ch, server.Errorf(server.CodeForbidden, "missing permission")
	}
	return req, ch, sharerGate(r.Context(), h.repo, ch, s.UserID, h.clk.Now().Unix())
}

// joinerHolds answers whether the request's joiner still holds the channel under the membership
// the request was raised for, with view_channel and read_history: the same membership start, or,
// for a returning device's request (Task 12), a start no later than the request. It also answers
// that start.
func (h *HistoryRequests) joinerHolds(ctx context.Context, res *Resolver, ch store.ChannelRow, req store.HistoryRequestRow) (bool, int64, error) {
	if !historyCapable(ch) {
		return false, 0, nil
	}
	start, member, _, err := membershipStart(ctx, h.repo, ch, req.JoinerUser)
	if err != nil || !member {
		return false, 0, err
	}
	if start != req.MembershipAdded && !returningRequest(ch, req, start) {
		return false, 0, nil // a lost and regained channel is a newer membership, with its own request
	}
	bits, err := res.Resolve(ctx, req.JoinerUser, ch)
	if err != nil {
		return false, 0, err
	}
	return bits.Has(PermViewChannel | PermReadHistory), start, nil
}

// claim is POST /v1/history/requests/{id}/claim -> 200 [claim_expires]. 409 E_CONFLICT when
// another device holds a live claim, the request is done or expired, the channel's policy is 0, or
// the joiner lost the membership it was raised for (both expire it here); 429 E_RATE_LIMITED, with
// retry_after_ms, past max_claims_per_channel live claims in the channel or past the caller's daily
// shares or bytes in it. The limit checks and the claim are one transaction under the channel's
// lock, so concurrent claims never pass a limit.
func (h *HistoryRequests) claim(w http.ResponseWriter, r *http.Request) {
	req, ch, err := h.sharerRequest(r)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	s, _ := enrolledSession(r)
	ctx := r.Context()
	now := h.clk.Now().Unix()
	if !claimable(req, now) {
		server.WriteError(w, server.Errorf(server.CodeConflict, "the request is claimed, done or expired"))
		return
	}
	depth, err := h.repo.GetChannelHistoryPolicy(ctx, ch.ID)
	if err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	holds := depth != 0
	if holds {
		if holds, _, err = h.joinerHolds(ctx, NewResolver(h.repo), ch, req); err != nil {
			h.fail(w, r, "claim history request", err)
			return
		}
	}
	if !holds {
		if err := h.repo.ExpireHistoryRequest(ctx, req.RequestID); err != nil {
			h.fail(w, r, "claim history request", err)
			return
		}
		server.WriteError(w, server.Errorf(server.CodeConflict, "the request is no longer wanted"))
		return
	}
	expires := now + h.limits.ClaimSeconds
	if err := h.repo.Tx(ctx, func(tx store.Repository) error {
		if err := lockSharerTx(ctx, tx, ch); err != nil {
			return err
		}
		// Again under the locks: a timeout written since sharerRequest's check refuses the claim.
		if err := sharerGate(ctx, tx, ch, s.UserID, now); err != nil {
			return err
		}
		current, err := tx.GetHistoryRequest(ctx, req.RequestID)
		if err != nil {
			return notFound(err)
		}
		if !claimable(current, now) {
			return server.Errorf(server.CodeConflict, "another device claimed the request")
		}
		if depth, err := tx.GetChannelHistoryPolicy(ctx, ch.ID); err != nil {
			return err
		} else if depth == 0 {
			return server.Errorf(server.CodeConflict, "the channel's history is off")
		}
		live, firstExpiry, err := tx.CountLiveHistoryClaims(ctx, ch.ID, now)
		if err != nil {
			return err
		}
		if live >= h.limits.MaxClaimsPerChannel {
			return server.RateLimitedAfter(time.Duration(firstExpiry-now) * time.Second)
		}
		usage, err := tx.HistoryShareUsage(ctx, ch.ID, s.UserID, now-86400+1)
		if err != nil {
			return err
		}
		if usage.Shares >= h.limits.SharesPerDay || usage.Bytes >= h.limits.ShareBytesPerDay {
			return server.RateLimitedAfter(time.Duration(usage.Oldest+86400-now) * time.Second)
		}
		ok, err := tx.ClaimHistoryRequest(ctx, req.RequestID, s.UserID, s.DeviceID, now, expires)
		if err != nil {
			return err
		}
		if !ok {
			return server.Errorf(server.CodeConflict, "another device claimed the request")
		}
		return tx.PutHistoryClaim(ctx, req.RequestID, ch.ID, s.UserID, s.DeviceID, now)
	}); err != nil {
		h.fail(w, r, "claim history request", err)
		return
	}
	if err := server.EncodeBody(w, http.StatusOK, []uint64{uint64(expires)}); err != nil { //nolint:gosec // G115: a unix second now
		h.log.Error("encode history claim", "err_code", "encode")
	}
}

// claimable reports whether req may be claimed at now: open, or claimed with a lapsed claim.
func claimable(req store.HistoryRequestRow, now int64) bool {
	switch req.State {
	case store.HistoryRequestOpen:
		return true
	case store.HistoryRequestClaimed:
		return req.ClaimExpires != nil && *req.ClaimExpires <= now
	}
	return false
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
	req, ch, err := h.sharerRequest(r)
	if err != nil {
		h.fail(w, r, "finish history request", err)
		return
	}
	s, _ := enrolledSession(r)
	ctx := r.Context()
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
	var finished bool
	err = h.repo.Tx(ctx, func(tx store.Repository) error {
		if err := lockSharerTx(ctx, tx, ch); err != nil {
			return err
		}
		// Again under the locks, as claim: a timeout written since the first check refuses done.
		if err := sharerGate(ctx, tx, ch, s.UserID, now); err != nil {
			return err
		}
		var ferr error
		finished, ferr = tx.FinishHistoryRequest(ctx, req.RequestID, s.DeviceID, parts, now)
		return ferr
	})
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
// depth_days], for the joiner's device only, while the joiner still holds the membership the
// request was raised for: any other caller gets 404. A lapsed claim reads open.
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
	ctx := r.Context()
	req, err := h.repo.GetHistoryRequest(ctx, rid)
	if err != nil {
		h.fail(w, r, "read history request", notFound(err))
		return
	}
	if req.JoinerUser != s.UserID || req.JoinerDevice != s.DeviceID {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no such object"))
		return
	}
	ch, err := h.repo.GetChannel(ctx, req.ChannelID)
	if err != nil {
		h.fail(w, r, "read history request", notFound(err))
		return
	}
	holds, _, err := h.joinerHolds(ctx, NewResolver(h.repo), ch, req)
	if err != nil {
		h.fail(w, r, "read history request", err)
		return
	}
	if !holds {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no such object"))
		return
	}
	depth, err := h.repo.GetChannelHistoryPolicy(ctx, req.ChannelID)
	if err != nil {
		h.fail(w, r, "read history request", err)
		return
	}
	out := requestStateRow{State: uint64(req.State), DepthDays: historyDepthWire(depth)}
	switch {
	case req.State == store.HistoryRequestClaimed && req.ClaimExpires != nil && *req.ClaimExpires > h.clk.Now().Unix():
		out.ClaimantUser, out.ClaimantDevice = req.ClaimantUser, req.ClaimantDevice
	case req.State == store.HistoryRequestClaimed:
		out.State = uint64(store.HistoryRequestOpen)
	case req.State == store.HistoryRequestDone:
		out.ClaimantUser, out.ClaimantDevice = req.ClaimantUser, req.ClaimantDevice
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.Error("encode history request", "err_code", "encode")
	}
}

// Sweep reopens lapsed claims, expires requests older than 30 days, prunes old claim records, and
// expires every pending request whose joiner lost the membership it was raised for (left, lost
// view_channel or read_history, regained the channel later, or the channel is gone). Logs carry
// counts only.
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
	if _, err := h.repo.PruneHistoryClaims(ctx, now.Add(-historyClaimRetention).Unix()); err != nil {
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
				if holds, _, err = h.joinerHolds(ctx, res, *ch, req); err != nil {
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
