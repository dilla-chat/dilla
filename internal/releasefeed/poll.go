package releasefeed

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"io"
	"log/slog"
	"math/big"
	"net/http"
	"strings"
	"time"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/desktopdownload"
)

const (
	// PollEvery is the interval between polls, before the jitter.
	PollEvery = 30 * time.Minute
	// maxJitter bounds the default jitter (preflight C3/S8).
	maxJitter = 3 * time.Minute
	// fetchTimeout bounds one poll's two requests together.
	fetchTimeout = 30 * time.Second
)

// Options configure a Poller.
type Options struct {
	// URL is the feed ([releases] feed_url); URL+".sig" is its signature. "" turns the poller off: Run returns at once.
	// Only an https:// URL is ever fetched.
	URL string
	// Keys verify the feed; nil is desktopdownload.PinnedKeys().
	Keys []ed25519.PublicKey
	// Client fetches; nil is a client with a timeout. Redirects are never followed.
	Client *http.Client
	// Clock drives the schedule and the verification time; nil is clock.System().
	Clock clock.Clock
	// Log receives outcome codes only, never the URL, a body or an error's text; nil discards.
	Log *slog.Logger
	// Active reports whether any community has the releases channel on and the Bot is enabled. The poller fetches only
	// when it reports true; nil, or an error, counts as false.
	Active func(context.Context) (bool, error)
	// OnFeed receives every verified feed, on the poller's goroutine. A failed or unverified fetch never reaches it.
	OnFeed func(context.Context, Feed)
	// Jitter is added to PollEvery before each poll. nil is one value drawn uniformly from [0, 3 min) with crypto/rand
	// when the Poller is built, so instances started together spread out; tests pass a fixed value.
	Jitter func() time.Duration
}

// Poller fetches and verifies the feed: once when Run starts (preflight R8: pending posts never wait PollEvery after
// a restart), then every PollEvery plus the jitter, and at once on Wake. A failed fetch is not retried: the next poll
// is the ordinary one.
type Poller struct {
	o    Options
	wake chan struct{}
}

// NewPoller returns a Poller over o, with its defaults filled in.
func NewPoller(o Options) *Poller {
	if o.Keys == nil {
		o.Keys = desktopdownload.PinnedKeys()
	}
	client := &http.Client{Timeout: fetchTimeout}
	if o.Client != nil {
		copied := *o.Client
		client = &copied
	}
	// GitHub Pages serves the feed itself: a redirect is refused, never followed to another host.
	client.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	o.Client = client
	if o.Clock == nil {
		o.Clock = clock.System()
	}
	if o.Log == nil {
		o.Log = slog.New(slog.DiscardHandler)
	}
	if o.Jitter == nil {
		j := defaultJitter()
		o.Jitter = func() time.Duration { return j }
	}
	return &Poller{o: o, wake: make(chan struct{}, 1)}
}

func defaultJitter() time.Duration {
	n, err := rand.Int(rand.Reader, big.NewInt(int64(maxJitter)))
	if err != nil {
		return 0
	}
	return time.Duration(n.Int64())
}

// Wake makes Run poll now instead of at its next time (T16 calls it when a community turns the channel on). It
// never blocks; wakes that arrive while one is pending collapse into it.
func (p *Poller) Wake() {
	select {
	case p.wake <- struct{}{}:
	default:
	}
}

// Run polls until ctx ends. With no URL it returns at once.
func (p *Poller) Run(ctx context.Context) {
	if p.o.URL == "" {
		return
	}
	for {
		p.poll(ctx)
		timer := p.o.Clock.NewTimer(PollEvery + p.o.Jitter())
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-timer.C():
		case <-p.wake:
			timer.Stop()
		}
	}
}

// Outcome codes, the only thing a poll logs.
const (
	outcomeOK          = "ok"
	outcomeInactive    = "inactive"
	outcomeCheckFailed = "active_check_failed"
	outcomeFetchFailed = "fetch_failed"
	outcomeUnverified  = "verify_failed"
)

func (p *Poller) poll(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	if p.o.Active == nil {
		p.log(ctx, slog.LevelDebug, outcomeInactive)
		return
	}
	active, err := p.o.Active(ctx)
	if err != nil {
		p.log(ctx, slog.LevelWarn, outcomeCheckFailed)
		return
	}
	if !active {
		p.log(ctx, slog.LevelDebug, outcomeInactive)
		return
	}
	feed, sig, err := p.fetch(ctx)
	if err != nil {
		if ctx.Err() == nil {
			p.log(ctx, slog.LevelWarn, outcomeFetchFailed)
		}
		return
	}
	verified, err := Verify(feed, sig, p.o.Keys, p.o.Clock.Now())
	if err != nil {
		p.log(ctx, slog.LevelWarn, outcomeUnverified)
		return
	}
	p.o.Log.LogAttrs(ctx, slog.LevelInfo, "releases feed polled",
		slog.String("outcome", outcomeOK), slog.Int("releases", len(verified.Releases)), slog.Int("skipped", verified.Skipped))
	if p.o.OnFeed != nil {
		p.o.OnFeed(ctx, verified)
	}
}

func (p *Poller) log(ctx context.Context, level slog.Level, outcome string) {
	p.o.Log.LogAttrs(ctx, level, "releases feed polled", slog.String("outcome", outcome))
}

func (p *Poller) fetch(ctx context.Context) (feed, sig []byte, err error) {
	ctx, cancel := context.WithTimeout(ctx, fetchTimeout)
	defer cancel()
	if feed, err = p.get(ctx, p.o.URL, MaxFeedBytes); err != nil {
		return nil, nil, err
	}
	if sig, err = p.get(ctx, p.o.URL+".sig", maxSignatureBytes); err != nil {
		return nil, nil, err
	}
	return feed, sig, nil
}

var errFetch = errors.New("releasefeed: fetch failed")

// get reads url, at most limit bytes. Its errors never carry the URL.
func (p *Poller) get(ctx context.Context, url string, limit int64) ([]byte, error) {
	if !strings.HasPrefix(url, "https://") {
		return nil, errFetch
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, errFetch
	}
	resp, err := p.o.Client.Do(req)
	if err != nil {
		return nil, errFetch
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, errFetch
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err != nil || int64(len(body)) > limit {
		return nil, errFetch
	}
	return body, nil
}
