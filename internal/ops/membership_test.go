package ops_test

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// home is a community with one channel, which a person belongs to: the member row, an overwrite of their own and their
// row in the channel.
type home struct{ community, channel, episode id.ID }

func seedHome(t *testing.T, h *opsHarness, owner id.ID) home {
	t.Helper()
	ctx := t.Context()
	now := h.Clock.Now().Unix()
	c := home{community: id.New(), channel: id.New(), episode: id.New()}
	if err := h.Repo.CreateCommunity(ctx, store.CommunityRow{
		ID: c.community, Owner: owner, Name: "home", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now,
	}); err != nil {
		t.Fatalf("CreateCommunity: %v", err)
	}
	if err := h.Repo.CreateChannel(ctx, store.ChannelRow{
		ID: c.channel, CommunityID: &c.community, Name: "general", SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now,
	}); err != nil {
		t.Fatalf("CreateChannel: %v", err)
	}
	return c
}

// settle gives the person their rows in c; a person without a member row has only the two others.
func (c home) settle(t *testing.T, h *opsHarness, user id.ID, member bool) {
	t.Helper()
	now := h.Clock.Now().Unix()
	if member {
		if err := h.Repo.PutMember(t.Context(), store.MemberOfCommunityRow{
			CommunityID: c.community, UserID: user, EpisodeID: c.episode, Joined: now,
		}); err != nil {
			t.Fatalf("PutMember: %v", err)
		}
	}
	if err := h.Repo.PutOverwrite(t.Context(), store.OverwriteRow{
		ChannelID: c.channel, TargetKind: 1, TargetID: user, Allow: 1,
	}); err != nil {
		t.Fatalf("PutOverwrite: %v", err)
	}
	if err := h.Repo.PutChannelMember(t.Context(), c.channel, user, now); err != nil {
		t.Fatalf("PutChannelMember: %v", err)
	}
}

// rows is what c holds: member rows, overwrites, channel rows and events for the Bot.
type rows struct{ members, overwrites, channels, events int }

func (c home) rows(t *testing.T, h *opsHarness) rows {
	t.Helper()
	ctx := t.Context()
	members, err := h.Repo.ListMembersOfCommunity(ctx, c.community, id.ID{}, 100)
	if err != nil {
		t.Fatalf("ListMembersOfCommunity: %v", err)
	}
	overwrites, err := h.Repo.ListOverwrites(ctx, c.channel)
	if err != nil {
		t.Fatalf("ListOverwrites: %v", err)
	}
	channels, err := h.Repo.ListChannelMembers(ctx, c.channel)
	if err != nil {
		t.Fatalf("ListChannelMembers: %v", err)
	}
	return rows{len(members), len(overwrites), len(channels), len(c.events(t, h))}
}

func (c home) events(t *testing.T, h *opsHarness) []protocol.Event {
	t.Helper()
	page, err := h.Repo.ListBotStructuralEvents(t.Context(), c.community, 0, 100)
	if err != nil {
		t.Fatalf("ListBotStructuralEvents: %v", err)
	}
	return page.Events
}

func endMembership(t *testing.T, h *opsHarness, community, user id.ID) bool {
	t.Helper()
	was := false
	if err := h.Repo.Tx(t.Context(), func(tx store.Repository) error {
		if err := tx.LockCommunity(t.Context(), community); err != nil {
			return err
		}
		var err error
		was, err = ops.EndMembership(t.Context(), tx, community, user, h.Clock.Now().Unix())
		return err
	}); err != nil {
		t.Fatalf("EndMembership: %v", err)
	}
	return was
}

// TestEndMembershipTakesTheRowTheAllowsAndTheChannels: the person is out of this community, and the Bot is told once,
// under the episode they were in. What their own overwrites allow goes; what they deny stays, or leaving and joining again
// would end it, and so does a timeout. Other members, and the person's other communities, keep their rows.
func TestEndMembershipTakesTheRowTheAllowsAndTheChannels(t *testing.T) {
	h := newOpsHarness(t)
	user, _ := seedFactorUser(t, h)
	other, _ := seedFactorUserNamed(t, h, "other")
	left, kept := seedHome(t, h, other), seedHome(t, h, other)
	left.settle(t, h, user, true)
	kept.settle(t, h, user, true)
	stays := left
	stays.episode = id.New()
	stays.settle(t, h, other, true)
	now := h.Clock.Now().Unix()
	if err := h.Repo.PutOverwrite(t.Context(), store.OverwriteRow{ChannelID: left.channel, TargetKind: 1, TargetID: user, Allow: 1, Deny: 2}); err != nil {
		t.Fatal(err)
	}
	if err := h.Repo.PutMemberTimeout(t.Context(), store.MemberTimeoutRow{
		CommunityID: left.community, UserID: user, ByUser: other, Created: now, Expires: now + 86400,
	}); err != nil {
		t.Fatal(err)
	}

	if !endMembership(t, h, left.community, user) {
		t.Error("the person was a member, and the answer says not")
	}
	if got, want := left.rows(t, h), (rows{1, 2, 1, 1}); got != want {
		t.Errorf("the community they left holds %+v, want %+v", got, want)
	}
	overwrites, err := h.Repo.ListOverwrites(t.Context(), left.channel)
	if err != nil {
		t.Fatal(err)
	}
	for _, o := range overwrites {
		if o.TargetID == user && (o.Allow != 0 || o.Deny != 2) {
			t.Errorf("the person's overwrite allows %d and denies %d, want the deny alone", o.Allow, o.Deny)
		}
	}
	if _, err := h.Repo.GetMemberTimeout(t.Context(), left.community, user, now); err != nil {
		t.Errorf("the timeout: %v, want it kept", err)
	}
	if _, err := h.Repo.GetMember(t.Context(), left.community, other); err != nil {
		t.Errorf("another member: %v", err)
	}
	if got, want := kept.rows(t, h), (rows{1, 1, 1, 0}); got != want {
		t.Errorf("their other community holds %+v, want %+v", got, want)
	}
	event := left.events(t, h)[0]
	if event.Kind != protocol.EventMemberLeave || len(event.Data) != 2 || event.Data[0] != any(user) || event.Data[1] != any(left.episode) {
		t.Errorf("the event is %+v, want the leave of the person's episode", event)
	}

	if endMembership(t, h, left.community, user) {
		t.Error("a second time says they were a member")
	}
	if n := len(left.events(t, h)); n != 1 {
		t.Errorf("%d events after a second time, want 1", n)
	}
}

// TestEndMembershipOfNobodyStillClearsLeftovers: without a member row there is nothing to tell the Bot, and an overwrite
// or a channel row that was left behind still goes: it must not open a channel when the person joins again.
func TestEndMembershipOfNobodyStillClearsLeftovers(t *testing.T) {
	h := newOpsHarness(t)
	user, _ := seedFactorUser(t, h)
	owner, _ := seedFactorUserNamed(t, h, "other")
	c := seedHome(t, h, owner)
	c.settle(t, h, user, false)

	if endMembership(t, h, c.community, user) {
		t.Error("the answer says they were a member")
	}
	if got := c.rows(t, h); got != (rows{}) {
		t.Errorf("left behind: %+v", got)
	}
}
