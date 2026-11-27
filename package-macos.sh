#!/bin/sh
set -eu
cd "$(dirname "$0")"
if [ "$(uname -s)" != Darwin ]; then
    echo "Build the Thumbs disk image on macOS." >&2
    exit 1
fi

MACOS_TARGET=${MACOS_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}
export MACOS_TARGET
sh ./build-macos.sh
bundle="target/$MACOS_TARGET/release/Thumbs.app"
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$bundle/Contents/Info.plist")
output="target/packages/Thumbs-$version-macos-${MACOS_TARGET%%-*}.dmg"

mkdir -p target/packages
stage=$(mktemp -d "target/packages/.thumbs.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' HUP INT TERM
mkdir "$stage/volume"
ditto "$bundle" "$stage/volume/Thumbs.app"
ln -s /Applications "$stage/volume/Applications"
hdiutil create -volname Thumbs -srcfolder "$stage/volume" -fs HFS+ -format UDZO "$stage/Thumbs.dmg"
hdiutil verify "$stage/Thumbs.dmg"
mv -f "$stage/Thumbs.dmg" "$output"
echo "Built $output"
