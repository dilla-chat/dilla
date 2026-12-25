package service

import (
	"bytes"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// communityPermsFake is a feed view with community-wide bits too (Task 22: moderation evidence and the Bot's status).
type communityPermsFake map[id.ID]uint64

func (f communityPermsFake) IsMember(user id.ID) bool                { _, ok := f[user]; return ok }
func (f communityPermsFake) ChannelPermissions(user, _ id.ID) uint64 { return f[user] }
func (f communityPermsFake) Permissions(user id.ID) uint64           { return f[user] }

// Task 22: the admin surfaces' app operations. Welcome settings (101 read, 102 save) run v1 1 and 2 with the v1 arguments
// (section 5, then the document), the save's expected revision first; moderation evidence (161) runs v1 61 with its
// receipt id as 16 bytes and revision 0.
func TestSealedAdminSurfacesRunTheV1Handler(t *testing.T) {
	d, h := sealedFixture(protocol.OpSettingsGet, protocol.OpSettingsPut, protocol.OpModerationEvidence)
	d.Feed = communityPermsFake{interactionID(5): 1<<0 | 1<<2}
	rev := uint64(4)
	h.results[protocol.OpSettingsGet] = []InteractionResult{{Revision: &rev, Data: []byte{0x80}}}
	got := collect(d, sealedRequest(protocol.OpAppSettingsGet, uint64(5)))
	var body []any
	if len(got) != 1 || got[0].Status != 200 || cborx.Unmarshal(got[0].Body, &body) != nil || len(body) != 2 || body[0] != uint64(4) {
		t.Fatalf("settings get = %+v", got)
	}
	if r := h.calls[0].req; r.Operation != protocol.OpSettingsGet || r.Revision != nil || len(r.Args) != 1 || r.Args[0] != uint64(5) {
		t.Fatalf("v1 settings get = %+v", r)
	}
	channel := interactionID(62)
	doc, err := cborx.Marshal([]any{uint64(1), channel[:], "Welcome {member} to {server}!", "Dilla"})
	if err != nil {
		t.Fatal(err)
	}
	if got := collect(d, sealedRequest(protocol.OpAppSettingsPut, uint64(4), uint64(5), doc)); len(got) != 1 || got[0].Status != 200 {
		t.Fatalf("settings put = %+v", got)
	}
	if r := h.calls[1].req; r.Operation != protocol.OpSettingsPut || r.Revision == nil || *r.Revision != 4 || r.Expires == nil || len(r.Args) != 2 {
		t.Fatalf("v1 settings put = %+v", r)
	}
	receipt := interactionID(60)
	if got := collect(d, sealedRequest(protocol.OpAppModerationEvidence, uint64(0), receipt[:], "spam", "buy now")); len(got) != 1 || got[0].Status != 200 {
		t.Fatalf("evidence = %+v", got)
	}
	if r := h.calls[2].req; r.Operation != protocol.OpModerationEvidence || r.Revision == nil || *r.Revision != 0 || len(r.Args) != 3 || r.Args[0] != receipt {
		t.Fatalf("v1 evidence = %+v", r)
	}
}

// evidenceDispatch is a dispatcher whose operation 161 runs the real evidence handler, over the instance's receipts and
// a writer that records what is stored.
func evidenceDispatch(feed FeedPermissions, removal *manualRemovalLookupFake, warning *manualWarningLookupFake) (*SealedDispatcher, *manualEvidenceWriterFake) {
	writer := &manualEvidenceWriterFake{bound: true}
	handlers := (ModerationInteractions{CommunityID: interactionID(1), InstallationID: interactionID(3),
		ManualRemovalLookup: removal, ManualWarningLookup: warning, EvidenceWriter: writer}).Handlers()
	return &SealedDispatcher{Community: interactionID(1), Handlers: handlers, Feed: feed}, writer
}

func evidenceRemovalReceipt(actor, device id.ID) AcceptedManualRemovalReceipt {
	return AcceptedManualRemovalReceipt{ActionID: interactionID(40), CommunityID: interactionID(1), GroupID: interactionID(41),
		ActorUserID: actor, ActorDeviceID: device, TargetSequence: 44, Revision: 12, AcceptedAt: time.Now().Unix()}
}

func evidenceWarningReceipt(request, actor, device id.ID) AcceptedManualWarningReceipt {
	return AcceptedManualWarningReceipt{RequestID: request, ActionID: interactionID(42), CommunityID: interactionID(1),
		ActorUserID: actor, ActorDeviceID: device, TargetUserID: interactionID(43), Revision: 13, AcceptedAt: time.Now().Unix()}
}

// The instance decides Manage messages for each channel, so its receipt is the authorization for the evidence, and the
// Bot keeps no second copy of the rule. A moderator whose right is one channel's allow holds neither view_audit_log nor
// manage_messages community-wide: the reason and excerpt of a removal the instance accepted from them were refused.
func TestEvidenceFromAModeratorByAChannelsAllowIsStored(t *testing.T) {
	user, device, request, channel := interactionID(5), interactionID(6), interactionID(60), interactionID(62)
	feed := channelViewFake{community: 1<<0 | 1<<1, channels: map[id.ID]uint64{channel: 1<<0 | 1<<1 | 1<<2}}
	t.Run("a removal", func(t *testing.T) {
		removal := &manualRemovalLookupFake{receipt: evidenceRemovalReceipt(user, device)}
		d, writer := evidenceDispatch(feed, removal, &manualWarningLookupFake{err: errors.New("not found")})
		got := collect(d, sealedRequest(protocol.OpAppModerationEvidence, uint64(0), request[:], "spam", "buy now"))
		if len(got) != 1 || got[0].Status != 200 || removal.calls != 1 || removal.request != request {
			t.Fatalf("answers %+v, receipt lookups %d; want the evidence taken on its receipt", got, removal.calls)
		}
		if in := writer.input; writer.calls != 1 || in.OperationID != request || in.Reason != "spam" || in.Excerpt != "buy now" || in.ActorUserID != user || in.ActorDeviceID != device {
			t.Fatalf("stored %d times: %+v", writer.calls, in)
		}
	})
	t.Run("a warning", func(t *testing.T) {
		warning := &manualWarningLookupFake{receipt: evidenceWarningReceipt(request, user, device)}
		d, writer := evidenceDispatch(feed, &manualRemovalLookupFake{err: errors.New("not found")}, warning)
		got := collect(d, sealedRequest(protocol.OpAppModerationEvidence, uint64(0), request[:], "spam", ""))
		if len(got) != 1 || got[0].Status != 200 || writer.calls != 1 || writer.input.Reason != "spam" || writer.input.ActorUserID != user {
			t.Fatalf("answers %+v, stored %d times: %+v", got, writer.calls, writer.input)
		}
	})
}

// The other side: without a receipt that names exactly this user and device nothing is stored, whatever the member may
// do community-wide, and the refusal does not tell whether a receipt exists for somebody else.
func TestEvidenceWithNoMatchingReceiptIsRefusedForAnyMember(t *testing.T) {
	user, device, other, request := interactionID(5), interactionID(6), interactionID(7), interactionID(61)
	missing := errors.New("not found")
	var first []byte
	for _, member := range []struct {
		name string
		bits uint64
	}{
		{"an ordinary member", 1<<0 | 1<<1},
		{"a community-wide moderator", 1<<0 | 1<<1 | 1<<2 | 1<<17},
	} {
		for _, tc := range []struct {
			name    string
			removal manualRemovalLookupFake
			warning manualWarningLookupFake
		}{
			{"no receipt", manualRemovalLookupFake{err: missing}, manualWarningLookupFake{err: missing}},
			{"a removal by another user", manualRemovalLookupFake{receipt: evidenceRemovalReceipt(other, interactionID(8))}, manualWarningLookupFake{err: missing}},
			{"a removal by the same user's other device", manualRemovalLookupFake{receipt: evidenceRemovalReceipt(user, interactionID(8))}, manualWarningLookupFake{err: missing}},
			{"a warning by another user", manualRemovalLookupFake{err: missing}, manualWarningLookupFake{receipt: evidenceWarningReceipt(request, other, interactionID(8))}},
			{"a warning by the same user's other device", manualRemovalLookupFake{err: missing}, manualWarningLookupFake{receipt: evidenceWarningReceipt(request, user, interactionID(8))}},
		} {
			t.Run(member.name+", "+tc.name, func(t *testing.T) {
				d, writer := evidenceDispatch(communityPermsFake{user: member.bits}, &tc.removal, &tc.warning)
				req := sealedRequest(protocol.OpAppModerationEvidence, uint64(0), request[:], "spam", "")
				req.DeviceID = device
				got := collect(d, req)
				if len(got) != 1 || !got[0].Final || got[0].Status != 503 || writer.calls != 0 {
					t.Fatalf("answers %+v, stored %d times; want one refusal and nothing stored", got, writer.calls)
				}
				if first == nil {
					first = got[0].Body
				}
				if !bytes.Equal(got[0].Body, first) {
					t.Fatalf("refused with %q, want the same words as every other case: %q", got[0].Body, first)
				}
			})
		}
	}
}

// Task 22: the Bot page's status read (94) answers [null, [1, needs_re_add, starts]] to a member who manages the community:
// the Bot channels it cannot join on its own (Task 16's NeedsReAdd), sorted, and the last music starts' first-frame times.
func TestSealedBotStatusAnswersNeedsReAddAndMusicStarts(t *testing.T) {
	d, _ := sealedFixture()
	a, b := interactionID(71), interactionID(70)
	d.Status = func() BotStatus {
		return BotStatus{NeedsReAdd: []id.ID{a, b}, MusicStarts: []MusicStart{{FirstFrame: 640 * time.Millisecond, Cold: true}, {FirstFrame: 180 * time.Millisecond}}}
	}
	if got := collect(d, sealedRequest(protocol.OpReadBotStatus)); len(got) != 1 || got[0].Status != 403 {
		t.Fatalf("no feed = %+v", got)
	}
	d.Feed = communityPermsFake{interactionID(5): 1<<0 | 1<<2}
	if got := collect(d, sealedRequest(protocol.OpReadBotStatus)); len(got) != 1 || got[0].Status != 403 {
		t.Fatalf("a member who does not manage the community = %+v", got)
	}
	d.Feed = communityPermsFake{interactionID(5): 1<<0 | 1<<16}
	got := collect(d, sealedRequest(protocol.OpReadBotStatus))
	var body []any
	if len(got) != 1 || got[0].Status != 200 || !got[0].Final || cborx.Unmarshal(got[0].Body, &body) != nil || len(body) != 2 || body[0] != nil {
		t.Fatalf("status = %+v", got)
	}
	raw, _ := body[1].([]byte)
	var data []any
	if cborx.Unmarshal(raw, &data) != nil || len(data) != 3 || data[0] != uint64(1) {
		t.Fatalf("status data = %v", body)
	}
	channels, _ := data[1].([]any)
	starts, _ := data[2].([]any)
	first, _ := channels[0].([]byte)
	second, _ := channels[1].([]byte)
	if len(channels) != 2 || string(first) != string(b[:]) || string(second) != string(a[:]) {
		t.Fatalf("needs re-add = %v", channels)
	}
	s0, _ := starts[0].([]any)
	s1, _ := starts[1].([]any)
	if len(starts) != 2 || s0[0] != uint64(640) || s0[1] != uint64(1) || s1[0] != uint64(180) || s1[1] != uint64(0) {
		t.Fatalf("starts = %v", starts)
	}
	if got := collect(d, sealedRequest(protocol.OpReadBotStatus, uint64(1))); len(got) != 1 || got[0].Status != 400 {
		t.Fatalf("an argument = %+v", got)
	}
	d.Status = nil
	if got := collect(d, sealedRequest(protocol.OpReadBotStatus)); len(got) != 1 || got[0].Status == 200 {
		t.Fatalf("no status source = %+v", got)
	}
}

// channelViewFake is a feed view whose community bits are `community` and whose channel bits are per channel.
type channelViewFake struct {
	community uint64
	channels  map[id.ID]uint64
}

func (f channelViewFake) IsMember(id.ID) bool                         { return true }
func (f channelViewFake) Permissions(id.ID) uint64                    { return f.community }
func (f channelViewFake) ChannelPermissions(_ id.ID, ch id.ID) uint64 { return f.channels[ch] }

// Task 22 fix round 1 (L3): the status read names only the Bot channels the caller can view, as the Bot channel list does.
func TestSealedBotStatusNamesOnlyChannelsTheCallerViews(t *testing.T) {
	d, _ := sealedFixture()
	seen, hidden := interactionID(80), interactionID(81)
	d.Status = func() BotStatus { return BotStatus{NeedsReAdd: []id.ID{seen, hidden}} }
	d.Feed = channelViewFake{community: 1<<0 | 1<<16, channels: map[id.ID]uint64{seen: 1, hidden: 0}}
	got := collect(d, sealedRequest(protocol.OpReadBotStatus))
	var body []any
	if len(got) != 1 || got[0].Status != 200 || cborx.Unmarshal(got[0].Body, &body) != nil || len(body) != 2 {
		t.Fatalf("status = %+v", got)
	}
	raw, _ := body[1].([]byte)
	var data []any
	if cborx.Unmarshal(raw, &data) != nil || len(data) != 3 {
		t.Fatalf("status data = %v", body)
	}
	channels, _ := data[1].([]any)
	first, _ := channels[0].([]byte)
	if len(channels) != 1 || string(first) != string(seen[:]) {
		t.Fatalf("needs re-add = %v, want only the channel the caller can view", channels)
	}
}
