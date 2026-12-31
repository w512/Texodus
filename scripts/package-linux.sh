#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${VERSION:?Missing release version}"
cargo build --locked --release -p texodus-native
work=$(mktemp -d "$PWD/target/linux.XXXXXX")
trap 'rm -rf "$work"' EXIT
root="$work/AppDir"
dist="$PWD/target/dist"
name="Texodus-$VERSION-x86_64"
id=dev.texodus.editor
desktop="$root/usr/share/applications/$id.desktop"
icon="$root/usr/share/icons/hicolor/128x128/apps/$id.png"
install -Dm755 target/release/texodus-native "$root/usr/bin/texodus"
# The full copy names the functions in crash reports. The packages go without them.
install -Dm644 target/release/texodus-native target/symbols/texodus-native.symbols
strip "$root/usr/bin/texodus"
install -Dm644 assets/icon-128.png "$icon"
mkdir -p "$(dirname "$desktop")" "$root/usr/share/doc/texodus"
cp target/notices/* "$root/usr/share/doc/texodus/"
cat > "$desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Texodus
Comment=Edit and preview Markdown documents
Exec=texodus %f
Icon=$id
Terminal=false
Categories=Office;TextEditor;
MimeType=text/markdown;text/plain;
StartupWMClass=$id
DESKTOP
desktop-file-validate "$desktop"

cd "$work"
mkdir debian
printf 'Source: texodus\n\nPackage: texodus\nArchitecture: amd64\n' > debian/control
deps=$(dpkg-shlibdeps -O -e"$root/usr/bin/texodus")
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: texodus
Version: $VERSION
Architecture: amd64
Maintainer: Texodus <w512@users.noreply.github.com>
Depends: ${deps#shlibs:Depends=}, libvulkan1, xdg-desktop-portal
Description: Native Markdown editor with live preview
CONTROL
deb="$dist/Texodus-${VERSION}_amd64.deb"
dpkg-deb --root-owner-group --build "$root" "$deb"
dpkg-deb --info "$deb"
dpkg-deb --extract "$deb" unpacked
cmp unpacked/usr/bin/texodus "$root/usr/bin/texodus"
sudo apt-get --simulate install "$deb"
rm "$root/DEBIAN/control"
rmdir "$root/DEBIAN"

curl --fail --location --retry 3 -o linuxdeploy \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo 'c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  linuxdeploy' | sha256sum -c -
chmod +x linuxdeploy
export OUTPUT="$dist/$name.AppImage" APPIMAGE_EXTRACT_AND_RUN=1
# Keep graphics client libraries in sync with the host driver (issue #4).
exclude=()
for lib in 'wayland-*' gbm 'drm*' EGL GL 'GLX*' GLdispatch vulkan; do
    exclude+=(--exclude-library "lib$lib.so*")
done
./linuxdeploy --appdir "$root" "${exclude[@]}" --output appimage
unset APPIMAGE_EXTRACT_AND_RUN
"$OUTPUT" --appimage-extract >/dev/null
test -x squashfs-root/AppRun
test -x squashfs-root/usr/bin/texodus
