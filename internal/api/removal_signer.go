package api

import (
	"bytes"
	"context"
	"errors"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// signedListEntry is one entry of a signed device list (protocol/03 § Device list).
type signedListEntry struct {
	_         struct{} `cbor:",toarray"`
	DeviceID  []byte
	DSKPub    []byte
	Tier      uint64
	AddedAt   uint64
	RevokedAt *uint64
}

var errStoredDeviceList = errors.New("api: a stored device list does not decode")

// requireListedSigner refuses a removal accepted at `at` that members' clients would refuse for its signer
// (core/dilla-core/src/client/removals.rs verify_entry_with_list, the same comparisons). They judge it by the newest
// signed list, not by the device's row: the first entry that names the device must carry the key it signed with, be
// added no later than `at`, and be revoked later than `at` or not at all. A client that cannot verify an
// entry only hides its message and says that it could not check who removed it (protocol/10), and older clients read
// the channel no more, so an entry that is known to fail must not reach the feed.
func requireListedSigner(ctx context.Context, repo store.Repository, device store.DeviceRow, at uint64) error {
	refused := server.Errorf(server.CodeInvalidRequest, "the signed device list does not name this device as valid now")
	head, err := repo.GetDeviceList(ctx, device.UserID)
	if errors.Is(err, store.ErrNotFound) {
		return refused
	} else if err != nil {
		return err
	}
	entries, err := signedListEntries(head.Blob)
	if err != nil {
		return err
	}
	for _, e := range entries {
		if !bytes.Equal(e.DeviceID, device.ID[:]) {
			continue
		}
		if !bytes.Equal(e.DSKPub, device.DSKPub) || e.AddedAt > at || (e.RevokedAt != nil && at >= *e.RevokedAt) {
			return refused
		}
		return nil
	}
	return refused
}

// signedListEntries decodes the entries of a stored list. The list was verified when it was stored (PutDeviceList).
func signedListEntries(blob []byte) ([]signedListEntry, error) {
	var outer []cbor.RawMessage
	if err := cborx.Unmarshal(blob, &outer); err != nil || len(outer) != 6 {
		return nil, errStoredDeviceList
	}
	var entries []signedListEntry
	if err := cborx.Unmarshal(outer[4], &entries); err != nil {
		return nil, errStoredDeviceList
	}
	return entries, nil
}
