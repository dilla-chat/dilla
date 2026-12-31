package ops_test

import (
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// What a person left behind in a community they were out of goes with the account: a deny and a timeout outlast the
// membership, and nothing else would take them.
func TestADeletionTakesWhatStandsWhereThePersonIsNoMember(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		l := seedLeaver(t, h)
		gone, now := l.homes[1], h.Clock.Now().Unix()
		deny := store.OverwriteRow{ChannelID: gone.channel, TargetKind: 1, TargetID: l.id, Deny: 1}
		timeout := store.MemberTimeoutRow{CommunityID: gone.community, UserID: l.id, ByUser: l.otherOwner, Created: now, Expires: now + 86400}
		if err := errors.Join(h.Repo.PutOverwrite(t.Context(), deny), h.Repo.PutMemberTimeout(t.Context(), timeout)); err != nil {
			t.Fatal(err)
		}
		endMembership(t, h, gone.community, l.id)
		denied := func() bool {
			t.Helper()
			rows, err := h.Repo.ListOverwrites(t.Context(), gone.channel)
			if err != nil {
				t.Fatal(err)
			}
			for _, o := range rows {
				if o.TargetID == l.id {
					return true
				}
			}
			return false
		}
		_, err := h.Repo.GetMemberTimeout(t.Context(), gone.community, l.id, now)
		if !denied() || err != nil {
			t.Fatalf("after the leave: deny %v, timeout %v; want both kept", denied(), err)
		}
		if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
			t.Fatalf("DeleteAccount: %v", err)
		}
		if _, err := h.Repo.GetMemberTimeout(t.Context(), gone.community, l.id, now); !errors.Is(err, store.ErrNotFound) || denied() {
			t.Errorf("after the deletion: deny %v, timeout %v; want neither", denied(), err)
		}
	})
}

// An account that an older server deleted can hold a timeout and a deny that its deletion did not take: the hourly pass
// takes them.
func TestThePassTakesTheTimeoutAndTheDenyOfAnAccountDeletedBefore(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		l := seedLeaver(t, h)
		home, deleted := l.homes[1], h.Clock.Now().Unix()
		deleteAs060(t, h, l.id, deleted)
		// Put after deleteAs060, which takes them by the TombstoneUser of this version: an older one left them.
		if err := errors.Join(
			h.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: home.channel, TargetKind: 1, TargetID: l.id, Deny: 1}),
			h.Repo.PutMemberTimeout(t.Context(), store.MemberTimeoutRow{
				CommunityID: home.community, UserID: l.id, ByUser: l.otherOwner, Created: deleted, Expires: deleted + 60*86400,
			}),
		); err != nil {
			t.Fatal(err)
		}
		h.Clock.Advance(30 * 24 * time.Hour)
		pass, _, _ := passOf(h, h.Repo)
		pass.Step(t.Context(), h.Clock.Now())
		if _, err := h.Repo.GetMemberTimeout(t.Context(), home.community, l.id, h.Clock.Now().Unix()); !errors.Is(err, store.ErrNotFound) {
			t.Errorf("the timeout: %v, want it gone", err)
		}
		rows, err := h.Repo.ListOverwrites(t.Context(), home.channel)
		if err != nil {
			t.Fatal(err)
		}
		for _, o := range rows {
			if o.TargetID == l.id {
				t.Error("the deny is still there")
			}
		}
	})
}
