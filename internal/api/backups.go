// Package api serves the backup objects of protocol/06 at /v1/backups (protocol/09 § Backups): the
// two header objects ("Header": the root, written once (F3), and the state object, replaced), the
// archive chunks and manifest and the account sections of Part C (kinds 2 to 7). All are stored
// content-addressed in the blob store and read back by the user's own enrolled and pending sessions.
package api

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"io"
	"net/http"
	"strconv"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/blob"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

const (
	rootObjectLen       = 103
	maxRootBody         = 256
	maxStateBody        = 1<<20 + 64
	maxChunkBody        = 4<<20 + 1<<10
	maxManifestBody     = 1<<20 + 64
	maxSectionBody      = 256<<10 + 64
	minBackupCiphertext = 16
)

// BackupIndexPage is the most rows one GET /v1/backups/index answers. The index is a socket route,
// and a response frame over the gateway's frame budget (197,120 bytes by default) takes the
// connection down and is sent again after the reconnect. Worst-case row, in deterministic CBOR:
// array head 1 + kind 1 + device_id 17 (bstr 16) + chunk_seq 9 + size 9 + created 9 + version 9 =
// 55 bytes. 1,000 rows are 55,000 bytes; the page's heads and the 31-byte next cursor
// ([kind, device_id, chunk_seq]) and the response frame's own heads add under 64 more: about 55 KiB,
// under a third of the budget.
const BackupIndexPage = 1000

// The backup kinds (protocol/09 § Backups). Kinds 4 to 7 are the account sections: settings, read
// markers, blocks and verifications.
const (
	kindRoot     int32 = 0
	kindState    int32 = 1
	kindChunk    int32 = 2
	kindManifest int32 = 3
	kindLast     int32 = 7
)

var (
	errRootStored  = errors.New("api: a different root object is stored")
	errChunkStored = errors.New("api: this device stored this chunk already")
)

// errAttachmentBytes and errBackupBytes keep backup objects and attachments disjoint (branch review
// BACKUPS-RECOVERY-05): each refuses, with 409, bytes the other kind already names.
var (
	errAttachmentBytes = errors.New("api: an attachment references these bytes")
	errBackupBytes     = errors.New("api: a backup object names these bytes")
)

// backupConflict is a compare-and-swap PUT refused inside its recording transaction: current is the
// version stored, 0 when none is.
type backupConflict struct{ current uint64 }

func (*backupConflict) Error() string { return "api: the stored backup version is another" }

// archiveFull is an archive PUT (kinds 2 and 3) refused inside its recording transaction because it
// would take the user past backups.archive_quota_bytes_per_user: quota is the bound it was held to.
type archiveFull struct{ quota int64 }

func (*archiveFull) Error() string { return "api: archive quota exceeded" }

// AccountChangedGateway is the one gateway method the backup PUT needs: op 13 account_changed to
// every connection of the user's devices but the writing one (*gateway.Gateway).
type AccountChangedGateway interface {
	DeliverUserExcept(userID, except id.ID, f gateway.Frame)
}

// backupSlot names one stored object: its kind, its device (the all-zero id but for a kind 2
// chunk), its chunk number and its kind's body cap.
type backupSlot struct {
	kind   int32
	device id.ID
	seq    int64
	limit  int64
}

// versioned kinds answer a version (2 to 7); swapped kinds are written by compare-and-swap (3 to 7).
func versioned(kind int32) bool { return kind >= kindChunk }
func swapped(kind int32) bool   { return kind >= kindManifest }

// backupPath reads {kind}/{chunk_seq}: a kind of one digit 0 to 7 and a chunk number in canonical
// decimal, positive for a chunk (kind 2) and 0 for every other kind. Anything else is 404.
func backupPath(r *http.Request) (backupSlot, error) {
	notFound := server.Errorf(server.CodeNotFound, "no such backup")
	k := r.PathValue("kind")
	if len(k) != 1 || k[0] < '0' || k[0] > byte('0'+kindLast) {
		return backupSlot{}, notFound
	}
	kind := int32(k[0] - '0')
	seq, ok := canonicalSeq(r.PathValue("chunk_seq"))
	if !ok || (kind == kindChunk) != (seq > 0) {
		return backupSlot{}, notFound
	}
	limit := int64(maxSectionBody)
	switch kind {
	case kindRoot:
		limit = maxRootBody
	case kindState:
		limit = maxStateBody
	case kindChunk:
		limit = maxChunkBody
	case kindManifest:
		limit = maxManifestBody
	}
	return backupSlot{kind: kind, seq: seq, limit: limit}, nil
}

// canonicalSeq parses a chunk number: "0", or digits without a leading zero that fit an int64.
func canonicalSeq(s string) (int64, bool) {
	if s == "0" {
		return 0, true
	}
	if s == "" || s[0] < '1' || s[0] > '9' {
		return 0, false
	}
	for i := 1; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return 0, false
		}
	}
	v, err := strconv.ParseInt(s, 10, 64)
	return v, err == nil
}

// backupDevice reads the `device` query parameter: required (one 32-hex id) where a chunk is read
// or deleted, refused everywhere else, since no other object is named by a device.
func backupDevice(r *http.Request, required bool) (id.ID, error) {
	values, present := r.URL.Query()["device"]
	if !required {
		if present {
			return id.ID{}, server.Errorf(server.CodeInvalidRequest, "only a chunk read or delete names a device")
		}
		return id.ID{}, nil
	}
	if len(values) != 1 {
		return id.ID{}, server.Errorf(server.CodeInvalidRequest, "a chunk is named by ?device=<32 hex>")
	}
	device, err := id.Parse(values[0])
	if err != nil {
		return id.ID{}, server.Errorf(server.CodeInvalidRequest, "a chunk is named by ?device=<32 hex>")
	}
	return device, nil
}

// precondition is a compare-and-swap PUT's condition: create (If-None-Match: *) or the version the
// writer read (If-Match: "<version>").
type precondition struct {
	create  bool
	version uint64
}

// backupPrecondition reads exactly one of If-Match and If-None-Match. Neither is 428; both, more than
// one value, or a value of another form is 400.
func backupPrecondition(r *http.Request) (precondition, error) {
	match, hasMatch := r.Header["If-Match"]
	none, hasNone := r.Header["If-None-Match"]
	malformed := server.Errorf(server.CodeInvalidRequest, `a section write carries If-Match: "<version>" or If-None-Match: *`)
	switch {
	case hasMatch && hasNone:
		return precondition{}, malformed
	case hasNone:
		if len(none) != 1 || none[0] != "*" {
			return precondition{}, malformed
		}
		return precondition{create: true}, nil
	case hasMatch:
		v := ""
		if len(match) == 1 && len(match[0]) >= 3 && match[0][0] == '"' && match[0][len(match[0])-1] == '"' {
			v = match[0][1 : len(match[0])-1]
		}
		if v == "" || (v != "0" && v[0] == '0') {
			return precondition{}, malformed
		}
		for i := range len(v) {
			if v[i] < '0' || v[i] > '9' {
				return precondition{}, malformed
			}
		}
		version, err := strconv.ParseUint(v, 10, 64)
		if err != nil {
			return precondition{}, malformed
		}
		return precondition{version: version}, nil
	default:
		return precondition{}, server.WithStatus(http.StatusPreconditionRequired,
			server.Errorf(server.CodeInvalidRequest, `a section write needs If-Match: "<version>" or If-None-Match: *`))
	}
}

func backupObject(raw cbor.RawMessage, kind int32) ([]byte, error) {
	items, err := decodeArray(raw)
	if err != nil || len(items) != 1 {
		return nil, server.Errorf(server.CodeInvalidRequest, "body is [object]")
	}
	object, err := decodeBytes(items[0])
	if err != nil {
		return nil, server.Errorf(server.CodeInvalidRequest, "body is [object]")
	}
	parts, err := decodeArray(object)
	if err != nil || len(parts) != 3 {
		return nil, server.Errorf(server.CodeInvalidRequest, "object is not a stored header object")
	}
	version, versionErr := decodeUint(parts[0])
	nonce, nonceErr := decodeBytes(parts[1])
	ciphertext, ciphertextErr := decodeBytes(parts[2])
	if versionErr != nil || version != 1 || nonceErr != nil || len(nonce) != 12 || ciphertextErr != nil || len(ciphertext) < minBackupCiphertext {
		return nil, server.Errorf(server.CodeInvalidRequest, "object is not a stored header object")
	}
	if kind == kindRoot && len(object) != rootObjectLen {
		return nil, server.Errorf(server.CodeInvalidRequest, "a root object is 103 bytes")
	}
	return object, nil
}

// PutBackup accepts one sealed object and stores its content address before recording its row.
func (d Deps) PutBackup(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	slot, err := backupPath(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if _, err := backupDevice(r, false); err != nil {
		server.WriteError(w, err)
		return
	}
	if slot.kind == kindChunk {
		// A device writes only its own chunks.
		slot.device = sess.DeviceID
	}
	var pre precondition
	if swapped(slot.kind) {
		// Checked before a byte of the body is read or metered.
		if pre, err = backupPrecondition(r); err != nil {
			server.WriteError(w, err)
			return
		}
	}
	if d.Blobs == nil || d.Config == nil {
		d.logf(r, "api: backup store not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the backup store is not wired"))
		return
	}
	// The root (kind 0) spends the blob upload meter before a byte of the body is read, exactly as
	// the attachment PUT does (security review F3); the reservation is the body cap or the announced
	// length, and every byte read spends the day's budget whatever happens to the object. The
	// archive (kinds 2 and 3, Part C) spends it the same way. The state object (kind 1) does not: it
	// spends only the device session's write bucket the route mounts (branch review
	// BACKUPS-RECOVERY-01). On the user's shared meter a stolen session of the same user kept the
	// bucket empty at its own device rate, and the owner's state PUT, which revoking another device
	// starts with, answered 429 for as long as the thief kept at it. Instead it spends the device's
	// own daily byte budget (StateMeter, keyed by the session's device), which with the immediate
	// deletion of the replaced object below bounds what one device can make the instance read and
	// write through the route. The account sections (kinds 4 to 7) are per-device too, for the same
	// reason (a thief must not be able to stop the owner's devices syncing), but on a budget of their
	// own (SectionMeter, ruling R11): every device's sync loop uploads its dirty sections on a fixed
	// tick, compare-and-swap retries included, and must never spend what its state PUT needs.
	meter, meterKey := d.UploadMeter, sess.UserID
	switch {
	case slot.kind == kindState:
		meter, meterKey = d.StateMeter, sess.DeviceID
	case slot.kind > kindManifest:
		meter, meterKey = d.SectionMeter, sess.DeviceID
	}
	reserve := slot.limit
	if r.ContentLength >= 0 && r.ContentLength < reserve {
		reserve = r.ContentLength
	}
	held, err := meter.begin(meterKey, reserve)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	counted := &countingReader{r: r.Body}
	r.Body = struct {
		io.Reader
		io.Closer
	}{counted, r.Body}
	var raw cbor.RawMessage
	err = server.DecodeBody(w, r, slot.limit, &raw)
	meter.settle(meterKey, held, counted.n)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	object, err := backupObject(raw, slot.kind)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	ctx := r.Context()
	sum := sha256.Sum256(object)
	blobID := sum[:]
	// The blob routes' tombstone gate: content addressing would otherwise let anyone holding the
	// ciphertext of an administrator-purged blob store it again as a backup object.
	if err := refuseTombstoned(ctx, d.Repo, blobID); err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if maxBytes := d.Config.Blobs.StoreMaxBytes; maxBytes > 0 {
		_, err := d.Repo.GetBlob(ctx, blobID)
		switch {
		case errors.Is(err, store.ErrNotFound):
			used, err := d.Repo.InstanceBlobBytes(ctx)
			if err != nil {
				server.WriteError(w, d.storeError(r, err))
				return
			}
			if used > maxBytes-int64(len(object)) {
				server.WriteError(w, server.Errorf(server.CodeStorageFull, "the instance's storage is full"))
				return
			}
		case err != nil:
			server.WriteError(w, d.storeError(r, err))
			return
		}
	}
	n, created, err := d.Blobs.Put(ctx, blobID, bytes.NewReader(object), int64(len(object)))
	if err != nil {
		d.logf(r, "api: store backup bytes", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInternal, ""))
		return
	}
	now := d.Clock.Now().Unix()
	status := http.StatusCreated
	var version uint64         // the stored row's version, answered for kinds 2 to 7
	var replaced store.BlobRow // the replaced object's row, deleted in the transaction, to unlink
	err = d.Repo.Tx(ctx, func(tx store.Repository) error {
		replaced, status, version = store.BlobRow{}, http.StatusCreated, 0
		// One write of a user's objects at a time, which kinds 1 to 7 (replaceable) need: the users row
		// on Postgres, the write transaction on SQLite. Without it two devices' concurrent PUTs both read
		// the same predecessor under READ COMMITTED: the object the first one stored was replaced by the
		// second and never deleted, and both passed the same compare-and-swap.
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		if err := tx.PutBlob(ctx, store.BlobRow{
			BlobID: blobID, Size: uint64(n), //nolint:gosec // G115: n is a byte count returned by blob.Store.Put, never negative
			StorageRef: blob.StorageRef(d.Config.Blobs.Backend, blobID), Created: now,
		}); err != nil {
			return err
		}
		// The per-blob lock before the cross-table checks below, the one the attachment route takes
		// too, so the two routes cannot both find the other table empty for the same bytes.
		if err := tx.LockBlob(ctx, blobID); err != nil {
			return err
		}
		// The file is checked after the row is claimed: a replaced object's delete claims the same
		// row before it unlinks, so either it saw this row and kept the file, or the file is gone now.
		if err := bytesPresent(d.Blobs, blobID); err != nil {
			return err
		}
		// The tombstone again, inside the transaction that records the object: a purge that
		// committed after the first check must not be undone by this upload (blobs.go, fix wave I9).
		tomb, err := tx.GetBlobTombstone(ctx, blobID)
		if err != nil {
			return err
		}
		if tomb {
			return errTombstoned
		}
		// Backup objects and attachments never share bytes (branch review BACKUPS-RECOVERY-05): a
		// sender chooses every byte of an attachment's ciphertext, so one shaped as a state object and
		// also stored as a backup made the admin purge refuse it and its channel references survive.
		refs, err := tx.CountBlobRefs(ctx, blobID)
		if err != nil {
			return err
		}
		if refs > 0 {
			return errAttachmentBytes
		}
		if err := tx.ClearBlobUnreferenced(ctx, blobID); err != nil {
			return err
		}
		row := store.BackupRow{UserID: sess.UserID, Kind: uint64(slot.kind), //nolint:gosec // G115: backupPath returns only 0 to 7
			DeviceID: slot.device, ChunkSeq: uint64(slot.seq), BlobID: blobID, Created: now} //nolint:gosec // G115: backupPath returns only nonnegative chunks
		if slot.kind == kindRoot || slot.kind == kindChunk {
			// Insert-only: the root once per user, a chunk once per (user, device, chunk_seq).
			if slot.kind == kindChunk {
				row.Version = 1
			}
			if err := tx.InsertBackup(ctx, row); errors.Is(err, store.ErrConflict) {
				if slot.kind == kindRoot {
					return errRootStored
				}
				return errChunkStored
			} else if err != nil {
				return err
			}
			version = row.Version
			return d.withinBackupQuota(ctx, tx, sess.UserID, slot.kind)
		}
		prev, err := tx.GetBackup(ctx, sess.UserID, slot.kind, id.ID{}, 0)
		found := err == nil
		if errors.Is(err, store.ErrNotFound) {
			prev = store.BackupRow{}
		} else if err != nil {
			return err
		}
		if swapped(slot.kind) {
			// The compare-and-swap, under the user lock above.
			if pre.create && found || !pre.create && (!found || prev.Version != pre.version) {
				return &backupConflict{current: prev.Version}
			}
			row.Version = prev.Version + 1
		}
		// noLarger: the replacement is no larger than the object it replaces.
		noLarger := false
		var prevBlob store.BlobRow
		if found {
			status = http.StatusOK
			prevBlob, err = tx.GetBlob(ctx, prev.BlobID)
			if err != nil {
				return err
			}
			noLarger = uint64(n) <= prevBlob.Size //nolint:gosec // G115: n is a nonnegative byte count
		}
		if err := tx.PutBackup(ctx, row); err != nil {
			return err
		}
		version = row.Version
		// The quota check for a replacement is the delta over the object it replaces (branch review
		// BACKUPS-RECOVERY-01): one no larger never fails it, even for a user already at or past the
		// quota, so re-sealing the state object can never be refused for storage. A larger one is
		// checked after the upsert, so the replaced object has left the count. The manifest (kind 3)
		// is held to the archive quota the same way, so a device can always shrink it.
		if !noLarger {
			if err := d.withinBackupQuota(ctx, tx, sess.UserID, slot.kind); err != nil {
				return err
			}
		}
		if found && !bytes.Equal(prev.BlobID, blobID) {
			replaced, err = releaseBackupBytes(ctx, tx, prevBlob, now)
			return err
		}
		return nil
	})
	if err != nil {
		if errors.Is(err, errTombstoned) {
			// The purge's own unlink may have run before this upload wrote the file; purged bytes
			// stay removed, so they go now — unless a backups row still names them: a purge of
			// root bytes keeps the file while the write-once root is served, and a racing
			// identical re-PUT must not unlink a root that GET still serves.
			named, nerr := d.Repo.BackupRefersToBlob(r.Context(), blobID)
			if nerr != nil {
				d.logf(r, "api: check purged bytes against backups", "err", nerr)
			} else if !named {
				if derr := d.Blobs.Delete(blobID); derr != nil {
					d.logf(r, "api: remove purged bytes a backup rewrote", "err", derr)
				}
			}
			server.WriteError(w, errPruned())
			return
		}
		if errors.Is(err, errAttachmentBytes) {
			// The bytes are an attachment's, referenced and so kept; nothing to orphan.
			server.WriteError(w, server.WithStatus(http.StatusConflict, server.Errorf(server.CodeInvalidRequest,
				"these bytes are an attachment; a backup object cannot share them")))
			return
		}
		if errors.Is(err, errBytesGone) {
			// A replaced object's delete unlinked these bytes under this upload; no row may name a
			// missing file, so nothing is recorded and the client sends them again.
			server.WriteError(w, errBytesGoneRetry())
			return
		}
		var conflict *backupConflict
		if errors.As(err, &conflict) {
			// A lost compare-and-swap is the expected answer to two devices writing one section; the
			// loser's bytes go at once, as a replaced object's do, rather than waiting out
			// blobs.gc_grace on disk.
			if created {
				d.unlinkReplaced(ctx, store.BlobRow{BlobID: blobID, Size: uint64(n), //nolint:gosec // G115: n is a nonnegative byte count
					StorageRef: blob.StorageRef(d.Config.Blobs.Backend, blobID)}, now)
			}
			server.WriteError(w, server.BackupConflict(conflict.current))
			return
		}
		if created {
			d.orphanBackup(ctx, blobID, n, now)
		}
		if errors.Is(err, errQuota) {
			server.WriteError(w, errStorageFull())
			return
		}
		var full *archiveFull
		if errors.As(err, &full) {
			// The transaction rolled back: what the user stores now is the archive without this
			// object, the usage the refusal names.
			used, uerr := d.Repo.UserArchiveBytes(ctx, sess.UserID)
			if uerr != nil {
				server.WriteError(w, d.storeError(r, uerr))
				return
			}
			server.WriteError(w, server.ArchiveFull(uint64(used), uint64(full.quota))) //nolint:gosec // G115: a SUM of sizes and a validated quota, never negative
			return
		}
		if errors.Is(err, errRootStored) || errors.Is(err, errChunkStored) {
			existing, readErr := d.Repo.GetBackup(ctx, sess.UserID, slot.kind, slot.device, slot.seq)
			if readErr != nil {
				server.WriteError(w, d.storeError(r, readErr))
				return
			}
			if bytes.Equal(existing.BlobID, blobID) {
				d.writeStored(w, r, http.StatusOK, slot.kind, blobID, n, existing.Version)
				return
			}
			detail := "root object already stored"
			if slot.kind == kindChunk {
				detail = "this device stored other bytes as this chunk"
			}
			server.WriteError(w, server.WithStatus(http.StatusConflict, server.Errorf(server.CodeInvalidRequest, "%s", detail)))
			return
		}
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if replaced.BlobID != nil {
		d.unlinkReplaced(ctx, replaced, now)
	}
	if swapped(slot.kind) {
		d.nudgeAccountChanged(ctx, sess.UserID, sess.DeviceID, slot.kind, version)
	}
	d.writeStored(w, r, status, slot.kind, blobID, n, version)
}

// writeStored answers a stored object: [blob_id, size] for kinds 0 and 1, [blob_id, size, version]
// for kinds 2 to 7.
func (d Deps) writeStored(w http.ResponseWriter, r *http.Request, status int, kind int32, blobID []byte, n int64, version uint64) {
	size := uint64(n) //nolint:gosec // G115: n is a nonnegative byte count
	if versioned(kind) {
		d.write(w, r, status, []any{blobID, size, version})
		return
	}
	d.write(w, r, status, []any{blobID, size})
}

// accountChangedDeviceList is the kind of op 13 for the user's own device list: version is the stored list's.
const accountChangedDeviceList int32 = 1

// accountChangedSignIn is the kind of op 13 that is no backup kind: how the account signs in changed, and version is the
// id of the change in GET /v1/auth/factors.
const accountChangedSignIn int32 = 255

// nudgeAccountChanged sends op 13 account_changed [kind, version] to every connection of the
// user's other devices after a committed section or manifest write, device list publish, or change
// to how the account signs in. It is not replayed: a device that misses it reads GET /v1/backups/index,
// its device list, or GET /v1/auth/factors, on its next ready.
func (d Deps) nudgeAccountChanged(ctx context.Context, userID, writer id.ID, kind int32, version uint64) {
	if d.AccountChanged == nil {
		return
	}
	payload, err := cborx.Marshal([]any{uint64(kind), version}) //nolint:gosec // G115: kind is 1, 3 to 7, or 255
	if err != nil {
		d.Log.ErrorContext(ctx, "encode account_changed", "err", err)
		return
	}
	d.AccountChanged.DeliverUserExcept(userID, writer, gateway.Frame{Op: gateway.OpAccountChanged, Payload: payload})
}

// releaseBackupBytes lets go of the bytes a replaced or deleted backups row named, inside the
// transaction that removed the row. Bytes another backups row still names are kept; bytes a
// channel references are marked as the blob routes mark them; otherwise their blobs row goes now
// and the caller unlinks the file after the commit (unlinkReplaced), never through blobs.gc_grace
// (branch review BACKUPS-RECOVERY-01 as amended). Kept for the grace, every distinct replacement
// at the device's write rate stayed on disk a day, uncounted by any quota. It answers the row to
// unlink, or a zero row when nothing is to be unlinked.
func releaseBackupBytes(ctx context.Context, tx store.Repository, old store.BlobRow, now int64) (store.BlobRow, error) {
	refers, err := tx.BackupRefersToBlob(ctx, old.BlobID)
	if err != nil || refers {
		return store.BlobRow{}, err
	}
	refs, err := tx.CountBlobRefs(ctx, old.BlobID)
	if err != nil {
		return store.BlobRow{}, err
	}
	if refs > 0 {
		return store.BlobRow{}, tx.MarkBlobUnreferenced(ctx, old.BlobID, now)
	}
	if err := tx.DeleteBlob(ctx, old.BlobID); err != nil && !errors.Is(err, store.ErrNotFound) {
		return store.BlobRow{}, err
	}
	return old, nil
}

// errBytesGone is a recording transaction finding the file it is about to name gone: a replaced
// state object's delete unlinked the same bytes after this upload found them on disk.
var errBytesGone = errors.New("api: the uploaded bytes were unlinked under the upload")

// errBytesGoneRetry is errBytesGone's answer: 503 with a short retry, after which the upload writes
// the bytes again.
func errBytesGoneRetry() error {
	return server.Unavailable(100, "the stored bytes were removed during the upload; send them again")
}

// bytesPresent is the recording transactions' check that the file the row names exists. It runs
// after the transaction claimed the blobs row (PutBlob), which is what orders it against
// unlinkReplaced: that claims the same row before it unlinks.
func bytesPresent(bs *blob.Store, blobID []byte) error {
	if _, err := bs.Stat(blobID); errors.Is(err, blob.ErrNotFound) {
		return errBytesGone
	} else if err != nil {
		return err
	}
	return nil
}

// unlinkReplaced unlinks the file of a replaced or deleted backup object whose row the committed
// transaction deleted (or of a compare-and-swap loser's fresh bytes), safely against an upload of
// the same bytes (same content address) racing it. In its own transaction it claims the row again
// (PutBlob, an insert that is a no-op when the row exists: on Postgres it waits on an uncommitted
// insert of the same id, on SQLite the write transaction serialises it with every other recording
// transaction) and re-checks under that claim that no backups row and no blob_refs row names the
// bytes. Only then does it delete the row and unlink the file, before its commit. An upload that
// recorded first keeps its row and file; one that records after finds the file gone in its own
// transaction (bytesPresent) and records nothing.
func (d Deps) unlinkReplaced(ctx context.Context, row store.BlobRow, now int64) {
	ctx = context.WithoutCancel(ctx)
	err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.PutBlob(ctx, store.BlobRow{BlobID: row.BlobID, Size: row.Size, StorageRef: row.StorageRef, Created: now}); err != nil {
			return err
		}
		if err := tx.LockBlob(ctx, row.BlobID); err != nil {
			return err
		}
		backup, err := tx.BackupRefersToBlob(ctx, row.BlobID)
		if err != nil || backup {
			return err
		}
		refs, err := tx.CountBlobRefs(ctx, row.BlobID)
		if err != nil || refs > 0 {
			return err
		}
		if err := tx.DeleteBlob(ctx, row.BlobID); err != nil {
			return err
		}
		if err := d.Blobs.Delete(row.BlobID); err != nil && !errors.Is(err, blob.ErrNotFound) {
			return err
		}
		return nil
	})
	if err != nil {
		// The replacing transaction already deleted the row; when this one fails (the unlink
		// included) the file stays without a row, a stray file `dillad doctor` reports.
		d.Log.ErrorContext(ctx, "unlink a replaced backup object", "err", err)
	}
}

// withinBackupQuota is the exact quota check of a backup PUT, run inside the transaction that
// records the object. The archive (kinds 2 and 3) is held to backups.archive_quota_bytes_per_user
// (store.UserArchiveBytes; 0 is off) and refused as *archiveFull; every other kind to
// blobs.quota_bytes_per_user (withinQuota).
func (d Deps) withinBackupQuota(ctx context.Context, tx store.Repository, userID id.ID, kind int32) error {
	if kind != kindChunk && kind != kindManifest {
		return d.withinQuota(ctx, tx, userID)
	}
	quota := d.Config.Backups.ArchiveQuotaBytesPerUser
	if quota <= 0 {
		return nil
	}
	used, err := tx.UserArchiveBytes(ctx, userID)
	if err != nil {
		return err
	}
	if used > quota {
		return &archiveFull{quota: quota}
	}
	return nil
}

// withinQuota is the blob route's exact quota check, run inside the transaction that records the
// object: backup objects outside the archive count toward blobs.quota_bytes_per_user with the
// user's attachments, each distinct blob once (store.UserBlobBytes).
func (d Deps) withinQuota(ctx context.Context, tx store.Repository, userID id.ID) error {
	quota := d.Config.Blobs.QuotaBytesPerUser
	if quota <= 0 {
		return nil
	}
	used, err := tx.UserBlobBytes(ctx, userID)
	if err != nil {
		return err
	}
	if used > quota {
		return errQuota
	}
	return nil
}

func (d Deps) orphanBackup(ctx context.Context, blobID []byte, n, now int64) {
	ctx = context.WithoutCancel(ctx)
	err := d.Repo.Tx(ctx, func(tx store.Repository) error {
		if err := tx.PutBlob(ctx, store.BlobRow{
			BlobID: blobID, Size: uint64(n), //nolint:gosec // G115: n is a nonnegative byte count
			StorageRef: blob.StorageRef(d.Config.Blobs.Backend, blobID), Created: now,
		}); err != nil {
			return err
		}
		return tx.MarkBlobUnreferenced(ctx, blobID, now)
	})
	if err != nil {
		d.Log.ErrorContext(ctx, "record an unreferenced backup", "err", err)
	}
}

// ListBackups returns the root and the state object, root first. Its shape is fixed: alpha.9's
// client decodes it strictly, so kinds 2 to 7 are listed by BackupIndex instead.
func (d Deps) ListBackups(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	out := make([]any, 0)
	for _, kind := range []int32{kindRoot, kindState} {
		rows, err := d.Repo.ListBackups(r.Context(), sess.UserID, kind)
		if err != nil {
			server.WriteError(w, d.storeError(r, err))
			return
		}
		for _, row := range rows {
			blobRow, err := d.Repo.GetBlob(r.Context(), row.BlobID)
			if err != nil {
				d.logf(r, "api: backup blob row missing", "err", err)
				server.WriteError(w, server.Errorf(server.CodeInternal, ""))
				return
			}
			out = append(out, []any{row.Kind, row.ChunkSeq, blobRow.Size, uint64(row.Created)}) //nolint:gosec // G115: a unix second this server wrote, never negative
		}
	}
	d.write(w, r, http.StatusOK, out)
}

// indexCursor reads the index's optional cursor: after_kind (2 to 7), after_device (32 lowercase
// hex) and after_seq (canonical decimal), all three once each, or none (the first page).
func indexCursor(r *http.Request) (store.BackupIndexCursor, error) {
	q := r.URL.Query()
	kinds, devices, seqs := q["after_kind"], q["after_device"], q["after_seq"]
	if len(kinds) == 0 && len(devices) == 0 && len(seqs) == 0 {
		return store.BackupIndexCursor{}, nil
	}
	malformed := server.Errorf(server.CodeInvalidRequest, "a cursor is after_kind, after_device and after_seq, each once")
	if len(kinds) != 1 || len(devices) != 1 || len(seqs) != 1 {
		return store.BackupIndexCursor{}, malformed
	}
	k := kinds[0]
	if len(k) != 1 || k[0] < byte('0'+kindChunk) || k[0] > byte('0'+kindLast) {
		return store.BackupIndexCursor{}, malformed
	}
	device, err := id.Parse(devices[0])
	if err != nil {
		return store.BackupIndexCursor{}, malformed
	}
	seq, ok := canonicalSeq(seqs[0])
	if !ok {
		return store.BackupIndexCursor{}, malformed
	}
	return store.BackupIndexCursor{Kind: uint64(k[0] - '0'), DeviceID: device, ChunkSeq: uint64(seq)}, nil //nolint:gosec // G115: canonicalSeq answers only nonnegative numbers
}

// BackupIndex is GET /v1/backups/index (Part C, a socket route): one page of the user's objects of
// kinds 2 to 7, [rows, next]. Each row is [kind, device_id, chunk_seq, size, created, version], by
// kind, then device, then chunk, strictly after the request's cursor; at most BackupIndexPage of
// them. next is the last row's [kind, device_id, chunk_seq] when more rows follow it, and null only
// when the page holds the user's last row, so a client stops on null and never on a short page.
func (d Deps) BackupIndex(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	after, err := indexCursor(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	// One row past the page says whether another page follows.
	rows, err := d.Repo.ListBackupIndex(r.Context(), sess.UserID, after, BackupIndexPage+1)
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	var next any
	if len(rows) > BackupIndexPage {
		rows = rows[:BackupIndexPage]
		last := rows[len(rows)-1]
		next = []any{last.Kind, last.DeviceID[:], last.ChunkSeq}
	}
	out := make([]any, 0, len(rows))
	for _, row := range rows {
		if row.Size == nil {
			d.logf(r, "api: backup blob row missing", "kind", row.Kind)
			server.WriteError(w, server.Errorf(server.CodeInternal, ""))
			return
		}
		out = append(out, []any{row.Kind, row.DeviceID[:], row.ChunkSeq, *row.Size, uint64(row.Created), row.Version}) //nolint:gosec // G115: a unix second this server wrote, never negative
	}
	d.write(w, r, http.StatusOK, []any{out, next})
}

// GetBackup returns stored bytes; an unreadable referenced object is a server fault.
func (d Deps) GetBackup(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	slot, err := backupPath(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	// A chunk is read from any device of the session's own user: the device is the query's, the
	// user always the session's.
	if slot.device, err = backupDevice(r, slot.kind == kindChunk); err != nil {
		server.WriteError(w, err)
		return
	}
	if d.Blobs == nil {
		d.logf(r, "api: backup store not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the backup store is not wired"))
		return
	}
	row, err := d.Repo.GetBackup(r.Context(), sess.UserID, slot.kind, slot.device, slot.seq)
	if errors.Is(err, store.ErrNotFound) {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no backup of this kind"))
		return
	}
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	f, size, err := d.Blobs.Get(row.BlobID)
	if err != nil {
		d.logf(r, "api: read backup bytes", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInternal, ""))
		return
	}
	defer func() { _ = f.Close() }()
	if size < 0 || size > slot.limit {
		d.logf(r, "api: backup size outside bound", "size", size)
		server.WriteError(w, server.Errorf(server.CodeInternal, ""))
		return
	}
	object, err := io.ReadAll(io.LimitReader(f, size))
	if err != nil || int64(len(object)) != size {
		d.logf(r, "api: short backup read", "err", err)
		server.WriteError(w, server.Errorf(server.CodeInternal, ""))
		return
	}
	created := uint64(row.Created) //nolint:gosec // G115: a unix second this server wrote, never negative
	if versioned(slot.kind) {
		d.write(w, r, http.StatusOK, []any{object, created, row.Version})
		return
	}
	d.write(w, r, http.StatusOK, []any{object, created})
}

// DeleteBackup removes one archive chunk (kind 2) of the session's own user, written by any of its
// devices, and lets go of its bytes as a replacement does. Every other kind is not deleted here
// (501, as at wires 1 and 2).
func (d Deps) DeleteBackup(w http.ResponseWriter, r *http.Request) {
	sess, ok := session(r)
	if !ok {
		server.WriteError(w, server.Errorf(server.CodeUnauthenticated, ""))
		return
	}
	slot, err := backupPath(r)
	if err != nil {
		server.WriteError(w, err)
		return
	}
	if slot.kind != kindChunk {
		server.WriteError(w, notImplemented("DELETE /v1/backups serves only archive chunks"))
		return
	}
	if slot.device, err = backupDevice(r, true); err != nil {
		server.WriteError(w, err)
		return
	}
	if d.Blobs == nil || d.Config == nil {
		d.logf(r, "api: backup store not wired")
		server.WriteError(w, server.Errorf(server.CodeInternal, "the backup store is not wired"))
		return
	}
	ctx := r.Context()
	now := d.Clock.Now().Unix()
	var released store.BlobRow
	err = d.Repo.Tx(ctx, func(tx store.Repository) error {
		released = store.BlobRow{}
		if err := auth.HoldCaller(ctx, tx, sess, now); err != nil {
			return err
		}
		row, err := tx.GetBackup(ctx, sess.UserID, kindChunk, slot.device, slot.seq)
		if err != nil {
			return err
		}
		if err := tx.DeleteBackup(ctx, sess.UserID, kindChunk, slot.device, slot.seq); err != nil {
			return err
		}
		old, err := tx.GetBlob(ctx, row.BlobID)
		if errors.Is(err, store.ErrNotFound) {
			// No blobs row: the file, if any, is still removed after the commit.
			old = store.BlobRow{BlobID: row.BlobID, StorageRef: blob.StorageRef(d.Config.Blobs.Backend, row.BlobID)}
		} else if err != nil {
			return err
		}
		released, err = releaseBackupBytes(ctx, tx, old, now)
		return err
	})
	if errors.Is(err, store.ErrNotFound) {
		server.WriteError(w, server.Errorf(server.CodeNotFound, "no such chunk"))
		return
	}
	if err != nil {
		server.WriteError(w, d.storeError(r, err))
		return
	}
	if released.BlobID != nil {
		d.unlinkReplaced(ctx, released, now)
	}
	w.WriteHeader(http.StatusNoContent)
}
