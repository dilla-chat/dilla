package media

import (
	"context"
	"errors"
	"io"
	"slices"
	"sync"
	"time"

	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/pion/webrtc/v4/pkg/media"
)

// LiveOpusFeed is one music publication's sample source across queued tracks (#214): the tracks' providers are
// attached in order, and the feed hands out the head's samples until it ends, then the next one's, in the same call.
// The publication, its RTP stream and its SFrame sender stay the same across a switch: a receiver sees one stream whose
// counters carry on, with no new SSRC, decoder or replay window per track.
//
// With nothing attached the feed hands out the silent frame, so LiveKit's writer keeps its pace (a writer blocked in
// NextSample would burst the audio it waited for). A paused head plays silence as the provider does, and holds the
// tracks behind it. Like any SampleProvider it is read by one writer at a time.
type LiveOpusFeed struct {
	mu      sync.Mutex
	sources []*LiveOpusProvider // the head first
	closed  bool
	// inflight is the head whose NextSample is running; cancel ends that call (a detach or Close).
	inflight *LiveOpusProvider
	cancel   context.CancelFunc
	// playedOut is the in-flight head that was detached after it played to its end (its provider drained): the last
	// sample its call took is still handed out (gpui13 round 2).
	playedOut *LiveOpusProvider

	// last is the source that handed out the previous sample, at lastAt, after handed samples of its own.
	last     *LiveOpusProvider
	lastAt   time.Time
	handed   int
	detached bool // last was detached rather than played to its end
	onSwitch func(FeedSwitch)
}

// FeedSwitch is one move of a feed from a source to the next: the wall time the old source's last sample was handed
// out, the time the new source's first one was, how many samples the old source handed out, and whether it was
// detached (a skip, stop or pause of a draining track) rather than played to its end.
type FeedSwitch struct {
	Ended    time.Time
	Started  time.Time
	Samples  int
	Detached bool
}

var _ lksdk.SampleProvider = (*LiveOpusFeed)(nil)

// NewLiveOpusFeed is an empty, open feed.
func NewLiveOpusFeed() *LiveOpusFeed { return &LiveOpusFeed{} }

// OnSwitch reports every switch to report, on a goroutine of its own (never on the writer's path).
func (f *LiveOpusFeed) OnSwitch(report func(FeedSwitch)) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.onSwitch = report
}

// Attach queues p behind the sources already attached. A closed feed refuses it.
func (f *LiveOpusFeed) Attach(p *LiveOpusProvider) error {
	if p == nil {
		return ErrInvalidLiveOpusSample
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.closed {
		return ErrLiveOpusClosed
	}
	if !slices.Contains(f.sources, p) {
		f.sources = append(f.sources, p)
	}
	return nil
}

// Detach removes p, a source whose owner saw it end on its own, at once; a head blocked waiting for its encoder is woken
// so the next source takes over. Detaching a source that is not attached does nothing.
//
// When p played to its end (its provider drained: input closed, last sample taken), the detach is not a cut: its owner
// detaches it once it drained, which can come before the writer has booked its last sample or read its EOF. That last
// sample, already taken from the provider, is still handed out after Detach returns, and the switch is not reported
// as a cut. Otherwise (p did not play out) Detach is Cut: once it returns no sample of p is handed out any more.
func (f *LiveOpusFeed) Detach(p *LiveOpusProvider) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.detachLocked(p)
}

// Cut removes p at once as a cut (a skip, stop or pause of a draining track), whatever its provider holds: once it
// returns no sample of p is handed out any more, and the switch is reported as a cut. A provider whose input a stop
// closed first can look played out; Cut never takes it for one.
func (f *LiveOpusFeed) Cut(p *LiveOpusProvider) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.cutLocked(p)
}

func (f *LiveOpusFeed) detachLocked(p *LiveOpusProvider) { f.removeLocked(p, playedOut(p)) }

func (f *LiveOpusFeed) cutLocked(p *LiveOpusProvider) { f.removeLocked(p, false) }

// removeLocked removes p; ended keeps its in-flight last sample and reports no cut.
func (f *LiveOpusFeed) removeLocked(p *LiveOpusProvider, ended bool) {
	if f.last == p && slices.Contains(f.sources, p) && !ended {
		f.detached = true // cut before its end
	}
	f.sources = slices.DeleteFunc(f.sources, func(s *LiveOpusProvider) bool { return s == p })
	if f.inflight == p {
		if ended {
			f.playedOut = p // its call returns at once: the last sample, or its EOF
		} else {
			if f.playedOut == p {
				f.playedOut = nil
			}
			if f.cancel != nil {
				f.cancel()
			}
		}
	}
}

// playedOut reports a provider whose input closed and whose last sample was taken.
func playedOut(p *LiveOpusProvider) bool {
	select {
	case <-p.Drained():
		return true
	default:
		return false
	}
}

// Close ends the feed: the writer's next NextSample is io.EOF, and nothing can be attached any more. The attached
// providers are left as they are (their owners close them). A played-out track's last sample that the writer's call
// already took (Detach) still goes out first: that call returns it, the next one io.EOF. Its stream closes the feed
// when that track held its last reference, so the track's final audio is not lost to the close.
func (f *LiveOpusFeed) Close() error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.closeLocked()
	return nil
}

func (f *LiveOpusFeed) closeLocked() {
	f.closed = true
	f.sources = nil // a played-out in-flight head stays in playedOut: its call hands out the sample it took
	if f.cancel != nil {
		f.cancel()
	}
}

func (f *LiveOpusFeed) NextSample(ctx context.Context) (media.Sample, error) {
	for {
		if err := ctx.Err(); err != nil {
			return media.Sample{}, err
		}
		f.mu.Lock()
		if f.closed {
			f.mu.Unlock()
			return media.Sample{}, io.EOF
		}
		if len(f.sources) == 0 {
			f.mu.Unlock()
			return media.Sample{Data: append([]byte(nil), silentOpusFrame[:]...), Duration: LiveOpusSampleDuration}, nil
		}
		head := f.sources[0]
		callCtx, cancel := context.WithCancel(ctx)
		f.inflight, f.cancel = head, cancel
		f.mu.Unlock()

		sample, err := head.NextSample(callCtx)
		cancel()

		f.mu.Lock()
		f.inflight, f.cancel = nil, nil
		attached := !f.closed && len(f.sources) > 0 && f.sources[0] == head
		lastOfPlayedOut := f.playedOut == head // even once closed: its last sample goes out before the EOF
		if f.playedOut == head {
			f.playedOut = nil
		}
		switch {
		case (attached || lastOfPlayedOut) && err == nil:
			report := f.handOutLocked(head)
			f.mu.Unlock()
			if report != nil {
				go report()
			}
			return sample, nil
		case attached && errors.Is(err, io.EOF):
			// The head played to its end: the next source takes over in this same call.
			f.sources = f.sources[1:]
		}
		f.mu.Unlock()
		// A cut head (its sample, if any, is dropped) or an ended one: try the next source.
	}
}

// handOutLocked books a sample of head and returns the switch report it makes, if any. Paused silence counts as a
// sample of head: the switch is when the next track's first sample is handed out.
func (f *LiveOpusFeed) handOutLocked(head *LiveOpusProvider) func() {
	now := time.Now()
	var report func()
	if f.last != head {
		if f.last != nil && f.onSwitch != nil {
			s, on := FeedSwitch{Ended: f.lastAt, Started: now, Samples: f.handed, Detached: f.detached}, f.onSwitch
			report = func() { on(s) }
		}
		f.last, f.handed, f.detached = head, 0, false
	}
	f.handed++
	f.lastAt = now
	return report
}

func (f *LiveOpusFeed) OnBind() error   { return nil }
func (f *LiveOpusFeed) OnUnbind() error { return nil }
