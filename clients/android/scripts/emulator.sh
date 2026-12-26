#!/usr/bin/env bash
# The emulator for the pictures of the gallery: an AVD `dilla-shell` of 411 x 914 dp with Android 15, always at the serial
# emulator-5590. It has no window and no sound, and touches no other emulator. Its disk is in $SHELL_OUT/avd; it is made at the
# first start from the system image that the SDK holds already (no image is fetched). `start` returns when Android is up, at
# once when it runs already.
# Usage: emulator.sh start|stop      It needs SHELL_OUT, ANDROID_HOME and JAVA_HOME.
# Exit: 0 done, 1 it did not start or stop, 2 usage.
set -euo pipefail
: "${SHELL_OUT:?}" "${ANDROID_HOME:?}" "${JAVA_HOME:?}"
export ANDROID_AVD_HOME="$SHELL_OUT/avd"
name=dilla-shell
port=5590
image='system-images;android-35;google_apis;x86_64'
adb=("$ANDROID_HOME/platform-tools/adb" -s "emulator-$port")
pid_file="$ANDROID_AVD_HOME/$name.pid"
log="$ANDROID_AVD_HOME/$name.log"

# The pid of our emulator, if it runs: the number left in the file may be another program's by now.
running() {
  local pid
  pid=$(cat "$pid_file" 2>/dev/null) || return 1
  { tr '\0' ' ' <"/proc/$pid/cmdline"; } 2>/dev/null | grep -q -- "-avd $name -port $port " || return 1
  echo "$pid"
}

start() {
  mkdir -p "$ANDROID_AVD_HOME"
  if [ ! -d "$ANDROID_AVD_HOME/$name.avd" ]; then
    # The answer is to "Do you wish to create a custom hardware profile?".
    echo no | "$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager" create avd -n "$name" -k "$image" -d pixel_6 -p "$ANDROID_AVD_HOME/$name.avd"
    echo 'disk.dataPartition.size=2048M' >>"$ANDROID_AVD_HOME/$name.avd/config.ini"
  fi
  if ! running >/dev/null; then
    if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then echo "emulator.sh: port $port belongs to another program" >&2; return 1; fi
    # -no-snapshot: every start is a cold one.
    setsid nohup nice -n 19 "$ANDROID_HOME/emulator/emulator" -avd "$name" -port "$port" -no-window -no-audio -no-boot-anim \
      -no-snapshot -no-metrics -gpu swiftshader_indirect -cores 2 -memory 2048 >"$log" 2>&1 </dev/null &
    echo $! >"$pid_file"
  fi
  local pid
  pid=$(cat "$pid_file")
  trap 'stop; exit 1' INT TERM
  for _ in $(seq 150); do
    if ! kill -0 "$pid" 2>/dev/null; then echo "emulator.sh: it ended while starting, see $log" >&2; return 1; fi
    if [ "$("${adb[@]}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; then
      # The display stays on, and the bar at the bottom is the one for gestures, as the design draws it.
      "${adb[@]}" shell 'svc power stayon true; wm dismiss-keyguard; cmd overlay enable com.android.internal.systemui.navbar.gestural'
      echo "emulator-$port"
      return 0
    fi
    sleep 2
  done
  echo "emulator.sh: not up after 300 s, stopped again, see $log" >&2
  stop
  return 1
}

stop() {
  local pid
  if pid=$(running); then
    "${adb[@]}" emu kill >/dev/null 2>&1 || kill "$pid"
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
