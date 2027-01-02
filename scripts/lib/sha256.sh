# shellcheck shell=bash
# SHA-256 that works with GNU coreutils and on macOS, for the scripts that check a pinned download. macOS's sha256sum is
# BSD's, which knows no `--check` or `--status` (and older ones have only `shasum`): so the digest is read and compared
# here. Sourced, not run.

# sha256_of <file>: prints the file's digest, 64 lower-case hex. Fails, printing nothing, on no tool, a tool that fails,
# or output that is no digest.
sha256_of() {
  local out
  # The file on stdin: no option or file-name handling differs between the tools.
  if command -v sha256sum >/dev/null 2>&1; then
    out=$(sha256sum < "$1") || return 1
  elif command -v shasum >/dev/null 2>&1; then
    out=$(shasum -a 256 < "$1") || return 1
  else
    echo 'sha256: neither sha256sum nor shasum is installed' >&2
    return 1
  fi
  out=${out%% *}
  [[ $out =~ ^[0-9a-f]{64}$ ]] || return 1
  echo "$out"
}

# sha256_check <expected, 64 lower-case hex> <file>: 0 only when the file's digest is exactly that. Anything else fails:
# no tool, a tool that fails, or output that is no digest.
sha256_check() {
  local out
  out=$(sha256_of "$2") || return 1
  [ "$out" = "$1" ]
}
