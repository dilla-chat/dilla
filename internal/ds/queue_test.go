package ds_test

// queue_test.go: what the instance queues for a group is what the group's members can commit
// (judgeNewProposal, judgeOutstanding).

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"errors"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// enrolSpec enrols a package's device and its user, with an honest account and list.
func (h *dsHarness) enrolSpec(t *testing.T, s dstest.KeyPackageSpec) {
	t.Helper()
	h.enrolSubject(t, leafSubject{device: s.Device, user: s.User, key: s.DSKPub(), umkPub: s.Identity.UMKPub,
		sigUMKSSK: s.Identity.SigUMKSSK, ssk: s.Identity.SSK,
		entries: []listEntry{{DeviceID: s.Device[:], DSKPub: s.DSKPub(), AddedAt: 1}}})
}

// memberEncryptionKey is a member's HPKE key, which stands before its signature key in the public tree.
func memberEncryptionKey(t *testing.T, h *dsHarness, groupID id.ID, leaf uint32) []byte {
	t.Helper()
	tree := dsFixture(t).ratchetTree
	at := bytes.Index(tree, append([]byte{32}, h.memberLeafKey(t, groupID, leaf)...))
	if at < 33 || tree[at-33] != 32 {
		t.Fatal("the member's leaf is not where the tree should have it")
	}
	return bytes.Clone(tree[at-32 : at])
}

// queueCase is a KeyPackage of an honest device, changed. refuse is what the group's members cannot
// commit; alone says that the package needs no other to be refused, so it is refused at publish too.
type queueCase struct {
	name          string
	change        func(s *dstest.KeyPackageSpec, first dstest.KeyPackageSpec, memberKey []byte)
	refuse, alone bool
	// shared says that it is the first package's Add, and not a member, that it cannot stand beside.
	shared bool
}

var queueCases = []queueCase{
	{name: "an honest package", change: func(*dstest.KeyPackageSpec, dstest.KeyPackageSpec, []byte) {}},
	{name: "no last_resort in the capabilities", change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Extensions = []uint16{0xf001}
	}},
	{name: "capabilities without the suite", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Suites = []uint16{2, 3}
	}},
	{name: "capabilities without MLS 1.0", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Versions = []uint16{2}
	}},
	{name: "capabilities without basic credentials", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Credentials = []uint16{2}
	}},
	{name: "capabilities without dilla_binding", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Extensions = []uint16{10}
	}},
	{name: "another suite", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.Suite = 3
	}},
	{name: "an init key nobody can encrypt to", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.InitKey = make([]byte, 32)
	}},
	{name: "an encryption key nobody can encrypt to", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.EncryptionKey = append([]byte{1}, make([]byte, 31)...)
	}},
	{name: "an encryption key of 31 bytes", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.EncryptionKey = s.EncryptionKey[:31]
	}},
	{name: "one key for both", refuse: true, alone: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, _ []byte) {
		s.InitKey = s.EncryptionKey
	}},
	{name: "a member's encryption key", refuse: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, member []byte) {
		s.EncryptionKey = member
	}},
	{name: "a member's encryption key as init key", refuse: true, change: func(s *dstest.KeyPackageSpec, _ dstest.KeyPackageSpec, member []byte) {
		s.InitKey = member
	}},
	{name: "the encryption key of the one before", refuse: true, shared: true, change: func(s *dstest.KeyPackageSpec, first dstest.KeyPackageSpec, _ []byte) {
		s.EncryptionKey = first.EncryptionKey
	}},
	{name: "the init key of the one before", refuse: true, shared: true, change: func(s *dstest.KeyPackageSpec, first dstest.KeyPackageSpec, _ []byte) {
		s.InitKey = first.InitKey
	}},
	{name: "the init key of the one before as encryption key", refuse: true, shared: true, change: func(s *dstest.KeyPackageSpec, first dstest.KeyPackageSpec, _ []byte) {
		s.EncryptionKey = first.InitKey
	}},
	{name: "the device key of the one before", refuse: true, shared: true, change: func(s *dstest.KeyPackageSpec, first dstest.KeyPackageSpec, _ []byte) {
		s.DSK = first.DSK
	}},
}

func (h *dsHarness) liveAddOf(t *testing.T, groupID, device id.ID) *store.ProposalRow {
	t.Helper()
	for _, r := range h.proposals(t, groupID, false) {
		if r.TargetDevice != nil && *r.TargetDevice == device {
			return &r
		}
	}
	return nil
}

// waits reports whether the device is queued to be added to the group.
func (h *dsHarness) waits(t *testing.T, groupID, device id.ID) bool {
	t.Helper()
	queued, err := h.repo.ListPendingJoins(context.Background(), groupID, 64)
	if err != nil {
		t.Fatalf("ListPendingJoins: %v", err)
	}
	return slices.Contains(queued, device)
}

// stock is the device's directory: how many ordinary packages, and whether a last-resort one.
func (h *dsHarness) stock(t *testing.T, device id.ID) (int64, bool) {
	t.Helper()
	ordinary, err := h.repo.CountKeyPackages(context.Background(), device, h.clk.Now().Unix())
	if err != nil {
		t.Fatalf("CountKeyPackages: %v", err)
	}
	lastResort, err := h.repo.HasCurrentLastResortKeyPackage(context.Background(), device, h.clk.Now().Unix())
	if err != nil {
		t.Fatalf("HasCurrentLastResortKeyPackage: %v", err)
	}
	return ordinary, lastResort
}

func TestAPublishedKeyPackageServesADillaGroup(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		for _, c := range queueCases {
			t.Run(c.name, func(t *testing.T) {
				first := dstest.NewKeyPackageSpec(h.clk.Now())
				s := dstest.NewKeyPackageSpec(h.clk.Now())
				c.change(&s, first, dstest.NewHPKEKey())
				h.enrolSpec(t, s)
				n, err := h.ds.PublishKeyPackages(context.Background(), h.sessionOf(t, s.Device), [][]byte{s.Bytes()}, nil)
				if c.alone && !hasRule(err, "key_package") {
					t.Fatalf("got %v, want E_COMMIT_INVALID/key_package", err)
				}
				if !c.alone && (err != nil || n != 1) {
					t.Fatalf("got (%d, %v), want the package stored", n, err)
				}
			})
		}
	})
}

// A package in the directory that the group's members could not add is never proposed: the device's next
// one is taken. An Add that was outstanding before it stays. The package is dropped only when it is bad
// in itself; one that this group has no use for stays in the directory.
func TestOnlyAnAddThatMembersCanCommitIsQueued(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		member := memberEncryptionKey(t, h, reg.GroupID, 3)
		first := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, first)
		h.putDirectoryPackage(t, first.Device, first.Bytes(), 0, time.Hour*48)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, first.Device, id.New()); err != nil {
			t.Fatalf("the first Add: %v", err)
		}
		for _, c := range queueCases {
			t.Run(c.name, func(t *testing.T) {
				s := dstest.NewKeyPackageSpec(h.clk.Now())
				honest := s
				c.change(&s, first, member)
				h.enrolSpec(t, s)
				h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 48*time.Hour)
				handshakes := len(h.handshakes(t, reg.GroupID))
				err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New())
				if !c.refuse {
					if err != nil || h.liveAddOf(t, reg.GroupID, s.Device) == nil {
						t.Fatalf("got %v, want the Add issued", err)
					}
					return
				}
				// One that is no good by itself is refused; one that only this group cannot add makes its device wait.
				if want := map[bool]string{true: "E_INVALID_REQUEST"}[c.alone]; dsErrCode(err) != want || (err == nil) == c.alone ||
					h.waits(t, reg.GroupID, s.Device) == c.alone || h.liveAddOf(t, reg.GroupID, s.Device) != nil {
					t.Fatalf("got %v, want %q and no Add", err, want)
				}
				if now := len(h.handshakes(t, reg.GroupID)); now != handshakes {
					t.Fatalf("%d handshakes were stored for a refused Add", now-handshakes)
				}
				if h.liveAddOf(t, reg.GroupID, first.Device) == nil {
					t.Fatal("the Add before it is gone")
				}
				kept := int64(1)
				if c.alone {
					kept = 0
				}
				if ordinary, _ := h.stock(t, s.Device); ordinary != kept {
					t.Errorf("the directory holds %d of it, want %d", ordinary, kept)
				}
				if !bytes.Equal(s.DSK, honest.DSK) {
					return // the device's key itself is the first's
				}
				h.putDirectoryPackage(t, s.Device, s.Bytes(), 1, 48*time.Hour) // served last
				if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); (err == nil) == c.alone || h.liveAddOf(t, reg.GroupID, s.Device) != nil {
					t.Errorf("the last-resort package: %v, want no Add", err)
				}
				if _, lastResort := h.stock(t, s.Device); lastResort != (kept == 1) {
					t.Errorf("the last-resort package is there: %v, want %v", lastResort, kept == 1)
				}
				h.putDirectoryPackage(t, s.Device, honest.Bytes(), 0, 72*time.Hour)
				if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
					t.Fatalf("with an honest package behind it: %v", err)
				}
				if row := h.liveAddOf(t, reg.GroupID, s.Device); row == nil || !bytes.Equal(row.KeyPackage, honest.Bytes()) {
					t.Fatalf("the honest package is not the one proposed: %v", row)
				}
			})
		}
	})
}

// The pass before each commit judges the outstanding Adds and voids what does not fit, and only that. Of two that
// exclude each other both go.
func TestAnOutstandingAddThatMembersCannotCommitIsVoided(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		member := memberEncryptionKey(t, h, reg.GroupID, 3)
		for _, c := range queueCases {
			t.Run(c.name, func(t *testing.T) {
				first := dstest.NewKeyPackageSpec(h.clk.Now())
				s := dstest.NewKeyPackageSpec(h.clk.Now())
				c.change(&s, first, member)
				for _, spec := range []dstest.KeyPackageSpec{first, s} {
					h.enrolSpec(t, spec)
				}
				if !h.queueUnjudged(t, reg.GroupID, first) {
					t.Fatal("the guest does not queue the honest Add")
				}
				h.clk.Advance(time.Second)
				if !h.queueUnjudged(t, reg.GroupID, s) {
					return // the core refuses to queue it at all
				}
				if err := h.ds.VoidIneligibleAdds(ctx, reg.GroupID); err != nil {
					t.Fatalf("VoidIneligibleAdds: %v", err)
				}
				if live := h.liveAddOf(t, reg.GroupID, first.Device) != nil; live == c.shared {
					t.Errorf("the honest Add is outstanding: %v, want %v", live, !c.shared)
				}
				if live := h.liveAddOf(t, reg.GroupID, s.Device) != nil; live == c.refuse {
					t.Errorf("the Add is outstanding: %v, want %v", live, !c.refuse)
				}
			})
		}
	})
}

// distinctHandshakes is how many different blobs the group's log holds.
func (h *dsHarness) distinctHandshakes(t *testing.T, groupID id.ID) int {
	t.Helper()
	seen := map[string]bool{}
	for _, r := range h.handshakes(t, groupID) {
		seen[string(r.Blob)] = true
	}
	return len(seen)
}

// withdrawAdd voids the outstanding Add of a user who loses access and gets it back.
func (h *dsHarness) withdrawAdd(t *testing.T, groupID id.ID, s dstest.KeyPackageSpec) {
	t.Helper()
	h.acl.revoke(s.User)
	if err := h.ds.VoidIneligibleAdds(context.Background(), groupID); err != nil {
		t.Fatalf("VoidIneligibleAdds: %v", err)
	}
	if h.liveAddOf(t, groupID, s.Device) != nil {
		t.Fatal("the Add of a user without access stands")
	}
	h.acl.allow(s.User)
}

// Who leaves and comes back within an epoch gets the Add they had, however often: the members hold it
// still, and could not commit another one of the same device beside it.
func TestADeviceHasOneAddInAnEpoch(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		h.acl.allow(s.User)
		for range 3 {
			h.putDirectoryPackage(t, s.Device, h.lasting(s, 30*day, false), 0, 30*day)
		}
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
			t.Fatalf("the first Add: %v", err)
		}
		first := h.liveAddOf(t, reg.GroupID, s.Device)
		for range 2 {
			h.withdrawAdd(t, reg.GroupID, s)
			if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
				t.Fatalf("the Add after it: %v", err)
			}
			again := h.liveAddOf(t, reg.GroupID, s.Device)
			if again == nil || !bytes.Equal(again.Ref, first.Ref) || !bytes.Equal(again.KeyPackage, first.KeyPackage) {
				t.Fatalf("got %v, want the Add the members hold", again)
			}
		}
		if n := h.distinctHandshakes(t, reg.GroupID); n != 1 {
			t.Errorf("the members were handed %d Adds of one device", n)
		}
		if n, _ := h.stock(t, s.Device); n != 2 {
			t.Errorf("the directory holds %d of 3 packages, want 2", n)
		}
	})
}

// A device whose withdrawn Add cannot be issued again waits for the next epoch, and holds up nobody.
func TestADeviceWhoseAddCannotBeIssuedAgainWaits(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		h.acl.allow(s.User)
		h.putDirectoryPackage(t, s.Device, h.lasting(s, 26*time.Hour, false), 0, 26*time.Hour)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
			t.Fatalf("the first Add: %v", err)
		}
		h.withdrawAdd(t, reg.GroupID, s)
		h.clk.Advance(2 * time.Hour)
		h.putDirectoryPackage(t, s.Device, h.lasting(s, 30*day, false), 0, 30*day)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, s.Device, id.New()); err != nil {
			t.Fatalf("the Add after it: %v", err)
		}
		other := h.eligibleDeviceWithKeyPackage(t)
		if err := h.ds.ProposeAddBatch(ctx, reg.GroupID, []id.ID{other}); err != nil {
			t.Fatalf("ProposeAddBatch: %v", err)
		}
		if h.liveAddOf(t, reg.GroupID, s.Device) != nil || h.liveAddOf(t, reg.GroupID, other) == nil {
			t.Error("want the other device's Add alone")
		}
		if n := h.distinctHandshakes(t, reg.GroupID); n != 2 {
			t.Errorf("the members were handed %d Adds of two devices", n)
		}
		if n, _ := h.stock(t, s.Device); n != 1 {
			t.Errorf("the directory holds %d packages, want the new one", n)
		}
		if n := ds.PendingJoinsForTest(h.ds, reg.GroupID); n != 1 {
			t.Fatalf("%d devices wait, want the one", n)
		}
	})
}

// What a withdrawn Add holds, a second device's may not have.
func TestAWithdrawnAddCountsUntilTheEpochEnds(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		first := dstest.NewKeyPackageSpec(h.clk.Now())
		second := dstest.NewKeyPackageSpec(h.clk.Now())
		second.EncryptionKey = first.EncryptionKey
		for _, s := range []dstest.KeyPackageSpec{first, second} {
			h.enrolSpec(t, s)
			h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 48*time.Hour)
		}
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, first.Device, id.New()); err != nil {
			t.Fatalf("the first Add: %v", err)
		}
		h.withdrawAdd(t, reg.GroupID, first)
		if err := h.ds.ProposeAdd(ctx, reg.GroupID, second.Device, id.New()); err != nil || !h.waits(t, reg.GroupID, second.Device) {
			t.Fatalf("got %v, want the device to wait", err)
		}
		if n := h.distinctHandshakes(t, reg.GroupID); n != 1 {
			t.Errorf("the members were handed %d Adds", n)
		}
	})
}

// A commit may carry an Add that the instance withdrew because its user lost access, since no client can
// leave it out of its queue; one that the instance never issued is refused. The fixture's commit
// ends at its second Add, whose identity keys are another account's
// (TestACommitWhoseAddsAreAllListedIsStillJudgedByTheirCredentials).
func TestACommitMayCarryAWithdrawnAdd(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, session := h.mustRegister(t)
		h.membersMayAdd(reg.GroupID, &session)
		commit := fixtureFile(t, "commits/00.mls")
		add := h.commitAdds(t, reg.GroupID, commit)[0]
		device, user, err := ds.DecodeCredentialIdentityForTest(add.CredentialIdentity)
		if err != nil {
			t.Fatalf("decode: %v", err)
		}
		ssk := h.fixtureUser(t, user, device)
		h.accountWithKey(t, user, device, add.SignatureKey)
		h.publishDeviceList(t, user, signedDeviceList(t, ssk, user, []listEntry{{DeviceID: device[:], DSKPub: add.SignatureKey, AddedAt: 1}}))
		h.acl.forbid(user)
		try := func() error {
			_, err := h.ds.Commit(ctx, session, reg.GroupID, ds.CommitRequest{Epoch: 6, Commit: commit, GroupInfo: dsFixture(t).groupInfo})
			return err
		}
		if err := try(); !hasRule(err, "add_acl") {
			t.Fatalf("an Add of the member's own = %v, want E_COMMIT_INVALID/add_acl", err)
		}
		if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: reg.GroupID, Ref: add.ProposalRef, Epoch: 6,
			Kind: uint8(mlswasi.ProposalAdd), ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400}); err != nil {
			t.Fatalf("PutProposal: %v", err)
		}
		if err := h.repo.VoidProposal(ctx, reg.GroupID, add.ProposalRef, h.clk.Now().Unix()); err != nil {
			t.Fatalf("VoidProposal: %v", err)
		}
		if err := try(); !hasRule(err, "add_key_package") {
			t.Fatalf("a withdrawn Add = %v, want the refusal of the Add after it", err)
		}
		h.restartDS()
		if err := try(); !hasRule(err, "add_key_package") {
			t.Fatalf("a withdrawn Add after a restart = %v, want the refusal of the Add after it", err)
		}
	})
}

// A device whose Remove cannot be stored right after the commit is a member without a Welcome, and nothing else would
// tell it. It waits to be added again however often the queue is drained, and though its access is back; its Remove is
// tried again each time.
func TestADeviceTakenInWithoutAWelcomeStaysQueued(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	device := h.eligibleDeviceWithKeyPackage(t)
	members, err := h.repo.ListMembers(ctx, reg.GroupID)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for i := range members {
		if members[i].LeafIndex == 3 {
			members[i].DeviceID, members[i].AddedEpoch = device, 6
		}
	}
	if err := h.repo.ReplaceMembers(ctx, reg.GroupID, 6, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	now := h.clk.Now().Unix()
	if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: reg.GroupID, Ref: []byte("the withdrawn Add"), Epoch: 5,
		Kind: uint8(mlswasi.ProposalAdd), TargetDevice: &device, ActionID: id.New(), IssuedAt: now, VoidAt: &now}); err != nil {
		t.Fatalf("PutProposal: %v", err)
	}
	if err := h.repo.QueuePendingJoins(ctx, reg.GroupID, []id.ID{device}, now); err != nil {
		t.Fatalf("QueuePendingJoins: %v", err)
	}
	drain := func() {
		t.Helper()
		if _, err := ds.DrainPendingJoinsForTest(ctx, h.ds, reg.GroupID); err != nil {
			t.Fatalf("DrainPendingJoins: %v", err)
		}
	}
	waits := func(when string, removes int) {
		t.Helper()
		if got := h.queuedDevices(t, reg.GroupID); !slices.Equal(got, []id.ID{device}) {
			t.Fatalf("%s: %v wait to be added, want the device", when, got)
		}
		if got := h.proposalsAt(t, reg.GroupID, 6, false); len(got) != removes {
			t.Fatalf("%s: %d Removes, want %d", when, len(got), removes)
		}
	}
	h.repo.failNext("AppendHandshake")
	if err := ds.RemoveUnwelcomedForTest(h.ds, ctx, reg.GroupID); err == nil {
		t.Fatal("a Remove that was not stored is reported as stored")
	}
	waits("after the commit", 0)
	h.repo.failNext("AppendHandshake")
	drain()
	waits("after a drain in which it fails again", 0)
	h.restartDS()
	drain()
	waits("after the next", 1)
	drain()
	waits("and the one after", 1)
	// What the commit of the Remove leaves behind.
	h.dropMember(t, reg.GroupID, 3)
	if err := h.repo.DeleteProposals(ctx, reg.GroupID, [][]byte{h.proposalsAt(t, reg.GroupID, 6, false)[0].Ref}); err != nil {
		t.Fatalf("DeleteProposals: %v", err)
	}
	drain()
	if adds := h.outstandingAdds(t, reg.GroupID); len(adds) != 1 || *adds[0].TargetDevice != device {
		t.Errorf("Adds %+v, want the device's", adds)
	}
}

// What is kept of a withdrawn Add for a device taken in without a Welcome goes with the sweep once the device's leaf is
// gone, or its group is closed; while the leaf stands it stays.
func TestTheRowOfARemoveThatIsNoLongerOwedIsDeleted(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	device := h.eligibleDeviceWithKeyPackage(t)
	members, err := h.repo.ListMembers(ctx, reg.GroupID)
	if err != nil {
		t.Fatalf("ListMembers: %v", err)
	}
	for i := range members {
		if members[i].LeafIndex == 3 {
			members[i].DeviceID, members[i].AddedEpoch = device, 6
		}
	}
	if err := h.repo.ReplaceMembers(ctx, reg.GroupID, 6, members); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	now := h.clk.Now().Unix()
	if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: reg.GroupID, Ref: []byte("the withdrawn Add"), Epoch: 5,
		Kind: uint8(mlswasi.ProposalAdd), TargetDevice: &device, ActionID: id.New(), IssuedAt: now, VoidAt: &now}); err != nil {
		t.Fatalf("PutProposal: %v", err)
	}
	kept := func(when string, want int) {
		t.Helper()
		if _, err := h.ds.Sweep(ctx); err != nil {
			t.Fatalf("Sweep: %v", err)
		}
		if got := len(h.proposalsAt(t, reg.GroupID, 5, true)); got != want {
			t.Fatalf("%s: %d rows of the withdrawn Add, want %d", when, got, want)
		}
	}
	kept("while the device holds its leaf", 1)
	h.dropMember(t, reg.GroupID, 3)
	kept("once its leaf is gone", 0)

	other, session := h.mustRegisterOneLeaf(t, "one-leaf-0")
	row := h.groupRow(t, other.GroupID)
	one, err := h.repo.ListMembers(ctx, other.GroupID)
	if err != nil || len(one) != 1 {
		t.Fatalf("ListMembers = %v, %v", one, err)
	}
	one[0].AddedEpoch = row.Epoch + 1
	if err := h.repo.ReplaceMembers(ctx, other.GroupID, row.Epoch, one); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: other.GroupID, Ref: []byte("another withdrawn Add"), Epoch: row.Epoch,
		Kind: uint8(mlswasi.ProposalAdd), TargetDevice: &session.DeviceID, ActionID: id.New(), IssuedAt: now, VoidAt: &now}); err != nil {
		t.Fatalf("PutProposal: %v", err)
	}
	inOther := func(when string, want int) {
		t.Helper()
		if _, err := h.ds.Sweep(ctx); err != nil {
			t.Fatalf("Sweep: %v", err)
		}
		if got := len(h.proposalsAt(t, other.GroupID, row.Epoch, true)); got != want {
			t.Fatalf("%s: %d rows of the withdrawn Add, want %d", when, got, want)
		}
	}
	inOther("while the other group is open", 1)
	if err := h.repo.CloseGroup(ctx, other.GroupID, now); err != nil {
		t.Fatal(err)
	}
	inOther("once it is closed", 0)
}

// A device taken in without a Welcome holds no secret of the group, so a commit that it signs proves nothing: it is still
// owed its Remove.
func TestADeviceThatCommitsIsStillOwedItsRemove(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		g := h.enrolledGroup(t)
		members, err := h.repo.ListMembers(ctx, g.id)
		if err != nil {
			t.Fatalf("ListMembers: %v", err)
		}
		for i := range members {
			members[i].AddedEpoch = 1
		}
		if err := h.repo.ReplaceMembers(ctx, g.id, g.epoch, members); err != nil {
			t.Fatalf("ReplaceMembers: %v", err)
		}
		now := h.clk.Now().Unix()
		if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: g.id, Ref: []byte("the withdrawn Add"), Epoch: 0,
			Kind: uint8(mlswasi.ProposalAdd), TargetDevice: &g.device, ActionID: id.New(), IssuedAt: now, VoidAt: &now}); err != nil {
			t.Fatalf("PutProposal: %v", err)
		}
		if owed, err := h.repo.ListUnwelcomedMembers(ctx, g.id); err != nil || len(owed) != 1 {
			t.Fatalf("before the commit %d are owed a Remove (%v), want the device", len(owed), err)
		}
		if _, err := h.ds.Commit(ctx, g.session, g.id, ds.CommitRequest{
			Epoch: g.epoch, Commit: g.own.nextCommit, GroupInfo: g.own.nextGroupInfo,
		}); err != nil {
			t.Fatalf("Commit: %v", err)
		}
		if owed, err := h.repo.ListUnwelcomedMembers(ctx, g.id); err != nil || len(owed) != 1 {
			t.Errorf("after it %d are (%v), want the device still", len(owed), err)
		}
	})
}

// While the clock is behind, an outstanding Add is not judged by its KeyPackage's life, but by the rest: two that no
// member can commit together are withdrawn.
func TestASlowClockKeepsNoAddsThatExcludeEachOther(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		reg, _ := h.mustRegister(t)
		var specs [3]dstest.KeyPackageSpec
		for i := range specs {
			specs[i] = dstest.NewKeyPackageSpec(h.clk.Now())
			specs[i].NotBefore = h.clk.Now().Add(-time.Hour)
		}
		specs[1].EncryptionKey = specs[0].EncryptionKey
		for _, s := range specs {
			h.enrolSpec(t, s)
			if !h.queueUnjudged(t, reg.GroupID, s) {
				t.Fatal("the guest did not take the Add")
			}
		}
		h.clk.Advance(-2 * day)
		if _, err := ds.SweepProposalsForTest(h.ds, context.Background()); err != nil {
			t.Fatalf("SweepProposals: %v", err)
		}
		for i, stands := range []bool{false, false, true} {
			if got := h.liveAddOf(t, reg.GroupID, specs[i].Device) != nil; got != stands {
				t.Errorf("Add %d stands: %t, want %t", i, got, stands)
			}
		}
	})
}

// A store that does not answer says nothing about a Bot: its Add is not taken for one that may not come in.
func TestAStoreFaultIsNoRefusalOfABot(t *testing.T) {
	h := newDSHarness(t)
	reg, _ := h.mustRegister(t)
	bot := h.managedBotAt(t, reg.GroupID, 1)
	h.acl.allow(bot.user)
	add := mlswasi.AppliedProposal{Kind: mlswasi.ProposalAdd, CredentialIdentity: bot.identity, SignatureKey: bot.key}
	check := func() error { return ds.CheckAddedMemberForTest(h.ds, context.Background(), reg.GroupID, add) }
	if err := check(); err != nil {
		t.Fatalf("the Bot's Add: %v", err)
	}
	h.failNextTx("ListBotInstallationsByDevice")
	if err := check(); !errors.Is(err, errInjected) {
		t.Errorf("while the store fails: %v, want its error", err)
	}
}

// queueUnjudged puts the package's Add into the guest's queue and the table without judging it.
func (h *dsHarness) queueUnjudged(t *testing.T, groupID id.ID, s dstest.KeyPackageSpec) bool {
	t.Helper()
	ref, err := ds.QueueUnjudgedAddForTest(h.ds, context.Background(), groupID, s.Bytes())
	if err != nil {
		return false
	}
	if err := h.repo.PutProposal(context.Background(), store.ProposalRow{
		GroupID: groupID, Ref: ref, Epoch: 6, Kind: uint8(mlswasi.ProposalAdd), TargetDevice: &s.Device,
		KeyPackage: s.Bytes(), ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400,
	}); err != nil {
		t.Fatalf("PutProposal: %v", err)
	}
	return true
}

// One Add that cannot be judged stands, and the others are judged all the same.
func TestAnAddThatCannotBeJudgedDoesNotStopThePass(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		reg, _ := h.mustRegister(t)
		unanswered, revoked := h.nextKeyPackageDevice(t), h.nextKeyPackageDevice(t)
		var devices []id.ID
		for _, kp := range []keyPackageSetEntry{unanswered, revoked} {
			h.enrolSubject(t, honestSubject(kp.device, kp.user, kp.dsk, nil))
			ref := id.New()
			if err := h.repo.PutProposal(context.Background(), store.ProposalRow{
				GroupID: reg.GroupID, Ref: ref[:], Epoch: 6, Kind: 1, TargetDevice: &kp.device, KeyPackage: kp.blob,
				ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400,
			}); err != nil {
				t.Fatalf("PutProposal: %v", err)
			}
			h.clk.Advance(time.Second)
			devices = append(devices, kp.device)
		}
		if err := h.repo.RevokeDevice(context.Background(), revoked.device, h.clk.Now().Unix()); err != nil {
			t.Fatalf("RevokeDevice: %v", err)
		}
		h.acl.failFor(unanswered.user)
		if err := h.ds.VoidIneligibleAdds(context.Background(), reg.GroupID); err == nil {
			t.Error("an unanswered question was reported as answered")
		}
		if h.liveAddOf(t, reg.GroupID, devices[0]) == nil {
			t.Error("the Add nobody could judge was voided")
		}
		if h.liveAddOf(t, reg.GroupID, devices[1]) != nil {
			t.Error("the revoked device's Add stands")
		}
	})
}

// One Add looks at a bounded number of a device's packages, and loses none that are good elsewhere.
func TestAnAddLooksAtABoundedNumberOfKeyPackages(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		reg, _ := h.mustRegister(t)
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		s.InitKey = memberEncryptionKey(t, h, reg.GroupID, 3)
		const stocked = 20
		for range stocked {
			s.EncryptionKey = dstest.NewHPKEKey()
			h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 48*time.Hour)
		}
		if err := h.ds.ProposeAdd(context.Background(), reg.GroupID, s.Device, id.New()); err != nil || h.liveAddOf(t, reg.GroupID, s.Device) != nil {
			t.Fatalf("got %v, want no Add that members cannot commit", err)
		}
		if n, _ := h.stock(t, s.Device); n != stocked {
			t.Fatalf("the directory holds %d of %d", n, stocked)
		}
		// The next look takes no more of them, though those it knows do not fit are not judged again.
		before := h.repo.takes.Load()
		if err := h.ds.ProposeAdd(context.Background(), reg.GroupID, s.Device, id.New()); err != nil || h.liveAddOf(t, reg.GroupID, s.Device) != nil {
			t.Fatalf("the second look: %v, want no Add that members cannot commit", err)
		}
		if took := h.repo.takes.Load() - before; took > ds.MaxKeyPackageTriesForTest {
			t.Errorf("the second look took %d packages, want at most %d", took, ds.MaxKeyPackageTriesForTest)
		}
		if n, _ := h.stock(t, s.Device); n != stocked {
			t.Fatalf("after it the directory holds %d of %d", n, stocked)
		}
	})
}

// A device whose KeyPackages the group cannot add as it is now stays queued, and each of them is judged once in an
// epoch. The next epoch, or a package that fits, brings it in.
func TestADeviceWhosePackagesDoNotFitStaysQueued(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, s)
		fits := s.Bytes()
		s.InitKey = memberEncryptionKey(t, h, reg.GroupID, 3)
		const stocked = 3
		for range stocked {
			s.EncryptionKey = dstest.NewHPKEKey()
			h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 48*time.Hour)
		}
		if err := h.ds.ProposeAddBatch(ctx, reg.GroupID, []id.ID{s.Device}); err != nil {
			t.Fatalf("ProposeAddBatch: %v", err)
		}
		waits := func(when string) {
			t.Helper()
			if !h.waits(t, reg.GroupID, s.Device) {
				t.Fatalf("%s: the device does not wait to be added", when)
			}
			if n, _ := h.stock(t, s.Device); n != stocked {
				t.Fatalf("%s: the directory holds %d of %d", when, n, stocked)
			}
		}
		waits("after the first look")
		judged := h.wasmCalls("public_group_queue_judge")
		if _, err := ds.DrainPendingJoinsForTest(ctx, h.ds, reg.GroupID); err != nil {
			t.Fatalf("DrainPendingJoins: %v", err)
		}
		waits("after the second")
		if again := h.wasmCalls("public_group_queue_judge") - judged; again != 0 {
			t.Errorf("%d of the same packages were judged again in the same epoch", again)
		}
		h.putDirectoryPackage(t, s.Device, fits, 0, 72*time.Hour)
		if _, err := ds.DrainPendingJoinsForTest(ctx, h.ds, reg.GroupID); err != nil {
			t.Fatalf("DrainPendingJoins: %v", err)
		}
		if row := h.liveAddOf(t, reg.GroupID, s.Device); row == nil || !bytes.Equal(row.KeyPackage, fits) {
			t.Fatalf("the package that fits is not the one proposed: %v", row)
		}
		if h.waits(t, reg.GroupID, s.Device) {
			t.Error("the device waits still")
		}
	})
}

// A member rotates its leaf by a commit; no client proposes an Update, and an outstanding one
// goes void and does not stand in the way of an Add, not even of one with its key.
func TestAMemberUpdateNeverStandsInTheWayOfAnAdd(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		got, session := h.registerAssets(t, "assets-one-leaf-0")
		update := registrationProposals(t, "assets-one-leaf-0")["update"]
		ctx := context.Background()
		if _, err := h.ds.Proposal(ctx, session, got.GroupID, 0, update); dsErrCode(err) != "E_FORBIDDEN" {
			t.Fatalf("a member's Update = %v, want E_FORBIDDEN", err)
		}
		if rows, err := h.repo.ListProposals(ctx, got.GroupID, 0, false); err != nil || len(rows) != 0 {
			t.Fatalf("the refused Update left %d rows (%v)", len(rows), err)
		}
		var ref []byte
		if err := ds.WithGroupForTest(h.ds, ctx, got.GroupID, func(g *mlswasi.PublicGroup) (err error) {
			ref, err = g.ProposalPut(ctx, 0, update)
			return err
		}); err != nil {
			t.Fatalf("ProposalPut: %v", err)
		}
		if err := h.repo.PutProposal(ctx, store.ProposalRow{GroupID: got.GroupID, Ref: ref, Epoch: 0,
			Kind: uint8(mlswasi.ProposalUpdate), Origin: 1, ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86_400,
		}); err != nil {
			t.Fatalf("PutProposal: %v", err)
		}
		at := bytes.Index(update, append([]byte{32}, h.memberLeafKey(t, got.GroupID, 0)...))
		if at < 33 {
			t.Fatal("the Update's leaf is not where it should be")
		}
		s := dstest.NewKeyPackageSpec(h.clk.Now())
		s.EncryptionKey = bytes.Clone(update[at-32 : at])
		h.enrolSpec(t, s)
		h.acl.allow(s.User)
		h.putDirectoryPackage(t, s.Device, s.Bytes(), 0, 48*time.Hour)
		if err := h.ds.ProposeAdd(ctx, got.GroupID, s.Device, id.New()); err != nil {
			t.Fatalf("the Add: %v", err)
		}
		if err := h.ds.VoidIneligibleAdds(ctx, got.GroupID); err != nil {
			t.Fatalf("VoidIneligibleAdds: %v", err)
		}
		rows, err := h.repo.ListProposals(ctx, got.GroupID, 0, false)
		if err != nil || len(rows) != 1 || rows[0].TargetDevice == nil || *rows[0].TargetDevice != s.Device {
			t.Fatalf("outstanding: %v (%v), want the Add alone", rows, err)
		}
	})
}

// A heal's tail is history: an Add in it that no member can commit is left out, and the heal goes on.
func TestAHealLeavesOutAnAddThatMembersCannotCommit(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		g := h.group(t)
		first := dstest.NewKeyPackageSpec(h.clk.Now())
		second := dstest.NewKeyPackageSpec(h.clk.Now())
		second.EncryptionKey = memberEncryptionKey(t, h, g.id, 3)
		var tail []ds.HealTailItem
		for i, s := range []dstest.KeyPackageSpec{second, first} {
			h.enrolSpec(t, s)
			tail = append(tail, ds.HealTailItem{Seq: uint64(i) + 1, Epoch: g.Epoch(), Blob: h.signAdd(t, g, s)})
		}
		if err := h.ds.OnRestore(ctx, h.generation(t)+1); err != nil {
			t.Fatalf("OnRestore: %v", err)
		}
		if _, err := h.ds.Heal(ctx, g.session, g.id, ds.HealRequest{GroupInfo: h.groupInfoAt(t, g, g.Epoch()), Tail: tail}); err != nil {
			t.Fatalf("Heal: %v", err)
		}
		if rows := h.handshakes(t, g.id); len(rows) != 1 || rows[0].Seq != 2 {
			t.Fatalf("%d of the tail's Adds are in the log, want the one members can commit, as their number 2", len(rows))
		}
	})
}

func (h *dsHarness) signAdd(t *testing.T, g *dsMessageGroup, s dstest.KeyPackageSpec) []byte {
	t.Helper()
	inst, err := h.wasm.Acquire(context.Background())
	if err != nil {
		t.Fatalf("Acquire: %v", err)
	}
	defer inst.Release()
	key := testInstanceKeys(t).ExternalSenderPriv
	blob, err := inst.ExternalProposeAdd(context.Background(), g.id[:], g.Epoch(), s.Bytes(), key[:])
	if err != nil {
		t.Fatalf("ExternalProposeAdd: %v", err)
	}
	return blob
}

// Bytes a member chose are refused, whatever is wrong with them; they are never a question the instance
// "cannot answer".
func TestTheCoreRefusesWhateverAMemberCanSend(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	s := dstest.NewKeyPackageSpec(h.clk.Now())
	inst, err := h.wasm.Acquire(ctx)
	if err != nil {
		t.Fatalf("Acquire: %v", err)
	}
	defer inst.Release()
	list := signedDeviceList(t, s.Identity.SSK, s.User, []listEntry{{DeviceID: s.Device[:], DSKPub: s.DSKPub(), AddedAt: 1}})
	for _, c := range []struct {
		name string
		blob []byte
		ask  func([]byte) error
	}{
		{"validate_key_package", s.Bytes(), func(b []byte) error { _, err := inst.ValidateKeyPackage(ctx, b); return err }},
		{"verify_credential", s.Credential(), func(b []byte) error { _, err := inst.VerifyCredential(ctx, b, s.DSKPub()); return err }},
		{"device_list_entries", list, func(b []byte) error {
			_, err := inst.DeviceListEntries(ctx, b, s.Identity.SSK.Public().(ed25519.PublicKey), s.User[:])
			return err
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			if err := c.ask(c.blob); err != nil {
				t.Fatalf("the control: %v", err)
			}
			for i := range c.blob {
				flipped := bytes.Clone(c.blob)
				flipped[i] ^= 0xff
				for _, b := range [][]byte{c.blob[:i], flipped} {
					if err := c.ask(b); err != nil && !ds.CoreRefusedForTest(err) {
						t.Fatalf("byte %d: %v is no refusal", i, err)
					}
				}
			}
		})
	}
	for code, refused := range map[string]bool{
		"E_KEY_PACKAGE": true, "E_CREDENTIAL": true, "E_BINDING": true, "E_COMMIT_INVALID": true,
		"E_ABI_SHAPE": false, "E_ABI_STATE": false, mlswasi.CodeStateKeys: false, "E_ABI_HANDLE": false, "E_ABI_VERSION": false,
	} {
		if got := ds.CoreRefusedForTest(&mlswasi.ABIError{Code: code}); got != refused {
			t.Errorf("%s: refused = %v, want %v", code, got, refused)
		}
	}
	for _, err := range []error{mlswasi.ErrTrap, context.DeadlineExceeded, store.ErrNotFound} {
		if ds.CoreRefusedForTest(err) {
			t.Errorf("%v is taken for an answer", err)
		}
	}
}

// What the guest traps on twice is refused; a trap that passes, and a call that ran out of time, are not.
func TestDataTheGuestTrapsOnTwiceIsRefused(t *testing.T) {
	ended, cancel := context.WithCancel(context.Background())
	cancel()
	for _, c := range []struct {
		name    string
		ctx     context.Context
		traps   int
		asked   int
		refused bool
	}{
		{"once", context.Background(), 1, 2, false},
		{"always", context.Background(), 9, 2, true},
		{"the caller has gone", ended, 9, 1, false},
	} {
		asked := 0
		err := ds.AskTwiceForTest(c.ctx, func() error {
			if asked++; asked <= c.traps {
				return mlswasi.ErrTrap
			}
			return nil
		})
		if refused := errors.Is(err, ds.ErrLeafRefusedForTest); refused != c.refused || asked != c.asked {
			t.Errorf("%s: asked %d times, refused %v (%v)", c.name, asked, refused, err)
		}
	}
}

// A GroupInfo serves the group it describes and names its signer; the fixture's tree holds no broken node.
func TestAGroupInfoServesItsOwnGroup(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	info := dsFixture(t).groupInfo
	if err := ds.WithGroupForTest(h.ds, ctx, reg.GroupID, func(g *mlswasi.PublicGroup) error {
		if n, err := g.BrokenNodes(ctx); err != nil || n != 0 {
			t.Errorf("BrokenNodes = %d, %v, want 0", n, err)
		}
		signers := 0
		for leaf := range uint32(3) {
			ok, err := g.GroupInfoServes(ctx, info, leaf)
			if err != nil {
				return err
			}
			if ok {
				signers++
			}
		}
		if signers != 1 {
			t.Errorf("the GroupInfo serves with %d of the first 3 leaves as its signer, want 1", signers)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
}

// Every GroupInfo a member uploads has to be one a device can join by; the next honest one is taken.
func TestAGroupInfoThatNobodyCanJoinByIsRefused(t *testing.T) {
	ctx := context.Background()
	f := registrationFixture(t).groups["self-update"]
	forge := func(info []byte) []byte {
		return dstest.GroupInfoWithJoinKey(t, info, dstest.FixtureDSK(t, registrationFixture(t).deviceID), make([]byte, 32))
	}
	cases := []struct {
		name   string
		upload func(t *testing.T, h *dsHarness) func(forged bool) error
	}{
		{"register", func(t *testing.T, h *dsHarness) func(bool) error {
			r := registration(t, "self-update", h.honestRegistrant(t))
			return func(forged bool) error {
				r.GroupInfo = f.groupInfo
				if forged {
					r.GroupInfo = forge(f.groupInfo)
				}
				_, err := h.ds.Register(ctx, r)
				return err
			}
		}},
		{"commit", func(t *testing.T, h *dsHarness) func(bool) error {
			reg, s := h.mustRegisterOneLeaf(t, "self-update")
			return func(forged bool) error {
				c := ds.CommitRequest{Commit: f.commit, GroupInfo: f.commitGroupInfo}
				if forged {
					c.GroupInfo = forge(c.GroupInfo)
				}
				_, err := h.ds.Commit(ctx, s, reg.GroupID, c)
				return err
			}
		}},
		{"heal", func(t *testing.T, h *dsHarness) func(bool) error {
			reg, s := h.mustRegisterOneLeaf(t, "self-update")
			if err := h.ds.OnRestore(ctx, h.generation(t)+1); err != nil {
				t.Fatalf("OnRestore: %v", err)
			}
			leaf := uint32(0)
			return func(forged bool) error {
				r := ds.HealRequest{GroupInfo: f.commitGroupInfo, Tail: []ds.HealTailItem{{Seq: 1, Kind: 1, Sender: &leaf, Blob: f.commit}}}
				if forged {
					r.GroupInfo = forge(r.GroupInfo)
				}
				_, err := h.ds.Heal(ctx, s, reg.GroupID, r)
				return err
			}
		}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				upload := c.upload(t, h)
				var dsErr *ds.Error
				if err := upload(true); !errors.As(err, &dsErr) || dsErr.Code != "E_COMMIT_INVALID" && dsErr.Code != "E_INVALID_REQUEST" {
					t.Fatalf("the forged one: %v, want it refused", err)
				}
				if err := upload(false); err != nil {
					t.Fatalf("the honest one after it: %v", err)
				}
			})
		})
	}
}

// Clients refuse a commit with a pre-shared key or a re-initialisation, so the instance does too, live and in a
// heal.
func TestACommitWithAKindThatClientsRefuseIsRefused(t *testing.T) {
	h := newDSHarness(t)
	reg, s := h.mustRegister(t)
	for _, kind := range []mlswasi.ProposalKind{mlswasi.ProposalPSK, mlswasi.ProposalReInit} {
		p := mlswasi.Processed{Applied: []mlswasi.AppliedProposal{{Kind: kind}}}
		if err := ds.CheckAppliedForTest(h.ds, context.Background(), s, reg.GroupID, p); !hasRule(err, "structural") {
			t.Errorf("kind %d in a commit: %v, want E_COMMIT_INVALID/structural", kind, err)
		}
		if err := ds.CheckHealedForTest(h.ds, context.Background(), reg.GroupID, p); !hasRule(err, "structural") {
			t.Errorf("kind %d in a heal: %v, want E_COMMIT_INVALID/structural", kind, err)
		}
	}
}

// A commit may carry another member's Update.
func TestACommitMayCarryAnUpdateOfAnotherMember(t *testing.T) {
	h := newDSHarness(t)
	reg, s := h.mustRegister(t)
	committer, other := uint32(0), uint32(1)
	for _, c := range []struct {
		sender  *uint32
		refused bool
	}{{&other, false}, {&committer, true}} {
		p := mlswasi.Processed{SenderLeaf: &committer, Applied: []mlswasi.AppliedProposal{{Kind: mlswasi.ProposalUpdate, SenderLeaf: c.sender}}}
		err := ds.CheckAppliedForTest(h.ds, context.Background(), s, reg.GroupID, p)
		if c.refused && !hasRule(err, "committer_update") || !c.refused && err != nil {
			t.Errorf("an Update of leaf %d in a commit of leaf 0: %v", *c.sender, err)
		}
	}
}

// A full memory forgets half of what it holds and never what it was just told.
func TestTheRehearsalsAreNotForgottenAllAtOnce(t *testing.T) {
	held, last := ds.RehearseForTest(ds.MaxRehearsalsForTest + 1)
	if held != ds.MaxRehearsalsForTest/2+1 || !last {
		t.Errorf("one more than the limit leaves %d (the last: %v), want %d", held, last, ds.MaxRehearsalsForTest/2+1)
	}
}

// A heal's tail is a member's own choice, so what a member may not propose is left out of it: the queue holds
// what the live path would have taken, and the members can commit.
func TestAHealLeavesOutWhatAMemberMayNotPropose(t *testing.T) {
	proposals := registrationProposals(t, "assets-one-leaf-0")
	for _, name := range []string{"add", "psk", "reinit", "update", "remove"} {
		t.Run(name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				ctx := context.Background()
				got, s := h.registerAssets(t, "assets-one-leaf-0")
				if err := h.ds.OnRestore(ctx, h.generation(t)+1); err != nil {
					t.Fatalf("OnRestore: %v", err)
				}
				info := registrationFixture(t).groups["assets-one-leaf-0"].groupInfo
				_, err := h.ds.Heal(ctx, s, got.GroupID, ds.HealRequest{GroupInfo: info, Tail: []ds.HealTailItem{{Seq: 1, Blob: proposals[name]}}})
				if err != nil {
					t.Fatalf("Heal: %v", err)
				}
				want := 0
				if name == "remove" { // of its own leaf
					want = 1
				}
				if rows := h.handshakes(t, got.GroupID); len(rows) != want {
					t.Errorf("%d proposals were handed on, want %d", len(rows), want)
				}
				if err := ds.WithGroupForTest(h.ds, ctx, got.GroupID, func(g *mlswasi.PublicGroup) error {
					processed, err := g.Process(ctx, proposals[name])
					if err != nil {
						return err
					}
					_, err = g.ProposalInspect(ctx, processed.ProposalRef)
					if held := err == nil; held != (want == 1) {
						t.Errorf("the group's queue holds it: %v (%v)", held, err)
					}
					return nil
				}); err != nil {
					t.Fatal(err)
				}
			})
		})
	}
}

// The same for the two that need another person: a Remove of somebody else's leaf, and a device that asks to be
// added itself.
func TestAHealLeavesOutARemoveOfAnotherAndAJoinByAStranger(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		f := registrationFixture(t)
		s := h.honestRegistrant(t)
		h.acl.allow(s.UserID)
		g := h.seededGroup(t, "three-members", s)
		stranger := dstest.NewKeyPackageSpec(h.clk.Now())
		h.enrolSpec(t, stranger)
		info := f.groups["three-members"].groupInfo
		tail := []ds.HealTailItem{
			{Seq: 1, Blob: dstest.MemberRemove(info, dstest.FixtureDSK(t, f.deviceID), 0, 1)},
			{Seq: 2, Blob: dstest.ExternalJoin(info, stranger)},
			{Seq: 3, Blob: dstest.MemberRemove(info, dstest.FixtureDSK(t, f.deviceID), 0, 0)},
		}
		if err := h.ds.OnRestore(ctx, h.generation(t)+1); err != nil {
			t.Fatalf("OnRestore: %v", err)
		}
		if _, err := h.ds.Heal(ctx, s, g.id, ds.HealRequest{GroupInfo: info, Tail: tail}); err != nil {
			t.Fatalf("Heal: %v", err)
		}
		if rows := h.handshakes(t, g.id); len(rows) == 0 || !bytes.Equal(rows[0].Blob, tail[2].Blob) || rows[0].Seq != 3 {
			t.Errorf("%d of the tail's proposals were handed on, want the member's Remove of its own leaf first, as number 3", len(rows))
		}
	})
}
