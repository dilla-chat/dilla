package livekit

import (
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/music/counter"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/sframe"
)

// streamSession is a pooled track's session on a stream whose sender is under epoch for group, outside any pool.
func streamSession(sender *sframe.Sender, group id.ID, epoch native.CallMediaEpoch) *Session {
	return &Session{sender: sender, stream: &liveStream{sender: sender, keyed: streamKey(group, epoch)}}
}

// Two tracks of one stream follow the same epoch change: the first moves the shared sender with one fresh block, the
// second finds it there and reserves nothing, so the counters run on from that block.
func TestTracksOfOneStreamRekeyItOnce(t *testing.T) {
	group := testID(9)
	epochs := &movingEpochs{epoch: epochAt(4, 4, 1, 2), state: &counterStateStub{}}
	sender, err := senderForReservedEpoch(context.Background(), epochs, group, epochs.epoch)
	if err != nil {
		t.Fatal(err)
	}
	draining := streamSession(sender, group, epochs.epoch)
	active := &Session{sender: sender, stream: draining.stream}
	initial := epochs.epoch
	epochs.set(epochAt(5, 5, 1), nil)
	failures := 0
	if _, err := draining.followEpoch(context.Background(), CallGuards{}, group, epochs, initial, &failures); err != nil {
		t.Fatal(err)
	}
	before := epochs.state.commits()
	first := firstCounter(t, sender)
	if _, err := active.followEpoch(context.Background(), CallGuards{}, group, epochs, initial, &failures); err != nil {
		t.Fatal(err)
	}
	if after := epochs.state.commits(); after != before {
		t.Fatalf("the second track reserved again (%d -> %d commits) for an epoch the stream is under", before, after)
	}
	if next := firstCounter(t, sender); next != first+1 || frameKID(t, sender) != sframe.KID(1, 5) {
		t.Fatalf("after both tracks followed epoch 5: counter %d (want %d), kid %d", next, first+1, frameKID(t, sender))
	}
}

// Review Focus 3 (#214), deterministically: a listener joins while the next queued track starts beside the draining
// one. Its join's commit (epoch 5, adding leaf 3) lands before the next track reads its epoch, or after the next track
// attached under epoch 4 and before the switch (the draining track's monitor follows it). Either way every frame after
// the join is followed, the old track's tail and the next track from its first frame, is under epoch 5 on the one
// stream with consecutive counters: the newcomer, who holds only epoch 5's key, decrypts the next track with no replay
// rejection; the second follower reserves nothing; the stream is published once.
func TestAListenerJoiningMidSwitchHearsTheNextTrack(t *testing.T) {
	bot := [16]byte{0xb0}
	roster := []sframe.RosterEntry{{Leaf: 1, Device: bot}, {Leaf: 2, Device: [16]byte{2}}, {Leaf: 3, Device: [16]byte{3}}}
	joined := epochAt(5, 5, 1, 2, 3)
	for _, order := range []string{"the join lands after the next track attached", "the next track reads the join first"} {
		t.Run(order, func(t *testing.T) {
			p, backend := newDrainPool(t)
			call, group := poolCall(99, 100)
			epochs := &movingEpochs{epoch: epochAt(4, 4, 1, 2), state: &counterStateStub{}}
			draining, err := p.Start(context.Background(), call, group, epochs, drainTrack(t, 4))
			if err != nil {
				t.Fatal(err)
			}
			feed := streamFeed(t, backend)
			sender := backend.senders[0]
			before, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, feedSample(t, feed)) // heard before the join
			if err != nil {
				t.Fatal(err)
			}
			follow := func(s *Session) {
				failures := 0
				if _, err := s.followEpoch(context.Background(), CallGuards{}, group, epochs, epochAt(4, 4, 1, 2), &failures); err != nil {
					t.Fatalf("a track's follow of the join: %v", err)
				}
			}
			readsJoin := order == "the next track reads the join first"
			if readsJoin {
				epochs.set(joined, nil)
			}
			next, err := p.Start(context.Background(), call, group, epochs, drainTrack(t, 3))
			if err != nil {
				t.Fatal(err)
			}
			defer next.Close()
			second := draining // the next track's start keyed the stream to the join; the draining track follows
			if !readsJoin {
				// The join after the attach: the draining track's monitor follows it first, then the next track's.
				epochs.set(joined, nil)
				follow(draining)
				second = next
			}
			// The rekey's own follow-up, the next block under epoch 5, reserved off the switch.
			waitFor(t, func() bool { s := spareOf(p); return s != nil && s.epoch == joined.Epoch })
			commits := epochs.state.commits()
			follow(second)
			if after := epochs.state.commits(); after != commits {
				t.Fatalf("the second follower reserved again (%d -> %d) for the epoch the stream is under", commits, after)
			}

			newcomer := sframe.NewKeyRing(nil)
			newcomer.InstallEpoch(joined.Epoch, joined.BaseKey, roster, 3)
			if _, err := newcomer.Decrypt(sframe.Opus, before, &bot, sframe.Mic); err == nil {
				t.Fatal("the newcomer decrypted a frame sent before its join")
			}
			var last uint64
			for i := range 3 + 3 { // the draining track's 3 left, then the next track's 3
				frame, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, feedSample(t, feed))
				if err != nil {
					t.Fatal(err)
				}
				if _, err := newcomer.Decrypt(sframe.Opus, frame, &bot, sframe.Mic); err != nil {
					t.Fatalf("frame %d after the join: the newcomer refused it: %v", i, err)
				}
				_, ctr, _, err := sframe.DecodeHeader(frame)
				if err != nil {
					t.Fatal(err)
				}
				if i > 0 && ctr != last+1 {
					t.Fatalf("frame %d after the join has counter %d after %d", i, ctr, last)
				}
				last = ctr
			}
			if n := backend.publishCount(); n != 1 {
				t.Fatalf("publications = %d, want the one stream", n)
			}
		})
	}
}

// The stream's key moves forward only: a start that read an older epoch leaves the newer key in place, and the same
// epoch under another key is refused (fail closed); neither reserves a block.
func TestAStreamIsNeverKeyedBack(t *testing.T) {
	group := testID(9)
	epochs := &movingEpochs{epoch: epochAt(5, 5, 1), state: &counterStateStub{}}
	sender, err := senderForReservedEpoch(context.Background(), epochs, group, epochs.epoch)
	if err != nil {
		t.Fatal(err)
	}
	s := streamSession(sender, group, epochs.epoch).stream
	reserve := func() (counter.Range, error) {
		t.Fatal("a block was reserved")
		return counter.Range{}, nil
	}
	if err := s.keyTo(group, epochAt(4, 4, 1), nil, reserve); err != nil {
		t.Fatalf("an older epoch = %v, want the stream left under the newer one", err)
	}
	if kid := frameKID(t, sender); kid != sframe.KID(1, 5) {
		t.Fatalf("after an older epoch the frame has kid %d, want epoch 5's", kid)
	}
	other := epochAt(5, 9, 1)
	if err := s.keyTo(group, other, nil, reserve); !errors.Is(err, ErrEpochChanged) {
		t.Fatalf("the same epoch under another key = %v, want ErrEpochChanged", err)
	}
	if err := s.keyTo(testID(8), epochAt(6, 6, 1), nil, reserve); !errors.Is(err, ErrEpochChanged) {
		t.Fatalf("another group = %v, want ErrEpochChanged", err)
	}
}
