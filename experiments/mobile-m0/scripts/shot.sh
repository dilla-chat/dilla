#!/usr/bin/env bash
# A picture of the emulator's screen (M0_SERIAL, or emulator-5582), or a recording, in $M0_OUT/shots/<task>/<name>.png or .mp4. Only test data may be on
# the screen.
# Usage: shot.sh <task> <name> [--record <seconds, at most 20>]
# Exit: 0 the file is there, 2 usage, else what adb answered.
set -euo pipefail
usage() { echo "usage: shot.sh <task> <name> [--record <seconds, at most 20>]" >&2; exit 2; }
[ $# -eq 2 ] || { [ $# -eq 4 ] && [ "$3" = --record ]; } || usage
for word in "$1" "$2"; do [[ $word =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || usage; done
seconds=${4:-}
if [ $# -eq 4 ]; then
  [[ $seconds =~ ^[0-9]{1,2}$ ]] && [ "$((10#$seconds))" -ge 1 ] && [ "$((10#$seconds))" -le 20 ] || usage
fi
. "$(cd "$(dirname "$0")" && pwd)/env.sh"
adb=(adb -s "${M0_SERIAL:-emulator-5582}")
file="$M0_OUT/shots/$1/$2"
mkdir -p "$(dirname "$file")"
if [ -z "$seconds" ]; then
  file+=.png
  "${adb[@]}" exec-out screencap -p >"$file.part"
else
  file+=.mp4
  on_device=/data/local/tmp/m0-shot.mp4
  "${adb[@]}" shell screenrecord --time-limit "$((10#$seconds))" "$on_device"
  "${adb[@]}" pull "$on_device" "$file.part" >/dev/null
  "${adb[@]}" shell rm "$on_device"
fi
mv "$file.part" "$file"
echo "$file"
