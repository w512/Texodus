/**
 * Keeps Rust's picture of this window current, and answers when Rust asks the
 * window to show one of its files.
 *
 * Rust routes "Open With" files and answers `focus_window_with_path` from the
 * statuses windows report here, so a file already open in some window is
 * focused instead of being loaded a second time (two buffers of one file
 * silently diverge on edit and overwrite each other on save). The status lists
 * the file of *every* tab, not just the visible one: a file in a background
 * tab is just as open. When Rust finds such a file here it focuses the window
 * and emits `activate-file-tab`, which brings that tab to the front.
 */
import { watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { activateTabWithPath } from '../services/fileService';
import { uniqueOpenPaths } from './useFileWatch';

type EditorStore = ReturnType<typeof useEditorStore>;

/** Must match `ACTIVATE_FILE_TAB_EVENT` in `src-tauri/src/lib.rs`. */
export const ACTIVATE_FILE_TAB_EVENT = 'activate-file-tab';

/**
 * Reports `{ paths, isDirty, documentMode }` to Rust whenever any of them
 * changes. `documentMode` rides along so the backend can route an incoming
 * file into a tab (tabs mode) or a new window. Call once from setup.
 */
export function useWindowStatus(store: EditorStore): void {
  const settings = useSettingsStore();
  watch(
    [
      // Compared by value: tab edits and reordering leave the set of open
      // files alone and must not cost an IPC call. Closing or opening a
      // background tab changes it without touching the active tab, so the
      // active tab's own path is not enough to trigger a report.
      () => JSON.stringify(uniqueOpenPaths(store.tabs)),
      () => store.isDirty,
      () => settings.documentMode,
    ],
    () => {
      void invoke('report_window_status', {
        paths: uniqueOpenPaths(store.tabs),
        isDirty: store.isDirty,
        documentMode: settings.documentMode,
      }).catch((e) => {
        console.warn('Failed to report window status:', e);
      });
    },
    { immediate: true },
  );
}

/** Listens for Rust asking this window to show the tab holding a file. */
export function listenForTabActivation(store: EditorStore): Promise<UnlistenFn> {
  return listen<string>(ACTIVATE_FILE_TAB_EVENT, (event) => {
    void activateTabWithPath(store, event.payload);
  });
}
