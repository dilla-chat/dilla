package service

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/community/welcome"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

type missingInspector struct{}

func (missingInspector) InspectGroup(context.Context, id.ID) (native.GroupInfo, error) {
	return native.GroupInfo{}, errors.New("group not found")
}

// The welcome destination defers (welcome.ErrRetryLater) while the Bot has not joined the channel's group, and while
// that group has pending proposals or a pending commit: a post then would be refused and its attempt closed. Other
// features keep today's behaviour.
func TestWelcomeDestinationDefersWhileGroupIsBusy(t *testing.T) {
	community, channel, group := sendID(2), sendID(5), sendID(4)
	tg := group
	lister := fakeChannelLister{channels: []client.Channel{{ID: channel, CommunityID: community, Kind: 0, TextGroupID: &tg, Name: "secret-channel-name"}}}
	settled := native.GroupInfo{ID: group, Kind: 0, Community: &community, Target: channel, State: 2}
	gateFor(t, community, &marks{set: map[id.ID]bool{channel: true}, known: true})

	var logs bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewTextHandler(&logs, nil)))
	t.Cleanup(func() { slog.SetDefault(previous) })

	proposals := settled
	proposals.ProposalsPending = 2
	commit := settled
	commit.PendingCommit = true
	joining := settled
	joining.State = 1
	for name, inspector := range map[string]interface {
		InspectGroup(context.Context, id.ID) (native.GroupInfo, error)
	}{
		"proposals pending": fakeInspector{group: proposals},
		"commit pending":    fakeInspector{group: commit},
		"not in group":      missingInspector{},
		"group joining":     fakeInspector{group: joining},
	} {
		welcomeResolver := WelcomeDestinationResolver{Session: lister, Native: inspector, Feature: "welcome", DeferWhileBusy: true}
		got, err := welcomeResolver.ResolveTextGroup(context.Background(), community, channel)
		if !errors.Is(err, welcome.ErrRetryLater) || !got.IsZero() {
			t.Fatalf("%s: group=%v err=%v, want ErrRetryLater", name, got, err)
		}
		other := WelcomeDestinationResolver{Session: lister, Native: inspector, Feature: "announcements"}
		if _, err := other.ResolveTextGroup(context.Background(), community, channel); errors.Is(err, welcome.ErrRetryLater) {
			t.Fatalf("%s: another feature's resolver deferred: %v", name, err)
		}
	}
	resolver := WelcomeDestinationResolver{Session: lister, Native: fakeInspector{group: settled}, Feature: "welcome", DeferWhileBusy: true}
	if got, err := resolver.ResolveTextGroup(context.Background(), community, channel); err != nil || got != group {
		t.Fatalf("settled group: group=%v err=%v", got, err)
	}
	out := logs.String()
	if !strings.Contains(out, "reason=group_busy") || strings.Contains(out, "secret-channel-name") {
		t.Fatalf("refusal log %q: want reason=group_busy, ids only", out)
	}
}

// busyWelcomeFixture is a WelcomeSender whose coordinator would wait an hour for a busy group, over a fake transport
// (the transport seam: SendWelcome's *client.Session looks up the receipt before PrepareSend and cannot be faked).
func busyWelcomeFixture(refusals int) (WelcomeSender, *sendSessionFake, *[]id.ID, welcome.SendRequest) {
	c, n, s, in := sendFixture()
	calls := &[]id.ID{}
	c.native = refusingNative{sendNativeFake: n, refusals: refusals, status: helperStatusBusy, calls: calls}
	c.settlePoll, c.settleWait = time.Millisecond, time.Hour
	b := sendBinding()
	ps := postingSession{sendSessionFake: s, accepted: sendReceipt(in.OperationID, in.AttemptID, in.GroupID, in.ExpectedGeneration, 9, protocol.ReceiptAccepted)}
	sender := WelcomeSender{Coordinator: c, Authority: sendAuthorityFake{discovery: client.Discovery{InstanceID: b.Instance, Generation: in.ExpectedGeneration}},
		Session: &client.Session{}, transport: ps, Native: n, CommunityID: b.Community, InstallationID: b.Installation, ExpectedGroupID: in.GroupID}
	req := welcome.SendRequest{OperationID: in.OperationID, AttemptID: in.AttemptID, CommunityID: b.Community, InstallationID: b.Installation,
		MemberID: sendID(9), EpisodeID: sendID(10), GroupID: in.GroupID, Text: "welcome", OriginalNow: in.OriginalNow}
	return sender, s, calls, req
}

// A welcome into a group still settling a member's Add never holds the feed worker: it defers at once
// (welcome.ErrRetryLater), and the retry set sends it once the group's commit lands.
func TestABusyWelcomeGroupDefersWithoutWaiting(t *testing.T) {
	sender, s, calls, req := busyWelcomeFixture(1 << 30)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_, err := sender.SendWelcome(ctx, req)
	if !errors.Is(err, welcome.ErrRetryLater) || !errors.Is(err, ErrGroupBusy) || ctx.Err() != nil {
		t.Fatalf("err=%v ctx=%v, want ErrRetryLater before the deadline", err, ctx.Err())
	}
	if len(*calls) != 1 || s.posts != 0 || s.resolves != 0 {
		t.Fatalf("prepares=%d posts=%d resolves=%d, want 1, 0 and 0", len(*calls), s.posts, s.resolves)
	}
}

// The deferred welcome is the same attempt when its group settles, and it is posted exactly once.
func TestABusyWelcomeIsSentOnceWhenItsGroupSettles(t *testing.T) {
	sender, s, calls, req := busyWelcomeFixture(1)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	if _, err := sender.SendWelcome(ctx, req); !errors.Is(err, welcome.ErrRetryLater) {
		t.Fatalf("first send err=%v, want ErrRetryLater", err)
	}
	if s.posts != 0 {
		t.Fatalf("a busy welcome posted (%d)", s.posts)
	}
	got, err := sender.SendWelcome(ctx, req)
	if err != nil || got.Outcome != protocol.ReceiptAccepted {
		t.Fatalf("second send=%+v err=%v", got, err)
	}
	if s.posts != 1 || s.resolves != 0 || len(*calls) != 2 {
		t.Fatalf("posts=%d resolves=%d prepares=%d, want 1, 0 and 2", s.posts, s.resolves, len(*calls))
	}
	for i, a := range *calls {
		if a != req.AttemptID {
			t.Fatalf("prepare %d was not the same attempt", i)
		}
	}
}
