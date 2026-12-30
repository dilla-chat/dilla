package dstest

import (
	"crypto/ed25519"

	"github.com/dilla-chat/dilla/internal/id"
)

// Identity is an account's identity keys: what `users` holds of it, and the self-signing key that signs
// its device lists.
type Identity struct {
	UMKPub    []byte
	SSKPub    []byte
	SigUMKSSK []byte
	SSK       ed25519.PrivateKey
}

// FixtureIdentity is the identity the committed fixtures (testkit/fixtures) gave a device: testkit's
// TestClient::new draws the user master key and the self-signing key from the bytes of the device id,
// so a test can write the account the device's credential is really under. Two fixture devices of one
// user id therefore have two identities, which one account cannot hold: in the ds-1500 group only the
// first leaf of a user is under its account's, and in an add commit only the first device.
func FixtureIdentity(device id.ID) Identity {
	seed := make([]byte, ed25519.SeedSize)
	copy(seed, device[:])
	umk := ed25519.NewKeyFromSeed(seed)
	seed[0] ^= 0x40
	ssk := ed25519.NewKeyFromSeed(seed)
	sskPub := ssk.Public().(ed25519.PublicKey) //nolint:errcheck,forcetypeassert // an ed25519 key's public half
	return Identity{
		UMKPub: umk.Public().(ed25519.PublicKey), //nolint:errcheck,forcetypeassert // as above
		SSKPub: sskPub, SSK: ssk,
		SigUMKSSK: ed25519.Sign(umk, append([]byte("dilla ssk v1"), sskPub...)),
	}
}
