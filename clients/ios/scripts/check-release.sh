#!/bin/sh
# Builds the app as it ships (Release, for a phone, unsigned) and refuses it if it holds what only the walk's tests may ask for: the
# stand-in engine, the screens' fixtures, the test host, or its switches -standIn, -asNew and -voiceFactoryCheck (and the engine's
# factory check that the last one calls), or an engine built with its test hooks: a dilla_testing_build_* marker, or the walks'
# silent audio host and its switch DILLA_SILENT_AUDIO (clients/phone-engine/src/silent_audio.rs), or a DILLA_TESTING_BUILD string:
# the app links with dead-stripping and no exported symbols, so the markers' functions are gone from it, and each test feature
# leaves a string in a section the linker keeps (clients/phone-engine/src/lib.rs). check-phone-sources.mjs reads the same
# in the sources; this reads the binary. On a Mac with the engine built (clients/phone-engine/build-ios.sh) and the project generated.
# `sh scripts/check-release.sh <derived-data folder> [simulator]`
#   simulator: the same Release build for the simulator, over the engine's simulator slice (the same sources and the same engine
#   features, so the same parts linked): what CI's iOS job has. A TestFlight upload runs it for a phone, without the word
#   (scripts/check-ci-workflow.mjs holds both).
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
derived=${1:?the derived-data folder}
case ${2:-} in
  '') destination='generic/platform=iOS' products=Release-iphoneos ;;
  simulator) destination='generic/platform=iOS Simulator' products=Release-iphonesimulator ;;
  *) echo "usage: sh scripts/check-release.sh <derived-data folder> [simulator]" >&2; exit 2 ;;
esac
xcodebuild -quiet -project "$here/App/Dilla.xcodeproj" -scheme Dilla -configuration Release -destination "$destination" \
  -derivedDataPath "$derived" CODE_SIGNING_ALLOWED=NO build
binary="$derived/Build/Products/$products/Dilla.app/Dilla"
found=$( { nm "$binary" | grep -E 'StandIn|ScreenFixtures|TestHost|phone_engine_voice_factory_check|dilla_testing_build_' || true
  strings "$binary" | grep -E -- '^-(standIn|asNew|voiceFactoryCheck)$|DILLA_SILENT_AUDIO|DILLA_TESTING_BUILD' || true; } | wc -l | tr -d ' ')
[ "$found" = 0 ] || { echo "the Release app holds $found symbols or switches that only the tests may: see nm and strings of $binary" >&2; exit 1; }
echo "the Release app holds no stand-in, fixture, test host or test switch"
