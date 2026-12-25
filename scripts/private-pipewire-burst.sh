#!/usr/bin/env bash
# Runs a command against a PRIVATE PipeWire (its own runtime directory, no ALSA or Bluetooth, no session bus) whose graph
# is forced to one quantum, with a 440 Hz source: the hand-run `server` tests of
# clients/desktop/dilla-media/tests/mic_bursts.rs. The desktop's own sound server is never reached or changed, and
# everything started here is stopped on exit. Needs pipewire, wireplumber, pipewire-pulse, pactl and python3.
#
# Usage: scripts/private-pipewire-burst.sh <quantum> <command...>
#   Build the test binary (its path is printed): npm run cargo -- test -p dilla-media --test mic_bursts --locked --no-run
#   scripts/private-pipewire-burst.sh 2048 <binary> --ignored --nocapture --test-threads=1 server::
set -u
[ $# -ge 2 ] || { echo "usage: $0 <quantum> <command...>" >&2; exit 2; }
quantum=$1; shift
dir=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/pwburst.XXXXXX") || exit 3
pids=()
cleanup() { [ ${#pids[@]} -eq 0 ] || kill "${pids[@]}" 2>/dev/null; wait 2>/dev/null; rm -rf "$dir"; }
trap cleanup EXIT
mkdir -p "$dir"/{run,cfg/pipewire/pipewire.conf.d,state}; chmod 700 "$dir" "$dir/run"
export XDG_RUNTIME_DIR=$dir/run XDG_CONFIG_HOME=$dir/cfg XDG_STATE_HOME=$dir/state
export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent PULSE_SERVER=unix:$dir/run/pulse/native
unset PIPEWIRE_RUNTIME_DIR PIPEWIRE_REMOTE PULSE_RUNTIME_PATH DISPLAY WAYLAND_DISPLAY
cat > "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/quantum.conf" <<C
context.properties = { default.clock.quantum = $quantum default.clock.min-quantum = $quantum default.clock.max-quantum = $quantum default.clock.rate = 48000 }
C
pipewire >"$dir/pipewire.log" 2>&1 & pids+=($!)
sleep 1
wireplumber -p policy >"$dir/wireplumber.log" 2>&1 & pids+=($!)
pipewire-pulse >"$dir/pulse.log" 2>&1 & pids+=($!)
sleep 2
pw-metadata -n settings 0 clock.force-quantum "$quantum" >/dev/null || { echo "the private PipeWire did not start" >&2; exit 3; }
pactl load-module module-null-sink sink_name=tone rate=48000 channels=1 channel_map=mono >/dev/null || exit 3
pactl load-module module-remap-source source_name=burstmic master=tone.monitor channels=1 channel_map=mono >/dev/null || exit 3
python3 -I -c "
import wave,math,struct,sys
w=wave.open(sys.argv[1],'wb');w.setnchannels(1);w.setsampwidth(2);w.setframerate(48000)
w.writeframes(b''.join(struct.pack('<h',int(6000*math.sin(2*math.pi*440*i/48000))) for i in range(48000*60)))" "$dir/tone.wav"
pw-cat -p --target tone "$dir/tone.wav" & pids+=($!)
sleep 1
export DILLA_TEST_BURST_SOURCE=burstmic
( sleep 3; pw-top -b -n 2 | awk '$3>0{print $3"/"$4}' | sort -u | tr '\n' ' ' >"$dir/quanta" ) & top=$!
"$@"; rc=$?
wait "$top"
echo "graph quanta seen: $(cat "$dir/quanta")"
echo "server overrun warnings: $(grep -c 'overrun recover' "$dir/pulse.log")"
grep -m1 -oE 'avail:[0-9]+ max:[0-9]+ skip:[0-9]+' "$dir/pulse.log"
exit "$rc"
