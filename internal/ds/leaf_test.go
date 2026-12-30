package ds_test

// leaf_test.go: the instance takes only a leaf that every client would take (checkLeafCredential and
// auth.ListedForClients), at each place a leaf comes in.

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

// leafSubject is a device a leaf is made for, as its account and its list describe it. A leafCase
// changes one thing of the honest one.
type leafSubject struct {
	device, user id.ID
	key          []byte
	credential   []byte
	umkPub       []byte
	sigUMKSSK    []byte
	ssk          ed25519.PrivateKey
	tier         uint8
	entries      []listEntry
}

func honestSubject(device, user id.ID, key, credential []byte) leafSubject {
	keys := dstest.FixtureIdentity(device)
	return leafSubject{device: device, user: user, key: key, credential: credential,
		umkPub: keys.UMKPub, ssk: keys.SSK, sigUMKSSK: keys.SigUMKSSK,
		entries: []listEntry{{DeviceID: device[:], DSKPub: key, AddedAt: 1}}}
}

// enrolSubject writes the subject's account, device and list.
func (h *dsHarness) enrolSubject(t *testing.T, s leafSubject) {
	t.Helper()
	ctx := context.Background()
	now := h.clk.Now().Unix()
	if err := h.repo.CreateUser(ctx, store.UserRow{
		ID: s.user, Username: "u" + s.user.String(), Display: "u" + s.user.String()[:8],
		UMKPub: s.umkPub, SSKPub: s.ssk.Public().(ed25519.PublicKey), SigUMKSSK: s.sigUMKSSK, Created: now,
	}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	if err := h.repo.CreateDevice(ctx, store.DeviceRow{
		ID: s.device, UserID: s.user, DSKPub: s.key, Tier: s.tier, CredentialBlob: []byte{0xf6}, LastSeen: now, Created: now,
	}); err != nil {
		t.Fatalf("CreateDevice: %v", err)
	}
	if s.entries != nil {
		h.publishDeviceList(t, s.user, signedDeviceList(t, s.ssk, s.user, s.entries))
	}
	h.acl.allow(s.user)
}

type leafCase struct {
	name   string
	change func(s *leafSubject)
	refuse bool
	// unlisted marks the refusal of a device its list does not name (yet), which a published
	// KeyPackage and a replayed resync do not get.
	unlisted bool
	// revoked marks the refusal of a revoked device, which a replayed resync does not get.
	revoked bool
}

func revokedEntry(s *leafSubject) listEntry {
	at := uint64(1_758_700_000)
	return listEntry{DeviceID: s.device[:], DSKPub: s.key, AddedAt: 1, RevokedAt: &at}
}

// accountCases change the account or its list, never the credential, so they also apply to a
// KeyPackage, whose bytes are its device's.
var accountCases = []leafCase{
	{name: "the honest device", change: func(*leafSubject) {}},
	{name: "added at a time far ahead", change: func(s *leafSubject) { s.entries[0].AddedAt = 1 << 52 }},
	{name: "named twice, its own entry first", change: func(s *leafSubject) {
		s.entries = append(s.entries, listEntry{DeviceID: s.device[:], DSKPub: bytes.Repeat([]byte{9}, 32), AddedAt: 2})
	}},
	{name: "another master key", refuse: true, change: func(s *leafSubject) { s.umkPub = bytes.Repeat([]byte{7}, 32) }},
	{name: "another signature over the self-signing key", refuse: true, change: func(s *leafSubject) {
		s.sigUMKSSK = bytes.Repeat([]byte{7}, 64)
	}},
	{name: "another self-signing key", refuse: true, change: func(s *leafSubject) { s.ssk = testSSK(0x7a) }},
	{name: "another tier in the list", refuse: true, change: func(s *leafSubject) { s.entries[0].Tier = 1 }},
	{name: "another tier in the list and the device row", refuse: true, change: func(s *leafSubject) {
		s.entries[0].Tier, s.tier = 1, 1
	}},
	{name: "named twice, another key first", refuse: true, change: func(s *leafSubject) {
		s.entries = append([]listEntry{{DeviceID: s.device[:], DSKPub: bytes.Repeat([]byte{9}, 32), AddedAt: 1}}, s.entries...)
	}},
	{name: "named twice, revoked first", refuse: true, revoked: true, change: func(s *leafSubject) {
		s.entries = append([]listEntry{revokedEntry(s)}, s.entries...)
	}},
	{name: "not named", refuse: true, unlisted: true, change: func(s *leafSubject) {
		s.entries = []listEntry{{DeviceID: bytes.Repeat([]byte{8}, 16), DSKPub: bytes.Repeat([]byte{8}, 32), AddedAt: 1}}
	}},
}

// credentialCases change the credential itself, for the places that are handed a leaf's fields.
var credentialCases = []leafCase{
	{name: "a credential whose last signature does not verify", refuse: true, change: func(s *leafSubject) {
		s.credential = bytes.Clone(s.credential)
		s.credential[len(s.credential)-1] ^= 1
	}},
}

// packageSubject is a device of the committed KeyPackage set, changed by c and enrolled.
func (h *dsHarness) packageSubject(t *testing.T, c leafCase) (leafSubject, []byte) {
	t.Helper()
	kp := h.nextKeyPackageDevice(t)
	s := honestSubject(kp.device, kp.user, kp.dsk, nil)
	c.change(&s)
	h.enrolSubject(t, s)
	return s, kp.blob
}

func TestAPublishedKeyPackageIsOneClientsAccept(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		for _, c := range accountCases {
			t.Run(c.name, func(t *testing.T) {
				s, blob := h.packageSubject(t, c)
				n, err := h.ds.PublishKeyPackages(context.Background(), h.sessionOf(t, s.device), [][]byte{blob}, nil)
				// A device publishes before the list that names it (protocol/03 § Pairing).
				if c.refuse && !c.unlisted {
					if !hasRule(err, "key_package") {
						t.Fatalf("got %v, want E_COMMIT_INVALID/key_package", err)
					}
					return
				}
				if err != nil || n != 1 {
					t.Fatalf("got (%d, %v), want the package stored", n, err)
				}
			})
		}
	})
}

// A device whose user has published no list yet publishes its KeyPackages.
func TestAKeyPackageIsPublishedBeforeTheUsersFirstList(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		s, blob := h.packageSubject(t, leafCase{change: func(s *leafSubject) { s.entries = nil }})
		if n, err := h.ds.PublishKeyPackages(context.Background(), h.sessionOf(t, s.device), [][]byte{blob}, nil); err != nil || n != 1 {
			t.Fatalf("got (%d, %v), want the package stored", n, err)
		}
	})
}

// A stored package that clients would not accept is dropped, not proposed: ProposeAdd answers as for a
// device with no package, and the honest device's Add is issued.
func TestOnlyAPackageClientsAcceptIsProposed(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		for _, c := range accountCases {
			t.Run(c.name, func(t *testing.T) {
				s, blob := h.packageSubject(t, c)
				h.putDirectoryPackage(t, s.device, blob, 0, 80*24*time.Hour)
				err := h.ds.ProposeAdd(ctx, reg.GroupID, s.device, id.New())
				rows, lerr := h.repo.ListProposals(ctx, reg.GroupID, 6, true)
				if lerr != nil {
					t.Fatal(lerr)
				}
				proposed := false
				for _, r := range rows {
					proposed = proposed || (r.TargetDevice != nil && *r.TargetDevice == s.device)
				}
				if !c.refuse {
					if err != nil || !proposed {
						t.Fatalf("got %v (proposed: %v), want the Add issued", err, proposed)
					}
					return
				}
				var dsErr *ds.Error
				if !errors.As(err, &dsErr) || dsErr.Code != "E_INVALID_REQUEST" || proposed {
					t.Fatalf("got %v (proposed: %v), want E_INVALID_REQUEST and no Add", err, proposed)
				}
			})
		}
	})
}

// An outstanding Add is judged by the KeyPackage it carries: at
// the next refused commit it is voided when no client would apply it, and it stays when they would.
func TestAnOutstandingAddIsJudgedByItsOwnKeyPackage(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		for _, c := range accountCases {
			t.Run(c.name, func(t *testing.T) {
				s, blob := h.packageSubject(t, c)
				ref := id.New()
				if err := h.repo.PutProposal(ctx, store.ProposalRow{
					GroupID: reg.GroupID, Ref: ref[:], Epoch: 6, Kind: 1, Origin: 0, TargetDevice: &s.device,
					KeyPackage: blob, ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86400,
				}); err != nil {
					t.Fatalf("PutProposal: %v", err)
				}
				if err := h.ds.VoidIneligibleAdds(ctx, reg.GroupID); err != nil {
					t.Fatalf("VoidIneligibleAdds: %v", err)
				}
				voidAt, found := h.voidAtOf(t, reg.GroupID, ref[:])
				if !found || (voidAt != nil) != c.refuse {
					t.Fatalf("void_at %v (found %v), want voided: %v", voidAt, found, c.refuse)
				}
			})
		}
	})
}

// An Add is not voided when the question cannot be answered.
func TestAnOutstandingAddStaysWhenItCannotBeJudged(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		reg, _ := h.mustRegister(t)
		s, blob := h.packageSubject(t, accountCases[0])
		ref := id.New()
		if err := h.repo.PutProposal(context.Background(), store.ProposalRow{
			GroupID: reg.GroupID, Ref: ref[:], Epoch: 6, Kind: 1, Origin: 0, TargetDevice: &s.device,
			KeyPackage: blob, ActionID: id.New(), IssuedAt: h.clk.Now().Unix(), TTL: 86400,
		}); err != nil {
			t.Fatalf("PutProposal: %v", err)
		}
		ctx, cancel := context.WithCancel(context.Background())
		cancel()
		if err := h.ds.VoidIneligibleAdds(ctx, reg.GroupID); err == nil {
			t.Fatal("a cancelled check reported success")
		}
		if voidAt, found := h.voidAtOf(t, reg.GroupID, ref[:]); !found || voidAt != nil {
			t.Fatalf("void_at %v (found %v), want the Add outstanding", voidAt, found)
		}
	})
}

// leafSubjectAt is the fixture group's member at leaf, changed by c and enrolled.
func (h *dsHarness) leafSubjectAt(t *testing.T, groupID id.ID, leaf uint32, c leafCase) leafSubject {
	t.Helper()
	identity, device, user := h.memberIdentity(t, groupID, leaf)
	s := honestSubject(device, user, h.memberLeafKey(t, groupID, leaf), identity)
	c.change(&s)
	h.enrolSubject(t, s)
	return s
}

func allLeafCases() []leafCase {
	return append(append([]leafCase{}, accountCases...), credentialCases...)
}

// The leaf of an applied Add, of an external join, of a resync and of a replayed resync, each from the
// same table. The members used are the first leaves of their users (dstest.FixtureIdentity).
func TestALeafThatEntersATreeIsOneClientsAccept(t *testing.T) {
	onEachEngine(t, func(t *testing.T, h *dsHarness) {
		ctx := context.Background()
		reg, _ := h.mustRegister(t)
		for i, c := range allLeafCases() {
			t.Run(c.name, func(t *testing.T) {
				s := h.leafSubjectAt(t, reg.GroupID, uint32(i+2), c)
				session := auth.Session{UserID: s.user, DeviceID: s.device, Scope: auth.ScopeEnrolled}
				landed := landedAt(s.credential, s.key)
				before := map[uint32][2]id.ID{0: {s.device, s.user}}
				removed := uint32(0)
				own := []mlswasi.AppliedProposal{{Kind: mlswasi.ProposalRemove, TargetLeaf: &removed}}
				_, replayedJoin := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, nil, landed, nil)
				_, replayedResync := ds.CheckHealedExternalCommitForTest(h.ds, ctx, reg.GroupID, before, landed, own)
				for _, at := range []struct {
					name, rule string
					err        error
					refuse     bool
				}{
					{"an applied Add", "add_key_package", ds.CheckAddedMemberForTest(h.ds, ctx, reg.GroupID, mlswasi.AppliedProposal{
						Kind: mlswasi.ProposalAdd, CredentialIdentity: s.credential, SignatureKey: s.key}), c.refuse},
					{"an external join", "external_joiner",
						ds.CheckExternalJoinerForTest(h.ds, ctx, session, reg.GroupID, landed, 1_500, true), c.refuse},
					{"a resync", "external_joiner",
						ds.CheckExternalJoinerForTest(h.ds, ctx, session, reg.GroupID, landed, 1_500, false), c.refuse},
					{"a replayed join", "add_key_package", replayedJoin, c.refuse},
					{"a replayed resync", "external_joiner", replayedResync, c.refuse && !c.unlisted && !c.revoked},
				} {
					if at.refuse && !hasRule(at.err, at.rule) {
						t.Errorf("%s: got %v, want E_COMMIT_INVALID/%s", at.name, at.err, at.rule)
					}
					if !at.refuse && at.err != nil {
						t.Errorf("%s: %v, want it accepted", at.name, at.err)
					}
				}
			})
		}
	})
}

// A device that has a leaf resyncs while its person has no list yet, and when a list from before leaves were judged
// by it left the device out and its session is still an enrolled one.
func TestADeviceInUseSinceBeforeResyncs(t *testing.T) {
	h := newDSHarness(t)
	ctx := context.Background()
	reg, _ := h.mustRegister(t)
	leaf := uint32(2)
	resync := func(entries []listEntry) (*leafSubject, func() error) {
		s := h.leafSubjectAt(t, reg.GroupID, leaf, leafCase{change: func(s *leafSubject) { s.entries = entries }})
		leaf++
		return &s, func() error {
			return ds.CheckExternalJoinerForTest(h.ds, ctx, auth.Session{UserID: s.user, DeviceID: s.device, Scope: auth.ScopeEnrolled},
				reg.GroupID, landedAt(s.credential, s.key), 1_500, false)
		}
	}
	other := []listEntry{{DeviceID: bytes.Repeat([]byte{8}, 16), DSKPub: bytes.Repeat([]byte{8}, 32), AddedAt: 1}}
	s, before := resync(other)
	h.clk.Advance(time.Second)
	if err := before(); !hasRule(err, "external_joiner") {
		t.Fatalf("without a session: %v, want E_COMMIT_INVALID/external_joiner", err)
	}
	hash := sha256.Sum256(s.device[:])
	end := h.clk.Now().Add(time.Hour).Unix()
	if err := h.repo.CreateSession(ctx, store.SessionRow{TokenHash: hash[:], DeviceID: s.device, UserID: s.user,
		Created: h.clk.Now().Unix(), Expires: end, IdleExpires: end}); err != nil {
		t.Fatalf("CreateSession: %v", err)
	}
	if err := before(); err != nil {
		t.Errorf("a device in use since before: %v, want it accepted", err)
	}
	if _, unnamed := resync(nil); unnamed() != nil {
		t.Errorf("a device whose person has no list: %v, want it accepted", unnamed())
	}
}

// A registered group's one leaf, and a reseeded tree's, from the account table: their credential is the
// committed group's.
func TestARegisteredAndAReseededLeafAreOnesClientsAccept(t *testing.T) {
	f := registrationFixture(t)
	for _, c := range accountCases {
		t.Run(c.name, func(t *testing.T) {
			onEachEngine(t, func(t *testing.T, h *dsHarness) {
				s := honestSubject(f.deviceID, f.userID, f.dsk, nil)
				c.change(&s)
				h.enrolSubject(t, s)
				h.registrationChannel(t, 0, 0)
				session := auth.Session{UserID: s.user, DeviceID: s.device, Scope: auth.ScopeEnrolled}
				if c.refuse {
					h.refusedRegistration(t, c.name, registration(t, "self-update", session))
				} else if _, err := h.ds.Register(context.Background(), registration(t, "one-leaf-0", session)); err != nil {
					t.Fatalf("Register: %v", err)
				}

				g := h.seededOneLeafGroup(t, session)
				tree, groupInfo := h.restoreWithoutBlob(t, g)
				_, err := h.ds.Heal(context.Background(), session, g.id, ds.HealRequest{GroupInfo: groupInfo, RatchetTree: tree})
				if c.refuse && !hasRule(err, "add_key_package") {
					t.Fatalf("a reseed: got %v, want E_COMMIT_INVALID/add_key_package", err)
				}
				if !c.refuse && err != nil {
					t.Fatalf("a reseed: %v", err)
				}
			})
		})
	}
}
