# Changelog

## 5.0.0

The first native Rust and GPUI release of Texodus targets macOS 12 and later on Apple Silicon. The desktop app no longer requires a webview or a JavaScript build toolchain.

### Writing and navigation

- Switch between editor, split and preview modes, adjust column width by dragging, or hide the surrounding controls in Focus mode.
- Browse a workspace, jump to headings, pin and reorder tabs, and find commands with ⌘K.
- Search the rendered document, replace regular expression matches and undo a bulk replacement in one step.
- Select across offscreen preview blocks and copy rendered text or Markdown from the context menu.

### Rendering and export

- Render tables, interactive task lists, footnotes, local images, Mermaid diagrams and TeX math.
- Choose light and dark themes and adjust editor and preview text sizes independently.
- Export the current document to standalone HTML, PDF or plain text.

### Files and updates

- Restore windows, tabs, selections and scroll positions. Recover unsaved edits and untitled drafts after a crash.
- Detect external changes and prevent accidental overwrites of a document open in another window.
- Check for signed updates with Sparkle. Automatic checks are opt-in.

### Moving from 4.x

Save unsaved documents before installing 5.0.0. Settings and sessions from 4.x are separate. Existing Markdown files open directly. Windows and Linux users can continue with [4.6.5](https://github.com/w512/texodus/releases/tag/v4.6.5).

## Earlier releases

See the [release history](https://github.com/w512/texodus/releases) for previous versions.
