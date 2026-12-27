<p align="center"><img src="assets/icon-128.png" width="88" alt=""></p>

# Texodus

Texodus is a native Markdown editor for **macOS, Windows and Linux**, written in Rust with GPUI. Write in a single column, preview the finished document, or keep both views in sync as you edit.

[Download from GitHub Releases](https://github.com/w512/texodus/releases) · [What's new in 5.2](CHANGELOG.md) · [Build from source](#build-from-source)

![A field notebook in Texodus with a workspace, Markdown source, a rendered table and interactive tasks](screenshots/editor.png)

## Install

Download the package for your system from [GitHub Releases](https://github.com/w512/texodus/releases).

- **macOS 12+ on Apple Silicon** — Open the DMG and drag Texodus to Applications.
- **Windows x64** — Run the per-user NSIS installer ending in `-x64-setup.exe`. The installer is unsigned.
- **Linux x86-64** — On Ubuntu 24.04, run `sudo apt install ./Texodus-5.2.0_amd64.deb` or make the AppImage executable with `chmod +x Texodus-5.2.0-x86_64.AppImage` and launch it. Both packages are built on Ubuntu 24.04. Older distributions may lack the required glibc version.

**Upgrading from 4.x?** Save your drafts to files before replacing the app. Open your Markdown files directly in version 5. The new editor starts with its own preferences and session.

On macOS, use **Texodus → Check for Updates…** to check manually. To check once a day, enable **Settings → Files → Automatically check for updates**. You decide when to install an update.

## Working with Markdown

- **Write and review.** Drag the column edges to adjust the line length. Switch between the editor, split view and preview without losing your place. Check off tasks directly in the preview.
- **Set text sizes.** In **Settings → Text & Layout**, changing either font size updates both panes by default. Turn off **Sync Editor and Preview Font Size** to restore the separate preview size and adjust each pane independently.
- **Match lines.** The preview numbers the lines of the source. In split view, text at the same font size and in the same font lines up with the editor. Turn the numbers off with **Line Numbers in Preview** in **Settings → Text & Layout**.
- **Navigate a project.** Open a folder, filter files with Quick Open and jump between headings in the outline. Pin tabs or use separate windows for different projects.
- **Arrange the sidebar.** Use **View → Show Workspace** and **View → Show Outline** to choose sections. Drag the horizontal divider to change their proportions or the right edge to change the sidebar width. Double-click either boundary to reset it. Press Esc to cancel a drag.
- **Add images.** Paste a screenshot or drop image files on the editor. Texodus saves them in an `assets` folder beside the document and inserts the links. Change the folder name in **Settings → Files**.
- **Search a project.** Press **Command+Option+Shift+F** to find text in every document of the folder, including edits you have not saved yet. Press Enter or click a result to open it.
- **Edit across a document.** Search rendered text, use regular expressions and capture groups, and undo a replacement across the whole file in one step.
- **Publish a copy.** Preview local images, tables, highlighted code, Mermaid diagrams and TeX math. Export the current text, including unsaved edits, to HTML, PDF or plain text.

![A Mermaid flowchart and a typeset equation beside their source in the Nord dark theme](screenshots/diagrams.png)

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Command palette | ⌘K |
| Quick Open | ⌘P |
| Toggle sidebar | ⌥⌘S |
| Editor, split view, preview | ⌘1, ⌘2, ⌘3 |
| Focus mode | ⇧⌘F |
| Find / replace | ⌘F / ⌥⌘F |
| Reopen a closed tab | ⇧⌘T |
| Settings | ⌘, |

## Files and recovery

Texodus edits UTF-8 files. If a file changes on disk while you have local edits, the editor asks before overwriting it. Auto Save is optional and applies to files that already have a path.

Crash recovery also covers untitled drafts. Recovery copies are stored as unencrypted text in the local profile, even when **Restore Tabs on Launch** is off. Changes made just before a crash may be missing. Keep separate backups of important files.

## Build from source

Install rustup and the platform build tools (Xcode with Metal on macOS, Visual Studio C++ Build Tools and Windows SDK on Windows, or the packages in [linux-deps.sh](scripts/linux-deps.sh) on Ubuntu). The Rust toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml).

```sh
git clone https://github.com/w512/texodus.git
cd texodus
cargo run --release --locked -p texodus-native -- fixtures/basic.md
```

Run `./scripts/package-macos.sh` to build `target/release/Texodus.app` with Sparkle. Run `./scripts/dmg-macos.sh` to also create a disk image and a SHA-256 checksum. Local builds use an ad hoc signature by default. See [RELEASING.md](RELEASING.md) for Developer ID builds.

### Checks

```sh
cargo fmt --all -- --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets --features smoke -- -D warnings
cargo run --release --locked -p texodus-native --features smoke -- --smoke
```

The last command runs the macOS window tests with an isolated profile. It opens real windows and writes screenshots under `target/`.

## License

Texodus is distributed under the [GNU General Public License v3](LICENSE.txt). See [dependencies and notices](DEPENDENCIES.md) for bundled components.
