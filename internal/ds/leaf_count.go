package ds

import (
	"context"
	"errors"
	"sync"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// leafCountPage is how many groups countUnacceptedLeaves reads on one sweep.
const leafCountPage = 8

// leafCount is the walk of countUnacceptedLeaves.
type leafCount struct {
	mu             sync.Mutex
	after          id.ID
	done           bool
	groups, leaves int
	broken, nodes  int
}

// countUnacceptedLeaves walks the open groups once after each start, a page a sweep, and counts the
// leaves a client would not accept (checkLeafCredential, auth.ListedForClients) and the tree nodes that no
// commit can use (mlswasi.PublicGroup.BrokenNodes). It removes nothing: the host is told how many
// there are, and nothing about whose.
func (d *DS) countUnacceptedLeaves(ctx context.Context) {
	c := &d.leafCount
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.done {
		return
	}
	groups, err := d.opts.Store.ListOpenGroups(ctx, c.after, leafCountPage)
	if err != nil {
		d.log().Error("counting the leaves that clients do not accept failed", "err", err)
		return
	}
	for _, g := range groups {
		if isGovernedGroupKind(g.Kind) && !g.EpochUnknown {
			n, nodes, err := d.unacceptedLeaves(ctx, g.GroupID)
			if ctx.Err() != nil {
				return // this group and the rest are read on the next sweep
			}
			if err != nil {
				d.log().Error("counting the leaves that clients do not accept failed for one group", "err", err)
			}
			if n > 0 {
				c.groups++
				c.leaves += n
			}
			if nodes > 0 {
				c.broken++
				c.nodes += nodes
			}
		}
		c.after = g.GroupID
	}
	if len(groups) == leafCountPage {
		return
	}
	c.done = true
	if c.leaves > 0 {
		d.log().Warn("some groups hold devices that clients do not accept; messages in them may not send until those devices are removed",
			"groups", c.groups, "devices", c.leaves)
	}
	if c.nodes > 0 {
		d.log().Warn("some groups hold keys that no commit can use; messages in them may not send",
			"groups", c.broken, "keys", c.nodes)
	}
}

// unacceptedLeaves counts both in one group. A device that is revoked or quarantined is left out: its
// removal is already owed (reconcileLeaves).
func (d *DS) unacceptedLeaves(ctx context.Context, groupID id.ID) (n, nodes int, err error) {
	blob, err := d.storedState(ctx, groupID)
	if err != nil {
		return 0, 0, err
	}
	var members []mlswasi.Member
	err = d.withGuest(ctx, func(inst *mlswasi.Instance) (err error) {
		members, nodes, err = countedGroup(ctx, inst, groupID, blob)
		return err
	})
	if err != nil {
		return 0, 0, err
	}
	lists := map[id.ID][]auth.ListedDevice{}
	for _, m := range members {
		ok, err := d.leafAccepted(ctx, guestByQuestion{d}, m, lists)
		if err != nil {
			return n, nodes, err
		}
		if !ok {
			n++
		}
	}
	return n, nodes, nil
}

// guestByQuestion takes a guest for each question and gives it back, so that nobody waits for one while the store is
// read.
type guestByQuestion struct{ d *DS }

func (g guestByQuestion) VerifyCredential(ctx context.Context, credential, dskPub []byte) (info mlswasi.CredentialInfo, err error) {
	err = g.d.withGuest(ctx, func(inst *mlswasi.Instance) (err error) {
		info, err = inst.VerifyCredential(ctx, credential, dskPub)
		return err
	})
	return info, err
}

func (g guestByQuestion) DeviceListEntries(ctx context.Context, list, sskPub, userID []byte) (entries []mlswasi.DeviceListEntry, err error) {
	err = g.d.withGuest(ctx, func(inst *mlswasi.Instance) (err error) {
		entries, err = inst.DeviceListEntries(ctx, list, sskPub, userID)
		return err
	})
	return entries, err
}

// countedGroup reads the group's leaves and its broken nodes from a copy of its stored state. A large group takes
// 0.4 s, for which its commits and messages do not wait.
func countedGroup(ctx context.Context, inst *mlswasi.Instance, groupID id.ID, blob []byte) (members []mlswasi.Member, nodes int, err error) {
	g, err := inst.PublicGroupImport(ctx, blob, groupID[:])
	if err != nil {
		return nil, 0, err
	}
	defer func() { err = errors.Join(err, g.Close(ctx)) }()
	state, err := g.State(ctx)
	if err != nil {
		return nil, 0, err
	}
	nodes, err = g.BrokenNodes(ctx)
	return state.Members, nodes, err
}

// leafAccepted is both halves of the question for one member. lists keeps each user's entries, nil for
// a user whose lists no client would take.
func (d *DS) leafAccepted(ctx context.Context, v LeafVerifier, m mlswasi.Member, lists map[id.ID][]auth.ListedDevice) (bool, error) {
	deviceID, _, err := decodeCredentialIdentity(m.CredentialIdentity)
	if err != nil {
		return false, nil //nolint:nilerr // an undecodable credential is the answer, not a failure
	}
	device, err := d.opts.Store.GetDevice(ctx, deviceID)
	if errors.Is(err, store.ErrNotFound) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if device.RevokedAt != nil || device.QuarantinedAt != nil {
		return true, nil
	}
	if err := checkLeafCredential(ctx, d.opts.Store, v, device, m.CredentialIdentity, m.SignatureKey); err != nil {
		if errors.Is(err, errLeafRefused) {
			return false, nil
		}
		return false, err
	}
	entries, seen := lists[device.UserID]
	if !seen {
		entries, err = d.listEntries(ctx, v, device.UserID)
		if err != nil && !errors.Is(err, errLeafRefused) && !errors.Is(err, ErrNoDeviceList) && !coreRefused(err) {
			return false, err
		}
		lists[device.UserID] = entries
	}
	return auth.ListedForClients(entries, device.ID, device.DSKPub, device.Tier), nil
}
