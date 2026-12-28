package client

import (
	"io"
	"net/http"
	"slices"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/cborx"
)

// v0.1.0-bot2.2 (F7): failed_commands is a seventh element, sent only when there are failures, so a report without any
// is the six elements older dillad reads.
func TestHealthBodyAddsFailedCommandsOnlyWhenThereAreSome(t *testing.T) {
	at := time.Unix(1_800_000_000, 0)
	decode := func(r HealthReport) []any {
		t.Helper()
		body, err := healthBody(r)
		if err != nil {
			t.Fatal(err)
		}
		var raw []any
		if err := cborx.Unmarshal(body, &raw); err != nil {
			t.Fatal(err)
		}
		return raw
	}
	if got := decode(HealthReport{ProbeOK: true, ProbeAt: at}); len(got) != 6 {
		t.Fatalf("a report without failures has %d elements, want 6", len(got))
	}
	got := decode(HealthReport{ProbeOK: true, ProbeAt: at, FailedCommands: 3})
	if len(got) != 7 || got[6] != uint64(3) {
		t.Fatalf("a report with 3 failures = %v, want seven elements ending in 3", got)
	}
	// Old text that could not be cleared is an eighth element, sent only when there is some.
	got = decode(HealthReport{ProbeOK: true, ProbeAt: at, StoredTextKept: true})
	if len(got) != 8 || got[6] != uint64(0) || got[7] != uint64(1) {
		t.Fatalf("a report with old text left = %v, want eight elements ending in 0, 1", got)
	}
}

// A dillad from before the eighth element refuses a report that has one. The report goes again without it, so a Bot with
// old text left is not taken for one that has stopped reporting.
func TestAHealthReportRefusedForItsEighthElementGoesAgainWithoutIt(t *testing.T) {
	for name, tc := range map[string]struct {
		report HealthReport
		refuse func(fields int) bool
		sent   []int
		fails  bool
	}{
		"an older dillad":            {HealthReport{StoredTextKept: true}, func(n int) bool { return n > 7 }, []int{8, 6}, false},
		"an older dillad, failures":  {HealthReport{StoredTextKept: true, FailedCommands: 2}, func(n int) bool { return n > 7 }, []int{8, 7}, false},
		"a current dillad":           {HealthReport{StoredTextKept: true}, func(int) bool { return false }, []int{8}, false},
		"refused for another reason": {HealthReport{FailedCommands: 2}, func(int) bool { return true }, []int{7}, true},
	} {
		t.Run(name, func(t *testing.T) {
			var sent []int
			c, err := New(Config{BaseURL: "https://example.invalid", InstanceID: testID(99), SocketRoutes: []string{}, HTTPClient: &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
				body, err := io.ReadAll(r.Body)
				if err != nil {
					return nil, err
				}
				var fields []any
				if err := cborx.Unmarshal(body, &fields); err != nil {
					return nil, err
				}
				sent = append(sent, len(fields))
				status := http.StatusNoContent
				if tc.refuse(len(fields)) {
					status = http.StatusBadRequest
				}
				return &http.Response{StatusCode: status, Header: http.Header{}, Body: http.NoBody, Request: r}, nil
			})}})
			if err != nil {
				t.Fatal(err)
			}
			c.discovered.Store(true)
			session, err := c.SessionForDevice("bot", testID(1))
			if err != nil {
				t.Fatal(err)
			}
			if err := session.ReportHealth(t.Context(), tc.report); (err != nil) != tc.fails {
				t.Fatalf("report: %v", err)
			}
			if !slices.Equal(sent, tc.sent) {
				t.Fatalf("elements sent = %v, want %v", sent, tc.sent)
			}
		})
	}
}
