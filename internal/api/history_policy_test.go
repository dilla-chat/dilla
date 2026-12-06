package api_test

// Part C wave 4 (Task 19): a channel's history policy, GET and PUT /v1/channels/{id}/history-policy.
// depth_days is how far back a sharing device reaches for a newcomer: 0 off, 7, 30, or all, which
// the store keeps as -1 and the wire carries as depthAll (dilla's CBOR has no negative integers). A
// channel with no stored row reads 30 (decision 1), a DM too; only manage_channels in that channel
// sets it, a DM has no manager, and each change is announced as op 54 community_changed.

import (
	"log/slog"
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// depthAll is depth_days "all" on the wire.
const depthAll = uint64(1<<32 - 1)

func historyPolicyPath(ch id.ID) string { return "/v1/channels/" + ch.String() + "/history-policy" }

// readHistoryPolicy GETs the channel's policy as tok and returns its one depth_days.
func readHistoryPolicy(t *testing.T, e *env, ch id.ID, tok string) uint64 {
	t.Helper()
	status, body := e.Do(http.MethodGet, historyPolicyPath(ch), tok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET history-policy = %d (%x), want 200", status, body)
	}
	var out []uint64
	mustUnmarshal(t, body, &out)
	if len(out) != 1 {
		t.Fatalf("GET history-policy = %v, want [depth_days]", out)
	}
	return out[0]
}

func TestTheHistoryPolicyDefaultsToThirtyDays(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	api.NewDMs(e.Repo, &recordingDS{}, e.Clk, id.New(), 10, slog.New(slog.DiscardHandler)).Register(e.Mux)
	ch, _, status := newChannel(t, e, cid, ownerTok, 0, 0, 0, "allmänt")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	_, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	for name, tok := range map[string]string{"owner": ownerTok, "member": memberTok} {
		if got := readHistoryPolicy(t, e, ch, tok); got != 30 {
			t.Fatalf("%s reads depth %d on a channel with no policy row, want 30", name, got)
		}
	}
	// A DM has no row either and reads 30; it is shared only with every member's opt-in.
	bob, bobTok := e.NewUser("bob")
	_, aliceTok := e.NewUser("alice")
	dm, status := openDM(t, e, aliceTok, bob)
	if status != http.StatusCreated {
		t.Fatalf("open DM = %d", status)
	}
	if got := readHistoryPolicy(t, e, dm, bobTok); got != 30 {
		t.Fatalf("a DM reads depth %d, want 30", got)
	}
	// view_channel, as the channel routes: a stranger cannot tell the channel exists.
	_, strangerTok := e.NewUser("stranger")
	for _, c := range []id.ID{ch, dm} {
		if status, _ := e.Do(http.MethodGet, historyPolicyPath(c), strangerTok, nil); status != http.StatusNotFound {
			t.Fatalf("a stranger's GET = %d, want 404", status)
		}
	}
}

func TestOnlyManageChannelsSetsThePolicy(t *testing.T) {
	e := newEnv(t)
	log := slog.New(slog.DiscardHandler)
	gw := &changedGW{seen: map[id.ID][]id.ID{}}
	notify := api.NewStructureNotifier(gw, e.Repo, log)
	api.NewCommunities(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewChannels(e.Repo, e.DS, e.Clk, 10, log).WithNotifier(notify).Register(e.Mux)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", log).Register(e.Mux)
	api.NewDMs(e.Repo, &recordingDS{}, e.Clk, id.New(), 10, log).Register(e.Mux)
	owner, ownerTok := e.NewUser("owner")
	cid := createCommunity(t, e, ownerTok)
	ch, _, status := newChannel(t, e, cid, ownerTok, 0, 0, 0, "allmänt")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	member, memberTok := e.NewUser("member")
	joinCommunity(t, e, cid, memberTok)
	manager, managerTok := e.NewUser("manager")
	joinCommunity(t, e, cid, managerTok)
	role := createRole(t, e, cid, ownerTok, "managers", 1, api.PermManageChannels)
	grant(t, e, cid, ownerTok, manager, role, http.StatusNoContent)
	gw.reset()

	put := func(tok string, depth uint64) int {
		t.Helper()
		status, _ := e.Do(http.MethodPut, historyPolicyPath(ch), tok, []any{depth})
		return status
	}
	told := func(want int) {
		t.Helper()
		for _, u := range []id.ID{owner, member, manager} {
			if got := gw.count(u); got != want {
				t.Fatalf("user %s was told %d times, want %d", u, got, want)
			}
		}
	}

	if status := put(memberTok, 7); status != http.StatusForbidden {
		t.Fatalf("a member without manage_channels = %d, want 403", status)
	}
	told(0)
	if got := readHistoryPolicy(t, e, ch, memberTok); got != 30 {
		t.Fatalf("after a refused PUT the depth is %d, want 30", got)
	}
	announced := 0
	for _, step := range []struct {
		tok   string
		depth uint64
	}{{managerTok, 7}, {ownerTok, depthAll}, {managerTok, 0}, {ownerTok, 30}, {managerTok, 7}} {
		if status := put(step.tok, step.depth); status != http.StatusNoContent {
			t.Fatalf("PUT depth %d = %d, want 204", step.depth, status)
		}
		announced++
		told(announced)
		if got := readHistoryPolicy(t, e, ch, memberTok); got != step.depth {
			t.Fatalf("after PUT %d a member reads %d", step.depth, got)
		}
	}
	// manage_channels in that channel: an overwrite that takes it from the role refuses the manager.
	if err := e.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: ch, TargetKind: 0, TargetID: role,
		Deny: uint64(api.PermManageChannels)}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if status := put(managerTok, 30); status != http.StatusForbidden {
		t.Fatalf("a manager denied manage_channels in the channel = %d, want 403", status)
	}
	told(announced)
	if got := readHistoryPolicy(t, e, ch, ownerTok); got != 7 {
		t.Fatalf("after the refused PUT the depth is %d, want 7", got)
	}
	// A DM has no manager: even its members are refused.
	bob, _ := e.NewUser("bob")
	_, aliceTok := e.NewUser("alice")
	dm, status := openDM(t, e, aliceTok, bob)
	if status != http.StatusCreated {
		t.Fatalf("open DM = %d", status)
	}
	if status, _ := e.Do(http.MethodPut, historyPolicyPath(dm), aliceTok, []any{uint64(0)}); status != http.StatusForbidden {
		t.Fatalf("PUT on a DM = %d, want 403", status)
	}
	if got := readHistoryPolicy(t, e, dm, aliceTok); got != 30 {
		t.Fatalf("a DM reads %d after the refused PUT, want 30", got)
	}
}

// R74 (Part C wave 4): a voice channel and a category carry no text history, so setting their policy
// is the wrong channel kind, 400 E_INVALID_REQUEST as the channel routes answer one; reading it still
// answers the default, as for every channel the caller can view.
func TestThePolicyOfAVoiceChannelOrACategoryIsNotSet(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	for name, kind := range map[string]uint8{"a voice channel": api.ChannelVoice, "a category": api.ChannelCategory} {
		ch, _, status := newChannel(t, e, cid, ownerTok, uint64(kind), 0, 0, "kind-"+id.New().String()[:6])
		if status != http.StatusCreated {
			t.Fatalf("%s: create = %d", name, status)
		}
		status, body := e.Do(http.MethodPut, historyPolicyPath(ch), ownerTok, []any{uint64(7)})
		if status != http.StatusBadRequest {
			t.Fatalf("%s: PUT = %d, want 400 E_INVALID_REQUEST", name, status)
		}
		if code := e.ErrCode(body); code != "E_INVALID_REQUEST" {
			t.Fatalf("%s: PUT = 400 %s, want E_INVALID_REQUEST", name, code)
		}
		if got := readHistoryPolicy(t, e, ch, ownerTok); got != 30 {
			t.Fatalf("%s: GET = %d after the refused PUT, want 30", name, got)
		}
	}
}

func TestAPolicyOfFiveDaysIsRefused(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	ch, _, status := newChannel(t, e, cid, ownerTok, 0, 0, 0, "allmänt")
	if status != http.StatusCreated {
		t.Fatalf("create channel = %d", status)
	}
	if status, _ := e.Do(http.MethodPut, historyPolicyPath(ch), ownerTok, []any{uint64(7)}); status != http.StatusNoContent {
		t.Fatalf("PUT 7 = %d, want 204", status)
	}
	for name, body := range map[string]any{
		"five days":       []any{uint64(5)},
		"thirty-one":      []any{uint64(31)},
		"a year":          []any{uint64(365)},
		"all but one":     []any{depthAll - 1},
		"past all":        []any{depthAll + 1},
		"a CBOR negative": []any{int64(-1)},
		"text":            []any{"30"},
		"empty":           []any{},
		"two elements":    []any{uint64(30), uint64(30)},
		"no array":        uint64(30),
	} {
		if status, _ := e.Do(http.MethodPut, historyPolicyPath(ch), ownerTok, body); status != http.StatusBadRequest {
			t.Fatalf("%s = %d, want 400", name, status)
		}
	}
	if got := readHistoryPolicy(t, e, ch, ownerTok); got != 7 {
		t.Fatalf("after the refused PUTs the depth is %d, want 7", got)
	}
}
