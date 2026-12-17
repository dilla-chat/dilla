// Command dilla-testhost runs dillad with a second /debug control listener, for driving the Rust
// testkit outside `go test`. It is never built into a release: `cmd/dillad` is the only binary
// the release job builds, and this one imports internal/dillad/dilladtest, which that binary must
// not depend on.
package main

import (
	"context"
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

	botruntime "github.com/dilla-chat/dilla/internal/bot/runtime"
	"github.com/dilla-chat/dilla/internal/botsupervisor"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/dillad/dilladtest"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
)

func main() {
	// The Bot supervisor's keeper runs `<this binary> bot-launch …` as dillad's runs `dillad bot-launch …`.
	if len(os.Args) > 1 && os.Args[1] == "bot-launch" {
		err := botsupervisor.LaunchMain(os.Args[2:])
		fmt.Fprintln(os.Stderr, "dilla-testhost:", err)
		os.Exit(70)
	}
	o, err := parseFlags(os.Args[1:])
	if err != nil {
		fmt.Fprintln(os.Stderr, "dilla-testhost:", err)
		os.Exit(2)
	}
	if err := run(o); err != nil {
		fmt.Fprintln(os.Stderr, "dilla-testhost:", err)
		os.Exit(1)
	}
}

// releasesSeam is the test-only releases feed (releases_feed.go): its flags, what it sets on the host, and its control
// routes.
type releasesSeam interface {
	flags(fs *flag.FlagSet)
	apply(ho *dilladtest.HostOptions) error
	control(host *dilladtest.Host, next http.Handler) http.Handler
	close()
}

// newReleasesSeam is set only in a -tags dilla_testhost build (preflight C11): without the tag the host has no feed key
// or endpoint of its own, and its feed client refuses every request (dilladtest's offline client).
var newReleasesSeam func() releasesSeam

type options struct {
	// releases is the releases feed seam; nil without -tags dilla_testhost.
	releases                                          releasesSeam
	public, control, dataDir, core, logLevel, webRoot string
	webauthnOrigin                                    string
	botRuntimeSecret                                  string
	productionACL                                     bool
	// adminInvite makes the first invite grant instance administration (-admin-invite).
	adminInvite bool
	sfu         sfuOptions
	// wire is the one wire version the hello offers (-wire, web3.8 S1).
	wire uint64
	// bot runs the Bot as dillad does, supervised on a Unix socket (-bot, Bot v2 task 11).
	bot botOptions
	// parityFixture marks GET /v1/instance for the GPUI parity world's reference shots (-parity-fixture, Task 6c).
	parityFixture bool
	// rtcTLS is a second public listener over TLS (-rtc-tls-listen, -rtc-tls-cert, -rtc-tls-key): with -sfu its
	// address is the LiveKit URL (wss://), so a call's room is reached over TLS as on a real instance (macOS CI plan).
	rtcTLS rtcTLSOptions
	// archiveQuota is backups.archive_quota_bytes_per_user (-archive-quota, Part C wave 3); 0 keeps the default.
	archiveQuota int64
}

// rtcTLSOptions are the -rtc-tls-* flags: the TLS listener's address and its PEM certificate chain and key.
type rtcTLSOptions struct {
	listen, cert, key string
}

func parseFlags(args []string) (options, error) {
	fs := flag.NewFlagSet("dilla-testhost", flag.ContinueOnError)
	public := fs.String("listen", "127.0.0.1:8443", "public /v1 and /gateway listener")
	control := fs.String("control", "127.0.0.1:8444", "the /debug control listener")
	dataDir := fs.String("data-dir", "", "instance data directory (default: a temp directory)")
	core := fs.String("core", "", "the wasm32-wasip1 dilla_core_wasi.wasm (default: beside this binary)")
	logLevel := fs.String("log-level", "warn", "the instance log level: debug, info, warn or error")
	withSFU := fs.Bool("sfu", false, "start an in-process LiveKit beside the instance (browser media tests)")
	sfuPort := fs.Int("sfu-port", dilladtest.DefaultSFUPort, "the in-process LiveKit's signalling port")
	sfuUDPPort := fs.Int("sfu-udp-port", dilladtest.DefaultSFUUDPPort, "the in-process LiveKit's ICE/UDP port")
	sfuAnyPort := fs.Bool("sfu-any-port", false, "with -sfu: the host leases free signalling and ICE/UDP ports itself, held until it stops (printed as `sfu ws://…`); instead of -sfu-port and -sfu-udp-port")
	sfuNoInternalIP := fs.Bool("sfu-no-internal-ip", false,
		"SP-27 only: render advertise_internal_ip: false (Firefox then cannot pair with the loopback node_ip)")
	sfuAV1 := fs.Bool("sfu-av1", false, "browser test only: enable AV1 in the real SFU")
	sfuDeparture := fs.Uint("sfu-departure-timeout", 0, "the in-process LiveKit's room departure_timeout in seconds (0: the instance default, 20)")
	webRoot := fs.String("web-root", "", "a directory tree (with its dilla-manifest.json) served at the public listener's origin behind the download page (test-only: the core harness, the GPUI parity strings)")
	productionACL := fs.Bool("production-acl", false, "build the instance with production's ACL and channel seams (api.ResolverACL, api.StructureChannels) instead of the scenario harness's")
	webauthnOrigin := fs.String("webauthn-origin", "", "the origin a browser reaches this host from (for example http://localhost:9999): passkeys bind to its hostname and rp_origins is exactly it (empty: the instance domain's own relying party)")
	botRuntimeSecret := fs.String("bot-runtime-secret", "", "test only: create an operator runtime credential at this owner-only path")
	wire := fs.Uint64("wire", 0, "the one wire version the gateway's hello offers and GET /v1/instance advertises (version-reload e2e only); unset, the host offers dillad's production list (wire 10, for people and managed Bots)")
	parityFixtureFlag := fs.Bool("parity-fixture", false, "parity reference shots only: append the parity-fixture marker to GET /v1/instance, so the web client's diagnostics report no live round trips")
	adminInvite := fs.Bool("admin-invite", false, "the first invite grants instance administration, one use, as the invite `dillad init` writes does")
	withBot := fs.Bool("bot", false, "run the Bot as a supervised child on <data-dir>/bot/gateway.sock (dev_same_user); start and stop it with POST /debug/bot/start and /debug/bot/stop")
	botExecutable := fs.String("bot-executable", "", "with -bot: the dillabot binary")
	botHelper := fs.String("bot-helper", "", "with -bot: the dilla-bot-core binary")
	botWasi := fs.String("bot-wasi", "", "with -bot: the dilla_core_wasi.wasm the Bot loads")
	botStateDir := fs.String("bot-state-dir", "", "with -bot: the Bot's state directory (default <data-dir>/bot-state)")
	archiveQuota := fs.Int64("archive-quota", 0, "test only: backups.archive_quota_bytes_per_user in bytes (0: the instance default), so a client test meets the archive's 507")
	rtcTLSListen := fs.String("rtc-tls-listen", "", "a second public listener over TLS (host:port); with -sfu, call starts name it as the LiveKit URL (wss://)")
	rtcTLSCert := fs.String("rtc-tls-cert", "", "with -rtc-tls-listen: the PEM certificate chain")
	rtcTLSKey := fs.String("rtc-tls-key", "", "with -rtc-tls-listen: the PEM private key")
	var releases releasesSeam
	if newReleasesSeam != nil {
		releases = newReleasesSeam()
		releases.flags(fs)
	}
	if err := fs.Parse(args); err != nil {
		return options{}, err
	}
	// Wire versions start at 1: a hello offering 0 names no version any client speaks. An unset
	// flag (0) keeps dillad's own list, so people and managed Bots negotiate wire 10.
	explicit := false
	fs.Visit(func(f *flag.Flag) { explicit = explicit || f.Name == "wire" })
	if explicit && *wire < 1 {
		return options{}, fmt.Errorf("-wire %d: a wire version is 1 or more", *wire)
	}
	if *sfuAnyPort {
		fixed := false
		fs.Visit(func(f *flag.Flag) { fixed = fixed || f.Name == "sfu-port" || f.Name == "sfu-udp-port" })
		if fixed {
			return options{}, errors.New("-sfu-any-port picks the SFU's ports: drop -sfu-port and -sfu-udp-port")
		}
	}
	if (*rtcTLSListen == "") != (*rtcTLSCert == "") || (*rtcTLSListen == "") != (*rtcTLSKey == "") {
		return options{}, errors.New("-rtc-tls-listen, -rtc-tls-cert and -rtc-tls-key go together")
	}
	root := *webRoot
	if root != "" {
		abs, err := filepath.Abs(root)
		if err != nil {
			return options{}, fmt.Errorf("-web-root %s: %w", root, err)
		}
		info, err := os.Stat(abs)
		if err != nil {
			return options{}, fmt.Errorf("-web-root %s: %w", abs, err)
		}
		if !info.IsDir() {
			return options{}, fmt.Errorf("-web-root %s: not a directory", abs)
		}
		root = abs
	}
	return options{releases: releases, public: *public, control: *control, dataDir: *dataDir, core: *core,
		logLevel: *logLevel, webRoot: root, productionACL: *productionACL, webauthnOrigin: *webauthnOrigin,
		botRuntimeSecret: *botRuntimeSecret, adminInvite: *adminInvite,
		archiveQuota:  *archiveQuota,
		wire:          *wire,
		parityFixture: *parityFixtureFlag,
		rtcTLS:        rtcTLSOptions{listen: *rtcTLSListen, cert: *rtcTLSCert, key: *rtcTLSKey},
		bot:           botOptions{enabled: *withBot, executable: *botExecutable, helper: *botHelper, wasi: *botWasi, stateDir: *botStateDir},
		sfu: sfuOptions{enabled: *withSFU, port: *sfuPort, udpPort: *sfuUDPPort, anyPort: *sfuAnyPort,
			noInternalIP: *sfuNoInternalIP, av1: *sfuAV1, departure: uint32(min(*sfuDeparture, 3600))}}, nil
}

// sfuOptions are the -sfu flags: whether the host starts an in-process LiveKit, and on which ports.
// anyPort (-sfu-any-port) leaves the ports to the host (dilladtest.HostOptions.SFUAnyPorts), which
// leases them: a port a caller probed and released can be taken by a parallel test before LiveKit
// binds it.
type sfuOptions struct {
	enabled       bool
	port, udpPort int
	anyPort       bool
	noInternalIP  bool
	av1           bool
	departure     uint32
}

func (o options) hostOptions(dataDir, core, scrapeToken string) dilladtest.HostOptions {
	ho := dilladtest.HostOptions{
		DataDir: dataDir, CorePath: core, LogLevel: o.logLevel,
		SFU: o.sfu.enabled, SFUPort: o.sfu.port, SFUUDPPort: o.sfu.udpPort, SFUAnyPorts: o.sfu.anyPort,
		SFUNoInternalIP: o.sfu.noInternalIP, SFUEnableAV1: o.sfu.av1, SFUDepartureTimeout: o.sfu.departure,
		ScrapeToken: scrapeToken, WebRoot: o.webRoot, ProductionACL: o.productionACL,
		WebAuthnOrigin: o.webauthnOrigin, AdminInvite: o.adminInvite,
		ArchiveQuotaBytesPerUser: o.archiveQuota,
	}
	if o.wire != 0 {
		ho.WireVersions = []uint64{o.wire}
	}
	// A browser test (a web root) that calls (an SFU) reaches LiveKit through this host's own /rtc
	// proxy over plain ws://: the instance domain's wss:// URL resolves to nothing on loopback.
	if o.sfu.enabled && o.webRoot != "" {
		ho.LiveKitURL = "ws://" + o.public
	}
	// A TLS listener is the room's way in, web root or not: wss://, as a real instance hands out.
	if o.sfu.enabled && o.rtcTLS.listen != "" {
		ho.LiveKitURL = "wss://" + o.rtcTLS.listen
	}
	return ho
}

func run(o options) error {
	dataDir, core := o.dataDir, o.core
	if dataDir == "" {
		dir, err := os.MkdirTemp("", "dilla-testhost-")
		if err != nil {
			return err
		}
		defer func() { _ = os.RemoveAll(dir) }()
		dataDir = dir
	}
	if core == "" {
		exe, err := os.Executable()
		if err != nil {
			return err
		}
		core = filepath.Join(filepath.Dir(exe), dillad.CoreFileName)
	}

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	// The listeners are bound before the host is built, so an address given as 127.0.0.1:0 is a real
	// one by the time hostOptions names it as the LiveKit URL (ws://<listen> with a web root,
	// wss://<rtc-tls-listen>). A caller that probed a port and passed it on would race every other
	// test on the box for it; with :0 the kernel picks and `public …` / `rtc-tls …` report the pick.
	publicLn, err := (&net.ListenConfig{}).Listen(ctx, "tcp", o.public)
	if err != nil {
		return err
	}
	defer func() { _ = publicLn.Close() }()
	o.public = publicLn.Addr().String()
	controlLn, err := (&net.ListenConfig{}).Listen(ctx, "tcp", o.control)
	if err != nil {
		return err
	}
	defer func() { _ = controlLn.Close() }()
	var rtcTLSLn net.Listener
	var rtcTLSPair tls.Certificate
	if o.rtcTLS.listen != "" {
		if rtcTLSPair, err = tls.LoadX509KeyPair(o.rtcTLS.cert, o.rtcTLS.key); err != nil {
			return fmt.Errorf("-rtc-tls-cert/-rtc-tls-key: %w", err)
		}
		if rtcTLSLn, err = (&net.ListenConfig{}).Listen(ctx, "tcp", o.rtcTLS.listen); err != nil {
			return err
		}
		defer func() { _ = rtcTLSLn.Close() }()
		o.rtcTLS.listen = rtcTLSLn.Addr().String()
	}

	// A fake clock, because advance_clock is the whole reason this binary exists: five of the
	// fifteen scenarios cross a TTL, retention or heal boundary and none of them can wait for it.
	// /metrics accepts DILLA_METRICS_TOKEN as its bearer token, exactly as dillad does, so a load
	// rig can scrape this host (docs/spikes/2026-10-capacity.md); unset, every scrape is refused.
	hostOpts := o.hostOptions(dataDir, core, os.Getenv("DILLA_METRICS_TOKEN"))
	var bot *hostBot
	var botCfg config.Bot
	if o.bot.enabled {
		if botCfg, err = o.bot.botConfig(dataDir); err != nil {
			return err
		}
		if bot, err = newHostBot(botCfg, core, slog.New(slog.NewJSONHandler(os.Stderr, nil)).With("component", "bot")); err != nil {
			return err
		}
		hostOpts.BotLaunch = bot.sup
	}
	if o.releases != nil {
		if err := o.releases.apply(&hostOpts); err != nil {
			return fmt.Errorf("releases feed: %w", err)
		}
		defer o.releases.close()
	}
	host, err := dilladtest.NewHost(ctx, hostOpts)
	if err != nil {
		return err
	}
	defer func() { _ = host.Close(context.Background()) }()
	if bot != nil {
		// Deferred after host.Close, so it runs before it: the Bot stops while its instance still serves.
		defer bot.close()
		if err := bot.serve(botCfg, host); err != nil {
			return fmt.Errorf("bot socket: %w", err)
		}
	}
	if o.botRuntimeSecret != "" {
		if err := createBotRuntimeSecret(ctx, filepath.Join(dataDir, "dilla.db"), o.botRuntimeSecret); err != nil {
			return fmt.Errorf("create test bot runtime credential: %w", err)
		}
	}

	var requestDiagnostics instanceRequestDiagnostics
	public := host.Handler()
	if o.parityFixture {
		public = parityFixture(public)
	}
	publicSrv := &http.Server{Handler: requestDiagnostics.public(public), ReadHeaderTimeout: 10 * time.Second}
	control := dilladtest.ControlHandler(host)
	if bot != nil {
		mux := http.NewServeMux()
		mux.Handle("/debug/bot/", dilladtest.BotControl(bot.runner))
		mux.Handle("GET /debug/bot/installations", host.BotRuntimeInstallations())
		mux.Handle("/", control)
		control = mux
	}
	if o.releases != nil {
		control = o.releases.control(host, control)
	}
	if o.parityFixture {
		// The parity world's call and ring seeding (parity_calls.go): this host's control listener only.
		mux := http.NewServeMux()
		mux.Handle("/debug/parity/", parityCalls(func() parityDeliverer { return host.Server().Gateway() }))
		mux.Handle("/", control)
		control = mux
	}
	controlSrv := &http.Server{
		Handler:           requestDiagnostics.control(control),
		ReadHeaderTimeout: 10 * time.Second,
	}
	errs := make(chan error, 3)
	go func() { errs <- publicSrv.Serve(publicLn) }()
	go func() { errs <- controlSrv.Serve(controlLn) }()
	var rtcTLSSrv *http.Server
	if rtcTLSLn != nil {
		rtcTLSSrv = &http.Server{Handler: public, ReadHeaderTimeout: 10 * time.Second,
			TLSConfig: &tls.Config{Certificates: []tls.Certificate{rtcTLSPair}, MinVersion: tls.VersionTLS12}}
		go func() { errs <- rtcTLSSrv.ServeTLS(rtcTLSLn, "", "") }()
		fmt.Printf("rtc-tls wss://%s\n", rtcTLSLn.Addr())
	}

	fmt.Printf("public  http://%s\n", publicLn.Addr())
	fmt.Printf("control http://%s\n", controlLn.Addr())
	if o.webRoot != "" {
		fmt.Printf("web     %s\n", o.webRoot)
	}
	if s := host.SFU(); s != nil {
		fmt.Printf("sfu     %s\n", s.URL())
	}
	fmt.Printf("run a scenario with:\n  DILLA_TESTKIT_CONTROL=http://%s DILLA_TESTKIT_INVITE=%s \\\n"+
		"    dilla-testkit run testkit/scenarios/<name>.scn --ds http://%s\n",
		controlLn.Addr(), host.Invite(), publicLn.Addr())

	select {
	case <-ctx.Done():
	case err := <-errs:
		if err != nil && !errors.Is(err, http.ErrServerClosed) {
			return err
		}
	}
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	_ = publicSrv.Shutdown(shutdownCtx)
	_ = controlSrv.Shutdown(shutdownCtx)
	if rtcTLSSrv != nil {
		_ = rtcTLSSrv.Shutdown(shutdownCtx)
	}
	return nil
}

// createBotRuntimeSecret registers a real runtime credential through the production
// runtime manager. It gives the browser acceptance harness a credential for its
// separate dillabot process without manufacturing an installation row.
func createBotRuntimeSecret(ctx context.Context, database, path string) error {
	if !filepath.IsAbs(database) || !filepath.IsAbs(path) || path == database {
		return errors.New("database and credential paths must be distinct absolute paths")
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	if err := os.Chmod(filepath.Dir(path), 0o700); err != nil { //nolint:gosec // G302: this is a directory and needs owner search permission.
		return err
	}
	write, err := sqlite.OpenWrite(database)
	if err != nil {
		return err
	}
	read, err := sqlite.OpenRead(database)
	if err != nil {
		_ = write.Close()
		return err
	}
	repo := sqlite.New(write, read)
	defer func() { _ = repo.Close() }()
	manager := botruntime.New(repo, nil)
	_, err = manager.Create(ctx, func(_ id.ID, token string) error {
		file, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600) //nolint:gosec // G304: local testhost CLI supplies this absolute credential path; exclusive owner-only creation prevents overwrite.
		if err != nil {
			return err
		}
		cleanup := true
		defer func() {
			_ = file.Close()
			if cleanup {
				_ = os.Remove(path)
			}
		}()
		if _, err := io.WriteString(file, token+"\n"); err != nil {
			return err
		}
		if err := file.Sync(); err != nil {
			return err
		}
		if err := file.Close(); err != nil {
			return err
		}
		cleanup = false
		return nil
	})
	return err
}
