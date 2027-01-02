#!/usr/bin/env bash
# The walk of the phone app through its real screens, on emulator-5590 only (never another), against the walk's test host
# (clients/phone-engine/examples/walk-host.rs; its protocol is clients/phone-engine/WALK.md). Each pass:
#   1. starts the host (an account for the phone, a peer, a server with a channel, a DM between them);
#   2. reverses the host's public port on the emulator, and pushes what the phone needs into a file of the shell's there, the code last;
#   3. runs Walk#aPhoneIsAddedAndReadsAndWrites: address, name, password, code, recovery key, Home, the peer's message in the channel, a
#      message to the peer, the peer's answer arriving on the open page, the DM. Meanwhile it has the peer write in both once the phone is
#      added (a device added later holds nothing from before it), and answer once the phone's message is there;
#   4. ends the app and runs Walk#afterARestartHomeComesWithoutASignIn: Home without a sign-in, the message still there;
#   5. ends the app and runs Walk#aVoiceCallFromHomeAndBack: Home's voice channel with the peer in it, its door, Join, the peer heard to speak,
#      mute and unmute on the dock and from the call's notification, the call bar, Leave; the notification and Telecom's call are gone after;
#   6. checks that the peer still has the phone's message, then stops the host and the app and takes away the file and the port.
# The account is a throwaway one; its secrets are printed nowhere, and the file on the emulator is the shell's alone, gone at the end.
# LIVE_RELEASE=1 walks the release as R8 shrinks it instead (releaseTest, -PdillaReleaseTest; chat.dilla.app.ReleaseWalk: the
# same steps through the app's engine adapter, as a release's screens take no loopback address). PHONE_ENGINE_OUT must then
# hold an engine built with PHONE_ENGINE_PROBE=1 (the probe's own test is in that test APK too).
# Usage: live.sh [passes]   (default 1; the plan asks for three in a row)
# Needs SHELL_OUT (the Gradle build folder), ANDROID_HOME, JAVA_HOME, PHONE_ENGINE_OUT as build-android.sh wrote it, WALK_HOST (the built
# walk-host) with DILLA_TESTHOST and DILLA_CORE_WASI for it, call-peer beside it (or DILLA_CALL_PEER; WALK.md), and node. Every step has a time limit. Exit: 0 every pass passed, 1 a step failed,
# 2 usage.
set -euo pipefail
: "${SHELL_OUT:?}" "${ANDROID_HOME:?}" "${JAVA_HOME:?}" "${WALK_HOST:?set WALK_HOST to the built walk-host}"
passes=${1:-1}
case "$passes" in '' | *[!0-9]* | 0) echo "usage: live.sh [passes]" >&2; exit 2 ;; esac
android=$(cd "$(dirname "$0")/.." && pwd)
serial=emulator-5590
adb=("$ANDROID_HOME/platform-tools/adb" -s "$serial")
device_file=/data/local/tmp/dilla-walk.json
home_mark=/data/local/tmp/dilla-walk-home
app=chat.dilla
runner=chat.dilla.test/androidx.test.runner.AndroidJUnitRunner
suite=Walk
install=(:app:installDebug :app:installDebugAndroidTest)
if [ "${LIVE_RELEASE:-}" = 1 ]; then suite=ReleaseWalk; install=(-PdillaReleaseTest :app:installReleaseTest :app:installReleaseTestAndroidTest); fi
mkdir -p "$SHELL_OUT/tmp"
work=
host_pid=
keep_pid=
answer_pid=
port=
secrets='[]'

end_pass() {
  set +e
  [ -n "$answer_pid" ] && kill "$answer_pid" 2>/dev/null
  [ -n "$port" ] && timeout 20 "${adb[@]}" reverse --remove "tcp:$port" >/dev/null 2>&1
  timeout 20 "${adb[@]}" shell rm -f "$device_file" "$home_mark" >/dev/null 2>&1
  timeout 20 "${adb[@]}" shell am force-stop "$app" >/dev/null 2>&1
  if [ -n "$host_pid" ] && kill -0 "$host_pid" 2>/dev/null; then
    kill "$host_pid"
    for _ in $(seq 30); do kill -0 "$host_pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$host_pid" 2>/dev/null && kill -9 "$host_pid"
  fi
  [ -n "$keep_pid" ] && kill "$keep_pid" 2>/dev/null
  if [ -n "$work" ]; then
    rm -f "$work/host.out" "$work/host.err" "$work/device.json" "$work/keep"
    rmdir "$work" 2>/dev/null
  fi
  host_pid= keep_pid= answer_pid= port= work= secrets='[]'
  set -e
}
trap end_pass EXIT
trap 'exit 1' INT TERM
fail() { echo "live.sh: $*" >&2; exit 1; }

# The host's control (WALK.md): GET path, or POST path with a JSON body. JSON out.
control() {
  if [ $# -eq 1 ]; then timeout 60 curl -sf "$control_url$1"
  else timeout 60 curl -sf -H 'content-type: application/json' --data-binary "$2" "$control_url$1"; fi
}
# A field of a JSON text on stdin.
field() { node -e 'let t = ""; process.stdin.on("data", (d) => (t += d)).on("end", () => console.log(JSON.parse(t)[process.argv[1]]))' "$1"; }

# One instrumented test, by name: it passes only on "OK (1 test)".
walk() {
  local out
  out=$(timeout 300 "${adb[@]}" shell am instrument -w -e class "chat.dilla.app.$suite#$1" "$runner" 2>&1) || true
  # A failed step leaves a picture of where the app was: a page with a secret on it shows black (FLAG_SECURE).
  if ! grep -q "OK (1 test)" <<<"$out"; then
    # ReleaseWalk takes no picture: a missing one is no reason to end without saying what failed.
    timeout 30 "${adb[@]}" pull /data/local/tmp/dilla-walk-failed.png "$SHELL_OUT/tmp/walk-$1.png" >/dev/null 2>&1 || true
    timeout 20 "${adb[@]}" shell rm -f /data/local/tmp/dilla-walk-failed.png >/dev/null 2>&1 || true
  fi
  # What failed, with what was on the screen, through scripts/phone-walk-mask.mjs: no secret of the walk, no group of the key, no field's text.
  grep -q "OK (1 test)" <<<"$out" || {
    sed -n '/^Error in\|^Failure in/,/^\tat /p' <<<"$out" | grep -v "^ *|  *|-Node\|Shape = \|Actions = \[ClearTextSubstitution" | head -200 |
      WALK_SECRETS=$secrets node "$android/../../scripts/phone-walk-mask.mjs" >&2 || true
    # A run that never reached a test (the runner's own error) prints no "Error in": its last lines, masked the same way.
    grep -q '^Error in\|^Failure in' <<<"$out" || tail -n 20 <<<"$out" | WALK_SECRETS=$secrets node "$android/../../scripts/phone-walk-mask.mjs" >&2 || true
    fail "$1 did not pass"
  }
}

# emulator-5590 as it runs already (it is ours, by its port), or started by emulator.sh.
if [ "$(timeout 10 "${adb[@]}" get-state 2>/dev/null)" != device ]; then
  timeout 330 "$android/scripts/emulator.sh" start >/dev/null || fail "the emulator did not start"
fi
# The app and its test, built against the engine in PHONE_ENGINE_OUT, installed on this emulator alone.
ANDROID_SERIAL=$serial timeout 900 nice -n 19 "$android/gradlew" -q -p "$android" --max-workers=2 "${install[@]}" \
  || fail "the app or its test did not install"

for pass in $(seq "$passes"); do
  work=$(mktemp -d "$SHELL_OUT/tmp/walk.XXXXXX")
  phone_text="from the phone, pass $pass of $$"
  answer="the peer heard pass $pass of $$"

  # 1. The host, with a stdin that stays open until the pass ends; one JSON line when it is up.
  mkfifo "$work/keep"
  sleep 3600 >"$work/keep" &
  keep_pid=$!
  "$WALK_HOST" <"$work/keep" >"$work/host.out" 2>"$work/host.err" &
  host_pid=$!
  for _ in $(seq 360); do [ -s "$work/host.out" ] && break; kill -0 "$host_pid" 2>/dev/null || break; sleep 0.5; done
  [ -s "$work/host.out" ] || fail "the walk host did not come up (its errors: $work/host.err)"
  line=$(head -n 1 "$work/host.out")
  public=$(field public <<<"$line")
  control_url=$(field control <<<"$line")
  port=${public##*:}
  port=${port%%/*}
  case "$port" in '' | *[!0-9]*) fail "no port in the host's address" ;; esac
  channel_text="the peer wrote in the channel, pass $pass"
  dm_text="the peer wrote in the DM, pass $pass"

  # 2. The port, and what the phone needs, the code last: it is typed within seconds of being fetched.
  timeout 20 "${adb[@]}" reverse "tcp:$port" "tcp:$port" >/dev/null || fail "the port could not be reversed"
  timeout 30 "${adb[@]}" shell pm clear "$app" >/dev/null || fail "the app's data could not be cleared"
  ada=$(control /ada) || fail "no account from the host"
  ids=$(control /ids) || fail "no ids from the host"
  code=$(control /code) || fail "no code from the host"
  # Through the environment, not the arguments: a process's arguments are anybody's to read.
  (umask 077; WALK_ADA=$ada WALK_IDS=$ids WALK_CODE=$code WALK_ADDRESS=$public WALK_CHANNEL=$channel_text WALK_DM=$dm_text WALK_PHONE=$phone_text \
    WALK_ANSWER=$answer node -e 'const e = process.env; process.stdout.write(JSON.stringify({ ...JSON.parse(e.WALK_ADA), ...JSON.parse(e.WALK_IDS),
      ...JSON.parse(e.WALK_CODE), address: e.WALK_ADDRESS, channelText: e.WALK_CHANNEL, dmText: e.WALK_DM, phoneText: e.WALK_PHONE, answer: e.WALK_ANSWER }))' \
    >"$work/device.json")
  # What a failed step may not print (scripts/phone-walk-mask.mjs), kept for this pass only.
  secrets=$(WALK_ADA=$ada WALK_CODE=$code node -e 'const a = JSON.parse(process.env.WALK_ADA); console.log(JSON.stringify([a.password, a.recoveryKey, JSON.parse(process.env.WALK_CODE).code]))')
  unset ada code
  timeout 30 "${adb[@]}" push "$work/device.json" "$device_file" >/dev/null || fail "the walk's file could not be pushed"
  rm -f "$work/device.json"
  timeout 20 "${adb[@]}" shell chmod 600 "$device_file" >/dev/null

  # 3. Meanwhile the peer writes in both once the phone is added (a device added later holds nothing from before it; the walk says so with
  #    a file of the shell's once Home is there), and answers once the phone's message has reached it.
  (
    for _ in $(seq 300); do
      [ "$(timeout 10 "${adb[@]}" shell "test -e $home_mark && echo yes" 2>/dev/null | tr -d '\r')" = yes ] && break
      sleep 1
    done
    control /send "{\"where\":\"channel\",\"text\":\"$channel_text\"}" >/dev/null
    control /send "{\"where\":\"dm\",\"text\":\"$dm_text\"}" >/dev/null
    for _ in $(seq 300); do
      if control /received | node -e 'let t = ""; process.stdin.on("data", (d) => (t += d)).on("end", () =>
        process.exit(JSON.parse(t).messages.some((m) => m.where === "channel" && m.text === process.argv[1]) ? 0 : 1))' "$phone_text"; then
        control /send "{\"where\":\"channel\",\"text\":\"$answer\"}" >/dev/null
        exit 0
      fi
      sleep 1
    done
  ) &
  answer_pid=$!
  walk aPhoneIsAddedAndReadsAndWrites

  # 4.
  timeout 20 "${adb[@]}" shell am force-stop "$app" >/dev/null
  walk afterARestartHomeComesWithoutASignIn

  # A voice call with the peer, who is in the host's voice channel (WALK.md): the debug app alone (ReleaseWalk goes through the adapter).
  if [ "$suite" = Walk ]; then
    timeout 20 "${adb[@]}" shell am force-stop "$app" >/dev/null
    walk aVoiceCallFromHomeAndBack
  fi

  # 5.
  control /received | node -e 'let t = ""; process.stdin.on("data", (d) => (t += d)).on("end", () =>
    process.exit(JSON.parse(t).messages.some((m) => m.text === process.argv[1]) ? 0 : 1))' "$phone_text" \
    || fail "the peer does not have the phone's message"
  end_pass
  echo "live.sh: pass $pass of $passes passed"
done
