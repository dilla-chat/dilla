//go:build dilla_testhost

package main

// The releases feed seam (releases channel plan, Task 21; preflight C11), built only with -tags dilla_testhost: the host
// serves a releases feed of its own over an in-process TLS server, signed with a key made at start, and hands dillad
// that key, a client that trusts only that server, and the feed's https URL. The pinned release metadata keys and the
// real feed URL are never replaced in any other build, and no test reaches the network. -version is the release the
// instance runs. On the control listener:
//
//   - POST /debug/releases/feed {"releases":[{"tag","kind","version","title","published_at","body"}]} signs and serves
//     that feed (published_at in unix seconds; the entries are put newest first), dated by the host's clock;
//   - POST /debug/releases/wake makes the poller fetch it now, as a turn-on does;
//   - POST /debug/releases/restart {"version"} restarts the instance on that version (an upgrade, or the same one).

import (
	"bytes"
	"cmp"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"flag"
	"net/http"
	"net/http/httptest"
	"slices"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/dillad/dilladtest"
)

func init() { newReleasesSeam = func() releasesSeam { return &releasesFeed{} } }

const releasesFeedPath = "/releases.json"

type releasesFeed struct {
	version string
	priv    ed25519.PrivateKey
	srv     *httptest.Server

	mu       sync.Mutex
	doc, sig []byte
}

func (f *releasesFeed) flags(fs *flag.FlagSet) {
	fs.StringVar(&f.version, "version", "", "test only: the release the instance runs, without the leading v (\"\": a dev build)")
}

// apply starts the feed's TLS server and points the host at it.
func (f *releasesFeed) apply(ho *dilladtest.HostOptions) error {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		return err
	}
	f.priv = priv
	mux := http.NewServeMux()
	mux.HandleFunc("GET "+releasesFeedPath, func(w http.ResponseWriter, _ *http.Request) { f.serve(w, false) })
	mux.HandleFunc("GET "+releasesFeedPath+".sig", func(w http.ResponseWriter, _ *http.Request) { f.serve(w, true) })
	f.srv = httptest.NewTLSServer(mux)
	ho.Version = f.version
	ho.ReleasesFeedURL = f.srv.URL + releasesFeedPath
	ho.ReleasesFeedKeys = []ed25519.PublicKey{pub}
	ho.ReleasesFeedClient = f.srv.Client()
	return nil
}

func (f *releasesFeed) serve(w http.ResponseWriter, sig bool) {
	f.mu.Lock()
	body := f.doc
	if sig {
		body = f.sig
	}
	f.mu.Unlock()
	if body == nil {
		http.NotFound(w, nil)
		return
	}
	_, _ = w.Write(body)
}

func (f *releasesFeed) close() {
	if f.srv != nil {
		f.srv.Close()
	}
}

// feedEntry is one release as the control route takes it.
type feedEntry struct {
	Tag         string `json:"tag"`
	Kind        string `json:"kind"`
	Version     string `json:"version"`
	Title       string `json:"title"`
	PublishedAt int64  `json:"published_at"`
	Body        string `json:"body"`
}

// signedEntry and signedDoc are the signer's canonical field order (scripts/releases-feed.mjs).
type signedEntry struct {
	Tag         string `json:"tag"`
	Kind        string `json:"kind"`
	Version     string `json:"version"`
	Title       string `json:"title"`
	PublishedAt string `json:"publishedAt"`
	Body        string `json:"body"`
}

type signedDoc struct {
	Format      int           `json:"format"`
	Channel     string        `json:"channel"`
	PublishedAt string        `json:"publishedAt"`
	ExpiresAt   string        `json:"expiresAt"`
	Releases    []signedEntry `json:"releases"`
}

// utc is the signer's Date.toISOString.
func utc(t time.Time) string { return t.UTC().Format("2006-01-02T15:04:05.000Z") }

// publish signs entries as the feed published at now, valid for 30 days: JSON.stringify's bytes and "\n" (no HTML
// escaping, which JSON.stringify does not do either), newest first by publication and then by tag.
func (f *releasesFeed) publish(entries []feedEntry, now time.Time) error {
	slices.SortStableFunc(entries, func(a, b feedEntry) int {
		if c := cmp.Compare(b.PublishedAt, a.PublishedAt); c != 0 {
			return c
		}
		return cmp.Compare(b.Tag, a.Tag)
	})
	doc := signedDoc{Format: 1, Channel: "releases", PublishedAt: utc(now), ExpiresAt: utc(now.Add(30 * 24 * time.Hour)),
		Releases: make([]signedEntry, 0, len(entries))}
	for _, e := range entries {
		doc.Releases = append(doc.Releases, signedEntry{Tag: e.Tag, Kind: e.Kind, Version: e.Version, Title: e.Title,
			PublishedAt: utc(time.Unix(e.PublishedAt, 0)), Body: e.Body})
	}
	var b bytes.Buffer
	enc := json.NewEncoder(&b)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(doc); err != nil {
		return err
	}
	sig := base64.StdEncoding.EncodeToString(ed25519.Sign(f.priv, b.Bytes())) + "\n"
	f.mu.Lock()
	f.doc, f.sig = b.Bytes(), []byte(sig)
	f.mu.Unlock()
	return nil
}

// control is the seam's routes on the control listener; the host's other routes stay behind next.
func (f *releasesFeed) control(host *dilladtest.Host, next http.Handler) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /debug/releases/feed", func(w http.ResponseWriter, r *http.Request) {
		var body struct {
			Releases []feedEntry `json:"releases"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.Releases == nil {
			http.Error(w, "want {\"releases\":[…]}", http.StatusBadRequest)
			return
		}
		if err := f.publish(body.Releases, host.Clock().Now()); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	})
	mux.HandleFunc("POST /debug/releases/wake", func(w http.ResponseWriter, _ *http.Request) {
		host.WakeReleases()
		w.WriteHeader(http.StatusNoContent)
	})
	mux.HandleFunc("POST /debug/releases/restart", func(w http.ResponseWriter, r *http.Request) {
		var body struct {
			Version *string `json:"version"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.Version == nil {
			http.Error(w, "want {\"version\":…}", http.StatusBadRequest)
			return
		}
		if err := host.Restart(r.Context(), *body.Version); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	})
	mux.Handle("/", next)
	return mux
}
