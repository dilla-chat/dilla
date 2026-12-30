package api

import (
	"bytes"
	"context"
	"errors"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// A client walks a user's whole list history and takes at most 1,024 lists and 4 MiB of it
// (core/dilla-core client/trust.rs). A list is stored while the history stays under these, which leave
// room for the rest of a client's answer; one that only revokes is always stored.
const (
	maxListHistoryVersions = 1_000
	maxListHistoryBytes    = 3 << 20
)

// refuseRepeatedDevice refuses a list that names one device twice: which entry counts must not be a
// question (protocol/03 § Signed device list).
func refuseRepeatedDevice(entries []mlswasi.DeviceListEntry) error {
	seen := make(map[string]bool, len(entries))
	for _, e := range entries {
		if seen[string(e.DeviceID)] {
			return server.Errorf(server.CodeInvalidRequest, "a device list names each device once")
		}
		seen[string(e.DeviceID)] = true
	}
	return nil
}

// checkListAdds is what a list must satisfy that does more than revoke devices of newest (nil for a
// user's first list): each live entry has the tier of its device, and the history keeps room for a
// client to read it and for one more list per live device, so a user can always revoke each of them.
func checkListAdds(ctx context.Context, tx store.Repository, userID id.ID, blob []byte, entries []mlswasi.DeviceListEntry, newest []byte) error {
	if only, err := onlyRevokes(entries, newest); err != nil || only {
		return err
	}
	live := int64(0)
	for _, e := range entries {
		if e.Revoked || len(e.DeviceID) != id.Size {
			continue
		}
		live++
		device, err := tx.GetDevice(ctx, id.ID(e.DeviceID))
		if errors.Is(err, store.ErrNotFound) {
			continue // listed before it enrols: a registration under another tier is then not listed
		}
		if err != nil {
			return err
		}
		if device.UserID == userID && device.Tier != e.Tier {
			return server.Errorf(server.CodeInvalidRequest, "a device list gives a device another tier than it registered with")
		}
	}
	size, err := tx.DeviceListHistorySize(ctx, userID)
	if err != nil {
		return err
	}
	if size.Versions+1+live > maxListHistoryVersions || size.Bytes+(1+live)*int64(len(blob)) > maxListHistoryBytes {
		return server.Errorf(server.CodeInvalidRequest, "the device list history is full: devices can only be revoked")
	}
	return nil
}

// onlyRevokes reports whether entries are newest's own, in its order, with at least one more revoked and
// none restored.
func onlyRevokes(entries []mlswasi.DeviceListEntry, newest []byte) (bool, error) {
	if newest == nil {
		return false, nil
	}
	before, err := signedListEntries(newest)
	if err != nil {
		return false, err
	}
	if len(before) != len(entries) {
		return false, nil
	}
	revoked := false
	for i, e := range entries {
		was := before[i]
		if !bytes.Equal(e.DeviceID, was.DeviceID) || !bytes.Equal(e.DSKPub, was.DSKPub) || uint64(e.Tier) != was.Tier ||
			(was.RevokedAt != nil && !e.Revoked) {
			return false, nil
		}
		revoked = revoked || (e.Revoked && was.RevokedAt == nil)
	}
	return revoked, nil
}
