package api_test

// Soundboard Task 7 (protocol/02 § Upload class, spec § 5): the post policy's class table and the sound
// gate on *Calls for classes 3 (a sound play), 4 (a sound stop) and 5 (an asset message). Each case runs
// on SQLite and, with DILLA_TEST_PG, on Postgres. An "upload" here is the policy under a rollback
// context, as ds.Upload runs it: a refused upload rolls back, so a play the store did not keep leaves no
// cooldown mark (ruling R12). The delivery service's half (the fixed authenticated_data, the undo on a
// failed transaction, nothing stored on a refusal) is internal/ds/sound_classes_test.go.

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// soundFixture is a policyFixture with two voice channels of the community, A and B, each with a live
// call and its call group, the community's assets group, a fake clock in milliseconds and the gate.
type soundFixture struct {
	*policyFixture
	clk     *clock.Fake
	calls   *api.Calls
	logs    *bytes.Buffer
	chA     store.ChannelRow
	chB     store.ChannelRow
	callA   store.GroupRow
	callB   store.GroupRow
	assets  store.GroupRow
	allIDs  []id.ID
	dmCalls []store.GroupRow
}

func newSoundFixture(t *testing.T, repo store.Repository, everyone api.Bits) *soundFixture {
	t.Helper()
	f := &soundFixture{policyFixture: newPolicyFixture(t, repo, everyone, 0)}
	f.clk = clock.NewFake(time.UnixMilli(policyT0 * 1000))
	f.logs = &bytes.Buffer{}
	log := slog.New(slog.NewTextHandler(f.logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	f.calls = api.NewCalls(repo, api.NewResolver(repo), nil, api.CallsConfig{}, f.clk, log)
	cid := f.cid
	f.chA = f.channelOf(api.ChannelVoice, &cid, "a")
	f.chB = f.channelOf(api.ChannelVoice, &cid, "b")
	f.callA = f.callGroup(f.chA, &cid)
	f.callB = f.callGroup(f.chB, &cid)
	f.assets = f.newGroup(api.GroupAssets, &cid)
	for _, kind := range []uint8{api.ChannelDM, api.ChannelGroupDM} {
		ch := f.channelOf(kind, nil, "")
		if err := repo.PutChannelMember(context.Background(), ch.ID, f.user, policyT0); err != nil {
			t.Fatalf("PutChannelMember: %v", err)
		}
		f.dmCalls = append(f.dmCalls, f.callGroup(ch, nil))
	}
	f.allIDs = append(f.allIDs, f.cid, f.user, f.phone, f.laptop, f.chA.ID, f.chB.ID, f.callA.GroupID, f.callB.GroupID, f.assets.GroupID)
	return f
}

func (f *soundFixture) channelOf(kind uint8, community *id.ID, name string) store.ChannelRow {
	f.t.Helper()
	f.position++
	ch := store.ChannelRow{
		ID: id.New(), CommunityID: community, Kind: kind, Mode: api.ModeE2EE, Name: name,
		SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Position: f.position, Created: policyT0,
	}
	if err := f.repo.CreateChannel(context.Background(), ch); err != nil {
		f.t.Fatalf("CreateChannel: %v", err)
	}
	return ch
}

// callGroup is ch's live call: a voice session and its call group, whose call id names it.
func (f *soundFixture) callGroup(ch store.ChannelRow, community *id.ID) store.GroupRow {
	f.t.Helper()
	call := id.New()
	g := store.GroupRow{
		GroupID: id.New(), Binding: []byte{0x80}, Kind: api.GroupCall, CommunityID: community, TargetID: ch.ID,
		CallID: &call, Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1,
		PolicyVersion: 1, Created: policyT0,
	}
	ctx := context.Background()
	if err := f.repo.CreateGroup(ctx, g); err != nil {
		f.t.Fatalf("CreateGroup: %v", err)
	}
	gid := g.GroupID
	if err := f.repo.PutVoiceSession(ctx, store.VoiceSessionRow{
		CallID: call, ChannelID: ch.ID, GroupID: &gid, LivekitRoom: "room-" + call.String(), Started: policyT0,
	}); err != nil {
		f.t.Fatalf("PutVoiceSession: %v", err)
	}
	return g
}

func (f *soundFixture) policy() api.PostPolicy {
	return api.PostPolicy{Repo: f.repo, Resolver: api.NewResolver(f.repo), Sounds: f.calls}
}

// upload runs the policy for one upload of class into g by user, as ds.Upload does: under a rollback
// context, rolled back when refused. stored false rolls it back even when accepted (the store failed).
func (f *soundFixture) uploadAs(repo store.Repository, user id.ID, g store.GroupRow, class uint8, stored bool) error {
	ctx, rollback := ds.WithUploadRollback(context.Background())
	err := f.policy().CheckTx(ctx, repo, g, user, class, f.clk.Now().Unix())
	if err != nil || !stored {
		rollback()
	}
	return err
}

func (f *soundFixture) upload(g store.GroupRow, class uint8) error {
	return f.uploadAs(f.repo, f.user, g, class, true)
}

func (f *soundFixture) advance(ms int64) { f.clk.Advance(time.Duration(ms) * time.Millisecond) }

func (f *soundFixture) mute(muted, deafened bool) {
	f.t.Helper()
	if err := f.repo.PutVoiceModeration(context.Background(), store.VoiceModerationRow{
		CommunityID: f.cid, UserID: f.user, ByUser: f.user, Muted: muted, Deafened: deafened, Updated: policyT0,
	}); err != nil {
		f.t.Fatalf("PutVoiceModeration: %v", err)
	}
}

func (f *soundFixture) timeout() {
	f.t.Helper()
	now := f.clk.Now().Unix()
	if err := f.repo.PutMemberTimeout(context.Background(), store.MemberTimeoutRow{
		CommunityID: f.cid, UserID: f.user, ByUser: f.user, Created: now, Expires: now + 3600,
	}); err != nil {
		f.t.Fatalf("PutMemberTimeout: %v", err)
	}
}

func wantSoundCode(t *testing.T, label string, err error, code server.Code) {
	t.Helper()
	var se *server.Error
	if !errors.As(err, &se) || se.Code != code {
		t.Fatalf("%s: %v, want %s", label, err, code)
	}
}

func wantSoundOK(t *testing.T, label string, err error) {
	t.Helper()
	if err != nil {
		t.Fatalf("%s: %v, want accepted", label, err)
	}
}

func wantRetryAfter(t *testing.T, label string, err error, ms uint64) {
	t.Helper()
	var se *server.Error
	if !errors.As(err, &se) || se.Code != server.CodeRateLimited || se.RetryAfterMS == nil || *se.RetryAfterMS != ms {
		t.Fatalf("%s: %v, want 429 E_RATE_LIMITED with retry_after_ms %d", label, err, ms)
	}
}

const soundEveryone = api.PermViewChannel | api.PermConnect | api.PermSpeak | api.PermSendMessages | api.PermUseSoundboard

// TestClassTable: each class 0 to 7 in each kind 0, 1, 2 and 4 gives the R2 answer; the retired kind 3
// takes nothing; class 7 is 400 at decode (TestAnUploadOfAnyOtherShapeIsRefused, messages_test.go).
// Class 6 (call state, wire 10) is a call group's too.
func TestClassTable(t *testing.T) {
	want := map[uint8][]uint8{0: {0, 1, 2}, 1: {3, 4, 6}, 2: {0, 1, 2}, 3: {}, 4: {5}}
	for kind, classes := range want {
		for class := uint8(0); class <= 7; class++ {
			expected := false
			for _, c := range classes {
				expected = expected || c == class
			}
			if got := ds.ClassAllowed(kind, class); got != expected {
				t.Fatalf("ClassAllowed(kind %d, class %d) = %v, want %v", kind, class, got, expected)
			}
		}
	}
	if ds.UploadClassSoundPlay != 3 || ds.UploadClassSoundStop != 4 || ds.UploadClassAsset != 5 {
		t.Fatal("the frozen class numbers moved")
	}
	// Through the policy: a class outside a kind's row is 403 in every group kind the fixture has.
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.grant(api.PermAdministrator)
			pairing := f.newGroup(2, nil)
			for _, c := range []struct {
				label string
				g     store.GroupRow
				class uint8
			}{
				{"class 3 into a text group", f.group, 3}, {"class 4 into a text group", f.group, 4},
				{"class 5 into a text group", f.group, 5}, {"class 5 into a call group", f.callA, 5},
				{"class 3 into the assets group", f.assets, 3}, {"class 0 into the assets group", f.assets, 0},
				{"class 3 into a pairing group", pairing, 3}, {"class 5 into a pairing group", pairing, 5},
			} {
				wantSoundCode(t, c.label, f.upload(c.g, c.class), server.CodeForbidden)
			}
		})
	}
}

func TestTextClassesRefusedInCallGroup(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.grant(api.PermAdministrator)
			for _, class := range []uint8{0, 1, 2} {
				wantSoundCode(t, "a text class into a call group", f.upload(f.callA, class), server.CodeForbidden)
				wantSoundCode(t, "a text class into a DM call group", f.upload(f.dmCalls[0], class), server.CodeForbidden)
			}
			// Control: the text classes into the text group are still decided as before.
			wantSoundOK(t, "class 1 into the text group", f.upload(f.group, 1))
		})
	}
}

// TestPairingClassesUnchanged (R2): a pairing group keeps taking classes 0 to 2 unchecked.
func TestPairingClassesUnchanged(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, api.PermViewChannel)
			pairing := f.newGroup(2, nil)
			for _, class := range []uint8{0, 1, 2} {
				wantSoundOK(t, "a pairing group's class", f.upload(pairing, class))
			}
		})
	}
}

func TestPlayNeedsUseSoundboardPerChannel(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			ctx := context.Background()
			// An overwrite denies Use soundboard to the member in A only.
			if err := repo.PutOverwrite(ctx, store.OverwriteRow{
				ChannelID: f.chA.ID, TargetKind: 1, TargetID: f.user, Deny: uint64(api.PermUseSoundboard),
			}); err != nil {
				t.Fatalf("PutOverwrite: %v", err)
			}
			wantSoundCode(t, "a play in A's call", f.upload(f.callA, 3), server.CodeForbidden)
			wantSoundOK(t, "a play in B's call", f.upload(f.callB, 3))
			// And the other way round: @everyone without the bit, an overwrite allowing it in B only.
			g := newSoundFixture(t, repo, soundEveryone&^api.PermUseSoundboard)
			if err := repo.PutOverwrite(ctx, store.OverwriteRow{
				ChannelID: g.chB.ID, TargetKind: 1, TargetID: g.user, Allow: uint64(api.PermUseSoundboard),
			}); err != nil {
				t.Fatalf("PutOverwrite: %v", err)
			}
			wantSoundCode(t, "a play without the bit in A", g.upload(g.callA, 3), server.CodeForbidden)
			wantSoundOK(t, "a play allowed in B", g.upload(g.callB, 3))
		})
	}
}

func TestPlayRefusedMuted(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.mute(true, false)
			wantSoundCode(t, "a play while server muted", f.upload(f.callA, 3), server.CodeForbidden)
			f.mute(false, false)
			wantSoundOK(t, "a play once unmuted", f.upload(f.callA, 3))
		})
	}
}

func TestPlayRefusedDeafened(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.mute(false, true)
			wantSoundCode(t, "a play while server deafened", f.upload(f.callA, 3), server.CodeForbidden)
		})
	}
}

func TestPlayRefusedTimedOut(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.timeout()
			wantSoundCode(t, "a play while timed out", f.upload(f.callA, 3), server.CodeForbidden)
		})
	}
}

// moderationFails is a repository whose voice moderation read fails.
type moderationFails struct{ store.Repository }

func (moderationFails) GetVoiceModeration(context.Context, id.ID, id.ID) (store.VoiceModerationRow, error) {
	return store.VoiceModerationRow{}, errors.New("disk on fire")
}

func TestPlayModerationReadErrorFailsClosed(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			err := f.uploadAs(moderationFails{repo}, f.user, f.callA, 3, true)
			wantSoundCode(t, "a play whose moderation read failed", err, server.CodeForbidden)
			// The refused play left no mark: the next one is accepted at once.
			wantSoundOK(t, "the next play", f.upload(f.callA, 3))
		})
	}
}

func TestPlayRefusedFromBot(t *testing.T) {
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
			for _, c := range []struct {
				g     store.GroupRow
				class uint8
			}{{f.callA, 3}, {f.callA, 4}, {f.assets, 5}} {
				wantSoundCode(t, "the policy, a Bot", f.uploadAs(repo, bot, c.g, c.class, true), server.CodeForbidden)
			}
			// The gate itself refuses a Bot too, whatever the policy's own Bot rules.
			if _, err := f.calls.CheckPlay(ctx, repo, f.callA, bot); err == nil {
				t.Fatal("the gate let a Bot play")
			}
			if err := f.calls.CheckStop(ctx, repo, f.callA, bot); err == nil {
				t.Fatal("the gate let a Bot stop")
			}
			if err := f.calls.CheckAsset(ctx, repo, f.assets, bot); err == nil {
				t.Fatal("the gate let a Bot send an asset message")
			}
		})
	}
}

func TestPlayRefusedInDMCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			for _, class := range []uint8{3, 4} {
				wantSoundCode(t, "a sound in a DM call", f.upload(f.dmCalls[0], class), server.CodeForbidden)
			}
		})
	}
}

func TestPlayRefusedInGroupDMCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			for _, class := range []uint8{3, 4} {
				wantSoundCode(t, "a sound in a group DM call", f.upload(f.dmCalls[1], class), server.CodeForbidden)
			}
		})
	}
}

// TestPlayCooldown3s: a play at t, then 429 at t+1000 with retry_after_ms 2000 (from the other device
// too: the mark is the user's), then 200 at t+3000. A refused play does not move the mark. The times
// are fake-clock milliseconds.
func TestPlayCooldown3s(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "a play at t", f.upload(f.callA, 3))
			f.advance(1000)
			wantRetryAfter(t, "a play at t+1000", f.upload(f.callA, 3), 2000)
			// Another device of the same user: the policy is per user, the session's device does not
			// enter it, so the answer is the same.
			wantRetryAfter(t, "the other device at t+1000", f.uploadAs(repo, f.user, f.callA, 3, true), 2000)
			// The other call has its own mark.
			wantSoundOK(t, "a play in B's call at t+1000", f.upload(f.callB, 3))
			f.advance(500)
			wantRetryAfter(t, "a play at t+1500 (the refusals moved nothing)", f.upload(f.callA, 3), 1500)
			f.advance(1499)
			wantRetryAfter(t, "a play at t+2999", f.upload(f.callA, 3), 1)
			f.advance(1)
			wantSoundOK(t, "a play at t+3000", f.upload(f.callA, 3))
			f.advance(2999)
			wantRetryAfter(t, "a play 2999 ms after the last", f.upload(f.callA, 3), 1)
		})
	}
}

// TestPlayMarkUndoneWhenTheStoreFails (R12): a play whose upload transaction does not commit leaves
// the mark where it was, so the next play is not 429; a later play is measured from the last stored one.
func TestPlayMarkUndoneWhenTheStoreFails(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "a play the store loses", f.uploadAs(repo, f.user, f.callA, 3, false))
			wantSoundOK(t, "the next play at once", f.upload(f.callA, 3))
			f.advance(3000)
			wantSoundOK(t, "a stored play's successor the store loses", f.uploadAs(repo, f.user, f.callA, 3, false))
			f.advance(1000)
			// The lost play put back the stored play's mark, 4000 ms ago: accepted.
			wantSoundOK(t, "a play 4000 ms after the last stored one", f.upload(f.callA, 3))
			f.advance(1000)
			wantRetryAfter(t, "a play 1000 ms after that", f.upload(f.callA, 3), 2000)
			// A check outside an upload stores nothing and keeps no mark.
			f.advance(2000)
			if err := f.policy().Check(context.Background(), f.callA, f.user, 3, f.clk.Now().Unix()); err != nil {
				t.Fatalf("a check outside an upload: %v", err)
			}
			wantSoundOK(t, "a play right after a bare check", f.upload(f.callA, 3))
		})
	}
}

// TestPlayMarksGoWithTheCall: an ended call's play marks are dropped with it.
func TestPlayMarksGoWithTheCall(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "a play", f.upload(f.callA, 3))
			if got := api.SoundPlayMarks(f.calls); got != 1 {
				t.Fatalf("play marks after one play: %d, want 1", got)
			}
			call, err := repo.GetVoiceSession(context.Background(), *f.callA.CallID)
			if err != nil {
				t.Fatal(err)
			}
			if ended, err := api.EndCallRow(f.calls, context.Background(), call); err != nil || !ended {
				t.Fatalf("ending the call: %v %v", ended, err)
			}
			if got := api.SoundPlayMarks(f.calls); got != 0 {
				t.Fatalf("play marks after the call ended: %d, want 0", got)
			}
			// And a play into the ended call's group is refused.
			wantSoundCode(t, "a play into an ended call", f.upload(f.callA, 3), server.CodeForbidden)
		})
	}
}

// TestStopFreeOfCooldownAndModeration: a stop right after a play is accepted, even while muted or timed
// out; the 11th stop in 10 s is 429.
func TestStopFreeOfCooldownAndModeration(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "a play", f.upload(f.callA, 3))
			wantSoundOK(t, "a stop right after", f.upload(f.callA, 4))
			f.mute(true, true)
			f.timeout()
			wantSoundCode(t, "a play while muted and timed out", f.upload(f.callA, 3), server.CodeForbidden)
			for i := 2; i <= 10; i++ {
				f.advance(100)
				wantSoundOK(t, "a stop while muted and timed out", f.upload(f.callA, 4))
			}
			// Ten stops in 900 ms: the 11th waits for a token, 1000 ms per token, 100 ms of which
			// refilled since the last stop.
			wantRetryAfter(t, "the 11th stop in 10 s", f.upload(f.callA, 4), 100)
			f.advance(100)
			wantSoundOK(t, "a stop once a token is back", f.upload(f.callA, 4))
		})
	}
}

func TestAssetClassOnlyInAssetsGroup(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			wantSoundOK(t, "class 5 into the assets group", f.upload(f.assets, 5))
			for _, g := range []store.GroupRow{f.group, f.callA, f.dmCalls[0]} {
				wantSoundCode(t, "class 5 elsewhere", f.upload(g, 5), server.CodeForbidden)
			}
			// The gate checks the kind on its own too.
			if err := f.calls.CheckAsset(context.Background(), repo, f.callA, f.user); err == nil {
				t.Fatal("the gate took an asset message into a call group")
			}
		})
	}
}

func TestAssetClassRefusedTimedOut(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.timeout()
			wantSoundCode(t, "class 5 while timed out", f.upload(f.assets, 5), server.CodeForbidden)
		})
	}
}

func TestAssetClassLimit60PerMinute(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			for i := 0; i < 60; i++ {
				wantSoundOK(t, "an asset message within the minute", f.upload(f.assets, 5))
			}
			wantRetryAfter(t, "the 61st in the minute", f.upload(f.assets, 5), 1000)
			f.advance(1000)
			wantSoundOK(t, "one a second later", f.upload(f.assets, 5))
			wantRetryAfter(t, "and none more", f.upload(f.assets, 5), 1000)
		})
	}
}

// TestRefusedUploadStoresNothing: the policy's refusals of every sound class leave no play mark, and
// no stop or asset token is all a refusal spends. (The delivery service's own half, no row and no
// frame, is internal/ds TestRefusedUploadStoresNothing.)
func TestRefusedUploadStoresNothing(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			f.mute(true, false)
			wantSoundCode(t, "a muted play", f.upload(f.callA, 3), server.CodeForbidden)
			if got := api.SoundPlayMarks(f.calls); got != 0 {
				t.Fatalf("a refused play left %d marks", got)
			}
		})
	}
}

// TestSoundGateLogsNoIds: the gate logs no id at any level, whatever it decides.
func TestSoundGateLogsNoIds(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			f := newSoundFixture(t, repo, soundEveryone)
			_ = f.upload(f.callA, 3)
			_ = f.upload(f.callA, 3)
			_ = f.upload(f.callA, 4)
			_ = f.upload(f.assets, 5)
			_ = f.upload(f.dmCalls[0], 3)
			_ = f.uploadAs(moderationFails{repo}, f.user, f.callB, 3, true)
			f.timeout()
			_ = f.upload(f.assets, 5)
			call, err := repo.GetVoiceSession(context.Background(), *f.callA.CallID)
			if err != nil {
				t.Fatal(err)
			}
			_, _ = api.EndCallRow(f.calls, context.Background(), call)
			out := f.logs.String()
			for _, v := range append(f.allIDs, *f.callA.CallID, *f.callB.CallID) {
				if strings.Contains(out, v.String()) {
					t.Fatalf("the sound gate logged an id: %s", out)
				}
			}
		})
	}
}
