package api

import (
	"context"
	"errors"
	"log/slog"
	"mime"
	"net/http"
	"strconv"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// assetKind is one asset kind's caps and the permission that adds and removes it (protocol/09 § Server
// assets): a later kind adds a row here, not a route.
type assetKind struct {
	// MaxBytes is the most ciphertext one reference's blob may hold.
	MaxBytes int64
	// MaxCount is the most live references, pending or confirmed, one community may hold of the kind.
	MaxCount int
	// Manage is the bit that adds a reference and removes anyone's.
	Manage Bits
	// Audit is the audit action of an accepted delete.
	Audit string
	// ManageRemovesOnly: only a Manage holder removes a reference, its uploader included (kind 3). Otherwise
	// an uploader removes their own.
	ManageRemovesOnly bool
	// EditAudit is the audit action of an accepted edit (assetedits.go); empty for a kind that has no edits.
	EditAudit string
}

// mayChange is the one rule for changing or removing ref: its uploader, unless the kind leaves that to
// managers, or a holder of the kind's bit. A kind this binary does not know leaves only the uploader.
func mayChange(ref store.CommunityBlobRef, uid id.ID, bits Bits) bool {
	k, known := assetKinds[ref.Kind]
	return ref.UploaderUser == uid && !k.ManageRemovesOnly || known && bits.Has(k.Manage)
}

// assetKinds is every asset kind the community routes serve; any other kind, kind 2 (a user's profile
// picture, userAvatarKind) included, is 400 E_INVALID_REQUEST.
var assetKinds = map[uint8]assetKind{
	0: {MaxBytes: 2_097_152, MaxCount: 48, Manage: PermManageSounds, Audit: "sound.delete", EditAudit: "sound.edit"},
	1: {MaxBytes: 3_145_728, MaxCount: 2, Manage: PermManageCommunity, Audit: "community.icon"},
	// Wire 10: a custom emoji, 256 KiB a blob, 250 a community (64 MB in all).
	3: {MaxBytes: 262_144, MaxCount: 250, Manage: PermManageCommunity, Audit: "community.emoji", ManageRemovesOnly: true},
}

// errAssetLimit aborts the reference transaction when the scope holds its count cap.
var errAssetLimit = errors.New("api: the scope holds its asset kind's count cap")

// refRoutes is what the community asset routes and the user avatar routes share: one blob store, the
// [blobs] configuration, the upload meter the channel blob routes spend too, and the op 54 notifier. They
// log no community, blob, device or user id at any level: a failure writes msg with the route and a code
// only.
type refRoutes struct {
	repo   store.Repository
	store  *blob.Store
	cfg    config.Blobs
	clk    clock.Clock
	log    *slog.Logger
	meter  *UploadMeter
	notify *StructureNotifier
	msg    string
}

func newRefRoutes(repo store.Repository, bs *blob.Store, cfg config.Blobs, clk clock.Clock, log *slog.Logger, msg string) refRoutes {
	return refRoutes{repo: repo, store: bs, cfg: cfg, clk: clk, log: log, meter: NewUploadMeter(clk, cfg), msg: msg}
}

// Assets serves the community asset reference routes of protocol/09 § Server assets: a community's
// content-addressed blobs of one asset kind (0 sound, 1 server icon, 3 custom emoji), over the same blob store, quota and
// upload meter as the channel blob routes. The routes stay on HTTP, like the channel blob routes.
type Assets struct {
	refRoutes
	edits editMeter
}

// NewAssets wires the routes over one blob store and the [blobs] configuration.
func NewAssets(repo store.Repository, bs *blob.Store, cfg config.Blobs, clk clock.Clock, log *slog.Logger) *Assets {
	return &Assets{
		refRoutes: newRefRoutes(repo, bs, cfg, clk, log, "community asset route failed"),
		edits:     editMeter{buckets: newSoundBuckets(assetEditBurst, assetEditWindowMs)},
	}
}

// WithUploadMeter makes the routes spend m, the per-user budget the channel blob routes spend too.
func (a *Assets) WithUploadMeter(m *UploadMeter) *Assets {
	if m != nil {
		a.meter = m
	}
	return a
}

// WithNotifier sends op 54 community_changed after an accepted confirm or delete, so members reconcile.
func (a *Assets) WithNotifier(n *StructureNotifier) *Assets {
	a.notify = n
	return a
}

func (a *Assets) Register(mux *server.Mux) {
	mux.HandleFunc("PUT /v1/communities/{id}/assets/{blob_id}", a.put)
	// ServeMux routes HEAD to the GET handler; http.ServeContent writes no body for a HEAD.
	mux.HandleFunc("GET /v1/communities/{id}/assets/{blob_id}", a.get)
	mux.HandleFunc("DELETE /v1/communities/{id}/assets/{blob_id}", a.delete)
	mux.HandleFunc("POST /v1/communities/{id}/assets/{blob_id}/confirm", a.confirm)
	// The reference list is a socket route, as every list the app reads with its socket up; the bodies, their confirm
	// and their delete stay on HTTP above, as the channel blob routes do.
	mux.Socket("GET /v1/communities/{id}/assets", http.HandlerFunc(a.list))
	mux.HandleFunc("PUT /v1/communities/{id}/assets/{blob_id}/edit", a.edit)
	mux.Socket("GET /v1/communities/{id}/asset-edits", http.HandlerFunc(a.listEdits))
}

// fail answers err, logging an unexpected one by the route and a code only: never an id or the error
// text, which may carry one.
func (a *refRoutes) fail(w http.ResponseWriter, r *http.Request, route string, err error) {
	var se *server.Error
	if !errors.As(err, &se) {
		a.log.ErrorContext(r.Context(), a.msg, "route", route, "err_code", "internal")
	}
	server.WriteError(w, err)
}

// assetMemberBits is the community-wide permissions of uid in cid, read through repo (a transaction's
// or the pool's). A non-member, an unknown or deleted community and a managed Bot account are all the
// same 404: the Bot is never in an assets group and reads nothing here.
func assetMemberBits(ctx context.Context, repo store.Repository, cid, uid id.ID) (Bits, error) {
	if _, err := repo.GetCommunity(ctx, cid); err != nil {
		return 0, notFound(err)
	}
	if _, err := repo.GetMember(ctx, cid, uid); err != nil {
		return 0, notFound(err)
	}
	user, err := repo.GetUser(ctx, uid)
	if err != nil {
		return 0, notFound(err)
	}
	if user.Kind == 1 {
		return 0, server.Errorf(server.CodeNotFound, "no such object")
	}
	snap, err := LoadSnapshot(ctx, repo, cid, uid, nil)
	if err != nil {
		return 0, notFound(err)
	}
	return snap.Resolve(uid), nil
}

// target parses {id} and {blob_id} before the database or the filesystem is touched, and gates the
// caller as a member (assetMemberBits).
func (a *Assets) target(r *http.Request) (auth.Session, id.ID, [32]byte, Bits, error) {
	var blobID [32]byte
	s, err := enrolledSession(r)
	if err != nil {
		return s, id.ID{}, blobID, 0, err
	}
	cid, err := server.PathID(r, "id")
	if err != nil {
		return s, cid, blobID, 0, err
	}
	raw, err := server.PathDigest(r, "blob_id")
	if err != nil {
		return s, cid, blobID, 0, err
	}
	copy(blobID[:], raw)
	bits, err := assetMemberBits(r.Context(), a.repo, cid, s.UserID)
	return s, cid, blobID, bits, err
}

// queryKind reads ?kind= and answers its caps; a missing, malformed or unknown kind is 400.
func queryKind(r *http.Request) (uint8, assetKind, error) {
	v, err := strconv.ParseUint(r.URL.Query().Get("kind"), 10, 8)
	if err != nil {
		return 0, assetKind{}, server.Errorf(server.CodeInvalidRequest, "kind must be an asset kind")
	}
	k, ok := assetKinds[uint8(v)]
	if !ok {
		return 0, assetKind{}, server.Errorf(server.CodeInvalidRequest, "unknown asset kind")
	}
	return uint8(v), k, nil
}

// addGate is PUT's authority, checked before the body is read and again under the community lock: a
// member holding the kind's bit and not under a timeout.
func addGate(ctx context.Context, repo store.Repository, cid, uid id.ID, k assetKind, now int64) error {
	bits, err := assetMemberBits(ctx, repo, cid, uid)
	if err != nil {
		return err
	}
	if !bits.Has(k.Manage) {
		return server.Errorf(server.CodeForbidden, "missing permission")
	}
	return requireNotTimedOut(ctx, repo, cid, uid, now)
}

// put is PUT /v1/communities/{id}/assets/{blob_id}?kind=: raw ciphertext in, `201 [blob_id, size]` when
// the bytes were new or `200 [blob_id, size]` when they were already stored. The community gains a
// pending reference unless it already held the caller's; another user's reference is 409
// E_NOT_UPLOADER. The kind's caps are putRef's, the count checked in one transaction under the
// community lock.
func (a *Assets) put(w http.ResponseWriter, r *http.Request) {
	a.uploadDeadline(w)
	const route = "put"
	s, cid, blobID, _, err := a.target(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	kind, k, err := queryKind(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if err := addGate(ctx, a.repo, cid, s.UserID, k, a.clk.Now().Unix()); err != nil {
		a.fail(w, r, route, err)
		return
	}
	if err := requireCommunityWire(ctx, a.repo, s.WireVersion, &cid); err != nil {
		a.fail(w, r, route, err)
		return
	}
	a.putRef(w, r, route, s, blobID, refScope{
		kind:  k,
		limit: errAssetLimitAnswer(k),
		held: func(ctx context.Context, repo store.Repository) (bool, error) {
			ref, err := repo.GetCommunityBlobRef(ctx, cid, blobID)
			switch {
			case errors.Is(err, store.ErrNotFound):
				return false, nil
			case err != nil:
				return false, err
			case ref.UploaderUser != s.UserID:
				return false, errOthersReference
			}
			return true, nil
		},
		count: func(ctx context.Context, repo store.Repository) (int, error) {
			return repo.CountCommunityBlobRefs(ctx, cid, kind)
		},
		lock: func(ctx context.Context, tx store.Repository, now int64) error {
			if err := tx.LockCommunity(ctx, cid); err != nil {
				return notFound(err)
			}
			return addGate(ctx, tx, cid, s.UserID, k, now)
		},
		insert: func(ctx context.Context, tx store.Repository, n, now int64) error {
			_, err := tx.PutCommunityBlobRef(ctx, store.CommunityBlobRef{
				BlobID: blobID, CommunityID: cid, UploaderUser: s.UserID, UploaderDevice: s.DeviceID,
				Kind: kind, Size: n, CreatedAt: now,
			})
			return err
		},
	})
}

// uploadDeadline sets the read deadline first, as Blobs.put explains.
func (a *refRoutes) uploadDeadline(w http.ResponseWriter) {
	if d := a.cfg.UploadTimeout.Value(); d > 0 {
		if err := http.NewResponseController(w).SetReadDeadline(time.Now().Add(d)); err != nil {
			a.log.Warn(a.msg, "route", "put", "err_code", "deadline")
		}
	}
}

// refScope is one reference upload's scope, the part putRef leaves to its route: a community's references
// of one kind, or a user's profile pictures.
type refScope struct {
	// kind is the scope's caps: MaxBytes bounds the body and MaxCount bounds count.
	kind assetKind
	// limit is the answer at the count cap.
	limit error
	// held reports whether the caller already holds the reference, which takes no new place; another
	// user's reference is errOthersReference.
	held func(ctx context.Context, repo store.Repository) (bool, error)
	// count is the scope's live references, pending and confirmed.
	count func(ctx context.Context, repo store.Repository) (int, error)
	// lock takes the scope's lock in tx, before the blob's, and checks the caller's authority again under it.
	lock func(ctx context.Context, tx store.Repository, now int64) error
	// insert writes the caller's pending reference to n bytes.
	insert func(ctx context.Context, tx store.Repository, n, now int64) error
}

// putRef stores the request body under blobID and gives the scope the caller's pending reference to it,
// answering `201 [blob_id, size]` when the bytes were new or `200` when they were already stored. The
// scope's byte cap is checked on Content-Length before the body is read and on the bytes read (413), and
// its count cap (409) before the body and again with the insert, in one transaction under the scope's
// lock; the bytes count against the caller's quota and spend the upload meter, as an attachment's do.
func (a *refRoutes) putRef(w http.ResponseWriter, r *http.Request, route string, s auth.Session, blobID [32]byte, sc refScope) {
	ctx := r.Context()
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != octetStream {
		a.fail(w, r, route, server.WithStatus(http.StatusUnsupportedMediaType,
			server.Errorf(server.CodeInvalidRequest, "Content-Type must be %s", octetStream)))
		return
	}
	if err := refuseTombstoned(ctx, a.repo, blobID[:]); err != nil {
		a.fail(w, r, route, err)
		return
	}
	limit := sc.kind.MaxBytes
	if a.cfg.MaxBlobBytes > 0 && a.cfg.MaxBlobBytes < limit {
		limit = a.cfg.MaxBlobBytes
	}
	tooLarge := server.Errorf(server.CodeTooLarge, "at most %d bytes", limit)
	announced := r.ContentLength
	if announced > limit {
		a.fail(w, r, route, tooLarge)
		return
	}
	reserve := limit
	if announced >= 0 && announced < reserve {
		reserve = announced
	}
	// The cheap refusal of the count cap, before a byte is read; the caller's own reference re-PUT is not
	// a new place. The exact check runs with the insert below.
	held, err := sc.held(ctx, a.repo)
	if errors.Is(err, errOthersReference) {
		a.fail(w, r, route, errOthersAsset())
		return
	}
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if !held {
		n, err := sc.count(ctx, a.repo)
		if err != nil {
			a.fail(w, r, route, err)
			return
		}
		if n >= sc.kind.MaxCount {
			a.fail(w, r, route, sc.limit)
			return
		}
	}
	owned, err := a.repo.UserReferencesBlob(ctx, s.UserID, blobID[:])
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if limit := a.cfg.StoreMaxBytes; limit > 0 && !owned {
		total, err := a.repo.InstanceBlobBytes(ctx)
		if err != nil {
			a.fail(w, r, route, err)
			return
		}
		if total+reserve > limit {
			a.fail(w, r, route, server.Errorf(server.CodeStorageFull, "the instance's attachment storage is full"))
			return
		}
	}
	quota := a.cfg.QuotaBytesPerUser
	if quota > 0 && !owned {
		used, err := a.repo.UserBlobBytes(ctx, s.UserID)
		if err != nil {
			a.fail(w, r, route, err)
			return
		}
		if used >= quota || (announced > 0 && used+announced > quota) {
			a.fail(w, r, route, errStorageFull())
			return
		}
	}
	reserved, err := a.meter.begin(s.UserID, reserve)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	counted := &countingReader{r: http.MaxBytesReader(w, r.Body, limit)}
	n, created, err := a.store.Put(ctx, blobID[:], counted, limit)
	a.meter.settle(s.UserID, reserved, counted.n)
	var mbe *http.MaxBytesError
	switch {
	case errors.Is(err, blob.ErrTooLarge), errors.As(err, &mbe):
		a.fail(w, r, route, tooLarge)
		return
	case errors.Is(err, blob.ErrHashMismatch):
		a.fail(w, r, route, server.WithStatus(http.StatusUnprocessableEntity,
			server.Errorf(server.CodeInvalidRequest, "the body does not hash to the requested blob_id")))
		return
	case err != nil:
		a.fail(w, r, route, err)
		return
	}
	now := a.clk.Now().Unix()
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		// The scope's lock first, then the blob's (lockSharerTx's order): the count and the insert below
		// cannot interleave with another upload's, so two cannot both take the last place.
		if err := sc.lock(ctx, tx, now); err != nil {
			return err
		}
		if err := tx.PutBlob(ctx, store.BlobRow{
			BlobID: blobID[:], Size: uint64(n), //nolint:gosec // G115: n is a byte count io.Copy returned, never negative
			StorageRef: blob.StorageRef(a.cfg.Backend, blobID[:]), Created: now,
		}); err != nil {
			return err
		}
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		if err := bytesPresent(a.store, blobID[:]); err != nil {
			return err
		}
		if tomb, err := tx.GetBlobTombstone(ctx, blobID[:]); err != nil {
			return err
		} else if tomb {
			return errTombstoned
		}
		if backup, err := tx.BackupRefersToBlob(ctx, blobID[:]); err != nil {
			return err
		} else if backup {
			return errBackupBytes
		}
		if err := tx.ClearBlobUnreferenced(ctx, blobID[:]); err != nil {
			return err
		}
		if held, err := sc.held(ctx, tx); err != nil || held {
			return err // the caller's own reference stays as it is
		}
		count, err := sc.count(ctx, tx)
		if err != nil {
			return err
		}
		if count >= sc.kind.MaxCount {
			return errAssetLimit
		}
		if err := sc.insert(ctx, tx, n, now); err != nil {
			return err
		}
		if quota <= 0 {
			return nil
		}
		used, err := tx.UserBlobBytes(ctx, s.UserID)
		if err != nil {
			return err
		}
		if used > quota {
			return errQuota
		}
		return nil
	})
	if err != nil {
		switch {
		case errors.Is(err, errTombstoned):
			named, nerr := a.repo.BackupRefersToBlob(ctx, blobID[:])
			if nerr == nil && !named {
				if derr := a.store.Delete(blobID[:]); derr != nil {
					a.log.ErrorContext(ctx, a.msg, "route", route, "err_code", "unlink")
				}
			}
			server.WriteError(w, errPruned())
			return
		case errors.Is(err, errBackupBytes):
			server.WriteError(w, server.WithStatus(http.StatusConflict, server.Errorf(server.CodeInvalidRequest,
				"these bytes are a backup object; an asset cannot share them")))
			return
		case errors.Is(err, errOthersReference):
			server.WriteError(w, errOthersAsset())
			return
		case errors.Is(err, errBytesGone):
			server.WriteError(w, errBytesGoneRetry())
			return
		}
		if created {
			a.orphan(ctx, blobID, n, now)
		}
		switch {
		case errors.Is(err, errAssetLimit):
			server.WriteError(w, sc.limit)
		case errors.Is(err, errQuota):
			server.WriteError(w, errStorageFull())
		default:
			a.fail(w, r, route, err)
		}
		return
	}
	status := http.StatusOK
	if created {
		status = http.StatusCreated
	}
	if err := server.EncodeBody(w, status, []any{blobID[:], uint64(n)}); err != nil { //nolint:gosec // G115: n is a byte count, never negative
		a.log.Warn(a.msg, "route", route, "err_code", "encode")
	}
}

func errAssetLimitAnswer(k assetKind) error {
	return server.Errorf(server.CodeAssetLimit, "the community already holds %d of this kind", k.MaxCount)
}

func errOthersAsset() error {
	return server.WithStatus(http.StatusConflict, server.Errorf(server.CodeNotUploader,
		"this community already holds these bytes under another uploader; re-encrypt and upload them anew"))
}

// orphan records bytes a refused transaction left without a row, marked unreferenced, for the sweeper
// (Blobs.orphan).
func (a *refRoutes) orphan(ctx context.Context, blobID [32]byte, n, now int64) {
	ctx = context.WithoutCancel(ctx)
	err := a.repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.PutBlob(ctx, store.BlobRow{
			BlobID: blobID[:], Size: uint64(n), //nolint:gosec // G115: n is a byte count, never negative
			StorageRef: blob.StorageRef(a.cfg.Backend, blobID[:]), Created: now,
		}); err != nil {
			return err
		}
		return tx.MarkBlobUnreferenced(ctx, blobID[:], now)
	})
	if err != nil {
		a.log.ErrorContext(ctx, a.msg, "route", "put", "err_code", "orphan")
	}
}

// get is GET (and HEAD) /v1/communities/{id}/assets/{blob_id}: the ciphertext, for a member that is not
// a Bot. 404 whenever the community holds no reference to the blob, even if the bytes exist; 410 for
// bytes an instance administrator purged.
func (a *Assets) get(w http.ResponseWriter, r *http.Request) {
	const route = "get"
	s, cid, blobID, _, err := a.target(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	if err := refuseTombstoned(ctx, a.repo, blobID[:]); err != nil {
		a.fail(w, r, route, err)
		return
	}
	if _, err := a.repo.GetCommunityBlobRef(ctx, cid, blobID); err != nil {
		a.fail(w, r, route, notFound(err))
		return
	}
	if err := requireCommunityWire(ctx, a.repo, s.WireVersion, &cid); err != nil {
		a.fail(w, r, route, err)
		return
	}
	f, _, err := a.store.Get(blobID[:])
	if errors.Is(err, blob.ErrNotFound) {
		// A reference with no file is a storage fault; the uploader can PUT the identical bytes again.
		a.log.WarnContext(ctx, "community asset route failed", "route", route, "err_code", "missing")
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no such object"))
		return
	}
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	defer func() { _ = f.Close() }() // read-only: a close error loses nothing
	serveCiphertext(w, r, blobID[:], f)
}

// confirm is POST /v1/communities/{id}/assets/{blob_id}/confirm: the uploading user, from any of their
// devices and not under a timeout, says the reference is in use, so the pending sweep leaves it alone.
// An accepted confirm sends op 54, so other members reconcile their catalogs.
func (a *Assets) confirm(w http.ResponseWriter, r *http.Request) {
	const route = "confirm"
	s, cid, blobID, _, err := a.target(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	if err := refuseTombstoned(ctx, a.repo, blobID[:]); err != nil {
		a.fail(w, r, route, err)
		return
	}
	now := a.clk.Now().Unix()
	if err := requireNotTimedOut(ctx, a.repo, cid, s.UserID, now); err != nil {
		a.fail(w, r, route, err)
		return
	}
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		// The blob lock the pending sweep takes too, so a confirm cannot lose to a sweep that listed the
		// reference before it.
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		ref, err := tx.GetCommunityBlobRef(ctx, cid, blobID)
		if err != nil {
			return notFound(err)
		}
		if ref.UploaderUser != s.UserID {
			return server.Errorf(server.CodeNotUploader, "only the uploading user may confirm this object")
		}
		if err := requireCommunityWire(ctx, tx, s.WireVersion, &cid); err != nil {
			return err
		}
		return notFound(tx.ConfirmCommunityBlobRef(ctx, cid, blobID, now))
	})
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	a.notify.Changed(afterCommit(r), cid)
	w.WriteHeader(http.StatusNoContent)
}

// delete is DELETE /v1/communities/{id}/assets/{blob_id}: it removes the community's reference, never
// the bytes; the last reference anywhere marks the blob unreferenced for the sweeper. The uploading
// user may delete their own reference, and a holder of the kind's bit anyone's; neither under a
// timeout. An already absent reference is a success. An accepted delete writes the kind's audit row,
// naming the actor and the uploader and no id, and sends op 54.
func (a *Assets) delete(w http.ResponseWriter, r *http.Request) {
	const route = "delete"
	s, cid, blobID, _, err := a.target(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	now := a.clk.Now().Unix()
	if err := requireNotTimedOut(ctx, a.repo, cid, s.UserID, now); err != nil {
		a.fail(w, r, route, err)
		return
	}
	var deleted bool
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.LockCommunity(ctx, cid); err != nil {
			return notFound(err)
		}
		// The authority again, under the lock, so a demotion or a timeout that commits in between holds.
		bits, err := assetMemberBits(ctx, tx, cid, s.UserID)
		if err != nil {
			return err
		}
		if err := requireNotTimedOut(ctx, tx, cid, s.UserID, now); err != nil {
			return err
		}
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		ref, err := tx.GetCommunityBlobRef(ctx, cid, blobID)
		if errors.Is(err, store.ErrNotFound) {
			return nil // already deleted
		}
		if err != nil {
			return err
		}
		k, known := assetKinds[ref.Kind]
		if !mayChange(ref, s.UserID, bits) {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
		if err := requireCommunityWire(ctx, tx, s.WireVersion, &cid); err != nil {
			return err
		}
		if err := tx.DeleteCommunityBlobRef(ctx, cid, blobID); err != nil {
			return err
		}
		if err := tx.MarkBlobUnreferenced(ctx, blobID[:], now); err != nil {
			return err
		}
		action := k.Audit
		if !known {
			action = "asset.delete"
		}
		uploader := ref.UploaderUser
		deleted = true
		return tx.Audit(ctx, store.AuditRow{Actor: &s.UserID, Action: action, Target: uploader.String(), At: now})
	})
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if deleted {
		a.notify.Changed(afterCommit(r), cid)
	}
	w.WriteHeader(http.StatusNoContent)
}

// listTarget parses {id} and ?kind= for a list route and gates the caller: a member that is not a Bot, on the
// community's wire.
func (a *Assets) listTarget(r *http.Request) (id.ID, uint8, assetKind, error) {
	s, err := enrolledSession(r)
	if err != nil {
		return id.ID{}, 0, assetKind{}, err
	}
	cid, err := server.PathID(r, "id")
	if err != nil {
		return cid, 0, assetKind{}, err
	}
	if _, err := assetMemberBits(r.Context(), a.repo, cid, s.UserID); err != nil {
		return cid, 0, assetKind{}, err
	}
	kind, k, err := queryKind(r)
	if err != nil {
		return cid, kind, k, err
	}
	return cid, kind, k, requireCommunityWire(r.Context(), a.repo, s.WireVersion, &cid)
}

// list is GET /v1/communities/{id}/assets?kind=: the community's references of the kind,
// `[[blob_id, uploader_user, uploader_device, created_ts, size, confirmed]]` by created_ts, then
// blob_id, for a member that is not a Bot.
func (a *Assets) list(w http.ResponseWriter, r *http.Request) {
	const route = "list"
	cid, kind, _, err := a.listTarget(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	refs, err := a.repo.ListCommunityBlobRefs(r.Context(), cid, kind)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	out := make([]any, 0, len(refs))
	for _, ref := range refs {
		confirmed := uint64(0)
		if ref.ConfirmedAt != nil {
			confirmed = 1
		}
		out = append(out, []any{
			ref.BlobID[:], ref.UploaderUser, ref.UploaderDevice,
			uint64(max(ref.CreatedAt, 0)), uint64(max(ref.Size, 0)), confirmed,
		})
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		a.log.Warn("community asset route failed", "route", route, "err_code", "encode")
	}
}
