package api_test

import (
	"bytes"
	"context"
	"crypto/rand"
	"errors"
	"log/slog"
	"math"
	"net/http"
	"net/http/httptest"
	"slices"
	"strconv"
	"sync"
	"testing"

	"github.com/fxamacker/cbor/v2"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/bot/capability"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// A message whose ciphertext retention has pruned, about a minute after the last device acknowledged it, is still one
// a moderator can remove, a member can report and its author can delete: the three routes answer from the fingerprint
// row, which the prune leaves (protocol/02 § Retention). Every test runs on SQLite and, when DILLA_TEST_PG names a
// server, on Postgres.

// detailNoSuchMessage is the report route's one 404.
const detailNoSuchMessage = "no such message"

// prunedFixture is a removal fixture with the delivery service and the report route on the same mux, and a text
// channel whose group has two members: the author, and a moderator whose role outranks them.
type prunedFixture struct {
	*removalFixture
	ds             *ds.DS
	gw             *gateway.Gateway
	keys           *rotatingKeys
	reports        *api.Reports
	author, mod    removalActor
	channel, group id.ID
}

func newPrunedFixture(t *testing.T, repo store.Repository) *prunedFixture {
	t.Helper()
	return newPrunedFixtureWired(t, repo, nil)
}

// newPrunedFixtureWired is newPrunedFixture with one more hook into the routes' dependencies.
func newPrunedFixtureWired(t *testing.T, repo store.Repository, wire func(*api.Deps)) *prunedFixture {
	t.Helper()
	f := &prunedFixture{removalFixture: newRemovalFixtureWired(t, repo, wire), keys: newRotatingKeys()}
	f.gw = gateway.New(gateway.Options{
		Clock: f.deps.Clock, Store: apiListenStore{apiGatewayStore{repo}}, Generation: 1, Auth: f.deps.Sessions,
		WireVersions: []uint64{10}, E2EEVersions: []uint64{1}, MediaVersions: []uint64{1},
		ScopeResolver: apiGatewayScopeResolver{repo: repo}, CommunityCompatibility: capability.New(repo),
	})
	t.Cleanup(func() { _ = f.gw.Shutdown(context.Background()) })
	delivery, err := ds.New(ds.Options{Store: repo, Gateway: f.gw, Clock: f.deps.Clock, Policy: ds.DefaultPolicy(),
		Log: slog.New(slog.DiscardHandler)})
	if err != nil {
		t.Fatalf("ds.New: %v", err)
	}
	t.Cleanup(func() { _ = delivery.Shutdown(context.Background()) })
	f.ds = delivery
	mux := muxOf(t, f.h)
	f.reports = api.NewReports(repo, f.keys, f.deps.Clock, slog.New(slog.DiscardHandler))
	f.reports.Register(mux.Wrapped(api.SessionRoute(f.deps.Sessions, f.deps.Limiter)))
	(&api.Messages{DS: delivery, MaxCiphertextBytes: 131072, MaxBody: 1 << 16}).Register(mux, f.deps.Sessions)

	f.author = f.account(t)
	f.join(t, f.author)
	f.mod = f.member(t, f.role(t, "mods", 5, api.PermManageMessages))
	// Message 1 is the removal fixture's: stored without a commitment, so it has no fingerprint row.
	f.channel, f.group = f.textChannel(t, "general")
	leaf := func(i uint32, a removalActor) store.MemberRow {
		return store.MemberRow{GroupID: f.group, LeafIndex: i, UserID: a.user.ID, DeviceID: a.dev.ID, SignatureKey: a.dev.DSKPub}
	}
	if err := repo.ReplaceMembers(t.Context(), f.group, 0, []store.MemberRow{leaf(0, f.author), leaf(1, f.mod)}); err != nil {
		t.Fatalf("ReplaceMembers: %v", err)
	}
	if _, err := delivery.SeedGateway(t.Context()); err != nil {
		t.Fatalf("SeedGateway: %v", err)
	}
	return f
}

// sent stores message seq as an upload does, the message row and its fingerprint row over one franking tuple, and
// returns what a report of it reveals.
func (f *prunedFixture) sent(t *testing.T, seq uint64, device, user id.ID) (envelope, kf []byte) {
	t.Helper()
	kf = make([]byte, 32)
	_, _ = rand.Read(kf)
	envelope = frankedEnvelope(t, "a message", kf)
	putFranked(t, &reportEnv{env: &env{Repo: f.deps.Repo, Clk: f.deps.Clock.(*clock.Fake)}, Keys: f.keys}, f.group, seq, 3, device, envelope, kf)
	row, err := f.deps.Repo.GetAppMessage(t.Context(), f.group, seq)
	if err != nil {
		t.Fatalf("GetAppMessage: %v", err)
	}
	if err := f.deps.Repo.PutFingerprint(t.Context(), store.FingerprintRow{
		GroupID: f.group, Seq: seq, ChannelID: f.channel, Epoch: row.Epoch, UploaderDevice: device,
		CommitmentC: row.CommitmentC, FrankingTag: row.FrankingTag, RecvTS: row.Created,
		FrankingKeyID: row.FrankingKeyID, UploaderUser: user,
	}); err != nil {
		t.Fatalf("PutFingerprint: %v", err)
	}
	return envelope, kf
}

// prune has both member devices acknowledge through seq and runs one retention sweep, which must take every message
// up to it.
func (f *prunedFixture) prune(t *testing.T, through uint64) {
	t.Helper()
	for _, a := range []removalActor{f.author, f.mod} {
		if err := f.deps.Repo.PutCursor(t.Context(), a.dev.ID, f.group, through, 0, f.deps.Clock.Now().Unix()); err != nil {
			t.Fatalf("PutCursor: %v", err)
		}
	}
	if _, err := f.ds.Sweep(t.Context()); err != nil {
		t.Fatalf("Sweep: %v", err)
	}
	if rows, err := f.deps.Repo.ListAppMessages(t.Context(), f.group, 0, 100); err != nil || slices.ContainsFunc(rows,
		func(r store.AppMessageRow) bool { return r.Seq <= through }) {
		t.Fatalf("after the sweep %d messages are left, %v; want none through %d", len(rows), err, through)
	}
}

// sentAndPruned is the author's message at seq 2, delivered to both devices and pruned.
func (f *prunedFixture) sentAndPruned(t *testing.T) (seq uint64, envelope, kf []byte) {
	t.Helper()
	envelope, kf = f.sent(t, 2, f.author.dev.ID, f.author.user.ID)
	f.prune(t, 2)
	return 2, envelope, kf
}

func (f *prunedFixture) report(t *testing.T, a removalActor, seq uint64, envelope, kf []byte) *httptest.ResponseRecorder {
	t.Helper()
	return doCBORAuth(f.h, http.MethodPost, "/v1/reports", mustCBOR(t, []any{f.group, seq, envelope, kf}), a.token)
}

func (f *prunedFixture) delete(t *testing.T, a removalActor, seq uint64) *httptest.ResponseRecorder {
	t.Helper()
	return doCBORAuth(f.h, http.MethodDelete, "/v1/groups/"+f.group.String()+"/messages/"+strconv.FormatUint(seq, 10), nil, a.token)
}

// answers fails unless rec is a refusal with status, code and detail.
func answers(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, code, detail string) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s = %d %x, want %d", what, rec.Code, rec.Body.Bytes(), status)
	}
	if gotCode, gotDetail := refusal(t, rec.Body.Bytes()); gotCode != code || gotDetail != detail {
		t.Fatalf("%s = %s %q, want %s %q", what, gotCode, gotDetail, code, detail)
	}
}

// removals is how many removals of the group the instance holds.
func (f *prunedFixture) removals(t *testing.T) int {
	t.Helper()
	page, err := f.deps.Repo.ListModerationRemovals(t.Context(), f.group, 0, 100)
	if err != nil {
		t.Fatalf("ListModerationRemovals: %v", err)
	}
	return len(page.Rows)
}

func TestAReportOfAPrunedMessageIsVerified(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		seq, envelope, kf := f.sentAndPruned(t)
		rec := f.report(t, f.mod, seq, envelope, kf)
		if rec.Code != http.StatusCreated {
			t.Fatalf("a report of a pruned message = %d %x, want 201", rec.Code, rec.Body.Bytes())
		}
		var out []cbor.RawMessage
		mustUnmarshal(t, rec.Body.Bytes(), &out)
		var reportID id.ID
		mustUnmarshal(t, out[0], &reportID)
		row, err := repo.GetReport(t.Context(), reportID, id.Zero)
		if err != nil || row.VerificationResult != api.ReportVerified {
			t.Fatalf("the stored report's verdict is %q, %v; want %q", row.VerificationResult, err, api.ReportVerified)
		}
	})
}

// The commitment binds a report of a pruned message to what was sent, as it does before the prune: a wrong k_f, or
// another message's envelope, is filed as a mismatch.
func TestAReportOfAPrunedMessageIsHeldToItsCommitment(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		envelope, kf := f.sent(t, 2, f.author.dev.ID, f.author.user.ID)
		other, otherKF := f.sent(t, 3, f.author.dev.ID, f.author.user.ID)
		f.prune(t, 3)
		for _, c := range []struct {
			what         string
			envelope, kf []byte
		}{{"a wrong k_f", envelope, make([]byte, 32)}, {"another message's k_f", envelope, otherKF}, {"another message's envelope", other, otherKF}} {
			rec := f.report(t, f.mod, 2, c.envelope, c.kf)
			if got := verdictOf(t, rec); got != api.ReportCommitmentMismatch {
				t.Fatalf("a report of a pruned message with %s = %q, want %q", c.what, got, api.ReportCommitmentMismatch)
			}
		}
		if got := verdictOf(t, f.report(t, f.mod, 2, envelope, kf)); got != api.ReportVerified {
			t.Fatalf("the true report = %q, want %q", got, api.ReportVerified)
		}
	})
}

// verdictOf is the verification result a filed report answered.
func verdictOf(t *testing.T, rec *httptest.ResponseRecorder) string {
	t.Helper()
	var out []cbor.RawMessage
	var verdict string
	if rec.Code != http.StatusCreated || cborx.Unmarshal(rec.Body.Bytes(), &out) != nil || len(out) != 2 || cborx.Unmarshal(out[1], &verdict) != nil {
		t.Fatalf("a report = %d %x, want 201 [report_id, verification_result]", rec.Code, rec.Body.Bytes())
	}
	return verdict
}

// Someone who can neither view the channel nor holds a leaf in its group learns nothing by reporting: every report
// that does not verify is one 404, whether the message was pruned, is still there, was removed or never was, and none
// is filed. A report that verifies is proof that they received the message, so it is filed: someone who was kicked
// can still report what they got.
func TestAReportByAnOutsiderSaysNothingUnlessItVerifies(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		const noFingerprint, pruned, kept, removed, never = uint64(1), uint64(2), uint64(3), uint64(4), uint64(99)
		prunedEnvelope, prunedKF := f.sent(t, pruned, f.author.dev.ID, f.author.user.ID)
		f.prune(t, pruned)
		keptEnvelope, keptKF := f.sent(t, kept, f.author.dev.ID, f.author.user.ID)
		f.sent(t, removed, f.author.dev.ID, f.author.user.ID)
		if rec := f.remove(t, f.mod, f.group, removed); rec.Code != http.StatusOK {
			t.Fatalf("the removal = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
		filed := func() int {
			t.Helper()
			rows, err := repo.ListReports(t.Context(), store.ReportPage{BeforeCreated: math.MaxInt64, Limit: 100})
			if err != nil {
				t.Fatalf("ListReports: %v", err)
			}
			return len(rows)
		}
		outsider := f.account(t) // not a member of the community
		hidden := f.member(t, f.role(t, "hidden", 1, 0))
		overwrite(t, repo, f.channel, overwriteOfAMember, hidden.user.ID, 0, api.PermViewChannel)
		for _, caller := range []struct {
			what string
			a    removalActor
		}{{"an account outside the server", outsider}, {"a member the channel is hidden from", hidden}} {
			want := doCBORAuth(f.h, http.MethodPost, "/v1/reports", mustCBOR(t, []any{id.New(), kept, keptEnvelope, keptKF}), caller.a.token)
			answers(t, "a report in an unknown group by "+caller.what, want, http.StatusNotFound, codeNotFound, detailNoSuchMessage)
			for _, seq := range []uint64{noFingerprint, pruned, kept, removed, never, 1 << 63} {
				for _, junk := range []struct{ envelope, kf []byte }{
					{[]byte{0x00}, make([]byte, 32)},                            // not an envelope
					{frankedEnvelope(t, "a guess", keptKF), keptKF},             // an envelope that was not sent
					{frankedEnvelope(t, "a guess", make([]byte, 32)), prunedKF}, // nor under this k_f
				} {
					got := f.report(t, caller.a, seq, junk.envelope, junk.kf)
					if got.Code != want.Code || !bytes.Equal(got.Body.Bytes(), want.Body.Bytes()) {
						t.Fatalf("a junk report of message %d by %s = %d %x, want the unknown group's %d %x",
							seq, caller.what, got.Code, got.Body.Bytes(), want.Code, want.Body.Bytes())
					}
				}
			}
			if n := filed(); n != 0 {
				t.Fatalf("the refused reports of %s left %d rows in the queue", caller.what, n)
			}
		}
		// A member who was kicked: out of the community and out of the group.
		if err := repo.DeleteMember(t.Context(), f.cid, f.author.user.ID); err != nil {
			t.Fatalf("DeleteMember: %v", err)
		}
		if err := repo.ReplaceMembers(t.Context(), f.group, 1, []store.MemberRow{{GroupID: f.group, LeafIndex: 1,
			UserID: f.mod.user.ID, DeviceID: f.mod.dev.ID, SignatureKey: f.mod.dev.DSKPub}}); err != nil {
			t.Fatalf("ReplaceMembers: %v", err)
		}
		answers(t, "a kicked member's report that does not verify", f.report(t, f.author, pruned, keptEnvelope, keptKF),
			http.StatusNotFound, codeNotFound, detailNoSuchMessage)
		if got := verdictOf(t, f.report(t, f.author, pruned, prunedEnvelope, prunedKF)); got != api.ReportVerified {
			t.Fatalf("a kicked member's report of a pruned message they received = %q, want %q", got, api.ReportVerified)
		}
		if got := verdictOf(t, f.report(t, f.author, kept, keptEnvelope, keptKF)); got != api.ReportVerified {
			t.Fatalf("a kicked member's report of a message they received = %q, want %q", got, api.ReportVerified)
		}
		// Inside, either half is enough and a report that does not verify is filed, as before: a member who can view
		// the channel and holds no leaf, and a leaf of the group whose view is gone.
		viewer := f.member(t, f.role(t, "viewer", 1, 0))
		overwrite(t, repo, f.channel, overwriteOfAMember, f.mod.user.ID, 0, api.PermViewChannel)
		before := filed()
		for _, a := range []removalActor{viewer, f.mod} {
			for _, seq := range []uint64{pruned, kept} {
				if got := verdictOf(t, f.report(t, a, seq, []byte{0x00}, make([]byte, 32))); got != api.ReportEnvelopeMalformed {
					t.Fatalf("a junk report from inside = %q, want %q", got, api.ReportEnvelopeMalformed)
				}
			}
			answers(t, "a report from inside of a message that never was", f.report(t, a, never, keptEnvelope, keptKF),
				http.StatusNotFound, codeNotFound, detailNoSuchMessage)
		}
		if n := filed() - before; n != 4 {
			t.Fatalf("the reports from inside filed %d rows, want 4", n)
		}
	})
}

// Every verdict but verified is the outsider's 404, also when the envelope they hold is the message's own and the
// instance cannot check it: it has no commitment, a tag that does not match, or no longer the franking key.
func TestAnOutsidersReportNeedsAVerdictOfVerified(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		outsider := f.account(t)
		kf := make([]byte, 32)
		envelope := frankedEnvelope(t, "a message", kf)
		c, err := api.Commitment(envelope, kf)
		if err != nil {
			t.Fatalf("Commitment: %v", err)
		}
		for i, m := range []struct {
			verdict    string
			commitment []byte
			key        id.ID
		}{
			{api.ReportNoCommitmentStored, nil, f.keys.CurrentID()},
			{api.ReportTagMismatch, c, f.keys.CurrentID()},
			{api.ReportFrankingKeyUnavailable, c, id.New()},
			{api.ReportFrankingKeyUnknown, c, id.ID{}},
		} {
			seq := uint64(i + 10)
			if err := repo.PutAppMessage(t.Context(), store.AppMessageRow{GroupID: f.group, Seq: seq, UploaderDevice: f.author.dev.ID,
				Blob: []byte{1}, CommitmentC: m.commitment, FrankingTag: make([]byte, 32), Created: f.deps.Clock.Now().Unix(), FrankingKeyID: m.key}); err != nil {
				t.Fatalf("PutAppMessage: %v", err)
			}
			answers(t, "an outsider's report that is "+m.verdict, f.report(t, outsider, seq, envelope, kf),
				http.StatusNotFound, codeNotFound, detailNoSuchMessage)
			if rows, err := repo.ListReports(t.Context(), store.ReportPage{BeforeCreated: math.MaxInt64, Limit: 100}); err != nil || len(rows) != i {
				t.Fatalf("after the outsider's report %d reports are filed, %v; want %d", len(rows), err, i)
			}
			if got := verdictOf(t, f.report(t, f.mod, seq, envelope, kf)); got != m.verdict {
				t.Fatalf("a member's report = %q, want %q", got, m.verdict)
			}
		}
	})
}

// tracedStore records the reads and the write of a report, by name, while trace is set.
type tracedStore struct {
	store.Repository
	trace *[]string
}

func (s *tracedStore) saw(call string) {
	if s.trace != nil {
		*s.trace = append(*s.trace, call)
	}
}

func (s *tracedStore) GetGroup(ctx context.Context, group id.ID) (store.GroupRow, error) {
	s.saw("group")
	return s.Repository.GetGroup(ctx, group)
}

func (s *tracedStore) ListMembers(ctx context.Context, group id.ID) ([]store.MemberRow, error) {
	s.saw("leaves")
	return s.Repository.ListMembers(ctx, group)
}

func (s *tracedStore) GetChannel(ctx context.Context, channel id.ID) (store.ChannelRow, error) {
	s.saw("channel")
	return s.Repository.GetChannel(ctx, channel)
}

func (s *tracedStore) GetAppMessage(ctx context.Context, group id.ID, seq uint64) (store.AppMessageRow, error) {
	s.saw("message")
	return s.Repository.GetAppMessage(ctx, group, seq)
}

func (s *tracedStore) ListFingerprints(ctx context.Context, group id.ID, from uint64, since int64, limit int32) ([]store.FingerprintRow, error) {
	s.saw("fingerprint")
	return s.Repository.ListFingerprints(ctx, group, from, since, limit)
}

func (s *tracedStore) GetModerationRemovalOfMessage(ctx context.Context, group id.ID, seq uint64) (store.ModerationRemovalRow, error) {
	s.saw("removal")
	return s.Repository.GetModerationRemovalOfMessage(ctx, group, seq)
}

func (s *tracedStore) PutReport(ctx context.Context, row store.ReportRow) (id.ID, error) {
	s.saw("file")
	return s.Repository.PutReport(ctx, row)
}

// The caller chooses the envelope's size, so the work on it must not depend on whether the message exists: an
// outsider could time the difference. The one decode and hash comes first, for everyone, and once. After it an
// outsider's report costs the same reads up to the message row, and then only what a pruned or unknown one adds.
func TestAReportDoesTheSameWorkWhetherOrNotTheMessageExists(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		traced := &tracedStore{Repository: repo}
		f := newPrunedFixture(t, traced)
		const pruned, kept, removed, never = uint64(2), uint64(3), uint64(4), uint64(99)
		f.sent(t, pruned, f.author.dev.ID, f.author.user.ID)
		f.prune(t, pruned)
		f.sent(t, kept, f.author.dev.ID, f.author.user.ID)
		f.sent(t, removed, f.author.dev.ID, f.author.user.ID)
		if rec := f.remove(t, f.mod, f.group, removed); rec.Code != http.StatusOK {
			t.Fatalf("the removal = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
		f.reports.SetCommitmentHookForTest(func() { traced.saw("commitment") })
		f.keys.lookup = func() { traced.saw("key") }
		outsider := []string{"commitment", "group", "leaves", "channel", "group", "message"}
		member := []string{"commitment", "group", "leaves", "group", "message"}
		messages := []struct {
			what  string
			seq   uint64
			after []string // the reads after the message row's
			known bool
		}{
			{"a message that never was", never, []string{"fingerprint"}, false},
			{"a pruned message", pruned, []string{"fingerprint", "removal"}, true},
			{"a kept message", kept, nil, true},
			{"a removed message", removed, nil, true},
		}
		for _, caller := range []struct {
			what  string
			a     removalActor
			steps []string
			files bool
		}{{"an outsider", f.account(t), outsider, false}, {"a member", f.mod, member, true}} {
			for _, junk := range []struct {
				what     string
				envelope []byte
			}{{"no envelope", []byte{0x00}}, {"a guess", frankedEnvelope(t, "a guess", make([]byte, 32))}} {
				for _, m := range messages {
					var trace []string
					traced.trace = &trace
					rec := f.report(t, caller.a, m.seq, junk.envelope, make([]byte, 32))
					traced.trace = nil
					want := slices.Concat(caller.steps, m.after)
					status := http.StatusNotFound
					if caller.files && m.known {
						want, status = append(want, "file"), http.StatusCreated
					}
					if rec.Code != status || !slices.Equal(trace, want) {
						t.Errorf("%s reports %s with %s: %d after %v, want %d after %v", caller.what, m.what, junk.what, rec.Code, trace, status, want)
					}
				}
			}
		}
	})
}

func TestAModeratorRemovesAPrunedMessage(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		seq, envelope, kf := f.sentAndPruned(t)
		body := f.proofOf(t, f.mod, f.group, seq)
		rec := doCBORAuth(f.h, http.MethodPost, removalPath(f.group), body, f.mod.token)
		if rec.Code != http.StatusOK {
			t.Fatalf("a removal of a pruned message = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
		page, err := repo.ListModerationRemovals(t.Context(), f.group, 0, 10)
		if err != nil || len(page.Rows) != 1 || page.Rows[0].TargetSequence != seq || page.Rows[0].Revision != 1 {
			t.Fatalf("the stored removals are %+v, %v; want the one of message %d", page, err, seq)
		}
		if events, notified := f.recorded(t); events != 1 || notified != 1 {
			t.Fatalf("the removal recorded %d events and %d notifications, want 1 and 1", events, notified)
		}
		// The feed a member's client reads lists it.
		feed := doCBORAuth(f.h, http.MethodGet, removalPath(f.group), nil, f.author.token)
		var out []cbor.RawMessage
		var rows [][]cbor.RawMessage
		var proof []byte
		if feed.Code != http.StatusOK || cborx.Unmarshal(feed.Body.Bytes(), &out) != nil || len(out) != 2 ||
			cborx.Unmarshal(out[0], &rows) != nil || len(rows) != 1 || cborx.Unmarshal(rows[0][1], &proof) != nil {
			t.Fatalf("the removals feed = %d %x, want one row", feed.Code, feed.Body.Bytes())
		}
		if !bytes.Equal(proof, page.Rows[0].Proof) {
			t.Fatal("the removals feed lists another proof than the accepted one")
		}
		// The same bytes again are an exact replay: the first receipt, and nothing recorded twice.
		again := doCBORAuth(f.h, http.MethodPost, removalPath(f.group), body, f.mod.token)
		if again.Code != http.StatusOK || !bytes.Equal(again.Body.Bytes(), rec.Body.Bytes()) {
			t.Fatalf("an exact replay = %d %x, want the receipt 200 %x", again.Code, again.Body.Bytes(), rec.Body.Bytes())
		}
		if events, notified := f.recorded(t); events != 1 || notified != 1 {
			t.Fatalf("after the replay there are %d events and %d notifications, want 1 and 1", events, notified)
		}
		// A removed message stays reportable, as a tombstone is.
		if rec := f.report(t, f.author, seq, envelope, kf); rec.Code != http.StatusCreated {
			t.Fatalf("a report of a removed and pruned message = %d %x, want 201", rec.Code, rec.Body.Bytes())
		}
	})
}

func TestASecondRemovalOfAPrunedMessageAnswersLikeARemovedOne(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		// A second moderator at the author's own rank or below: an already removed message answers them the same, before
		// any rank is compared.
		low := f.member(t, f.role(t, "low", 1, api.PermManageMessages))
		if err := repo.PutMemberRole(t.Context(), f.cid, f.author.user.ID, f.role(t, "regulars", 2, 0)); err != nil {
			t.Fatalf("PutMemberRole: %v", err)
		}
		pruned, _, _ := f.sentAndPruned(t)
		const kept = uint64(3)
		f.sent(t, kept, f.author.dev.ID, f.author.user.ID)
		for _, seq := range []uint64{kept, pruned} {
			if rec := f.remove(t, f.mod, f.group, seq); rec.Code != http.StatusOK {
				t.Fatalf("the first removal of message %d = %d %x, want 200", seq, rec.Code, rec.Body.Bytes())
			}
		}
		for _, again := range []struct {
			what string
			a    removalActor
		}{{"the same moderator", f.mod}, {"another moderator", f.owner}, {"a moderator below the author", low}} {
			want := f.remove(t, again.a, f.group, kept)
			answers(t, "a second removal of an unpruned message by "+again.what, want, http.StatusNotFound, codeNotFound, detailNoSuchObject)
			got := f.remove(t, again.a, f.group, pruned)
			if got.Code != want.Code || !bytes.Equal(got.Body.Bytes(), want.Body.Bytes()) {
				t.Fatalf("a second removal of a pruned message by %s = %d %x, want the unpruned message's %d %x",
					again.what, got.Code, got.Body.Bytes(), want.Code, want.Body.Bytes())
			}
		}
		if n := f.removals(t); n != 2 {
			t.Fatalf("the group holds %d removals, want the two first ones", n)
		}
		if events, notified := f.recorded(t); events != 2 || notified != 2 {
			t.Fatalf("the removals recorded %d events and %d notifications, want 2 and 2", events, notified)
		}
		// A message removed first and pruned afterwards answers the same.
		f.prune(t, kept)
		answers(t, "a second removal of a message removed before its prune", f.remove(t, f.mod, f.group, kept),
			http.StatusNotFound, codeNotFound, detailNoSuchObject)
	})
}

func TestARemovalOfAPrunedMessageStillChecksRank(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		// The author holds a role at the moderator's own position.
		peers := f.role(t, "peers", 5, 0)
		if err := repo.PutMemberRole(t.Context(), f.cid, f.author.user.ID, peers); err != nil {
			t.Fatalf("PutMemberRole: %v", err)
		}
		f.sent(t, 2, f.author.dev.ID, f.author.user.ID)
		before := f.remove(t, f.mod, f.group, 2)
		answers(t, "before the prune, a removal by a moderator who does not outrank the author", before, http.StatusForbidden, codeForbidden, detailRemovalRank)
		// The author of message 3 is the same, through a device the instance no longer holds.
		f.sent(t, 3, id.New(), f.author.user.ID)
		f.prune(t, 3)
		for _, seq := range []uint64{2, 3} {
			if got := f.remove(t, f.mod, f.group, seq); got.Code != before.Code || !bytes.Equal(got.Body.Bytes(), before.Body.Bytes()) {
				t.Fatalf("after the prune, the removal of message %d = %d %x, want %d %x", seq, got.Code, got.Body.Bytes(), before.Code, before.Body.Bytes())
			}
		}
		if n := f.removals(t); n != 0 {
			t.Fatalf("the refused removals left %d rows", n)
		}
		// An author who has left the server has no rank there: the moderator is above them.
		if err := repo.DeleteMember(t.Context(), f.cid, f.author.user.ID); err != nil {
			t.Fatalf("DeleteMember: %v", err)
		}
		if rec := f.remove(t, f.mod, f.group, 2); rec.Code != http.StatusOK {
			t.Fatalf("a removal once the author has left = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
	})
}

func TestARemovalOfAPrunedMessageInAHiddenChannelAnswersLikeNoChannel(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		seq, _, _ := f.sentAndPruned(t)
		overwrite(t, repo, f.channel, overwriteOfAMember, f.mod.user.ID, 0, api.PermViewChannel)
		unknown := id.New()
		want := f.remove(t, f.mod, unknown, seq)
		answers(t, "a removal in an unknown group", want, http.StatusNotFound, codeNotFound, detailNoSuchObject)
		got := f.remove(t, f.mod, f.group, seq)
		if got.Code != want.Code || !bytes.Equal(got.Body.Bytes(), want.Body.Bytes()) {
			t.Fatalf("a removal of a pruned message in a hidden channel = %d %x, want the unknown group's %d %x",
				got.Code, got.Body.Bytes(), want.Code, want.Body.Bytes())
		}
		if n := f.removals(t); n != 0 {
			t.Fatalf("the refused removal left %d rows", n)
		}
		// With the view back but manage_messages denied there, the refusal is the permission's, as before a prune.
		overwrite(t, repo, f.channel, overwriteOfAMember, f.mod.user.ID, 0, api.PermManageMessages)
		answers(t, "a removal where the channel denies manage_messages", f.remove(t, f.mod, f.group, seq),
			http.StatusForbidden, codeForbidden, detailNoManage)
	})
}

// A fingerprint row answers for its own group only: a sequence that was pruned in one channel is no message of another.
func TestAPrunedMessageOfAnotherChannelIsNotFound(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		seq, envelope, kf := f.sentAndPruned(t)
		_, other := f.textChannel(t, "other")
		answers(t, "a removal naming another channel's pruned message", f.remove(t, f.mod, other, seq),
			http.StatusNotFound, codeNotFound, detailNoSuchObject)
		answers(t, "a report naming another channel's pruned message",
			doCBORAuth(f.h, http.MethodPost, "/v1/reports", mustCBOR(t, []any{other, seq, envelope, kf}), f.mod.token),
			http.StatusNotFound, codeNotFound, detailNoSuchMessage)
	})
}

// Removals of one pruned message that arrive together: one is accepted and recorded, the others answer as a second
// removal does.
func TestRemovalsOfAPrunedMessageAtOnceAcceptOne(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		seq, _, _ := f.sentAndPruned(t)
		bodies := make([][]byte, 8)
		for i := range bodies {
			bodies[i] = f.proofOf(t, f.mod, f.group, seq)
		}
		recs := make([]*httptest.ResponseRecorder, len(bodies))
		var wg sync.WaitGroup
		for i := range bodies {
			wg.Go(func() { recs[i] = doCBORAuth(f.h, http.MethodPost, removalPath(f.group), bodies[i], f.mod.token) })
		}
		wg.Wait()
		accepted := 0
		for _, rec := range recs {
			if rec.Code == http.StatusOK {
				accepted++
				continue
			}
			answers(t, "a removal beside the accepted one", rec, http.StatusNotFound, codeNotFound, detailNoSuchObject)
		}
		if events, notified := f.recorded(t); accepted != 1 || f.removals(t) != 1 || events != 1 || notified != 1 {
			t.Fatalf("%d accepted, %d rows, %d events, %d notifications; want 1 of each", accepted, f.removals(t), events, notified)
		}
	})
}

// A store that fails while it reads the moderator's device says nothing about their session or the message.
func TestARemovalIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPrunedFixture(t, faultyStore{repo, fault})
		seq, _, _ := f.sentAndPruned(t)
		for _, c := range []struct {
			what  string
			fault storeFault
		}{
			{"the group", storeFault{read: "group", of: f.group}},
			{"the channel", storeFault{read: "channel", of: f.channel}},
			{"the device", storeFault{read: "device", of: f.mod.dev.ID}},
			{"the device again, under the lock", storeFault{read: "device", of: f.mod.dev.ID, skip: 1}},
			{"the moderator's roles", storeFault{read: "roles held", of: f.mod.user.ID}},
			{"the message row", storeFault{read: "message row"}},
			{"the fingerprint row", storeFault{read: "fingerprint row"}},
			{"the earlier removal", storeFault{read: "removal"}},
			{"the author's roles", storeFault{read: "roles held", of: f.author.user.ID}},
		} {
			t.Run(c.what, func(t *testing.T) {
				*fault = c.fault
				rec := f.remove(t, f.mod, f.group, seq)
				*fault = storeFault{}
				if rec.Code != http.StatusInternalServerError || f.removals(t) != 0 {
					t.Errorf("a removal while the store cannot read %s = %d %x, %d removals; want 500 and none", c.what, rec.Code, rec.Body.Bytes(), f.removals(t))
				}
			})
		}
		if rec := f.remove(t, f.mod, f.group, seq); rec.Code != http.StatusOK {
			t.Fatalf("the removal once the store is back = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
	})
}

// Nor is a report answered as an unknown message for one.
func TestAReportIsNotRefusedForAStoreFault(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		fault := &storeFault{}
		f := newPrunedFixture(t, faultyStore{repo, fault})
		seq, envelope, kf := f.sentAndPruned(t)
		outsider := f.account(t) // so the channel is read too
		for _, c := range []struct {
			what  string
			fault storeFault
		}{
			{"the group", storeFault{read: "group"}},
			{"the group again", storeFault{read: "group", skip: 1}},
			{"the channel", storeFault{read: "channel"}},
			{"the message row", storeFault{read: "message row"}},
			{"the fingerprint row", storeFault{read: "fingerprint row"}},
			{"the removal", storeFault{read: "removal"}},
		} {
			t.Run(c.what, func(t *testing.T) {
				*fault = c.fault
				rec := f.report(t, outsider, seq, envelope, kf)
				*fault = storeFault{}
				if rec.Code != http.StatusInternalServerError {
					t.Errorf("a report while the store cannot read %s = %d %x, want 500", c.what, rec.Code, rec.Body.Bytes())
				}
			})
		}
		if got := verdictOf(t, f.report(t, outsider, seq, envelope, kf)); got != api.ReportVerified {
			t.Fatalf("the report once the store is back = %q, want %q", got, api.ReportVerified)
		}
	})
}

func TestAPrunedMessageWithNoFingerprintIsNotFound(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		// Message 2 has a fingerprint row; message 1, below it, has none and must not be answered with its neighbour's.
		_, envelope, kf := f.sentAndPruned(t)
		for _, seq := range []uint64{1, 99} {
			answers(t, "a report", f.report(t, f.mod, seq, envelope, kf), http.StatusNotFound, codeNotFound, detailNoSuchMessage)
			answers(t, "a removal", f.remove(t, f.mod, f.group, seq), http.StatusNotFound, codeNotFound, detailNoSuchObject)
			answers(t, "a delete", f.delete(t, f.author, seq), http.StatusNotFound, codeNotFound, "message")
		}
		if n := f.removals(t); n != 0 {
			t.Fatalf("the refused removals left %d rows", n)
		}
	})
}

func TestAFingerprintWithNoUploaderUserFallsBackToTheDevice(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		f.sent(t, 2, f.author.dev.ID, id.ID{})
		f.sent(t, 3, f.mod.dev.ID, id.ID{}) // the moderator's own: not below themself
		f.sent(t, 4, id.New(), id.ID{})     // the device is gone as well
		f.prune(t, 4)
		if rec := f.remove(t, f.mod, f.group, 2); rec.Code != http.StatusOK {
			t.Fatalf("a removal whose author is known by the device = %d %x, want 200", rec.Code, rec.Body.Bytes())
		}
		answers(t, "a removal of one's own rank, known by the device", f.remove(t, f.mod, f.group, 3), http.StatusForbidden, codeForbidden, detailRemovalRank)
		// No author, no rank to check: never accepted, not even from the owner.
		for _, a := range []removalActor{f.mod, f.owner} {
			answers(t, "a removal whose author is unknown", f.remove(t, a, f.group, 4), http.StatusNotFound, codeNotFound, detailNoSuchObject)
		}
		if n := f.removals(t); n != 1 {
			t.Fatalf("the group holds %d removals, want the one accepted", n)
		}
		answers(t, "a delete by someone else, known by the device", f.delete(t, f.author, 3), http.StatusForbidden, "E_NOT_UPLOADER", "only the uploading user may delete this message")
		answers(t, "a delete whose author is unknown", f.delete(t, f.author, 4), http.StatusNotFound, codeNotFound, "message")
		if rec := f.delete(t, f.author, 2); rec.Code != http.StatusNoContent {
			t.Fatalf("the author's delete, known by the device = %d %x, want 204", rec.Code, rec.Body.Bytes())
		}
	})
}

func TestAnAuthorDeletesTheirOwnPrunedMessage(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		f := newPrunedFixture(t, repo)
		pruned, _, _ := f.sentAndPruned(t)
		const kept, sentinel = uint64(3), uint64(1 << 40)
		f.sent(t, kept, f.author.dev.ID, f.author.user.ID)
		read := listenGateway(t, f.gw, f.mod.token)
		// noticesOf runs act and answers the messages it sent a message.deleted (op 21) for: a notice for a message
		// that does not exist, sent after it, marks the end.
		noticesOf := func(act func()) []uint64 {
			t.Helper()
			act()
			f.ds.NotifyMessageDeleted(f.group, sentinel, 1)
			var seqs []uint64
			for {
				op, payload := read()
				if op != gateway.OpMessageDeleted {
					continue
				}
				var seq uint64
				mustUnmarshal(t, payload[0], &seq)
				if seq == sentinel {
					return seqs
				}
				seqs = append(seqs, seq)
			}
		}
		if got := noticesOf(func() {
			answers(t, "a delete by another member", f.delete(t, f.mod, pruned), http.StatusForbidden, "E_NOT_UPLOADER", "only the uploading user may delete this message")
			// The owner's device holds no leaf in the group.
			answers(t, "a delete by a device outside the group", f.delete(t, f.owner, pruned), http.StatusNotFound, codeNotFound, "group")
		}); len(got) != 0 {
			t.Fatalf("the refused deletes sent notices for %v", got)
		}
		// The first delete and a repeat of it: the pruned message answers what the unpruned one does, notice by notice.
		for _, attempt := range []string{"the first delete", "a repeat"} {
			for _, seq := range []uint64{kept, pruned} {
				got := noticesOf(func() {
					if rec := f.delete(t, f.author, seq); rec.Code != http.StatusNoContent {
						t.Fatalf("%s of message %d = %d %x, want 204", attempt, seq, rec.Code, rec.Body.Bytes())
					}
				})
				if !slices.Equal(got, []uint64{seq}) {
					t.Fatalf("%s of message %d sent notices for %v, want one, its own", attempt, seq, got)
				}
			}
		}
		if _, err := repo.GetAppMessage(t.Context(), f.group, pruned); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("the delete of a pruned message left a row: %v", err)
		}
	})
}
