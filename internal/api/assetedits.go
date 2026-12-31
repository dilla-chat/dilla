package api

import (
	"context"
	"errors"
	"net/http"
	"sync"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// The edits of a community's sounds (protocol/04 § Asset edit, protocol/09 § Server assets): one sealed name and
// icon per confirmed reference. The instance cannot read an edit; it decides who may write one and orders them.

const (
	// assetEditMaxSealed is the most sealed bytes one edit may hold; a client seals 284.
	assetEditMaxSealed = 512
	// assetEditMaxBody is above the largest legal body, so sealed bytes a little over the cap are read and named.
	assetEditMaxBody = 1024
	// Per user a bucket of assetEditBurst edit requests, filled in assetEditWindowMs: one back every 3 s. A
	// request spends one whatever it is answered.
	assetEditBurst    = 20
	assetEditWindowMs = 60_000
)

// editMeter is the per-user budget of edit requests, over the sound gate's token buckets.
type editMeter struct {
	mu      sync.Mutex
	buckets soundBuckets
}

func (m *editMeter) take(user id.ID, nowMs int64) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if ok, retryMs := m.buckets.take(user, nowMs); !ok {
		return server.RateLimited(retryMs)
	}
	return nil
}

// editBody is [base_rev(uint), sealed(bstr)]; a null base_rev is no 0.
type editBody struct {
	_      struct{} `cbor:",toarray"`
	Base   *uint64
	Sealed []byte
}

func readEdit(w http.ResponseWriter, r *http.Request) (base uint64, sealed []byte, err error) {
	var body editBody
	if err := server.DecodeBody(w, r, assetEditMaxBody, &body); err != nil {
		return 0, nil, err
	}
	switch {
	case body.Base == nil || len(body.Sealed) == 0:
		return 0, nil, server.Errorf(server.CodeInvalidRequest, "an edit is [base_rev, sealed]")
	case len(body.Sealed) > assetEditMaxSealed:
		return 0, nil, server.Errorf(server.CodeTooLarge, "at most %d sealed bytes", assetEditMaxSealed)
	}
	return *body.Base, body.Sealed, nil
}

// edit is PUT /v1/communities/{id}/assets/{blob_id}/edit: `[base_rev, sealed]` in, `200 [base_rev + 1]` out. A
// confirmed sound's uploader or a manage_sounds holder writes it, not under a timeout; 409 E_CONFLICT when
// base_rev is not the stored one. A missing reference is 404 before the caller's right is judged. An accepted
// edit writes the kind's audit row, naming the actor and the uploader and no id, and sends op 54.
func (a *Assets) edit(w http.ResponseWriter, r *http.Request) {
	const route = "edit"
	s, cid, blobID, _, err := a.target(r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	if err := a.edits.take(s.UserID, a.clk.Now().UnixMilli()); err != nil {
		a.fail(w, r, route, err)
		return
	}
	base, sealed, err := readEdit(w, r)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	ctx := r.Context()
	var rev uint64
	err = a.repo.Tx(ctx, func(tx store.Repository) error {
		// The community's lock, then the blob's, in delete's order: the reference, the caller's right and the
		// stored rev hold until the write, against another edit, a delete, a purge and a demotion.
		if err := tx.LockCommunity(ctx, cid); err != nil {
			return notFound(err)
		}
		bits, err := assetMemberBits(ctx, tx, cid, s.UserID)
		if err != nil {
			return err
		}
		if err := tx.LockBlob(ctx, blobID[:]); err != nil {
			return err
		}
		ref, err := editableRef(ctx, tx, cid, blobID)
		if err != nil {
			return err
		}
		if !mayChange(ref, s.UserID, bits) {
			return server.Errorf(server.CodeForbidden, "missing permission")
		}
		// Read under the locks: a slow body or a wait for the lock does not date an edit back to before its
		// device's revocation, and edited_at follows rev.
		now := a.clk.Now()
		if err := requireNotTimedOut(ctx, tx, cid, s.UserID, now.Unix()); err != nil {
			return err
		}
		if err := requireCommunityWire(ctx, tx, s.WireVersion, &cid); err != nil {
			return err
		}
		rev, err = tx.PutAssetEdit(ctx, store.AssetEdit{
			Community: cid, Blob: blobID, EditorUser: s.UserID, EditorDevice: s.DeviceID,
			EditedAt: now.UnixMilli(), Sealed: sealed,
		}, base)
		if errors.Is(err, store.ErrConflict) {
			return server.Errorf(server.CodeConflict, "another edit came first")
		}
		if err != nil {
			return err
		}
		return tx.Audit(ctx, store.AuditRow{Actor: &s.UserID, Action: assetKinds[ref.Kind].EditAudit,
			Target: ref.UploaderUser.String(), At: now.Unix()})
	})
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	a.notify.Changed(afterCommit(r), cid)
	if err := server.EncodeBody(w, http.StatusOK, []any{rev}); err != nil {
		a.log.Warn(a.msg, "route", route, "err_code", "encode")
	}
}

// editableRef is the community's confirmed reference to the blob, of a kind that has edits.
func editableRef(ctx context.Context, repo store.Repository, cid id.ID, blobID [32]byte) (store.CommunityBlobRef, error) {
	ref, err := repo.GetCommunityBlobRef(ctx, cid, blobID)
	if err != nil {
		return ref, notFound(err)
	}
	if ref.ConfirmedAt == nil {
		return ref, notFound(store.ErrNotFound)
	}
	return ref, requireEdits(assetKinds[ref.Kind])
}

func requireEdits(k assetKind) error {
	if k.EditAudit == "" {
		return server.Errorf(server.CodeInvalidRequest, "this asset kind has no edits")
	}
	return nil
}

// listEdits is GET /v1/communities/{id}/asset-edits?kind=0: `[[blob_id, rev, editor_user, editor_device,
// edited_ts, sealed]]` by blob_id, for a member that is not a Bot.
func (a *Assets) listEdits(w http.ResponseWriter, r *http.Request) {
	const route = "edits"
	cid, kind, k, err := a.listTarget(r)
	if err == nil {
		err = requireEdits(k)
	}
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	edits, err := a.repo.ListAssetEdits(r.Context(), cid, kind)
	if err != nil {
		a.fail(w, r, route, err)
		return
	}
	out := make([]any, 0, len(edits))
	for _, e := range edits {
		// Seconds, as a reference's created_ts: receivers compare it with the device lists' times.
		out = append(out, []any{e.Blob[:], e.Rev, e.EditorUser, e.EditorDevice, uint64(max(e.EditedAt, 0)) / 1000, e.Sealed})
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		a.log.Warn(a.msg, "route", route, "err_code", "encode")
	}
}
