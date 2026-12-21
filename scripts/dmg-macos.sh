#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
    "") ./scripts/package-macos.sh ;;
    --stapled-app) xcrun stapler validate target/release/Texodus.app ;;
    *) echo "Usage: $0 [--stapled-app]" >&2; exit 2 ;;
esac
bundle=target/release/Texodus.app
version=$(plutil -extract CFBundleShortVersionString raw "$bundle/Contents/Info.plist")
arch=$(lipo -archs "$bundle/Contents/MacOS/texodus-native" | tr ' ' '-')
output="target/release/Texodus-$version-$arch.dmg"
stage=$(mktemp -d target/release/.texodus-dmg.XXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/image"
ditto "$bundle" "$stage/image/Texodus.app"
ln -s /Applications "$stage/image/Applications"
hdiutil create -quiet -volname Texodus -fs HFS+ -format UDZO \
    -srcfolder "$stage/image" "$stage/Texodus.dmg"
if [ -n "${TEXODUS_SIGN_IDENTITY:-}" ]; then
    codesign --timestamp --sign "$TEXODUS_SIGN_IDENTITY" "$stage/Texodus.dmg"
    codesign --verify --verbose "$stage/Texodus.dmg"
fi
hdiutil verify -quiet "$stage/Texodus.dmg"
# A previous feed signs the previous bytes, even for the same version.
if [ -f target/release/appcast.xml ]; then
    mv -f target/release/appcast.xml target/release/appcast.previous.xml
fi
mv -f "$stage/Texodus.dmg" "$output"
(cd target/release && shasum -a 256 "$(basename "$output")" > "$(basename "$output").sha256")
printf '%s\n' "$output"
