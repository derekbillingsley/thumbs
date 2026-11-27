#!/bin/sh
set -eu
cd "$(dirname "$0")"
if [ "$(uname -s)" != Darwin ]; then
    echo "Run this script on a Mac with Rust and the Xcode Command Line Tools." >&2
    exit 1
fi
target=${MACOS_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) echo "Unsupported macOS target: $target" >&2; exit 1 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --locked --release --target "$target" --target-dir target
bundle="target/$target/release/Thumbs.app"
mkdir -p "$bundle/Contents/MacOS"
install -m 755 "target/$target/release/thumbnail-viewer" "$bundle/Contents/MacOS/Thumbs"
install -m 644 macos/Info.plist "$bundle/Contents/Info.plist"
package=$(cargo pkgid --locked)
version=${package##*[@#]}
plutil -replace CFBundleShortVersionString -string "$version" "$bundle/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle"
echo "Built $bundle"
