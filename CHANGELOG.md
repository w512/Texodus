# Changelog

## Unreleased

### Fixes

- Export, Format, Sidebar and Appearance in the More menu open again ([#13](https://github.com/w512/texodus/issues/13)).
- The More menu uses the full height of the window, so it scrolls only in a small one.
- The sidebar lists the files of a restored project right after launch.

## 5.2.1

### Fixes

- Texodus starts on Windows. Versions 5.0.0 to 5.2.0 closed with an "Access is denied" error ([#12](https://github.com/w512/texodus/issues/12)).

## 5.2.0

### Preview

- The preview can show the line numbers of the source, including blank lines. Turn on Line Numbers in Preview in Settings → Text & Layout. Each line then takes a row of its own, so the space between blocks follows the source.
- Text has the same width in both panes of the split view, not counting line numbers. With the same font and font size, paragraphs, lists and code line up with the editor.

### Synchronized scrolling

- The other pane follows smoothly instead of jumping. Matching text moves together, and the pane catches up gradually after images, diagrams and distant jumps.
- Positions inside long paragraphs correspond in both directions.

### Fixes

- Code blocks, tables, quotes and headings inside list items appear in the preview.
- Text after a nested list no longer gets a second bullet.

## 5.1.0

### Images

- Paste a screenshot or drop image files on the editor. Texodus saves them in an `assets` folder beside the document and inserts the links. Change the folder name in Settings → Files.
- Images next to text appear in the preview at their own size instead of shrinking to the line height.

### Search

- Find text in all documents of a project, including unsaved edits. Press Command+Option+Shift+F on macOS or Ctrl+Alt+Shift+F on Windows and Linux.
- Find shows the first match while you type. It starts from the cursor, or from the visible part of the preview.
- Find in the preview highlights every match instead of the whole paragraph and keeps the current one clear of the search bar.
- Find Next scrolls to matches far from the visible text. Whole-word search with a regular expression tries every alternative.

### Layout

- Drag the right edge of the sidebar to change its width. Show or hide Workspace and Outline separately and drag the divider between them.
- Changing the font size updates the editor and the preview together by default. Turn off Sync Editor and Preview Font Size in Settings → Text & Layout to set them separately.

### Fixes

- One unreadable open file no longer blocks opening or saving other documents.
- Quitting asks about unsaved documents when macOS requests it from the Dock or at logout, and no longer gets stuck when a window is busy.
- Opening a file while Texodus is running passes it to the open app.
- An unrecognized setting resets only itself and leaves a copy of the original settings file.
- New files get the usual permissions, so other users and programs can read them where the system allows it.
- Files and folders can be renamed by changing only letter case. The file tree keeps its root after a rename or move.
- Prices and shell variables with dollar signs stay text instead of turning into formulas.
- Color swatches appear only for six-digit values such as `#123456`.
- Enter continues lists more predictably, and block formats work on an empty line.
- HTML and PDF export recognizes Mermaid blocks regardless of letter case.

## 5.0.0

The first native Rust and GPUI release of Texodus targets macOS 12 and later on Apple Silicon, Windows x64 and Linux x86-64. The desktop app no longer requires a webview or a JavaScript build toolchain.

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
- Check for signed updates with Sparkle on macOS. Automatic checks are opt-in.

### Moving from 4.x

Save unsaved documents before installing 5.0.0. Settings and sessions from 4.x are separate. Existing Markdown files open directly.

## Earlier releases

See the [release history](https://github.com/w512/texodus/releases) for previous versions.
