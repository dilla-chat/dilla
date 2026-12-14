package api_test

import (
	"log/slog"
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/permbits"
)

// The soundboard's two bits are numbered as protocol/09 § Permissions says, are in PermAll and in the
// Bot's shared mask, and all 29 bits are 536870911.
func TestSoundboardBitsAreNumberedAndMasked(t *testing.T) {
	if api.PermManageSounds != 1<<27 || api.PermUseSoundboard != 1<<28 {
		t.Fatalf("manage_sounds = %#x, use_soundboard = %#x", api.PermManageSounds, api.PermUseSoundboard)
	}
	if uint64(api.PermAll) != 536870911 || permbits.All != 536870911 {
		t.Fatalf("PermAll = %d, permbits.All = %d, want 536870911", api.PermAll, permbits.All)
	}
	if uint64(api.PermManageSounds) != permbits.ManageSounds || uint64(api.PermUseSoundboard) != permbits.UseSoundboard {
		t.Fatal("permbits disagrees with api on the soundboard bits")
	}
}

// manage_sounds is a community bit: a channel overwrite can neither grant it nor take it away, and the
// overwrite route refuses one that names it.
func TestManageSoundsIsCommunityScoped(t *testing.T) {
	owner, user := id.New(), id.New()
	base := api.PermViewChannel | api.PermConnect
	held := snapshot(t, owner, user, []roleSpec{
		{name: "@everyone", position: 0, allow: base | api.PermManageSounds},
	}, []owSpec{{kind: 0, rolePos: 0, deny: api.PermManageSounds}, {kind: 1, userID: user, deny: api.PermManageSounds}})
	if !held.ResolveChannel(user).Has(api.PermManageSounds) {
		t.Fatal("a channel overwrite removed manage_sounds")
	}
	without := snapshot(t, owner, user, []roleSpec{
		{name: "@everyone", position: 0, allow: base},
	}, []owSpec{{kind: 0, rolePos: 0, allow: api.PermManageSounds}, {kind: 1, userID: user, allow: api.PermManageSounds}})
	if without.ResolveChannel(user).Has(api.PermManageSounds) {
		t.Fatal("a channel overwrite granted manage_sounds")
	}

	e, cid, tok := channelEnv(t)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
	ch, _, status := newChannel(t, e, cid, tok, uint64(api.ChannelVoice), uint64(api.ModeE2EE), uint64(api.VisPrivate), "voice")
	if status != http.StatusCreated {
		t.Fatalf("voice channel = %d", status)
	}
	everyone := everyoneRoleOf(t, e, cid)
	path := "/v1/channels/" + ch.String() + "/overwrites/0/" + everyone.String()
	for _, body := range [][]any{{uint64(api.PermManageSounds), uint64(0)}, {uint64(0), uint64(api.PermManageSounds)}} {
		if status, raw := e.Do(http.MethodPut, path, tok, body); status != http.StatusBadRequest {
			t.Fatalf("overwrite naming manage_sounds = %d (%x), want 400", status, raw)
		}
	}
}

// use_soundboard is channel-scoped: an overwrite denies it in one voice channel and grants it in another.
func TestUseSoundboardOverwrite(t *testing.T) {
	owner, user := id.New(), id.New()
	roles := []roleSpec{{name: "@everyone", position: 0, allow: api.PermViewChannel | api.PermConnect | api.PermUseSoundboard}}
	denied := snapshot(t, owner, user, roles, []owSpec{{kind: 0, rolePos: 0, deny: api.PermUseSoundboard}})
	if denied.ResolveChannel(user).Has(api.PermUseSoundboard) {
		t.Fatal("an @everyone deny left use_soundboard in the channel")
	}
	if !denied.Resolve(user).Has(api.PermUseSoundboard) {
		t.Fatal("a channel's deny reached the community-wide bits")
	}
	stingy := []roleSpec{{name: "@everyone", position: 0, allow: api.PermViewChannel | api.PermConnect}}
	allowed := snapshot(t, owner, user, stingy, []owSpec{{kind: 1, userID: user, allow: api.PermUseSoundboard}})
	if !allowed.ResolveChannel(user).Has(api.PermUseSoundboard) {
		t.Fatal("a member overwrite did not grant use_soundboard in its channel")
	}
	if snapshot(t, owner, user, stingy, nil).ResolveChannel(user).Has(api.PermUseSoundboard) {
		t.Fatal("the control: a channel without the overwrite grants use_soundboard")
	}
}

// A new community's @everyone role holds both soundboard bits.
func TestNewCommunityEveryoneHasBothBits(t *testing.T) {
	e, cid, _ := channelEnv(t)
	roles, err := e.Repo.ListRoles(t.Context(), cid)
	if err != nil {
		t.Fatal(err)
	}
	for _, r := range roles {
		if r.Position != 0 {
			continue
		}
		if !api.Bits(r.Allow).Has(api.PermManageSounds | api.PermUseSoundboard) {
			t.Fatalf("@everyone allow = %#x, want both soundboard bits", r.Allow)
		}
		return
	}
	t.Fatal("the community has no @everyone role")
}

// A Bot never holds either soundboard bit, whatever its roles, overwrites or approved capabilities say.
func TestBotNeverHoldsSoundBits(t *testing.T) {
	owner, bot := id.New(), id.New()
	both := api.PermManageSounds | api.PermUseSoundboard
	s := snapshot(t, owner, bot, []roleSpec{
		{name: "@everyone", position: 0, allow: api.PermViewChannel | api.PermConnect | both},
		{name: "bot role", position: 2, allow: both, held: true},
	}, []owSpec{{kind: 1, userID: bot, allow: api.PermUseSoundboard}})
	if !s.ResolveChannel(bot).Has(both) {
		t.Fatal("the control: a human member with the same roles lacks the soundboard bits")
	}
	s.Bot = true
	for _, approved := range []api.Bits{0, api.PermAll} {
		s.BotModerator = approved
		if got := s.Resolve(bot) | s.ResolveChannel(bot); got&both != 0 {
			t.Fatalf("bot (approved %b) holds a soundboard bit: %b", approved, got)
		}
	}
}
