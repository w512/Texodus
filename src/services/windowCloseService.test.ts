import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { getCurrentWindow, type CloseRequestedEvent } from '@tauri-apps/api/window';
import { invoke } from '@tauri-apps/api/core';
import { flushPromises } from '@vue/test-utils';
import { useEditorStore } from '../stores/editor';
import { flushPendingSave } from '../composables/useAutoSave';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { saveFile } from './fileService';
import { installWindowCloseHandler } from './windowCloseService';

vi.mock('../composables/useAutoSave', () => ({ flushPendingSave: vi.fn(async () => false) }));
vi.mock('../composables/useUnsavedPrompt', () => ({ promptUnsavedChanges: vi.fn(async () => 'cancel') }));
vi.mock('./fileService', () => ({ saveFile: vi.fn(async () => false), showError: vi.fn() }));

beforeEach(() => setActivePinia(createPinia()));

async function setupClose() {
  const win = getCurrentWindow();
  let handler!: (event: CloseRequestedEvent) => void | Promise<void>;
  const unlisten = vi.fn();
  const listen = vi.spyOn(win, 'onCloseRequested').mockImplementation(async (callback) => {
    handler = callback;
    return unlisten;
  });
  const destroy = vi.spyOn(win, 'destroy').mockResolvedValue();
  const store = useEditorStore();
  const cleanup = await installWindowCloseHandler(store);
  expect(invoke).toHaveBeenCalledWith('window_close_ready');
  expect(listen.mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(invoke).mock.invocationCallOrder[0]);
  const event = { preventDefault: vi.fn() };
  const close = () => Promise.resolve(handler(event as unknown as CloseRequestedEvent));
  return { store, close, event, destroy, cleanup, unlisten };
}

describe('window close / application Quit confirmation', () => {
  it('prevents close until an in-flight save has settled, even if auto-save was disabled', async () => {
    let finish!: (saved: boolean) => void;
    vi.mocked(flushPendingSave).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const { close, event, destroy, cleanup, unlisten } = await setupClose();
    const closing = close();
    expect(event.preventDefault).toHaveBeenCalledOnce();
    expect(destroy).not.toHaveBeenCalled();
    finish(true);
    await closing;
    expect(destroy).toHaveBeenCalledOnce();
    expect(invoke).not.toHaveBeenCalledWith('cancel_quit');
    cleanup();
    expect(unlisten).toHaveBeenCalledOnce();
  });

  it('cancels the entire Quit when a dirty document is kept open', async () => {
    const { store, close, destroy } = await setupClose();
    store.updateContent('draft');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('cancel');
    await close();
    expect(destroy).not.toHaveBeenCalled();
    expect(store.content).toBe('draft');
    expect(invoke).toHaveBeenCalledWith('cancel_quit');
  });

  it('cancels Quit if saving fails or leaves newer edits unsaved', async () => {
    const { store, close, destroy } = await setupClose();
    store.updateContent('draft');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('save');
    vi.mocked(saveFile).mockResolvedValueOnce(false);
    await close();
    expect(destroy).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith('cancel_quit');
  });

  it('checks every dirty tab and binds Save to the tab originally shown', async () => {
    const { store, close, destroy } = await setupClose();
    store.updateContent('first draft');
    const first = store.activeTabId;
    const second = store.addTab({ content: 'second draft', isDirty: true });
    let answer!: (choice: 'save') => void;
    vi.mocked(promptUnsavedChanges)
      .mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }))
      .mockResolvedValueOnce('discard');
    vi.mocked(saveFile).mockImplementationOnce(async (_store, id) => {
      store.setTabDirty(id!, false);
      return true;
    });
    const closing = close();
    await flushPromises();
    store.setActiveTab(second);
    answer('save');
    await closing;
    expect(saveFile).toHaveBeenCalledWith(store, first);
    expect(promptUnsavedChanges).toHaveBeenCalledTimes(2);
    expect(destroy).toHaveBeenCalledOnce();
  });

  it('merges repeated close requests while a prompt is already open', async () => {
    const { store, close, destroy } = await setupClose();
    store.updateContent('draft');
    let answer!: (choice: 'cancel') => void;
    vi.mocked(promptUnsavedChanges).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const first = close();
    await flushPromises();
    await close();
    expect(promptUnsavedChanges).toHaveBeenCalledOnce();
    answer('cancel');
    await first;
    expect(destroy).not.toHaveBeenCalled();
  });

  it('asks again if a discarded tab changes while another tab is being confirmed', async () => {
    const { store, close, destroy } = await setupClose();
    store.updateContent('first draft');
    const first = store.activeTab;
    store.addTab({ content: 'second draft', isDirty: true });
    let answer!: (choice: 'discard') => void;
    vi.mocked(promptUnsavedChanges)
      .mockResolvedValueOnce('discard')
      .mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }))
      .mockResolvedValueOnce('cancel');
    const closing = close();
    await flushPromises();
    first.content = 'new edits to first draft';
    answer('discard');
    await closing;
    expect(promptUnsavedChanges).toHaveBeenCalledTimes(3);
    expect(destroy).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith('cancel_quit');
  });
});
