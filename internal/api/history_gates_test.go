package api_test

// Every history-sharing path (claim, history blob, history envelope, done) applies the same gates
// as its siblings (sharerGate): never a managed Bot (R74), never a member under a timeout in the
// channel's community, and mayShare. A gap in any one path would let a refused sharer hold or
// finish a newcomer's request, or park bytes under it.

import (
	"net/http"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// botUser creates a managed Bot account (kind 1) with one device and a session for it. The
// production session middleware keeps a Bot off the history routes; this session reaches the
// handlers, so the handlers' own gates are what is tested.
func (x *historyEnv) botUser() (id.ID, id.ID, string) {
	x.t.Helper()
	ctx := x.t.Context()
	bot := id.New()
	row := newAPITestUser(bot, "bot", x.Clk.Now().Unix())
	row.Kind = 1
	if err := x.Repo.CreateUser(ctx, row); err != nil {
		x.t.Fatalf("CreateUser: %v", err)
	}
	device := id.New()
	dev := newAPITestDevice(device, bot, x.Clk.Now().Unix())
	dev.DSKPub = uniqueAPITestDSK(x.t)
	if err := x.Repo.CreateDevice(ctx, dev); err != nil {
		x.t.Fatalf("CreateDevice: %v", err)
	}
	tok := bot.String()
	x.sess[tok] = auth.Session{UserID: bot, DeviceID: device, Scope: auth.ScopeEnrolled}
	return bot, device, tok
}

// wantForbidden fails unless status and body are 403 E_FORBIDDEN.
func (x *historyEnv) wantForbidden(label string, status int, body []byte) {
	x.t.Helper()
	if status != http.StatusForbidden {
		x.t.Errorf("%s = %d, want 403 %s", label, status, server.CodeForbidden)
		return
	}
	if x.ErrCode(body) != string(server.CodeForbidden) {
		x.t.Errorf("%s = %d %s, want 403 %s", label, status, x.ErrCode(body), server.CodeForbidden)
	}
}

func TestEveryHistoryPathRefusesBotsAndTimedOutMembers(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := historyBlobEnvOn(t, repo, api.DefaultHistoryLimits(), config.Default().Blobs)
			ctx := t.Context()

			// Mia's two devices raise two requests. Sam claims one, then is timed out: the blob, the
			// envelope and done on it are refused, and so is a claim of the other.
			sam, _, samTok := x.member("sam")
			x.grantRole(sam, "sharers", 2, api.PermShareHistory)
			mia, phone, _ := x.member("mia")
			laptop, _ := x.device(mia)
			x.Clk.Advance(time.Minute)
			x.commit(x.group, 7, phone, laptop)
			reqs := x.requests()
			if len(reqs) != 2 {
				t.Fatalf("%d requests, want 2", len(reqs))
			}
			held, other := reqs[0].RequestID, reqs[1].RequestID
			if status, body := x.claim(held, samTok); status != http.StatusOK {
				t.Fatalf("claim = %d (%x)", status, body)
			}
			now := x.Clk.Now().Unix()
			if err := x.Repo.PutMemberTimeout(ctx, store.MemberTimeoutRow{CommunityID: x.cid, UserID: sam, ByUser: x.owner,
				Created: now, Expires: now + 86400}); err != nil {
				t.Fatalf("PutMemberTimeout: %v", err)
			}
			status, body := x.putHistoryPart(x.ch, held, samTok, randomPart(t, 16))
			x.wantForbidden("a timed-out claimant's history blob", status, body)
			wantRefused(t, "a timed-out claimant's envelope", x.checkHistory(x.group, samTok, 10), http.StatusForbidden, server.CodeForbidden)
			status, body = x.Do(http.MethodPost, requestPath(held, "done"), samTok, []any{uint64(10)})
			x.wantForbidden("a timed-out claimant's done", status, body)
			status, body = x.claim(other, samTok)
			x.wantForbidden("a timed-out sharer's claim", status, body)
			// The timeout lifted, the same claim and done go through.
			if err := x.Repo.DeleteMemberTimeout(ctx, x.cid, sam); err != nil {
				t.Fatalf("DeleteMemberTimeout: %v", err)
			}
			if status, body := x.claim(other, samTok); status != http.StatusOK {
				t.Errorf("the claim once the timeout is lifted = %d (%x), want 200", status, body)
			}
			if status, body := x.Do(http.MethodPost, requestPath(held, "done"), samTok, []any{uint64(10)}); status != http.StatusNoContent {
				t.Errorf("done once the timeout is lifted = %d (%x), want 204", status, body)
			}

			// A managed Bot participant of a group DM (where mayShare is participation alone): the
			// claim is refused, and a claim written behind the routes' back is no use to it either.
			bot, botDevice, botTok := x.botUser()
			alice, _ := x.NewUser("alice")
			carol, carolTok := x.NewUser("carol")
			dm, dmGroup := x.groupDM(alice, bot)
			x.Clk.Advance(time.Minute)
			if err := x.Repo.PutChannelMember(ctx, dm, carol, x.Clk.Now().Unix()); err != nil {
				t.Fatalf("PutChannelMember: %v", err)
			}
			x.commit(dmGroup, 2, x.sess[carolTok].DeviceID)
			var dmReq id.ID
			for _, r := range x.requests() {
				if r.ChannelID == dm {
					dmReq = r.RequestID
				}
			}
			if dmReq.IsZero() {
				t.Fatal("carol's join raised no request")
			}
			status, body = x.claim(dmReq, botTok)
			x.wantForbidden("a Bot's claim", status, body)
			if status != http.StatusOK {
				now = x.Clk.Now().Unix()
				if ok, err := x.Repo.ClaimHistoryRequest(ctx, dmReq, bot, botDevice, now, now+x.limits.ClaimSeconds); err != nil || !ok {
					t.Fatalf("ClaimHistoryRequest = %v, %v", ok, err)
				}
				if err := x.Repo.PutHistoryClaim(ctx, dmReq, dm, bot, botDevice, now); err != nil {
					t.Fatalf("PutHistoryClaim: %v", err)
				}
			}
			status, body = x.putHistoryPart(dm, dmReq, botTok, randomPart(t, 16))
			x.wantForbidden("a Bot's history blob", status, body)
			wantRefused(t, "a Bot's envelope", x.checkHistory(dmGroup, botTok, 10), http.StatusForbidden, server.CodeForbidden)
			status, body = x.Do(http.MethodPost, requestPath(dmReq, "done"), botTok, []any{uint64(10)})
			x.wantForbidden("a Bot's done", status, body)
		})
	}
}
