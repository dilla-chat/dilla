package api

import (
	"encoding/base64"
	"regexp"
	"strconv"
	"strings"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
)

// Envelope types, protocol/04 "Envelope".
const (
	EnvMessage        uint8 = 0
	EnvEdit           uint8 = 1
	EnvDelete         uint8 = 2
	EnvReactionAdd    uint8 = 3
	EnvReactionRemove uint8 = 4
	EnvPin            uint8 = 5
	EnvUnpin          uint8 = 6
	// Part C wave 4 (protocol/04 § History envelopes): never shown, counted or
	// folded, so a readable channel never stores one (readable.go).
	EnvHistory      uint8 = 7
	EnvHistoryOptIn uint8 = 8
	// Wire 9 (protocol/04 § History envelopes): a DM member's profile-picture
	// record, an asset envelope op in unpadded base64url. Never shown either.
	EnvAvatarRecord uint8 = 9
)

// The limits of protocol/04 as amended by interfaces.md §2.8. Every one of them
// has a reject vector in protocol/vectors/envelope.json.
const (
	maxBodyMessage     = 4000
	maxBodyBot         = 16000
	maxBodyReaction    = 32
	maxBodyHistory     = 160
	maxBodyOptIn       = 3
	maxBodyAvatar      = 1024
	historyMime        = "application/vnd.dilla.history"
	maxAttachments     = 10
	maxPreviews        = 2
	maxMimeBytes       = 255
	maxNameBytes       = 255
	maxThumbBytes      = 8192
	maxPreviewURL      = 2048
	maxPreviewTitle    = 256
	maxPreviewDesc     = 1024
	maxPreviewImage    = 16384
	frankingKeyBytes   = 32
	attachmentElements = 9
	previewElements    = 4
	blobIDBytes        = 32
	attachmentKeyBytes = 32
	attachmentNonce    = 12
)

// maxBodyReactionToken is a reaction body of exactly one custom emoji token (wire
// 10, protocol/04 § Custom emoji): `<:`, a 32-byte name, `:`, 32 hex digits and `>`.
const maxBodyReactionToken = 68

// cborNull is the one-byte CBOR null (major 7, simple value 22).
const cborNull = 0xf6

// Attachment is protocol/04's 9-element fixed-position array, in element order:
// blob_id, key, nonce, size, mime, w, h, thumb, name. W, H and Thumb are nil for a
// CBOR null.
//
// The `cbor:",toarray"` marker keeps the type encodable as protocol/04's array
// (internal/cborx forbids maps). ParseEnvelope does NOT decode into it through
// fxamacker/cbor, though: a toarray struct silently zero-fills a SHORT array,
// and a Go []byte accepts a CBOR array of small uints, so every field is read
// from its own element with its major type checked (decodeAttachment).
type Attachment struct {
	_      struct{} `cbor:",toarray"`
	BlobID []byte
	Key    []byte
	Nonce  []byte
	Size   uint64
	Mime   string
	W, H   *uint64
	Thumb  []byte
	Name   string
}

// Preview is protocol/04's 4-element array: url, title, description, image.
// Image is nil for a CBOR null.
type Preview struct {
	_                       struct{} `cbor:",toarray"`
	URL, Title, Description string
	Image                   []byte
}

// Envelope is one validated protocol/04 envelope. MentionCount is computed by
// ParseEnvelope, not carried on the wire.
type Envelope struct {
	V            uint64
	MsgID        id.ID
	Type         uint8
	ThreadID     *id.ID
	ReplyTo      *id.ID
	Body         string
	Attachments  []Attachment
	Previews     []Preview
	KF           []byte
	MentionCount int
}

// SenderAllows is protocol/04 § Envelope's sender rule: whether a sender of kind
// (0 a member, 1 a Bot) may send a body of n bytes in an envelope of type typ. A
// type 0 over 4 000 bytes is the Bot's alone, up to 16 000; every other body is
// bounded by its type alone.
func SenderAllows(typ uint8, n int, kind uint8) bool {
	limit := -1
	switch typ {
	case EnvMessage:
		limit = maxBodyMessage
		if kind == 1 {
			limit = maxBodyBot
		}
	case EnvEdit:
		limit = maxBodyMessage
	case EnvDelete, EnvPin, EnvUnpin:
		limit = 0
	case EnvReactionAdd, EnvReactionRemove:
		limit = maxBodyReactionToken
	case EnvHistory:
		limit = maxBodyHistory
	case EnvHistoryOptIn:
		limit = maxBodyOptIn
	case EnvAvatarRecord:
		limit = maxBodyAvatar
	}
	return n <= limit
}

// envErr builds a refusal carrying one of protocol/04's three receiver codes.
// The three rows are in protocol/02's § Errors table and the constants in
// internal/server (P2-D30); all three are 400.
//
//	400 E_ENVELOPE_SHAPE  the envelope is not a 9-element deterministic CBOR array,
//	                      or a field has the wrong type or length,
//	                      or a type 1..6 envelope has no reply_to or carries files,
//	                      or a type 7, 8 or 9 breaks protocol/04 § History envelopes
//	400 E_ENVELOPE_TYPE  the type byte names no envelope type this version knows
//	400 E_ENVELOPE_LIMIT  a field or list exceeds a protocol/04 § Limits bound
func envErr(code server.Code, format string, a ...any) error {
	return server.Errorf(code, format, a...)
}

func shapeErr(format string, a ...any) error { return envErr(server.CodeEnvelopeShape, format, a...) }
func limitErr(format string, a ...any) error { return envErr(server.CodeEnvelopeLimit, format, a...) }

// ParseEnvelope decodes and validates one envelope. It is the server side of
// protocol/04's receiver rules: a readable channel's instance is a receiver, so
// it refuses exactly what a client refuses and stores nothing partial.
func ParseEnvelope(b []byte) (Envelope, error) {
	var raw []cbor.RawMessage
	if err := cborx.ExpectMajor(b, cborx.MajorArray); err != nil {
		return Envelope{}, shapeErr("envelope must be a CBOR array")
	}
	if err := cborx.Unmarshal(b, &raw); err != nil {
		return Envelope{}, shapeErr("envelope is not deterministic CBOR: %v", err)
	}
	if len(raw) != envelopeElements {
		return Envelope{}, shapeErr("envelope has %d elements, want %d", len(raw), envelopeElements)
	}
	var e Envelope
	var err error
	if e.V, err = decodeUint(raw[0]); err != nil || e.V != 1 {
		return Envelope{}, shapeErr("v must be 1")
	}
	if err := decodeID(raw[1], &e.MsgID); err != nil {
		return Envelope{}, shapeErr("msg_id must be 16 bytes")
	}
	typ, err := decodeUint(raw[2])
	if err != nil {
		return Envelope{}, shapeErr("type must be a uint")
	}
	if typ > uint64(EnvAvatarRecord) {
		return Envelope{}, envErr(server.CodeEnvelopeType, "unknown type %d", typ)
	}
	e.Type = uint8(typ)
	if e.ThreadID, err = decodeNullableID(raw[3]); err != nil {
		return Envelope{}, shapeErr("thread_id must be 16 bytes or null")
	}
	if e.ReplyTo, err = decodeNullableID(raw[4]); err != nil {
		return Envelope{}, shapeErr("reply_to must be 16 bytes or null")
	}
	if e.Body, err = decodeText(raw[5]); err != nil {
		return Envelope{}, shapeErr("body must be a text string")
	}
	switch e.Type {
	case EnvMessage:
		// The envelope admits the Bot's 16 000 bytes (protocol/04 § Envelope); who
		// may send more than 4 000 is the sender rule (SenderAllows), and a
		// server-readable channel keeps 4 000 (readable.go).
		if len(e.Body) > maxBodyBot {
			return Envelope{}, limitErr("body is %d bytes, at most %d", len(e.Body), maxBodyBot)
		}
	case EnvEdit:
		if len(e.Body) > maxBodyMessage {
			return Envelope{}, limitErr("body is %d bytes, at most %d", len(e.Body), maxBodyMessage)
		}
	case EnvReactionAdd, EnvReactionRemove:
		if len(e.Body) > maxBodyReactionToken {
			return Envelope{}, limitErr("a reaction body is %d bytes, at most %d", len(e.Body), maxBodyReactionToken)
		}
	case EnvHistory:
		if len(e.Body) > maxBodyHistory {
			return Envelope{}, limitErr("a history body is %d bytes, at most %d", len(e.Body), maxBodyHistory)
		}
	case EnvHistoryOptIn:
		if len(e.Body) > maxBodyOptIn {
			return Envelope{}, limitErr("an opt-in body is %d bytes, at most %d", len(e.Body), maxBodyOptIn)
		}
	case EnvAvatarRecord:
		if len(e.Body) > maxBodyAvatar {
			return Envelope{}, limitErr("an avatar record body is %d bytes, at most %d", len(e.Body), maxBodyAvatar)
		}
	default: // delete, pin, unpin
		if len(e.Body) != 0 {
			return Envelope{}, limitErr("type %d carries no body", e.Type)
		}
	}
	if e.Attachments, err = decodeAttachments(raw[6]); err != nil {
		return Envelope{}, err
	}
	if e.Previews, err = decodePreviews(raw[7]); err != nil {
		return Envelope{}, err
	}
	if e.KF, err = decodeBytes(raw[8]); err != nil || len(e.KF) != frankingKeyBytes {
		return Envelope{}, shapeErr("k_f must be %d bytes", frankingKeyBytes)
	}
	switch e.Type {
	case EnvMessage:
	case EnvHistory:
		// protocol/04 § History envelopes: names no message, carries 1 to 10
		// history parts and nothing else, and a body of the v1 form.
		if !historyShaped(e) {
			return Envelope{}, shapeErr("a history envelope breaks its rule")
		}
	case EnvHistoryOptIn:
		// protocol/04 § History envelopes: names nothing, carries nothing, says on or off.
		if e.ReplyTo != nil || e.ThreadID != nil || len(e.Attachments) > 0 || len(e.Previews) > 0 ||
			(e.Body != "on" && e.Body != "off") {
			return Envelope{}, shapeErr("a history opt-in breaks its rule")
		}
	case EnvAvatarRecord:
		// protocol/04 § History envelopes: names nothing, carries nothing, and
		// its body is non-empty canonical unpadded base64url.
		if e.ReplyTo != nil || e.ThreadID != nil || len(e.Attachments) > 0 || len(e.Previews) > 0 ||
			!avatarBodyShaped(e.Body) {
			return Envelope{}, shapeErr("an avatar record breaks its rule")
		}
	default:
		// Wire 10: a reaction body is a Unicode emoji or one custom token. Which
		// limit applies depends on its form, so this runs after every other
		// limit and before the fold's shape, as the core's Envelope::validate.
		if e.Type == EnvReactionAdd || e.Type == EnvReactionRemove {
			if err := reactionBodyOK(e.Body); err != nil {
				return Envelope{}, err
			}
		}
		// protocol/04 § Envelope (web-2b task 1): a fold names its target and carries no files.
		if e.ReplyTo == nil {
			return Envelope{}, shapeErr("type %d names its target in reply_to", e.Type)
		}
		if len(e.Attachments) > 0 || len(e.Previews) > 0 {
			return Envelope{}, shapeErr("type %d carries no attachments or previews", e.Type)
		}
	}
	if e.Type == EnvMessage || e.Type == EnvEdit {
		// Only a message's or an edit's body is rendered, so only there is a
		// <@…> a mention; a reaction's "emoji" pings no one.
		e.MentionCount = countMentions(e.Body)
	}
	return e, nil
}

// emojiToken matches a custom emoji token literally (protocol/04 § Custom
// emoji): `<:`, a name of 2 to 32 of [A-Za-z0-9_], `:`, the 32 lower-case hex
// digits of its asset_id and `>`. Any other spelling is text.
var emojiToken = regexp.MustCompile(`^<:[A-Za-z0-9_]{2,32}:[0-9a-f]{32}>$`)

// reactionBodyOK is the core's reaction_body_ok, in its order: over 68 bytes is
// a limit; a body starting `<:` that is no token is a shape; any other body
// over 32 bytes is a limit; an empty body is a shape.
func reactionBodyOK(body string) error {
	if len(body) > maxBodyReactionToken {
		return limitErr("a reaction body is %d bytes, at most %d", len(body), maxBodyReactionToken)
	}
	token := emojiToken.MatchString(body)
	if strings.HasPrefix(body, "<:") && !token {
		return shapeErr("a reaction body starting <: is one custom emoji token")
	}
	if len(body) > maxBodyReaction && !token {
		return limitErr("a reaction body is %d bytes, at most %d unless it is one custom emoji token", len(body), maxBodyReaction)
	}
	if body == "" {
		return shapeErr("a reaction body is not empty")
	}
	return nil
}

// avatarBodyShaped is the core's type-9 body rule (avatar_body_shaped):
// non-empty unpadded base64url (RFC 4648 § 5) whose unused bits are zero, so
// the body is the one encoding of the bytes it carries.
func avatarBodyShaped(body string) bool {
	if body == "" {
		return false
	}
	raw, err := base64.RawURLEncoding.Strict().DecodeString(body)
	return err == nil && base64.RawURLEncoding.EncodeToString(raw) == body
}

// historyShaped is the core's type-7 rule (Envelope::validate): reply_to and
// thread_id null, no previews, 1 to 10 parts (the 10 is a limit, checked
// before), every part of the history mime with an empty name and null w, h and
// thumb, and a body HistoryBody::parse accepts.
func historyShaped(e Envelope) bool {
	if e.ReplyTo != nil || e.ThreadID != nil || len(e.Previews) > 0 || len(e.Attachments) == 0 {
		return false
	}
	for _, a := range e.Attachments {
		if a.Mime != historyMime || a.Name != "" || a.W != nil || a.H != nil || a.Thumb != nil {
			return false
		}
	}
	return validHistoryBody(e.Body)
}

// validHistoryBody mirrors HistoryBody::parse: "v1 <request_id> <joiner_device>
// <group_id> <lo_seq> <hi_seq> <entries>", single spaces, the ids 32 lowercase
// hex digits, the numbers canonical decimal uint64, lo_seq <= hi_seq and
// entries >= 1.
func validHistoryBody(body string) bool {
	tok := strings.Split(body, " ")
	if len(tok) != 7 || tok[0] != "v1" {
		return false
	}
	for _, h := range tok[1:4] {
		if !isLowerHex32(h) {
			return false
		}
	}
	var n [3]uint64
	for i, s := range tok[4:7] {
		v, ok := canonicalUint(s)
		if !ok {
			return false
		}
		n[i] = v
	}
	return n[0] <= n[1] && n[2] >= 1
}

func isLowerHex32(s string) bool {
	if len(s) != 32 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

// canonicalUint reads ASCII digits only, no sign, no leading zero but "0"
// itself, within uint64.
func canonicalUint(s string) (uint64, bool) {
	if s == "" || (len(s) > 1 && s[0] == '0') {
		return 0, false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return 0, false
		}
	}
	v, err := strconv.ParseUint(s, 10, 64)
	return v, err == nil
}

// decodeAttachments reads element 6. The list's length is bounded before any
// member is decoded, so an abusive list costs one header read.
func decodeAttachments(raw cbor.RawMessage) ([]Attachment, error) {
	items, err := decodeArray(raw)
	if err != nil {
		return nil, shapeErr("attachments must be an array")
	}
	if len(items) > maxAttachments {
		return nil, limitErr("%d attachments, at most %d", len(items), maxAttachments)
	}
	out := make([]Attachment, 0, len(items))
	for i, it := range items {
		a, err := decodeAttachment(it)
		if err != nil {
			return nil, shapeErr("attachment %d: %v", i, err)
		}
		switch {
		case len(a.Mime) > maxMimeBytes:
			return nil, limitErr("attachment %d: mime is %d bytes, at most %d", i, len(a.Mime), maxMimeBytes)
		case len(a.Name) > maxNameBytes:
			return nil, limitErr("attachment %d: name is %d bytes, at most %d", i, len(a.Name), maxNameBytes)
		case len(a.Thumb) > maxThumbBytes:
			return nil, limitErr("attachment %d: thumb is %d bytes, at most %d", i, len(a.Thumb), maxThumbBytes)
		}
		out = append(out, a)
	}
	return out, nil
}

// fieldErr is a shape detail; its caller wraps it in E_ENVELOPE_SHAPE.
type fieldErr string

func (f fieldErr) Error() string { return string(f) }

func decodeAttachment(raw cbor.RawMessage) (Attachment, error) {
	f, err := decodeArray(raw)
	if err != nil {
		return Attachment{}, fieldErr("must be an array")
	}
	if len(f) != attachmentElements {
		return Attachment{}, fieldErr("has the wrong number of elements")
	}
	var a Attachment
	if a.BlobID, err = decodeBytes(f[0]); err != nil || len(a.BlobID) != blobIDBytes {
		return Attachment{}, fieldErr("blob_id must be 32 bytes")
	}
	if a.Key, err = decodeBytes(f[1]); err != nil || len(a.Key) != attachmentKeyBytes {
		return Attachment{}, fieldErr("key must be 32 bytes")
	}
	if a.Nonce, err = decodeBytes(f[2]); err != nil || len(a.Nonce) != attachmentNonce {
		return Attachment{}, fieldErr("nonce must be 12 bytes")
	}
	if a.Size, err = decodeUint(f[3]); err != nil {
		return Attachment{}, fieldErr("size must be a uint")
	}
	if a.Mime, err = decodeText(f[4]); err != nil {
		return Attachment{}, fieldErr("mime must be a text string")
	}
	if a.W, err = decodeNullableUint(f[5]); err != nil {
		return Attachment{}, fieldErr("w must be a uint or null")
	}
	if a.H, err = decodeNullableUint(f[6]); err != nil {
		return Attachment{}, fieldErr("h must be a uint or null")
	}
	if a.Thumb, err = decodeNullableBytes(f[7]); err != nil {
		return Attachment{}, fieldErr("thumb must be a byte string or null")
	}
	if a.Name, err = decodeText(f[8]); err != nil {
		return Attachment{}, fieldErr("name must be a text string")
	}
	return a, nil
}

// decodePreviews reads element 7, bounding the list before its members.
func decodePreviews(raw cbor.RawMessage) ([]Preview, error) {
	items, err := decodeArray(raw)
	if err != nil {
		return nil, shapeErr("previews must be an array")
	}
	if len(items) > maxPreviews {
		return nil, limitErr("%d previews, at most %d", len(items), maxPreviews)
	}
	out := make([]Preview, 0, len(items))
	for i, it := range items {
		f, err := decodeArray(it)
		if err != nil || len(f) != previewElements {
			return nil, shapeErr("preview %d must be a %d-element array", i, previewElements)
		}
		var p Preview
		var e1, e2, e3, e4 error
		p.URL, e1 = decodeText(f[0])
		p.Title, e2 = decodeText(f[1])
		p.Description, e3 = decodeText(f[2])
		p.Image, e4 = decodeNullableBytes(f[3])
		if e1 != nil || e2 != nil || e3 != nil || e4 != nil {
			return nil, shapeErr("preview %d: url, title and description are text strings, image a byte string or null", i)
		}
		switch {
		case len(p.URL) > maxPreviewURL:
			return nil, limitErr("preview %d: url is %d bytes, at most %d", i, len(p.URL), maxPreviewURL)
		case len(p.Title) > maxPreviewTitle:
			return nil, limitErr("preview %d: title is %d bytes, at most %d", i, len(p.Title), maxPreviewTitle)
		case len(p.Description) > maxPreviewDesc:
			return nil, limitErr("preview %d: description is %d bytes, at most %d", i, len(p.Description), maxPreviewDesc)
		case len(p.Image) > maxPreviewImage:
			return nil, limitErr("preview %d: image is %d bytes, at most %d", i, len(p.Image), maxPreviewImage)
		}
		out = append(out, p)
	}
	return out, nil
}

// The decoders below check each element's CBOR major type before decoding it.
// The raw elements are sub-slices of an input cborx.Unmarshal already proved
// deterministic, so each is one well-formed item.

func isNull(raw cbor.RawMessage) bool { return len(raw) == 1 && raw[0] == cborNull }

func decodeArray(raw cbor.RawMessage) ([]cbor.RawMessage, error) {
	if err := cborx.ExpectMajor(raw, cborx.MajorArray); err != nil {
		return nil, err
	}
	var out []cbor.RawMessage
	if err := cborx.Unmarshal(raw, &out); err != nil {
		return nil, err
	}
	return out, nil
}

func decodeUint(raw cbor.RawMessage) (uint64, error) {
	if err := cborx.ExpectMajor(raw, cborx.MajorUint); err != nil {
		return 0, err
	}
	var v uint64
	return v, cborx.Unmarshal(raw, &v)
}

func decodeNullableUint(raw cbor.RawMessage) (*uint64, error) {
	if isNull(raw) {
		return nil, nil
	}
	v, err := decodeUint(raw)
	if err != nil {
		return nil, err
	}
	return &v, nil
}

func decodeText(raw cbor.RawMessage) (string, error) {
	if err := cborx.ExpectMajor(raw, cborx.MajorText); err != nil {
		return "", err
	}
	var s string
	return s, cborx.Unmarshal(raw, &s)
}

func decodeBytes(raw cbor.RawMessage) ([]byte, error) {
	if err := cborx.ExpectMajor(raw, cborx.MajorBytes); err != nil {
		return nil, err
	}
	var b []byte
	if err := cborx.Unmarshal(raw, &b); err != nil {
		return nil, err
	}
	if b == nil {
		b = []byte{}
	}
	return b, nil
}

func decodeNullableBytes(raw cbor.RawMessage) ([]byte, error) {
	if isNull(raw) {
		return nil, nil
	}
	return decodeBytes(raw)
}

// decodeID reads a 16-byte bstr; id.ID's own UnmarshalCBOR refuses any other
// length, and the major check refuses a null it would never be handed.
func decodeID(raw cbor.RawMessage, out *id.ID) error {
	if err := cborx.ExpectMajor(raw, cborx.MajorBytes); err != nil {
		return err
	}
	return cborx.Unmarshal(raw, out)
}

func decodeNullableID(raw cbor.RawMessage) (*id.ID, error) {
	if isNull(raw) {
		return nil, nil
	}
	var v id.ID
	if err := decodeID(raw, &v); err != nil {
		return nil, err
	}
	return &v, nil
}

// mentionRE matches the mention spellings a readable body may carry: <@hex32>
// for a user or role, <@everyone> and <@here>. It is counted at write time
// (gap-69 §7) so AutoMod's mention-spam query is one dialect-neutral column
// rather than a JSON extraction that differs per engine.
var mentionRE = regexp.MustCompile(`<@(everyone|here|[0-9a-f]{32})>`)

// countMentions returns the number of DISTINCT mention targets, so pasting the
// same handle ten times is one mention, not ten.
func countMentions(body string) int {
	seen := map[string]bool{}
	for _, m := range mentionRE.FindAllStringSubmatch(body, -1) {
		seen[m[1]] = true
	}
	return len(seen)
}
