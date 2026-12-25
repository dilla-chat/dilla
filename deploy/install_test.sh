#!/usr/bin/env bash
# Tests for deploy/install.sh, with no network, no systemd and no root.
#
# install.sh runs against a temporary root (DILLA_INSTALL_ROOT), downloads from a
# file:// "release", and finds stubs first on PATH for everything that would
# touch the host: id, uname, getent, useradd, chown, systemctl, runuser and
# apt-get. The dillad it installs is a fake that writes the dilla.toml layout
# the real `dillad init` writes (the [instance], [server], [tls], [turn] and
# [livekit] tables) and prints a doctor report the test chooses.
#
# With DILLA_TEST_DILLAD=/path/to/dillad, the two happy-path installs run the
# real binary's init instead, and the edited file must pass the real config
# leg of `dillad doctor` (strict decoding plus Validate).
#
# Usage: bash deploy/install_test.sh   (exit 0 when every case passes)
#
# SC2016: the stub bodies are written single-quoted on purpose, to expand when the stub runs.
# SC2086, SC2089, SC2090: argument lists and "|"-joined problem lists are split on purpose.
# shellcheck disable=SC2016,SC2086,SC2089,SC2090
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
INSTALL="$HERE/install.sh"
UNIT="$HERE/dilla.service"
MEDIA_UNIT="$HERE/dilla-media.service"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASSED=0
FAILED=0

pass() {
	PASSED=$((PASSED + 1))
	printf 'ok   %s\n' "$1"
}
fail() {
	FAILED=$((FAILED + 1))
	printf 'FAIL %s\n' "$1"
	shift
	for line in "$@"; do printf '     %s\n' "$line"; done
}

command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 || {
	echo "install_test: neither curl nor wget is installed; the file:// release cannot be fetched" >&2
	exit 1
}

# ---------------------------------------------------------------- stubs ----
STUBS="$TMP/stubs"
mkdir -p "$STUBS"
LOG="$TMP/calls.log"
stub() {
	printf '#!/bin/sh\n%s\n' "$2" >"$STUBS/$1"
	chmod 0755 "$STUBS/$1"
}
stub id 'if [ "$#" -eq 1 ] && [ "$1" = "-u" ]; then echo "${STUB_UID:-0}"; exit 0; fi
# The dillabot account, once useradd made it (uid 990, the uid of the fake Bot process below).
if [ "$*" = "-u dillabot" ]; then echo 990; exit 0; fi; exit 1'
stub uname 'if [ "$1" = "-m" ]; then echo "${STUB_ARCH:-x86_64}"; else echo Linux; fi'
stub getent 'echo "getent $*" >>"'"$LOG"'"; exit 2'
stub useradd 'echo "useradd $*" >>"'"$LOG"'"'
stub usermod 'echo "usermod $*" >>"'"$LOG"'"'
stub chown 'echo "chown $*" >>"'"$LOG"'"'
stub apt-get 'echo "apt-get $*" >>"'"$LOG"'"'
# install -o/-g need root: logged, then installed without them.
stub install 'echo "install $*" >>"'"$LOG"'"
args=""
while [ "$#" -gt 0 ]; do
	case "$1" in
	-o | -g) shift 2 ;;
	*) args="$args '"'"'$1'"'"'"; shift ;;
	esac
done
eval exec /usr/bin/install $args'
# Bot v2: once dilla starts, its control group holds dillad and the supervised Bot (uid 990, argv[0] the Bot
# executable); STUB_BOT=caps gives the Bot a bounding set, STUB_BOT=none starts no Bot.
stub systemctl 'echo "systemctl $*" >>"'"$LOG"'"
if [ "$1 $2 $3 $4 $5" = "show -p ControlGroup --value dilla" ]; then echo /system.slice/dilla.service; exit 0; fi
if [ "$1 $2 $3" = "enable --now dilla" ] && [ -z "${STUB_SYSTEMCTL_FAIL:-}" ]; then
	R="${DILLA_INSTALL_ROOT:?}"
	mkdir -p "$R/sys/fs/cgroup/system.slice/dilla.service" "$R/proc/4000" "$R/proc/4001"
	printf "/usr/local/bin/dillad\\0serve\\0" >"$R/proc/4000/cmdline"
	printf "Uid:\\t995\\t995\\t995\\t995\\nCapBnd:\\t0000000000000400\\n" >"$R/proc/4000/status"
	echo 4000 >"$R/sys/fs/cgroup/system.slice/dilla.service/cgroup.procs"
	bnd=0000000000000000; [ "${STUB_BOT:-}" != caps ] || bnd=00000000000000c0
	if [ "${STUB_BOT:-}" != none ]; then
		printf "/usr/local/bin/dillabot\\0" >"$R/proc/4001/cmdline"
		ln -sfn /usr/local/bin/dillabot "$R/proc/4001/exe"
		printf "Uid:\\t990\\t990\\t990\\t990\\nCapInh:\\t0000000000000000\\nCapPrm:\\t0000000000000000\\nCapEff:\\t0000000000000000\\nCapBnd:\\t%s\\nCapAmb:\\t0000000000000000\\nNoNewPrivs:\\t1\\n" "$bnd" >"$R/proc/4001/status"
		echo 4001 >>"$R/sys/fs/cgroup/system.slice/dilla.service/cgroup.procs"
	fi
fi
if [ "$1" = is-active ] && [ -n "${STUB_MEDIA_INACTIVE:-}" ]; then exit 3; fi; if [ "${STUB_SYSTEMCTL_FAIL:-}" = 1 ] || { [ "${STUB_SYSTEMCTL_FAIL:-}" = restart ] && [ "$1" = restart ] && [ "$2" = dilla ]; }; then exit 1; fi
if [ -n "${STUB_RESTART_HANG:-}" ] && [ "$1 $2" = "restart dilla" ]; then : >"$STUB_RESTART_HANG"; sleep 3; fi
# With FAKE_SCHEMA (a file holding the database schema version), a restart models dillad serve:
# the new release (fake v2) migrates to STUB_RESTART_MIGRATES_TO at start and then fails when
# STUB_FAIL_V2 is set; the old one (v1, highest migration 16) refuses a newer schema. With
# FAKE_V2_CONFIG_FAIL, v2 refuses the config before it migrates anything.
if [ "$1" = restart ] && [ -n "${FAKE_SCHEMA:-}" ]; then
	if grep -q "^# fake dillad v2 for" "${DILLA_INSTALL_ROOT:-}/usr/local/bin/dillad"; then
		[ -z "${FAKE_V2_CONFIG_FAIL:-}" ] || exit 1
		[ -z "${STUB_RESTART_MIGRATES_TO:-}" ] || echo "$STUB_RESTART_MIGRATES_TO" >"$FAKE_SCHEMA"
		[ -z "${STUB_FAIL_V2:-}" ] || exit 1
	elif [ "$(cat "$FAKE_SCHEMA")" -gt 16 ]; then
		echo "serve: database schema $(cat "$FAKE_SCHEMA") is newer than this binary'"'"'s highest migration 16: refusing to start" >&2
		exit 1
	fi
fi
exit 0'
# df -Pk DIR: STUB_DF_FREE KiB free (10 GB when unset). STUB_DF_BACKUPS puts /var/backups on a file system of its own.
stub df 'for d in "$@"; do :; done
dev="${STUB_DF_SOURCE:-/dev/stub1}"; free="${STUB_DF_FREE:-10000000}"
case "$d" in */var/backups/*) [ -z "${STUB_DF_BACKUPS:-}" ] || { dev="${STUB_DF_BACKUPS_SOURCE:-/dev/stub2}"; free="$STUB_DF_BACKUPS"; } ;; esac
echo "Filesystem 1024-blocks Used Available Capacity Mounted on"
echo "$dev 99999999 1 $free 1% /stub"'
# stat -c %d: the device of what df calls a file system of its own is another one.
stub stat 'for d in "$@"; do :; done
case "$* " in *"-c %d "*) case "$d" in */var/backups/*) [ -z "${STUB_DF_BACKUPS:-}" ] || { echo 4242; exit 0; } ;; esac ;; esac
exec /usr/bin/stat "$@"'
# mv: STUB_MV_FAIL=NAME cannot rename a file to NAME.
stub mv 'for d in "$@"; do :; done
if [ -n "${STUB_MV_FAIL:-}" ] && [ "${d##*/}" = "$STUB_MV_FAIL" ]; then echo "mv: cannot move to $d: Input/output error" >&2; exit 1; fi
exec /usr/bin/mv "$@"'
# cp: STUB_CP_HANG=FILE takes a while over the previous core, and says in FILE that it has begun. STUB_CP_FAIL=NAME fills the disk while a copy to NAME is written, which leaves a short file and exit 1.
stub cp 'for d in "$@"; do :; done
if [ -n "${STUB_CP_HANG:-}" ]; then case "$d" in *.wasm.prev.new) : >"$STUB_CP_HANG"; sleep 2 ;; esac; fi
if [ -n "${STUB_CP_FAIL:-}" ]; then
	case "${d##*/}" in "$STUB_CP_FAIL"*) echo short >"$d"; echo "cp: error writing $d: No space left on device" >&2; exit 1 ;; esac
fi
exec /usr/bin/cp "$@"'
# runuser -u dillad -- cmd args: run cmd args.
stub runuser 'echo "runuser $*" >>"'"$LOG"'"; while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do shift; done; shift
# The real-binary config test has no media process: simulate only its readiness probe.
if [ -n "${STUB_MEDIA_PROBE_SUCCESS:-}" ] && [ "${2:-}" = media ] && [ "${3:-}" = --probe ]; then exit 0; fi
exec "$@"'

# The fake dillad. $1 is the verb.
FAKE="$TMP/fake-dillad"
cat >"$FAKE" <<'FAKE'
#!/bin/sh
# fake dillad for deploy/install_test.sh
echo "dillad $*" >>"${FAKE_LOG:?}"
# A newer release that refuses the installed dilla.toml refuses it in every verb (config.Load).
if [ -n "${FAKE_V2_CONFIG_FAIL:-}" ] && grep -q "^# fake dillad v2 for" "$0"; then
	echo "config: auth.methods must include totp or passkey" >&2
	exit 78
fi
verb="$1"
shift
case "$verb" in
init)
	for a in "$@"; do
		case "$a" in
		--config=*) cfg="${a#*=}" ;;
		--data-dir=*) dir="${a#*=}" ;;
		--domain=*) domain="${a#*=}" ;;
		--public-ip=*) ip="${a#*=}" ;;
		esac
	done
	# Like the real one: the config goes to --config, an existing one is refused, and every file
	# is created under umask 077 (the real dillad sets it itself).
	[ -n "$cfg" ] || { echo "init: --config is required" >&2; exit 2; }
	[ -e "$cfg" ] && { echo "init: $cfg already exists; pass --overwrite-config to replace it" >&2; exit 73; }
	umask 077
	mkdir -p "$dir"
	chmod 0700 "$dir"
	: >"$dir/dilla.db"
	mkdir "$dir/blobs"
	printf 'secret-turn-0123456789abcdef0123456789abcdef' >"$dir/turn.secret"
	printf 'secret-livekit-0123456789abcdef0123456789ab' >"$dir/livekit.secret"
	chmod 0600 "$dir/turn.secret" "$dir/livekit.secret"
	cat >"$cfg" <<EOF
# dilla.toml — dillad instance configuration.

[instance]
  # REQUIRED. Public DNS name this instance answers on.
  domain = '$domain'
  # REQUIRED unless tls.mode = "behind_proxy". IPv4/IPv6 literal.
  public_ip = '$ip'
  # State root. systemd StateDirectory=dilla.
  data_dir = '$dir'
  discovery = 'public'

[server]
  listen = ':443'
  plain_listen = '127.0.0.1:8080'
  trusted_proxy_cidrs = []
  read_header_timeout = '10s'

[tls]
  mode = 'acme_tls_alpn'
  email = ''
  agreed = true

  [tls.dns]
    provider = ''
    resolvers = []

[turn]
  enabled = true
  listen = ''
  realm = '$domain'
  shared_secret_file = '$dir/turn.secret'
  relay_ip = 'auto'

[livekit]
  enabled = true
  mode = 'in_process'
  udp_port = 7882
  tcp_port = 0
  node_ip = '$ip'
  api_secret_file = '$dir/livekit.secret'

[db]
  driver = 'sqlite'
  path = '$dir/dilla.db'
  dsn = ''

[bot]
  # The bundled Bot, which dillad runs as user in its own sandbox. install.sh sets it to true.
  enabled = false
  executable = '/usr/local/bin/dillabot'
  helper_executable = '/usr/local/lib/dilla/dilla-bot-core'
  wasi_module = ''
  state_dir = '/var/lib/dillabot'
  user = 'dillabot'
  socket_dir = '/run/dillad/bot'
  dev_same_user = false
EOF
	chmod 0600 "$cfg"
	if [ -n "${FAKE_INIT_BAD:-}" ]; then
		# A layout install.sh does not know: no livekit.udp_port.
		grep -v 'udp_port' "$cfg" >"$cfg.x"
		cat "$cfg.x" >"$cfg"
		rm -f "$cfg.x"
	fi
	echo "dillad init: wrote $cfg"
	echo "bootstrap invite (valid 24 hours, one use): https://$domain/i/SECRETINVITECODE"
	echo "this link is printed once and is not stored anywhere; the database holds only its SHA-256"
	;;
doctor)
	if [ -n "${FAKE_DOCTOR:-}" ]; then
		cat "$FAKE_DOCTOR"
	else
		printf 'OK    config       parsed and validated\nOK    wasi         abi_version=10\nWARN  udp          not probed\nOK    bot          runs /usr/local/bin/dillabot as user dillabot\n'
	fi
	exit "${FAKE_DOCTOR_EXIT:-0}"
	;;
admin)
	# admin bot-runtime create --config=F --out=FILE: registers a runtime and writes its credential to FILE only.
	[ "$1 $2" = "bot-runtime create" ] || exit 64
	for a in "$@"; do
		case "$a" in
		--out=*) out="${a#*=}" ;;
		esac
	done
	[ -n "$out" ] && [ ! -e "$out" ] || { echo "admin bot-runtime create: --out must name a new file" >&2; exit 64; }
	printf 'dbr_secret-runtime-credential-value\n' >"$out"
	echo "created bot runtime 03030303030303030303030303030303; secret written to protected file"
	;;
media)
	case "$1" in
	--probe)
		[ -z "${FAKE_MEDIA_PROBE_FAIL:-}" ] || exit 69
		;;
	--rooms)
		# FAKE_ROOMS_FAIL: the sidecar cannot be reached. FAKE_ROOMS: a file holding what the
		# real command prints for live rooms (default "no live rooms").
		[ -z "${FAKE_ROOMS_FAIL:-}" ] || { echo "media rooms: sidecar unreachable" >&2; exit 69; }
		if [ -n "${FAKE_ROOMS:-}" ]; then cat "$FAKE_ROOMS"; else echo "no live rooms"; fi
		;;
	*) exit 64 ;;
	esac
	;;
version) echo "dillad fake ${FAKE_VERSION:-1}" ;;
backup)
	# FAKE_NO_BACKUP: a build from before the verb, which the real dispatcher answers with exit 2 (exit.Usage).
	[ -z "${FAKE_NO_BACKUP:-}" ] || { echo "dillad: unknown verb \"backup\"" >&2; exit 2; }
	case " $* " in
	" verify --from=- ")
		[ -z "${FAKE_VERIFY_FAIL:-}" ] || { echo "backup verify: -: short member" >&2; exit 65; }
		grep -q "^fake archive" || { echo "backup verify: not an archive" >&2; exit 65; }
		;;
	*" --include-blobs=false --out=- "*)
		echo "archive mode while written: $(stat -L -c %a "/proc/$$/fd/1")" >>"$FAKE_LOG"
		# In bytes, from the kernel: the number `ulimit -f` prints is in the unit of the shell that prints it.
		echo "file size limit: $(grep "^Max file size" "/proc/$$/limits" | tr -s " " | cut -d " " -f 4)" >>"$FAKE_LOG"
		echo "fake archive"
		# A backup still running: its snapshot directory exists, the marker says so, and only a signal ends it.
		if [ -n "${FAKE_BACKUP_HANG:-}" ]; then
			mkdir "$DILLA_INSTALL_ROOT/var/lib/dillad/.backup-777"
			echo snapshot >"$DILLA_INSTALL_ROOT/var/lib/dillad/.backup-777/dilla.sqlite"
			: >"$FAKE_BACKUP_HANG"
			exec sleep 30
		fi
		# A call that starts while the backup runs.
		[ -z "${FAKE_CALL_STARTS:-}" ] || cp "$FAKE_CALL_STARTS" "$FAKE_ROOMS"
		# A crash leaves the snapshot directory; a failure dillad handles does not.
		case "${FAKE_BACKUP_SAYS:-}" in panic*) mkdir "$DILLA_INSTALL_ROOT/var/lib/dillad/.backup-778" ;; esac
		[ -z "${FAKE_BACKUP_FAIL:-}" ] || { echo "${FAKE_BACKUP_SAYS:-backup: injected failure}" >&2; exit "$FAKE_BACKUP_FAIL"; }
		;;
	*) echo "dillad backup: unexpected arguments $*" >&2; exit 2 ;;
	esac
	;;
migrate)
	# v1's highest migration is 16, v2's is 17. The database's version is in $FAKE_SCHEMA (16
	# when unset), as `dillad migrate status` prints it.
	sub="$1"
	shift
	target=16
	grep -q "^# fake dillad v2 for" "$0" && target=17
	current=16
	if [ -n "${FAKE_SCHEMA:-}" ] && [ -e "$FAKE_SCHEMA" ]; then current="$(cat "$FAKE_SCHEMA")"; fi
	case "$sub" in
	status)
		# A database that skipped a migration: the real dillad refuses to report it and says which.
		[ -z "${FAKE_STATUS_GAP:-}" ] || { echo "migrate status: missing migration 21 below the database's version 23: run dillad migrate down" >&2; exit 65; }
		echo "current $current, target $target" ;;
	down)
		to=""
		force=""
		for a in "$@"; do
			case "$a" in
			--to=*) to="${a#*=}" ;;
			--i-know-what-i-am-doing) force=1 ;;
			esac
		done
		[ -n "$force" ] || { echo "dillad migrate down: --i-know-what-i-am-doing is required" >&2; exit 64; }
		[ -z "${FAKE_DOWN_FAIL:-}" ] || { echo "migrate down --to=$to: failed" >&2; exit 70; }
		[ "$current" -le "$target" ] || { echo "migrate down: unknown migration $current" >&2; exit 70; }
		echo "$to" >"$FAKE_SCHEMA"
		echo "migrated to $to (target $target)"
		;;
	*) exit 64 ;;
	esac
	;;
*) exit 64 ;;
esac
FAKE
chmod 0755 "$FAKE"

# A release directory: the server and WASI assets under their release names, and SHA256SUMS.
# make_release DIR [BINARY]
make_release() {
	mkdir -p "$1"
	cp "${2:-$FAKE}" "$1/dillad-linux-amd64"
	cp "${2:-$FAKE}" "$1/dillad-linux-arm64"
	printf '\0asm fake core %s\n' "$1" >"$1/dilla_core_wasi.wasm"
	for arch in amd64 arm64; do
		printf 'fake dillabot %s\n' "$arch" >"$1/dillabot-linux-$arch"
		printf 'fake dilla-bot-core %s\n' "$arch" >"$1/dilla-bot-core-linux-$arch"
	done
	cp "$INSTALL" "$1/install.sh" 2>/dev/null || : >"$1/install.sh"
	(cd "$1" && sha256sum dillad-linux-amd64 dillad-linux-arm64 dilla_core_wasi.wasm dillabot-linux-amd64 dillabot-linux-arm64 \
		dilla-bot-core-linux-amd64 dilla-bot-core-linux-arm64 install.sh >SHA256SUMS)
}
# The supervised Bot must keep its pid under dilla.service this long, and may take this long to appear: no waiting here.
export DILLA_BOT_HEALTH_SECONDS=0 DILLA_BOT_START_SECONDS=0

REL="$TMP/release"
make_release "$REL"

# run NAME ARGS... : runs install.sh against a fresh root unless ROOT is set;
# leaves OUT, ERR and RC.
CASE=0
run() {
	CASE=$((CASE + 1))
	if [ -z "${KEEP_ROOT:-}" ]; then
		ROOT="$TMP/root$CASE"
		mkdir -p "$ROOT"
	fi
	: >"$LOG"
	RC=0
	env PATH="${EXTRA_PATH:+$EXTRA_PATH:}$STUBS:$PATH" DILLA_INSTALL_ROOT="$ROOT" FAKE_LOG="$LOG" \
		"${RUN_SHELL:-sh}" "${RUN_SCRIPT:-$INSTALL}" "$@" >"$TMP/out" 2>"$TMP/err" || RC=$?
	OUT="$(cat "$TMP/out")"
	ERR="$(cat "$TMP/err")"
}

mode_of() { stat -c %a "$1" 2>/dev/null || echo missing; }
has() { case "$1" in *"$2"*) return 0 ;; *) return 1 ;; esac }
# toml_get FILE TABLE KEY: the raw value text of KEY in [TABLE].
toml_get() {
	[ -f "$1" ] || return 0
	awk -v t="[$2]" -v k="$3" '
		{ line = $0; sub(/^[ \t]+/, "", line) }
		line ~ /^\[/ { inside = (line == t); next }
		inside && index(line, k " = ") == 1 { print substr(line, length(k) + 4); exit }
	' "$1"
}
expect_rc() { # NAME WANT
	if [ "$RC" -eq "$2" ]; then return 0; fi
	fail "$1" "exit status $RC, want $2" "stderr: $ERR"
	return 1
}
expect_refusal() { # NAME NEEDLE
	if [ "$RC" -eq 0 ]; then
		fail "$1" "install.sh exited 0, want a refusal" "stderr: $ERR"
	elif ! has "$ERR" "$2"; then
		fail "$1" "stderr does not say \"$2\"" "stderr: $ERR"
	elif [ -n "$OUT" ]; then
		fail "$1" "stdout = \"$OUT\", want nothing"
	else
		pass "$1"
	fi
}

PROXY_BASE="--behind-proxy --domain chat.example.org --listen 0.0.0.0:8080 --trusted-proxy 10.0.0.0/24 --trusted-proxy=10.0.1.7/32"
PROXY_ARGS="$PROXY_BASE --node-ip 203.0.113.10"
PUBLIC_ARGS="--public --domain chat.example.org --public-ip 203.0.113.10 --agree-tos"
URL="--release-url file://$REL"

# ------------------------------------------------------ argument parsing ----
run --help
if expect_rc "--help exits 0" 0 && has "$ERR$OUT" "usage: install.sh" && has "$ERR$OUT" "--behind-proxy" && has "$ERR$OUT" "--upgrade"; then
	pass "--help prints the usage"
else
	fail "--help prints the usage" "out: $OUT" "err: $ERR"
fi

run --domain chat.example.org
expect_refusal "no mode is refused" "--behind-proxy or --public"

# shellcheck disable=SC2086
run $PROXY_ARGS --public --public-ip 203.0.113.10 --agree-tos
expect_refusal "both modes are refused" "only one of"

run --bogus
expect_refusal "an unknown option is refused" "unknown option --bogus"

run --behind-proxy --domain
expect_refusal "a flag without its value is refused" "--domain needs a value"

run --behind-proxy --domain chat.example.org --trusted-proxy 10.0.0.0/24
expect_refusal "behind-proxy without --listen is refused" "--listen"

run --behind-proxy --domain chat.example.org --listen 0.0.0.0:8080
expect_refusal "behind-proxy without --trusted-proxy is refused" "--trusted-proxy"

run --behind-proxy --listen 0.0.0.0:8080 --trusted-proxy 10.0.0.0/24
expect_refusal "behind-proxy without --domain is refused" "--domain"

run --behind-proxy --domain chat.example.org --listen 8080 --trusted-proxy 10.0.0.0/24
expect_refusal "a --listen without a port is refused" "--listen"

run --behind-proxy --domain chat.example.org --listen 0.0.0.0:8080 --trusted-proxy "10.0.0.0/24'"
expect_refusal "a --trusted-proxy that is no CIDR is refused" "--trusted-proxy"

run --behind-proxy --domain "chat.example.org'" --listen 0.0.0.0:8080 --trusted-proxy 10.0.0.0/24
expect_refusal "a --domain with a quote is refused" "--domain"

run --public --domain chat.example.org --public-ip 203.0.113.10
expect_refusal "public without --agree-tos is refused" "--agree-tos"

run --public --domain chat.example.org --agree-tos
expect_refusal "public without --public-ip is refused" "--public-ip"

run --public --domain chat.example.org --public-ip 203.0.113.10 --agree-tos --listen 0.0.0.0:8080
expect_refusal "public with a behind-proxy flag is refused" "--listen"

# shellcheck disable=SC2086
run $PUBLIC_ARGS --udp-port 70000
expect_refusal "a --udp-port out of range is refused" "--udp-port"

# shellcheck disable=SC2086
run $PUBLIC_ARGS --version v1.2.3 --check-args
if expect_rc "--check-args accepts a valid public install" 0 && [ -z "$OUT" ] && [ "$ERR" = "arguments are valid; the release was not checked" ] && [ ! -e "$ROOT/usr" ] && [ ! -s "$LOG" ]; then
	pass "--check-args validates and touches nothing"
else
	fail "--check-args validates and touches nothing" "out: $OUT" "log: $(cat "$LOG")"
fi

# shellcheck disable=SC2086
STUB_UID=1000 run $PUBLIC_ARGS $URL
expect_refusal "a non-root run is refused" "as root"

# shellcheck disable=SC2086
STUB_ARCH=riscv64 run $PUBLIC_ARGS $URL
expect_refusal "an unsupported architecture is refused" "riscv64"

# ------------------------------------------------------------ checksums ----
BAD="$TMP/bad-release"
make_release "$BAD"
printf 'tampered' >>"$BAD/dillad-linux-amd64"
# shellcheck disable=SC2086
run $PUBLIC_ARGS --release-url "file://$BAD"
expect_refusal "a tampered binary is refused" "checksum"
if [ -e "$ROOT/usr/local/bin/dillad" ] || [ -e "$ROOT/var/lib/dillad" ] || has "$(cat "$LOG")" "init"; then
	fail "a checksum refusal installs nothing" "$(find "$ROOT" | sed -n '1,20p')"
else
	pass "a checksum refusal installs nothing"
fi

BADCORE="$TMP/bad-core"
make_release "$BADCORE"
printf 'x' >>"$BADCORE/dilla_core_wasi.wasm"
# shellcheck disable=SC2086
run $PUBLIC_ARGS --release-url "file://$BADCORE"
expect_refusal "a tampered core is refused" "checksum"

NOLINE="$TMP/no-line"
make_release "$NOLINE"
grep -v 'dilla_core_wasi.wasm' "$NOLINE/SHA256SUMS" >"$NOLINE/SHA256SUMS.new"
mv "$NOLINE/SHA256SUMS.new" "$NOLINE/SHA256SUMS"
# shellcheck disable=SC2086
run $PUBLIC_ARGS --release-url "file://$NOLINE"
expect_refusal "SHA256SUMS without a line for the core is refused" "dilla_core_wasi.wasm"

# shellcheck disable=SC2086
STUB_ARCH=aarch64 run $PUBLIC_ARGS --release-url "file://$TMP/nowhere"
expect_refusal "a release that cannot be fetched is refused" "download"

# Offline: local files checked against a SHA256SUMS they do not match.
# shellcheck disable=SC2086
run $PUBLIC_ARGS --binary "$BAD/dillad-linux-amd64" --core "$REL/dilla_core_wasi.wasm" --sums "$REL/SHA256SUMS" \
	--bot-binary "$REL/dillabot-linux-amd64" --bot-helper "$REL/dilla-bot-core-linux-amd64"
expect_refusal "an offline binary that does not match --sums is refused" "checksum"

# ------------------------------------------------- behind_proxy install ----
# check_bot_install prints a "|"-joined problem list for the Bot half of a fresh install, empty when it is right: the
# dillabot user (dillad in its group), /var/lib/dillabot 0700 dillabot with the runtime credential 0600 dillabot,
# root-owned binaries where [bot] expects them, [bot] enabled = true, the Bot checked under dilla.service, and no
# dillabot.service anywhere.
check_bot_install() {
	calls="$(cat "$LOG")"
	has "$calls" "useradd --system --user-group --no-create-home --home-dir /var/lib/dillabot --shell /usr/sbin/nologin dillabot" || printf '|no dillabot system user was created'
	has "$calls" "usermod -aG dillabot dillad" || printf '|dillad was not added to the dillabot group'
	has "$calls" "install -d -m 0700 -o dillabot -g dillabot $ROOT/var/lib/dillabot" || printf '|/var/lib/dillabot was not made 0700 dillabot:dillabot'
	[ "$(mode_of "$ROOT/var/lib/dillabot")" = 700 ] || printf '|/var/lib/dillabot mode %s, want 700' "$(mode_of "$ROOT/var/lib/dillabot")"
	cmp -s "$ROOT/usr/local/bin/dillabot" "$REL/dillabot-linux-amd64" || printf '|/usr/local/bin/dillabot is not the release Bot'
	cmp -s "$ROOT/usr/local/lib/dilla/dilla-bot-core" "$REL/dilla-bot-core-linux-amd64" || printf '|/usr/local/lib/dilla/dilla-bot-core is not the release helper'
	echo "$calls" | grep -q "^install -m 0755 -o root -g root .*/dillabot-linux-amd64 $ROOT/usr/local/bin/dillabot.new$" || printf '|dillabot was not installed root:root 0755'
	echo "$calls" | grep -q "^install -m 0755 -o root -g root .*/dilla-bot-core-linux-amd64 $ROOT/usr/local/lib/dilla/dilla-bot-core.new$" || printf '|dilla-bot-core was not installed root:root 0755'
	has "$calls" "install -d -m 0755 -o root -g root $ROOT/usr/local/lib/dilla" || printf '|/usr/local/lib/dilla was not made root:root 0755'
	has "$calls" "dillad admin bot-runtime create --config=$ROOT/etc/dilla/dilla.toml --out=" || printf '|no runtime credential was registered'
	[ "$(mode_of "$ROOT/var/lib/dillabot/runtime.token")" = 600 ] || printf '|runtime.token mode %s, want 600' "$(mode_of "$ROOT/var/lib/dillabot/runtime.token")"
	echo "$calls" | grep -q "^install -T -m 0600 -o dillabot -g dillabot .* $ROOT/var/lib/dillabot/runtime.token$" || printf '|runtime.token was not installed -T 0600 dillabot:dillabot'
	has "$ERR" "dbr_secret" && printf '|the runtime credential reached stderr'
	[ "$(toml_get "$ROOT/etc/dilla/dilla.toml" bot enabled)" = true ] || printf '|bot.enabled = %s, want true' "$(toml_get "$ROOT/etc/dilla/dilla.toml" bot enabled)"
	has "$ERR" "the Bot runs under dilla.service as dillabot (pid 4001), holding no capabilities" || printf '|the Bot was not checked under dilla.service'
	# Fresh install has no dillabot.service.
	[ ! -e "$ROOT/etc/systemd/system/dillabot.service" ] || printf '|a dillabot.service was installed'
	[ ! -e "$ROOT/etc/dillabot" ] || printf '|/etc/dillabot was created'
	has "$calls" "systemctl enable --now dillabot" && printf '|dillabot.service was enabled'
	return 0
}

check_common_install() { # NAME
	name="$1"
	problems=""
	[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
	[ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] || problems="$problems|stdout = \"$OUT\", want exactly the invite link"
	has "$ERR" "SECRETINVITECODE" && problems="$problems|the invite code reached stderr"
	has "$ERR" "secret-turn-" && problems="$problems|the TURN secret reached stderr"
	has "$ERR" "secret-livekit-" && problems="$problems|the LiveKit secret reached stderr"
	cmp -s "$ROOT/usr/local/bin/dillad" "$FAKE" || problems="$problems|/usr/local/bin/dillad is not the release binary"
	cmp -s "$ROOT/usr/local/bin/dilla_core_wasi.wasm" "$REL/dilla_core_wasi.wasm" || problems="$problems|the core is not beside the binary"
	cmp -s "$ROOT/etc/systemd/system/dilla.service" "$UNIT" || problems="$problems|the installed unit differs from deploy/dilla.service"
	cmp -s "$ROOT/etc/systemd/system/dilla-media.service" "$MEDIA_UNIT" || problems="$problems|the media unit differs from deploy/dilla-media.service"
	has "$(cat "$MEDIA_UNIT")" "PartOf=dilla.service" || problems="$problems|deploy/dilla-media.service lacks PartOf=dilla.service"
	has "$(cat "$ROOT/etc/systemd/system/dilla-media.service")" "PartOf=dilla.service" || problems="$problems|the media unit install.sh wrote lacks PartOf=dilla.service"
	[ "$(mode_of "$ROOT/etc/dilla/dilla.toml")" = 640 ] || problems="$problems|dilla.toml mode $(mode_of "$ROOT/etc/dilla/dilla.toml"), want 640"
	[ "$(mode_of "$ROOT/var/lib/dillad")" = 700 ] || problems="$problems|/var/lib/dillad mode $(mode_of "$ROOT/var/lib/dillad"), want 700"
	[ "$(mode_of "$ROOT/usr/local/bin/dillad")" = 755 ] || problems="$problems|dillad mode $(mode_of "$ROOT/usr/local/bin/dillad"), want 755"
	[ ! -e "$ROOT/var/lib/dillad/dilla.toml" ] || problems="$problems|init's dilla.toml was left in the data directory"
	# Every file under the data directory is owner-only whatever the umask (R17), each offender named.
	for offender in $(find "$ROOT/var/lib/dillad" -type f ! -perm 0600 2>/dev/null); do
		problems="$problems|$offender mode $(mode_of "$offender"), want 600"
	done
	for offender in $(find "$ROOT/var/lib/dillad" -type d ! -perm 0700 2>/dev/null); do
		problems="$problems|$offender mode $(mode_of "$offender"), want 700"
	done
	calls="$(cat "$LOG")"
	has "$calls" "useradd --system --user-group --no-create-home --home-dir /var/lib/dillad --shell /usr/sbin/nologin dillad" || problems="$problems|no dillad system user was created"
	has "$calls" "chown root:dillad $ROOT/etc/dilla/dilla.toml" || problems="$problems|dilla.toml is not root:dillad"
	has "$calls" "chown -R dillad:dillad $ROOT/var/lib/dillad" || problems="$problems|the data directory is not dillad's"
	has "$calls" "systemctl daemon-reload" || problems="$problems|no daemon-reload"
	has "$calls" "systemctl enable --now dilla" || problems="$problems|the service was not enabled and started"
	has "$calls" "systemctl enable --now dilla-media" || problems="$problems|the media service was not enabled and started"
	has "$calls" "doctor --config=$ROOT/etc/dilla/dilla.toml" || problems="$problems|doctor did not run against /etc/dilla/dilla.toml"
	has "$calls" "apt-get" && problems="$problems|apt-get ran although curl and ca-certificates were present"
	# Bot v2 task 24: the Bot ships with dillad and runs as its supervised child.
	problems="$problems$(check_bot_install)"
	if [ -z "$problems" ]; then pass "$name"; else
		old_ifs="$IFS"
		IFS='|'
		# shellcheck disable=SC2086
		fail "$name" $problems
		IFS="$old_ifs"
	fi
}

# The CA bundle the apt check looks for, so no package is installed.
seed_root() {
	CASE=$((CASE + 1))
	ROOT="$TMP/root$CASE"
	mkdir -p "$ROOT/etc/ssl/certs"
	echo bundle >"$ROOT/etc/ssl/certs/ca-certificates.crt"
}

seed_root
# shellcheck disable=SC2086
KEEP_ROOT=1 run $PROXY_ARGS --public-ip 203.0.113.10 --udp-port 7999 $URL
check_common_install "a behind-proxy install prints only the link and installs per §3"
T="$ROOT/etc/dilla/dilla.toml"
want_toml() { # TABLE KEY WANT
	got="$(toml_get "$T" "$1" "$2")"
	if [ "$got" = "$3" ]; then return 0; fi
	TOML_PROBLEMS="$TOML_PROBLEMS|$1.$2 = $got, want $3"
}
TOML_PROBLEMS=""
want_toml tls mode "'behind_proxy'"
want_toml tls agreed false
want_toml server plain_listen "'0.0.0.0:8080'"
want_toml server trusted_proxy_cidrs "['10.0.0.0/24', '10.0.1.7/32']"
want_toml server listen "':443'"
want_toml turn enabled false
want_toml livekit udp_port 7999
want_toml livekit mode "'sidecar'"
want_toml livekit node_ip "'203.0.113.10'"
want_toml instance public_ip "'203.0.113.10'"
want_toml instance domain "'chat.example.org'"
if [ -z "$TOML_PROBLEMS" ]; then pass "behind-proxy: dilla.toml carries the mode's keys"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "behind-proxy: dilla.toml carries the mode's keys" $TOML_PROBLEMS
	IFS='
'
fi
if has "$ERR" "Pangolin" && has "$ERR" "SSO" && has "$ERR" "WebSocket" && has "$ERR" "7999/udp"; then
	pass "behind-proxy: the Pangolin next steps are printed"
else
	fail "behind-proxy: the Pangolin next steps are printed" "stderr: $ERR"
fi

# Re-run without --upgrade: refused, nothing touched.
cp "$T" "$TMP/toml.before" 2>/dev/null || : >"$TMP/toml.before"
# shellcheck disable=SC2086
KEEP_ROOT=1 run $PROXY_ARGS $URL
expect_refusal "a second install over an instance is refused" "--upgrade"
if cmp -s "$T" "$TMP/toml.before" && ! has "$(cat "$LOG")" "init"; then
	pass "the refused re-run left the config alone and ran no init"
else
	fail "the refused re-run left the config alone and ran no init" "log: $(cat "$LOG")"
fi

# --upgrade: new binary and core, config and data untouched, no init.
NEW="$TMP/new-release"
sed 's/^# fake dillad for/# fake dillad v2 for/' "$FAKE" >"$TMP/fake-v2"
chmod 0755 "$TMP/fake-v2"
make_release "$NEW" "$TMP/fake-v2"
ls -la "$ROOT/var/lib/dillad" >"$TMP/data.before" 2>&1 || :
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC: $ERR"
[ -z "$OUT" ] || problems="$problems|stdout = \"$OUT\", want nothing on an upgrade"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" || problems="$problems|the binary was not replaced"
cmp -s "$ROOT/usr/local/bin/dilla_core_wasi.wasm" "$NEW/dilla_core_wasi.wasm" || problems="$problems|the core was not replaced"
cmp -s "$T" "$TMP/toml.before" || problems="$problems|the upgrade changed dilla.toml"
ls -la "$ROOT/var/lib/dillad" >"$TMP/data.after" 2>&1 || :
cmp -s "$TMP/data.before" "$TMP/data.after" || problems="$problems|the upgrade changed the data directory"
has "$(cat "$LOG")" "dillad init" && problems="$problems|the upgrade ran init"
has "$(cat "$LOG")" "systemctl restart dilla" || problems="$problems|the upgrade did not restart dilla"
has "$(cat "$LOG")" "systemctl restart dilla-media" || problems="$problems|the upgrade did not restart media"
has "$(cat "$LOG")" "doctor --config=" || problems="$problems|the upgrade did not run doctor"
if [ -z "$problems" ]; then pass "--upgrade replaces only the binary and the core, restarts and runs doctor"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade replaces only the binary and the core, restarts and runs doctor" $problems
	IFS='
'
fi

# Upgrade leftovers (Jonas 2026-11-30): a successful upgrade removes only the old staging directories install.sh's own
# naming marks (dilla-install.<ten letters or digits>, older than an hour, a real directory of this user) and logs each
# with its size. It keeps exactly one rollback set (*.prev, the pair this run replaced), and never touches a backup, a
# *.tar.gz, another installer's staging directory, a fresh one, a symlink or anything else.
STAGE="$TMP/staging"
mkdir -p "$STAGE" "$TMP/link-target"
old() { touch -d '3 hours ago' "$@"; }
mkdir "$STAGE/dilla-install.Old0000001" "$STAGE/dilla-install.Fresh00002" "$STAGE/dilla-install-bot.Old0000003" \
	"$STAGE/tmp.Old0000004" "$STAGE/dilla-install.short"
head -c 3072 /dev/zero >"$STAGE/dilla-install.Old0000001/dillad-linux-amd64"
for d in "$STAGE/dilla-install-bot.Old0000003" "$STAGE/tmp.Old0000004" "$STAGE/dilla-install.short" "$TMP/link-target"; do
	printf 'keep\n' >"$d/file"
done
printf 'keep\n' >"$STAGE/dilla-install.Fresh00002/file"
ln -s "$TMP/link-target" "$STAGE/dilla-install.Link000005"
printf 'old backup\n' >"$STAGE/dilla-install.bak.tar.gz"
B="$ROOT/var/backups"
mkdir -p "$B/dilla/bot-upgrade-20200101T000000Z" "$B/dillad"
printf 'previous dillabot\n' >"$B/dilla/bot-upgrade-20200101T000000Z/prev-dillabot"
printf 'tarball\n' >"$B/dilla/dilla-20200101.tar.gz"
printf 'tarball\n' >"$B/dillad/dillad-20200101.tar.gz"
printf 'operator copy\n' >"$ROOT/usr/local/bin/dillad.prev.keep"
old -h "$STAGE"/* "$STAGE/dilla-install.Old0000001/dillad-linux-amd64" "$TMP/link-target"
touch "$STAGE/dilla-install.Fresh00002"
old "$B/dilla/bot-upgrade-20200101T000000Z/prev-dillabot" "$B/dilla/dilla-20200101.tar.gz" "$B/dillad/dillad-20200101.tar.gz" \
	"$ROOT/usr/local/bin/dillad.prev.keep"
(cd "$ROOT" && find var/backups usr/local/bin/dillad.prev.keep -type f ! -name 'pre-upgrade-*' -exec sha256sum {} + | LC_ALL=C sort) >"$TMP/kept.before"
cp "$ROOT/usr/local/bin/dillad" "$TMP/dillad.before-second"
cp "$ROOT/usr/local/bin/dilla_core_wasi.wasm" "$TMP/core.before-second"
TMPDIR="$STAGE" KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|upgrade exited $RC: $ERR"
[ ! -e "$STAGE/dilla-install.Old0000001" ] || problems="$problems|the old staging directory was kept"
has "$ERR" "removed the staging directory $STAGE/dilla-install.Old0000001 (" || problems="$problems|the removal was not logged with its path"
has "$ERR" " KiB) an interrupted run left behind" || problems="$problems|the removal was not logged with its size"
for kept in dilla-install.Fresh00002/file dilla-install-bot.Old0000003/file tmp.Old0000004/file dilla-install.short/file dilla-install.bak.tar.gz; do
	[ -f "$STAGE/$kept" ] || problems="$problems|$kept was removed"
done
[ -L "$STAGE/dilla-install.Link000005" ] && [ -f "$TMP/link-target/file" ] || problems="$problems|the symlinked staging name or its target was removed"
[ "$(grep -c 'removed the staging directory' "$TMP/err")" -eq 1 ] || problems="$problems|more than one removal was logged: $ERR"
# This run's own staging directory went with its EXIT trap; nothing else of its naming is new.
[ "$(find "$STAGE" -maxdepth 1 -type d -name 'dilla-install.??????????' | wc -l)" -eq 1 ] || problems="$problems|staging left: $(find "$STAGE" -mindepth 1 -maxdepth 1 -printf '%f ')"
(cd "$ROOT" && find var/backups usr/local/bin/dillad.prev.keep -type f ! -name 'pre-upgrade-*' -exec sha256sum {} + | LC_ALL=C sort) >"$TMP/kept.after"
cmp -s "$TMP/kept.before" "$TMP/kept.after" || problems="$problems|a backup, a tarball or the operator's copy changed: $(diff "$TMP/kept.before" "$TMP/kept.after" | tr '\n' ' ')"
cmp -s "$ROOT/usr/local/bin/dillad.prev" "$TMP/dillad.before-second" || problems="$problems|dillad.prev is not the binary this upgrade replaced"
cmp -s "$ROOT/usr/local/bin/dilla_core_wasi.wasm.prev" "$TMP/core.before-second" || problems="$problems|the core's .prev is not the core this upgrade replaced"
prevs="$(find "$ROOT/usr/local/bin" -maxdepth 1 -name '*.prev' -printf '%f\n' | LC_ALL=C sort | tr '\n' ' ')"
[ "$prevs" = "dilla_core_wasi.wasm.prev dillad.prev " ] || problems="$problems|rollback copies: \"$prevs\", want one set"
if [ -z "$problems" ]; then pass "an upgrade removes only its own old staging directories and keeps one rollback set and every backup"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "an upgrade removes only its own old staging directories and keeps one rollback set and every backup" $problems
	IFS='
'
fi

# A trailing slash on TMPDIR must not make this run's own staging directory look like another run's: it is told apart
# by identity, not by the spelling of its path. The find stub says every directory is old, so only the self-skip
# (not the age check) protects it.
printf '#!/bin/sh\ncase "$*" in *"-mmin +60"*) printf "%%s\\n" "$1" ;; *) PATH=/usr/bin:/bin exec find "$@" ;; esac\n' >"$STUBS/find"
chmod 0755 "$STUBS/find"
rm -rf "$STAGE"
mkdir -p "$STAGE"
TMPDIR="$STAGE/" KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
rm -f "$STUBS/find"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|upgrade exited $RC: $ERR"
has "$ERR" "removed the staging directory" && problems="$problems|this run's own staging directory was removed: $ERR"
if [ -z "$problems" ]; then pass "an interrupted run's own staging directory survives a trailing-slash TMPDIR"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "an interrupted run's own staging directory survives a trailing-slash TMPDIR" $problems
	IFS='
'
fi
# prune_staging fails closed: when `[ a -ef b ]` cannot answer (status 2, as in a shell without -ef), every entry is
# skipped, this run's own directory and the old leftovers alike. `[` is overridden in bash (not in posix mode).
FC="$TMP/failclosed"
mkdir -p "$FC/p"
mkdir "$FC/p/PFX.Old0000001" "$FC/p/PFX.Own0000002"
touch -d "3 hours ago" "$FC/p/PFX.Old0000001" "$FC/p/PFX.Own0000002"
sed -n '/^prune_staging() {/,/^}/p' "$INSTALL" | sed 's/\$STAGING_PREFIX/PFX/g' >"$FC/prune.sh"
fc_run() {
	TMPDIR="$FC/p" WORK="$FC/p/PFX.Own0000002" FC_BREAK="$1" bash -c '
		log() { :; }
		[ "$FC_BREAK" = 1 ] && { function [ { for a in "$@"; do if command test "$a" = -ef; then return 2; fi; done; command "[" "$@"; }; }
		. "$1"
		prune_staging' sh "$FC/prune.sh"
}
fc_run 1 || fail "prune_staging failed closed with an error: it returned $?"
[ -d "$FC/p/PFX.Old0000001" ] || fail "prune_staging removed a staging directory when -ef could not answer"
[ -d "$FC/p/PFX.Own0000002" ] || fail "prune_staging removed the run's own directory when -ef could not answer"
fc_run 0
[ ! -d "$FC/p/PFX.Old0000001" ] || fail "prune_staging's fail-closed check never lets an old leftover go even when -ef answers"
rm -rf "$FC"
pass "prune_staging skips every entry when -ef cannot answer"
rm -rf "$STAGE" "$TMP/link-target" "$B" "$ROOT/usr/local/bin/dillad.prev.keep"

# The live-call preflight: --upgrade asks `dillad media --rooms` as the service user, just before
# it changes anything. The target release differs from the installed one, so "untouched" is visible.
printf 'room-a\t2 participants\n  alice\n  bob\nroom-b\t0 participants\nroom-c\t1 participants\n  carol\n' >"$TMP/rooms.live"
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-preflight"
cp "$ROOT/etc/dilla/dilla.toml" "$TMP/toml.pre-preflight"
untouched() { # prints a problem list, empty when nothing was touched
	cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-preflight" || printf '|the binary was replaced'
	cmp -s "$ROOT/etc/dilla/dilla.toml" "$TMP/toml.pre-preflight" || printf '|dilla.toml changed'
	# Asking whether dilla-media runs (systemctl is-active) changes nothing; any other systemctl call does.
	grep systemctl "$LOG" | grep -vq '^systemctl is-active' && printf '|systemctl ran: %s' "$(grep systemctl "$LOG" | tr '\n' ';')"
	has "$(cat "$LOG")" "migrate down" && printf '|migrate ran'
	return 0
}
FAKE_ROOMS="$TMP/rooms.live" KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
problems="$(untouched)"
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a refusal"
has "$ERR" "room-a" && has "$ERR" "2 participants" && has "$ERR" "room-c" && has "$ERR" "1 participants" || problems="$problems|the rooms and counts are not listed"
has "$ERR" "room-b" && problems="$problems|an empty room is listed"
has "$ERR" "alice" && problems="$problems|identities are listed"
has "$ERR" "--yes" || problems="$problems|the override is not named"
has "$(cat "$LOG")" "runuser -u dillad -- $ROOT/usr/local/bin/dillad media --rooms --config=" || problems="$problems|media --rooms did not run as the service user: $(cat "$LOG")"
[ -z "$OUT" ] || problems="$problems|stdout = \"$OUT\", want nothing"
if [ -z "$problems" ]; then pass "--upgrade with live rooms refuses and touches nothing"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade with live rooms refuses and touches nothing" $problems
	IFS='
'
fi

FAKE_ROOMS_FAIL=1 KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
problems="$(untouched)"
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a refusal"
has "$ERR" "could not list the live rooms" || problems="$problems|the failure is not named: $ERR"
if [ -z "$problems" ]; then pass "--upgrade refuses when the live-room check itself fails"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade refuses when the live-room check itself fails" $problems
	IFS='
'
fi

FAKE_ROOMS_FAIL=1 KEEP_ROOT=1 run --upgrade --yes --release-url "file://$REL"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC: $ERR"
has "$ERR" "warning" && has "$ERR" "--yes" || problems="$problems|no warning about the override"
cmp -s "$ROOT/usr/local/bin/dillad" "$FAKE" || problems="$problems|the binary was not replaced"
if [ -z "$problems" ]; then pass "--upgrade --yes proceeds when the live-room check fails, with a warning"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade --yes proceeds when the live-room check fails, with a warning" $problems
	IFS='
'
fi

# Final review I1: the rollback stops dilla first, which stops dilla-media (PartOf), so `media --rooms` cannot answer.
# A stopped media service has no rooms, so there are no live calls: the upgrade says so and proceeds without --yes.
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
STUB_MEDIA_INACTIVE=1 FAKE_ROOMS_FAIL=1 KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC: $ERR"
has "$(cat "$LOG")" "systemctl is-active --quiet dilla-media" || problems="$problems|dilla-media's state was not asked: $(cat "$LOG")"
has "$(cat "$LOG")" "media --rooms" && problems="$problems|media --rooms ran although dilla-media is stopped"
has "$ERR" "dilla-media is not running" || problems="$problems|the reason is not said: $ERR"
has "$ERR" "warning" && problems="$problems|a warning although nothing was overridden"
cmp -s "$ROOT/usr/local/bin/dillad" "$FAKE" || problems="$problems|the binary was not replaced"
if [ -z "$problems" ]; then pass "--upgrade proceeds without --yes when dilla-media is stopped (no live calls)"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade proceeds without --yes when dilla-media is stopped (no live calls)" $problems
	IFS='
'
fi

# Back on the newer release for the cases below.
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-preflight"
cp "$ROOT/etc/dilla/dilla.toml" "$TMP/toml.pre-preflight"
FAKE_ROOMS="$TMP/rooms.live" KEEP_ROOT=1 run --upgrade --yes --release-url "file://$REL"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC: $ERR"
has "$ERR" "warning" && has "$ERR" "live calls" && has "$ERR" "--yes" || problems="$problems|no warning about the override: $ERR"
cmp -s "$ROOT/usr/local/bin/dillad" "$FAKE" || problems="$problems|the binary was not replaced"
has "$(cat "$LOG")" "systemctl restart dilla" || problems="$problems|dilla was not restarted"
if [ -z "$problems" ]; then pass "--upgrade --yes proceeds over live rooms, with a warning"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade --yes proceeds over live rooms, with a warning" $problems
	IFS='
'
fi

KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC: $ERR"
has "$(cat "$LOG")" "media --rooms" || problems="$problems|the rooms were not asked"
has "$ERR" "warning" && problems="$problems|a warning with no live rooms"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" || problems="$problems|the binary was not replaced"
if [ -z "$problems" ]; then pass "--upgrade with no live rooms proceeds"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "--upgrade with no live rooms proceeds" $problems
	IFS='
'
fi

# --upgrade against a tampered release: refused, the running binary stays.
KEEP_ROOT=1 run --upgrade --release-url "file://$BAD"
expect_refusal "--upgrade from a tampered release is refused" "checksum"
if cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" && ! has "$(cat "$LOG")" "restart"; then
	pass "a refused upgrade keeps the installed binary"
else
	fail "a refused upgrade keeps the installed binary"
fi

KEEP_ROOT=1 run --upgrade --domain chat.example.org $URL
expect_refusal "--upgrade with a mode flag is refused" "--upgrade"

run --upgrade $URL
expect_refusal "--upgrade with no instance is refused" "no instance"

run --yes $PROXY_ARGS $URL
expect_refusal "--yes without --upgrade is refused" "--yes is for --upgrade"

# An instance from the old all-in-one release is migrated once. The old process
# releases the UDP port before the sidecar starts, and the previous config stays
# beside the new one for rollback.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
MIGRATING_CONF="$ROOT/etc/dilla/dilla.toml"
sed -i "s/^  mode = 'sidecar'$/  mode = 'in_process'/" "$MIGRATING_CONF"
sed -i "s/^  mode = 'in_process'$/  mode = 'in_process' # local SFU/" "$MIGRATING_CONF"
KEEP_ROOT=1 run --upgrade --yes --release-url "file://$NEW"
calls="$(cat "$LOG")"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|upgrade exited $RC: $ERR"
[ "$(toml_get "$MIGRATING_CONF" livekit mode)" = "'sidecar'" ] || problems="$problems|livekit.mode was not migrated"
[ "$(toml_get "$MIGRATING_CONF.prev" livekit mode)" = "'in_process' # local SFU" ] || problems="$problems|the old config was not saved"
has "$calls" "systemctl stop dilla" || problems="$problems|the old SFU was not stopped"
has "$calls" "systemctl enable --now dilla-media" || problems="$problems|the sidecar was not started"
has "$calls" "systemctl restart dilla" || problems="$problems|the API was not restarted"
if [ -z "$problems" ]; then pass "an all-in-one install migrates to the sidecar on upgrade"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "an all-in-one install migrates to the sidecar on upgrade" $problems
	IFS='
'
fi

# An installed database that skipped a migration: the upgrade changes nothing, and the operator
# sees dillad's own words (which migration is missing), not only the generic line.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
FAKE_STATUS_GAP=1 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|the upgrade unexpectedly succeeded"
has "$ERR" "missing migration 21" || problems="$problems|dillad's missing-migration text did not reach the operator"
has "$ERR" "nothing was changed" || problems="$problems|the upgrade did not say nothing was changed"
if [ -z "$problems" ]; then pass "an upgrade of a database with a skipped migration shows dillad's reason"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "an upgrade of a database with a skipped migration shows dillad's reason" $problems "stderr: $ERR"
	IFS='
'
fi

# If the new API fails after that migration, it must restore the old config and
# stop the new media service before starting the old combined process again.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
MIGRATING_CONF="$ROOT/etc/dilla/dilla.toml"
sed -i "s/^  mode = 'sidecar'$/  mode = 'in_process'/" "$MIGRATING_CONF"
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-migration"
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" STUB_FAIL_V2=1 KEEP_ROOT=1 run --upgrade --yes --release-url "file://$NEW"
calls="$(cat "$LOG")"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|upgrade unexpectedly succeeded"
[ "$(toml_get "$MIGRATING_CONF" livekit mode)" = "'in_process'" ] || problems="$problems|the old mode was not restored"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-migration" || problems="$problems|the old binary was not restored"
has "$calls" "systemctl disable --now dilla-media" || problems="$problems|the sidecar was not stopped and disabled"
has "$calls" "systemctl restart dilla" || problems="$problems|the combined process was not restarted"
has "$ERR" "the previous release is running" || problems="$problems|the previous release did not restart"
if [ -z "$problems" ]; then pass "failed first migration restores the old combined service"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "failed first migration restores the old combined service" $problems
	IFS='
'
fi

# A Type=simple service start can succeed before LiveKit binds. Its authenticated
# probe must fail the upgrade and restore the previous combined service.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
MIGRATING_CONF="$ROOT/etc/dilla/dilla.toml"
sed -i "s/^  mode = 'sidecar'$/  mode = 'in_process'/" "$MIGRATING_CONF"
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-probe"
FAKE_MEDIA_PROBE_FAIL=1 KEEP_ROOT=1 run --upgrade --yes --release-url "file://$NEW"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|upgrade unexpectedly succeeded"
[ "$(toml_get "$MIGRATING_CONF" livekit mode)" = "'in_process'" ] || problems="$problems|old mode was not restored"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-probe" || problems="$problems|old binary was not restored"
has "$(cat "$LOG")" "media --probe" || problems="$problems|media readiness was not checked"
has "$(cat "$LOG")" "systemctl disable --now dilla-media" || problems="$problems|failed media was not disabled"
if [ -z "$problems" ]; then pass "first migration rolls back when media never becomes ready"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "first migration rolls back when media never becomes ready" $problems
	IFS='
'
fi

# ------------------------------------------------------- public install ----
seed_root
# shellcheck disable=SC2086
KEEP_ROOT=1 run $PUBLIC_ARGS --node-ip 203.0.113.20 $URL
check_common_install "a public install prints only the link and installs per §3"
T="$ROOT/etc/dilla/dilla.toml"
TOML_PROBLEMS=""
want_toml tls mode "'acme_tls_alpn'"
want_toml tls agreed true
want_toml server trusted_proxy_cidrs "[]"
want_toml turn enabled true
want_toml livekit udp_port 7882
want_toml livekit node_ip "'203.0.113.20'"
want_toml instance public_ip "'203.0.113.10'"
if [ -z "$TOML_PROBLEMS" ]; then pass "public: dilla.toml keeps acme_tls_alpn and takes --node-ip"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "public: dilla.toml keeps acme_tls_alpn and takes --node-ip" $TOML_PROBLEMS
	IFS='
'
fi
problems="$(check_bot_install)"
if [ -z "$problems" ]; then pass "fresh install has no dillabot.service: dillad supervises the Bot"; else
	IFS='|'
	# shellcheck disable=SC2086
	fail "fresh install has no dillabot.service: dillad supervises the Bot" $problems
	IFS='
'
fi

# Bot v2 task 24: the Bot must hold no capability once dillad started it as dillabot (the keeper's non-root chain).
# A Bot with a bounding set, or none at all, fails the install; the link is still printed once.
for bot in caps none; do
	seed_root
	# shellcheck disable=SC2086
	STUB_BOT="$bot" KEEP_ROOT=1 run $PUBLIC_ARGS $URL
	case "$bot" in
	caps) want="RED bot: the Bot (pid 4001) holds capabilities: CapBnd=00000000000000c0; it must hold none" ;;
	none) want="no Bot process runs under dilla.service" ;;
	esac
	# The Bot is turned off and dilla restarted without it, so a Bot that may hold capabilities is not left running.
	if [ "$RC" -ne 0 ] && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] && has "$ERR" "$want" &&
		[ "$(toml_get "$ROOT/etc/dilla/dilla.toml" bot enabled)" = false ] && has "$(cat "$LOG")" "systemctl restart dilla" &&
		has "$ERR" "turned the Bot off ([bot] enabled = false) and restarted dilla"; then
		pass "a fresh install whose Bot check fails ($bot) fails, and still prints the link"
	else
		fail "a fresh install whose Bot check fails ($bot) fails, and still prints the link" "rc $RC" "out: $OUT" "stderr: $ERR"
	fi
done

# Local Bot assets without --sums are refused like dillad's.
# shellcheck disable=SC2086
run $PUBLIC_ARGS $URL --bot-binary "$REL/dillabot-linux-amd64"
expect_refusal "a local --bot-binary without --sums is refused" "--sums"

# behind-proxy without --public-ip or --node-ip is refused (M3) ...
run $PROXY_BASE $URL
expect_refusal "behind-proxy without --public-ip, --node-ip or --no-media-ip is refused" "--node-ip"

# ... unless --no-media-ip says so: no address in the file, and a warning.
seed_root
KEEP_ROOT=1 run $PROXY_BASE --no-media-ip $URL
T="$ROOT/etc/dilla/dilla.toml"
TOML_PROBLEMS=""
want_toml instance public_ip "''"
want_toml livekit node_ip "''"
if [ "$RC" -eq 0 ] && [ -z "$TOML_PROBLEMS" ] && has "$ERR" "livekit.node_ip"; then
	pass "behind-proxy without an address leaves node_ip empty and says so"
else
	fail "behind-proxy without an address leaves node_ip empty and says so" "rc $RC" "$TOML_PROBLEMS" "stderr: $ERR"
fi

# ------------------------------------------------------- doctor results ----
printf 'OK    config       parsed and validated\nFAIL  clock        no peer answered\nFAIL  certificate  no certificate for chat.example.org yet\nFAIL  turn         dial tls://chat.example.org:443: no such host\nWARN  udp          not probed\n' >"$TMP/doctor-net"
seed_root
# shellcheck disable=SC2086
FAKE_DOCTOR="$TMP/doctor-net" FAKE_DOCTOR_EXIT=69 KEEP_ROOT=1 run $PUBLIC_ARGS $URL
if [ "$RC" -eq 0 ] && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] && has "$ERR" "FAIL  certificate" && has "$ERR" "until DNS"; then
	pass "doctor failing only on DNS and network legs does not fail the install, and shows them"
else
	fail "doctor failing only on DNS and network legs does not fail the install, and shows them" "rc $RC" "out: $OUT" "stderr: $ERR"
fi

printf 'OK    config       parsed and validated\nFAIL  wasi         dilla_core_wasi.wasm: bad magic\nWARN  udp          not probed\n' >"$TMP/doctor-wasi"
seed_root
# shellcheck disable=SC2086
FAKE_DOCTOR="$TMP/doctor-wasi" FAKE_DOCTOR_EXIT=69 KEEP_ROOT=1 run $PUBLIC_ARGS $URL
if [ "$RC" -ne 0 ] && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] && has "$ERR" "FAIL  wasi"; then
	pass "doctor failing on the install itself fails it, and the link is still printed once"
else
	fail "doctor failing on the install itself fails it, and the link is still printed once" "rc $RC" "out: $OUT" "stderr: $ERR"
fi

seed_root
# shellcheck disable=SC2086
STUB_SYSTEMCTL_FAIL=1 KEEP_ROOT=1 run $PUBLIC_ARGS $URL
if [ "$RC" -ne 0 ] && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] && has "$ERR" "journalctl"; then
	pass "a service that does not start fails the install and still prints the link"
else
	fail "a service that does not start fails the install and still prints the link" "rc $RC" "out: $OUT" "stderr: $ERR"
fi

# ------------------------------------------------- packages and offline ----
# No CA bundle in the root: apt installs ca-certificates, and only that.
# shellcheck disable=SC2086
run $PUBLIC_ARGS $URL
calls="$(cat "$LOG")"
if has "$calls" "apt-get install -y --no-install-recommends ca-certificates" && ! has "$calls" "install -y --no-install-recommends curl"; then
	pass "only the missing package is installed"
else
	fail "only the missing package is installed" "log: $calls"
fi

# Offline with --sums: no download, no apt.
seed_root
# shellcheck disable=SC2086
KEEP_ROOT=1 run $PUBLIC_ARGS --binary "$REL/dillad-linux-amd64" --core "$REL/dilla_core_wasi.wasm" --sums "$REL/SHA256SUMS" --release-url "file://$TMP/nowhere" \
	--bot-binary "$REL/dillabot-linux-amd64" --bot-helper "$REL/dilla-bot-core-linux-amd64"
if [ "$RC" -eq 0 ] && cmp -s "$ROOT/usr/local/bin/dillad" "$FAKE" && cmp -s "$ROOT/usr/local/bin/dillabot" "$REL/dillabot-linux-amd64" && ! has "$(cat "$LOG")" "apt-get"; then
	pass "an offline install with --sums needs no network"
else
	fail "an offline install with --sums needs no network" "rc $RC" "stderr: $ERR"
fi

# ------------------------------------------- security review, 2026-10-14 ----
# C1: a downloaded SHA256SUMS that is empty must refuse, never fall back to "unverified".
EMPTY="$TMP/empty-sums"
make_release "$EMPTY"
: >"$EMPTY/SHA256SUMS"
run $PUBLIC_ARGS --release-url "file://$EMPTY"
expect_refusal "an empty downloaded SHA256SUMS is refused" "SHA256SUMS"
if [ -e "$ROOT/usr" ] || [ -e "$ROOT/var/lib/dillad" ]; then
	fail "an empty SHA256SUMS installs nothing" "$(find "$ROOT" | sed -n '1,10p')"
else
	pass "an empty SHA256SUMS installs nothing"
fi

# C1: one local file plus one download, no --sums: the download is still checked.
MIXED="$TMP/mixed"
make_release "$MIXED"
printf 'x' >>"$MIXED/dilla_core_wasi.wasm"
run $PUBLIC_ARGS --binary "$REL/dillad-linux-amd64" --insecure-skip-verify --release-url "file://$MIXED"
expect_refusal "a downloaded core is checked even when the binary is local" "checksum"

# I1: no "latest". An unstamped copy (the one in git) needs --version or --release-url.
if [ "$(grep -c '^DILLA_RELEASE_TAG=""$' "$INSTALL")" = 1 ]; then
	pass "install.sh carries exactly one DILLA_RELEASE_TAG placeholder for server-release.yml to stamp"
else
	fail "install.sh carries exactly one DILLA_RELEASE_TAG placeholder for server-release.yml to stamp"
fi
run $PUBLIC_ARGS
expect_refusal "an unstamped install.sh without --version or --release-url is refused" "--version"
run $PUBLIC_ARGS --version latest
expect_refusal "--version latest is refused" "--version"

# A curl that records the URL it was asked for and fails, so nothing leaves the box.
CURLSTUB="$TMP/curlstub"
mkdir -p "$CURLSTUB"
printf '#!/bin/sh\nfor a in "$@"; do last="$a"; done\necho "curl $last" >>"%s"\nexit 22\n' "$LOG" >"$CURLSTUB/curl"
chmod 0755 "$CURLSTUB/curl"
mkdir -p "$TMP/stamped"
sed 's/^DILLA_RELEASE_TAG=""$/DILLA_RELEASE_TAG="v9.9.9-test"/' "$INSTALL" >"$TMP/stamped/install.sh"
seed_root
EXTRA_PATH="$CURLSTUB" RUN_SCRIPT="$TMP/stamped/install.sh" KEEP_ROOT=1 run $PUBLIC_ARGS
if [ "$RC" -ne 0 ] && has "$(cat "$LOG")" "curl https://github.com/dilla-chat/dilla/releases/download/v9.9.9-test/dillad-linux-amd64"; then
	pass "a stamped install.sh downloads from its own tag by default"
else
	fail "a stamped install.sh downloads from its own tag by default" "log: $(cat "$LOG")" "stderr: $ERR"
fi
seed_root
EXTRA_PATH="$CURLSTUB" KEEP_ROOT=1 run $PUBLIC_ARGS --version v1.2.3
if has "$(cat "$LOG")" "curl https://github.com/dilla-chat/dilla/releases/download/v1.2.3/dillad-linux-amd64"; then
	pass "--version TAG downloads from releases/download/TAG"
else
	fail "--version TAG downloads from releases/download/TAG" "log: $(cat "$LOG")" "stderr: $ERR"
fi
# Release split: the server's new tags are server-v*, and the old v* tags stay valid; a desktop tag is no server's.
seed_root
EXTRA_PATH="$CURLSTUB" KEEP_ROOT=1 run $PUBLIC_ARGS --version server-v0.2.0
if has "$(cat "$LOG")" "curl https://github.com/dilla-chat/dilla/releases/download/server-v0.2.0/dillad-linux-amd64"; then
	pass "--version server-v0.2.0 downloads from releases/download/server-v0.2.0"
else
	fail "--version server-v0.2.0 downloads from releases/download/server-v0.2.0" "log: $(cat "$LOG")" "stderr: $ERR"
fi
for tag in desktop-v0.2.0-alpha.29 desktop-gpui-v0.2.0-alpha.28 server-0.2.0 server-v; do
	run $PUBLIC_ARGS --version "$tag"
	expect_refusal "--version $tag is refused" "release tag such as server-v0.2.0 or v0.1.0"
done

# M1: local files without --sums are refused unless --insecure-skip-verify.
run $PUBLIC_ARGS --binary "$REL/dillad-linux-amd64" --core "$REL/dilla_core_wasi.wasm"
expect_refusal "local --binary and --core without --sums are refused" "--sums"
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS --binary "$REL/dillad-linux-amd64" --core "$REL/dilla_core_wasi.wasm" --insecure-skip-verify \
	--bot-binary "$REL/dillabot-linux-amd64" --bot-helper "$REL/dilla-bot-core-linux-amd64"
if [ "$RC" -eq 0 ] && has "$ERR" "unverified"; then
	pass "--insecure-skip-verify installs local files with a warning"
else
	fail "--insecure-skip-verify installs local files with a warning" "rc $RC" "stderr: $ERR"
fi

# M2: a failure after init still prints the link once, and says how to start over.
seed_root
FAKE_INIT_BAD=1 KEEP_ROOT=1 run $PUBLIC_ARGS $URL
if [ "$RC" -ne 0 ] && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ] && has "$ERR" "rm -rf"; then
	pass "a failure after init prints the link and the way to start over"
else
	fail "a failure after init prints the link and the way to start over" "rc $RC" "out: $OUT" "stderr: $ERR"
fi

# M4: values dillad would refuse are refused before anything is installed.
run $PUBLIC_ARGS --udp-port 07882 $URL
expect_refusal "a --udp-port with a leading zero is refused" "--udp-port"
run $PUBLIC_ARGS --node-ip 1.2.3.4.5 $URL
expect_refusal "a --node-ip that is no address is refused" "--node-ip"
run --public --domain chat.example.org --public-ip 256.1.1.1 --agree-tos $URL
expect_refusal "an IPv4 octet over 255 is refused" "--public-ip"
run $PROXY_BASE --node-ip 203.0.113.10 --trusted-proxy 10.0.0.0/33 $URL
expect_refusal "an IPv4 prefix longer than 32 is refused" "--trusted-proxy"

# M4: the edited dilla.toml is checked before the unit is enabled.
printf 'FAIL  config       instance.public_ip: bad\n' >"$TMP/doctor-config"
seed_root
FAKE_DOCTOR="$TMP/doctor-config" FAKE_DOCTOR_EXIT=69 KEEP_ROOT=1 run $PUBLIC_ARGS $URL
if [ "$RC" -ne 0 ] && ! has "$(cat "$LOG")" "enable --now" && [ "$OUT" = "https://chat.example.org/i/SECRETINVITECODE" ]; then
	pass "a dilla.toml the config check refuses is never started, and the link is printed"
else
	fail "a dilla.toml the config check refuses is never started, and the link is printed" "rc $RC" "log: $(cat "$LOG")" "stderr: $ERR"
fi

# M5: an upgrade whose restart fails puts the previous binary and core back.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade"
STUB_SYSTEMCTL_FAIL=restart KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
if [ "$RC" -ne 0 ] && cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade" && cmp -s "$ROOT/usr/local/bin/dilla_core_wasi.wasm" "$REL/dilla_core_wasi.wasm" && has "$ERR" "rolled back"; then
	pass "a failed upgrade restart rolls the binary and the core back"
else
	fail "a failed upgrade restart rolls the binary and the core back" "rc $RC" "stderr: $ERR"
fi
if has "$(cat "$LOG")" "migrate down"; then
	fail "a failed restart that migrated nothing runs no down migration" "log: $(cat "$LOG")"
else
	pass "a failed restart that migrated nothing runs no down migration"
fi

# I1 (web3.6 review): the new binary's start migrated the database (16 -> 17) and then failed.
# The old binary refuses a schema newer than its own, so the rollback first takes the database
# back down with the NEW binary, which alone knows 00017's Down, with dilla stopped.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade"
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" STUB_FAIL_V2=1 STUB_RESTART_MIGRATES_TO=17 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
calls="$(cat "$LOG")"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want non-zero: the upgrade failed"
has "$ERR" "the previous release is running" || problems="$problems|stderr does not say the previous release is running"
[ "$(cat "$TMP/schema")" = 16 ] || problems="$problems|the database is at schema $(cat "$TMP/schema"), want 16"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade" || problems="$problems|the previous binary is not back"
has "$calls" "systemctl stop dilla" || problems="$problems|dilla was not stopped before the down migration"
down="$(printf '%s\n' "$calls" | grep -n 'migrate down' | head -1 | cut -d: -f1)"
stop="$(printf '%s\n' "$calls" | grep -n 'systemctl stop dilla' | head -1 | cut -d: -f1)"
second="$(printf '%s\n' "$calls" | grep -n 'systemctl restart dilla' | sed -n 2p | cut -d: -f1)"
if [ -z "$down" ]; then
	problems="$problems|no down migration ran"
else
	has "$calls" "migrate down --to=16 --i-know-what-i-am-doing" || problems="$problems|the down migration is not --to=16 --i-know-what-i-am-doing"
	[ -n "$stop" ] && [ "$stop" -lt "$down" ] || problems="$problems|the down migration ran before dilla was stopped"
	[ -n "$second" ] && [ "$down" -lt "$second" ] || problems="$problems|the previous binary was started before the down migration"
fi
if [ -z "$problems" ]; then pass "a failed upgrade whose start migrated takes the database down before the previous binary starts"; else
	IFS='|'
	fail "a failed upgrade whose start migrated takes the database down before the previous binary starts" $problems "stderr: $ERR" "log: $calls"
	unset IFS
fi

# The same, but the down migration fails: the previous binary is never started on the newer
# schema; the new binary stays installed, and the operator is told what to do.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
[ "$RC" -eq 0 ] || fail "the install before the failed-down case" "rc $RC" "stderr: $ERR"
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" FAKE_DOWN_FAIL=1 STUB_FAIL_V2=1 STUB_RESTART_MIGRATES_TO=17 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
calls="$(cat "$LOG")"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want non-zero"
[ "$(printf '%s\n' "$calls" | grep -c 'systemctl restart dilla')" -eq 1 ] || problems="$problems|dilla was restarted again after the down migration failed"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" || problems="$problems|the new binary was swapped out although the database is still at 17"
has "$ERR" "migrate down --to=16 --i-know-what-i-am-doing" || problems="$problems|stderr does not give the down-migration command"
has "$ERR" "pre-migration" && has "$ERR" "if one exists" || problems="$problems|stderr does not name the pre-migration copy as one that may not exist"
A="$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*.tar.gz' 2>/dev/null || :)"
[ -n "$A" ] && has "$ERR" "runuser -u dillad -- $ROOT/usr/local/bin/dillad restore --config=$ROOT/etc/dilla/dilla.toml --from=- <$A" ||
	problems="$problems|stderr does not give the restore command for the pre-upgrade archive"
# The order an operator types: stop, the previous pair, the restore (the archive before the pre-migration copy), start.
order="$(printf '%s\n' "$ERR" | sed -n '/  3\. /,$p' | awk '/systemctl stop dilla/ { printf "stop " } /cp -p .*dillad.prev/ { printf "pair " } / restore --config=/ { printf "restore " } /systemctl start dilla/ { printf "start " } /pre-migration-/ { printf "copy " }')"
has "$ERR" "in a root shell" && has "$ERR" "one more copy of the database" || problems="$problems|the root shell or the room a restore needs is not named"
[ "$order" = "stop pair restore start copy " ] || problems="$problems|the archive's rollback steps are ordered: $order"
has "$ERR" "dillad.prev" || problems="$problems|stderr does not say where the previous binary is"
if [ -z "$problems" ]; then pass "a failed down migration never starts the previous binary on the newer schema"; else
	IFS='|'
	fail "a failed down migration never starts the previous binary on the newer schema" $problems "stderr: $ERR" "log: $calls"
	unset IFS
fi

# The new release refuses the installed dilla.toml (web3.6 refuses auth.methods without totp or
# passkey). The new media probe catches that before the API restart, so the existing API stays up.
seed_root
KEEP_ROOT=1 run $PUBLIC_ARGS $URL
[ "$RC" -eq 0 ] || fail "the install before the config-refused case" "rc $RC" "stderr: $ERR"
cp "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade"
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" FAKE_V2_CONFIG_FAIL=1 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
calls="$(cat "$LOG")"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want non-zero: the upgrade failed"
has "$ERR" "the media service did not start" || problems="$problems|stderr does not report the media readiness failure"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/pre-upgrade" || problems="$problems|the previous binary is not back"
[ "$(cat "$TMP/schema")" = 16 ] || problems="$problems|the database is at schema $(cat "$TMP/schema"), want 16"
has "$calls" "migrate down" && problems="$problems|a down migration ran although the database never moved"
[ "$(printf '%s\n' "$calls" | grep -c 'systemctl restart dilla')" -eq 0 ] || problems="$problems|the old API was restarted unnecessarily"
if [ -z "$problems" ]; then pass "a new release that refuses the config leaves the previous API running"; else
	IFS='|'
	fail "a new release that refuses the config leaves the previous API running" $problems "stderr: $ERR" "log: $calls"
	unset IFS
fi

# ---------------------------------------------- the pre-upgrade backup ----
# The installed binary writes a database archive to /var/backups/dilla and verifies it before anything is replaced.
report() { # NAME: passes when $problems is empty
	if [ -z "$problems" ]; then pass "$1"; else
		IFS='|'
		fail "$1" $problems "stderr: $ERR"
		unset IFS
	fi
}
line_of() { grep -n -- "$1" "$LOG" | head -1 | cut -d: -f1; }
archives() { find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*' 2>/dev/null | wc -l; }
fresh_v1() { # an installed instance on the old release
	seed_root
	KEEP_ROOT=1 run $PUBLIC_ARGS $URL
	[ "$RC" -eq 0 ] || fail "the install before a backup case" "rc $RC" "stderr: $ERR"
	V1_SUM="$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)"
}
nothing_replaced() { # prints a problem list, empty when no installed file was replaced, added or removed
	[ "$RC" -ne 0 ] || printf '|exit status 0, want a refusal'
	[ "$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)" = "$V1_SUM" ] || printf '|an installed file changed'
	if grep -qE '^systemctl (restart|stop|start|enable|disable)' "$LOG"; then printf '|a service was touched'; fi
	has "$ERR" "--no-backup" || printf '|the message does not name --no-backup'
	has "$ERR" "Nothing was replaced" || printf '|the message does not say nothing was replaced'
	[ "$(archives)" -eq 0 ] || printf '|an archive was left behind: %s' "$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*')"
}

fresh_v1
install -d -m 0755 "$ROOT/var/backups/dilla"
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
[ "$(archives)" -eq 1 ] || problems="$problems|$(archives) archives, want 1"
A="$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-????????T??????Z.tar.gz' 2>/dev/null || :)"
[ "$(mode_of "$ROOT/var/backups/dilla")" = 700 ] || problems="$problems|the directory's mode is $(mode_of "$ROOT/var/backups/dilla"), want 700"
[ "$(mode_of "$A")" = 600 ] || problems="$problems|the archive's mode is $(mode_of "$A"), want 600"
has "$(cat "$LOG")" "archive mode while written: 600" || problems="$problems|the archive was not 0600 while it was written"
has "$ERR" "$A" || problems="$problems|the archive's path is not printed"
made="$(line_of "^runuser -u dillad -- $ROOT/usr/local/bin/dillad backup --config=")"
checked="$(line_of "^runuser -u dillad -- $ROOT/usr/local/bin/dillad backup verify")"
replaced="$(line_of "^install .*/usr/local/bin/")"
if [ -z "$made" ] || [ -z "$checked" ] || [ -z "$replaced" ]; then
	problems="$problems|backup at line \"$made\", verify at \"$checked\", first replaced file at \"$replaced\""
elif [ "$made" -ge "$checked" ] || [ "$checked" -ge "$replaced" ]; then
	problems="$problems|the order is backup $made, verify $checked, replace $replaced"
fi
# The backup can take minutes, and a call may start meanwhile: the rooms are asked again after it.
rooms="$(grep -n 'dillad media --rooms' "$LOG" | tail -1 | cut -d: -f1)"
[ -n "$checked" ] && [ "$rooms" -gt "$checked" ] || problems="$problems|the live rooms were not checked again after the backup"
report "--upgrade writes and verifies one root-only archive before the first replaced file"

for rc in 2 65 69 74 75 78; do
	fresh_v1
	FAKE_BACKUP_FAIL=$rc KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
	problems="$(nothing_replaced)"
	case $rc in
	69) want="could not read the database" ;;
	74) want="could not read or write a file" ;;
	75) want="data directory is in use" ;;
	78) want="refused the configuration or the database" ;;
	*) want="exited $rc" ;;
	esac
	has "$ERR" "$want" || problems="$problems|the message does not say \"$want\""
	has "$ERR" "injected failure" || problems="$problems|dillad's own message is not shown"
	has "$ERR" "v0.1.0-web3" && problems="$problems|the installed binary is called too old"
	report "a backup that fails with exit $rc stops the upgrade with nothing replaced"
done

# Exit 2 is a usage error, and also what a Go panic exits with: only dillad's own words tell a binary that is too old.
for says in 'panic: runtime error: index out of range' 'flag provided but not defined: -include-blobs'; do
	fresh_v1
	FAKE_BACKUP_FAIL=2 FAKE_BACKUP_SAYS="$says" KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
	problems="$(nothing_replaced)"
	has "$ERR" "$says" || problems="$problems|dillad's own message is not shown"
	case "$says" in
	panic*)
		has "$ERR" "exited 2" || problems="$problems|the exit status is not named"
		has "$ERR" "v0.1.0-web3" && problems="$problems|a crash is called an old binary"
		[ ! -e "$ROOT/var/lib/dillad/.backup-778" ] || problems="$problems|the crash's snapshot was left"
		has "$ERR" "not cleaned up until a later backup finishes" || problems="$problems|the held attachment clean-up is not named"
		;;
	*) has "$ERR" "v0.1.0-web3" || problems="$problems|the first release with the command is not named" ;;
	esac
	report "a backup that exits 2 with \"${says%%:*}\" stops the upgrade with the right reason"
done

fresh_v1
echo "no live rooms" >"$TMP/rooms.now"
FAKE_ROOMS="$TMP/rooms.now" FAKE_CALL_STARTS="$TMP/rooms.live" KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a refusal"
[ "$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)" = "$V1_SUM" ] || problems="$problems|an installed file changed"
has "$ERR" "room-a: 2 participants" || problems="$problems|the room is not listed"
[ "$(archives)" -eq 0 ] || problems="$problems|the archive of a refused upgrade was kept"
report "a call that starts during the backup stops the upgrade with nothing replaced, and its archive goes"

# One good upgrade, then three refused by the second live-call check: the only archive that pairs with dillad.prev stays,
# alone, and is the newest. An upgrade that fails after the replacement keeps its archive: the rollback needs it.
fresh_v1
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
good="$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*' 2>/dev/null || :)"
[ "$RC" -eq 0 ] && [ -n "$good" ] || problems="$problems|the good upgrade failed or made no archive"
for n in 1 2 3; do
	echo "no live rooms" >"$TMP/rooms.now"
	FAKE_ROOMS="$TMP/rooms.now" FAKE_CALL_STARTS="$TMP/rooms.live" KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
	[ "$RC" -ne 0 ] || problems="$problems|refusal $n exited 0"
done
left="$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*' | LC_ALL=C sort | tr '\n' ' ')"
[ "$left" = "$good " ] || problems="$problems|after three refusals: $left; want only $good"
cmp -s "$ROOT/usr/local/bin/dillad.prev" "$FAKE" || problems="$problems|dillad.prev is not the release the archive pairs with"
report "refused upgrades leave exactly the archive that pairs with dillad.prev"

fresh_v1
STUB_SYSTEMCTL_FAIL=restart KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a failed upgrade"
[ "$(archives)" -eq 1 ] || problems="$problems|$(archives) archives, want the one this upgrade made"
report "an upgrade that fails after the replacement keeps its archive"

# The disk fills while the previous release is set aside: whichever of its three files it hits, the earlier *.prev set
# and every earlier archive stay as they were, so the way back from the last upgrade is whole.
fresh_v1
for release in "$NEW" "$REL" "$NEW"; do KEEP_ROOT=1 run --upgrade --release-url "file://$release"; done
state() { (cd "$ROOT" && find usr/local/bin etc var/backups -type f -exec sha256sum {} + | LC_ALL=C sort -k 2); }
state >"$TMP/state.before"
for flag in "" --no-backup; do
	for name in dillad.prev dilla_core_wasi.wasm.prev dilla.toml.prev; do
		STUB_CP_FAIL="$name" KEEP_ROOT=1 run --upgrade $flag --release-url "file://$REL"
		state >"$TMP/state.after"
		problems=""
		[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a failure"
		cmp -s "$TMP/state.before" "$TMP/state.after" || problems="$problems|files changed: $(diff "$TMP/state.before" "$TMP/state.after" | sed "s|$ROOT||" | tr '\n' ' ')"
		[ "$(archives)" -eq 3 ] || problems="$problems|$(archives) archives, want the earlier 3"
		if grep -qE '^systemctl (restart|stop|start|enable|disable)' "$LOG"; then problems="$problems|a service was touched"; fi
		has "$ERR" "Nothing was replaced" && has "$ERR" "$name" || problems="$problems|the message does not name the copy, or does not say nothing was replaced"
		report "a full disk while $name is written${flag:+ ($flag)} leaves the earlier set and archives whole"
	done
done

# A rename that fails after the copies is reported, with what it leaves: the first leaves the earlier set, the other two a
# set of two releases.
for name in dillad.prev dilla_core_wasi.wasm.prev dilla.toml.prev; do
	fresh_v1
	KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
	before="$(cd "$ROOT" && sha256sum usr/local/bin/dillad usr/local/bin/dilla_core_wasi.wasm etc/dilla/dilla.toml)"
	STUB_MV_FAIL="$name" KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
	problems=""
	[ "$RC" -ne 0 ] || problems="$problems|exit status 0, want a failure"
	[ "$(cd "$ROOT" && sha256sum usr/local/bin/dillad usr/local/bin/dilla_core_wasi.wasm etc/dilla/dilla.toml)" = "$before" ] || problems="$problems|an installed file changed"
	[ -z "$(find "$ROOT" -name '*.prev.new')" ] || problems="$problems|a staged copy was left"
	has "$ERR" "could not write" && has "$ERR" "/$name" && has "$ERR" "Nothing was replaced" || problems="$problems|the message does not name the file, or does not say nothing was replaced"
	case "$name" in
	dillad.prev) has "$ERR" "two releases" && problems="$problems|a whole set is called mixed" ;;
	*) has "$ERR" "two releases" || problems="$problems|the message does not say that the set is mixed" ;;
	esac
	report "a $name that cannot be renamed stops the upgrade and says what it leaves"
done

# A signal during the backup: to the installer alone (a service manager, a timeout) and to the whole process group
# (Ctrl-C, a closed terminal). dash, Debian's sh, runs no EXIT trap for a signal nothing traps.
# interrupt SHELL SIGNAL alone|group MARKER ENV...: starts an upgrade, waits for MARKER, signals it; sets RC and ERR.
interrupt() {
	i_shell="$1" i_sig="$2" i_to="$3" i_marker="$4"
	shift 4
	rm -f "$i_marker"
	: >"$LOG"
	# Job control gives the run a process group of its own, and INT its default action (a plain & would ignore it).
	set -m
	env PATH="$STUBS:$PATH" DILLA_INSTALL_ROOT="$ROOT" FAKE_LOG="$LOG" "$@" \
		"$i_shell" "$INSTALL" --upgrade ${INTERRUPT_FLAG:-} --release-url "file://$NEW" >"$TMP/out" 2>"$TMP/err" </dev/null &
	i_pid=$!
	set +m
	i_n=0
	while [ ! -e "$i_marker" ] && [ "$i_n" -lt 100 ]; do sleep 0.1; i_n=$((i_n + 1)); done
	[ -z "${WHILE_RUNNING:-}" ] || "$WHILE_RUNNING"
	i_from=$(date +%s)
	if [ "$i_to" = group ]; then kill -s "$i_sig" -- "-$i_pid"; else kill -s "$i_sig" "$i_pid"; fi
	RC=0
	wait "$i_pid" 2>/dev/null || RC=$?
	TOOK=$(($(date +%s) - i_from))
	ERR="$(cat "$TMP/err")"
}
# Another backup, started while the installer's runs, and still writing: a sleep holds its snapshot open.
other_backup() {
	mkdir "$ROOT/var/lib/dillad/.backup-888"
	sleep 20 >"$ROOT/var/lib/dillad/.backup-888/dilla.sqlite" &
	OTHER=$!
}
SHELLS=sh
if command -v dash >/dev/null 2>&1; then SHELLS="sh dash"; fi
for shell in $SHELLS; do
	for sig in HUP INT TERM; do
		for to in alone group; do
			fresh_v1
			mkdir "$ROOT/var/lib/dillad/.backup-111" # left by an earlier run
			WHILE_RUNNING=other_backup interrupt $shell $sig $to "$TMP/hang" FAKE_BACKUP_HANG="$TMP/hang"
			kill "$OTHER" 2>/dev/null || :
			problems=""
			case $sig in HUP) want=129 ;; INT) want=130 ;; TERM) want=143 ;; esac
			[ "$RC" -eq $want ] || problems="$problems|exit status $RC, want $want"
			[ "$TOOK" -lt 10 ] || problems="$problems|the installer waited $TOOK s for the backup to end"
			[ "$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)" = "$V1_SUM" ] || problems="$problems|an installed file changed"
			[ "$(archives)" -eq 0 ] || problems="$problems|an archive was left: $(ls "$ROOT/var/backups/dilla")"
			[ ! -e "$ROOT/var/lib/dillad/.backup-777" ] || problems="$problems|this run's snapshot was left"
			grep -q "^runuser -u dillad -- rm -rf .*/.backup-777$" "$LOG" || problems="$problems|the snapshot was not removed as the service user"
			[ -d "$ROOT/var/lib/dillad/.backup-111" ] || problems="$problems|an older snapshot was removed"
			[ -d "$ROOT/var/lib/dillad/.backup-888" ] || problems="$problems|another backup's snapshot was removed while it ran"
			has "$ERR" "$ROOT/var/lib/dillad/.backup-111" || problems="$problems|the older snapshot is not named"
			has "$ERR" "Nothing was replaced" || problems="$problems|the message does not say nothing was replaced"
			has "$ERR" "not cleaned up until a later backup finishes" || problems="$problems|the held attachment clean-up is not named"
			report "$sig to the installer ($to, $shell) during the backup leaves nothing behind"
		done
	done
done

# The data directory may be reached through a symlink: the kernel names an open file by its real path.
fresh_v1
mv "$ROOT/var/lib/dillad" "$ROOT/var/lib/dillad-disk"
ln -s dillad-disk "$ROOT/var/lib/dillad"
WHILE_RUNNING=other_backup interrupt sh TERM alone "$TMP/hang" FAKE_BACKUP_HANG="$TMP/hang"
kill "$OTHER" 2>/dev/null || :
problems=""
[ "$RC" -eq 143 ] || problems="$problems|exit status $RC, want 143"
[ ! -e "$ROOT/var/lib/dillad/.backup-777" ] || problems="$problems|this run's snapshot was left"
[ -d "$ROOT/var/lib/dillad/.backup-888" ] || problems="$problems|another backup's snapshot was removed while it ran"
report "with the data directory behind a symlink, another backup's snapshot is kept too"

# The same while the previous release is set aside without a backup: the staged copies go.
for shell in $SHELLS; do
	fresh_v1
	INTERRUPT_FLAG=--no-backup interrupt $shell TERM alone "$TMP/hang" STUB_CP_HANG="$TMP/hang"
	problems=""
	[ "$RC" -eq 143 ] || problems="$problems|exit status $RC, want 143"
	[ "$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)" = "$V1_SUM" ] || problems="$problems|files changed: $(find "$ROOT" -name '*.prev*')"
	has "$ERR" "Nothing was replaced" || problems="$problems|the message does not say nothing was replaced"
	has "$ERR" "backup was removed" && problems="$problems|a backup is named although none was made"
	report "TERM while the previous release is copied ($shell, --no-backup) leaves nothing behind"
done

# After the replacement started a signal is not caught, as before this backup existed: the shell dies of it, nothing is
# rolled back, and the archive and dillad.prev are there for the way back.
for shell in $SHELLS; do
	fresh_v1
	interrupt $shell TERM alone "$TMP/hang" STUB_RESTART_HANG="$TMP/hang"
	problems=""
	[ "$RC" -eq 143 ] || problems="$problems|exit status $RC, want 143"
	[ "$(archives)" -eq 1 ] || problems="$problems|$(archives) archives, want 1"
	cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" || problems="$problems|the new binary is not in place"
	cmp -s "$ROOT/usr/local/bin/dillad.prev" "$FAKE" || problems="$problems|dillad.prev is not the previous binary"
	report "TERM during the restart ($shell) keeps the archive and dillad.prev"
done

fresh_v1
FAKE_VERIFY_FAIL=1 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "did not pass" || problems="$problems|the message does not say the check failed"
report "a backup that does not verify stops the upgrade with nothing replaced"

fresh_v1
FAKE_NO_BACKUP=1 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "v0.1.0-web3" || problems="$problems|the first release with the command is not named"
report "an installed binary without the backup command stops the upgrade and names the release that has it"

# A 100 MiB database and a 20 MiB write-ahead log: 132 MiB with the tenth on top, plus 64 MiB to spare, is 196 MiB a file.
big_db() {
	truncate -s 100M "$ROOT/var/lib/dillad/dilla.db"
	truncate -s 20M "$ROOT/var/lib/dillad/dilla.db-wal"
	# Another spelling of the same TOML, as an operator may write it.
	sed -i -e "s|^  driver = 'sqlite'|driver=\"sqlite\" # the default|" -e "s|^  path = '\(.*\)'|  path = \"\1\"  # the database|" "$ROOT/etc/dilla/dilla.toml"
	V1_SUM="$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)"
}
fresh_v1
big_db
STUB_DF_FREE=$((392 * 1024 - 1)) KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "392 MiB" && has "$ERR" "$ROOT/var/lib/dillad" && has "$ERR" "$ROOT/var/backups/dilla" || problems="$problems|the size needed and both places are not named"
has "$(cat "$LOG")" "dillad backup" && problems="$problems|the backup ran"
STUB_DF_FREE=$((392 * 1024)) KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
[ "$RC" -eq 0 ] || problems="$problems|exactly enough space was refused"
report "too little disk for both files on one file system stops the upgrade and says how much is needed"

# Snapshots that killed backups left take the room: they are named with their size and the command that removes them.
fresh_v1
big_db
mkdir "$ROOT/var/lib/dillad/.backup-42" "$ROOT/var/lib/dillad/.backup-notes"
head -c 3145728 /dev/zero >"$ROOT/var/lib/dillad/.backup-42/dilla.sqlite"
STUB_DF_FREE=1000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "$ROOT/var/lib/dillad/.backup-42 (3 MiB)" && has "$ERR" "runuser -u dillad -- rm -rf $ROOT/var/lib/dillad/.backup-42" ||
	problems="$problems|the leftover, its size or the command to remove it is not named"
has "$ERR" ".backup-notes" && problems="$problems|a directory dillad did not name is called a leftover"
[ -d "$ROOT/var/lib/dillad/.backup-42" ] || problems="$problems|the leftover was removed"
report "too little disk names the snapshots killed backups left"

fresh_v1
big_db
STUB_DF_FREE=$((196 * 1024 - 1)) STUB_DF_BACKUPS=900000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "196 MiB free in $ROOT/var/lib/dillad" || problems="$problems|the data directory's need is not named"
STUB_DF_FREE=$((400 * 1024)) STUB_DF_BACKUPS=$((196 * 1024 - 1)) KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$problems$(nothing_replaced)"
has "$ERR" "196 MiB free in $ROOT/var/backups/dilla" || problems="$problems|the backup directory's need is not named"
# Nearly the same free space is one pool under two names (btrfs subvolumes, ZFS datasets; the server writes between the
# two reads): both files must fit in it.
STUB_DF_FREE=$((196 * 1024)) STUB_DF_BACKUPS=$((196 * 1024 + 5000)) KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$problems$(nothing_replaced)"
has "$ERR" "392 MiB" || problems="$problems|a shared pool was counted twice"
STUB_DF_FREE=$((196 * 1024)) STUB_DF_BACKUPS=$((400 * 1024)) KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
[ "$RC" -eq 0 ] || problems="$problems|enough space on both was refused"
report "two file systems are checked one by one"

# Two file systems of one name (tmpfs, overlay) are two: 300 MiB free in the one and 900 MiB in the other is enough.
fresh_v1
big_db
STUB_DF_SOURCE=tmpfs STUB_DF_BACKUPS_SOURCE=tmpfs STUB_DF_FREE=$((300 * 1024)) STUB_DF_BACKUPS=$((900 * 1024)) \
	KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
report "two file systems of one name are not taken for one"

# A df source with a space in it does not shift the columns.
fresh_v1
big_db
STUB_DF_SOURCE="//nas/my share" STUB_DF_FREE=3000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "which has 2 MiB" || problems="$problems|the free space was read from another column"
report "a file system whose name holds a space is read right"

fresh_v1
sed -i "s|^  path = .*|  path = '/nowhere/dilla.db'|" "$ROOT/etc/dilla/dilla.toml"
V1_SUM="$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)"
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "[db]" && has "$ERR" "/nowhere/dilla.db" || problems="$problems|the path that was looked at is not named"
report "a database the installer cannot find stops the upgrade rather than skipping the space check"

fresh_v1
FAKE_BACKUP_FAIL=74 KEEP_ROOT=1 run --upgrade --no-backup --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
cmp -s "$ROOT/usr/local/bin/dillad" "$TMP/fake-v2" || problems="$problems|the binary was not replaced"
has "$(cat "$LOG")" "dillad backup" && problems="$problems|the backup ran"
[ "$(archives)" -eq 0 ] || problems="$problems|an archive was written"
[ "$(grep -c -- '--no-backup' "$TMP/err")" -eq 1 ] || problems="$problems|want exactly one line about --no-backup"
report "--upgrade --no-backup replaces the binaries without an archive"

run --no-backup $PROXY_ARGS $URL
expect_refusal "--no-backup without --upgrade is refused" "--no-backup is for --upgrade"

# Four upgrades leave the newest three archives. Nothing else in the directory is touched, and a killed run's
# partial archive (it holds the instance keys) is removed.
fresh_v1
D="$ROOT/var/backups/dilla"
install -d -m 0700 "$D"
for f in pre-upgrade-20200101T000000Z.tar.gz.bak pre-upgrade-before-the-move.tar.gz dilla-20200101.tar.gz pre-upgrade-2020010AT000000Z.tar.gz; do echo keep >"$D/$f"; done
echo keep >"$TMP/link-archive"
ln -s "$TMP/link-archive" "$D/pre-upgrade-20200101T000000Z.tar.gz"
echo half >"$D/pre-upgrade-20200102T000000Z.tar.gz.partial"
real_archives() { find "$D" -type f -name 'pre-upgrade-2???????T??????Z.tar.gz' ! -name '*A*' | LC_ALL=C sort; }
problems=""
first=""
for release in "$NEW" "$REL" "$NEW" "$REL"; do
	KEEP_ROOT=1 run --upgrade --release-url "file://$release"
	[ "$RC" -eq 0 ] || problems="$problems|an upgrade exited $RC: $ERR"
	[ -n "$first" ] || first="$(real_archives)"
done
[ "$(real_archives | wc -l)" -eq 3 ] || problems="$problems|$(real_archives | wc -l) archives after four upgrades, want 3"
[ -n "$first" ] && [ ! -e "$first" ] || problems="$problems|the oldest archive was kept"
has "$ERR" "removed the old pre-upgrade backup $first" || problems="$problems|the removal was not logged"
for f in pre-upgrade-20200101T000000Z.tar.gz.bak pre-upgrade-before-the-move.tar.gz dilla-20200101.tar.gz pre-upgrade-2020010AT000000Z.tar.gz pre-upgrade-20200101T000000Z.tar.gz; do
	[ "$(cat "$D/$f" 2>/dev/null)" = keep ] || problems="$problems|$f was removed"
done
[ ! -e "$D/pre-upgrade-20200102T000000Z.tar.gz.partial" ] || problems="$problems|a killed run's partial archive was kept"
# A clock that went backwards: the archive this run wrote is never the one removed.
for n in 1 2 3; do echo future >"$D/pre-upgrade-2999010${n}T000000Z.tar.gz"; done
KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
[ "$(real_archives | wc -l)" -eq 3 ] && [ "$(real_archives | grep -vc /pre-upgrade-2999)" -eq 1 ] || problems="$problems|with a clock behind, kept: $(real_archives | tr '\n' ' ')"
report "four upgrades leave the newest three archives and touch no other file"

# Postgres: the same path. Its size cannot be read from here, so each file may take a third of the free space at most.
pg_conf() {
	sed -i -e "s|^  driver = .*|  driver = 'postgres'|" -e "s|^  path = .*|  path = ''|" \
		-e "s|^  dsn = .*|  dsn = 'postgres://dilla:SECRETDSN@db/dilla'|" "$ROOT/etc/dilla/dilla.toml"
	V1_SUM="$(cd "$ROOT" && sha256sum usr/local/bin/* etc/dilla/* etc/systemd/system/*)"
}
# `sh` and `bash` count the limit's blocks differently, and the script may be run with either.
for shell in sh bash; do
	fresh_v1
	pg_conf
	RUN_SHELL=$shell STUB_DF_FREE=3000000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
	problems=""
	[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
	[ "$(archives)" -eq 1 ] || problems="$problems|$(archives) archives, want 1"
	grep -qx "file size limit: $((1000000 * 1024))" "$LOG" || problems="$problems|the backup was not held to 1000000 KiB: $(grep 'file size' "$LOG" || :)"
	has "$ERR" "SECRETDSN" && problems="$problems|the DSN was printed"
	report "a Postgres instance gets an archive too, held to a third of the free space ($shell)"
done

# On two file systems each holds one file: two thirds of the smaller one's free space.
fresh_v1
pg_conf
STUB_DF_FREE=3000000 STUB_DF_BACKUPS=1500000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
[ "$RC" -eq 0 ] || problems="$problems|exit status $RC"
STUB_DF_FREE=3000000 STUB_DF_BACKUPS=1500000 FAKE_BACKUP_FAIL=69 FAKE_BACKUP_SAYS="backup: write dilla.dump: file too large" \
	KEEP_ROOT=1 run --upgrade --release-url "file://$REL"
has "$ERR" "976 MiB" && has "$ERR" "two thirds" || problems="$problems|the limit and its share are not named"
report "a Postgres dump on two file systems may take two thirds of the smaller one"

fresh_v1
pg_conf
STUB_DF_FREE=3000000 FAKE_BACKUP_FAIL=69 FAKE_BACKUP_SAYS="backup: snapshot: write dilla.dump: file too large" KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$(nothing_replaced)"
has "$ERR" "976 MiB" && has "$ERR" "$ROOT/var/lib/dillad" || problems="$problems|the limit and the place are not named"
STUB_DF_FREE=190000 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems="$problems$(nothing_replaced)"
has "$ERR" "192 MiB" || problems="$problems|the least free space is not named"
report "a Postgres dump too big for the disk stops the upgrade and says so"

# A restore refuses a Postgres database the new binary migrated, so the rollback help says to point at an empty one.
fresh_v1
pg_conf
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" FAKE_DOWN_FAIL=1 STUB_FAIL_V2=1 STUB_RESTART_MIGRATES_TO=17 KEEP_ROOT=1 run --upgrade --release-url "file://$NEW"
problems=""
order="$(printf '%s\n' "$ERR" | awk '/create an empty database and set db.dsn/ { printf "empty " } / restore --config=/ { printf "restore " }')"
[ "$order" = "empty restore " ] || problems="$problems|the Postgres steps are ordered: $order"
report "on Postgres the rollback help says to restore into an empty database"

# rollback_stuck without an archive does not offer one.
fresh_v1
echo 16 >"$TMP/schema"
FAKE_SCHEMA="$TMP/schema" FAKE_DOWN_FAIL=1 STUB_FAIL_V2=1 STUB_RESTART_MIGRATES_TO=17 KEEP_ROOT=1 run --upgrade --no-backup --release-url "file://$NEW"
problems=""
has "$ERR" "dillad restore" && problems="$problems|a restore is offered although no archive was made"
has "$ERR" "if one exists" || problems="$problems|the pre-migration copy is not offered as one that may not exist"
report "after --no-backup the rollback help offers only the pre-migration copy, if one exists"

# --------------------------------------------------- the real dillad init ----
if [ -n "${DILLA_TEST_DILLAD:-}" ]; then
	REAL="$TMP/real-release"
	make_release "$REAL" "$DILLA_TEST_DILLAD"
	for mode in proxy public; do
		seed_root
		if [ "$mode" = proxy ]; then
			# shellcheck disable=SC2086
			STUB_MEDIA_PROBE_SUCCESS=1 KEEP_ROOT=1 run $PROXY_ARGS --node-ip 203.0.113.10 --release-url "file://$REAL"
		else
			# shellcheck disable=SC2086
			STUB_MEDIA_PROBE_SUCCESS=1 KEEP_ROOT=1 run $PUBLIC_ARGS --udp-port 7999 --release-url "file://$REAL"
		fi
		# The fake core fails the wasi leg; the config leg is what this checks.
		# Bot v2: the real admin bot-runtime create wrote the credential, and the real init's [bot] was turned on.
		if has "$ERR" "OK    config" && has "$OUT" "https://chat.example.org/i/" &&
			has "$ERR" "dillad registered the Bot's runtime credential: created bot runtime " &&
			[ "$(mode_of "$ROOT/var/lib/dillabot/runtime.token")" = 600 ] &&
			[ "$(toml_get "$ROOT/etc/dilla/dilla.toml" bot enabled)" = true ]; then
			pass "real dillad ($mode): the edited dilla.toml passes doctor's config leg"
		else
			fail "real dillad ($mode): the edited dilla.toml passes doctor's config leg" "out: $OUT" "stderr: $ERR"
		fi
	done
	# The real backup and verify through the installer (its doctor then fails on the fake core, after the replacement),
	# and the restore command the rollback help prints.
	STUB_MEDIA_PROBE_SUCCESS=1 KEEP_ROOT=1 run --upgrade --yes --release-url "file://$REAL"
	A="$(find "$ROOT/var/backups/dilla" -name 'pre-upgrade-*.tar.gz' 2>/dev/null || :)"
	problems=""
	[ -n "$A" ] && [ "$(mode_of "$A")" = 600 ] || problems="$problems|no archive, or not 0600"
	has "$ERR" "backed up and verified: $A" || problems="$problems|the archive was not verified"
	[ -z "$A" ] || "$DILLA_TEST_DILLAD" restore --config="$ROOT/etc/dilla/dilla.toml" --from=- <"$A" >"$TMP/restore" 2>&1 ||
		problems="$problems|the restore failed: $(cat "$TMP/restore")"
	report "real dillad: an upgrade's archive verifies, and restores as the rollback help says"
else
	echo "skip real dillad: set DILLA_TEST_DILLAD to a dillad binary to run init and doctor's config leg for real"
fi

# ----------------------------------------------------------- shellcheck ----
if command -v shellcheck >/dev/null 2>&1; then
	if out="$(shellcheck -s sh "$INSTALL" 2>&1)"; then pass "shellcheck install.sh"; else fail "shellcheck install.sh" "$out"; fi
	if out="$(shellcheck -s sh "$HERE/install-bot.sh" 2>&1)"; then pass "shellcheck install-bot.sh"; else fail "shellcheck install-bot.sh" "$out"; fi
	if out="$(shellcheck "$HERE/proxmox-lxc.sh" 2>&1)"; then pass "shellcheck proxmox-lxc.sh"; else fail "shellcheck proxmox-lxc.sh" "$out"; fi
else
	echo "skip shellcheck: not installed"
fi

printf '\n%d passed, %d failed\n' "$PASSED" "$FAILED"
[ "$FAILED" -eq 0 ]
