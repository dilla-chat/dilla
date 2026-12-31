#!/bin/sh
# Pictures of the gallery on the simulator `dilla-shell`, which is made if there is none.
#   shoot.sh <family|id|all> [--look normal|large|small|contrast|every]   $SHELL_OUT/shots/ios/, the names: scripts/phone-shots-list.mjs
#   shoot.sh foundation [--look …]   the styles, colours and icons
#   shoot.sh --check-system    the gallery follows the phone's text size and contrast, also while it runs
#   shoot.sh --prepare         only the simulator
# A page that is longer than the screen comes in parts: <name>.png, <name>_2.png and so on. An id without a screen is named and gets
# no picture. Exit: 0 every picture is there and shows a page of its own. Needs SHELL_OUT, Node, and a project from generate.sh.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
: "${SHELL_OUT:?set SHELL_OUT to the folder for what is built}"
device=dilla-shell app=chat.dilla.gallery
fail() { echo "$*" >&2; exit 1; }

xcodebuild -checkFirstLaunchStatus || fail "Xcode is not set up: a person has to open it once"

prepare() {
  xcrun simctl list devices available | grep -q " $device (" ||
    xcrun simctl create "$device" com.apple.CoreSimulator.SimDeviceType.iPhone-17 com.apple.CoreSimulator.SimRuntime.iOS-27-2 >/dev/null
  xcrun simctl bootstatus "$device" -b >/dev/null
}

install() {
  # Not `build`: that leaves the packages in another form, and the tests, built in the same folder, would then read an old copy.
  xcodebuild build-for-testing -quiet -project "$here/Gallery/Gallery.xcodeproj" -scheme Gallery -destination "platform=iOS Simulator,name=$device" \
    -derivedDataPath "$SHELL_OUT/ios/derived" CODE_SIGNING_ALLOWED=NO >"$SHELL_OUT/ios/shoot.log" 2>&1 || { tail -20 "$SHELL_OUT/ios/shoot.log" >&2; exit 1; }
  xcrun simctl install "$device" "$SHELL_OUT/ios/derived/Build/Products/Debug-iphonesimulator/Gallery.app"
}

start() {
  desk=$(xcrun simctl get_app_container "$device" "$app" data)/Documents
  xcrun simctl terminate "$device" "$app" >/dev/null 2>&1 || true
  rm -f "$desk/ask" "$desk/drawn" "$desk/look" # what the last run left is no answer for this one
  xcrun simctl launch "$device" "$app" >/dev/null
}

# Waits for a file of the desk to hold a line; at most 15 s.
await() {
  tries=0
  until grep -qxE -- "$2" "$desk/$1" 2>/dev/null; do
    tries=$((tries + 1))
    [ "$tries" -lt 300 ] || fail "waited in vain for $1: $2 (it holds: $(tr '\n' ' ' <"$desk/$1" 2>/dev/null))"
    sleep 0.05
  done
}

count=0
ask() { # id look part
  case $2 in
    normal) asked= ;;
    large) asked='"text":3.1,' ;;
    small) asked='"frame":[360,640],' ;;
    contrast) asked='"contrast":true,' ;;
  esac
  count=$((count + 1)) turn=$$-$(date +%s)-$count
  printf '{%s"reducedMotion":true,"id":"%s","part":%s,"turn":"%s"}' "$asked" "$1" "$3" "$turn" >"$desk/asking"
  mv "$desk/asking" "$desk/ask"
  await drawn "$turn"
  [ "$(cat "$desk/drawn")" = "$(printf '%s\n%s' "$1" "$turn")" ] || fail "asked for $1, got $(head -1 "$desk/drawn")"
}

shoot() { # id look file
  file=$SHELL_OUT/shots/ios/$3 part=1
  mkdir -p "$(dirname "$file")"
  rm -f "$file" "${file%.png}"_[0-9]*.png
  while [ "$part" -le 20 ]; do
    ask "$1" "$2" "$part"
    more=$(cat "$desk/more")
    [ "$more" != "not built" ] || { echo "not built: $1" | tee -a "$missing" >&2; return; }
    picture=$file
    [ "$part" = 1 ] || picture=${file%.png}_$part.png
    xcrun simctl io "$device" screenshot --type=png "$picture" >/dev/null 2>&1 || fail "no picture of $1"
    echo "$picture" >>"$taken"
    [ "$more" = yes ] || break
    part=$((part + 1))
  done
}

check_system() {
  size=$(xcrun simctl ui "$device" content_size) contrast=$(xcrun simctl ui "$device" increase_contrast)
  back() { xcrun simctl ui "$device" content_size "$size"; xcrun simctl ui "$device" increase_contrast "$contrast"; }
  trap back EXIT
  trap 'exit 1' INT TERM
  xcrun simctl ui "$device" content_size large
  xcrun simctl ui "$device" increase_contrast disabled
  start
  await look 'text=1\.0 contrast=off motion=full'
  xcrun simctl ui "$device" content_size accessibility-extra-extra-extra-large
  xcrun simctl ui "$device" increase_contrast enabled
  await look 'text=2\.[0-9]+ contrast=on motion=full' # over 2, where every style is at its largest
  start
  await look 'text=2\.[0-9]+ contrast=on motion=full'
  echo "systemSettingsAreFollowed: passed ($(cat "$desk/look"))"
}

[ $# -gt 0 ] || { sed -n '2,8s/^# *//p' "$0" >&2; exit 2; }
mkdir -p "$SHELL_OUT/ios"
prepare
case $1 in
  --prepare) exit 0 ;;
  --check-system) install; check_system; exit 0 ;;
esac

what=$1 look=normal
[ "${2:-}" != --look ] || look=${3:?which look}
case $look in normal | large | small | contrast | every) ;; *) fail "no look $look" ;; esac
looks=$look
[ "$look" != every ] || looks="normal large small contrast"
names=$(cd "$here/../../scripts" && pwd)/phone-shots-list.mjs taken=$SHELL_OUT/ios/taken missing=$SHELL_OUT/ios/missing list=$SHELL_OUT/ios/wanted
: >"$taken"; : >"$missing"; : >"$list"
for each in $looks; do
  if [ "$what" = foundation ]; then
    [ "$each" = normal ] && name=foundation || name=foundation@$each
    printf 'foundation\t%s\tfoundation/%s.png\n' "$each" "$name" >>"$list"
  else
    node "$names" ios "$what" "$each" 2>/dev/null | awk -F '\t' -v look="$each" '{ print $1 "\t" look "\t" $2 }' >>"$list"
  fi
done
[ -s "$list" ] || fail "nothing on the list is called $what and has the look $look"
install
xcrun simctl status_bar "$device" override --time 9:41 --batteryState charged --batteryLevel 100 --wifiBars 3 --cellularBars 4
start
await look 'text=.*'
while IFS="$(printf '\t')" read -r id each file; do
  shoot "$id" "$each" "$file" </dev/null
done <"$list"
echo "$(wc -l <"$taken" | tr -d ' ') pictures in $SHELL_OUT/shots/ios, $(wc -l <"$missing" | tr -d ' ') missing"
same=0
for each in $looks; do
  # The same page may look the same in two looks, but no two pages in one.
  case $each in normal) of=$(grep -v @ "$taken" || true) ;; *) of=$(grep "@$each" "$taken" || true) ;; esac
  # shellcheck disable=SC2086
  [ -z "$of" ] || (IFS='
'; node "$names" --same $of) >&2 || same=1
done
[ "$same" = 0 ] && [ ! -s "$missing" ]
