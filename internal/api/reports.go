package api

import (
	"context"
	"crypto/hmac"
	"errors"
	"log/slog"
	"math"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// The stable verification results a report records (protocol/09 § Reports).
// A report that does not verify is FILED, not refused, when the reporter is
// inside the channel: it is evidence about them, and discarding it would hide
// that. From an outsider it is refused (Reports.create).
const (
	// ReportVerified: both of protocol/04's equations hold.
	ReportVerified = "verified"
	// ReportEnvelopeMalformed: the submitted bytes are not a 9-element
	// deterministic-CBOR envelope, so C cannot be computed.
	ReportEnvelopeMalformed = "envelope_malformed"
	// ReportNoCommitmentStored: the instance holds no C for the message (a row
	// written before it recorded one), so the first equation cannot be checked.
	ReportNoCommitmentStored = "no_commitment_stored"
	// ReportCommitmentMismatch: C over the submitted envelope and k_f is not
	// the C the instance stored: the envelope or k_f is not what was sent.
	ReportCommitmentMismatch = "commitment_mismatch"
	// ReportFrankingKeyUnknown: the message predates the recorded key id and
	// none of the retained keys made its tag.
	ReportFrankingKeyUnknown = "franking_key_unknown"
	// ReportFrankingKeyUnavailable: the message names a key the instance no
	// longer holds.
	ReportFrankingKeyUnavailable = "franking_key_unavailable"
	// ReportTagMismatch: C matches, but T recomputed from the stored tuple is
	// not the stored tag.
	ReportTagMismatch = "tag_mismatch"
)

// Report statuses: the moderation state an instance admin moves a report
// through with PATCH /v1/reports/{id}.
const (
	ReportOpen      uint64 = 0
	ReportResolved  uint64 = 1
	ReportDismissed uint64 = 2
)

const (
	// maxReportResultBytes bounds PATCH's result text.
	maxReportResultBytes = 1024
	// defaultReportLimit and maxReportLimit bound one GET /v1/reports page.
	defaultReportLimit = 100
	maxReportLimit     = 1000
	// maxReportPageBytes bounds the envelopes of one page; a page holds one report whatever its size.
	maxReportPageBytes = 8 << 20
	// reportRequestElements is POST's [group_id, seq, envelope, k_f].
	reportRequestElements = 4
	// ReportRetention is how long a closed report is kept.
	ReportRetention = 90 * 24 * time.Hour
	// reportSweepStep is how many due reports the sweep reads at a time. It deletes each in a transaction of its own.
	reportSweepStep = 100
)

// reportAuditAction is the audit action PATCH writes for each status.
var reportAuditAction = map[uint64]string{
	ReportOpen:      "report.reopen",
	ReportResolved:  "report.resolve",
	ReportDismissed: "report.dismiss",
}

// Reports serves protocol/09 § Reports: filing a franked report, the instance
// admin's queue, and moving a report's status. Register mounts the handlers
// bare, as Readable does, and each checks its own session.
type Reports struct {
	repo store.Repository
	keys FrankingKeys
	clk  clock.Clock
	log  *slog.Logger
	// maxCiphertext is the instance's max_ciphertext_bytes; zero means the default. A report
	// carries a whole envelope, so a legal message is never unreportable for its size.
	maxCiphertext int64
	// commitment is Commitment; a test counts its calls.
	commitment func(envelope, kf []byte) ([]byte, error)
}

// reportWrapperBytes is the headroom a report body has over the readable cap: the request wraps the
// envelope in [group_id, seq, envelope, k_f], about 65 bytes of CBOR heads and ids. 256 keeps a
// readable envelope that fits the cap reportable.
const reportWrapperBytes = 256

// WithMaxCiphertextBytes sets the instance's max_ciphertext_bytes and returns h.
func (h *Reports) WithMaxCiphertextBytes(n int64) *Reports {
	h.maxCiphertext = n
	return h
}

// NewReports wires the routes over the instance's franking key history: the
// current key and every retained one, which is what lets a report verify
// after a rotation.
func NewReports(repo store.Repository, keys FrankingKeys, clk clock.Clock, log *slog.Logger) *Reports {
	return &Reports{repo: repo, keys: keys, clk: clk, log: log, commitment: Commitment}
}

func (h *Reports) Register(mux *server.Mux) {
	mux.Socket("POST /v1/reports", http.HandlerFunc(h.create))
	mux.Socket("GET /v1/reports", http.HandlerFunc(h.list))
	mux.Socket("PATCH /v1/reports/{id}", http.HandlerFunc(h.patch))
}

// frankedTuple is protocol/04's stored tuple, read from whichever table holds
// the reported message. verify takes the tuple, not the table.
type frankedTuple struct {
	GroupID     id.ID // channel_id for a readable message
	Epoch       uint64
	Seq         uint64
	Uploader    id.ID
	CommitmentC []byte // nil when the instance stored none
	Tag         []byte
	KeyID       id.ID // all zero: franked before the key id was recorded
	RecvTS      int64
	// author reads the user who uploaded the message; ErrNotFound when the
	// instance does not know. It is not part of the tuple, and is read only for
	// a report that is filed.
	author func(context.Context) (id.ID, error)
}

// verify runs both equations and returns one of the stable result strings.
// c is the C recomputed from the submitted envelope and k_f, nil when the bytes
// are no envelope, and is compared with the C the instance stored at upload; T
// is recomputed from the instance's OWN stored tuple, over that recomputed C,
// under the key the message names. verify takes c and not the envelope because
// it runs only for a message that exists: work on bytes the caller chose would
// tell them so by its time. The key is looked up only once C matched, so only
// for somebody who holds the real envelope and k_f.
func (h *Reports) verify(msg frankedTuple, c []byte) string {
	if c == nil {
		return ReportEnvelopeMalformed
	}
	if msg.CommitmentC == nil {
		return ReportNoCommitmentStored
	}
	if !hmac.Equal(c, msg.CommitmentC) {
		return ReportCommitmentMismatch
	}
	// The all-zero key id means "franked before the column existed" (P2-D21),
	// so the key is unknown rather than unavailable: try every retained key,
	// current first. Without this every message older than the migration would
	// report unverifiable.
	if msg.KeyID == (id.ID{}) {
		for _, k := range h.keys.All() {
			if hmac.Equal(Tag(k.Key, msg.GroupID, msg.Epoch, msg.Seq, msg.Uploader, c, msg.RecvTS), msg.Tag) {
				return ReportVerified
			}
		}
		return ReportFrankingKeyUnknown
	}
	key, ok := h.keys.ByID(msg.KeyID)
	if !ok {
		return ReportFrankingKeyUnavailable
	}
	if !hmac.Equal(Tag(key, msg.GroupID, msg.Epoch, msg.Seq, msg.Uploader, c, msg.RecvTS), msg.Tag) {
		return ReportTagMismatch
	}
	return ReportVerified
}

// target resolves (group_id, seq) to its franking tuple in two steps. A
// group_id that names an mls_groups row reads mls_app_messages; any other is
// taken as a server-readable channel's id and reads readable_messages, whose
// tuple has channel_id in the group_id slot and epoch 0 (protocol/09 §
// Readable channels). A tombstoned or deleted message still resolves: the
// tuple outlives the content, which is the point of storing it. So does one
// that retention has pruned, from its fingerprint row (store.FindMessage).
func (h *Reports) target(ctx context.Context, groupID id.ID, seq uint64) (frankedTuple, error) {
	if seq > math.MaxInt64 {
		return frankedTuple{}, errNoSuchMessage()
	}
	_, err := h.repo.GetGroup(ctx, groupID)
	switch {
	case err == nil:
		msg, err := store.FindMessage(ctx, h.repo, groupID, seq)
		if errors.Is(err, store.ErrNotFound) {
			return frankedTuple{}, errNoSuchMessage()
		}
		if err != nil {
			return frankedTuple{}, err
		}
		return frankedTuple{
			GroupID: groupID, Epoch: msg.Epoch, Seq: msg.Seq, Uploader: msg.UploaderDevice,
			CommitmentC: msg.CommitmentC, Tag: msg.FrankingTag, KeyID: msg.FrankingKeyID, RecvTS: msg.RecvTS,
			author: func(ctx context.Context) (id.ID, error) { return msg.Author(ctx, h.repo) },
		}, nil
	case !errors.Is(err, store.ErrNotFound):
		return frankedTuple{}, err
	}
	rows, err := h.repo.ListReadableMessages(ctx, groupID, seq, 1)
	if err != nil {
		return frankedTuple{}, err
	}
	if len(rows) == 0 || rows[0].Seq != seq {
		return frankedTuple{}, errNoSuchMessage()
	}
	m := rows[0]
	// An edit re-franks at the edit's time, which the row records as edited
	// (task 9), so that is the recv_ts the current tag was made over.
	recv := m.Created
	if m.Edited != nil {
		recv = *m.Edited
	}
	return frankedTuple{
		GroupID: groupID, Epoch: 0, Seq: m.Seq, Uploader: m.UploaderDevice,
		CommitmentC: m.CommitmentC, Tag: m.FrankingTag, KeyID: m.FrankingKeyID, RecvTS: recv,
		author: func(context.Context) (id.ID, error) { return m.Sender, nil },
	}, nil
}

// errNoSuchMessage is the filing route's one 404: for a message the instance does not know, and for every report of an
// outsider that does not verify (create).
func errNoSuchMessage() *server.Error {
	return server.Errorf(server.CodeNotFound, "no such message")
}

// inside says whether user may know which messages groupID holds: they can view its channel, or one of their devices
// holds a leaf in the group. groupID is what a report names, so it is a group or a server-readable channel (target).
// It does not look at the message, so its answer is the same whatever sequence the report names.
func (h *Reports) inside(ctx context.Context, user, groupID id.ID) (bool, error) {
	channelID := groupID
	group, err := h.repo.GetGroup(ctx, groupID)
	switch {
	case err == nil:
		members, err := h.repo.ListMembers(ctx, groupID)
		if err != nil {
			return false, err
		}
		if slices.ContainsFunc(members, func(m store.MemberRow) bool { return m.UserID == user }) {
			return true, nil
		}
		channelID = group.TargetID
	case !errors.Is(err, store.ErrNotFound):
		return false, err
	}
	channel, err := h.repo.GetChannel(ctx, channelID)
	if errors.Is(err, store.ErrNotFound) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	bits, err := NewResolver(h.repo).Resolve(ctx, user, channel)
	return bits.Has(PermViewChannel), err
}

// reportRequest is POST /v1/reports' [group_id(bstr16), seq(uint),
// envelope(bstr), k_f(bstr32)]. Each element's CBOR major type is checked
// before it is decoded: fxamacker would otherwise fill a []byte from an array.
type reportRequest struct {
	GroupID  id.ID
	Seq      uint64
	Envelope []byte
	KF       []byte
}

func decodeReportRequest(w http.ResponseWriter, r *http.Request, bodyCap int64) (reportRequest, error) {
	var raw []cbor.RawMessage
	if err := server.DecodeBody(w, r, bodyCap, &raw); err != nil {
		return reportRequest{}, err
	}
	if len(raw) != reportRequestElements {
		return reportRequest{}, server.Errorf(server.CodeInvalidRequest,
			"a report is [group_id, seq, envelope, k_f], got %d elements", len(raw))
	}
	var req reportRequest
	if err := req.GroupID.UnmarshalCBOR(raw[0]); err != nil {
		return reportRequest{}, server.Errorf(server.CodeInvalidRequest, "group_id must be 16 bytes")
	}
	var err error
	if req.Seq, err = decodeUint(raw[1]); err != nil {
		return reportRequest{}, server.Errorf(server.CodeInvalidRequest, "seq must be a uint")
	}
	if req.Envelope, err = decodeBytes(raw[2]); err != nil {
		return reportRequest{}, server.Errorf(server.CodeInvalidRequest, "envelope must be a byte string")
	}
	if req.KF, err = decodeBytes(raw[3]); err != nil || len(req.KF) != frankingKeyBytes {
		return reportRequest{}, server.Errorf(server.CodeInvalidRequest, "k_f must be %d bytes", frankingKeyBytes)
	}
	return req, nil
}

type reportCreated struct {
	_                  struct{} `cbor:",toarray"`
	ReportID           id.ID
	VerificationResult string
}

// create is POST /v1/reports -> 201 [report_id, verification_result]. Someone
// inside the reported channel (inside) files whatever the verification says.
// Anyone else files only a report that verifies: it proves that they received
// the message, so a member who was kicked can still report it. Every other
// report of theirs is the unknown message's 404 and is not stored, so the
// answer tells an outsider nothing about which messages there are. Nor does its
// time beyond a store read or two: the envelope is decoded and hashed first, for
// every caller and every sequence. The write rate class and the body cap bound
// that work. The stored revealed_envelope is exactly the submitted bytes,
// whatever the verification says, and franking_key_id is the message's own, not
// the current key. The answer says nothing about who wrote the message or who
// may read the report. The same report again, while the first is open, gets the
// first one's answer and stores nothing (store.Ops.PutReport): a client whose
// answer was lost sends it again.
func (h *Reports) create(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		h.fail(w, r, "file report", err)
		return
	}
	req, err := decodeReportRequest(w, r, readableBodyCap(h.maxCiphertext)+reportWrapperBytes)
	if err != nil {
		h.fail(w, r, "file report", err)
		return
	}
	commitment, err := h.commitment(req.Envelope, req.KF)
	if err != nil {
		commitment = nil // not an envelope: verify says so, if there is such a message
	}
	inside, err := h.inside(r.Context(), s.UserID, req.GroupID)
	if err != nil {
		h.fail(w, r, "file report", err)
		return
	}
	msg, err := h.target(r.Context(), req.GroupID, req.Seq)
	if err != nil {
		h.fail(w, r, "file report", err)
		return
	}
	verdict := h.verify(msg, commitment)
	if !inside && verdict != ReportVerified {
		h.fail(w, r, "file report", errNoSuchMessage())
		return
	}
	var author *id.ID
	switch user, err := msg.author(r.Context()); {
	case err == nil:
		author = &user
	case !errors.Is(err, store.ErrNotFound):
		h.fail(w, r, "file report", err)
		return
	}
	row := store.ReportRow{
		ID: id.New(), Reporter: s.UserID, AuthorUser: author, GroupID: req.GroupID, Seq: req.Seq,
		RevealedEnvelope: req.Envelope, KF: req.KF, FrankingKeyID: msg.KeyID,
		VerificationResult: verdict,
		Status:             int32(ReportOpen),
		Created:            h.clk.Now().Unix(),
	}
	filed, err := h.repo.PutReport(r.Context(), row)
	if err != nil {
		h.fail(w, r, "file report", err)
		return
	}
	if err := server.EncodeBody(w, http.StatusCreated, reportCreated{
		ReportID: filed, VerificationResult: row.VerificationResult,
	}); err != nil {
		h.log.Error("encode report", "err", err)
	}
}

// reportItem is one row of GET /v1/reports: exactly twelve elements, and
// nothing about the group beyond the one reported message (protocol/04: the
// report shows exactly the envelope submitted and nothing else), who is in it
// and where it was sent.
type reportItem struct {
	_                  struct{} `cbor:",toarray"`
	ReportID           id.ID
	Reporter           id.ID
	GroupID            id.ID
	Seq                uint64
	RevealedEnvelope   []byte
	VerificationResult string
	Status             uint64
	Created            uint64
	ReporterName       *string
	AuthorName         *string
	ChannelID          *id.ID
	Place              *reportPlace
}

// reportPlace is the community channel a reported message was sent in.
type reportPlace struct {
	_             struct{} `cbor:",toarray"`
	ChannelName   string
	CommunityName string
}

// list is GET /v1/reports?limit=&before=: the queue, newest first, instance
// admins only, without the reports about the caller's own messages. A short
// page says nothing about those: the store leaves them out before it counts,
// and only the listed envelopes use the byte budget.
func (h *Reports) list(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		h.fail(w, r, "list reports", err)
		return
	}
	if err := requireInstanceAdmin(r.Context(), h.repo, s.UserID); err != nil {
		h.fail(w, r, "list reports", err)
		return
	}
	limit := min(queryLimit(r, "limit", defaultReportLimit), maxReportLimit)
	if limit <= 0 {
		limit = defaultReportLimit
	}
	rows, err := h.page(r, s.UserID, limit)
	if err != nil {
		h.fail(w, r, "list reports", err)
		return
	}
	out := make([]reportItem, 0, len(rows))
	for _, row := range rows {
		item := reportItem{
			ReportID: row.ID, Reporter: row.Reporter, GroupID: row.GroupID, Seq: row.Seq,
			RevealedEnvelope: row.RevealedEnvelope, VerificationResult: row.VerificationResult,
			Status: uint64(max(row.Status, 0)), Created: uint64(max(row.Created, 0)),
			ReporterName: nameOrNull(row.ReporterName), AuthorName: nameOrNull(row.AuthorName), ChannelID: row.ChannelID,
		}
		if row.CommunityName != "" {
			item.Place = &reportPlace{ChannelName: row.ChannelName, CommunityName: row.CommunityName}
		}
		out = append(out, item)
	}
	if err := server.EncodeBody(w, http.StatusOK, out); err != nil {
		h.log.Error("encode reports", "err", err)
	}
}

// page is the reports of one answer: those older than ?before= that reader is
// shown, at most limit and at most maxReportPageBytes of envelopes, but always
// one when there is one. A before the reader is not shown is refused as one
// that never was.
func (h *Reports) page(r *http.Request, reader id.ID, limit int32) ([]store.ReportListing, error) {
	p := store.ReportPage{Reader: reader, BeforeCreated: math.MaxInt64, Limit: limit}
	if q := r.URL.Query(); q.Has("before") {
		unknown := server.Errorf(server.CodeInvalidRequest, "before is not the id of a report")
		before, err := id.Parse(q.Get("before"))
		if err != nil {
			return nil, unknown
		}
		row, err := h.repo.GetReport(r.Context(), before, reader)
		if errors.Is(err, store.ErrNotFound) {
			return nil, unknown
		}
		if err != nil {
			return nil, err
		}
		p.BeforeCreated, p.BeforeID = row.Created, row.ID
	}
	sizes, err := h.repo.ListReportSizes(r.Context(), p)
	if err != nil || len(sizes) == 0 {
		return nil, err
	}
	p.Limit = 1
	total := sizes[0]
	for _, size := range sizes[1:] {
		if total += size; total > maxReportPageBytes {
			break
		}
		p.Limit++
	}
	return h.repo.ListReports(r.Context(), p)
}

func nameOrNull(name string) *string {
	if name == "" {
		return nil
	}
	return &name
}

// patch is PATCH /v1/reports/{id} [status(uint), result(tstr), seen(uint)] ->
// 204. seen is the status the admin decided on: when the report has another by
// now, a colleague was first, and the answer is E_REPORT_CHANGED with nothing
// changed. It moves the report's moderation status and writes an audit row whose detail is the
// admin's result. The report's verification_result is NOT touched: it is the
// instance's cryptographic finding, and a moderator who could overwrite it
// could relabel a forgery "verified". A report about the caller's own message is
// an unknown one. The audit row names that message's author, so that it stays
// withheld from them after the report is gone (SweepReports).
func (h *Reports) patch(w http.ResponseWriter, r *http.Request) {
	s, err := enrolledSession(r)
	if err != nil {
		h.fail(w, r, "patch report", err)
		return
	}
	reportID, err := server.PathID(r, "id")
	if err != nil {
		h.fail(w, r, "patch report", err)
		return
	}
	if err := requireInstanceAdmin(r.Context(), h.repo, s.UserID); err != nil {
		h.fail(w, r, "patch report", err)
		return
	}
	var req struct {
		_      struct{} `cbor:",toarray"`
		Status uint64
		Result string
		Seen   uint64
	}
	if err := server.DecodeBody(w, r, maxCBORBody, &req); err != nil {
		h.fail(w, r, "patch report", err)
		return
	}
	action, ok := reportAuditAction[req.Status]
	if !ok {
		h.fail(w, r, "patch report", server.Errorf(server.CodeInvalidRequest, "status is 0, 1 or 2"))
		return
	}
	if _, ok := reportAuditAction[req.Seen]; !ok {
		h.fail(w, r, "patch report", server.Errorf(server.CodeInvalidRequest, "seen is 0, 1 or 2"))
		return
	}
	// A NUL is legal in a Go string and in a SQLite TEXT column but refused by
	// Postgres, so it is refused on both engines alike.
	if len(req.Result) > maxReportResultBytes || strings.ContainsRune(req.Result, 0) {
		h.fail(w, r, "patch report", server.Errorf(server.CodeInvalidRequest,
			"result must be at most %d bytes with no NUL", maxReportResultBytes))
		return
	}
	actor, now := s.UserID, h.clk.Now().Unix()
	var closing *int64
	if req.Status != ReportOpen {
		closing = &now
	}
	err = h.repo.Tx(r.Context(), func(tx store.Repository) error {
		report, err := tx.GetReport(r.Context(), reportID, actor)
		if err != nil {
			return notFound(err)
		}
		about, err := liveAuthor(r.Context(), tx, report.AuthorUser)
		if err != nil {
			return err
		}
		err = tx.UpdateReportStatus(r.Context(), reportID, actor, int32(req.Seen), int32(req.Status), closing) //nolint:gosec // G115: 0..2, checked above
		switch {
		case errors.Is(err, store.ErrConflict):
			return server.Errorf(server.CodeConflict, "the reporter has another open report of the same message")
		case errors.Is(err, store.ErrNotFound):
			// It has another status than seen, or it was swept since it was read above.
			if _, err := tx.GetReport(r.Context(), reportID, actor); err != nil {
				return notFound(err)
			}
			return server.Errorf(server.CodeReportChanged, "the report has another status by now")
		case err != nil:
			return err
		}
		return tx.Audit(r.Context(), store.AuditRow{
			Actor: &actor, Action: action, Target: reportID.String(), Detail: req.Result,
			At: now, AboutUser: about,
		})
	})
	if err != nil {
		h.fail(w, r, "patch report", err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// liveAuthor is the author an audit row is about: nil when unknown or when the
// account is deleted, because then nobody is left to withhold the row from and
// the id is not written down again. It holds the account's row first, before
// the caller takes the report's (store.Devices names the order): otherwise a
// deletion could clear the audit log between this read and the new row.
// LockUser keeps a deletion out and lets a ban or a join that names the author pass.
func liveAuthor(ctx context.Context, tx store.Repository, author *id.ID) (*id.ID, error) {
	if author == nil {
		return nil, nil
	}
	err := tx.LockUser(ctx, *author)
	if errors.Is(err, store.ErrNotFound) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	user, err := tx.GetUser(ctx, *author)
	if err != nil || user.DeletedAt != nil {
		return nil, err
	}
	return author, nil
}

func (h *Reports) fail(w http.ResponseWriter, r *http.Request, what string, err error) {
	var se *server.Error
	if !errors.As(err, &se) {
		h.log.ErrorContext(r.Context(), what, "err", err)
	}
	server.WriteError(w, err)
}

// SweepReports deletes the reports that have been closed for ReportRetention,
// and empties the notes of their audit rows: a note is free text about a private
// message. Who decided, when and what stay. The maintenance tick runs it.
//
// Each report goes in a transaction of its own, which holds its author's row
// before it touches the report and its audit rows, as a deletion of that account
// does (store.LockUser): two transactions that each hold rows of more than one
// person could otherwise wait for each other.
func SweepReports(ctx context.Context, repo store.Repository, now time.Time) error {
	cutoff := now.Add(-ReportRetention).Unix()
	for {
		due, err := repo.ListReportsClosedBefore(ctx, cutoff, reportSweepStep)
		if err != nil || len(due) == 0 {
			return err
		}
		swept := 0
		for _, report := range due {
			gone := false
			if err := repo.Tx(ctx, func(tx store.Repository) error {
				gone = false
				if report.Author != nil {
					if err := tx.LockUser(ctx, *report.Author); err != nil && !errors.Is(err, store.ErrNotFound) {
						return err
					}
				}
				var err error
				if gone, err = tx.DeleteReportClosedBefore(ctx, report.ID, cutoff); err != nil || !gone {
					return err
				}
				return tx.EmptyReportNotes(ctx, report.ID)
			}); err != nil {
				return err
			}
			if gone {
				swept++
			}
		}
		// None of them could go (each was opened again meanwhile): what is left is not due.
		if swept == 0 || len(due) < reportSweepStep {
			return nil
		}
	}
}
