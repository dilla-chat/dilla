#!/bin/sh
# Installs dillad on a Debian 13 host, LXC container or VM, as the systemd
# service of docs/deploy/README.md §3, without Docker. Run it as root.
#
# Take this file from a release (releases/download/<tag>/install.sh): the
# release stamps its own tag into DILLA_RELEASE_TAG below, so it installs that
# release by default. A copy straight from git is unstamped and needs
# --version <tag> or --release-url <url>.
#
#   behind a TLS-terminating proxy (Pangolin, Traefik, Caddy, nginx):
#     sh install.sh --behind-proxy --domain chat.example.org \
#       --listen 0.0.0.0:8080 --trusted-proxy 10.0.0.5/32 --public-ip 203.0.113.10
#   reachable from the internet on 443/tcp itself:
#     sh install.sh --public --domain chat.example.org \
#       --public-ip 203.0.113.10 --agree-tos
#   a newer release over an installed instance:
#     sh install.sh --upgrade --version <tag>
#
# stdout carries exactly one thing: the bootstrap invite link, printed once at
# the end of a first install, so `link=$(sh install.sh ...)` captures it and
# nothing else. Every progress line, every command's output and every warning
# goes to stderr. The instance keys and the TURN and LiveKit secrets never
# leave the files dillad init writes them to.
#
# DILLA_INSTALL_ROOT, when set, prefixes every path the script writes or
# checks; deploy/install_test.sh uses it to run the install in a temporary
# directory with stubs for useradd, chown, systemctl and runuser.
set -eu

# The release this copy installs by default. server-release.yml rewrites this exact
# line to the tag it publishes; leave it empty in git.
DILLA_RELEASE_TAG=""

LINK=""
LINK_PRINTED=0
POST_INIT=0
WORK=""
BACKUP=""         # this upgrade's database archive, once it is verified
BACKUP_DISCARD="" # the same while nothing is replaced yet: any exit removes it, finished or .partial
PREV_STAGED=0     # 1 while copies of the installed release wait beside their *.prev names
BACKUP_RUNNING=0  # 1 while a dillad works on it in the background
BACKUP_SCRATCH=0  # 1 while that dillad may leave its snapshot in the data directory

log() { printf 'install: %s\n' "$*" >&2; }
die() {
	log "error: $*"
	if [ "$POST_INIT" -eq 1 ]; then
		log "the instance is half-installed: init ran, so its invite link is printed below, once."
		log "to start over: systemctl disable --now dilla; rm -rf /var/lib/dillad /var/lib/dillabot /etc/dilla/dilla.toml; then run install.sh again"
	fi
	exit 1
}

# discard_backup ends a backup that is still running, and removes this run's snapshot and archive. Until the first file
# is replaced they undo nothing, and an archive that pairs with no dillad.prev would push out the one that does.
# shellcheck disable=SC2317,SC2329 # invoked by the traps
discard_backup() {
	[ -n "$BACKUP_DISCARD" ] || return 0
	if [ "$BACKUP_RUNNING" -eq 1 ] && [ -n "${!:-}" ]; then
		kill -s TERM "$!" 2>/dev/null || :
		wait "$!" 2>/dev/null || :
	fi
	BACKUP_RUNNING=0
	if [ "$BACKUP_SCRATCH" -eq 1 ]; then
		BACKUP_SCRATCH=0
		for db_dir in "$bs_data"/.backup-*; do
			case " $BACKUP_SCRATCH_OLD " in *" ${db_dir##*/} "*) continue ;; esac
			if ! is_snapshot_dir "$db_dir" || snapshot_in_use "$db_dir"; then continue; fi
			# As the service user: root removes nothing in a directory that user controls.
			runuser -u dillad -- rm -rf "$db_dir" || log "warning: could not remove the unfinished snapshot $db_dir"
			# dillad marks a backup's start in the database before it makes this directory, and clears the mark when it ends.
			log "attachments that nothing uses any more are not cleaned up until a later backup finishes; the next upgrade makes one" || :
		done
	fi
	rm -f "$BACKUP_DISCARD" "$BACKUP_DISCARD.partial" || :
	BACKUP_DISCARD=""
}

# is_snapshot_dir PATH: PATH is a snapshot directory `dillad backup` made (.backup-<digits>).
is_snapshot_dir() {
	case "${1##*/.backup-}" in '' | *[!0-9]*) return 1 ;; esac
	[ -d "$1" ] && [ ! -L "$1" ]
}
# snapshot_in_use PATH: a process has a file in it open. Another backup may be running beside this one. The kernel names an
# open file by its real path, and the data directory may be reached through a symlink.
snapshot_in_use() { [ -n "$(find /proc/[0-9]*/fd -lname "$(readlink -f "$1")/*" 2>/dev/null | head -n 1)" ]; }

# backup_interrupted STATUS: HUP, INT or TERM before the first replaced file. dash runs no EXIT trap for a signal that
# nothing traps, so the signal is trapped, and exits.
# shellcheck disable=SC2317,SC2329 # invoked by the traps the upgrade sets
backup_interrupted() {
	trap '' HUP INT TERM
	bi_backup=""
	[ -z "$BACKUP_DISCARD" ] || bi_backup=", and this run's backup was removed"
	discard_backup
	log "error: interrupted before the upgrade began. Nothing was replaced$bi_backup" || :
	exit "$1"
}

# On any exit after init, the link is printed once: init consumed it, and the
# database holds only its hash.
# shellcheck disable=SC2317,SC2329 # invoked by the EXIT trap below (SC2317 on older shellcheck)
on_exit() {
	[ -z "$WORK" ] || rm -rf "$WORK"
	discard_backup
	[ "$PREV_STAGED" -eq 0 ] || rm -f "$BIN_DIR/dillad.prev.new" "$BIN_DIR/$CORE_NAME.prev.new" "$CONF.prev.new"
	if [ -n "$LINK" ] && [ "$LINK_PRINTED" -eq 0 ]; then
		LINK_PRINTED=1
		printf '%s\n' "$LINK"
	fi
}
trap on_exit EXIT

usage() {
	cat >&2 <<'USAGE'
usage: install.sh --behind-proxy --domain NAME --listen ADDR:PORT --trusted-proxy CIDR... (--public-ip IP | --node-ip IP | --no-media-ip) [options]
       install.sh --public --domain NAME --public-ip IP --agree-tos [options]
       install.sh --upgrade [--yes] [--no-backup] [--version TAG] [--release-url URL] [--binary FILE --core FILE --sums FILE]

Installs dillad as the systemd service `dilla`: the user dillad, /usr/local/bin/dillad
with dilla_core_wasi.wasm beside it, /var/lib/dillad (0700) and /etc/dilla/dilla.toml
(0640 root:dillad). Prints the bootstrap invite link once, on stdout.
A fresh install also sets up the Bot, which dillad runs as its supervised child ([bot] enabled =
true): the user dillabot, /usr/local/bin/dillabot and /usr/local/lib/dilla/dilla-bot-core
(root-owned) and /var/lib/dillabot (0700 dillabot) with its runtime credential. There is no
dillabot.service. To upgrade the Bot, or to move a v1 Bot under dillad, run install-bot.sh --upgrade.

modes (exactly one):
  --behind-proxy         a reverse proxy terminates TLS (tls.mode = "behind_proxy");
                         TURN stays off
    --domain NAME        the public DNS name of the instance (instance.domain)
    --listen ADDR:PORT   the plain HTTP listener the proxy reaches (server.plain_listen)
    --trusted-proxy CIDR the proxy's own address, as narrow as you can (a /32);
                         repeatable (server.trusted_proxy_cidrs)
    --public-ip IP       the address clients send UDP --udp-port to (with Pangolin, the
                         Pangolin server's): instance.public_ip, and livekit.node_ip
                         unless --node-ip
    --no-media-ip        install without either; calls cannot reach the SFU from
                         outside this host until livekit.node_ip is set
  --public               dillad terminates TLS on 443/tcp (tls.mode = "acme_tls_alpn")
    --domain NAME        the public DNS name of the instance (instance.domain)
    --public-ip IP       the address clients reach the instance on (instance.public_ip)
    --agree-tos          accept the ACME CA's subscriber agreement (tls.agreed)
  --upgrade              back up the database to /var/backups/dilla/pre-upgrade-<UTC time>.tar.gz
                         with the installed binary and verify it (the newest 3 are kept),
                         then replace the binary and core, restart API and media services,
                         and run doctor; migrates livekit.mode from in_process to sidecar
                         once, saving dilla.toml.prev; rolls back a failed API restart.
                         Restarting the SFU ends every live call, so it first runs
                         `dillad media --rooms` and refuses, changing nothing, if a room
                         has participants or the check cannot be made
    --yes                upgrade anyway, ending any live calls (with --upgrade only)
    --no-backup          upgrade without the database backup (with --upgrade only)

options:
  --version TAG          the release to install, e.g. v0.1.0 (default: the tag this copy
                         was released with; a copy from git has none)
  --release-url URL      where the release assets are downloaded from (default:
                         https://github.com/dilla-chat/dilla/releases/download/TAG)
  --binary FILE          use this dillad binary instead of downloading one
  --core FILE            use this dilla_core_wasi.wasm instead of downloading one
  --bot-binary FILE      use this dillabot binary instead of downloading one (fresh install)
  --bot-helper FILE      use this dilla-bot-core helper instead of downloading one (fresh install)
  --sums FILE            the SHA256SUMS to check local files and downloaded assets against
  --insecure-skip-verify install local files without a --sums check
  --udp-port N           LiveKit's media port (livekit.udp_port, default 7882)
  --node-ip IP           the address LiveKit advertises for media (livekit.node_ip)
  --check-args           validate the arguments and exit without changing anything;
                         the release itself is not checked (download and checksums come later)
  -h, --help             show this help
USAGE
}

MODE=""
UPGRADE=0
ASSUME_YES=0
NO_BACKUP=0
CHECK_ARGS=0
DOMAIN=""
PUBLIC_IP=""
AGREE_TOS=0
LISTEN=""
TRUSTED=""
VERSION=""
RELEASE_URL=""
BINARY=""
BOT_BINARY=""
BOT_HELPER=""
CORE=""
SUMS=""
INSECURE=0
NO_MEDIA_IP=0
UDP_PORT="7882"
NODE_IP=""
SET_MODE_FLAGS=""

set_mode() {
	if [ -n "$MODE" ] && [ "$MODE" != "$1" ]; then
		die "give only one of --behind-proxy and --public"
	fi
	MODE="$1"
}
# Flags that only a first install reads; --upgrade refuses them.
saw() { SET_MODE_FLAGS="$SET_MODE_FLAGS $1"; }

# Flags take their value as "--flag value" or "--flag=value".
while [ "$#" -gt 0 ]; do
	flag="$1"
	value=""
	case "$flag" in
	--*=*)
		value="${flag#*=}"
		flag="${flag%%=*}"
		shift
		;;
	--behind-proxy | --public | --agree-tos | --upgrade | --yes | --no-backup | --check-args | --insecure-skip-verify | --no-media-ip | -h | --help)
		shift
		;;
	--domain | --public-ip | --listen | --trusted-proxy | --udp-port | --node-ip | --version | --release-url | --binary | --core | --sums | --bot-binary | --bot-helper)
		[ "$#" -ge 2 ] || die "$flag needs a value"
		value="$2"
		shift 2
		;;
	-*)
		usage
		die "unknown option $flag"
		;;
	*)
		usage
		die "unexpected argument $flag"
		;;
	esac
	case "$flag" in
	--behind-proxy)
		set_mode behind-proxy
		saw "$flag"
		;;
	--public)
		set_mode public
		saw "$flag"
		;;
	--upgrade) UPGRADE=1 ;;
	--yes) ASSUME_YES=1 ;;
	--no-backup) NO_BACKUP=1 ;;
	--check-args) CHECK_ARGS=1 ;;
	--insecure-skip-verify) INSECURE=1 ;;
	--no-media-ip)
		NO_MEDIA_IP=1
		saw "$flag"
		;;
	--domain)
		DOMAIN="$value"
		saw "$flag"
		;;
	--public-ip)
		PUBLIC_IP="$value"
		saw "$flag"
		;;
	--agree-tos)
		AGREE_TOS=1
		saw "$flag"
		;;
	--listen)
		LISTEN="$value"
		saw "$flag"
		;;
	--trusted-proxy)
		TRUSTED="$TRUSTED $value"
		saw "$flag"
		;;
	--udp-port)
		UDP_PORT="$value"
		saw "$flag"
		;;
	--node-ip)
		NODE_IP="$value"
		saw "$flag"
		;;
	--version) VERSION="$value" ;;
	--release-url) RELEASE_URL="${value%/}" ;;
	--binary) BINARY="$value" ;;
	--bot-binary)
		BOT_BINARY="$value"
		saw "$flag"
		;;
	--bot-helper)
		BOT_HELPER="$value"
		saw "$flag"
		;;
	--core) CORE="$value" ;;
	--sums) SUMS="$value" ;;
	-h | --help)
		usage
		exit 0
		;;
	*)
		usage
		die "unknown option $flag"
		;;
	esac
done

# ------------------------------------------------------------ validation ----
# Every value that reaches dilla.toml is checked against what dillad itself
# accepts, and against a strict character set: the file is edited as text, and
# a quote or a newline in a value would be TOML injection.

# A decimal number without leading zeros (TOML refuses 07882), at most $2.
valid_uint() {
	case "$1" in
	'' | *[!0-9]*) return 1 ;;
	0) ;;
	0*) return 1 ;;
	esac
	[ "${#1}" -le 6 ] && [ "$1" -le "$2" ]
}
valid_ipv4() {
	case "$1" in
	*[!0-9.]* | .* | *. | *..*) return 1 ;;
	esac
	old_ifs="$IFS"
	IFS=.
	# shellcheck disable=SC2086 # split on the dots
	set -- $1
	IFS="$old_ifs"
	[ "$#" -eq 4 ] || return 1
	for octet in "$@"; do
		valid_uint "$octet" 255 || return 1
	done
}
valid_ipv6() {
	case "$1" in
	'' | *[!0-9A-Fa-f:.]* | *:::*) return 1 ;;
	*:*:*) ;;
	*) return 1 ;;
	esac
	colons="$(printf '%s' "$1" | tr -cd ':')"
	[ "${#colons}" -le 7 ] || return 1
	case "$1" in
	*::*::*) return 1 ;;
	*.*) valid_ipv4 "${1##*:}" ;;
	esac
}
valid_ip() { valid_ipv4 "$1" || valid_ipv6 "$1"; }
valid_port() { valid_uint "$1" 65535 && [ "$1" -ge 1 ]; }
valid_cidr() {
	case "$1" in
	*/*/* | */) return 1 ;;
	*/*) ;;
	*) return 1 ;;
	esac
	if valid_ipv4 "${1%/*}"; then
		valid_uint "${1#*/}" 32
	else
		valid_ipv6 "${1%/*}" && valid_uint "${1#*/}" 128
	fi
}
valid_listen() {
	case "$1" in
	'' | *[!0-9A-Za-z.:\[\]-]*) return 1 ;;
	*:*) ;;
	*) return 1 ;;
	esac
	valid_port "${1##*:}"
}
valid_domain() {
	case "$1" in
	'' | *[!A-Za-z0-9.-]* | .* | *. | *..*) return 1 ;;
	*.*) return 0 ;;
	*) return 1 ;;
	esac
}

if [ "$UPGRADE" -eq 1 ]; then
	[ -z "$SET_MODE_FLAGS" ] || die "--upgrade keeps the installed network settings; drop$SET_MODE_FLAGS"
else
	[ "$ASSUME_YES" -eq 0 ] || die "--yes is for --upgrade"
	[ "$NO_BACKUP" -eq 0 ] || die "--no-backup is for --upgrade"
	[ -n "$MODE" ] || {
		usage
		die "choose a mode: --behind-proxy or --public (or --upgrade for an installed instance)"
	}
	valid_domain "$DOMAIN" || die "--domain must be a DNS name such as chat.example.org, got \"$DOMAIN\""
	valid_port "$UDP_PORT" || die "--udp-port must be a port number 1-65535 without leading zeros, got \"$UDP_PORT\""
	[ -z "$NODE_IP" ] || valid_ip "$NODE_IP" || die "--node-ip must be an IPv4 or IPv6 address, got \"$NODE_IP\""
	[ -z "$PUBLIC_IP" ] || valid_ip "$PUBLIC_IP" || die "--public-ip must be an IPv4 or IPv6 address, got \"$PUBLIC_IP\""
	if [ "$MODE" = behind-proxy ]; then
		[ -n "$LISTEN" ] || die "--behind-proxy needs --listen ADDR:PORT, the plain HTTP listener the proxy reaches"
		valid_listen "$LISTEN" || die "--listen must be ADDR:PORT such as 0.0.0.0:8080, got \"$LISTEN\""
		[ -n "$TRUSTED" ] || die "--behind-proxy needs at least one --trusted-proxy CIDR: dillad trusts X-Forwarded-For only from it"
		for cidr in $TRUSTED; do
			valid_cidr "$cidr" || die "--trusted-proxy must be a CIDR such as 10.0.0.5/32, got \"$cidr\""
		done
		[ "$AGREE_TOS" -eq 0 ] || die "--agree-tos is for --public: behind a proxy dillad requests no certificate"
		if [ -z "$PUBLIC_IP" ] && [ -z "$NODE_IP" ] && [ "$NO_MEDIA_IP" -eq 0 ]; then
			die "--behind-proxy needs --public-ip or --node-ip, the address clients send UDP $UDP_PORT to (with Pangolin, the Pangolin server's); without one, calls cannot reach the SFU from outside this host. Pass --no-media-ip to install without it anyway"
		fi
	else
		[ -z "$LISTEN" ] || die "--listen is for --behind-proxy; --public serves on 443"
		[ -z "$TRUSTED" ] || die "--trusted-proxy is for --behind-proxy; a direct listener must not honour X-Forwarded-For"
		[ "$NO_MEDIA_IP" -eq 0 ] || die "--no-media-ip is for --behind-proxy; --public needs --public-ip"
		[ -n "$PUBLIC_IP" ] || die "--public needs --public-ip, the address clients reach the instance on"
		[ "$AGREE_TOS" -eq 1 ] || die "--public needs --agree-tos: tls.agreed records your acceptance of the ACME CA's subscriber agreement, and this script has no standing to accept it for you"
	fi
fi

# Where the binary and the core come from, and how they are checked. A file
# that is downloaded is always checked; a local file is checked against
# --sums, or installed unchecked only with --insecure-skip-verify.
DOWNLOAD=0
[ -n "$BINARY" ] || DOWNLOAD=1
[ -n "$CORE" ] || DOWNLOAD=1
# A fresh install also installs the Bot (dillabot and dilla-bot-core); an upgrade leaves it to install-bot.sh.
if [ "$UPGRADE" -eq 0 ]; then
	[ -n "$BOT_BINARY" ] || DOWNLOAD=1
	[ -n "$BOT_HELPER" ] || DOWNLOAD=1
fi
if [ -n "$BINARY$CORE$BOT_BINARY$BOT_HELPER" ] && [ -z "$SUMS" ] && [ "$INSECURE" -eq 0 ]; then
	die "local binaries are checked against a SHA256SUMS: pass --sums FILE, or --insecure-skip-verify to install them unchecked"
fi
# How long the supervised Bot may take to appear under dilla.service, and how long it must then keep its pid.
BOT_START_SECONDS="${DILLA_BOT_START_SECONDS:-30}"
BOT_HEALTH_SECONDS="${DILLA_BOT_HEALTH_SECONDS:-15}"
for seconds in "$BOT_START_SECONDS" "$BOT_HEALTH_SECONDS"; do
	case "$seconds" in '' | *[!0-9]*) die "DILLA_BOT_START_SECONDS and DILLA_BOT_HEALTH_SECONDS must be whole numbers" ;; esac
	[ "${#seconds}" -le 4 ] || die "DILLA_BOT_START_SECONDS and DILLA_BOT_HEALTH_SECONDS must be below 10000"
done

[ -n "$VERSION" ] || VERSION="$DILLA_RELEASE_TAG"
if [ -n "$VERSION" ]; then
	case "$VERSION" in
	v[0-9]* | server-v[0-9]*) ;;
	*) die "--version must be a release tag such as server-v0.2.0 or v0.1.0, got \"$VERSION\"" ;;
	esac
	case "$VERSION" in
	*[!A-Za-z0-9.+_-]*) die "--version must be a release tag such as server-v0.2.0 or v0.1.0, got \"$VERSION\"" ;;
	esac
fi
if [ -z "$RELEASE_URL" ] && [ "$DOWNLOAD" -eq 1 ]; then
	[ -n "$VERSION" ] || die "this install.sh is not from a release, so it has no default version: pass --version <tag> (see https://github.com/dilla-chat/dilla/releases) or --release-url <url>"
	RELEASE_URL="https://github.com/dilla-chat/dilla/releases/download/$VERSION"
fi

if [ "$CHECK_ARGS" -eq 1 ]; then
	# Says what it checked (on stderr: the Proxmox helper reads stdout as the invite link), so an rc of 0 is not read as "this release exists and is good to install".
	echo "arguments are valid; the release was not checked" >&2
	exit 0
fi

# ------------------------------------------------------------------ host ----
[ "$(id -u)" = 0 ] || die "run this as root (inside the container or VM that will host dilla)"

ARCH_RAW="$(uname -m)"
case "$ARCH_RAW" in
x86_64 | amd64) ARCH=amd64 ;;
aarch64 | arm64) ARCH=arm64 ;;
*) die "unsupported architecture $ARCH_RAW: dillad is built for amd64 and arm64" ;;
esac

ROOT="${DILLA_INSTALL_ROOT:-}"
ROOT="${ROOT%/}"
BIN_DIR="$ROOT/usr/local/bin"
UNIT_PATH="$ROOT/etc/systemd/system/dilla.service"
MEDIA_UNIT_PATH="$ROOT/etc/systemd/system/dilla-media.service"
CONF_DIR="$ROOT/etc/dilla"
CONF="$CONF_DIR/dilla.toml"
DATA_DIR="$ROOT/var/lib/dillad"
BIN_NAME="dillad-linux-$ARCH"
CORE_NAME="dilla_core_wasi.wasm"
# The Bot, which dillad supervises ([bot] in dilla.toml): its binary, its native helper in /usr/local/lib/dilla, and its
# state, owned by its own user. It loads the core beside dillad (bot.wasi_module = '').
BOT_NAME="dillabot-linux-$ARCH"
BOT_HELPER_NAME="dilla-bot-core-linux-$ARCH"
LIB_DIR="$ROOT/usr/local/lib/dilla"
BOT_STATE="$ROOT/var/lib/dillabot"
# Where an upgrade puts its database archive, pre-upgrade-<UTC time>.tar.gz, and how many of those are kept.
BACKUP_DIR="$ROOT/var/backups/dilla"
BACKUP_KEEP=3

INSTALLED=0
if [ -e "$CONF" ]; then
	INSTALLED=1
elif [ -d "$DATA_DIR" ] && [ -n "$(ls -A "$DATA_DIR")" ]; then
	INSTALLED=1
fi
if [ "$UPGRADE" -eq 1 ]; then
	[ "$INSTALLED" -eq 1 ] || die "--upgrade found no instance: neither $CONF nor a non-empty $DATA_DIR exists; install first"
	[ -e "$CONF" ] || die "--upgrade found $DATA_DIR but no $CONF; restore the config before upgrading"
elif [ "$INSTALLED" -eq 1 ]; then
	die "an instance is already installed here ($CONF or $DATA_DIR exists); run with --upgrade to replace the binary and the core, which never touches the config or the data"
fi

STAGING_PREFIX="dilla-install"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/$STAGING_PREFIX.XXXXXXXXXX")"

# ------------------------------------------------------------- artefacts ----
have() { command -v "$1" >/dev/null 2>&1; }

# Only what is missing, and only when something has to be downloaded.
ensure_download_tools() {
	missing=""
	have curl || have wget || missing="curl"
	[ -s "$ROOT/etc/ssl/certs/ca-certificates.crt" ] || missing="$missing ca-certificates"
	[ -n "$missing" ] || return 0
	log "installing$missing with apt"
	DEBIAN_FRONTEND=noninteractive apt-get update >&2
	# shellcheck disable=SC2086 # one word per package
	DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends $missing >&2
}

fetch() { # URL OUT
	if have curl; then
		curl -fsSL --proto '=https,file' --proto-redir '=https' -o "$2" "$1" >&2 || die "download of $1 failed"
	else
		case "$1" in
		https://*) ;;
		*) die "download of $1 failed: wget fetches https:// only" ;;
		esac
		wget -q --https-only -O "$2" "$1" >&2 || die "download of $1 failed"
	fi
}

if [ "$DOWNLOAD" -eq 1 ]; then
	ensure_download_tools
fi

# CHECK holds the names that must match SHA256SUMS; UNCHECKED the local files
# that --insecure-skip-verify lets through.
CHECK=""
UNCHECKED=""
if [ -n "$BINARY" ]; then
	[ -s "$BINARY" ] || die "the dillad binary $BINARY is missing or empty"
	cp "$BINARY" "$WORK/$BIN_NAME"
	if [ -n "$SUMS" ]; then CHECK="$CHECK $BIN_NAME"; else UNCHECKED="$UNCHECKED $BIN_NAME"; fi
else
	log "downloading $BIN_NAME from $RELEASE_URL"
	fetch "$RELEASE_URL/$BIN_NAME" "$WORK/$BIN_NAME"
	CHECK="$CHECK $BIN_NAME"
fi
if [ -n "$CORE" ]; then
	[ -s "$CORE" ] || die "the wasi core $CORE is missing or empty"
	cp "$CORE" "$WORK/$CORE_NAME"
	if [ -n "$SUMS" ]; then CHECK="$CHECK $CORE_NAME"; else UNCHECKED="$UNCHECKED $CORE_NAME"; fi
else
	log "downloading $CORE_NAME from $RELEASE_URL"
	fetch "$RELEASE_URL/$CORE_NAME" "$WORK/$CORE_NAME"
	CHECK="$CHECK $CORE_NAME"
fi
# get_bot_asset LOCAL NAME: a fresh install's Bot asset, local or downloaded, under its release name in $WORK.
get_bot_asset() {
	if [ -n "$1" ]; then
		[ -s "$1" ] || die "the Bot asset $1 is missing or empty"
		cp "$1" "$WORK/$2"
		if [ -n "$SUMS" ]; then CHECK="$CHECK $2"; else UNCHECKED="$UNCHECKED $2"; fi
	else
		log "downloading $2 from $RELEASE_URL"
		fetch "$RELEASE_URL/$2" "$WORK/$2"
		CHECK="$CHECK $2"
	fi
}
if [ "$UPGRADE" -eq 0 ]; then
	get_bot_asset "$BOT_BINARY" "$BOT_NAME"
	get_bot_asset "$BOT_HELPER" "$BOT_HELPER_NAME"
fi

if [ -n "$CHECK" ]; then
	if [ -n "$SUMS" ]; then
		[ -f "$SUMS" ] || die "--sums $SUMS does not exist"
		cp "$SUMS" "$WORK/SHA256SUMS"
	else
		log "downloading SHA256SUMS from $RELEASE_URL"
		fetch "$RELEASE_URL/SHA256SUMS" "$WORK/SHA256SUMS"
	fi
	# An empty or short SHA256SUMS refuses: verification is decided by where the
	# files came from, never by what the SHA256SUMS file happens to hold.
	[ -s "$WORK/SHA256SUMS" ] || die "SHA256SUMS is empty; refusing to install unverified files"
	# Exactly one line per asset, by exact name, so a SHA256SUMS that leaves one
	# out cannot pass for both.
	: >"$WORK/check.sums"
	for name in $CHECK; do
		awk -v n="$name" '($2 == n || $2 == "*" n) && $1 ~ /^[0-9a-f]+$/ && length($1) == 64' "$WORK/SHA256SUMS" >"$WORK/line"
		[ "$(wc -l <"$WORK/line")" -eq 1 ] || die "SHA256SUMS does not hold exactly one SHA-256 line for $name; refusing to install unverified files"
		cat "$WORK/line" >>"$WORK/check.sums"
	done
	if ! (cd "$WORK" && sha256sum -c --strict --quiet check.sums) >&2; then
		die "checksum mismatch: the files do not match SHA256SUMS; nothing was installed"
	fi
	log "verified$CHECK against SHA256SUMS"
fi
if [ -n "$UNCHECKED" ]; then
	log "warning: --insecure-skip-verify: installing$UNCHECKED unverified"
fi

# Installs a file next to its destination and renames it over, so a running
# dillad keeps its open inode and an interrupted copy never leaves half a file.
put() { # SRC DEST MODE
	install -m "$3" "$1" "$2.new"
	mv -f "$2.new" "$2"
}

# keep_previous copies the installed binary, core and config to their *.prev names, for a rollback. All three copies are
# finished before the first is renamed over, so a full disk leaves the earlier set whole. cp -p and not put: the config
# must keep its owner and group. When the first rename is done, this run's archive is the one that pairs with dillad.prev.
keep_previous() {
	PREV_STAGED=1
	for kp_file in "$BIN_DIR/dillad" "$BIN_DIR/$CORE_NAME" "$CONF"; do
		cp -p "$kp_file" "$kp_file.prev.new" ||
			die "could not copy the installed release to $kp_file.prev (is the disk full?). Nothing was replaced"
	done
	trap '' HUP INT TERM # the three renames belong together
	mv -f "$BIN_DIR/dillad.prev.new" "$BIN_DIR/dillad.prev" || die "could not write $BIN_DIR/dillad.prev. Nothing was replaced"
	BACKUP_DISCARD=""
	kp_mixed="Nothing was replaced, but the *.prev files are of two releases now. Fix it and run the upgrade again, which writes all three"
	mv -f "$BIN_DIR/$CORE_NAME.prev.new" "$BIN_DIR/$CORE_NAME.prev" || die "could not write $BIN_DIR/$CORE_NAME.prev. $kp_mixed"
	mv -f "$CONF.prev.new" "$CONF.prev" || die "could not write $CONF.prev. $kp_mixed"
	PREV_STAGED=0
	trap - HUP INT TERM
}

write_media_unit() {
	cat >"$WORK/dilla-media.service" <<'UNIT'
[Unit]
Description=dilla media SFU
Documentation=https://github.com/dilla-chat/dilla/blob/main/docs/deploy/README.md
After=network-online.target
Wants=network-online.target
PartOf=dilla.service

[Service]
Type=simple
ExecStart=/usr/local/bin/dillad media --config=%E/dilla/dilla.toml
Restart=on-failure
RestartSec=5s
RestartPreventExitStatus=78
TimeoutStartSec=30s
TimeoutStopSec=25s
User=dillad
Group=dillad
StateDirectory=dillad
StateDirectoryMode=0700
ConfigurationDirectory=dilla
UMask=0077
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectProc=invisible
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
RestrictSUIDSGID=yes
LockPersonality=yes

[Install]
WantedBy=multi-user.target
UNIT
	put "$WORK/dilla-media.service" "$MEDIA_UNIT_PATH" 0644
}

livekit_mode() {
	awk '
		/^[[:space:]]*\[livekit\][[:space:]]*$/ { inside = 1; next }
		inside && /^[[:space:]]*\[/ { exit }
		inside && /^[[:space:]]*mode[[:space:]]*=/ {
			line = $0
			sub(/^[^=]*=[[:space:]]*/, "", line)
			sub(/[[:space:]]*#.*/, "", line)
			gsub(/["\047[:space:]]/, "", line)
			print line
			exit
		}
	' "$CONF"
}

set_livekit_mode() { # MODE
	awk -v mode="$1" '
		/^[[:space:]]*\[livekit\][[:space:]]*$/ { inside = 1 }
		inside && /^[[:space:]]*\[/ && $0 !~ /^[[:space:]]*\[livekit\][[:space:]]*$/ { inside = 0 }
		inside && /^[[:space:]]*mode[[:space:]]*=/ {
			sub(/mode[[:space:]]*=.*/, "mode = \047" mode "\047")
			found = 1
		}
		{ print }
		END { if (!found) exit 3 }
	' "$CONF" >"$WORK/dilla-sidecar.toml" || die "dilla.toml has no livekit.mode; cannot migrate it to a media sidecar"
	cp -p "$CONF" "$CONF.new"
	cat "$WORK/dilla-sidecar.toml" >"$CONF.new"
	mv -f "$CONF.new" "$CONF"
}

run_doctor() {
	DOCTOR_RC=0
	DOCTOR_OUT="$(runuser -u dillad -- "$BIN_DIR/dillad" doctor --config="$CONF" 2>&1)" || DOCTOR_RC=$?
}

doctor_and_report() {
	log "running dillad doctor"
	run_doctor
	printf '%s\n' "$DOCTOR_OUT" | sed 's/^/  /' >&2
	# Legs that need DNS for the domain, outbound HTTPS or the proxy: red until
	# those exist, which is expected on a fresh install. The udp leg is never red:
	# it reads WARN "not probed" by default and cannot prove the forward.
	PENDING="$(printf '%s\n' "$DOCTOR_OUT" | awk '$1 == "FAIL" && ($2 == "clock" || $2 == "certificate" || $2 == "turn") { printf "%s ", $2 }')"
	BROKEN="$(printf '%s\n' "$DOCTOR_OUT" | awk '$1 == "FAIL" && !($2 == "clock" || $2 == "certificate" || $2 == "turn") { printf "%s ", $2 }')"
	if [ -n "$PENDING" ]; then
		log "doctor: these checks need DNS, the network or the proxy set up first, and fail until DNS and the proxy are in place: $PENDING"
		log "        run the doctor again once they are: runuser -u dillad -- /usr/local/bin/dillad doctor --config=/etc/dilla/dilla.toml"
	fi
	if [ -n "$BROKEN" ]; then
		log "error: doctor found a problem with the install itself: $BROKEN"
		return 1
	fi
	if [ "$DOCTOR_RC" -ne 0 ] && [ -z "$PENDING" ]; then
		log "error: dillad doctor exited $DOCTOR_RC"
		return 1
	fi
	return 0
}

# schema_version BINARY: the database's schema version, as BINARY's `migrate status` reads it.
schema_version() {
	sv_out="$(runuser -u dillad -- "$1" migrate status --config="$CONF")" || return 1
	sv="$(printf '%s\n' "$sv_out" | awk '$1 == "current" { sub(/,$/, "", $2); print $2; exit }')"
	case "$sv" in '' | *[!0-9]*) return 1 ;; esac
	printf '%s\n' "$sv"
}

# rollback_stuck REASON: the rollback cannot prove the database is at a schema the previous binary
# reads, so the previous binary is NOT started (it refuses a newer schema, so the instance would
# stay down either way). The new binary stays in place, and the operator is told the ways out.
rollback_stuck() {
	log "error: dilla did not restart with the new binary, and the rollback stopped: $1"
	if [ "$STOPPED" -eq 1 ]; then
		log "dilla is stopped. The new binary is still $BIN_DIR/dillad; the previous one is $BIN_DIR/dillad.prev."
	else
		log "dilla could not be stopped, so systemd may still be restarting the new binary ($BIN_DIR/dillad); the previous one is $BIN_DIR/dillad.prev."
	fi
	if [ -z "${SCHEMA_AFTER:-}" ]; then
		log "First read the database's schema version with the previous binary:"
		log "    runuser -u dillad -- $BIN_DIR/dillad.prev migrate status --config=$CONF"
		log "If it prints \"current $SCHEMA_BEFORE\" (or lower), nothing was migrated: put the previous pair back and start it:"
		log "    systemctl stop dilla; cp -p $BIN_DIR/dillad.prev $BIN_DIR/dillad; cp -p $BIN_DIR/$CORE_NAME.prev $BIN_DIR/$CORE_NAME; systemctl start dilla"
		log "If it prints a higher current version, the new binary migrated it; then either:"
	else
		log "The database is at schema $SCHEMA_AFTER and the previous binary refuses anything above $SCHEMA_BEFORE, so do not put it back as it is. Either:"
	fi
	log "  1. fix what stopped the new release (journalctl -o cat -u dilla) and run: systemctl start dilla"
	if [ "${LIVEKIT_MODE_BEFORE:-}" = in_process ]; then
		log "     If returning to the previous binary, first stop dilla-media and restore $CONF.prev to $CONF."
	fi
	log "  2. or stop dilla, take the database back with the NEW binary, then put the previous pair back:"
	log "       runuser -u dillad -- $BIN_DIR/dillad migrate down --to=$SCHEMA_BEFORE --i-know-what-i-am-doing --config=$CONF"
	log "       cp -p $BIN_DIR/dillad.prev $BIN_DIR/dillad; cp -p $BIN_DIR/$CORE_NAME.prev $BIN_DIR/$CORE_NAME; systemctl start dilla"
	rs_next=3
	if [ -n "$BACKUP" ]; then
		rs_next=4
		log "  3. or, in a root shell, go back to the database as it was before this upgrade. It loses everything written since,"
		log "     ends every call and makes every client sync again; attachments stay in place. It needs room for one more copy of the database."
		log "       systemctl stop dilla"
		if [ "${LIVEKIT_MODE_BEFORE:-}" = in_process ]; then
			log "       systemctl disable --now dilla-media; cp -p $CONF.prev $CONF"
		fi
		log "       cp -p $BIN_DIR/dillad.prev $BIN_DIR/dillad; cp -p $BIN_DIR/$CORE_NAME.prev $BIN_DIR/$CORE_NAME"
		if [ "$(toml_value db driver)" = postgres ]; then
			log "       (on Postgres: now create an empty database and set db.dsn in $CONF to it; a restore refuses the one the new binary migrated)"
		fi
		log "       runuser -u dillad -- $BIN_DIR/dillad restore --config=$CONF --from=- <$BACKUP"
		log "       systemctl start dilla"
	fi
	log "  $rs_next. or, on SQLite, if one exists, restore the copy the new binary took before it migrated, <db.path>.pre-migration-<unix time>"
	log "     beside the database (it loses everything written since; dillad keeps the newest 3 such copies), then put the previous pair back as in 2"
	exit 1
}

# --- upgrade leftovers: begin (install.sh and install-bot.sh carry this block verbatim; install_bot_test.sh compares them) ---
# STAGING_PREFIX names this installer's staging directories: mktemp -d "${TMPDIR:-/tmp}/$STAGING_PREFIX.XXXXXXXXXX".
# The EXIT trap removes this run's; a run killed before its trap ran (SIGKILL, a power cut) leaves one behind.
#
# prune_staging, after a successful upgrade, removes those leftovers and nothing else: only an entry of
# ${TMPDIR:-/tmp} named "$STAGING_PREFIX." and ten letters or digits (the pattern above), that is a directory and not a
# symlink, owned by the user this run's own staging directory belongs to, untouched for over an hour (so a run going on
# beside this one keeps its own), and not this run's. Each removal is logged with its path and size. It never looks in
# the backup directory (/var/backups), at a *.tar.gz, or at any other path, and no option turns it into a backup
# cleaner. The rollback copies (*.prev) have one fixed name each, so every upgrade replaces the previous set and exactly
# one set is kept; there is no older generation to remove.
prune_staging() {
	ps_parent="${TMPDIR:-/tmp}"
	ps_parent="${ps_parent%/}"
	ps_uid="$(stat -c %u "$WORK")" || return 0
	for ps_dir in "$ps_parent/$STAGING_PREFIX".??????????; do
		ps_rand="${ps_dir##*/"$STAGING_PREFIX".}"
		case "$ps_rand" in *[!0-9A-Za-z]*) continue ;; esac
		# Fail closed: only a clear "different" (status 1) goes on; an error from -ef (status 2) skips the entry.
		# The -ef test's own status is the point: 1 = different, 2 = test error (fail closed).
		# shellcheck disable=SC2319,SC3013
		if [ "$ps_dir" -ef "$WORK" ]; then ps_same=0; else ps_same=$?; fi
		[ "$ps_same" -eq 1 ] || continue
		if [ -L "$ps_dir" ] || [ ! -d "$ps_dir" ]; then continue; fi
		[ "$(stat -c %u "$ps_dir")" = "$ps_uid" ] || continue
		[ -n "$(find "$ps_dir" -maxdepth 0 -mmin +60 2>/dev/null)" ] || continue
		ps_kib="$(du -sk "$ps_dir" 2>/dev/null | cut -f1)"
		if rm -rf "$ps_dir"; then
			log "removed the staging directory $ps_dir (${ps_kib:-?} KiB) an interrupted run left behind"
		else
			log "warning: could not remove the staging directory $ps_dir"
		fi
	done
}
# --- upgrade leftovers: end ---

# live_calls_preflight refuses (exit 1, nothing touched) while a room has participants or when the
# check cannot be made, unless --yes. It runs at the moment the upgrade is about to stop things:
# an answer from earlier does not count. `media --rooms` prints "no live rooms", or per room
# "<room><TAB><n> participants" followed by the participants' identities indented by two spaces.
live_calls_preflight() {
	_rooms=""
	if [ "$LIVEKIT_MODE_BEFORE" != sidecar ]; then
		_why="livekit.mode is $LIVEKIT_MODE_BEFORE, so the SFU runs inside dilla and its rooms cannot be listed; this upgrade restarts it and ends every live call"
	elif ! systemctl is-active --quiet dilla-media; then
		# A stopped SFU holds no rooms (a rollback stops dilla first, and dilla-media with it through PartOf).
		log "dilla-media is not running, so there are no live calls"
		return 0
	elif _rooms="$(runuser -u dillad -- "$BIN_DIR/dillad" media --rooms --config="$CONF")"; then
		_busy="$(printf '%s\n' "$_rooms" | awk -F'\t' '$2 ~ /^[1-9][0-9]* participants$/ { print "  " $1 ": " $2 }')"
		if [ -z "$_busy" ]; then
			case "$_rooms" in
			"no live rooms" | *participants*)
				log "no live rooms, so restarting dilla ends no call"
				return 0
				;;
			esac
			_why="dillad media --rooms printed something unexpected: $_rooms"
		else
			_why="there are live calls, and restarting the SFU disconnects everyone in them"
			log "live rooms:"
			printf '%s\n' "$_busy" | while IFS= read -r _line; do log "$_line"; done
		fi
	else
		_why="could not list the live rooms (runuser -u dillad -- $BIN_DIR/dillad media --rooms --config=$CONF failed)"
	fi
	if [ "$ASSUME_YES" -eq 1 ]; then
		log "warning: $_why; continuing because of --yes"
		return 0
	fi
	die "$_why. Nothing was changed. Try again when the rooms are empty, or pass --yes to upgrade anyway"
}

# --- bot health: begin (install.sh and install-bot.sh carry this block verbatim; install_bot_test.sh compares them) ---
# bot_pids PROCS UID prints the pids listed in the control-group file PROCS that are the Bot: every uid (real,
# effective, saved, filesystem) is UID, argv[0] is /usr/local/bin/dillabot, which bot-launch passes when it execs the
# Bot, and /proc/<pid>/exe, which the process cannot choose, resolves to that file. The Bot's helper and its sandbox
# run as the same user under other names.
bot_pids() {
	while IFS= read -r bp_pid; do
		case "$bp_pid" in '' | *[!0-9]*) continue ;; esac
		[ -r "$ROOT/proc/$bp_pid/status" ] || continue
		[ "$(awk '$1 == "Uid:" { print $2, $3, $4, $5 }' "$ROOT/proc/$bp_pid/status")" = "$2 $2 $2 $2" ] || continue
		[ "$(tr '\0' '\n' <"$ROOT/proc/$bp_pid/cmdline" 2>/dev/null | head -n 1)" = /usr/local/bin/dillabot ] || continue
		if [ "$(readlink "$ROOT/proc/$bp_pid/exe" 2>/dev/null)" != /usr/local/bin/dillabot ]; then
			log "warning: pid $bp_pid calls itself /usr/local/bin/dillabot but runs $(readlink "$ROOT/proc/$bp_pid/exe" 2>/dev/null || echo 'an unreadable executable'); it is not the Bot"
			continue
		fi
		printf '%s\n' "$bp_pid"
	done <"$1"
}
# bot_health checks the supervised Bot from outside, as root: dilla.service is active; exactly one process in its
# control group is the Bot, running as dillabot; it keeps that pid for BOT_HEALTH_SECONDS (the supervisor did not
# restart it); and its /proc status shows every capability set (CapInh, CapPrm, CapEff, CapBnd, CapAmb) empty and
# NoNewPrivs set. That last part is the check of the keeper's real non-root chain: dillad starts the keeper with the
# unit's ambient capabilities, the keeper starts bot-launch as dillabot, and bot-launch empties every set before it
# execs the Bot. It logs one line when the Bot passes, and "RED bot:" with the reason when it does not.
bot_health() {
	bh_uid="$(id -u dillabot 2>/dev/null)" || bh_uid=""
	[ -n "$bh_uid" ] || { log "RED bot: the dillabot user does not resolve"; return 1; }
	bh_cg="$(systemctl show -p ControlGroup --value dilla 2>/dev/null)" || bh_cg=""
	case "$bh_cg" in /*) ;; *) log "RED bot: systemd names no control group for dilla.service"; return 1 ;; esac
	bh_procs=""
	for bh_f in "$ROOT/sys/fs/cgroup$bh_cg/cgroup.procs" "$ROOT/sys/fs/cgroup/unified$bh_cg/cgroup.procs" "$ROOT/sys/fs/cgroup/systemd$bh_cg/cgroup.procs"; do
		if [ -r "$bh_f" ]; then bh_procs="$bh_f"; break; fi
	done
	bh_pid=""
	bh_waited=0
	while :; do
		systemctl is-active --quiet dilla || { log "RED bot: dilla.service is not active; read journalctl -o cat -u dilla"; return 1; }
		bh_now=""
		[ -z "$bh_procs" ] || bh_now="$(bot_pids "$bh_procs" "$bh_uid")"
		if [ "$(printf '%s\n' "$bh_now" | grep -c .)" -gt 1 ]; then
			log "RED bot: more than one Bot process runs under dilla.service: $(printf '%s' "$bh_now" | tr '\n' ' ')"
			return 1
		fi
		if [ -z "$bh_pid" ]; then
			if [ -n "$bh_now" ]; then
				bh_pid="$bh_now"
				bh_waited=0
				continue
			fi
			[ "$bh_waited" -lt "$BOT_START_SECONDS" ] || {
				log "RED bot: no Bot process runs under dilla.service after ${BOT_START_SECONDS}s; read journalctl -o cat -u dilla"
				return 1
			}
		else
			[ "$bh_now" = "$bh_pid" ] || {
				log "RED bot: the Bot (pid $bh_pid) did not stay up for ${BOT_HEALTH_SECONDS}s; read journalctl -o cat -u dilla"
				return 1
			}
			[ "$bh_waited" -lt "$BOT_HEALTH_SECONDS" ] || break
		fi
		sleep 1
		bh_waited=$((bh_waited + 1))
	done
	bh_status="$ROOT/proc/$bh_pid/status"
	bh_sets="$(awk '$1 ~ /^Cap(Inh|Prm|Eff|Bnd|Amb):$/ { n++ } END { print n + 0 }' "$bh_status" 2>/dev/null)" || bh_sets=0
	[ "$bh_sets" = 5 ] || { log "RED bot: could not read the Bot's (pid $bh_pid) five capability sets from its /proc status"; return 1; }
	bh_caps="$(awk '$1 ~ /^Cap(Inh|Prm|Eff|Bnd|Amb):$/ && $2 !~ /^0+$/ { printf "%s%s=%s", sep, substr($1, 1, length($1) - 1), $2; sep = " " }' "$bh_status")"
	[ -z "$bh_caps" ] || { log "RED bot: the Bot (pid $bh_pid) holds capabilities: $bh_caps; it must hold none"; return 1; }
	[ "$(awk '$1 == "NoNewPrivs:" { print $2 }' "$bh_status")" = 1 ] || { log "RED bot: the Bot (pid $bh_pid) runs without no_new_privs"; return 1; }
	log "the Bot runs under dilla.service as dillabot (pid $bh_pid), holding no capabilities"
}
# --- bot health: end ---

# --- pre-upgrade backup ---
# The database as it was before this upgrade, as `dillad backup` writes it: made and verified by the INSTALLED binary
# while dilla keeps serving, before anything is replaced. It leaves the attachments out: an upgrade never touches them,
# and `dillad restore` keeps the ones in place. The archive holds the instance keys, so the directory is root's (0700)
# and the file is 0600 from its first byte.

# toml_value TABLE KEY: KEY's value in [TABLE] of dilla.toml, without quotes or a trailing comment; empty when absent.
toml_value() {
	awk -v t="[$1]" -v k="$2" '
		{ line = $0; sub(/^[ \t]+/, "", line) }
		line ~ /^\[/ { inside = (index(line, t) == 1); next }
		inside && line ~ ("^" k "[ \t]*=") {
			sub(/^[^=]*=[ \t]*/, "", line)
			q = substr(line, 1, 1)
			if (q == "\"" || q == "\047") {
				line = substr(line, 2)
				sub(q ".*", "", line)
			} else {
				sub(/[ \t]*(#.*)?$/, "", line)
			}
			print line
			exit
		}
	' "$CONF"
}

# backup_die MESSAGE: every way the backup can fail ends here, with the installed release running as before.
backup_die() {
	die "$*. Nothing was replaced. Fix it and run the upgrade again, or pass --no-backup to upgrade without a backup"
}

# free_kib DIR sets DF_FREE to the KiB free on DIR's file system, and DF_DEV to its device number. What it is mounted from
# does not tell two apart: every tmpfs and every overlay has the same name.
free_kib() {
	# Counted from the capacity column ("12%"), because the source's name may hold spaces.
	DF_FREE="$(df -Pk "$1" | awk 'NR == 2 {
		for (i = 5; i <= NF; i++) if ($i ~ /^[0-9]+%$/) break
		print $(i - 1)
	}')" || DF_FREE=""
	DF_DEV="$(stat -L -c %d "$1")" || backup_die "could not read which file system holds $1"
	case "$DF_FREE" in '' | *[!0-9]*) backup_die "could not read how much space is free in $1 (df -Pk)" ;; esac
}

# backup_space stops the upgrade when the backup may not fit. It needs room twice: dillad first writes a snapshot of the
# database under the data directory, then the archive goes to BACKUP_DIR. Each is counted as the whole database (the
# archive is compressed, but by how much is not known), a tenth on top and 64 MiB to spare for the running service.
# A Postgres database cannot be measured from here, so there the size of each file is limited instead: BACKUP_LIMIT KiB,
# a third of the free space, or two thirds of the smaller one's when each file has a file system of its own. So a third
# always stays free.
backup_space() {
	bs_data="$(toml_value instance data_dir)"
	[ -n "$bs_data" ] || bs_data=/var/lib/dilla # dillad's default
	# What killed backups left. It may take the very room this one needs, but it is not provably ours to remove.
	BACKUP_SCRATCH_OLD=""
	for bs_dir in "$bs_data"/.backup-*; do
		is_snapshot_dir "$bs_dir" || continue
		BACKUP_SCRATCH_OLD="$BACKUP_SCRATCH_OLD ${bs_dir##*/}"
		if snapshot_in_use "$bs_dir"; then continue; fi
		bs_kib="$(du -sk "$bs_dir" 2>/dev/null | cut -f1)"
		log "warning: an interrupted backup seems to have left $bs_dir ($((${bs_kib:-0} / 1024)) MiB)"
		log "         if no \`dillad backup\` is running, remove it: runuser -u dillad -- rm -rf $bs_dir"
	done
	free_kib "$bs_data"
	bs_data_free="$DF_FREE"
	bs_data_dev="$DF_DEV"
	free_kib "$BACKUP_DIR"
	# One file system for both, also when they are subvolumes or datasets that share one pool's free space: that shows as
	# nearly the same figure twice (within 64 MiB, since the server writes between the two reads).
	bs_apart=$((DF_FREE - bs_data_free))
	bs_shared=0
	if [ "$DF_DEV" = "$bs_data_dev" ] || [ "${bs_apart#-}" -le 65536 ]; then bs_shared=1; fi
	BACKUP_LIMIT=""
	if [ "$(toml_value db driver)" = postgres ]; then
		bs_free="$bs_data_free"
		bs_where="$bs_data"
		if [ "$DF_FREE" -lt "$bs_free" ]; then
			bs_free="$DF_FREE"
			bs_where="$BACKUP_DIR"
		fi
		[ "$bs_free" -ge 196608 ] ||
			backup_die "too little disk space for the backup: it needs at least 192 MiB free in $bs_where, which has $((bs_free / 1024)) MiB"
		BACKUP_LIMIT=$((bs_free / 3))
		BACKUP_SHARE="a third"
		if [ "$bs_shared" -eq 0 ]; then
			BACKUP_LIMIT=$((bs_free * 2 / 3))
			BACKUP_SHARE="two thirds"
		fi
		return 0
	fi
	bs_db="$(toml_value db path)"
	[ -n "$bs_db" ] || bs_db=/var/lib/dilla/dilla.db # dillad's default
	bs_bytes="$(stat -L -c %s "$bs_db" 2>/dev/null)" ||
		backup_die "could not find the database at $bs_db (db.path in $CONF), so the space the backup needs is not known; the installer reads db.driver and db.path only as lines of their own under [db]"
	bs_wal="$(stat -L -c %s "$bs_db-wal" 2>/dev/null)" || bs_wal=0
	bs_need=$(((bs_bytes + bs_wal) * 11 / 10240 + 65536))
	if [ "$bs_shared" -eq 1 ]; then
		[ "$bs_data_free" -ge $((bs_need * 2)) ] ||
			backup_die "too little disk space for the backup: it needs $(((bs_need * 2 + 1023) / 1024)) MiB free on the file system that holds $bs_data and $BACKUP_DIR, which has $((bs_data_free / 1024)) MiB"
		return 0
	fi
	[ "$bs_data_free" -ge "$bs_need" ] ||
		backup_die "too little disk space for the backup: it needs $(((bs_need + 1023) / 1024)) MiB free in $bs_data, which has $((bs_data_free / 1024)) MiB"
	[ "$DF_FREE" -ge "$bs_need" ] ||
		backup_die "too little disk space for the backup: it needs $(((bs_need + 1023) / 1024)) MiB free in $BACKUP_DIR, which has $((DF_FREE / 1024)) MiB"
}

# is_upgrade_backup PATH SUFFIX: PATH is a regular file this installer named, pre-upgrade-<UTC>SUFFIX.
is_upgrade_backup() {
	iu_stamp="${1##*/pre-upgrade-}"
	iu_stamp="${iu_stamp%"$2"}"
	case "$iu_stamp" in
	[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]T[0-9][0-9][0-9][0-9][0-9][0-9]Z) ;;
	*) return 1 ;;
	esac
	[ -f "$1" ] && [ ! -L "$1" ]
}

# prune_upgrade_backups keeps the newest BACKUP_KEEP archives, by the time in the name. This run's is always one of
# them, whatever the clock says. No other file in BACKUP_DIR is ever removed.
prune_upgrade_backups() {
	pb_count=0
	for pb_file in "$BACKUP_DIR"/pre-upgrade-*.tar.gz; do
		if is_upgrade_backup "$pb_file" .tar.gz; then pb_count=$((pb_count + 1)); fi
	done
	for pb_file in "$BACKUP_DIR"/pre-upgrade-*.tar.gz; do
		[ "$pb_count" -gt "$BACKUP_KEEP" ] || break
		is_upgrade_backup "$pb_file" .tar.gz || continue
		[ "$pb_file" != "$BACKUP" ] || continue
		if rm -f "$pb_file"; then
			log "removed the old pre-upgrade backup $pb_file"
			pb_count=$((pb_count - 1))
		else
			log "warning: could not remove the old pre-upgrade backup $pb_file"
		fi
	done
}

# backup_run COMMAND...: becomes the installed dillad, run as the service user, with every file it writes held to
# BACKUP_LIMIT KiB when that is set. ulimit counts blocks of 512 bytes, but bash, when it was not started as sh, counts
# 1024 until POSIXLY_CORRECT is set. Only for the background: a shell answers a signal at once while it waits for a
# background command, but only after a foreground one has ended.
backup_run() {
	# shellcheck disable=SC2034 # read by bash itself
	POSIXLY_CORRECT=1
	[ -z "$BACKUP_LIMIT" ] || ulimit -f $((BACKUP_LIMIT * 2))
	exec runuser -u dillad -- "$BIN_DIR/dillad" "$@"
}

backup_before_upgrade() {
	install -d -m 0700 -o root -g root "$BACKUP_DIR" || backup_die "could not create $BACKUP_DIR"
	# A run killed in the middle of a backup leaves a partial archive, which holds the keys and is of no use.
	for bb_file in "$BACKUP_DIR"/pre-upgrade-*.tar.gz.partial; do
		if is_upgrade_backup "$bb_file" .tar.gz.partial; then rm -f "$bb_file"; fi
	done
	backup_space
	while :; do
		bb_dest="$BACKUP_DIR/pre-upgrade-$(date -u +%Y%m%dT%H%M%SZ).tar.gz"
		[ -e "$bb_dest" ] || [ -L "$bb_dest" ] || break
		sleep 1
	done
	(umask 077 && set -C && : >"$bb_dest.partial") || backup_die "could not write in $BACKUP_DIR"
	BACKUP_DISCARD="$bb_dest"
	log "backing up the database with the installed dillad; dilla keeps running, and a large database takes a while"
	bb_rc=0
	BACKUP_SCRATCH=1
	BACKUP_RUNNING=1
	backup_run backup --config="$CONF" --include-blobs=false --out=- >>"$bb_dest.partial" 2>"$WORK/backup.err" &
	wait "$!" || bb_rc=$?
	BACKUP_RUNNING=0
	if [ "$bb_rc" -ne 0 ]; then
		sed 's/^/  /' "$WORK/backup.err" >&2
		if [ -n "$BACKUP_LIMIT" ] && grep -q 'file too large' "$WORK/backup.err"; then
			backup_die "too little disk space for the backup: the database needs more than the $((BACKUP_LIMIT / 1024)) MiB each of its two files may take, $BACKUP_SHARE of what is free; the files go to $bs_data and $BACKUP_DIR"
		fi
		# A usage error exits 2, and so does a Go panic: only dillad's own words say that it does not know the command.
		if [ "$bb_rc" -eq 2 ] && grep -qE '^dillad: unknown verb|^flag provided but not defined|^dillad backup: unknown sub-verb' "$WORK/backup.err"; then
			bb_rc=old
		fi
		case "$bb_rc" in
		old) backup_die "the installed dillad cannot make this backup: \`dillad backup --include-blobs\` and \`dillad backup verify\` came with release v0.1.0-web3" ;;
		69) backup_die "the backup failed: dillad could not read the database" ;;
		73 | 74) backup_die "the backup failed: dillad could not read or write a file (a full disk, or a permission)" ;;
		75) backup_die "the backup failed: the data directory is in use by a restore, or the instance changed during the backup" ;;
		78) backup_die "the backup failed: dillad refused the configuration or the database's schema" ;;
		*) backup_die "the backup failed: dillad backup exited $bb_rc" ;;
		esac
	fi
	BACKUP_SCRATCH=0
	BACKUP_RUNNING=1
	backup_run backup verify --from=- <"$bb_dest.partial" >"$WORK/backup.err" 2>&1 &
	wait "$!" || bb_rc=$?
	BACKUP_RUNNING=0
	if [ "$bb_rc" -ne 0 ]; then
		sed 's/^/  /' "$WORK/backup.err" >&2
		backup_die "the backup did not pass \`dillad backup verify\`"
	fi
	sync "$bb_dest.partial" 2>/dev/null || sync
	mv "$bb_dest.partial" "$bb_dest" || backup_die "could not name the backup $bb_dest"
	BACKUP="$bb_dest"
	log "the database as it is now is backed up and verified: $BACKUP (it holds the instance keys: keep it private)"
}

# ---------------------------------------------------------------- upgrade ----
if [ "$UPGRADE" -eq 1 ]; then
	log "upgrading $BIN_DIR/dillad and $BIN_DIR/$CORE_NAME"
	LIVEKIT_MODE_BEFORE="$(livekit_mode)"
	case "$LIVEKIT_MODE_BEFORE" in
	in_process | sidecar) ;;
	*) die "livekit.mode is $LIVEKIT_MODE_BEFORE; the upgrade supports in_process or sidecar" ;;
	esac
	# The schema the previous binary runs on. The new binary migrates the database when it
	# starts, and a dillad refuses a database newer than its own migrations, so a rollback must
	# first take the database back to this version, with the new binary (the only one that knows
	# the way down).
	SCHEMA_BEFORE="$(schema_version "$BIN_DIR/dillad")" ||
		die "could not read the database's schema version with the installed binary (runuser -u dillad -- $BIN_DIR/dillad migrate status --config=$CONF); nothing was changed"
	# Asked before the backup, so that a refusal comes at once.
	live_calls_preflight
	# Until keep_previous has renamed its copies, which it makes without a backup too.
	trap 'backup_interrupted 129' HUP
	trap 'backup_interrupted 130' INT
	trap 'backup_interrupted 143' TERM
	if [ "$NO_BACKUP" -eq 1 ]; then
		log "warning: --no-backup: upgrading without a backup of the database"
	else
		backup_before_upgrade
		# The backup can take minutes, and a call may have started meanwhile. Last check before anything is
		# replaced or stopped.
		if [ "$ASSUME_YES" -eq 0 ]; then
			log "checking for live calls again, now that the backup is made; if one has started, this backup is removed again"
			live_calls_preflight
		fi
	fi
	# The previous pair stays beside the new one, for the rollback below and by hand.
	keep_previous
	# Pruned only now: until dillad.prev is in place, an upgrade that stops must not have pushed out the archive that
	# pairs with the earlier one.
	[ -z "$BACKUP" ] || prune_upgrade_backups
	put "$WORK/$BIN_NAME" "$BIN_DIR/dillad" 0755
	put "$WORK/$CORE_NAME" "$BIN_DIR/$CORE_NAME" 0644
	write_media_unit
	systemctl daemon-reload >&2 || die "systemd could not load dilla-media.service"
	if [ "$LIVEKIT_MODE_BEFORE" = in_process ]; then
		log "moving the SFU into dilla-media.service"
		systemctl stop dilla >&2 || die "could not stop the previous in-process SFU"
		set_livekit_mode sidecar
	fi
	if ! systemctl enable --now dilla-media >&2 || ! runuser -u dillad -- "$BIN_DIR/dillad" media --probe --config="$CONF" >&2; then
		log "error: dilla-media did not start; restoring the previous binary and config"
		[ "$LIVEKIT_MODE_BEFORE" = sidecar ] || systemctl disable --now dilla-media >&2 || :
		[ "$LIVEKIT_MODE_BEFORE" = sidecar ] || cp -p "$CONF.prev" "$CONF"
		put "$BIN_DIR/dillad.prev" "$BIN_DIR/dillad" 0755
		put "$BIN_DIR/$CORE_NAME.prev" "$BIN_DIR/$CORE_NAME" 0644
		[ "$LIVEKIT_MODE_BEFORE" = sidecar ] || systemctl start dilla >&2 || :
		die "the media service did not start; read journalctl -o cat -u dilla-media"
	fi
	log "restarting dilla"
	if ! systemctl restart dilla >&2; then
		log "error: dilla did not restart with the new binary"
		# Stopped first: systemd restarts a failed dilla on its own (Restart=on-failure), and each
		# start of the new binary would migrate the database up again.
		STOPPED=1
		systemctl stop dilla >&2 || STOPPED=0
		# Read with the PREVIOUS binary: it loaded this dilla.toml a minute ago, and its `migrate
		# status` reports a newer schema without refusing it. The new binary may refuse the config
		# (a release that validates it more strictly), in which case it never migrated anything.
		SCHEMA_AFTER=""
		SCHEMA_AFTER="$(schema_version "$BIN_DIR/dillad.prev")" || {
			SCHEMA_AFTER=""
			rollback_stuck "could not read the database's schema version with the previous binary"
		}
		if [ "$SCHEMA_AFTER" -gt "$SCHEMA_BEFORE" ]; then
			# The new binary got past its config load and migrated, so it can take the database down.
			[ "$STOPPED" -eq 1 ] || rollback_stuck "dilla could not be stopped, so the database cannot be migrated down safely"
			log "the new binary migrated the database from schema $SCHEMA_BEFORE to $SCHEMA_AFTER; taking it back to $SCHEMA_BEFORE"
			runuser -u dillad -- "$BIN_DIR/dillad" migrate down --to="$SCHEMA_BEFORE" --i-know-what-i-am-doing --config="$CONF" >&2 ||
				rollback_stuck "migrate down --to=$SCHEMA_BEFORE failed"
		fi
		log "putting the previous binary and core back"
		if [ "$LIVEKIT_MODE_BEFORE" = in_process ]; then
			systemctl disable --now dilla-media >&2 || :
			cp -p "$CONF.prev" "$CONF"
		fi
		put "$BIN_DIR/dillad.prev" "$BIN_DIR/dillad" 0755
		put "$BIN_DIR/$CORE_NAME.prev" "$BIN_DIR/$CORE_NAME" 0644
		if systemctl restart dilla >&2; then
			die "the upgrade failed and was rolled back; the previous release is running. Read why with: journalctl -o cat -u dilla"
		fi
		die "the upgrade failed and was rolled back, but dilla did not start with the previous binary either; read its log with: journalctl -o cat -u dilla"
	fi
	doctor_and_report || exit 1
	log "restarting the sidecar SFU on the new binary; this disconnects everyone in a call, and not every client rejoins"
	if ! systemctl restart dilla-media >&2 || ! runuser -u dillad -- "$BIN_DIR/dillad" media --probe --config="$CONF" >&2; then
		die "the API upgraded, but dilla-media did not become ready; read journalctl -o cat -u dilla-media"
	fi
	log "upgrade done; the previous binary, core and config are kept as $BIN_DIR/dillad.prev, $CORE_NAME.prev and $CONF.prev"
	[ -z "$BACKUP" ] || log "the database as it was before the upgrade is $BACKUP"
	prune_staging
	log "dilla.service was not rewritten; compare it with the release's deploy/dilla.service"
	if [ -e "$ROOT/etc/systemd/system/dillabot.service" ] || [ -e "$BIN_DIR/dillabot" ]; then
		# The Bot ships with dillad: install-bot.sh installs its binaries and dilla.service, and retires a v1 dillabot.service.
		log "now upgrade the Bot to the same release: sh install-bot.sh --upgrade"
	fi
	exit 0
fi

# ---------------------------------------------------------------- install ----
log "installing dillad ($ARCH) per docs/deploy §3"
mkdir -p "$BIN_DIR" "$ROOT/etc/systemd/system"
put "$WORK/$BIN_NAME" "$BIN_DIR/dillad" 0755
# Beside the binary: dillad looks for the wasi core in its own executable's directory.
put "$WORK/$CORE_NAME" "$BIN_DIR/$CORE_NAME" 0644
# The Bot's binaries, root-owned and never group- or world-writable, in root-owned directories: dillad's bot-keeper
# refuses to start anything else (it checks every component of each path).
install -d -m 0755 -o root -g root "$LIB_DIR"
install -m 0755 -o root -g root "$WORK/$BOT_NAME" "$BIN_DIR/dillabot.new"
mv -f "$BIN_DIR/dillabot.new" "$BIN_DIR/dillabot"
install -m 0755 -o root -g root "$WORK/$BOT_HELPER_NAME" "$LIB_DIR/dilla-bot-core.new"
mv -f "$LIB_DIR/dilla-bot-core.new" "$LIB_DIR/dilla-bot-core"
log "installed dillabot and dilla-bot-core (root:root 0755)"

# deploy/dilla.service, verbatim (deploy/install_test.sh compares the two).
cat >"$WORK/dilla.service" <<'UNIT'
[Unit]
Description=dilla server (dillad)
Documentation=https://github.com/dilla-chat/dilla/blob/main/docs/deploy/README.md
After=network-online.target dilla-media.service
Wants=network-online.target dilla-media.service

[Service]
Type=notify
NotifyAccess=main
ExecStart=/usr/local/bin/dillad serve --config=%E/dilla/dilla.toml
Restart=on-failure
RestartSec=5s
# exit.Config (78) means the operator must fix dilla.toml; restarting would loop.
RestartPreventExitStatus=78
# WatchdogSec is deliberately NOT set: dillad sends READY=1 and nothing else over
# NOTIFY_SOCKET, so a watchdog would have systemd abort a healthy service after
# the first interval.
# ACME issuance plus goose migrations plus the pre-migration VACUUM INTO can
# exceed the 90 s default on a large SQLite file. The one-time compaction of a database that predates
# auto_vacuum=INCREMENTAL (VACUUM, then a WAL checkpoint) runs inside this budget, before the service is ready.
TimeoutStartSec=300s
TimeoutStopSec=45s
# KillMode=mixed: a stop sends SIGTERM to serve alone, which stops the Bot it supervises through the bot-keeper
# (SIGTERM, a 10 s grace, then SIGKILL) and only then exits; the keeper ends when serve's control socket closes. The
# default, control-group, would SIGTERM the keeper and the Bot at once and skip the Bot's orderly shutdown. Anything
# still running when serve has exited, or at TimeoutStopSec, is SIGKILLed as before.
KillMode=mixed

User=dillad
Group=dillad
StateDirectory=dillad
# The default is 0755; this directory holds instances.key_history, the franking
# key and the database.
StateDirectoryMode=0700
ConfigurationDirectory=dilla
UMask=0077
# /run/dillad: dillad creates /run/dillad/bot (mode 0750, group dillabot) there and listens on
# /run/dillad/bot/gateway.sock for the Bot it supervises ([bot] in dilla.toml). systemd removes it at stop.
RuntimeDirectory=dillad
# The Bot runs inside this unit's sandbox as the dillabot user, and keeps its state and keys in
# /var/lib/dillabot (owned by dillabot, mode 0700, so dillad itself cannot read them). ProtectSystem=strict
# would otherwise leave that directory read-only to the Bot. The "-" keeps an instance without the Bot
# (no such directory) starting: systemd otherwise refuses to set up the namespace.
ReadWritePaths=-/var/lib/dillabot
# MemorySwapMax=0: the Bot's store (SQLite3 Multiple Ciphers) cannot lock its pages in memory, so the unit
# forbids swap instead (cgroup v2): the store key and decrypted pages are never written to swap.
MemorySwapMax=0

# CAP_NET_BIND_SERVICE: how a non-root process binds 443/tcp.
# CAP_SETUID CAP_SETGID: only for the bot-keeper child, which dillad starts before it opens any listener and
# which uses them for one thing, to start the configured Bot executable as the configured Bot user. The
# serving dillad drops both from every set (effective, permitted, inheritable, ambient and bounding) right
# after starting the keeper; `dillad bot-launch` drops every capability before it execs the Bot.
# CAP_SETPCAP: what lets the serving process and bot-launch remove those from the bounding set; both drop it
# as well, so only the keeper keeps it.
# CAP_KILL: only for the keeper too, which stops the Bot (SIGTERM, then SIGKILL) and tells it its
# installations changed (SIGHUP). The Bot runs as another user, and signalling another user's process needs
# CAP_KILL; without it every stop waits out TimeoutStopSec. The serving dillad drops it with the others, and
# bot-launch drops it before it execs the Bot, so only the keeper keeps it.
AmbientCapabilities=CAP_NET_BIND_SERVICE CAP_SETUID CAP_SETGID CAP_SETPCAP CAP_KILL
CapabilityBoundingSet=CAP_NET_BIND_SERVICE CAP_SETUID CAP_SETGID CAP_SETPCAP CAP_KILL
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
# DevicePolicy=closed instead of PrivateDevices=yes: the Bot's bubblewrap sandbox mounts /proc and /dev
# inside its own user namespace, and PrivateDevices blocks that nested mount in the supported Debian LXC
# deployment (the dillabot unit made the same change). DevicePolicy=closed still denies every device node
# but the pseudo devices (/dev/null, /dev/zero, /dev/random, ...).
DevicePolicy=closed
ProtectProc=invisible
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
# AF_NETLINK is required, not optional: Go's net.Interfaces reads the interface
# addresses over netlink, and LiveKit's SFU setup and pion/turn's network both
# call it. Without it serve fails at start with "netlinkrib: address family not
# supported by protocol".
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
# RestrictSUIDSGID is deliberately NOT set: it blocks bubblewrap's bind mounts in this LXC, as the dillabot
# unit found. NoNewPrivileges=yes still means no set-id binary can gain privileges, for dillad or the Bot.
LockPersonality=yes
# MemoryDenyWriteExecute is deliberately NOT set: wazero's compiler back end
# writes and then executes generated machine code, so setting it would make the
# MLS path fail at runtime rather than at start. A blind copy of a hardening
# template is exactly how that regression arrives.

[Install]
WantedBy=multi-user.target
UNIT
put "$WORK/dilla.service" "$UNIT_PATH" 0644

# deploy/dilla-media.service, verbatim.
write_media_unit

if getent passwd dillad >/dev/null 2>&1; then
	log "the dillad user exists"
else
	useradd --system --user-group --no-create-home --home-dir /var/lib/dillad --shell /usr/sbin/nologin dillad >&2
fi
# The Bot's own user: its keys live in /var/lib/dillabot, out of dillad's reach. dillad joins its group because it
# hands the Bot socket's directory (/run/dillad/bot) to that group; serve refuses to start the Bot otherwise.
if getent passwd dillabot >/dev/null 2>&1; then
	log "the dillabot user exists"
else
	useradd --system --user-group --no-create-home --home-dir /var/lib/dillabot --shell /usr/sbin/nologin dillabot >&2
fi
usermod -aG dillabot dillad >&2
install -d -m 0700 -o dillabot -g dillabot "$BOT_STATE"

# init needs --public-ip and --agree-tos whatever the mode. Behind a proxy
# without an address it gets loopback, and both values are corrected below.
INIT_IP="$PUBLIC_IP"
[ -n "$INIT_IP" ] || INIT_IP="127.0.0.1"
log "initialising the instance"
# init writes the config straight to $CONF, so its directory exists first.
install -d -m 0755 "$CONF_DIR"
INIT_OUT="$("$BIN_DIR/dillad" init --config="$CONF" --data-dir="$DATA_DIR" --domain="$DOMAIN" --public-ip="$INIT_IP" --agree-tos)" ||
	die "dillad init failed"
LINK="$(printf '%s\n' "$INIT_OUT" | sed -n 's|^bootstrap invite.*: \(https://[^ ]*\)$|\1|p' | head -n 1)"
# Everything init printed except the link itself, which has one destination.
printf '%s\n' "$INIT_OUT" | grep -v '^bootstrap invite' >&2 || :
[ -n "$LINK" ] || die "dillad init did not print a bootstrap invite link"
POST_INIT=1

# toml_set TABLE KEY VALUE: replaces the value of KEY in [TABLE] of the file
# init wrote. VALUE is TOML text; its characters were validated above.
toml_set() {
	awk -v t="[$1]" -v k="$2" -v v="$3" '
		{ line = $0; sub(/^[ \t]+/, "", line) }
		line ~ /^\[/ { inside = (line == t) }
		inside && index(line, k " = ") == 1 {
			indent = substr($0, 1, length($0) - length(line))
			print indent k " = " v
			found = 1
			next
		}
		{ print }
		END { if (!found) exit 3 }
	' "$CONF" >"$WORK/dilla.toml" || die "dilla.toml has no $2 in [$1]; this dillad's init writes a layout this install.sh does not know (use the install.sh of the same release)"
	cat "$WORK/dilla.toml" >"$CONF"
}

toml_set livekit udp_port "$UDP_PORT"
toml_set livekit mode "'sidecar'"
[ -z "$NODE_IP" ] || toml_set livekit node_ip "'$NODE_IP'"
if [ "$MODE" = behind-proxy ]; then
	log "configuring tls.mode = behind_proxy on $LISTEN"
	toml_set tls mode "'behind_proxy'"
	# The operator accepted no CA agreement, and none is needed behind a proxy.
	toml_set tls agreed false
	toml_set server plain_listen "'$LISTEN'"
	cidrs=""
	for cidr in $TRUSTED; do
		cidrs="${cidrs:+$cidrs, }'$cidr'"
	done
	toml_set server trusted_proxy_cidrs "[$cidrs]"
	# init writes turn.enabled = true; behind a proxy the relay would need a
	# turn.listen port of its own (docs/deploy §1), so it stays off.
	toml_set turn enabled false
	if [ -z "$PUBLIC_IP" ]; then
		toml_set instance public_ip "''"
		[ -n "$NODE_IP" ] || toml_set livekit node_ip "''"
	fi
fi
# init writes [bot] off; dillad runs the Bot as its supervised child once it is on.
toml_set bot enabled true

# The Bot's runtime credential, registered while the database is still root's to open (the chown below follows). The
# CLI writes it only to a new owner-private file and never prints it; it is installed 0600 dillabot in the Bot's state.
mkdir -m 0700 "$WORK/credential"
BOT_OUT="$("$BIN_DIR/dillad" admin bot-runtime create --config="$CONF" --out="$WORK/credential/runtime.token")" ||
	die "dillad could not create the Bot's runtime credential"
[ -s "$WORK/credential/runtime.token" ] || die "dillad did not write the Bot's runtime credential"
install -T -m 0600 -o dillabot -g dillabot "$WORK/credential/runtime.token" "$BOT_STATE/runtime.token"
rm -f "$WORK/credential/runtime.token"
log "dillad registered the Bot's runtime credential: $BOT_OUT"

log "setting the owners and modes of $CONF and $DATA_DIR"
chown root:dillad "$CONF"
chmod 0640 "$CONF"
chown -R dillad:dillad "$DATA_DIR"
chmod 0700 "$DATA_DIR"

# The edited file passes dillad's own config check (strict decoding plus
# Validate) before the unit is enabled, so a bad value never reaches a start loop.
log "checking dilla.toml"
run_doctor
if ! printf '%s\n' "$DOCTOR_OUT" | grep -q '^OK  *config '; then
	printf '%s\n' "$DOCTOR_OUT" | grep '^FAIL  *config ' >&2 || printf '%s\n' "$DOCTOR_OUT" | sed 's/^/  /' >&2
	die "dillad refuses the edited /etc/dilla/dilla.toml; the service was not started"
fi

log "starting the service"
STATUS=0
if systemctl daemon-reload >&2 && systemctl enable --now dilla-media >&2 &&
	runuser -u dillad -- "$BIN_DIR/dillad" media --probe --config="$CONF" >&2 &&
	systemctl enable --now dilla >&2; then
	doctor_and_report || STATUS=1
	# The Bot dillad now supervises: running as dillabot, steady, and holding no capability.
	# A Bot that fails it (it may hold capabilities) is turned off, not left running.
	if ! bot_health; then
		STATUS=1
		log "error: the Bot did not come up healthy under dillad; read its log with: journalctl -o cat -u dilla"
		toml_set bot enabled false
		if systemctl restart dilla >&2; then
			log "turned the Bot off ([bot] enabled = false) and restarted dilla; fix the cause, set it back to true and restart dilla"
		else
			log "error: turned the Bot off ([bot] enabled = false), but dilla did not restart; read journalctl -o cat -u dilla"
		fi
	fi
else
	STATUS=1
	log "error: the service did not start; read its log with: journalctl -o cat -u dilla"
fi

# ------------------------------------------------------------- next steps ----
if [ "$MODE" = behind-proxy ]; then
	port="${LISTEN##*:}"
	log ""
	log "next steps in Pangolin (or any TLS-terminating proxy):"
	log "  1. an HTTPS resource for $DOMAIN whose target is http://<this host's address>:$port;"
	log "     Pangolin SSO (resource authentication) OFF for it, dilla signs its users in itself;"
	log "     WebSocket upgrades must pass through (Traefik passes them by default; add no"
	log "     middleware that strips Upgrade or Connection)."
	log "  2. the raw UDP forward for media, $UDP_PORT/udp to this host: a Traefik UDP entry point"
	log "     udp-$UDP_PORT on \":$UDP_PORT/udp\" with udp.timeout 30s, $UDP_PORT:$UDP_PORT/udp published on"
	log "     the gerbil service, and a raw UDP resource with exactly one target, this host's $UDP_PORT/udp."
	log "     The tunnel MTU stays 1280."
	log "     See docs/deploy/README.md, \"Behind a WireGuard tunnel (Pangolin)\"."
	if [ -z "$NODE_IP" ] && [ -z "$PUBLIC_IP" ]; then
		log "  3. livekit.node_ip is empty: set it in /etc/dilla/dilla.toml to the public address clients"
		log "     send $UDP_PORT/udp to (the Pangolin server's), then systemctl restart dilla. Until"
		log "     then calls cannot reach the SFU from outside this host."
	fi
	log "  Only the proxy's own address belongs in --trusted-proxy: any host in that range can set"
	log "  X-Forwarded-For and pick the address dillad rate-limits it by."
	log "  TURN is off (tls.mode = behind_proxy): a member behind a UDP-blocking network cannot join calls."
else
	log ""
	log "next steps:"
	log "  1. DNS: $DOMAIN resolving to $PUBLIC_IP."
	log "  2. forward 443/tcp and $UDP_PORT/udp to this host; nothing else needs to be open."
fi
log "  then: runuser -u dillad -- /usr/local/bin/dillad doctor --config=/etc/dilla/dilla.toml"
log ""
log "the bootstrap invite link is the line on stdout; it is valid for 24 hours, works once and is not stored anywhere."

# The link is printed once, even when the service failed to start: the invite
# stays valid for 24 hours and cannot be shown again.
LINK_PRINTED=1
printf '%s\n' "$LINK"
exit "$STATUS"
