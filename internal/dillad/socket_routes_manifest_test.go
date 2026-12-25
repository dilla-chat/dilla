package dillad_test

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	botclient "github.com/dilla-chat/dilla/internal/bot/client"
)

// socketRouteManifest reads the three lists of protocol/socket-routes.json as "METHOD /pattern" sets. A list or field the
// manifest does not have, or a route in two places, fails the test.
func socketRouteManifest(t *testing.T) map[string]map[string]bool {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("..", "..", "protocol", "socket-routes.json"))
	if err != nil {
		t.Fatal(err)
	}
	type route struct {
		Method  string `json:"method"`
		Pattern string `json:"pattern"`
	}
	var manifest struct {
		Socket     []route `json:"socket"`
		HTTPOnly   []route `json:"httpOnly"`
		PreGateway []route `json:"preGateway"`
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&manifest); err != nil {
		t.Fatalf("protocol/socket-routes.json: %v", err)
	}
	lists := map[string]map[string]bool{}
	listedIn := map[string]string{}
	for _, l := range []struct {
		name   string
		routes []route
	}{{"socket", manifest.Socket}, {"httpOnly", manifest.HTTPOnly}, {"preGateway", manifest.PreGateway}} {
		if len(l.routes) == 0 {
			t.Fatalf("the manifest has no %s routes", l.name)
		}
		lists[l.name] = map[string]bool{}
		for _, r := range l.routes {
			key := r.Method + " " + r.Pattern
			// preGateway annotates httpOnly entries; the other two lists are disjoint.
			if l.name == "preGateway" {
				if lists[l.name][key] {
					t.Errorf("%s is listed more than once in %s", key, l.name)
				}
			} else {
				if other, ok := listedIn[key]; ok {
					t.Errorf("%s is listed more than once (%s and %s)", key, other, l.name)
				}
				listedIn[key] = l.name
			}
			lists[l.name][key] = true
		}
	}
	return lists
}

// Bot v2: the app's socket route manifest (protocol/socket-routes.json) against the composed mux.
// scripts/check-socket-routes.mjs checks the same rules from source on the Node lane; this one reads the patterns the
// composition root really registered, so a registration that script cannot read still fails here.
func TestSocketRouteManifestMatchesTheMux(t *testing.T) {
	lists := socketRouteManifest(t)
	srv, _, _ := newInstance(t)
	defer srv.Shutdown(context.Background())
	socket := map[string]bool{}
	for _, pattern := range srv.Mux().SocketPatterns() {
		socket[pattern] = true
		if !lists["socket"][pattern] {
			t.Errorf("%s is served on the socket but is not in the socket list", pattern)
		}
	}
	for pattern := range lists["socket"] {
		if !socket[pattern] {
			t.Errorf("%s is in the socket list but the instance does not serve it on the socket", pattern)
		}
	}
	mounted := 0
	served := map[string]bool{}
	for _, pattern := range srv.Mux().Patterns() {
		served[pattern] = true
		// /hooks/ is the incoming webhooks' public route (Bot v2 task 13), classified like a /v1 route.
		_, path, _ := strings.Cut(pattern, " ")
		if !strings.HasPrefix(path, "/v1/") && !strings.HasPrefix(path, "/hooks/") {
			continue
		}
		mounted++
		if !lists["httpOnly"][pattern] && !lists["socket"][pattern] {
			t.Errorf("%s is served on HTTP but is in neither the httpOnly nor the socket list", pattern)
		}
	}
	if mounted < 38 {
		t.Fatalf("only %d /v1 HTTP patterns were recorded", mounted)
	}
	for _, name := range []string{"httpOnly", "preGateway"} {
		for pattern := range lists[name] {
			if !served[pattern] {
				t.Errorf("%s is in the %s list but the instance does not serve it on HTTP", pattern, name)
			}
		}
	}
	// Ruling C1: a route called before the gateway exists stays on HTTP.
	for pattern := range lists["preGateway"] {
		if lists["socket"][pattern] || socket[pattern] {
			t.Errorf("%s is called before the gateway exists (the preGateway list) but is on the socket", pattern)
		}
	}
	for _, pattern := range botclient.SocketRoutes {
		if !socket[pattern] {
			t.Errorf("the Bot sends %s over the socket but the instance does not serve it there", pattern)
		}
	}
}
