#!/bin/sh
# Prepare local GitHub release assets, without publishing anything.
set -eu
cd "$(dirname "$0")/.."
sparkle=$(./scripts/sparkle-macos.sh)
account=dev.texodus.editor
info=target/release/Texodus.app/Contents/Info.plist
version=$(plutil -extract CFBundleShortVersionString raw "$info")
build=$(plutil -extract CFBundleVersion raw "$info")
tag=${1:-v$version}
case "$tag" in ''|*[!0-9A-Za-z._-]*) echo "Invalid release tag" >&2; exit 1 ;; esac
key=$("$sparkle/bin/generate_keys" --account "$account" -p)
test "$key" = "$(plutil -extract SUPublicEDKey raw "$info")" || { echo "Sparkle key mismatch" >&2; exit 1; }
image="Texodus-$version-arm64.dmg"
(cd target/release && shasum -a 256 -c "$image.sha256")
work=$(mktemp -d target/release/.appcast.XXXXXX)
trap 'rm -rf "$work"' EXIT
cp "target/release/$image" "$work/"
url="https://github.com/w512/texodus/releases/download/$tag/"
"$sparkle/bin/generate_appcast" --account "$account" --maximum-deltas 0 --download-url-prefix "$url" "$work"
"$sparkle/bin/sign_update" --account "$account" --verify "$work/appcast.xml"
signature=$(python3 - "$work/appcast.xml" "$url$image" "$build" "$version" <<'PY'
import sys
import xml.etree.ElementTree as ET
path, url, build, version = sys.argv[1:]
xml = ET.parse(path)
item, = xml.findall('channel/item')
assert item.findtext('{*}version') == build
assert item.findtext('{*}shortVersionString') == version
assert xml.findtext('.//{*}bundleIdentifier') == 'dev.texodus.editor'
enclosure = item.find('enclosure')
assert enclosure.get('url') == url
print(next(v for k,v in enclosure.attrib.items() if k.endswith('}edSignature')))
PY
)
"$sparkle/bin/sign_update" --account "$account" --verify "$work/$image" "$signature"
mv "$work/appcast.xml" target/release/appcast.xml
printf 'Verified release assets for %s in target/release\n' "$tag"
