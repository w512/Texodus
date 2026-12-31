#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --target-dir target -p texodus-native
version=$(awk -F '"' '/^version = /{print $2; exit}' crates/texodus-native/Cargo.toml)
build=$(cat crates/texodus-native/build-number)
test -n "$version" && test "$build" -gt 0 || exit 1
sparkle=$(./scripts/sparkle-macos.sh)
# Assemble from scratch so a prior signature, ticket or framework never leaks into a build.
stage=$(mktemp -d target/release/.package.XXXXXX)
trap 'rm -rf "$stage"' EXIT
bundle="$stage/Texodus.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp -p target/release/texodus-native "$bundle/Contents/MacOS/texodus-native"
# The full copy names the functions in crash reports. The bundle goes without them.
cp -p target/release/texodus-native target/release/texodus-native.symbols
strip "$bundle/Contents/MacOS/texodus-native"
cp assets/licenses/GPUI-LICENSE.txt "$bundle/Contents/Resources/"
framework="$bundle/Contents/Frameworks/Sparkle.framework"
mkdir -p "$bundle/Contents/Frameworks"
ditto "$sparkle/Sparkle.framework" "$framework"
cp "$sparkle/LICENSE" "$bundle/Contents/Resources/Sparkle-LICENSE.txt"
cp assets/icon.icns "$bundle/Contents/Resources/icon.icns"
cp assets/themes/gpui/LICENSE-APACHE "$bundle/Contents/Resources/GPUI-Themes-LICENSE.txt"
cp assets/licenses/typst/* "$bundle/Contents/Resources/"
cp assets/licenses/latex-rust/* "$bundle/Contents/Resources/"
cp assets/licenses/mermaid-rs-renderer.txt "$bundle/Contents/Resources/Mermaid-LICENSE.txt"
cp vendor/markdown/license "$bundle/Contents/Resources/Markdown-LICENSE.txt"
cp vendor/gpui-component/LICENSE-APACHE "$bundle/Contents/Resources/GPUI-Component-LICENSE.txt"
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>texodus-native</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>CFBundleIdentifier</key><string>dev.texodus.editor</string>
<key>CFBundleName</key><string>Texodus</string>
<key>CFBundleDisplayName</key><string>Texodus</string>
<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$build</string>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>Markdown document</string>
<key>CFBundleTypeRole</key><string>Editor</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>net.daringfireball.markdown</string></array>
<key>CFBundleTypeExtensions</key><array><string>md</string><string>markdown</string><string>mdown</string><string>mkd</string></array>
</dict><dict>
<key>CFBundleTypeName</key><string>Plain text document</string>
<key>CFBundleTypeRole</key><string>Editor</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>public.plain-text</string></array>
<key>CFBundleTypeExtensions</key><array><string>txt</string></array>
</dict></array>
<key>UTImportedTypeDeclarations</key><array><dict>
<key>UTTypeIdentifier</key><string>net.daringfireball.markdown</string>
<key>UTTypeDescription</key><string>Markdown Document</string>
<key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
<key>UTTypeTagSpecification</key><dict>
<key>public.filename-extension</key><array><string>md</string><string>markdown</string><string>mdown</string><string>mkd</string></array>
<key>public.mime-type</key><string>text/markdown</string>
</dict></dict></array>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>SUFeedURL</key><string>https://github.com/w512/texodus/releases/latest/download/appcast.xml</string>
<key>SUPublicEDKey</key><string>KxhlUauB9XaiH9N5ugmegFKpiGrr8PEPXgt0GQSqcm8=</string>
<key>SUVerifyUpdateBeforeExtraction</key><true/>
<key>SURequireSignedFeed</key><true/>
<key>SURequireFeedBundleIdentifier</key><true/>
<key>SUAllowsAutomaticUpdates</key><false/>
<key>SUEnableAutomaticChecks</key><false/>
<key>SUScheduledCheckInterval</key><integer>86400</integer>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
if [ -n "${TEXODUS_SIGN_IDENTITY:-}" ]; then
    base="$framework/Versions/B"
    for item in "$base"/XPCServices/*.xpc "$base/Autoupdate" "$base/Updater.app" "$framework"; do
        codesign --force --options runtime --timestamp --preserve-metadata=entitlements --sign "$TEXODUS_SIGN_IDENTITY" "$item"
    done
    codesign --force --options runtime --timestamp --sign "$TEXODUS_SIGN_IDENTITY" "$bundle"
else
    codesign --force --sign - "$bundle"
fi
codesign --verify --deep --strict --verbose "$bundle"
# Swap complete bundles without truncating executables mapped by a running editor.
python3 - "$bundle" target/release/Texodus.app <<'END'
import ctypes, errno, os, sys, tempfile
source, dest = map(os.fsencode, sys.argv[1:])
if os.path.lexists(dest):
    if os.path.islink(dest) or not os.path.isfile(dest + b"/Contents/MacOS/texodus-native"):
        sys.exit("Unexpected destination for Texodus.app")
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.renamex_np(source, dest, 2):  # RENAME_SWAP on macOS
        error = ctypes.get_errno()
        if error not in (errno.EPERM, errno.ENOTSUP):
            raise OSError(error, "Cannot swap application bundles")
        # A previously notarized bundle can allow a move but refuse an exchange.
        # Keep it outside the staging directory so cleanup never deletes it.
        backup = tempfile.mkdtemp(prefix=b"previous-app-", dir=b"target")
        prior = os.path.join(backup, b"Texodus.app")
        os.rename(dest, prior)
        try:
            os.rename(source, dest)
        except OSError:
            os.rename(prior, dest)
            raise
        print("Previous build retained at", os.fsdecode(prior))
else:
    os.rename(source, dest)
END
bundle=target/release/Texodus.app
touch "$bundle"
printf '%s\n' "$bundle"
