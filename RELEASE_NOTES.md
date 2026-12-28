# Texodus 5.2.2

This release fixes the **⋯** (More) menu. Export, Format, Sidebar and Appearance showed an arrow, but nothing opened. Thanks to Sahil12524 for [reporting it](https://github.com/w512/texodus/issues/13).

## Fixes

- Export, Format, Sidebar and Appearance open from the More menu.
- The More menu uses the full height of the window. Its last items used to be hidden below the edge, even when there was room for them.
- The sidebar lists the files of a restored project right after launch.

If you use Windows and have 5.0.0, 5.1.0 or 5.2.0, which closed at startup, install this version over it.

## New in 5.2

- **Line numbers in the preview.** They match the lines of your file, including blank ones. Turn them on in **Settings → Text & Layout → Line Numbers in Preview**.
- **Aligned split view.** Text has the same width in both panes. With the same font and font size, paragraphs, lists and code stay level with the editor.
- **Smooth synchronized scrolling.** The other pane follows your scrolling without jumps, also inside long paragraphs.

See the [changelog](https://github.com/w512/texodus/blob/v5.2.2/CHANGELOG.md) for all changes.

## Install or upgrade

Save your drafts and quit the previous version.

- **macOS** — In Texodus 5.0 or later, use **Texodus → Check for Updates…**, or open `Texodus-5.2.2-arm64.dmg` and drag Texodus to Applications. The app and image are signed and notarized. Requires macOS 12 or later on Apple Silicon.
- **Windows x64** — Run `Texodus-5.2.2-x64-setup.exe`. The installer is unsigned and installs for the current user.
- **Linux x86-64** — Run `sudo apt install ./Texodus-5.2.2_amd64.deb` or make `Texodus-5.2.2-x86_64.AppImage` executable and launch it. Both packages were built on Ubuntu 24.04.

`SHA256SUMS.txt` covers the Windows and Linux packages. The DMG has a separate checksum.

**From 4.x** — Your Markdown files open directly. Preferences and open sessions from 4.x are separate.
