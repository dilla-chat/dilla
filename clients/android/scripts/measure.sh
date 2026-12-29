#!/usr/bin/env bash
# How long the frames take while a finger throws a conversation of many messages, on the emulator of emulator.sh. Build first:
#   sgradle :gallery:assembleDebug -Pmeasured && emulator.sh start && measure.sh 10000
# Usage: measure.sh <messages>
# It prints how long the page took to open, and of the frames: the work of the app's own thread (input, composition, layout, recording),
# and the whole frame. The whole frame says little here: this emulator paints with the processor. A phone has 16.7 ms for a frame at 60 Hz;
# one whose processor is five times slower than this one has a fifth of that by this clock.
# Exit: 0 measured, 1 not so, 2 usage.
set -euo pipefail
: "${SHELL_OUT:?}" "${ANDROID_HOME:?}"
[ $# -eq 1 ] || { echo "usage: measure.sh <messages>" >&2; exit 2; }
adb=("$ANDROID_HOME/platform-tools/adb" -s emulator-5590)
app=chat.dilla.gallery
frames=$(mktemp)
trap 'rm -f "$frames"' EXIT

"${adb[@]}" install -r "$SHELL_OUT/gradle/gallery/outputs/apk/debug/gallery-debug.apk" >/dev/null
if "${adb[@]}" shell run-as "$app" true 2>/dev/null; then echo "measure.sh: this gallery can be debugged, build it with -Pmeasured" >&2; exit 1; fi
"${adb[@]}" shell cmd package compile -m speed -f "$app" >/dev/null
for _ in 1 2 3; do
  "${adb[@]}" shell "am force-stop $app; am start -W -n $app/.GalleryActivity --es rows $1 --es motion full" | sed -n 's/TotalTime/opened in ms/p'
  sleep 3
done
# The display hands out the last 120 frames only, so they are read after each throw. Towards the older messages, then back.
for y in "600 1900" "600 1900" "600 1900" "600 1900" "600 1900" "600 1900" "600 1900" "600 1900" "1900 600" "1900 600" "1900 600" "1900 600"; do
  read -r from to <<<"$y"
  "${adb[@]}" shell "dumpsys gfxinfo $app reset >/dev/null; input swipe 540 $from 540 $to 90; sleep 1.6; dumpsys gfxinfo $app framestats" >>"$frames"
done
python3 -I - "$frames" <<'PY'
import sys
names, own, whole = None, [], []
for line in open(sys.argv[1]):
    cells = line.strip().rstrip(',').split(',')
    if cells[0] == 'Flags':
        names = cells
    elif names and len(cells) == len(names) and cells[0] == '0':
        at = dict(zip(names, map(int, cells)))
        own.append((at['SyncQueued'] - at['HandleInputStart']) / 1e6)
        whole.append((at['FrameCompleted'] - at['IntendedVsync']) / 1e6)
if len(own) < 100:
    sys.exit(f'measure.sh: only {len(own)} frames, the page did not scroll')
for name, times in ('own thread', own), ('whole frame', whole):
    times.sort()
    part = lambda share: times[min(len(times) - 1, int(len(times) * share))]
    late = sum(time > 16.7 for time in times)
    print(f'{name}: {len(times)} frames, median {part(.5):.1f} ms, 95 of 100 {part(.95):.1f}, 99 of 100 {part(.99):.1f}, longest {times[-1]:.1f}, over 16.7 ms: {late}, over a fifth of that: {sum(time > 16.7 / 5 for time in times)}')
PY
