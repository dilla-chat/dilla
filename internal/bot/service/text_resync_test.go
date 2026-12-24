package service

// Task 11 (winter follow-ups): a Bot channel group pruned past the Bot's cursor (410 E_PRUNED) resyncs the Bot's own
// leaf through the DS resync; a refused resync forgets the group so the channel is reported for a re-add.

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// resyncNative is the helper's side of a resync: staged external-join intents, their resolution and the group row.
type resyncNative struct {
	*membershipFakeNative
	calls       *[]string
	intents     map[id.ID]*native.GroupIntentResult
	joinOps     []id.ID
	joinKinds   []uint64
	discarded   []id.ID
	joinedSeq   []uint64
	joinedEpoch uint64 // the local epoch after GroupJoined; 0 keeps the epoch (a resync that did not help)
	externalErr error
}

func (n *resyncNative) setGroup(state, epoch uint64) {
	for i := range n.groups {
		n.groups[i].State = state
		if epoch != 0 {
			n.groups[i].Epoch = epoch
		}
	}
	n.inspected.State = state
	if epoch != 0 {
		n.inspected.Epoch = epoch
	}
}

func (n *resyncNative) ExternalJoin(_ context.Context, op, group, _ id.ID, kind, _ uint64, info, tree []byte) (native.GroupExternalJoinResult, error) {
	*n.calls = append(*n.calls, "ExternalJoin")
	if len(info) == 0 || len(tree) == 0 {
		return native.GroupExternalJoinResult{}, errors.New("empty snapshot")
	}
	if n.externalErr != nil {
		return native.GroupExternalJoinResult{}, n.externalErr
	}
	n.joinOps, n.joinKinds = append(n.joinOps, op), append(n.joinKinds, kind)
	res := native.GroupExternalJoinResult{Commit: []byte{0xC0, op[0], op[1]}, GroupInfo: []byte{0x61, op[0], op[1]}}
	body, _ := cborx.Marshal([]any{res.Commit, res.GroupInfo})
	n.intents[op] = &native.GroupIntentResult{Kind: 5, Group: group, State: 0, Result: body}
	n.setGroup(1, 0)
	return res, nil
}
func (n *resyncNative) GroupJoined(_ context.Context, op, _ id.ID, seq uint64) error {
	*n.calls = append(*n.calls, "GroupJoined")
	in := n.intents[op]
	if in == nil || in.State != 0 {
		return errors.New("no staged intent")
	}
	in.State = 1
	n.joinedSeq = append(n.joinedSeq, seq)
	n.setGroup(2, n.joinedEpoch)
	return nil
}
func (n *resyncNative) DiscardGroup(_ context.Context, op, _ id.ID) error {
	*n.calls = append(*n.calls, "DiscardGroup")
	in := n.intents[op]
	if in == nil || in.State != 0 {
		return errors.New("no staged intent")
	}
	in.State = 2
	n.discarded = append(n.discarded, op)
	n.setGroup(3, 0)
	return nil
}
func (n *resyncNative) GroupIntentResult(_ context.Context, op id.ID) (*native.GroupIntentResult, error) {
	*n.calls = append(*n.calls, "GroupIntentResult")
	if in := n.intents[op]; in != nil {
		c := *in
		return &c, nil
	}
	return nil, nil
}
func (n *resyncNative) GroupForget(ctx context.Context, group id.ID) error {
	*n.calls = append(*n.calls, "GroupForget")
	n.inspected.State = 4
	return n.membershipFakeNative.GroupForget(ctx, group)
}

// resyncSession is the server's side: the group's info and tree, the catch-up reads (pruned) and the resync route.
type resyncSession struct {
	*membershipFakeSession
	calls      *[]string
	info       client.GroupInfo
	pageErr    error
	resyncErrs []error // answers to the next resync posts, in order; nil accepts
	lostReply  bool    // the next accepted post loses its reply
	posted     [][]byte
	seq        uint64
}

func (s *resyncSession) GroupInfo(context.Context, id.ID) (client.GroupInfo, error) {
	*s.calls = append(*s.calls, "GroupInfo")
	return s.info, nil
}
func (s *resyncSession) GroupTree(context.Context, id.ID) (client.GroupTree, error) {
	*s.calls = append(*s.calls, "GroupTree")
	return client.GroupTree{Epoch: s.info.Epoch, Tree: []byte{0x74}, TreeHash: s.info.TreeHash}, nil
}
func (s *resyncSession) GroupPage(context.Context, id.ID, string, uint64, uint64) (client.Page, error) {
	*s.calls = append(*s.calls, "GroupPage")
	if s.pageErr != nil {
		return client.Page{}, s.pageErr
	}
	return client.Page{Next: 1}, nil
}
func (s *resyncSession) Resync(_ context.Context, _ id.ID, commit, info []byte) (client.SequenceResult, error) {
	*s.calls = append(*s.calls, "Resync")
	s.posted = append(s.posted, append([]byte(nil), commit...))
	if len(s.resyncErrs) > 0 {
		err := s.resyncErrs[0]
		s.resyncErrs = s.resyncErrs[1:]
		if err != nil {
			return client.SequenceResult{}, err
		}
	}
	// Accepted: the staged GroupInfo is now the group's current one.
	s.seq = s.info.NextSequence
	s.info = client.GroupInfo{Epoch: s.info.Epoch + 1, Info: append([]byte(nil), info...), TreeHash: s.info.TreeHash, NextSequence: s.seq + 1}
	if s.lostReply {
		s.lostReply = false
		return client.SequenceResult{}, &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}
	}
	return client.SequenceResult{Sequence: s.seq, Epoch: s.info.Epoch}, nil
}

func (s *resyncSession) count(call string) int {
	n := 0
	for _, c := range *s.calls {
		if c == call {
			n++
		}
	}
	return n
}

type resyncFixture struct {
	r        *MembershipReconciler
	n        *resyncNative
	s        *resyncSession
	channels *botChannelSet
	logs     *recordedLogs
	channel  id.ID
	group    id.ID
	clock    time.Time
}

// newResyncFixture: a Bot channel whose text group the Bot holds at local epoch 5, and whose catch-up is pruned.
func newResyncFixture(t *testing.T) *resyncFixture {
	t.Helper()
	_, fake, fakeSession, community, channel, group := membershipFixture(t)
	calls := &[]string{}
	held := native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 3, Epoch: 5}
	fake.groups, fake.inspected = []native.GroupInfo{held}, held
	n := &resyncNative{membershipFakeNative: fake, calls: calls, intents: map[id.ID]*native.GroupIntentResult{}, joinedEpoch: 9}
	s := &resyncSession{membershipFakeSession: fakeSession, calls: calls,
		info:    client.GroupInfo{Epoch: 8, Info: []byte{0x49}, TreeHash: bytes.Repeat([]byte{7}, 32), NextSequence: 40},
		pageErr: &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}}
	f := &resyncFixture{n: n, s: s, channels: &botChannelSet{}, logs: &recordedLogs{}, channel: channel, group: group,
		clock: time.Unix(1_800_000_000, 0)}
	f.channels.set(channel, true)
	f.restart(t)
	return f
}

// restart builds a fresh reconciler over the same helper state, as a Bot restart does.
func (f *resyncFixture) restart(t *testing.T) {
	t.Helper()
	r, err := newMembershipReconciler(f.n, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8})
	if err != nil {
		t.Fatal(err)
	}
	r.UseBotChannels(f.channels, slog.New(f.logs))
	r.now = func() time.Time { return f.clock }
	f.r = r
}

func (f *resyncFixture) pass(t *testing.T) (MembershipResult, error) {
	t.Helper()
	return f.r.reconcileOnce(context.Background(), f.s)
}

func (f *resyncFixture) markers() int {
	n := 0
	for k, v := range f.n.other {
		if strings.HasPrefix(k, "dilla.bot.membership.resync.") && !v.Tombstone {
			n++
		}
	}
	return n
}

// requireNoIDs: the resync's log lines carry a fixed code only.
func (f *resyncFixture) requireNoIDs(t *testing.T) {
	t.Helper()
	for _, msg := range []string{"bot text group resynced after prune", "bot text group resync refused"} {
		for _, rec := range f.logs.with(msg) {
			for k, v := range rec {
				if k == "msg" {
					continue
				}
				if k != "code" {
					t.Fatalf("%q logs %q", msg, k)
				}
				if str, _ := v.(string); strings.Contains(str, f.group.String()) || strings.Contains(str, f.channel.String()) {
					t.Fatalf("%q logs an id: %v", msg, v)
				}
			}
		}
	}
}

func subsequence(calls []string, want ...string) bool {
	i := 0
	for _, c := range calls {
		if i < len(want) && c == want[i] {
			i++
		}
	}
	return i == len(want)
}

func TestAPrunedBotChannelGroupResyncsItsOwnLeaf(t *testing.T) {
	f := newResyncFixture(t)
	res, err := f.pass(t)
	if err != nil {
		t.Fatalf("pass: %v", err)
	}
	if !subsequence(*f.s.calls, "GroupPage", "GroupInfo", "GroupTree", "ExternalJoin", "Resync", "GroupJoined") {
		t.Fatalf("calls %v, want info, tree, ExternalJoin, Resync, GroupJoined in order", *f.s.calls)
	}
	if len(f.n.joinKinds) != 1 || f.n.joinKinds[0] != 0 || f.s.count("Resync") != 1 {
		t.Fatalf("external joins %v, resyncs %d; want one text-kind (0) join and one post", f.n.joinKinds, f.s.count("Resync"))
	}
	if want := textResyncOperation(f.r.binding.Installation, f.group, 5, 0); f.n.joinOps[0] != want {
		t.Fatal("the operation id is not the episode's deterministic id")
	}
	if len(f.n.joinedSeq) != 1 || f.n.joinedSeq[0] != 40 {
		t.Fatalf("joined at %v, want the accepted sequence 40", f.n.joinedSeq)
	}
	if f.markers() != 1 || !res.More || len(f.n.forgotten) != 0 {
		t.Fatalf("markers %d, result %+v, forgotten %v; want one marker, More, nothing forgotten", f.markers(), res, f.n.forgotten)
	}
	if len(f.logs.with("bot text group resynced after prune")) != 1 {
		t.Fatal("the resync is not logged")
	}
	f.requireNoIDs(t)
	// The next pass does not report the resynced group for a re-add (its catch-up pages are not modelled here).
	f.s.pageErr = nil
	_, _ = f.pass(t)
	if _, reAdd := f.channels.reported(); reAdd[f.channel] {
		t.Fatal("a resynced group is reported for a re-add")
	}
}

func TestAPrunedGroupResyncsOncePerEpisode(t *testing.T) {
	f := newResyncFixture(t)
	f.n.joinedEpoch = 0 // the resync lands, but the local epoch stays: the Bot is pruned again at the same epoch
	if _, err := f.pass(t); err != nil {
		t.Fatalf("first pass: %v", err)
	}
	if f.s.count("Resync") != 1 {
		t.Fatalf("first pass posted %d resyncs, want 1", f.s.count("Resync"))
	}
	f.clock = f.clock.Add(2 * time.Hour) // past the back-off: only the episode stops a second try
	if _, err := f.pass(t); err != nil {
		t.Fatalf("second pass: %v", err)
	}
	if f.s.count("Resync") != 1 || len(f.n.joinOps) != 1 {
		t.Fatalf("resyncs %d, joins %d after a second E_PRUNED at the same epoch; want no new try", f.s.count("Resync"), len(f.n.joinOps))
	}
	if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
		t.Fatalf("forgotten %v, want the group forgotten (fallback to a re-add)", f.n.forgotten)
	}
	if got := f.logs.with("bot text group resync refused"); len(got) != 1 || got[0]["code"] != "episode_spent" {
		t.Fatalf("refusal logged %v", got)
	}
	f.requireNoIDs(t)
}

func TestARefusedResyncForgetsTheGroupAndReportsReAdd(t *testing.T) {
	for _, refusal := range []*client.APIError{
		{Status: 409, Code: "E_REMOVE_PENDING", Outcome: client.OutcomeDefinitive},
		{Status: 404, Code: "E_NOT_FOUND", Outcome: client.OutcomeDefinitive}, // S1: leafless, or no longer a Bot channel
		{Status: 422, Code: "E_COMMIT_INVALID", Rule: "scope", Outcome: client.OutcomeDefinitive},
	} {
		t.Run(refusal.Code, func(t *testing.T) {
			f := newResyncFixture(t)
			f.s.resyncErrs = []error{refusal}
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if len(f.n.discarded) != 1 || f.n.discarded[0] != f.n.joinOps[0] {
				t.Fatalf("discarded %v, want the staged upload discarded", f.n.discarded)
			}
			if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group || !subsequence(*f.s.calls, "Resync", "DiscardGroup", "GroupForget") {
				t.Fatalf("forgotten %v, calls %v; want discard then forget", f.n.forgotten, *f.s.calls)
			}
			if got := f.logs.with("bot text group resync refused"); len(got) != 1 || got[0]["code"] != refusal.Code {
				t.Fatalf("refusal logged %v", got)
			}
			f.requireNoIDs(t)
			if _, err := f.pass(t); err != nil {
				t.Fatalf("next pass: %v", err)
			}
			if _, reAdd := f.channels.reported(); !reAdd[f.channel] {
				t.Fatal("the next pass does not report the channel for a re-add")
			}
			if f.s.count("Resync") != 1 {
				t.Fatalf("resyncs %d, want no retry after a refusal", f.s.count("Resync"))
			}
		})
	}
}

// The unmark is seen on the same pass: the group is forgotten, not resynced. A mark that is removed between the pass's
// snapshot and the staging stops the resync too.
func TestAPrunedNonBotChannelGroupIsForgottenNotResynced(t *testing.T) {
	t.Run("unmarked on the pass", func(t *testing.T) {
		f := newResyncFixture(t)
		f.channels.set(f.channel, false)
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if f.s.count("Resync") != 0 || len(f.n.joinOps) != 0 || f.markers() != 0 {
			t.Fatalf("resyncs %d, joins %d, markers %d; want none", f.s.count("Resync"), len(f.n.joinOps), f.markers())
		}
		if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
			t.Fatalf("forgotten %v, want the group", f.n.forgotten)
		}
	})
	t.Run("unmarked before the staging", func(t *testing.T) {
		f := newResyncFixture(t)
		unmarking := &unmarkAfter{botChannelSet: f.channels, channel: f.channel, after: 1}
		f.r.UseBotChannels(unmarking, slog.New(f.logs))
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if f.s.count("Resync") != 0 || len(f.n.joinOps) != 0 {
			t.Fatalf("resyncs %d, joins %d; want none once the channel is unmarked", f.s.count("Resync"), len(f.n.joinOps))
		}
	})
}

// unmarkAfter answers the channel as marked for the first `after` reads, then unmarked.
type unmarkAfter struct {
	*botChannelSet
	channel id.ID
	after   int
	reads   int
}

func (u *unmarkAfter) Marked() (map[id.ID]bool, bool) {
	u.reads++
	if u.reads > u.after {
		u.set(u.channel, false)
	}
	return u.botChannelSet.Marked()
}

func TestA404TextGroupIsStillForgottenNotResynced(t *testing.T) {
	f := newResyncFixture(t)
	gone := &client.APIError{Status: 404, Code: "E_NOT_FOUND", Outcome: client.OutcomeDefinitive}
	f.s.pageErr = gone
	if _, err := f.pass(t); err != nil {
		t.Fatalf("pass: %v", err)
	}
	if f.s.count("Resync") != 0 || f.s.count("GroupTree") != 0 || len(f.n.joinOps) != 0 || f.markers() != 0 {
		t.Fatalf("resyncs %d, tree reads %d, joins %d, markers %d; want the 404 forget path only",
			f.s.count("Resync"), f.s.count("GroupTree"), len(f.n.joinOps), f.markers())
	}
	if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
		t.Fatalf("forgotten %v, want the removed group", f.n.forgotten)
	}
}

func TestAResyncLostReplyResumesTheSameIntent(t *testing.T) {
	f := newResyncFixture(t)
	// The post lands but its reply is lost, and the check right after cannot read the server.
	f.s.lostReply = true
	lost := &lostCheck{resyncSession: f.s}
	_, err := f.r.reconcileOnce(context.Background(), lost)
	if err == nil {
		t.Fatal("a lost reply with no proof is not reported")
	}
	if len(f.n.joinOps) != 1 || len(f.n.joinedSeq) != 0 || f.n.inspected.State != 1 {
		t.Fatalf("joins %d, joined %v, state %d; want one staged upload left JOINING", len(f.n.joinOps), f.n.joinedSeq, f.n.inspected.State)
	}
	if _, reAdd := f.channels.reported(); reAdd[f.channel] {
		t.Fatal("a resync in flight is reported for a re-add")
	}
	// Restart: the same operation id finds the staged upload; its GroupInfo is current, so the resync landed.
	f.restart(t)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass after the restart: %v", err)
	}
	if len(f.n.joinOps) != 1 || f.s.count("Resync") != 1 {
		t.Fatalf("joins %d, resyncs %d; want no new ExternalJoin and no second post", len(f.n.joinOps), f.s.count("Resync"))
	}
	if len(f.n.joinedSeq) != 1 || f.n.joinedSeq[0] != 40 || f.n.inspected.State != 2 {
		t.Fatalf("joined %v, state %d; want the staged intent resolved at sequence 40", f.n.joinedSeq, f.n.inspected.State)
	}
	if _, reAdd := f.channels.reported(); reAdd[f.channel] {
		t.Fatal("the resumed group is reported for a re-add")
	}
}

// lostCheck fails every GroupInfo read after the first resync post: the lost-reply check cannot prove the outcome.
type lostCheck struct{ *resyncSession }

func (l *lostCheck) GroupInfo(ctx context.Context, group id.ID) (client.GroupInfo, error) {
	if len(l.posted) > 0 {
		*l.calls = append(*l.calls, "GroupInfo")
		return client.GroupInfo{}, &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}
	}
	return l.resyncSession.GroupInfo(ctx, group)
}

func TestAResyncBacksOffWithinTheHour(t *testing.T) {
	f := newResyncFixture(t)
	busy := &client.APIError{Status: 503, Code: "E_BUSY", Outcome: client.OutcomeDefinitive}
	f.s.resyncErrs = []error{busy}
	_, err := f.pass(t)
	if !errors.Is(err, busy) || !IsSourceSyncFailure(err) {
		t.Fatalf("pass error %v, want the transient refusal reported as the group's sync failure", err)
	}
	if len(f.n.discarded) != 1 || len(f.n.forgotten) != 0 {
		t.Fatalf("discarded %v, forgotten %v; want the upload dropped and the group kept", f.n.discarded, f.n.forgotten)
	}
	if _, reAdd := f.channels.reported(); reAdd[f.channel] {
		t.Fatal("a group backing off is reported for a re-add")
	}
	f.clock = f.clock.Add(59 * time.Minute)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass inside the hour: %v", err)
	}
	if f.s.count("Resync") != 1 || len(f.n.joinOps) != 1 {
		t.Fatalf("resyncs %d, joins %d inside the hour; want no second try", f.s.count("Resync"), len(f.n.joinOps))
	}
	// After the hour the episode is not spent: a second try at the same epoch lands.
	f.clock = f.clock.Add(2 * time.Minute)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass after the hour: %v", err)
	}
	if f.s.count("Resync") != 2 || len(f.n.joinedSeq) != 1 || len(f.n.forgotten) != 0 {
		t.Fatalf("resyncs %d, joined %v, forgotten %v; want the second try to land", f.s.count("Resync"), f.n.joinedSeq, f.n.forgotten)
	}
	if f.n.joinOps[1] != textResyncOperation(f.r.binding.Installation, f.group, 5, 1) {
		t.Fatal("the second try does not use the episode's next operation id")
	}
}

// A member's commit between the read and the post (E_COMMIT_INVALID rule epoch) restages once on fresh state, in the
// same try; a second stale answer is transient, and the group is kept for the next try after the back-off.
func TestAStaleEpochResyncRestagesOnceInTheSameTry(t *testing.T) {
	stale := &client.APIError{Status: 422, Code: "E_COMMIT_INVALID", Rule: "epoch", Outcome: client.OutcomeDefinitive}
	t.Run("restaged", func(t *testing.T) {
		f := newResyncFixture(t)
		f.s.resyncErrs = []error{stale}
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if len(f.n.joinOps) != 2 || f.s.count("Resync") != 2 || len(f.n.joinedSeq) != 1 || len(f.n.forgotten) != 0 {
			t.Fatalf("joins %d, resyncs %d, joined %v, forgotten %v; want one restage that lands",
				len(f.n.joinOps), f.s.count("Resync"), f.n.joinedSeq, f.n.forgotten)
		}
	})
	t.Run("stale twice", func(t *testing.T) {
		f := newResyncFixture(t)
		f.s.resyncErrs = []error{stale, stale}
		if _, err := f.pass(t); !errors.Is(err, stale) {
			t.Fatalf("pass error %v, want the second stale answer reported", err)
		}
		if len(f.n.joinOps) != 2 || len(f.n.forgotten) != 0 || f.n.inspected.State != 3 {
			t.Fatalf("joins %d, forgotten %v, state %d; want two stagings, the group kept NEEDS_RESYNC",
				len(f.n.joinOps), f.n.forgotten, f.n.inspected.State)
		}
	})
}
