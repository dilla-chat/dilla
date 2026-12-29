package ds

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// LeafVerifier is the guest a leaf is judged in: the caller's own, for the reason DeviceLists.Entries
// gives. *mlswasi.Instance and *mlswasi.PublicGroup both satisfy it.
type LeafVerifier interface {
	DeviceListVerifier
	VerifyCredential(ctx context.Context, credential, dskPub []byte) (mlswasi.CredentialInfo, error)
}

// What a client takes of one user's list history (core/dilla-core client/trust.rs): at most 1,024 lists
// and 4 MiB of answer, a row of which carries less than listRowOverhead bytes besides its blob.
const (
	maxClientListVersions = 1_024
	maxClientListBytes    = 4 << 20
	listRowOverhead       = 256
)

// errLeafRefused is the refusal of a leaf that no client would accept.
var errLeafRefused = errors.New("clients do not accept this leaf")

// checkLeafCredential asks what every client asks of a leaf's credential (protocol/03 § Credential): its
// signatures verify under the leaf's key, by the clients' own function in the guest, and it names the
// device, its user and its tier, under the identity keys the account registered. The instance takes
// only a leaf that passes, wherever one comes in: a published KeyPackage, one about to be proposed, an
// Add a commit applies, the leaf an external commit creates, a registered group's one leaf and a
// reseeded tree. The device list is the other half: auth.ListedForClients compares the device's tier too.
//
// A refusal is errLeafRefused; any other error says that the question could not be answered.
func checkLeafCredential(ctx context.Context, repo store.Repository, v LeafVerifier, device store.DeviceRow, credential, leafKey []byte) error {
	if !leafKeyIsRegistered(device, leafKey) {
		return fmt.Errorf("%w: the leaf's key is not the device's registered key", errLeafRefused)
	}
	info, err := v.VerifyCredential(ctx, credential, leafKey)
	if err != nil {
		if coreRefused(err) {
			return fmt.Errorf("%w: the credential does not verify", errLeafRefused)
		}
		return err
	}
	if info.DeviceID != device.ID || info.UserID != device.UserID || info.Tier != device.Tier {
		return fmt.Errorf("%w: the credential names another device, user or tier", errLeafRefused)
	}
	user, err := repo.GetUser(ctx, device.UserID)
	if errors.Is(err, store.ErrNotFound) {
		return fmt.Errorf("%w: the account is unknown to this instance", errLeafRefused)
	}
	if err != nil {
		return fmt.Errorf("%w: the leaf's user: %w", ErrDeviceListUnavailable, err)
	}
	if !bytes.Equal(info.UMKPub[:], user.UMKPub) || !bytes.Equal(info.SSKPub[:], user.SSKPub) ||
		!bytes.Equal(info.SigUMKSSK[:], user.SigUMKSSK) {
		return fmt.Errorf("%w: the credential is not under the account's identity keys", errLeafRefused)
	}
	return nil
}

// checkKeyPackageOf refuses a KeyPackage that is not one the device's user's clients would build for it:
// it must be valid, name the device and its user, be keyed by the device's registered key and carry a
// credential that checkCredentialKind and checkLeafCredential take.
func (d *DS) checkKeyPackageOf(ctx context.Context, inst *mlswasi.Instance, device store.DeviceRow, blob []byte) error {
	info, err := inst.ValidateKeyPackage(ctx, blob)
	if coreRefused(err) {
		return fmt.Errorf("%w: the KeyPackage does not validate", errLeafRefused)
	}
	if err != nil {
		return err
	}
	if !bytes.Equal(info.DeviceID, device.ID[:]) || !bytes.Equal(info.UserID, device.UserID[:]) {
		return fmt.Errorf("%w: the KeyPackage names another device", errLeafRefused)
	}
	err = checkCredentialKind(ctx, d.opts.Store, device.UserID, info.Credential)
	if errors.Is(err, errCredentialKind) {
		return fmt.Errorf("%w: the credential is of another kind of account", errLeafRefused)
	}
	if err != nil {
		return err
	}
	return checkLeafCredential(ctx, d.opts.Store, inst, device, info.Credential, info.SignatureKey)
}

// coreRefused reports whether err is the core's own answer about the bytes it was given. An E_ABI_ code
// is none: the request or the guest was wrong. The core therefore answers every way in which a member's
// KeyPackage, credential or device list can fail with a code of the protocol.
func coreRefused(err error) bool {
	var refusal *mlswasi.ABIError
	if errors.As(err, &refusal) {
		return !strings.HasPrefix(refusal.Code, "E_ABI_")
	}
	return errors.Is(err, mlswasi.ErrCredentialInput)
}

// withGuest runs fn, which asks about one member's data, in an instance of its own.
func (d *DS) withGuest(ctx context.Context, fn func(*mlswasi.Instance) error) error {
	return askTwice(ctx, func() error {
		inst, err := d.opts.Wasm.Acquire(ctx)
		if err != nil {
			return err
		}
		defer inst.Release()
		return fn(inst)
	})
}

// askTwice asks a question about one member's data again when the guest traps on it, which leaves the
// second try a fresh instance. Data the guest traps on twice is refused: it is the data, and nobody
// else's question may wait for it.
func askTwice(ctx context.Context, ask func() error) error {
	err := ask()
	if trapped(ctx, err) {
		err = ask()
	}
	if trapped(ctx, err) {
		return fmt.Errorf("%w: the core cannot read it", errLeafRefused)
	}
	return err
}

// trapped reports a trap of the guest's own, not one of a call whose caller has gone.
func trapped(ctx context.Context, err error) bool {
	return errors.Is(err, mlswasi.ErrTrap) && ctx.Err() == nil
}

// listAsks is for whom checkListAgrees asks.
type listAsks uint8

const (
	ofNewcomer listAsks = iota // a device that its user's list may not name yet
	ofMember                   // one with a leaf, which takes a new one: only a list from before the rule may leave it out
	ofReplayed                 // the leaf of a commit that is replayed
)

// checkListAgrees refuses a leaf of a device that its user's newest list names otherwise: revoked, or
// under another key or tier. A device whose user has no list yet passes. So does one that the list does not name,
// if it is a newcomer, for a device reaches some places before the list that names it (protocol/03 § Pairing), or a
// member in use since before leaves were judged by the list (unlisted.go). In a
// replayed commit it passes too, and with it a revocation and a long history: the list describes now and the commit
// then, and the instance removes the leaf of such a device itself.
func (d *DS) checkListAgrees(ctx context.Context, v DeviceListVerifier, device store.DeviceRow, asks listAsks) error {
	read := d.listEntries
	if asks == ofReplayed {
		read = d.opts.DeviceLists.Entries
	}
	entries, err := read(ctx, v, device.UserID)
	if errors.Is(err, ErrNoDeviceList) {
		return nil
	}
	if err != nil {
		if coreRefused(err) {
			return fmt.Errorf("%w: the user's device list does not verify", errLeafRefused)
		}
		return err
	}
	e, named := auth.EntryOf(entries, device.ID)
	if !named && asks == ofMember {
		if used, err := d.inUseSinceBefore(ctx, device); used || err != nil {
			return err
		}
		return fmt.Errorf("%w: the user's device list does not name the device", errLeafRefused)
	}
	if named && ((e.Revoked && asks != ofReplayed) || e.Tier != device.Tier || !bytes.Equal(e.DSKPub, device.DSKPub)) {
		return fmt.Errorf("%w: the user's device list names the device otherwise", errLeafRefused)
	}
	return nil
}

// listEntries is DeviceLists.Entries for a leaf that a group's members will have to judge: a history
// longer than a client reads is a refusal, since no client could find the device in it.
func (d *DS) listEntries(ctx context.Context, v DeviceListVerifier, userID id.ID) ([]auth.ListedDevice, error) {
	size, err := d.opts.Store.DeviceListHistorySize(ctx, userID)
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrDeviceListUnavailable, err)
	}
	if size.Versions > maxClientListVersions || size.Bytes+size.Versions*listRowOverhead > maxClientListBytes {
		return nil, fmt.Errorf("%w: the user's device list history is longer than a client reads", errLeafRefused)
	}
	return d.opts.DeviceLists.Entries(ctx, v, userID)
}

// leafVerdict maps a leaf check's answer to the caller's refusal, as credentialKindVerdict does.
func leafVerdict(err error, refuse func(string) error) error {
	if errors.Is(err, errLeafRefused) {
		return refuse(err.Error())
	}
	return err
}
