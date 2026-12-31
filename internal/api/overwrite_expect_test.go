package api_test

import (
	"fmt"
	"log/slog"
	"net/http"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// overwriteAt is what is stored for user in ch.
func overwriteAt(t *testing.T, e *env, ch, user id.ID) [2]uint64 {
	t.Helper()
	rows, err := e.Repo.ListOverwrites(t.Context(), ch)
	if err != nil {
		t.Fatalf("ListOverwrites: %v", err)
	}
	for _, row := range rows {
		if row.TargetKind == 1 && row.TargetID == user {
			return [2]uint64{row.Allow, row.Deny}
		}
	}
	return [2]uint64{}
}

// A write that names the masks it was worked out from changes nothing when others are stored by then.
func TestAnOverwriteIsWrittenOverWhatWasExpected(t *testing.T) {
	const send, view = uint64(api.PermSendMessages), uint64(api.PermViewChannel)
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			e, cid, ownerTok := channelEnvOn(t, repo)
			api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
			ch, _, _ := newChannel(t, e, cid, ownerTok, 0, 1, 0, "general")
			member, memberTok := e.NewUser("member")
			joinCommunity(t, e, cid, memberTok)
			path := "/v1/channels/" + ch.String() + "/overwrites/1/" + member.String()

			for _, c := range []struct {
				name   string
				stored [2]uint64
				method string
				query  string
				status int
				after  [2]uint64
			}{
				{"PUT over what is there", [2]uint64{view, 0}, "PUT", fmt.Sprintf("?expect=%d,0", view), 204, [2]uint64{0, send}},
				{"PUT where nothing is", [2]uint64{}, "PUT", "?expect=0,0", 204, [2]uint64{0, send}},
				{"PUT over another allow", [2]uint64{view, 0}, "PUT", "?expect=0,0", 409, [2]uint64{view, 0}},
				{"PUT over another deny", [2]uint64{0, view}, "PUT", fmt.Sprintf("?expect=%d,0", view), 409, [2]uint64{0, view}},
				{"PUT over one that is gone", [2]uint64{}, "PUT", fmt.Sprintf("?expect=%d,0", view), 409, [2]uint64{}},
				{"PUT without a word", [2]uint64{view, 0}, "PUT", "", 204, [2]uint64{0, send}},
				{"DELETE of what is there", [2]uint64{0, view}, "DELETE", fmt.Sprintf("?expect=0,%d", view), 204, [2]uint64{}},
				{"DELETE of another", [2]uint64{0, view}, "DELETE", fmt.Sprintf("?expect=0,%d", send), 409, [2]uint64{0, view}},
				{"DELETE of one that is gone", [2]uint64{}, "DELETE", fmt.Sprintf("?expect=0,%d", send), 409, [2]uint64{}},
				{"DELETE where nothing was", [2]uint64{}, "DELETE", "?expect=0,0", 404, [2]uint64{}},
				{"DELETE without a word", [2]uint64{0, view}, "DELETE", "", 204, [2]uint64{}},
				// The listing clears the bits it does not know, so the caller cannot name them.
				{"PUT over bits nobody is told of", [2]uint64{view, 1 << 40}, "PUT", fmt.Sprintf("?expect=%d,0", view), 204, [2]uint64{0, send}},
				{"an empty value", [2]uint64{view, 0}, "PUT", "?expect=", 400, [2]uint64{view, 0}},
				{"one mask", [2]uint64{view, 0}, "PUT", fmt.Sprintf("?expect=%d", view), 400, [2]uint64{view, 0}},
				{"three masks", [2]uint64{view, 0}, "PUT", fmt.Sprintf("?expect=%d,0,0", view), 400, [2]uint64{view, 0}},
				{"no number", [2]uint64{view, 0}, "DELETE", "?expect=all,0", 400, [2]uint64{view, 0}},
				{"a sign", [2]uint64{view, 0}, "DELETE", "?expect=%2B1,0", 400, [2]uint64{view, 0}},
				{"twice", [2]uint64{view, 0}, "PUT", fmt.Sprintf("?expect=%d,0&expect=0,0", view), 400, [2]uint64{view, 0}},
			} {
				t.Run(c.name, func(t *testing.T) {
					_ = e.Repo.DeleteOverwrite(t.Context(), ch, 1, member)
					if c.stored != ([2]uint64{}) {
						row := store.OverwriteRow{ChannelID: ch, TargetKind: 1, TargetID: member, Allow: c.stored[0], Deny: c.stored[1]}
						if err := e.Repo.PutOverwrite(t.Context(), row); err != nil {
							t.Fatalf("PutOverwrite: %v", err)
						}
					}
					var body any
					if c.method == http.MethodPut {
						body = []any{uint64(0), send}
					}
					status, answer := e.Do(c.method, path+c.query, ownerTok, body)
					if status != c.status {
						t.Fatalf("= %d (%x), want %d", status, answer, c.status)
					}
					if status == http.StatusConflict && e.ErrCode(answer) != "E_CONFLICT" {
						t.Fatalf("code = %s, want E_CONFLICT", e.ErrCode(answer))
					}
					if got := overwriteAt(t, e, ch, member); got != c.after {
						t.Fatalf("stored = %v, want %v", got, c.after)
					}
				})
			}

			// Who may not write here is told that, and never whether the masks were right.
			if status, _ := e.Do(http.MethodPut, path+"?expect=7,7", memberTok, []any{uint64(0), send}); status != http.StatusForbidden {
				t.Fatalf("a member without the right = %d, want 403", status)
			}
		})
	}
}

// Two people save the same overwrite at once, each over what they both read: one of them is told.
func TestTwoSavesAtOnceOneIsTold(t *testing.T) {
	masks := [2][2]uint64{{0, uint64(api.PermSendMessages)}, {0, uint64(api.PermViewChannel)}}
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			e, cid, ownerTok := channelEnvOn(t, repo)
			api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
			ch, _, _ := newChannel(t, e, cid, ownerTok, 0, 1, 0, "general")
			member, memberTok := e.NewUser("member")
			joinCommunity(t, e, cid, memberTok)
			path := "/v1/channels/" + ch.String() + "/overwrites/1/" + member.String()
			for round := range 8 {
				seen := overwriteAt(t, e, ch, member)
				var wg sync.WaitGroup
				var got [2]int
				for i := range 2 {
					wg.Go(func() {
						query := fmt.Sprintf("?expect=%d,%d", seen[0], seen[1])
						allow := uint64(0)
						if round%2 == 0 {
							allow = uint64(api.PermAddReactions) // so that no round writes what is stored
						}
						got[i], _ = e.Do(http.MethodPut, path+query, ownerTok, []any{allow, masks[i][1]})
					})
				}
				wg.Wait()
				if got[0]+got[1] != http.StatusNoContent+http.StatusConflict {
					t.Fatalf("round %d: %v, want one 204 and one 409", round, got)
				}
				winner := 0
				if got[1] == http.StatusNoContent {
					winner = 1
				}
				if now := overwriteAt(t, e, ch, member); now[1] != masks[winner][1] {
					t.Fatalf("round %d: stored %v is not the winner's %v", round, now, masks[winner])
				}
			}
		})
	}
}

// A kick or a leave in the middle of a Save takes what the overwrite allows and keeps what it denies. That is no change by
// somebody else that a Save must stop for: it goes on after a 404, as the channel must not stay open for their sake.
func TestWhoLeftIsNoConflict(t *testing.T) {
	const send, view = uint64(api.PermSendMessages), uint64(api.PermViewChannel)
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			e, cid, ownerTok := channelEnvOn(t, repo)
			api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
			ch, _, _ := newChannel(t, e, cid, ownerTok, 0, 1, 0, "general")
			gone, _ := e.NewUser("gone") // no member, as after a kick
			path := "/v1/channels/" + ch.String() + "/overwrites/1/" + gone.String()
			before := fmt.Sprintf("?expect=%d,%d", view, send)
			for _, c := range []struct {
				name   string
				deny   uint64 // what is left of (view, send), the overwrite of before
				method string
				query  string
				body   any
				status int
				after  uint64
			}{
				{"PUT of an allow", send, "PUT", before, []any{view, uint64(0)}, 404, send},
				{"PUT of another deny", send, "PUT", before, []any{uint64(0), send | view}, 404, send},
				{"PUT where nothing is left", 0, "PUT", fmt.Sprintf("?expect=%d,0", view), []any{uint64(0), view}, 404, 0},
				{"PUT that takes a deny out", send, "PUT", before, []any{uint64(0), uint64(0)}, 204, 0},
				{"DELETE", send, "DELETE", before, nil, 204, 0},
				{"DELETE where nothing is left", 0, "DELETE", fmt.Sprintf("?expect=%d,0", view), nil, 404, 0},
				{"DELETE over another deny", send, "DELETE", fmt.Sprintf("?expect=0,%d", view), nil, 409, send},
			} {
				t.Run(c.name, func(t *testing.T) {
					_ = e.Repo.DeleteOverwrite(t.Context(), ch, 1, gone)
					if c.deny != 0 {
						row := store.OverwriteRow{ChannelID: ch, TargetKind: 1, TargetID: gone, Deny: c.deny}
						if err := e.Repo.PutOverwrite(t.Context(), row); err != nil {
							t.Fatalf("PutOverwrite: %v", err)
						}
					}
					if status, answer := e.Do(c.method, path+c.query, ownerTok, c.body); status != c.status {
						t.Fatalf("= %d (%x), want %d", status, answer, c.status)
					}
					if got := overwriteAt(t, e, ch, gone); got != [2]uint64{0, c.after} {
						t.Fatalf("stored = %v, want deny %d", got, c.after)
					}
				})
			}
		})
	}
}
