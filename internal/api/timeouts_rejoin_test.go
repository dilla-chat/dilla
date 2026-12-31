package api_test

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// timeoutFixture is a community with its owner, a moderator (role at 5) and a member in a timeout of an hour.
type timeoutFixture struct {
	*env
	t                         *testing.T
	gw                        *changedGW
	cid, mod, member, modRole id.ID
	owner, modTok, tok        string
	until                     uint64
}

func newTimeoutFixture(t *testing.T, repo store.Repository) *timeoutFixture {
	t.Helper()
	e, cid, owner := channelEnvOn(t, repo)
	log := slog.New(slog.DiscardHandler)
	f := &timeoutFixture{env: e, t: t, gw: &changedGW{seen: map[id.ID][]id.ID{}}, cid: cid, owner: owner}
	api.NewMemberTimeouts(e.Repo, e.Clk).WithNotifier(api.NewStructureNotifier(f.gw, e.Repo, log)).Register(e.Mux)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", log).Register(e.Mux)
	api.NewBans(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewInvites(e.Repo, e.Clk, "https://dilla.example", log).Register(e.Mux)
	f.mod, f.modTok = e.NewUser("mod")
	f.member, f.tok = e.NewUser("member")
	joinCommunity(t, e, cid, f.modTok)
	joinCommunity(t, e, cid, f.tok)
	f.modRole = createRole(t, e, cid, owner, "mods", 5, api.PermModerateMembers|api.PermKickMembers|api.PermBanMembers)
	grant(t, e, cid, owner, f.mod, f.modRole, http.StatusNoContent)
	f.until = uint64(e.Clk.Now().Add(time.Hour).Unix())
	f.answers(http.MethodPut, "/timeout", f.owner, []any{id.New(), f.until}, http.StatusOK)
	return f
}

// answers sends a request about the member and asserts its status.
func (f *timeoutFixture) answers(method, suffix, tok string, body any, want int) {
	f.t.Helper()
	if status, raw := f.Do(method, "/v1/communities/"+f.cid.String()+"/members/"+f.member.String()+suffix, tok, body); status != want {
		f.t.Fatalf("%s member%s = %d (%x), want %d", method, suffix, status, raw, want)
	}
}

func (f *timeoutFixture) leave() {
	f.t.Helper()
	if status, raw := f.Do(http.MethodPost, "/v1/communities/"+f.cid.String()+"/leave", f.tok, []any{}); status != http.StatusNoContent {
		f.t.Fatalf("leave = %d (%x)", status, raw)
	}
}

// reads asserts the end of the timeout that tok is told, 0 for none.
func (f *timeoutFixture) reads(tok string, want uint64) {
	f.t.Helper()
	status, raw := f.Do(http.MethodGet, "/v1/communities/"+f.cid.String()+"/members/"+f.member.String()+"/timeout", tok, nil)
	if status != http.StatusOK {
		f.t.Fatalf("GET timeout = %d (%x)", status, raw)
	}
	var out []*uint64
	mustUnmarshalBody(f.t, raw, &out)
	var got uint64
	if len(out) == 1 && out[0] != nil {
		got = *out[0]
	}
	if len(out) != 1 || got != want {
		f.t.Fatalf("the timeout ends at %d, want %d", got, want)
	}
}

// stored reports whether a running timeout of the member is stored.
func (f *timeoutFixture) stored() bool {
	f.t.Helper()
	_, err := f.Repo.GetMemberTimeout(f.t.Context(), f.cid, f.member, f.Clk.Now().Unix())
	if err != nil && !errors.Is(err, store.ErrNotFound) {
		f.t.Fatal(err)
	}
	return err == nil
}

// A timeout stands until its end or until it is lifted, however the member goes and comes back.
func TestATimeoutOutlastsTheMembership(t *testing.T) {
	away := map[string]func(*timeoutFixture){
		"leave": (*timeoutFixture).leave,
		"kick":  func(f *timeoutFixture) { f.answers(http.MethodDelete, "", f.modTok, nil, http.StatusNoContent) },
	}
	back := map[string]func(*timeoutFixture){
		"open": func(f *timeoutFixture) { joinCommunity(f.t, f.env, f.cid, f.tok) },
		"invite": func(f *timeoutFixture) {
			setPolicy(f.t, f.env, f.cid, f.owner, `{"join":"invite"}`)
			code := mintInvite(f.t, f.env, f.cid, f.owner, 1, 3600)
			if status, raw := f.Do(http.MethodPost, "/v1/communities/"+f.cid.String()+"/join", f.tok, []any{code}); status != http.StatusOK {
				f.t.Fatalf("join with an invite = %d (%x)", status, raw)
			}
		},
	}
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for out, goes := range away {
			for in, comes := range back {
				t.Run(out+" and "+in, func(t *testing.T) {
					f := newTimeoutFixture(t, repo)
					goes(f)
					f.answers(http.MethodGet, "/timeout", f.tok, nil, http.StatusNotFound)
					comes(f)
					f.reads(f.tok, f.until)
					f.reads(f.modTok, f.until)
					f.Clk.Advance(time.Hour)
					f.reads(f.tok, 0)
				})
			}
		}
		t.Run("it ends while they are away", func(t *testing.T) {
			f := newTimeoutFixture(t, repo)
			f.leave()
			f.Clk.Advance(time.Hour)
			joinCommunity(t, f.env, f.cid, f.tok)
			f.reads(f.tok, 0)
		})
	})
}

// The timeout of somebody who left is lifted and changed by the rule of any other, and they stand below everybody
// who holds a role. Nobody new can be put in a timeout from outside, and the one who left hears nothing.
func TestTheTimeoutOfSomebodyWhoLeft(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		t.Run("is lifted", func(t *testing.T) {
			f := newTimeoutFixture(t, repo)
			grant(t, f.env, f.cid, f.owner, f.member, f.modRole, http.StatusNoContent)
			f.answers(http.MethodDelete, "/timeout", f.modTok, []any{id.New()}, http.StatusForbidden) // of equal rank
			f.leave()
			told := f.gw.count(f.member)
			f.reads(f.modTok, f.until)
			f.answers(http.MethodDelete, "/timeout", f.modTok, []any{id.New()}, http.StatusNoContent)
			if got := f.gw.count(f.member); got != told {
				t.Fatalf("somebody who left was told of the community %d times", got-told)
			}
			joinCommunity(t, f.env, f.cid, f.tok)
			f.reads(f.tok, 0)
		})
		t.Run("is changed while it runs", func(t *testing.T) {
			f := newTimeoutFixture(t, repo)
			f.leave()
			told, later := f.gw.count(f.member), f.until+600
			f.answers(http.MethodPut, "/timeout", f.modTok, []any{id.New(), later}, http.StatusOK)
			if got := f.gw.count(f.member); got != told {
				t.Fatalf("somebody who left was told of the community %d times", got-told)
			}
			f.reads(f.modTok, later)
			f.Clk.Advance(2 * time.Hour)
			f.answers(http.MethodPut, "/timeout", f.modTok, []any{id.New(), later + 7200}, http.StatusNotFound)
		})
		t.Run("needs the permission and a role", func(t *testing.T) {
			f := newTimeoutFixture(t, repo)
			_, plain := f.NewUser("plain")
			joinCommunity(t, f.env, f.cid, plain)
			f.leave()
			f.answers(http.MethodDelete, "/timeout", plain, []any{id.New()}, http.StatusForbidden)
			f.answers(http.MethodDelete, "/timeout", f.tok, []any{id.New()}, http.StatusNotFound)
			if !f.stored() {
				t.Fatal("a refused request lifted the timeout")
			}
		})
	})
}

// Somebody who left is in no list and no count, whatever is still stored about them.
func TestATimeoutShowsNobodyWhoLeft(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newTimeoutFixture(t, repo)
		f.leave()
		if !f.stored() {
			t.Fatal("the timeout went with the membership")
		}
		status, raw := f.Do(http.MethodGet, "/v1/communities/"+f.cid.String()+"/members", f.owner, nil)
		if status != http.StatusOK || bytes.Contains(raw, f.member[:]) || !bytes.Contains(raw, f.mod[:]) {
			t.Fatalf("GET members = %d (%x), want the moderator and not the one who left", status, raw)
		}
	})
}

// A ban ends the timeout with the membership, and that of somebody who had left before it: whoever lifts the ban
// lets them back in without one. The account and the community take it with them.
func TestWhatEndsATimeout(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		ban := func(f *timeoutFixture) {
			f.t.Helper()
			path := "/v1/communities/" + f.cid.String() + "/bans/" + f.member.String()
			for _, step := range []struct {
				method string
				body   any
			}{{http.MethodPut, []any{"", nil}}, {http.MethodDelete, nil}} {
				if status, raw := f.Do(step.method, path, f.modTok, step.body); status != http.StatusNoContent {
					f.t.Fatalf("%s ban = %d (%x)", step.method, status, raw)
				}
			}
			joinCommunity(f.t, f.env, f.cid, f.tok)
			f.reads(f.tok, 0)
		}
		for name, end := range map[string]func(*timeoutFixture){
			"a ban":                      ban,
			"a ban of somebody who left": func(f *timeoutFixture) { f.leave(); ban(f) },
			"the account's end": func(f *timeoutFixture) {
				f.leave()
				if err := f.Repo.TombstoneUser(f.t.Context(), f.member, f.Clk.Now().Unix()); err != nil {
					f.t.Fatal(err)
				}
			},
			"the community's end": func(f *timeoutFixture) {
				f.leave()
				if status, raw := f.Do(http.MethodDelete, "/v1/communities/"+f.cid.String(), f.owner, nil); status != http.StatusNoContent {
					f.t.Fatalf("DELETE community = %d (%x)", status, raw)
				}
			},
		} {
			t.Run(name, func(t *testing.T) {
				f := newTimeoutFixture(t, repo)
				end(f)
				if f.stored() {
					t.Fatal("the timeout is still stored")
				}
			})
		}
	})
}

// feedNotes is a Bot feed that keeps whose timeouts it was told of.
type feedNotes struct{ timeouts []id.ID }

func (*feedNotes) CommunityChanged(id.ID)               {}
func (*feedNotes) DeviceListChanged(id.ID)              {}
func (n *feedNotes) MemberTimeoutChanged(_, user id.ID) { n.timeouts = append(n.timeouts, user) }

// Whoever is handed the community is in no timeout: nobody may lift the owner's.
func TestTheNewOwnerIsInNoTimeout(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		e, log, feed := newEnvOn(t, repo), slog.New(slog.DiscardHandler), &feedNotes{}
		notify := api.NewStructureNotifier(newRelayGateway(), e.Repo, log).WithBotFeed(feed)
		api.NewCommunities(e.Repo, e.DS, e.Clk, log).WithNotifier(notify).Register(e.Mux)
		api.NewMemberTimeouts(e.Repo, e.Clk).Register(e.Mux)
		f := &timeoutFixture{env: e, t: t, until: uint64(e.Clk.Now().Add(time.Hour).Unix())}
		_, f.owner = e.NewUser("owner")
		f.mod, f.modTok = e.NewUser("other")
		f.member, f.tok = e.NewUser("member")
		f.cid = createCommunity(t, e, f.owner)
		joinCommunity(t, e, f.cid, f.modTok)
		joinCommunity(t, e, f.cid, f.tok)
		f.answers(http.MethodPut, "/timeout", f.owner, []any{id.New(), f.until}, http.StatusOK)
		give := func(tok string, to id.ID, want int) {
			t.Helper()
			if status, raw := f.Do(http.MethodPost, "/v1/communities/"+f.cid.String()+"/owner", tok, []any{to}); status != want {
				t.Fatalf("POST owner = %d (%x), want %d", status, raw, want)
			}
		}
		give(f.modTok, f.member, http.StatusForbidden)
		f.reads(f.tok, f.until)
		give(f.owner, f.member, http.StatusNoContent)
		f.reads(f.tok, 0)
		if !slices.Equal(feed.timeouts, []id.ID{f.member}) {
			t.Fatalf("the Bot's feed was told of %v, want the new owner once", feed.timeouts)
		}
		give(f.tok, f.mod, http.StatusNoContent) // to somebody in none
	})
}

// One request gives 28 days at most, and a minute for the clock of the app that counted them.
func TestATimeoutLastsTwentyEightDaysAtMost(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newTimeoutFixture(t, repo)
		now, days := uint64(f.Clk.Now().Unix()), uint64(28*24*3600)
		f.answers(http.MethodPut, "/timeout", f.modTok, []any{id.New(), now + days + 61}, http.StatusBadRequest)
		f.answers(http.MethodPut, "/timeout", f.owner, []any{id.New(), now + 100*365*24*3600}, http.StatusBadRequest)
		f.reads(f.modTok, f.until)
		f.answers(http.MethodPut, "/timeout", f.modTok, []any{id.New(), now + days + 60}, http.StatusOK)
		f.answers(http.MethodPut, "/timeout", f.modTok, []any{id.New(), now + days}, http.StatusOK)
		f.reads(f.modTok, now+days)
	})
}

// The Bot refuses the commands of a member in a timeout, by what its feed last said. It is told again when they
// come back, if the timeout was changed or lifted while they were away.
func TestTheBotsFeedFollowsATimeoutThroughARejoin(t *testing.T) {
	f := newFeedFixture(t)
	ctx, repo, user := context.Background(), f.deps.Repo, f.member.User.ID
	notify := api.NewStructureNotifier(newRelayGateway(), repo, f.deps.Log).WithBotFeed(f.feed)
	until := time.Now().Unix() + 3600
	put := func(end int64) {
		t.Helper()
		if err := repo.PutMemberTimeout(ctx, store.MemberTimeoutRow{CommunityID: f.community, UserID: user, ByUser: f.owner.ID, Created: 1, Expires: end}); err != nil {
			t.Fatal(err)
		}
	}
	// told is the ends the Bot was told of since the last call.
	told := func() []uint64 {
		t.Helper()
		f.drain(t)
		var ends []uint64
		for _, ev := range decodeFeed(t, f.gw.take(f.botDevice)) {
			if ev.kind == gateway.BotEventMemberTimeout && feedID(t, ev.body[1]) == user {
				ends = append(ends, feedUint(t, ev.body[2]))
			}
		}
		return ends
	}
	leave := func() {
		t.Helper()
		if err := repo.DeleteMember(ctx, f.community, user); err != nil {
			t.Fatal(err)
		}
		notify.Changed(ctx, f.community)
		if got := told(); len(got) != 0 {
			t.Fatalf("a leave told %v", got)
		}
	}
	join := func() {
		t.Helper()
		if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: f.community, UserID: user, Joined: 2}); err != nil {
			t.Fatal(err)
		}
		notify.Changed(ctx, f.community)
	}
	put(until)
	f.identify(t)
	f.gw.take(f.botDevice)

	leave()
	join()
	if got := told(); len(got) != 0 {
		t.Fatalf("an unchanged timeout is told again: %v", got)
	}

	leave()
	put(until + 60)
	notify.TimeoutChanged(f.community, user)
	if got := told(); len(got) != 0 {
		t.Fatalf("the Bot was told %v of somebody who left", got)
	}
	join()
	if got := told(); !slices.Equal(got, []uint64{uint64(until + 60)}) {
		t.Fatalf("after a change and a rejoin the Bot was told %v, want the new end", got)
	}

	leave()
	if err := repo.DeleteMemberTimeout(ctx, f.community, user); err != nil {
		t.Fatal(err)
	}
	notify.TimeoutChanged(f.community, user)
	if got := told(); len(got) != 0 {
		t.Fatalf("the Bot was told %v of somebody who left", got)
	}
	join()
	if got := told(); !slices.Equal(got, []uint64{0}) {
		t.Fatalf("after a lift and a rejoin the Bot was told %v, want [0]", got)
	}

	// The whole absence between two turns of the feed: the lift is told although the feed saw no leave.
	put(until)
	notify.ChangedUser(ctx, f.community, user)
	if got := told(); !slices.Equal(got, []uint64{uint64(until)}) {
		t.Fatalf("a new timeout told %v", got)
	}
	if err := repo.DeleteMemberTimeout(ctx, f.community, user); err != nil {
		t.Fatal(err)
	}
	notify.TimeoutChanged(f.community, user)
	if got := told(); !slices.Equal(got, []uint64{0}) {
		t.Fatalf("a lift whose leave the feed has not seen told %v, want [0]", got)
	}
}

// A deleted account whose membership is still stored gets no new timeout, as somebody who left gets none.
func TestADeletedAccountGetsNoTimeout(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newTimeoutFixture(t, repo)
		if err := repo.TombstoneUser(t.Context(), f.member, f.Clk.Now().Unix()); err != nil {
			t.Fatal(err)
		}
		f.answers(http.MethodPut, "/timeout", f.owner, []any{id.New(), f.until}, http.StatusNotFound)
		if f.stored() {
			t.Fatal("the timeout is stored")
		}
	})
}
