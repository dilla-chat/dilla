package dstest

import (
	"bytes"
	"crypto/ed25519"
	"encoding/binary"
	"testing"

	"golang.org/x/crypto/chacha20"

	"github.com/dilla-chat/dilla/internal/id"
)

// FixtureDSK is the device signing key that testkit's TestClient draws for a fixture device
// (device_keys): the first 32 bytes of the ChaCha20 stream keyed with the device's id.
func FixtureDSK(t testing.TB, device id.ID) ed25519.PrivateKey {
	t.Helper()
	key := make([]byte, chacha20.KeySize)
	copy(key, device[:])
	stream, err := chacha20.NewUnauthenticatedCipher(key, make([]byte, chacha20.NonceSize))
	if err != nil {
		t.Fatalf("the fixture's key stream: %v", err)
	}
	seed := make([]byte, ed25519.SeedSize)
	stream.XORKeyStream(seed, seed)
	return ed25519.NewKeyFromSeed(seed)
}

// GroupInfoWithJoinKey is groupInfo, an MLSMessage, with another external_pub, signed anew by dsk.
func GroupInfoWithJoinKey(t testing.TB, groupInfo []byte, dsk ed25519.PrivateKey, key []byte) []byte {
	t.Helper()
	const header = 4                                         // version, wire_format
	const signature = 2 + ed25519.SignatureSize              // opaque <V>
	extension := []byte{0, 4, ed25519.PublicKeySize + 1, 32} // external_pub, its data, the key in it
	at := bytes.Index(groupInfo, extension) + len(extension)
	if bytes.Count(groupInfo, extension) != 1 || len(key) != 32 {
		t.Fatal("the GroupInfo holds no external_pub to replace")
	}
	tbs := bytes.Clone(groupInfo[header : len(groupInfo)-signature])
	signed := func() []byte {
		out := append(bytes.Clone(groupInfo[:header]), tbs...)
		return vector(out, KeyPackageSpec{DSK: dsk}.sign("GroupInfoTBS", tbs))
	}
	if !bytes.Equal(signed(), groupInfo) {
		t.Fatal("the GroupInfo is not signed by that key")
	}
	copy(tbs[at-header:], key)
	return signed()
}

// MemberRemove is the PublicMessage in which the member at leaf proposes the Remove of target, in the group and
// epoch of groupInfo. Its membership tag is empty of meaning: only a member could check it.
func MemberRemove(groupInfo []byte, dsk ed25519.PrivateKey, leaf, target uint32) []byte {
	context := groupContext(groupInfo[4:])
	content := append(contentHead(context), 1) // sender: member
	content = binary.BigEndian.AppendUint32(content, leaf)
	content = append(vector(content, nil), 2) // no authenticated_data; content_type: proposal
	content = binary.BigEndian.AppendUint32(u16(content, 3), target)
	return append(publicProposal(dsk, content, context), vector(nil, make([]byte, 32))...)
}

// ExternalJoin is the PublicMessage in which the device of s asks to be added to the group of groupInfo.
func ExternalJoin(groupInfo []byte, s KeyPackageSpec) []byte {
	content := append(contentHead(groupContext(groupInfo[4:])), 3) // sender: new_member_proposal
	content = append(vector(content, nil), 2)
	content = append(u16(content, 1), s.Bytes()[4:]...)
	return publicProposal(s.DSK, content, nil)
}

// contentHead is a FramedContent's group_id and epoch, which the GroupContext holds behind version and suite.
func contentHead(context []byte) []byte {
	return bytes.Clone(context[4 : 4+vectorLen(context[4:])+8])
}

func publicProposal(dsk ed25519.PrivateKey, content, context []byte) []byte {
	const wirePublicMessage = 1
	message := append(u16(nil, versionMLS10, wirePublicMessage), content...)
	signature := KeyPackageSpec{DSK: dsk}.sign("FramedContentTBS", append(bytes.Clone(message), context...))
	return vector(message, signature)
}

// groupContext is the GroupContext that b begins with: version, suite, group_id, epoch, tree_hash,
// confirmed_transcript_hash, extensions.
func groupContext(b []byte) []byte {
	n := 4
	n += vectorLen(b[n:]) + 8
	for range 3 {
		n += vectorLen(b[n:])
	}
	return b[:n]
}

// vectorLen is how many bytes the vector at the start of b takes, its length included.
func vectorLen(b []byte) int {
	if b[0]>>6 == 0 {
		return 1 + int(b[0])
	}
	return 2 + int(binary.BigEndian.Uint16(b)&0x3fff)
}
