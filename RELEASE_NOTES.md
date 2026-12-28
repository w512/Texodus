# Texodus 5.2.1

This release fixes Texodus on Windows. Versions 5.0.0 to 5.2.0 closed at startup with an "Access is denied" error. Thanks to Sahil12524 for [reporting it](https://github.com/w512/texodus/issues/12).

If Texodus 5 did not start on your Windows PC, run the new installer. You do not need to uninstall the old version first.

Nothing else has changed. On macOS and Linux, this version works the same as 5.2.0.

## New in 5.2

- **Line numbers in the preview.** They match the lines of your file, including blank ones. Turn them on in **Settings → Text & Layout → Line Numbers in Preview**.
- **Aligned split view.** Text has the same width in both panes. With the same font and font size, paragraphs, lists and code stay level with the editor.
- **Smooth synchronized scrolling.** The other pane follows your scrolling without jumps, also inside long paragraphs.

See the [changelog](https://github.com/w512/texodus/blob/v5.2.1/CHANGELOG.md) for all changes.

## Install or upgrade

Save your drafts and quit the previous version.

- **macOS** — In Texodus 5.0 or later, use **Texodus → Check for Updates…**, or open `Texodus-5.2.1-arm64.dmg` and drag Texodus to Applications. The app and image are signed and notarized. Requires macOS 12 or later on Apple Silicon.
- **Windows x64** — Run `Texodus-5.2.1-x64-setup.exe`. The installer is unsigned and installs for the current user.
- **Linux x86-64** — Run `sudo apt install ./Texodus-5.2.1_amd64.deb` or make `Texodus-5.2.1-x86_64.AppImage` executable and launch it. Both packages were built on Ubuntu 24.04.

`SHA256SUMS.txt` covers the Windows and Linux packages. The DMG has a separate checksum.

**From 4.x** — Your Markdown files open directly. Preferences and open sessions from 4.x are separate.
