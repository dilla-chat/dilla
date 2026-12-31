package api_test

// Share quality badge Task 1b (protocol/02 § Upload class, wire 10): class 6, a call-state message, in
// the call group of any call: a community voice channel's, a DM's and a group DM's alike. The gate
// reads no content; it holds the class to call groups of a live call, refuses a Bot, and limits each
// device to 4 call-state messages per 10 s. In a community's call it also refuses a person in a timeout
// (voice room Task 3.2): a call state may be a line of the call's chat. The delivery service's half (the fixed authenticated_data,
// the device it passes) is internal/ds/sound_classes_test.go.

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// uploadState runs the policy for one class-6 upload by the fixture's user from device into g, as
// ds.Upload does: under a rollback context, rolled back when refused.
func (f *soundFixture) uploadState(g store.GroupRow, device id.ID) error {
	return f.uploadStateAs(f.repo, f.user, g, device)
}

func (f *soundFixture) uploadStateAs(repo store.Repository, user id.ID, g store.GroupRow, device id.ID) error {
	ctx, rollback := ds.WithUploadRollback(context.Background())
	err := f.policy().CheckCallStateTx(ctx, repo, g, user, device, f.clk.Now().Unix())
	if err != nil {
		rollback()
	}
	return err
}

func TestCallStateClassNumber(t *testing.T) {
	if ds.UploadClassCallState != 6 {
		t.Fatal("the frozen class number moved")
	}
	if !ds.ClassAllowed(api.GroupCall, ds.UploadClassCallState) {
		t.Fatal("a call group does not take class 6")
	}
}

// TestCallStateAcceptedInEveryCall: a community voice call, a DM call and a group-DM call all take it.
func TestCallStateAcceptedInEveryCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "a community voice call", f.uploadState(f.callA, f.phone))
			wantSoundOK(t, "a DM call", f.uploadState(f.dmCalls[0], f.phone))
			wantSoundOK(t, "a group DM call", f.uploadState(f.dmCalls[1], f.phone))
		})
	}
}

// TestCallStateRefusedOutsideCalls: a text, assets or pairing group refuses class 6, through the
// call-state rule and through the plain post rule (which has no device to limit, so it never takes 6).
func TestCallStateRefusedOutsideCalls(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.grant(api.PermAdministrator)
			pairing := f.newGroup(2, nil)
			for _, c := range []struct {
				label string
				g     store.GroupRow
			}{{"a text group", f.group}, {"the assets group", f.assets}, {"a pairing group", pairing}} {
				wantSoundCode(t, c.label, f.uploadState(c.g, f.phone), server.CodeForbidden)
				wantSoundCode(t, c.label+" (post rule)", f.upload(c.g, ds.UploadClassCallState), server.CodeForbidden)
			}
			wantSoundCode(t, "a call group through the post rule", f.upload(f.callA, ds.UploadClassCallState), server.CodeForbidden)
		})
	}
}

// TestCallStateRefusedInEndedCall: once the call ended, its group takes no call state.
func TestCallStateRefusedInEndedCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			call, err := repo.GetVoiceSession(context.Background(), *f.callA.CallID)
			if err != nil {
				t.Fatal(err)
			}
			if ended, err := api.EndCallRow(f.calls, context.Background(), call); err != nil || !ended {
				t.Fatalf("ending the call: %v %v", ended, err)
			}
			wantSoundCode(t, "an ended call", f.uploadState(f.callA, f.phone), server.CodeForbidden)
		})
	}
}

func TestCallStateRefusedFromBot(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			ctx := context.Background()
			bot := id.New()
			if err := repo.CreateUser(ctx, store.UserRow{ID: bot, Username: "bot" + bot.String()[:8], Display: "Bot", Kind: 1,
				UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: policyT0}); err != nil {
				t.Fatalf("CreateUser: %v", err)
			}
			if err := repo.PutMember(ctx, store.MemberOfCommunityRow{CommunityID: f.cid, UserID: bot, Joined: policyT0}); err != nil {
				t.Fatalf("PutMember: %v", err)
			}
			wantSoundCode(t, "the policy, a Bot", f.uploadStateAs(repo, bot, f.callA, id.New()), server.CodeForbidden)
			if err := f.calls.CheckCallState(ctx, repo, f.callA, bot, id.New()); err == nil {
				t.Fatal("the gate let a Bot send call state")
			}
		})
	}
}

// TestCallStateLimit4Per10sPerDevice: 4 per 10 s per device; the 5th waits 2.5 s; another device of the
// same user has its own 4; the limit spans calls.
func TestCallStateLimit4Per10sPerDevice(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			for i := 0; i < 4; i++ {
				wantSoundOK(t, "within the 10 s", f.uploadState(f.callA, f.phone))
			}
			wantRetryAfter(t, "the 5th in 10 s", f.uploadState(f.callA, f.phone), 2500)
			wantRetryAfter(t, "the 5th, in another call", f.uploadState(f.dmCalls[0], f.phone), 2500)
			wantSoundOK(t, "the other device", f.uploadState(f.callA, f.laptop))
			f.advance(2500)
			wantSoundOK(t, "2.5 s later", f.uploadState(f.callA, f.phone))
			wantRetryAfter(t, "and none more", f.uploadState(f.callA, f.phone), 2500)
		})
	}
}

// TestCallStateRefusedTimedOutInACommunityCall: nobody in a timeout sends one from any device, with a
// play's very refusal, and a refused one spends no token. After the timeout everything is as before.
func TestCallStateRefusedTimedOutInACommunityCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.timeout()
			play := f.upload(f.callA, ds.UploadClassSoundPlay)
			wantSoundCode(t, "a play", play, server.CodeForbidden)
			for i := 0; i < 2*4; i++ {
				err := f.uploadState(f.callA, f.phone)
				wantSoundCode(t, "a call state while timed out", err, server.CodeForbidden)
				if err.Error() != play.Error() {
					t.Fatalf("a call state's refusal %q is not a play's %q", err, play)
				}
			}
			wantSoundCode(t, "from the other device", f.uploadState(f.callB, f.laptop), server.CodeForbidden)
			// Lifted, with no time gone: the whole bucket is there.
			if err := repo.DeleteMemberTimeout(context.Background(), f.cid, f.user); err != nil {
				t.Fatalf("DeleteMemberTimeout: %v", err)
			}
			for i := 0; i < 4; i++ {
				wantSoundOK(t, "after it was lifted", f.uploadState(f.callA, f.phone))
			}
			wantRetryAfter(t, "the 5th", f.uploadState(f.callA, f.phone), 2500)
			// One that ran out holds nothing back.
			f.timeout()
			f.advance(3600 * 1000)
			wantSoundOK(t, "after it ran out", f.uploadState(f.callA, f.phone))
		})
	}
}

// TestCallStateTimedOutPersonInADMCall: a timeout is a community's, and a DM or group DM call is in none.
func TestCallStateTimedOutPersonInADMCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.timeout()
			wantSoundOK(t, "a DM call", f.uploadState(f.dmCalls[0], f.phone))
			wantSoundOK(t, "a group DM call", f.uploadState(f.dmCalls[1], f.phone))
		})
	}
}

// TestCallStateAllowedMutedAndDeafened: a mute and a deafen are about sound, and a call state is none.
func TestCallStateAllowedMutedAndDeafened(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.mute(true, false)
			wantSoundOK(t, "muted", f.uploadState(f.callA, f.phone))
			f.mute(true, true)
			wantSoundOK(t, "deafened", f.uploadState(f.callA, f.phone))
		})
	}
}

// timeoutReadFails is a repository whose member timeout read fails.
type timeoutReadFails struct{ store.Repository }

func (timeoutReadFails) GetMemberTimeout(context.Context, id.ID, id.ID, int64) (store.MemberTimeoutRow, error) {
	return store.MemberTimeoutRow{}, errors.New("disk on fire")
}

// TestCallStateModerationReadErrorFailsClosed: a timeout that cannot be read is one, and spends no
// token. A DM call asks for none.
func TestCallStateModerationReadErrorFailsClosed(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			broken := timeoutReadFails{repo}
			wantSoundCode(t, "a call state whose timeout read failed", f.uploadStateAs(broken, f.user, f.callA, f.phone), server.CodeForbidden)
			wantSoundCode(t, "a play", f.uploadAs(broken, f.user, f.callA, ds.UploadClassSoundPlay, true), server.CodeForbidden)
			wantSoundOK(t, "a DM call", f.uploadStateAs(broken, f.user, f.dmCalls[0], f.laptop))
			for i := 0; i < 4; i++ {
				wantSoundOK(t, "the next ones", f.uploadState(f.callA, f.phone))
			}
		})
	}
}

// TestCallStateGateLogsNoIds: whatever it decides, the gate logs no id.
func TestCallStateGateLogsNoIds(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			for i := 0; i < 6; i++ {
				_ = f.uploadState(f.callA, f.phone)
			}
			_ = f.uploadState(f.dmCalls[1], f.laptop)
			_ = f.uploadState(f.group, f.laptop)
			f.timeout()
			_ = f.uploadState(f.callA, f.laptop)
			_ = f.uploadStateAs(timeoutReadFails{repo}, f.user, f.callA, f.laptop)
			out := f.logs.String()
			for _, v := range append(f.allIDs, *f.callA.CallID, f.dmCalls[1].GroupID) {
				if strings.Contains(out, v.String()) {
					t.Fatalf("the call-state gate logged an id: %s", out)
				}
			}
		})
	}
}
