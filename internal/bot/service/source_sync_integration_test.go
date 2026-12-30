//go:build linux

package service

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/testsupport/rustpeer"
)

// This test joins and receives real MLS traffic from the Rust peer fixture. The HTTP source is a
// focused session double; the compiled helper and signed sender evidence remain real. The mounted
// delivery-service route path is covered separately by API acceptance tests.
func TestSourceSyncWithCompiledHelperAndRealRustPeer(t *testing.T) {
	binary := os.Getenv("DILLA_BOT_HELPER_BIN")
	if binary == "" || os.Getenv("DILLA_BOT_HELPER_INTEGRATION") != "1" {
		t.Skip("set DILLA_BOT_HELPER_BIN and DILLA_BOT_HELPER_INTEGRATION=1 to run source sync integration")
	}
	root, err := filepath.Abs("../../..")
	if err != nil {
		t.Fatal(err)
	}
	binary, err = filepath.Abs(binary)
	if err != nil {
		t.Fatal(err)
	}
	fixtureDir := filepath.Join(t.TempDir(), "peer")
	// Build first: cargo may wait for the target-dir build lock, which must not eat the startup deadline below.
	fixture := rustpeer.BuildFixture(t, root)
	peer := rustpeer.Start(t, root, fixture, fixtureDir)
	readyRaw := peer.Ready(t)
	var ready []any
	if err = cborx.Unmarshal(readyRaw, &ready); err != nil || len(ready) != 5 {
		t.Fatalf("peer fixture ready data: %v", err)
	}
	groupInfo, tree := ready[0].([]byte), ready[1].([]byte)
	fixtureHistory, innerHead := ready[2].([]byte), ready[3].([]byte)
	leaf, ok := ready[4].(uint64)
	if !ok {
		t.Fatal("peer fixture leaf is malformed")
	}
	var listRows [][]any
	if err = cborx.Unmarshal(fixtureHistory, &listRows); err != nil || len(listRows) != 1 {
		t.Fatalf("peer device list history: %v", err)
	}
	if !reflect.DeepEqual(innerHead, listRows[0][1]) {
		t.Fatal("peer fixture head does not equal the inner signed-list bytes")
	}

	fixedID := func(n byte) (v id.ID) {
		for i := range v {
			v[i] = n
		}
		return
	}
	instance, community, installation := fixedID(0x11), fixedID(0x22), fixedID(0x55)
	binding := native.Binding{Instance: instance, Community: community, Installation: installation}
	stateDir := filepath.Join(t.TempDir(), "helper-state")
	databaseKey := make([]byte, 32)
	copy(databaseKey, "source-sync-real-peer-key")
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	openNative := func() *native.Client {
		c, startErr := native.Start(ctx, helper.Options{Executable: binary, StateDir: stateDir}, binding, append([]byte(nil), databaseKey...))
		if startErr != nil {
			t.Fatalf("start compiled helper: %v", startErr)
		}
		return c
	}
	n := openNative()
	if _, err = n.Bootstrap(ctx, [32]byte{0x77}); err != nil {
		t.Fatalf("bootstrap helper: %v", err)
	}
	if _, err = n.CompleteEnrollment(ctx, fixedID(0x56), "source sync peer", uint64(time.Now().Unix())); err != nil {
		t.Fatalf("complete helper identity: %v", err)
	}
	group, channel, operation := fixedID(0x44), fixedID(0x33), fixedID(0x57)
	joined, err := n.ExternalJoin(ctx, operation, group, channel, 0, 1, groupInfo, tree)
	if err != nil {
		t.Fatalf("join real Rust peer: %v", err)
	}
	joinAnswer := peer.Exchange(t, mustSourceCBOR(t, []any{uint64(1), mustSourceBytesCBOR(t, []any{joined.Commit, joined.GroupInfo})}))
	var joinedResult []any
	if err = cborx.Unmarshal(joinAnswer, &joinedResult); err != nil || len(joinedResult) != 1 {
		t.Fatalf("peer join response: %v", err)
	}
	if err = n.GroupJoined(ctx, operation, group, joinedResult[0].(uint64)); err != nil {
		t.Fatalf("persist peer join: %v", err)
	}
	messageAnswer := peer.Exchange(t, mustSourceCBOR(t, []any{uint64(2), mustSourceBytesCBOR(t, nil)}))
	var delivery []any
	if err = cborx.Unmarshal(messageAnswer, &delivery); err != nil || len(delivery) != 4 {
		t.Fatalf("peer delivery response: %v", err)
	}
	var handshakes, messages [][]any
	if err = cborx.Unmarshal(delivery[0].([]byte), &handshakes); err != nil {
		t.Fatalf("peer handshake rows: %v", err)
	}
	if err = cborx.Unmarshal(delivery[1].([]byte), &messages); err != nil {
		t.Fatalf("peer message rows: %v", err)
	}
	through, ok := delivery[2].(uint64)
	if !ok || through == 0 {
		t.Fatal("peer delivery head is malformed")
	}
	local, err := n.InspectGroup(ctx, group)
	if err != nil {
		t.Fatalf("inspect joined group: %v", err)
	}
	peerUser := fixedID(0xb2)
	session := &sourcePeerSession{group: group, epoch: local.Epoch, next: through + 1, handshakes: handshakes, messages: messages}
	// The membership coordinator owns the external-join cursor. Model its completed acceptance so
	// this pass's lost response is specifically after the message apply.
	joinCursor, err := n.GroupCursor(ctx, group)
	if err != nil {
		t.Fatalf("read external-join cursor: %v", err)
	}
	if joinCursor != nil {
		if err = session.AdvanceCursor(ctx, group, joinCursor.Sequence, joinCursor.Epoch); err != nil {
			t.Fatalf("accept external-join cursor: %v", err)
		}
		if err = n.AcknowledgeGroupCursor(ctx, group, *joinCursor); err != nil {
			t.Fatalf("ack external-join cursor: %v", err)
		}
	}
	session.cursorCalls, session.cursorAccepted = 0, false
	session.loseFirstCursorReply = true
	options := SourceSyncOptions{PageLimit: 256, PageBudget: 2}
	syncer, err := NewSourceSync(n, options)
	if err != nil {
		t.Fatal(err)
	}
	expected := sourceExpected(group, community, channel)
	if _, err = syncer.sync(ctx, session, expected); err == nil {
		t.Fatal("lost server cursor response did not stop the pass")
	}
	if !session.cursorAccepted || session.cursorCalls != 1 {
		t.Fatalf("cursor uncertainty fixture: calls=%d accepted=%v", session.cursorCalls, session.cursorAccepted)
	}
	acceptedSequence, acceptedEpoch := session.acceptedSequence, session.acceptedEpoch
	if err = n.Close(); err != nil {
		t.Fatalf("close helper after durable apply: %v", err)
	}
	n = openNative()
	defer n.Close()
	if !session.cursorAccepted || session.acceptedSequence != acceptedSequence || session.acceptedEpoch != acceptedEpoch {
		t.Fatalf("source server forgot accepted cursor after helper reopen: accepted=%v cursor=(%d,%d) want=(%d,%d)", session.cursorAccepted, session.acceptedSequence, session.acceptedEpoch, acceptedSequence, acceptedEpoch)
	}
	syncer, err = NewSourceSync(n, options)
	if err != nil {
		t.Fatal(err)
	}
	resumed, err := syncer.sync(ctx, session, expected)
	if err != nil || resumed.More {
		t.Fatalf("resume after helper reopen: %#v %v", resumed, err)
	}
	if session.cursorCalls != 2 || !session.cursorAccepted || session.acceptedSequence != acceptedSequence || session.acceptedEpoch != acceptedEpoch {
		t.Fatalf("server cursor was not retried idempotently: calls=%d accepted=%v cursor=(%d,%d) want=(%d,%d)", session.cursorCalls, session.cursorAccepted, session.acceptedSequence, session.acceptedEpoch, acceptedSequence, acceptedEpoch)
	}
	// The peer's signed device-list history judged by the native core, then the group revalidated (Bot v2 Task 23:
	// the v1 SourceTrust wrapper is gone; membership trust is internal/bot/trust).
	if _, err = n.TrustSender(ctx, group, leaf, peerUser, fixtureHistory, innerHead, uint64(time.Now().Unix())); err != nil {
		t.Fatalf("native sender trust: %v", err)
	}
	recovered, err := n.RevalidateGroup(ctx, group, leaf, 256)
	if err != nil || recovered != 0 {
		t.Fatalf("native trust/revalidation: recovered=%d err=%v; want the messages from before the list refused for good", recovered, err)
	}

	// The commit that takes the Bot out of the group ends the sync, and nobody forgets a group that is gone already. The
	// post that waits there goes with the commit itself, and so does the store's log, which held it.
	request := mustSourceCBOR(t, []any{uint64(0), nil, "nobody answers this post", []any{}})
	if _, err = n.PrepareSend(ctx, fixedID(0x58), fixedID(0x59), group, request, uint64(time.Now().Unix()), 1); err != nil {
		t.Fatalf("prepare a post: %v", err)
	}
	if waiting, waitErr := n.WaitingSends(ctx, nil); waitErr != nil || len(waiting) != 1 {
		t.Fatalf("waiting posts %d, %v; want the one that was sealed", len(waiting), waitErr)
	}
	bot, err := n.Identity(ctx)
	if err != nil {
		t.Fatalf("read the Bot's identity: %v", err)
	}
	removal := peer.Exchange(t, mustSourceCBOR(t, []any{uint64(5), mustSourceCBOR(t, bot.Device[:])}))
	if err = cborx.Unmarshal(removal, &delivery); err != nil || len(delivery) != 2 {
		t.Fatalf("peer removal response: %v", err)
	}
	if err = cborx.Unmarshal(delivery[0].([]byte), &session.handshakes); err != nil {
		t.Fatalf("peer removal rows: %v", err)
	}
	session.messages, session.next = nil, delivery[1].(uint64)+1
	if _, err = syncer.sync(ctx, session, expected); !errors.Is(err, ErrSourceGroupGone) {
		t.Fatalf("sync over the removal: %v; want the group gone", err)
	}
	if waiting, waitErr := n.WaitingSends(ctx, nil); waitErr != nil || len(waiting) != 0 {
		t.Fatalf("waiting posts %d, %v; want none", len(waiting), waitErr)
	}
	if log, statErr := os.Stat(filepath.Join(stateDir, "state.db-wal")); statErr != nil || log.Size() != 0 {
		t.Fatalf("the store's log: %v, %v; want it empty", log, statErr)
	}
}

type sourcePeerSession struct {
	group                id.ID
	epoch, next          uint64
	handshakes, messages [][]any
	loseFirstCursorReply bool
	cursorCalls          int
	cursorAccepted       bool
	acceptedSequence     uint64
	acceptedEpoch        uint64
}

func (s *sourcePeerSession) GroupInfo(_ context.Context, group id.ID) (client.GroupInfo, error) {
	if group != s.group {
		return client.GroupInfo{}, errors.New("wrong group")
	}
	return client.GroupInfo{Epoch: s.epoch, NextSequence: s.next}, nil
}
func (s *sourcePeerSession) GroupPage(_ context.Context, group id.ID, kind string, from, limit uint64) (client.Page, error) {
	if group != s.group {
		return client.Page{}, errors.New("wrong group")
	}
	rows := s.handshakes
	if kind == "messages" {
		rows = s.messages
	}
	page := client.Page{Rows: make([][]any, 0, limit), Next: from}
	for _, row := range rows {
		seq := row[0].(uint64)
		if seq < from {
			continue
		}
		if uint64(len(page.Rows)) == limit {
			break
		}
		page.Rows = append(page.Rows, row)
		page.Next = seq + 1
	}
	return page, nil
}
func (s *sourcePeerSession) AdvanceCursor(_ context.Context, group id.ID, sequence, epoch uint64) error {
	if group != s.group || sequence >= s.next || epoch > mathMaxInt64 {
		return errors.New("invalid test cursor")
	}
	s.cursorCalls++
	if s.loseFirstCursorReply && s.cursorCalls == 1 {
		s.cursorAccepted = true
		s.acceptedSequence, s.acceptedEpoch = sequence, epoch
		return errors.New("server accepted cursor but reply was lost")
	}
	if s.cursorAccepted && (sequence != s.acceptedSequence || epoch != s.acceptedEpoch) {
		return errors.New("test cursor retry does not match the accepted cursor")
	}
	s.cursorAccepted = true
	s.acceptedSequence, s.acceptedEpoch = sequence, epoch
	return nil
}

const mathMaxInt64 = uint64(1<<63 - 1)

func mustSourceCBOR(t *testing.T, value any) []byte {
	t.Helper()
	b, err := cborx.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return b
}
func mustSourceBytesCBOR(t *testing.T, value any) []byte {
	t.Helper()
	b, err := cborx.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return b
}
