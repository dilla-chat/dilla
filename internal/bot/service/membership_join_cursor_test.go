package service

import (
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// joiningNative is membershipFakeNative whose Welcome apply makes the group active in the helper, as the real one does:
// the next Groups and InspectGroup read it, and its cursor is the Welcome's commit (next_seq - 1, at the joined epoch).
type joiningNative struct {
	*membershipFakeNative
	joined native.GroupInfo
	cursor native.GroupCursor
}

func (n *joiningNative) ApplyWelcomes(ctx context.Context, ws []native.GroupWelcome, expected []native.GroupExpected) ([]native.GroupWelcomeOutcome, error) {
	out, err := n.membershipFakeNative.ApplyWelcomes(ctx, ws, expected)
	if err == nil {
		n.groups = append(n.groups, n.joined)
		n.inspected = n.joined
	}
	return out, err
}

func (n *joiningNative) GroupCursor(ctx context.Context, group id.ID) (*native.GroupCursor, error) {
	if _, err := n.membershipFakeNative.GroupCursor(ctx, group); err != nil {
		return nil, err
	}
	for _, g := range n.groups {
		if g.ID == group && g.State == 2 {
			c := n.cursor
			return &c, nil
		}
	}
	return nil, nil
}

// cursorSession records the cursors the pass posts.
type cursorSession struct {
	*membershipFakeSession
	posted []native.GroupCursor
}

func (s *cursorSession) AdvanceCursor(_ context.Context, _ id.ID, seq, epoch uint64) error {
	s.posted = append(s.posted, native.GroupCursor{Sequence: seq, Epoch: epoch})
	return nil
}

// The pass that joins a Bot channel's group by its Welcome also posts the Bot's cursor for it. Until the Bot's device
// has a cursor in a group, the instance's retention floor counts it as 0 (ds MinCursor, Task 10: a current member
// with no cursor), so the group prunes nothing while the cursor is missing. Before Task 10 the floor left such a
// device out: once the members read past the Bot's own release posts, a sweep deleted them, and the Bot's first
// catch-up from its Welcome was E_PRUNED for good. It then never applied the next commit (a member's join), and every
// release post it sealed at the old epoch was refused (E_COMMIT_INVALID, closed not accepted). Left to "the next
// pass", the cursor waits for a hint that a quiet releases channel may never send.
func TestAJoinedBotChannelGroupPostsItsCursorInTheSamePass(t *testing.T) {
	_, fake, fakeSession, community, channel, group := membershipFixture(t)
	n := &joiningNative{membershipFakeNative: fake,
		joined: native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 3, Epoch: 1},
		cursor: native.GroupCursor{Sequence: 2, Epoch: 1}}
	r, err := newMembershipReconciler(n, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8})
	if err != nil {
		t.Fatal(err)
	}
	s := &cursorSession{membershipFakeSession: fakeSession}
	s.welcomes = []client.Welcome{{ID: 1, GroupID: group, Epoch: 1, CommitSequence: 2, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	s.groupInfo = client.GroupInfo{NextSequence: 3}
	n.outcomes = []native.GroupWelcomeOutcome{{ID: 1, Group: group, Outcome: 0}}

	result, err := r.reconcileOnce(context.Background(), s)
	if err != nil {
		t.Fatalf("join pass: %v", err)
	}
	if result.Applied != 1 || len(s.acked) != 1 {
		t.Fatalf("the Welcome was not applied and acknowledged: result=%+v acked=%v", result, s.acked)
	}
	if len(s.posted) != 1 || s.posted[0].Sequence != 2 || s.posted[0].Epoch != 1 {
		t.Fatalf("the joining pass posted cursors %+v, want the Welcome's commit (seq 2, epoch 1): "+
			"without it the Bot's device holds the instance's retention floor at 0", s.posted)
	}
	if result.GroupsSynced != 1 {
		t.Fatalf("the joined group was not synced in its joining pass: result=%+v", result)
	}
}

// multiNative is membershipFakeNative holding several groups: InspectGroup reads each from groups, GroupCursor answers
// each group's cursor, and a Welcome apply adds the joined groups.
type multiNative struct {
	*membershipFakeNative
	join    []native.GroupInfo
	cursors map[id.ID]native.GroupCursor
	// cursorErr fails one group's cursor read: the helper's own failure.
	cursorErr map[id.ID]error
}

func (n *multiNative) ApplyWelcomes(ctx context.Context, ws []native.GroupWelcome, expected []native.GroupExpected) ([]native.GroupWelcomeOutcome, error) {
	out, err := n.membershipFakeNative.ApplyWelcomes(ctx, ws, expected)
	if err == nil {
		n.groups = append(n.groups, n.join...)
	}
	return out, err
}

func (n *multiNative) InspectGroup(_ context.Context, group id.ID) (native.GroupInfo, error) {
	for _, g := range n.groups {
		if g.ID == group {
			return g, nil
		}
	}
	return native.GroupInfo{}, errors.New("unknown group")
}

func (n *multiNative) GroupCursor(_ context.Context, group id.ID) (*native.GroupCursor, error) {
	if err := n.cursorErr[group]; err != nil {
		return nil, err
	}
	if c, ok := n.cursors[group]; ok {
		return &c, nil
	}
	return nil, nil
}

// multiSession answers each group's head and page refusal, and records the order the groups were synced in and the
// cursors posted. onRefuse, when set, runs as a page is refused.
type multiSession struct {
	*membershipFakeSession
	heads    map[id.ID]uint64
	refuse   map[id.ID]error
	onRefuse func()
	synced   []id.ID
	cursors  map[id.ID]uint64
}

func (s *multiSession) GroupInfo(_ context.Context, group id.ID) (client.GroupInfo, error) {
	s.synced = append(s.synced, group)
	return client.GroupInfo{NextSequence: s.heads[group]}, nil
}

func (s *multiSession) GroupPage(_ context.Context, group id.ID, _ string, from, _ uint64) (client.Page, error) {
	if err := s.refuse[group]; err != nil {
		if s.onRefuse != nil {
			s.onRefuse()
		}
		return client.Page{}, err
	}
	return client.Page{Next: from}, nil
}

func (s *multiSession) AdvanceCursor(_ context.Context, group id.ID, seq, _ uint64) error {
	if s.cursors == nil {
		s.cursors = map[id.ID]uint64{}
	}
	s.cursors[group] = seq
	return nil
}

// twoGroupFixture is membershipFixture with a second text channel (5) whose group (6) the Bot already holds, at
// next_seq 1 while the server's head is at 3: its sync reads pages.
func twoGroupFixture(t *testing.T) (*MembershipReconciler, *multiNative, *multiSession, id.ID, id.ID, id.ID) {
	t.Helper()
	_, fake, fakeSession, community, channel, group := membershipFixture(t)
	other, otherGroup := membershipID(5), membershipID(6)
	fakeSession.channels = append(fakeSession.channels, client.Channel{ID: other, CommunityID: community, Kind: 0, TextGroupID: &otherGroup})
	fake.groups = []native.GroupInfo{{ID: otherGroup, Kind: 0, Community: &community, Target: other, State: 2, NextSequence: 1, Epoch: 1}}
	n := &multiNative{membershipFakeNative: fake, cursors: map[id.ID]native.GroupCursor{}}
	r, err := newMembershipReconciler(n, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8})
	if err != nil {
		t.Fatal(err)
	}
	s := &multiSession{membershipFakeSession: fakeSession, heads: map[id.ID]uint64{otherGroup: 3}, refuse: map[id.ID]error{}}
	_ = channel
	return r, n, s, community, group, otherGroup
}

// The groups a pass's Welcomes joined are synced, and their cursors posted, before any group the Bot already held: a
// held group whose sync fails (here a 503) cannot leave the new group without a cursor (review I-1).
func TestAJoinedGroupPostsItsCursorBeforeAnEarlierGroupsFailingSync(t *testing.T) {
	r, n, s, community, group, otherGroup := twoGroupFixture(t)
	n.join = []native.GroupInfo{{ID: group, Kind: 0, Community: &community, Target: membershipID(3), State: 2, NextSequence: 3, Epoch: 1}}
	n.cursors[group] = native.GroupCursor{Sequence: 2, Epoch: 1}
	s.heads[group] = 3
	unavailable := &client.APIError{Status: 503, Code: "E_UNAVAILABLE"}
	s.refuse[otherGroup] = unavailable
	s.welcomes = []client.Welcome{{ID: 1, GroupID: group, Epoch: 1, CommitSequence: 2, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	n.outcomes = []native.GroupWelcomeOutcome{{ID: 1, Group: group, Outcome: 0}}

	_, err := r.reconcileOnce(context.Background(), s)
	requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, unavailable)
	if s.cursors[group] != 2 {
		t.Fatalf("the joined group's cursor = %v, want the Welcome's commit (2)", s.cursors)
	}
	if len(s.synced) != 2 || s.synced[0] != group {
		t.Fatalf("sync order %v, want the joined group first", s.synced)
	}
}

// One group's failed sync (E_PRUNED: the Bot is wedged in it) no longer stops the groups after it: they are synced and
// their cursors posted, and the pass still reports the failure's phase and cause for the health and back-off (review
// I-2). Without the feed link (v1 membership) nothing recovers the pruned group itself: only a Bot channel's group
// resyncs (Task 11).
func TestAPrunedGroupDoesNotStopTheGroupsAfterIt(t *testing.T) {
	r, n, s, community, group, otherGroup := twoGroupFixture(t)
	n.groups = append(n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: membershipID(3), State: 2, NextSequence: 7, Epoch: 2})
	n.cursors[group] = native.GroupCursor{Sequence: 6, Epoch: 2}
	s.heads[group] = 7
	pruned := &client.APIError{Status: 410, Code: "E_PRUNED"}
	s.refuse[otherGroup] = pruned

	result, err := r.reconcileOnce(context.Background(), s)
	requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, pruned)
	if s.cursors[group] != 6 || result.GroupsSynced != 1 {
		t.Fatalf("the group after the pruned one: cursors %v, result %+v; want it synced with cursor 6", s.cursors, result)
	}
	if !failedAlone(err) {
		t.Fatal("a group's sync failure is not reported as one")
	}
}

// A group's sync that waits for the gateway, is refused for rate (429) or fails as the pass is cancelled ends the pass
// at that group: the groups after it would only meet the same answer, so none of them is requested, and the pass
// reports the failure's phase and cause. Any other failure leaves the later groups to sync
// (TestAPrunedGroupDoesNotStopTheGroupsAfterIt).
func TestADeferralARateRefusalOrACancelEndsThePassAtTheFirstGroup(t *testing.T) {
	for _, tc := range []struct {
		name    string
		cause   error
		cancels bool
	}{
		{name: "deferral", cause: client.ErrNoGateway},
		{name: "rate refusal", cause: &client.APIError{Status: 429, Code: "E_RATE_LIMITED", Outcome: client.OutcomeDefinitive}},
		{name: "cancel", cause: context.Canceled, cancels: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r, n, s, community, group, otherGroup := twoGroupFixture(t)
			n.groups = append(n.groups, native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: membershipID(3), State: 2, NextSequence: 7, Epoch: 2})
			n.cursors[group] = native.GroupCursor{Sequence: 6, Epoch: 2}
			s.heads[group] = 7
			s.refuse[otherGroup] = tc.cause
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			if tc.cancels {
				s.onRefuse = cancel
			}

			result, err := r.reconcileOnce(ctx, s)
			requireMembershipPhase(t, err, MembershipPhaseTextSourceSync, tc.cause)
			if len(s.synced) != 1 || s.synced[0] != otherGroup || len(s.cursors) != 0 || result.GroupsSynced != 0 {
				t.Fatalf("groups requested %v, cursors %v, result %+v; want the pass ended at the first group (%v)",
					s.synced, s.cursors, result, otherGroup)
			}
		})
	}
}

// The same join with the feed link the daemon runs (Bot channels known, the channel marked): leaving, forgetting and
// the Bot channel reconcile run before the sync and do not drop the just-joined group (review M-3).
func TestAJoinedBotChannelGroupPostsItsCursorWhenTheBotChannelsAreKnown(t *testing.T) {
	_, fake, fakeSession, community, channel, group := membershipFixture(t)
	n := &joiningNative{membershipFakeNative: fake,
		joined: native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 3, Epoch: 1},
		cursor: native.GroupCursor{Sequence: 2, Epoch: 1}}
	r, err := newMembershipReconciler(n, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8})
	if err != nil {
		t.Fatal(err)
	}
	r.UseBotChannels(BotChannelsFunc(func() (map[id.ID]bool, bool) { return map[id.ID]bool{channel: true}, true }), nil)
	s := &cursorSession{membershipFakeSession: fakeSession}
	s.welcomes = []client.Welcome{{ID: 1, GroupID: group, Epoch: 1, CommitSequence: 2, Blob: []byte{1}, Tree: []byte{2}, TreeHash: make([]byte, 32)}}
	s.groupInfo = client.GroupInfo{NextSequence: 3}
	n.outcomes = []native.GroupWelcomeOutcome{{ID: 1, Group: group, Outcome: 0}}

	result, err := r.reconcileOnce(context.Background(), s)
	if err != nil {
		t.Fatalf("join pass: %v", err)
	}
	if len(fake.forgotten) != 0 || len(s.posted) != 1 || s.posted[0].Sequence != 2 || result.GroupsSynced != 1 {
		t.Fatalf("forgotten %v, posted %+v, result %+v; want the joined group kept, synced and its cursor at 2",
			fake.forgotten, s.posted, result)
	}
}
