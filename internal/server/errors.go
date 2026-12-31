// Package server is dillad's HTTP plumbing: the stdlib mux, the CBOR codec, the
// E_* error body, the token buckets and the real-client-address rule. It knows
// nothing about accounts, groups or messages.
package server

import (
	"errors"
	"fmt"
	"log/slog"
	"math"
	"net/http"
	"strconv"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
)

// Code is a stable E_* string. It is the only thing a client switches on.
type Code string

const (
	CodeInvalidRequest Code = "E_INVALID_REQUEST"
	// CodeRemovalProofExpired is returned only when a moderation-removal proof
	// is outside its acceptance window and no receipt exists for its request ID.
	CodeRemovalProofExpired Code = "E_REMOVAL_PROOF_EXPIRED"
	CodeBindingInvalid      Code = "E_BINDING_INVALID"
	CodeUnauthenticated     Code = "E_UNAUTHENTICATED"
	CodeForbidden           Code = "E_FORBIDDEN"
	CodeLeafNotCurrent      Code = "E_LEAF_NOT_CURRENT"
	CodeModeReadable        Code = "E_MODE_READABLE"
	CodeNotUploader         Code = "E_NOT_UPLOADER"
	CodeNotFound            Code = "E_NOT_FOUND"
	// CodeKeyPackagesExhausted is a 404 for a live, listed device whose KeyPackage directory is
	// empty: unlike E_NOT_FOUND the device exists, and a caller waits for its refill.
	CodeKeyPackagesExhausted Code = "E_KEYPACKAGES_EXHAUSTED"
	CodeGroupExists          Code = "E_GROUP_EXISTS"
	CodeCommitConflict       Code = "E_COMMIT_CONFLICT"
	// The call routes' two capacity refusals (dilla-media task 10): the advisory participant count
	// at token time and the publisher lease. Both are 409: "full" is the call's state, not an
	// authorization failure or a server overload.
	CodeCallFull        Code = "E_CALL_FULL"
	CodeCallSharersFull Code = "E_CALL_SHARERS_FULL"
	// CodeCallNotAlone is the conditional end's refusal (DELETE /v1/calls/{call_id}?if_alone=1): the
	// caller's device is not the call group's only current leaf, so the call goes on and the caller
	// just leaves. 409: it is the call's state, as "full" is.
	CodeCallNotAlone Code = "E_CALL_NOT_ALONE"
	// CodeGroupClosed refuses a commit to a closed group (a call group whose call ended, a deleted
	// channel's group, one a restore replaced): no commit of it lands. A call joiner whose external
	// commit came after the end reads the channel's call again and registers a fresh group. 409: it
	// is the group's state.
	CodeGroupClosed Code = "E_GROUP_CLOSED"
	// CodeRemovePending is a member's own Remove of a leaf the instance is already removing
	// (protocol/02 invariant 6): the member is being removed, withdraws its proposal and does not
	// retry.
	CodeRemovePending     Code = "E_REMOVE_PENDING"
	CodePruned            Code = "E_PRUNED"
	CodeInviteInvalid     Code = "E_INVITE_INVALID"
	CodeTooLarge          Code = "E_TOO_LARGE"
	CodeCommitInvalid     Code = "E_COMMIT_INVALID"
	CodeCommitmentInvalid Code = "E_COMMITMENT_INVALID"
	CodeCommitRequired    Code = "E_COMMIT_REQUIRED"
	CodeRateLimited       Code = "E_RATE_LIMITED"
	CodeStorageFull       Code = "E_STORAGE_FULL"
	// CodeUnavailable is 503 with retry_after_ms: the instance could not take a resource it needs
	// within its bound (a call whose SFU work is stuck); retry after the delay.
	CodeUnavailable Code = "E_UNAVAILABLE"
	CodeVersion     Code = "E_VERSION"
	CodeInternal    Code = "E_INTERNAL"
	// CodeUpgradeRequired is 426: the client speaks only wire versions older than every one the
	// instance supports (wire 10 since custom server emoji and token reactions, no older clients). The client stops and asks its user to update.
	CodeUpgradeRequired Code = "E_UPGRADE_REQUIRED"
	// CodeBusy is 429: the instance or the managed Bot is at capacity for this kind of work; retry later.
	CodeBusy Code = "E_BUSY"
	// CodeBotOffline is 503: a sealed Bot command found no live Bot runtime connection to relay to
	// (Bot v2 task 10). The client shows the Bot as offline and offers Retry.
	CodeBotOffline Code = "E_BOT_OFFLINE"
	// CodeBotDuplicate is 409: another device sent a sealed Bot command with this request_id in the
	// last five minutes (Bot v2 task 10). The client mints a new request_id.
	CodeBotDuplicate Code = "E_BOT_DUPLICATE"
	// CodeBotKeyStale is 410: a sealed Bot command names a command key that is neither the community's published key nor,
	// for the 24 h after a rotation, the one before it (Bot v2 Task 21b). Nothing is relayed; the client reads the
	// catalog once and resends the same request_id sealed to the published key.
	CodeBotKeyStale Code = "E_BOT_KEY_STALE"
	// CodeNotBotChannel is 409: a webhook's target channel is not a Bot channel of its community (Bot v2 task 13),
	// at create time or, after an unmark, on every POST. Mark the channel again or pick a Bot channel.
	CodeNotBotChannel Code = "E_NOT_BOT_CHANNEL"
	// CodeBotNotMovable is 409: a moderator's move (POST …/voice/{user_id}/move) names the managed Bot, whose
	// runtime does not follow a move. Nothing is cut; disconnect or mute the Bot instead.
	CodeBotNotMovable Code = "E_BOT_NOT_MOVABLE"
	// CodeReleasesUnavailable is 409: PUT /v1/communities/{community}/releases turning the releases channel on
	// while it is unavailable (the releases channel): the instance runs no Bot, its releases feed is off, or the
	// community's Bot is not installed and ready. GET …/releases names which.
	CodeReleasesUnavailable Code = "E_RELEASES_UNAVAILABLE"
	// CodeAssetLimit is 409 (wire 8, protocol/09 § Server assets): a community asset reference PUT at
	// its kind's count cap, 48 live sound references in the community, counted under the community
	// lock. The client says the server already has 48 sounds.
	CodeAssetLimit Code = "E_ASSET_LIMIT"
	// CodeBackupConflict is 409 with one extra element, the stored version (Part C): a
	// compare-and-swap PUT of backup kinds 3 to 7 whose If-Match or If-None-Match does not hold. The
	// client fetches that version, merges, reseals and sends it again.
	CodeBackupConflict Code = "E_BACKUP_CONFLICT"
	// CodeConflict is 409 (Part C wave 4, protocol/09 § History): the object is in a state the
	// request cannot move it from, a history request another device holds a live claim on or that is
	// done or expired. Read it again; nothing changed.
	CodeConflict Code = "E_CONFLICT"
	// CodeReportChanged is 409 (protocol/09 § Reports): the report has another status than the one the admin decided
	// on. Nothing changed; read the list again.
	CodeReportChanged Code = "E_REPORT_CHANGED"
	// CodeProvisionalOutsidePairing is protocol/02 § Device sessions item 4:
	// a provisional session reaching anything but its one pairing group.
	CodeProvisionalOutsidePairing Code = "E_PROVISIONAL_OUTSIDE_PAIRING"
	// The next four have no call site in Plan 1: Plan 2's readable-channel
	// handlers raise them. They are declared HERE because this file and
	// protocol/02 § Errors are diffed against each other in both directions by
	// scripts/check-protocol-docs.mjs, so the vocabulary has exactly one owner.
	//
	// The three envelope codes mirror the Rust envelope module's own codes and
	// the protocol/vectors reject corpus one-for-one: a server-readable
	// channel's instance IS a receiver in protocol/04's sense, so it refuses
	// exactly what a client refuses and a client switches on one vocabulary.
	CodeEnvelopeShape Code = "E_ENVELOPE_SHAPE"
	CodeEnvelopeType  Code = "E_ENVELOPE_TYPE"
	CodeEnvelopeLimit Code = "E_ENVELOPE_LIMIT"
	// CodeChannelMode is 403, not 400: the body is well formed and the session
	// is authenticated; the operation is simply not allowed for the channel's
	// mode. It is NOT CodeModeReadable, which says the opposite thing ("text
	// groups are not allowed for this channel, because the channel is
	// server-readable") and which the delivery service uses with that meaning.
	CodeChannelMode Code = "E_CHANNEL_MODE"
	// The second-factor codes (dilla web3.6). Each is 403 and distinct, so a client tells the
	// cases apart by code and never by detail. CodeFactorRequired: the session's account owes a
	// second factor and the route is not on protocol/09's `F`/`P` allow-list. CodeTargetNoFactor:
	// require_mod_2fa refuses a grant to a user who holds no second factor. CodeStepUp: a factor
	// change without a valid step-up token. CodeStepUpFactor: such a change was to be confirmed with the
	// password, which is never enough for it, right or wrong.
	CodeFactorRequired Code = "E_FACTOR_REQUIRED"
	CodeTargetNoFactor Code = "E_TARGET_NO_FACTOR"
	CodeStepUp         Code = "E_STEP_UP"
	CodeStepUpFactor   Code = "E_STEP_UP_FACTOR"
	// CodeFactorTooNew is 403: both proofs for deleting the account are right, but the second factor was added too
	// short a time ago to count for that.
	CodeFactorTooNew Code = "E_FACTOR_TOO_NEW"
	// CodeNewPassword is 409: the password was right, and it is one that the host made: a new one is chosen first. Not 403:
	// the desktop up to alpha.51 takes every 403 of the session route for an account with too many devices.
	CodeNewPassword Code = "E_NEW_PASSWORD"
	// CodeAccountDeleted is 401: the account of the device that asks for a session was deleted. Only a device that proved
	// its key hears it, and not one that was removed before the deletion; everybody else gets CodeUnauthenticated.
	CodeAccountDeleted Code = "E_ACCOUNT_DELETED"
	// CodePasskeyUnknown is 401: a passkey login whose credential this instance does not hold
	// (web3.6). Distinct from E_UNAUTHENTICATED so the client can say "this passkey is not
	// registered here" without reading a detail.
	CodePasskeyUnknown Code = "E_PASSKEY_UNKNOWN"
	// CodePasskeyOtherAccount is 403: a passkey login on the code step, bound to a first-factor (password or OIDC)
	// login's assertion, whose passkey belongs to another account than that assertion's (wave B task 3, Jonas). No
	// assertion is issued.
	CodePasskeyOtherAccount Code = "E_PASSKEY_OTHER_ACCOUNT"
	// CodeUnsupportedMedia is not in the table: a wrong Content-Type is answered
	// with 415 and E_INVALID_REQUEST, because the table's rule is "malformed
	// request" and a client that sent JSON has exactly that problem.
	//
	// Every constant above IS in the table. scripts/check-protocol-docs.mjs's
	// checkErrorVocabulary diffs this block against protocol/02 in both
	// directions, so adding one here without adding its row there fails CI.
)

// Error is a refusal: an HTTP status plus the CBOR array of protocol/02.
type Error struct {
	Code         Code
	Detail       string
	RetryAfterMS *uint64
	Extra        []any // appended after retry_after_ms; only seven codes have any
	status       int   // set only where the status is not the code's default
}

func (e *Error) Error() string { return string(e.Code) + ": " + e.Detail }

// Status is the row's HTTP status.
func (e *Error) Status() int {
	if e.status != 0 {
		return e.status
	}
	switch e.Code {
	case CodeInvalidRequest, CodeRemovalProofExpired, CodeBindingInvalid, CodeVersion,
		CodeEnvelopeShape, CodeEnvelopeType, CodeEnvelopeLimit:
		return http.StatusBadRequest
	case CodeUnauthenticated, CodePasskeyUnknown, CodeAccountDeleted:
		return http.StatusUnauthorized
	case CodeForbidden, CodeLeafNotCurrent, CodeModeReadable, CodeNotUploader,
		CodeProvisionalOutsidePairing, CodeChannelMode,
		CodeFactorRequired, CodeTargetNoFactor, CodeStepUp, CodeStepUpFactor, CodeFactorTooNew, CodePasskeyOtherAccount:
		return http.StatusForbidden
	case CodeNotFound, CodeKeyPackagesExhausted:
		return http.StatusNotFound
	case CodeGroupExists, CodeCommitConflict, CodeRemovePending, CodeCallFull, CodeCallSharersFull, CodeCallNotAlone, CodeGroupClosed, CodeBotDuplicate, CodeNotBotChannel, CodeBotNotMovable, CodeReleasesUnavailable,
		CodeBackupConflict, CodeConflict, CodeReportChanged, CodeAssetLimit, CodeNewPassword:
		return http.StatusConflict
	case CodePruned, CodeInviteInvalid, CodeBotKeyStale:
		return http.StatusGone
	case CodeTooLarge:
		return http.StatusRequestEntityTooLarge
	case CodeCommitInvalid, CodeCommitmentInvalid:
		return http.StatusUnprocessableEntity
	case CodeCommitRequired:
		return http.StatusTooEarly
	case CodeUpgradeRequired:
		return http.StatusUpgradeRequired
	case CodeRateLimited, CodeBusy:
		return http.StatusTooManyRequests
	case CodeStorageFull:
		return http.StatusInsufficientStorage
	case CodeUnavailable, CodeBotOffline:
		return http.StatusServiceUnavailable
	case CodeInternal:
		return http.StatusInternalServerError
	default:
		return http.StatusInternalServerError
	}
}

// Errorf builds a plain three-element refusal. The status comes from the code,
// never from the caller: two call sites that disagree about which status
// E_FORBIDDEN carries is exactly the drift the one table exists to prevent.
func Errorf(code Code, format string, args ...any) *Error {
	return &Error{Code: code, Detail: fmt.Sprintf(format, args...)}
}

// WithStatus overrides a code's default status. It is the ONE way to do so, and
// it exists for the handful of cases where the same code means two things at two
// statuses — a duplicate username is E_INVALID_REQUEST at 409, not at 400.
func WithStatus(status int, e *Error) *Error {
	e.status = status
	return e
}

// The seven refusals that carry extra elements, and the one that carries a delay.

// BackupConflict is a compare-and-swap PUT of backup kinds 3 to 7 refused: current is the version
// the instance holds, 0 when it holds none.
func BackupConflict(current uint64) *Error {
	return &Error{Code: CodeBackupConflict, Detail: "the stored version is another", Extra: []any{current}}
}

// ArchiveFull is a backup PUT of the archive (kinds 2 and 3) refused at
// backups.archive_quota_bytes_per_user: used is what the user's archive stores, the refused object
// not counted, and quota the bound. Every other E_STORAGE_FULL carries no extra element.
func ArchiveFull(used, quota uint64) *Error {
	return &Error{Code: CodeStorageFull, Detail: "your archive quota is exhausted", Extra: []any{used, quota}}
}

// FactorTooNew refuses a deletion that rests on a factor added too short a time ago: from is when it counts, in unix
// seconds.
func FactorTooNew(from int64) *Error {
	return &Error{Code: CodeFactorTooNew, Detail: "this second factor is too new to confirm a deletion",
		Extra: []any{uint64(from)}} //nolint:gosec // G115: a unix time after 1970
}

func CommitConflict(winning []byte, proposals [][]byte) *Error {
	return &Error{Code: CodeCommitConflict, Detail: "another commit won this epoch",
		Extra: []any{winning, proposals}}
}

func CommitRequired(proposals [][]byte, retryAfterMS uint64) *Error {
	ms := retryAfterMS
	return &Error{Code: CodeCommitRequired, Detail: "outstanding proposals must be committed first",
		RetryAfterMS: &ms, Extra: []any{proposals}}
}

func CommitInvalid(rule string) *Error {
	return &Error{Code: CodeCommitInvalid, Detail: "commit refused by rule " + rule, Extra: []any{rule}}
}

func Version(wire, e2ee, media []uint64) *Error {
	return &Error{Code: CodeVersion, Detail: "no common version", Extra: []any{wire, e2ee, media}}
}

func RateLimited(retryAfterMS uint64) *Error {
	ms := retryAfterMS
	return &Error{Code: CodeRateLimited, Detail: "rate limited", RetryAfterMS: &ms}
}

// Unavailable is 503 E_UNAVAILABLE with a retry delay.
func Unavailable(retryAfterMS uint64, detail string) *Error {
	ms := retryAfterMS
	return &Error{Code: CodeUnavailable, Detail: detail, RetryAfterMS: &ms}
}

// RateLimitedAfter is RateLimited for a wait the caller holds as a duration. A non-positive wait
// is reported as zero milliseconds instead of wrapping to a huge uint64.
func RateLimitedAfter(wait time.Duration) *Error {
	if wait <= 0 {
		return RateLimited(0)
	}
	return RateLimited(uint64(wait / time.Millisecond))
}

// unsupportedMedia is 415 with E_INVALID_REQUEST.
func unsupportedMedia(got string) *Error {
	return &Error{Code: CodeInvalidRequest,
		Detail: "Content-Type must be application/cbor, got " + got,
		status: http.StatusUnsupportedMediaType}
}

// WriteError serialises err as the CBOR error array. An error that is not a
// *Error is 500 with an empty detail: an internal message may name a path, a
// query or a row, and none of that belongs in a client's hands.
func WriteError(w http.ResponseWriter, err error) {
	var e *Error
	if !errors.As(err, &e) {
		e = &Error{Code: CodeInternal, Detail: ""}
	}
	// protocol/02 § Errors: E_INTERNAL is "an unexpected server fault; the
	// detail is always empty". Enforced here rather than at every call site,
	// because server.Errorf(CodeInternal, "sql: %v", err) is the natural
	// spelling and would otherwise put a path, a query or a row on the wire.
	// The caller's *Error is left intact so the server can still log the cause.
	detail := e.Detail
	if e.Code == CodeInternal {
		detail = ""
	}
	body := []any{string(e.Code), detail, nil}
	if e.RetryAfterMS != nil {
		body[2] = *e.RetryAfterMS
	}
	body = append(body, e.Extra...)
	encoded, encErr := cborx.Marshal(body)
	if encErr != nil {
		http.Error(w, "", http.StatusInternalServerError)
		return
	}
	if e.RetryAfterMS != nil && e.Code == CodeRateLimited {
		seconds := int64(math.Ceil(float64(*e.RetryAfterMS) / 1000))
		w.Header().Set("Retry-After", strconv.FormatInt(seconds, 10))
	}
	w.Header().Set("Content-Type", "application/cbor")
	w.WriteHeader(e.Status())
	if _, werr := w.Write(encoded); werr != nil {
		slog.Default().Debug("server: write error body", "err", werr)
	}
}
