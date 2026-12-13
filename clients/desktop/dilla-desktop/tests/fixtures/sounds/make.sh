#!/bin/sh
# The soundboard decoder's fixtures (Task 9): a 440 Hz tone, 12 s, 44.1 kHz stereo, in each compressed input format the
# add dialog takes. Each stays under 1 MB. The WAV fixture is not committed: the tests write it themselves (about 2.1 MB).
# Needs ffmpeg with libmp3lame, libvorbis, libopus and flac. Run from anywhere; writes next to this script.
set -eu
cd "$(dirname "$0")"
tone="sine=frequency=440:sample_rate=44100:duration=12"
run() {
    ffmpeg -hide_banner -loglevel error -y -f lavfi -i "$tone" -ac 2 -af "volume=0.5" "$@"
}
run -ar 44100 -c:a libmp3lame -b:a 96k tone.mp3
run -ar 44100 -c:a libvorbis -q:a 2 tone.ogg
# libopus takes no 44.1 kHz input: the 44.1 kHz tone is resampled to the 48 kHz Opus always codes at.
run -ar 48000 -c:a libopus -b:a 64k tone.opus.ogg
run -ar 44100 -c:a flac -compression_level 12 tone.flac
