/**
 * Auto-save composable with debounce + flush.
 *
 * When autoSave is enabled in settings, editor content changes are debounced
 * (1.5s) and then written to disk silently — no toast, no title flash.
 *
 * `flushPendingSave()` can be called before destructive actions (tab switch,
 * close, open) to immediately persist any pending changes.
 *
 * Write suppression is handled by the separate `writeSuppression` module so
 * that both auto-save and manual saves share the same suppression registry
 * without coupling the file watcher to this composable.
 */

import { watch, onUnmounted, type WatchStopHandle } from 'vue';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { showToast } from '../utils/toast';
import { isSameOrInside, isSamePath, normalizePath } from '../utils/path';
import { applyLineEnding, type LineEnding } from '../utils/lineEndings';
import { waitForDocumentWrites, writeDocumentFile } from '../services/documentWriteService';

type EditorStore = ReturnType<typeof useEditorStore>;

const AUTOSAVE_DEBOUNCE_MS = 1500;

// ── Module-level state (singleton) ─────────────────────────────────────────────

interface PendingSave {
  path: string;
  tabId: string;
  content: string;
  // Captured with the content: by the time the debounce fires the tab may be
  // gone (closed, renamed), and the file must still keep its own ending.
  lineEnding: LineEnding;
  timer: ReturnType<typeof setTimeout>;
}

// One pending debounced save per file path. Keyed by path (not a single global
// slot) so a scheduled save for tab A is never clobbered when the user switches
// to and edits tab B before A's debounce fires.
const pending = new Map<string, PendingSave>();
const inFlight = new Map<Promise<boolean>, PendingSave>();
const pausedPaths = new Map<string, number>();

// The flush currently in flight, if any. Callers join it instead of being told
// "nothing to do" — see flushPendingSave.
let currentFlush: Promise<boolean> | null = null;

/** True when at least one file has a pending debounced auto-save. */
export function hasPendingSave(): boolean {
  return pending.size > 0 || inFlight.size > 0;
}

/** A manual save supersedes any older debounced snapshot for this path. */
export function cancelPendingSave(path: string): void {
  const key = normalizePath(path);
  const entry = pending.get(key);
  if (entry) clearTimeout(entry.timer);
  pending.delete(key);
}

function startSave(entry: PendingSave): Promise<boolean> {
  const saving = doSave(entry);
  inFlight.set(saving, entry);
  void saving.then(() => inFlight.delete(saving));
  return saving;
}

function isPaused(path: string): boolean {
  return [...pausedPaths.keys()].some((root) => isSameOrInside(path, root));
}

/** Re-evaluate a document after Save As changes its path, including inactive
 *  or previously untitled tabs whose content watcher cannot see that change. */
export function scheduleTabAutoSave(id: string): void {
  if (!useSettingsStore().autoSave) return;
  const tab = useEditorStore().tabs.find((candidate) => candidate.id === id);
  if (tab?.filePath && tab.isDirty) scheduleSave(tab.filePath, tab.id, tab.content, tab.lineEnding);
}

/** Stop old-path writes before a file/folder mutation. Resume dirty documents
 *  afterwards, using their current paths; cancellation resumes the originals. */
export async function withAutoSavePaused<T>(path: string, operation: () => Promise<T>): Promise<T> {
  const key = normalizePath(path);
  const store = useEditorStore();
  const affectedIds = new Set(store.tabs
    .filter((tab) => tab.filePath && isSameOrInside(tab.filePath, path))
    .map((tab) => tab.id));
  pausedPaths.set(key, (pausedPaths.get(key) ?? 0) + 1);
  for (const entry of pending.values()) {
    if (isSameOrInside(entry.path, path)) cancelPendingSave(entry.path);
  }
  try {
    await Promise.all([...inFlight.entries()]
      .filter(([, entry]) => isSameOrInside(entry.path, path))
      .map(([saving]) => saving));
    await waitForDocumentWrites(path);
    return await operation();
  } finally {
    const count = pausedPaths.get(key)! - 1;
    if (count) pausedPaths.set(key, count);
    else pausedPaths.delete(key);
    if (useSettingsStore().autoSave) {
      for (const tab of store.tabs) {
        if (tab.filePath && tab.isDirty && (affectedIds.has(tab.id) || isSameOrInside(tab.filePath, path))) {
          scheduleSave(tab.filePath, tab.id, tab.content, tab.lineEnding);
        }
      }
    }
  }
}

/** Drains `pending` until it stays empty, writing every entry. Loops because a
 *  fresh edit can schedule a save while we're awaiting the previous write. */
async function drainPending(): Promise<boolean> {
  let saved = false;
  while (pending.size > 0 || inFlight.size > 0) {
    const entries = [...pending.values()];
    pending.clear();
    for (const entry of entries) {
      clearTimeout(entry.timer);
      startSave(entry);
    }
    const results = await Promise.all([...inFlight.keys()]);
    if (results.some(Boolean)) saved = true;
  }
  return saved;
}

/**
 * Immediately save every pending debounced file. Returns true if at least one
 * save was performed.
 *
 * Callers `await` this *before* destructive actions (closing a window, closing
 * or switching a tab, opening another document) and rely on the bytes being on
 * disk once it resolves. So a concurrent call must join the running flush
 * rather than return early: reporting `false` while a write was still in the
 * air let the close path read a stale `isDirty` and skip the prompt.
 */
export function flushPendingSave(): Promise<boolean> {
  if (!currentFlush) {
    currentFlush = drainPending().finally(() => { currentFlush = null; });
  }
  return currentFlush;
}

async function doSave({ path, tabId, content, lineEnding }: PendingSave): Promise<boolean> {
  const data = applyLineEnding(content, lineEnding);
  try {
    await writeDocumentFile(path, data);
    const store = useEditorStore();
    // Normalised compare: `path` was captured when the save was scheduled, and
    // a folder rename in between rewrites the tab's path to forward slashes —
    // a `===` miss here would leave the tab dirty after a successful write.
    const tab = store.tabs.find((t) => t.id === tabId && t.filePath && isSamePath(t.filePath, path));
    if (tab?.content === content && tab.lineEnding === lineEnding) store.setTabDirty(tab.id, false);
    return true;
  } catch (e) {
    console.warn('Auto-save failed:', path, e);
    showToast('Auto-save failed');
    return false;
  }
}

function scheduleSave(path: string, tabId: string, content: string, lineEnding: LineEnding): void {
  if (isPaused(path)) return;
  const key = normalizePath(path);
  const existing = pending.get(key);
  if (existing) clearTimeout(existing.timer);
  const timer = setTimeout(() => {
    pending.delete(key);
    startSave(entry);
  }, AUTOSAVE_DEBOUNCE_MS);
  const entry = { path, tabId, content, lineEnding, timer };
  pending.set(key, entry);
}

/**
 * Installs auto-save behaviour. Call once in App.vue setup.
 *
 * Watches:
 * - Content changes → schedules a debounced save (if autoSave enabled + file has path)
 * - AutoSave setting toggle → flushes pending on disable
 */
export function useAutoSave(store: EditorStore): void {
  let stopContentWatch: WatchStopHandle | null = null;

  function startContentWatcher() {
    if (stopContentWatch) return;
    stopContentWatch = watch(
      () => store.content,
      (newContent) => {
        const settings = useSettingsStore();
        if (!settings.autoSave) return;
        const tab = store.activeTab;
        if (!tab.filePath) return; // Untitled — can't auto-save without a path.
        // Only a real edit dirties the tab. A bare tab switch also changes
        // `store.content` (the getter follows the active tab) but leaves the
        // newly-active tab clean — don't rewrite an unmodified file to disk.
        if (!tab.isDirty) return;
        scheduleSave(tab.filePath, tab.id, newContent, tab.lineEnding);
      },
    );
  }

  function stopContentWatcher() {
    if (stopContentWatch) {
      stopContentWatch();
      stopContentWatch = null;
    }
  }

  // React to autoSave being toggled on/off.
  watch(
    () => useSettingsStore().autoSave,
    (enabled) => {
      if (enabled) {
        startContentWatcher();
      } else {
        stopContentWatcher();
        void flushPendingSave();
      }
    },
    { immediate: true },
  );

  onUnmounted(() => {
    void flushPendingSave();
    stopContentWatcher();
    // Defensive: drop any timers a scheduled-but-not-yet-drained save left
    // behind, so a torn-down window can't fire a write later.
    for (const [, p] of pending) clearTimeout(p.timer);
    pending.clear();
  });
}
