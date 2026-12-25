#!/usr/bin/env bash
# The spikes' own Android emulator, `m0`, always at the serial emulator-5582. Its disk is in $M0_OUT/avd and it is made at
# the first start from the image that is installed already. No window (M0_EMULATOR_WINDOW=1 opens it), no sound, lowest
# priority. `start` returns when Android has booted, at once when it runs already; `stop` ends only this emulator, and
# leaves the adb server, which others may use. It has an adb key of its own in $ANDROID_USER_HOME: where there is none, the
# emulator copies the one in ~/.android there.
# Usage: emulator.sh start|stop
# Exit: 0 done, 1 it did not start or stop, 2 usage.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/env.sh"
port=5582
serial=emulator-$port
image='system-images;android-35;google_apis;x86_64'
pid_file="$ANDROID_AVD_HOME/m0.pid"
log="$ANDROID_AVD_HOME/m0.log"

# The pid of our emulator, if it runs: a number left in the file may be another program's by now.
running() {
  local pid
  pid=$(cat "$pid_file" 2>/dev/null) || return 1
  { tr '\0' ' ' <"/proc/$pid/cmdline"; } 2>/dev/null | grep -q -- "-avd m0 -port $port " || return 1
  echo "$pid"
}

# Makes the spikes' adb key if there is none, and refuses a missing half and the owner's. Only hashes are compared, nothing
# is printed. Called with `||`, where `set -e` does not count: each step answers for itself.
own_key() {
  local key="$ANDROID_USER_HOME/adbkey" file
  if [ ! -s "$key" ] || [ ! -s "$key.pub" ]; then
    adb keygen "$key" || { echo "emulator.sh: adb keygen failed" >&2; return 1; }
  fi
  for file in adbkey adbkey.pub; do
    [ -s "$ANDROID_USER_HOME/$file" ] || { echo "emulator.sh: adb keygen made no $file" >&2; return 1; }
    [ -e "$HOME/.android/$file" ] || continue
    if [ "$(sha256sum <"$HOME/.android/$file")" = "$(sha256sum <"$ANDROID_USER_HOME/$file")" ]; then
      echo "emulator.sh: $ANDROID_USER_HOME/$file is a copy of the one in ~/.android: remove the copy" >&2
      return 1
    fi
  done
}

port_taken() { (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; }

start() {
  mkdir -p "$ANDROID_AVD_HOME" "$ANDROID_USER_HOME"
  if [ ! -d "$ANDROID_AVD_HOME/m0.avd" ]; then
    # The answer is to "Do you wish to create a custom hardware profile?".
    echo no | "$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager" create avd -n m0 -k "$image" -d pixel_6 -p "$ANDROID_AVD_HOME/m0.avd"
  fi
  own_key || return 1
  if ! running >/dev/null; then
    if port_taken; then echo "emulator.sh: port $port belongs to another program, not to our emulator" >&2; return 1; fi
    local window=(-no-window)
    [ "${M0_EMULATOR_WINDOW:-}" != 1 ] || window=()
    # -no-snapshot: every start is a cold boot.
    setsid nohup nice -n 19 "$ANDROID_HOME/emulator/emulator" -avd m0 -port "$port" ${window[@]+"${window[@]}"} \
      -no-audio -no-boot-anim -no-snapshot -no-metrics -gpu swiftshader_indirect -cores 4 -memory 4096 \
      >"$log" 2>&1 </dev/null &
    echo $! >"$pid_file"
  fi
  local pid
  pid=$(cat "$pid_file")
  for _ in $(seq 150); do
    # At first the pid may still be this shell's own child, which is about to become the emulator: alive, and not ours yet.
    if ! running >/dev/null; then
      kill -0 "$pid" 2>/dev/null || { echo "emulator.sh: it ended while starting, see $log" >&2; return 1; }
    elif [ "$(adb -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; then
      echo "$serial"
      return 0
    fi
    sleep 2
  done
  echo "emulator.sh: not booted after 300 s, see $log" >&2
  return 1
}

stop() {
  local pid
  if pid=$(running); then
    adb -s "$serial" emu kill >/dev/null 2>&1 || kill "$pid"
    for _ in $(seq 60); do
      running >/dev/null || break
      sleep 1
    done
    if running >/dev/null; then echo "emulator.sh: pid $pid still runs after 60 s" >&2; return 1; fi
  fi
  rm -f "$pid_file"
}

case "${1:-}" in
  start) start ;;
  stop) stop ;;
  *) echo "usage: emulator.sh start|stop" >&2; exit 2 ;;
esac
