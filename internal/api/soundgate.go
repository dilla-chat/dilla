package api

import (
	"context"
	"sync"

	botaccess "github.com/dilla-chat/dilla/internal/bot/access"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// SoundGate is the host's rule for the wire-8 upload classes (protocol/02 § Upload class; soundboard
// spec § 5): a sound play (class 3), a sound stop (class 4) and an asset message (class 5); and wire
// 10's call-state message (class 6). The post
// policy calls it under the group's lock, after the current-leaf check, with the upload's transaction
// as repo. It reads no content. *Calls implements it, since the play's cooldown mark lives beside the
// calls, in memory.
type SoundGate interface {
	// CheckPlay decides a class-3 upload by user into the call group g. On success it has reserved
	// the user's cooldown mark in the call and returns undo, which puts the previous mark back; the
	// upload path calls it when the upload does not commit (ruling R12).
	CheckPlay(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) (undo func(), err error)
	// CheckStop decides a class-4 upload by user into the call group g.
	CheckStop(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error
	// CheckAsset decides a class-5 upload by user into the assets group g.
	CheckAsset(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error
	// CheckCallState decides a class-6 upload (wire 10, a call-state message) by device of user into
	// the call group g.
	CheckCallState(ctx context.Context, repo store.Repository, g store.GroupRow, user, device id.ID) error
}

var _ SoundGate = (*Calls)(nil)

var _ ds.CallStatePolicy = PostPolicy{}

// The wire-8 timings (spec § 5, global constraints), in milliseconds.
const (
	// soundPlayCooldownMs is the DS cooldown between a user's accepted plays in one call.
	soundPlayCooldownMs int64 = 3000
	// soundStopBurst stops per soundStopWindowMs per user.
	soundStopBurst    = 10
	soundStopWindowMs = 10_000
	// soundAssetBurst asset messages per soundAssetWindowMs per user.
	soundAssetBurst    = 60
	soundAssetWindowMs = 60_000
	// callStateBurst call-state messages per callStateWindowMs per device (wire 10).
	callStateBurst    = 4
	callStateWindowMs = 10_000
	// soundBucketSweepAt is the bucket count past which full buckets are dropped.
	soundBucketSweepAt = 4096
)

// soundBucket is one user's token bucket, in milliseconds of refill: a full bucket holds the window,
// a take costs window / burst, and every millisecond refills one, so the arithmetic is exact.
type soundBucket struct {
	level int64
	atMs  int64
}

// soundBuckets is a per-user token bucket set: burst takes per windowMs, refilled continuously.
type soundBuckets struct {
	capacity int64
	cost     int64
	m        map[id.ID]soundBucket
}

func newSoundBuckets(burst int, windowMs int64) soundBuckets {
	return soundBuckets{capacity: windowMs, cost: windowMs / int64(burst), m: map[id.ID]soundBucket{}}
}

func (b *soundBuckets) refill(cur soundBucket, nowMs int64) soundBucket {
	if nowMs > cur.atMs {
		cur.level = min(b.capacity, cur.level+(nowMs-cur.atMs))
	}
	cur.atMs = max(cur.atMs, nowMs)
	return cur
}

// take spends one of user's tokens at nowMs, or reports the milliseconds until one is back.
func (b *soundBuckets) take(user id.ID, nowMs int64) (ok bool, retryMs uint64) {
	cur, seen := b.m[user]
	if !seen {
		cur = soundBucket{level: b.capacity, atMs: nowMs}
	}
	cur = b.refill(cur, nowMs)
	if cur.level < b.cost {
		b.m[user] = cur
		return false, uint64(b.cost - cur.level) //nolint:gosec // G115: positive, below cost
	}
	cur.level -= b.cost
	b.m[user] = cur
	if len(b.m) > soundBucketSweepAt {
		for u, v := range b.m {
			if b.refill(v, nowMs).level >= b.capacity {
				delete(b.m, u)
			}
		}
	}
	return true, 0
}

// soundState is the sound gate's memory, under Calls.soundMu.
type soundState struct {
	// lastPlay is each user's last accepted play per call, in unix milliseconds, keyed by call id and
	// user id.
	lastPlay map[[2]id.ID]int64
	stops    soundBuckets
	assets   soundBuckets
	// states is each device's call-state bucket, keyed by device id.
	states soundBuckets
}

func (h *Calls) soundLocked() *soundState {
	if h.sound == nil {
		h.sound = &soundState{
			lastPlay: map[[2]id.ID]int64{},
			stops:    newSoundBuckets(soundStopBurst, soundStopWindowMs),
			assets:   newSoundBuckets(soundAssetBurst, soundAssetWindowMs),
			states:   newSoundBuckets(callStateBurst, callStateWindowMs),
		}
	}
	return h.sound
}

// soundForbidden is every refusal of the sound gate: 403 E_FORBIDDEN, naming no id.
func soundForbidden() error { return server.Errorf(server.CodeForbidden, "missing permission") }

// soundNotBot refuses a Bot user; a failed read refuses too.
func soundNotBot(ctx context.Context, repo store.Repository, user id.ID) error {
	bot, err := botaccess.IsBotUser(ctx, repo, user)
	if err != nil || bot {
		return soundForbidden()
	}
	return nil
}

// soundNotTimedOut refuses a user under a timeout in the community, for every class a timeout stops (3,
// 5 and 6); a failed read refuses too. Neither says which it was.
func soundNotTimedOut(ctx context.Context, repo store.Repository, community, user id.ID, nowMs int64) error {
	if err := requireNotTimedOut(ctx, repo, community, user, nowMs/1000); err != nil {
		return soundForbidden()
	}
	return nil
}

// soundCallChannel is the community voice channel of the call group g: a group that is not a call
// group, a call that cannot be read, and the call of a DM or group DM are all refused.
func soundCallChannel(ctx context.Context, repo store.Repository, g store.GroupRow) (id.ID, store.ChannelRow, error) {
	if g.Kind != GroupCall || g.CommunityID == nil {
		return id.ID{}, store.ChannelRow{}, soundForbidden()
	}
	callID := callIDOfGroup(g)
	call, err := repo.GetVoiceSession(ctx, callID)
	if err != nil || call.Ended != nil {
		return id.ID{}, store.ChannelRow{}, soundForbidden()
	}
	ch, err := repo.GetChannel(ctx, call.ChannelID)
	if err != nil || ch.CommunityID == nil || *ch.CommunityID != *g.CommunityID {
		return id.ID{}, store.ChannelRow{}, soundForbidden()
	}
	return callID, ch, nil
}

// CheckPlay is class 3, in this order (spec § 5): not a Bot; the call of a community voice channel;
// use_soundboard in that channel, overwrites applied; not server muted nor deafened; not under a
// timeout; then the 3 s cooldown per call and user, from any of their devices. Any failure before
// the cooldown is 403, and a failed read fails closed. The clock is Calls.clk in milliseconds
// (pre-flight F9), never the policy's unix seconds.
func (h *Calls) CheckPlay(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) (func(), error) {
	if err := soundNotBot(ctx, repo, user); err != nil {
		return nil, err
	}
	callID, ch, err := soundCallChannel(ctx, repo, g)
	if err != nil {
		return nil, err
	}
	bits, err := NewResolver(repo).Resolve(ctx, user, ch)
	if err != nil || !bits.Has(PermUseSoundboard) {
		return nil, soundForbidden()
	}
	muted, deafened, err := voiceModerationIn(ctx, repo, ch, user)
	if err != nil || muted || deafened {
		return nil, soundForbidden()
	}
	nowMs := h.clk.Now().UnixMilli()
	if err := soundNotTimedOut(ctx, repo, *ch.CommunityID, user, nowMs); err != nil {
		return nil, err
	}
	key := [2]id.ID{callID, user}
	h.soundMu.Lock()
	defer h.soundMu.Unlock()
	s := h.soundLocked()
	prev, had := s.lastPlay[key]
	if had && nowMs-prev < soundPlayCooldownMs {
		return nil, server.RateLimited(uint64(soundPlayCooldownMs - (nowMs - prev))) //nolint:gosec // G115: positive, below 3000
	}
	s.lastPlay[key] = nowMs
	undo := func() {
		h.soundMu.Lock()
		defer h.soundMu.Unlock()
		st := h.soundLocked()
		// Only this play's own mark is put back: a later accepted play has moved it on since.
		if cur, ok := st.lastPlay[key]; !ok || cur != nowMs {
			return
		}
		if had {
			st.lastPlay[key] = prev
		} else {
			delete(st.lastPlay, key)
		}
	}
	return undo, nil
}

// CheckStop is class 4: not a Bot, in the call of a community voice channel, and the user's stop
// bucket (10 per 10 s). A stop is free of the cooldown and of the mute, deafen and timeout rules:
// stopping is always allowed.
func (h *Calls) CheckStop(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error {
	if err := soundNotBot(ctx, repo, user); err != nil {
		return err
	}
	if _, _, err := soundCallChannel(ctx, repo, g); err != nil {
		return err
	}
	nowMs := h.clk.Now().UnixMilli()
	h.soundMu.Lock()
	defer h.soundMu.Unlock()
	if ok, retry := h.soundLocked().stops.take(user, nowMs); !ok {
		return server.RateLimited(retry)
	}
	return nil
}

// CheckAsset is class 5: the group is a community's assets group; not a Bot; not under a timeout;
// and the user's asset bucket (60 a minute). Manage sounds is enforced on the reference routes, and
// receivers bind every record to a reference, so the class needs no permission of its own.
func (h *Calls) CheckAsset(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error {
	if g.Kind != GroupAssets || g.CommunityID == nil {
		return soundForbidden()
	}
	if err := soundNotBot(ctx, repo, user); err != nil {
		return err
	}
	nowMs := h.clk.Now().UnixMilli()
	if err := soundNotTimedOut(ctx, repo, *g.CommunityID, user, nowMs); err != nil {
		return err
	}
	h.soundMu.Lock()
	defer h.soundMu.Unlock()
	if ok, retry := h.soundLocked().assets.take(user, nowMs); !ok {
		return server.RateLimited(retry)
	}
	return nil
}

// CheckCallState is class 6 (wire 10): the group is the call group of a live call, a community voice
// channel's, a DM's or a group DM's alike; the uploader is not a Bot and, in a community's call, not
// under a timeout; and the device's bucket (4 per 10 s), which a refusal leaves as it was. It reads no
// content: whether the sender owns the stream it describes is the receivers' rule. So it cannot tell a
// line of the call's chat, which a timeout must stop, from a share's quality or a watched set, and stops
// them all. Mute and deafen do not apply: no call state is sound.
func (h *Calls) CheckCallState(ctx context.Context, repo store.Repository, g store.GroupRow, user, device id.ID) error {
	if g.Kind != GroupCall {
		return soundForbidden()
	}
	if err := soundNotBot(ctx, repo, user); err != nil {
		return err
	}
	call, err := repo.GetVoiceSession(ctx, callIDOfGroup(g))
	if err != nil || call.Ended != nil {
		return soundForbidden()
	}
	nowMs := h.clk.Now().UnixMilli()
	// The group's community is its channel's: the registration holds the one to the other.
	if g.CommunityID != nil {
		if err := soundNotTimedOut(ctx, repo, *g.CommunityID, user, nowMs); err != nil {
			return err
		}
	}
	h.soundMu.Lock()
	defer h.soundMu.Unlock()
	if ok, retry := h.soundLocked().states.take(device, nowMs); !ok {
		return server.RateLimited(retry)
	}
	return nil
}

// forgetPlays drops an ended call's play marks.
func (h *Calls) forgetPlays(call id.ID) {
	h.soundMu.Lock()
	defer h.soundMu.Unlock()
	if h.sound == nil {
		return
	}
	for k := range h.sound.lastPlay {
		if k[0] == call {
			delete(h.sound.lastPlay, k)
		}
	}
}

// LateSoundGate is a SoundGate whose target is set after the post policy is built: dillad builds the
// delivery service, and with it the post policy, before the call routes. Until Set it refuses every
// class 3 to 5 upload, fail closed.
type LateSoundGate struct {
	mu sync.RWMutex
	g  SoundGate
}

// Set points the gate at g.
func (l *LateSoundGate) Set(g SoundGate) {
	l.mu.Lock()
	l.g = g
	l.mu.Unlock()
}

func (l *LateSoundGate) target() SoundGate {
	l.mu.RLock()
	defer l.mu.RUnlock()
	return l.g
}

func (l *LateSoundGate) CheckPlay(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) (func(), error) {
	t := l.target()
	if t == nil {
		return nil, soundForbidden()
	}
	return t.CheckPlay(ctx, repo, g, user)
}

func (l *LateSoundGate) CheckStop(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error {
	t := l.target()
	if t == nil {
		return soundForbidden()
	}
	return t.CheckStop(ctx, repo, g, user)
}

func (l *LateSoundGate) CheckCallState(ctx context.Context, repo store.Repository, g store.GroupRow, user, device id.ID) error {
	t := l.target()
	if t == nil {
		return soundForbidden()
	}
	return t.CheckCallState(ctx, repo, g, user, device)
}

func (l *LateSoundGate) CheckAsset(ctx context.Context, repo store.Repository, g store.GroupRow, user id.ID) error {
	t := l.target()
	if t == nil {
		return soundForbidden()
	}
	return t.CheckAsset(ctx, repo, g, user)
}
