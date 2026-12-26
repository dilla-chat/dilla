#!/bin/sh
# Pictures of the gallery on the simulator `dilla-shell`, which is made if there is none.
#   shoot.sh <family|id|all> [--look normal|large|small|contrast|every]   $SHELL_OUT/shots/ios/<family>/<id>[@<look>].png
#   shoot.sh <family>/<id>,<id>,… [--look …]   pages that are on no list yet
#   shoot.sh --check-system    the gallery follows the phone's text size and contrast, also while it runs
#   shoot.sh --prepare         only the simulator
# In a file's name `_` stands for the `:` and `=` of an id. Needs SHELL_OUT, Node, and a project from generate.sh.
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
shoot() { # family id look
  case $3 in
    normal) asked= ;;
    large) asked='"text":3.1,' ;;
    small) asked='"frame":[360,640],' ;;
    contrast) asked='"contrast":true,' ;;
  esac
  count=$((count + 1)) turn=$$-$(date +%s)-$count
  printf '{%s"id":"%s","turn":"%s"}' "$asked" "$2" "$turn" >"$desk/asking"
  mv "$desk/asking" "$desk/ask"
  await drawn "$turn"
  [ "$(cat "$desk/drawn")" = "$(printf '%s\n%s' "$2" "$turn")" ] || fail "asked for $2, got $(head -1 "$desk/drawn")"
  file=$SHELL_OUT/shots/ios/$1/$(printf %s "$2" | tr ':=' '__')
  [ "$3" = normal ] || file=$file@$3
  mkdir -p "$(dirname "$file")"
  xcrun simctl io "$device" screenshot --type=png "$file.png" >/dev/null 2>&1 || fail "no picture of $2"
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

[ $# -gt 0 ] || { sed -n '2,7s/^# *//p' "$0" >&2; exit 2; }
mkdir -p "$SHELL_OUT/ios"
prepare
case $1 in
  --prepare) exit 0 ;;
  --check-system) install; check_system; exit 0 ;;
esac

what=$1 look=normal
[ "${2:-}" != --look ] || look=${3:?which look}
case $look in normal | large | small | contrast | every) ;; *) fail "no look $look" ;; esac
list=$(node -e '
  const [file, what, asked] = process.argv.slice(1);
  const looksAsked = (all) => all.filter((look) => asked === "every" || asked === look);
  const [unlisted, ids] = what.split("/");
  if (ids) for (const id of ids.split(",")) for (const look of looksAsked(["normal", "large", "small", "contrast"])) console.log(unlisted, id, look);
  if (what === "foundation") for (const look of asked === "every" ? ["normal", "large", "contrast"] : [asked]) console.log("foundation", what, look);
  for (const { id, family, kind, platforms, looks } of JSON.parse(require("fs").readFileSync(file, "utf8")))
    if (["screen", "component"].includes(kind) && platforms.includes("ios") && ["all", family, id].includes(what))
      for (const look of looksAsked(looks)) console.log(family, id, look);
' "$here/../phone-core/design/catalogue.json" "$what" "$look")
[ -n "$list" ] || fail "nothing on the list is called $what and has the look $look"
install
xcrun simctl status_bar "$device" override --time 9:41 --batteryState charged --batteryLevel 100 --wifiBars 3 --cellularBars 4
start
await look 'text=.*'
echo "$list" | while read -r family id each; do shoot "$family" "$id" "$each"; done
echo "$(echo "$list" | wc -l | tr -d ' ') pictures in $SHELL_OUT/shots/ios"
