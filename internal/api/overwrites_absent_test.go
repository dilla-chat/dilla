package api_test

import (
	"net/http"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/store"
)

const (
	bitView  = uint64(api.PermViewChannel)
	bitSend  = uint64(api.PermSendMessages)
	bitReact = uint64(api.PermAddReactions)
)

// denied is what the channel holds for the member: these denies, or nothing at all.
func (f *goneFixture) denied(when string, deny uint64) {
	f.t.Helper()
	want := []store.OverwriteRow{}
	if deny != 0 {
		want = append(want, store.OverwriteRow{ChannelID: f.ch, TargetKind: 1, TargetID: f.member, Deny: deny})
	}
	got := slices.DeleteFunc(mustOverwrites(f.t, f.env, f.ch), func(o store.OverwriteRow) bool { return o.TargetID != f.member })
	if !slices.Equal(got, want) {
		f.t.Fatalf("%s: the channel holds %+v for the member, want %+v", when, got, want)
	}
}

// The writes of desktop 0.2.0-alpha.49 (body.rs, then save_plan in channel_access.rs), in its order, when somebody who
// left is taken out of "Except" and the channel is made private. It stops at the first refusal, and the write that
// closes the channel comes last.
func TestAReleasedAppMakesAChannelPrivateWithoutSomebodyWhoLeft(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for way, goes := range goneWays {
			t.Run(way, func(t *testing.T) {
				f := newGoneFixture(t, repo)
				f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitView | bitSend | bitReact}, http.StatusNoContent)
				goes(f)

				role := "/v1/channels/" + f.ch.String() + "/overwrites/0/"
				for _, write := range []struct {
					what, path  string
					allow, deny uint64
				}{
					{"Advanced permissions: reactions back to default", f.entry(), 0, bitView | bitSend},
					{"1. the moderators may see it", role + f.mods.String(), bitView, 0},
					{"2. the person out of Except", f.entry(), 0, bitSend},
					{"3. nobody else may", role + everyoneRoleOf(t, f.env, f.cid).String(), 0, bitView},
				} {
					if status, raw := f.Do(http.MethodPut, write.path, f.owner, []any{write.allow, write.deny}); status != http.StatusNoContent {
						t.Fatalf("%s: %d (%x)", write.what, status, raw)
					}
				}

				channel := "/v1/channels/" + f.ch.String()
				f.do(http.MethodGet, channel, f.plain, nil, http.StatusNotFound)
				f.do(http.MethodGet, channel, f.mod, nil, http.StatusOK)
				f.denied("after the save", bitSend)
				joinCommunity(t, f.env, f.cid, f.tok)
				f.do(http.MethodGet, channel, f.tok, nil, http.StatusNotFound)
				f.denied("after they came back", bitSend)
			})
		}
	})
}

// Whoever takes a deny out for somebody away must hold that bit, and not those that stay denied. For a member, every
// bit of the write counts.
func TestADenyThatStaysIsNotCheckedForSomebodyAway(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newGoneFixture(t, repo)
		channel := "/v1/channels/" + f.ch.String()
		// The moderators see the channel and may not write there.
		f.do(http.MethodPut, channel+"/overwrites/0/"+f.mods.String(), f.owner, []any{bitView, bitSend}, http.StatusNoContent)
		f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitView | bitSend}, http.StatusNoContent)
		f.do(http.MethodPut, f.entry(), f.mod, []any{uint64(0), bitSend}, http.StatusForbidden)
		f.leave()
		f.do(http.MethodPut, f.entry(), f.mod, []any{uint64(0), bitView}, http.StatusForbidden)
		f.denied("after the refusals", bitView|bitSend)

		f.do(http.MethodPut, f.entry(), f.mod, []any{uint64(0), bitSend}, http.StatusNoContent)
		f.denied("after the person is out of Except", bitSend)
		f.do(http.MethodPut, channel+"/overwrites/0/"+everyoneRoleOf(t, f.env, f.cid).String(), f.mod, []any{uint64(0), bitView}, http.StatusNoContent)
		f.do(http.MethodGet, channel, f.plain, nil, http.StatusNotFound)
	})
}

// The order that alpha.49 still does not finish: the whole entry removed in Advanced permissions, the person left under
// "Except", the channel made private, and somebody's access taken away. The app writes the view deny again and stops at
// its 404. The channel is private by then, but the write after it, which takes the access away, is not sent.
func TestAReleasedAppStopsAtAChipWhoseEntryIsGone(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newGoneFixture(t, repo)
		channel := "/v1/channels/" + f.ch.String()
		guest, guestTok := joinAs(t, f.env, f.cid, "guest")
		f.do(http.MethodPut, channel+"/overwrites/1/"+guest.String(), f.owner, []any{bitView, uint64(0)}, http.StatusNoContent)
		f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitView | bitSend}, http.StatusNoContent)
		f.leave()

		f.do(http.MethodDelete, f.entry(), f.owner, nil, http.StatusNoContent)
		f.do(http.MethodPut, channel+"/overwrites/0/"+everyoneRoleOf(t, f.env, f.cid).String(), f.owner, []any{uint64(0), bitView}, http.StatusNoContent)
		f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitView}, http.StatusNotFound)

		f.denied("after the save", 0)
		f.do(http.MethodGet, channel, f.plain, nil, http.StatusNotFound)
		f.do(http.MethodGet, channel, guestTok, nil, http.StatusOK)
	})
}

// For somebody who is away a change only takes denies out of what is stored.
func TestTheEntryOfSomebodyAwayOnlyLosesDenies(t *testing.T) {
	const stored = bitView | bitSend
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for name, c := range map[string]struct {
			stored, allow, deny uint64
			want                int
			left                uint64
		}{
			"one deny out":              {stored, 0, bitSend, http.StatusNoContent, bitSend},
			"nothing changes":           {stored, 0, stored, http.StatusNoContent, stored},
			"every deny out":            {stored, 0, 0, http.StatusNoContent, 0},
			"a deny more":               {stored, 0, stored | bitReact, http.StatusNotFound, stored},
			"one out and another in":    {stored, 0, bitSend | bitReact, http.StatusNotFound, stored},
			"an allow for a deny":       {stored, bitView, bitSend, http.StatusNotFound, stored},
			"an allow of something new": {stored, bitReact, bitSend, http.StatusNotFound, stored},
			"an allow alone":            {stored, bitReact, 0, http.StatusNotFound, stored},
			"a deny, nothing stored":    {0, 0, bitSend, http.StatusNotFound, 0},
			"nothing, nothing stored":   {0, 0, 0, http.StatusNotFound, 0},
		} {
			t.Run(name, func(t *testing.T) {
				f := newGoneFixture(t, repo)
				if c.stored != 0 {
					f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), c.stored}, http.StatusNoContent)
				}
				// Somebody else's entry is no licence.
				other, _ := joinAs(t, f.env, f.cid, "other")
				f.do(http.MethodPut, "/v1/channels/"+f.ch.String()+"/overwrites/1/"+other.String(), f.owner, []any{uint64(0), bitSend | bitReact}, http.StatusNoContent)
				f.leave()
				f.do(http.MethodPut, f.entry(), f.plain, []any{c.allow, c.deny}, http.StatusForbidden)
				f.do(http.MethodPut, f.entry(), f.mod, []any{c.allow, c.deny}, c.want)
				f.denied("after the change", c.left)
				audit, err := repo.ListAudit(t.Context(), 0, 100)
				if err != nil {
					t.Fatal(err)
				}
				removed := slices.ContainsFunc(audit, func(a store.AuditRow) bool {
					return a.Action == "channel.overwrite.delete" && a.Target == f.ch.String()
				})
				if want := c.want == http.StatusNoContent && c.left == 0; removed != want {
					t.Fatalf("the audit log has a removal: %v, want %v", removed, want)
				}
			})
		}
	})
}

// Whether somebody is away is decided when the change is written, not when the request arrives.
func TestAChangeMeetsSomebodyLeavingOrComingBack(t *testing.T) {
	const stored = bitView | bitSend
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for name, c := range map[string]struct {
			away  bool // at the start; the other way round at the write
			deny  uint64
			want  int
			after uint64
		}{
			"back, a deny out":       {true, bitSend, http.StatusNoContent, bitSend},
			"back, a deny more":      {true, stored | bitReact, http.StatusNoContent, stored | bitReact},
			"leaves, a deny out":     {false, bitSend, http.StatusNoContent, bitSend},
			"leaves, a deny more":    {false, stored | bitReact, http.StatusNotFound, stored},
			"leaves, every deny out": {false, 0, http.StatusNoContent, 0},
		} {
			t.Run(name, func(t *testing.T) {
				hooked := &beforeTx{Repository: repo}
				f := newGoneFixture(t, hooked)
				f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), stored}, http.StatusNoContent)
				back := func() { joinCommunity(t, f.env, f.cid, f.tok) }
				if c.away {
					f.leave()
					hooked.arm(back)
				} else {
					hooked.arm(f.leave)
				}
				f.do(http.MethodPut, f.entry(), f.mod, []any{uint64(0), c.deny}, c.want)
				f.denied("after the change", c.after)
			})
		}
	})
}

// Side by side with the way back, taking a deny out always works, and what is left stands.
func TestADenyTakenOutWhileThePersonComesBack(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newGoneFixture(t, repo)
		for range 25 {
			f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitView | bitSend}, http.StatusNoContent)
			f.leave()
			var put, join int
			sideBySide(
				func() { put, _ = f.Do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitSend}) },
				func() { join, _ = f.Do(http.MethodPost, f.community("/join"), f.tok, []any{nil}) },
			)
			if put != http.StatusNoContent || join != http.StatusOK {
				t.Fatalf("PUT = %d, join = %d", put, join)
			}
			f.denied("after both", bitSend)
		}
	})
}

// A deleted account may still have its membership. It gets no entry, and one that a race left goes with the membership.
func TestADeletedAccountGetsNoEntryAndKeepsNone(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		for way, goes := range goneWays {
			if way == "leave" {
				continue // the account cannot sign in
			}
			t.Run(way, func(t *testing.T) {
				f := newGoneFixture(t, repo)
				if err := repo.TombstoneUser(t.Context(), f.member, f.Clk.Now().Unix()); err != nil {
					t.Fatal(err)
				}
				if _, err := repo.GetMember(t.Context(), f.cid, f.member); err != nil {
					t.Fatalf("the membership is gone, so this tests nothing: %v", err)
				}
				f.do(http.MethodPut, f.entry(), f.owner, []any{uint64(0), bitSend}, http.StatusNotFound)
				f.denied("after the refusal", 0)
				f.do(http.MethodPost, f.community("/channels"), f.owner, []any{uint64(0), uint64(1), uint64(1), nil, "new", "", uint64(0), uint64(0),
					[]any{[]any{uint64(1), f.member, uint64(0), bitSend}}}, http.StatusNotFound)

				if err := repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: f.ch, TargetKind: 1, TargetID: f.member, Deny: bitSend}); err != nil {
					t.Fatal(err)
				}
				goes(f)
				f.denied("after the membership", 0)
			})
		}
	})
}
