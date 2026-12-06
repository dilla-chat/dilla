package api_test

// Part C wave 4 final review I1: a history bundle part counts toward its uploader's
// blobs.quota_bytes_per_user exactly as an attachment does, and the parts of a claim that lapsed
// without done go at the first sweep after the claim's expiry, not 30 days on.

import (
	"bytes"
	"crypto/sha256"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// quotaBlobs is the default [blobs] section with quota_bytes_per_user set to quota.
func quotaBlobs(quota int64) config.Blobs {
	c := config.Default().Blobs
	c.QuotaBytesPerUser = quota
	return c
}

// putHistoryUnsized PUTs part as a history blob with no Content-Length, so no pre-body check can
// see its size and only the reference transaction's exact check can refuse it.
func (x *historyEnv) putHistoryUnsized(ch, rid id.ID, tok string, part []byte) int {
	x.t.Helper()
	sum := sha256.Sum256(part)
	req := httptest.NewRequestWithContext(auth.WithSession(x.t.Context(), x.sess[tok]),
		http.MethodPut, historyBlobURL(ch, sum[:], rid), io.NopCloser(bytes.NewReader(part)))
	req.ContentLength = -1
	req.Header.Set("Content-Type", "application/octet-stream")
	rec := httptest.NewRecorder()
	x.Mux.ServeHTTP(rec, req)
	return rec.Code
}

// A history part over the uploader's quota is refused as an attachment is, 507 E_STORAGE_FULL,
// whether its Content-Length says so before the body is read or only the stored size does; it is
// left unreferenced and spends nothing of the claim's volume. Parts and attachments share the one
// quota both ways.
func TestAHistoryPartOverTheUserQuotaIsRefused(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := historyBlobEnvOn(t, repo, api.DefaultHistoryLimits(), quotaBlobs(1000))
			ctx := t.Context()
			f := x.claimedRequest()
			attachment := randomPart(t, 600)
			asum := sha256.Sum256(attachment)
			if status, body := x.DoRaw(http.MethodPut, blobURL(x.ch, asum[:]), f.samTok, "application/octet-stream", attachment); status != http.StatusCreated {
				t.Fatalf("attachment PUT = %d (%s)", status, x.ErrCode(body))
			}
			over := randomPart(t, 401)
			osum := sha256.Sum256(over)
			status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, over)
			if status != http.StatusInsufficientStorage {
				t.Fatalf("a part past the quota = %d, want 507 E_STORAGE_FULL", status)
			}
			if code := x.ErrCode(body); code != "E_STORAGE_FULL" {
				t.Fatalf("a part past the quota answers %s, want E_STORAGE_FULL", code)
			}
			if _, err := x.Repo.GetBlob(ctx, osum[:]); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a part refused before its body stored the bytes: %v", err)
			}
			if status := x.putHistoryUnsized(x.ch, f.rid, f.samTok, over); status != http.StatusInsufficientStorage {
				t.Fatalf("an unsized part past the quota = %d, want 507", status)
			}
			if n, err := x.Repo.CountBlobRefs(ctx, osum[:]); err != nil || n != 0 {
				t.Fatalf("the refused part has %d references (%v), want 0", n, err)
			}
			if u, err := x.Repo.HistoryShareUsage(ctx, x.ch, f.sam, 0); err != nil || u.Bytes != 0 {
				t.Fatalf("the refused parts spent %+v (%v), want nothing", u, err)
			}
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, randomPart(t, 400)); status != http.StatusCreated {
				t.Fatalf("a part up to the quota = %d (%s), want 201", status, x.ErrCode(body))
			}
			if used, err := x.Repo.UserBlobBytes(ctx, f.sam); err != nil || used != 1000 {
				t.Fatalf("sam's quota holds %d bytes (%v), want 1000", used, err)
			}
			one := []byte{1}
			osum1 := sha256.Sum256(one)
			if status, body := x.DoRaw(http.MethodPut, blobURL(x.ch, osum1[:]), f.samTok, "application/octet-stream", one); status != http.StatusInsufficientStorage {
				t.Fatalf("an attachment past a quota the part filled = %d (%s), want 507", status, x.ErrCode(body))
			}
		})
	}
}

// A claim that lapses without done leaves no parts behind: the first sweep after the claim's
// expiry drops them and the quota they held is free again, so a claimant cannot park junk for 30
// days by claiming and never sharing.
func TestALapsedClaimsPartsAreSwept(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := historyBlobEnvOn(t, repo, api.DefaultHistoryLimits(), quotaBlobs(1000))
			ctx := t.Context()
			f := x.claimedRequest()
			part := randomPart(t, 600)
			sum := sha256.Sum256(part)
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, part); status != http.StatusCreated {
				t.Fatalf("PUT = %d (%s)", status, x.ErrCode(body))
			}
			if used, err := x.Repo.UserBlobBytes(ctx, f.sam); err != nil || used != 600 {
				t.Fatalf("sam's quota holds %d bytes (%v), want 600", used, err)
			}
			// A sweep while the claim is live keeps the part.
			x.sweepHistory(time.Duration(x.limits.ClaimSeconds)*time.Second - time.Second)
			if _, err := x.Repo.GetBlobRef(ctx, sum[:], x.ch); err != nil {
				t.Fatalf("a live claim's part went: %v", err)
			}
			x.sweepHistory(time.Second)
			if _, err := x.Repo.GetBlobRef(ctx, sum[:], x.ch); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a lapsed claim's part after the sweep: %v, want gone", err)
			}
			if used, err := x.Repo.UserBlobBytes(ctx, f.sam); err != nil || used != 0 {
				t.Fatalf("sam's quota holds %d bytes (%v) after the sweep, want 0", used, err)
			}
			// The freed quota takes a new claim's part.
			if status, body := x.claim(f.rid, f.samTok); status != http.StatusOK {
				t.Fatalf("reclaim = %d (%x)", status, body)
			}
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, randomPart(t, 1000)); status != http.StatusCreated {
				t.Fatalf("a part into the freed quota = %d (%s), want 201", status, x.ErrCode(body))
			}
		})
	}
}

// A completed share's parts stay past the claim's expiry until their own 30 days. A part stored
// under a claim that lapsed and stored again under the claimant's next claim, before any sweep, is
// that claim's part: it stays with the share that claim completes, its 30 days counted from the
// second PUT. The parts count toward the sharer's quota meanwhile.
func TestACompletedSharesPartsStayUntilTheirRetention(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			x := historyBlobEnvOn(t, repo, api.DefaultHistoryLimits(), config.Default().Blobs)
			ctx := t.Context()
			claim := time.Duration(x.limits.ClaimSeconds) * time.Second
			f := x.claimedRequest()
			early := randomPart(t, 64)
			esum := sha256.Sum256(early)
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, early); status != http.StatusCreated {
				t.Fatalf("PUT = %d (%s)", status, x.ErrCode(body))
			}
			x.Clk.Advance(claim)
			if status, body := x.claim(f.rid, f.samTok); status != http.StatusOK {
				t.Fatalf("reclaim = %d (%x)", status, body)
			}
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, early); status != http.StatusOK {
				t.Fatalf("the re-PUT under the new claim = %d (%s), want 200", status, x.ErrCode(body))
			}
			late := randomPart(t, 64)
			lsum := sha256.Sum256(late)
			if status, body := x.putHistoryPart(x.ch, f.rid, f.samTok, late); status != http.StatusCreated {
				t.Fatalf("PUT = %d (%s)", status, x.ErrCode(body))
			}
			x.done(f.rid, f.samTok, 128)
			if used, err := x.Repo.UserBlobBytes(ctx, f.sam); err != nil || used != 128 {
				t.Fatalf("sam's quota holds %d bytes (%v), want the 128 of the parts", used, err)
			}
			kept := func(when string) {
				t.Helper()
				for _, sum := range [][32]byte{esum, lsum} {
					if _, err := x.Repo.GetBlobRef(ctx, sum[:], x.ch); err != nil {
						t.Fatalf("%s: a completed share's part went: %v", when, err)
					}
				}
			}
			x.sweepHistory(claim)
			kept("past the claim's expiry")
			x.sweepHistory(30*24*time.Hour - claim - time.Second)
			kept("a second before 30 days")
			x.sweepHistory(time.Second)
			for _, sum := range [][32]byte{esum, lsum} {
				if _, err := x.Repo.GetBlobRef(ctx, sum[:], x.ch); !errors.Is(err, store.ErrNotFound) {
					t.Fatalf("a part after its 30 days: %v, want gone", err)
				}
			}
		})
	}
}
