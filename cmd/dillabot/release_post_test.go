//go:build linux

package main

// Task 18: the Bot posts the releases channel's notes (feed kind 12).

import (
	"context"
	"errors"
	"log/slog"
	"strings"
	"sync"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	botstrings "github.com/dilla-chat/dilla/internal/bot/strings"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
)

const releaseLink = "[Release page](https://github.com/dilla-chat/dilla/releases/tag/v1.2.3)"

// fakeReleaseSender models SendCoordinator: one real post per operation, and a repeat of the operation answers the
// first one's receipt (without the message id, as the real one does).
type fakeReleaseSender struct {
	mu      sync.Mutex
	posts   []service.ReleaseSendRequest // the real posts, in order
	calls   []service.ReleaseSendRequest // every call
	seen    map[id.ID]bool
	err     error // returned before anything is posted
	message id.ID
	// closeFirst closes the first n attempts of an operation, as the server closes a lost one: a closed attempt answers
	// closed on every repeat (it never clears), and only a successor can post.
	closeFirst uint32
	closed     map[releaseAttemptKey]bool
	terminal   bool // every send answers ErrSendTerminal (unknown after a restore)
}

type releaseAttemptKey struct {
	op      id.ID
	attempt uint32
}

func (f *fakeReleaseSender) Send(_ context.Context, req service.ReleaseSendRequest) (service.ReleaseSendResult, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls = append(f.calls, req)
	if f.err != nil {
		return service.ReleaseSendResult{}, f.err
	}
	if f.terminal {
		return service.ReleaseSendResult{}, service.ErrSendTerminal
	}
	key := releaseAttemptKey{req.OperationID, req.Attempt}
	if f.closed == nil {
		f.closed = map[releaseAttemptKey]bool{}
	}
	if req.Attempt < f.closeFirst {
		f.closed[key] = true
	}
	if f.closed[key] {
		return service.ReleaseSendResult{}, service.ErrReleaseNotAccepted
	}
	if f.seen == nil {
		f.seen = map[id.ID]bool{}
	}
	if f.seen[req.OperationID] {
		return service.ReleaseSendResult{}, nil
	}
	f.seen[req.OperationID] = true
	f.posts = append(f.posts, req)
	return service.ReleaseSendResult{MessageID: f.message}, nil
}

type confirmedRelease struct {
	channel id.ID
	tag     string
	event   uint64
}

type fakeReleaseConfirmer struct {
	mu      sync.Mutex
	got     []confirmedRelease
	givenUp []confirmedRelease // the posts confirmed with the given_up outcome (R11)
	fail    error
}

func (f *fakeReleaseConfirmer) ConfirmReleasePost(_ context.Context, _, channel id.ID, tag string, event uint64) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.fail != nil {
		return f.fail
	}
	f.got = append(f.got, confirmedRelease{channel, tag, event})
	return nil
}

func (f *fakeReleaseConfirmer) GiveUpReleasePost(_ context.Context, _, channel id.ID, tag string, event uint64) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.fail != nil {
		return f.fail
	}
	f.givenUp = append(f.givenUp, confirmedRelease{channel, tag, event})
	return nil
}

// failingStore is a state that refuses a transaction once failAt writes passed.
type failingStore struct {
	*voiceState
	writes, failAt int
}

func (s *failingStore) StateTransaction(ctx context.Context, tx id.ID, changes []native.StateChange) ([]uint64, error) {
	s.writes++
	if s.failAt > 0 && s.writes == s.failAt {
		return nil, errors.New("state unavailable")
	}
	return s.voiceState.StateTransaction(ctx, tx, changes)
}

func releaseFixture() (*releasePoster, *fakeReleaseSender, *fakeReleaseConfirmer, *voiceState) {
	state := newVoiceState(feedID(1))
	sender, confirm := &fakeReleaseSender{message: feedID(77)}, &fakeReleaseConfirmer{}
	return newReleasePoster(feedID(1), state, sender, confirm, func() time.Time { return time.Unix(1_800_000_000, 0) }), sender, confirm, state
}

func publishedEvent(title, body string) releaseEvent {
	return releaseEvent{Community: feedID(1), Channel: feedID(2), Event: 0, Kind: 0, Tag: "v1.2.3", Title: title, Body: body}
}

func runningEvent(title, body string) releaseEvent {
	ev := publishedEvent(title, body)
	ev.Event = 1
	return ev
}

func TestAPublishedReleaseIsPostedWithItsNotesAndLink(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	if err := p.post(t.Context(), publishedEvent("dilla 1.2.3", "- a fix\n- a feature")); err != nil {
		t.Fatal(err)
	}
	want := "# dilla 1.2.3\n\n- a fix\n- a feature\n\n" + releaseLink
	if len(sender.posts) != 1 || sender.posts[0].Text != want || sender.posts[0].ReplyTo != nil || sender.posts[0].Channel != feedID(2) {
		t.Fatalf("posts = %+v, want one post of %q", sender.posts, want)
	}
	if len(confirm.got) != 1 || confirm.got[0] != (confirmedRelease{feedID(2), "v1.2.3", 0}) {
		t.Fatalf("confirmed %+v, want the published post", confirm.got)
	}
}

func TestARunningReleaseRepliesToItsPublishPost(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	if err := p.post(t.Context(), publishedEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatal(err)
	}
	if err := p.post(t.Context(), runningEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatal(err)
	}
	if len(sender.posts) != 2 {
		t.Fatalf("posts = %d, want 2", len(sender.posts))
	}
	got := sender.posts[1]
	if got.Text != botstrings.ReleaseRunning("v1.2.3") || got.ReplyTo == nil || *got.ReplyTo != feedID(77) {
		t.Fatalf("running post = %q reply %v, want the running line as a reply to the publish post", got.Text, got.ReplyTo)
	}
	if len(confirm.got) != 2 || confirm.got[1].event != 1 {
		t.Fatalf("confirmed %+v, want both posts", confirm.got)
	}
}

func TestARunningReleaseWithNoPublishPostCarriesTheNotes(t *testing.T) {
	p, sender, _, _ := releaseFixture()
	if err := p.post(t.Context(), runningEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatal(err)
	}
	want := botstrings.ReleaseRunning("v1.2.3") + "\n\n# dilla 1.2.3\n\nnotes\n\n" + releaseLink
	if len(sender.posts) != 1 || sender.posts[0].Text != want || sender.posts[0].ReplyTo != nil {
		t.Fatalf("posts = %+v, want %q with no reply", sender.posts, want)
	}
}

func TestARunningReleaseTheFeedDoesNotListIsJustTheRunningLine(t *testing.T) {
	p, sender, _, _ := releaseFixture()
	if err := p.post(t.Context(), runningEvent("", "")); err != nil {
		t.Fatal(err)
	}
	if len(sender.posts) != 1 || sender.posts[0].Text != botstrings.ReleaseRunning("v1.2.3") {
		t.Fatalf("posts = %+v, want only the running line", sender.posts)
	}
}

func TestNotesOverTheLimitAreCutAtALineAndKeepTheLink(t *testing.T) {
	line := strings.Repeat("é", 49) + "\n" // 99 bytes with the newline, two bytes a rune
	body := strings.Repeat(line, 20_000/len(line)+1)[:20_000]
	for name, ev := range map[string]releaseEvent{"published": publishedEvent("dilla 1.2.3", body), "running": runningEvent("dilla 1.2.3", body)} {
		p, sender, _, _ := releaseFixture()
		if err := p.post(t.Context(), ev); err != nil {
			t.Fatal(err)
		}
		got := sender.posts[0].Text
		if len(got) > maxReleaseBody || !utf8.ValidString(got) {
			t.Fatalf("%s: %d bytes, valid %v; want at most %d and valid UTF-8", name, len(got), utf8.ValidString(got), maxReleaseBody)
		}
		tail := "\n\n" + botstrings.ReleaseCut() + "\n\n" + releaseLink
		if !strings.HasSuffix(got, tail) || strings.Count(got, "[Release page]") != 1 {
			t.Fatalf("%s: ends %q, want the cut line and one link", name, got[max(0, len(got)-150):])
		}
		kept := strings.TrimSuffix(got, tail)
		if !strings.HasSuffix(kept, "é") {
			t.Fatalf("%s: the cut is not at a line end: %q", name, kept[max(0, len(kept)-20):])
		}
	}
}

func TestACutInsideACodeFenceClosesTheFence(t *testing.T) {
	body := "```\n" + strings.Repeat("code line here\n", 2000) + "```"
	got := fitRelease("# t\n\n"+body, "\n\n"+releaseLink)
	if len(got) > maxReleaseBody || strings.Count(got, "```")%2 != 0 || !strings.HasSuffix(got, "\n\n"+botstrings.ReleaseCut()+"\n\n"+releaseLink) {
		t.Fatalf("cut text left a fence open or ran over: %d bytes, %d fences", len(got), strings.Count(got, "```"))
	}
}

func TestFitReleaseCutsAtARuneWhenThereIsNoLineBreak(t *testing.T) {
	// No line break at all: the cut falls inside the run of two-byte runes, so it must walk back to a rune start.
	got := fitRelease(strings.Repeat("é", 20_000), "\n\n"+releaseLink)
	tail := "\n\n" + botstrings.ReleaseCut() + "\n\n" + releaseLink
	kept := strings.TrimSuffix(got, tail)
	if len(got) > maxReleaseBody || !utf8.ValidString(got) || kept == got || len(kept) < 15_000 || strings.Trim(kept, "é") != "" {
		t.Fatalf("%d bytes, valid %v, kept %d bytes of runes", len(got), utf8.ValidString(got), len(kept))
	}
}

func TestACutInsideOtherFencesClosesThemToo(t *testing.T) {
	for name, fence := range map[string]string{"tilde": "~~~", "four backticks": "````", "indented": "   ```"} {
		closer := strings.TrimLeft(fence, " ")
		got := fitRelease("# t\n\n"+fence+"\n"+strings.Repeat("code line here\n", 2000), "\n\n"+releaseLink)
		if len(got) > maxReleaseBody {
			t.Fatalf("%s: %d bytes", name, len(got))
		}
		body := strings.TrimSuffix(got, "\n\n"+botstrings.ReleaseCut()+"\n\n"+releaseLink)
		if !strings.HasSuffix(body, "\n"+closer) {
			t.Fatalf("%s: the cut left the fence open: ...%q", name, body[max(0, len(body)-30):])
		}
	}
	// Fences that are not open at the cut are left alone, and a ``` inside a longer fence does not close it.
	if openFence("```x```\ntext") != "" || openFence("````\n```\n````") != "" || openFence("````\n```\ntext") != "\n````" {
		t.Fatal("fence tracking is wrong")
	}
	if openFence("    ```\ntext") != "" {
		t.Fatal("an indented code line was taken for a fence")
	}
}

func TestReleaseNotesNeverPingAnyone(t *testing.T) {
	member := "<@" + strings.Repeat("a", 32) + ">"
	body := "@everyone @here <@everyone> <@here> " + member + " [dilla-music:abc] [dilla-poll:1]"
	for name, ev := range map[string]releaseEvent{"published": publishedEvent("@everyone [dilla-music:x]", body), "running": runningEvent("@here", body)} {
		p, sender, _, _ := releaseFixture()
		if err := p.post(t.Context(), ev); err != nil {
			t.Fatal(err)
		}
		got := sender.posts[0].Text
		for _, token := range []string{"@everyone", "@here", "<@" + strings.Repeat("a", 32) + ">", "[dilla-"} {
			if strings.Contains(got, token) {
				t.Fatalf("%s: the post still carries %q: %q", name, token, got)
			}
		}
	}
}

func TestATagThatIsNotAPathIsEscapedInTheLink(t *testing.T) {
	ev := publishedEvent("t", "b")
	ev.Tag = "v1/../x y"
	if got := releaseText(ev); strings.Contains(got, ev.Tag) {
		t.Fatalf("text %q has the raw tag", got)
	}
	if got := releaseFooter("v1/../x y"); !strings.HasSuffix(got, "/tag/v1%2F..%2Fx%20y)") {
		t.Fatalf("footer = %q", got)
	}
}

// The first run posts and then loses the state write that records it; the Bot restarts and dillad hands the post over
// again. The same operation reaches the sender with the same frozen text, so the coordinator posts nothing twice, and
// the post is confirmed once.
func TestARestartMidPostNeverSendsTwice(t *testing.T) {
	state := &failingStore{voiceState: newVoiceState(feedID(1)), failAt: 2} // write 1 freezes the post, write 2 records it sent
	sender, confirm := &fakeReleaseSender{message: feedID(77)}, &fakeReleaseConfirmer{}
	now := func() time.Time { return time.Unix(1_800_000_000, 0) }
	first := newReleasePoster(feedID(1), state, sender, confirm, now)
	ev := publishedEvent("dilla 1.2.3", "notes")
	if err := first.post(t.Context(), ev); err == nil {
		t.Fatal("a lost state write after the send was not reported")
	}
	if len(confirm.got) != 0 {
		t.Fatalf("confirmed %+v before the post was recorded", confirm.got)
	}
	later := func() time.Time { return time.Unix(1_800_009_999, 0) }
	second := newReleasePoster(feedID(1), state, sender, confirm, later)
	if err := second.post(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	if len(sender.posts) != 1 || len(sender.calls) != 2 {
		t.Fatalf("posts %d calls %d, want one real post across two calls", len(sender.posts), len(sender.calls))
	}
	a, b := sender.calls[0], sender.calls[1]
	if a.OperationID != b.OperationID || a.OperationID != releaseOperationID(feedID(1), feedID(2), "v1.2.3", 0) ||
		a.Text != b.Text || a.OriginalNow != b.OriginalNow || a.OriginalNow != 1_800_000_000 {
		t.Fatalf("the repeat changed the operation, the text or the time: %+v %+v", a, b)
	}
	if len(confirm.got) != 1 {
		t.Fatalf("confirmed %d times, want once", len(confirm.got))
	}
	// A third delivery of a post already sent and confirmed neither posts nor asks the sender again.
	if err := second.post(t.Context(), ev); err != nil || len(sender.calls) != 2 {
		t.Fatalf("a settled post ran again: %v, %d calls", err, len(sender.calls))
	}
}

func TestTheBotConfirmsOnlyAFinalReceipt(t *testing.T) {
	for name, refuse := range map[string]error{
		"not a bot channel": service.ErrNeedsBotChannel,
		"not joined":        service.ErrBotNotJoined,
		"a failed send":     errors.New("transport"),
	} {
		p, sender, confirm, _ := releaseFixture()
		sender.err = refuse
		if err := p.post(t.Context(), publishedEvent("t", "b")); err == nil {
			t.Fatalf("%s: a refused send was reported as done", name)
		}
		if len(confirm.got) != 0 {
			t.Fatalf("%s: confirmed %+v without a final receipt", name, confirm.got)
		}
		// The refusal clears: the same post goes out, and only now is it confirmed.
		sender.err = nil
		if err := p.post(t.Context(), publishedEvent("t", "b")); err != nil || len(confirm.got) != 1 {
			t.Fatalf("%s: retry = %v, confirmed %d", name, err, len(confirm.got))
		}
	}
}

// The server closed attempt 0 (a lost POST). Repeating it can only be closed again, so the episode moves to attempt 1,
// which posts once and is confirmed once.
func TestAClosedReleasePostMovesToAFreshAttempt(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	sender.closeFirst = 1
	ev := publishedEvent("t", "b")
	if err := p.post(t.Context(), ev); err == nil || errors.Is(err, errReleaseGaveUp) {
		t.Fatalf("a closed attempt = %v, want a retryable error", err)
	}
	if len(confirm.got) != 0 || len(sender.posts) != 0 {
		t.Fatalf("a closed attempt posted %d, confirmed %d", len(sender.posts), len(confirm.got))
	}
	if err := p.post(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	if len(sender.posts) != 1 || sender.posts[0].Attempt != 1 || len(confirm.got) != 1 {
		t.Fatalf("posts %+v, confirmed %d; want one post as attempt 1 and one confirmation", sender.posts, len(confirm.got))
	}
	// The text and time stay the ones the first attempt froze.
	if sender.calls[0].Text != sender.calls[1].Text || sender.calls[0].OriginalNow != sender.calls[1].OriginalNow {
		t.Fatal("the successor changed the text or the time")
	}
	// A repeat of the settled post asks nobody again.
	if err := p.post(t.Context(), ev); err != nil || len(sender.calls) != 2 {
		t.Fatalf("settled post ran again: %v, %d calls", err, len(sender.calls))
	}
}

func TestSuccessorAttemptsAreBoundedAndThenGiveUp(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	sender.closeFirst = 1000
	ev := publishedEvent("t", "b")
	var last error
	for i := 0; i < releaseMaxAttempts; i++ {
		last = p.post(t.Context(), ev)
		if last == nil {
			t.Fatal("a closed attempt reported done")
		}
	}
	if !errors.Is(last, errReleaseGaveUp) || len(sender.calls) != releaseMaxAttempts {
		t.Fatalf("after %d closed attempts: %v, %d calls", releaseMaxAttempts, last, len(sender.calls))
	}
	if err := p.post(t.Context(), ev); !errors.Is(err, errReleaseGaveUp) || len(sender.calls) != releaseMaxAttempts {
		t.Fatalf("a given-up post ran again: %v, %d calls", err, len(sender.calls))
	}
	if len(confirm.got) != 0 || len(sender.posts) != 0 {
		t.Fatal("a given-up post was confirmed or posted")
	}
	// R11: dillad is told the post was given up, so it retires it instead of handing it over forever.
	want := confirmedRelease{ev.Channel, ev.Tag, ev.Event}
	if len(confirm.givenUp) == 0 || confirm.givenUp[0] != want {
		t.Fatalf("given up = %+v, want %+v", confirm.givenUp, want)
	}
}

func TestAnUnknownReceiptAfterARestoreIsGivenUp(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	sender.terminal = true
	if err := p.post(t.Context(), publishedEvent("t", "b")); !errors.Is(err, errReleaseGaveUp) {
		t.Fatalf("a terminal receipt = %v, want the post given up", err)
	}
	if len(confirm.got) != 0 {
		t.Fatal("a given-up post was confirmed")
	}
	if len(confirm.givenUp) != 1 {
		t.Fatalf("given up = %+v, want one give-up", confirm.givenUp)
	}
}

// R11: a give-up dillad did not take stays owed (a retryable error), and the next run tells it again without sending.
func TestAGiveUpDilladDidNotTakeIsToldAgain(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	sender.terminal = true
	confirm.fail = errors.New("dillad unreachable")
	ev := publishedEvent("t", "b")
	if err := p.post(t.Context(), ev); err == nil || errors.Is(err, errReleaseGaveUp) {
		t.Fatalf("an untold give-up = %v, want a retryable error", err)
	}
	confirm.fail = nil
	if err := p.post(t.Context(), ev); !errors.Is(err, errReleaseGaveUp) {
		t.Fatalf("the retry = %v, want the post given up", err)
	}
	if len(sender.calls) != 1 || len(confirm.givenUp) != 1 || len(confirm.got) != 0 {
		t.Fatalf("calls %d, given up %d, confirmed %d; want 1, 1, 0", len(sender.calls), len(confirm.givenUp), len(confirm.got))
	}
}

// R11: once the published post is given up, dillad hands over the running post held behind it, and the Bot posts it
// with the notes (nothing of them is in the channel) and confirms it.
func TestARunningPostAfterAGivenUpPublishedPostCarriesTheNotes(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	sender.terminal = true
	if err := p.post(t.Context(), publishedEvent("dilla 1.2.3", "notes")); !errors.Is(err, errReleaseGaveUp) {
		t.Fatalf("published = %v, want given up", err)
	}
	sender.terminal = false
	if err := p.post(t.Context(), runningEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatalf("running = %v", err)
	}
	if len(sender.posts) != 1 {
		t.Fatalf("posts = %d, want the running post", len(sender.posts))
	}
	post := sender.posts[0]
	if post.ReplyTo != nil || !strings.Contains(post.Text, "notes") || !strings.Contains(post.Text, "# dilla 1.2.3") {
		t.Fatalf("running post = %+v, want the notes and no reply", post)
	}
	if len(confirm.got) != 1 || confirm.got[0].event != 1 {
		t.Fatalf("confirmed = %+v, want the running post", confirm.got)
	}
}

// The publish post went out but its message id was lost (the crash window): the running post is only the running line,
// never the notes a second time.
func TestARunningReleaseWhoseNotesWerePostedDoesNotRepeatThem(t *testing.T) {
	p, sender, _, _ := releaseFixture()
	sender.message = id.ID{} // a replay that only found the receipt does not know the id
	if err := p.post(t.Context(), publishedEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatal(err)
	}
	if err := p.post(t.Context(), runningEvent("dilla 1.2.3", "notes")); err != nil {
		t.Fatal(err)
	}
	got := sender.posts[1]
	if got.Text != botstrings.ReleaseRunning("v1.2.3") || got.ReplyTo != nil {
		t.Fatalf("running post = %q, want only the running line", got.Text)
	}
}

func TestAFailedConfirmationIsRetriedWithoutPostingAgain(t *testing.T) {
	p, sender, confirm, _ := releaseFixture()
	confirm.fail = errors.New("dillad unreachable")
	if err := p.post(t.Context(), publishedEvent("t", "b")); err == nil {
		t.Fatal("a failed confirmation was reported as done")
	}
	confirm.fail = nil
	if err := p.post(t.Context(), publishedEvent("t", "b")); err != nil {
		t.Fatal(err)
	}
	if len(sender.calls) != 1 || len(confirm.got) != 1 {
		t.Fatalf("sender calls %d, confirmations %d, want one each", len(sender.calls), len(confirm.got))
	}
}

func TestTheOperationIDCoversCommunityChannelTagAndEvent(t *testing.T) {
	base := releaseOperationID(feedID(1), feedID(2), "v1", 0)
	for name, other := range map[string]id.ID{
		"community": releaseOperationID(feedID(9), feedID(2), "v1", 0),
		"channel":   releaseOperationID(feedID(1), feedID(9), "v1", 0),
		"tag":       releaseOperationID(feedID(1), feedID(2), "v2", 0),
		"event":     releaseOperationID(feedID(1), feedID(2), "v1", 1),
	} {
		if other == base {
			t.Fatalf("the %s is not part of the operation id", name)
		}
	}
	if base.IsZero() || releaseOperationID(feedID(1), feedID(2), "v1", 0) != base {
		t.Fatal("the operation id is zero or not deterministic")
	}
}

func TestAnUnknownEventKindIsStillSkipped(t *testing.T) {
	if gateway.BotEventRelease != feedRelease {
		t.Fatal("the Bot and dillad disagree on the release kind")
	}
	body := []any{feedID(1), feedID(2), uint64(1), uint64(0), "v1.2.3", "t", "b"}
	ev, err := decodeFeedEvent(botEventRaw(t, 12, body))
	if err != nil || ev.kind != feedRelease || ev.release.Tag != "v1.2.3" || ev.release.Event != 1 || ev.release.Channel != feedID(2) || ev.community != feedID(1) {
		t.Fatalf("kind 12 decoded as %+v, %v", ev.release, err)
	}
	for _, kind := range []uint64{13, 14, 99} {
		if _, err := decodeFeedEvent(botEventRaw(t, kind, body)); err == nil {
			t.Fatalf("kind %d decoded; an unknown kind must be refused so the feed skips it", kind)
		}
	}
	for name, bad := range map[string][]any{
		"short":      {feedID(1), feedID(2), uint64(1)},
		"event 2":    {feedID(1), feedID(2), uint64(2), uint64(0), "v1", "t", "b"},
		"kind 2":     {feedID(1), feedID(2), uint64(0), uint64(2), "v1", "t", "b"},
		"empty tag":  {feedID(1), feedID(2), uint64(0), uint64(0), "", "t", "b"},
		"zero chan":  {feedID(1), id.ID{}, uint64(0), uint64(0), "v1", "t", "b"},
		"tag as int": {feedID(1), feedID(2), uint64(0), uint64(0), uint64(5), "t", "b"},
		"long tag":   {feedID(1), feedID(2), uint64(0), uint64(0), strings.Repeat("v", 65), "t", "b"},
	} {
		if _, err := decodeFeedEvent(botEventRaw(t, 12, bad)); err == nil {
			t.Fatalf("a malformed kind 12 (%s) decoded", name)
		}
	}
}

// A kind 12 that arrives before the release handler is bound waits, and runs once a pass binds it: the feed
// acknowledged it, and dillad replays it only on the next snapshot.
func TestAReleaseThatArrivesBeforeTheHandlerRunsWhenItIsBound(t *testing.T) {
	f := newInstallationFeed(feedID(9), feedID(1), feedID(8), quietLogger(), func() {})
	f.Release(t.Context(), publishedEvent("t", "b"))
	f.Release(t.Context(), publishedEvent("t", "b")) // a snapshot's replay of the same post is one post
	if f.pendingReleases() != 1 {
		t.Fatalf("pending = %d, want the one post", f.pendingReleases())
	}
	var mu sync.Mutex
	var ran []releaseEvent
	f.setDeps(feedDeps{release: func(_ context.Context, ev releaseEvent) error {
		mu.Lock()
		defer mu.Unlock()
		ran = append(ran, ev)
		return nil
	}})
	waitFor(t, "the post ran and left the queue", 5*time.Second, func() bool { return f.pendingReleases() == 0 })
	mu.Lock()
	defer mu.Unlock()
	if len(ran) != 1 || ran[0].Tag != "v1.2.3" {
		t.Fatalf("ran %+v, want the one post", ran)
	}
}

// A refused post stays queued and goes again on a kick; a published post goes before a running one.
func TestARefusedReleaseStaysQueuedAndPublishedGoesFirst(t *testing.T) {
	f := newInstallationFeed(feedID(9), feedID(1), feedID(8), quietLogger(), func() {})
	var mu sync.Mutex
	var order []uint64
	refuse := true
	f.setDeps(feedDeps{release: func(_ context.Context, ev releaseEvent) error {
		mu.Lock()
		defer mu.Unlock()
		if refuse {
			return service.ErrNeedsBotChannel
		}
		order = append(order, ev.Event)
		return nil
	}})
	f.Release(t.Context(), runningEvent("t", "b"))
	f.Release(t.Context(), publishedEvent("t", "b"))
	waitFor(t, "both refused once", 5*time.Second, func() bool {
		f.mu.Lock()
		defer f.mu.Unlock()
		tries := 0
		for _, r := range f.releases {
			tries += r.tries
		}
		return tries >= 2
	})
	if f.pendingReleases() != 2 {
		t.Fatalf("pending = %d, a refused post must stay", f.pendingReleases())
	}
	mu.Lock()
	refuse = false
	mu.Unlock()
	time.Sleep(releaseRetryMin + 100*time.Millisecond)
	f.kickReleases(true)
	waitFor(t, "both posted", 10*time.Second, func() bool { return f.pendingReleases() == 0 })
	mu.Lock()
	defer mu.Unlock()
	if len(order) != 2 || order[0] != 0 || order[1] != 1 {
		t.Fatalf("order = %v, want published (0) before running (1)", order)
	}
}

// A post that went through logs one Info line, so the log tells a sent post from a stuck one. It carries the feature
// and the tries only: no id, tag, title or text.
func TestASentReleaseLogsOneLineWithoutDetail(t *testing.T) {
	logs := &lockedLog{}
	f := newInstallationFeed(feedID(9), feedID(1), feedID(8), slog.New(slog.NewTextHandler(logs, nil)), func() {})
	now := time.Unix(1_800_000_000, 0)
	f.now = func() time.Time { return now }
	answers := []error{service.ErrBotNotJoined, nil}
	f.setDeps(feedDeps{release: func(context.Context, releaseEvent) error {
		err := answers[0]
		answers = answers[1:]
		return err
	}})
	ev := publishedEvent("Secret title", "secret body")
	f.mu.Lock()
	f.releases[releaseOperationID(ev.Community, ev.Channel, ev.Tag, ev.Event)] = &pendingRelease{ev: ev}
	f.mu.Unlock()

	f.runReleases(t.Context())
	if logs.count("bot release post sent") != 0 || logs.count("bot release post waiting") != 1 {
		t.Fatalf("after a refusal: log %q, want one waiting line and no sent line", logs.String())
	}
	now = now.Add(time.Hour)
	f.runReleases(t.Context())
	if f.pendingReleases() != 0 {
		t.Fatalf("pending = %d, want the post confirmed", f.pendingReleases())
	}
	if logs.count("bot release post sent") != 1 {
		t.Fatalf("log %q, want one sent line", logs.String())
	}
	for _, line := range strings.Split(strings.TrimSpace(logs.String()), "\n") {
		if !strings.Contains(line, "bot release post sent") {
			continue
		}
		if !strings.Contains(line, "level=INFO") || !strings.Contains(line, "feature=releases") {
			t.Fatalf("sent line %q, want Info with feature=releases", line)
		}
		for _, leak := range []string{"v1.2.3", "Secret title", "secret body", feedID(1).String(), feedID(2).String(), feedID(8).String(), feedID(9).String(), "event=", "community", "channel"} {
			if strings.Contains(line, leak) {
				t.Fatalf("sent line %q carries %q", line, leak)
			}
		}
	}
}

// A post the server closed without accepting (the poster's not_accepted: the Bot sealed it at an epoch the group has
// moved past, 422 E_COMMIT_INVALID) asks for a pass of the installation, whose membership sync catches the group up,
// before its next try; a retry without it is sealed at the same stale epoch (bot-fix-review M-4). Other refusals ask for
// none: the Bot not yet in the group or the group busy are not cured by a sync.
func TestAStaleEpochReleaseRefusalSyncsBeforeRetrying(t *testing.T) {
	for _, tc := range []struct {
		name   string
		refuse error
		passes int
	}{
		{name: "not accepted", refuse: service.ErrReleaseNotAccepted, passes: 1},
		{name: "not joined", refuse: service.ErrBotNotJoined},
		{name: "group busy", refuse: service.ErrGroupBusy},
	} {
		t.Run(tc.name, func(t *testing.T) {
			passes := 0
			f := newInstallationFeed(feedID(9), feedID(1), feedID(8), quietLogger(), func() { passes++ })
			now := time.Unix(1_800_000_000, 0)
			f.now = func() time.Time { return now }
			answers := []error{tc.refuse, nil}
			passesAtRetry := -1
			f.setDeps(feedDeps{release: func(context.Context, releaseEvent) error {
				if len(answers) == 1 {
					passesAtRetry = passes
				}
				err := answers[0]
				answers = answers[1:]
				return err
			}})
			ev := publishedEvent("Title", "body")
			f.mu.Lock()
			f.releases[releaseOperationID(ev.Community, ev.Channel, ev.Tag, ev.Event)] = &pendingRelease{ev: ev}
			f.mu.Unlock()

			f.runReleases(t.Context())
			now = now.Add(time.Hour)
			f.runReleases(t.Context())
			if passesAtRetry != tc.passes || passes != tc.passes {
				t.Fatalf("passes asked before the retry = %d (in all %d), want %d", passesAtRetry, passes, tc.passes)
			}
			if f.pendingReleases() != 0 {
				t.Fatalf("pending = %d, want the retried post confirmed", f.pendingReleases())
			}
		})
	}
}
