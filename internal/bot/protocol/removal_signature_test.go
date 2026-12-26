package protocol

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha512"
	"math/big"
	"slices"
	"testing"
)

// The table is every encoding of a small-order y and nothing else, by the curve's own equation. The points of order
// 1, 2 and 4 have y = 1, -1 and 0. A point of order 8 doubles to y = 0, so x^2 = -y^2 and d*y^4 + 2*y^2 - 1 = 0. The
// subgroup has four such points, (+-x, +-y), hence two values of y. Only a y below 19 has a second encoding, y + p.
func TestSmallOrderTableIsTheSubgroup(t *testing.T) {
	p := new(big.Int).Sub(new(big.Int).Lsh(big.NewInt(1), 255), big.NewInt(19))
	d := new(big.Int).ModInverse(big.NewInt(121666), p)
	d.Mul(d, big.NewInt(-121665)).Mod(d, p)
	values := map[string]int{}
	for enc := range smallOrderY {
		be := slices.Clone(enc[:])
		slices.Reverse(be)
		y := new(big.Int).SetBytes(be)
		y.Mod(y, p)
		values[y.String()]++
		if y.Sign() == 0 || y.Cmp(big.NewInt(1)) == 0 || y.Cmp(new(big.Int).Sub(p, big.NewInt(1))) == 0 {
			continue
		}
		y2 := new(big.Int).Mul(y, y)
		eq := new(big.Int).Mul(d, y2)
		eq.Mul(eq, y2).Add(eq, new(big.Int).Lsh(y2, 1)).Sub(eq, big.NewInt(1)).Mod(eq, p)
		if eq.Sign() != 0 {
			t.Errorf("%x is not of small order", enc)
		}
	}
	if len(smallOrderY) != 7 || len(values) != 5 || values["0"] != 2 || values["1"] != 2 {
		t.Fatalf("%d encodings of %d values (0: %d, 1: %d), want 7 of 5 (2 and 2)", len(smallOrderY), len(values), values["0"], values["1"])
	}
}

func TestVerifyRemovalSignature(t *testing.T) {
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{9}, ed25519.SeedSize))
	public, message := []byte(key.Public().(ed25519.PublicKey)), []byte(removalDomain+"message")
	good := ed25519.Sign(key, message)
	if !VerifyRemovalSignature(public, message, good) {
		t.Fatal("an honest signature is refused")
	}
	for i := range good {
		bad := slices.Clone(good)
		bad[i] ^= 1
		if VerifyRemovalSignature(public, message, bad) {
			t.Errorf("a signature with byte %d changed is accepted", i)
		}
	}
	if VerifyRemovalSignature(public, message[1:], good) || VerifyRemovalSignature(public[1:], message, good) ||
		VerifyRemovalSignature(public, message, good[1:]) {
		t.Error("another message, or a short key or signature, is accepted")
	}

	number := func(le []byte) *big.Int {
		be := slices.Clone(le)
		slices.Reverse(be)
		return new(big.Int).SetBytes(be)
	}
	scalar := func(n *big.Int) []byte {
		order, _ := new(big.Int).SetString("7237005577332262213973186563042994240857116359379907606001950938285454250989", 10)
		le := new(big.Int).Mod(n, order).FillBytes(make([]byte, 32))
		slices.Reverse(le)
		return le
	}
	secret := sha512.Sum512(key.Seed())
	secret[0] &= 248
	secret[31] = secret[31]&63 | 64
	identity := append([]byte{1}, make([]byte, 31)...)
	k := sha512.Sum512(slices.Concat(identity, public, message))
	for name, c := range map[string]struct{ key, signature []byte }{
		"a small-order R": {public, slices.Concat(identity, scalar(new(big.Int).Mul(number(k[:]), number(secret[:32]))))},
		// With the identity as the key, [S]B = R for any S: the honest key pair serves as S and R.
		"a small-order key": {identity, slices.Concat(public, scalar(number(secret[:32])))},
	} {
		if !ed25519.Verify(c.key, message, c.signature) {
			t.Errorf("%s: ed25519.Verify refuses it too, so the case shows nothing", name)
		}
		if VerifyRemovalSignature(c.key, message, c.signature) {
			t.Errorf("%s is accepted", name)
		}
	}
}
