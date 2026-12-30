package mlswasi

import (
	"context"
	"errors"
	"fmt"

	"github.com/fxamacker/cbor/v2"
)

// ProcessedKind is the `kind` field of a public_group_process response.
type ProcessedKind uint8

const (
	KindProposal     ProcessedKind = 0
	KindCommit       ProcessedKind = 1
	KindExternalJoin ProcessedKind = 2
	KindRejected     ProcessedKind = 3
)

// ProposalKind is the RFC 9420 proposal type as protocol/02-delivery-service.md numbers it.
type ProposalKind uint8

const (
	ProposalAdd                    ProposalKind = 1
	ProposalUpdate                 ProposalKind = 2
	ProposalRemove                 ProposalKind = 3
	ProposalPSK                    ProposalKind = 4
	ProposalReInit                 ProposalKind = 5
	ProposalExternalInit           ProposalKind = 6
	ProposalGroupContextExtensions ProposalKind = 7
)

// AppliedProposal is one proposal a commit resolved. TargetLeaf is set for Remove only;
// CredentialIdentity and SignatureKey (ABI v4) are the added leaf's credential identity and
// signature key, for Add only.
type AppliedProposal struct {
	ProposalRef        []byte
	Kind               ProposalKind
	SenderLeaf         *uint32
	TargetLeaf         *uint32
	CredentialIdentity []byte
	SignatureKey       []byte
}

// Processed is one processed handshake message.
type Processed struct {
	Kind             ProcessedKind
	Epoch            uint64
	SenderLeaf       *uint32
	Staged           *uint32
	ProposalRef      []byte
	Applied          []AppliedProposal // empty unless Kind == KindCommit
	CommitterUpdated bool              // the commit carries an UpdatePath
	// NewLeaf is the leaf an EXTERNAL commit's joiner lands on once the commit is merged, and nil
	// for everything else (ABI v3). An external commit names no sender leaf, so this is the only
	// way the delivery service learns which leaf the joiner will hold.
	NewLeaf *uint32
}

// DeviceListEntry is one entry of a user's signed device list, as device_list_entries reports
// it after the guest has decoded the list and verified its ssk_signature (NV-B8).
type DeviceListEntry struct {
	DeviceID []byte
	DSKPub   []byte
	Tier     uint8
	Revoked  bool
}

// GroupInfoCheck is the public_group_group_info_validate response. SignatureOK false is a
// verification failure, not a transport error: dillad answers 422 E_COMMIT_INVALID with
// rule = "group_info_signature".
type GroupInfoCheck struct {
	Epoch                   uint64
	GroupID                 []byte
	TreeHash                []byte
	ConfirmedTranscriptHash []byte
	SignatureOK             bool
}

// ProposalDetail is the public_group_proposal_inspect response.
type ProposalDetail struct {
	Kind               ProposalKind
	SenderLeaf         *uint32
	TargetLeaf         *uint32
	CredentialIdentity []byte
}

// PrivateMessageMeta is the private_message_aad response.
type PrivateMessageMeta struct {
	AuthenticatedData []byte
	Epoch             uint64
	ContentType       uint8
}

// Member is one leaf of the public tree.
type Member struct {
	LeafIndex          uint32
	SignatureKey       []byte
	CredentialIdentity []byte
	// NotAfter is when the leaf's lifetime ends, in Unix seconds. Nil is a leaf without one: its device has
	// committed since it came in.
	NotAfter *uint64
}

// RosterLeaf is a dilla identity descriptor extracted from one authenticated MLS leaf.
type RosterLeaf struct {
	UserID   []byte
	DeviceID []byte
	DSKPub   []byte
	Tier     uint8
	Kind     uint8
}

// ExtractAuthenticatedRoster imports the supplied tree and GroupInfo through OpenMLS, which
// checks the GroupInfo signer, tree hash, and MLS leaf validity, then verifies each dilla
// CredentialIdentity's signatures against that leaf's DSK. It returns no partial roster.
// Limits are part of the ABI: at most 1500 leaves, 4 MiB tree and 64 KiB GroupInfo.
func (i *Instance) ExtractAuthenticatedRoster(ctx context.Context, tree, groupInfo []byte) ([]RosterLeaf, error) {
	if len(tree) == 0 || len(tree) > 4*1024*1024 || len(groupInfo) == 0 || len(groupInfo) > 64*1024 {
		return nil, errors.New("mlswasi: roster input exceeds its bound")
	}
	elems, err := i.call(ctx, "public_group_roster_extract", tree, groupInfo)
	if err != nil {
		return nil, err
	}
	if len(elems) != 2 {
		return nil, errors.New("mlswasi: roster response has an invalid shape")
	}
	rows, err := rawArray(elems[1])
	if err != nil || len(rows) > 1500 {
		return nil, errors.New("mlswasi: roster response exceeds its bound")
	}
	out := make([]RosterLeaf, 0, len(rows))
	for _, row := range rows {
		fields, err := rawArray(row)
		if err != nil || len(fields) != 5 {
			return nil, errors.New("mlswasi: roster leaf has an invalid shape")
		}
		var leaf RosterLeaf
		if leaf.UserID, err = rawBytes(fields[0]); err != nil || len(leaf.UserID) != 16 {
			return nil, errors.New("mlswasi: roster leaf has an invalid user id")
		}
		if leaf.DeviceID, err = rawBytes(fields[1]); err != nil || len(leaf.DeviceID) != 16 {
			return nil, errors.New("mlswasi: roster leaf has an invalid device id")
		}
		if leaf.DSKPub, err = rawBytes(fields[2]); err != nil || len(leaf.DSKPub) != 32 {
			return nil, errors.New("mlswasi: roster leaf has an invalid DSK")
		}
		tier, e1 := rawUint(fields[3])
		kind, e2 := rawUint(fields[4])
		if e1 != nil || e2 != nil || tier > 1 || kind > 1 {
			return nil, errors.New("mlswasi: roster leaf has an invalid tier or kind")
		}
		leaf.Tier, leaf.Kind = uint8(tier), uint8(kind)
		out = append(out, leaf)
	}
	return out, nil
}

// GroupState is the public_group_state response.
type GroupState struct {
	Epoch    uint64
	GroupID  []byte
	TreeHash []byte
	Binding  []byte
	Members  []Member
	// LeafCount is every occupied leaf of the tree (ABI v5). Members leaves out a leaf whose
	// credential is not a dilla identity or whose key is not 32 bytes, so a caller that adopts a
	// tree compares the two instead of trusting len(Members).
	LeafCount uint64
	// ExternalSenders is the group context's external_senders extension, in extension order, empty
	// when the extension is absent (ABI v6). An external proposal verifies only under one of these
	// keys, so a caller that adopts a tree checks them against the instance's own.
	ExternalSenders []ExternalSender
	// ContextIsDillas: the group's suite, version and context extensions are exactly what the core
	// writes for its binding and external senders (ABI v12).
	ContextIsDillas bool
}

// ExternalSender is one entry of a group's external_senders extension (RFC 9420 §12.1.8.1).
type ExternalSender struct {
	// CredentialType is the RFC 9420 code point (1 = basic).
	CredentialType uint16
	// Credential is the credential's content: a basic credential's identity bytes.
	Credential   []byte
	SignatureKey []byte
}

// KeyPackageInfo is the validate_key_package response.
type KeyPackageInfo struct {
	DeviceID   []byte
	UserID     []byte
	LastResort bool
	NotAfter   uint64
	KPRef      []byte // the RFC 9420 KeyPackageRef, the key_packages primary key
	// SignatureKey is the KeyPackage leaf's signature key (ABI v4), the key its signatures verify
	// under. The delivery service binds it to the publishing device's registered key.
	SignatureKey []byte
	// Credential is the exact leaf BasicCredential identity bytes validated from this KeyPackage (ABI v8).
	Credential []byte
}

func rawProposalKind(raw cbor.RawMessage) (ProposalKind, error) {
	v, err := rawUint(raw)
	if err != nil {
		return 0, err
	}
	if v < uint64(ProposalAdd) || v > uint64(ProposalGroupContextExtensions) {
		return 0, fmt.Errorf("mlswasi: proposal kind %d is outside 1..7", v)
	}
	return ProposalKind(v), nil
}

func decodeApplied(raw cbor.RawMessage) ([]AppliedProposal, error) {
	items, err := rawArray(raw)
	if err != nil {
		return nil, err
	}
	out := make([]AppliedProposal, 0, len(items))
	for _, item := range items {
		fields, err := rawArray(item)
		if err != nil {
			return nil, err
		}
		if err := expectLen(fields, 6, "applied proposal"); err != nil {
			return nil, err
		}
		var a AppliedProposal
		if a.ProposalRef, err = rawBytes(fields[0]); err != nil {
			return nil, err
		}
		if a.Kind, err = rawProposalKind(fields[1]); err != nil {
			return nil, err
		}
		if a.SenderLeaf, err = rawOptUint32(fields[2]); err != nil {
			return nil, err
		}
		if a.TargetLeaf, err = rawOptUint32(fields[3]); err != nil {
			return nil, err
		}
		if a.CredentialIdentity, err = rawOptBytes(fields[4]); err != nil {
			return nil, err
		}
		if a.SignatureKey, err = rawOptBytes(fields[5]); err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, nil
}

// PublicGroup is a handle into one instance's module memory. It is valid only
// inside the instance that created it and only until Close.
type PublicGroup struct {
	inst   *Instance
	handle uint32
}

// PublicGroupFromExternal imports a ratchet tree and a GroupInfo, the DS's
// restore path.
func (i *Instance) PublicGroupFromExternal(ctx context.Context, ratchetTree, groupInfo []byte) (*PublicGroup, error) {
	elems, err := i.call(ctx, "public_group_create", ratchetTree, groupInfo)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 6, "public_group_create"); err != nil {
		return nil, err
	}
	handle, err := rawUint32(elems[1])
	if err != nil {
		return nil, err
	}
	return &PublicGroup{inst: i, handle: handle}, nil
}

// PublicGroupImport restores a group from a versioned state blob produced by
// ExportState.
func (i *Instance) PublicGroupImport(ctx context.Context, state, groupID []byte) (*PublicGroup, error) {
	elems, err := i.call(ctx, "public_group_import_state", state, groupID)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 3, "public_group_import_state"); err != nil {
		return nil, err
	}
	handle, err := rawUint32(elems[1])
	if err != nil {
		return nil, err
	}
	return &PublicGroup{inst: i, handle: handle}, nil
}

// ExportState returns the versioned state blob dillad persists.
func (g *PublicGroup) ExportState(ctx context.Context) ([]byte, error) {
	elems, err := g.inst.call(ctx, "public_group_export_state", uint64(g.handle))
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "public_group_export_state"); err != nil {
		return nil, err
	}
	return rawBytes(elems[1])
}

// Close releases the handle inside the guest.
func (g *PublicGroup) Close(ctx context.Context) error {
	elems, err := g.inst.call(ctx, "public_group_close", uint64(g.handle))
	if err != nil {
		return err
	}
	return expectLen(elems, 1, "public_group_close")
}

// Process validates one MLS handshake message against the public state. It
// writes nothing: a commit yields a staged handle that Merge consumes.
func (g *PublicGroup) Process(ctx context.Context, mlsMessage []byte) (Processed, error) {
	elems, err := g.inst.call(ctx, "public_group_process", uint64(g.handle), mlsMessage)
	if err != nil {
		return Processed{}, err
	}
	if err := expectLen(elems, 9, "public_group_process"); err != nil {
		return Processed{}, err
	}
	kind, err := rawUint(elems[1])
	if err != nil {
		return Processed{}, err
	}
	if kind > uint64(KindRejected) {
		return Processed{}, fmt.Errorf("mlswasi: unknown processed kind %d", kind)
	}
	p := Processed{Kind: ProcessedKind(kind)}
	if p.Epoch, err = rawUint(elems[2]); err != nil {
		return Processed{}, err
	}
	if p.SenderLeaf, err = rawOptUint32(elems[3]); err != nil {
		return Processed{}, err
	}
	if p.Staged, err = rawOptUint32(elems[4]); err != nil {
		return Processed{}, err
	}
	if p.ProposalRef, err = rawOptBytes(elems[5]); err != nil {
		return Processed{}, err
	}
	if p.Applied, err = decodeApplied(elems[6]); err != nil {
		return Processed{}, err
	}
	if p.CommitterUpdated, err = rawBool(elems[7]); err != nil {
		return Processed{}, err
	}
	if p.NewLeaf, err = rawOptUint32(elems[8]); err != nil {
		return Processed{}, err
	}
	return p, nil
}

// Merge applies a staged commit and returns the new epoch.
func (g *PublicGroup) Merge(ctx context.Context, staged uint32) (uint64, error) {
	elems, err := g.inst.call(ctx, "public_group_merge", uint64(g.handle), uint64(staged))
	if err != nil {
		return 0, err
	}
	if err := expectLen(elems, 2, "public_group_merge"); err != nil {
		return 0, err
	}
	return rawUint(elems[1])
}

// Tree exports the ratchet tree the DS serves to joiners.
func (g *PublicGroup) Tree(ctx context.Context) (tree, treeHash []byte, epoch uint64, err error) {
	elems, err := g.inst.call(ctx, "public_group_tree", uint64(g.handle))
	if err != nil {
		return nil, nil, 0, err
	}
	if err := expectLen(elems, 4, "public_group_tree"); err != nil {
		return nil, nil, 0, err
	}
	if tree, err = rawBytes(elems[1]); err != nil {
		return nil, nil, 0, err
	}
	if treeHash, err = rawBytes(elems[2]); err != nil {
		return nil, nil, 0, err
	}
	if epoch, err = rawUint(elems[3]); err != nil {
		return nil, nil, 0, err
	}
	return tree, treeHash, epoch, nil
}

// State returns the epoch, identifiers, dilla_binding and members.
func (g *PublicGroup) State(ctx context.Context) (GroupState, error) {
	elems, err := g.inst.call(ctx, "public_group_state", uint64(g.handle))
	if err != nil {
		return GroupState{}, err
	}
	if err := expectLen(elems, 9, "public_group_state"); err != nil {
		return GroupState{}, err
	}
	var s GroupState
	if s.Epoch, err = rawUint(elems[1]); err != nil {
		return GroupState{}, err
	}
	if s.GroupID, err = rawBytes(elems[2]); err != nil {
		return GroupState{}, err
	}
	if s.TreeHash, err = rawBytes(elems[3]); err != nil {
		return GroupState{}, err
	}
	if s.Binding, err = rawBytes(elems[4]); err != nil {
		return GroupState{}, err
	}
	members, err := rawArray(elems[5])
	if err != nil {
		return GroupState{}, err
	}
	s.Members = make([]Member, 0, len(members))
	for _, rawMember := range members {
		fields, err := rawArray(rawMember)
		if err != nil {
			return GroupState{}, err
		}
		if err := expectLen(fields, 4, "public_group_state member"); err != nil {
			return GroupState{}, err
		}
		var m Member
		if m.LeafIndex, err = rawUint32(fields[0]); err != nil {
			return GroupState{}, err
		}
		if m.SignatureKey, err = rawBytes(fields[1]); err != nil {
			return GroupState{}, err
		}
		if m.CredentialIdentity, err = rawBytes(fields[2]); err != nil {
			return GroupState{}, err
		}
		if !isNull(fields[3]) {
			notAfter, err := rawUint(fields[3])
			if err != nil {
				return GroupState{}, err
			}
			m.NotAfter = &notAfter
		}
		s.Members = append(s.Members, m)
	}
	if s.LeafCount, err = rawUint(elems[6]); err != nil {
		return GroupState{}, err
	}
	if s.ExternalSenders, err = decodeExternalSenders(elems[7]); err != nil {
		return GroupState{}, err
	}
	if s.ContextIsDillas, err = rawBool(elems[8]); err != nil {
		return GroupState{}, err
	}
	return s, nil
}

// decodeExternalSenders reads public_group_state's element 8 (ABI v6): an array of
// [credential_type, credential, signature_key].
func decodeExternalSenders(raw cbor.RawMessage) ([]ExternalSender, error) {
	items, err := rawArray(raw)
	if err != nil {
		return nil, err
	}
	out := make([]ExternalSender, 0, len(items))
	for _, item := range items {
		fields, err := rawArray(item)
		if err != nil {
			return nil, err
		}
		if err := expectLen(fields, 3, "public_group_state external sender"); err != nil {
			return nil, err
		}
		var s ExternalSender
		credentialType, err := rawUint(fields[0])
		if err != nil {
			return nil, err
		}
		if credentialType > 0xffff {
			return nil, fmt.Errorf("mlswasi: external sender credential type %d is not a u16", credentialType)
		}
		s.CredentialType = uint16(credentialType)
		if s.Credential, err = rawBytes(fields[1]); err != nil {
			return nil, err
		}
		if s.SignatureKey, err = rawBytes(fields[2]); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, nil
}

// ProposalPut adds (op 0, blob = the proposal), removes (op 1, blob = the
// proposal ref) or clears (op 2, blob = nil) the guest's proposal queue.
func (g *PublicGroup) ProposalPut(ctx context.Context, op uint8, blob []byte) ([]byte, error) {
	var arg any = blob
	if blob == nil {
		arg = nil
	}
	elems, err := g.inst.call(ctx, "public_group_proposal_put", uint64(g.handle), uint64(op), arg)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "public_group_proposal_put"); err != nil {
		return nil, err
	}
	return rawOptBytes(elems[1])
}

// ProposalList returns the queued proposals as (ref, proposal) pairs.
func (g *PublicGroup) ProposalList(ctx context.Context) ([][2][]byte, error) {
	elems, err := g.inst.call(ctx, "public_group_proposal_list", uint64(g.handle))
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "public_group_proposal_list"); err != nil {
		return nil, err
	}
	rows, err := rawArray(elems[1])
	if err != nil {
		return nil, err
	}
	out := make([][2][]byte, 0, len(rows))
	for _, row := range rows {
		pair, err := rawArray(row)
		if err != nil {
			return nil, err
		}
		if err := expectLen(pair, 2, "proposal pair"); err != nil {
			return nil, err
		}
		ref, err := rawBytes(pair[0])
		if err != nil {
			return nil, err
		}
		proposal, err := rawBytes(pair[1])
		if err != nil {
			return nil, err
		}
		out = append(out, [2][]byte{ref, proposal})
	}
	return out, nil
}

// QueuedRef is one proposal QueueJudge is asked about. Rehearsed says that its KeyPackage was built into
// a commit before: that answer never changes, and it is the dear part of the question.
type QueuedRef struct {
	Ref       []byte
	Rehearsed bool
}

// QueueVerdict is QueueJudge's answer for one proposal. Exactly one of Fits and Missing may be true;
// neither is a refusal, and Rule then names what the proposal breaks.
type QueueVerdict struct {
	Fits bool
	// Missing: the guest's queue holds no such proposal, so nothing was judged.
	Missing bool
	Rule    string
}

// MayBeLife reports whether a refusal may be for the KeyPackage's life, which the guest judges by its clock.
func (v QueueVerdict) MayBeLife() bool {
	return v.Rule == "the KeyPackage does not suit the group" || v.Rule == "a commit cannot be built with the KeyPackage"
}

func oneIf(b bool) uint64 {
	if b {
		return 1
	}
	return 0
}

// QueueJudge says of each of judged, in order, whether a member can commit it with everything else in
// the guest's queue (ABI v12), which holds what the members were handed in this epoch: of two Adds that
// share a key neither fits. Without againstQueue an Add is held against the tree alone.
func (g *PublicGroup) QueueJudge(ctx context.Context, againstQueue bool, judged []QueuedRef) ([]QueueVerdict, error) {
	items := make([][2]any, 0, len(judged))
	for _, j := range judged {
		items = append(items, [2]any{j.Ref, oneIf(j.Rehearsed)})
	}
	elems, err := g.inst.call(ctx, "public_group_queue_judge", uint64(g.handle), oneIf(againstQueue), items)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "public_group_queue_judge"); err != nil {
		return nil, err
	}
	rows, err := rawArray(elems[1])
	if err != nil {
		return nil, err
	}
	if err := expectLen(rows, len(judged), "public_group_queue_judge verdicts"); err != nil {
		return nil, err
	}
	out := make([]QueueVerdict, 0, len(rows))
	for _, row := range rows {
		fields, err := rawArray(row)
		if err != nil {
			return nil, err
		}
		if err := expectLen(fields, 2, "public_group_queue_judge verdict"); err != nil {
			return nil, err
		}
		code, err := rawUint(fields[0])
		if err != nil {
			return nil, err
		}
		if code > 2 {
			return nil, fmt.Errorf("mlswasi: queue verdict %d is unknown", code)
		}
		rule, err := rawText(fields[1])
		if err != nil {
			return nil, err
		}
		out = append(out, QueueVerdict{Fits: code == 0, Missing: code == 2, Rule: rule})
	}
	return out, nil
}

// ValidateKeyPackage runs the RFC 9420 validation plus dilla's own checks.
func (i *Instance) ValidateKeyPackage(ctx context.Context, keyPackage []byte) (KeyPackageInfo, error) {
	elems, err := i.call(ctx, "validate_key_package", keyPackage)
	if err != nil {
		return KeyPackageInfo{}, err
	}
	return decodeKeyPackageInfo(elems)
}

// WelcomeKeyPackageRefs strictly parses an MLS Welcome and returns every KeyPackageRef it names.
// The caller must enforce the expected recipient count and bind each ref to a target device.
func (i *Instance) WelcomeKeyPackageRefs(ctx context.Context, welcome []byte) ([][]byte, error) {
	elems, err := i.call(ctx, "welcome_key_package_refs", welcome)
	if err != nil {
		return nil, err
	}
	return decodeWelcomeKeyPackageRefs(elems)
}

func decodeWelcomeKeyPackageRefs(elems []cbor.RawMessage) ([][]byte, error) {
	if err := expectLen(elems, 2, "welcome_key_package_refs"); err != nil {
		return nil, err
	}
	rows, err := rawArray(elems[1])
	if err != nil {
		return nil, fmt.Errorf("mlswasi: welcome_key_package_refs recipients: %w", err)
	}
	if len(rows) > 4096 {
		return nil, fmt.Errorf("mlswasi: welcome_key_package_refs has %d recipients, maximum is 4096", len(rows))
	}
	refs := make([][]byte, 0, len(rows))
	for index, row := range rows {
		ref, err := rawBytesExact(row, 32, "welcome recipient KeyPackageRef")
		if err != nil {
			return nil, fmt.Errorf("mlswasi: welcome_key_package_refs recipient %d: %w", index, err)
		}
		refs = append(refs, ref)
	}
	return refs, nil
}

func decodeKeyPackageInfo(elems []cbor.RawMessage) (KeyPackageInfo, error) {
	if err := expectLen(elems, 8, "validate_key_package"); err != nil {
		return KeyPackageInfo{}, err
	}
	var info KeyPackageInfo
	var err error
	if info.DeviceID, err = rawBytesExact(elems[1], 16, "device_id"); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.UserID, err = rawBytesExact(elems[2], 16, "user_id"); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.LastResort, err = rawBool(elems[3]); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.NotAfter, err = rawUint(elems[4]); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.KPRef, err = rawBytesExact(elems[5], 32, "kp_ref"); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.SignatureKey, err = rawBytesExact(elems[6], 32, "signature_key"); err != nil {
		return KeyPackageInfo{}, err
	}
	if info.Credential, err = rawBytes(elems[7]); err != nil {
		return KeyPackageInfo{}, err
	}
	if len(info.Credential) < 1 || len(info.Credential) > 8192 {
		return KeyPackageInfo{}, fmt.Errorf("mlswasi: validate_key_package credential has %d bytes, want 1..8192", len(info.Credential))
	}
	return info, nil
}

func rawBytesExact(raw cbor.RawMessage, want int, field string) ([]byte, error) {
	b, err := rawBytes(raw)
	if err != nil {
		return nil, err
	}
	if len(b) != want {
		return nil, fmt.Errorf("mlswasi: validate_key_package %s has %d bytes, want %d", field, len(b), want)
	}
	return b, nil
}

// ExternalProposeAdd signs an external Add proposal as the instance.
func (i *Instance) ExternalProposeAdd(ctx context.Context, groupID []byte, epoch uint64, keyPackage, signingKey []byte) ([]byte, error) {
	elems, err := i.call(ctx, "external_propose_add", groupID, epoch, keyPackage, signingKey)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "external_propose_add"); err != nil {
		return nil, err
	}
	return rawBytes(elems[1])
}

// ExternalProposeRemove signs an external Remove proposal as the instance.
func (i *Instance) ExternalProposeRemove(ctx context.Context, groupID []byte, epoch uint64, leafIndex uint32, signingKey []byte) ([]byte, error) {
	elems, err := i.call(ctx, "external_propose_remove", groupID, epoch, uint64(leafIndex), signingKey)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "external_propose_remove"); err != nil {
		return nil, err
	}
	return rawBytes(elems[1])
}

// ValidateGroupInfo verifies an uploaded GroupInfo against the signature key the DS already holds
// for signerLeaf. The caller names the leaf because VerifiableGroupInfo::signer() is pub(crate) in
// OpenMLS 0.9.0; dillad always has it, from the public_group_process that returned it for the
// commit this GroupInfo accompanies (interfaces.md §0.1 D17).
func (g *PublicGroup) ValidateGroupInfo(ctx context.Context, groupInfo []byte, signerLeaf uint32) (GroupInfoCheck, error) {
	elems, err := g.inst.call(ctx, "public_group_group_info_validate",
		uint64(g.handle), groupInfo, uint64(signerLeaf))
	if err != nil {
		return GroupInfoCheck{}, err
	}
	return decodeGroupInfoCheck(elems, "public_group_group_info_validate")
}

// ValidateStagedGroupInfo verifies an uploaded GroupInfo against the key the COMMITTER of the
// staged commit holds in the epoch that commit produces (ABI v3). It is the check invariant 4
// step (6) needs on the external path: the joiner of an external commit is in no leaf of the
// current tree, so ValidateGroupInfo has no key to check against, and its key exists only in the
// staged commit's UpdatePath. The staged handle is read, never consumed.
func (g *PublicGroup) ValidateStagedGroupInfo(ctx context.Context, staged uint32, groupInfo []byte) (GroupInfoCheck, error) {
	elems, err := g.inst.call(ctx, "public_group_staged_group_info_validate",
		uint64(g.handle), uint64(staged), groupInfo)
	if err != nil {
		return GroupInfoCheck{}, err
	}
	return decodeGroupInfoCheck(elems, "public_group_staged_group_info_validate")
}

// GroupInfoServes reports whether a device can join the group by groupInfo (ABI v12): it describes the
// group as it is now and names signerLeaf, the key to join by can be encrypted to, and it brings no tree
// of its own. It does not verify the signature; ValidateGroupInfo and ValidateStagedGroupInfo do.
func (g *PublicGroup) GroupInfoServes(ctx context.Context, groupInfo []byte, signerLeaf uint32) (bool, error) {
	const what = "public_group_group_info_serves"
	elems, err := g.inst.call(ctx, what, uint64(g.handle), groupInfo, uint64(signerLeaf))
	if err != nil {
		return false, err
	}
	if err := expectLen(elems, 2, what); err != nil {
		return false, err
	}
	return rawBool(elems[1])
}

// BrokenNodes counts the nodes of the tree, leaves and parents, that nobody can encrypt to or that share
// their key with another (ABI v12). A tree that is adopted has none.
func (g *PublicGroup) BrokenNodes(ctx context.Context) (int, error) {
	const what = "public_group_broken_nodes"
	elems, err := g.inst.call(ctx, what, uint64(g.handle))
	if err != nil {
		return 0, err
	}
	if err := expectLen(elems, 2, what); err != nil {
		return 0, err
	}
	n, err := rawUint(elems[1])
	return int(n), err // at most twice the group's leaves
}

// DeviceListEntries decodes a user's signed device list inside the guest, verifies its
// ssk_signature against sskPub and that it names userID, and returns every entry, revoked ones
// flagged (ABI v3, NV-B8). A list that does not verify is an *ABIError with code E_CREDENTIAL.
func (i *Instance) DeviceListEntries(ctx context.Context, list, sskPub, userID []byte) ([]DeviceListEntry, error) {
	elems, err := i.call(ctx, "device_list_entries", list, sskPub, userID)
	if err != nil {
		return nil, err
	}
	if err := expectLen(elems, 2, "device_list_entries"); err != nil {
		return nil, err
	}
	rows, err := rawArray(elems[1])
	if err != nil {
		return nil, err
	}
	out := make([]DeviceListEntry, 0, len(rows))
	for _, row := range rows {
		fields, err := rawArray(row)
		if err != nil {
			return nil, err
		}
		if err := expectLen(fields, 4, "device list entry"); err != nil {
			return nil, err
		}
		var e DeviceListEntry
		if e.DeviceID, err = rawBytes(fields[0]); err != nil {
			return nil, err
		}
		if e.DSKPub, err = rawBytes(fields[1]); err != nil {
			return nil, err
		}
		tier, err := rawUint(fields[2])
		if err != nil {
			return nil, err
		}
		if tier > 255 {
			return nil, fmt.Errorf("mlswasi: device list tier %d does not fit a byte", tier)
		}
		e.Tier = uint8(tier)
		if e.Revoked, err = rawBool(fields[3]); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, nil
}

// DeviceListEntries is Instance.DeviceListEntries on the instance this group lives in, for a caller
// that holds the group and must not acquire a second instance to verify a device list with.
func (g *PublicGroup) DeviceListEntries(ctx context.Context, list, sskPub, userID []byte) ([]DeviceListEntry, error) {
	return g.inst.DeviceListEntries(ctx, list, sskPub, userID)
}

func decodeGroupInfoCheck(elems []cbor.RawMessage, what string) (GroupInfoCheck, error) {
	if err := expectLen(elems, 6, what); err != nil {
		return GroupInfoCheck{}, err
	}
	var err error
	var c GroupInfoCheck
	if c.Epoch, err = rawUint(elems[1]); err != nil {
		return GroupInfoCheck{}, err
	}
	if c.GroupID, err = rawBytes(elems[2]); err != nil {
		return GroupInfoCheck{}, err
	}
	if c.TreeHash, err = rawBytes(elems[3]); err != nil {
		return GroupInfoCheck{}, err
	}
	if c.ConfirmedTranscriptHash, err = rawBytes(elems[4]); err != nil {
		return GroupInfoCheck{}, err
	}
	if c.SignatureOK, err = rawBool(elems[5]); err != nil {
		return GroupInfoCheck{}, err
	}
	return c, nil
}

// ProposalInspect reports the kind and target of one queued proposal. The DS calls it on
// POST /v1/groups/{id}/proposal only: for its own proposals it knows both by construction.
func (g *PublicGroup) ProposalInspect(ctx context.Context, proposalRef []byte) (ProposalDetail, error) {
	elems, err := g.inst.call(ctx, "public_group_proposal_inspect", uint64(g.handle), proposalRef)
	if err != nil {
		return ProposalDetail{}, err
	}
	if err := expectLen(elems, 5, "public_group_proposal_inspect"); err != nil {
		return ProposalDetail{}, err
	}
	var d ProposalDetail
	if d.Kind, err = rawProposalKind(elems[1]); err != nil {
		return ProposalDetail{}, err
	}
	if d.SenderLeaf, err = rawOptUint32(elems[2]); err != nil {
		return ProposalDetail{}, err
	}
	if d.TargetLeaf, err = rawOptUint32(elems[3]); err != nil {
		return ProposalDetail{}, err
	}
	if d.CredentialIdentity, err = rawOptBytes(elems[4]); err != nil {
		return ProposalDetail{}, err
	}
	return d, nil
}

// Discard releases a staged commit the caller decided not to merge. Every DS refusal path after
// Process must call it — Merge is the only other consumer of a staged handle, and merging is
// exactly what a refusal must not do, so without Discard a client that retries a malformed commit
// in a loop grows the guest's handle table without bound. Discarding an unknown handle is an
// *ABIError with code E_ABI_HANDLE.
func (g *PublicGroup) Discard(ctx context.Context, staged uint32) error {
	elems, err := g.inst.call(ctx, "public_group_staged_discard", uint64(g.handle), uint64(staged))
	if err != nil {
		return err
	}
	return expectLen(elems, 1, "public_group_staged_discard")
}

// PoolSize is how many instances Acquire can hand out at once. It is read by internal/ds, whose
// live-group cache must stay strictly below it or Acquire blocks forever.
func (r *Runtime) PoolSize() int { return r.poolSize }

// PrivateMessageAAD reads the 32-byte franking commitment and the epoch out of a PrivateMessage
// without decrypting it. A message whose authenticated_data is not exactly 32 bytes comes back as
// an *ABIError with code E_ABI_SHAPE, which the DS maps to 422 E_COMMITMENT_INVALID.
func (i *Instance) PrivateMessageAAD(ctx context.Context, privateMessage []byte) (PrivateMessageMeta, error) {
	elems, err := i.call(ctx, "private_message_aad", privateMessage)
	if err != nil {
		return PrivateMessageMeta{}, err
	}
	if err := expectLen(elems, 4, "private_message_aad"); err != nil {
		return PrivateMessageMeta{}, err
	}
	var m PrivateMessageMeta
	if m.AuthenticatedData, err = rawBytes(elems[1]); err != nil {
		return PrivateMessageMeta{}, err
	}
	if m.Epoch, err = rawUint(elems[2]); err != nil {
		return PrivateMessageMeta{}, err
	}
	contentType, err := rawUint(elems[3])
	if err != nil {
		return PrivateMessageMeta{}, err
	}
	// RFC 9420's ContentType is 1 application, 2 proposal, 3 commit; 0 is `reserved`.
	if contentType < 1 || contentType > 3 {
		return PrivateMessageMeta{}, fmt.Errorf("mlswasi: content_type %d is outside 1..3", contentType)
	}
	m.ContentType = uint8(contentType)
	return m, nil
}
