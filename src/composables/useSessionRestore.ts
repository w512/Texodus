/**
 * Session restore for tabs — persists open tab file paths to localStorage
 * and restores them on app startup so the user doesn't lose their workspace.
 *
 * Only tabs with a `filePath` are persisted; untitled/unsaved tabs cannot be
 * restored (their content lives only in memory). File content is reloaded
 * from disk on restore.
 */
import { watch } from 'vue';
import { readTextFile } from '@tauri-apps/plugin-fs';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { isSamePath } from '../utils/path';
import { pendingSaveAs } from '../services/fileService';

type EditorStore = ReturnType<typeof useEditorStore>;

const SESSION_KEY = 'texodus.session.tabs.v1';

interface SavedTab {
  filePath: string;
}

interface SavedSession {
  tabs: SavedTab[];
  activeFilePath: string | null;
}

export function parseSavedSession(raw: string): SavedSession | null {
  try {
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== 'object') return null;
    const candidate = value as { tabs?: unknown; activeFilePath?: unknown };
    if (!Array.isArray(candidate.tabs)) return null;

    const tabs = candidate.tabs
      .filter((tab): tab is SavedTab => Boolean(
        tab
        && typeof tab === 'object'
        && typeof (tab as { filePath?: unknown }).filePath === 'string'
        && (tab as { filePath: string }).filePath,
      ))
      .map((tab) => ({ filePath: tab.filePath }));
    const activeFilePath = typeof candidate.activeFilePath === 'string'
      ? candidate.activeFilePath
      : null;
    return { tabs, activeFilePath };
  } catch {
    return null;
  }
}

function canUseTabSession(): boolean {
  try {
    return getCurrentWindow().label === 'main' && useSettingsStore().documentMode === 'tabs';
  } catch {
    return false;
  }
}

export function saveSession(store: EditorStore): void {
  if (!canUseTabSession()) return;
  const tabs: SavedTab[] = store.tabs
    .filter((t) => t.filePath)
    .map((t) => ({ filePath: t.filePath! }));

  const active = store.activeTab;
  const activeFilePath = active.filePath ?? null;

  const session: SavedSession = { tabs, activeFilePath };
  try {
    localStorage.setItem(SESSION_KEY, JSON.stringify(session));
  } catch {
    // localStorage quota or disabled — non-critical.
  }
}

export async function restoreSession(store: EditorStore): Promise<void> {
  if (!canUseTabSession()) return;

  const raw = localStorage.getItem(SESSION_KEY);
  if (!raw) return;
  const session = parseSavedSession(raw);
  if (!session || session.tabs.length === 0) return;

  // Load each saved file into a tab. The first file that actually loads
  // replaces the initial blank tab — keyed on success, not on index, so a
  // missing first file doesn't leave a stray empty tab behind.
  let firstLoaded = false;
  const blankTabId = store.activeTabId;
  const isBlank = () => store.activeTabId === blankTabId && store.tabCount === 1
    && !store.filePath && !store.isDirty && store.content === '';
  let preserveSelection = !isBlank();
  const snapshot = () => ({ active: store.activeTabId, tabs: store.tabs.map((tab) => ({ ...tab })) });
  const changedSince = (before: ReturnType<typeof snapshot>) => before.active !== store.activeTabId
    || before.tabs.length !== store.tabs.length
    || before.tabs.some((tab, index) => {
      const current = store.tabs[index];
      return !current || current.id !== tab.id || current.content !== tab.content
        || current.filePath !== tab.filePath || current.isDirty !== tab.isDirty
        || current.lineEnding !== tab.lineEnding;
    });
  for (const saved of session.tabs) {
    const alreadyOpen = () => store.tabs.some((tab) => tab.filePath && isSamePath(tab.filePath, saved.filePath));
    if (alreadyOpen()) continue;
    const before = snapshot();
    try {
      const saving = pendingSaveAs(saved.filePath);
      if (saving) await saving;
      preserveSelection ||= changedSince(before);
      if (alreadyOpen()) continue;
      // fs/asset scope for restored files carries over from the session that
      // opened them (tauri-plugin-persisted-scope) — no re-grant needed.
      let content = await readTextFile(saved.filePath);
      const savedDuringRead = pendingSaveAs(saved.filePath);
      if (savedDuringRead) {
        await savedDuringRead;
        preserveSelection ||= changedSince(before);
        if (alreadyOpen()) continue;
        content = await readTextFile(saved.filePath);
      }
      preserveSelection ||= changedSince(before);
      if (alreadyOpen()) continue;
      if (!firstLoaded && !preserveSelection && isBlank()) {
        store.loadTabFile(blankTabId, content, saved.filePath);
      } else {
        const selected = store.activeTabId;
        const id = store.addTab({ content, filePath: saved.filePath, isDirty: false });
        if (preserveSelection) {
          store.moveTab(id, ''); // Append in session order without moving the user's selection.
          store.setActiveTab(selected);
        }
      }
      firstLoaded = true;
    } catch {
      preserveSelection ||= changedSince(before);
      // File may have been moved/deleted since last session — skip it.
    }
  }

  // Activate the previously active tab, if it was restored.
  if (session.activeFilePath && !preserveSelection) {
    const target = store.tabs.find((t) => t.filePath && isSamePath(t.filePath, session.activeFilePath!));
    if (target) store.setActiveTab(target.id);
  }
}

/**
 * Register the watcher during setup. The returned startup callback restores
 * the saved tabs before enabling persistence of edits and tab changes.
 */
export function useSessionRestore(store: EditorStore) {
  let restored = false;
  watch(
    () => [
      store.tabs.map((t) => ({ filePath: t.filePath, isDirty: t.isDirty })),
      store.activeTabId,
    ],
    () => { if (restored) saveSession(store); },
    { deep: true },
  );
  return async () => {
    try {
      await restoreSession(store);
    } finally {
      restored = true;
    }
    saveSession(store);
  };
}
