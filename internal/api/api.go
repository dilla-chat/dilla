// Package api is dillad's HTTP surface over internal/store and internal/auth:
// the accounts, devices, device-list, invite, session, auth-ceremony and
// delivery-service routes, all of them deterministic CBOR (interfaces.md §5).
//
// It knows nothing about transport — internal/server owns the mux, the codec,
// the error body and the token buckets — and nothing about MLS, which reaches
// it through internal/ds.
package api

import (
	"context"
	"log/slog"
	"net/http"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	botidentity "github.com/dilla-chat/dilla/internal/bot/identity"
	botruntime "github.com/dilla-chat/dilla/internal/bot/runtime"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/desktopauth"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/obs"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/webhookavatar"
)

// Deps is everything the handlers need, declared once so no handler reaches for
// a package-level variable and no test has to build a server to exercise a
// route. Handlers hang off it by value: a Deps is a bag of pointers and is
// copied per route, never per request.
//
// A field a later task fills is declared nil here and named with that task, so
// no task silently widens a struct another task owns.
type Deps struct {
	Presence     *PresenceService
	Repo         store.Repository
	Clock        clock.Clock
	Log          *slog.Logger
	Limiter      *server.RateLimiter
	Metrics      *obs.Metrics
	Instance     store.InstanceRow
	Domain       string
	Config       *config.Config
	Registration config.Registration
	Sessions     *auth.Sessions

	// LandingFont is the same-origin path of the JetBrains Mono woff2 the invite landing page
	// names in its @font-face (dillad passes web.FontPath, its embedded copy); "" keeps the
	// system stack (R43).
	LandingFont string

	// ExternalSenderPub is the public half of the instance's current external-sender signing
	// key (protocol/03 § Instance keys), elements 9 and 10 of GET /v1/instance with
	// Instance.ExternalSenderKeyID: a client creating a text or call group puts it in the
	// group's external_senders extension. The composition root derives it from the key history;
	// the history itself is never served.
	ExternalSenderPub []byte

	// SignBotCurrentInteractionContext signs a human-authenticated current-group context
	// proof under the dedicated current-interaction domain.
	SignBotCurrentInteractionContext func(payload []byte) ([]byte, error)

	// SignAccountKind signs an account-kind attestation message (accountkind.go) with the
	// instance's current external-sender key, the key Instance.ExternalSenderKeyID names. The
	// composition root owns the secret.
	SignAccountKind func(message []byte) ([]byte, error)

	// WireVersions is element 0 of GET /v1/instance: the wire versions the gateway's hello offers
	// and is passed from the same composition options as the gateway.
	WireVersions  []uint64
	E2EEVersions  []uint64
	MediaVersions []uint64

	// CloseGateway closes a device's gateway connections inside the same
	// transaction that revokes it. Nil until part 1b's gateway exists; the
	// composition root wires it to Sessions.OnRevoke.
	CloseGateway func(deviceID id.ID)

	// MessageDeleted publishes the replayable gateway wakeup after a signed
	// moderation removal commits its durable marker and ciphertext tombstone.
	MessageDeleted func(groupID id.ID, sequence uint64, at int64)

	// FilesRemoved tells a group's members, after a signed removal of files is committed, how far
	// the group's feed of file removals reaches.
	FilesRemoved func(groupID id.ID, revision uint64)

	// Hasher is the Argon2id password hasher. It is an interface for the same
	// reason GatewayTickets is: the concrete *auth.Hasher is task 9's, and a
	// struct cannot name a type that does not exist yet. Nil until then, and a
	// registration that carries a password is refused rather than stored
	// unhashed.
	Hasher PasswordHasher

	// Tickets mints single-use gateway tickets. Nil here; part 1b task 17
	// supplies the implementation and task 12 registers the route, which
	// answers 501 while this is nil.
	Tickets GatewayTickets

	// Throttle is the login-attempt bucket and the account lockout ledger, and
	// Assertions holds the one-time enrolment assertions the three
	// unauthenticated ceremonies mint and POST /v1/devices/{device_id}/sessions
	// spends. Both are task 9's. Every route in auth.go refuses with
	// E_INTERNAL while either is nil rather than running unmetered.
	Throttle   *auth.Throttle
	Assertions *Assertions

	// StepUps holds the step-up tokens the factor-changing routes spend (protocol/09 § Second
	// factors). Register builds one when it is nil; it is memory only, like Assertions.
	StepUps *StepUps

	// enrolments remembers whether each enrolment in flight began with a valid step-up, for the
	// confirm and finish legs' re-check under the user lock. Register builds it.
	enrolments *enrolments

	// Passkeys runs the four WebAuthn ceremonies. It is nil when `passkey` is
	// not in auth.methods — go-webauthn refuses a config with no RPOrigins, so
	// an instance that never configured a relying party has no Passkeys to
	// hand over — and the four routes answer 501 rather than panicking.
	Passkeys *auth.Passkeys

	// OIDC runs the optional host-login path and holds the pending-login table
	// the start and callback legs share. It is nil unless auth.oidc.enabled,
	// and the two routes answer 501 rather than panicking.
	OIDC *auth.OIDC

	desktopAuth *desktopauth.Broker

	// DeviceLists verifies every published device list in the guest; nil refuses every publish
	// with 500, fail closed.
	DeviceLists DeviceListVerifier

	// AfterDeviceList, when set, runs after an accepted PUT /v1/users/{id}/device-list, once the
	// 204 is flushed, on a context the request's cancellation does not reach. The delivery service
	// proposes an Add only for a device its user's newest signed list names (invariant 4), so a
	// device that published its KeyPackages before the list that names it (protocol/03 § Pairing,
	// steps 2 and 5) is brought into its user's DMs here. The composition root wires it to
	// SyncUserDMs; a failure is the hook's to log. revoked is the devices this publish revoked
	// (nil when none).
	AfterDeviceList func(ctx context.Context, userID id.ID, revoked []id.ID)

	// AfterAccountDeleted, when set, runs after DELETE /v1/accounts/me has committed, on a context the caller's
	// disconnect does not end. Over the socket the answer goes out when the handler returns, so the hook puts slow work
	// on a goroutine of its own. A failure is the hook's to log.
	AfterAccountDeleted func(ctx context.Context, user id.ID, res ops.DeleteAccountResult)

	// Blobs is the content-addressed store the backup routes (protocol/09 § Backups) write the
	// sealed header objects to: the instance's one blob store, shared with Plan 2's attachment
	// routes. Nil refuses PUT and the single-object GET with E_INTERNAL rather than half-writing.
	Blobs *blob.Store

	// UploadMeter is the per-user blob upload meter (blobs.uploads_per_minute and
	// blobs.upload_bytes_per_day) PUT /v1/backups spends, the one the composition root also hands
	// the attachment routes (Blobs.WithUploadMeter). Register builds one from Config when it is nil,
	// so the route is never unmetered.
	UploadMeter *UploadMeter

	// StateMeter is the per-DEVICE daily byte budget PUT /v1/backups/1/0 spends (the state object;
	// branch review BACKUPS-RECOVERY-01 as amended): StateBytesPerDevicePerDay, keyed by the
	// session's device, so a thief exhausting its own budget or the user's upload meter cannot
	// block the owner's device. Register builds it when it is nil. Nothing else spends it.
	StateMeter *UploadMeter

	// SectionMeter is the per-DEVICE daily byte budget the account sections (PUT /v1/backups/4..7,
	// Part C) spend: blobs.section_bytes_per_device_per_day, keyed by the session's device, apart
	// from StateMeter (ruling R11) so a device's sync loop cannot spend the budget its state PUT
	// needs. Register builds it when it is nil.
	SectionMeter *UploadMeter

	// AccountChanged carries op 13 account_changed (Part C) to the user's other devices after a
	// committed PUT of backup kinds 3 to 7. Nil sends nothing: a device then learns of the change
	// from GET /v1/backups/index on its next ready.
	AccountChanged AccountChangedGateway

	// BotIdentity verifies the public credential's native bot tuple in the real
	// WASI runtime. Nil refuses bot enrollment and final credential publication.
	BotIdentity *botidentity.Verifier
	// BotRuntime authenticates operator credentials independently of human device sessions.
	BotRuntime *botruntime.Manager
	// BotRevoked runs after disable/removal commits to close online transport and prompt MLS removals.
	BotRevoked func(context.Context, store.BotInstallationRow, bool)
	// BotEnrolled runs after a new bot identity, membership and role commit, so
	// the composition root can bring its channel groups in line with the new member.
	BotEnrolled func(context.Context, store.BotInstallationRow)
	// BotProfileChanged prompts live community members to refresh the bot's display name.
	BotProfileChanged func(context.Context, id.ID)
	// BotInstallationsChanged runs after a commit that changes what the Bot runtime reads from its installation list
	// (configure, disable, remove, a restart request, the music defaults). The Bot polls nothing (Bot v2 task 14), so
	// the composition root tells the supervised Bot to read its installations again. Nil tells nobody.
	BotInstallationsChanged func()
	// BotMembershipPending repairs missing eligible MLS joins after a Ready
	// transaction has rolled back. It must never run inside Repository.Tx.
	BotMembershipPending func(context.Context, store.BotInstallationRow, []id.ID)
	// BotJoinRoleGranted refreshes derived channel eligibility and live clients
	// after an episode-bound automatic role grant commits or its accepted receipt
	// is replayed. Replay repairs a crash after commit but before refresh.
	BotJoinRoleGranted func(context.Context, id.ID, id.ID)

	// BotCatalogGateway delivers a published Bot command catalog (op 61) to each connected member,
	// filtered for that member (Bot v2 Task 9). Nil pushes nothing; members read the catalog at
	// connect sync.
	BotCatalogGateway BotCatalogGateway
	// BotCatalogPushes runs those fan-outs in the background, bounded. Register builds one when nil.
	BotCatalogPushes *BotCatalogPusher
	// BotHealth is dillad's view of each community Bot's health, from the Bot's reports (Bot v2 Task 17). Register
	// builds one when nil.
	BotHealth *BotHealth
	// BotChannelEvents hears Bot-channel marks and unmarks after they commit (Bot v2 Task 9; Task 12's
	// Bot feed implements it). Nil is NoBotChannelEvents.
	BotChannelEvents BotChannelEvents
	// BotMembership is the delivery service a Bot-channel mark and the Bot page's re-add propose the Bot's devices
	// through (Bot v2 Task 22); nil proposes nothing (the mark still lands).
	BotMembership DS
	// BotChannelsNotify sends op 54 community_changed to the community's members after a Bot-channel mark or unmark (Task
	// 22), so their clients read the Bot channels again (the badge, the greying of commands that need one, the targets of
	// the Bot's features). Nil sends nothing.
	BotChannelsNotify *StructureNotifier
	// ReleasesHooks hears, after the commit, that a community turned its releases channel on or moved it (the
	// releases channel, Task 16; Task 17's release posts implement it). Nil is NoReleasesHooks.
	ReleasesHooks ReleasesHooks
	// ReleasesWake wakes the releases feed poller after a community turns its releases channel on or off, so it
	// starts or stops polling at once (Task 17 wires releasefeed.Poller.Wake). Nil wakes nothing.
	ReleasesWake func()
	// ReleasesPosted hears that the community's Bot confirmed a release post (POST …/release-posts, Task 17), so the
	// Bot feed hands over a running post that waited behind it (BotFeed.ReleasesChanged). Nil tells nobody.
	ReleasesPosted func(community id.ID)
	// BotFeed hears, after the commit, a device-list publish (Bot v2 Task 12): the Bot's event feed
	// pushes the user's list to the Bot of each community they share with one. Nil tells nobody.
	BotFeed BotFeedHooks
	// BotRelay carries sealed commands to the Bot runtime's connection, the Bot's sealed replies to
	// the requesting device and its state hints to their scope (Bot v2 Task 10). Nil relays nothing:
	// a command is 503 E_BOT_OFFLINE, a reply 404.
	BotRelay BotRelayGateway
	// BotRequests is the relay's request_id -> device ledger. Register builds one when nil.
	BotRequests *BotRequestLedger
	// BotWebhooks hands an incoming webhook POST to the Bot's live connection (op 66) and waits for its ack
	// (Bot v2 Task 13). Nil answers every POST 503.
	BotWebhooks BotWebhookGateway
	// WebhookAckTimeout is how long a webhook POST waits for the Bot's ack; 0 is DefaultWebhookAckTimeout.
	WebhookAckTimeout time.Duration
	// WebhookAvatars fetches, re-encodes and caches a webhook sender's avatar_url, and serves the result to
	// members (fix round 1). Nil posts every webhook without an avatar.
	WebhookAvatars *webhookavatar.Service
}

// GatewayTickets is the one-method view api needs of internal/gateway's ticket
// store. The interface is declared here so Deps can carry a nil of it; the
// implementation is part 1b's (interfaces.md §1, §6.1).
//
// Its signature is *gateway.Tickets' own (deviation B35): a ticket stands in
// for the SESSION TOKEN on an upgrade that cannot carry an Authorization
// header, so the store keeps the token it redeems to, and the gateway resolves
// that token through the same auth.Sessions every other route does. The
// 1a-era `Mint(userID, deviceID) (string, int64)` had nothing to redeem to.
type GatewayTickets interface {
	Mint(deviceID id.ID, sessionToken string) (ticket string, expires time.Time, err error)
}

// PasswordHasher is the view api needs of internal/auth's Argon2id hasher. Both
// methods are bounded by a weighted semaphore inside the implementation and
// refuse with E_RATE_LIMITED over it, rather than queueing: Argon2id at the
// configured 19 456 KiB is a memory bomb an unauthenticated route must not be
// able to aim at the instance.
type PasswordHasher interface {
	Hash(ctx context.Context, pw string) (string, error)
	Verify(ctx context.Context, pw, phc string) (ok bool, needsRehash bool, err error)
}

// Body caps. interfaces.md §5.3: 64 KiB on every CBOR route but the two the
// delivery service and Plan 2's readable channels own.
const maxCBORBody = 64 << 10

// Register mounts every route this part of the plan owns. It is one call, so a
// route that exists in the document and not in the binary is a missing line
// here rather than a forgotten wiring in a composition root.
func Register(m *server.Mux, d Deps) {
	if d.desktopAuth == nil {
		d.desktopAuth = desktopauth.New(d.Clock.Now)
	}
	d.registerDesktopAuth(m)
	if d.UploadMeter == nil && d.Config != nil {
		d.UploadMeter = NewUploadMeter(d.Clock, d.Config.Blobs)
	}
	if d.StateMeter == nil {
		d.StateMeter = NewStateMeter(d.Clock, StateBytesPerDevicePerDay)
	}
	if d.SectionMeter == nil {
		budget := config.Default().Blobs.SectionBytesPerDevicePerDay
		if d.Config != nil {
			budget = d.Config.Blobs.SectionBytesPerDevicePerDay
		}
		d.SectionMeter = NewSectionMeter(d.Clock, budget)
	}
	if d.StepUps == nil {
		d.StepUps = NewStepUps(d.Clock, StepUpTTL)
	}
	if d.enrolments == nil {
		d.enrolments = newEnrolments(d.Clock, enrolmentTTL)
	}
	if d.BotChannelEvents == nil {
		d.BotChannelEvents = NoBotChannelEvents{}
	}
	if d.ReleasesHooks == nil {
		d.ReleasesHooks = NoReleasesHooks{}
	}
	if d.BotCatalogPushes == nil {
		d.BotCatalogPushes = NewBotCatalogPusher()
	}
	if d.BotHealth == nil {
		d.BotHealth = NewBotHealth(d.Clock)
	}
	if d.BotRequests == nil {
		d.BotRequests = NewBotRequestLedger(d.Clock)
	}
	// Discovery. The two routes a client reads before it has anything else.
	registerInstance(m, d)
	registerBotInstallations(m, d)
	registerBotCatalog(m, d)
	registerBotChannels(m, d)
	registerReleases(m, d)
	registerReleasePosts(m, d)
	registerBotCommands(m, d)
	registerBotWebhooks(m, d)
	registerModerationRemovals(m, d)

	// Unauthenticated. The invite landing page and the two registration routes
	// are the only /v1 surface a caller reaches without a bearer token, so each
	// is metered here on its own §5.3 bucket, keyed by the client address,
	// rather than on the session-keyed ones every route below uses. The third
	// unauthenticated bucket §5.3 names, `unauth`, is deliberately not applied:
	// no route this task owns is on it, and the next unauthenticated surface —
	// task 12's session challenge — meters itself.
	d.RegisterPublicInvites(m)
	m.Handle("POST /v1/accounts", d.metered(classRegister, d.CreateAccount, refuseCBOR))

	// Auth ceremonies (protocol/09 § Auth ceremonies). The three
	// unauthenticated ones meter themselves on the `login` and `login_failed`
	// buckets inside the handler — they need the client address for the
	// lockout ledger anyway, so metering them here as well would take two
	// tokens per attempt.
	m.Handle("POST /v1/auth/password/login", http.HandlerFunc(d.PasswordLogin))
	m.Handle("POST /v1/auth/totp/verify", http.HandlerFunc(d.VerifyTOTP))
	m.Handle("POST /v1/auth/recovery/verify", http.HandlerFunc(d.VerifyRecovery))
	m.Handle("POST /v1/auth/password/new", http.HandlerFunc(d.NewPassword))
	m.SocketAuthed("POST /v1/auth/password", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.ChangePassword))
	m.Handle("POST /v1/auth/totp/enroll", d.owedOK(d.EnrollTOTP))
	m.Handle("POST /v1/auth/totp/confirm", d.owedOK(d.ConfirmTOTP))

	// Passkeys. The two register legs are enrolled sessions adding a credential
	// to an account that already exists; the two login legs are unauthenticated
	// and meter themselves inside the handler: the begin on its own
	// `passkey_begin` bucket and an instance-wide cap on open ceremonies, the
	// finish on the `login` bucket and the login failure budget, as the password
	// and second-factor ceremonies above do (wave B task 3).
	m.Handle("POST /v1/auth/passkey/register/begin", d.owedOK(d.BeginPasskeyRegistration))
	m.Handle("POST /v1/auth/passkey/register/finish", d.owedOK(d.FinishPasskeyRegistration))
	m.Handle("POST /v1/auth/passkey/login/begin", http.HandlerFunc(d.BeginPasskeyLogin))
	m.Handle("POST /v1/auth/passkey/login/finish", http.HandlerFunc(d.FinishPasskeyLogin))

	// OIDC. Both legs are browser navigations rather than CBOR calls, and both
	// are unauthenticated, so they meter themselves on the `login` bucket
	// inside the handler exactly as the ceremonies above do.
	m.Handle("GET /v1/auth/oidc/start", http.HandlerFunc(d.StartOIDC))
	m.Handle("GET /v1/auth/oidc/callback", http.HandlerFunc(d.CallbackOIDC))

	// Second factors (protocol/09 § Second factors). The list is `E, F`: an owed account reads
	// what it has while it sets one up, and may prove its password for that. Step-up, removal and fresh backup codes are `E`: an owed
	// account holds nothing to step up with or remove.
	m.Handle("GET /v1/auth/factors", d.owedOK(d.Factors))
	m.Handle("POST /v1/auth/stepup/first", d.owedOK(d.StepUpFirstFactor))
	m.SocketAuthed("POST /v1/auth/stepup", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.StepUp))
	m.SocketAuthed("POST /v1/auth/stepup/passkey/begin", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.BeginPasskeyStepUp))
	m.SocketAuthed("POST /v1/auth/stepup/passkey/finish", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.FinishPasskeyStepUp))
	m.SocketAuthed("POST /v1/auth/factors/remove", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.RemoveFactor))
	m.SocketAuthed("POST /v1/auth/recovery/codes", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.RecoveryCodes))

	// Accounts. Every one of these is an enrolled session; GET is also an owed one's (`E, F`).
	m.Handle("GET /v1/accounts/me", d.owedOK(d.GetMe))
	m.SocketAuthed("PATCH /v1/accounts/me/presence", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.PatchPresence))
	m.SocketAuthed("POST /v1/accounts/me/presence/activity", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.PresenceActivity))
	m.SocketAuthed("GET /v1/communities/{community_id}/presence", d.socketChain(auth.ScopeEnrolled, dsClassRead), http.HandlerFunc(d.PresenceSnapshot))
	m.SocketAuthed("PATCH /v1/accounts/me", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.PatchMe))
	m.SocketAuthed("DELETE /v1/accounts/me", d.socketChain(auth.ScopeEnrolled, ""), http.HandlerFunc(d.DeleteMe))

	// Devices. POST /v1/devices is enrolled only. The enrolling browser registers inside
	// establish; while pending it reads and publishes only its own device list. The
	// /v1/devices routes spend the device session's read and write buckets like the device-list and
	// backup routes (branch review REGISTRATION-DEVICES-03: unmetered, a stolen session polled GET
	// for a recovering owner's new row).
	m.SocketAuthed("POST /v1/devices", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.CreateDevice))
	m.SocketAuthed("GET /v1/devices", d.socketChain(auth.ScopeEnrolled, dsClassRead), http.HandlerFunc(d.ListDevices))
	m.SocketAuthed("PATCH /v1/devices/{device_id}", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.PatchDevice))
	m.SocketAuthed("DELETE /v1/devices/{device_id}", d.socketChain(auth.ScopeEnrolled, dsClassWrite), http.HandlerFunc(d.DeleteDevice))
	m.Handle("PUT /v1/users/{user_id}/device-list", d.scoped(dsMeter(d.Limiter, dsClassWrite, d.PutDeviceList), auth.ScopePending))
	m.Handle("GET /v1/users/{user_id}/device-list", d.scoped(dsMeter(d.Limiter, dsClassRead, d.GetDeviceList), auth.ScopePending))

	// Backups (protocol/09 § Backups; C14, F3, Q27). Mounted here and not through SessionRoute,
	// because the two reads admit a pending session (protocol/02 § Device sessions item 4): a device
	// entering the recovery key fetches the sealed objects before it holds a credential.
	m.Handle("PUT /v1/backups/{kind}/{chunk_seq}", d.enrolled(dsMeter(d.Limiter, dsClassWrite, d.PutBackup)))
	m.Handle("GET /v1/backups", d.scoped(dsMeter(d.Limiter, dsClassRead, d.ListBackups), auth.ScopePending))
	m.Handle("GET /v1/backups/{kind}/{chunk_seq}", d.scoped(dsMeter(d.Limiter, dsClassRead, d.GetBackup), auth.ScopePending))
	m.Handle("DELETE /v1/backups/{kind}/{chunk_seq}", d.enrolled(dsMeter(d.Limiter, dsClassWrite, d.DeleteBackup)))
	// Part C: the index of kinds 2 to 7 is a small body, so a socket route; the objects themselves
	// stay on HTTP (large bodies, and the compare-and-swap rides on If-Match headers).
	m.SocketAuthed("GET /v1/backups/index", d.socketChain(auth.ScopePending, dsClassRead), http.HandlerFunc(d.BackupIndex))

	// Sessions. The challenge and establish routes carry NO session middleware:
	// they are how a session is obtained, so requiring one would be circular.
	// The challenge route meters itself on its own two keys inside the handler.
	m.Handle("POST /v1/devices/{device_id}/sessions/challenge", http.HandlerFunc(d.SessionChallenge))
	m.Handle("POST /v1/devices/{device_id}/sessions", http.HandlerFunc(d.SessionEstablish))
	m.Handle("POST /v1/sessions/negotiate", d.enrolled(d.NegotiateSession))
	// The sessions DELETE is on the device write bucket like DELETE /v1/devices/{device_id}, and
	// keeps the same ten-minute grace for another device's unlisted row (fix-wave review NEW-1).
	m.Handle("DELETE /v1/devices/{device_id}/sessions", d.owedOK(dsMeter(d.Limiter, dsClassWrite, d.SessionDelete)))

	// The gateway ticket. The route is mounted here and answers 501 until part
	// 1b task 17 fills Deps.Tickets, so the document and the binary agree on
	// which paths exist.
	m.Handle("POST /v1/gateway/ticket", d.enrolled(d.GatewayTicket))
}

// The two §5.3 buckets this task's routes are on. The names are config's own
// spelling (internal/config/validate.go's rateBuckets), so the knob an operator
// writes in dilla.toml and the class a route is metered on are one string.
const (
	classRegister = "register"
	classInvite   = "invite"
)

// metered wraps an unauthenticated handler in the named token bucket, keyed by
// the client address (IPv6 by /64 — server.RateKey). refuse writes the refusal
// in the shape that route answers in: CBOR for a /v1 route, and content
// negotiation for the landing page, which a browser renders.
func (d Deps) metered(class string, h http.HandlerFunc, refuse func(http.ResponseWriter, *http.Request, error)) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if err := d.meter(class, r); err != nil {
			refuse(w, r, err)
			return
		}
		h(w, r)
	})
}

// meter takes one token from class's bucket for this caller and returns the
// refusal when there is none. The refusal carries the bucket's own deficit as
// retry_after_ms; server.WriteError turns that into the Retry-After header.
//
// It fails CLOSED. A nil Limiter or a nil Config is a composition-root bug, and
// the outcome of treating it as "no limit configured" is precisely what these
// buckets exist to prevent: an unmetered registration route. Every handler
// below this line is behind a session; these three are not.
func (d Deps) meter(class string, r *http.Request) error {
	if d.Limiter == nil || d.Config == nil {
		return server.Errorf(server.CodeInternal, "the %s rate bucket is not wired", class)
	}
	c, err := rateClass(d.Config.Limits.Rate, class)
	if err != nil {
		return err
	}
	key := server.RateKey(server.RealIP(r, d.Config.Server.TrustedProxyCIDRs))
	if ok, wait := d.Limiter.Allow(c, key); !ok {
		return server.RateLimitedAfter(wait)
	}
	return nil
}

// rateClass reads one (per_second, burst) pair out of the configured limits.
func rateClass(r config.Rate, name string) (server.Class, error) {
	switch name {
	case classRegister:
		return server.Class{Name: classRegister, PerSecond: r.RegisterPerSecond, Burst: r.RegisterBurst}, nil
	case classInvite:
		return server.Class{Name: classInvite, PerSecond: r.InvitePerSecond, Burst: r.InviteBurst}, nil
	}
	return server.Class{}, server.Errorf(server.CodeInternal, "no rate bucket named %q", name)
}

// refuseCBOR is the refusal writer of every route whose body is CBOR.
func refuseCBOR(w http.ResponseWriter, _ *http.Request, err error) { server.WriteError(w, err) }

func (d Deps) enrolled(h http.HandlerFunc) http.Handler {
	return d.scoped(h, auth.ScopeEnrolled)
}

func (d Deps) scoped(h http.HandlerFunc, want auth.Scope) http.Handler {
	return d.Sessions.Middleware(h, want)
}

// socketChain is the middleware of a route that moved to the gateway socket (server.Mux.SocketAuthed): the chain its
// HTTP form built inline, the session middleware for want and then, when class is not empty, one token from the
// device session's bucket of that delivery-service class (dsMeter).
func (d Deps) socketChain(want auth.Scope, class string) func(http.Handler) http.Handler {
	return socketSessionChain(d.Sessions, d.Limiter, want, class)
}

// socketMeter is socketChain for an enrolled session, for the delivery-service groups that hold the session store
// and the limiter themselves (Groups, Messages, the bot message routes).
func socketMeter(sessions *auth.Sessions, l *server.RateLimiter, class string) func(http.Handler) http.Handler {
	return socketSessionChain(sessions, l, auth.ScopeEnrolled, class)
}

func socketSessionChain(sessions *auth.Sessions, l *server.RateLimiter, want auth.Scope, class string) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		if class != "" {
			next = dsMeter(l, class, next.ServeHTTP)
		}
		return sessions.Middleware(next, want)
	}
}

// owedOK mounts one of protocol/09's `E, F` routes: an enrolled session, also one whose account
// owes a second factor (web3.6 S1). Every other enrolled route refuses such a session with
// E_FACTOR_REQUIRED; the list stays short, because it is what an owed account can do.
func (d Deps) owedOK(h http.HandlerFunc) http.Handler {
	return d.Sessions.MiddlewareOwedOK(h, auth.ScopeEnrolled)
}

// session is the resolved session of an authenticated route. A handler that
// reaches this and finds nothing was registered without the middleware, which
// is a programming error and not a client's fault.
func session(r *http.Request) (auth.Session, bool) {
	return auth.FromContext(r.Context())
}

// logf records a server-side cause that never reaches the client. Every refusal
// a client sees is a server.Error with a code from the one table; the detail
// behind an E_INTERNAL stays here.
func (d Deps) logf(r *http.Request, msg string, args ...any) {
	if d.Log == nil {
		return
	}
	d.Log.ErrorContext(r.Context(), msg, args...)
}

// notImplemented is the refusal for a route whose backing store method this
// part of the plan does not yet have. It is 501 with E_INTERNAL, whose detail
// WriteError blanks, so a client learns "not this instance, not yet" and
// nothing about the instance's internals.
func notImplemented(detail string) *server.Error {
	return server.WithStatus(http.StatusNotImplemented, server.Errorf(server.CodeInternal, "%s", detail))
}
