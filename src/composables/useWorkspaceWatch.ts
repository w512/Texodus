import { onUnmounted, watch as vueWatch } from 'vue';
import { watch as watchFs, type WatchEvent } from '@tauri-apps/plugin-fs';
import { useWorkspaceStore } from '../stores/workspace';
import { refreshWorkspaceTree } from '../services/workspaceService';
import { useSettingsStore } from '../stores/settings';
import { refreshDocumentTitles } from '../services/documentTitleService';
import { createWatcherSet } from '../utils/watcherSet';

/**
 * Watches the open workspace root recursively and auto-refreshes the sidebar
 * tree when files/folders are created, deleted or renamed by external tools.
 * Runs independently of sidebar visibility (mounted from App.vue) so the tree
 * is up to date the moment the sidebar is shown.
 *
 * Content writes are intentionally ignored: they don't change the tree shape,
 * and reacting to them would refresh on every (auto)save. In-app file ops
 * refresh the tree themselves, so those double-fires are harmless (debounced).
 */
export function useWorkspaceWatch(): void {
  const workspaceStore = useWorkspaceStore();
  const settingsStore = useSettingsStore();
  let debounceTimer: number | null = null;

  function scheduleRefresh() {
    if (debounceTimer !== null) window.clearTimeout(debounceTimer);
    debounceTimer = window.setTimeout(() => {
      debounceTimer = null;
      // `background`: this refresh is not user-initiated, so it must not put
      // the sidebar into its loading state (that hides the whole tree).
      void refreshWorkspaceTree(undefined, { background: true });
    }, 400);
  }

  function cancelScheduledRefresh() {
    if (debounceTimer === null) return;
    window.clearTimeout(debounceTimer);
    debounceTimer = null;
  }

  // The recursive watcher of the open root. The set owns the start-up race:
  // a watcher is ready some time after it was asked for, and the workspace
  // may have been replaced — or the window closed — by then.
  const watchers = createWatcherSet<string>(
    (rootPath) => watchFs(
      rootPath,
      (event) => {
        if (changesTree(event)) scheduleRefresh();
        else if (settingsStore.documentTitleMode === 'title') {
          void refreshDocumentTitles(event.paths);
        }
      },
      { recursive: true, delayMs: 300 },
    ),
    (rootPath, e) => console.warn('Failed to watch workspace root:', rootPath, e),
  );

  const stopRootWatcher = vueWatch(
    () => workspaceStore.rootPath,
    (rootPath) => {
      // A refresh queued for the previous root has nothing left to refresh.
      cancelScheduledRefresh();
      watchers.sync(rootPath ? [rootPath] : []);
    },
    { immediate: true },
  );

  onUnmounted(() => {
    stopRootWatcher();
    cancelScheduledRefresh();
    watchers.dispose();
  });
}

/** True for events that can alter the tree shape (create/remove/rename), false
 *  for pure read-access and content/metadata modifications. Exported for tests. */
export function changesTree(event: WatchEvent): boolean {
  const type = event.type;
  if (typeof type === 'string') return true; // 'any' | 'other' — refresh defensively
  if ('access' in type) return false;
  if ('modify' in type) {
    const kind = type.modify.kind;
    return kind !== 'data' && kind !== 'metadata';
  }
  return true; // create | remove
}
