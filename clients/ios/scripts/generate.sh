#!/bin/sh
# Writes Gallery/Gallery.xcodeproj from project.yml. XcodeGen 2.49.1 is $XCODEGEN, or the one on the path.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tool=${XCODEGEN:-$(command -v xcodegen || true)}
[ -n "$tool" ] && [ -x "$tool" ] || { echo "no XcodeGen: set XCODEGEN to version 2.49.1" >&2; exit 2; }
case $("$tool" --version) in
  *2.49.1*) ;;
  *) echo "XcodeGen is not 2.49.1" >&2; exit 2 ;;
esac
"$tool" generate --quiet --spec "$here/Gallery/project.yml" --project "$here/Gallery"
