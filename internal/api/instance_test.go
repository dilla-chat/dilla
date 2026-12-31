package api_test

import (
	"net/http"
	"net/http/httptest"
	"reflect"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/server"
)

// registerInstance already guards `d.Config != nil` when it decides whether
// GET /v1/instance is enrolled-only, so a Deps without a Config is a shape the
// package's own routing table admits — and three tests in this package build
// exactly that. Both handlers then read d.Config.Auth, d.Config.Instance and
// d.Config.Limits unconditionally, which is a nil dereference: in production
// server.Recover turns it into a 500, but internal/api mounts no Recover, so
// the panic takes the whole test binary down instead of failing one test.
//
// The precedent is TestDeleteMeWithoutAConfigRefusesRatherThanSkippingTheStepUp
// in accounts_delete_test.go: a missing config fails CLOSED with a 500.
func TestTheInstanceRoutesWithoutAConfigFailClosed(t *testing.T) {
	_, deps := newTestAPI(t)
	unwired := deps
	unwired.Config = nil
	m := server.NewMux()
	api.Register(m, unwired)

	for _, path := range []string{"/v1/instance", "/v1/instance/limits"} {
		rec := httptest.NewRecorder()
		m.ServeHTTP(rec, httptest.NewRequestWithContext(t.Context(), http.MethodGet, path, nil))
		if rec.Code != http.StatusInternalServerError {
			t.Fatalf("GET %s = %d with no config, want 500: a missing config must fail closed", path, rec.Code)
		}
	}
}

// TestAdvertisedClassesAreTheClassTable (soundboard Task 7, pre-flight F23): the advertised
// upload_classes is ds.UploadClasses, and it agrees with ds.ClassAllowed for every kind and class.
func TestAdvertisedClassesAreTheClassTable(t *testing.T) {
	table := ds.UploadClasses()
	want := []any{
		[]any{uint64(0), []any{uint64(0), uint64(1), uint64(2)}},
		[]any{uint64(1), []any{uint64(3), uint64(4), uint64(6)}},
		[]any{uint64(2), []any{uint64(0), uint64(1), uint64(2)}},
		[]any{uint64(4), []any{uint64(5)}},
	}
	if got := decodeAdvertised(t, ds.AdvertisedUploadClasses()); !reflect.DeepEqual(got, want) {
		t.Fatalf("advertised %v, want %v", got, want)
	}
	if len(table) != len(want) {
		t.Fatalf("UploadClasses has %d rows, want %d", len(table), len(want))
	}
	for kind := 0; kind < 8; kind++ {
		for class := 0; class < 8; class++ {
			listed := false
			for _, row := range table {
				if int(row.Kind) == kind && slices.Contains(row.Classes, uint8(class)) {
					listed = true
				}
			}
			if ds.ClassAllowed(uint8(kind), uint8(class)) != listed {
				t.Fatalf("kind %d class %d: ClassAllowed %v, the advertisement %v", kind, class, !listed, listed)
			}
		}
	}
	// UploadClasses is a copy: changing it changes nothing.
	table[0].Classes[0] = 9
	if !ds.ClassAllowed(0, 0) || ds.ClassAllowed(0, 9) {
		t.Fatal("UploadClasses shares its rows with the class table")
	}
}

// decodeAdvertised round-trips v through CBOR, as a client reads it.
func decodeAdvertised(t *testing.T, v any) any {
	t.Helper()
	b, err := cborx.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	var out any
	if err := cborx.Unmarshal(b, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

// TestInstanceAdvertisesUploadClassesAndHelloStaysAtNine: GET /v1/instance's twelfth element is the
// class table, and hello does not carry it. hello stays at nine elements because the shipped wire-7
// desktop (alpha.37) decodes it strictly and must still reach its version check (soundboard C1).
func TestInstanceAdvertisesUploadClassesAndHelloStaysAtNine(t *testing.T) {
	_, deps := newTestAPI(t)
	deps.ExternalSenderPub = make([]byte, 32)
	m := server.NewMux()
	api.Register(m, deps)
	rec := httptest.NewRecorder()
	m.ServeHTTP(rec, httptest.NewRequestWithContext(t.Context(), http.MethodGet, "/v1/instance", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("GET /v1/instance = %d: %s", rec.Code, rec.Body.String())
	}
	var doc []any
	if err := cborx.Unmarshal(rec.Body.Bytes(), &doc); err != nil {
		t.Fatal(err)
	}
	want := decodeAdvertised(t, ds.AdvertisedUploadClasses())
	if len(doc) < 12 || !reflect.DeepEqual(doc[11], want) {
		t.Fatalf("the instance document has %d elements and at 11 not upload_classes %v: %v", len(doc), want, doc)
	}
	hello, err := gateway.HelloPayload([]uint64{10}, []uint64{1}, []uint64{1}, 30000, 131584, id.ID{1}, 1, 300, 300)
	if err != nil {
		t.Fatal(err)
	}
	var elems []any
	if err := cborx.Unmarshal(hello, &elems); err != nil {
		t.Fatal(err)
	}
	if len(elems) != 9 {
		t.Fatalf("hello has %d elements, want 9 (upload_classes live only in GET /v1/instance)", len(elems))
	}
}

// The thirteenth element is the bit field of what this instance does beyond its wire version: bit 1, reports are
// withheld from their author and paged; bit 2, a moderator can remove files of a message (protocol/09 § Instance).
func TestInstanceDocumentFeatures(t *testing.T) {
	_, deps := newTestAPI(t)
	deps.ExternalSenderPub = make([]byte, 32)
	m := server.NewMux()
	api.Register(m, deps)
	rec := httptest.NewRecorder()
	m.ServeHTTP(rec, httptest.NewRequestWithContext(t.Context(), http.MethodGet, "/v1/instance", nil))
	var doc []any
	if err := cborx.Unmarshal(rec.Body.Bytes(), &doc); err != nil {
		t.Fatalf("GET /v1/instance = %d: %v", rec.Code, err)
	}
	if len(doc) != 13 || doc[12] != uint64(3) {
		t.Fatalf("the instance document (%d elements) ends with %v, want features 3 as the thirteenth", len(doc), doc[len(doc)-1])
	}
}
