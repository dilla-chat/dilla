#!/usr/bin/env bash
# Pictures of the gallery's screens, from the emulator of emulator.sh, in $SHELL_OUT/shots/android/. Build first:
#   sgradle :gallery:assembleDebug && emulator.sh start && shoot.sh signin
# Usage: shoot.sh <all|family|id> [--look normal|large|small|contrast]   the names: scripts/phone-shots-list.mjs
#        shoot.sh list [--look …]     the list of all ids, as gallery/list.png
#        shoot.sh --check-system      whether the gallery follows the phone's text size, contrast and animations
# A picture is taken once the gallery says that the screen stands on the display, and with reduced motion, so that nothing is
# caught half way. An id without a screen is named and gets no picture.
# Exit: 0 every picture is there, 1 some are not, 2 usage.
set -euo pipefail
: "${SHELL_OUT:?}" "${ANDROID_HOME:?}"
android=$(cd "$(dirname "$0")/.." && pwd)
adb=("$ANDROID_HOME/platform-tools/adb" -s emulator-5590)
app=chat.dilla.gallery
usage() { echo "usage: shoot.sh <all|family|id|list> [--look normal|large|small|contrast] | shoot.sh --check-system" >&2; exit 2; }

install() {
  local apk="$SHELL_OUT/gradle/gallery/outputs/apk/debug/gallery-debug.apk"
  if [ ! -f "$apk" ] || [ -n "$(find "$android/screens" "$android/gallery" -type f -newer "$apk" -not -path '*/src/test/*' -not -path '*/build/*' -print -quit)" ]; then
    echo "shoot.sh: the gallery is older than its sources: sgradle :gallery:assembleDebug" >&2
    exit 1
  fi
  "${adb[@]}" install -r "$apk" >/dev/null
}

# Opens the gallery with these extras (name value …) and prints what it wrote into `drawn`.
open_gallery() {
  local extras='' text
  while [ $# -gt 0 ]; do extras+=" --es $1 '$2'"; shift 2; done
  "${adb[@]}" shell "run-as $app rm -f files/drawn; am start -W -n $app/.GalleryActivity$extras" >/dev/null
  local deadline=$((SECONDS + 30))
  while [ $SECONDS -lt $deadline ]; do
    text=$("${adb[@]}" shell "run-as $app cat files/drawn 2>/dev/null" || true)
    # The first opening after an install lies under the system's splash screen for a moment longer.
    if [ -n "$text" ] && ! "${adb[@]}" shell "dumpsys window windows" | grep "Splash Screen $app" >/dev/null; then echo "$text"; return 0; fi
    sleep 0.2
  done
  echo "shoot.sh: nothing was drawn in 30 s:$extras" >&2
  "${adb[@]}" shell logcat -d -b crash -t 30 >&2
  return 1
}

shoot() {
  local what=$1 look=$2 shots id file drawn missing=0 taken=0
  local extras=(text 1.0 contrast off motion reduced pictures on)
  case "$look" in
    normal) ;;
    large) extras[1]=2.0 ;;
    contrast) extras[3]=on ;;
    small) extras+=(frame 360x640) ;;
    *) usage ;;
  esac
  if [ "$what" = list ]; then
    shots="list"$'\t'"gallery/list$([ "$look" = normal ] || echo "@$look").png"
  else
    shots=$(node "$android/../../scripts/phone-shots-list.mjs" android "$what" "$look") || exit 2
  fi
  install
  while IFS=$'\t' read -r id file <&3; do
    if [ "$id" = list ]; then drawn=$(open_gallery "${extras[@]}") || true; else drawn=$(open_gallery id "$id" "${extras[@]}") || true; fi
    # One that crashes is one picture less, not the end.
    [ -n "$drawn" ] || drawn="crashed: $id"
    if [ "$drawn" != "$id" ]; then echo "$drawn" >&2; missing=$((missing + 1)); continue; fi
    file="$SHELL_OUT/shots/android/$file"
    mkdir -p "$(dirname "$file")"
    "${adb[@]}" exec-out screencap -p >"$file.part"
    mv "$file.part" "$file"
    echo "$file"
    taken=$((taken + 1))
  done 3<<<"$shots"
  echo "$taken taken, $missing missing"
  [ "$missing" = 0 ]
}

# The phone's own settings, changed and put back; the gallery opens without a look of its own.
check_system() {
  install
  # Not local: the trap runs after this function has ended.
  scale=$("${adb[@]}" shell settings get system font_scale)
  contrast=$("${adb[@]}" shell settings get secure contrast_level)
  motion=$("${adb[@]}" shell settings get global animator_duration_scale)
  put() { if [ "$3" = null ]; then "${adb[@]}" shell settings delete "$1" "$2" >/dev/null; else "${adb[@]}" shell settings put "$1" "$2" "$3"; fi; }
  put_back() { put system font_scale "$scale"; put secure contrast_level "$contrast"; put global animator_duration_scale "$motion"; }
  trap put_back EXIT
  put system font_scale 2.0; put secure contrast_level 1.0; put global animator_duration_scale 0
  open_gallery >/dev/null
  local seen
  seen=$("${adb[@]}" shell run-as "$app" cat files/look)
  echo "systemSettingsAreFollowed: $seen"
  [ "$seen" = "text=2.0 contrast=on motion=reduced" ]
}

[ $# -ge 1 ] || usage
if [ "$1" = --check-system ] && [ $# = 1 ]; then check_system
elif [ $# = 1 ]; then shoot "$1" normal
elif [ $# = 3 ] && [ "$2" = --look ]; then shoot "$1" "$3"
else usage
fi
