package service

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"math"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// Batch 4: the server's voice moderation actions (feed kind 11) as sealed moderation cases. They live in their own
// state area, read as their own page (operation 65, app operation 165), so a client that decodes page 60 strictly never
// meets one. A case holds ids, the action code and the time: never a name or content.

const (
	voiceCaseStateArea = uint64(10)
	voiceCaseVersion   = uint64(1)
	voiceCaseKeyPrefix = "vc1-"
	// voiceCaseMaxValue bounds a stored case: eleven fields, ids and integers only.
	voiceCaseMaxValue = 512
)

// The voice moderation actions (dillad's voice_moderation_events.action, feed kind 11).
const (
	VoiceActionMute       uint8 = 1
	VoiceActionUnmute     uint8 = 2
	VoiceActionDeafen     uint8 = 3
	VoiceActionUndeafen   uint8 = 4
	VoiceActionMove       uint8 = 5
	VoiceActionDisconnect uint8 = 6
)

// voicePurgeCursorKey is where the voice purge keeps its place, in the purge cursors' area: a run resumes after the last
// case the previous one reached, so its tombstones never fill the page.
var voicePurgeCursorKey = []byte("dilla.bot.moderation.voice-purge-cursor.v1")

var (
	// ErrVoiceCaseState is a voice case, a request for one or a stored one that is not well formed.
	ErrVoiceCaseState = errors.New("invalid voice moderation case")
)

// VoiceCase is one voice moderation action. Channel is all zero for the community-wide mute and deafen; ToChannel is
// set for a move only.
type VoiceCase struct {
	EventID, Actor, Target, Channel id.ID
	ToChannel                       *id.ID
	Action                          uint8
	At                              time.Time
}

func (c VoiceCase) valid() bool {
	if c.EventID.IsZero() || c.Actor.IsZero() || c.Target.IsZero() || c.Action < VoiceActionMute || c.Action > VoiceActionDisconnect {
		return false
	}
	if (c.Action == VoiceActionMove) != (c.ToChannel != nil) || c.ToChannel != nil && c.ToChannel.IsZero() {
		return false
	}
	ms := c.At.UnixMilli()
	return ms > 0
}

// voiceCaseKey is `vc1-<hex(MaxUint64 - at_ms, 8 bytes big-endian)><hex(event_id)>`: an ascending scan is newest first.
func voiceCaseKey(eventID id.ID, at time.Time) []byte {
	var inv [8]byte
	binary.BigEndian.PutUint64(inv[:], math.MaxUint64-uint64(at.UnixMilli()))
	return []byte(voiceCaseKeyPrefix + hex.EncodeToString(inv[:]) + hex.EncodeToString(eventID[:]))
}

// voiceCaseBoundary is the key of no event at at: every case key of an event at at or before it sorts at or after it.
func voiceCaseBoundary(at time.Time) []byte {
	var inv [8]byte
	binary.BigEndian.PutUint64(inv[:], math.MaxUint64-uint64(max(at.UnixMilli(), 0)))
	return []byte(voiceCaseKeyPrefix + hex.EncodeToString(inv[:]))
}

// VoiceCaseSink records and reads the installation's voice cases in encrypted helper state.
type VoiceCaseSink struct {
	native  moderationCaseNative
	binding native.Binding
	now     func() time.Time
}

// NewVoiceCaseSink binds a sink to n's installation.
func NewVoiceCaseSink(n moderationCaseNative, now func() time.Time) (*VoiceCaseSink, error) {
	if now == nil {
		now = time.Now
	}
	if n == nil {
		return nil, ErrVoiceCaseState
	}
	b := n.Binding()
	if b.Instance.IsZero() || b.Community.IsZero() || b.Installation.IsZero() {
		return nil, ErrModerationCaseBinding
	}
	return &VoiceCaseSink{native: n, binding: b, now: now}, nil
}

func (s *VoiceCaseSink) encode(c VoiceCase) ([]byte, error) {
	var to any
	if c.ToChannel != nil {
		to = *c.ToChannel
	}
	return cborx.Marshal([]any{voiceCaseVersion, s.binding.Instance, s.binding.Community, s.binding.Installation, c.EventID, c.Actor, c.Target,
		uint64(c.Action), c.Channel, to, uint64(c.At.UnixMilli())})
}

func decodeVoiceCase(raw []byte, binding native.Binding) (VoiceCase, error) {
	var a []any
	if len(raw) == 0 || len(raw) > voiceCaseMaxValue || cborx.CheckDeterministic(raw) != nil || cborx.Unmarshal(raw, &a) != nil || len(a) != 11 ||
		a[0] != voiceCaseVersion {
		return VoiceCase{}, ErrVoiceCaseState
	}
	ids := make([]id.ID, 0, 7)
	for _, i := range []int{1, 2, 3, 4, 5, 6, 8} {
		v, ok := moderationCaseID(a[i])
		if !ok {
			return VoiceCase{}, ErrVoiceCaseState
		}
		ids = append(ids, v)
	}
	if ids[0] != binding.Instance || ids[1] != binding.Community || ids[2] != binding.Installation {
		return VoiceCase{}, ErrModerationCaseBinding
	}
	c := VoiceCase{EventID: ids[3], Actor: ids[4], Target: ids[5], Channel: ids[6]}
	action, ok := a[7].(uint64)
	if !ok || action > math.MaxUint8 {
		return VoiceCase{}, ErrVoiceCaseState
	}
	c.Action = uint8(action)
	if a[9] != nil {
		to, ok := moderationCaseID(a[9])
		if !ok {
			return VoiceCase{}, ErrVoiceCaseState
		}
		c.ToChannel = &to
	}
	ms, ok := a[10].(uint64)
	if !ok || ms == 0 || ms > math.MaxInt64 {
		return VoiceCase{}, ErrVoiceCaseState
	}
	c.At = time.UnixMilli(int64(ms))
	if !c.valid() {
		return VoiceCase{}, ErrVoiceCaseState
	}
	return c, nil
}

// Record seals c as a voice case. A case of the same event already recorded is left as it is (the feed replays a
// snapshot's events, so one action arrives more than once), and so is one older than the cases are kept.
func (s *VoiceCaseSink) Record(ctx context.Context, c VoiceCase) error {
	if s == nil || ctx == nil || !c.valid() {
		return ErrVoiceCaseState
	}
	if !c.At.After(s.now().Add(-moderationCaseRetention)) {
		return nil
	}
	key := voiceCaseKey(c.EventID, c.At)
	current, err := s.native.StateGet(ctx, voiceCaseStateArea, key)
	if err != nil {
		return err
	}
	if current.Revision > 0 && !current.Tombstone {
		return nil
	}
	value, err := s.encode(c)
	if err != nil {
		return err
	}
	_, txErr := s.native.StateTransaction(ctx, id.New(), []native.StateChange{{Area: voiceCaseStateArea, Key: key, ExpectedRevision: current.Revision, Value: value}})
	if txErr == nil {
		return nil
	}
	actual, readErr := s.native.StateGet(ctx, voiceCaseStateArea, key)
	if readErr == nil && actual.Revision > current.Revision && !actual.Tombstone {
		return nil // written, by this attempt whose answer was lost or by a concurrent one
	}
	return fmt.Errorf("record voice case: %w", txErr)
}

// list is the unguarded storage primitive, newest first. Callers use VoiceCaseReader, which checks view_audit_log first.
func (s *VoiceCaseSink) list(ctx context.Context, after []byte, limit uint64) ([]VoiceCase, []byte, error) {
	if s == nil || ctx == nil || limit == 0 || limit > moderationCaseScanLimit || after != nil && (len(after) == 0 || len(after) > moderationCaseMaxCursor) {
		return nil, nil, ErrVoiceCaseState
	}
	page, err := s.native.StateScan(ctx, voiceCaseStateArea, after, limit)
	if err != nil {
		return nil, nil, err
	}
	rows := make([]VoiceCase, 0, len(page.Entries))
	for _, entry := range page.Entries {
		if entry.Tombstone {
			continue
		}
		row, decErr := decodeVoiceCase(entry.Value, s.binding)
		if decErr != nil {
			return nil, nil, decErr
		}
		if !bytes.Equal(entry.Key, voiceCaseKey(row.EventID, row.At)) {
			return nil, nil, ErrVoiceCaseState
		}
		rows = append(rows, row)
	}
	return rows, append([]byte(nil), page.Next...), nil
}

// PurgeExpired removes the expired cases of at most one state page, scanning after `after` (nil: from the start of the
// expired region) and answers the cursor of the next page (nil once the region is done). Keys sort newest first, so the
// cases older than moderationCaseRetention (90 days) are the ones from the retention boundary on; a cursor before that
// boundary (left by a run when fewer cases had expired) starts at the boundary instead.
func (s *VoiceCaseSink) PurgeExpired(ctx context.Context, after []byte) (int, []byte, error) {
	if s == nil || ctx == nil || after != nil && (len(after) == 0 || len(after) > moderationCaseMaxCursor) {
		return 0, nil, ErrVoiceCaseState
	}
	boundary := voiceCaseBoundary(s.now().Add(-moderationCaseRetention))
	if after == nil || bytes.Compare(after, boundary) < 0 {
		after = boundary
	}
	page, err := s.native.StateScan(ctx, voiceCaseStateArea, after, moderationCaseScanLimit)
	if err != nil {
		return 0, nil, err
	}
	removed := 0
	for _, entry := range page.Entries {
		if entry.Tombstone || !bytes.HasPrefix(entry.Key, []byte(voiceCaseKeyPrefix)) {
			continue
		}
		_, txErr := s.native.StateTransaction(ctx, id.New(), []native.StateChange{{Area: voiceCaseStateArea, Key: entry.Key, ExpectedRevision: entry.Revision}})
		if txErr == nil {
			removed++
			continue
		}
		actual, readErr := s.native.StateGet(ctx, voiceCaseStateArea, entry.Key)
		if readErr == nil && actual.Tombstone && actual.Revision == entry.Revision+1 {
			removed++
			continue
		}
		return removed, page.Next, fmt.Errorf("purge voice case: %w", txErr)
	}
	return removed, append([]byte(nil), page.Next...), nil
}

// PurgeExpiredResumable removes one bounded page and keeps its cursor in encrypted state (as ModerationCaseSink does),
// so the next maintenance run goes on after it, also after a restart; once the expired cases run out the cursor is
// cleared and the next run starts at the boundary again. Repeating a page is safe: deletes check revisions.
func (s *VoiceCaseSink) PurgeExpiredResumable(ctx context.Context) (int, error) {
	if s == nil || ctx == nil {
		return 0, ErrVoiceCaseState
	}
	cursor, err := s.native.StateGet(ctx, moderationPurgeCursorArea, voicePurgeCursorKey)
	if err != nil {
		return 0, err
	}
	var after []byte
	if cursor.Revision > 0 && !cursor.Tombstone {
		if after, err = decodeModerationPurgeCursor(cursor.Value); err != nil {
			return 0, ErrVoiceCaseState
		}
	}
	removed, next, err := s.PurgeExpired(ctx, after)
	if err != nil {
		return removed, err
	}
	if len(next) == 0 {
		next = nil
	}
	if next == nil && (cursor.Revision == 0 || cursor.Tombstone) || next != nil && bytes.Equal(next, after) {
		return removed, nil
	}
	var value []byte
	if next != nil {
		if value, err = encodeModerationPurgeCursor(next); err != nil {
			return removed, ErrVoiceCaseState
		}
	}
	_, txErr := s.native.StateTransaction(ctx, id.New(), []native.StateChange{{Area: moderationPurgeCursorArea, Key: voicePurgeCursorKey,
		ExpectedRevision: cursor.Revision, Value: value}})
	if txErr == nil {
		return removed, nil
	}
	actual, readErr := s.native.StateGet(ctx, moderationPurgeCursorArea, voicePurgeCursorKey)
	if readErr == nil && actual.Revision == cursor.Revision+1 && actual.Tombstone == (next == nil) && bytes.Equal(actual.Value, value) {
		return removed, nil
	}
	return removed, fmt.Errorf("persist voice purge cursor: %w", txErr)
}

// VoiceCaseReader is the authorized read boundary for voice cases: it resolves the actor's current view_audit_log on
// every page, before reading any encrypted row.
type VoiceCaseReader struct {
	sink      *VoiceCaseSink
	authority moderationCaseAuthority
}

func NewVoiceCaseReader(sink *VoiceCaseSink, authority moderationCaseAuthority) (*VoiceCaseReader, error) {
	if sink == nil || authority == nil || sink.binding.Community.IsZero() {
		return nil, ErrModerationCaseUnauthorized
	}
	return &VoiceCaseReader{sink: sink, authority: authority}, nil
}

// List checks the actor's current community permission, then reads one page newest first. A lookup error, an absent
// actor and a denied permission are all ErrModerationCaseUnauthorized.
func (r *VoiceCaseReader) List(ctx context.Context, actor id.ID, after []byte, limit uint64) ([]VoiceCase, []byte, error) {
	if r == nil || r.sink == nil || r.authority == nil || ctx == nil || actor.IsZero() {
		return nil, nil, ErrModerationCaseUnauthorized
	}
	resolved, present, err := r.authority.BotActorAuthority(ctx, r.sink.binding.Community, actor)
	if err != nil || !present || resolved.EffectiveBits&moderationViewAuditLogBit == 0 {
		return nil, nil, ErrModerationCaseUnauthorized
	}
	return r.sink.list(ctx, after, limit)
}

type voiceCaseListReader interface {
	List(context.Context, id.ID, []byte, uint64) ([]VoiceCase, []byte, error)
}

// listVoiceCases answers operation 65 (app operation 165): `[cursor|null]` -> `[1, rows, cursor|null]`, at most 8 rows
// `[event_id, actor, target, action, channel, to|null, at(unix s)]`, newest first. A reader without view_audit_log is
// refused forbidden; with no reader bound, or for a request of another community, it answers unavailable.
func (h ModerationInteractions) listVoiceCases(ctx context.Context, actor InteractionActor, request protocol.Request) (InteractionResult, error) {
	if ctx == nil || h.VoiceReader == nil || h.CommunityID.IsZero() || request.CommunityID != h.CommunityID || actor.User.IsZero() ||
		len(request.Args) != 1 {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	after, ok := decodeModerationInteractionCursor(request.Args[0], h.CommunityID)
	if !ok || after != nil && !bytes.HasPrefix(after, []byte(voiceCaseKeyPrefix)) {
		return InteractionResult{Status: interactionStatusUnavailable}, nil
	}
	rows, next, err := h.VoiceReader.List(ctx, actor.User, after, moderationInteractionPageSize)
	if errors.Is(err, ErrModerationCaseUnauthorized) {
		return InteractionResult{Status: interactionStatusForbidden}, nil
	}
	if err != nil {
		return InteractionResult{}, err
	}
	if len(rows) > moderationInteractionPageSize || len(next) > moderationCaseMaxCursor {
		return InteractionResult{}, ErrVoiceCaseState
	}
	page := make([]any, 0, len(rows))
	for _, row := range rows {
		var to any
		if row.ToChannel != nil {
			to = *row.ToChannel
		}
		at := row.At.Unix()
		if at <= 0 {
			return InteractionResult{}, ErrVoiceCaseState
		}
		page = append(page, []any{row.EventID, row.Actor, row.Target, uint64(row.Action), row.Channel, to, uint64(at)})
	}
	var cursor any
	if len(next) > 0 {
		token, ok := encodeModerationInteractionCursor(h.CommunityID, next)
		if !ok {
			return InteractionResult{}, ErrVoiceCaseState
		}
		cursor = token
	}
	data, err := cborx.Marshal([]any{uint64(1), page, cursor})
	if err != nil {
		return InteractionResult{}, err
	}
	if len(data) > moderationInteractionDataLimit {
		return InteractionResult{}, ErrVoiceCaseState
	}
	return InteractionResult{Status: 0, Data: data}, nil
}

// WithVoice returns h reading its voice page through r; a nil r leaves the page unserved.
func (h ModerationInteractions) WithVoice(r *VoiceCaseReader) ModerationInteractions {
	if r != nil {
		h.VoiceReader = r
	}
	return h
}
