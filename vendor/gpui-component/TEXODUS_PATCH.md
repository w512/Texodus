# Texodus GPUI Component extension

Upstream: https://github.com/longbridge/gpui-component
Revision: 063e55bbc4fb13907a988111e3581595cbcaefde (0.5.2).
License: Apache-2.0, preserved in LICENSE-APACHE.

This directory contains upstream crates/ui, crates/macros, themes and README.md. The root Cargo.toml is a reduced workspace containing ui and macros with the original pinned workspace dependencies. Assets remain the git dependency at the same revision. Texodus selects this UI with a root Cargo [patch] and excludes this nested workspace from its own members. The upstream checkout in Cargo's cache is never modified.

## Changes

- InputState::set_selection selects a byte range without text edits or a per-character action loop.
- InputState::replace_transaction applies an explicit edit, isolates its undo group and selects the requested byte range. Active composition and disabled fields are left untouched.
- History::checkpoint separates explicit commands from adjacent typing and from one another.
- InputState::typing_transform transforms a committed single-character insertion before it reaches history. It runs only without an explicit replacement range or active IME marking. Bulk insertion bypasses this callback.
- text::LinkHandler optionally handles rich-text links inside the app. Unhandled links preserve upstream behavior. Texodus routes local anchors to Outline and permits only HTTP/HTTPS externally.
- Redundant imports of deprecated primitive modules std::usize/std::f32 were removed to keep the local dependency warning-free on Rust 1.100.

The source changes are recorded in texodus.patch relative to the upstream revision. The patch can be applied with git apply in a fresh checkout of that revision. The reduced workspace manifest is specific to this source distribution.

## Additions for Texodus 0.6.0

- PreparedMarkdown::from_ast and TextView::prepared accept the application's sanitized markdown-rs AST. Conversion is reusable and does not tokenize Markdown again.
- TextView::on_task_toggle supplies the local ListItem byte position and checked value. Native code validates the document revision and edits exactly one source marker.
- ImageHandler resolves Markdown images to application-validated image bytes in both inline-flow measurement and image rendering. Texodus substitutes private resource keys and never delegates network or arbitrary filesystem loading to TextView.
- Ordered lists retain their starting number. Hard line breaks and mixed ordinary/task nested lists render correctly.
- InputState::reveal_byte_at_top scrolls to source without changing the caret or selection. InputEvent::Scroll identifies a real editor wheel gesture so programmatic synchronization does not feed back.
- InputState::undo/redo are public for the document window's Preview Only history commands. Normal focused inputs retain the original action handling.

PreparedMarkdown assumes the caller has applied its content policy. The generic component keeps its original Markdown/HTML APIs. The application-specific sanitizer and filesystem/image bounds live in texodus-core and texodus-native.

## Additions for Texodus 0.6.1

- BlinkCursor owns a single cancellable timer. Stop cancels pending pause/blink work; an epoch check prevents stale callbacks from restarting the loop.
- InputState starts blinking only for a focused input in an active window. Programmatic edits while inactive cannot restart the cursor.
- A deterministic timer test covers stop during a pause, repeated focus and resuming after reactivation. The native test target includes this exact source file so the test uses the application's locked dependency graph.

## Additions for Texodus 0.7.2

- InlineImageMetricsHandler supplies optional width, height and baseline in ems for inline objects. A paragraph containing only a measured object uses the same flow as a mixed paragraph.
- InlineFlow reserves space above and below the common baseline using shaped text metrics and the supplied baseline. Unmeasured images keep their intrinsic size next to text and shrink only to the available width.
- Explicit line breaks restart the GPUI line wrapper with UTF-8 positions preserved. Inline objects occupy one atomic unit during wrapping.

## Texodus 0.8.1

- Drop injection layers whose absolute ranges or contents can change after an edit. The main tree receives InputEdit separately. Reset the parser after cancellation so it cannot resume parsing obsolete input on the next edit.
- Validate cumulative UTF-8 boundaries and total byte coverage of style runs after wrapping and applying overlays. Fall back to the base style for one visual line if necessary.

## Texodus 0.8.2

- InputState::on_scroll_wheel is public so the editor margins can share wheel handling, scroll limits and synchronization with the text area.

## Texodus 0.8.3

- Measure the line-number gutter and apply the new wrap width before calculating visible editor rows. Resizing a column can otherwise leave the current frame clipped until the next input event.

## Texodus 0.8.4

- Inline resolves a soft-wrap boundary to the next row for character hit testing and the selection start. The exclusive selection end keeps GPUI's preceding-row position. Explicit newline characters retain their original location.

## Texodus 0.8.5

- WindowTextSelection records selected UTF-8 ranges in inline paint order and the copy text for prepared Markdown blocks after release. Weak references identify the original prepared blocks after list virtualization. Blocks outside the released selection never inherit old screen coordinates. Clearing selection drops the snapshots.

## Texodus 0.9.0, build 27

- Root::select_all_prepared stores the document text supplied by the preview. SelectionPass::All highlights every inline when its prepared block enters the viewport. The window selection controller clears the snapshot on the next left click.

## Texodus 0.9.1, build 28

- InputElement schedules focus cleanup only for unfocused inputs and captures the entity ID. A deferred frame can otherwise retain the closed input and its document while the window is inactive. Run python3 scripts/check-memory-macos.py from the Texodus workspace to exercise repeated open and close cycles.

## Additions after Texodus 5.0.0

- InputState::index_for_mouse_position is public, so files dropped on the editor are inserted at the pointer.
- TextView::marks paints search results over rendered text without touching the selection, and reports the bounds of the current one.
- InputState::visual_row_count, line_to_visual_row and visual_row_to_line map source lines through soft wraps and folds for synchronized scrolling. They replace InputState::scroll_top_row. InputState::text_inset reports the width taken by line numbers and margins, so both panes can wrap text at the same width. The line-number gutter is rounded up to a whole pixel for the same reason.
- TextView::on_line reports the window row where each source line of a prepared AST starts: lines of a paragraph, list items, table rows and code. Texodus numbers the preview with it. TextViewStyle::source_row gives blank lines, code fences and rules inside a block a row each, so every number has a place.
- List items render every kind of block: code, tables, quotes and headings were dropped. Text after a nested list no longer repeats the bullet of its item.
- PopupMenu draws a submenu as a deferred element. A scrollable menu used to clip its submenus, so they never appeared.

## Maintenance and verification

Keep GPUI, GPUI Component and assets revisions explicit. On upgrade, rebase texodus.patch onto the new upstream sources, compare the reduced manifest and update the provenance here.

Run cargo test --locked --workspace, cargo clippy --locked --workspace --all-targets --features smoke -- -D warnings, and the real-window smoke run described in the project README. Editor smoke covers Unicode, single-command undo and redo, list continuation, pairing, normal paste, the smart-typing preference, regex replacements, error handling, preview search, TOC navigation, GFM tasks in Preview Only, stable cached blocks, image invalidation and real wheel events in both panes. System IME and other operating systems still require manual acceptance.
