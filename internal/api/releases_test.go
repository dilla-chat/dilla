package api_test

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// The releases channel, Task 16 (docs/superpowers/specs/2026-12-06-releases-channel-design.md): GET and PUT
// /v1/communities/{community}/releases, the server-written marker, and the posting rights it fixes.

const releasesMarker = `{"releases":"builtin"}`

// releasesGateway counts the op 54 frames the Bot-channel notifier delivers.
type releasesGateway struct {
	mu     sync.Mutex
	frames int
}

func (g *releasesGateway) DeliverUser(id.ID, gateway.Frame) {
	g.mu.Lock()
	defer g.mu.Unlock()
	g.frames++
}

func (g *releasesGateway) count() int {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.frames
}

// releasesHooks records ReleasesHooks.Enabled, and hands it and Deps.ReleasesPosted on to the release posts when a
// Task 17 test set them.
type releasesHooks struct {
	mu     sync.Mutex
	calls  []string
	next   api.ReleasesHooks
	posted func(id.ID)
}

func (h *releasesHooks) Enabled(ctx context.Context, community, channel id.ID) error {
	h.mu.Lock()
	h.calls = append(h.calls, community.String()+" "+channel.String())
	next := h.next
	h.mu.Unlock()
	if next != nil {
		return next.Enabled(ctx, community, channel)
	}
	return nil
}

func (h *releasesHooks) releasePosted(community id.ID) {
	h.mu.Lock()
	posted := h.posted
	h.mu.Unlock()
	if posted != nil {
		posted(community)
	}
}

func (h *releasesHooks) list() []string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return slices.Clone(h.calls)
}

// releasesFixture is the catalog fixture (an owner, an administrator, a plain member, a ready Bot and a text, a
// voice, a category, a readable and the AFK channel) with a moderator who holds manage_channels, the Bot's
// managed role, an instance whose Bot is enabled, and the channel and role routes mounted.
type releasesFixture struct {
	*catalogFixture
	moderator store.UserRow
	modTok    string
	everyone  id.ID
	botRole   id.ID
	gw        *releasesGateway
	hooks     *releasesHooks
	wakes     atomic.Int32
	group     *store.GroupRow
}

func newReleasesFixture(t *testing.T, repo store.Repository, tune func(*config.Config)) *releasesFixture {
	t.Helper()
	rf := &releasesFixture{gw: &releasesGateway{}, hooks: &releasesHooks{}}
	rf.catalogFixture = newCatalogFixtureMounted(t, repo, func(c *config.Config) {
		c.Bot.Enabled = true
		if tune != nil {
			tune(c)
		}
	}, func(d *api.Deps) {
		d.ReleasesWake = func() { rf.wakes.Add(1) }
		d.ReleasesHooks = rf.hooks
		d.ReleasesPosted = rf.hooks.releasePosted
		d.BotChannelsNotify = api.NewStructureNotifier(rf.gw, d.Repo, d.Log)
	}, func(m *server.Mux, d api.Deps) {
		routes := m.Wrapped(api.SessionRoute(d.Sessions, d.Limiter))
		roles := api.NewRoles(d.Repo, d.Clock, "dilla.test", d.Log)
		api.NewChannels(d.Repo, nil, d.Clock, 10, d.Log).WithRoles(roles).Register(routes)
		roles.Register(routes)
	})
	ctx := context.Background()
	now := rf.deps.Clock.Now().Unix()
	roles, err := repo.ListRoles(ctx, rf.community)
	if err != nil {
		t.Fatal(err)
	}
	for _, r := range roles {
		if r.Position == 0 {
			rf.everyone = r.ID
		}
	}
	rf.moderator, _, _, rf.modTok = seedKeyedSession(t, rf.deps)
	mods := store.RoleRow{ID: id.New(), CommunityID: rf.community, Name: "mods", Position: 3, Created: now,
		Allow: uint64(api.PermManageChannels | api.PermManageRoles)}
	bot := store.RoleRow{ID: id.New(), CommunityID: rf.community, Name: "bot_role", Position: 2, Created: now,
		Allow: uint64(api.PermViewChannel | api.PermSendMessages)}
	for _, role := range []store.RoleRow{mods, bot} {
		if err := repo.PutRole(ctx, role); err != nil {
			t.Fatal(err)
		}
	}
	if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: rf.community, UserID: rf.moderator.ID, Joined: now}); err != nil {
		t.Fatal(err)
	}
	if err := repo.PutMemberRole(ctx, rf.community, rf.moderator.ID, mods.ID); err != nil {
		t.Fatal(err)
	}
	if err := repo.PutMemberRole(ctx, rf.community, rf.botUser, bot.ID); err != nil {
		t.Fatal(err)
	}
	rf.botRole = bot.ID
	rf.setInstallation(t, func(row *store.BotInstallationRow) { row.RoleID = &bot.ID })
	return rf
}

// setInstallation rewrites the Bot's installation row.
func (f *releasesFixture) setInstallation(t *testing.T, change func(*store.BotInstallationRow)) {
	t.Helper()
	ctx := context.Background()
	if err := f.deps.Repo.Tx(ctx, func(tx store.Repository) error {
		row, err := tx.GetBotInstallation(ctx, f.installation)
		if err != nil {
			return err
		}
		change(&row)
		row.Revision++
		return tx.UpdateBotInstallation(ctx, row.ID, row.Revision-1, row)
	}); err != nil {
		t.Fatal(err)
	}
}

// eachReleasesEngine runs one releases test on SQLite and, when DILLA_TEST_PG names a server, on Postgres.
func eachReleasesEngine(t *testing.T, tune func(*config.Config), run func(t *testing.T, f *releasesFixture)) {
	t.Helper()
	engines := map[string]func(*testing.T) store.Repository{"sqlite": newAPIRepo}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		engines["postgres"] = func(t *testing.T) store.Repository { return botRegistrationPostgresRepo(t, dsn) }
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's service container")
	}
	for _, name := range []string{"sqlite", "postgres"} {
		open, ok := engines[name]
		if !ok {
			continue
		}
		t.Run(name, func(t *testing.T) { run(t, newReleasesFixture(t, open(t), tune)) })
	}
}

func (f *releasesFixture) releasesPath() string {
	return "/v1/communities/" + f.community.String() + "/releases"
}

func (f *releasesFixture) putReleases(t *testing.T, enabled uint64, channel *id.ID, token string) *httptest.ResponseRecorder {
	t.Helper()
	var ch any
	if channel != nil {
		ch = *channel
	}
	return putCBORAuth(f.h, f.releasesPath(), mustCBOR(t, []any{enabled, ch}), token)
}

type releasesState struct {
	enabled      uint64
	channel      *id.ID
	availability uint64
}

func (f *releasesFixture) getReleases(t *testing.T, token string) releasesState {
	t.Helper()
	rec := getAuth(f.h, f.releasesPath(), token)
	if rec.Code != http.StatusOK {
		t.Fatalf("GET releases = %d %x", rec.Code, rec.Body.Bytes())
	}
	var elems []cbor.RawMessage
	if err := cborx.Unmarshal(rec.Body.Bytes(), &elems); err != nil || len(elems) != 3 {
		t.Fatalf("releases %x: %v, want [enabled, channel_id|null, availability]", rec.Body.Bytes(), err)
	}
	var out releasesState
	if err := cborx.Unmarshal(elems[0], &out.enabled); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(elems[1], []byte{0xf6}) {
		var ch id.ID
		if err := cborx.Unmarshal(elems[1], &ch); err != nil {
			t.Fatalf("channel_id %x: %v", elems[1], err)
		}
		out.channel = &ch
	}
	if err := cborx.Unmarshal(elems[2], &out.availability); err != nil {
		t.Fatal(err)
	}
	return out
}

func (f *releasesFixture) turnOn(t *testing.T) {
	t.Helper()
	if rec := f.putReleases(t, 1, &f.text, f.ownerTok); rec.Code != http.StatusNoContent {
		t.Fatalf("turning it on = %d %x, want 204", rec.Code, rec.Body.Bytes())
	}
}

func (f *releasesFixture) channelRow(t *testing.T, ch id.ID) store.ChannelRow {
	t.Helper()
	row, err := f.deps.Repo.GetChannel(context.Background(), ch)
	if err != nil {
		t.Fatal(err)
	}
	return row
}

func (f *releasesFixture) overwrite(t *testing.T, ch id.ID, kind uint8, target id.ID) (store.OverwriteRow, bool) {
	t.Helper()
	rows, err := f.deps.Repo.ListOverwrites(context.Background(), ch)
	if err != nil {
		t.Fatal(err)
	}
	for _, o := range rows {
		if o.TargetKind == kind && o.TargetID == target {
			return o, true
		}
	}
	return store.OverwriteRow{}, false
}

func (f *releasesFixture) isBotChannel(t *testing.T, ch id.ID) bool {
	t.Helper()
	rows, err := f.deps.Repo.ListBotChannels(context.Background(), f.community)
	if err != nil {
		t.Fatal(err)
	}
	return slices.ContainsFunc(rows, func(r store.BotChannelRow) bool { return r.ChannelID == ch })
}

// wantLocked checks the marker, the Bot-channel mark and the two send overwrites on ch.
func (f *releasesFixture) wantLocked(t *testing.T, ch id.ID) {
	t.Helper()
	if got := string(f.channelRow(t, ch).SettingsJSON); got != releasesMarker {
		t.Fatalf("settings_json = %q, want the marker", got)
	}
	if !f.isBotChannel(t, ch) {
		t.Fatal("the releases channel is not a Bot channel")
	}
	every, ok := f.overwrite(t, ch, 0, f.everyone)
	if !ok || every.Deny&uint64(api.PermSendMessages) == 0 || every.Allow&uint64(api.PermSendMessages) != 0 {
		t.Fatalf("@everyone overwrite = %+v (present %v), want send_messages denied", every, ok)
	}
	bot, ok := f.overwrite(t, ch, 0, f.botRole)
	fixed := uint64(api.PermSendMessages | api.PermViewChannel)
	if !ok || bot.Allow&fixed != fixed || bot.Deny&fixed != 0 {
		t.Fatalf("Bot role overwrite = %+v (present %v), want view_channel and send_messages allowed", bot, ok)
	}
}

// check runs the post policy for a class-n upload by user into the text channel's group.
func (f *releasesFixture) check(t *testing.T, user id.ID, class uint8) error {
	t.Helper()
	ctx := context.Background()
	if f.group == nil {
		cid := f.community
		g := store.GroupRow{GroupID: id.New(), Binding: []byte{0x80}, Kind: api.GroupText, CommunityID: &cid, TargetID: f.text,
			Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1,
			Created: f.deps.Clock.Now().Unix()}
		if err := f.deps.Repo.CreateGroup(ctx, g); err != nil {
			t.Fatal(err)
		}
		f.group = &g
	}
	return api.PostPolicy{Repo: f.deps.Repo}.Check(ctx, *f.group, user, class, f.deps.Clock.Now().Unix())
}

func wantOnlyTheBot(t *testing.T, who string, err error) {
	t.Helper()
	se := wantPolicyRefusal(t, who+" posting in the releases channel", err, http.StatusForbidden, server.CodeForbidden)
	if se.Detail != "only the Bot posts in the releases channel" {
		t.Fatalf("%s: detail %q", who, se.Detail)
	}
}

func wantCode(t *testing.T, label string, rec *httptest.ResponseRecorder, status int, code server.Code) {
	t.Helper()
	if rec.Code != status || !bytes.Contains(rec.Body.Bytes(), []byte(code)) {
		t.Fatalf("%s = %d %q, want %d %s", label, rec.Code, rec.Body.Bytes(), status, code)
	}
}

func TestOnlyTheOwnerOrManageChannelsTurnsItOn(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		if rec := f.putReleases(t, 1, &f.text, f.memberTok); rec.Code != http.StatusForbidden {
			t.Fatalf("a plain member = %d, want 403", rec.Code)
		}
		if rec := f.putReleases(t, 1, &f.text, f.botTok); rec.Code != http.StatusForbidden {
			t.Fatalf("the Bot = %d, want 403", rec.Code)
		}
		_, _, _, outsider := seedKeyedSession(t, f.deps)
		if rec := f.putReleases(t, 1, &f.text, outsider); rec.Code != http.StatusNotFound {
			t.Fatalf("a non-member = %d, want 404", rec.Code)
		}
		if rec := getAuth(f.h, f.releasesPath(), outsider); rec.Code != http.StatusNotFound {
			t.Fatalf("a non-member reading = %d, want 404", rec.Code)
		}
		// Another community's channel, named through this one, is no channel of it.
		ctx := context.Background()
		now := f.deps.Clock.Now().Unix()
		other := id.New()
		if err := f.deps.Repo.CreateCommunity(ctx, store.CommunityRow{ID: other, Owner: f.member.ID, Name: "other", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
			t.Fatal(err)
		}
		foreign := store.ChannelRow{ID: id.New(), CommunityID: &other, Kind: api.ChannelText, Name: "rel", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
		if err := f.deps.Repo.CreateChannel(ctx, foreign); err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 1, &foreign.ID, f.ownerTok); rec.Code != http.StatusNotFound {
			t.Fatalf("another community's channel = %d, want 404", rec.Code)
		}
		if rec := putCBORAuth(f.h, "/v1/communities/"+other.String()+"/releases", mustCBOR(t, []any{uint64(1), foreign.ID}), f.ownerTok); rec.Code != http.StatusNotFound {
			t.Fatalf("a community the owner is not in = %d, want 404", rec.Code)
		}
		if got := f.getReleases(t, f.memberTok); got.enabled != 0 || got.channel != nil {
			t.Fatalf("after the refusals: %+v, want off", got)
		}
		if rec := putCBORAuth(f.h, f.releasesPath(), mustCBOR(t, []any{uint64(2), f.text}), f.ownerTok); rec.Code != http.StatusBadRequest {
			t.Fatalf("enabled 2 = %d, want 400", rec.Code)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusNoContent {
			t.Fatalf("a manage_channels holder = %d %x, want 204", rec.Code, rec.Body.Bytes())
		}
		got := f.getReleases(t, f.memberTok)
		if got.enabled != 1 || got.channel == nil || *got.channel == f.text || got.availability != 0 {
			t.Fatalf("a member reads %+v, want on in the text channel", got)
		}
		if rec := f.putReleases(t, 0, nil, f.adminTok); rec.Code != http.StatusNoContent {
			t.Fatalf("an administrator turning it off = %d, want 204", rec.Code)
		}
		if rec := f.putReleases(t, 1, got.channel, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("the owner = %d, want 204", rec.Code)
		}
	})
}

func TestTurningOnMarksAndLocksTheChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		// An @everyone overwrite that is already there keeps its other bits.
		if err := f.deps.Repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: f.text, TargetKind: 0, TargetID: f.everyone,
			Allow: uint64(api.PermAddReactions | api.PermSendMessages), Deny: uint64(api.PermAttachFiles)}); err != nil {
			t.Fatal(err)
		}
		f.turnOn(t)
		f.wantLocked(t, f.text)
		every, _ := f.overwrite(t, f.text, 0, f.everyone)
		if every.Allow != uint64(api.PermAddReactions) || every.Deny != uint64(api.PermAttachFiles|api.PermSendMessages) {
			t.Fatalf("@everyone overwrite = %+v, want its other bits kept", every)
		}
		depth, err := f.deps.Repo.GetChannelHistoryPolicy(ctx, f.text)
		if err != nil || depth != -1 {
			t.Fatalf("history depth = %d %v, want -1 (all)", depth, err)
		}
		row, err := f.deps.Repo.GetCommunityReleases(ctx, f.community)
		if err != nil || !row.Enabled || row.ChannelID == nil || *row.ChannelID != f.text || row.EnabledAt != f.deps.Clock.Now().Unix() ||
			row.UpdatedBy != f.owner.ID {
			t.Fatalf("community_releases = %+v %v", row, err)
		}
		want := "marked " + f.community.String() + " " + f.text.String()
		if got := f.events.list(); !slices.Equal(got, []string{want}) {
			t.Fatalf("Bot channel events = %v, want [%s]", got, want)
		}
		if got := f.hooks.list(); !slices.Equal(got, []string{f.community.String() + " " + f.text.String()}) {
			t.Fatalf("ReleasesHooks.Enabled = %v", got)
		}
		if f.wakes.Load() != 1 {
			t.Fatalf("the poller was woken %d times, want 1", f.wakes.Load())
		}
		// P18: the members hear op 54, so their clients read the Bot channels again and commit the Bot's Add.
		if f.gw.count() == 0 {
			t.Fatal("turning it on sent no community_changed")
		}
		// The same PUT again changes nothing and tells nobody.
		frames := f.gw.count()
		f.turnOn(t)
		if f.gw.count() != frames || f.wakes.Load() != 1 || len(f.hooks.list()) != 1 || len(f.events.list()) != 1 {
			t.Fatalf("a repeated PUT: frames %d -> %d, wakes %d, hooks %v, events %v", frames, f.gw.count(), f.wakes.Load(), f.hooks.list(), f.events.list())
		}
		if again, _ := f.deps.Repo.GetCommunityReleases(ctx, f.community); again.EnabledAt != row.EnabledAt {
			t.Fatalf("enabled_at moved on a repeated PUT: %d -> %d", row.EnabledAt, again.EnabledAt)
		}
	})
}

func TestAvailabilityNamesTheReason(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		if got := f.getReleases(t, f.memberTok).availability; got != 0 {
			t.Fatalf("a ready Bot and a feed: availability %d, want 0", got)
		}
		f.setInstallation(t, func(row *store.BotInstallationRow) { row.State = store.BotInstallationDisabled })
		if got := f.getReleases(t, f.memberTok).availability; got != 2 {
			t.Fatalf("a Bot that is not ready: availability %d, want 2", got)
		}
	})
	eachReleasesEngine(t, func(c *config.Config) { c.Bot.Enabled = false }, func(t *testing.T, f *releasesFixture) {
		if got := f.getReleases(t, f.memberTok).availability; got != 1 {
			t.Fatalf("no Bot on the instance: availability %d, want 1", got)
		}
	})
	eachReleasesEngine(t, func(c *config.Config) { c.Releases.FeedURL = "" }, func(t *testing.T, f *releasesFixture) {
		if got := f.getReleases(t, f.memberTok).availability; got != 1 {
			t.Fatalf("an empty feed_url: availability %d, want 1", got)
		}
	})
}

func TestTurningOnWhileUnavailableIsRefused(t *testing.T) {
	eachReleasesEngine(t, func(c *config.Config) { c.Releases.FeedURL = "" }, func(t *testing.T, f *releasesFixture) {
		wantCode(t, "turning it on with no feed", f.putReleases(t, 1, &f.text, f.ownerTok), http.StatusConflict, server.CodeReleasesUnavailable)
		if f.isBotChannel(t, f.text) || string(f.channelRow(t, f.text).SettingsJSON) == releasesMarker {
			t.Fatal("a refused turn-on wrote the mark or the marker")
		}
		// Turning it off is always allowed.
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("turning it off = %d", rec.Code)
		}
	})
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.setInstallation(t, func(row *store.BotInstallationRow) { row.State = store.BotInstallationDisabled })
		wantCode(t, "turning it on with no ready Bot", f.putReleases(t, 1, &f.text, f.ownerTok), http.StatusConflict, server.CodeReleasesUnavailable)
		if _, err := f.deps.Repo.GetCommunityReleases(context.Background(), f.community); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("a refused turn-on wrote the setting: %v", err)
		}
	})
}

func TestTheAFKChannelCannotBeTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		for name, ch := range map[string]id.ID{"AFK": f.afk, "voice": f.voice, "category": f.category, "readable": f.readable} {
			if rec := f.putReleases(t, 1, &ch, f.ownerTok); rec.Code != http.StatusBadRequest {
				t.Fatalf("the %s channel = %d %x, want 400", name, rec.Code, rec.Body.Bytes())
			}
			if string(f.channelRow(t, ch).SettingsJSON) == releasesMarker {
				t.Fatalf("the %s channel carries the marker", name)
			}
		}
		if _, err := f.deps.Repo.GetCommunityReleases(context.Background(), f.community); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("a refused turn-on wrote the setting: %v", err)
		}
	})
}

func TestOwnerCannotPostInTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		if err := f.check(t, f.owner.ID, 0); err != nil {
			t.Fatalf("the owner before turning it on: %v", err)
		}
		f.turnOn(t)
		wantOnlyTheBot(t, "the owner", f.check(t, f.owner.ID, 0))
	})
}

func TestAdministratorCannotPostInTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		wantOnlyTheBot(t, "an administrator", f.check(t, f.admin.ID, 0))
	})
}

func TestModeratorAndMemberCannotPostInTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		wantOnlyTheBot(t, "a moderator", f.check(t, f.moderator.ID, 0))
		wantOnlyTheBot(t, "a member", f.check(t, f.member.ID, 0))
		// Whatever their bits: a member overwrite that allows send_messages, written past the routes, changes nothing.
		if err := f.deps.Repo.PutOverwrite(context.Background(), store.OverwriteRow{ChannelID: f.text, TargetKind: 1, TargetID: f.member.ID,
			Allow: uint64(api.PermSendMessages)}); err != nil {
			t.Fatal(err)
		}
		wantOnlyTheBot(t, "a member allowed send_messages", f.check(t, f.member.ID, 0))
	})
}

func TestBotPostsAndMembersReactInTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		if err := f.check(t, f.botUser, 0); err != nil {
			t.Fatalf("the Bot's post: %v", err)
		}
		for name, user := range map[string]id.ID{"owner": f.owner.ID, "member": f.member.ID, "moderator": f.moderator.ID} {
			if err := f.check(t, user, 1); err != nil {
				t.Fatalf("the %s's reaction (class 1): %v", name, err)
			}
		}
	})
}

func (f *releasesFixture) overwritePath(kind string, target id.ID) string {
	return "/v1/channels/" + f.text.String() + "/overwrites/" + kind + "/" + target.String()
}

func TestReleasesOverwritesKeepTheirSendBits(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		send := uint64(api.PermSendMessages)
		fixed := func(label string, rec *httptest.ResponseRecorder) {
			t.Helper()
			if rec.Code != http.StatusForbidden || !strings.Contains(rec.Body.String(), "the releases channel's posting rights are fixed") {
				t.Fatalf("%s = %d %q, want 403", label, rec.Code, rec.Body.String())
			}
		}
		// A moderator holds no send_messages there to hand out at all.
		if rec := putCBORAuth(f.h, f.overwritePath("0", f.everyone), mustCBOR(t, []any{send, uint64(0)}), f.modTok); rec.Code != http.StatusForbidden {
			t.Fatalf("a moderator allowing @everyone to send = %d, want 403", rec.Code)
		}
		for _, tok := range []string{f.ownerTok, f.adminTok} {
			fixed("@everyone without the deny", putCBORAuth(f.h, f.overwritePath("0", f.everyone), mustCBOR(t, []any{uint64(0), uint64(0)}), tok))
			fixed("@everyone allowed to send", putCBORAuth(f.h, f.overwritePath("0", f.everyone), mustCBOR(t, []any{send, uint64(0)}), tok))
			fixed("deleting @everyone's", deleteAuthCBOR(f.h, f.overwritePath("0", f.everyone), tok))
			fixed("the Bot role without the allow", putCBORAuth(f.h, f.overwritePath("0", f.botRole), mustCBOR(t, []any{uint64(0), uint64(0)}), tok))
			fixed("the Bot role denied", putCBORAuth(f.h, f.overwritePath("0", f.botRole), mustCBOR(t, []any{uint64(0), send}), tok))
			fixed("deleting the Bot role's", deleteAuthCBOR(f.h, f.overwritePath("0", f.botRole), tok))
			fixed("a member allowed to send", putCBORAuth(f.h, f.overwritePath("1", f.member.ID), mustCBOR(t, []any{send, uint64(0)}), tok))
			fixed("a member denied", putCBORAuth(f.h, f.overwritePath("1", f.member.ID), mustCBOR(t, []any{uint64(0), send}), tok))
		}
		f.wantLocked(t, f.text)
		if _, ok := f.overwrite(t, f.text, 1, f.member.ID); ok {
			t.Fatal("a refused member overwrite was written")
		}
	})
}

func TestTheViewBitStillChangesOnTheReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		send, view := uint64(api.PermSendMessages), uint64(api.PermViewChannel)
		// The access picker hides the channel from everyone and lets one member back in.
		if rec := putCBORAuth(f.h, f.overwritePath("0", f.everyone), mustCBOR(t, []any{uint64(0), view | send}), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("denying @everyone the view = %d %q", rec.Code, rec.Body.String())
		}
		if rec := getAuth(f.h, "/v1/channels/"+f.text.String()+"/permissions", f.memberTok); rec.Code != http.StatusNotFound {
			t.Fatalf("the member still views it: %d", rec.Code)
		}
		if got := f.getReleases(t, f.memberTok); got.enabled != 1 || got.channel != nil {
			t.Fatalf("a member who cannot view the channel reads %+v, want its id hidden", got)
		}
		if rec := putCBORAuth(f.h, f.overwritePath("1", f.member.ID), mustCBOR(t, []any{view, uint64(0)}), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("letting a member view it = %d %q", rec.Code, rec.Body.String())
		}
		if rec := getAuth(f.h, "/v1/channels/"+f.text.String()+"/permissions", f.memberTok); rec.Code != http.StatusOK {
			t.Fatalf("the member does not view it again: %d", rec.Code)
		}
		if rec := putCBORAuth(f.h, f.overwritePath("0", f.botRole), mustCBOR(t, []any{send | view | uint64(api.PermAddReactions), uint64(0)}), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("adding a bit to the Bot role's = %d %q", rec.Code, rec.Body.String())
		}
		if rec := deleteAuthCBOR(f.h, f.overwritePath("1", f.member.ID), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("deleting the member's view = %d %q", rec.Code, rec.Body.String())
		}
		f.wantLocked(t, f.text)
		if err := f.check(t, f.botUser, 0); err != nil {
			t.Fatalf("the Bot's post after the access changes: %v", err)
		}
	})
}

func TestDriftIsRestoredAndARenameSurvives(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		repo := f.deps.Repo
		f.turnOn(t)
		name := "notes"
		if rec := doBotCBOR(f.h, http.MethodPatch, "/v1/channels/"+f.text.String(), mustCBOR(t, []any{name, nil, nil, nil, nil, nil, nil}), "Bearer "+f.ownerTok); rec.Code != http.StatusOK && rec.Code != http.StatusNoContent {
			t.Fatalf("rename = %d %q", rec.Code, rec.Body.String())
		}
		// Drift written past the routes (a rollback, a hand edit): the marker, the mark and both overwrites go.
		row := f.channelRow(t, f.text)
		row.SettingsJSON = []byte(`{}`)
		if err := repo.UpdateChannel(ctx, row); err != nil {
			t.Fatal(err)
		}
		if _, err := repo.UnmarkBotChannel(ctx, f.community, f.text); err != nil {
			t.Fatal(err)
		}
		if err := repo.DeleteOverwrite(ctx, f.text, 0, f.everyone); err != nil {
			t.Fatal(err)
		}
		if err := repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: f.text, TargetKind: 0, TargetID: f.botRole, Deny: uint64(api.PermSendMessages)}); err != nil {
			t.Fatal(err)
		}
		systemRows := func() int {
			t.Helper()
			rows, err := repo.ListAudit(ctx, 0, 10_000)
			if err != nil {
				t.Fatal(err)
			}
			n := 0
			for _, a := range rows {
				if a.Actor == nil && a.Target == f.text.String() {
					n++
				}
			}
			return n
		}
		before := systemRows()
		log := slog.New(slog.DiscardHandler)
		n, err := api.EnsureReleasesChannels(ctx, repo, nil, f.deps.Clock, log)
		if err != nil || n != 1 {
			t.Fatalf("EnsureReleasesChannels = %d %v, want 1", n, err)
		}
		f.wantLocked(t, f.text)
		if got := f.channelRow(t, f.text).Name; got != name {
			t.Fatalf("the name is %q after the restore, want %q", got, name)
		}
		if got := systemRows() - before; got != 4 {
			t.Fatalf("%d new system audit rows, want 4 (marker, mark, two overwrites)", got)
		}
		// Nothing left to restore.
		if n, err := api.EnsureReleasesChannels(ctx, repo, nil, f.deps.Clock, log); err != nil || n != 0 {
			t.Fatalf("a second restore = %d %v, want 0", n, err)
		}
		// A community that turned it off is not restored.
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("off = %d", rec.Code)
		}
		if err := repo.DeleteOverwrite(ctx, f.text, 0, f.everyone); err != nil {
			t.Fatal(err)
		}
		if n, err := api.EnsureReleasesChannels(ctx, repo, nil, f.deps.Clock, log); err != nil || n != 0 {
			t.Fatalf("a restore while off = %d %v, want 0", n, err)
		}
	})
}

func TestTurningOffKeepsTheMarkerAndTheChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		f.turnOn(t)
		pending := store.ReleasePostRow{CommunityID: f.community, ChannelID: f.text, Tag: "v1.0.0", Event: store.ReleaseEventPublished,
			Kind: store.ReleaseKindServer, CreatedAt: f.deps.Clock.Now().Unix()}
		if _, err := f.deps.Repo.PutReleasePost(ctx, pending); err != nil {
			t.Fatal(err)
		}
		frames, wakes := f.gw.count(), f.wakes.Load()
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("off = %d %q", rec.Code, rec.Body.String())
		}
		got := f.getReleases(t, f.memberTok)
		if got.enabled != 0 || got.channel == nil || *got.channel != f.text {
			t.Fatalf("after off: %+v, want off with the channel kept", got)
		}
		f.wantLocked(t, f.text)
		wantOnlyTheBot(t, "the owner after off", f.check(t, f.owner.ID, 0))
		if rows, err := f.deps.Repo.ListEnabledReleaseCommunities(ctx); err != nil || len(rows) != 0 {
			t.Fatalf("enabled communities after off: %v %v", rows, err)
		}
		// Off sets enabled = 0 only: the pending post stays, and is skipped while the community is off.
		if rows, err := f.deps.Repo.ListPendingReleasePosts(ctx, f.community); err != nil || len(rows) != 1 {
			t.Fatalf("pending posts after off: %v %v", rows, err)
		}
		if f.wakes.Load() != wakes+1 || f.gw.count() == frames {
			t.Fatalf("off: wakes %d -> %d, frames %d -> %d", wakes, f.wakes.Load(), frames, f.gw.count())
		}
		// Off again tells nobody.
		frames, wakes = f.gw.count(), f.wakes.Load()
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("off again = %d", rec.Code)
		}
		if f.wakes.Load() != wakes || f.gw.count() != frames {
			t.Fatal("a second off notified")
		}
		// On again with no channel named reuses the marked one.
		if rec := f.putReleases(t, 1, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("on again = %d %q", rec.Code, rec.Body.String())
		}
		if got := f.getReleases(t, f.memberTok); got.enabled != 1 || got.channel == nil || *got.channel != f.text {
			t.Fatalf("on again: %+v", got)
		}
	})
}

// A move happens only once the marked channel is gone: while it lives, no other channel takes the marker. The
// old channel's pending posts are retired, so the Bot never posts into a channel that is no longer the releases
// channel.
func TestMovingTheReleasesChannelRetiresTheOldPendingPosts(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		repo := f.deps.Repo
		now := f.deps.Clock.Now().Unix()
		f.turnOn(t)
		cid := f.community
		second := store.ChannelRow{ID: id.New(), CommunityID: &cid, Kind: api.ChannelText, Mode: api.ModeE2EE, Name: "releases", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
		if err := repo.CreateChannel(ctx, second); err != nil {
			t.Fatal(err)
		}
		wantCode(t, "a second releases channel", f.putReleases(t, 1, &second.ID, f.ownerTok), http.StatusConflict, server.CodeConflict)
		if _, err := repo.PutReleasePost(ctx, store.ReleasePostRow{CommunityID: cid, ChannelID: f.text, Tag: "v1.0.0", Event: store.ReleaseEventPublished,
			Kind: store.ReleaseKindServer, CreatedAt: now}); err != nil {
			t.Fatal(err)
		}
		if rec := deleteAuthCBOR(f.h, "/v1/channels/"+f.text.String(), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("deleting the releases channel = %d %q", rec.Code, rec.Body.String())
		}
		if got := f.getReleases(t, f.ownerTok); got.enabled != 1 || got.channel != nil {
			t.Fatalf("after the delete: %+v, want on with a null channel", got)
		}
		if rec := f.putReleases(t, 1, &second.ID, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("moving it = %d %q", rec.Code, rec.Body.String())
		}
		f.wantLocked(t, second.ID)
		if rows, err := repo.ListPendingReleasePosts(ctx, cid); err != nil || len(rows) != 0 {
			t.Fatalf("pending posts after the move: %+v %v, want the old channel's retired", rows, err)
		}
		if got := f.hooks.list(); len(got) != 2 || got[1] != cid.String()+" "+second.ID.String() {
			t.Fatalf("ReleasesHooks.Enabled = %v, want the move heard", got)
		}
	})
}

func TestAChannelPatchCannotMakeItReadable(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		patch := func(body []any) *httptest.ResponseRecorder {
			return doBotCBOR(f.h, http.MethodPatch, "/v1/channels/"+f.text.String(), mustCBOR(t, body), "Bearer "+f.ownerTok)
		}
		if rec := patch([]any{nil, nil, uint64(api.ModeReadable), nil, nil, nil, nil}); rec.Code != http.StatusForbidden {
			t.Fatalf("making it readable = %d %q, want 403", rec.Code, rec.Body.String())
		}
		if rec := patch([]any{nil, nil, nil, uint64(2), nil, nil, nil}); rec.Code != http.StatusForbidden {
			t.Fatalf("making it discoverable = %d %q, want 403", rec.Code, rec.Body.String())
		}
		if rec := patch([]any{"announcements", "what changed", nil, nil, nil, nil, nil}); rec.Code != http.StatusOK && rec.Code != http.StatusNoContent {
			t.Fatalf("a rename and a topic = %d %q", rec.Code, rec.Body.String())
		}
		row := f.channelRow(t, f.text)
		if row.Mode != api.ModeE2EE || row.Name != "announcements" {
			t.Fatalf("channel = %+v", row)
		}
		f.wantLocked(t, f.text)
	})
}

func TestTheReleasesChannelCannotBeUnmarked(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		if rec := deleteAuthCBOR(f.h, f.botChannelPath(f.text), f.ownerTok); rec.Code != http.StatusForbidden {
			t.Fatalf("unmarking the releases channel = %d %q, want 403", rec.Code, rec.Body.String())
		}
		if !f.isBotChannel(t, f.text) {
			t.Fatal("the releases channel lost its mark")
		}
		if got := f.events.list(); len(got) != 1 {
			t.Fatalf("events = %v, want the mark only", got)
		}
		// Turned off, it is an ordinary Bot channel again for the Bot-channel route.
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("off = %d", rec.Code)
		}
		if rec := deleteAuthCBOR(f.h, f.botChannelPath(f.text), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("unmarking while off = %d %q, want 204", rec.Code, rec.Body.String())
		}
	})
}

// The defaults: a Deps with no ReleasesHooks and no ReleasesWake turns it on.
func TestReleasesHooksDefaultToNoop(t *testing.T) {
	var _ api.ReleasesHooks = api.NoReleasesHooks{}
	f := newCatalogFixtureMounted(t, newAPIRepo(t), func(c *config.Config) { c.Bot.Enabled = true }, nil, nil)
	ctx := context.Background()
	now := f.deps.Clock.Now().Unix()
	role := store.RoleRow{ID: id.New(), CommunityID: f.community, Name: "bot_role", Position: 2, Created: now, Allow: uint64(api.PermViewChannel | api.PermSendMessages)}
	if err := f.deps.Repo.PutRole(ctx, role); err != nil {
		t.Fatal(err)
	}
	rf := &releasesFixture{catalogFixture: f}
	rf.setInstallation(t, func(row *store.BotInstallationRow) { row.RoleID = &role.ID })
	rf.turnOn(t)
}

// Fix round 1, ruling R9: the rights turning it on takes are the channel's own, and R8: the Bot always sees and sends
// in the releases channel.

func TestAModeratorDeniedManageChannelsThereCannotTurnItOn(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		f.turnOn(t)
		// The moderator holds manage_channels community-wide, but a member overwrite denies it in the channel.
		deny := store.OverwriteRow{ChannelID: f.text, TargetKind: 1, TargetID: f.moderator.ID, Deny: uint64(api.PermManageChannels)}
		if err := f.deps.Repo.PutOverwrite(ctx, deny); err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 0, nil, f.modTok); rec.Code != http.StatusForbidden {
			t.Fatalf("turning it off = %d %q, want 403", rec.Code, rec.Body.String())
		}
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("the owner turning it off = %d", rec.Code)
		}
		for name, ch := range map[string]*id.ID{"null": nil, "the stored channel": &f.text} {
			if rec := f.putReleases(t, 1, ch, f.modTok); rec.Code != http.StatusForbidden {
				t.Fatalf("turning it on (%s) = %d %q, want 403", name, rec.Code, rec.Body.String())
			}
		}
		if got := f.getReleases(t, f.ownerTok); got.enabled != 0 {
			t.Fatalf("after the refusals: %+v, want off", got)
		}
		// Without the overwrite the same moderator turns it back on.
		if err := f.deps.Repo.DeleteOverwrite(ctx, f.text, 1, f.moderator.ID); err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusNoContent {
			t.Fatalf("turning it on with the right there = %d %q", rec.Code, rec.Body.String())
		}
	})
}

func TestMarkingAnExistingChannelNeedsManageCommunity(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		if rec := f.putReleases(t, 1, &f.text, f.modTok); rec.Code != http.StatusForbidden {
			t.Fatalf("a manage_channels holder naming #bot = %d %q, want 403", rec.Code, rec.Body.String())
		}
		if f.isBotChannel(t, f.text) || string(f.channelRow(t, f.text).SettingsJSON) == releasesMarker {
			t.Fatal("a refused turn-on marked the existing channel")
		}
		if _, ok := f.overwrite(t, f.text, 0, f.everyone); ok {
			t.Fatal("a refused turn-on wrote an overwrite")
		}
		if depth, _ := f.deps.Repo.GetChannelHistoryPolicy(context.Background(), f.text); depth == -1 {
			t.Fatal("a refused turn-on opened the channel's history")
		}
		// An administrator holds manage_community.
		if rec := f.putReleases(t, 1, &f.text, f.adminTok); rec.Code != http.StatusNoContent {
			t.Fatalf("an administrator = %d %q, want 204", rec.Code, rec.Body.String())
		}
		f.wantLocked(t, f.text)
	})
}

func TestANullChannelCreatesAFreshReleasesChannel(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		before, err := f.deps.Repo.ListChannels(ctx, f.community)
		if err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusNoContent {
			t.Fatalf("a manage_channels holder turning it on = %d %q, want 204", rec.Code, rec.Body.String())
		}
		got := f.getReleases(t, f.memberTok)
		if got.channel == nil {
			t.Fatal("no releases channel")
		}
		fresh := f.channelRow(t, *got.channel)
		for _, c := range before {
			if c.ID == fresh.ID {
				t.Fatal("an existing channel was used")
			}
			if c.Position < api.AFKBuiltinPosition && c.Position >= fresh.Position {
				t.Fatalf("the fresh channel sits at %d, not after %q at %d", fresh.Position, c.Name, c.Position)
			}
		}
		if fresh.Name != "releases" || fresh.Kind != api.ChannelText || fresh.Mode != api.ModeE2EE || fresh.Visibility != 0 {
			t.Fatalf("fresh channel = %+v", fresh)
		}
		f.wantLocked(t, fresh.ID)
		if depth, err := f.deps.Repo.GetChannelHistoryPolicy(ctx, fresh.ID); err != nil || depth != -1 {
			t.Fatalf("history depth %d %v", depth, err)
		}
		// Deleted, a null turn-on makes another one.
		if rec := deleteAuthCBOR(f.h, "/v1/channels/"+fresh.ID.String(), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("delete = %d", rec.Code)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusNoContent {
			t.Fatalf("again = %d %q", rec.Code, rec.Body.String())
		}
		if again := f.getReleases(t, f.memberTok); again.channel == nil || *again.channel == fresh.ID {
			t.Fatalf("after the delete: %+v, want a new channel", again)
		}
	})
}

func TestTheSendOverwritesGoThroughTheActorsBits(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		repo := f.deps.Repo
		f.turnOn(t)
		if rec := f.putReleases(t, 0, nil, f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("off = %d", rec.Code)
		}
		// The send overwrites went (written past the routes), and the moderator holds no send_messages in the channel.
		for _, role := range []id.ID{f.everyone, f.botRole} {
			if err := repo.DeleteOverwrite(ctx, f.text, 0, role); err != nil {
				t.Fatal(err)
			}
		}
		if err := repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: f.text, TargetKind: 1, TargetID: f.moderator.ID, Deny: uint64(api.PermSendMessages)}); err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusForbidden {
			t.Fatalf("a moderator without send_messages there = %d %q, want 403", rec.Code, rec.Body.String())
		}
		for _, role := range []id.ID{f.everyone, f.botRole} {
			if _, ok := f.overwrite(t, f.text, 0, role); ok {
				t.Fatal("a refused turn-on wrote a send overwrite")
			}
		}
		if got := f.getReleases(t, f.ownerTok); got.enabled != 0 {
			t.Fatalf("after the refusal: %+v", got)
		}
		if err := repo.DeleteOverwrite(ctx, f.text, 1, f.moderator.ID); err != nil {
			t.Fatal(err)
		}
		if rec := f.putReleases(t, 1, nil, f.modTok); rec.Code != http.StatusNoContent {
			t.Fatalf("the moderator holding send_messages = %d %q", rec.Code, rec.Body.String())
		}
		f.wantLocked(t, f.text)
	})
}

func TestHidingTheChannelFromEveryoneLeavesTheBotSeeingIt(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		f.turnOn(t)
		send, view := uint64(api.PermSendMessages), uint64(api.PermViewChannel)
		if rec := putCBORAuth(f.h, f.overwritePath("0", f.everyone), mustCBOR(t, []any{uint64(0), view | send}), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("hiding it from @everyone = %d %q", rec.Code, rec.Body.String())
		}
		if err := f.check(t, f.botUser, 0); err != nil {
			t.Fatalf("the Bot's post with the channel hidden from @everyone: %v", err)
		}
		fixed := func(label string, rec *httptest.ResponseRecorder) {
			t.Helper()
			if rec.Code != http.StatusForbidden {
				t.Fatalf("%s = %d %q, want 403", label, rec.Code, rec.Body.String())
			}
		}
		fixed("the Bot role without view", putCBORAuth(f.h, f.overwritePath("0", f.botRole), mustCBOR(t, []any{send, uint64(0)}), f.ownerTok))
		fixed("the Bot role denied view", putCBORAuth(f.h, f.overwritePath("0", f.botRole), mustCBOR(t, []any{send, view}), f.ownerTok))
		fixed("deleting the Bot role's", deleteAuthCBOR(f.h, f.overwritePath("0", f.botRole), f.ownerTok))
		f.wantLocked(t, f.text)
		if err := f.check(t, f.botUser, 0); err != nil {
			t.Fatalf("the Bot's post after the refusals: %v", err)
		}
	})
}

func TestAMemberOverwriteCannotHideTheChannelFromTheBot(t *testing.T) {
	eachReleasesEngine(t, nil, func(t *testing.T, f *releasesFixture) {
		ctx := context.Background()
		f.turnOn(t)
		send, view := uint64(api.PermSendMessages), uint64(api.PermViewChannel)
		for label, body := range map[string][]any{"denied view": {uint64(0), view}, "denied send": {uint64(0), send}} {
			if rec := putCBORAuth(f.h, f.overwritePath("1", f.botUser), mustCBOR(t, body), f.ownerTok); rec.Code != http.StatusForbidden {
				t.Fatalf("the Bot user %s = %d %q, want 403", label, rec.Code, rec.Body.String())
			}
		}
		if _, ok := f.overwrite(t, f.text, 1, f.botUser); ok {
			t.Fatal("a refused Bot-user overwrite was written")
		}
		// One that denies neither is an ordinary overwrite.
		if rec := putCBORAuth(f.h, f.overwritePath("1", f.botUser), mustCBOR(t, []any{uint64(api.PermAddReactions), uint64(0)}), f.ownerTok); rec.Code != http.StatusNoContent {
			t.Fatalf("an allow on the Bot user = %d %q, want 204", rec.Code, rec.Body.String())
		}
		// Written past the routes, a deny on the Bot user is taken back at start-up.
		if err := f.deps.Repo.PutOverwrite(ctx, store.OverwriteRow{ChannelID: f.text, TargetKind: 1, TargetID: f.botUser, Deny: view}); err != nil {
			t.Fatal(err)
		}
		if err := f.check(t, f.botUser, 0); err == nil {
			t.Fatal("the drifted deny did not hide the channel from the Bot")
		}
		if n, err := api.EnsureReleasesChannels(ctx, f.deps.Repo, nil, f.deps.Clock, slog.New(slog.DiscardHandler)); err != nil || n != 1 {
			t.Fatalf("EnsureReleasesChannels = %d %v, want 1", n, err)
		}
		if o, ok := f.overwrite(t, f.text, 1, f.botUser); !ok || o.Deny&(view|send) != 0 {
			t.Fatalf("Bot user overwrite after the restore = %+v (present %v)", o, ok)
		}
		if err := f.check(t, f.botUser, 0); err != nil {
			t.Fatalf("the Bot's post after the restore: %v", err)
		}
	})
}
