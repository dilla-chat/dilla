package ds_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"testing"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/ds/dstest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/mlswasi"
	"github.com/dilla-chat/dilla/internal/store"
)

func fixtureSSK(device id.ID) ed25519.PrivateKey {
	return dstest.FixtureIdentity(device).SSK
}

// fixtureUser writes the account a fixture device belongs to, under the device's own identity keys,
// and returns the self-signing key its lists are signed with.
func (h *dsHarness) fixtureUser(t *testing.T, user, device id.ID) ed25519.PrivateKey {
	t.Helper()
	keys := dstest.FixtureIdentity(device)
	if err := h.repo.CreateUser(context.Background(), store.UserRow{
		ID: user, Username: "u" + user.String(), Display: "u" + user.String()[:8],
		UMKPub: keys.UMKPub, SSKPub: keys.SSKPub, SigUMKSSK: keys.SigUMKSSK, Created: h.clk.Now().Unix(),
	}); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	return keys.SSK
}

// The derivation is the fixtures' own: the credential of a committed KeyPackage is under it.
func TestTheFixtureIdentityIsTheOneInTheCommittedCredentials(t *testing.T) {
	h := newDSHarness(t)
	kp := h.nextKeyPackageDevice(t)
	inst, err := h.wasm.Acquire(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	defer inst.Release()
	info, err := inst.ValidateKeyPackage(context.Background(), kp.blob)
	if err != nil {
		t.Fatal(err)
	}
	cred, err := inst.VerifyCredential(context.Background(), info.Credential, info.SignatureKey)
	if err != nil {
		t.Fatal(err)
	}
	keys := dstest.FixtureIdentity(kp.device)
	if !bytes.Equal(cred.UMKPub[:], keys.UMKPub) || !bytes.Equal(cred.SSKPub[:], keys.SSKPub) ||
		!bytes.Equal(cred.SigUMKSSK[:], keys.SigUMKSSK) {
		t.Fatal("dstest.FixtureIdentity does not derive the identity the fixtures were built with")
	}
}

// commitAdds are the Adds a commit applies, as the group's own guest reads them.
func (h *dsHarness) commitAdds(t *testing.T, groupID id.ID, commit []byte) []mlswasi.AppliedProposal {
	t.Helper()
	var adds []mlswasi.AppliedProposal
	err := ds.WithGroupForTest(h.ds, context.Background(), groupID, func(g *mlswasi.PublicGroup) error {
		p, err := g.Process(context.Background(), commit)
		if err != nil {
			return err
		}
		adds = append(adds, p.Applied...)
		return g.Discard(context.Background(), *p.Staged)
	})
	if err != nil {
		t.Fatalf("read the Adds: %v", err)
	}
	return adds
}
