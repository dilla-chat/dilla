#!/usr/bin/env bash
# Mounts and unmounts a DMG on a macOS runner, retrying the DiskImages transients.
#
#   attach <mountpoint> <dmg>   hdiutil attach -nobrowse -readonly -mountpoint <mountpoint> <dmg>
#   detach <mountpoint>         hdiutil detach <mountpoint>; still failing (a transient after its tries, or any other answer), hdiutil detach -force
#
# Run 48794135767 (2026-12-11, the desktop-v0.2.0-alpha.31 release gate): `hdiutil attach` of the DMG created and
# verified seconds before failed with "Resource temporarily unavailable" (EAGAIN: diskimages-helper or diskarbitrationd
# still busy with the new image), and the job ended there. Only that answer and "Resource busy" are tried again, up to
# DILLA_HDIUTIL_TRIES times (5), DILLA_HDIUTIL_WAIT (3) seconds times the try apart; any other failure is the answer at
# once. Written for macOS's bash 3.2.
set -euo pipefail

tries="${DILLA_HDIUTIL_TRIES:-5}"
wait_unit="${DILLA_HDIUTIL_WAIT:-3}"
transient='Resource temporarily unavailable|Resource busy'

# hdiutil "$@", tried again on a transient answer. Its output is shown either way.
with_retries() {
  local i=1 out code
  while :; do
    code=0
    out="$(hdiutil "$@" 2>&1)" || code=$?
    if [ "$code" -eq 0 ]; then
      [ -z "$out" ] || printf '%s\n' "$out"
      return 0
    fi
    printf '%s\n' "$out" >&2
    if [ "$i" -ge "$tries" ] || ! printf '%s\n' "$out" | grep -qE "$transient"; then
      return "$code"
    fi
    echo "ci-hdiutil: hdiutil $1 failed with a transient answer (try $i of $tries); trying again in $((i * wait_unit)) s" >&2
    sleep $((i * wait_unit))
    i=$((i + 1))
  done
}

case "${1:-}" in
attach)
  [ "$#" -eq 3 ] || { echo "usage: $0 attach <mountpoint> <dmg>" >&2; exit 2; }
  with_retries attach -nobrowse -readonly -mountpoint "$2" "$3"
  ;;
detach)
  [ "$#" -eq 2 ] || { echo "usage: $0 detach <mountpoint>" >&2; exit 2; }
  if ! with_retries detach "$2"; then
    echo "ci-hdiutil: forcing the detach" >&2
    hdiutil detach -force "$2"
  fi
  ;;
*)
  echo "usage: $0 attach <mountpoint> <dmg> | detach <mountpoint>" >&2
  exit 2
  ;;
esac
