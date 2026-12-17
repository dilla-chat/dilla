package ds_test

// Soundboard Task 7 (protocol/02 § Upload class, wire 8): the delivery service's half of classes 3
// (a sound play), 4 (a sound stop) and 5 (an asset message). Invariant 8 holds each to its fixed
// authenticated_data instead of the 32-byte franking commitment, and stores no commitment; a mark the
// post policy registered for rollback is undone when the upload does not commit (ruling R12); and a
// refused upload stores and relays nothing. Which group kind takes which class is the post policy's
// (api, ds.ClassAllowed), tested in internal/api.

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// privateMessageWithAAD frames an application message whose authenticated_data is aad.
func privateMessageWithAAD(t *testing.T, aad []byte, epoch uint64) []byte {
	t.Helper()
	var out []byte
	out = binary.BigEndian.AppendUint16(out, 1)
	out = binary.BigEndian.AppendUint16(out, 2)
	out = appendVLBytes(t, out, []byte("group-id"))
	out = binary.BigEndian.AppendUint64(out, epoch)
	out = append(out, contentTypeApplication)
	out = appendVLBytes(t, out, aad)
	out = appendVLBytes(t, out, bytes.Repeat([]byte{7}, 16))
	out = appendVLBytes(t, out, bytes.Repeat([]byte{9}, 64))
	return out
}

var (
	playAAD      = []byte("dilla play v1")
	assetAAD     = []byte("dilla asset v1")
	callStateAAD = []byte("dilla call state v1")
)

func wantCommitmentInvalid(t *testing.T, label string, err error) {
	t.Helper()
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_COMMITMENT_INVALID" || dsErr.Status != 422 {
		t.Fatalf("%s: %v, want 422 E_COMMITMENT_INVALID", label, err)
	}
}

func TestSoundClassesCarryTheirFixedAuthenticatedData(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	for _, c := range []struct {
		class uint8
		aad   []byte
	}{{ds.UploadClassSoundPlay, playAAD}, {ds.UploadClassSoundStop, playAAD}, {ds.UploadClassAsset, assetAAD}, {ds.UploadClassCallState, callStateAAD}} {
		out, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, c.aad, g.Epoch()), c.class)
		if err != nil {
			t.Fatalf("class %d with %q: %v", c.class, c.aad, err)
		}
		if len(out.FrankingTag) != 32 {
			t.Fatalf("class %d: the response's tag is %d bytes, want 32", c.class, len(out.FrankingTag))
		}
		row, err := h.repo.GetAppMessage(ctx, g.id, out.Seq)
		if err != nil || row.Class == nil || *row.Class != c.class {
			t.Fatalf("class %d: the stored row's class %v (%v)", c.class, row.Class, err)
		}
		// Never franked for a report: no commitment is kept.
		if row.CommitmentC != nil {
			t.Fatalf("class %d stored a commitment %x, want none", c.class, row.CommitmentC)
		}
	}
	for _, c := range []struct {
		label string
		class uint8
		aad   []byte
	}{
		{"a play with a 32-byte commitment", ds.UploadClassSoundPlay, bytes.Repeat([]byte{5}, 32)},
		{"a play with the asset string", ds.UploadClassSoundPlay, assetAAD},
		{"a stop with nothing", ds.UploadClassSoundStop, nil},
		{"an asset message with the play string", ds.UploadClassAsset, playAAD},
		{"an asset message with a 32-byte commitment", ds.UploadClassAsset, bytes.Repeat([]byte{5}, 32)},
		{"a call state with the play string", ds.UploadClassCallState, playAAD},
		{"a call state with a 32-byte commitment", ds.UploadClassCallState, bytes.Repeat([]byte{5}, 32)},
		{"a call state with a near miss", ds.UploadClassCallState, []byte("dilla call state v2")},
		{"a play with the call-state string", ds.UploadClassSoundPlay, callStateAAD},
		{"a post with the call-state string", 0, callStateAAD},
		{"a post with the play string", 0, playAAD},
		{"a fold with the asset string", 1, assetAAD},
	} {
		_, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, c.aad, g.Epoch()), c.class)
		wantCommitmentInvalid(t, c.label, err)
	}
}

// TestPlayMarkUndoneWhenTheStoreFails (ruling R12): what the post policy registers with
// ds.OnUploadRollback runs when the upload's transaction does not commit (here the message is
// refused after the policy, by invariant 8), and never when it commits.
func TestPlayMarkUndoneWhenTheStoreFails(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	var undone atomic.Int32
	var registered atomic.Bool
	h.postPolicy.onCheck = func(ctx context.Context) {
		registered.Store(ds.OnUploadRollback(ctx, func() { undone.Add(1) }))
	}
	// After the policy, the commitment is wrong: nothing is stored, and the mark is undone.
	_, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, assetAAD, g.Epoch()), ds.UploadClassSoundPlay)
	wantCommitmentInvalid(t, "a play with the asset string", err)
	if !registered.Load() || undone.Load() != 1 {
		t.Fatalf("a play that was not stored: registered %v, undone %d times; want true, 1", registered.Load(), undone.Load())
	}
	// A wrong epoch too.
	_, err = h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, playAAD, g.Epoch()+1), ds.UploadClassSoundPlay)
	if err == nil || undone.Load() != 2 {
		t.Fatalf("a play at the wrong epoch: %v, undone %d times; want an error and 2", err, undone.Load())
	}
	// A stored play keeps it.
	if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, playAAD, g.Epoch()), ds.UploadClassSoundPlay); err != nil {
		t.Fatalf("a well-formed play: %v", err)
	}
	if undone.Load() != 2 {
		t.Fatalf("a stored play undid its mark (%d)", undone.Load())
	}
	// Outside an upload nothing is registered.
	if ds.OnUploadRollback(ctx, func() {}) {
		t.Fatal("OnUploadRollback registered outside an upload")
	}
}

// TestRefusedUploadStoresNothing: a play, a stop or an asset message the post policy refuses is the
// policy's answer unchanged, and nothing is stored, sequenced or relayed.
func TestRefusedUploadStoresNothing(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	before, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatal(err)
	}
	h.online(g.device)
	for _, c := range []struct {
		class   uint8
		aad     []byte
		refusal error
	}{
		{ds.UploadClassSoundPlay, playAAD, server.Errorf(server.CodeForbidden, "missing permission")},
		{ds.UploadClassSoundPlay, playAAD, server.RateLimited(2000)},
		{ds.UploadClassSoundStop, playAAD, server.RateLimited(1000)},
		{ds.UploadClassAsset, assetAAD, server.Errorf(server.CodeForbidden, "missing permission")},
	} {
		h.postPolicy.err = c.refusal
		if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, c.aad, g.Epoch()), c.class); err != c.refusal { //nolint:errorlint // identity: the policy's error comes back unchanged
			t.Fatalf("class %d under a refusing policy = %v, want %v", c.class, err, c.refusal)
		}
	}
	if calls := h.postPolicy.take(); len(calls) != 4 || !slices.ContainsFunc(calls, func(c postPolicyCall) bool { return c.class == ds.UploadClassAsset }) {
		t.Fatalf("the policy was asked %+v, want the four refused uploads", calls)
	}
	after, err := h.repo.GetGroup(ctx, g.id)
	if err != nil || after.Seq != before.Seq {
		t.Fatalf("refused uploads moved the seq from %d to %d (%v)", before.Seq, after.Seq, err)
	}
	if _, err := h.repo.GetAppMessage(ctx, g.id, before.Seq+1); !errors.Is(err, store.ErrNotFound) {
		t.Fatalf("a refused upload stored a row: %v", err)
	}
	// Nothing was relayed: the first message.ct the device sees is the play accepted next.
	h.postPolicy.err = nil
	next, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, playAAD, g.Epoch()), ds.UploadClassSoundPlay)
	if err != nil || next.Seq != before.Seq+1 {
		t.Fatalf("the accepted play: seq %d (%v), want %d", next.Seq, err, before.Seq+1)
	}
	f := h.waitDeviceFrame(t, g.device, "message.ct")
	var seq uint64
	if len(f.payload) != 7 || cborx.Unmarshal(f.payload[0], &seq) != nil || seq != next.Seq || !bytes.Equal(f.payload[6], []byte{0x03}) {
		t.Fatalf("the first message.ct after the refusals = %x, want seq %d with class 3", f.payload, next.Seq)
	}
}

// TestCallStateAsksTheCallStateRuleWithTheDevice (wire 10): a class-6 upload is decided by the call-state
// rule, which is told the uploading device (its limit is per device); a refusal is the answer unchanged and
// stores nothing. A policy without the rule refuses the class.
func TestCallStateAsksTheCallStateRuleWithTheDevice(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, callStateAAD, g.Epoch()), ds.UploadClassCallState); err != nil {
		t.Fatalf("a call state: %v", err)
	}
	calls := h.postPolicy.take()
	if len(calls) != 1 || calls[0].class != ds.UploadClassCallState || calls[0].device != g.session.DeviceID || calls[0].user != g.session.UserID {
		t.Fatalf("the policy was asked %+v, want one class-6 question naming the session's device", calls)
	}
	before, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatal(err)
	}
	h.postPolicy.err = server.RateLimited(2500)
	if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, callStateAAD, g.Epoch()), ds.UploadClassCallState); err != h.postPolicy.err { //nolint:errorlint // identity: the policy's error comes back unchanged
		t.Fatalf("a refused call state = %v, want the policy's refusal", err)
	}
	after, err := h.repo.GetGroup(ctx, g.id)
	if err != nil || after.Seq != before.Seq {
		t.Fatalf("a refused call state moved the seq from %d to %d (%v)", before.Seq, after.Seq, err)
	}
}

// Review M1: a call state is small (one share's quality); the instance refuses one over 1 KiB with
// 413 E_TOO_LARGE before it looks at the group, whatever the general ciphertext limit allows.
func TestCallStateHasItsOwnSizeCeiling(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	if ds.MaxCallStateBytes != 1024 {
		t.Fatalf("MaxCallStateBytes = %d, want 1024", ds.MaxCallStateBytes)
	}
	before, err := h.repo.GetGroup(ctx, g.id)
	if err != nil {
		t.Fatal(err)
	}
	_, err = h.ds.Upload(ctx, g.session, g.id, g.Epoch(), make([]byte, ds.MaxCallStateBytes+1), ds.UploadClassCallState)
	var dsErr *ds.Error
	if !errors.As(err, &dsErr) || dsErr.Code != "E_TOO_LARGE" || dsErr.Status != 413 {
		t.Fatalf("a call state of 1025 bytes = %v, want 413 E_TOO_LARGE", err)
	}
	if calls := h.postPolicy.take(); len(calls) != 0 {
		t.Fatalf("the policy was asked %+v for an oversized call state", calls)
	}
	after, err := h.repo.GetGroup(ctx, g.id)
	if err != nil || after.Seq != before.Seq {
		t.Fatalf("an oversized call state moved the seq from %d to %d (%v)", before.Seq, after.Seq, err)
	}
	// A real call state is well within it.
	pm := privateMessageWithAAD(t, callStateAAD, g.Epoch())
	if len(pm) > ds.MaxCallStateBytes {
		t.Fatalf("the fixture call state is %d bytes", len(pm))
	}
	if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), pm, ds.UploadClassCallState); err != nil {
		t.Fatalf("a call state within the ceiling: %v", err)
	}
}

// TestACallStateIsSweptByDeliveryRetention (final fix wave S7): a call state is stored with no
// archival expiry, like every other upload, and lives no longer than delivery retention allows. Even
// with no cursor past it, the 30-day floor deletes it on the next sweep, so a call's states never
// outlive the window.
func TestACallStateIsSweptByDeliveryRetention(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	ctx := context.Background()
	if _, err := h.ds.Upload(ctx, g.session, g.id, g.Epoch(), privateMessageWithAAD(t, callStateAAD, g.Epoch()), ds.UploadClassCallState); err != nil {
		t.Fatalf("a call state: %v", err)
	}
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := h.countRows(t, "mls_app_messages"); n != 1 {
		t.Fatalf("a fresh call state left %d rows, want it kept for the members still behind it", n)
	}
	h.clk.Advance(31 * 24 * time.Hour)
	if _, err := h.ds.Sweep(ctx); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if n := h.countRows(t, "mls_app_messages"); n != 0 {
		t.Fatalf("a call state past the delivery window kept %d rows", n)
	}
}
