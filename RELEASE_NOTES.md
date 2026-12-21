# Texodus 5.0.0

Texodus 5 is a native Markdown editor built with Rust and GPUI. This release is for **macOS 12+ on Apple Silicon, Windows x64 and Linux x86-64**.

## Highlights

- Write in a single column or keep Markdown and preview side by side. Drag the column edges to adjust the reading width.
- Open a project folder, jump to headings and files, and use ⌘K to find commands.
- Check off tasks in the preview, render Mermaid diagrams and TeX math, and export your work as HTML, PDF or plain text.
- Recover unsaved edits and untitled drafts after a crash. Review conflicting changes before replacing a file modified outside Texodus.

## Install or upgrade

Save your drafts and quit the previous version.

- **macOS** — Open `Texodus-5.0.0-arm64.dmg` and drag Texodus to Applications. The app and image are signed and notarized. Native beta users can also use **Texodus → Check for Updates…**.
- **Windows** — Run `Texodus-5.0.0-x64-setup.exe`. The installer is unsigned and installs for the current user.
- **Linux** — Run `sudo apt install ./Texodus-5.0.0_amd64.deb` or make `Texodus-5.0.0-x86_64.AppImage` executable and launch it. Both packages were built on Ubuntu 24.04.

`SHA256SUMS.txt` covers the Windows and Linux packages. The DMG has a separate checksum.

**From 4.x** — Your Markdown files open directly. Preferences and open sessions from 4.x are separate.
