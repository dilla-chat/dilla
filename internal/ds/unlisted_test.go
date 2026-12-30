package ds_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// countedLists counts the lists that are read, and answers for one user that it cannot.
type countedLists struct {
	ds.DeviceLists
	reads  atomic.Int64
	silent atomic.Pointer[id.ID]
	// after runs once, after the next read of any list.
	after func()
}

func (c *countedLists) Entries(ctx context.Context, v ds.DeviceListVerifier, user id.ID) ([]auth.ListedDevice, error) {
	c.reads.Add(1)
	if silent := c.silent.Load(); silent != nil && *silent == user {
		return nil, ds.ErrDeviceListUnavailable
	}
	entries, err := c.DeviceLists.Entries(ctx, v, user)
	if after := c.after; after != nil {
		c.after = nil
		after()
	}
	return entries, err
}

// countLists restarts the delivery service with countedLists.
func (h *dsHarness) countLists(t *testing.T) *countedLists {
	t.Helper()
	if err := h.ds.Shutdown(context.Background()); err != nil {
		t.Fatalf("Shutdown: %v", err)
	}
	lists := &countedLists{DeviceLists: ds.NewDeviceLists(h.repo, h.wasm)}
	d, err := ds.New(ds.Options{Store: h.repo, Wasm: h.wasm, Gateway: h.gw, Clock: h.clk, Keys: testInstanceKeys(t),
		Policy: ds.DefaultPolicy(), Channels: h.channels, ACL: h.acl, DeviceLists: lists})
	if err != nil {
		t.Fatalf("ds.New: %v", err)
	}
	t.Cleanup(func() { _ = d.Shutdown(context.Background()) })
	h.ds = d
	return lists
}

// unlistedRemoves runs a reconcile and answers which leaves the instance is removing.
func (h *dsHarness) unlistedRemoves(t *testing.T, groupID id.ID) (leaves []uint32) {
	t.Helper()
	if _, err := ds.ReconcileLeavesForTest(h.ds, context.Background()); err != nil {
		t.Fatalf("ReconcileLeaves: %v", err)
	}
	rows, err := h.repo.ListProposals(context.Background(), groupID, h.groupRow(t, groupID).Epoch, false)
	if err != nil {
		t.Fatalf("ListProposals: %v", err)
	}
	for _, r := range rows {
		leaves = append(leaves, *r.TargetLeaf)
	}
	return leaves
}

// listedGroup is the group of a DM of three, whose leaf 1 is enrolled as how says. One that is enrolUnlisted was listed
// at first, and its person's newer list names another device alone.
func (h *dsHarness) listedGroup(t *testing.T, how leafEnrolment) (*dsMessageGroup, []store.MemberRow) {
	t.Helper()
	f := registrationFixture(t)
	h.registrationChannel(t, 0, 0)
	g := h.seededGroup(t, "three-members", auth.Session{UserID: f.userID, DeviceID: f.deviceID, Scope: auth.ScopeEnrolled})
	h.enrolLeaves(t, g.id, func(leaf uint32) leafEnrolment {
		if leaf == 1 && how != enrolUnlisted {
			return how
		}
		return enrolHonest
	})
	members, err := h.repo.ListMembers(context.Background(), g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for _, m := range members {
		h.acl.allow(m.UserID)
	}
	if h.groupRow(t, g.id).CommunityID != nil {
		t.Fatal("the group of three is not a DM's any more")
	}
	if how == enrolUnlisted {
		m, other := members[1], id.New()
		blob := signedDeviceList(t, fixtureSSK(m.DeviceID), m.UserID, []listEntry{
			{DeviceID: other[:], DSKPub: bytes.Repeat([]byte{9}, 32), AddedAt: 2}})
		if err := h.repo.PutDeviceList(context.Background(), store.DeviceListRow{UserID: m.UserID, Version: 2, Blob: blob,
			SSKSignature: blob[len(blob)-64:], PrevHash: make([]byte, 32), Created: h.clk.Now().Unix()}); err != nil {
			t.Fatalf("PutDeviceList: %v", err)
		}
	}
	return g, members
}

// A group with many of them loses as many in one commit as it does ended leaves, and no Remove more until then.
func TestTheUnlistedDevicesOfOneCommitAreBounded(t *testing.T) {
	h := newDSHarness(t)
	g := h.group(t)
	owner, ssk, struck := id.New(), testSSK(0x5a), make([]uint32, 70)
	for i := range struck {
		struck[i] = 100 + uint32(i)
	}
	h.userWithSSK(t, owner, ssk)
	h.leavesOnlyOf(t, g, owner, struck...)
	members, err := h.repo.ListMembers(context.Background(), g.id)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for _, m := range members {
		h.acl.allow(m.UserID)
		if m.UserID == owner {
			h.account(t, owner, m.DeviceID)
		}
	}
	h.publishDeviceList(t, owner, signedDeviceList(t, ssk, owner, []listEntry{
		{DeviceID: bytes.Repeat([]byte{1}, 16), DSKPub: bytes.Repeat([]byte{9}, 32), AddedAt: 1}}))
	for _, when := range []string{"at once", "a minute later"} {
		if got := h.unlistedRemoves(t, g.id); len(got) != 64 {
			t.Errorf("%s: %d Removes, want 64", when, len(got))
		}
	}
}

// The leaf of a device that its person's newest list does not name as it is, is removed, by a delivery
// service that knows nothing of how it came in, and on purpose in a DM too, where it may be its person's last
// device: an ended leaf stays there, one that its own person struck does not. A list that is missing or cannot be read removes nobody.
func TestTheLeafOfAnUnlistedDeviceIsRemoved(t *testing.T) {
	for _, c := range []struct {
		name string
		how  leafEnrolment
		want []uint32
	}{
		{"listed", enrolHonest, nil},
		{"unlisted", enrolUnlisted, []uint32{1}},
		{"listed under another tier", enrolOtherTier, []uint32{1}},
		{"a device without a record", enrolNone, nil},
	} {
		t.Run(c.name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				g, _ := h.listedGroup(t, c.how)
				h.restartDS()
				if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, c.want) {
					t.Errorf("Removes of the leaves %v, want of %v", got, c.want)
				}
			})
		})
	}
	t.Run("no list", func(t *testing.T) {
		h := newDSHarness(t)
		g := h.group(t)
		s := h.memberSession(t, g.id, 1)
		h.account(t, s.UserID, s.DeviceID)
		if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
			t.Errorf("Removes of the leaves %v, want none", got)
		}
	})
}

// In a DM the last device of a person stays though its leaf has ended and somebody wants to join, but not when the
// person's own list no longer names it.
func TestInADMTheLastDeviceStaysUnlessItIsUnlisted(t *testing.T) {
	for _, c := range []struct {
		name string
		how  leafEnrolment
		want []uint32
	}{
		{"listed", enrolHonest, nil},
		{"unlisted", enrolUnlisted, []uint32{1}},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newDSHarness(t)
			g, _ := h.listedGroup(t, c.how)
			g.epoch = h.groupRow(t, g.id).Epoch
			h.sessions = map[id.ID]auth.Session{}
			other, joiner := h.connectable(t, g, 0), h.connectable(t, g, 2)
			h.later(20*time.Minute, other)
			ended := map[uint32]uint64{1: uint64(h.clk.Now().Add(-day).Unix())}
			h.wantsToJoin(t, g, joiner)
			for _, when := range []string{"at once", "a minute later"} {
				ds.SetLeafEndsForTest(h.ds, g.id, g.epoch, ended)
				h.unlistedRemoves(t, g.id)
				if got := h.endedRemoves(t, g); !slices.Equal(got, c.want) {
					t.Errorf("%s: Removes of the leaves %v, want of %v", when, got, c.want)
				}
				h.later(time.Minute, other)
			}
		})
	}
}

// A store that fails once, or a list that cannot be read now, is asked again at the next reconcile.
func TestTheRemoveOfAnUnlistedDeviceIsTriedAgain(t *testing.T) {
	t.Run("the store fails", func(t *testing.T) {
		h := newDSHarness(t)
		g, _ := h.listedGroup(t, enrolUnlisted)
		h.failNextTx("AppendHandshake")
		if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
			t.Fatalf("Removes of the leaves %v while the store fails", got)
		}
		if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, []uint32{1}) {
			t.Errorf("Removes of the leaves %v, want of leaf 1", got)
		}
	})
	t.Run("the list cannot be read", func(t *testing.T) {
		h := newDSHarness(t)
		g, members := h.listedGroup(t, enrolUnlisted)
		lists := h.countLists(t)
		lists.silent.Store(&members[1].UserID)
		if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
			t.Fatalf("Removes of the leaves %v without an answer", got)
		}
		lists.silent.Store(nil)
		if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, []uint32{1}) {
			t.Errorf("Removes of the leaves %v, want of leaf 1", got)
		}
	})
}

// When it cannot be read again whether a device is listed, its Remove waits for the next reconcile, and nobody else's
// does: a device that was removed from its account goes at once.
func TestAReadThatFailsPutsOffItsOwnRemoveAlone(t *testing.T) {
	h := newDSHarness(t)
	g, members := h.listedGroup(t, enrolUnlisted)
	if err := h.repo.RevokeDevice(context.Background(), members[2].DeviceID, h.clk.Now().Unix()); err != nil {
		t.Fatalf("RevokeDevice: %v", err)
	}
	lists := h.countLists(t)
	var after func(reads int) func()
	after = func(reads int) func() {
		if reads == 0 {
			return func() { h.repo.failNext("GetDeviceList") }
		}
		return func() { lists.after = after(reads - 1) }
	}
	lists.after = after(len(members)) // each list once, and then the one that is read again
	if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, []uint32{2}) {
		t.Fatalf("Removes of the leaves %v, want of leaf 2 alone", got)
	}
	if lists.after != nil {
		t.Fatal("no list was read again")
	}
	if got := h.unlistedRemoves(t, g.id); len(got) != 2 || !slices.Contains(got, 1) {
		t.Errorf("a reconcile later: Removes of the leaves %v, want of leaf 1 too", got)
	}
}

// groupBefore puts a group of the members before all others in a reconcile. It has rows only, and no state.
func (h *dsHarness) groupBefore(t *testing.T, members ...store.MemberRow) {
	t.Helper()
	first := id.ID{15: 1}
	for i := range members {
		members[i].GroupID, members[i].LeafIndex = first, uint32(i)
	}
	if err := errors.Join(h.repo.CreateGroup(context.Background(), store.GroupRow{GroupID: first, Binding: []byte{0xf6},
		TargetID: id.New(), Ciphersuite: 1, Created: h.clk.Now().Unix()}),
		h.repo.ReplaceMembers(context.Background(), first, 0, members)); err != nil {
		t.Fatalf("the first group: %v", err)
	}
}

// A device that is listed while the reconcile runs is not judged by the list that was read for an earlier group.
func TestADeviceListedDuringTheReconcileStays(t *testing.T) {
	h := newDSHarness(t)
	g, members := h.listedGroup(t, enrolUnlisted)
	h.groupBefore(t, members[1])
	lists := h.countLists(t)
	lists.after = func() { h.publishNewer(t, members[1], members[1].DeviceID[:]) }
	if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
		t.Errorf("Removes of the leaves %v, want none", got)
	}
	if lists.after != nil {
		t.Fatal("no list was read")
	}
}

// A device that a list from before the rule does not name, but that still has an enrolled session, may be in use: it
// is only counted, until that session has ended. Its pending session does not count, and no session does once a newer
// list leaves the device out.
func TestAnUnlistedDeviceInUseSinceBeforeKeepsItsLeaf(t *testing.T) {
	for _, struck := range []bool{false, true} {
		t.Run(fmt.Sprintf("struck since %t", struck), func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				g, members := h.listedGroup(t, enrolUnlisted)
				m := members[1]
				h.clk.Advance(time.Second) // the list is older than the first reconcile
				for scope, good := range map[auth.Scope]time.Duration{auth.ScopePending: 90 * day, auth.ScopeEnrolled: 36 * time.Hour} {
					hash, end := sha256.Sum256([]byte{byte(scope)}), h.clk.Now().Add(good).Unix()
					if err := h.repo.CreateSession(context.Background(), store.SessionRow{TokenHash: hash[:], DeviceID: m.DeviceID,
						UserID: m.UserID, Scope: uint8(scope), Created: h.clk.Now().Unix(), Expires: end, IdleExpires: end}); err != nil {
						t.Fatalf("CreateSession: %v", err)
					}
				}
				if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
					t.Fatalf("Removes of the leaves %v, want none while the session lasts", got)
				}
				h.clk.Advance(day)
				h.restartDS()
				want := []uint32(nil)
				if struck {
					h.publishNewer(t, m, bytes.Repeat([]byte{8}, 16))
					want = []uint32{1}
				}
				if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, want) {
					t.Fatalf("a day later: Removes of the leaves %v, want of %v", got, want)
				}
				h.clk.Advance(day)
				if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, []uint32{1}) {
					t.Errorf("Removes of the leaves %v once the session has ended, want of leaf 1", got)
				}
			})
		})
	}
}

// publishNewer stores a third list of the member's person, which names one device under the member's key.
func (h *dsHarness) publishNewer(t *testing.T, m store.MemberRow, device []byte) {
	t.Helper()
	row, err := h.repo.GetDevice(context.Background(), m.DeviceID)
	if err != nil {
		t.Fatalf("GetDevice: %v", err)
	}
	blob := signedDeviceList(t, fixtureSSK(m.DeviceID), m.UserID, []listEntry{{DeviceID: device, DSKPub: row.DSKPub, AddedAt: 3}})
	if err := h.repo.PutDeviceList(context.Background(), store.DeviceListRow{UserID: m.UserID, Version: 3, Blob: blob,
		SSKSignature: blob[len(blob)-64:], PrevHash: make([]byte, 32), Created: h.clk.Now().Unix()}); err != nil {
		t.Fatalf("PutDeviceList: %v", err)
	}
}

// A group that is due every day and large enough to use up a sweep's reads does not keep those behind it from
// their turn.
func TestEveryGroupsListsAreReadInTheirTurn(t *testing.T) {
	h := newDSHarness(t)
	g, _ := h.listedGroup(t, enrolUnlisted)
	many := make([]store.MemberRow, 201)
	for i := range many {
		many[i] = store.MemberRow{UserID: id.New(), DeviceID: id.New(), SignatureKey: bytes.Repeat([]byte{4}, 32)}
		h.account(t, many[i].UserID, many[i].DeviceID)
	}
	h.groupBefore(t, many...)
	if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
		t.Fatalf("Removes of the leaves %v: the first group did not use up the reads", got)
	}
	h.clk.Advance(day)
	if got := h.unlistedRemoves(t, g.id); !slices.Equal(got, []uint32{1}) {
		t.Errorf("Removes of the leaves %v when both groups are due, want of leaf 1", got)
	}
}

// The lists of a group's members are read once a day, and that of a member that is new at once.
func TestTheListsAreNotReadEveryMinute(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	g, members := h.listedGroup(t, enrolHonest)
	lists := h.countLists(t)
	reads := func() int64 {
		t.Helper()
		before := lists.reads.Load()
		if got := h.unlistedRemoves(t, g.id); len(got) != 0 {
			t.Fatalf("Removes of the leaves %v, want none", got)
		}
		return lists.reads.Load() - before
	}
	people := map[id.ID]bool{}
	for _, m := range members {
		people[m.UserID] = true
	}
	if n := reads(); n != int64(len(people)) {
		t.Errorf("at first %d lists were read, want one for each of %d people", n, len(people))
	}
	if n := reads(); n != 0 {
		t.Errorf("a minute later %d lists were read, want none", n)
	}
	row := h.groupRow(t, g.id)
	members[2].AddedEpoch = row.Epoch + 1
	if err := errors.Join(h.repo.ReplaceMembers(ctx, g.id, row.Epoch+1, members),
		h.repo.PutGroupState(ctx, g.id, row.Epoch+1, row.PublicGroupState, []byte{1}, row.TreeHash)); err != nil {
		t.Fatalf("the next epoch: %v", err)
	}
	if n := reads(); n != 1 {
		t.Errorf("after a commit %d lists were read, want the new member's", n)
	}
	h.clk.Advance(24 * time.Hour)
	if n := reads(); n != int64(len(people)) {
		t.Errorf("a day later %d lists were read, want one for each of %d people", n, len(people))
	}
}
