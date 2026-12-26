//go:build linux

package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os/exec"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/livekit"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/music/session"
	"github.com/dilla-chat/dilla/internal/bot/music/youtube"
	"github.com/dilla-chat/dilla/internal/bot/native"
	botstrings "github.com/dilla-chat/dilla/internal/bot/strings"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

type runtimeRoundTripper func(*http.Request) (*http.Response, error)

func (f runtimeRoundTripper) RoundTrip(request *http.Request) (*http.Response, error) {
	return f(request)
}

type runtimeCalls struct {
	call      client.Call
	err       error
	channel   id.ID
	starts    int
	startHook func()
}

func (c *runtimeCalls) StartCall(_ context.Context, channel id.ID) (client.Call, error) {
	c.channel = channel
	c.starts++
	if c.startHook != nil {
		c.startHook()
	}
	return c.call, c.err
}

func TestYouTubeQueueStarterRejectsUnsupportedProvider(t *testing.T) {
	community, channel := id.New(), id.New()
	calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: id.New(), LiveKitURL: "wss://media.example", Token: "token"}}
	starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: calls,
		YouTubePCM: unavailableYouTubeSource{err: youtube.ErrRunnerRequired}, Encoder: runtimeEncoder{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
	if err != nil {
		t.Fatal(err)
	}
	_, err = starter.OptionsFor(context.Background(), music.Track{Provider: music.Provider("unsupported"), CanonicalID: "unsupported:track"})
	if err == nil || calls.starts != 0 {
		t.Fatalf("Unsupported provider fell through to YouTube runtime: error=%v calls=%d", err, calls.starts)
	}
}

type runtimeEpochs struct{}

func (runtimeEpochs) CallMediaEpoch(context.Context, id.ID) (native.CallMediaEpoch, error) {
	return native.CallMediaEpoch{}, nil
}

type runtimeBoundEpochSource struct{ binding native.Binding }

func (n *runtimeBoundEpochSource) Binding() native.Binding { return n.binding }
func (*runtimeBoundEpochSource) CallMediaEpoch(context.Context, id.ID) (native.CallMediaEpoch, error) {
	return native.CallMediaEpoch{}, errors.New("unused")
}

type runtimePCM struct{}

func (runtimePCM) Start(context.Context, string) (io.ReadCloser, error) {
	return nil, errors.New("unused")
}

type runtimeEncoder struct{}

func (runtimeEncoder) Start(context.Context, io.ReadCloser) (session.Encoder, error) {
	return nil, errors.New("unused")
}

type runtimePublisher struct{}

func (runtimePublisher) Start(context.Context, client.Call, id.ID, livekit.EpochSource, session.Encoder) (session.Publisher, error) {
	return nil, errors.New("unused")
}

type liveRuntimePCM struct{}

func (liveRuntimePCM) Start(context.Context, string) (io.ReadCloser, error) {
	return io.NopCloser(strings.NewReader("bounded test PCM")), nil
}

type liveRuntimeEncoder struct {
	done chan struct{}
	once sync.Once
}

func (e *liveRuntimeEncoder) Done() <-chan struct{} { return e.done }
func (*liveRuntimeEncoder) Wait() error             { return nil }
func (e *liveRuntimeEncoder) Close() error          { e.once.Do(func() { close(e.done) }); return nil }

type liveRuntimeEncoderStarter struct{}

func (liveRuntimeEncoderStarter) Start(context.Context, io.ReadCloser) (session.Encoder, error) {
	return &liveRuntimeEncoder{done: make(chan struct{})}, nil
}

type liveRuntimePublisher struct {
	done chan struct{}
}

func (p *liveRuntimePublisher) Done() <-chan struct{} { return p.done }
func (*liveRuntimePublisher) Wait() error             { return nil }
func (p *liveRuntimePublisher) Close() error          { return nil }

type liveRuntimePublisherStarter struct {
	mu     sync.Mutex
	starts map[id.ID]int
}

func (p *liveRuntimePublisherStarter) Start(_ context.Context, call client.Call, _ id.ID, _ livekit.EpochSource, _ session.Encoder) (session.Publisher, error) {
	p.mu.Lock()
	p.starts[call.CallID]++
	p.mu.Unlock()
	return &liveRuntimePublisher{done: make(chan struct{})}, nil
}

type runtimeStateNative struct {
	mu      sync.Mutex
	binding native.Binding
	rows    map[string]native.StateValue
	closed  bool
}

func (n *runtimeStateNative) Binding() native.Binding { return n.binding }
func (n *runtimeStateNative) Close() error {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.closed = true
	return nil
}
func (n *runtimeStateNative) StateGet(_ context.Context, _ uint64, key []byte) (native.StateValue, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	return n.rows[string(key)], nil
}
func (n *runtimeStateNative) StateTransaction(_ context.Context, _ id.ID, changes []native.StateChange) ([]uint64, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	for _, c := range changes {
		if n.rows[string(c.Key)].Revision != c.ExpectedRevision {
			return nil, persistence.ErrConflict
		}
	}
	revisions := make([]uint64, len(changes))
	for i, c := range changes {
		revisions[i] = c.ExpectedRevision + 1
		n.rows[string(c.Key)] = native.StateValue{Revision: revisions[i], Value: append([]byte(nil), c.Value...)}
	}
	return revisions, nil
}

func TestMusicSnapshotBridgeRejectsStaleAndMissingSessions(t *testing.T) {
	community, channel := id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	starter := unavailableMusicQueueStarter()
	supervisor, err := newMusicSupervisor(context.Background(), channel, store, starter)
	if err != nil {
		t.Fatal(err)
	}
	runtime := &musicQueueRuntime{community: community, store: store, supervisors: map[id.ID]*music.Supervisor{channel: supervisor}}
	next, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{{ID: "one", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "One", RequesterID: "member"}}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.Save(context.Background(), channel, 0, next); err != nil {
		t.Fatal(err)
	}
	next, err = music.Apply(next, next.Revision, music.Operation{Kind: music.OpResume})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := store.Save(context.Background(), channel, 1, next)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runtime.ApplyPersistedSnapshot(context.Background(), channel, saved.State, saved.Revision-1, false); !errors.Is(err, music.ErrRevisionConflict) {
		t.Fatalf("stale bridge error = %v, want revision conflict", err)
	}
	if _, err := runtime.ApplyPersistedSnapshot(context.Background(), id.New(), saved.State, saved.Revision, false); err == nil {
		t.Fatal("missing session was accepted")
	}
	if got := runtime.supervisors[channel]; got != supervisor {
		t.Fatal("failed refresh replaced the current supervisor")
	}
}

func TestMusicSnapshotCommitCallbackRefreshesPausedMetadataAndToleratesMissingRuntime(t *testing.T) {
	installation, community, channel := id.New(), id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	queues, err := restoreMusicSupervisors(context.Background(), community, []client.Channel{{ID: channel, CommunityID: community, Kind: musicVoiceChannelKind}}, store, unavailableMusicQueueStarter())
	if err != nil {
		t.Fatal(err)
	}
	registry := &musicQueueRegistry{runtimes: map[id.ID]*retainedMusicRuntime{installation: {community: community, queues: queues, native: n}}}
	defer registry.Close()
	next, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpPause})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := store.Save(context.Background(), channel, 0, next)
	if err != nil {
		t.Fatal(err)
	}
	callback := musicSnapshotCommitCallback(registry, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if _, err := callback(context.Background(), installation, community, channel, saved.State, saved.Revision, false); err != nil {
		t.Fatal(err)
	}
	if state := queues.supervisors[channel].State(); state.Revision != saved.Revision || !state.Paused {
		t.Fatalf("retained state=%+v, want paused revision %d", state, saved.Revision)
	}
	// Reconcile may tear down a runtime between the commit and this callback.
	// The caller logs that condition; the committed snapshot remains for later restore.
	_, _ = musicSnapshotCommitCallback(nil, slog.New(slog.NewTextHandler(io.Discard, nil)))(context.Background(), installation, community, channel, saved.State, saved.Revision, false)
}

func TestMusicSnapshotBridgeRefreshesChannelsConcurrentlyAndClosesOnTeardown(t *testing.T) {
	community := id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	starter := unavailableMusicQueueStarter()
	channels := []id.ID{id.New(), id.New()}
	committed := make(map[id.ID]music.State, len(channels))
	runtime := &musicQueueRuntime{community: community, store: store, supervisors: map[id.ID]*music.Supervisor{}}
	for _, channel := range channels {
		s, err := newMusicSupervisor(context.Background(), channel, store, starter)
		if err != nil {
			t.Fatal(err)
		}
		runtime.supervisors[channel] = s
		state, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{{ID: channel.String(), Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "One", RequesterID: "member"}}})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := store.Save(context.Background(), channel, 0, state); err != nil {
			t.Fatal(err)
		}
		state, err = music.Apply(state, state.Revision, music.Operation{Kind: music.OpResume})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(context.Background(), channel, 1, state)
		if err != nil {
			t.Fatal(err)
		}
		committed[channel] = saved.State
	}
	installation := id.New()
	registry := &musicQueueRegistry{runtimes: map[id.ID]*retainedMusicRuntime{installation: {community: community, queues: runtime, native: n}}}
	var wg sync.WaitGroup
	errCh := make(chan error, len(channels))
	for _, channel := range channels {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_, err := registry.ApplyPersistedSnapshot(context.Background(), installation, community, channel, committed[channel], 2, false)
			errCh <- err
		}()
	}
	wg.Wait()
	close(errCh)
	for err := range errCh {
		if err != nil {
			t.Fatal(err)
		}
	}
	for _, channel := range channels {
		if state := runtime.supervisors[channel].State(); state.Revision != 2 || state.Paused || state.Current == nil {
			t.Fatalf("channel %s refreshed to %#v; want persisted revision 2 adopted without starting", channel, state)
		}
	}
	if err := registry.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := registry.ApplyPersistedSnapshot(context.Background(), installation, community, channels[0], music.InitialState(), 2, false); err == nil {
		t.Fatal("bridge after teardown was accepted")
	}
}

func TestMusicLiveResumeStartsOnlyItsRoomAfterPausedRestart(t *testing.T) {
	community := id.New()
	installation := id.New()
	channels := []id.ID{id.New(), id.New()}
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	committed := make(map[id.ID]music.State, len(channels))
	for _, channel := range channels {
		track := music.Track{ID: channel.String(), Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "Track", RequesterID: "member"}
		queued, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{track}})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(context.Background(), channel, 0, queued)
		if err != nil {
			t.Fatal(err)
		}
		_ = saved // The process will restart at this persisted queue revision.
	}
	publishers := &liveRuntimePublisherStarter{starts: map[id.ID]int{}}
	starterFor := func(channel id.ID) (session.QueueStarter, error) {
		return session.QueueStarter{OptionsFor: func(_ context.Context, track music.Track) (session.Options, error) {
			if track.ID != channel.String() {
				return session.Options{}, errors.New("track crossed voice channel")
			}
			group := id.New()
			return session.Options{Community: community, Channel: channel, Provider: music.ProviderYouTube, Track: track.CanonicalID,
				Call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://example.invalid", Token: "test"}, Group: group,
				PCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{}, Publisher: publishers, Epochs: runtimeEpochs{}}, nil
		}}, nil
	}
	queues, err := restoreMusicSupervisorsWithStarterFactory(context.Background(), community,
		[]client.Channel{{ID: channels[0], CommunityID: community, Kind: musicVoiceChannelKind}, {ID: channels[1], CommunityID: community, Kind: musicVoiceChannelKind}}, store, starterFor)
	if err != nil {
		t.Fatal(err)
	}
	defer queues.Close()
	for _, channel := range channels {
		if state := queues.supervisors[channel].State(); !state.Paused {
			t.Fatalf("restart did not restore channel %s paused: %+v", channel, state)
		}
	}
	if len(publishers.starts) != 0 {
		t.Fatalf("restart started publishers: %v", publishers.starts)
	}
	for _, channel := range channels {
		loaded, err := store.Load(context.Background(), channel)
		if err != nil {
			t.Fatal(err)
		}
		playing, err := music.Apply(loaded.State, loaded.Revision, music.Operation{Kind: music.OpResume})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(context.Background(), channel, loaded.Revision, playing)
		if err != nil {
			t.Fatal(err)
		}
		committed[channel] = saved.State
		if _, err := queues.ApplyPersistedSnapshot(context.Background(), channel, saved.State, saved.Revision, true); err != nil {
			t.Fatal(err)
		}
		liveState, liveRevision, err := queues.CurrentState(context.Background(), channel)
		if err != nil || liveRevision != saved.Revision || liveState.Paused {
			t.Fatalf("live runtime state=%+v revision=%d err=%v; want unpaused committed revision %d", liveState, liveRevision, err, saved.Revision)
		}
	}
	publishers.mu.Lock()
	if publishers.starts[channels[0]] != 1 || publishers.starts[channels[1]] != 1 {
		t.Fatalf("per-room publisher starts=%v", publishers.starts)
	}
	publishers.mu.Unlock()
	paused, err := music.Apply(committed[channels[0]], committed[channels[0]].Revision, music.Operation{Kind: music.OpPause})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := store.Save(context.Background(), channels[0], committed[channels[0]].Revision, paused)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := queues.ApplyPersistedSnapshot(context.Background(), channels[0], saved.State, saved.Revision, false); err != nil {
		t.Fatal(err)
	}
	if state := queues.supervisors[channels[0]].State(); !state.Paused {
		t.Fatalf("paused room state=%+v", state)
	}
	if state := queues.supervisors[channels[1]].State(); state.Paused {
		t.Fatalf("pause crossed into other room: %+v", state)
	}
}

func TestNewMusicQueueStarterResolvesTrackToRoomCallAndProvider(t *testing.T) {
	channel, community, group := id.New(), id.New(), id.New()
	calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://relay.example", Token: "call-token"}}
	youtubePCM := runtimePCM{}
	starter, err := newMusicQueueStarter(musicRuntimeDeps{
		Community: community, Calls: calls, YouTubePCM: youtubePCM,
		Encoder: runtimeEncoder{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{},
		Channel: channel, Lifetime: time.Minute,
	})
	if err != nil {
		t.Fatal(err)
	}
	track := music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"}
	o, err := starter.OptionsFor(context.Background(), track)
	if err != nil {
		t.Fatal(err)
	}
	if calls.starts != 0 {
		t.Fatal("inert options touched call")
	}
	o.Call, err = o.PrepareCall(session.WithExplicitStart(context.Background()))
	o.Group = o.Call.GroupID
	if err != nil {
		t.Fatal(err)
	}
	if calls.channel != channel {
		t.Fatalf("call channel = %s, want %s", calls.channel, channel)
	}
	if _, ok := o.PCM.(session.YouTubePCM); !ok {
		t.Fatalf("YouTube PCM adapter type = %T", o.PCM)
	}
	if o.Community != community || o.Channel != channel || o.Provider != music.ProviderYouTube || o.Track != track.CanonicalID || o.Group != group || o.Call.CallID != calls.call.CallID || o.Epochs == nil || o.Encoder == nil || o.Publisher == nil {
		t.Fatalf("incomplete runtime options: %#v", o)
	}
}

func TestMusicQueueStarterJoinsCallGroupBeforeMintingCallCredentials(t *testing.T) {
	channel, community, group := id.New(), id.New(), id.New()
	calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://relay.example", Token: "call-token"}}
	order := []string{}
	calls.startHook = func() { order = append(order, "start-call") }
	joinErr := errors.New("call group join failed")
	starter, err := newMusicQueueStarter(musicRuntimeDeps{
		Community: community, Channel: channel, Calls: calls,
		JoinCallGroup: func(context.Context) error { order = append(order, "join-group"); return joinErr },
		YouTubePCM:    runtimePCM{}, Encoder: runtimeEncoder{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute,
	})
	if err != nil {
		t.Fatal(err)
	}
	o, err := starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"})
	if err == nil {
		_, err = o.PrepareCall(session.WithExplicitStart(context.Background()))
	}
	if !errors.Is(err, joinErr) {
		t.Fatalf("OptionsFor error = %v, want call-group join error", err)
	}
	if calls.starts != 0 || len(order) != 1 || order[0] != "join-group" {
		t.Fatalf("call credentials were requested before successful group join: starts=%d order=%v", calls.starts, order)
	}

	order = nil
	starter, err = newMusicQueueStarter(musicRuntimeDeps{
		Community: community, Channel: channel, Calls: calls,
		JoinCallGroup: func(context.Context) error { order = append(order, "join-group"); return nil },
		YouTubePCM:    runtimePCM{}, Encoder: runtimeEncoder{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute,
	})
	if err != nil {
		t.Fatal(err)
	}
	o, err = starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"})
	if err == nil {
		_, err = o.PrepareCall(session.WithExplicitStart(context.Background()))
	}
	if err != nil {
		t.Fatal(err)
	}
	if len(order) != 2 || order[0] != "join-group" || order[1] != "start-call" {
		t.Fatalf("call-group join/start order = %v", order)
	}
}

func TestNewMusicQueueStarterRejectsMissingProviderConfiguration(t *testing.T) {
	_, err := newMusicQueueStarter(musicRuntimeDeps{})
	if err == nil {
		t.Fatal("expected missing runtime configuration to be rejected")
	}
}

func TestMusicQueueStarterIsolatesUnavailableProvider(t *testing.T) {
	channel, community, group := id.New(), id.New(), id.New()
	calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://relay.example", Token: "call-token"}}
	starter, err := newMusicQueueStarter(musicRuntimeDeps{
		Community: community, Channel: channel, Calls: calls, YouTubePCM: runtimePCM{},
		Encoder: runtimeEncoder{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute,
	})
	if err != nil {
		t.Fatalf("YouTube-only configuration rejected: %v", err)
	}
	_, err = starter.OptionsFor(context.Background(), music.Track{Provider: music.Provider("unsupported"), CanonicalID: "unsupported:track"})
	if err == nil {
		t.Fatal("Unsupported provider request succeeded")
	}
	if calls.channel != (id.ID{}) {
		t.Fatal("unavailable provider triggered a call before failing closed")
	}
	if _, err := starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "https://www.youtube.com/watch?v=abcdefghijk"}); err != nil {
		t.Fatalf("configured YouTube provider unavailable: %v", err)
	}
}

func TestInstallationYouTubeStarterUsesScopedCallAndNativeMediaDependencies(t *testing.T) {
	installation, community, channel, group, instance := id.New(), id.New(), id.New(), id.New(), id.New()
	calls := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/cbor")
		var response any
		switch r.URL.Path {
		case "/v1/instance":
			response = []any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}, instance, uint64(1), "chat.example", uint64(0), []any{uint64(0)}, uint64(1), id.New(), make([]byte, 32)}
		case "/v1/channels/" + channel.String() + "/calls":
			calls++
			if r.Method != http.MethodPost || r.Header.Get("Authorization") != "Bearer installation-session" {
				t.Errorf("call request = %s %s auth=%q", r.Method, r.URL.Path, r.Header.Get("Authorization"))
			}
			response = []any{channel, group, "wss://media.example/rtc", "short-lived-call-secret", []any{}, []any{uint64(64000), uint64(1000000), uint64(1)}}
		default:
			t.Errorf("unexpected endpoint %s", r.URL.Path)
			http.NotFound(w, r)
			return
		}
		body, err := cborx.Marshal(response)
		if err != nil {
			t.Error(err)
			return
		}
		_, _ = w.Write(body)
	}))
	defer server.Close()
	api, err := client.New(client.Config{BaseURL: server.URL, InstanceID: instance, AllowLoopbackHTTP: true, HTTPClient: server.Client()})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := api.Discover(context.Background()); err != nil {
		t.Fatal(err)
	}
	callSession, err := api.Session("installation-session")
	if err != nil {
		t.Fatal(err)
	}
	epochs := &runtimeBoundEpochSource{binding: native.Binding{Instance: instance, Community: community, Installation: installation}}
	starter, err := newInstallationYouTubeQueueStarter(instance, installation, community, channel, callSession, epochs)
	if err != nil {
		t.Fatal(err)
	}
	options, err := starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"})
	if err != nil {
		t.Fatal(err)
	}
	options.Call, err = options.PrepareCall(session.WithExplicitStart(context.Background()))
	options.Group = options.Call.GroupID
	if err != nil {
		t.Fatal(err)
	}
	if calls != 1 || options.Call.CallID != channel || options.Call.GroupID != group || options.Call.Token != "short-lived-call-secret" {
		t.Fatalf("scoped call credentials = %#v; calls=%d", options.Call, calls)
	}
	pcm, ok := options.PCM.(session.YouTubePCM)
	if !ok {
		t.Fatalf("YouTube PCM = %T", options.PCM)
	}
	// Task 18 wiring: the source is this community's view of the one warm backend, or, on a host without the
	// sandbox tools, a source that refuses every start. Never the per-request PCMStarter.
	switch source := pcm.Source.(type) {
	case *youtube.OwnedStreams:
	case unavailableYouTubeSource:
		if source.err == nil {
			t.Fatal("an unavailable YouTube source must carry its reason")
		}
	default:
		t.Fatalf("YouTube source = %T, want the community's warm-backend view", pcm.Source)
	}
	encoder, ok := options.Encoder.(session.RuntimeEncoder)
	if !ok || encoder.Config.Capacity != 50 {
		t.Fatalf("encoder = %#v", options.Encoder)
	}
	if _, ok := options.Publisher.(session.RetainedLiveKitPublisher); !ok || options.Epochs != epochs {
		t.Fatalf("publisher/epoch dependencies = %#v", options)
	}

	badEpochs := &runtimeBoundEpochSource{binding: native.Binding{Instance: instance, Community: community, Installation: id.New()}}
	if _, err := newInstallationYouTubeQueueStarter(instance, installation, community, channel, callSession, badEpochs); err == nil {
		t.Fatal("cross-installation native epoch source was accepted")
	}
	badInstanceEpochs := &runtimeBoundEpochSource{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}}
	if _, err := newInstallationYouTubeQueueStarter(instance, installation, community, channel, callSession, badInstanceEpochs); err == nil {
		t.Fatal("cross-instance native epoch source was accepted")
	}
	otherAPI, err := client.New(client.Config{BaseURL: server.URL, InstanceID: id.New(), AllowLoopbackHTTP: true, HTTPClient: server.Client()})
	if err != nil {
		t.Fatal(err)
	}
	otherSession, err := otherAPI.Session("other-instance-session")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := newInstallationYouTubeQueueStarter(instance, installation, community, channel, otherSession, epochs); err == nil {
		t.Fatal("cross-instance call session was accepted")
	}
	if calls != 1 {
		t.Fatalf("binding rejection made an HTTP call, count=%d", calls)
	}
}

func TestMusicQueueStarterRejectsCallForDifferentChannel(t *testing.T) {
	calls := &runtimeCalls{call: client.Call{CallID: id.New(), GroupID: id.New(), LiveKitURL: "wss://relay.example", Token: "token"}}
	starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: id.New(), Channel: id.New(), Calls: calls, YouTubePCM: runtimePCM{}, Encoder: runtimeEncoder{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
	if err != nil {
		t.Fatal(err)
	}
	options, err := starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "https://www.youtube.com/watch?v=abcdefghijk"})
	if err == nil {
		_, err = options.PrepareCall(session.WithExplicitStart(context.Background()))
	}
	if err == nil {
		t.Fatal("expected mismatched call group to be rejected")
	}
}

func TestNewMusicSupervisorRestoresPersistedStateWithoutStartingAudio(t *testing.T) {
	channel, community := id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	initial, err := store.Load(context.Background(), channel)
	if err != nil {
		t.Fatal(err)
	}
	queued, err := music.Apply(initial.State, initial.Revision, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{{ID: "track-1", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "Track", RequesterID: "member"}}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.Save(context.Background(), channel, initial.Revision, queued); err != nil {
		t.Fatal(err)
	}
	playing, err := music.Apply(queued, queued.Revision, music.Operation{Kind: music.OpResume})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.Save(context.Background(), channel, queued.Revision, playing); err != nil {
		t.Fatal(err)
	}

	starts := 0
	starter := session.QueueStarter{OptionsFor: func(context.Context, music.Track) (session.Options, error) {
		starts++
		return session.Options{}, errors.New("must not resolve track during restore")
	}}
	supervisor, err := newMusicSupervisor(context.Background(), channel, store, starter)
	if err != nil {
		t.Fatal(err)
	}
	defer supervisor.Close()
	if starts != 0 {
		t.Fatalf("restore resolved/started %d tracks, want none", starts)
	}
	state := supervisor.State()
	if !state.Paused || state.Current == nil || state.Current.ID != "track-1" {
		t.Fatalf("restored state=%+v, want current track retained but paused", state)
	}
}

func TestRestoreMusicSupervisorsCreatesPausedVoiceQueuesOnly(t *testing.T) {
	community := id.New()
	voice, textChannel := id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	starts := 0
	queues, err := restoreMusicQueuesIfEnabled(context.Background(), community, botMusicCapability, func(context.Context, id.ID) ([]client.Channel, error) {
		return []client.Channel{
			{ID: voice, CommunityID: community, Kind: 1},
			{ID: textChannel, CommunityID: community, Kind: 0},
		}, nil
	}, n, session.QueueStarter{OptionsFor: func(context.Context, music.Track) (session.Options, error) {
		starts++
		return session.Options{}, errors.New("provider must stay unavailable during restore")
	}})
	if err != nil {
		t.Fatal(err)
	}
	defer queues.Close()
	if queues.Len() != 1 || queues.supervisors[voice] == nil {
		t.Fatalf("restored supervisors = %d, want only voice channel %s", queues.Len(), voice)
	}
	if !queues.supervisors[voice].State().Paused || starts != 0 {
		t.Fatalf("restored queue paused=%v provider starts=%d, want paused and zero starts", queues.supervisors[voice].State().Paused, starts)
	}
}

func TestUnavailableMusicQueueStarterFailsClosed(t *testing.T) {
	_, err := unavailableMusicQueueStarter().OptionsFor(context.Background(), music.Track{
		Provider: music.ProviderYouTube, CanonicalID: "https://www.youtube.com/watch?v=abcdefghijk",
	})
	if !errors.Is(err, errMusicPCMUnavailable) {
		t.Fatalf("unavailable provider error = %v, want %v", err, errMusicPCMUnavailable)
	}
}

func TestMusicRuntimeWithoutApprovedCapabilityDoesNotLoadOrRestore(t *testing.T) {
	loads := 0
	runtime, err := restoreMusicQueuesIfEnabled(context.Background(), id.New(), 1<<1, func(context.Context, id.ID) ([]client.Channel, error) {
		loads++
		return nil, nil
	}, nil, unavailableMusicQueueStarter())
	if err != nil {
		t.Fatal(err)
	}
	if runtime != nil || loads != 0 {
		t.Fatalf("runtime=%v inventory loads=%d; disabled music capability must skip restoration", runtime, loads)
	}
}

func TestMusicQueueRegistryRetainsSupervisorsUntilCapabilityIsDisabled(t *testing.T) {
	community, installation, voice := id.New(), id.New(), id.New()
	nativeClient := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	registry := newMusicQueueRegistry()
	channels := []client.Channel{{ID: voice, CommunityID: community, Kind: musicVoiceChannelKind}}
	owned, err := registry.Reconcile(context.Background(), installation, community, botMusicCapability, channels, nativeClient, unavailableMusicQueueStarter())
	if err != nil || !owned {
		t.Fatalf("first reconcile owned=%v err=%v, want ownership transfer", owned, err)
	}
	first := registry.runtimes[installation].queues.supervisors[voice]
	owned, err = registry.Reconcile(context.Background(), installation, community, botMusicCapability, channels, &runtimeStateNative{binding: nativeClient.binding, rows: map[string]native.StateValue{}}, unavailableMusicQueueStarter())
	if err != nil || owned {
		t.Fatalf("second reconcile owned=%v err=%v, want retained native client", owned, err)
	}
	if got := registry.runtimes[installation].queues.supervisors[voice]; got != first {
		t.Fatal("supervisor was reconstructed between polling iterations")
	}
	if got := registry.Native(installation, community); got != nativeClient {
		t.Fatal("reconcile did not expose the retained native client for reuse")
	}
	currentNative := &runtimeStateNative{binding: nativeClient.binding, rows: map[string]native.StateValue{}}
	owned, err = registry.Reconcile(context.Background(), installation, community, 0, channels, currentNative, unavailableMusicQueueStarter())
	if err != nil || owned {
		t.Fatalf("disabled reconcile owned=%v err=%v, want no ownership transfer", owned, err)
	}
	if !nativeClient.closed {
		t.Fatal("retained native client was not closed on capability loss")
	}
	if currentNative.closed {
		t.Fatal("caller-owned native client was closed by disabled reconcile")
	}
	if _, err := registry.ApplyPersistedSnapshot(context.Background(), installation, community, voice, music.InitialState(), 0, false); err == nil {
		t.Fatal("snapshot bridge remained available after capability loss")
	}
	if _, err := first.Apply(context.Background(), first.State().Revision, music.Operation{Kind: music.OpPause}); !errors.Is(err, music.ErrSupervisorClosed) {
		t.Fatalf("supervisor after capability loss error=%v, want closed", err)
	}
}

func TestMusicQueueRegistryClosesRuntimesForRemovedInstallations(t *testing.T) {
	community, installation, voice := id.New(), id.New(), id.New()
	nativeClient := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	registry := newMusicQueueRegistry()
	_, err := registry.Reconcile(context.Background(), installation, community, botMusicCapability, []client.Channel{{ID: voice, CommunityID: community, Kind: musicVoiceChannelKind}}, nativeClient, unavailableMusicQueueStarter())
	if err != nil {
		t.Fatal(err)
	}
	if err := registry.RetainOnly(nil); err != nil {
		t.Fatal(err)
	}
	if !nativeClient.closed || len(registry.runtimes) != 0 {
		t.Fatalf("removed installation cleanup closed=%v retained=%d", nativeClient.closed, len(registry.runtimes))
	}
}

func TestMusicSupervisorSyncFailureKeepsNativeHelperUsableForOtherInteractions(t *testing.T) {
	community, installation, voiceA, voiceB := id.New(), id.New(), id.New(), id.New()
	nativeClient := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	registry := newMusicQueueRegistry()
	channels := []client.Channel{{ID: voiceA, CommunityID: community, Kind: musicVoiceChannelKind}}
	if _, err := registry.Reconcile(context.Background(), installation, community, botMusicCapability, channels, nativeClient, unavailableMusicQueueStarter()); err != nil {
		t.Fatal(err)
	}

	channels = append(channels, client.Channel{ID: voiceB, CommunityID: community, Kind: musicVoiceChannelKind})
	if _, err := registry.Reconcile(context.Background(), installation, community, botMusicCapability, channels, nativeClient, session.QueueStarter{}); err == nil {
		t.Fatal("supervisor sync succeeded with unavailable music dependencies")
	}
	if nativeClient.closed {
		t.Fatal("music sync failure closed the helper needed by non-music interactions")
	}
	if got := registry.Native(installation, community); got != nativeClient {
		t.Fatal("music sync failure discarded the live helper")
	}
	if _, err := nativeClient.StateGet(context.Background(), 0, []byte("still-live")); err != nil {
		t.Fatalf("native helper unusable after music failure: %v", err)
	}
	if _, ok := registry.QueueStore(installation, community); ok {
		t.Fatal("failed music runtime retained an interaction queue store")
	}
	if _, err := registry.Reconcile(context.Background(), installation, community, botMusicCapability, channels, nativeClient, unavailableMusicQueueStarter()); err != nil {
		t.Fatalf("music runtime did not recover on a later reconcile: %v", err)
	}
	if _, ok := registry.QueueStore(installation, community); !ok {
		t.Fatal("successful later reconcile did not restore the music queue store")
	}
}

func TestMusicQueueOwnsSeparateRetainedConnectionsPerChannel(t *testing.T) {
	community := id.New()
	var pools []*livekit.Pool
	var starters []session.QueueStarter
	for range 2 {
		channel, group := id.New(), id.New()
		starter, err := newMusicQueueStarter(musicRuntimeDeps{
			Community: community, Channel: channel,
			Calls:      &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://relay.example", Token: "call-token"}},
			YouTubePCM: runtimePCM{}, Encoder: runtimeEncoder{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute,
		})
		if err != nil {
			t.Fatal(err)
		}
		defer starter.Close()
		options, err := starter.OptionsFor(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"})
		if err != nil {
			t.Fatal(err)
		}
		publisher, ok := options.Publisher.(session.RetainedLiveKitPublisher)
		if !ok || publisher.Pool == nil || starter.ResetConnection == nil || starter.CloseConnection == nil {
			t.Fatal("missing owned connection lifecycle")
		}
		pools = append(pools, publisher.Pool)
		starters = append(starters, starter)
	}
	if pools[0] == pools[1] {
		t.Fatal("channels share a retained connection")
	}
	if err := starters[0].Close(); err != nil {
		t.Fatal(err)
	}
	if err := pools[0].Reset(); err == nil {
		t.Fatal("closed owner allowed reconnect")
	}
	if err := pools[1].Reset(); err != nil {
		t.Fatalf("closing one channel affected another: %v", err)
	}
}

func TestPrivateCommandHelperSurvivesMusicDisableAndClosesOnInstallationRemoval(t *testing.T) {
	for _, musicEnabled := range []bool{false, true} {
		name := "without music"
		if musicEnabled {
			name = "after music capability loss"
		}
		t.Run(name, func(t *testing.T) {
			community, installation := id.New(), id.New()
			source := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
			registry := newMusicQueueRegistry()
			t.Cleanup(func() { _ = registry.Close() })
			if musicEnabled {
				if _, err := registry.Reconcile(t.Context(), installation, community, botMusicCapability, []client.Channel{{ID: id.New(), CommunityID: community, Kind: musicVoiceChannelKind}}, source, unavailableMusicQueueStarter()); err != nil {
					t.Fatal(err)
				}
			}
			if err := registry.RetainInteractions(installation, community, source); err != nil {
				t.Fatal(err)
			}
			if _, err := registry.Reconcile(t.Context(), installation, community, 0, nil, source, unavailableMusicQueueStarter()); err != nil {
				t.Fatal(err)
			}
			if err := registry.DisableMusic(installation); err != nil {
				t.Fatal(err)
			}
			if source.closed || registry.Native(installation, community) != source {
				t.Fatal("disabling music stopped the helper needed by private commands")
			}
			if _, ok := registry.QueueStore(installation, community); ok {
				t.Fatal("music queue store available without music capability")
			}
			if err := registry.RetainOnly(nil); err != nil {
				t.Fatal(err)
			}
			if !source.closed || registry.Native(installation, community) != nil {
				t.Fatal("removed installation retained its command helper")
			}
		})
	}
}

type eofRuntimePublisherStarter struct{ publisher *liveRuntimePublisher }

func (p eofRuntimePublisherStarter) Start(context.Context, client.Call, id.ID, livekit.EpochSource, session.Encoder) (session.Publisher, error) {
	return p.publisher, nil
}

func TestAutomaticPlaybackFailureLogsOnce(t *testing.T) {
	community, channel := id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewJSONHandler(&logs, nil)))
	defer slog.SetDefault(previous)
	publisher := &liveRuntimePublisher{done: make(chan struct{})}
	calls := 0
	starter := session.QueueStarter{OptionsFor: func(context.Context, music.Track) (session.Options, error) {
		calls++
		if calls > 1 {
			return session.Options{}, &youtube.ProcessError{Cause: youtube.ErrExtractFailed, Stderr: "[youtube] [redacted]: failed"}
		}
		group := id.New()
		return session.Options{Community: community, Channel: channel, Provider: music.ProviderYouTube, Track: "abcdefghijk",
			Call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://example.invalid", Token: "test"}, Group: group,
			PCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{}, Publisher: eofRuntimePublisherStarter{publisher}, Epochs: runtimeEpochs{}}, nil
	}}
	supervisor, err := newMusicSupervisor(t.Context(), channel, store, starter)
	if err != nil {
		t.Fatal(err)
	}
	defer supervisor.Close()
	tracks := []music.Track{{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "A", RequesterID: "member"}, {ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", Title: "B", RequesterID: "member"}}
	state, err := supervisor.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := supervisor.Apply(t.Context(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	close(publisher.done)
	deadline := time.Now().Add(time.Second)
	for !supervisor.State().Paused && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
	}
	if !supervisor.State().Paused {
		t.Fatal("automatic startup failure did not pause queue")
	}
	if strings.Count(logs.String(), `"msg":"bot music playback start failed"`) != 1 || strings.Count(logs.String(), `"msg":"bot music playback ended"`) != 1 {
		t.Fatalf("logs=%s", logs.String())
	}
}

// The line for a queue's next track that would not start carries the failure's kind and yt-dlp's exit status, and nothing
// yt-dlp wrote. This logger has no redactor.
func TestAnAutomaticPlaybackFailureIsLoggedByItsKind(t *testing.T) {
	var logs bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewJSONHandler(&logs, nil)))
	defer slog.SetDefault(previous)
	process := &youtube.ProcessError{Cause: youtube.ErrExtractFailed, Stderr: "ERROR: Private title: https://youtu.be/abcdefghijk", ExitCode: 3}
	exited := exec.CommandContext(t.Context(), "/bin/sh", "-c", "echo Private title >&2; exit 4").Run()
	for _, tc := range []struct {
		err  error
		want string
	}{
		{process, `"error":"extract_failed","exit_status":3`},
		{&music.StartError{Stage: "provider_pcm", Cause: process}, `"class":"pcm_start","error":"pcm_start","exit_status":3`},
		{fmt.Errorf("Private title: %w", exited), `"error":"exit_4","exit_status":4`},
		{&client.APIError{Status: http.StatusBadGateway}, `"error":"http_502","exit_status":0`},
		// The Bot's own store and its helper, by the helper's word for them.
		{fmt.Errorf("Private title: %w", &helper.StatusError{Status: 6}), `"error":"status_busy","exit_status":0`},
		{fmt.Errorf("Private title: %w", &helper.StatusError{Status: 4}), `"error":"status_conflict","exit_status":0`},
		{fmt.Errorf("Private title: %w", helper.ErrClosed), `"error":"closed","exit_status":0`},
		{fmt.Errorf("Private title: %w", music.ErrQueueFull), `"error":"queue_full","exit_status":0`},
		{errors.New("Private title"), `"error":"unknown","exit_status":0`},
	} {
		logs.Reset()
		logAutomaticPlaybackFailure(t.Context(), id.New(), tc.err)
		if out := logs.String(); !strings.Contains(out, tc.want) || strings.Contains(out, "Private") || strings.Contains(out, "youtu") {
			t.Errorf("log = %s, want %s and nothing of the track", out, tc.want)
		}
	}
}

func TestSnapshotCallbackLeavesFailureLoggingToInteraction(t *testing.T) {
	var logs bytes.Buffer
	_, err := musicSnapshotCommitCallback(nil, slog.New(slog.NewJSONHandler(&logs, nil)))(t.Context(), id.New(), id.New(), id.New(), music.InitialState(), 1, true)
	if err == nil || logs.Len() != 0 {
		t.Fatalf("error=%v logs=%s", err, logs.String())
	}
}

type boundaryPublisher struct{ started chan *liveRuntimePublisher }

func (p boundaryPublisher) Start(context.Context, client.Call, id.ID, livekit.EpochSource, session.Encoder) (session.Publisher, error) {
	track := &liveRuntimePublisher{done: make(chan struct{})}
	p.started <- track
	return track, nil
}

// probeIntakePriority checks the request priority at a boundary and makes a client request there.
type probeIntakePriority struct {
	api   *client.Client
	calls int
	want  int
}

func (p *probeIntakePriority) probe(ctx context.Context) error {
	if got := client.RequestPriority(ctx); got != p.want {
		return fmt.Errorf("priority = %d, want %d", got, p.want)
	}
	p.calls++
	_, err := p.api.Discover(ctx)
	var apiErr *client.APIError
	if !errors.As(err, &apiErr) || apiErr.Status != http.StatusServiceUnavailable {
		return fmt.Errorf("priority was lost: %w", err)
	}
	return nil
}

type boundaryCalls struct {
	probe *probeIntakePriority
	call  client.Call
}

func (c boundaryCalls) StartCall(ctx context.Context, _ id.ID) (client.Call, error) {
	return c.call, c.probe.probe(ctx)
}

func TestMusicSupervisorAutoAdvanceDoesNotInheritCooperativeStop(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/cbor")
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	defer server.Close()
	api, err := client.New(client.Config{BaseURL: server.URL, InstanceID: id.New(), AllowLoopbackHTTP: true})
	if err != nil {
		t.Fatal(err)
	}
	community, channel, group := id.New(), id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	probe := &probeIntakePriority{api: api, want: 1}
	published := make(chan *liveRuntimePublisher, 2)
	starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel,
		Calls:         boundaryCalls{probe, client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://example.invalid", Token: "test"}},
		JoinCallGroup: probe.probe, YouTubePCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{}, Publisher: boundaryPublisher{published}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
	if err != nil {
		t.Fatal(err)
	}
	var pending atomic.Bool
	sweepCtx := client.WithCooperativeStop(t.Context(), pending.Load)
	//nolint:staticcheck // SA1012: deliberately invalid lifetime tests rejection before context normalization.
	if _, err := newMusicSupervisor(nil, channel, store, starter); err == nil {
		t.Fatal("nil supervisor lifetime was accepted")
	}
	supervisor, err := newMusicSupervisor(sweepCtx, channel, store, starter)
	if err != nil {
		t.Fatal(err)
	}
	defer supervisor.Close()
	tracks := []music.Track{{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "A", RequesterID: "member"}, {ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", Title: "B", RequesterID: "member"}}
	state, err := supervisor.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := supervisor.Apply(t.Context(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	first := <-published
	probe.want = 0 // EOF advances are background; the explicit setup start is interactive.
	pending.Store(true)
	close(first.done)
	select {
	case <-published:
	case <-time.After(time.Second):
		t.Fatal("pending command stopped automatic JoinCallGroup/StartCall")
	}
	state = supervisor.State()
	if state.Paused || state.Current == nil || state.Current.ID != "b" {
		t.Fatalf("queue did not advance: %+v", state)
	}
}

type selectiveRuntimePCM struct{}

func (selectiveRuntimePCM) Start(ctx context.Context, input string) (io.ReadCloser, error) {
	if strings.Contains(input, "bbcdefghijk") {
		return nil, youtube.ErrInvalidInput
	}
	return (liveRuntimePCM{}).Start(ctx, input)
}

type failingRuntimePCM struct{ err error }

func (p failingRuntimePCM) Start(context.Context, string) (io.ReadCloser, error) { return nil, p.err }

func TestMusicQueueStarterProviderFailsBeforeJoin(t *testing.T) {
	for _, provider := range []music.Provider{music.ProviderYouTube} {
		t.Run(string(provider), func(t *testing.T) {
			community, channel := id.New(), id.New()
			calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: id.New(), LiveKitURL: "wss://media.example", Token: "secret"}}
			joins := 0
			failure := youtube.ErrExtractFailed
			starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: calls,
				JoinCallGroup: func(context.Context) error { joins++; return nil },
				YouTubePCM:    failingRuntimePCM{failure},
				Encoder:       liveRuntimeEncoderStarter{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
			if err != nil {
				t.Fatal(err)
			}
			canonical := "abcdefghijk"
			_, err = starter.StartExplicit(context.Background(), music.Track{Provider: provider, CanonicalID: canonical})
			if !errors.Is(err, failure) {
				t.Fatalf("start = %v", err)
			}
			if joins != 0 || calls.starts != 0 {
				t.Fatalf("provider failed after joins=%d calls=%d; want zero", joins, calls.starts)
			}
		})
	}
}

func TestMusicResumeSkipsBrokenProviderHead(t *testing.T) {
	for _, repeat := range []music.RepeatMode{music.RepeatOff, music.RepeatCurrent, music.RepeatQueue} {
		t.Run(string(rune('0'+repeat)), func(t *testing.T) {
			installation, community, channel := id.New(), id.New(), id.New()
			n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
			store, err := persistence.New(n, community)
			if err != nil {
				t.Fatal(err)
			}
			calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: id.New(), LiveKitURL: "wss://media.example", Token: "secret"}}
			joins, lines := 0, 0
			starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: calls,
				JoinCallGroup: func(context.Context) error { joins++; return nil }, YouTubePCM: selectiveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{},
				Publisher: &liveRuntimePublisherStarter{starts: map[id.ID]int{}}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
			if err != nil {
				t.Fatal(err)
			}
			starter.OnSkipped = func(_ context.Context, skips []music.SkippedTrack) { lines += len(skips) }
			supervisor, err := newMusicSupervisor(context.Background(), channel, store, starter)
			if err != nil {
				t.Fatal(err)
			}
			defer supervisor.Close()
			tracks := []music.Track{{ID: "broken", Provider: music.ProviderYouTube, CanonicalID: "bbcdefghijk", Title: "Broken", RequesterID: "member"}, {ID: "working", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "Working", RequesterID: "member"}}
			state, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
			if err != nil {
				t.Fatal(err)
			}
			state.Repeat = repeat
			saved, err := store.Save(context.Background(), channel, 0, state)
			if err != nil {
				t.Fatal(err)
			}
			state, err = music.Apply(saved.State, saved.Revision, music.Operation{Kind: music.OpResume})
			if err != nil {
				t.Fatal(err)
			}
			saved, err = store.Save(context.Background(), channel, saved.Revision, state)
			if err != nil {
				t.Fatal(err)
			}
			runtime := &musicQueueRuntime{store: store, supervisors: map[id.ID]*music.Supervisor{channel: supervisor}}
			revision, err := runtime.ApplyPersistedSnapshot(context.Background(), channel, saved.State, saved.Revision, true)
			// v0.1.0-bot2.2: the explicit start's command answers that its track was removed (and names the one now
			// playing), so no channel notice is sent for it.
			var removed *music.TrackRemovedError
			if !errors.As(err, &removed) || removed.ItemID != "broken" || removed.Playing == nil || removed.Playing.ID != "working" {
				t.Fatalf("err = %v, want the broken head removed with the working track playing", err)
			}
			got := supervisor.State()
			if got.Current == nil || got.Current.ID != "working" || got.Paused || len(got.Queue) != 0 || joins != 1 || calls.starts != 1 || lines != 0 || revision != saved.Revision+1 {
				t.Fatalf("state=%+v joins=%d calls=%d lines=%d revision=%d", got, joins, calls.starts, lines, revision)
			}
			durable, err := store.Load(context.Background(), channel)
			if err != nil {
				t.Fatal(err)
			}
			if durable.State.Current == nil || durable.State.Current.ID != "working" || durable.Revision != revision {
				t.Fatalf("durable=%+v", durable.State)
			}
		})
	}
}

func TestMusicStartStagesFailOnce(t *testing.T) {
	for _, stage := range []string{"provider_check", "provider_pcm", "encoder", "call_group_join", "call_token", "call_fields"} {
		t.Run(stage, func(t *testing.T) {
			channel, community := id.New(), id.New()
			failure := errors.New("sensitive provider URL https://private.example/token")
			calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: id.New(), LiveKitURL: "wss://media.example", Token: "secret-token"}}
			deps := musicRuntimeDeps{Community: community, Channel: channel, Calls: calls, YouTubePCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute}
			switch stage {
			case "provider_check":
				deps.YouTubePCM = nil
			case "provider_pcm":
				deps.YouTubePCM = failingRuntimePCM{failure}
			case "encoder":
				deps.Encoder = runtimeEncoder{}
			case "call_group_join":
				deps.JoinCallGroup = func(context.Context) error { return failure }
			case "call_token":
				calls.err = failure
			case "call_fields":
				calls.call.CallID = id.New()
			}
			starter, err := newMusicQueueStarter(deps)
			if err != nil {
				t.Fatal(err)
			}
			var output bytes.Buffer
			starter.Logger = slog.New(slog.NewJSONHandler(&output, nil)).With("installation_id", id.New().String(), "device_id", id.New().String(), "channel_id", channel.String())
			_, err = starter.StartExplicit(context.Background(), music.Track{Provider: music.ProviderYouTube, CanonicalID: "bbcdefghijk"})
			if err == nil {
				t.Fatal("failure accepted")
			}
			count, warnings := 0, 0
			for _, line := range strings.Split(strings.TrimSpace(output.String()), "\n") {
				var row map[string]any
				if err := json.Unmarshal([]byte(line), &row); err != nil {
					t.Fatal(err)
				}
				if row["stage"] == stage {
					count++
					if row["level"] != "WARN" {
						t.Errorf("failure row=%v", row)
					}
				}
				if row["level"] == "WARN" {
					warnings++
				}
				for _, field := range []string{"installation_id", "device_id", "group_id", "channel_id", "class"} {
					if row[field] == nil {
						t.Errorf("missing %s: %s", field, line)
					}
				}
			}
			if count != 1 || warnings != 1 || strings.Contains(output.String(), "secret-token") || strings.Contains(output.String(), "private.example") {
				t.Fatalf("stage count=%d warnings=%d logs=%s", count, warnings, output.String())
			}
		})
	}
}

func TestMusicResumeCapsBrokenTracksWithoutRepeating(t *testing.T) {
	for _, repeat := range []music.RepeatMode{music.RepeatOff, music.RepeatCurrent, music.RepeatQueue} {
		t.Run(string(rune('0'+repeat)), func(t *testing.T) {
			community, channel := id.New(), id.New()
			n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
			store, err := persistence.New(n, community)
			if err != nil {
				t.Fatal(err)
			}
			calls := &runtimeCalls{}
			starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: calls, YouTubePCM: failingRuntimePCM{youtube.ErrInvalidInput}, Encoder: liveRuntimeEncoderStarter{}, Publisher: runtimePublisher{}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
			if err != nil {
				t.Fatal(err)
			}
			var lines []string
			starter.OnSkipped = func(_ context.Context, skips []music.SkippedTrack) {
				for range skips {
					lines = append(lines, botstrings.MusicSkipped("", "provider unavailable"))
				}
			}
			supervisor, err := newMusicSupervisor(context.Background(), channel, store, starter)
			if err != nil {
				t.Fatal(err)
			}
			defer supervisor.Close()
			tracks := []music.Track{}
			for _, name := range []string{"one", "two", "three"} {
				tracks = append(tracks, music.Track{ID: name, Provider: music.ProviderYouTube, CanonicalID: "bbcdefghijk", Title: name, RequesterID: "member"})
			}
			state, err := supervisor.Apply(context.Background(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
			if err != nil {
				t.Fatal(err)
			}
			state, err = supervisor.Apply(context.Background(), state.Revision, music.Operation{Kind: music.OpSetRepeat, Repeat: repeat})
			if err != nil {
				t.Fatal(err)
			}
			state, err = supervisor.Apply(context.Background(), state.Revision, music.Operation{Kind: music.OpResume})
			if err != nil {
				t.Fatal(err)
			}
			if state.Current == nil || state.Current.ID != "three" || len(state.Queue) != 0 || !state.Paused || len(lines) != 2 || calls.starts != 0 {
				t.Fatalf("state=%+v lines=%v calls=%d", state, lines, calls.starts)
			}
			durable, err := store.Load(context.Background(), channel)
			if err != nil {
				t.Fatal(err)
			}
			if durable.State.Current == nil || durable.State.Current.ID != "three" || len(durable.State.Queue) != 0 || !durable.State.Paused {
				t.Fatalf("durable=%+v", durable.State)
			}
			if _, err := supervisor.Apply(context.Background(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
				t.Fatal(err)
			}
			if len(lines) != 3 {
				t.Fatal("next Resume did not skip the remaining failed item")
			}
		})
	}
}

func TestMusicNoticeHolderIsSharedAcrossDisableAndReenable(t *testing.T) {
	registry := newMusicQueueRegistry()
	installation := id.New()
	first := registry.SkipNotices(installation)
	if err := registry.Disable(installation, helper.ReasonShutdown); err != nil {
		t.Fatal(err)
	}
	second := registry.SkipNotices(installation)
	if first != second {
		t.Fatal("Disable split handler and starter notice holders")
	}
	if err := registry.DisableMusic(installation); err != nil {
		t.Fatal(err)
	}
	if registry.SkipNotices(installation) != first {
		t.Fatal("re-enable replaced the shared holder")
	}
}

func TestRestoreMusicQueuesIsolatesAndRecoversUnsupportedLegacyChannel(t *testing.T) {
	for _, conflict := range []bool{false, true} {
		for _, legacyFirst := range []bool{false, true} {
			t.Run(fmt.Sprintf("conflict=%v legacyFirst=%v", conflict, legacyFirst), func(t *testing.T) {
				community, healthy, legacy := id.New(), id.New(), id.New()
				n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
				stateStore, err := persistence.New(n, community)
				if err != nil {
					t.Fatal(err)
				}
				queued, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{{ID: "healthy", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "Healthy", RequesterID: "member"}}})
				if err != nil {
					t.Fatal(err)
				}
				if _, err := stateStore.Save(t.Context(), healthy, 0, queued); err != nil {
					t.Fatal(err)
				}
				healthyKey := "dilla.bot.music.v1/" + community.String() + "/" + healthy.String()
				healthyOriginal := append([]byte(nil), n.rows[healthyKey].Value...)
				old := queued
				old.Queue = append([]music.Track{{ID: "retired", Provider: music.Provider("spotify"), CanonicalID: "spotify:track:0123456789012345678901", Title: "Retired", RequesterID: "member"}}, old.Queue...)
				body, err := json.Marshal(old)
				if err != nil {
					t.Fatal(err)
				}
				original, err := cborx.Marshal([]any{uint64(1), body})
				if err != nil {
					t.Fatal(err)
				}
				legacyKey := "dilla.bot.music.v1/" + community.String() + "/" + legacy.String()
				archiveKey := "dilla.bot.music.quarantine.v1/" + community.String() + "/" + legacy.String() + "/1"
				n.rows[legacyKey] = native.StateValue{Revision: 1, Value: original}
				if conflict {
					n.rows[archiveKey] = native.StateValue{Revision: 1, Value: []byte{0x81, 0x01}}
				}
				channels := []client.Channel{{ID: healthy, CommunityID: community, Kind: musicVoiceChannelKind}, {ID: legacy, CommunityID: community, Kind: musicVoiceChannelKind}}
				if legacyFirst {
					channels[0], channels[1] = channels[1], channels[0]
				}
				starts := 0
				closes := map[id.ID]int{}
				queues, err := restoreMusicSupervisorsWithStarterFactory(t.Context(), community, channels, stateStore, func(channel id.ID) (session.QueueStarter, error) {
					return session.QueueStarter{OptionsFor: func(context.Context, music.Track) (session.Options, error) {
						starts++
						return session.Options{}, session.ErrInvalid
					}, CloseConnection: func() error { closes[channel]++; return nil }}, nil
				})
				if err != nil {
					t.Fatal(err)
				}
				defer queues.Close()
				if queues.supervisors[healthy] == nil || starts != 0 || closes[healthy] != 0 || !bytes.Equal(n.rows[healthyKey].Value, healthyOriginal) || n.rows[healthyKey].Revision != 1 {
					t.Fatal("legacy channel interrupted healthy paused restoration")
				}
				if _, err := queues.supervisors[healthy].Apply(t.Context(), 1, music.Operation{Kind: music.OpSetVolume, Volume: 50}); err != nil {
					t.Fatalf("healthy channel unavailable: %v", err)
				}
				if conflict {
					if queues.supervisors[legacy] != nil || closes[legacy] != 1 || !bytes.Equal(n.rows[legacyKey].Value, original) || n.rows[legacyKey].Revision != 1 {
						t.Fatal("failed quarantine changed legacy data or kept its resources")
					}
				} else {
					if queues.supervisors[legacy] == nil || !bytes.Equal(n.rows[archiveKey].Value, original) {
						t.Fatal("legacy row was not recovered and preserved")
					}
					recovered := queues.supervisors[legacy].State()
					if !recovered.Paused || recovered.Revision != 2 || len(recovered.Queue) != 1 || recovered.Queue[0].Provider != music.ProviderYouTube {
						t.Fatalf("legacy remainder=%+v", recovered)
					}
					if _, err := queues.supervisors[legacy].Apply(t.Context(), recovered.Revision, music.Operation{Kind: music.OpClear}); err != nil {
						t.Fatalf("recovered channel cannot be cleared: %v", err)
					}
					if !bytes.Equal(n.rows[archiveKey].Value, original) {
						t.Fatal("clearing recovered channel changed archived original")
					}
				}
			})
		}
	}
}

func TestRegistryReconcileRepeatedUnsupportedChannelKeepsHealthyRuntime(t *testing.T) {
	community, installation, healthy, legacy, newHealthy := id.New(), id.New(), id.New(), id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: installation}, rows: map[string]native.StateValue{}}
	stateStore, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	state, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{{ID: "healthy", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "Healthy", RequesterID: "member"}}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stateStore.Save(t.Context(), healthy, 0, state); err != nil {
		t.Fatal(err)
	}
	healthyKey := "dilla.bot.music.v1/" + community.String() + "/" + healthy.String()
	healthyOriginal := append([]byte(nil), n.rows[healthyKey].Value...)
	state.Queue[0].Provider = music.Provider("retired")
	body, err := json.Marshal(state)
	if err != nil {
		t.Fatal(err)
	}
	original, err := cborx.Marshal([]any{uint64(1), body})
	if err != nil {
		t.Fatal(err)
	}
	legacyKey := "dilla.bot.music.v1/" + community.String() + "/" + legacy.String()
	archiveKey := "dilla.bot.music.quarantine.v1/" + community.String() + "/" + legacy.String() + "/1"
	n.rows[legacyKey] = native.StateValue{Revision: 1, Value: original}
	n.rows[archiveKey] = native.StateValue{Revision: 1, Value: []byte{0x81, 0x01}}
	channels := []client.Channel{{ID: healthy, CommunityID: community, Kind: musicVoiceChannelKind}, {ID: legacy, CommunityID: community, Kind: musicVoiceChannelKind}}
	closes := map[id.ID]int{}
	starterFor := func(channel id.ID) (session.QueueStarter, error) {
		starter := unavailableMusicQueueStarter()
		starter.CloseConnection = func() error { closes[channel]++; return nil }
		return starter, nil
	}
	registry := newMusicQueueRegistry()
	defer registry.Close()
	var first *music.Supervisor
	for pass := 0; pass < 4; pass++ {
		if pass == 1 {
			channels = append(channels, client.Channel{ID: newHealthy, CommunityID: community, Kind: musicVoiceChannelKind})
		}
		owned, err := registry.ReconcileWithStarterFactory(t.Context(), installation, community, botMusicCapability, channels, n, starterFor)
		if err != nil || owned != (pass == 0) {
			t.Fatalf("pass %d ownership=%v error=%v", pass, owned, err)
		}
		current := registry.runtimes[installation].queues.supervisors[healthy]
		if pass == 0 {
			first = current
		}
		if first == nil || current != first || n.closed || registry.Native(installation, community) != n || closes[healthy] != 0 {
			t.Fatalf("pass %d disrupted healthy runtime", pass)
		}
		if _, ok := registry.QueueStore(installation, community); !ok {
			t.Fatalf("pass %d removed live queue store", pass)
		}
		if pass > 0 && registry.runtimes[installation].queues.supervisors[newHealthy] == nil {
			t.Fatal("quarantined channel prevented adding a healthy channel")
		}
		if !bytes.Equal(n.rows[healthyKey].Value, healthyOriginal) || n.rows[healthyKey].Revision != 1 || !bytes.Equal(n.rows[legacyKey].Value, original) || n.rows[legacyKey].Revision != 1 {
			t.Fatalf("pass %d rewrote unchanged queues", pass)
		}
	}
	if closes[legacy] != 4 {
		t.Fatalf("failed channel's resources were not released each pass: %d", closes[legacy])
	}
	if _, err := first.Apply(t.Context(), first.State().Revision, music.Operation{Kind: music.OpSetVolume, Volume: 75}); err != nil {
		t.Fatalf("healthy supervisor was not usable after repeated reconciliation: %v", err)
	}
}

func TestExplicitStartRunsAtInteractivePriority(t *testing.T) {
	community, channel, group := id.New(), id.New(), id.New()
	n := &runtimeStateNative{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[string]native.StateValue{}}
	store, err := persistence.New(n, community)
	if err != nil {
		t.Fatal(err)
	}
	priorities := make(chan int, 2)
	published := make(chan *liveRuntimePublisher, 2)
	starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://example.invalid", Token: "test"}}, JoinCallGroup: func(ctx context.Context) error { priorities <- client.RequestPriority(ctx); return nil }, YouTubePCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{}, Publisher: boundaryPublisher{published}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
	if err != nil {
		t.Fatal(err)
	}
	s, err := newMusicSupervisor(t.Context(), channel, store, starter)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	tracks := []music.Track{{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", Title: "A", RequesterID: "m"}, {ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", Title: "B", RequesterID: "m"}}
	state, err := music.Apply(music.InitialState(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := store.Save(t.Context(), channel, 0, state)
	if err != nil {
		t.Fatal(err)
	}
	state, err = music.Apply(saved.State, saved.Revision, music.Operation{Kind: music.OpResume})
	if err != nil {
		t.Fatal(err)
	}
	saved, err = store.Save(t.Context(), channel, saved.Revision, state)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = s.SchedulePersistedSnapshot(t.Context(), saved.State, saved.Revision, true); err != nil {
		t.Fatal(err)
	}
	select {
	case priority := <-priorities:
		if priority < 1 {
			t.Errorf("explicit JoinCallGroup priority=%d", priority)
		}
	case <-time.After(time.Second):
		t.Fatal("explicit join missing")
	}
	first := <-published
	close(first.done)
	// Bot v2 Task 19: the EOF successor plays in the room the first track played in; it joins nothing (so it waits on
	// no request at any priority).
	select {
	case <-published:
	case <-time.After(time.Second):
		t.Fatal("EOF successor not published")
	}
	select {
	case priority := <-priorities:
		t.Errorf("EOF successor joined the call again (priority=%d)", priority)
	default:
	}
}
