package service

// Task 11 (winter follow-ups): a Bot channel group pruned past the Bot's cursor (410 E_PRUNED), or held as NEEDS_RESYNC,
// resyncs the Bot's own leaf through the DS resync; a refused resync forgets the group so the channel is reported for a
// re-add. The marker's life and the back-off are the review's fix round 1 (text_resync.go's header).

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"math"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

var errStateStore = errors.New("state store unavailable")

// resyncNative is the helper's side of a resync: staged external-join intents, their resolution, and the group rows in
// the states the core leaves them in (core/dilla-core/src/client/groups.rs, calls.rs and bot_intents.rs).
type resyncNative struct {
	*membershipFakeNative
	calls       *[]string
	intents     map[id.ID]*native.GroupIntentResult
	joinOps     []id.ID
	joinKinds   []uint64
	discarded   []id.ID
	joinedSeq   []uint64
	joinedEpoch uint64 // the local epoch GroupJoined leaves the row at
	externalErr error
	// externalErrFor refuses to stage an upload for one group.
	externalErrFor map[id.ID]error
	// welcomeAnswers is the helper's answer to a Welcome, by its id, where a test sets one; applyErrs fails the next
	// ApplyWelcomes calls, in order (nil lets one through).
	welcomeAnswers map[uint64]native.GroupWelcomeOutcome
	applyErrs      []error
	// welcomeTargets is the channel of a group the helper first meets in a Welcome.
	welcomeTargets map[id.ID]id.ID
	// markerAtJoin is the group's stored marker as each ExternalJoin found it.
	markerAtJoin []native.StateValue
	// failSavesAfterJoin makes every marker save fail once a GroupJoined has run.
	failSavesAfterJoin, failMarkerSaves bool
	// applyLeaves, when set, is the state the next applied source page leaves its group in.
	applyLeaves uint64
}

// ApplyGroup leaves the row in applyLeaves once, and otherwise answers as the plain fake does.
func (n *resyncNative) ApplyGroup(ctx context.Context, group id.ID, handshakes, messages []byte, through uint64) (native.GroupApplyResult, error) {
	if n.applyLeaves == 0 {
		return n.membershipFakeNative.ApplyGroup(ctx, group, handshakes, messages, through)
	}
	row := n.row(group)
	row.State, n.applyLeaves = n.applyLeaves, 0
	return native.GroupApplyResult{State: row.State, NextSequence: row.NextSequence}, nil
}

func (n *resyncNative) row(group id.ID) *native.GroupInfo {
	for i := range n.groups {
		if n.groups[i].ID == group {
			return &n.groups[i]
		}
	}
	return nil
}

func (n *resyncNative) InspectGroup(_ context.Context, group id.ID) (native.GroupInfo, error) {
	if row := n.row(group); row != nil {
		return *row, nil
	}
	return native.GroupInfo{}, errors.New("unknown group")
}

// ExternalJoin stages an upload and leaves the row JOINING. An operation id is used once: the core answers a conflict
// for the id of a resolved intent.
func (n *resyncNative) ExternalJoin(_ context.Context, op, group, _ id.ID, kind, _ uint64, info, tree []byte) (native.GroupExternalJoinResult, error) {
	*n.calls = append(*n.calls, "ExternalJoin")
	if len(info) == 0 || len(tree) == 0 {
		return native.GroupExternalJoinResult{}, errors.New("empty snapshot")
	}
	if n.externalErr != nil {
		return native.GroupExternalJoinResult{}, n.externalErr
	}
	if err := n.externalErrFor[group]; err != nil {
		return native.GroupExternalJoinResult{}, err
	}
	row := n.row(group)
	if n.intents[op] != nil || row == nil || row.State == 1 {
		return native.GroupExternalJoinResult{}, errors.New("operation id reused, or the row is not joinable")
	}
	n.markerAtJoin = append(n.markerAtJoin, n.other[string(textResyncKey(group))])
	n.joinOps, n.joinKinds = append(n.joinOps, op), append(n.joinKinds, kind)
	res := native.GroupExternalJoinResult{Commit: []byte{0xC0, op[0], op[1]}, GroupInfo: []byte{0x61, op[0], op[1]}}
	body, _ := cborx.Marshal([]any{res.Commit, res.GroupInfo})
	n.intents[op] = &native.GroupIntentResult{Kind: 5, Group: group, State: 0, Result: body}
	row.State = 1
	return res, nil
}

// GroupJoined resolves the staged upload: the row is ACTIVE at the joined epoch, and its next sequence follows the
// resync commit.
func (n *resyncNative) GroupJoined(_ context.Context, op, group id.ID, seq uint64) error {
	*n.calls = append(*n.calls, "GroupJoined")
	in := n.intents[op]
	if in == nil || in.State != 0 {
		return errors.New("no staged intent")
	}
	in.State, in.Result = 1, nil
	n.joinedSeq = append(n.joinedSeq, seq)
	row := n.row(group)
	row.State, row.Epoch, row.NextSequence = 2, n.joinedEpoch, max(row.NextSequence, seq+1)
	n.failMarkerSaves = n.failSavesAfterJoin
	return nil
}

// DiscardGroup drops the staged upload: a resync's row goes back to NEEDS_RESYNC, at epoch 0.
func (n *resyncNative) DiscardGroup(_ context.Context, op, group id.ID) error {
	*n.calls = append(*n.calls, "DiscardGroup")
	in := n.intents[op]
	if in == nil || in.State != 0 {
		return errors.New("no staged intent")
	}
	in.State, in.Result = 2, nil
	n.discarded = append(n.discarded, op)
	row := n.row(group)
	row.State, row.Epoch = 3, 0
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

// GroupForget leaves the row gone and resolves the group's pending intents.
func (n *resyncNative) GroupForget(ctx context.Context, group id.ID) error {
	*n.calls = append(*n.calls, "GroupForget")
	for _, in := range n.intents {
		if in.Group == group && in.State == 0 {
			in.State, in.Result = 2, nil
		}
	}
	return n.membershipFakeNative.GroupForget(ctx, group)
}

// CallGroupForget is recorded like GroupForget.
func (n *resyncNative) CallGroupForget(ctx context.Context, group id.ID) error {
	*n.calls = append(*n.calls, "CallGroupForget")
	return n.membershipFakeNative.CallGroupForget(ctx, group)
}

// ApplyWelcomes answers as the core does for a Bot's row (welcomes_apply_kind): a row it holds as REGISTERING or
// JOINING refuses the Welcome (outcome 2), and so does an ACTIVE row unless the Welcome is a re-admission (at least
// two epochs on); a NEEDS_RESYNC or gone row joins at the Welcome's epoch. A Welcome the row lets through is refused
// while another row of its kind that is not gone holds its channel (holder: E_CORE_STATE), before the helper reads it.
func (n *resyncNative) ApplyWelcomes(_ context.Context, ws []native.GroupWelcome, expected []native.GroupExpected) ([]native.GroupWelcomeOutcome, error) {
	*n.calls = append(*n.calls, "ApplyWelcomes")
	if len(n.applyErrs) > 0 {
		err := n.applyErrs[0]
		n.applyErrs = n.applyErrs[1:]
		if err != nil {
			return nil, err
		}
	}
	want := map[id.ID]native.GroupExpected{}
	for _, e := range expected {
		want[e.Group] = e
	}
	held := func(group id.ID) bool {
		for _, other := range n.groups {
			if other.ID != group && other.State != 4 && other.Kind == want[group].Kind && other.Target == want[group].Channel {
				return true
			}
		}
		return false
	}
	out := make([]native.GroupWelcomeOutcome, 0, len(ws))
	for _, w := range ws {
		row := n.row(w.Group)
		outcome, reason := uint64(2), "E_BINDING" // refused for the row the helper holds
		joinable := row == nil || row.State > 2 || row.State == 2 && w.Epoch > row.Epoch+1
		if joinable && held(w.Group) {
			outcome, reason, joinable = 2, "E_CORE_STATE", false
		} else if answer, set := n.welcomeAnswers[w.ID]; set && joinable {
			// The helper reads the Welcome itself only once the row lets it.
			outcome, reason, joinable = answer.Outcome, answer.Reason, answer.Outcome == 0
		}
		if joinable {
			outcome, reason = 0, ""
			if row == nil {
				n.groups = append(n.groups, native.GroupInfo{ID: w.Group, Kind: want[w.Group].Kind, Community: &n.binding.Community, Target: n.welcomeTargets[w.Group]})
				row = n.row(w.Group)
			}
			row.State, row.Epoch, row.NextSequence = 2, w.Epoch, max(row.NextSequence, w.CommitSequence+1)
		}
		out = append(out, native.GroupWelcomeOutcome{ID: w.ID, Group: w.Group, Outcome: outcome, Reason: reason})
	}
	return out, nil
}

// StateTransaction records each marker save, and fails it while failMarkerSaves is set.
func (n *resyncNative) StateTransaction(ctx context.Context, op id.ID, changes []native.StateChange) ([]uint64, error) {
	for _, ch := range changes {
		if strings.HasPrefix(string(ch.Key), textResyncPrefix) {
			if n.failMarkerSaves {
				return nil, errStateStore
			}
			*n.calls = append(*n.calls, "MarkerSave")
		}
	}
	return n.membershipFakeNative.StateTransaction(ctx, op, changes)
}

// resyncSession is the server's side: each group's info and tree, the catch-up reads (pruned) and the resync route.
type resyncSession struct {
	*membershipFakeSession
	calls      *[]string
	infos      map[id.ID]*client.GroupInfo
	infoErr    error   // answers every GroupInfo read
	treeErr    error   // answers every GroupTree read
	pageErr    error   // answers every catch-up page and leaf probe
	resyncErrs []error // answers to the next resync posts, in order; nil accepts
	// infoErrFor, treeErrFor, pageErrFor and resyncErrFor answer one group's GroupInfo reads, its tree reads, its pages
	// and probes, and its resync posts.
	infoErrFor, treeErrFor, pageErrFor, resyncErrFor map[id.ID]error
	lostReply                                        bool // the next accepted post loses its reply
	posted                                           [][]byte
	postedTo                                         []id.ID
	treeReads                                        []id.ID // the group of each GroupTree read: a try that got as far as staging
	// welcomesErr fails every Welcome read. beforeChannels, when set, runs before each read of the channel list, with
	// the number of that read (from 1).
	welcomesErr    error
	channelReads   int
	beforeChannels func(read int)
	// channelsErr fails the reads of the channel list with those numbers.
	channelsErr map[int]error
}

// Channels serves the channel list as it stands at this read.
func (s *resyncSession) Channels(ctx context.Context, community id.ID) ([]client.Channel, error) {
	s.channelReads++
	if s.beforeChannels != nil {
		s.beforeChannels(s.channelReads)
	}
	if err := s.channelsErr[s.channelReads]; err != nil {
		return nil, err
	}
	return s.membershipFakeSession.Channels(ctx, community)
}

// Welcomes serves the Welcomes after the cursor that are not acknowledged, as the server does (only an undelivered
// Welcome is served).
func (s *resyncSession) Welcomes(ctx context.Context, after, limit uint64) ([]client.Welcome, error) {
	if s.welcomesErr != nil {
		return nil, s.welcomesErr
	}
	all := s.welcomes
	var waiting []client.Welcome
	for _, w := range all {
		if !slices.Contains(s.acked, w.ID) {
			waiting = append(waiting, w)
		}
	}
	s.welcomes = waiting
	defer func() { s.welcomes = all }()
	return s.membershipFakeSession.Welcomes(ctx, after, limit)
}

func (s *resyncSession) AcknowledgeWelcome(ctx context.Context, welcome uint64) error {
	*s.calls = append(*s.calls, "AcknowledgeWelcome")
	return s.membershipFakeSession.AcknowledgeWelcome(ctx, welcome)
}

func (s *resyncSession) GroupInfo(_ context.Context, group id.ID) (client.GroupInfo, error) {
	*s.calls = append(*s.calls, "GroupInfo")
	if s.infoErr != nil {
		return client.GroupInfo{}, s.infoErr
	}
	if err := s.infoErrFor[group]; err != nil {
		return client.GroupInfo{}, err
	}
	return *s.infos[group], nil
}
func (s *resyncSession) GroupTree(_ context.Context, group id.ID) (client.GroupTree, error) {
	*s.calls = append(*s.calls, "GroupTree")
	s.treeReads = append(s.treeReads, group)
	if s.treeErr != nil {
		return client.GroupTree{}, s.treeErr
	}
	if err := s.treeErrFor[group]; err != nil {
		return client.GroupTree{}, err
	}
	return client.GroupTree{Epoch: s.infos[group].Epoch, Tree: []byte{0x74}, TreeHash: s.infos[group].TreeHash}, nil
}
func (s *resyncSession) GroupPage(_ context.Context, group id.ID, _ string, from, _ uint64) (client.Page, error) {
	*s.calls = append(*s.calls, "GroupPage")
	if err, set := s.pageErrFor[group]; set {
		if err != nil {
			return client.Page{}, err
		}
		return client.Page{Next: from}, nil
	}
	if s.pageErr != nil {
		return client.Page{}, s.pageErr
	}
	return client.Page{Next: 1}, nil
}
func (s *resyncSession) Resync(_ context.Context, group id.ID, commit, info []byte) (client.SequenceResult, error) {
	*s.calls = append(*s.calls, "Resync")
	s.posted, s.postedTo = append(s.posted, append([]byte(nil), commit...)), append(s.postedTo, group)
	if err := s.resyncErrFor[group]; err != nil {
		return client.SequenceResult{}, err
	}
	if len(s.resyncErrs) > 0 {
		err := s.resyncErrs[0]
		s.resyncErrs = s.resyncErrs[1:]
		if err != nil {
			return client.SequenceResult{}, err
		}
	}
	// Accepted: the staged GroupInfo is now the group's current one.
	current := s.infos[group]
	seq := current.NextSequence
	*current = client.GroupInfo{Epoch: current.Epoch + 1, Info: append([]byte(nil), info...), TreeHash: current.TreeHash, NextSequence: seq + 1}
	if s.lostReply {
		s.lostReply = false
		return client.SequenceResult{}, &client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}
	}
	return client.SequenceResult{Sequence: seq, Epoch: current.Epoch}, nil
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
	r         *MembershipReconciler
	n         *resyncNative
	s         *resyncSession
	channels  *botChannelSet
	logs      *recordedLogs
	community id.ID
	channel   id.ID
	group     id.ID
	clock     time.Time
}

// newResyncFixture: a Bot channel whose text group the Bot holds at local epoch 5, and whose catch-up is pruned.
func newResyncFixture(t *testing.T) *resyncFixture {
	t.Helper()
	_, fake, fakeSession, community, channel, group := membershipFixture(t)
	calls := &[]string{}
	fake.groups = []native.GroupInfo{{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 3, Epoch: 5}}
	n := &resyncNative{membershipFakeNative: fake, calls: calls, intents: map[id.ID]*native.GroupIntentResult{}, joinedEpoch: 9}
	s := &resyncSession{membershipFakeSession: fakeSession, calls: calls,
		infos:   map[id.ID]*client.GroupInfo{group: {Epoch: 8, Info: []byte{0x49}, TreeHash: bytes.Repeat([]byte{7}, 32), NextSequence: 40}},
		pageErr: &client.APIError{Status: 410, Code: "E_PRUNED", Outcome: client.OutcomeDefinitive}}
	f := &resyncFixture{n: n, s: s, channels: &botChannelSet{}, logs: &recordedLogs{}, community: community, channel: channel, group: group,
		clock: time.Unix(1_800_000_000, 0)}
	f.channels.set(channel, true)
	f.restart(t)
	return f
}

// addGroup adds a second Bot channel whose text group the Bot holds, pruned like the first.
func (f *resyncFixture) addGroup() (channel, group id.ID) {
	channel, group = membershipID(21), membershipID(22)
	f.s.channels = append(f.s.channels, client.Channel{ID: channel, CommunityID: f.community, Kind: 0, TextGroupID: &group})
	f.n.groups = append(f.n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &f.community, Target: channel, State: 2, NextSequence: 3, Epoch: 5})
	f.s.infos[group] = &client.GroupInfo{Epoch: 8, Info: []byte{0x4A}, TreeHash: bytes.Repeat([]byte{8}, 32), NextSequence: 60}
	f.channels.set(channel, true)
	return channel, group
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

// state is the helper's state of the fixture's group.
func (f *resyncFixture) state() uint64 { return f.n.row(f.group).State }

// pruneAgain moves the server's head on: the catch-up from the Bot's cursor is pruned once more.
func (f *resyncFixture) pruneAgain() { f.s.infos[f.group].NextSequence += 5 }

func (f *resyncFixture) markers() int {
	n := 0
	for k, v := range f.n.other {
		if strings.HasPrefix(k, "dilla.bot.membership.resync.") && !v.Tombstone {
			n++
		}
	}
	return n
}

// resyncMarker is a stored marker as the test reads it: [1, epoch, answered at, spent, try], and the episode's refused
// attempts while there are any.
type resyncMarker struct{ epoch, at, spent, try, refused uint64 }

// failedAlone reports a pass that ran to its end while groups failed alone.
func failedAlone(err error) bool { return IsolatedGroupFailures(err) != nil }

func decodeResyncMarker(t *testing.T, v native.StateValue) (resyncMarker, bool) {
	t.Helper()
	if len(v.Value) == 0 || v.Tombstone {
		return resyncMarker{}, false
	}
	var a []any
	if err := cborx.Unmarshal(v.Value, &a); err != nil || len(a) != 5 && len(a) != 6 {
		t.Fatalf("stored marker %x: %v", v.Value, err)
	}
	field := func(i int) uint64 {
		if i >= len(a) {
			return 0
		}
		n, _ := a[i].(uint64)
		return n
	}
	return resyncMarker{epoch: field(1), at: field(2), spent: field(3), try: field(4), refused: field(5)}, true
}

func (f *resyncFixture) marker(t *testing.T, group id.ID) (resyncMarker, bool) {
	t.Helper()
	return decodeResyncMarker(t, f.n.other[string(textResyncKey(group))])
}

// putMarker stores a marker for the fixture's group, as an earlier pass left it.
func (f *resyncFixture) putMarker(t *testing.T, m resyncMarker) {
	t.Helper()
	value, err := cborx.Marshal([]any{uint64(1), m.epoch, m.at, m.spent, m.try})
	if err != nil {
		t.Fatal(err)
	}
	if f.n.other == nil {
		f.n.other = map[string]native.StateValue{}
	}
	key := string(textResyncKey(f.group))
	f.n.other[key] = native.StateValue{Revision: f.n.other[key].Revision + 1, Value: value}
}

func (f *resyncFixture) requireClosed(t *testing.T, group id.ID) {
	t.Helper()
	if m, ok := f.marker(t, group); !ok || m.spent != 1 {
		t.Fatalf("marker %+v (stored %v), want it closed", m, ok)
	}
	for _, state := range []uint64{1, 3} {
		row := *f.n.row(group)
		row.State = state
		if inFlight, err := f.r.resyncInFlight(context.Background(), row); err != nil || inFlight {
			t.Fatalf("a closed marker counts as a resync in flight (state %d): %v, %v", state, inFlight, err)
		}
	}
}

func (f *resyncFixture) requireReAdd(t *testing.T, channel id.ID, want bool) {
	t.Helper()
	if _, reAdd := f.channels.reported(); reAdd[channel] != want {
		t.Fatalf("channel reported for a re-add: %v, want %v", reAdd[channel], want)
	}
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

func (f *resyncFixture) refusedCodes() []any {
	var codes []any
	for _, rec := range f.logs.with("bot text group resync refused") {
		codes = append(codes, rec["code"])
	}
	return codes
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

func apiRefusal(status int, code string) *client.APIError {
	return &client.APIError{Status: status, Code: code, Outcome: client.OutcomeDefinitive}
}

func staleEpochRefusal() *client.APIError {
	return &client.APIError{Status: 422, Code: "E_COMMIT_INVALID", Rule: "epoch", Outcome: client.OutcomeDefinitive}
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
	f.requireClosed(t, f.group) // the resync landed
	if len(f.logs.with("bot text group resynced after prune")) != 1 {
		t.Fatal("the resync is not logged")
	}
	f.requireNoIDs(t)
	// The next pass syncs the group from its new epoch: its catch-up starts after the resync commit, above the prune.
	res, err = f.pass(t)
	if err != nil || res.GroupsSynced != 1 {
		t.Fatalf("next pass: %+v, %v; want the resynced group synced", res, err)
	}
	f.requireReAdd(t, f.channel, false)
}

// The hourly cap (C4) outlives the episode. A group that is pruned again right after its resync landed waits out the
// hour, and the pass reports its E_PRUNED meanwhile; then a new episode opens at the new local epoch, under a new
// operation id.
func TestAGroupPrunedAgainAfterALandedResyncWaitsOutTheHour(t *testing.T) {
	f := newResyncFixture(t)
	if _, err := f.pass(t); err != nil || f.s.count("Resync") != 1 || len(f.n.joinedSeq) != 1 {
		t.Fatalf("first pass: %v, resyncs %d, joined %v; want the resync landed", err, f.s.count("Resync"), f.n.joinedSeq)
	}
	f.pruneAgain()
	f.clock = f.clock.Add(10 * time.Minute)
	_, err := f.pass(t)
	if !failedAlone(err) || !isPruned(err) {
		t.Fatalf("pass inside the hour: %v, want the group's E_PRUNED reported while it waits", err)
	}
	if f.s.count("Resync") != 1 || len(f.n.joinOps) != 1 || len(f.n.forgotten) != 0 {
		t.Fatalf("resyncs %d, joins %d, forgotten %v inside the hour; want no new try and the group kept",
			f.s.count("Resync"), len(f.n.joinOps), f.n.forgotten)
	}
	f.requireReAdd(t, f.channel, false)
	f.clock = f.clock.Add(51 * time.Minute)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass after the hour: %v", err)
	}
	if f.s.count("Resync") != 2 || len(f.n.joinedSeq) != 2 || len(f.n.forgotten) != 0 {
		t.Fatalf("resyncs %d, joined %v, forgotten %v; want the new episode's try to land", f.s.count("Resync"), f.n.joinedSeq, f.n.forgotten)
	}
	if f.n.joinOps[1] != textResyncOperation(f.r.binding.Installation, f.group, 9, 1) {
		t.Fatal("the new episode does not open at the new local epoch with the group's next try number")
	}
	f.requireClosed(t, f.group)
	f.requireNoIDs(t)
}

func TestARefusedResyncForgetsTheGroupAndReportsReAdd(t *testing.T) {
	for _, refusal := range []*client.APIError{
		apiRefusal(409, "E_REMOVE_PENDING"),
		apiRefusal(404, "E_NOT_FOUND"), // S1: leafless, or no longer a Bot channel
		{Status: 422, Code: "E_COMMIT_INVALID", Rule: "scope", Outcome: client.OutcomeDefinitive},
		apiRefusal(403, "E_FORBIDDEN"),
		apiRefusal(409, "E_GROUP_CLOSED"),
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
			f.requireReAdd(t, f.channel, true)
			if f.s.count("Resync") != 1 {
				t.Fatalf("resyncs %d, want no retry after a refusal", f.s.count("Resync"))
			}
		})
	}
}

func TestARefusedResyncClosesItsMarker(t *testing.T) {
	f := newResyncFixture(t)
	f.s.resyncErrs = []error{apiRefusal(409, "E_REMOVE_PENDING")}
	if _, err := f.pass(t); err != nil {
		t.Fatalf("pass: %v", err)
	}
	if len(f.n.forgotten) != 1 {
		t.Fatalf("forgotten %v, want the refused group forgotten", f.n.forgotten)
	}
	f.requireClosed(t, f.group)
}

// One place decides whether a resync is in flight: an open marker. A closed one says nothing: a JOINING row that has
// only a closed marker is not resumed. It is forgotten, and its channel is reported for a re-add on that pass.
func TestAClosedMarkerDoesNotCountAsAResyncInFlight(t *testing.T) {
	for _, state := range []uint64{1, 3} {
		f := newResyncFixture(t)
		row := *f.n.row(f.group)
		row.State = state
		f.putMarker(t, resyncMarker{epoch: 5})
		if inFlight, err := f.r.resyncInFlight(context.Background(), row); err != nil || !inFlight {
			t.Fatalf("state %d with an open marker: in flight %v, %v; want true", state, inFlight, err)
		}
		f.putMarker(t, resyncMarker{epoch: 5, spent: 1})
		if inFlight, err := f.r.resyncInFlight(context.Background(), row); err != nil || inFlight {
			t.Fatalf("state %d with a closed marker: in flight %v, %v; want false", state, inFlight, err)
		}
	}
	f := newResyncFixture(t)
	f.putMarker(t, resyncMarker{epoch: 5, spent: 1})
	f.n.row(f.group).State = 1
	if _, err := f.pass(t); err != nil {
		t.Fatalf("pass: %v", err)
	}
	if f.s.count("Resync") != 0 || f.s.count("GroupInfo") != 0 || len(f.n.joinedSeq) != 0 {
		t.Fatalf("resyncs %d, info reads %d, joined %v; want nothing resumed", f.s.count("Resync"), f.s.count("GroupInfo"), f.n.joinedSeq)
	}
	if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
		t.Fatalf("forgotten %v, want the JOINING row forgotten", f.n.forgotten)
	}
	if got := f.refusedCodes(); len(got) != 1 || got[0] != "intent_missing" {
		t.Fatalf("refusal logged %v", got)
	}
	f.requireReAdd(t, f.channel, true) // not held: no resync is in flight
	f.requireNoIDs(t)
}

// A text group the helper holds as NEEDS_RESYNC with no open marker opens an episode as an E_PRUNED does (review I3):
// the leaf is probed, one resync is made, and a refusal forgets the group so the next pass reports its channel for a
// re-add. A group with a closed marker of an earlier episode behaves the same as one with no marker.
func TestANeedsResyncTextGroupResyncsOnceThenAsksForReAdd(t *testing.T) {
	for _, tc := range []struct {
		name   string
		marker *resyncMarker
		try    uint64
	}{
		{name: "no marker"},
		{name: "a closed marker of an earlier episode", marker: &resyncMarker{epoch: 3, at: 1_700_000_000, spent: 1}, try: 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			if tc.marker != nil {
				f.putMarker(t, *tc.marker)
			}
			f.n.row(f.group).State = 3
			f.s.pageErr = nil // the leaf probe is served
			f.s.resyncErrs = []error{apiRefusal(409, "E_REMOVE_PENDING")}
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if !subsequence(*f.s.calls, "GroupPage", "MarkerSave", "GroupInfo", "GroupTree", "ExternalJoin", "Resync", "DiscardGroup", "GroupForget") {
				t.Fatalf("calls %v, want the probe, the marker, one staged resync, then discard and forget", *f.s.calls)
			}
			if f.s.count("Resync") != 1 || len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
				t.Fatalf("resyncs %d, forgotten %v; want one resync and the refused group forgotten", f.s.count("Resync"), f.n.forgotten)
			}
			// A new episode at the row's epoch; only the try counter goes on from the closed marker.
			if f.n.joinOps[0] != textResyncOperation(f.r.binding.Installation, f.group, 5, tc.try) {
				t.Fatal("the resync is not a new episode at the row's epoch")
			}
			f.requireClosed(t, f.group)
			f.requireReAdd(t, f.channel, false) // held while the Bot tried on its own
			if _, err := f.pass(t); err != nil {
				t.Fatalf("next pass: %v", err)
			}
			f.requireReAdd(t, f.channel, true)
			if f.s.count("Resync") != 1 {
				t.Fatalf("resyncs %d, want no second resync", f.s.count("Resync"))
			}
			f.requireNoIDs(t)
		})
	}
	t.Run("the resync lands", func(t *testing.T) {
		f := newResyncFixture(t)
		f.n.row(f.group).State = 3
		f.s.pageErr = nil
		res, err := f.pass(t)
		if err != nil || !res.More {
			t.Fatalf("pass: %+v, %v", res, err)
		}
		if f.s.count("Resync") != 1 || len(f.n.joinedSeq) != 1 || f.state() != 2 || len(f.n.forgotten) != 0 {
			t.Fatalf("resyncs %d, joined %v, state %d, forgotten %v; want the group resynced", f.s.count("Resync"), f.n.joinedSeq, f.state(), f.n.forgotten)
		}
		f.requireClosed(t, f.group)
		f.requireReAdd(t, f.channel, false)
	})
}

// A kept Welcome replaces a resync in flight (review I2). The core refuses a Welcome for a row it holds as JOINING and
// the server serves it again until it is applied, so every pass failed at the Welcome stage. Now the staged upload
// makes way once the helper has answered so, the Welcome is applied again and joins the group, and only then is the
// resync's marker closed (Task 14, TestAResyncYieldsToAWelcomeOnlyOnceTheHelperAcceptedIt).
func TestAWelcomeForAGroupWithAResyncInFlightReplacesTheResync(t *testing.T) {
	// staged leaves the fixture's group JOINING with a staged upload whose post was not answered.
	staged := func(t *testing.T) *resyncFixture {
		t.Helper()
		f := newResyncFixture(t)
		f.s.lostReply = true
		if _, err := f.r.reconcileOnce(context.Background(), &lostCheck{resyncSession: f.s}); err == nil || f.state() != 1 {
			t.Fatalf("setup: %v, state %d; want a staged upload left JOINING", err, f.state())
		}
		return f
	}
	// readd is the server removing and re-adding the Bot's leaf meanwhile: a Welcome for the same group is served.
	readd := func(f *resyncFixture) {
		*f.s.infos[f.group] = client.GroupInfo{Epoch: 12, Info: []byte{0x57}, TreeHash: bytes.Repeat([]byte{7}, 32), NextSequence: 45}
		f.s.welcomes = []client.Welcome{{ID: 1, GroupID: f.group, Epoch: 12, CommitSequence: 44, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	}
	joinedByTheWelcome := func(t *testing.T, f *resyncFixture) {
		t.Helper()
		res, err := f.pass(t)
		if err != nil {
			t.Fatalf("the pass with the Welcome: %v", err)
		}
		if res.Applied != 1 || len(f.s.acked) != 1 || f.state() != 2 || f.n.row(f.group).Epoch != 12 {
			t.Fatalf("result %+v, acked %v, state %d; want the Welcome applied and acknowledged", res, f.s.acked, f.state())
		}
		if res.GroupsSynced != 1 || f.s.count("Resync") != 1 {
			t.Fatalf("result %+v, resyncs %d; want the joined group synced and no new post", res, f.s.count("Resync"))
		}
		f.requireClosed(t, f.group)
		f.requireReAdd(t, f.channel, false)
		// No later pass fails either: the Welcome is not served again. It was applied twice on its pass: refused for
		// the JOINING row, then judged itself.
		if _, err = f.pass(t); err != nil || f.s.count("ApplyWelcomes") != 2 {
			t.Fatalf("the pass after: %v, welcome applies %d", err, f.s.count("ApplyWelcomes"))
		}
	}
	t.Run("a staged upload is discarded", func(t *testing.T) {
		f := staged(t)
		readd(f)
		joinedByTheWelcome(t, f)
		if len(f.n.discarded) != 1 || f.n.discarded[0] != f.n.joinOps[0] || len(f.n.forgotten) != 0 {
			t.Fatalf("discarded %v, forgotten %v; want the staged upload discarded, the row kept", f.n.discarded, f.n.forgotten)
		}
		if !subsequence(*f.s.calls, "Resync", "ApplyWelcomes", "DiscardGroup", "ApplyWelcomes", "MarkerSave") {
			t.Fatalf("calls %v, want the discard after the helper's first answer, and the marker's close after the Welcome joined", *f.s.calls)
		}
	})
	t.Run("a JOINING row with nothing staged is forgotten", func(t *testing.T) {
		f := staged(t)
		for _, in := range f.n.intents {
			in.State, in.Result = 2, nil // the upload was discarded, the row left behind
		}
		readd(f)
		joinedByTheWelcome(t, f)
		if len(f.n.forgotten) != 1 || !subsequence(*f.s.calls, "Resync", "ApplyWelcomes", "GroupForget", "ApplyWelcomes") {
			t.Fatalf("forgotten %v, calls %v; want the row forgotten before the Welcome is applied again", f.n.forgotten, *f.s.calls)
		}
	})
	t.Run("a Welcome to a NEEDS_RESYNC row closes its open marker", func(t *testing.T) {
		f := newResyncFixture(t)
		f.s.resyncErrs = []error{staleEpochRefusal(), staleEpochRefusal()}
		if _, err := f.pass(t); err == nil || f.state() != 3 {
			t.Fatalf("setup: %v, state %d; want the upload dropped and the row NEEDS_RESYNC", err, f.state())
		}
		if m, ok := f.marker(t, f.group); !ok || m.spent != 0 {
			t.Fatalf("setup: marker %+v, want it open", m)
		}
		readd(f)
		res, err := f.pass(t)
		if err != nil || res.Applied != 1 || f.state() != 2 {
			t.Fatalf("the pass with the Welcome: %+v, %v, state %d", res, err, f.state())
		}
		f.requireClosed(t, f.group)
		if f.s.count("Resync") != 2 {
			t.Fatalf("resyncs %d, want no post after the Welcome", f.s.count("Resync"))
		}
	})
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
		// The next pass forgets the group, and that closes the marker the try had opened.
		if _, err := f.pass(t); err != nil || len(f.n.forgotten) != 1 {
			t.Fatalf("next pass: %v, forgotten %v", err, f.n.forgotten)
		}
		f.requireClosed(t, f.group)
	})
}

// An unmark seen only after the server accepted the resync (M5): the joined group is forgotten at once.
func TestAnUnmarkSeenAfterTheJoinForgetsTheResyncedGroup(t *testing.T) {
	f := newResyncFixture(t)
	// Marked for the pass's snapshot and for the read before the staging, unmarked for the read after the join.
	f.r.UseBotChannels(&unmarkAfter{botChannelSet: f.channels, channel: f.channel, after: 2}, slog.New(f.logs))
	if _, err := f.pass(t); err != nil {
		t.Fatalf("pass: %v", err)
	}
	if f.s.count("Resync") != 1 || len(f.n.joinedSeq) != 1 {
		t.Fatalf("resyncs %d, joined %v; want the resync accepted first", f.s.count("Resync"), f.n.joinedSeq)
	}
	if len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group || !subsequence(*f.s.calls, "GroupJoined", "GroupForget") {
		t.Fatalf("forgotten %v, calls %v; want the joined group forgotten", f.n.forgotten, *f.s.calls)
	}
	if got := f.refusedCodes(); len(got) != 1 || got[0] != "unproven" {
		t.Fatalf("refusal logged %v", got)
	}
	if len(f.logs.with("bot text group resynced after prune")) != 0 {
		t.Fatal("a group forgotten after its join is logged as resynced")
	}
	f.requireClosed(t, f.group)
	f.requireNoIDs(t)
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
	f.s.pageErr = apiRefusal(404, "E_NOT_FOUND")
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
	if len(f.n.joinOps) != 1 || len(f.n.joinedSeq) != 0 || f.state() != 1 {
		t.Fatalf("joins %d, joined %v, state %d; want one staged upload left JOINING", len(f.n.joinOps), f.n.joinedSeq, f.state())
	}
	f.requireReAdd(t, f.channel, false) // a resync in flight is held
	// Restart: the same operation id finds the staged upload; its GroupInfo is current, so the resync landed.
	f.restart(t)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass after the restart: %v", err)
	}
	if len(f.n.joinOps) != 1 || f.s.count("Resync") != 1 {
		t.Fatalf("joins %d, resyncs %d; want no new ExternalJoin and no second post", len(f.n.joinOps), f.s.count("Resync"))
	}
	if len(f.n.joinedSeq) != 1 || f.n.joinedSeq[0] != 40 || f.state() != 2 {
		t.Fatalf("joined %v, state %d; want the staged intent resolved at sequence 40", f.n.joinedSeq, f.state())
	}
	f.requireClosed(t, f.group)
	f.requireReAdd(t, f.channel, false)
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

// A transient refusal (busy, a 5xx, a timeout, a rate refusal) is not the server's answer to the upload. The upload
// stays staged, the pass reports the refusal, and a later pass (after the group's own back-off, well inside the hour)
// posts the same bytes again. No new upload is staged and nothing is forgotten. A failure of the server ends the pass
// at the group (Task 14); a refusal the server answered about this upload (a 4xx) leaves the pass to run on.
func TestATransientResyncRefusalRepostsTheSameStagedUpload(t *testing.T) {
	for name, tc := range map[string]struct {
		refusal  *client.APIError
		endsPass bool
	}{
		"busy":           {apiRefusal(503, "E_BUSY"), true},
		"unavailable":    {apiRefusal(503, "E_UNAVAILABLE"), true},
		"a rate refusal": {apiRefusal(429, "E_RATE_LIMITED"), true},
		// As the client reports a mutation's 5xx: S1's ACL read failing on the server answers this way.
		"a 5xx":     {&client.APIError{Status: 500, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}, true},
		"a timeout": {&client.APIError{Status: 0, Code: "E_OUTCOME_UNKNOWN", Outcome: client.OutcomeUnknown}, true},
		// Another member's commit must land first: the server answered, about this group only.
		"a commit required": {apiRefusal(409, "E_COMMIT_REQUIRED"), false},
		"a request timeout": {apiRefusal(408, "E_HTTP_ERROR"), false},
	} {
		t.Run(name, func(t *testing.T) {
			refusal := tc.refusal
			f := newResyncFixture(t)
			f.s.resyncErrs = []error{refusal}
			res, err := f.pass(t)
			if !errors.Is(err, refusal) || failedAlone(err) == tc.endsPass {
				t.Fatalf("pass error %v (ran to its end: %v), want the transient refusal reported, ending the pass: %v", err, failedAlone(err), tc.endsPass)
			}
			if res.RetryAfter != textResyncRetryBase {
				t.Fatalf("retry after %v, want the group's own back-off (%v)", res.RetryAfter, textResyncRetryBase)
			}
			if len(f.n.discarded) != 0 || len(f.n.forgotten) != 0 || f.state() != 1 {
				t.Fatalf("discarded %v, forgotten %v, state %d; want the upload kept staged", f.n.discarded, f.n.forgotten, f.state())
			}
			if m, ok := f.marker(t, f.group); !ok || m.spent != 0 || m.at != 0 {
				t.Fatalf("marker %+v, want it open with no answered try", m)
			}
			f.requireReAdd(t, f.channel, false)
			f.clock = f.clock.Add(time.Minute)
			if _, err = f.pass(t); err != nil {
				t.Fatalf("next pass: %v", err)
			}
			if len(f.s.posted) != 2 || !bytes.Equal(f.s.posted[0], f.s.posted[1]) || len(f.n.joinOps) != 1 {
				t.Fatalf("posted %x, joins %d; want the same staged upload posted again", f.s.posted, len(f.n.joinOps))
			}
			if len(f.n.joinedSeq) != 1 || f.n.joinedSeq[0] != 40 || f.state() != 2 {
				t.Fatalf("joined %v, state %d; want the second post to land", f.n.joinedSeq, f.state())
			}
			f.requireClosed(t, f.group)
		})
	}
}

// The hourly cap (C4) counts only tries the server answered. A transient refusal does not start it; an answer that
// drops the upload without ending the episode (here a stale epoch twice) does, and from the answer's time. Inside the
// hour no new try is made, the group stays held, and the pass reports it as needing its resync.
func TestAResyncBacksOffWithinTheHour(t *testing.T) {
	f := newResyncFixture(t)
	start := f.clock
	busy, stale := apiRefusal(503, "E_BUSY"), staleEpochRefusal()
	f.s.resyncErrs = []error{busy}
	if _, err := f.pass(t); !errors.Is(err, busy) {
		t.Fatalf("first pass: %v, want the busy answer reported", err)
	}
	// 50 minutes on the server answers: stale, and stale again after the try's one restage.
	f.clock = start.Add(50 * time.Minute)
	f.s.resyncErrs = []error{stale, stale}
	if _, err := f.pass(t); !errors.Is(err, stale) || !failedAlone(err) {
		t.Fatalf("second pass: %v, want the stale answer reported", err)
	}
	if f.s.count("Resync") != 3 || len(f.n.joinOps) != 2 || len(f.n.discarded) != 2 || f.state() != 3 {
		t.Fatalf("resyncs %d, joins %d, discarded %d, state %d; want the same upload posted again, one restage, then the upload dropped",
			f.s.count("Resync"), len(f.n.joinOps), len(f.n.discarded), f.state())
	}
	if !bytes.Equal(f.s.posted[0], f.s.posted[1]) {
		t.Fatal("the busy upload was not posted again as it was staged")
	}
	// Over an hour since the first post, 15 minutes since the server's answer: the cap still holds.
	f.clock = start.Add(65 * time.Minute)
	probes := f.s.count("GroupPage")
	_, err := f.pass(t)
	if !failedAlone(err) || !errors.Is(err, ErrSourceNeedsResync) {
		t.Fatalf("pass inside the hour: %v, want the waiting group reported as needing its resync", err)
	}
	if f.s.count("Resync") != 3 || len(f.n.joinOps) != 2 || f.s.count("GroupPage") != probes || len(f.n.forgotten) != 0 {
		t.Fatalf("resyncs %d, joins %d, probes %d, forgotten %v inside the hour; want no new try",
			f.s.count("Resync"), len(f.n.joinOps), f.s.count("GroupPage")-probes, f.n.forgotten)
	}
	f.requireReAdd(t, f.channel, false) // held: its resync is in flight
	// An hour after the answer the open episode's next try lands.
	f.clock = start.Add(111 * time.Minute)
	if _, err = f.pass(t); err != nil {
		t.Fatalf("pass after the hour: %v", err)
	}
	if f.s.count("Resync") != 4 || len(f.n.joinedSeq) != 1 || len(f.n.forgotten) != 0 {
		t.Fatalf("resyncs %d, joined %v, forgotten %v; want the next try to land", f.s.count("Resync"), f.n.joinedSeq, f.n.forgotten)
	}
	if f.n.joinOps[2] != textResyncOperation(f.r.binding.Installation, f.group, 5, 2) {
		t.Fatal("the next try is not the same episode's, under its next operation id")
	}
	f.requireClosed(t, f.group)
}

// While a group waits on any back-off the pass still reports that group's failure, which the daemon logs with its class,
// and the group is neither forgotten nor reported for a re-add.
func TestAGroupWaitingOnItsBackOffStillReportsItsFailure(t *testing.T) {
	pruned := func(err error) bool { return isPruned(err) }
	needsResync := func(err error) bool { return errors.Is(err, ErrSourceNeedsResync) }
	for _, tc := range []struct {
		name  string
		setup func(t *testing.T, f *resyncFixture) (waiting id.ID)
		cause func(error) bool
	}{
		{"a pruned group inside the hourly cap", func(t *testing.T, f *resyncFixture) id.ID {
			f.putMarker(t, resyncMarker{epoch: 4, at: uint64(f.clock.Unix()) - 60, spent: 1})
			return f.group
		}, pruned},
		{"a NEEDS_RESYNC group inside the hourly cap", func(t *testing.T, f *resyncFixture) id.ID {
			f.putMarker(t, resyncMarker{epoch: 5, at: uint64(f.clock.Unix()) - 60})
			f.n.row(f.group).State = 3
			return f.group
		}, needsResync},
		{"a second pruned group in one pass", func(_ *testing.T, f *resyncFixture) id.ID {
			_, second := f.addGroup()
			return second
		}, pruned},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newResyncFixture(t)
			waiting := tc.setup(t, f)
			_, err := f.pass(t)
			if !failedAlone(err) || !tc.cause(err) {
				t.Fatalf("pass error %v, want the waiting group's failure reported", err)
			}
			for _, to := range f.s.postedTo {
				if to == waiting {
					t.Fatal("the waiting group was resynced")
				}
			}
			if len(f.n.forgotten) != 0 {
				t.Fatalf("forgotten %v, want the waiting group kept", f.n.forgotten)
			}
			_, reAdd := f.channels.reported()
			if len(reAdd) != 0 {
				t.Fatalf("reported for a re-add: %v, want none", reAdd)
			}
		})
	}
}

// One resync try per pass across all groups (C4): the second pruned group waits for the next pass, with More set and
// its failure reported.
func TestOneResyncTryPerPassAcrossGroups(t *testing.T) {
	f := newResyncFixture(t)
	_, second := f.addGroup()
	res, err := f.pass(t)
	if len(f.s.postedTo) != 1 || f.s.postedTo[0] != f.group || len(f.n.joinOps) != 1 {
		t.Fatalf("posted to %v, joins %d; want one try, for the first group", f.s.postedTo, len(f.n.joinOps))
	}
	if !res.More || !failedAlone(err) || !isPruned(err) {
		t.Fatalf("result %+v, error %v; want More and the second group's E_PRUNED reported", res, err)
	}
	if _, ok := f.marker(t, second); ok {
		t.Fatal("the waiting group has a marker: a try was opened for it")
	}
	if _, err = f.pass(t); err != nil {
		t.Fatalf("next pass: %v", err)
	}
	if len(f.s.postedTo) != 2 || f.s.postedTo[1] != second || f.n.row(second).State != 2 {
		t.Fatalf("posted to %v, second group's state %d; want the next pass to resync the second group", f.s.postedTo, f.n.row(second).State)
	}
}

// The leaf probe (C2): a try that no fresh E_PRUNED proves first asks the server whether the Bot still holds its leaf.
// A leaf that is gone is not resynced: the group is forgotten and its channel reported for a re-add.
func TestALeafGoneOnTheProbeForgetsTheGroup(t *testing.T) {
	gone := apiRefusal(404, "E_NOT_FOUND")
	t.Run("a staged upload", func(t *testing.T) {
		f := newResyncFixture(t)
		f.s.resyncErrs = []error{apiRefusal(503, "E_BUSY")}
		if _, err := f.pass(t); err == nil || f.state() != 1 {
			t.Fatalf("setup: %v, state %d", err, f.state())
		}
		f.s.pageErr = gone
		f.clock = f.clock.Add(time.Minute) // past the group's own back-off
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if f.s.count("Resync") != 1 || len(f.n.discarded) != 1 || len(f.n.forgotten) != 1 {
			t.Fatalf("resyncs %d, discarded %v, forgotten %v; want no second post, the upload discarded and the group forgotten",
				f.s.count("Resync"), f.n.discarded, f.n.forgotten)
		}
		if got := f.refusedCodes(); len(got) != 1 || got[0] != "leaf_gone" {
			t.Fatalf("refusal logged %v", got)
		}
		f.requireClosed(t, f.group)
		if _, err := f.pass(t); err != nil {
			t.Fatalf("next pass: %v", err)
		}
		f.requireReAdd(t, f.channel, true)
		f.requireNoIDs(t)
	})
	t.Run("a NEEDS_RESYNC row", func(t *testing.T) {
		f := newResyncFixture(t)
		f.n.row(f.group).State = 3
		f.s.pageErr = gone
		if _, err := f.pass(t); err != nil {
			t.Fatalf("pass: %v", err)
		}
		if f.s.count("Resync") != 0 || len(f.n.joinOps) != 0 || f.markers() != 0 || len(f.n.forgotten) != 1 {
			t.Fatalf("resyncs %d, joins %d, markers %d, forgotten %v; want nothing staged and the group forgotten",
				f.s.count("Resync"), len(f.n.joinOps), f.markers(), f.n.forgotten)
		}
		if got := f.refusedCodes(); len(got) != 1 || got[0] != "leaf_gone" {
			t.Fatalf("refusal logged %v", got)
		}
	})
	t.Run("a probe that fails proves nothing", func(t *testing.T) {
		f := newResyncFixture(t)
		f.n.row(f.group).State = 3
		unavailable := apiRefusal(503, "E_UNAVAILABLE")
		f.s.pageErr = unavailable
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, unavailable) // the server failed: the pass ends
		if failedAlone(err) {
			t.Fatal("a probe the server failed is reported as the group's own failure")
		}
		if f.s.count("Resync") != 0 || len(f.n.joinOps) != 0 || len(f.n.forgotten) != 0 {
			t.Fatalf("resyncs %d, joins %d, forgotten %v; want nothing tried and the group kept", f.s.count("Resync"), len(f.n.joinOps), f.n.forgotten)
		}
		f.requireReAdd(t, f.channel, false)
	})
}

// A refusal of the GroupInfo or tree read, before anything is staged: a final one forgets the group; any other leaves
// it for the next pass, with no hourly wait, since the server answered no try.
func TestARefusalBeforeStagingForgetsTheGroup(t *testing.T) {
	for name, refuse := range map[string]func(f *resyncFixture, err error){
		"the tree read": func(f *resyncFixture, err error) { f.s.treeErr = err },
		// A NEEDS_RESYNC row: no catch-up read of the GroupInfo comes before the staging's.
		"the GroupInfo read": func(f *resyncFixture, err error) {
			if err != nil {
				f.n.row(f.group).State, f.s.pageErr = 3, nil
			}
			f.s.infoErr = err
		},
	} {
		t.Run(name+" refused for good", func(t *testing.T) {
			f := newResyncFixture(t)
			refuse(f, apiRefusal(403, "E_FORBIDDEN"))
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if len(f.n.joinOps) != 0 || f.s.count("Resync") != 0 || len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
				t.Fatalf("joins %d, resyncs %d, forgotten %v; want nothing staged and the group forgotten", len(f.n.joinOps), f.s.count("Resync"), f.n.forgotten)
			}
			if got := f.refusedCodes(); len(got) != 1 || got[0] != "E_FORBIDDEN" {
				t.Fatalf("refusal logged %v", got)
			}
			f.requireClosed(t, f.group)
			f.requireNoIDs(t)
			refuse(f, nil)
			if _, err := f.pass(t); err != nil {
				t.Fatalf("next pass: %v", err)
			}
			f.requireReAdd(t, f.channel, true)
		})
	}
	t.Run("the tree read fails for now", func(t *testing.T) {
		f := newResyncFixture(t)
		unavailable := apiRefusal(503, "E_UNAVAILABLE")
		f.s.treeErr = unavailable
		_, err := f.pass(t)
		requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, unavailable) // the server failed: the pass ends
		if failedAlone(err) {
			t.Fatal("a read the server failed is reported as the group's own failure")
		}
		if len(f.n.joinOps) != 0 || len(f.n.forgotten) != 0 || f.state() != 2 {
			t.Fatalf("joins %d, forgotten %v, state %d; want nothing staged and the group kept", len(f.n.joinOps), f.n.forgotten, f.state())
		}
		f.s.treeErr = nil
		f.clock = f.clock.Add(time.Minute)
		if _, err := f.pass(t); err != nil {
			t.Fatalf("next pass: %v", err)
		}
		if f.s.count("Resync") != 1 || len(f.n.joinedSeq) != 1 {
			t.Fatalf("resyncs %d, joined %v; want the next pass to resync with no hourly wait", f.s.count("Resync"), f.n.joinedSeq)
		}
		if f.n.joinOps[0] != textResyncOperation(f.r.binding.Installation, f.group, 5, 1) {
			t.Fatal("the next pass's try does not take the group's next try number")
		}
	})
}

// C3: the marker is persisted, open, before the helper stages anything, and the staged upload's operation id is the
// one that marker gives. A restart between the two finds the same id.
func TestTheResyncMarkerIsWrittenBeforeTheExternalJoin(t *testing.T) {
	f := newResyncFixture(t)
	if _, err := f.pass(t); err != nil {
		t.Fatalf("pass: %v", err)
	}
	if !subsequence(*f.s.calls, "MarkerSave", "ExternalJoin") || len(f.n.markerAtJoin) != 1 {
		t.Fatalf("calls %v, want the marker saved before the ExternalJoin", *f.s.calls)
	}
	m, ok := decodeResyncMarker(t, f.n.markerAtJoin[0])
	if !ok || m.spent != 0 {
		t.Fatalf("the marker when the upload was staged: %+v (stored %v), want it stored and open", m, ok)
	}
	if f.n.joinOps[0] != textResyncOperation(f.r.binding.Installation, f.group, m.epoch, m.try) {
		t.Fatal("the staged upload's operation id is not the stored marker's")
	}
}

// M3: a marker time in the future (written under a wrong clock) is not a back-off. The group is resynced at once.
func TestAResyncMarkerTimeInTheFutureDoesNotWedgeTheGroup(t *testing.T) {
	future := uint64(time.Unix(1_800_000_000, 0).AddDate(10, 0, 0).Unix())
	for name, seed := range map[string]func(t *testing.T, f *resyncFixture){
		"a pruned group": func(t *testing.T, f *resyncFixture) {
			f.putMarker(t, resyncMarker{epoch: 4, at: future, spent: 1})
		},
		"a NEEDS_RESYNC group": func(t *testing.T, f *resyncFixture) {
			f.putMarker(t, resyncMarker{epoch: 5, at: future})
			f.n.row(f.group).State = 3
		},
	} {
		t.Run(name, func(t *testing.T) {
			f := newResyncFixture(t)
			seed(t, f)
			if _, err := f.pass(t); err != nil {
				t.Fatalf("pass: %v", err)
			}
			if f.s.count("Resync") != 1 || len(f.n.joinedSeq) != 1 {
				t.Fatalf("resyncs %d, joined %v; want the group resynced at once", f.s.count("Resync"), f.n.joinedSeq)
			}
			if m, _ := f.marker(t, f.group); m.at != uint64(f.clock.Unix()) {
				t.Fatalf("marker %+v, want the answer's time to replace the future one", m)
			}
		})
	}
}

// I1: a clock before 1970 reads as 0. It never writes a time the marker's own loader refuses.
func TestAClockBefore1970DoesNotBreakTheResyncMarker(t *testing.T) {
	f := newResyncFixture(t)
	f.clock = time.Unix(-100, 0)
	if _, err := f.pass(t); err != nil || len(f.n.joinedSeq) != 1 {
		t.Fatalf("pass: %v, joined %v", err, f.n.joinedSeq)
	}
	if m, ok := f.marker(t, f.group); !ok || m.at > math.MaxInt64 {
		t.Fatalf("marker %+v (stored %v), want a time its loader accepts", m, ok)
	}
	if _, err := f.r.loadTextResync(context.Background(), f.group); err != nil {
		t.Fatalf("the marker written under that clock does not load: %v", err)
	}
	f.pruneAgain()
	if _, err := f.pass(t); err != nil || len(f.n.joinedSeq) != 2 {
		t.Fatalf("the next episode: %v, joined %v", err, f.n.joinedSeq)
	}
}

// M4: a marker that cannot be saved after the join does not skip the post-join checks. The failure is still reported.
func TestAFailedMarkerSaveAfterTheJoinStillRunsThePostJoinChecks(t *testing.T) {
	t.Run("the channel is gone after the join", func(t *testing.T) {
		f := newResyncFixture(t)
		f.n.failSavesAfterJoin = true
		f.s.removeOnSecond = true // the access recheck after the join finds the channel gone
		_, err := f.pass(t)
		if len(f.n.joinedSeq) != 1 || len(f.n.forgotten) != 1 || f.n.forgotten[0] != f.group {
			t.Fatalf("joined %v, forgotten %v; want the joined group forgotten by the access recheck", f.n.joinedSeq, f.n.forgotten)
		}
		if !errors.Is(err, errStateStore) {
			t.Fatalf("pass error %v, want the failed save reported", err)
		}
	})
	t.Run("the checks pass", func(t *testing.T) {
		f := newResyncFixture(t)
		f.n.failSavesAfterJoin = true
		res, err := f.pass(t)
		if !errors.Is(err, errStateStore) || !failedAlone(err) {
			t.Fatalf("pass error %v, want the failed save reported", err)
		}
		if !res.More || f.state() != 2 || len(f.n.forgotten) != 0 || len(f.logs.with("bot text group resynced after prune")) != 1 {
			t.Fatalf("result %+v, state %d, forgotten %v; want the group joined and kept", res, f.state(), f.n.forgotten)
		}
	})
}

// A member's commit between the read and the post (E_COMMIT_INVALID rule epoch) restages once on fresh state, in the
// same try; a second stale answer drops the upload, and the group is kept for the next try after the hourly cap.
func TestAStaleEpochResyncRestagesOnceInTheSameTry(t *testing.T) {
	stale := staleEpochRefusal()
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
		if len(f.n.joinOps) != 2 || len(f.n.forgotten) != 0 || f.state() != 3 {
			t.Fatalf("joins %d, forgotten %v, state %d; want two stagings, the group kept NEEDS_RESYNC",
				len(f.n.joinOps), f.n.forgotten, f.state())
		}
		if m, ok := f.marker(t, f.group); !ok || m.spent != 0 || m.at != uint64(f.clock.Unix()) {
			t.Fatalf("marker %+v, want it open, with the answer's time", m)
		}
	})
	// The restaged upload meets a busy server and stays staged. When the next pass posts it and it is stale again,
	// that is the second answer inside the hour: no further restage.
	t.Run("stale again on a later pass inside the hour", func(t *testing.T) {
		f := newResyncFixture(t)
		busy := apiRefusal(503, "E_BUSY")
		f.s.resyncErrs = []error{stale, busy}
		if _, err := f.pass(t); !errors.Is(err, busy) || len(f.n.joinOps) != 2 || f.state() != 1 {
			t.Fatalf("first pass: %v, joins %d, state %d; want one restage left staged", err, len(f.n.joinOps), f.state())
		}
		f.clock = f.clock.Add(time.Minute)
		f.s.resyncErrs = []error{stale}
		if _, err := f.pass(t); !errors.Is(err, stale) {
			t.Fatalf("second pass: %v, want the stale answer reported", err)
		}
		if len(f.n.joinOps) != 2 || f.s.count("Resync") != 3 || f.state() != 3 || len(f.n.forgotten) != 0 {
			t.Fatalf("joins %d, resyncs %d, state %d, forgotten %v; want no second restage, the group kept NEEDS_RESYNC",
				len(f.n.joinOps), f.s.count("Resync"), f.state(), f.n.forgotten)
		}
	})
}
