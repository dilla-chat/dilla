package api_test

import (
	"bytes"
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
)

// rotatingKeys is a test api.FrankingKeys whose key set a test can rotate and
// shrink: the current key first, then the retained ones, as StaticFrankingKeys
// orders them.
type rotatingKeys struct {
	mu     sync.Mutex
	keys   []api.FrankingKey
	lookup func() // when set, called for each ByID and All
}

func newRotatingKeys() *rotatingKeys {
	k := &rotatingKeys{}
	k.Rotate()
	return k
}

func (k *rotatingKeys) Current() (id.ID, []byte) {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.keys[0].ID, k.keys[0].Key
}

func (k *rotatingKeys) ByID(keyID id.ID) ([]byte, bool) {
	k.looked()
	k.mu.Lock()
	defer k.mu.Unlock()
	for _, key := range k.keys {
		if key.ID == keyID {
			return key.Key, true
		}
	}
	return nil, false
}

func (k *rotatingKeys) All() []api.FrankingKey {
	k.looked()
	k.mu.Lock()
	defer k.mu.Unlock()
	return slices.Clone(k.keys)
}

func (k *rotatingKeys) looked() {
	if k.lookup != nil {
		k.lookup()
	}
}

// Rotate makes a fresh key current and keeps every earlier one.
func (k *rotatingKeys) Rotate() {
	key := make([]byte, 32)
	_, _ = rand.Read(key)
	k.mu.Lock()
	defer k.mu.Unlock()
	k.keys = append([]api.FrankingKey{{ID: id.New(), Key: key}}, k.keys...)
}

func (k *rotatingKeys) CurrentID() id.ID {
	keyID, _ := k.Current()
	return keyID
}

// Forget drops a retained key, as an operator who deleted it from the key
// history would.
func (k *rotatingKeys) Forget(keyID id.ID) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.keys = slices.DeleteFunc(k.keys, func(key api.FrankingKey) bool { return key.ID == keyID })
}

// reportEnv is the harness with the report routes mounted over a rotating key set.
type reportEnv struct {
	*env
	Keys *rotatingKeys
}

func newReportEnv(t *testing.T) *reportEnv {
	t.Helper()
	e := &reportEnv{env: newEnv(t), Keys: newRotatingKeys()}
	api.NewReports(e.Repo, e.Keys, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	return e
}

// frankedEnvelope is a type-0 envelope with the given body and k_f.
func frankedEnvelope(t *testing.T, body string, kf []byte) []byte {
	t.Helper()
	b, err := cborx.Marshal([]any{uint64(1), id.New(), uint64(0), nil, nil, body, []any{}, []any{}, kf})
	if err != nil {
		t.Fatalf("cborx.Marshal: %v", err)
	}
	return b
}

// seedFrankedMessage writes one mls_app_messages row exactly as the delivery
// service's upload path does (internal/ds/message.go): C from the envelope and
// k_f, T from the current instance key over (group, epoch, seq, uploader, C,
// recv_ts), and the id of that key beside it. It returns (group_id, seq,
// envelope, k_f).
func seedFrankedMessage(t *testing.T) (*reportEnv, id.ID, uint64, []byte, []byte) {
	t.Helper()
	e := newReportEnv(t)
	group, seq := seedGroupRow(t, e.env), uint64(7)
	kf := make([]byte, 32)
	_, _ = rand.Read(kf)
	envelope := frankedEnvelope(t, "the message someone will report", kf)
	putFranked(t, e, group, seq, 3, id.New(), envelope, kf)
	return e, group, seq, envelope, kf
}

// seedGroupRow writes one mls_groups row with no community: the franking tuple
// needs a group to hang off, nothing more.
func seedGroupRow(t *testing.T, e *env) id.ID {
	t.Helper()
	g := store.GroupRow{
		GroupID: id.New(), Binding: []byte{0x80}, Kind: 0, TargetID: id.New(),
		Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1,
		PolicyVersion: 1, Created: e.Clk.Now().Unix(),
	}
	if err := e.Repo.CreateGroup(t.Context(), g); err != nil {
		t.Fatalf("CreateGroup: %v", err)
	}
	return g.GroupID
}

// putFranked stores the franked row for envelope under the current key.
func putFranked(t *testing.T, e *reportEnv, group id.ID, seq, epoch uint64, uploader id.ID, envelope, kf []byte) {
	t.Helper()
	c, err := api.Commitment(envelope, kf)
	if err != nil {
		t.Fatalf("Commitment: %v", err)
	}
	keyID, key := e.Keys.Current()
	recv := e.Clk.Now().Unix()
	if err := e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{
		GroupID: group, Seq: seq, Epoch: epoch, UploaderDevice: uploader,
		Blob: []byte("ciphertext"), CommitmentC: c,
		FrankingTag: api.Tag(key, group, epoch, seq, uploader, c, recv),
		Size:        10, Created: recv, FrankingKeyID: keyID,
	}); err != nil {
		t.Fatalf("PutAppMessage: %v", err)
	}
}

// forgeBody re-encodes envelope with element 5, the body, replaced.
func forgeBody(t *testing.T, envelope []byte, body string) []byte {
	t.Helper()
	var raw []cbor.RawMessage
	mustUnmarshal(t, envelope, &raw)
	b, err := cborx.Marshal(body)
	if err != nil {
		t.Fatalf("cborx.Marshal: %v", err)
	}
	raw[5] = b
	out, err := cborx.Marshal(raw)
	if err != nil {
		t.Fatalf("cborx.Marshal: %v", err)
	}
	return out
}

// report files one report and returns the stored row, failing on anything but 201.
func (e *reportEnv) report(t *testing.T, tok string, group id.ID, seq uint64, envelope, kf []byte) store.ReportRow {
	t.Helper()
	status, body := e.Do(http.MethodPost, "/v1/reports", tok, []any{group, seq, envelope, kf})
	if status != http.StatusCreated {
		t.Fatalf("POST /v1/reports = %d (%x)", status, body)
	}
	var out []cbor.RawMessage
	mustUnmarshalBody(t, body, &out)
	if len(out) != 2 {
		t.Fatalf("POST /v1/reports answered %d elements, want [report_id, verification_result]", len(out))
	}
	var reportID id.ID
	mustUnmarshal(t, out[0], &reportID)
	var result string
	mustUnmarshal(t, out[1], &result)
	row, err := e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if err != nil {
		t.Fatalf("GetReport: %v", err)
	}
	if row.VerificationResult != result {
		t.Fatalf("answered %q but stored %q", result, row.VerificationResult)
	}
	return row
}

// member is a new user whose device holds a leaf in group, the only one, so every report of theirs is filed whatever
// it verifies as.
func (e *reportEnv) member(t *testing.T, group id.ID, name string) (id.ID, string) {
	t.Helper()
	user, tok := e.NewUser(name)
	if err := e.Repo.ReplaceMembers(t.Context(), group, 0, []store.MemberRow{{GroupID: group, UserID: user,
		DeviceID: e.sess[tok].DeviceID, SignatureKey: make([]byte, 32)}}); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	return user, tok
}

func mustID(t *testing.T, s string) id.ID {
	t.Helper()
	v, err := id.Parse(s)
	if err != nil {
		t.Fatalf("id %q: %v", s, err)
	}
	return v
}

func TestAReportVerifiesOnlyWhenBothEquationsHold(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	reporter, reporterTok := e.member(t, group, "reporter")

	status, body := e.Do(http.MethodPost, "/v1/reports", reporterTok,
		[]any{group, seq, envelope, kf})
	if status != http.StatusCreated {
		t.Fatalf("POST /v1/reports = %d (%x)", status, body)
	}
	var out []cbor.RawMessage
	mustUnmarshalBody(t, body, &out)
	var reportID id.ID
	mustUnmarshal(t, out[0], &reportID)
	row, err := e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if err != nil {
		t.Fatalf("GetReport: %v", err)
	}
	if row.VerificationResult != "verified" {
		t.Fatalf("verification_result = %q", row.VerificationResult)
	}
	if row.Reporter != reporter || row.GroupID != group || row.Seq != seq || row.Status != 0 ||
		!bytes.Equal(row.RevealedEnvelope, envelope) || !bytes.Equal(row.KF, kf) ||
		row.Created != e.Clk.Now().Unix() {
		t.Fatalf("stored report = %+v", row)
	}

	// A forged envelope fails the commitment equation.
	forged := forgeBody(t, envelope, "something else entirely")
	status, body = e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, forged, kf})
	if status != http.StatusCreated {
		t.Fatalf("a forged report must still be filed, got %d", status)
	}
	mustUnmarshalBody(t, body, &out)
	mustUnmarshal(t, out[0], &reportID)
	row, _ = e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if row.VerificationResult != "commitment_mismatch" {
		t.Fatalf("a forged envelope was reported as %q", row.VerificationResult)
	}
	if !bytes.Equal(row.RevealedEnvelope, forged) {
		t.Fatal("a forged report does not keep exactly the envelope the reporter submitted")
	}

	// A wrong k_f fails the same equation, and a report naming a message the
	// instance never stored is 404.
	wrongKF := make([]byte, 32)
	status, body = e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, envelope, wrongKF})
	if status != http.StatusCreated {
		t.Fatalf("a wrong k_f must still be filed, got %d", status)
	}
	mustUnmarshalBody(t, body, &out)
	mustUnmarshal(t, out[0], &reportID)
	row, _ = e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if row.VerificationResult != "commitment_mismatch" {
		t.Fatalf("a wrong k_f was reported as %q", row.VerificationResult)
	}
	if status, _ := e.Do(http.MethodPost, "/v1/reports", reporterTok,
		[]any{group, seq + 9999, envelope, kf}); status != http.StatusNotFound {
		t.Fatal("a report against an unknown seq was not 404")
	}
	if status, _ := e.Do(http.MethodPost, "/v1/reports", reporterTok,
		[]any{id.New(), seq, envelope, kf}); status != http.StatusNotFound {
		t.Fatal("a report against an unknown group was not 404")
	}
}

// The tag equation is checked on its own: a stored tag that does not match the
// recomputed one is tag_mismatch even when the commitment matches.
func TestATagThatDoesNotMatchIsATagMismatch(t *testing.T) {
	e := newReportEnv(t)
	group := seedGroupRow(t, e.env)
	kf := bytes.Repeat([]byte{0x41}, 32)
	envelope := frankedEnvelope(t, "tag", kf)
	c, err := api.Commitment(envelope, kf)
	if err != nil {
		t.Fatalf("Commitment: %v", err)
	}
	keyID, key := e.Keys.Current()
	uploader := id.New()
	// The tag was made over another uploader: the instance's stored tuple
	// disagrees with the tag, which no honest upload produces.
	if err := e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{
		GroupID: group, Seq: 1, Epoch: 1, UploaderDevice: uploader, Blob: []byte("x"), CommitmentC: c,
		FrankingTag: api.Tag(key, group, 1, 1, id.New(), c, e.Clk.Now().Unix()),
		Size:        1, Created: e.Clk.Now().Unix(), FrankingKeyID: keyID,
	}); err != nil {
		t.Fatalf("PutAppMessage: %v", err)
	}
	_, tok := e.member(t, group, "reporter")
	if got := e.report(t, tok, group, 1, envelope, kf).VerificationResult; got != "tag_mismatch" {
		t.Fatalf("verification_result = %q, want tag_mismatch", got)
	}
}

// A message with no stored commitment and an envelope that is not an envelope
// are both filed, each with its own honest result.
func TestAMalformedEnvelopeAndAMissingCommitmentAreRecordedNotRefused(t *testing.T) {
	e, group, seq, _, kf := seedFrankedMessage(t)
	_, tok := e.member(t, group, "reporter")
	if got := e.report(t, tok, group, seq, []byte{0x01}, kf).VerificationResult; got != "envelope_malformed" {
		t.Fatalf("a non-envelope verified as %q", got)
	}
	if got := e.report(t, tok, group, seq, []byte{}, kf).VerificationResult; got != "envelope_malformed" {
		t.Fatalf("an empty envelope verified as %q", got)
	}

	keyID, key := e.Keys.Current()
	if err := e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{
		GroupID: group, Seq: 8, Epoch: 1, UploaderDevice: id.New(), Blob: []byte("x"),
		FrankingTag: api.Tag(key, group, 1, 8, id.New(), nil, 1), Size: 1, Created: 1, FrankingKeyID: keyID,
	}); err != nil {
		t.Fatalf("PutAppMessage: %v", err)
	}
	envelope := frankedEnvelope(t, "x", kf)
	if got := e.report(t, tok, group, 8, envelope, kf).VerificationResult; got != "no_commitment_stored" {
		t.Fatalf("a message with no stored commitment verified as %q", got)
	}
}

func TestAReportAgainstATombstonedMessageStillVerifies(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	if err := e.Repo.TombstoneAppMessage(t.Context(), group, seq, e.Clk.Now().Unix()); err != nil {
		t.Fatalf("TombstoneAppMessage: %v", err)
	}
	// The ciphertext is gone; the franking tuple is not, which is the whole
	// point of storing (seq, epoch, uploader_device, C, T, recv_ts) beside it.
	_, reporterTok := e.NewUser("reporter")
	status, body := e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, envelope, kf})
	if status != http.StatusCreated {
		t.Fatalf("report against a tombstone = %d", status)
	}
	var out []cbor.RawMessage
	mustUnmarshalBody(t, body, &out)
	var reportID id.ID
	mustUnmarshal(t, out[0], &reportID)
	row, _ := e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if row.VerificationResult != "verified" {
		t.Fatalf("verification_result = %q", row.VerificationResult)
	}
}

func TestARotatedFrankingKeyIsSelectedByTheStoredID(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t) // franked under key A
	keyA := e.Keys.CurrentID()
	e.Keys.Rotate() // key B becomes current; A is kept
	_, reporterTok := e.member(t, group, "reporter")
	status, body := e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, envelope, kf})
	if status != http.StatusCreated {
		t.Fatalf("report after rotation = %d", status)
	}
	var out []cbor.RawMessage
	mustUnmarshalBody(t, body, &out)
	var reportID id.ID
	mustUnmarshal(t, out[0], &reportID)
	row, _ := e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if row.VerificationResult != "verified" {
		t.Fatalf("a message franked under a rotated key verified as %q", row.VerificationResult)
	}
	if row.FrankingKeyID == e.Keys.CurrentID() {
		t.Fatal("the report recorded the current key id rather than the one the message was franked with")
	}
	if row.FrankingKeyID != keyA {
		t.Fatalf("the report recorded key %v, want the message's %v", row.FrankingKeyID, keyA)
	}
	// A key the instance no longer holds is a distinct, honest outcome.
	e.Keys.Forget(row.FrankingKeyID)
	status, body = e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, envelope, kf})
	if status != http.StatusCreated {
		t.Fatalf("report after the key was forgotten = %d", status)
	}
	mustUnmarshalBody(t, body, &out)
	mustUnmarshal(t, out[0], &reportID)
	row, _ = e.Repo.GetReport(t.Context(), reportID, id.Zero)
	if row.VerificationResult != "franking_key_unavailable" {
		t.Fatalf("verification_result = %q", row.VerificationResult)
	}
}

// P2-D21: a message stored before franking_key_id existed carries the all-zero
// id. The verifier tries every retained key, current first, and says
// franking_key_unknown only when none of them made the tag.
func TestAMessageFrankedBeforeTheKeyIDExistedTriesEveryRetainedKey(t *testing.T) {
	e := newReportEnv(t)
	group := seedGroupRow(t, e.env)
	kf := bytes.Repeat([]byte{0x52}, 32)
	envelope := frankedEnvelope(t, "from before the upgrade", kf)
	c, err := api.Commitment(envelope, kf)
	if err != nil {
		t.Fatalf("Commitment: %v", err)
	}
	_, oldKey := e.Keys.Current()
	uploader, now := id.New(), e.Clk.Now().Unix()
	if err := e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{
		GroupID: group, Seq: 1, Epoch: 2, UploaderDevice: uploader, Blob: []byte("x"), CommitmentC: c,
		FrankingTag: api.Tag(oldKey, group, 2, 1, uploader, c, now), Size: 1, Created: now,
		// FrankingKeyID left zero: what the migration's default writes.
	}); err != nil {
		t.Fatalf("PutAppMessage: %v", err)
	}
	e.Keys.Rotate()
	_, tok := e.member(t, group, "reporter")
	row := e.report(t, tok, group, 1, envelope, kf)
	if row.VerificationResult != "verified" {
		t.Fatalf("a pre-migration message franked under a retained key verified as %q", row.VerificationResult)
	}
	if row.FrankingKeyID != (id.ID{}) {
		t.Fatalf("the report recorded key %v; the message names none", row.FrankingKeyID)
	}
	for _, k := range e.Keys.All() {
		e.Keys.Forget(k.ID)
	}
	e.Keys.Rotate()
	if got := e.report(t, tok, group, 1, envelope, kf).VerificationResult; got != "franking_key_unknown" {
		t.Fatalf("with no retained key that made the tag, verification_result = %q", got)
	}
}

func TestTheReportViewShowsExactlyTheSubmittedEnvelope(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	reporter, reporterTok := e.NewUser("reporter")
	if status, _ := e.Do(http.MethodPost, "/v1/reports", reporterTok, []any{group, seq, envelope, kf}); status != http.StatusCreated {
		t.Fatal("POST /v1/reports failed")
	}
	adminTok := e.NewInstanceAdmin("root")
	status, body := e.Do(http.MethodGet, "/v1/reports", adminTok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET /v1/reports = %d", status)
	}
	var rows [][]cbor.RawMessage
	mustUnmarshalBody(t, body, &rows)
	if len(rows) != 1 {
		t.Fatalf("reports = %d", len(rows))
	}
	var shown []byte
	mustUnmarshal(t, rows[0][4], &shown)
	if !bytes.Equal(shown, envelope) {
		t.Fatal("the report view does not show exactly the submitted envelope")
	}
	// It shows nothing else about the group: no other message, no member list.
	if len(rows[0]) != 12 {
		t.Fatalf("a report row has %d elements; the shape is fixed at 12", len(rows[0]))
	}
	var gotReporter, gotGroup id.ID
	var gotSeq, gotStatus, gotCreated uint64
	var gotResult string
	mustUnmarshal(t, rows[0][1], &gotReporter)
	mustUnmarshal(t, rows[0][2], &gotGroup)
	mustUnmarshal(t, rows[0][3], &gotSeq)
	mustUnmarshal(t, rows[0][5], &gotResult)
	mustUnmarshal(t, rows[0][6], &gotStatus)
	mustUnmarshal(t, rows[0][7], &gotCreated)
	if gotReporter != reporter || gotGroup != group || gotSeq != seq || gotResult != "verified" ||
		gotStatus != 0 || gotCreated != uint64(e.Clk.Now().Unix()) {
		t.Fatalf("report row = %v %v %d %q %d %d", gotReporter, gotGroup, gotSeq, gotResult, gotStatus, gotCreated)
	}
	// A non-admin cannot read the queue at all.
	if status, _ := e.Do(http.MethodGet, "/v1/reports", reporterTok, nil); status != http.StatusForbidden {
		t.Fatal("a non-admin read the report queue")
	}
}

// The queue is newest first and bounded by limit.
func TestTheReportQueueIsNewestFirstAndBounded(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	_, tok := e.NewUser("reporter")
	var ids []id.ID
	for range 3 {
		filed := e.report(t, tok, group, seq, envelope, kf).ID
		closing := e.Clk.Now().Unix() // so that the next one is not the same open report
		if err := e.Repo.UpdateReportStatus(t.Context(), filed, id.Zero, 0, 1, &closing); err != nil {
			t.Fatalf("UpdateReportStatus: %v", err)
		}
		ids = append(ids, filed)
		e.Clk.Advance(time.Second)
	}
	adminTok := e.NewInstanceAdmin("root")
	status, body := e.Do(http.MethodGet, "/v1/reports?limit=2", adminTok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET /v1/reports = %d", status)
	}
	var rows [][]cbor.RawMessage
	mustUnmarshalBody(t, body, &rows)
	if len(rows) != 2 {
		t.Fatalf("limit=2 answered %d rows", len(rows))
	}
	for i, want := range []id.ID{ids[2], ids[1]} {
		var got id.ID
		mustUnmarshal(t, rows[i][0], &got)
		if got != want {
			t.Fatalf("row %d is %v, want %v (newest first)", i, got, want)
		}
	}
}

// PATCH moves the status, keeps the instance's own verification result (a
// moderator cannot relabel a forgery "verified") and writes an audit row.
func TestPatchingAReportMovesItsStatusAndIsAudited(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	_, tok := e.member(t, group, "reporter")
	forged := e.report(t, tok, group, seq, forgeBody(t, envelope, "forged"), kf)
	adminTok := e.NewInstanceAdmin("root")
	path := "/v1/reports/" + forged.ID.String()

	if status, _ := e.Do(http.MethodPatch, path, tok, []any{uint64(1), "resolved", uint64(0)}); status != http.StatusForbidden {
		t.Fatalf("a non-admin PATCH = %d, want 403", status)
	}
	if status, body := e.Do(http.MethodPatch, path, adminTok, []any{uint64(2), "not what it claims", uint64(0)}); status != http.StatusNoContent {
		t.Fatalf("PATCH = %d (%x)", status, body)
	}
	row, err := e.Repo.GetReport(t.Context(), forged.ID, id.Zero)
	if err != nil {
		t.Fatalf("GetReport: %v", err)
	}
	if row.Status != 2 {
		t.Fatalf("status = %d, want 2", row.Status)
	}
	if row.VerificationResult != "commitment_mismatch" {
		t.Fatalf("PATCH rewrote the verification result to %q", row.VerificationResult)
	}
	audit, err := e.Repo.ListAudit(t.Context(), 0, 10)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	if len(audit) != 1 || audit[0].Action != "report.dismiss" || audit[0].Target != forged.ID.String() ||
		audit[0].Detail != "not what it claims" || audit[0].Actor == nil {
		t.Fatalf("audit = %+v", audit)
	}

	for name, body := range map[string][]any{
		"status out of range": {uint64(3), "", uint64(2)},
		"seen out of range":   {uint64(1), "", uint64(3)},
		"nothing seen":        {uint64(1), ""},
		"NUL in result":       {uint64(1), "a\x00b", uint64(2)},
		"result too long":     {uint64(1), string(bytes.Repeat([]byte{'r'}, 1025)), uint64(2)},
	} {
		if status, _ := e.Do(http.MethodPatch, path, adminTok, body); status != http.StatusBadRequest {
			t.Errorf("%s: PATCH = %d, want 400", name, status)
		}
	}
	if status, _ := e.Do(http.MethodPatch, "/v1/reports/"+id.New().String(), adminTok, []any{uint64(1), "", uint64(0)}); status != http.StatusNotFound {
		t.Fatalf("PATCH of an unknown report = %d, want 404", status)
	}
	if status, _ := e.Do(http.MethodPatch, "/v1/reports/nope", adminTok, []any{uint64(1), "", uint64(0)}); status != http.StatusBadRequest {
		t.Fatalf("PATCH of a malformed id = %d, want 400", status)
	}
}

func TestAReportIsRefusedOnlyForAMalformedRequest(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	_, tok := e.NewUser("reporter")
	if status, _ := e.Do(http.MethodPost, "/v1/reports", "", []any{group, seq, envelope, kf}); status != http.StatusUnauthorized {
		t.Fatalf("an anonymous report = %d, want 401", status)
	}
	for name, body := range map[string][]any{
		"k_f of 31 bytes":  {group, seq, envelope, kf[:31]},
		"k_f of 33 bytes":  {group, seq, envelope, append(slices.Clone(kf), 0)},
		"three elements":   {group, seq, envelope},
		"short group id":   {group[:15], seq, envelope, kf},
		"envelope as text": {group, seq, "envelope", kf},
	} {
		if status, _ := e.Do(http.MethodPost, "/v1/reports", tok, body); status != http.StatusBadRequest {
			t.Errorf("%s: POST = %d, want 400", name, status)
		}
	}
	if status, _ := e.Do(http.MethodGet, "/v1/reports", "", nil); status != http.StatusUnauthorized {
		t.Fatalf("an anonymous GET = %d, want 401", status)
	}
}

// A server-readable channel's message is reportable by its channel id: the
// franking tuple lives in readable_messages, with channel_id in the group_id
// slot and epoch 0 (protocol/09 § Readable channels). An edit re-franks, so the
// edited envelope verifies and the original no longer does; a delete keeps the
// tuple.
func TestAReadableChannelMessageVerifies(t *testing.T) {
	f := newReadableFixture(t)
	e := f.e
	api.NewReports(e.Repo, f.keys, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	ch := readableChannel(t, e, f.cid, f.ownerTok)
	kf := bytes.Repeat([]byte{0x06}, 32)
	original := envelope0(t, "a readable message")
	seq := postReadable(t, e, ch, f.ownerTok, original)

	re := &reportEnv{env: e}
	_, tok := e.NewUser("reporter")
	joinCommunity(t, e, f.cid, tok)
	row := re.report(t, tok, ch, seq, original, kf)
	if row.VerificationResult != "verified" {
		t.Fatalf("a readable message verified as %q", row.VerificationResult)
	}
	keyID, _ := f.keys.Current()
	if row.FrankingKeyID != keyID || row.GroupID != ch {
		t.Fatalf("report = %+v, want key %v and the channel id in group_id", row, keyID)
	}
	if got := re.report(t, tok, ch, seq, forgeBody(t, original, "forged"), kf).VerificationResult; got != "commitment_mismatch" {
		t.Fatalf("a forged readable report verified as %q", got)
	}

	// Someone who is not in the community files only what verifies, by the channel's id too.
	_, outsiderTok := e.NewUser("outsider")
	if got := re.report(t, outsiderTok, ch, seq, original, kf).VerificationResult; got != "verified" {
		t.Fatalf("an outsider's true report verified as %q", got)
	}
	_, unknown := e.Do(http.MethodPost, "/v1/reports", outsiderTok, []any{id.New(), seq, original, kf})
	for _, at := range []uint64{seq, seq + 1} {
		status, body := e.Do(http.MethodPost, "/v1/reports", outsiderTok, []any{ch, at, forgeBody(t, original, "forged"), kf})
		if status != http.StatusNotFound || !bytes.Equal(body, unknown) {
			t.Fatalf("an outsider's forged report of seq %d = %d (%x), want 404 (%x)", at, status, body, unknown)
		}
	}

	// The edit re-franks at the edit's time, by the editing device.
	e.Clk.Advance(time.Minute)
	edited := envelopeOf(t, 1, "a readable message, edited")
	if status, body := e.Do(http.MethodPatch, "/v1/channels/"+ch.String()+"/messages/1", f.ownerTok, []any{edited}); status != http.StatusNoContent {
		t.Fatalf("PATCH = %d (%x)", status, body)
	}
	if got := re.report(t, tok, ch, seq, edited, kf).VerificationResult; got != "verified" {
		t.Fatalf("an edited readable message verified as %q", got)
	}
	if got := re.report(t, tok, ch, seq, original, kf).VerificationResult; got != "commitment_mismatch" {
		t.Fatalf("the replaced envelope verified as %q", got)
	}

	// A delete empties the envelope; the franking tuple survives.
	if status, body := e.Do(http.MethodDelete, "/v1/channels/"+ch.String()+"/messages/1", f.ownerTok, nil); status != http.StatusNoContent {
		t.Fatalf("DELETE = %d (%x)", status, body)
	}
	if got := re.report(t, tok, ch, seq, edited, kf).VerificationResult; got != "verified" {
		t.Fatalf("a deleted readable message verified as %q", got)
	}
	if status, _ := e.Do(http.MethodPost, "/v1/reports", tok, []any{ch, seq + 1, edited, kf}); status != http.StatusNotFound {
		t.Fatalf("a report against an unknown readable seq = %d, want 404", status)
	}
}

// The franking equations are a cross-implementation contract (protocol/04):
// the committed corpus that the TypeScript reference generator writes, and the
// Rust core and the delivery service replay, must come out of the verifier's
// Commitment and Tag byte for byte.
func TestTheFrankingVectorsMatch(t *testing.T) {
	var env struct {
		Cases []struct {
			Name       string `json:"name"`
			CBOR       string `json:"cbor"`
			Commitment string `json:"commitment"`
			Envelope   struct {
				KF string `json:"kf"`
			} `json:"envelope"`
		} `json:"cases"`
	}
	readVectors(t, "envelope.json", &env)
	var doc frankingVectors
	readVectors(t, "franking.json", &doc)
	if len(env.Cases) == 0 || len(doc.Cases) == 0 {
		t.Fatal("the franking vector corpus is empty; the protocol-vectors generator has not run")
	}
	for _, v := range env.Cases {
		t.Run("C/"+v.Name, func(t *testing.T) {
			got, err := api.Commitment(mustHex(t, v.CBOR), mustHex(t, v.Envelope.KF))
			if err != nil {
				t.Fatalf("Commitment: %v", err)
			}
			if want := mustHex(t, v.Commitment); !bytes.Equal(got, want) {
				t.Fatalf("C = %x, want %x", got, want)
			}
		})
	}
	for _, v := range doc.Cases {
		t.Run(fmt.Sprintf("T/seq %d", v.Seq), func(t *testing.T) {
			got := api.Tag(mustHex(t, doc.InstanceFrankingKey), mustID(t, v.GroupID), v.Epoch, v.Seq,
				mustID(t, v.UploaderDevice), mustHex(t, v.Commitment), v.RecvTS)
			if want := mustHex(t, v.Tag); !bytes.Equal(got, want) {
				t.Fatalf("T = %x, want %x", got, want)
			}
		})
	}
}

// The corpus end to end: every franking.json case stored as the delivery
// service would store it, under the corpus's instance key, and reported with
// the corpus's envelope and k_f (0x06 x 32, protocol/vectors/README.md). The
// report path must say "verified" for each, which pins the verifier's choice of
// stored fields (recv_ts is created, the uploader is uploader_device) to the
// corpus rather than to the formula the handler happens to share with the tests.
func TestTheFrankingCorpusVerifiesThroughTheReportRoute(t *testing.T) {
	var doc frankingVectors
	readVectors(t, "franking.json", &doc)
	e := &reportEnv{env: newEnv(t)}
	keyID := id.New()
	keys := api.NewStaticFrankingKeys(api.FrankingKey{ID: keyID, Key: mustHex(t, doc.InstanceFrankingKey)})
	api.NewReports(e.Repo, keys, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	_, tok := e.NewUser("reporter")
	envelope := mustHex(t, doc.EnvelopeCBOR)
	kf := bytes.Repeat([]byte{0x06}, 32)
	created := map[id.ID]bool{}
	for _, v := range doc.Cases {
		group := mustID(t, v.GroupID)
		if !created[group] {
			g := store.GroupRow{
				GroupID: group, Binding: []byte{0x80}, TargetID: id.New(), Ciphersuite: 1,
				ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 1,
			}
			if err := e.Repo.CreateGroup(t.Context(), g); err != nil {
				t.Fatalf("CreateGroup: %v", err)
			}
			created[group] = true
		}
		if err := e.Repo.PutAppMessage(t.Context(), store.AppMessageRow{
			GroupID: group, Seq: v.Seq, Epoch: v.Epoch, UploaderDevice: mustID(t, v.UploaderDevice),
			Blob: []byte("x"), CommitmentC: mustHex(t, v.Commitment), FrankingTag: mustHex(t, v.Tag),
			Size: 1, Created: v.RecvTS, FrankingKeyID: keyID,
		}); err != nil {
			t.Fatalf("PutAppMessage: %v", err)
		}
		if got := e.report(t, tok, group, v.Seq, envelope, kf).VerificationResult; got != "verified" {
			t.Fatalf("seq %d: the corpus case verified as %q", v.Seq, got)
		}
	}
}

// A readable envelope that fits the cap must be reportable: the report wraps it in about 65 bytes
// of ids and heads, which the report body cap allows for.
func TestACapSizedReadableMessageCanBeReported(t *testing.T) {
	env := maximalTenFileEnvelope(t)
	capBytes := int64(len(env)) + 8
	f := newReadableFixtureCap(t, capBytes)
	e := f.e
	api.NewReports(e.Repo, f.keys, e.Clk, slog.New(slog.DiscardHandler)).WithMaxCiphertextBytes(capBytes).Register(e.Mux)
	ch := readableChannel(t, e, f.cid, f.ownerTok)
	seq := postReadable(t, e, ch, f.ownerTok, env)
	re := &reportEnv{env: e}
	_, tok := e.NewUser("reporter")
	if row := re.report(t, tok, ch, seq, env, bytes.Repeat([]byte{0x06}, 32)); row.VerificationResult != "verified" {
		t.Fatalf("a cap-sized readable message verified as %q", row.VerificationResult)
	}
}

// ---- What the host withholds, names and pages (Task 1.6 of the moderation plan).

// shownReport is one row of GET /v1/reports as a client reads it.
type shownReport struct {
	_            struct{} `cbor:",toarray"`
	ID           id.ID
	Reporter     id.ID
	Group        id.ID
	Seq          uint64
	Envelope     []byte
	Result       string
	Status       uint64
	Created      uint64
	ReporterName *string
	AuthorName   *string
	ChannelID    *id.ID
	Place        *[]string
}

// queueEnv is the report and admin routes over one repository: ada and ben run the host, cas reports, and dee writes
// whatever nobody else does.
type queueEnv struct {
	*reportEnv
	group              id.ID
	ada, ben, cas, dee string // their tokens
	seq                uint64
}

func newQueueEnv(t *testing.T, repo store.Repository, log *slog.Logger) *queueEnv {
	t.Helper()
	e := &queueEnv{reportEnv: &reportEnv{env: newEnvOn(t, repo), Keys: newRotatingKeys()}, seq: 6}
	api.NewReports(repo, e.Keys, e.Clk, log).Register(e.Mux)
	api.NewAdmin(repo, nil, e.Clk, log).Register(e.Mux)
	e.ada, e.ben = e.NewInstanceAdmin("ada"), e.NewInstanceAdmin("ben")
	_, e.cas = e.NewUser("cas")
	_, e.dee = e.NewUser("dee")
	e.group = seedGroupRow(t, e.env)
	return e
}

// fileAbout stores a message of author's and files cas's report of it, one second after the last, and returns its id.
func (e *queueEnv) fileAbout(t *testing.T, author string) id.ID {
	t.Helper()
	e.seq++
	e.Clk.Advance(time.Second)
	kf := bytes.Repeat([]byte{byte(e.seq)}, 32)
	envelope := frankedEnvelope(t, "a reported message", kf)
	putFranked(t, e.reportEnv, e.group, e.seq, 3, e.sess[author].DeviceID, envelope, kf)
	return e.report(t, e.cas, e.group, e.seq, envelope, kf).ID
}

func (e *queueEnv) queue(t *testing.T, tok, query string) []shownReport {
	t.Helper()
	status, body := e.Do(http.MethodGet, "/v1/reports"+query, tok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET /v1/reports%s = %d (%x)", query, status, body)
	}
	var rows []shownReport
	mustUnmarshalBody(t, body, &rows)
	return rows
}

func (e *queueEnv) wantQueue(t *testing.T, what, tok, query string, want ...id.ID) {
	t.Helper()
	got := []id.ID{}
	for _, r := range e.queue(t, tok, query) {
		got = append(got, r.ID)
	}
	if !slices.Equal(got, want) {
		t.Fatalf("%s: GET /v1/reports%s lists %v, want %v", what, query, got, want)
	}
}

// move is the decision of somebody who saw the report as it is.
func (e *queueEnv) move(t *testing.T, tok string, report id.ID, status uint64, note string) {
	t.Helper()
	row, err := e.Repo.GetReport(t.Context(), report, id.Zero)
	if err != nil {
		t.Fatalf("GetReport: %v", err)
	}
	seen := uint64(max(row.Status, 0))
	if code, body := e.Do(http.MethodPatch, "/v1/reports/"+report.String(), tok, []any{status, note, seen}); code != http.StatusNoContent {
		t.Fatalf("PATCH to %d = %d (%x)", status, code, body)
	}
}

// auditOf is what tok reads in GET /v1/admin/audit, each row as "action target detail".
func (e *queueEnv) auditOf(t *testing.T, tok, query string) []string {
	t.Helper()
	status, body := e.Do(http.MethodGet, "/v1/admin/audit"+query, tok, nil)
	if status != http.StatusOK {
		t.Fatalf("GET /v1/admin/audit = %d (%x)", status, body)
	}
	var items []auditItem
	mustUnmarshalBody(t, body, &items)
	out := []string{}
	for _, i := range items {
		out = append(out, i.Action+" "+i.Target+" "+i.Detail)
	}
	return out
}

func (e *queueEnv) sweep(t *testing.T) {
	t.Helper()
	if err := api.SweepReports(t.Context(), e.Repo, e.Clk.Now()); err != nil {
		t.Fatalf("SweepReports: %v", err)
	}
}

func onQueue(t *testing.T, test func(t *testing.T, e *queueEnv)) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		test(t, newQueueEnv(t, repo, slog.New(slog.DiscardHandler)))
	})
}

// An admin who wrote a reported message cannot tell that there is a report: not from the list, a short page, the
// cursor, a PATCH or the audit log, and not after the sweep took the report away and left its audit rows.
func TestReportsWithholdTheAuthorsOwn(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		older, other := e.fileAbout(t, e.dee), e.fileAbout(t, e.dee)
		own := e.fileAbout(t, e.ada)
		e.wantQueue(t, "ben", e.ben, "", own, other, older)
		e.wantQueue(t, "ada", e.ada, "", other, older)
		e.wantQueue(t, "ada's short page", e.ada, "?limit=1", other)
		e.wantQueue(t, "ada's next page", e.ada, "?limit=1&before="+other.String(), older)
		e.wantQueue(t, "ben's next page", e.ben, "?limit=1&before="+own.String(), other)

		same := func(what, method, path, unknownPath string, body any, want int) {
			t.Helper()
			gotStatus, got := e.Do(method, path, e.ada, body)
			unknownStatus, unknown := e.Do(method, unknownPath, e.ada, body)
			if gotStatus != want || unknownStatus != want || !bytes.Equal(got, unknown) {
				t.Fatalf("%s: ada's own = %d %x, an unknown id = %d %x; want the same %d", what, gotStatus, got, unknownStatus, unknown, want)
			}
		}
		nobody := id.New().String()
		same("before", http.MethodGet, "/v1/reports?before="+own.String(), "/v1/reports?before="+nobody, nil, http.StatusBadRequest)
		for status := range uint64(4) {
			want := http.StatusNotFound
			if status > 2 {
				want = http.StatusBadRequest
			}
			same("PATCH", http.MethodPatch, "/v1/reports/"+own.String(), "/v1/reports/"+nobody, []any{status, "x", uint64(0)}, want)
		}
		if row, err := e.Repo.GetReport(t.Context(), own, id.Zero); err != nil || row.Status != 0 || row.ClosedAt != nil {
			t.Fatalf("ada's PATCH reached the report: %+v, %v", row, err)
		}

		e.move(t, e.ben, other, 1, "fine")
		e.move(t, e.ben, own, 1, "ada wrote this")
		row := func(action string, report id.ID, note string) string {
			return action + " " + report.String() + " " + note
		}
		about, ofOwn := row("report.resolve", other, "fine"), row("report.resolve", own, "ada wrote this")
		wantAudit := func(what, tok, query string, want ...string) {
			t.Helper()
			if got := e.auditOf(t, tok, query); !slices.Equal(got, want) {
				t.Fatalf("%s: the audit log is %q, want %q", what, got, want)
			}
		}
		wantAudit("ben", e.ben, "", ofOwn, about)
		wantAudit("ada", e.ada, "", about)
		wantAudit("ada's short page", e.ada, "?limit=1", about)

		e.Clk.Advance(90 * 24 * time.Hour)
		e.sweep(t)
		e.wantQueue(t, "ben after the sweep", e.ben, "", older)
		wantAudit("ben after the sweep", e.ben, "", row("report.resolve", own, ""), row("report.resolve", other, ""))
		wantAudit("ada after the sweep", e.ada, "", row("report.resolve", other, ""))
	})
}

func TestReportsWithholdWhenTheOnlyAdminWroteIt(t *testing.T) {
	e := &reportEnv{env: newEnv(t), Keys: newRotatingKeys()}
	api.NewReports(e.Repo, e.Keys, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	q := &queueEnv{reportEnv: e, group: seedGroupRow(t, e.env), ada: e.NewInstanceAdmin("ada")}
	_, q.cas = e.NewUser("cas")
	own := q.fileAbout(t, q.ada)
	q.wantQueue(t, "the only admin", q.ada, "")
	q.wantQueue(t, "a second admin", e.NewInstanceAdmin("ben"), "", own)
}

// The reporter's answer says nothing about who wrote the message.
func TestReportFilingAnswersTheSameWhoeverWroteIt(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		answer := func(author string) (int, []byte) {
			e.seq++
			kf := bytes.Repeat([]byte{6}, 32)
			envelope := frankedEnvelope(t, "a message", kf)
			putFranked(t, e.reportEnv, e.group, e.seq, 3, e.sess[author].DeviceID, envelope, kf)
			status, body := e.Do(http.MethodPost, "/v1/reports", e.cas, []any{e.group, e.seq, envelope, kf})
			if len(body) < 18 {
				t.Fatalf("POST = %d %x", status, body)
			}
			return status, append(body[:2:2], body[18:]...) // without the 16 random bytes of the id
		}
		status, body := answer(e.dee)
		if status != http.StatusCreated {
			t.Fatalf("POST = %d", status)
		}
		if s, b := answer(e.ada); s != status || !bytes.Equal(b, body) {
			t.Fatalf("a report about an admin = %d %x, about anyone else %d %x", s, b, status, body)
		}
	})
}

func TestReportAuthorUnknownIsShownToAll(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		e.seq++
		kf := make([]byte, 32)
		envelope := frankedEnvelope(t, "from a device nobody knows", kf)
		putFranked(t, e.reportEnv, e.group, e.seq, 3, id.New(), envelope, kf)
		row := e.report(t, e.cas, e.group, e.seq, envelope, kf)
		if row.AuthorUser != nil {
			t.Fatalf("the author is %v, want unknown", row.AuthorUser)
		}
		for _, tok := range []string{e.ada, e.ben} {
			if rows := e.queue(t, tok, ""); len(rows) != 1 || rows[0].ID != row.ID || rows[0].AuthorName != nil {
				t.Fatalf("the queue is %+v, want the report with no author's name", rows)
			}
		}
	})
}

// The author is recorded for a report that does not verify too, and for a server-readable message from its sender.
func TestEveryFindingRecordsTheAuthor(t *testing.T) {
	e, group, seq, envelope, kf := seedFrankedMessage(t)
	author, authorTok := e.NewUser("author")
	putFranked(t, e, group, seq+1, 3, e.sess[authorTok].DeviceID, envelope, kf)
	_, tok := e.member(t, group, "reporter")
	for what, sent := range map[string][]byte{"verified": envelope, "commitment_mismatch": forgeBody(t, envelope, "x"), "envelope_malformed": {0}} {
		if row := e.report(t, tok, group, seq+1, sent, kf); row.VerificationResult != what || row.AuthorUser == nil || *row.AuthorUser != author {
			t.Fatalf("%s: the report is %q about %v, want %v", what, row.VerificationResult, row.AuthorUser, author)
		}
	}
	f := newReadableFixture(t)
	api.NewReports(f.e.Repo, f.keys, f.e.Clk, slog.New(slog.DiscardHandler)).Register(f.e.Mux)
	ch := readableChannel(t, f.e, f.cid, f.ownerTok)
	sent := envelope0(t, "a readable message")
	readableSeq := postReadable(t, f.e, ch, f.ownerTok, sent)
	r := &reportEnv{env: f.e}
	if row := r.report(t, f.ownerTok, ch, readableSeq, sent, bytes.Repeat([]byte{0x06}, 32)); row.AuthorUser == nil || *row.AuthorUser != userOf(t, f.e, f.ownerTok) {
		t.Fatalf("a readable message's author is %v", row.AuthorUser)
	}
}

func TestReportRowsNameThePeopleAndThePlace(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		ctx, now := t.Context(), e.Clk.Now().Unix()
		cid := id.New()
		if err := e.Repo.CreateCommunity(ctx, store.CommunityRow{ID: cid, Owner: userOf(t, e.env, e.dee), Name: "Garden", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: now}); err != nil {
			t.Fatalf("CreateCommunity: %v", err)
		}
		channel := func(community *id.ID, kind uint8, name string) id.ID {
			ch := store.ChannelRow{ID: id.New(), CommunityID: community, Kind: kind, Name: name, SettingsJSON: []byte(`{}`), HostPolicyVersion: 1, Created: now}
			if err := e.Repo.CreateChannel(ctx, ch); err != nil {
				t.Fatalf("CreateChannel: %v", err)
			}
			g := store.GroupRow{GroupID: id.New(), Binding: []byte{0x80}, TargetID: ch.ID, Ciphersuite: 1, ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: now}
			if err := e.Repo.CreateGroup(ctx, g); err != nil {
				t.Fatalf("CreateGroup: %v", err)
			}
			e.group = g.GroupID
			e.fileAbout(t, e.dee)
			return ch.ID
		}
		text := channel(&cid, api.ChannelText, "tomatoes")
		dm := channel(nil, api.ChannelDM, "")
		want := func(what string, row shownReport, reporter, author string, ch id.ID, place ...string) {
			t.Helper()
			name := func(s *string) string {
				if s == nil {
					return ""
				}
				return *s
			}
			var got []string
			if row.Place != nil {
				got = *row.Place
			}
			if name(row.ReporterName) != reporter || name(row.AuthorName) != author || row.ChannelID == nil || *row.ChannelID != ch || !slices.Equal(got, place) {
				t.Fatalf("%s: reporter %q, author %q, channel %v, place %q", what, name(row.ReporterName), name(row.AuthorName), row.ChannelID, got)
			}
		}
		rows := e.queue(t, e.ben, "")
		want("a DM", rows[0], "cas", "dee", dm)
		want("a channel", rows[1], "cas", "dee", text, "tomatoes", "Garden")

		empty := ""
		if _, err := e.Repo.UpdateProfile(ctx, userOf(t, e.env, e.cas), &empty, nil, nil); err != nil {
			t.Fatalf("UpdateProfile: %v", err)
		}
		if err := e.Repo.Tx(ctx, func(tx store.Repository) error { return tx.TombstoneUser(ctx, userOf(t, e.env, e.dee), now) }); err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		if err := e.Repo.DeleteChannel(ctx, text, now); err != nil {
			t.Fatalf("DeleteChannel: %v", err)
		}
		cas, err := e.Repo.GetUser(ctx, userOf(t, e.env, e.cas))
		if err != nil {
			t.Fatal(err)
		}
		want("a deleted author and channel", e.queue(t, e.ben, "")[1], cas.Username, "", text)
	})
}

// A page ends before the envelope that would take it past 8 MiB, and the rest follows with before.
func TestReportsPageStopsAtTheByteBudget(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		put := func(author *id.ID, size int) id.ID {
			e.Clk.Advance(time.Second)
			row := store.ReportRow{ID: id.New(), Reporter: id.New(), AuthorUser: author, GroupID: id.New(), RevealedEnvelope: make([]byte, size),
				KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: e.Clk.Now().Unix()}
			if _, err := e.Repo.PutReport(t.Context(), row); err != nil {
				t.Fatalf("PutReport: %v", err)
			}
			return row.ID
		}
		const mib = 1 << 20
		oldest, over, fits, newest := put(nil, 10), put(nil, 1), put(nil, 3*mib), put(nil, 5*mib)
		e.wantQueue(t, "exactly 8 MiB", e.ben, "", newest, fits)
		e.wantQueue(t, "the rest", e.ben, "?before="+fits.String(), over, oldest)
		e.wantQueue(t, "the end", e.ben, "?before="+oldest.String())

		// What is withheld from ada takes nothing from ada's page: a shorter page would tell them that it is there.
		ada := userOf(t, e.env, e.ada)
		a := put(nil, 2)
		own1, own2 := put(&ada, 5*mib), put(&ada, 5*mib)
		b := put(nil, 3)
		e.wantQueue(t, "ben's page of large reports", e.ben, "", b, own2)
		e.wantQueue(t, "ben's next page", e.ben, "?before="+own2.String(), own1, a)
		e.wantQueue(t, "ada's page", e.ada, "?limit=2", b, a)
		e.wantQueue(t, "ada's full page", e.ada, "", b, a, newest)
	})
}

func TestReportsPageHoldsOneMaximalReport(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		older := e.fileAbout(t, e.dee)
		row := store.ReportRow{ID: id.New(), Reporter: id.New(), GroupID: id.New(), RevealedEnvelope: make([]byte, 9<<20),
			KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: e.Clk.Now().Unix() + 1}
		if _, err := e.Repo.PutReport(t.Context(), row); err != nil {
			t.Fatalf("PutReport: %v", err)
		}
		e.wantQueue(t, "a report over the budget", e.ben, "", row.ID)
		e.wantQueue(t, "the one after it", e.ben, "?before="+row.ID.String(), older)
	})
}

// Reports of one second are paged by id, and a before that is no report's id is refused.
func TestReportsPageThroughOneSecond(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		var ids []id.ID
		for range 5 {
			row := store.ReportRow{ID: id.New(), Reporter: id.New(), GroupID: id.New(), RevealedEnvelope: []byte{1}, KF: make([]byte, 32),
				FrankingKeyID: id.New(), VerificationResult: "verified", Created: 7}
			if _, err := e.Repo.PutReport(t.Context(), row); err != nil {
				t.Fatalf("PutReport: %v", err)
			}
			ids = append(ids, row.ID)
		}
		slices.SortFunc(ids, func(a, b id.ID) int { return bytes.Compare(b[:], a[:]) })
		e.wantQueue(t, "page 1", e.ben, "?limit=2", ids[:2]...)
		e.wantQueue(t, "page 2", e.ben, "?limit=2&before="+ids[1].String(), ids[2:4]...)
		e.wantQueue(t, "page 3", e.ben, "?limit=2&before="+ids[3].String(), ids[4])
		for _, bad := range []string{"", "nope", id.New().String(), ids[0].String() + "00"} {
			if status, body := e.Do(http.MethodGet, "/v1/reports?before="+bad, e.ben, nil); status != http.StatusBadRequest || e.ErrCode(body) != "E_INVALID_REQUEST" {
				t.Fatalf("before=%q = %d %x, want 400 E_INVALID_REQUEST", bad, status, body)
			}
		}
	})
}

// A closed report goes 90 days after it was closed, to the second, with its envelope and the notes about it.
func TestClosedReportGoesAfter90Days(t *testing.T) {
	const kept = 90 * 24 * time.Hour
	onQueue(t, func(t *testing.T, e *queueEnv) {
		open, closed, reopened := e.fileAbout(t, e.dee), e.fileAbout(t, e.dee), e.fileAbout(t, e.dee)
		e.move(t, e.ben, closed, 1, "a private word")
		e.move(t, e.ben, reopened, 2, "another")

		// Between two closed states the first time stays: a day later is not a new start.
		e.Clk.Advance(24 * time.Hour)
		e.move(t, e.ben, closed, 2, "a second word")
		e.Clk.Advance(kept - 48*time.Hour) // day 89
		e.move(t, e.ben, reopened, 0, "look again")
		e.Clk.Advance(24*time.Hour - time.Second)
		e.sweep(t)
		e.wantQueue(t, "a second before 90 days", e.ben, "", reopened, closed, open)

		e.Clk.Advance(time.Second)
		e.sweep(t)
		e.wantQueue(t, "at 90 days", e.ben, "", reopened, open)
		if _, err := e.Repo.GetReport(t.Context(), closed, id.Zero); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("the deleted report = %v, want ErrNotFound", err)
		}
		status, gone := e.Do(http.MethodPatch, "/v1/reports/"+closed.String(), e.ben, []any{uint64(1), "", uint64(2)})
		unknownStatus, unknown := e.Do(http.MethodPatch, "/v1/reports/"+id.New().String(), e.ben, []any{uint64(1), "", uint64(2)})
		if status != http.StatusNotFound || unknownStatus != status || !bytes.Equal(gone, unknown) {
			t.Fatalf("a deleted report = %d %x, an unknown one %d %x", status, gone, unknownStatus, unknown)
		}
		want := []string{"report.reopen " + reopened.String() + " look again", "report.dismiss " + closed.String() + " ",
			"report.dismiss " + reopened.String() + " another", "report.resolve " + closed.String() + " "}
		if got := e.auditOf(t, e.ben, ""); !slices.Equal(got, want) {
			t.Fatalf("the audit log is %q, want %q", got, want)
		}

		// The clock starts anew at the next closing.
		e.move(t, e.ben, reopened, 1, "")
		e.Clk.Advance(kept - time.Second)
		e.sweep(t)
		e.wantQueue(t, "closed again", e.ben, "", reopened, open)
		e.Clk.Advance(time.Second)
		e.sweep(t)
		e.wantQueue(t, "90 days after closing again", e.ben, "", open)
		e.Clk.Advance(20 * kept)
		e.sweep(t)
		e.wantQueue(t, "an open report of any age", e.ben, "", open)
	})
}

// Once the author's account is deleted nobody is left to withhold from: the audit rows forget them, and a later
// PATCH does not write them down again.
func TestTheAuditLogForgetsADeletedAuthor(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		ctx, ada := t.Context(), userOf(t, e.env, e.ada)
		own := e.fileAbout(t, e.ada)
		withheld := func() int {
			t.Helper()
			all, err := e.Repo.ListAudit(ctx, 0, 100)
			if err != nil {
				t.Fatal(err)
			}
			shown, err := e.Repo.ListAuditFor(ctx, ada, 0, 100)
			if err != nil {
				t.Fatal(err)
			}
			return len(all) - len(shown)
		}
		e.move(t, e.ben, own, 1, "")
		if n := withheld(); n != 1 {
			t.Fatalf("%d audit rows are withheld from the author, want 1", n)
		}
		if err := e.Repo.Tx(ctx, func(tx store.Repository) error { return tx.TombstoneUser(ctx, ada, e.Clk.Now().Unix()) }); err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		e.move(t, e.ben, own, 2, "")
		if n := withheld(); n != 0 {
			t.Fatalf("%d audit rows still name a deleted account, want none", n)
		}
	})
}

// racedRepo is a repository whose transactions write down which locks they take, and which run raced once, right after
// they have read a user.
type racedRepo struct {
	store.Repository
	taken *[]string
	raced func()
}

type racedTx struct {
	store.Repository
	r racedRepo
}

func (r racedRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(racedTx{tx, r}) })
}

func (tx racedTx) LockUser(ctx context.Context, user id.ID) error {
	*tx.r.taken = append(*tx.r.taken, "user")
	return tx.Repository.LockUser(ctx, user)
}

func (tx racedTx) UpdateReportStatus(ctx context.Context, report, reader id.ID, seen, status int32, closing *int64) error {
	*tx.r.taken = append(*tx.r.taken, "report")
	return tx.Repository.UpdateReportStatus(ctx, report, reader, seen, status, closing)
}

func (tx racedTx) GetUser(ctx context.Context, user id.ID) (store.UserRow, error) {
	row, err := tx.Repository.GetUser(ctx, user)
	tx.r.raced()
	return row, err
}

// The author's account is deleted while an admin closes the report: the deletion waits for the PATCH and then clears
// its audit row too. Without the lock on the author's row Postgres would let it pass between the read and the row.
func TestAnAuthorDeletedDuringAPatchIsForgotten(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		ctx, ada := t.Context(), userOf(t, e.env, e.ada)
		own := e.fileAbout(t, e.ada)
		var taken []string
		deleted := make(chan error, 1)
		repo := racedRepo{Repository: e.Repo, taken: &taken, raced: func() {
			go func() {
				deleted <- e.Repo.Tx(ctx, func(tx store.Repository) error { return tx.TombstoneUser(ctx, ada, e.Clk.Now().Unix()) })
			}()
			select {
			case err := <-deleted:
				t.Error("the deletion did not wait for the PATCH")
				deleted <- err
			case <-time.After(300 * time.Millisecond):
			}
		}}
		raced := &queueEnv{reportEnv: &reportEnv{env: newEnvOn(t, repo), Keys: e.Keys}}
		raced.sess = e.sess
		api.NewReports(repo, e.Keys, e.Clk, slog.New(slog.DiscardHandler)).Register(raced.Mux)
		raced.move(t, e.ben, own, 1, "")
		if err := <-deleted; err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		if !slices.Equal(taken, []string{"user", "report"}) {
			t.Fatalf("the PATCH takes its locks as %v, want the author's row before the report's", taken)
		}
		rows, err := e.Repo.ListAuditFor(ctx, ada, 0, 10)
		if err != nil || len(rows) != 1 {
			t.Fatalf("%d audit rows are not about the deleted account, %v; want the one there is", len(rows), err)
		}
	})
}

// Two admins decide on one report. The second one saw it as it was before, so the answer says that it changed, and the
// first decision stands: the status, the time of the closing and the audit log.
func TestADecisionOnAChangedReportChangesNothing(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		report := e.fileAbout(t, e.dee)
		const open, resolved, dismissed = uint64(0), uint64(1), uint64(2)
		decide := func(tok string, to, seen uint64) (int, []byte) {
			return e.Do(http.MethodPatch, "/v1/reports/"+report.String(), tok, []any{to, "mine", seen})
		}
		for _, c := range []struct{ first, late, seen uint64 }{
			{dismissed, resolved, open}, // the other way to close it
			{open, dismissed, resolved}, // opened again meanwhile
			{resolved, resolved, open},  // the same decision: the note would be a second one
			{open, open, dismissed},
		} {
			e.move(t, e.ada, report, c.first, "first")
			before, err := e.Repo.GetReport(t.Context(), report, id.Zero)
			if err != nil {
				t.Fatalf("GetReport: %v", err)
			}
			trail := e.auditOf(t, e.ada, "")
			e.Clk.Advance(time.Second)
			status, body := decide(e.ben, c.late, c.seen)
			if status != http.StatusConflict || !bytes.Contains(body, []byte(server.CodeReportChanged)) {
				t.Fatalf("%+v: the late decision = %d %x, want 409 %s", c, status, body, server.CodeReportChanged)
			}
			after, err := e.Repo.GetReport(t.Context(), report, id.Zero)
			if err != nil || !reflect.DeepEqual(after, before) {
				t.Fatalf("%+v: the late decision left %+v, %v; want %+v", c, after, err, before)
			}
			if got := e.auditOf(t, e.ada, ""); !slices.Equal(got, trail) {
				t.Fatalf("%+v: the audit log is %q, want %q", c, got, trail)
			}
		}
	})
}

// decidedMeanwhile lets another admin decide between a PATCH's read of the report and its write.
type decidedMeanwhile struct {
	store.Repository
	other func()
}

type decidedTx struct {
	store.Repository
	other func()
}

func (r decidedMeanwhile) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(decidedTx{tx, r.other}) })
}

func (tx decidedTx) UpdateReportStatus(ctx context.Context, report, reader id.ID, seen, status int32, closing *int64) error {
	tx.other()
	return tx.Repository.UpdateReportStatus(ctx, report, reader, seen, status, closing)
}

// Two decisions at the same moment, both on an open report: one is taken, whichever it is, and the other is told.
func TestOfTwoDecisionsAtOnceOneIsTaken(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		report, at := e.fileAbout(t, e.dee), e.Clk.Now().Unix()
		other := make(chan error, 1)
		repo := decidedMeanwhile{e.Repo, func() {
			go func() { other <- e.Repo.UpdateReportStatus(t.Context(), report, id.Zero, 0, 2, &at) }()
			select {
			case err := <-other:
				other <- err
			case <-time.After(300 * time.Millisecond): // it waits for the PATCH (SQLite has one writer)
			}
		}}
		raced := &queueEnv{reportEnv: &reportEnv{env: newEnvOn(t, repo), Keys: e.Keys}}
		raced.sess = e.sess
		api.NewReports(repo, e.Keys, e.Clk, slog.New(slog.DiscardHandler)).Register(raced.Mux)
		status, body := raced.Do(http.MethodPatch, "/v1/reports/"+report.String(), e.ben, []any{uint64(1), "", uint64(0)})
		theirs := <-other
		row, err := e.Repo.GetReport(t.Context(), report, id.Zero)
		if err != nil {
			t.Fatalf("GetReport: %v", err)
		}
		switch trail := e.auditOf(t, e.ada, ""); {
		case status == http.StatusNoContent:
			if !errors.Is(theirs, store.ErrNotFound) || row.Status != 1 || len(trail) != 1 {
				t.Fatalf("the PATCH was taken; the other = %v, status %d, audit %q", theirs, row.Status, trail)
			}
		case status == http.StatusConflict && bytes.Contains(body, []byte(server.CodeReportChanged)):
			if theirs != nil || row.Status != 2 || len(trail) != 0 {
				t.Fatalf("the PATCH was late; the other = %v, status %d, audit %q", theirs, row.Status, trail)
			}
		default:
			t.Fatalf("the PATCH = %d %x", status, body)
		}
	})
}

// A report whose answer was lost is sent again. While the first is open it is the same report: the same answer, one row,
// the first one's envelope. A report by somebody else, of another message or with another result is another one.
func TestTheSameReportAgainAnswersTheFirst(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		e.seq++
		seq, kf := e.seq, bytes.Repeat([]byte{7}, 32)
		envelope := frankedEnvelope(t, "a reported message", kf)
		putFranked(t, e.reportEnv, e.group, seq, 3, e.sess[e.dee].DeviceID, envelope, kf)
		members := []store.MemberRow{}
		for i, tok := range []string{e.cas, e.ben} {
			members = append(members, store.MemberRow{GroupID: e.group, LeafIndex: uint32(i), UserID: userOf(t, e.env, tok),
				DeviceID: e.sess[tok].DeviceID, SignatureKey: make([]byte, 32)})
		}
		if err := e.Repo.ReplaceMembers(t.Context(), e.group, 0, members); err != nil {
			t.Fatal(err)
		}
		first := e.report(t, e.cas, e.group, seq, envelope, kf)
		e.Clk.Advance(time.Second)
		if again := e.report(t, e.cas, e.group, seq, envelope, kf); again.ID != first.ID || again.Created != first.Created {
			t.Fatalf("filed again: %v of %d, want the first one, %v of %d", again.ID, again.Created, first.ID, first.Created)
		}
		e.wantQueue(t, "filed twice", e.ada, "", first.ID)

		// Two forgeries have the same result; the first one's bytes stay.
		e.Clk.Advance(time.Second)
		forged := e.report(t, e.cas, e.group, seq, forgeBody(t, envelope, "one"), kf)
		if other := e.report(t, e.cas, e.group, seq, forgeBody(t, envelope, "two"), kf); other.ID != forged.ID || !bytes.Equal(other.RevealedEnvelope, forged.RevealedEnvelope) {
			t.Fatal("a second forgery is not the first one's report as it was")
		}
		e.Clk.Advance(time.Second)
		bens := e.report(t, e.ben, e.group, seq, envelope, kf).ID
		e.wantQueue(t, "with a forgery and ben's own", e.ada, "", bens, forged.ID, first.ID)
		another := e.fileAbout(t, e.dee)
		e.wantQueue(t, "with another message", e.ada, "", another, bens, forged.ID, first.ID)

		// Closed, it is settled: the next one is new, and the old one cannot be opened beside it.
		e.move(t, e.ada, first.ID, 1, "seen")
		e.Clk.Advance(time.Second)
		second := e.report(t, e.cas, e.group, seq, envelope, kf).ID
		if second == first.ID {
			t.Fatal("a closed report took a new one's place")
		}
		if status, body := e.Do(http.MethodPatch, "/v1/reports/"+first.ID.String(), e.ada, []any{uint64(0), "again", uint64(1)}); status != http.StatusConflict || !bytes.Contains(body, []byte(server.CodeConflict)) {
			t.Fatalf("opening a report beside its open twin = %d (%x), want 409", status, body)
		}
		if row, err := e.Repo.GetReport(t.Context(), first.ID, id.Zero); err != nil || row.Status != 1 || row.ClosedAt == nil {
			t.Fatalf("the refused PATCH left status %d, %v", row.Status, err)
		}
		if got := e.auditOf(t, e.ada, ""); len(got) != 1 {
			t.Fatalf("the audit log is %v, want the closing alone", got)
		}
		e.move(t, e.ada, second, 2, "")
		e.move(t, e.ada, first.ID, 0, "")
	})
}

// Of many at one moment one is stored, and every one of them is answered as filed.
func TestTheSameReportAtOneMomentIsOneRow(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		e.seq++
		kf := bytes.Repeat([]byte{7}, 32)
		envelope := frankedEnvelope(t, "a reported message", kf)
		putFranked(t, e.reportEnv, e.group, e.seq, 3, e.sess[e.dee].DeviceID, envelope, kf)
		reporter := userOf(t, e.env, e.cas)
		const n = 16
		answers := make(chan error, n)
		ids := make(chan id.ID, n)
		start := make(chan struct{})
		for range n {
			go func() {
				row := store.ReportRow{ID: id.New(), Reporter: reporter, GroupID: e.group, Seq: e.seq, RevealedEnvelope: envelope, KF: kf,
					FrankingKeyID: id.New(), VerificationResult: "verified", Created: e.Clk.Now().Unix()}
				<-start
				filed, err := e.Repo.PutReport(context.WithoutCancel(t.Context()), row)
				ids <- filed
				answers <- err
			}()
		}
		close(start)
		stored := map[id.ID]bool{}
		for range n {
			stored[<-ids] = true
			if err := <-answers; err != nil {
				t.Errorf("PutReport: %v", err)
			}
		}
		rows := e.queue(t, e.ada, "")
		if len(rows) != 1 || len(stored) != 1 || !stored[rows[0].ID] {
			t.Fatalf("%d rows, and the answers name %d reports; want one", len(rows), len(stored))
		}
	})
}

// A report closed between the refused insert and the look for the open one is no answer: the report is filed anew. An
// admin closes what is open as fast as they can while a reporter sends the same report over and over.
func TestAReportClosedMeanwhileIsFiledAnew(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		ctx, at := t.Context(), e.Clk.Now().Unix()
		filed := make(chan id.ID, 1000)
		closed := make(chan error, 1)
		go func() {
			var failed error
			for report := range filed {
				// Answered twice, it is closed the first time.
				if err := e.Repo.UpdateReportStatus(ctx, report, id.Zero, 0, 1, &at); !errors.Is(err, store.ErrNotFound) {
					failed = errors.Join(failed, err)
				}
			}
			closed <- failed
		}()
		row := store.ReportRow{Reporter: id.New(), GroupID: id.New(), Seq: 1, RevealedEnvelope: []byte{1}, KF: make([]byte, 32),
			FrankingKeyID: id.New(), VerificationResult: "verified", Created: at}
		seen := map[id.ID]bool{}
		for range 500 {
			row.ID = id.New()
			report, err := e.Repo.PutReport(ctx, row)
			if err != nil {
				t.Errorf("PutReport: %v", err)
				break
			}
			seen[report] = true
			filed <- report
		}
		close(filed)
		if err := <-closed; err != nil {
			t.Fatalf("closing a report that was answered: %v", err)
		}
		if rows := e.queue(t, e.ada, "?limit=1000"); len(rows) != len(seen) || len(rows) < 2 {
			t.Fatalf("%d rows and %d different answers, want as many and more than one", len(rows), len(seen))
		}
	})
}

// countedRepo counts its transactions.
type countedRepo struct {
	store.Repository
	txs *int
}

func (r countedRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	*r.txs++
	return r.Repository.Tx(ctx, fn)
}

// One sweep deletes every report whose time is over, one report in each transaction: nobody can send while one works,
// and a transaction that holds one person's audit rows cannot wait for another's.
func TestTheSweepOfClosedReportsTakesOneReportATransaction(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		at := e.Clk.Now().Unix()
		if err := e.Repo.Tx(t.Context(), func(tx store.Repository) error {
			for range 250 {
				row := store.ReportRow{ID: id.New(), Reporter: id.New(), GroupID: id.New(), RevealedEnvelope: []byte{1},
					KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: at}
				if _, err := tx.PutReport(t.Context(), row); err != nil {
					return err
				}
				if err := tx.UpdateReportStatus(t.Context(), row.ID, id.Zero, 0, 1, &at); err != nil {
					return err
				}
				if err := tx.Audit(t.Context(), store.AuditRow{Action: "report.resolve", Target: row.ID.String(), Detail: "note", At: at}); err != nil {
					return err
				}
			}
			return nil
		}); err != nil {
			t.Fatal(err)
		}
		e.Clk.Advance(api.ReportRetention)
		txs := 0
		if err := api.SweepReports(t.Context(), countedRepo{e.Repo, &txs}, e.Clk.Now()); err != nil {
			t.Fatalf("SweepReports: %v", err)
		}
		if txs != 250 {
			t.Errorf("250 reports went in %d transactions, want one each", txs)
		}
		e.wantQueue(t, "after the sweep", e.ben, "")
		rows, err := e.Repo.ListAudit(t.Context(), 0, 1000)
		if err != nil || len(rows) != 250 {
			t.Fatalf("%d audit rows, %v; want all 250", len(rows), err)
		}
		for _, r := range rows {
			if r.Detail != "" {
				t.Fatalf("a note outlived its report: %q", r.Detail)
			}
		}
	})
}

// sweptRepo writes down, per transaction, what the sweep does in it.
type sweptRepo struct {
	store.Repository
	steps *[][]string
	// locked runs once the author's row is held.
	locked func()
}

type sweptTx struct {
	store.Repository
	r    sweptRepo
	step int
}

func (r sweptRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	*r.steps = append(*r.steps, nil)
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(sweptTx{tx, r, len(*r.steps) - 1}) })
}

func (tx sweptTx) note(what string) { (*tx.r.steps)[tx.step] = append((*tx.r.steps)[tx.step], what) }

func (tx sweptTx) LockUser(ctx context.Context, user id.ID) error {
	tx.note("user")
	err := tx.Repository.LockUser(ctx, user)
	if err == nil && tx.r.locked != nil {
		tx.r.locked()
	}
	return err
}

func (tx sweptTx) DeleteReportClosedBefore(ctx context.Context, report id.ID, at int64) (bool, error) {
	tx.note("report")
	return tx.Repository.DeleteReportClosedBefore(ctx, report, at)
}

func (tx sweptTx) EmptyReportNotes(ctx context.Context, report id.ID) error {
	tx.note("notes")
	return tx.Repository.EmptyReportNotes(ctx, report)
}

// A deletion takes the person's row and then their audit rows; the sweep of a report about them takes their row first
// too, so the two wait for each other and never each for the other. A report whose author is not known takes no row.
func TestTheSweepHoldsTheAuthorBeforeTheReport(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		own := e.fileAbout(t, e.ada)
		e.move(t, e.ben, own, 1, "a note")
		e.Clk.Advance(time.Second) // closed after it, so it is swept after it
		at := e.Clk.Now().Unix()
		unknown := store.ReportRow{ID: id.New(), Reporter: id.New(), GroupID: id.New(), RevealedEnvelope: []byte{1},
			KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: at}
		if err := e.Repo.Tx(t.Context(), func(tx store.Repository) error {
			if _, err := tx.PutReport(t.Context(), unknown); err != nil {
				return err
			}
			return tx.UpdateReportStatus(t.Context(), unknown.ID, id.Zero, 0, 1, &at)
		}); err != nil {
			t.Fatal(err)
		}
		e.Clk.Advance(api.ReportRetention)
		var steps [][]string
		if err := api.SweepReports(t.Context(), sweptRepo{Repository: e.Repo, steps: &steps}, e.Clk.Now()); err != nil {
			t.Fatalf("SweepReports: %v", err)
		}
		want := [][]string{{"user", "report", "notes"}, {"report", "notes"}}
		if !slices.EqualFunc(steps, want, slices.Equal[[]string]) {
			t.Fatalf("the sweep's transactions did %v, want %v", steps, want)
		}
	})
}

// The author's account is deleted while the sweep takes a report about them, which has two audit rows: the deletion
// waits for the sweep, and both end well, with no audit row about the account.
func TestADeletionWaitsForTheSweepOfAReportAboutThePerson(t *testing.T) {
	onQueue(t, func(t *testing.T, e *queueEnv) {
		ctx, ada := t.Context(), userOf(t, e.env, e.ada)
		own := e.fileAbout(t, e.ada)
		e.move(t, e.ben, own, 1, "first")
		e.move(t, e.ben, own, 0, "again")
		e.move(t, e.ben, own, 2, "second")
		e.Clk.Advance(api.ReportRetention)
		deleted, held := make(chan error, 1), false
		var steps [][]string
		repo := sweptRepo{Repository: e.Repo, steps: &steps, locked: func() {
			held = true
			go func() {
				deleted <- e.Repo.Tx(ctx, func(tx store.Repository) error { return tx.TombstoneUser(ctx, ada, e.Clk.Now().Unix()) })
			}()
			select {
			case err := <-deleted:
				t.Error("the deletion did not wait for the sweep")
				deleted <- err
			case <-time.After(300 * time.Millisecond):
			}
		}}
		if err := api.SweepReports(ctx, repo, e.Clk.Now()); err != nil {
			t.Fatalf("SweepReports: %v", err)
		}
		if !held {
			t.Fatal("the sweep never held the author's row")
		}
		if err := <-deleted; err != nil {
			t.Fatalf("TombstoneUser: %v", err)
		}
		all, err := e.Repo.ListAudit(ctx, 0, 100)
		if err != nil {
			t.Fatal(err)
		}
		shown, err := e.Repo.ListAuditFor(ctx, ada, 0, 100)
		if err != nil || len(shown) != len(all) {
			t.Fatalf("%d of %d audit rows are shown to the deleted account (%v); want all, none is about it", len(shown), len(all), err)
		}
	})
}

// brokenReports fails every report query as a store does whose request has gone.
type brokenReports struct{ store.Repository }

func gone(ctx context.Context) context.Context {
	ctx, cancel := context.WithCancel(ctx)
	cancel()
	return ctx
}

func (b brokenReports) PutReport(ctx context.Context, r store.ReportRow) (id.ID, error) {
	return b.Repository.PutReport(gone(ctx), r)
}

func (b brokenReports) ListReportSizes(ctx context.Context, p store.ReportPage) ([]int64, error) {
	return b.Repository.ListReportSizes(gone(ctx), p)
}

func (b brokenReports) GetReport(ctx context.Context, report, reader id.ID) (store.ReportRow, error) {
	return b.Repository.GetReport(gone(ctx), report, reader)
}

func (b brokenReports) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return b.Repository.Tx(gone(ctx), fn)
}

// Neither the log nor an error's answer names a person, a message, a report or a word of it.
func TestReportRoutesLogNoIDs(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		var out bytes.Buffer
		log := slog.New(slog.NewTextHandler(&out, &slog.HandlerOptions{Level: slog.LevelDebug}))
		e := newQueueEnv(t, repo, log)
		report := e.fileAbout(t, e.ada)
		e.queue(t, e.ben, "")
		e.move(t, e.ben, report, 1, "a private note")

		broken := &queueEnv{reportEnv: &reportEnv{env: newEnvOn(t, brokenReports{repo}), Keys: e.Keys}}
		broken.sess = e.sess
		api.NewReports(broken.Repo, e.Keys, e.Clk, log).Register(broken.Mux)
		kf := bytes.Repeat([]byte{byte(e.seq)}, 32)
		envelope := frankedEnvelope(t, "a reported message", kf)
		var answers []byte
		for _, r := range []struct {
			method, path, tok string
			body              any
		}{
			{http.MethodPost, "/v1/reports", e.cas, []any{e.group, e.seq, envelope, make([]byte, 32)}},
			{http.MethodGet, "/v1/reports", e.ben, nil},
			{http.MethodGet, "/v1/reports?before=" + report.String(), e.ben, nil},
			{http.MethodPatch, "/v1/reports/" + report.String(), e.ben, []any{uint64(0), "a private note", uint64(0)}},
		} {
			if r.method == http.MethodPost {
				// cas holds a leaf, so the report is filed whatever it verifies as.
				if err := repo.ReplaceMembers(t.Context(), e.group, 0, []store.MemberRow{{GroupID: e.group, UserID: userOf(t, e.env, e.cas),
					DeviceID: e.sess[e.cas].DeviceID, SignatureKey: make([]byte, 32)}}); err != nil {
					t.Fatal(err)
				}
			}
			status, body := broken.Do(r.method, r.path, r.tok, r.body)
			if status != http.StatusInternalServerError {
				t.Fatalf("%s %s over a broken store = %d %x, want 500", r.method, r.path[:11], status, body)
			}
			answers = append(answers, body...)
		}
		if n := strings.Count(out.String(), "level=ERROR"); n != 4 {
			t.Fatalf("%d errors are logged, want 4:\n%s", n, out.String())
		}
		for what, secret := range map[string]string{"the report": report.String(), "the group": e.group.String(), "the reporter": userOf(t, e.env, e.cas).String(),
			"the author": userOf(t, e.env, e.ada).String(), "the admin": userOf(t, e.env, e.ben).String(), "a name": "ada", "the note": "private", "the message": "reported message"} {
			if strings.Contains(out.String(), secret) || bytes.Contains(answers, []byte(secret)) {
				t.Errorf("%s is in the log or an answer:\n%s", what, out.String())
			}
		}
	})
}
