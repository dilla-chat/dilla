//go:build linux

package service

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// postOffice answers sends as the server does: an attempt has one receipt for good, a resolve closes one that never
// came, and a closed one is never taken. Like a real connection it answers nothing once the caller's time is over.
type postOffice struct {
	community id.ID
	receipts  map[id.ID]protocol.SendReceipt
	// delivered counts what the channel shows, by its ciphertext.
	delivered map[[32]byte]int
	// lose makes the next upload time out: before the server has it, or after.
	lose string
	// questions counts the resolves.
	questions int
}

func (o *postOffice) receipt(op id.ID, attempt id.ID, predecessor *id.ID, group id.ID, generation, epoch, class uint64, hash [32]byte, outcome protocol.SendOutcome) protocol.SendReceipt {
	if r, ok := o.receipts[attempt]; ok {
		return r
	}
	r := protocol.SendReceipt{OperationID: op, AttemptID: attempt, PredecessorAttemptID: predecessor, CommunityID: o.community, GroupID: group,
		ExpectedGeneration: generation, CiphertextHash: hash[:], Epoch: epoch, Class: class, Outcome: outcome}
	if outcome == protocol.ReceiptAccepted {
		o.delivered[hash]++
		seq := uint64(len(o.delivered))
		body, _ := cborx.Marshal([]any{seq, make([]byte, 32), uint64(100)})
		r.SendResponse = &protocol.OriginalSendResponse{Sequence: seq, FrankingTag: make([]byte, 32), ReceiveTimestamp: 100, Body: body}
	}
	o.receipts[attempt] = r
	return r
}

func (o *postOffice) PostBotMessage(ctx context.Context, _, group id.ID, u client.BotMessageUpload) (protocol.SendReceipt, error) {
	lose := o.lose
	o.lose = ""
	if lose != "before" {
		r := o.receipt(u.OperationID, u.AttemptID, u.PredecessorAttemptID, group, u.ExpectedGeneration, u.Epoch, u.Class, sha256.Sum256(u.PrivateMessage), protocol.ReceiptAccepted)
		if lose == "" {
			return r, ctx.Err()
		}
	}
	<-ctx.Done()
	return protocol.SendReceipt{}, ctx.Err()
}

func (o *postOffice) BotMessageReceipt(ctx context.Context, _, _, attempt, _ id.ID) (protocol.SendReceipt, error) {
	if ctx.Err() != nil {
		return protocol.SendReceipt{}, ctx.Err()
	}
	if r, ok := o.receipts[attempt]; ok {
		return r, nil
	}
	return protocol.SendReceipt{}, client.ErrBotSendReceiptNotFound
}

func (o *postOffice) ResolveBotMessage(ctx context.Context, _, op id.ID, r client.BotMessageResolution) (protocol.SendReceipt, error) {
	o.questions++
	if ctx.Err() != nil {
		return protocol.SendReceipt{}, ctx.Err()
	}
	return o.receipt(op, r.AttemptID, r.PredecessorAttemptID, r.GroupID, r.ExpectedGeneration, r.Epoch, r.Class, r.CiphertextSHA256, protocol.ReceiptClosedNotAccepted), nil
}

// A post whose caller ran out of time before the server's answer, and is not made again (a webhook delivery), waits in
// the helper. The next post to the channel asks the server about it first, so it is neither blocked by it nor sends it
// again. One that must not wait (a welcome) is refused at once, and the next maintenance tick asks. Without a next post
// the tick asks ten minutes after the start.
func TestCompiledHelperAPostLeftWithoutAnOutcomeDoesNotBlockItsChannel(t *testing.T) {
	binary := os.Getenv("DILLA_BOT_HELPER_BIN")
	if binary == "" || os.Getenv("DILLA_BOT_HELPER_INTEGRATION") != "1" {
		t.Skip("set DILLA_BOT_HELPER_BIN and DILLA_BOT_HELPER_INTEGRATION=1 to run the left send integration")
	}
	binary, err := filepath.Abs(binary)
	if err != nil {
		t.Fatal(err)
	}
	for _, lose := range []string{"before", "after"} {
		for _, then := range []string{"a post that waits", "a post that must not wait", "a restart"} {
			restart, noWait := then == "a restart", then == "a post that must not wait"
			t.Run("lost "+lose+" the server had it, then "+then, func(t *testing.T) {
				ctx := t.Context()
				binding := sendBinding()
				options := helper.Options{Executable: binary, StateDir: filepath.Join(t.TempDir(), "state")}
				open := func() *native.Client {
					n, err := native.Start(ctx, options, binding, bytes.Repeat([]byte{0x5a}, 32))
					if err != nil {
						t.Fatal(err)
					}
					return n
				}
				n := open()
				defer func() { _ = n.Close() }()
				group, created := sendID(4), sendID(9)
				if _, err = n.Bootstrap(ctx, [32]byte{0x77}); err != nil {
					t.Fatal(err)
				}
				if _, err = n.CompleteEnrollment(ctx, sendID(10), "left send", uint64(time.Now().Unix())); err != nil {
					t.Fatal(err)
				}
				if _, err = n.CreateGroup(ctx, created, group, sendID(5), 0, 1, bytes.Repeat([]byte{1}, 32)); err != nil {
					t.Fatal(err)
				}
				if err = n.GroupRegistered(ctx, created, group, 1); err != nil {
					t.Fatal(err)
				}
				server := &postOffice{community: binding.Community, receipts: map[id.ID]protocol.SendReceipt{}, delivered: map[[32]byte]int{}, lose: lose}
				authority := sendAuthorityFake{discovery: client.Discovery{InstanceID: binding.Instance, Generation: 12}}
				post := func(ctx context.Context, at byte) (protocol.SendReceipt, error) {
					coordinator, err := NewSendCoordinatorWithAdapters(n, authority)
					if err != nil {
						t.Fatal(err)
					}
					body, err := cborx.Marshal([]any{uint64(0), nil, "a delivery", []any{}, nil})
					if err != nil {
						t.Fatal(err)
					}
					if noWait {
						coordinator = coordinator.WithoutSettleWait()
					}
					return coordinator.send(ctx, server, SendInput{OperationID: sendID(at), AttemptID: sendID(at + 1), GroupID: group, RequestBody: body, OriginalNow: 100, ExpectedGeneration: 12})
				}
				short, cancel := context.WithTimeout(ctx, 500*time.Millisecond)
				_, err = post(short, 20)
				cancel()
				if !errors.Is(err, context.DeadlineExceeded) {
					t.Fatalf("the post that ran out of time: %v", err)
				}
				if restart {
					if err = n.Close(); err != nil {
						t.Fatal(err)
					}
					n = open()
					tick, err := NewSendCoordinatorWithAdapters(n, authority)
					if err != nil {
						t.Fatal(err)
					}
					// A pass of its own for this case: the time counts from the first tick of an installation.
					tick.binding.Installation = id.New()
					for after, want := range []int{1, 0} {
						if err = tick.SettleLeftDue(ctx, server, time.Unix(1_800_000_000, 0).Add(time.Duration(after)*10*time.Minute)); err != nil {
							t.Fatal(err)
						}
						if waiting, err := n.WaitingSends(ctx, nil); err != nil || len(waiting) != want {
							t.Fatalf("tick %d: %d posts wait, want %d, %v", after, len(waiting), want, err)
						}
					}
				}
				if noWait {
					asked := server.questions
					if _, err = post(ctx, 30); !errors.Is(err, ErrGroupBusy) || server.questions != asked {
						t.Fatalf("a post that must not wait: %d questions, %v", server.questions-asked, err)
					}
					tick, err := NewSendCoordinatorWithAdapters(n, authority)
					if err != nil {
						t.Fatal(err)
					}
					if err = tick.SettleLeftDue(ctx, server, time.Now()); err != nil || server.questions != asked+1 {
						t.Fatalf("the next tick: %d questions, %v", server.questions-asked, err)
					}
				}
				for at := byte(30); at < 50; at += 10 {
					got, err := post(ctx, at)
					if err != nil || got.Outcome != protocol.ReceiptAccepted {
						t.Fatalf("a later post: outcome=%d, %v", got.Outcome, err)
					}
				}
				want := 2
				if lose == "after" {
					want = 3
				}
				if len(server.delivered) != want {
					t.Fatalf("the channel shows %d posts, want %d", len(server.delivered), want)
				}
				for _, times := range server.delivered {
					if times != 1 {
						t.Fatalf("a post was delivered %d times", times)
					}
				}
			})
		}
	}
}
