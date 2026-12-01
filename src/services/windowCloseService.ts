import { getCurrentWindow } from '@tauri-apps/api/window';
import { invoke } from '@tauri-apps/api/core';
import type { useEditorStore } from '../stores/editor';
import { flushPendingSave } from '../composables/useAutoSave';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { saveFile, showError } from './fileService';

type EditorStore = ReturnType<typeof useEditorStore>;

/** Window close and application Quit share the same cancellable save flow. */
export async function installWindowCloseHandler(store: EditorStore): Promise<() => void> {
  const win = getCurrentWindow();
  let handling = false;
  const unlisten = await win.onCloseRequested(async (event) => {
    event.preventDefault();
    if (handling) return;
    handling = true;
    let closed = false;
    try {
      await flushPendingSave();
      // Revisit a discarded tab if it changes while another prompt is open.
      const discarded = new Map<object, string>();
      const snapshot = (tab: EditorStore['activeTab']) => JSON.stringify([tab.filePath, tab.content, tab.lineEnding]);
      while (true) {
        const tab = store.tabs.find((tab) => tab.isDirty && discarded.get(tab) !== snapshot(tab));
        if (!tab) break;
        store.setActiveTab(tab.id);
        const version = snapshot(tab);
        const choice = await promptUnsavedChanges();
        if (choice === 'cancel') return;
        if (!store.tabs.includes(tab)) continue;
        if (choice === 'save') {
          if (!await saveFile(store, tab.id)) return;
        } else {
          discarded.set(tab, version);
        }
      }
      await win.destroy();
      closed = true;
    } catch (error) {
      await showError('Failed to close window', error);
    } finally {
      handling = false;
      if (!closed) await invoke('cancel_quit');
    }
  });
  try {
    // A Quit arriving while another window starts must wait for its listener.
    await invoke('window_close_ready');
  } catch (error) {
    unlisten();
    throw error;
  }
  return unlisten;
}
