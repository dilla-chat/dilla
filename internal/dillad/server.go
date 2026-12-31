// Package dillad is the composition root: the one place that knows how the
// config, the store, the auth layer, the API handlers, the metrics and the
// health gates fit together. cmd/dillad's serve verb is a thin wrapper over it,
// and so is every end-to-end test, which is why the test path and the
// production path cannot drift.
package dillad

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/bot/capability"
	botidentity "github.com/dilla-chat/dilla/internal/bot/identity"
	botruntime "github.com/dilla-chat/dilla/internal/bot/runtime"
	"github.com/dilla-chat/dilla/internal/desktopdownload"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/releasefeed"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/web"
	"github.com/dilla-chat/dilla/internal/webhookavatar"
)

type Server struct {
	o Options
	// lastEventPrune is when the maintenance tick last pruned the Bot structural events (sweep; Task 23 fix round 1) and
	// the closed reports.
	lastEventPrune time.Time
	// lastAttemptPrune is when it last pruned the sign-in attempts and the changes to how accounts sign in.
	lastAttemptPrune time.Time
	// deletions finishes deleted accounts, on the same tick.
	deletions *ops.DeletionPass
	// history raises and serves history requests; lastHistorySweep is when the maintenance tick last
	// swept them (Part C wave 4, Task 20).
	history          *api.HistoryRequests
	lastHistorySweep time.Time
	// calls is the call route group; the maintenance tick runs its post-boot AFK clear (AW2).
	calls *api.Calls
	mux   *server.Mux
	// requests runs gateway request frames against the mux's socket routes.
	requests *api.SocketDispatcher
	handler  http.Handler
	sessions *auth.Sessions
	httpSrv  *http.Server
	instance store.InstanceRow
	// botSrvs are the servers ServeBot runs on the Bot's Unix socket; Shutdown closes them beside httpSrv.
	botMu   sync.Mutex
	botSrvs []*http.Server
	// botFeed is the Bot's event feed (Bot v2 task 12); Shutdown stops its workers before the store closes.
	botFeed *api.BotFeed

	// Part 1b's three subsystems (task 27a). ownsWasm records that New compiled
	// the runtime itself, so Shutdown closes it; a runtime passed in through
	// Options.Wasm stays the caller's.
	wasm     *mlswasi.Runtime
	ownsWasm bool
	gw       *gateway.Gateway
	// cutDevice queues a device to leave every live call (the same hook a revocation uses).
	cutDevice func(ctx context.Context, device id.ID)
	ds        *ds.DS
	// groups is the mounted delivery-service route group. Shutdown drains its AfterRegister runs
	// (a channel group being populated after its 201) before it stops the delivery service they
	// issue proposals through.
	groups *api.Groups
	// removals is the runs of AfterAccountDeleted in flight.
	removals *removals
	// presence drains committed profile hints before the gateway and repository stop.
	presence *api.PresenceService
	// events is the dispatcher of the SFU's webhooks and the delivery service's call evictor
	// (dilla-media task 12).
	events *api.CallEvents

	// blobs is the attachment store Plan 2's blob and admin routes use; ownsBlobs records that New
	// opened it, so Shutdown closes it.
	blobs     *blob.Store
	ownsBlobs bool

	// stopCallRetries stops the call route group's grant retry loop (a cut or demotion the SFU did
	// not take converges on it); Shutdown calls it before it returns, and serve stops the SFU after.
	stopCallRetries func()
	// stopIdleClose stops the idle call-group close (web-3, L-HTTP-105), which runs with or without
	// an SFU; Shutdown calls it before it stops the delivery service the close goes through.
	stopIdleClose func()
	// stopAvatars stops the webhook avatar fetcher's background refresh of instance.domain (Bot v2 task 13 fix
	// round 3); until its first lookup succeeds no avatar is fetched.
	stopAvatars func()
	// stopBotHealth stops the Bot health watcher, which tells members (op 54) when a Bot falls silent long enough to be
	// offline; Shutdown calls it before the gateway the op goes through stops.
	stopBotHealth func()
	// stopReleases stops the releases feed poller (Task 17) and waits for its poll in flight; Shutdown calls it before
	// the Bot feed it queues release posts for stops.
	stopReleases func()
	// wakeReleases makes the releases feed poller poll now, as a turn-on does (WakeReleases).
	wakeReleases func()

	// throttle and limiter are swept by the gateway's maintenance loop, whose stop function
	// Shutdown calls before it stops the gateway.
	throttle *auth.Throttle
	limiter  *server.RateLimiter
	// passkeys' expired ceremonies are pruned on the same tick (wave B task 3 security review); nil without passkeys.
	passkeys    *auth.Passkeys
	maintenance func()

	shutdownOnce sync.Once
	shutdownErr  error
}

// deliverySeams is the channel source and the ACL New gives the delivery service. Invariant 1's
// channel mode and the registration ACL read the channels, communities and members tables
// (api.StructureChannels, Plan 2 task 2, which replaced Plan 1's ds.PermissiveChannels, NV-B5);
// invariant 4's eligibility clause is the permission resolver over roles and channel overwrites
// (api.ResolverACL, Plan 2 task 3, which replaced Plan 1's ds.DenyUnlessMember, NV-B6). A harness
// may inject either through Options; production passes neither.
func deliverySeams(o Options) (ds.Channels, ds.ACL) {
	channels := o.Channels
	if channels == nil {
		channels = api.StructureChannels{Repo: o.Repo}
	}
	acl := o.ACL
	if acl == nil {
		acl = api.ResolverACL{Repo: o.Repo}
	}
	return channels, acl
}

// New builds the server. It reads the instance row once — the instance id is in
// every session signature preimage and the generation is in every response
// header, and neither changes without a restart or a restore.
func New(ctx context.Context, o Options) (*Server, error) {
	// dillad serves no browser client (Task 12). A web root is the test-only seam (Options.Web).
	var tree *web.Handler
	if o.Web != nil {
		var err error
		if tree, err = web.New(o.Web); err != nil {
			return nil, fmt.Errorf("dillad: web root: %w", err)
		}
	}
	if err := o.validate(ctx); err != nil {
		return nil, err
	}
	warnSmallCiphertextCap(o.Log, o.Config)
	instance, err := o.Repo.GetInstance(ctx)
	if err != nil {
		return nil, fmt.Errorf("dillad: read instance row (has `dillad init` run?): %w", err)
	}
	// The second-factor reconcile (web3.6 S1, ruling P2), once per start, after the migrations and
	// before anything is served: a live human account that holds no confirmed TOTP secret and no
	// passkey under this instance's rp_id owes a second factor. It closes what the 00017 backfill
	// cannot see: an rp_id change (passkeys under the old one no longer count), an archive restored
	// from before 00017, and drift. It runs both ways (web3.6 review I2): an account marked as owing
	// one that holds a usable factor owes nothing, which is what an rp_id changed and then put back
	// needs. Owed then holds exactly when no usable factor is held.
	owed, err := o.Repo.MarkFactorOwedWithoutFactor(ctx, o.Config.Auth.WebAuthn.RPID)
	if err != nil {
		return nil, fmt.Errorf("dillad: reconcile the accounts that owe a second factor: %w", err)
	}
	if owed > 0 {
		o.Log.InfoContext(ctx, "dillad: accounts without a usable second factor now owe one", "accounts", owed)
	}
	settled, err := o.Repo.ClearFactorOwedWithFactor(ctx, o.Config.Auth.WebAuthn.RPID)
	if err != nil {
		return nil, fmt.Errorf("dillad: reconcile the accounts that hold a second factor: %w", err)
	}
	if settled > 0 {
		o.Log.InfoContext(ctx, "dillad: accounts that hold a usable second factor no longer owe one", "accounts", settled)
	}
	keys, err := instanceKeys(instance)
	if err != nil {
		return nil, err
	}
	// Every K_frank the instance has held, current first (Plan 2 task 17): the readable routes
	// frank under the current one and the report route verifies under whichever one a tag names.
	franking, err := frankingKeys(instance)
	if err != nil {
		return nil, err
	}
	calls, err := callsConfig(o.Config)
	if err != nil {
		return nil, err
	}
	if o.LiveKitURL != "" {
		calls.LiveKitURL = o.LiveKitURL
	}
	// The generation goes into every 201 from POST /v1/devices/{device_id}/sessions
	// and into the X-Dilla-Generation header below; one source, so they agree.
	sessions := auth.NewSessions(o.Repo, o.Clock, o.Config.Auth.Session, instance.InstanceID, instance.Generation)
	limiter := server.NewRateLimiter(o.Config.Limits.Rate, o.Clock)
	hasher := auth.NewHasher(auth.ParamsFromConfig(o.Config.Auth.Password), o.Config.Limits.Rate.PasswordConcurrency)
	throttle := auth.NewThrottle(o.Config.Limits.Rate, o.Config.Auth.Lockout, o.Clock)

	// Passkeys is built only when `passkey` is one of auth.methods: go-webauthn
	// refuses a config with no relying-party origins, and an instance that
	// never configured one must start with the four ceremonies answering 501
	// rather than failing to start at all (internal/api.Deps.Passkeys).
	var passkeys *auth.Passkeys
	if slices.Contains(o.Config.Auth.Methods, "passkey") {
		passkeys, err = auth.NewPasskeys(auth.ConfigFromDilla(o.Config.Auth.WebAuthn), o.Repo, o.Clock)
		if err != nil {
			return nil, fmt.Errorf("dillad: passkeys: %w", err)
		}
		passkeys.SetLimits(o.Config.Auth.WebAuthn.MaxOpenLogins, o.Config.Auth.WebAuthn.MaxOpenPerUser)
	}

	deps := api.Deps{
		Repo: o.Repo, Clock: o.Clock, Log: o.Log, Limiter: limiter, Metrics: o.Metrics,
		Instance: instance, Domain: o.Config.Instance.Domain,
		// The invite page's font: the JetBrains Mono dillad embeds and serves beside the download page (R43).
		LandingFont:  web.FontPath,
		Registration: o.Config.Registration, Config: o.Config,
		Sessions: sessions, Hasher: hasher, Throttle: throttle, Passkeys: passkeys,
		StepUps:    api.NewStepUps(o.Clock, api.StepUpTTL),
		Assertions: api.NewAssertions(o.Clock, api.AssertionTTL),
		// One upload meter for the attachment routes and PUT /v1/backups (security review F3).
		UploadMeter: api.NewUploadMeter(o.Clock, o.Config.Blobs),
		// The instance document's wire_versions, the gateway's hello list below (web3.8 S1).
		WireVersions: o.WireVersions, E2EEVersions: o.E2EEVersions, MediaVersions: o.MediaVersions,
	}
	// GET /v1/instance publishes the external-sender public key, derived from the seed the
	// delivery service signs with, so the two cannot disagree. An ed25519.PrivateKey is
	// seed || public, so its second half is the public key.
	deps.ExternalSenderPub = []byte(ed25519.NewKeyFromSeed(keys.ExternalSenderPriv[:])[ed25519.SeedSize:])
	deps.SignAccountKind = func(message []byte) ([]byte, error) {
		return ed25519.Sign(ed25519.NewKeyFromSeed(keys.ExternalSenderPriv[:]), message), nil
	}
	deps.SignBotCurrentInteractionContext = func(payload []byte) ([]byte, error) {
		private := ed25519.NewKeyFromSeed(keys.ExternalSenderPriv[:])
		preimage := append([]byte("dilla bot current interaction context v1\x00"), payload...)
		return ed25519.Sign(private, preimage), nil
	}
	// Bot v2 Task 17 fix round 2 (I2): dillad's own failing-since stamp of each degraded Bot, kept for `dillad doctor`.
	deps.BotHealth = api.NewBotHealth(o.Clock)
	if o.Config.Instance.DataDir != "" {
		deps.BotHealth.Persist(filepath.Join(o.Config.Instance.DataDir, api.BotHealthFile), o.Log)
	}
	// The pending path spends an enrolment assertion, and internal/auth cannot
	// import internal/api, so the store is handed over through the interface.
	sessions.Assertions = deps.Assertions
	if o.Config.Auth.OIDC.Enabled {
		secret, err := readSecretFile(o.Config.Auth.OIDC.ClientSecretFile)
		if err != nil {
			return nil, err
		}
		deps.OIDC = auth.NewOIDC(o.Config.Auth.OIDC, secret, o.Clock)
	}

	// The wasm runtime. One per process: it holds the compiled module and the
	// instance pool, and compiling the OpenMLS module twice is the single most
	// expensive thing this binary can do.
	wasm, ownsWasm := o.Wasm, false
	if wasm == nil {
		wasm, err = newWasmRuntime(ctx, o)
		if err != nil {
			return nil, err
		}
		ownsWasm = true
	}
	blobs, ownsBlobs := o.Blobs, false
	// stopAFK stops the call routes' op 55 drainer when New fails after mounting them (AW2 I-4).
	var stopAFK func()
	closeWasmOnError := func() {
		if stopAFK != nil {
			stopAFK()
		}
		if ownsWasm {
			_ = wasm.Close(context.Background())
		}
		if ownsBlobs {
			_ = blobs.Close()
		}
	}
	if blobs == nil {
		blobs, err = blob.Open(o.Config.Blobs.Dir, o.Config.Blobs.Backend)
		if err != nil {
			closeWasmOnError()
			return nil, fmt.Errorf("dillad: open the blob store %s: %w", o.Config.Blobs.Dir, err)
		}
		ownsBlobs = true
	}
	deviceLists := ds.NewDeviceLists(o.Repo, wasm)
	deps.BotIdentity = botidentity.NewVerifier(wasm)
	deps.BotRuntime = botruntime.New(o.Repo, o.Clock.Now)
	sessions.DeviceLists = deviceListGate{lists: deviceLists}

	// The gateway, then the delivery service: ds holds *gateway.Gateway, and
	// the gateway calls back into ds for ready's per-group digest and for
	// invariant 7's acknowledgement. gateway.Options takes both as plain
	// functions, so they close over `delivery`, which is assigned before New
	// returns and therefore before any connection can reach either callback.
	policy := policyFromConfig(o.Config)
	botCapability := capability.New(o.Repo)
	var delivery *ds.DS
	var callSFU api.CallTokens
	if o.SFU != nil {
		callSFU = o.SFU
	}
	// The call events (dilla-media task 12) are built over the call routes further down; the delivery
	// service's call evictor and the gateway's voice_self store reach them through this variable,
	// which is assigned before delivery.Start and before any connection can reach the gateway.
	var events *api.CallEvents
	// callRoutes is the call route group mountPlanTwo builds below. The revocation, quarantine and
	// factor-reset hooks close over it: all run only on requests or ticks, which reach the mux
	// and the gateway after New has returned.
	var callRoutes *api.Calls
	// sounds is the post policy's sound gate (classes 3 to 5, wire 8): the call routes hold the play
	// marks, and are pointed at once mountPlanTwo has built them. Until then it refuses every class 3
	// to 5 upload; nothing can upload before New returns.
	sounds := &api.LateSoundGate{}
	cutFromCalls := func(ctx context.Context, device id.ID) {
		if callRoutes != nil {
			callRoutes.CutDevice(ctx, device)
		}
	}

	// The mux exists before the gateway: the socket request dispatcher (Bot v2 task 2) serves into
	// its socket-only routes, which the route groups below register, and the gateway hands every
	// request frame to it.
	mux := server.NewMux()
	requests := api.NewSocketDispatcher(mux, api.SocketDispatchOptions{Clock: o.Clock, Log: o.Log, Observe: o.SocketObserve})
	trustedProxies := o.Config.Server.TrustedProxyCIDRs

	var presence *api.PresenceService
	// The Bot's event feed (Bot v2 task 12) needs the gateway, and the gateway hands it each Bot identify:
	// the hook reads the variable set right after New, before anything is served.
	var botFeed *api.BotFeed
	// app_build names the entry of a served tree (the test-only seam); dillad itself serves no client
	// to update, so it sends none.
	var appEntry func() string
	if tree != nil {
		appEntry = tree.BuildEntry
	}
	gw := gateway.New(gateway.Options{
		OnBotIdentified: func(s *gateway.BotStream) {
			if botFeed != nil {
				botFeed.BotIdentified(s)
			}
		},
		// The supervised Bot's Unix socket (ServeBot) admits the child the supervisor started, by its peer
		// credentials and its launch token.
		BotLaunch: o.BotLaunch,
		// Request frames run against the mux's socket routes, attributed to the client address the
		// HTTP layer would resolve for the upgrade request (the same trusted-proxy rule).
		Requests: requests,
		ClientAddr: func(r *http.Request) string {
			addr := server.RealIP(r, trustedProxies)
			if !addr.IsValid() {
				return r.RemoteAddr
			}
			return net.JoinHostPort(addr.String(), "0")
		},
		CurrentAppEntry: appEntry,
		OnPresenceChanged: func(user id.ID) {
			if presence != nil {
				presence.Changed(context.Background(), user)
			}
		},
		// Discovery and hello advertise the same version lists used by HTTP negotiation.
		WireVersions: o.WireVersions, E2EEVersions: o.E2EEVersions, MediaVersions: o.MediaVersions,
		// A sweep that closes a device's socket because its account now owes a second factor
		// (web3.6 S3: the operator's reset, run by another process) also cuts the device's calls.
		OnFactorOwed: func(device id.ID) { cutFromCalls(context.Background(), device) },
		// AW2: a user's last connection closing starts the 30 s grace after which their AFK away
		// rows clear unless they reconnect (Q2, as revised), and a typing op clears the
		// community's (Q1).
		OnUserOffline: func(user id.ID) {
			if callRoutes != nil {
				callRoutes.AFKOffline(context.Background(), user)
			}
		},
		OnTyping: func(ctx context.Context, user, channel id.ID) {
			if callRoutes != nil {
				callRoutes.AFKActiveInChannel(ctx, user, channel)
			}
		},
		Store:                  o.Repo,
		Clock:                  o.Clock,
		Log:                    o.Log,
		Metrics:                o.Metrics,
		Auth:                   sessions,
		ScopeResolver:          gatewayScopeResolver{repo: o.Repo},
		CommunityCompatibility: botCapability,
		TypingAudience:         api.TypingAudience(o.Repo),
		VoiceSelfAudience:      api.VoiceSelfAudience(o.Repo, callSFU),
		// The self-mute and self-deafen bits a device in a live room sent, for the voice snapshot
		// (GET /v1/channels/{id}/call, web-3 task 3).
		VoiceSelfStored: func(call, device id.ID, bits uint64) {
			if events != nil {
				events.SetSelf(call, device, bits)
			}
		},
		Outstanding: func(ctx context.Context, groupID id.ID) uint64 {
			rows, err := delivery.Outstanding(ctx, groupID)
			if err != nil {
				return 0
			}
			return uint64(len(rows))
		},
		CommitAck: func(ctx context.Context, groupID, deviceID id.ID, round uint64) {
			_ = delivery.AckCommitNeeded(ctx, groupID, deviceID, round)
		},
		InstanceID:     instance.InstanceID,
		Generation:     instance.Generation,
		HeartbeatMS:    uint64(o.Config.Gateway.HeartbeatInterval.Value() / time.Millisecond), //nolint:gosec // G115: a non-negative duration in milliseconds
		IdleClose:      o.Config.Gateway.SessionIdleClose.Value(),
		ReadLimit:      o.Config.Gateway.ReadLimitBytes,
		MaxFrameBytes:  o.Config.MaxFrameBytes(),
		TrustedOrigins: o.Config.HTTP.TrustedOrigins,
		// Invariant 7's back-off window, advertised in hello (deviation B23).
		Backoff:       policy.Backoff,
		BackoffJitter: policy.BackoffJitter,
		// The inbound frame bucket: gateway.frame_burst frames a second, gateway.frame_burst_max
		// at once.
		FramesPerSecond: float64(o.Config.Gateway.FrameBurst),
		FrameBurst:      o.Config.Gateway.FrameBurstMax,
	})
	presence = api.NewPresenceService(o.Repo, gw, o.Clock, o.Log)
	deps.Presence = presence
	// The releases channel's posts (Task 17): what each community's Bot owes its releases channel, handed over as Bot
	// feed kind 12 until the Bot confirms it.
	releasePosts := api.NewReleasePosts(api.ReleasePostsOptions{Repo: o.Repo, Clock: o.Clock, Log: o.Log,
		Notify: func(community id.ID) {
			if botFeed != nil {
				botFeed.ReleasesChanged(community)
			}
		}})
	// Its workers outlive New's context: Shutdown stops them.
	botFeed = api.NewBotFeed(context.WithoutCancel(ctx), api.BotFeedOptions{Repo: o.Repo, Gateway: gw, Log: o.Log, Skipped: o.Metrics.BotFeedSkip,
		Releases: releasePosts})
	// The signed releases feed is polled only while a community has the releases channel on and the Bot is enabled
	// (P15), once at start and every 30 minutes; a turn-on or turn-off wakes it (P14). [releases] feed_url "" stops it.
	releasesPoller := releasefeed.NewPoller(releasefeed.Options{
		URL: o.Config.Releases.FeedURL, Clock: o.Clock, Log: o.Log,
		Keys: o.ReleasesFeedKeys, Client: o.ReleasesFeedClient,
		Active: func(ctx context.Context) (bool, error) {
			if !o.Config.Bot.Enabled {
				return false, nil
			}
			return releasePosts.Active(ctx)
		},
		OnFeed: releasePosts.FeedArrived,
	})
	deps.ReleasesHooks = releasePosts
	deps.ReleasesWake = releasesPoller.Wake
	deps.ReleasesPosted = botFeed.ReleasesChanged
	channels, acl := deliverySeams(o)
	// Part C wave 4 (Task 20): a commit that adds a device to a community text group raises its
	// history request in the commit's transaction, and op 22 tells the sharers after it.
	history := api.NewHistoryRequests(o.Repo, gw, o.Clock, historyLimitsFromConfig(o.Config), o.Log)
	delivery, err = ds.New(ds.Options{
		Store:         o.Repo,
		BotCapability: botCapability,
		Wasm:          wasm,
		Gateway:       gw,
		Clock:         o.Clock,
		Log:           o.Log,
		Metrics:       o.Metrics,
		Keys:          keys,
		Policy:        policy,
		Channels:      channels,
		ACL:           acl,
		// send_messages and slow mode on end-to-end encrypted posts, by the upload class (web3.7
		// SB1, protocol/02 § Upload class), and the history envelopes of class 2 (Part C wave 4 Task 21).
		// Plays, stops and asset messages (classes 3 to 5, wire 8) through the call routes' sound gate.
		PostPolicy: api.PostPolicy{Repo: o.Repo, Resolver: api.NewResolver(o.Repo), History: historyLimitsFromConfig(o.Config), Sounds: sounds},
		// The device lists are verified in the guest (NV-B8, deviation B32).
		DeviceLists: deviceLists,
		// A fork-quarantined device is queued to be cut from every live call; the hook only enqueues,
		// so the fork-report path never waits on the SFU (dilla-media task 10).
		OnQuarantine: cutFromCalls,
		// G29: a device a commit, a heal or a registry replacement took out of a call group leaves the
		// call's room at once. The evictor runs after the group lock is released, on the committer's
		// request goroutine, and only queues the removal (CALLS-6): the call retry loop makes it under
		// the call's own lock (dilla-media task 12), so no commit waits on the SFU.
		CallEvictor: func(ctx context.Context, groupID id.ID, removed []id.ID) {
			if events != nil {
				events.Evict(ctx, groupID, removed)
			}
		},
		// The Remove of a device that dropped out of a call and is back is not issued again.
		BackInCall: func(ctx context.Context, groupID id.ID, absent []store.MemberRow) []id.ID {
			if callRoutes == nil {
				return nil
			}
			return callRoutes.BackInCall(ctx, groupID, absent)
		},
		// Bot v2 task 12: an epoch of a Bot channel's group or of a call the Bot is in reaches the Bot's
		// event feed as channel_group. The feed only queues; it runs under the group lock.
		OnEpoch: botFeed.GroupEpoch,
		Joins:   history,
	})
	if err != nil {
		return nil, err
	}
	deps.MessageDeleted = delivery.NotifyMessageDeleted
	deps.FilesRemoved = delivery.NotifyFilesRemoved
	// A `dillad restore` left pending finishes here (invariant 11): the CLI ran the restore's SQL
	// with no delivery service, and OnRestore — the same call the in-process path makes — re-arms
	// every heal window from this start. It runs BEFORE Start, so the sweeper never closes a group
	// on a deadline that ran out while the instance was down.
	if finished, err := delivery.FinishRestore(ctx); err != nil {
		closeWasmOnError()
		return nil, fmt.Errorf("dillad: finish the pending restore: %w", err)
	} else if finished {
		o.Log.Warn("finished a restore: every group is epoch-unknown until a member heals it",
			"generation", instance.Generation, "heal_window", policy.HealWindow.String())
	}

	// Revoking a device closes its sockets in the same breath as its sessions
	// (protocol/02, "Device sessions", rule 6).
	closeDevice := func(device id.ID) {
		gw.CloseDevice(device, gateway.CloseSessionRevoked, "device revoked")
	}
	// A revoked device (and every device of a user RevokeUser disables) is also queued to be cut from
	// every live call (dilla-media task 10): CutDevice only enqueues and wakes the call retry loop, so
	// the revocation path never waits on the SFU. A device that is only logged out keeps its call
	// permission (the cut leaves a device that is not barred as it is).
	sessions.OnRevoke = func(device id.ID) {
		closeDevice(device)
		cutFromCalls(context.Background(), device)
	}
	deps.CloseGateway = closeDevice
	// POST /v1/gateway/ticket mints from the gateway's own store; a second
	// store would mint tickets the upgrade has never heard of.
	deps.Tickets = gw.Tickets()
	// The backup routes store the sealed header objects content-addressed in the same blob store as attachments (protocol/09 § Backups).
	deps.Blobs = blobs
	deps.DeviceLists = deviceLists
	// A device is proposed into a DM only once its user's signed list names it (invariant 4), and
	// pairing publishes the KeyPackages before the list: the list's publish is the second trigger.
	deps.AfterDeviceList = func(ctx context.Context, userID id.ID, revoked []id.ID) {
		removeRevokedDevices(ctx, o.Repo, delivery, o.Log, userID, revoked)
		if err := api.SyncUserDMs(ctx, o.Repo, delivery, userID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "bringing a user's DMs in line after a device-list publish failed",
				"user", userID, "err", err)
		}
	}
	// Bot v2 Task 9: a published catalog goes to each connected member as op 61, filtered for that
	// member. Task 12: Bot-channel marks and unmarks, and device-list publishes, reach the Bot's event feed.
	deps.BotCatalogGateway = gw
	deps.BotChannelEvents = botFeed
	deps.BotFeed = botFeed
	// Bot v2 Task 22: a mark proposes the Bot into the channel's group, and the Bot page's re-add proposes it out and in.
	deps.BotMembership = delivery
	// Members re-read the Bot channels on a mark or an unmark (op 54); the Bot's feed hears the mark itself.
	deps.BotChannelsNotify = api.NewStructureNotifier(gw, o.Repo, o.Log)
	// Bot v2 Task 10: sealed commands go to the Bot runtime's connection, replies to the requesting
	// device and state hints to their scope, all through the gateway.
	deps.BotRelay = gw
	// Part C: a committed backup section or manifest write nudges the user's other devices (op 13).
	deps.AccountChanged = gw
	// Bot v2 Task 13: an incoming webhook POST goes to the Bot's live connection (op 66) and waits for its ack.
	deps.BotWebhooks = gw
	// Fix round 1: a sender's avatar_url is fetched by dillad (hardened, internal/webhookavatar), re-encoded and
	// served to members, so no viewer's address reaches the sender. The instance's own addresses are refused targets.
	avatarSelf := webhookavatar.LocalAddrs()
	if o.Config.Instance.PublicIP.IsValid() {
		avatarSelf = append(avatarSelf, o.Config.Instance.PublicIP)
	}
	// instance.domain is resolved too (fix round 2 N-4), in the background every 10 minutes (Start, below): behind a proxy it names the
	// proxy's public address, which public_ip may not be set to.
	deps.WebhookAvatars = webhookavatar.New(webhookavatar.Options{Clock: o.Clock, Limiter: limiter, Self: avatarSelf, SelfDomain: o.Config.Instance.Domain})
	botRoleNotify := api.NewStructureNotifier(gw, o.Repo, o.Log).WithBotFeed(botFeed)
	// A deleted account: the others see at once that the member has gone, then the Removes go out, one per device and
	// group, also for a device that was revoked before the deletion. The person does not wait for them. Shutdown does, for
	// removalsLimit. The hourly pass over the deleted accounts ends here too.
	removals := newRemovals()
	deps.AfterAccountDeleted = func(ctx context.Context, user id.ID, res ops.DeleteAccountResult) {
		removals.run(ctx, func(ctx context.Context) {
			for _, community := range res.Communities {
				api.AfterMembershipEnded(ctx, callRoutes, botRoleNotify, community, user)
			}
			rows, err := o.Repo.ListDevicesByUser(ctx, user)
			if err != nil {
				if ctx.Err() == nil {
					o.Log.ErrorContext(ctx, "reading a deleted account's devices failed", "user", user.String(), "err", err)
				}
				return
			}
			devices := make([]id.ID, len(rows))
			for i, row := range rows {
				devices[i] = row.ID
			}
			removeRevokedDevices(ctx, o.Repo, delivery, o.Log, user, devices)
		})
	}
	deps.BotRevoked = func(ctx context.Context, installation store.BotInstallationRow, remove bool) {
		if remove {
			// Removal deletes the Bot's member row and managed role: a leave, so live members re-read the
			// member list (op 54) instead of keeping the Bot until a focus or reconnect.
			defer botRoleNotify.Changed(ctx, installation.CommunityID)
		}
		// The disabled or removed Bot's event feed goes with it (Task 12 fix round 1 M-4).
		botFeed.Forget(installation.ID)
		if installation.DeviceID == nil {
			return
		}
		deviceID := *installation.DeviceID
		if deps.CloseGateway != nil {
			deps.CloseGateway(deviceID)
		}
		cutFromCalls(ctx, deviceID)
		if err := api.RemoveRevokedDevices(ctx, o.Repo, delivery, []id.ID{deviceID}); err != nil {
			o.Log.ErrorContext(ctx, "prompting MLS removal for disabled bot device", "device", deviceID.String(), "err", err)
		}
	}
	deps.BotEnrolled = func(ctx context.Context, installation store.BotInstallationRow) {
		if installation.UserID == nil {
			return
		}
		if err := api.SyncBotChannelEligibility(ctx, o.Repo, delivery, installation.CommunityID, *installation.UserID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "bringing channel groups in line after bot enrollment failed",
				"community", installation.CommunityID.String(), "user", installation.UserID.String(), "err", err)
		}
		// Enrollment commits the Bot's membership and role: a join, so live members re-read the
		// member list (op 54) and name the Bot without waiting for a focus or reconnect.
		botRoleNotify.Changed(ctx, installation.CommunityID)
	}
	deps.BotMembershipPending = func(ctx context.Context, installation store.BotInstallationRow, channels []id.ID) {
		if installation.UserID == nil {
			return
		}
		if err := api.SyncBotChannelEligibility(ctx, o.Repo, delivery, installation.CommunityID, *installation.UserID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "refreshing pending bot channel eligibility failed",
				"community", installation.CommunityID.String(), "err", err)
		}
		for _, channelID := range channels {
			channel, err := o.Repo.GetChannel(ctx, channelID)
			if err != nil || channel.CommunityID == nil || *channel.CommunityID != installation.CommunityID ||
				channel.DeletedAt != nil || channel.Kind != api.ChannelText || channel.Mode != api.ModeE2EE {
				o.Log.ErrorContext(ctx, "reading a bot's pending text channel failed",
					"community", installation.CommunityID.String(), "channel", channelID.String(), "err", err)
				continue
			}
			if err := api.SyncGroupMembers(ctx, o.Repo, delivery, channel, o.Clock.Now().Unix()); err != nil {
				o.Log.ErrorContext(ctx, "proposing a missing bot text-group membership failed",
					"community", installation.CommunityID.String(), "channel", channelID.String(), "err", err)
			}
		}
	}
	deps.BotProfileChanged = botRoleNotify.Changed
	// A health report that changes the Bot's judged state (offline, ready, degraded), or a silence long enough to make it
	// offline (BotHealth.Watch, started below), is op 54 to the members, who re-read the catalog and its status: the
	// picker learns the Bot came up, or went away, without a reload. The Bot's own feed is not told:
	// nothing in the community's structure changed.
	statusNotify := api.NewStructureNotifier(gw, o.Repo, o.Log)
	deps.BotHealth.OnChange(func(community id.ID) { go statusNotify.Changed(context.Background(), community) })
	// Bot v2 task 14: the supervised Bot polls nothing; an installation change is a SIGHUP to it (Supervisor.Nudge).
	if n, ok := o.BotLaunch.(interface{ Nudge() }); ok {
		deps.BotInstallationsChanged = n.Nudge
	}
	deps.BotJoinRoleGranted = func(ctx context.Context, communityID, memberID id.ID) {
		if err := api.SyncBotChannelEligibility(ctx, o.Repo, delivery, communityID, memberID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "bringing channel groups in line after bot join role grant failed",
				"community", communityID.String(), "user", memberID.String(), "err", err)
		}
		if callRoutes != nil && o.SFU != nil {
			callRoutes.RequestSync(ctx, communityID, &memberID, nil)
		}
		botRoleNotify.Changed(ctx, communityID)
	}

	api.Register(mux, deps)

	// The upgrade is HTTP/1.1 only: a WebSocket needs Hijacker, so this route
	// is never served over h2c (R19).
	mux.Handle("GET /gateway", gw.Handler())

	// Every Register method on *api.Groups is called exactly once (deviations
	// B29, B31): there is no api.KeyPackages, api.Welcomes or api.Heal type.
	//
	// MaxBody is left at zero, which is each handler group's own §5.3 cap (the
	// delivery service's 2 MiB, the small routes' 64 KiB): dilla.toml carries no
	// body-size key, and the plan's `o.Config.Limits.MaxBodyBytes` does not
	// exist (deviation B35).
	// Every delivery-service route is metered per device session from [limits.rate], on the
	// same limiter the unauthenticated routes use (its keys are class-prefixed).
	groups := &api.Groups{DS: delivery, Deps: deps, Limiter: limiter}
	// A channel's freshly registered group is populated by batched delivery-service Adds (Plan 2
	// task 7, protocol/01 § Joining: "creating a private channel … is done by the DS issuing Add
	// proposals in batches"). Groups runs the hook after the 201 is flushed, on its own goroutine
	// under a context the request's cancellation does not reach, and Shutdown drains it. The
	// registration has already succeeded, so a failure is logged; the next membership change of
	// the channel re-derives it.
	groups.AfterRegister = func(ctx context.Context, groupID id.ID) {
		if err := api.SyncRegisteredGroup(ctx, o.Repo, delivery, groupID,
			o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "populating a registered group failed", "group", groupID, "err", err)
		}
	}
	// A device that published its KeyPackages may now be Added where it could not be before: a
	// DM's group is populated only with devices that hold one (Plan 2 task 6). The hook runs after
	// the 201, as AfterRegister does, and a failure is logged; the DM's next membership change
	// re-derives it.
	groups.AfterKeyPackages = func(ctx context.Context, userID, deviceID id.ID) {
		if err := api.SyncUserDMs(ctx, o.Repo, delivery, userID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "bringing a user's DMs in line after a KeyPackage publish failed",
				"user", userID, "err", err)
		}
		if err := api.SyncEnrolledBotChannels(ctx, o.Repo, delivery, userID, deviceID, o.Clock.Now().Unix()); err != nil {
			o.Log.ErrorContext(ctx, "bringing a bot's channel groups in line after a KeyPackage publish failed",
				"user", userID, "err", err)
		}
	}
	groups.Register(mux, sessions)             // rows 1-3
	groups.RegisterSequencer(mux, sessions)    // rows 4-7, 19
	groups.RegisterRecovery(mux, sessions)     // rows 8-9
	groups.RegisterDirectory(mux, sessions)    // rows 10, 12, 15-16
	groups.RegisterBotDirectory(mux, sessions) // managed Bot KeyPackage publication and receipts
	groups.RegisterHeal(mux, sessions)         // rows 13-14
	// Plan 2: communities, channels and their members, roles, bans, community invites, DMs,
	// readable channels, blobs, reports, calls and the admin routes (routes.go), behind the same
	// session middleware and [limits.rate] meter as the routes above; then LiveKit's signalling
	// paths when this process runs an SFU.
	callRoutes, roles := mountPlanTwo(mux, planTwo{
		ctx: ctx, o: o, instance: instance, sessions: sessions, limiter: limiter, delivery: delivery, gw: gw,
		blobs: blobs, uploads: deps.UploadMeter, keys: franking, calls: calls, diagnose: diagnostics(o, wasm, blobs),
		botEvents: deps.BotChannelEvents, botFeed: botFeed, history: history,
	})
	stopAFK = callRoutes.StopAFK
	sounds.Set(callRoutes)
	(&api.Messages{
		DS:                 delivery,
		MaxCiphertextBytes: o.Config.Limits.MaxCiphertextBytes,
		Limiter:            limiter,
		// An upload into a community text group is activity (AW2, Q1).
		AfterUpload: func(ctx context.Context, user, group id.ID) {
			if callRoutes != nil {
				callRoutes.AFKActiveInGroup(ctx, user, group)
			}
		},
	}).WithRoles(roles).Register(mux, sessions) // rows 11, 17, 18 and the cursor
	if o.SFU != nil {
		if err := mountRTC(mux, o.SFU, callRoutes, o.Config.Server.TrustedProxyCIDRs, limiter, o.Log); err != nil {
			closeWasmOnError()
			return nil, err
		}
	}
	// The SFU's webhooks drive the call lifecycle through these (dilla-media task 12); `dillad serve`
	// hands Handle to its loopback webhook listener. They are built even without an SFU: the call
	// routes end calls through them. An interface holding a nil SFU is not a nil interface, so it is
	// handed over only when there is one.
	events = api.NewCallEvents(o.Repo, api.NewResolver(o.Repo), delivery, callSFU, callRoutes, gw, o.Clock, o.Log).
		WithGauge(o.Metrics)

	if err := delivery.Start(ctx); err != nil {
		closeWasmOnError()
		return nil, err
	}
	// AW2 (R-AW1): a call left live in an AFK channel ends and its users are listed as away, before
	// any listener exists; the boot grace starts here (R-AW5), and the maintenance tick clears the
	// rows of users who did not reconnect within it (sweep).
	if _, err := callRoutes.EndAFKCalls(ctx); err != nil {
		o.Log.ErrorContext(ctx, "ending the calls in AFK channels", "err", err)
	}
	// From here an error return must also stop what Start started: the watchdog and the sweeper
	// would otherwise keep running against a runtime closeWasmOnError has just closed.
	stopOnError := func() {
		_ = delivery.Shutdown(context.Background())
		closeWasmOnError()
	}
	// The extension point parts 1b and 2 mount through. Registering after the 1a
	// routes means a conflicting pattern panics at start-up, where the stdlib
	// mux reports which two patterns collide.
	for _, register := range o.Extra {
		register(mux)
	}
	mux.Handle("GET /healthz", o.Health.Liveness())
	mux.Handle("GET /readyz", o.Health.Readiness())
	if o.Config.Metrics.Enabled {
		token, err := scrapeToken(o)
		if err != nil {
			stopOnError()
			return nil, err
		}
		mux.Handle("GET "+o.Config.Metrics.Path, o.Metrics.Handler(o.Config.Metrics.RequireAdmin, token))
	}

	// /download/{platform} redirects to the verified desktop release asset of the configured channel.
	downloads := o.DesktopDownloadRoutes
	if downloads == nil {
		downloads = desktopdownload.New(desktopdownload.Options{Channel: o.DesktopDownloadChannel, Log: o.Log})
	}
	mux.Handle("GET /download/{platform}", downloads)
	// The download pages answer only what no route and no reserved prefix answers
	// (internal/web.Fallback): the mux keeps its own 404s and 405s, and the method-less
	// /rtc patterns mountRTC adds stay legal. dillad serves no browser client (Task 12):
	// its former paths are a 302 to /download; a web root (Options.Web) is a test-only seam.
	h := web.Fallback(mux, tree)
	h = generationHeader(h, instance.Generation)
	// The Bot's enrollment is the socket's alone (fix round 1, M-1), with or without a supervisor (final review I3).
	h = refuseEnrollmentOffSocket(h)
	// Recover sits INSIDE RequestLog, not outside it. server.RequestLog logs
	// and calls observe after next.ServeHTTP returns, with no defer, so a panic
	// unwinding past it skips both: the outer-Recover order produced no
	// msg=http line and no dilla_http_requests_total sample for a panicking
	// request, and handler panics never reached the 5xx rate an operator
	// alerts on. This way Recover writes its 500 through RequestLog's
	// statusWriter, so the request is logged and counted as the 5xx it is.
	h = server.Recover(o.Log)(h)
	h = server.RequestLog(o.Log, o.Clock, o.Metrics.ObserveHTTP)(h)

	s := &Server{
		o: o, mux: mux, requests: requests, handler: h, sessions: sessions, instance: instance,
		wasm: wasm, ownsWasm: ownsWasm, gw: gw, cutDevice: cutFromCalls, ds: delivery, groups: groups, removals: removals, presence: presence, events: events,
		calls: callRoutes, history: history,
		blobs: blobs, ownsBlobs: ownsBlobs,
		throttle: throttle, limiter: limiter, passkeys: passkeys, botFeed: botFeed,
		// The Removes go out beside the tick, which does not wait for them; Shutdown ends the tick's context, not them.
		deletions: &ops.DeletionPass{Repo: o.Repo, Log: o.Log, Deleted: func(ctx context.Context, user id.ID, res ops.DeleteAccountResult) {
			deps.AfterAccountDeleted(context.WithoutCancel(ctx), user, res)
		}},
	}
	// One http.Server for whichever listener tls.mode chooses (Plan 2 task 16):
	// ReadHeaderTimeout is never zero, ReadTimeout and WriteTimeout stay unset
	// because the gateway's WebSocket shares the listener and keeps its own
	// deadlines, and the protocols follow the listener — HTTP/1.1 plus stdlib
	// h2c behind a proxy (facts-http-gateway §4.1), HTTP/1.1 plus h2 over TLS on
	// the direct listener. /gateway stays HTTP/1.1 either way: a WebSocket
	// upgrade is an HTTP/1.1 mechanism, and GODEBUG=http2xconnect stays unset.
	s.httpSrv = server.NewHTTPServer(h, o.Config, o.Log)
	o.Health.Gate("db").Set(true, "")
	o.Health.Gate("schema").Set(true, "")
	// The wasi runtime is built (or was handed in) and the delivery service it validates in has
	// started its watchdog and sweeper, which is what the heal machinery of invariant 11 runs on.
	o.Health.Gate("wasi").Set(true, "")
	o.Health.Gate("heal").Set(true, "")
	// The composition root starts neither the SFU nor the ACME client: `dillad serve` does, and
	// sets these two gates from the subsystems it starts — only when they are configured (Plan 2
	// task 16). An in-process host (the test harness, dilladtest) runs neither, and left red the
	// gates would keep its /readyz at 503 forever. An SFU handed in through Options.SFU was started
	// by serve, which has already set its gate.
	if o.SFU == nil {
		o.Health.Gate("livekit").Set(true, "not started by the composition root")
	}
	o.Health.Gate("tls").Set(true, "not started by the composition root")
	// The gateway's maintenance loop: 4009 for an overdue heartbeat and the resume window's
	// expiry, every heartbeat interval on the instance clock, with the login throttle, the rate
	// limiter's idle buckets and the expired sessions swept on the same tick. Without it a
	// connection that stops heartbeating stays "online" forever and every suspended connection
	// keeps its ring for the life of the process.
	s.maintenance = gw.Run(context.WithoutCancel(ctx), s.sweep)
	// The call grant retry loop runs on its own goroutine and ticker, never on the maintenance tick
	// above: a slow or hung SFU must not delay closing a revoked session's socket.
	if o.SFU != nil {
		s.stopCallRetries = callRoutes.StartRetries(api.CallRetryInterval)
	}
	s.stopIdleClose = callRoutes.StartIdleClose(api.CallRetryInterval)
	s.stopAvatars = deps.WebhookAvatars.Start()
	s.stopBotHealth = deps.BotHealth.Watch()
	// Task 17: a start on a release version not yet announced queues its running post in each enabled community (a dev
	// build queues none); then the poller fetches once and goes on every 30 minutes.
	if err := releasePosts.Started(ctx, o.Version); err != nil {
		o.Log.ErrorContext(ctx, "the running version's release posts could not be queued", "outcome", "started_failed")
	}
	pollCtx, stopPoll := context.WithCancel(context.WithoutCancel(ctx))
	polled := make(chan struct{})
	go func() {
		defer close(polled)
		releasesPoller.Run(pollCtx)
	}()
	s.stopReleases = func() {
		stopPoll()
		<-polled
	}
	s.wakeReleases = releasesPoller.Wake
	return s, nil
}

// BotStructuralEventRetention is how long a Bot structural event is kept before the maintenance tick prunes it.
const BotStructuralEventRetention = 7 * 24 * time.Hour

// LoginAttemptRetention is how long a sign-in attempt, with its IP address, is kept before the maintenance tick prunes it.
const LoginAttemptRetention = 30 * 24 * time.Hour

// SignInChangeRetention is how long a change to how an account signs in is kept for its owner to see before the
// maintenance tick prunes it.
const SignInChangeRetention = 90 * 24 * time.Hour

// One pass deletes attempts in steps of loginAttemptStep, so that SQLite's one writer is free in between, and ends after
// loginAttemptSteps, because the tick also closes dead connections. The next hour goes on with what is left.
const (
	loginAttemptStep  = 1000
	loginAttemptSteps = 100
)

// removeRevokedDevices proposes the Removes of a person's revoked devices and logs each that fails, with ids only. The
// delivery service's sweep proposes those again.
func removeRevokedDevices(ctx context.Context, repo store.Repository, delivery api.DS, log *slog.Logger, user id.ID, revoked []id.ID) {
	if len(revoked) == 0 {
		return
	}
	log.InfoContext(ctx, "removing revoked devices", "user", user.String())
	err := api.RemoveRevokedDevices(ctx, repo, delivery, revoked)
	if err == nil || ctx.Err() != nil { // the server is stopping, and has said so
		return
	}
	joined := []error{err}
	if many, ok := err.(interface{ Unwrap() []error }); ok {
		joined = many.Unwrap()
	}
	for _, one := range joined {
		var re *api.RevokedRemoveError
		if errors.As(one, &re) {
			log.ErrorContext(ctx, "proposing a revoked device's Remove failed",
				"user", user.String(), "group", re.Group.String(), "device", re.Device.String(), "err", re.Err)
		} else {
			log.ErrorContext(ctx, "reading a revoked device's groups failed", "user", user.String(), "err", one)
		}
	}
}

// pruneLoginAttempts deletes the sign-in attempts from before the retention. The lockout counts in memory
// (auth.Throttle) and nothing else reads them; an operator who has it look back further than the retention still keeps
// the attempts it looks at.
func (s *Server) pruneLoginAttempts(ctx context.Context, now time.Time) error {
	before := now.Add(-max(LoginAttemptRetention, s.o.Config.Auth.Lockout.ObservationWindow.Value())).Unix()
	after := now.Add(time.Hour).Unix() // the clock was wrong then, and not only by a little
	for range loginAttemptSteps {
		n, err := s.o.Repo.PruneLoginAttempts(ctx, before, after, loginAttemptStep)
		if err != nil || n < loginAttemptStep {
			return err
		}
	}
	return nil
}

// sweep is the maintenance tick's non-gateway half.
func (s *Server) sweep(ctx context.Context) {
	s.throttle.Sweep()
	s.limiter.Sweep()
	if _, err := s.o.Repo.PruneSessions(ctx, s.o.Clock.Now().Unix()); err != nil {
		s.o.Log.Warn("pruning expired sessions failed", "err", err)
	}
	// Expired WebAuthn ceremonies (a login begin nobody finished) go too, so webauthn_ceremonies holds only live ones.
	if s.passkeys != nil {
		if _, err := s.passkeys.PruneCeremonies(ctx); err != nil {
			s.o.Log.Warn("pruning expired passkey ceremonies failed", "err", err)
		}
	}
	// Bot v2 Task 23 fix round 1 (L5): the Bot's structural events are read by nothing any more, so they go after
	// BotStructuralEventRetention, at most once an hour. Pruning keeps each stream's high water, which a manual
	// warning's revision is drawn from, so revisions never repeat.
	if now := s.o.Clock.Now(); now.Sub(s.lastEventPrune) >= time.Hour {
		s.lastEventPrune = now
		if err := s.o.Repo.Tx(ctx, func(tx store.Repository) error {
			_, err := tx.PruneBotStructuralEvents(ctx, now.Add(-BotStructuralEventRetention).Unix())
			return err
		}); err != nil {
			s.o.Log.Warn("pruning old bot structural events failed", "err", err)
		}
		// Reports closed 90 days ago go on the same hourly turn, with the notes about them.
		if err := api.SweepReports(ctx, s.o.Repo, now); err != nil {
			s.o.Log.Warn("deleting old closed reports failed", "err_code", "store")
		}
		// So do the timeouts that have ended: one outlasts the membership, so no leave deletes it.
		if err := s.o.Repo.DeleteEndedMemberTimeouts(ctx, now.Unix()); err != nil {
			s.o.Log.Warn("deleting ended timeouts failed", "err_code", "store")
		}
	}
	if now := s.o.Clock.Now(); now.Sub(s.lastAttemptPrune) >= time.Hour {
		s.lastAttemptPrune = now
		if err := s.pruneLoginAttempts(ctx, now); err != nil {
			s.o.Log.Warn("pruning old sign-in attempts failed", "err", err)
		}
		if _, err := s.o.Repo.PruneSignInChanges(ctx, now.Add(-SignInChangeRetention).Unix()); err != nil {
			s.o.Log.Warn("pruning old changes to how accounts sign in failed", "err", err)
		}
	}
	if s.deletions != nil {
		s.deletions.Step(ctx, s.o.Clock.Now())
	}
	// Part C wave 4 (Task 20): lapsed history claims reopen, and requests 30 days old or whose joiner
	// lost the channel expire, at most once an hour.
	if now := s.o.Clock.Now(); s.history != nil && now.Sub(s.lastHistorySweep) >= time.Hour {
		s.lastHistorySweep = now
		if err := s.history.Sweep(ctx); err != nil {
			s.o.Log.Warn("sweeping history requests failed", "err_code", "store")
		}
	}
	// R-AW5: once, after the boot grace, the away rows of users with no gateway connection go, and a
	// boot-time AFK-call end that failed is retried. It runs on its own goroutine (one pass at a time,
	// AFKMaintenance's own guard; tracked and cancelled by StopAFK in shutdown), so a large walk never
	// delays this tick's heartbeat enforcement.
	if s.calls != nil {
		s.calls.GoAFKMaintenance()
	}
}

// Throttle is the login throttle New built; the maintenance loop sweeps it.
func (s *Server) Throttle() *auth.Throttle { return s.throttle }

func (s *Server) Handler() http.Handler { return s.handler }
func (s *Server) Mux() *server.Mux      { return s.mux }

// SocketDispatcher runs a request frame against the socket routes, as the gateway does for a connection. Tests drive
// the routes that moved to the socket through it (internal/api/sockettest).
func (s *Server) SocketDispatcher() *api.SocketDispatcher { return s.requests }
func (s *Server) Repo() store.Repository                  { return s.o.Repo }
func (s *Server) Sessions() *auth.Sessions                { return s.sessions }

// DS returns the delivery service New built. It is one of three harness accessors of
// deviation B17 (with Gateway and Now): plain getters over what New built.
func (s *Server) DS() *ds.DS { return s.ds }

// CallEvents is the dispatcher of the SFU's webhooks (dilla-media task 12); `dillad serve` serves its
// Handle on livekit.webhook_listen.
func (s *Server) CallEvents() *api.CallEvents { return s.events }

func (s *Server) Gateway() *gateway.Gateway { return s.gw }

// WakeReleases makes the releases feed poller poll now instead of at its next time, as turning the releases channel on
// does (releasefeed.Poller.Wake). It never blocks. The test host calls it after it publishes a feed of its own.
func (s *Server) WakeReleases() {
	if s.wakeReleases != nil {
		s.wakeReleases()
	}
}
func (s *Server) Now() time.Time { return s.o.Clock.Now() }

// DrainHooks waits until every post-answer hook that proposes to groups (AfterRegister, AfterKeyPackages and
// AfterAccountDeleted, which the hourly pass runs too) has returned, or ctx ends. Shutdown does the same before it
// stops the delivery service; a harness calls it to order a scenario's next step after the
// proposals a registration or a publish issues.
func (s *Server) DrainHooks(ctx context.Context) error {
	return errors.Join(s.groups.Drain(ctx), s.removals.inFlight.Wait(ctx))
}

// CommitCount is the delivery service's own accepted-commit counter. A
// scenario that asserts "at most four commits for 1,000 devices" needs the
// instance's count, not the client's.
func (s *Server) CommitCount() int { return s.ds.AcceptedCommits() }

// DebugState is the counter bundle the test control listener reports. The type
// is ds.DebugState and not a dilladtest one (deviation B35): dilladtest imports
// this package, and the release binary must never link it.
type DebugState = ds.DebugState

// DebugState reads the delivery service's counters.
func (s *Server) DebugState(ctx context.Context) (DebugState, error) {
	return s.ds.DebugState(ctx)
}

// Protocols reports the HTTP protocols the listener is configured for, so a
// doctor leg and a test can both assert that unencrypted HTTP/2 is on.
func (s *Server) Protocols() *http.Protocols { return s.httpSrv.Protocols }

// BotSocketHTTPRoutes is everything but /gateway that the supervised Bot's Unix socket serves (Bot v2 task 14, Task 11
// review M-7): the HTTP routes the Bot calls before it has a gateway connection to send request frames on. They are its
// discovery (the instance document and limits), its enrollment (the runtime credential's installation list, claim,
// enroll and status, and the credential finalize the device session sends while the installation is enrolling, which
// the gateway does not admit), the session ceremony and negotiate, and its own device list, which it reads and
// publishes before the device session is joining. Every route the Bot calls once its gateway runs is a socket route,
// sent as a request frame (internal/bot/client.SocketRoutes); the rest of dillad's HTTP surface answers 404 here.
var BotSocketHTTPRoutes = []string{
	"GET /v1/instance",
	"GET /v1/instance/limits",
	"POST /v1/devices/{device_id}/sessions/challenge",
	"POST /v1/devices/{device_id}/sessions",
	"POST /v1/sessions/negotiate",
	"GET /v1/users/{user_id}/device-list",
	"PUT /v1/users/{user_id}/device-list",
	"GET /v1/bot-runtime/installations",
	"POST /v1/bot-runtime/installations/{installation}/claim",
	"POST /v1/bot-runtime/installations/{installation}/enroll",
	"PUT /v1/bot-runtime/installations/{installation}/credential",
	"PUT /v1/bot-runtime/installations/{installation}/status",
}

// BotEnrollmentRoutes are the Bot runtime routes that stay on HTTP (Bot v2 task 14 ruling): the runtime credential's
// list, claim, enroll and status, and the device session's credential finalize while enrolling.
var BotEnrollmentRoutes = []string{
	"GET /v1/bot-runtime/installations",
	"POST /v1/bot-runtime/installations/{installation}/claim",
	"POST /v1/bot-runtime/installations/{installation}/enroll",
	"PUT /v1/bot-runtime/installations/{installation}/credential",
	"PUT /v1/bot-runtime/installations/{installation}/status",
}

// botSocketKey marks a request BotSocketHandler forwards: it came over the supervised Bot's Unix socket, behind the
// peer check.
type botSocketKey struct{}

// refuseEnrollmentOffSocket answers 404 to a BotEnrollmentRoutes request that did not come over the Bot's socket
// (fix round 1, M-1; final review I3: whether or not a supervisor runs): nothing legitimate calls them on the public listener, and a leaked runtime
// credential must not be able to claim or enroll an installation from the network.
func refuseEnrollmentOffSocket(next http.Handler) http.Handler {
	mux := http.NewServeMux()
	guard := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if on, _ := r.Context().Value(botSocketKey{}).(bool); !on {
			http.NotFound(w, r)
			return
		}
		next.ServeHTTP(w, r)
	})
	for _, pattern := range BotEnrollmentRoutes {
		mux.Handle(pattern, guard)
	}
	mux.Handle("/", next)
	return mux
}

// BotSocketHandler is the supervised Bot's socket surface: GET /gateway is gw (the Bot's upgrade, gateway.BotHandler),
// each BotSocketHTTPRoutes pattern is app (dillad's own HTTP handler, which applies the route's ordinary middleware),
// and every other request is 404. A refusal is logged with its method only: a path can name a webhook's secret.
func BotSocketHandler(gw, app http.Handler, log *slog.Logger) http.Handler {
	mux := http.NewServeMux()
	mux.Handle("GET /gateway", gw)
	onSocket := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		app.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), botSocketKey{}, true)))
	})
	for _, pattern := range BotSocketHTTPRoutes {
		mux.Handle(pattern, onSocket)
	}
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		if log != nil {
			log.Warn("bot socket: a request outside the Bot's allow-list was refused", "method", r.Method)
		}
		http.NotFound(w, r)
	})
	return mux
}

// ServeBot serves the supervised Bot's Unix socket until ln closes (Bot v2 task 11). Every connection must come from
// the current Bot child (its SO_PEERCRED pid and uid, gateway.BotPeerListener); /gateway is the Bot's upgrade, which
// takes its launch token and binds its managed session (gateway.BotHandler); beside it only BotSocketHTTPRoutes are
// served (BotSocketHandler), so the Bot's pre-session HTTP calls stay on the socket and never cross the public
// listener. Only a Unix listener is served: there is no network form of this path.
func (s *Server) ServeBot(ln net.Listener) error {
	pl, err := gateway.BotPeerListener(ln, s.o.BotLaunch)
	if err != nil {
		return err
	}
	mux := BotSocketHandler(s.gw.BotHandler(), s.handler, s.o.Log)
	// The public listener's limits and timeouts (server.NewHTTPServer), and the peer's pid in every request context.
	srv := server.NewHTTPServer(mux, s.o.Config, s.o.Log)
	srv.ConnContext = gateway.BotConnContext
	s.botMu.Lock()
	s.botSrvs = append(s.botSrvs, srv)
	s.botMu.Unlock()
	if err := srv.Serve(pl); err != nil && !errors.Is(err, http.ErrServerClosed) && !errors.Is(err, net.ErrClosed) {
		return fmt.Errorf("dillad: serve the Bot socket: %w", err)
	}
	return nil
}

func (s *Server) Serve(ctx context.Context, ln net.Listener) error {
	if err := s.httpSrv.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
		return fmt.Errorf("dillad: serve: %w", err)
	}
	return nil
}

// Shutdown drains within shutdown_grace and then closes what is left, in
// dependency order: the HTTP server, the delivery service (it fans out to the
// gateway, and its watchdog and sweeper stop here), the gateway, the wasm
// runtime when New compiled it, and the repository when New opened it — a
// caller that supplied its own store or runtime still owns it.
//
// Shutdown is idempotent: the second and later calls return the first call's
// result and touch nothing.
func (s *Server) Shutdown(ctx context.Context) error {
	s.shutdownOnce.Do(func() { s.shutdownErr = s.shutdown(ctx) })
	return s.shutdownErr
}

func (s *Server) shutdown(ctx context.Context) error {
	s.o.Health.Drain()
	grace := s.o.Config.Server.ShutdownGrace.Value()
	ctx, cancel := context.WithTimeout(ctx, grace)
	defer cancel()
	var err error
	keep := func(e error) {
		if e != nil && err == nil {
			err = e
		}
	}
	if serr := s.httpSrv.Shutdown(ctx); serr != nil {
		keep(s.httpSrv.Close())
	}
	// The Bot's socket: its HTTP requests drain like the public listener's; its upgraded gateway connections are the
	// gateway's, closed with the rest below.
	s.botMu.Lock()
	bots := s.botSrvs
	s.botMu.Unlock()
	for _, srv := range bots {
		if serr := srv.Shutdown(ctx); serr != nil {
			_ = srv.Close()
		}
	}
	// No request is being served any more, so no AfterRegister run can start; the ones still
	// populating a registered group finish before the delivery service they propose through stops.
	if gerr := s.groups.Drain(ctx); gerr != nil {
		keep(fmt.Errorf("dillad: wait for the registered groups being populated: %w", gerr))
	}
	if perr := s.presence.Drain(ctx); perr != nil {
		keep(fmt.Errorf("dillad: drain profile hints: %w", perr))
	}
	// The releases poller queues release posts and pokes the Bot feed: it stops first.
	if s.stopReleases != nil {
		s.stopReleases()
	}
	// No write path can queue Bot feed work any more; its workers stop before the store closes.
	if s.botFeed != nil {
		s.botFeed.Stop()
	}
	if s.maintenance != nil {
		s.maintenance()
	}
	// No tick and no request can start Removes of a deleted account any more.
	s.removals.finish(ctx, s.o.Log)
	// The retry loop's pass in flight is cut short by its cancelled context, and every SFU call in it
	// is bounded by api's sfuCallTimeout, so a hung SFU cannot hold Shutdown.
	if s.stopCallRetries != nil {
		s.stopCallRetries()
	}
	if s.stopIdleClose != nil {
		s.stopIdleClose()
	}
	if s.stopAvatars != nil {
		s.stopAvatars()
	}
	if s.stopBotHealth != nil {
		s.stopBotHealth()
	}
	// AW2 (R3): the op 55 drainer and any AFK maintenance pass stop, and are waited for, before the
	// delivery service and the gateway they use: a pass that ran on would clear the rows of users who
	// look disconnected only because the gateway drains.
	if s.calls != nil {
		s.calls.StopAFK()
	}
	if derr := s.ds.Shutdown(ctx); derr != nil {
		keep(fmt.Errorf("dillad: stop the delivery service: %w", derr))
	}
	if gerr := s.gw.Shutdown(ctx); gerr != nil {
		keep(fmt.Errorf("dillad: stop the gateway: %w", gerr))
	}
	if s.ownsWasm {
		if werr := s.wasm.Close(ctx); werr != nil {
			keep(fmt.Errorf("dillad: close the wasm runtime: %w", werr))
		}
	}
	if s.ownsBlobs {
		if berr := s.blobs.Close(); berr != nil {
			keep(fmt.Errorf("dillad: close the blob store: %w", berr))
		}
	}
	if s.o.closeRepo {
		if cerr := s.o.Repo.Close(); cerr != nil {
			keep(fmt.Errorf("dillad: close store: %w", cerr))
		}
	}
	return err
}

// newWasmRuntime compiles the wasi core New was pointed at. The compilation
// cache lives under the data directory, so a restart loads the compiled module
// instead of compiling it again.
func newWasmRuntime(ctx context.Context, o Options) (*mlswasi.Runtime, error) {
	path := o.CorePath
	if path == "" {
		var err error
		if path, err = defaultCorePath(); err != nil {
			return nil, err
		}
	}
	module, err := os.ReadFile(path) //nolint:gosec // G304: path is Options.CorePath or the wasi core beside the binary
	if err != nil {
		return nil, fmt.Errorf("dillad: read the wasi core %s: %w", path, err)
	}
	rt, err := mlswasi.New(ctx, module, mlswasi.Options{
		CacheDir: filepath.Join(o.Config.Instance.DataDir, "wazero-cache"),
		Now:      o.Clock.Now,
	})
	if err != nil {
		return nil, fmt.Errorf("dillad: build the wasi runtime from %s: %w", path, err)
	}
	return rt, nil
}

// scrapeToken is the bearer token /metrics is guarded with. An empty one with
// metrics.require_admin set is NOT "no token required": obs.Metrics.Handler
// compares the Authorization header against it in constant time, and a request
// with no Authorization header compares equal to "", which would leave the
// whole metric surface open on a default configuration. An unsupplied token
// becomes 32 random bytes nobody holds, so the guarded endpoint answers 401 to
// everyone until the operator sets one, and the log line says so.
func scrapeToken(o Options) (string, error) {
	if !o.Config.Metrics.RequireAdmin || o.ScrapeToken != "" {
		return o.ScrapeToken, nil
	}
	buf := make([]byte, 32)
	if _, err := rand.Read(buf); err != nil {
		return "", fmt.Errorf("dillad: generate a placeholder scrape token: %w", err)
	}
	o.Log.Warn("metrics.require_admin is set and no scrape token was supplied; "+
		"every scrape of this instance will be refused until one is",
		"path", o.Config.Metrics.Path)
	return hex.EncodeToString(buf), nil
}

// ReadHeaderTimeout is the listener's header deadline.
func (s *Server) ReadHeaderTimeout() time.Duration { return s.httpSrv.ReadHeaderTimeout }

// generationHeader stamps X-Dilla-Generation on every response, so an HTTP-only
// client notices a restore without holding a gateway connection.
func generationHeader(next http.Handler, generation uint64) http.Handler {
	value := strconv.FormatUint(generation, 10)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Dilla-Generation", value)
		next.ServeHTTP(w, r)
	})
}

// deviceListGate is auth.DeviceLister over the delivery service's device lists: the session
// gate of protocol/02 § Device sessions item 4 and invariant 4's DSK clause read the same newest
// list through the same guest decoder, so they cannot disagree about which devices a user listed.
type deviceListGate struct{ lists ds.DeviceLists }

func (g deviceListGate) ListedDevices(ctx context.Context, userID id.ID) ([]auth.ListedDevice, error) {
	entries, err := g.lists.Entries(ctx, nil, userID)
	if errors.Is(err, ds.ErrNoDeviceList) {
		return nil, auth.ErrNoDeviceList
	}
	return entries, err
}
