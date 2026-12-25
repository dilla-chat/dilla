#!/usr/bin/env bash
# Runs at the end of every task: throws away what a build makes again, then prints what $M0_OUT holds and what the disk
# has left. Deletes only cargo/*/incremental and cargo/debug, and nothing while a cargo builds into $M0_OUT, because tasks
# run side by side. Source env.sh first.
# Exit: 0 within the limits, 1 above 25 GB in $M0_OUT or below 80 GB free (40 GB on the Mac).
set -euo pipefail
: "${M0_OUT:?source env.sh first}" "${CARGO_TARGET_DIR:?source env.sh first}"
[ "$CARGO_TARGET_DIR" = "$M0_OUT/cargo" ] || { echo "prune: CARGO_TARGET_DIR is not \$M0_OUT/cargo" >&2; exit 1; }
gib=$((1024 * 1024)) # in the KiB of du and df
max=25
if [ "$(uname)" = Linux ]; then min_free=80; else min_free=40; fi

# Other worktrees on this computer build with cargo too; Linux tells whose each one is. Where that cannot be read, any
# cargo counts.
cargo_runs() {
  local pid
  for pid in $(pgrep -x cargo || true); do
    if [ -r "/proc/$pid/environ" ]; then
      if grep -zqxF "CARGO_TARGET_DIR=$CARGO_TARGET_DIR" "/proc/$pid/environ" 2>/dev/null; then return 0; fi
    elif [ ! -d /proc/self ] || [ -d "/proc/$pid" ]; then
      return 0
    fi
  done
  return 1
}

if cargo_runs; then
  echo "a cargo is running: nothing deleted"
else
  rm -rf -- "$M0_OUT"/cargo/*/incremental "$M0_OUT/cargo/debug"
fi

for dir in "$M0_OUT"/*/; do
  # Other tasks delete files while du reads: that is no fault, and the sum still comes.
  if [ -d "$dir" ]; then du -sh "$dir" 2>/dev/null || true; fi
done
used=$({ du -sk "$M0_OUT" 2>/dev/null || true; } | cut -f1)
free=$(df -Pk "$M0_OUT" | awk 'NR == 2 { print $4 }')
echo "in all $((used / gib)) GB of $max GB; free on the disk $((free / gib)) GB, at least $min_free GB wanted"
status=0
if [ "$used" -gt $((max * gib)) ]; then echo "prune: \$M0_OUT holds more than $max GB" >&2; status=1; fi
if [ "$free" -lt $((min_free * gib)) ]; then echo "prune: less than $min_free GB free: stop and report" >&2; status=1; fi
exit $status
