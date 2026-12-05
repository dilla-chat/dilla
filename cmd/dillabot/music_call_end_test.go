//go:build linux

package main

import (
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/music/session"
)

// Live bugs 2026-12-04: the pool's room-ended report (dillad ended the call) tells the supervisor the call ended, so its
// automatic advance fetches nothing; a member's play that prepares a call again clears it.
func TestTheRoomEndedReportEndsTheCallUntilAPlay(t *testing.T) {
	r := newPrepRig()
	starter := session.QueueStarter{RoomCallEnded: r.prep.callEnded}
	if _, err := r.prep.take(explicitStartContext(t)); err != nil {
		t.Fatal(err)
	}
	if starter.CallEnded() {
		t.Fatal("a call that plays is reported ended")
	}
	r.prep.roomEnded()
	if !starter.CallEnded() {
		t.Fatal("the room-ended report did not end the call")
	}
	if _, err := r.prep.take(t.Context()); !errors.Is(err, errMusicNeedsPlay) {
		t.Fatalf("an automatic start after the call ended = %v, want errMusicNeedsPlay", err)
	}
	r.prep.forget() // a failed start or a reset forgets the call but does not end it again or clear the end
	if !starter.CallEnded() {
		t.Fatal("forgetting the call cleared the call end")
	}
	if _, err := r.prep.take(explicitStartContext(t)); err != nil {
		t.Fatal(err)
	}
	if starter.CallEnded() {
		t.Fatal("a member's play that prepared a call did not clear the call end")
	}
	if (session.QueueStarter{}).CallEnded() {
		t.Fatal("a starter without a room reports an ended call")
	}
}
