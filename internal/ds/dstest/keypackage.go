package dstest

import (
	"crypto/ecdh"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/binary"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// The code points a dilla KeyPackage uses (RFC 9420 §17).
const (
	Suite1          = 0x0001 // MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519
	extLastResort   = 0x000a
	extDillaBinding = 0xf001
	credentialBasic = 0x0001
	versionMLS10    = 0x0001
	wireKeyPackage  = 0x0005
)

// KeyPackageSpec is a KeyPackage a test writes field by field, signed with the device's own key: the
// committed fixtures are what honest clients build, and a client's builder refuses to build others.
type KeyPackageSpec struct {
	Device, User id.ID
	Identity     Identity
	DSK          ed25519.PrivateKey

	Suite                  uint16
	InitKey, EncryptionKey []byte
	Versions, Suites       []uint16
	Extensions, Proposals  []uint16
	Credentials            []uint16
	NotBefore, NotAfter    time.Time
	LastResort             bool
}

// NewKeyPackageSpec is an honest client's KeyPackage for a fresh device of a fresh user, valid from an
// hour before now for 90 days.
func NewKeyPackageSpec(now time.Time) KeyPackageSpec {
	device := id.New()
	return KeyPackageSpec{
		Device: device, User: id.New(), Identity: FixtureIdentity(device), DSK: newDSK(),
		Suite: Suite1, InitKey: NewHPKEKey(), EncryptionKey: NewHPKEKey(),
		Versions: []uint16{versionMLS10}, Suites: []uint16{Suite1, 0x0002, 0x0003},
		Extensions: []uint16{extDillaBinding, extLastResort}, Credentials: []uint16{credentialBasic},
		NotBefore: now.Add(-time.Hour), NotAfter: now.Add(90 * 24 * time.Hour),
	}
}

func newDSK() ed25519.PrivateKey {
	_, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		panic(err)
	}
	return key
}

// NewHPKEKey is a fresh X25519 public key.
func NewHPKEKey() []byte {
	key, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		panic(err)
	}
	return key.PublicKey().Bytes()
}

// DSKPub is the device's public key.
func (s KeyPackageSpec) DSKPub() []byte {
	return s.DSK.Public().(ed25519.PublicKey) //nolint:errcheck,forcetypeassert // an ed25519 key's public half
}

// Credential is the device's CredentialIdentity (protocol/03 § Credential), of a native user's device.
func (s KeyPackageSpec) Credential() []byte {
	message := append([]byte("dilla dsk v1"), s.Device[:]...)
	message = append(append(message, s.DSKPub()...), 0, 0, 0)
	b, err := cborx.Marshal([]any{uint64(1), s.Identity.UMKPub, s.User[:], s.Device[:], uint64(0), uint64(0), uint64(0),
		s.Identity.SSKPub, s.Identity.SigUMKSSK, ed25519.Sign(s.Identity.SSK, message)})
	if err != nil {
		panic(err)
	}
	return b
}

// Bytes is the KeyPackage as an MLSMessage.
func (s KeyPackageSpec) Bytes() []byte {
	leaf := vector(nil, s.EncryptionKey)
	leaf = vector(leaf, s.DSKPub())
	leaf = vector(u16(leaf, credentialBasic), s.Credential())
	for _, list := range [][]uint16{s.Versions, s.Suites, s.Extensions, s.Proposals, s.Credentials} {
		leaf = vector(leaf, u16(nil, list...))
	}
	leaf = append(leaf, 1)                                                 // leaf_node_source: key_package
	leaf = binary.BigEndian.AppendUint64(leaf, uint64(s.NotBefore.Unix())) //nolint:gosec // a test's date, after 1970
	leaf = binary.BigEndian.AppendUint64(leaf, uint64(s.NotAfter.Unix()))  //nolint:gosec // a test's date, after 1970
	leaf = vector(leaf, nil)
	leaf = vector(leaf, s.sign("LeafNodeTBS", leaf))

	kp := vector(u16(nil, versionMLS10, s.Suite), s.InitKey)
	kp = append(kp, leaf...)
	var extensions []byte
	if s.LastResort {
		extensions = vector(u16(nil, extLastResort), nil)
	}
	kp = vector(kp, extensions)
	kp = vector(kp, s.sign("KeyPackageTBS", kp))
	return append(u16(nil, versionMLS10, wireKeyPackage), kp...)
}

// sign is RFC 9420 §5.1.2's SignWithLabel.
func (s KeyPackageSpec) sign(label string, content []byte) []byte {
	return ed25519.Sign(s.DSK, vector(vector(nil, []byte("MLS 1.0 "+label)), content))
}

func u16(b []byte, values ...uint16) []byte {
	for _, v := range values {
		b = binary.BigEndian.AppendUint16(b, v)
	}
	return b
}

// vector appends v with RFC 9420 §2.1.2's variable-size length.
func vector(b, v []byte) []byte {
	switch n := len(v); {
	case n < 1<<6:
		b = append(b, byte(n))
	case n < 1<<14:
		b = binary.BigEndian.AppendUint16(b, uint16(n)|1<<14)
	default:
		b = binary.BigEndian.AppendUint32(b, uint32(n)|2<<30) //nolint:gosec // a test's own bytes
	}
	return append(b, v...)
}
