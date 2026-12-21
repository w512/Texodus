<p align="center"><img src="assets/icon-128.png" width="88" alt=""></p>

# Texodus

Texodus is a native Markdown editor for **macOS on Apple Silicon**, written in Rust with GPUI. Write in a single column, preview the finished document, or keep both views in sync as you edit.

[Download from GitHub Releases](https://github.com/w512/texodus/releases) · [What's new in 5.0](CHANGELOG.md) · [Build from source](#build-from-source)

![A field notebook in Texodus with a workspace, Markdown source, a rendered table and interactive tasks](screenshots/editor.png)

## Install

1. Download **Texodus-5.0.0-arm64.dmg** from the releases page. Version 5 requires macOS 12 or later and an Apple Silicon Mac.
2. Quit Texodus, open the disk image and drag **Texodus.app** to **Applications**.
3. Eject the image and open Texodus from Applications.

**Upgrading from 4.x?** Save your drafts to files before replacing the app. Open your Markdown files directly in version 5. The new editor starts with its own preferences and session. On Windows and Linux, use the [4.6.5 release](https://github.com/w512/texodus/releases/tag/v4.6.5).

Use **Texodus → Check for Updates…** to check manually. To check once a day, enable **Settings → Files → Automatically check for updates**. You decide when to install an update.

## Working with Markdown

- **Write and review.** Drag the column edges to adjust the line length. Switch between the editor, split view and preview without losing your place. Check off tasks directly in the preview.
- **Navigate a project.** Open a folder, filter files with Quick Open and jump between headings in the outline. Pin tabs or use separate windows for different projects.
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

On a Mac with Xcode, the Metal toolchain and rustup installed, clone the repository and run the following commands. The Rust toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml).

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
