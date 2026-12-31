package api_test

import (
	"log/slog"
	"math/rand/v2"
	"net/http"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// goneFixture is a community with an open readable channel, its owner, a moderator who manages roles, kicks and bans,
// and a member.
type goneFixture struct {
	*env
	t                      *testing.T
	cid, ch, member, mods  id.ID
	owner, mod, plain, tok string
}

func newGoneFixture(t *testing.T, repo store.Repository) *goneFixture {
	t.Helper()
	e, cid, owner := channelEnvOn(t, repo)
	log := slog.New(slog.DiscardHandler)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", log).Register(e.Mux)
	api.NewBans(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	f := &goneFixture{env: e, t: t, cid: cid, owner: owner}
	mod, modTok := e.NewUser("mod")
	f.mod = modTok
	_, f.plain = e.NewUser("plain")
	f.member, f.tok = e.NewUser("member")
	for _, tok := range []string{f.mod, f.plain, f.tok} {
		joinCommunity(t, e, cid, tok)
	}
	f.mods = createRole(t, e, cid, owner, "mods", 5, api.PermManageRoles|api.PermKickMembers|api.PermBanMembers)
	grant(t, e, cid, owner, mod, f.mods, http.StatusNoContent)
	f.ch, _, _ = newChannel(t, e, cid, owner, 0, 1, 1, "general")
	return f
}

func (f *goneFixture) do(method, path, tok string, body any, want int) {
	f.t.Helper()
	if status, raw := f.Do(method, path, tok, body); status != want {
		f.t.Fatalf("%s = %d (%x), want %d", method, status, raw, want)
	}
}

func (f *goneFixture) community(suffix string) string {
	return "/v1/communities/" + f.cid.String() + suffix
}

func (f *goneFixture) entry() string {
	return "/v1/channels/" + f.ch.String() + "/overwrites/1/" + f.member.String()
}

func (f *goneFixture) leave() {
	f.t.Helper()
	f.do(http.MethodPost, f.community("/leave"), f.tok, []any{}, http.StatusNoContent)
}

// goneWays is every way a membership ends and lets the person back in, each up to the moment before the join.
var goneWays = map[string]func(*goneFixture){
	"leave": (*goneFixture).leave,
	"kick": func(f *goneFixture) {
		f.do(http.MethodDelete, f.community("/members/"+f.member.String()), f.mod, nil, http.StatusNoContent)
	},
	"ban and unban": func(f *goneFixture) {
		path := f.community("/bans/" + f.member.String())
		f.do(http.MethodPut, path, f.mod, []any{"", nil}, http.StatusNoContent)
		f.do(http.MethodDelete, path, f.mod, nil, http.StatusNoContent)
	},
}

// What was taken from a person in a channel stays taken when they go and come back. What was given does not come back.
func TestAMembersDeniesOutlastTheMembershipAndTheirAllowsDoNot(t *testing.T) {
	const send, react, read = uint64(api.PermSendMessages), uint64(api.PermAddReactions), uint64(api.PermReadHistory)
	cases := map[string]struct {
		allow, deny uint64
		stays       bool
	}{
		"a deny":            {0, send, true},
		"an allow":          {react, 0, false},
		"both":              {react | read, send, true},
		"neither, an entry": {0, 0, false},
	}
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for way, goes := range goneWays {
			for name, c := range cases {
				t.Run(way+", "+name, func(t *testing.T) {
					f := newGoneFixture(t, repo)
					f.do(http.MethodPut, f.entry(), f.owner, []any{c.allow, c.deny}, http.StatusNoContent)
					goes(f)
					want := []store.OverwriteRow{}
					if c.stays {
						want = append(want, store.OverwriteRow{ChannelID: f.ch, TargetKind: 1, TargetID: f.member, Deny: c.deny})
					}
					if got := mustOverwrites(t, f.env, f.ch); !slices.Equal(got, want) {
						t.Fatalf("while they are away the channel holds %+v, want %+v", got, want)
					}
					joinCommunity(t, f.env, f.cid, f.tok)
					status, raw := f.Do(http.MethodGet, "/v1/channels/"+f.ch.String()+"/permissions", f.tok, nil)
					if status != http.StatusOK {
						t.Fatalf("GET permissions = %d (%x)", status, raw)
					}
					var bits uint64
					mustUnmarshal(t, raw, &bits)
					if may := bits&send != 0; may == c.stays {
						t.Fatalf("after the way back they may write: %v", may)
					}
				})
			}
			t.Run(way+", a denied view", func(t *testing.T) {
				f := newGoneFixture(t, repo)
				f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), uint64(api.PermViewChannel)}, http.StatusNoContent)
				goes(f)
				joinCommunity(t, f.env, f.cid, f.tok)
				f.do(http.MethodGet, "/v1/channels/"+f.ch.String(), f.tok, nil, http.StatusNotFound)
				if members, err := repo.ListChannelMembers(t.Context(), f.ch); err != nil || slices.Contains(members, f.member) {
					t.Fatalf("the channel's members name them: %v", err)
				}
			})
		}
	})
}

// Whoever may manage a channel's permissions sees the entry of somebody who left, and removes it. A member does not
// learn from the list who used to be there. A new deny still needs a member.
func TestTheEntryOfSomebodyWhoLeftIsForThoseWhoManageTheChannel(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newGoneFixture(t, repo)
		f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), uint64(api.PermSendMessages)}, http.StatusNoContent)
		names := func(tok string) bool {
			t.Helper()
			return slices.ContainsFunc(listOverwriteRows(t, f.env, f.cid, tok), func(o overwriteRow) bool { return o.TargetID == f.member })
		}
		for who, tok := range map[string]string{"owner": f.owner, "moderator": f.mod, "member": f.plain, "the person": f.tok} {
			if !names(tok) {
				t.Fatalf("%s does not see the entry of somebody who is there", who)
			}
		}
		f.leave()
		for who, c := range map[string]struct {
			tok  string
			sees bool
		}{"owner": {f.owner, true}, "moderator": {f.mod, true}, "member": {f.plain, false}} {
			if got := names(c.tok); got != c.sees {
				t.Fatalf("%s sees the entry of somebody who left: %v, want %v", who, got, c.sees)
			}
		}
		f.do(http.MethodPut, f.entry(), f.mod, []any{uint64(0), uint64(api.PermAddReactions)}, http.StatusNotFound)
		f.do(http.MethodDelete, f.entry(), f.plain, nil, http.StatusForbidden)
		f.do(http.MethodDelete, f.entry(), f.mod, nil, http.StatusNoContent)
		if got := mustOverwrites(t, f.env, f.ch); len(got) != 0 {
			t.Fatalf("after the removal the channel holds %+v", got)
		}
	})
}

// The end of the account and the end of the community take a person's entries with them, member or not.
func TestTheEntriesOfAPersonEndWithTheAccountAndTheCommunity(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for name, end := range map[string]func(*goneFixture){
			"account": func(f *goneFixture) {
				if err := f.Repo.TombstoneUser(f.t.Context(), f.member, f.Clk.Now().Unix()); err != nil {
					f.t.Fatal(err)
				}
			},
			"community": func(f *goneFixture) { f.do(http.MethodDelete, f.community(""), f.owner, nil, http.StatusNoContent) },
		} {
			for _, left := range []bool{false, true} {
				t.Run(name, func(t *testing.T) {
					f := newGoneFixture(t, repo)
					f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), uint64(api.PermSendMessages)}, http.StatusNoContent)
					if left {
						f.leave()
					}
					end(f)
					if got := mustOverwrites(t, f.env, f.ch); len(got) != 0 {
						t.Fatalf("left %v: the channel still holds %+v", left, got)
					}
				})
			}
		}
	})
}

// sideBySide runs both at the same time, each after a short random wait, so that over many turns either is first.
func sideBySide(a, b func()) {
	var wg sync.WaitGroup
	for _, run := range []func(){a, b} {
		wg.Go(func() {
			time.Sleep(rand.N(20 * time.Millisecond))
			run()
		})
	}
	wg.Wait()
}

// A change of the entry against a leave: whichever is first, no allow stays, and a deny that was accepted does.
func TestAnEntryChangedDuringALeaveKeepsOnlyItsDeny(t *testing.T) {
	const allow, deny = uint64(api.PermAddReactions), uint64(api.PermSendMessages)
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newGoneFixture(t, repo)
		seen := map[int]int{}
		defer func() { t.Logf("answers to the change: %v", seen) }()
		for range 25 {
			var put, left int
			sideBySide(
				func() { put, _ = f.Do(http.MethodPut, f.entry(), f.owner, []any{allow, deny}) },
				func() { left, _ = f.Do(http.MethodPost, f.community("/leave"), f.tok, []any{}) },
			)
			if left != http.StatusNoContent || put != http.StatusNoContent && put != http.StatusNotFound {
				t.Fatalf("leave = %d, PUT = %d", left, put)
			}
			seen[put]++
			var want []store.OverwriteRow
			if put == http.StatusNoContent {
				want = []store.OverwriteRow{{ChannelID: f.ch, TargetKind: 1, TargetID: f.member, Deny: deny}}
			}
			if got := mustOverwrites(t, f.env, f.ch); !slices.Equal(got, want) {
				t.Fatalf("PUT = %d and the channel holds %+v, want %+v", put, got, want)
			}
			if put == http.StatusNoContent {
				f.do(http.MethodDelete, f.entry(), f.owner, nil, http.StatusNoContent)
			}
			joinCommunity(t, f.env, f.cid, f.tok)
		}
	})
}
