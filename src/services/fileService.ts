import { readTextFile } from '@tauri-apps/plugin-fs';
import { confirm, message } from '@tauri-apps/plugin-dialog';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { invoke } from '@tauri-apps/api/core';
import { useEditorStore, type Tab } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { refreshWorkspaceTreeIfPathInside } from './workspaceService';
import { basename, isSamePath, normalizePath } from '../utils/path';
import { showToast } from '../utils/toast';
import { cancelPendingSave, flushPendingSave, scheduleTabAutoSave, withAutoSavePaused } from '../composables/useAutoSave';
import { isMissingFileError } from './recentFilesService';
import { applyLineEnding } from '../utils/lineEndings';
import { writeDocumentFile } from './documentWriteService';

export { showToast };

// Open/Save dialogs go through the Rust `pick_document` / `pick_save_path`
// commands, not the JS dialog plugin: the Rust side grants fs/asset scope for
// the picked file's *directory* (relative images, sibling links, dir watch),
// which the JS plugin's automatic file-level grant doesn't cover.

type EditorStore = ReturnType<typeof useEditorStore>;
const openRequests = new WeakMap<EditorStore, symbol>();
const saveAsTargets = new Map<string, Promise<void>>();

/** Restoration and opens must not claim a path before Save As binds it. */
export function pendingSaveAs(path: string): Promise<void> | undefined {
  return saveAsTargets.get(normalizePath(path));
}

async function hasSaveAsConflict(store: EditorStore, id: string, path: string): Promise<boolean> {
  if (!store.tabs.some((tab) => tab.id !== id && tab.filePath && isSamePath(tab.filePath, path))) return false;
  await message('This file is already open in another tab. Close that tab before using Save As.', {
    title: 'File already open', kind: 'warning',
  });
  return true;
}

/**
 * Resolves the 3-way unsaved-changes prompt.
 * Returns true when the caller may proceed, false when the user cancelled.
 */
async function confirmCanProceed(store: EditorStore, id = store.activeTabId): Promise<boolean> {
  const tab = store.tabs.find((candidate) => candidate.id === id);
  if (!tab) return false;
  if (!tab.isDirty) return true;

  const choice = await promptUnsavedChanges();
  if (!store.tabs.includes(tab) || choice === 'cancel') return false;
  if (choice === 'save') return await saveFile(store, id);
  discardPendingEdits(tab);
  return true;
}

/**
 * "Don't Save": the tab's edits are being thrown away on purpose. A debounced
 * auto-save still queued for its file would write them to disk anyway — the
 * queued entry carries its own copy of the text and `doSave` runs even once
 * the tab is gone — so it has to be dropped along with the edits.
 */
function discardPendingEdits(tab: Tab): void {
  if (tab.filePath) cancelPendingSave(tab.filePath);
}

/**
 * The unsaved-changes flow for closing several tabs at once — a tab's own ×,
 * Close Other Tabs, Close Tabs to the Right. Resolves `true` when every listed
 * tab may be closed; nothing is closed here, the caller does that after a
 * `true`. Dirty tabs are asked about one by one, in the order given, and a
 * single Cancel (or a failed save) stops the whole batch.
 *
 * Auto-save is flushed first, like every other way of leaving a document:
 * edits from the last debounce window are simply saved (there is nothing to
 * ask about), and no queued write survives to resurrect what the user is about
 * to discard.
 */
export async function confirmCloseTabs(store: EditorStore, ids: readonly string[]): Promise<boolean> {
  if (useSettingsStore().autoSave) await flushPendingSave();

  for (const id of ids) {
    const tab = store.tabs.find((candidate) => candidate.id === id);
    if (!tab?.isDirty) continue;

    // Show the document the question is about. Activating a dirty tab queues
    // its auto-save again, so keep auto-save off the file while the prompt is
    // open — otherwise it can write behind the dialog.
    store.setActiveTab(id);
    const choice = await (tab.filePath
      ? withAutoSavePaused(tab.filePath, () => promptUnsavedChanges())
      : promptUnsavedChanges());
    if (choice === 'cancel') return false;
    if (!store.tabs.includes(tab)) continue;

    if (choice === 'save') {
      if (!(await saveFile(store, id))) return false;
    } else {
      // Ending the pause above re-queues the save of a tab that is still dirty.
      discardPendingEdits(tab);
    }
  }
  return true;
}

/** True when the fs plugin rejected the path as outside the granted scope
 *  (see the FS scope model in CLAUDE.md) rather than a real I/O failure.
 *  Release builds say "forbidden path: …"; debug builds append a
 *  "…not allowed on the scope…" hint — match both. */
function isScopeDenied(err: unknown): boolean {
  const text = String(err instanceof Error ? err.message : err);
  return text.includes('forbidden path') || text.includes('not allowed');
}

/**
 * Recovery for scope-denied opens (recent files or preview links that predate
 * the current grants): scope is only issued through real dialog interactions,
 * so offer the native dialog pre-navigated to the file — one pick re-grants
 * access and the file opens normally.
 */
async function recoverScopeDeniedOpen(store: EditorStore, path: string): Promise<void> {
  const ok = await confirm(
    `Texodus doesn't have access to:\n${path}\n\nAccess is granted through the system file dialog. Choose the file there to open it.`,
    { title: 'No access to file', kind: 'warning', okLabel: 'Choose File…', cancelLabel: 'Cancel' },
  );
  if (!ok) return;
  const picked = await invoke<string | null>('pick_document', { startIn: path });
  if (!picked) return;
  await requestOpenFromPath(store, picked);
}

async function showOpenError(store: EditorStore, path: string, err: unknown): Promise<void> {
  if (isScopeDenied(err)) {
    await recoverScopeDeniedOpen(store, path);
    return;
  }
  if (isMissingFileError(err)) {
    useSettingsStore().removeRecentFiles(new Set([path]));
  }
  await showError('Failed to open file', err);
}

/**
 * Asks Rust to focus the window that already has `path` open (per the
 * statuses collected via `report_window_status`). True when one was found —
 * the caller should then skip opening a second buffer of the same file,
 * which would silently diverge from the first one on edit.
 */
async function focusWindowWithPath(path: string): Promise<boolean> {
  try {
    return (await invoke<boolean>('focus_window_with_path', { path })) === true;
  } catch {
    return false;
  }
}

/**
 * Switches to the tab that already holds `path`, if this window has one.
 * Used both for dedup when opening a file and when Rust asks this window to
 * show a file it was found to have open in a background tab.
 */
export async function activateTabWithPath(store: EditorStore, path: string): Promise<boolean> {
  const tab = store.tabs.find((candidate) => candidate.filePath && isSamePath(candidate.filePath, path));
  if (!tab) return false;
  store.setActiveTab(tab.id);
  await updateWindowTitle(store);
  return true;
}

export async function loadFileFromPath(store: EditorStore, path: string): Promise<void> {
  const request = Symbol();
  openRequests.set(store, request);
  const tabId = store.activeTabId;
  try {
    if (!(await confirmCanProceed(store))) return;
    if (store.activeTabId !== tabId || openRequests.get(store) !== request) return;
    const snapshot = { ...store.activeTab };
    const saving = saveAsTargets.get(normalizePath(path));
    if (saving) await saving;
    let content = await readTextFile(path);
    const savedDuringRead = pendingSaveAs(path);
    if (savedDuringRead) {
      await savedDuringRead;
      content = await readTextFile(path);
    }
    if (openRequests.get(store) !== request) return;
    const current = store.activeTab;
    if (current.id !== snapshot.id || current.filePath !== snapshot.filePath
      || current.content !== snapshot.content || current.lineEnding !== snapshot.lineEnding) {
      showToast('Document changed while opening; open the file again');
      return;
    }
    const alreadyOpen = store.tabs.find((tab) => tab.id !== snapshot.id && tab.filePath && isSamePath(tab.filePath, path));
    if (alreadyOpen) {
      store.setActiveTab(alreadyOpen.id);
      await updateWindowTitle(store);
      return;
    }
    store.loadFile(content, path);
    useSettingsStore().addRecentFile(path);
    await updateWindowTitle(store);
  } catch (e) {
    await showOpenError(store, path, e);
  }
}

export async function saveFile(store: EditorStore, id = store.activeTabId): Promise<boolean> {
  try {
    const source = store.tabs.find((tab) => tab.id === id);
    if (!source) return false;
    const { filePath, content, lineEnding } = source;
    if (!filePath) return await saveFileAs(store, id);

    // Written with the document's own ending; suppression records the exact
    // bytes so the watcher recognises this write as its own echo.
    const data = applyLineEnding(content, lineEnding);
    cancelPendingSave(filePath);
    await writeDocumentFile(filePath, data);
    const tab = store.tabs.find((t) => t.id === id);
    const savedCurrentVersion = tab?.filePath === filePath
      && tab.content === content && tab.lineEnding === lineEnding;
    if (savedCurrentVersion) store.setTabDirty(id, false);
    await updateWindowTitle(store);
    showToast('File saved');
    // Close/open callers must not discard edits made while the write ran.
    return savedCurrentVersion;
  } catch (e) {
    await showError('Failed to save file', e);
    return false;
  }
}

export async function saveFileAs(store: EditorStore, id = store.activeTabId): Promise<boolean> {
  try {
    const source = store.tabs.find((tab) => tab.id === id);
    if (!source) return false;
    const { filePath, content, lineEnding } = source;
    const path = await invoke<string | null>('pick_save_path', {
      defaultPath: filePath || 'untitled.md',
    });
    if (!path) return false;
    if (!store.tabs.some((t) => t.id === id && t.filePath === filePath)) return false;
    const key = normalizePath(path);
    if (await hasSaveAsConflict(store, id, path) || saveAsTargets.has(key)) return false;
    // Reserve synchronously before further IPC. Opens of this path wait until
    // the tab is rebound, so they cannot create a second buffer mid-write.
    let release!: () => void;
    const reserved = new Promise<void>((resolve) => { release = resolve; });
    saveAsTargets.set(key, reserved);

    try {
      if ((!filePath || !isSamePath(filePath, path)) && await focusWindowWithPath(path)) return false;
      if (await hasSaveAsConflict(store, id, path)) return false;
      const persist = async () => {
        if (!store.tabs.some((tab) => tab.id === id && tab.filePath === filePath)) return false;
        const data = applyLineEnding(content, lineEnding);
        cancelPendingSave(path);
        await writeDocumentFile(path, data);
        const tab = store.tabs.find((t) => t.id === id && t.filePath === filePath);
        if (tab) tab.filePath = path;
        const savedCurrentVersion = !!tab && tab.content === content && tab.lineEnding === lineEnding;
        if (savedCurrentVersion) store.setTabDirty(id, false);
        scheduleTabAutoSave(id);
        useSettingsStore().addRecentFile(path);
        await updateWindowTitle(store);
        await refreshWorkspaceTreeIfPathInside(path);
        showToast('File saved');
        return savedCurrentVersion;
      };
      // Keystrokes during the write belong to the copy. Do not let a timer
      // capture the old path while the new file is still being written.
      return filePath ? await withAutoSavePaused(filePath, persist) : await persist();
    } finally {
      if (saveAsTargets.get(key) === reserved) saveAsTargets.delete(key);
      release();
    }
  } catch (e) {
    await showError('Failed to save file', e);
    return false;
  }
}

export async function newFile(store: EditorStore): Promise<void> {
  const target = store.activeTab;
  if (!(await confirmCanProceed(store, target.id)) || !store.tabs.includes(target)) return;
  store.loadTabFile(target.id, '', null);
  await updateWindowTitle(store);
}

export async function closeFile(store: EditorStore): Promise<void> {
  await newFile(store);
}

// ── Mode-aware document ops ───────────────────────────────────────────────────
// These wrap the low-level ops above with a branch on settings.documentMode.
// Callers (native menu, drag-drop, TabBar) should prefer these so the same
// action (Open, New, Close) does the right thing in either mode.

function isActiveTabEmpty(store: EditorStore): boolean {
  return !store.filePath && !store.isDirty && store.content === '';
}

export async function requestNewDocument(store: EditorStore): Promise<void> {
  const settings = useSettingsStore();
  if (settings.documentMode === 'tabs') {
    store.addTab();
    await updateWindowTitle(store);
  } else {
    try {
      await invoke('open_new_window');
    } catch (e) {
      await showError('Failed to open new window', e);
    }
  }
}

export async function requestOpenDocument(store: EditorStore): Promise<void> {
  const path = await invoke<string | null>('pick_document');
  if (!path) return;
  await requestOpenFromPath(store, path);
}

export async function requestOpenFromPath(store: EditorStore, path: string): Promise<void> {
  const settings = useSettingsStore();
  const saving = saveAsTargets.get(normalizePath(path));
  if (saving) await saving;

  // Flush any pending auto-save before switching documents.
  if (settings.autoSave) await flushPendingSave();

  if (settings.documentMode === 'tabs') {
    // Already open in a tab? Focus it instead of creating a duplicate buffer
    // that would silently diverge from the first one on edit.
    const normalized = normalizePath(path);
    if (await activateTabWithPath(store, path)) return;
    // Open in any tab of another window? Focus that window (and its tab).
    if (await focusWindowWithPath(path)) return;
    try {
      const content = await readTextFile(path);
      // Another open or Save As may have claimed this path during the read.
      const pendingSaveAs = saveAsTargets.get(normalized);
      if (pendingSaveAs) {
        await pendingSaveAs;
        await requestOpenFromPath(store, path);
        return;
      }
      if (await activateTabWithPath(store, path)) return;
      if (isActiveTabEmpty(store)) {
        store.loadFile(content, path);
      } else {
        store.addTab({ content, filePath: path, isDirty: false });
      }
      useSettingsStore().addRecentFile(path);
      await updateWindowTitle(store);
    } catch (e) {
      await showOpenError(store, path, e);
    }
  } else {
    // Some window (possibly this one) already shows the file? Focus it.
    if (await focusWindowWithPath(path)) return;
    if (store.filePath || store.isDirty) {
      try {
        await invoke('open_new_window', { path });
      } catch (e) {
        await showError('Failed to open new window', e);
      }
    } else {
      await loadFileFromPath(store, path);
    }
  }
}

/**
 * Sidebar/tree navigation: opens `path` in the *current* window instead of
 * spawning a window per click the way `requestOpenFromPath` does in windows
 * mode. A dirty document goes through the 3-button unsaved prompt (inside
 * `loadFileFromPath`); a file already open in another window focuses that
 * window instead of loading a duplicate buffer. Tabs mode keeps the regular
 * open-as-tab behaviour.
 */
export async function requestNavigateToPath(store: EditorStore, path: string): Promise<void> {
  const settings = useSettingsStore();
  if (settings.documentMode === 'tabs') {
    await requestOpenFromPath(store, path);
    return;
  }

  // Flush any pending auto-save before switching documents.
  if (settings.autoSave) await flushPendingSave();

  if (store.filePath && normalizePath(store.filePath) === normalizePath(path)) return;
  if (await focusWindowWithPath(path)) return;
  await loadFileFromPath(store, path);
}

/**
 * Explicit "open in a new window" (sidebar Cmd/Ctrl+click or context menu).
 * Ignores documentMode — the user asked for a window — but still focuses an
 * existing window when the file is already open somewhere.
 */
export async function requestOpenInNewWindow(path: string): Promise<void> {
  if (await focusWindowWithPath(path)) return;
  try {
    await invoke('open_new_window', { path });
  } catch (e) {
    await showError('Failed to open new window', e);
  }
}

/**
 * Close action wired to Cmd/Ctrl+W. In tabs mode this closes the active tab
 * (with an unsaved-changes prompt when dirty); in windows mode it resets the
 * current document in place — the OS close button / Cmd+Q still own actually
 * destroying the window.
 */
export async function requestCloseDocument(store: EditorStore): Promise<void> {
  const settings = useSettingsStore();
  const target = store.activeTab;
  const closeTab = settings.documentMode === 'tabs';
  if (settings.autoSave) await flushPendingSave();
  if (!store.tabs.includes(target) || !(await confirmCanProceed(store, target.id))) return;
  if (!store.tabs.includes(target)) return;

  if (closeTab) store.closeTab(target.id);
  else store.loadTabFile(target.id, '', null);
  await updateWindowTitle(store);
}

export async function updateWindowTitle(store: EditorStore): Promise<void> {
  try {
    const win = getCurrentWindow();
    const fileName = store.filePath ? basename(store.filePath) : 'Untitled';
    const dirtyMark = store.isDirty ? '* ' : '';
    await win.setTitle(`${dirtyMark}${fileName}`);
  } catch {
    // Non-critical
  }
}

export async function showError(title: string, err: unknown): Promise<void> {
  const detail = err instanceof Error ? err.message : String(err);
  await message(`${title}: ${detail}`, { title: 'Error', kind: 'error' });
}
