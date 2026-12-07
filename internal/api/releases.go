package api

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// The releases channel (docs/superpowers/specs/2026-12-06-releases-channel-design.md, Task 16). A community turns
// it on in one step; from then on the Bot posts dilla's release notes in it and nobody else writes there.
//
// The route writes everything the channel needs in one transaction, the AFK way (plan decision): the server-written
// marker in settings_json, the Bot-channel mark (the caller is MarkedBy), an @everyone overwrite that denies
// send_messages, an allow overwrite for the Bot's managed role and the history policy All. The Bot-channel route
// keeps its own authority (manage_community); the rights this route takes depend on the target (ruling R9) and are
// listed on PutReleases: manage_channels in the stored releases channel, community-wide manage_channels to create
// one, and manage_community as well to turn it on into another existing channel.
//
// The marker fixes the channel's posting rights for as long as it is there, on or off: only the community's ready
// Bot posts a class-0 upload (postpolicy.go), no overwrite's send_messages bit moves (roles.go), and the channel
// keeps its mode and visibility (channels.go). While the setting is on the Bot-channel route cannot unmark it
// (bot_channels.go), and EnsureReleasesChannels puts back what drifted at start-up.

// releasesBuiltinSettings is the releases channel's settings_json: the marker. Only this file writes it, and it
// is not on the wire.
const releasesBuiltinSettings = `{"releases":"builtin"}`

// releasesBuiltinDetail is the audit detail of the row that writes the marker.
const releasesBuiltinDetail = "releases.builtin"

// isReleasesChannel reports whether ch carries the releases marker.
func isReleasesChannel(ch store.ChannelRow) bool {
	return string(ch.SettingsJSON) == releasesBuiltinSettings
}

// The availability element of GET …/releases.
const (
	// releasesAvailable: the instance runs a Bot, its feed is on, and the community's Bot is installed and ready.
	releasesAvailable uint64 = 0
	// releasesUnavailable: no Bot on this instance, or [releases] feed_url is "".
	releasesUnavailable uint64 = 1
	// releasesNotInstalled: the community has no ready Bot installation.
	releasesNotInstalled uint64 = 2
)

// ReleasesHooks hears, after the commit, that a community turned its releases channel on or moved it to another
// channel. Task 17's release posts implement it (the newest posts and the running version's baseline). Deps
// defaults to NoReleasesHooks.
type ReleasesHooks interface {
	Enabled(ctx context.Context, community, channel id.ID) error
}

// NoReleasesHooks is the ReleasesHooks of a dillad with no release posts: it hears nothing.
type NoReleasesHooks struct{}

func (NoReleasesHooks) Enabled(context.Context, id.ID, id.ID) error { return nil }

func registerReleases(m *server.Mux, d Deps) {
	m.SocketAuthed("GET /v1/communities/{community}/releases", d.socketChain(auth.ScopeEnrolled, dsClassRead), http.HandlerFunc(d.GetReleases))
	m.SocketAuthed("PUT /v1/communities/{community}/releases", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.PutReleases))
}

func (d Deps) releasesHooks() ReleasesHooks {
	if d.ReleasesHooks == nil {
		return NoReleasesHooks{}
	}
	return d.ReleasesHooks
}

func (d Deps) releasesWake() {
	if d.ReleasesWake != nil {
		d.ReleasesWake()
	}
}

// releasesAvailability is the availability element: releasesUnavailable when this instance runs no Bot or its
// feed is off, releasesNotInstalled when the community's Bot installation is missing or not ready with its
// managed role, else releasesAvailable.
func (d Deps) releasesAvailability(ctx context.Context, repo store.Repository, cid id.ID) (uint64, error) {
	if d.Config == nil || !d.Config.Bot.Enabled || d.Config.Releases.FeedURL == "" {
		return releasesUnavailable, nil
	}
	inst, err := repo.GetActiveBotInstallationByCommunity(ctx, cid)
	if errors.Is(err, store.ErrNotFound) {
		return releasesNotInstalled, nil
	}
	if err != nil {
		return 0, err
	}
	if inst.State != store.BotInstallationReady || inst.UserID == nil || inst.RoleID == nil {
		return releasesNotInstalled, nil
	}
	return releasesAvailable, nil
}

// communityReleases is the community's row, or the zero row (off, no channel) when it has none.
func communityReleases(ctx context.Context, repo store.Repository, cid id.ID) (store.CommunityReleasesRow, error) {
	row, err := repo.GetCommunityReleases(ctx, cid)
	if errors.Is(err, store.ErrNotFound) {
		return store.CommunityReleasesRow{CommunityID: cid}, nil
	}
	return row, err
}

// liveReleasesChannel is the channel row names when it is a live channel of community cid.
func liveReleasesChannel(ctx context.Context, repo store.Repository, cid id.ID, row store.CommunityReleasesRow) (store.ChannelRow, bool, error) {
	if row.ChannelID == nil {
		return store.ChannelRow{}, false, nil
	}
	ch, err := repo.GetChannel(ctx, *row.ChannelID)
	if errors.Is(err, store.ErrNotFound) {
		return store.ChannelRow{}, false, nil
	}
	if err != nil {
		return store.ChannelRow{}, false, err
	}
	return ch, ch.CommunityID != nil && *ch.CommunityID == cid && ch.DeletedAt == nil, nil
}

// GetReleases is GET /v1/communities/{community}/releases: 200 [enabled uint, channel_id bstr16|null, availability
// uint] to any member. channel_id is null when no channel was chosen, when the chosen one is deleted, and when the
// caller cannot view it, so no member learns a hidden channel's id. A non-member gets 404.
func (d Deps) GetReleases(w http.ResponseWriter, r *http.Request) {
	s, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	cid, err := server.PathID(r, "community")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	if _, err := d.Repo.GetMember(ctx, cid, s.UserID); err != nil {
		server.WriteError(w, d.storeError(r, notFound(err)))
		return
	}
	row, err := communityReleases(ctx, d.Repo, cid)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	var channel any
	ch, live, err := liveReleasesChannel(ctx, d.Repo, cid, row)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if live {
		bits, err := NewResolver(d.Repo).Resolve(ctx, s.UserID, ch)
		if err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
		if bits.Has(PermViewChannel) {
			channel = ch.ID
		}
	}
	avail, err := d.releasesAvailability(ctx, d.Repo, cid)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	enabled := uint64(0)
	if row.Enabled {
		enabled = 1
	}
	d.write(w, r, http.StatusOK, []any{enabled, channel, avail})
}

// releasesCaller is who may call PUT …/releases at all: a human member of cid. A Bot is 403, a non-member 404.
// The rights the change itself needs are checked under the lock (PutReleases, ruling R9).
func releasesCaller(r *http.Request, repo store.Repository, cid id.ID, s auth.Session) error {
	user, err := repo.GetUser(r.Context(), s.UserID)
	if err != nil {
		return notFound(err)
	}
	if user.Kind != kindHuman {
		return server.Errorf(server.CodeForbidden, "human session required")
	}
	if _, err := repo.GetMember(r.Context(), cid, s.UserID); err != nil {
		return notFound(err)
	}
	return nil
}

// releasesCommunityManager is manage_channels community-wide (the channel create route's gate): what turning it off
// needs when no live releases channel is stored, and what a turn-on that creates the channel needs.
func releasesCommunityManager(ctx context.Context, repo store.Repository, cid, user id.ID) error {
	snap, err := LoadSnapshot(ctx, repo, cid, user, nil)
	if err != nil {
		return notFound(err)
	}
	if !snap.Resolve(user).Has(PermManageChannels) {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	return nil
}

// releasesChannelBits is the caller's bits in ch, overwrites applied, after requiring manage_channels there: the
// check lockManageable makes for the channel and history routes (R9).
func releasesChannelBits(ctx context.Context, repo store.Repository, user id.ID, ch store.ChannelRow) (Bits, error) {
	bits, err := NewResolver(repo).Resolve(ctx, user, ch)
	if err != nil {
		return 0, err
	}
	if !bits.Has(PermViewChannel) {
		return 0, server.Errorf(server.CodeNotFound, "channel")
	}
	if !bits.Has(PermManageChannels) {
		return 0, server.Errorf(server.CodeForbidden, "missing permission")
	}
	return bits, nil
}

// releasesChannelName is the name of the channel the server creates when a turn-on names none (the spec's default).
const releasesChannelName = "releases"

// createReleasesChannel writes a fresh end-to-end text channel named releasesChannelName at the end of the
// community's ordinary channels, with an actor audit row. The caller holds the community lock and checked
// community-wide manage_channels. The channel's MLS group is created by a member's client, as for any new channel.
func createReleasesChannel(ctx context.Context, tx store.Repository, cid, actor id.ID, now int64) (store.ChannelRow, error) {
	com, err := tx.GetCommunity(ctx, cid)
	if err != nil {
		return store.ChannelRow{}, notFound(err)
	}
	all, err := tx.ListChannels(ctx, cid)
	if err != nil {
		return store.ChannelRow{}, err
	}
	var next uint64
	for _, c := range all {
		if c.Position < AFKBuiltinPosition {
			next = max(next, c.Position+1)
		}
	}
	row := store.ChannelRow{
		ID: id.New(), CommunityID: &cid, Kind: ChannelText, Mode: ModeE2EE, Visibility: VisPrivate,
		Name: releasesChannelName, Position: next, SettingsJSON: []byte("{}"), HostPolicyVersion: com.PolicyVersion, Created: now,
	}
	if err := validChannel(ctx, tx, row); err != nil {
		return store.ChannelRow{}, err
	}
	if err := tx.CreateChannel(ctx, row); err != nil {
		return store.ChannelRow{}, err
	}
	if err := tx.Audit(ctx, store.AuditRow{Actor: &actor, Action: "channel.create", Target: row.ID.String(), Detail: cid.String(), At: now}); err != nil {
		return store.ChannelRow{}, err
	}
	return row, nil
}

type putReleasesReq struct {
	_       struct{} `cbor:",toarray"`
	Enabled uint64
	Channel *id.ID
}

// releasesApplied is what applyReleasesChannel changed.
type releasesApplied struct {
	marker, marked, overwrites bool
}

func (a releasesApplied) any() bool { return a.marker || a.marked || a.overwrites }

// applyReleasesChannel writes the marker on ch, its Bot-channel mark (markedBy as MarkedBy) and the overwrites
// putReleasesOverwrites names, each change with an audit row whose actor is actor (nil for the start-up restore).
// have is the actor's bits in ch for the overwrite check, nil for the restore. The caller holds the community lock.
func applyReleasesChannel(ctx context.Context, tx store.Repository, cid id.ID, ch store.ChannelRow, actor *id.ID, markedBy id.ID, have *Bits, now int64) (releasesApplied, error) {
	var out releasesApplied
	if !isReleasesChannel(ch) {
		ch.SettingsJSON = []byte(releasesBuiltinSettings)
		if err := tx.UpdateChannel(ctx, ch); err != nil {
			return out, err
		}
		if err := tx.Audit(ctx, store.AuditRow{Actor: actor, Action: "channel.update", Target: ch.ID.String(), Detail: releasesBuiltinDetail, At: now}); err != nil {
			return out, err
		}
		out.marker = true
	}
	marked, err := tx.MarkBotChannel(ctx, store.BotChannelRow{ChannelID: ch.ID, CommunityID: cid, MarkedAt: now, MarkedBy: markedBy})
	if err != nil {
		return out, err
	}
	if marked {
		if err := tx.Audit(ctx, store.AuditRow{Actor: actor, Action: "bot.channel_marked", Target: ch.ID.String(), Detail: cid.String(), At: now}); err != nil {
			return out, err
		}
		out.marked = true
	}
	out.overwrites, err = putReleasesOverwrites(ctx, tx, cid, ch.ID, actor, have, now)
	return out, err
}

// releasesBotFixed is what R8 fixes for the Bot on the releases channel: it always views it and always sends there.
const releasesBotFixed = PermViewChannel | PermSendMessages

// releasesBot is the community's Bot as the releases channel's rules see it: its managed role and its user, either
// nil when there is no installation or it has none.
type releasesBot struct {
	role, user *id.ID
}

func releasesBotOf(ctx context.Context, tx store.Repository, cid id.ID) (releasesBot, error) {
	inst, err := tx.GetActiveBotInstallationByCommunity(ctx, cid)
	if errors.Is(err, store.ErrNotFound) {
		return releasesBot{}, nil
	}
	if err != nil {
		return releasesBot{}, err
	}
	var out releasesBot
	if inst.RoleID != nil && *inst.RoleID != (id.ID{}) {
		out.role = inst.RoleID
	}
	if inst.UserID != nil && *inst.UserID != (id.ID{}) {
		out.user = inst.UserID
	}
	return out, nil
}

// putReleasesOverwrites makes the overwrites on channel what the releases channel needs, keeping every other bit:
//   - @everyone denies send_messages;
//   - the Bot's managed role allows view_channel and send_messages (R8);
//   - an overwrite on the Bot's own user, if there is one, denies neither (R8).
//
// Each write has an audit row. When have is non-nil (a request), every bit a write changes must be one the actor
// holds in the channel, the overwrite route's checkBits (R9); the start-up restore passes nil. It reports whether it
// wrote one. A community whose Bot has no managed role gets the @everyone one only.
func putReleasesOverwrites(ctx context.Context, tx store.Repository, cid, channel id.ID, actor *id.ID, have *Bits, now int64) (bool, error) {
	base, err := loadCommunitySnapshotBase(ctx, tx, cid)
	if err != nil {
		return false, err
	}
	bot, err := releasesBotOf(ctx, tx, cid)
	if err != nil {
		return false, err
	}
	send, fixed := uint64(PermSendMessages), uint64(releasesBotFixed)
	type target struct {
		kind uint8
		id   id.ID
		// apply turns the current row into the wanted one; onlyIfFound skips a target with no row.
		apply       func(o store.OverwriteRow) store.OverwriteRow
		onlyIfFound bool
	}
	var targets []target
	if base.Everyone != (id.ID{}) {
		targets = append(targets, target{kind: overwriteRole, id: base.Everyone, apply: func(o store.OverwriteRow) store.OverwriteRow {
			o.Allow, o.Deny = o.Allow&^send, o.Deny|send
			return o
		}})
	}
	if bot.role != nil {
		targets = append(targets, target{kind: overwriteRole, id: *bot.role, apply: func(o store.OverwriteRow) store.OverwriteRow {
			o.Allow, o.Deny = o.Allow|fixed, o.Deny&^fixed
			return o
		}})
	}
	if bot.user != nil {
		targets = append(targets, target{kind: overwriteUser, id: *bot.user, onlyIfFound: true, apply: func(o store.OverwriteRow) store.OverwriteRow {
			o.Deny &^= fixed
			return o
		}})
	}
	existing, err := tx.ListOverwrites(ctx, channel)
	if err != nil {
		return false, err
	}
	wrote := false
	for _, tg := range targets {
		cur := store.OverwriteRow{ChannelID: channel, TargetKind: tg.kind, TargetID: tg.id}
		found := false
		for _, o := range existing {
			if o.TargetKind == tg.kind && o.TargetID == tg.id {
				cur, found = o, true
				break
			}
		}
		if !found && tg.onlyIfFound {
			continue
		}
		want := tg.apply(cur)
		if found && want == cur {
			continue
		}
		if have != nil {
			if err := checkBits(*have, Bits(want.Allow^cur.Allow), Bits(want.Deny^cur.Deny)); err != nil {
				return false, err
			}
		}
		if err := tx.PutOverwrite(ctx, want); err != nil {
			return false, err
		}
		if err := tx.Audit(ctx, store.AuditRow{Actor: actor, Action: "channel.overwrite.put", Target: channel.String(),
			Detail: fmt.Sprintf("%d:%s", tg.kind, tg.id), At: now}); err != nil {
			return false, err
		}
		wrote = true
	}
	return wrote, nil
}

// retireReleasePosts stamps every pending post of community cid that is not for channel as posted at now, so the
// Bot never posts into a channel that is no longer the releases channel. Retired, not deleted: the exactly-once
// key stays, and a channel that becomes the releases channel again gets only what is queued for it then.
func retireReleasePosts(ctx context.Context, tx store.Repository, cid, channel id.ID, now int64) error {
	pending, err := tx.ListPendingReleasePosts(ctx, cid)
	if err != nil {
		return err
	}
	for _, p := range pending {
		if p.ChannelID == channel {
			continue
		}
		if _, err := tx.MarkReleasePosted(ctx, cid, p.ChannelID, p.Tag, p.Event, now); err != nil {
			return err
		}
	}
	return nil
}

// PutReleases is PUT /v1/communities/{community}/releases [enabled uint, channel_id bstr16|null]: 204. Only a human
// member may call it (a Bot 403, a non-member 404). The rights it takes (ruling R9, fail closed):
//   - turning it on into the stored live releases channel (channel_id null or that channel): manage_channels in
//     that channel, overwrites applied;
//   - turning it on with channel_id null and no live releases channel: community-wide manage_channels, and the
//     server creates a fresh end-to-end text channel named "releases" in the same transaction;
//   - turning it on into any other existing channel: manage_community (the Bot-channel mark's authority) and
//     manage_channels in that channel;
//   - every overwrite write changes only bits the caller holds in the channel (checkBits);
//   - turning it off: manage_channels in the stored live channel, else community-wide.
//
// Turning it on (enabled 1) needs availability 0 (else 409 E_RELEASES_UNAVAILABLE) and a live end-to-end text
// channel of the community that is not its AFK channel and the caller can view (400 or 404, as a Bot-channel mark),
// while no other live channel carries the marker (409 E_CONFLICT: the old releases channel is reused until it is
// deleted). In one transaction it writes the marker, the Bot-channel mark, the overwrites (@everyone denies send;
// the Bot's role allows view and send, R8), the history policy All, retires the pending posts of any other channel,
// and upserts community_releases (enabled_at = now when it was off). After the commit the Bot feed hears a new mark,
// the Bot is proposed into the channel, ReleasesHooks hears a turn-on or a move, the poller is woken, and the members
// hear op 54 when anything changed.
//
// Turning it off (enabled 0) sets enabled = 0 only: the channel keeps its marker, its mark and its overwrites, and
// stays a read-only channel the owner may delete. channel_id is ignored.
func (d Deps) PutReleases(w http.ResponseWriter, r *http.Request) {
	s, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	cid, err := server.PathID(r, "community")
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if err := releasesCaller(r, d.Repo, cid, s); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if err := requireBotWire(s.WireVersion); err != nil {
		server.WriteError(w, err)
		return
	}
	var req putReleasesReq
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		server.WriteError(w, err)
		return
	}
	if req.Enabled > 1 {
		server.WriteError(w, server.Errorf(server.CodeInvalidRequest, "enabled is 0 or 1"))
		return
	}
	ctx := r.Context()
	var (
		channel         id.ID
		applied         releasesApplied
		settingChanged  bool
		turnedOnOrMoved bool
	)
	err = d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockBotCommunity(ctx, cid); err != nil {
			return notFound(err)
		}
		if err := releasesCaller(r, tx, cid, s); err != nil {
			return err
		}
		cur, err := communityReleases(ctx, tx, cid)
		if err != nil {
			return err
		}
		stored, storedLive, err := liveReleasesChannel(ctx, tx, cid, cur)
		if err != nil {
			return err
		}
		now := d.Clock.Now().Unix()
		if req.Enabled == 0 {
			// R9: off needs manage_channels in the stored channel; with none live, community-wide.
			if storedLive {
				if _, err := releasesChannelBits(ctx, tx, s.UserID, stored); err != nil {
					return err
				}
			} else if err := releasesCommunityManager(ctx, tx, cid, s.UserID); err != nil {
				return err
			}
			if !cur.Enabled {
				return nil
			}
			cur.Enabled, cur.UpdatedBy, cur.UpdatedAt = false, s.UserID, now
			if err := tx.PutCommunityReleases(ctx, cur); err != nil {
				return err
			}
			settingChanged = true
			return tx.Audit(ctx, store.AuditRow{Actor: &s.UserID, Action: "community.releases", Target: cid.String(), Detail: "releases.off", At: now})
		}
		avail, err := d.releasesAvailability(ctx, tx, cid)
		if err != nil {
			return err
		}
		if avail != releasesAvailable {
			return server.Errorf(server.CodeReleasesUnavailable, "the releases channel is unavailable")
		}
		// R9: which channel, and the rights it takes.
		switch {
		case req.Channel == nil && !storedLive:
			// None stored (or it was deleted): the server creates a fresh one, on community-wide manage_channels,
			// as the channel create route would.
			if err := releasesCommunityManager(ctx, tx, cid, s.UserID); err != nil {
				return err
			}
			fresh, err := createReleasesChannel(ctx, tx, cid, s.UserID, now)
			if err != nil {
				return err
			}
			channel = fresh.ID
		case req.Channel == nil || storedLive && *req.Channel == stored.ID:
			channel = stored.ID
		default:
			// An existing channel that is not the releases channel becomes a Bot channel: the authority the
			// Bot-channel mark route takes (manage_community), on top of manage_channels there.
			if _, _, err := humanForBot(r, tx, cid, s); err != nil {
				return err
			}
			channel = *req.Channel
		}
		if err := botChannelTarget(r, tx, cid, channel, s.UserID); err != nil {
			return err
		}
		all, err := tx.ListChannels(ctx, cid)
		if err != nil {
			return err
		}
		var ch store.ChannelRow
		for _, c := range all {
			if c.ID == channel {
				ch = c
			} else if isReleasesChannel(c) {
				return server.Errorf(server.CodeConflict, "another channel is the releases channel")
			}
		}
		if ch.ID != channel {
			return server.Errorf(server.CodeNotFound, "channel")
		}
		// manage_channels in the channel itself (lockManageable's check), which also covers the history policy; the
		// overwrite writes take the actor's bits there (checkBits).
		have, err := releasesChannelBits(ctx, tx, s.UserID, ch)
		if err != nil {
			return err
		}
		if applied, err = applyReleasesChannel(ctx, tx, cid, ch, &s.UserID, s.UserID, &have, now); err != nil {
			return err
		}
		depth, err := tx.GetChannelHistoryPolicy(ctx, channel)
		if err != nil {
			return err
		}
		if depth != historyDepthAll {
			if err := tx.SetChannelHistoryPolicy(ctx, channel, historyDepthAll, s.UserID, now); err != nil {
				return err
			}
			if err := tx.Audit(ctx, store.AuditRow{Actor: &s.UserID, Action: "channel.update", Target: channel.String(),
				Detail: fmt.Sprintf("history.depth:%d", historyDepthAll), At: now}); err != nil {
				return err
			}
		}
		turnedOnOrMoved = !cur.Enabled || cur.ChannelID == nil || *cur.ChannelID != channel
		if !turnedOnOrMoved {
			return nil
		}
		if err := retireReleasePosts(ctx, tx, cid, channel, now); err != nil {
			return err
		}
		next := store.CommunityReleasesRow{CommunityID: cid, Enabled: true, ChannelID: &channel, EnabledAt: cur.EnabledAt, UpdatedBy: s.UserID, UpdatedAt: now}
		if !cur.Enabled {
			next.EnabledAt = now
		}
		if err := tx.PutCommunityReleases(ctx, next); err != nil {
			return err
		}
		settingChanged = true
		return tx.Audit(ctx, store.AuditRow{Actor: &s.UserID, Action: "community.releases", Target: cid.String(), Detail: "releases.on", At: now})
	})
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	work := afterCommit(r)
	if applied.marked {
		d.botChannelEvents().BotChannelMarked(cid, channel)
	}
	if req.Enabled == 1 {
		// As a Bot-channel mark: the Bot is proposed into the channel's group (again, for what is still missing), and
		// a member's client commits the Add once op 54 tells it the Bot channels changed.
		if err := d.proposeBotInto(work, channel); err != nil {
			d.Log.WarnContext(ctx, "the Bot could not be proposed into the releases channel", "outcome", "propose_failed")
		}
	}
	if turnedOnOrMoved {
		if err := d.releasesHooks().Enabled(work, cid, channel); err != nil {
			d.Log.WarnContext(ctx, "the release posts did not hear the releases channel turned on", "outcome", "hook_failed")
		}
	}
	if settingChanged {
		d.releasesWake()
	}
	if settingChanged || applied.any() {
		d.BotChannelsNotify.Changed(work, cid)
	}
	w.WriteHeader(http.StatusNoContent)
}

// releasesChannelStaysMarked refuses 403 an unmark of channel while it is community cid's live releases channel
// and the setting is on: the Bot would stop posting with nothing to say why until the next start-up restored it.
func releasesChannelStaysMarked(ctx context.Context, tx store.Repository, cid, channel id.ID) error {
	row, err := communityReleases(ctx, tx, cid)
	if err != nil || !row.Enabled || row.ChannelID == nil || *row.ChannelID != channel {
		return err
	}
	if _, live, err := liveReleasesChannel(ctx, tx, cid, row); err != nil || !live {
		return err
	}
	return server.Errorf(server.CodeForbidden, "the releases channel stays a Bot channel while releases are on")
}

// releasesSendBitsFixed refuses 403 an overwrite change on the releases channel ch that would move any send_messages
// bit of the overwrite on (kind, target), move the view_channel bits of the Bot's managed role's overwrite, or leave
// an overwrite on the Bot's own user that denies it view_channel or send_messages (R8: the Bot always sees and sends
// there). next is the overwrite it would leave, nil for a delete. Every other bit may change, so the access picker
// works there.
func releasesSendBitsFixed(ctx context.Context, tx store.Repository, ch store.ChannelRow, kind uint8, target id.ID, next *store.OverwriteRow) error {
	if !isReleasesChannel(ch) || ch.CommunityID == nil {
		return nil
	}
	bot, err := releasesBotOf(ctx, tx, *ch.CommunityID)
	if err != nil {
		return err
	}
	fixed := uint64(PermSendMessages)
	if kind == overwriteRole && bot.role != nil && *bot.role == target {
		fixed = uint64(releasesBotFixed)
	}
	if kind == overwriteUser && bot.user != nil && *bot.user == target && next != nil && next.Deny&uint64(releasesBotFixed) != 0 {
		return server.Errorf(server.CodeForbidden, "the releases channel's posting rights are fixed")
	}
	rows, err := tx.ListOverwrites(ctx, ch.ID)
	if err != nil {
		return err
	}
	var cur store.OverwriteRow
	for _, o := range rows {
		if o.TargetKind == kind && o.TargetID == target {
			cur = o
			break
		}
	}
	var allow, deny uint64
	if next != nil {
		allow, deny = next.Allow, next.Deny
	}
	if (cur.Allow^allow)&fixed != 0 || (cur.Deny^deny)&fixed != 0 {
		return server.Errorf(server.CodeForbidden, "the releases channel's posting rights are fixed")
	}
	return nil
}

// EnsureReleasesChannels puts back, at start-up, what drifted on each enabled community's live releases channel:
// the marker, the Bot-channel mark and the two send overwrites, each with a null-actor audit row. The name, and
// everything else an owner may change, is left as it is. A community whose channel is deleted, or is no longer an
// end-to-end text channel, is skipped. A failure for one community is logged without ids and the others go on;
// the answer is how many communities had something put back. Never inside a request.
func EnsureReleasesChannels(ctx context.Context, repo store.Repository, dsvc DS, clk clock.Clock, log *slog.Logger) (int, error) {
	rows, err := repo.ListEnabledReleaseCommunities(ctx)
	if err != nil {
		return 0, err
	}
	n, failed := 0, 0
	for _, row := range rows {
		restored, err := ensureCommunityReleases(ctx, repo, dsvc, row.CommunityID, clk.Now().Unix(), log)
		if err != nil {
			failed++
			continue
		}
		if restored {
			n++
		}
	}
	if failed > 0 {
		log.ErrorContext(ctx, "the releases channel could not be restored in some communities", "failed", failed)
	}
	if n > 0 {
		log.InfoContext(ctx, "releases channel restore", "restored", n)
	}
	return n, nil
}

// ensureCommunityReleases is EnsureReleasesChannels for one community, in its own transaction under the community
// lock, reading the setting again there. After a commit that changed something the channel's members are
// materialised (with a delivery service), which proposes the Bot back in when its mark was restored.
func ensureCommunityReleases(ctx context.Context, repo store.Repository, dsvc DS, cid id.ID, now int64, log *slog.Logger) (bool, error) {
	var ch store.ChannelRow
	var applied releasesApplied
	err := repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockBotCommunity(ctx, cid); err != nil {
			return err
		}
		row, err := communityReleases(ctx, tx, cid)
		if err != nil || !row.Enabled {
			return err
		}
		var live bool
		if ch, live, err = liveReleasesChannel(ctx, tx, cid, row); err != nil || !live {
			return err
		}
		if ch.Kind != ChannelText || ch.Mode != ModeE2EE {
			return nil
		}
		com, err := tx.GetCommunity(ctx, cid)
		if err != nil {
			return err
		}
		applied, err = applyReleasesChannel(ctx, tx, cid, ch, nil, com.Owner, nil, now)
		return err
	})
	if err != nil || !applied.any() {
		return false, err
	}
	if dsvc != nil {
		fresh, err := repo.GetChannel(ctx, ch.ID)
		if err == nil {
			err = MaterialiseChannelMembers(ctx, repo, dsvc, fresh, now)
		}
		if err != nil {
			log.WarnContext(ctx, "the restored releases channel's members could not be materialised", "outcome", "materialise_failed")
		}
	}
	return true, nil
}
