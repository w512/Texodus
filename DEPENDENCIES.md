# Texodus dependencies

The workspace uses Rust 2024. [Cargo.lock](Cargo.lock) pins the full dependency graph. This is a guide to the main components and their source distributions.

| Component | Version or revision | License |
|---|---|---|
| [Sparkle](https://github.com/sparkle-project/Sparkle/releases/tag/2.11.0) for macOS | 2.11.0 | [License and notices](assets/licenses/Sparkle-LICENSE.txt) |
| GPUI 0.2.2 and gpui_platform | zed-industries/zed 1d217ee39d381ac101b7cf49d3d22451ac1093fe | Apache-2.0 |
| GPUI Component 0.5.2, assets 0.5.1 | longbridge/gpui-component 063e55bbc4fb13907a988111e3581595cbcaefde | Apache-2.0, Lucide icons ISC |
| notify, async-channel | 7.0.0, 2.5.0 | CC0-1.0, MIT/Apache-2.0 |
| libc (macOS), xattr (Linux), windows-sys (Windows) | 0.2.186, 1.6.1, 0.61.2 | MIT/Apache-2.0 |
| rfd, dirs | 0.15.4, 6.0.0 | MIT, MIT/Apache-2.0 |
| tempfile, same-file, sha2 | 3.27.0, 1.0.6, 0.10.9 | MIT/Apache-2.0, Unlicense/MIT, MIT/Apache-2.0 |
| unicode-segmentation, url, percent-encoding | 1.13.3, 2.5.8, 2.3.2 | MIT/Apache-2.0 |
| serde, serde_json | 1.0.228, 1.0.150 | MIT/Apache-2.0 |
| image (PNG/JPEG) | 0.25.10 | MIT/Apache-2.0 |

## Source patches

The workspace uses local copies of [GPUI Component](vendor/gpui-component/TEXODUS_PATCH.md) and [markdown](vendor/markdown/). Keep the Cargo patches and upstream revisions aligned when upgrading. The [GPUI license](assets/licenses/GPUI-LICENSE.txt), [component license](vendor/gpui-component/LICENSE-APACHE) and [Markdown license](vendor/markdown/license) ship with the macOS app.

## Rendering and themes

- [Mermaid](assets/licenses/mermaid-rs-renderer.txt) and [LaTeX](assets/licenses/latex-rust/) are rendered locally. PDF export uses [Typst](assets/licenses/typst/).
- The bundled [GPUI themes](assets/themes/gpui/) come from [GPUI Component](https://github.com/longbridge/gpui-component/tree/063e55bbc4fb13907a988111e3581595cbcaefde/themes). The JSON files preserve upstream attribution. [Texodus themes](assets/themes/texodus.json) adapt the 4.6.5 palettes.
- [Sparkle packaging](scripts/sparkle-macos.sh) checks the pinned archive digest before extracting the framework and release tools. Only the framework is embedded in the application.
