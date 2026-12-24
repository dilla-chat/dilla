package service

import (
	"context"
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
// has a cursor in a group, the instance's retention floor does not count it (ds MinCursor): once the members read past
// the Bot's own release posts, a sweep deletes them, and the Bot's first catch-up from its Welcome is E_PRUNED for
// good. It then never applies the next commit (a member's join), and every release post it seals at the old epoch is
// refused (E_COMMIT_INVALID, closed not accepted). Left to "the next pass", the cursor waited for a hint that a quiet
// releases channel may never send.
func TestAJoinedBotChannelGroupPostsItsCursorInTheSamePass(t *testing.T) {
	r, fake, fakeSession, community, channel, group := membershipFixture(t)
	n := &joiningNative{membershipFakeNative: fake,
		joined: native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2, NextSequence: 3, Epoch: 1},
		cursor: native.GroupCursor{Sequence: 2, Epoch: 1}}
	var err error
	if r, err = newMembershipReconciler(n, sourceSyncOptions{}, membershipOptions{WelcomePageLimit: 8}); err != nil {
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
			"without it the instance's retention floor ignores the Bot", s.posted)
	}
	if result.GroupsSynced != 1 {
		t.Fatalf("the joined group was not synced in its joining pass: result=%+v", result)
	}
}
