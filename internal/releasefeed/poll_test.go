package releasefeed_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/releasefeed"
)

// timerClock is a fake clock that reports every timer the poller arms. The poller arms its next timer only after a
// poll has finished, so a test that has received a timer knows every count it reads is settled, without sleeping.
type timerClock struct {
	*clock.Fake
	armed chan time.Duration
}

func (c timerClock) NewTimer(d time.Duration) clock.Timer {
	t := c.Fake.NewTimer(d)
	c.armed <- d
	return t
}

// feedServer serves the fixture over TLS and counts the feed fetches. failing makes it answer 500.
type feedServer struct {
	srv     *httptest.Server
	fetches atomic.Int32
	failing atomic.Bool
}

func newFeedServer(t *testing.T) *feedServer {
	t.Helper()
	feed, sig, _ := fixture(t)
	s := &feedServer{}
	s.srv = httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if s.failing.Load() {
			http.Error(w, "down", http.StatusInternalServerError)
			if r.URL.Path == "/releases/releases.json" {
				s.fetches.Add(1)
			}
			return
		}
		switch r.URL.Path {
		case "/releases/releases.json":
			s.fetches.Add(1)
			_, _ = w.Write(feed)
		case "/releases/releases.json.sig":
			_, _ = w.Write(sig)
		default:
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(s.srv.Close)
	return s
}

func (s *feedServer) url() string { return s.srv.URL + "/releases/releases.json" }

type harness struct {
	clk    timerClock
	server *feedServer
	active atomic.Bool
	checks atomic.Int32
	mu     sync.Mutex
	feeds  []releasefeed.Feed
	logs   *bytes.Buffer
	poller *releasefeed.Poller
	cancel context.CancelFunc
	done   chan struct{}
}

const testJitter = 90 * time.Second

func newHarness(t *testing.T, active bool, edit func(*releasefeed.Options)) *harness {
	t.Helper()
	h := &harness{
		clk:    timerClock{Fake: clock.NewFake(fixtureSigned.Add(time.Hour)), armed: make(chan time.Duration, 64)},
		server: newFeedServer(t),
		logs:   &bytes.Buffer{},
		done:   make(chan struct{}),
	}
	h.active.Store(active)
	o := releasefeed.Options{
		URL:    h.server.url(),
		Keys:   []ed25519.PublicKey{throwawayPublic(t)},
		Client: h.server.srv.Client(),
		Clock:  h.clk,
		Log:    slog.New(slog.NewTextHandler(h.logs, &slog.HandlerOptions{Level: slog.LevelDebug})),
		Active: func(context.Context) (bool, error) {
			h.checks.Add(1)
			return h.active.Load(), nil
		},
		OnFeed: func(_ context.Context, f releasefeed.Feed) {
			h.mu.Lock()
			defer h.mu.Unlock()
			h.feeds = append(h.feeds, f)
		},
		Jitter: func() time.Duration { return testJitter },
	}
	if edit != nil {
		edit(&o)
	}
	h.poller = releasefeed.NewPoller(o)
	ctx, cancel := context.WithCancel(context.Background())
	h.cancel = cancel
	go func() {
		defer close(h.done)
		h.poller.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		select {
		case <-h.done:
		case <-time.After(10 * time.Second):
			t.Error("Run did not return after its context ended")
		}
	})
	return h
}

// next waits for the poller to arm its next timer and returns the timer's duration.
func (h *harness) next(t *testing.T) time.Duration {
	t.Helper()
	select {
	case d := <-h.clk.armed:
		return d
	case <-time.After(10 * time.Second):
		t.Fatal("the poller armed no timer")
		return 0
	}
}

func (h *harness) feedCount() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.feeds)
}

// R8: Run polls once as it starts, so a restart does not leave pending posts waiting for PollEvery.
func TestThePollerFetchesOnceAtStart(t *testing.T) {
	h := newHarness(t, true, nil)
	h.next(t)
	if n := h.server.fetches.Load(); n != 1 {
		t.Fatalf("%d fetches at start, want 1", n)
	}
	if h.feedCount() != 1 {
		t.Fatalf("OnFeed ran %d times, want 1", h.feedCount())
	}
	h.mu.Lock()
	got := h.feeds[0]
	h.mu.Unlock()
	if len(got.Releases) != 4 || got.Releases[0].Tag != "desktop-gpui-v0.2.0-alpha.14" {
		t.Fatalf("OnFeed got %+v", got.Releases)
	}
}

func TestThePollerSleepsWhileNoCommunityIsOn(t *testing.T) {
	h := newHarness(t, false, nil)
	for range 5 {
		if d := h.next(t); d != releasefeed.PollEvery+testJitter {
			t.Fatalf("the next check is in %v", d)
		}
		h.clk.Advance(releasefeed.PollEvery + testJitter)
	}
	h.next(t)
	if n := h.server.fetches.Load(); n != 0 {
		t.Fatalf("%d fetches while no community has the channel on", n)
	}
	if n := h.checks.Load(); n != 6 {
		t.Fatalf("Active was asked %d times, want 6", n)
	}
	if h.feedCount() != 0 {
		t.Fatal("OnFeed ran with nothing fetched")
	}
	// Turned on, the next poll fetches.
	h.active.Store(true)
	h.clk.Advance(releasefeed.PollEvery + testJitter)
	h.next(t)
	if n := h.server.fetches.Load(); n != 1 {
		t.Fatalf("%d fetches once active, want 1", n)
	}
}

func TestThePollerFetchesEveryThirtyMinutesWhileActive(t *testing.T) {
	if releasefeed.PollEvery != 30*time.Minute {
		t.Fatalf("PollEvery = %v", releasefeed.PollEvery)
	}
	h := newHarness(t, true, nil)
	for want := int32(1); want <= 4; want++ {
		if d := h.next(t); d != 30*time.Minute+testJitter {
			t.Fatalf("poll %d: the next poll is in %v, want 30m plus the jitter", want, d)
		}
		if n := h.server.fetches.Load(); n != want {
			t.Fatalf("%d fetches, want %d", n, want)
		}
		h.clk.Advance(30*time.Minute + testJitter)
	}
	h.next(t)
	if h.feedCount() != 5 {
		t.Fatalf("OnFeed ran %d times, want 5", h.feedCount())
	}
}

func TestAFailedFetchWaitsForTheNextPoll(t *testing.T) {
	h := newHarness(t, true, nil)
	h.next(t) // the first poll succeeded
	h.server.failing.Store(true)
	h.clk.Advance(releasefeed.PollEvery + testJitter)
	// No retry: the failed poll arms the ordinary next poll, and fetched once.
	if d := h.next(t); d != releasefeed.PollEvery+testJitter {
		t.Fatalf("after a failure the next poll is in %v", d)
	}
	if n := h.server.fetches.Load(); n != 2 {
		t.Fatalf("%d fetches, want 2 (no retry)", n)
	}
	if h.feedCount() != 1 {
		t.Fatalf("OnFeed ran %d times, want 1", h.feedCount())
	}
	h.server.failing.Store(false)
	h.clk.Advance(releasefeed.PollEvery + testJitter)
	h.next(t)
	if n := h.server.fetches.Load(); n != 3 || h.feedCount() != 2 {
		t.Fatalf("after recovery: %d fetches, %d feeds", n, h.feedCount())
	}
}

// A feed that does not verify is a failed poll: OnFeed is not called.
func TestAFeedThatDoesNotVerifyIsNeverHandedOn(t *testing.T) {
	h := newHarness(t, true, func(o *releasefeed.Options) { o.Keys = []ed25519.PublicKey{make(ed25519.PublicKey, 32)} })
	h.next(t)
	if n := h.server.fetches.Load(); n != 1 || h.feedCount() != 0 {
		t.Fatalf("%d fetches, %d feeds handed on", n, h.feedCount())
	}
}

func TestWakePollsNow(t *testing.T) {
	h := newHarness(t, false, nil)
	h.next(t)
	h.active.Store(true)
	h.poller.Wake()
	if d := h.next(t); d != releasefeed.PollEvery+testJitter {
		t.Fatalf("after a wake the next poll is in %v", d)
	}
	if n := h.server.fetches.Load(); n != 1 {
		t.Fatalf("%d fetches after Wake, want 1", n)
	}
	// Wakes sent while the poller is busy collapse into one more poll; Wake never blocks.
	for range 10 {
		h.poller.Wake()
	}
	h.next(t)
	if n := h.server.fetches.Load(); n < 2 || n > 3 {
		t.Fatalf("ten wakes fetched %d times in all, want 2 or 3", n)
	}
}

func TestThePollerNeverLogsTheURLOrABody(t *testing.T) {
	h := newHarness(t, true, nil)
	h.next(t)
	h.server.failing.Store(true)
	h.clk.Advance(releasefeed.PollEvery + testJitter)
	h.next(t)
	h.cancel()
	<-h.done
	out := h.logs.String()
	if out == "" {
		t.Fatal("the poller logged no outcome")
	}
	host := strings.TrimPrefix(h.server.srv.URL, "https://")
	for _, secret := range []string{h.server.srv.URL, host, "releases.json", "What\u2019s new", "launch", "down"} {
		if strings.Contains(out, secret) {
			t.Errorf("the log holds %q:\n%s", secret, out)
		}
	}
	for _, code := range []string{"outcome=ok", "outcome=fetch_failed"} {
		if !strings.Contains(out, code) {
			t.Errorf("the log lacks %q:\n%s", code, out)
		}
	}
}

func TestAPlainHTTPURLIsNeverFetched(t *testing.T) {
	var hits atomic.Int32
	plain := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { hits.Add(1) }))
	defer plain.Close()
	h := newHarness(t, true, func(o *releasefeed.Options) { o.URL = plain.URL + "/releases/releases.json"; o.Client = nil })
	h.next(t)
	if hits.Load() != 0 || h.feedCount() != 0 {
		t.Fatalf("an http:// feed was fetched %d times", hits.Load())
	}
}

func TestARedirectIsNotFollowed(t *testing.T) {
	target := newFeedServer(t)
	redirecting := httptest.NewTLSServer(http.RedirectHandler(target.url(), http.StatusFound))
	defer redirecting.Close()
	h := newHarness(t, true, func(o *releasefeed.Options) {
		o.URL = redirecting.URL + "/releases/releases.json"
		o.Client = redirecting.Client()
	})
	h.next(t)
	if target.fetches.Load() != 0 || h.feedCount() != 0 {
		t.Fatal("a redirect was followed")
	}
}

func TestAnEmptyURLNeverPolls(t *testing.T) {
	p := releasefeed.NewPoller(releasefeed.Options{
		Active: func(context.Context) (bool, error) { t.Error("Active asked with the feature off"); return true, nil },
	})
	done := make(chan struct{})
	go func() { p.Run(context.Background()); close(done) }()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatal("Run with no URL did not return")
	}
	p.Wake() // harmless
}

// C3/S8: the default jitter is drawn once, from crypto/rand, in [0, 3 min).
func TestTheDefaultJitterIsUnderThreeMinutes(t *testing.T) {
	seen := map[time.Duration]bool{}
	for range 8 {
		h := newHarness(t, false, func(o *releasefeed.Options) { o.Jitter = nil })
		d := h.next(t)
		if d < releasefeed.PollEvery || d >= releasefeed.PollEvery+3*time.Minute {
			t.Fatalf("the next poll is in %v", d)
		}
		h.clk.Advance(d)
		if again := h.next(t); again != d {
			t.Fatalf("one poller's jitter changed from %v to %v", d-releasefeed.PollEvery, again-releasefeed.PollEvery)
		}
		seen[d] = true
	}
	if len(seen) < 2 {
		t.Fatal("eight pollers drew the same jitter")
	}
}
