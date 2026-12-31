package api_test

import (
	"bytes"
	"cmp"
	"crypto/sha256"
	"encoding/json"
	"log/slog"
	"net/http"
	"os"
	"slices"
	"strconv"
	"testing"

	"github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// gridVectors is the part of protocol/vectors/permissions.json about one channel's permissions: what the desktop's grid
// says of a choice (features/channel_grid.rs in dilla-client reads the same file), and what the instance does with it.
type gridVectors struct {
	Bits   map[string]api.Bits `json:"bits"`
	Rights []struct {
		Right   string   `json:"right"`
		In      []string `json:"in"`
		Choices string   `json:"choices"`
		HeldBy  string   `json:"held_by"` // protocol/vectors/README.md
	} `json:"channel_rights"`
	Choices []struct {
		gridCase
		Right  string `json:"right"`
		Actors []struct {
			Roles    []string `json:"roles"`
			Owner    bool     `json:"owner"`
			Bot      bool     `json:"bot"`
			Approved []string `json:"approved"` // what a Bot's approval gives it
			Stored   bool     `json:"stored"`
			Default  bool     `json:"default"`
		} `json:"actors"`
	} `json:"channel_choices"`
	Locks []struct {
		gridCase
		Author any `json:"author"` // the roles they hold, or "owner"
		Puts   []struct {
			Allow []string `json:"allow"`
			Deny  []string `json:"deny"`
			Taken bool     `json:"taken"`
		} `json:"puts"`
	} `json:"channel_locks"`
}

// gridCase is a case's channel, the roles there are, and what is stored for whom.
type gridCase struct {
	Name    string `json:"name"`
	Channel string `json:"channel"`
	Roles   []struct {
		Name     string   `json:"name"`
		Position uint64   `json:"position"`
		Allow    []string `json:"allow"`
	} `json:"roles"`
	Entries []struct {
		For   string   `json:"for"`
		Allow []string `json:"allow"`
		Deny  []string `json:"deny"`
	} `json:"entries"`
	Entry string `json:"entry"`
}

func readGridVectors(t *testing.T) gridVectors {
	t.Helper()
	raw, err := os.ReadFile("../../protocol/vectors/permissions.json")
	if err != nil {
		t.Fatal(err)
	}
	var v gridVectors
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	if len(v.Rights) == 0 || len(v.Choices) == 0 || len(v.Locks) == 0 {
		t.Fatal("the vectors hold no cases of the grid")
	}
	return v
}

func (v gridVectors) bitsOf(t *testing.T, names []string) api.Bits {
	t.Helper()
	var out api.Bits
	for _, name := range names {
		bit, ok := v.Bits[name]
		if !ok {
			t.Fatalf("no right is called %q", name)
		}
		out |= bit
	}
	return out
}

type gridActor struct {
	user id.ID
	tok  string
}

// gridGate is where the instance asks for a right.
type gridGate struct {
	ch      id.ID
	with    api.Bits // what else the gate asks for
	ask     func(gridActor) int
	passes  int
	refuses int
	heldBy  string // "" is the instance's own gate
}

// gridEnv is a server with a live call and the gate of each right that a channel's own permissions may name. Everybody sees
// its channels and holds nothing else, so a right comes from where a test puts it.
type gridEnv struct {
	*membershipCallEnv
	gates    map[string]gridGate
	channels map[string]id.ID
	everyone id.ID
}

func newGridEnv(t *testing.T) *gridEnv {
	t.Helper()
	m := newMembershipCallEnvWithoutLoop(t)
	e, log := m.e, slog.New(slog.DiscardHandler)
	registerRoles(e)
	resolver := api.NewResolver(e.Repo)
	api.NewInvites(e.Repo, e.Clk, "https://dilla.example", log).Register(e.Mux)
	api.NewReadable(e.Repo, resolver, &recordingFanout{},
		api.NewStaticFrankingKeys(api.FrankingKey{ID: id.New(), Key: bytes.Repeat([]byte{9}, 32)}), e.Clk, log).Register(e.Mux)
	bs, err := blob.Open(t.TempDir(), "fs")
	if err != nil {
		t.Fatalf("blob.Open: %v", err)
	}
	t.Cleanup(func() { _ = bs.Close() })
	api.NewBlobs(e.Repo, bs, resolver, config.Default().Blobs, e.Clk, log).Register(e.Mux)
	text, slow, releases := readableChannel(t, e, m.cid, m.ownerTok), readableChannel(t, e, m.cid, m.ownerTok), readableChannel(t, e, m.cid, m.ownerTok)
	if status, body := e.Do(http.MethodPatch, "/v1/channels/"+slow.String(), m.ownerTok, []any{nil, nil, nil, nil, nil, nil, uint64(60)}); status >= 300 {
		t.Fatalf("PATCH slowmode = %d %s", status, e.ErrCode(body))
	}
	row := mustChannel(t, e, releases)
	row.SettingsJSON = []byte(releasesMarker)
	if err := e.Repo.UpdateChannel(t.Context(), row); err != nil {
		t.Fatalf("UpdateChannel: %v", err)
	}
	g := &gridEnv{membershipCallEnv: m, channels: map[string]id.ID{"text": text, "voice": m.ch, "releases": releases}}
	roles, err := e.Repo.ListRoles(t.Context(), m.cid)
	if err != nil {
		t.Fatalf("ListRoles: %v", err)
	}
	for _, r := range roles {
		if r.Position == 0 {
			g.everyone, r.Allow = r.ID, uint64(api.PermViewChannel)
			if err := e.Repo.PutRole(t.Context(), r); err != nil {
				t.Fatalf("PutRole: %v", err)
			}
		}
	}

	post := func(ch id.ID, envelope []byte) func(gridActor) int {
		return func(a gridActor) int {
			status, _ := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/messages", a.tok, []any{envelope})
			return status
		}
	}
	// source is the media source the call's own gate lets the actor's device publish.
	source := func(s livekit.TrackSource) func(gridActor) int {
		return func(a gridActor) int {
			dev := deviceOf(t, e, a.tok)
			seedLeaf(t, e, m.group, dev, 3, nil)
			if perm, _, err := admitted(t, m.calls, m.room, dev); err != nil || !slices.Contains(perm.GetCanPublishSources(), s) {
				return http.StatusForbidden
			}
			return http.StatusOK
		}
	}
	// share asks for one of the call's sharing slots, which video and share screen each open.
	share := func(a gridActor) int {
		seedLeaf(t, e, m.group, deviceOf(t, e, a.tok), 3, nil)
		status, _ := e.Do(http.MethodPost, "/v1/calls/"+voiceCallOf(t, m).String()+"/share", a.tok, []any{})
		if status == http.StatusNoContent {
			e.Do(http.MethodDelete, "/v1/calls/"+voiceCallOf(t, m).String()+"/share", a.tok, nil)
		}
		return status
	}
	// asked is the question itself, for a right whose gate takes an encrypted group or a Bot to reach: the resolver's Require
	// (or the same bits) is what each of them asks. The gates have tests of their own: history_requests.go
	// (TestHistoryRequestsAreListedOnlyToSharersOfTheirChannel), moderation_removal.go (moderation_per_channel_test.go),
	// soundgate.go (TestPlayNeedsUseSoundboardPerChannel) and the Bot's (TestMusicAuthority...).
	//
	// Nothing on the instance asks for mention_everyone: a mention is inside the message, and the apps of those who are
	// mentioned ask. What the resolver says is all there is to try.
	asked := func(ch id.ID, bit api.Bits, heldBy string) gridGate {
		return gridGate{ch, 0, func(a gridActor) int {
			if resolver.Require(t.Context(), a.user, mustChannel(t, e, ch), bit) != nil {
				return http.StatusForbidden
			}
			return http.StatusOK
		}, http.StatusOK, http.StatusForbidden, heldBy}
	}
	sum := sha256.Sum256([]byte("ciphertext"))
	const ok, created, done, forbidden = http.StatusOK, http.StatusCreated, http.StatusNoContent, http.StatusForbidden
	g.gates = map[string]gridGate{
		"manage_channels": {text, 0, func(a gridActor) int {
			status, _ := e.Do(http.MethodPatch, "/v1/channels/"+text.String(), a.tok, []any{nil, "topic", nil, nil, nil, nil, nil})
			return status
		}, done, forbidden, ""},
		"create_invite": {text, 0, func(a gridActor) int {
			status, _ := e.Do(http.MethodPost, "/v1/communities/"+m.cid.String()+"/invites", a.tok, []any{uint64(1), uint64(60), uint64(0)})
			return status
		}, created, forbidden, ""},
		"send_messages": {text, 0, post(text, envelope0(t, "hello")), ok, forbidden, ""},
		"attach_files": {text, 0, func(a gridActor) int {
			body := []byte(id.New().String())
			own := sha256.Sum256(body)
			status, _ := e.DoRaw(http.MethodPut, blobURL(text, own[:]), a.tok, "application/octet-stream", body)
			return status
		}, created, forbidden, ""},
		"add_reactions": {text, api.PermSendMessages, post(text, readableReactionEnvelope(t, uint64(api.EnvReactionAdd), 1, "👍")), ok, forbidden, "readable_gate"},
		// Nobody uploaded the file, which only who may open the channel's files is told.
		"read_history": {text, 0, func(a gridActor) int {
			status, _ := e.Do(http.MethodGet, blobURL(text, sum[:]), a.tok, nil)
			return status
		}, http.StatusNotFound, forbidden, ""},
		"share_history":    asked(text, api.PermShareHistory, "resolver"),
		"pin_messages":     {text, api.PermSendMessages, post(text, envelopeOf(t, uint64(api.EnvPin), "")), ok, forbidden, "readable_gate"},
		"mention_everyone": asked(text, api.PermMentionEveryone, "apps"),
		"manage_messages":  asked(text, api.PermManageMessages, "resolver"),
		"bypass_slowmode": {slow, api.PermSendMessages, func(a gridActor) int {
			post(slow, envelope0(t, "one"))(a)
			return post(slow, envelope0(t, "two"))(a)
		}, ok, http.StatusTooManyRequests, ""},
		"connect": {m.ch, 0, func(a gridActor) int {
			seedLeaf(t, e, m.group, deviceOf(t, e, a.tok), 3, nil)
			status, _ := e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/calls", a.tok, []any{})
			return status
		}, ok, forbidden, ""},
		"speak":        {m.ch, api.PermConnect, source(livekit.TrackSource_MICROPHONE), ok, forbidden, ""},
		"video":        {m.ch, api.PermConnect, share, done, forbidden, ""},
		"screen_share": {m.ch, api.PermConnect, share, done, forbidden, ""},
		"mute_members": {m.ch, 0, func(a gridActor) int {
			status, _ := putVoiceMod(e, m.cid, m.member, a.tok, 1, 0)
			return status
		}, done, forbidden, ""},
		"move_members": {m.ch, 0, func(a gridActor) int {
			status, _ := e.Do(http.MethodPost, "/v1/channels/"+m.ch.String()+"/voice/"+m.member.String()+"/disconnect", a.tok, []any{})
			return status
		}, done, forbidden, ""},
		"use_soundboard": asked(m.ch, api.PermUseSoundboard, "resolver"),
		// The Bot asks for it in the call's channel (internal/bot/service CanDJ, and its own test).
		"control_music": asked(m.ch, api.PermControlMusic, "resolver"),
	}
	return g
}

// passes reports whether a gets through the gate of right.
func (g *gridEnv) passes(t *testing.T, right string, a gridActor) bool {
	t.Helper()
	gate, ok := g.gates[right]
	if !ok {
		t.Fatalf("no gate of %q", right)
	}
	got := gate.ask(a)
	if got != gate.passes && got != gate.refuses {
		t.Fatalf("the gate of %s answered %d, want %d or %d", right, got, gate.passes, gate.refuses)
	}
	return got == gate.passes
}

// join is a new member who holds roles.
func (g *gridEnv) join(t *testing.T, roles ...id.ID) gridActor {
	t.Helper()
	user, tok := g.e.NewUser("actor" + id.New().String())
	joinCommunity(t, g.e, g.cid, tok)
	for _, role := range roles {
		grant(t, g.e, g.cid, g.ownerTok, user, role, http.StatusNoContent)
	}
	return gridActor{user, tok}
}

// joinBot is a new member that is a Bot, with nothing approved.
func (g *gridEnv) joinBot(t *testing.T) gridActor {
	t.Helper()
	user := newAPITestUser(id.New(), "bot", g.e.Clk.Now().Unix())
	user.Kind = 1
	if err := g.e.Repo.CreateUser(t.Context(), user); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	if err := g.e.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{CommunityID: g.cid, UserID: user.ID, Joined: 1}); err != nil {
		t.Fatalf("PutMember: %v", err)
	}
	dev := newAPITestDevice(id.New(), user.ID, user.Created)
	dev.DSKPub = uniqueAPITestDSK(t)
	if err := g.e.Repo.CreateDevice(t.Context(), dev); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	tok := user.ID.String()
	g.e.sess[tok] = auth.Session{UserID: user.ID, DeviceID: dev.ID, Scope: auth.ScopeEnrolled}
	return gridActor{user.ID, tok}
}

// approvedBot is what the Bot a holds in ch once its installation is approved for approved.
func (g *gridEnv) approvedBot(t *testing.T, a gridActor, ch id.ID, approved api.Bits) api.Bits {
	t.Helper()
	s, err := api.LoadSnapshot(t.Context(), g.e.Repo, g.cid, a.user, &ch)
	if err != nil {
		t.Fatalf("LoadSnapshot: %v", err)
	}
	s.BotModerator = approved
	return s.ResolveChannel(a.user)
}

// roles makes the case's roles, each with also besides its own rights, and gives their ids by name.
func (g *gridEnv) roles(t *testing.T, v gridVectors, c gridCase, also api.Bits) map[string]id.ID {
	t.Helper()
	ids := map[string]id.ID{"everyone": g.everyone}
	for _, r := range c.Roles {
		ids[r.Name] = createRole(t, g.e, g.cid, g.ownerTok, r.Name+id.New().String()[:8], r.Position, v.bitsOf(t, r.Allow)|also)
	}
	return ids
}

// target is the entry that name stands for.
func target(t *testing.T, ids map[string]id.ID, name string) (uint8, id.ID) {
	t.Helper()
	to, ok := ids[name]
	if !ok {
		t.Fatalf("nobody is called %q", name)
	}
	if name == "person" {
		return overwriteOfAMember, to
	}
	return overwriteOfARole, to
}

// lay leaves exactly the case's entries in ch; the one of without puts the right back to Default.
func (g *gridEnv) lay(t *testing.T, v gridVectors, c gridCase, ch id.ID, ids map[string]id.ID, without string, right api.Bits) {
	t.Helper()
	rows, err := g.e.Repo.ListOverwrites(t.Context(), ch)
	if err != nil {
		t.Fatalf("ListOverwrites: %v", err)
	}
	for _, row := range rows {
		noOverwrite(t, g.e.Repo, ch, row.TargetKind, row.TargetID)
	}
	for _, o := range c.Entries {
		kind, to := target(t, ids, o.For)
		allow, deny := v.bitsOf(t, o.Allow), v.bitsOf(t, o.Deny)
		if o.For == without {
			allow, deny = allow&^right, deny&^right
		}
		overwrite(t, g.e.Repo, ch, kind, to, allow, deny)
	}
}

// TestChannelOverwriteTable tries, for each right a channel's entry may name, a stored Allow and a stored Deny at the gate
// that asks for the right, and holds the instance to the vectors' table.
func TestChannelOverwriteTable(t *testing.T) {
	v, g := readGridVectors(t), newGridEnv(t)
	named := api.PermViewChannel // who sees a channel is the access picker's, and TestResolveTable's
	kinds := map[id.ID]string{}
	for kind, ch := range g.channels {
		kinds[ch] = kind
	}
	kinds[g.gates["bypass_slowmode"].ch] = "text"
	for i, row := range v.Rights {
		bit, gate := v.bitsOf(t, []string{row.Right}), g.gates[row.Right]
		named |= bit
		if kind := kinds[gate.ch]; !slices.Contains(row.In, kind) {
			t.Errorf("%s is asked for in a %s channel, the table says %v", row.Right, kind, row.In)
		}
		if heldBy := cmp.Or(gate.heldBy, "gate"); heldBy != row.HeldBy {
			t.Errorf("%s is tried by %s, the table says %s", row.Right, heldBy, row.HeldBy)
		}
		for _, c := range []struct {
			name        string
			held        bool
			allow, deny api.Bits
			want        map[string]bool // whether the gate opens, by the table's word
		}{
			{"nothing stored, not held", false, 0, 0, map[string]bool{}},
			{"nothing stored, held", true, 0, 0, map[string]bool{"three_way": true, "deny_only": true, "set_in_roles": true}},
			{"Allow stored, not held", false, bit, 0, map[string]bool{"three_way": true}},
			{"Deny stored, held", true, 0, bit, map[string]bool{"set_in_roles": true}},
		} {
			t.Run(row.Right+"/"+c.name, func(t *testing.T) {
				bits := gate.with
				if c.held {
					bits |= bit
				}
				a := g.join(t, createRole(t, g.e, g.cid, g.ownerTok, "r"+id.New().String(), uint64(10+i), bits))
				if c.allow|c.deny != 0 {
					overwrite(t, g.e.Repo, gate.ch, overwriteOfAMember, a.user, c.allow, c.deny)
				}
				if got := g.passes(t, row.Right, a); got != c.want[row.Choices] {
					t.Fatalf("the gate opened = %v, want %v", got, c.want[row.Choices])
				}
			})
		}
	}

	// Every bit the overwrite route takes has a row: it refuses the community's own bits.
	to := g.join(t)
	for bit := api.Bits(1); bit <= api.PermAll; bit <<= 1 {
		if takes := g.put(t, g.channels["text"], overwriteOfAMember, to.user, g.ownerTok, bit, 0) == http.StatusNoContent; takes != named.Has(bit) {
			t.Errorf("bit %#x: a channel takes it = %v, the table names it = %v", uint64(bit), takes, named.Has(bit))
		}
	}
}

// put is one PUT of an entry.
func (g *gridEnv) put(t *testing.T, ch id.ID, kind uint8, to id.ID, tok string, allow, deny api.Bits) int {
	t.Helper()
	status, _ := g.e.Do(http.MethodPut, "/v1/channels/"+ch.String()+"/overwrites/"+strconv.Itoa(int(kind))+"/"+to.String(), tok, []any{uint64(allow), uint64(deny)})
	return status
}

// Neither kind of channel has the other's gates, so a right that is asked for in the one does nothing in the other: even the
// owner writes no message in a voice channel and starts no call in a text channel.
func TestAChannelHasTheGatesOfItsKindOnly(t *testing.T) {
	g := newGridEnv(t)
	if status, _ := g.e.Do(http.MethodPost, "/v1/channels/"+g.channels["voice"].String()+"/messages", g.ownerTok, []any{envelope0(t, "hello")}); status < 400 {
		t.Errorf("a message in a voice channel = %d", status)
	}
	if status, _ := g.e.Do(http.MethodPost, "/v1/channels/"+g.channels["text"].String()+"/calls", g.ownerTok, []any{}); status < 400 {
		t.Errorf("a call in a text channel = %d", status)
	}
}

// TestChannelChoicesBesideOtherEntries runs the vectors' channel_choices: each actor at the gate with the entry's choice
// stored, and again with it put back to Default. One entry alone says too little: a stored Allow for mute_members gives
// nothing by itself, and lifts the Deny of an entry that is applied before it.
func TestChannelChoicesBesideOtherEntries(t *testing.T) {
	v, g := readGridVectors(t), newGridEnv(t)
	for _, c := range v.Choices {
		t.Run(c.Name, func(t *testing.T) {
			bit, gate := v.bitsOf(t, []string{c.Right}), g.gates[c.Right]
			ids := g.roles(t, v, c.gridCase, gate.with)
			for i, who := range c.Actors {
				var held []id.ID
				for _, name := range who.Roles {
					held = append(held, ids[name])
				}
				var a gridActor
				switch {
				case who.Owner:
					a = gridActor{g.e.sess[g.ownerTok].UserID, g.ownerTok}
				case who.Bot:
					a = g.joinBot(t)
				default:
					a = g.join(t)
				}
				passes := func() bool { return g.passes(t, c.Right, a) }
				if len(who.Approved) > 0 {
					passes = func() bool { return g.approvedBot(t, a, gate.ch, v.bitsOf(t, who.Approved)).Has(bit) }
				}
				for _, role := range held {
					if err := g.e.Repo.PutMemberRole(t.Context(), g.cid, a.user, role); err != nil {
						t.Fatalf("PutMemberRole: %v", err)
					}
				}
				if c.Entry == "person" {
					ids["person"] = a.user
				}
				g.lay(t, v, c.gridCase, gate.ch, ids, "", 0)
				if got := passes(); got != who.Stored {
					t.Errorf("actor %d, as stored: the gate opened = %v, want %v", i, got, who.Stored)
				}
				g.lay(t, v, c.gridCase, gate.ch, ids, c.Entry, bit)
				if got := passes(); got != who.Default {
					t.Errorf("actor %d, at Default: the gate opened = %v, want %v", i, got, who.Default)
				}
			}
		})
	}
}

// TestChannelEntriesAreTakenWhole runs the vectors' channel_locks: an entry is taken or refused as a whole, by the rights it
// would still name, its target's rank, and the releases channel's fixed ones.
func TestChannelEntriesAreTakenWhole(t *testing.T) {
	v, g := readGridVectors(t), newGridEnv(t)
	for _, c := range v.Locks {
		t.Run(c.Name, func(t *testing.T) {
			ch, ids, tok := g.channels[c.Channel], g.roles(t, v, c.gridCase, 0), g.ownerTok
			if held, ok := c.Author.([]any); ok {
				var roles []id.ID
				for _, name := range held {
					roles = append(roles, ids[name.(string)])
				}
				tok = g.join(t, roles...).tok
			}
			kind, to := target(t, ids, c.Entry)
			for _, p := range c.Puts {
				g.lay(t, v, c.gridCase, ch, ids, "", 0)
				want := http.StatusForbidden
				if p.Taken {
					want = http.StatusNoContent
				}
				if got := g.put(t, ch, kind, to, tok, v.bitsOf(t, p.Allow), v.bitsOf(t, p.Deny)); got != want {
					t.Errorf("allow %v deny %v = %d, want %d", p.Allow, p.Deny, got, want)
				}
			}
		})
	}
}

// voiceCallOf is the call that is live in m's voice channel.
func voiceCallOf(t *testing.T, m *membershipCallEnv) id.ID {
	t.Helper()
	live, err := m.e.Repo.ListLiveVoiceSessions(t.Context(), m.ch)
	if err != nil || len(live) != 1 {
		t.Fatalf("the live calls = %d, %v; want one", len(live), err)
	}
	return live[0].CallID
}
