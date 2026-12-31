package api_test

import (
	"errors"
	"slices"
	"testing"

	"github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// A device is back in its call only when the SFU lists it there, on the membership that was asked about, and it may be
// there. Whatever is not known is a no.
func TestADeviceIsBackInItsCallOnlyWhenAllOfItIsCertain(t *testing.T) {
	type call struct {
		*barredEnv
		member store.MemberRow
	}
	present := func(b *barredEnv, identities ...string) {
		var parts []*livekit.ParticipantInfo
		for _, identity := range identities {
			parts = append(parts, &livekit.ParticipantInfo{Identity: identity})
		}
		b.stub.setPresent(b.room, parts...)
	}
	for name, c := range map[string]struct {
		change func(t *testing.T, c *call)
		back   bool
	}{
		"it is":              {func(*testing.T, *call) {}, true},
		"not in the room":    {func(_ *testing.T, c *call) { present(c.barredEnv, c.ownerDev.String()) }, false},
		"its shadow only":    {func(_ *testing.T, c *call) { present(c.barredEnv, c.memberDev.String()+"#x") }, false},
		"another membership": {func(_ *testing.T, c *call) { c.member.AddedEpoch++ }, false},
		"another leaf":       {func(_ *testing.T, c *call) { c.member.LeafIndex++ }, false},
		"the SFU does not answer": {func(_ *testing.T, c *call) {
			c.stub.mu.Lock()
			defer c.stub.mu.Unlock()
			c.stub.listFail = errors.New("down")
		}, false},
		"no connect any more": {func(t *testing.T, c *call) { denyInChannel(t, c.e, c.ch, c.barredEnv.member, api.PermConnect) }, false},
		"no view any more":    {func(t *testing.T, c *call) { denyInChannel(t, c.e, c.ch, c.barredEnv.member, api.PermViewChannel) }, false},
		"the call has ended": {func(t *testing.T, c *call) {
			if err := c.e.Repo.EndVoiceSession(t.Context(), c.callID, c.e.Clk.Now().Unix()); err != nil {
				t.Fatalf("EndVoiceSession: %v", err)
			}
		}, false},
		"revoked":     {func(t *testing.T, c *call) { barredStates()[0].bar(t, c.e, c.barredEnv.member, c.memberDev) }, false},
		"quarantined": {func(t *testing.T, c *call) { barredStates()[1].bar(t, c.e, c.barredEnv.member, c.memberDev) }, false},
		"disabled":    {func(t *testing.T, c *call) { barredStates()[2].bar(t, c.e, c.barredEnv.member, c.memberDev) }, false},
		"deleted":     {func(t *testing.T, c *call) { barredStates()[3].bar(t, c.e, c.barredEnv.member, c.memberDev) }, false},
	} {
		t.Run(name, func(t *testing.T) {
			b := newBarredEnv(t)
			row, err := b.e.Repo.GetVoiceSession(t.Context(), b.callID)
			if err != nil || row.GroupID == nil {
				t.Fatalf("GetVoiceSession = %+v, %v", row, err)
			}
			members, err := b.e.Repo.ListMembers(t.Context(), *row.GroupID)
			if err != nil {
				t.Fatalf("ListMembers: %v", err)
			}
			at := slices.IndexFunc(members, func(m store.MemberRow) bool { return m.DeviceID == b.memberDev })
			one := &call{barredEnv: b, member: members[at]}
			if got := b.calls.BackInCall(t.Context(), *row.GroupID, []store.MemberRow{one.member}); len(got) != 0 {
				t.Fatalf("back before it was admitted: %v", got)
			}
			b.calls.Admitted(t.Context(), b.room, b.memberDev, false)
			c.change(t, one)
			var want []id.ID
			if c.back {
				want = []id.ID{b.memberDev}
			}
			if got := b.calls.BackInCall(t.Context(), *row.GroupID, []store.MemberRow{one.member}); !slices.Equal(got, want) {
				t.Errorf("back = %v, want %v", got, want)
			}
		})
	}
}
