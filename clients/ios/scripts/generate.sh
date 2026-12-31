#!/bin/sh
# Writes Gallery/Gallery.xcodeproj and App/Dilla.xcodeproj from their project.yml. XcodeGen 2.49.1 is $XCODEGEN, or the one on the path. It is run only when
# it is the program of the release on GitHub, by its digest.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tool=${XCODEGEN:-$(command -v xcodegen || true)}
[ -n "$tool" ] && [ -x "$tool" ] || { echo "no XcodeGen: set XCODEGEN to version 2.49.1" >&2; exit 2; }
digest=$(shasum -a 256 "$(realpath "$tool")" | cut -d ' ' -f 1)
[ "$digest" = d89afcc689615bfd22b84f36c429d873a636884f5c5576db8b1004d2d3c3f663 ] || { echo "this XcodeGen is not the released 2.49.1: $digest" >&2; exit 2; }
"$tool" generate --quiet --spec "$here/Gallery/project.yml" --project "$here/Gallery"
# The app takes the engine that clients/phone-engine/build-ios.sh wrote, where it wrote it.
PHONE_ENGINE_OUT=${PHONE_ENGINE_OUT:-$HOME/.cache/dg/target-phone-app/ios} "$tool" generate --quiet --spec "$here/App/project.yml" --project "$here/App"
