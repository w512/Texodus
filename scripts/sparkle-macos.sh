#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
version=2.11.0
sha=34940e60a4f8a0b1c3bcbb8a6ecc15a0708b55d0b667e9a3bfc732df354bb89e
root="target/sparkle-$version"
mkdir -p target
archive="$root.tar.xz"
if [ ! -f "$archive" ]; then
    tmp=$(mktemp target/sparkle-download.XXXXXX)
    trap 'rm -f "$tmp"' EXIT
    curl -fsSL --retry 3 "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$tmp"
    echo "$sha  $tmp" | shasum -a 256 -c - >&2
    mv "$tmp" "$archive"
fi
echo "$sha  $archive" | shasum -a 256 -c - >&2
mkdir -p "$root"
tar -xf "$archive" -C "$root" ./Sparkle.framework ./bin ./LICENSE
cmp "$root/LICENSE" assets/licenses/Sparkle-LICENSE.txt
printf '%s\n' "$root"
