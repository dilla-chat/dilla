package ds

// The upload classes of wire 8 (protocol/02 § Upload class; soundboard spec § 5) and wire 10's call
// state: what each group kind takes. The instance reads no content of any class; the class is what lets it enforce a rule on an
// end-to-end encrypted message.
const (
	// UploadClassSoundPlay is a sound play, in the call group of a community voice call.
	UploadClassSoundPlay uint8 = 3
	// UploadClassSoundStop is a sound stop, in the call group of a community voice call.
	UploadClassSoundStop uint8 = 4
	// UploadClassAsset is an asset message, in a community's assets group.
	UploadClassAsset uint8 = 5
	// UploadClassCallState is a call-state message (wire 10: a screen share's quality, or the screen
	// shares a device watches), in the call group of any call, a DM's and a group DM's included. The
	// instance never reads which: the payload is sealed.
	UploadClassCallState uint8 = 6
)

// MaxCallStateBytes is the most ciphertext a call state (class 6) may carry: one share's quality,
// or a full watched set of 16 streams, sealed in a padded MLS private message is a few hundred
// bytes (protocol/02 § Upload class).
const MaxCallStateBytes = 1024

// MaxUploadClass is the highest class the route and Upload accept at all; ClassAllowed then decides
// it per group kind.
const MaxUploadClass = UploadClassCallState

// KindClasses is one row of the class table: the classes a group kind takes.
type KindClasses struct {
	Kind    uint8
	Classes []uint8
}

// uploadClasses is the one class table (plan rulings R2 and R3). Pairing groups (kind 2) keep
// classes 0 to 2, because device pairing sends application messages in them (R2, a deliberate
// deviation from the spec's table, which names text groups only). The retired interaction kind (3)
// takes nothing. ClassAllowed reads it, and hello and GET /v1/instance advertise a copy of it
// (UploadClasses), so the rule and the advertisement never drift (pre-flight F23).
var uploadClasses = []KindClasses{
	{0, []uint8{0, 1, 2}},
	{1, []uint8{3, 4, 6}},
	{2, []uint8{0, 1, 2}},
	{4, []uint8{5}},
}

// ClassAllowed is whether a group of kind takes an upload of class. Any other pair is 403
// E_FORBIDDEN at the post policy; a class 3 or 4 in the call of a DM or group DM is refused there too,
// by the sound gate. Class 6 is taken in every call.
func ClassAllowed(kind uint8, class uint8) bool {
	for _, row := range uploadClasses {
		if row.Kind != kind {
			continue
		}
		for _, c := range row.Classes {
			if c == class {
				return true
			}
		}
		return false
	}
	return false
}

// UploadClasses is a copy of the class table, for the advertisement.
func UploadClasses() []KindClasses {
	out := make([]KindClasses, len(uploadClasses))
	for i, row := range uploadClasses {
		out[i] = KindClasses{Kind: row.Kind, Classes: append([]uint8(nil), row.Classes...)}
	}
	return out
}

// AdvertisedUploadClasses is UploadClasses in its wire shape, `[[group_kind(uint), [class(uint)]]]`,
// the last element of hello and of GET /v1/instance (R3). The classes are uints, not a byte string,
// which a []uint8 would encode as.
func AdvertisedUploadClasses() []any {
	table := UploadClasses()
	out := make([]any, 0, len(table))
	for _, row := range table {
		classes := make([]uint64, len(row.Classes))
		for i, c := range row.Classes {
			classes[i] = uint64(c)
		}
		out = append(out, []any{uint64(row.Kind), classes})
	}
	return out
}

// fixedAAD is the MLS authenticated_data a class 3 to 6 upload carries in place of a franking
// commitment (protocol/02 § Upload class, 04): nil for classes 0 to 2, which carry the 32-byte
// commitment C. Each string keeps its classes apart from the others.
func fixedAAD(class uint8) []byte {
	switch class {
	case UploadClassSoundPlay, UploadClassSoundStop:
		return []byte("dilla play v1")
	case UploadClassAsset:
		return []byte("dilla asset v1")
	case UploadClassCallState:
		return []byte("dilla call state v1")
	}
	return nil
}
