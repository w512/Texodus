# Texodus 5.1.0

Add images without leaving the editor, search a whole project and see matches as you type. This release also fixes problems with saving, quitting and opening files.

## Highlights

- **Paste or drop images.** Texodus saves them in an `assets` folder beside your document and inserts the links. Rename the folder in **Settings → Files**.
- **Search a project.** Press ⌘⌥⇧F on macOS or Ctrl+Alt+Shift+F on Windows and Linux to find text in every document of the folder, including edits you have not saved yet.
- **Find as you type.** The document scrolls to the first match while you type. The preview highlights every match.
- **Arrange the sidebar.** Drag its edge to change the width, and show Workspace and Outline separately.

## Important fixes

- One unreadable open file no longer blocks saving other documents.
- Quitting from the Dock or at logout asks about unsaved documents.
- Opening a file while Texodus is running passes it to the open app.
- Dollar signs in prices and shell variables stay text.

See the [changelog](https://github.com/w512/texodus/blob/v5.1.0/CHANGELOG.md) for all changes.

## Install or upgrade

Save your drafts and quit the previous version.

- **macOS** — In Texodus 5.0, use **Texodus → Check for Updates…**, or open `Texodus-5.1.0-arm64.dmg` and drag Texodus to Applications. The app and image are signed and notarized. Requires macOS 12 or later on Apple Silicon.
- **Windows x64** — Run `Texodus-5.1.0-x64-setup.exe`. The installer is unsigned and installs for the current user.
- **Linux x86-64** — Run `sudo apt install ./Texodus-5.1.0_amd64.deb` or make `Texodus-5.1.0-x86_64.AppImage` executable and launch it. Both packages were built on Ubuntu 24.04.

`SHA256SUMS.txt` covers the Windows and Linux packages. The DMG has a separate checksum.

**From 4.x** — Your Markdown files open directly. Preferences and open sessions from 4.x are separate.
