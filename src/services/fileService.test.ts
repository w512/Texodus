import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { effectScope, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { setMockFile, setMockInvoke } from '../mock-tauri';

// Mock workspaceService (non-Tauri dep)
vi.mock('./workspaceService', () => ({
  refreshWorkspaceTreeIfPathInside: vi.fn().mockResolvedValue(undefined),
}));
vi.mock('../composables/useUnsavedPrompt', () => ({
  promptUnsavedChanges: vi.fn().mockResolvedValue('discard'),
}));

import { readTextFile, writeTextFile } from '@tauri-apps/plugin-fs';
import { confirm, message } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import {
  saveFile,
  saveFileAs,
  loadFileFromPath,
  newFile,
  activateTabWithPath,
  closeFile,
  confirmCloseTabs,
  requestCloseDocument,
  requestNewDocument,
  requestOpenDocument,
  requestOpenFromPath,
  requestNavigateToPath,
  requestOpenInNewWindow,
} from './fileService';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { hasPendingSave, useAutoSave } from '../composables/useAutoSave';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';

const mockedReadTextFile = vi.mocked(readTextFile);
const mockedWriteTextFile = vi.mocked(writeTextFile);

beforeEach(() => {
  setActivePinia(createPinia());
});

describe('opening a file while editing', () => {
  it('keeps edits made after the unsaved-changes check while the read is pending', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    let finish!: (data: string) => void;
    const started = new Promise<void>((resolveStarted) => {
      mockedReadTextFile.mockImplementationOnce(() => new Promise<string>((resolve) => {
        finish = resolve;
        resolveStarted();
      }));
    });
    const opening = loadFileFromPath(store, '/tmp/b.md');
    await started;
    store.updateContent('new edit while loading');
    finish('B');
    await opening;

    expect(store.filePath).toBe('/tmp/a.md');
    expect(store.content).toBe('new edit while loading');
    expect(store.isDirty).toBe(true);
  });

  it('does not replace another tab selected while the read is pending', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    let finish!: (data: string) => void;
    const started = new Promise<void>((resolveStarted) => {
      mockedReadTextFile.mockImplementationOnce(() => new Promise<string>((resolve) => {
        finish = resolve;
        resolveStarted();
      }));
    });
    const opening = loadFileFromPath(store, '/tmp/b.md');
    await started;
    store.addTab({ content: 'C', filePath: '/tmp/c.md' });
    finish('B');
    await opening;

    expect(store.filePath).toBe('/tmp/c.md');
    expect(store.content).toBe('C');
  });

  it('lets the latest open request win even if the older read finishes first', async () => {
    const store = useEditorStore();
    const finishes: Array<(data: string) => void> = [];
    const read = () => new Promise<string>((resolve) => { finishes.push(resolve); });
    mockedReadTextFile.mockImplementationOnce(read).mockImplementationOnce(read);
    const first = loadFileFromPath(store, '/tmp/first.md');
    await Promise.resolve();
    const second = loadFileFromPath(store, '/tmp/second.md');
    await Promise.resolve();
    finishes[0]('first');
    await first;
    finishes[1]('second');
    await second;

    expect(store.filePath).toBe('/tmp/second.md');
    expect(store.content).toBe('second');
  });
});

// Open/Save dialogs are Rust commands (`pick_document` / `pick_save_path`)
// so the pick can grant fs/asset scope; tests stub them via setMockInvoke.
// The default mock invoke resolves `undefined` for unset commands = cancel.

describe('saveFile', () => {
  it('marks only the captured tab clean when the active tab changes during a write', async () => {
    const store = useEditorStore();
    store.loadFile('original A', '/tmp/a.md');
    store.updateContent('edited A');
    const idA = store.activeTabId;
    let finish!: () => void;
    mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const saving = saveFile(store);
    const idB = store.addTab({ content: 'unsaved B', filePath: '/tmp/b.md', isDirty: true });
    finish();

    expect(await saving).toBe(true);
    expect(store.tabs.find((t) => t.id === idA)!.isDirty).toBe(false);
    expect(store.tabs.find((t) => t.id === idB)!.isDirty).toBe(true);
  });

  it('keeps edits made during the write dirty and prevents destructive callers from proceeding', async () => {
    const store = useEditorStore();
    store.loadFile('original', '/tmp/a.md');
    store.updateContent('first edit');
    let finish!: () => void;
    mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const saving = saveFile(store);
    store.updateContent('newer edit');
    finish();

    expect(await saving).toBe(false);
    expect(store.content).toBe('newer edit');
    expect(store.isDirty).toBe(true);
  });

  it('writes content to the existing file path and clears dirty', async () => {
    const store = useEditorStore();
    store.loadFile('content', '/tmp/note.md');
    store.updateContent('modified');

    const result = await saveFile(store);
    expect(result).toBe(true);
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/note.md', 'modified');
    expect(store.isDirty).toBe(false);
  });

  it('writes back with the file own line endings', async () => {
    const store = useEditorStore();
    // A CRLF file, as opened on Windows: the buffer is LF, the file is not.
    store.loadFile('a\r\nb\r\n', '/tmp/crlf.md');
    store.updateContent('a\nb\nc\n');

    await saveFile(store);
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/crlf.md', 'a\r\nb\r\nc\r\n');
  });

  it('falls back to saveFileAs when no file path is set', async () => {
    const store = useEditorStore();
    store.updateContent('new content');

    setMockInvoke('pick_save_path', () => '/tmp/saved.md');
    const result = await saveFile(store);
    expect(result).toBe(true);
    expect(invoke).toHaveBeenCalledWith('pick_save_path', expect.anything());
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/saved.md', 'new content');
    expect(store.filePath).toBe('/tmp/saved.md');
  });

  it('returns false when saveAs dialog is cancelled', async () => {
    const store = useEditorStore();
    store.updateContent('content');

    setMockInvoke('pick_save_path', () => null);
    const result = await saveFile(store);
    expect(result).toBe(false);
    expect(mockedWriteTextFile).not.toHaveBeenCalled();
  });
});

describe('saveFileAs', () => {
  it('refuses to overwrite a file already bound to another tab', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    const idA = store.activeTabId;
    store.addTab({ filePath: '/tmp/b.md', content: 'unsaved B', isDirty: true });
    store.setActiveTab(idA);
    vi.mocked(invoke).mockResolvedValueOnce('/tmp/b.md');

    expect(await saveFileAs(store)).toBe(false);
    expect(writeTextFile).not.toHaveBeenCalled();
    expect(store.tabs.map((tab) => tab.filePath)).toEqual(['/tmp/a.md', '/tmp/b.md']);
    expect(message).toHaveBeenCalled();
  });

  it('refuses a target already open in another window', async () => {
    const store = useEditorStore();
    store.updateContent('draft');
    vi.mocked(invoke).mockResolvedValueOnce('/tmp/other.md').mockResolvedValueOnce(true);
    expect(await saveFileAs(store)).toBe(false);
    expect(writeTextFile).not.toHaveBeenCalled();
    expect(store.filePath).toBeNull();
    expect(store.isDirty).toBe(true);
  });

  it('makes a concurrent open wait for Save As and then focus the same buffer', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    store.updateContent('draft');
    const id = store.activeTabId;
    vi.mocked(invoke).mockResolvedValueOnce('/tmp/copy.md').mockResolvedValueOnce(false);
    let finish!: () => void;
    const started = new Promise<void>((resolveStarted) => {
      mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => {
        finish = resolve;
        resolveStarted();
      }));
    });
    const saving = saveFileAs(store);
    await started;
    const opening = requestOpenFromPath(store, '/tmp/copy.md');
    finish();
    await Promise.all([saving, opening]);

    expect(store.tabs).toHaveLength(1);
    expect(store.activeTabId).toBe(id);
    expect(store.filePath).toBe('/tmp/copy.md');
    expect(readTextFile).not.toHaveBeenCalled();
  });

  it('does not duplicate a file when an earlier open finishes after Save As binds it', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    store.updateContent('draft');
    vi.mocked(invoke).mockResolvedValueOnce(false);
    let finishRead!: (data: string) => void;
    const reading = new Promise<void>((resolveStarted) => {
      mockedReadTextFile.mockImplementationOnce(() => new Promise<string>((resolve) => {
        finishRead = resolve;
        resolveStarted();
      }));
    });
    const opening = requestOpenFromPath(store, '/tmp/copy.md');
    await reading;
    vi.mocked(invoke).mockResolvedValueOnce('/tmp/copy.md').mockResolvedValueOnce(false);
    await saveFileAs(store);
    finishRead('stale disk text');
    await opening;

    expect(store.tabs).toHaveLength(1);
    expect(store.content).toBe('draft');
    expect(store.filePath).toBe('/tmp/copy.md');
  });

  it('keeps Save As bound to its original tab across both the dialog and the write', async () => {
    const store = useEditorStore();
    store.updateContent('draft A');
    const idA = store.activeTabId;
    let pick!: (path: string) => void;
    vi.mocked(invoke).mockImplementationOnce(() => new Promise<string>((resolve) => { pick = resolve; }));
    let finish!: () => void;
    const started = new Promise<void>((resolveStarted) => {
      mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => {
        finish = resolve;
        resolveStarted();
      }));
    });
    const saving = saveFileAs(store);
    const idB = store.addTab({ content: 'draft B', isDirty: true });
    pick('/tmp/copy.md');
    await started;
    finish();

    expect(await saving).toBe(true);
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/copy.md', 'draft A');
    expect(store.tabs.find((t) => t.id === idA)).toMatchObject({ filePath: '/tmp/copy.md', isDirty: false });
    expect(store.tabs.find((t) => t.id === idB)).toMatchObject({ filePath: null, isDirty: true });
  });

  it('does not mark new edits clean when Save As finishes', async () => {
    const store = useEditorStore();
    store.updateContent('draft');
    let finish!: () => void;
    vi.mocked(invoke).mockResolvedValueOnce('/tmp/copy.md');
    const started = new Promise<void>((resolveStarted) => {
      mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => {
        finish = resolve;
        resolveStarted();
      }));
    });
    const saving = saveFileAs(store);
    await started;
    store.updateContent('newer draft');
    finish();

    expect(await saving).toBe(false);
    expect(store.filePath).toBe('/tmp/copy.md');
    expect(store.isDirty).toBe(true);
  });

  it('saves to the chosen path and updates store', async () => {
    const store = useEditorStore();
    store.updateContent('hello');

    setMockInvoke('pick_save_path', () => '/tmp/new.md');
    const result = await saveFileAs(store);
    expect(result).toBe(true);
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/new.md', 'hello');
    expect(store.filePath).toBe('/tmp/new.md');
    expect(store.isDirty).toBe(false);
  });

  it('keeps the document line endings when saving to a new path', async () => {
    const store = useEditorStore();
    store.loadFile('a\r\nb', '/tmp/crlf.md');
    store.updateContent('a\nb\nc');

    setMockInvoke('pick_save_path', () => '/tmp/copy.md');
    await saveFileAs(store);
    expect(mockedWriteTextFile).toHaveBeenCalledWith('/tmp/copy.md', 'a\r\nb\r\nc');
  });

  it('returns false when user cancels', async () => {
    const store = useEditorStore();
    setMockInvoke('pick_save_path', () => null);
    const result = await saveFileAs(store);
    expect(result).toBe(false);
  });

  it('shows error dialog on write failure', async () => {
    const store = useEditorStore();
    store.updateContent('data');
    setMockInvoke('pick_save_path', () => '/tmp/fail.md');
    // Once: a persistent rejection outlives the test and fails every later write.
    mockedWriteTextFile.mockRejectedValueOnce(new Error('Disk full'));
    const result = await saveFileAs(store);
    expect(result).toBe(false);
    expect(message).toHaveBeenCalled();
  });
});

it('closes the original tab when another draft is selected during its save', async () => {
  useSettingsStore().setDocumentMode('tabs');
  const store = useEditorStore();
  store.loadFile('A', '/tmp/a.md');
  const target = store.activeTabId;
  const draft = store.addTab({ content: 'B', isDirty: true });
  store.setActiveTab(target);
  store.updateContent('edited A');
  vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('save');
  let finish!: () => void;
  const started = new Promise<void>((ready) => {
    mockedWriteTextFile.mockImplementationOnce(() => new Promise<void>((resolve) => {
      finish = resolve;
      ready();
    }));
  });

  const closing = requestCloseDocument(store);
  await started;
  store.setActiveTab(draft);
  finish();
  await closing;

  expect(store.tabs.map((tab) => tab.id)).toEqual([draft]);
  expect(store.content).toBe('B');
  expect(store.isDirty).toBe(true);
});

describe('newFile', () => {
  it('resets the store after confirming', async () => {
    const store = useEditorStore();
    store.loadFile('content', '/tmp/a.md');
    await newFile(store);
    expect(store.content).toBe('');
    expect(store.filePath).toBeNull();
  });
});

describe('closeFile', () => {
  it('resets the store after confirming', async () => {
    const store = useEditorStore();
    store.loadFile('content', '/tmp/a.md');
    await closeFile(store);
    expect(store.content).toBe('');
    expect(store.filePath).toBeNull();
  });
});

describe('requestNewDocument (windows mode)', () => {
  it('invokes open_new_window in windows mode', async () => {
    const store = useEditorStore();
    // windows mode is the default
    await requestNewDocument(store);
    expect(invoke).toHaveBeenCalledWith('open_new_window');
  });

  it('shows error dialog when invoke fails', async () => {
    const store = useEditorStore();
    vi.mocked(invoke).mockRejectedValueOnce(new Error('Window creation failed'));
    await requestNewDocument(store);
    expect(message).toHaveBeenCalled();
  });
});

describe('requestNewDocument (tabs mode)', () => {
  it('adds a tab in tabs mode', async () => {
    const store = useEditorStore();
    const settings = useSettingsStore();
    settings.setDocumentMode('tabs');
    const initialCount = store.tabCount;
    await requestNewDocument(store);
    expect(store.tabCount).toBe(initialCount + 1);
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe('requestOpenFromPath (tabs mode)', () => {
  it('focuses the existing tab instead of opening a duplicate', async () => {
    const store = useEditorStore();
    const settings = useSettingsStore();
    settings.setDocumentMode('tabs');
    store.loadFile('first', '/tmp/a.md');
    const firstId = store.activeTabId;
    store.addTab({ content: 'second', filePath: '/tmp/b.md', isDirty: false });

    await requestOpenFromPath(store, '/tmp/a.md');

    expect(store.tabCount).toBe(2);
    expect(store.activeTabId).toBe(firstId);
    expect(mockedReadTextFile).not.toHaveBeenCalled();
  });

  it('opens a new tab for a path that is not open yet', async () => {
    const store = useEditorStore();
    const settings = useSettingsStore();
    settings.setDocumentMode('tabs');
    store.loadFile('first', '/tmp/a.md');
    mockedReadTextFile.mockResolvedValue('new content');

    await requestOpenFromPath(store, '/tmp/c.md');

    expect(store.tabCount).toBe(2);
    expect(store.filePath).toBe('/tmp/c.md');
    expect(store.content).toBe('new content');
  });
});

describe('requestOpenFromPath (scope-denied recovery)', () => {
  const SCOPE_ERROR = new Error('forbidden path: /tmp/old.md');

  it('offers the dialog and opens the picked file after a scope denial', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    mockedReadTextFile.mockRejectedValueOnce(SCOPE_ERROR);
    mockedReadTextFile.mockResolvedValueOnce('recovered');
    vi.mocked(confirm).mockResolvedValue(true);
    setMockInvoke('pick_document', () => '/tmp/old.md');

    await requestOpenFromPath(store, '/tmp/old.md');

    expect(invoke).toHaveBeenCalledWith('pick_document', { startIn: '/tmp/old.md' });
    expect(store.content).toBe('recovered');
    expect(store.filePath).toBe('/tmp/old.md');
  });

  it('stops when the user declines the recovery prompt', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    mockedReadTextFile.mockRejectedValueOnce(SCOPE_ERROR);
    vi.mocked(confirm).mockResolvedValue(false);

    await requestOpenFromPath(store, '/tmp/old.md');

    expect(invoke).not.toHaveBeenCalledWith('pick_document', expect.anything());
    expect(store.filePath).toBeNull();
  });

  it('shows the plain error dialog for non-scope failures', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    mockedReadTextFile.mockRejectedValueOnce(new Error('Disk I/O error'));

    await requestOpenFromPath(store, '/tmp/broken.md');

    expect(confirm).not.toHaveBeenCalled();
    expect(message).toHaveBeenCalled();
  });

  it('removes a missing file from recents after an open failure', async () => {
    const store = useEditorStore();
    const settings = useSettingsStore();
    settings.setDocumentMode('tabs');
    settings.addRecentFile('/tmp/gone.md');
    mockedReadTextFile.mockRejectedValueOnce(new Error('ENOENT: no such file or directory'));

    await requestOpenFromPath(store, '/tmp/gone.md');

    expect(settings.recentFiles).not.toContain('/tmp/gone.md');
    expect(message).toHaveBeenCalled();
  });
});

describe('requestOpenDocument (windows mode)', () => {
  it('opens file directly when current document is empty', async () => {
    const store = useEditorStore();
    setMockInvoke('pick_document', () => '/tmp/open.md');
    mockedReadTextFile.mockResolvedValue('file content');
    await requestOpenDocument(store);
    expect(store.content).toBe('file content');
    expect(store.filePath).toBe('/tmp/open.md');
  });

  it('does nothing when the dialog is cancelled', async () => {
    const store = useEditorStore();
    setMockInvoke('pick_document', () => null);
    await requestOpenDocument(store);
    expect(mockedReadTextFile).not.toHaveBeenCalled();
  });

  it('opens new window with path when current document is dirty', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    store.updateContent('modified');
    setMockInvoke('pick_document', () => '/tmp/other.md');
    await requestOpenDocument(store);
    expect(invoke).toHaveBeenCalledWith('open_new_window', { path: '/tmp/other.md' });
  });

  it('shows error when open_new_window fails with a path', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    store.updateContent('modified');
    setMockInvoke('pick_document', () => '/tmp/other.md');
    setMockInvoke('open_new_window', () => {
      throw new Error('Failed');
    });
    await requestOpenDocument(store);
    expect(message).toHaveBeenCalled();
  });

  it('focuses the window that already has the picked file instead of duplicating', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    setMockInvoke('pick_document', () => '/tmp/elsewhere.md');
    setMockInvoke('focus_window_with_path', () => true);
    await requestOpenDocument(store);
    expect(invoke).not.toHaveBeenCalledWith('open_new_window', expect.anything());
    expect(store.filePath).toBe('/tmp/existing.md');
  });
});

describe('requestNavigateToPath (windows mode)', () => {
  it('replaces the document in place instead of opening a new window', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    mockedReadTextFile.mockResolvedValue('sidebar file');

    await requestNavigateToPath(store, '/tmp/side.md');

    expect(store.filePath).toBe('/tmp/side.md');
    expect(store.content).toBe('sidebar file');
    expect(invoke).not.toHaveBeenCalledWith('open_new_window', expect.anything());
  });

  it('runs the unsaved prompt before replacing a dirty document', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    store.updateContent('modified');
    mockedReadTextFile.mockResolvedValue('next');

    await requestNavigateToPath(store, '/tmp/next.md');

    expect(promptUnsavedChanges).toHaveBeenCalled();
    expect(store.filePath).toBe('/tmp/next.md'); // module mock resolves 'discard'
  });

  it('keeps the dirty document when the user cancels the prompt', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    store.updateContent('modified');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('cancel');

    await requestNavigateToPath(store, '/tmp/next.md');

    expect(store.filePath).toBe('/tmp/existing.md');
    expect(store.content).toBe('modified');
  });

  it('focuses the other window when the file is already open there', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');
    setMockInvoke('focus_window_with_path', () => true);

    await requestNavigateToPath(store, '/tmp/elsewhere.md');

    expect(store.filePath).toBe('/tmp/existing.md');
    expect(mockedReadTextFile).not.toHaveBeenCalled();
  });

  it('does nothing when the path is already the current document', async () => {
    const store = useEditorStore();
    store.loadFile('existing', '/tmp/existing.md');

    await requestNavigateToPath(store, '/tmp/existing.md');

    expect(mockedReadTextFile).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith('focus_window_with_path', expect.anything());
  });
});

describe('requestNavigateToPath (tabs mode)', () => {
  it('opens the file as a tab', async () => {
    const store = useEditorStore();
    useSettingsStore().setDocumentMode('tabs');
    store.loadFile('first', '/tmp/a.md');
    mockedReadTextFile.mockResolvedValue('second');

    await requestNavigateToPath(store, '/tmp/b.md');

    expect(store.tabCount).toBe(2);
    expect(store.filePath).toBe('/tmp/b.md');
  });
});

describe('requestOpenInNewWindow', () => {
  it('opens a new window with the path', async () => {
    await requestOpenInNewWindow('/tmp/a.md');
    expect(invoke).toHaveBeenCalledWith('open_new_window', { path: '/tmp/a.md' });
  });

  it('focuses the existing window instead of duplicating the file', async () => {
    setMockInvoke('focus_window_with_path', () => true);
    await requestOpenInNewWindow('/tmp/a.md');
    expect(invoke).not.toHaveBeenCalledWith('open_new_window', expect.anything());
  });

  it('shows an error dialog when window creation fails', async () => {
    setMockInvoke('open_new_window', () => {
      throw new Error('boom');
    });
    await requestOpenInNewWindow('/tmp/a.md');
    expect(message).toHaveBeenCalled();
  });
});

describe('closing tabs with auto-save on', () => {
  type Choice = 'save' | 'discard' | 'cancel';
  let scope: ReturnType<typeof effectScope>;

  beforeEach(() => {
    vi.useFakeTimers();
    // useAutoSave registers onUnmounted outside a component, and a failed
    // auto-save logs — neither matters here.
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    scope = effectScope();
  });

  afterEach(() => {
    scope.stop();
    vi.useRealTimers();
  });

  /** Tab `a` is clean; tab `b` is active, edited, and has a debounced
   *  auto-save queued. */
  async function openTabsWithPendingEdit({ autoSave = true } = {}) {
    useSettingsStore().setAutoSave(autoSave);
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    const a = store.activeTabId;
    const b = store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    scope.run(() => useAutoSave(store));
    store.updateContent('B edited');
    await nextTick();
    return { store, a, b };
  }

  const writeCalls = () => vi.mocked(writeTextFile).mock.calls.map(([path, data]) => [String(path), data]);
  const tabOf = (store: ReturnType<typeof useEditorStore>, id: string) => store.tabs.find((tab) => tab.id === id);

  /** Same as above, but the flush that opens the close flow fails: the tab is
   *  left dirty with no write queued — the state that reaches the prompt. Tab
   *  `a` is the active one, as when "Close Other Tabs" is used from it, so the
   *  flow has to switch to `b` to ask about it. */
  async function openTabWhoseAutoSaveFails() {
    const opened = await openTabsWithPendingEdit();
    expect(hasPendingSave()).toBe(true);
    vi.mocked(writeTextFile).mockRejectedValueOnce(new Error('disk full'));
    opened.store.setActiveTab(opened.a);
    await nextTick();
    return opened;
  }

  it('saves edits from the last auto-save window instead of asking about them', async () => {
    const { store, b } = await openTabsWithPendingEdit();

    expect(await confirmCloseTabs(store, [b])).toBe(true);

    expect(promptUnsavedChanges).not.toHaveBeenCalled();
    expect(writeCalls()).toEqual([['/tmp/b.md', 'B edited']]);
    expect(tabOf(store, b)?.isDirty).toBe(false);
  });

  it('does not write what the user chose not to save, once the tab is closed', async () => {
    const { store, b } = await openTabWhoseAutoSaveFails();
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('discard');

    expect(await confirmCloseTabs(store, [b])).toBe(true);
    store.closeTab(b);
    await vi.advanceTimersByTimeAsync(5000);

    expect(promptUnsavedChanges).toHaveBeenCalledOnce();
    expect(hasPendingSave()).toBe(false);
    // The one write is the failed flush attempt; nothing was retried.
    expect(vi.mocked(writeTextFile)).toHaveBeenCalledTimes(1);
  });

  it('keeps auto-save off the file while the question is on screen', async () => {
    const { store, b } = await openTabWhoseAutoSaveFails();
    let answer!: (choice: Choice) => void;
    vi.mocked(promptUnsavedChanges).mockImplementationOnce(
      () => new Promise<Choice>((resolve) => { answer = resolve; }),
    );

    const closing = confirmCloseTabs(store, [b]);
    await vi.waitFor(() => expect(promptUnsavedChanges).toHaveBeenCalled());
    // The user takes a while to decide — longer than the auto-save debounce.
    await vi.advanceTimersByTimeAsync(5000);
    expect(vi.mocked(writeTextFile)).toHaveBeenCalledTimes(1);
    expect(tabOf(store, b)?.isDirty).toBe(true);

    answer('discard');
    expect(await closing).toBe(true);
    store.closeTab(b);
    await vi.advanceTimersByTimeAsync(5000);
    expect(vi.mocked(writeTextFile)).toHaveBeenCalledTimes(1);
  });

  it('on Cancel keeps the tab and lets auto-save carry on', async () => {
    const { store, b } = await openTabWhoseAutoSaveFails();
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('cancel');

    expect(await confirmCloseTabs(store, [b])).toBe(false);

    expect(tabOf(store, b)?.isDirty).toBe(true);
    expect(hasPendingSave()).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(writeCalls().at(-1)).toEqual(['/tmp/b.md', 'B edited']);
    expect(tabOf(store, b)?.isDirty).toBe(false);
  });

  it('on Save writes the tab and lets the close go ahead', async () => {
    const { store, b } = await openTabWhoseAutoSaveFails();
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('save');

    expect(await confirmCloseTabs(store, [b])).toBe(true);

    expect(writeCalls().at(-1)).toEqual(['/tmp/b.md', 'B edited']);
    expect(tabOf(store, b)?.isDirty).toBe(false);
    expect(hasPendingSave()).toBe(false);
  });

  it('asks tab by tab, showing each, and a single Cancel stops the batch', async () => {
    useSettingsStore().setAutoSave(false);
    const store = useEditorStore();
    const first = store.addTab({ content: 'one', isDirty: true });
    const second = store.addTab({ content: 'two', isDirty: true });
    const third = store.addTab({ content: 'three', isDirty: true });
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('discard').mockResolvedValueOnce('cancel');

    expect(await confirmCloseTabs(store, [first, second, third])).toBe(false);

    expect(promptUnsavedChanges).toHaveBeenCalledTimes(2);
    expect(store.activeTabId).toBe(second);
    expect(store.tabs).toHaveLength(4); // nothing is closed by the check itself
  });

  it('skips clean tabs and tabs that no longer exist', async () => {
    const store = useEditorStore();
    const clean = store.addTab({ content: 'saved', filePath: '/tmp/clean.md' });

    expect(await confirmCloseTabs(store, [clean, 'gone'])).toBe(true);
    expect(promptUnsavedChanges).not.toHaveBeenCalled();
  });

  it('asks about a dirty tab without touching auto-save when it is off', async () => {
    const { store, b } = await openTabsWithPendingEdit({ autoSave: false });
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('discard');

    expect(await confirmCloseTabs(store, [b])).toBe(true);

    expect(promptUnsavedChanges).toHaveBeenCalledOnce();
    expect(vi.mocked(writeTextFile)).not.toHaveBeenCalled();
  });

  // Same rule on the single-document paths (open / new / close in one window):
  // a queued save would otherwise write the discarded text into the old file
  // after the tab already shows something else.
  it('does not let a queued save resurrect a document discarded to open another', async () => {
    const { store } = await openTabsWithPendingEdit();
    store.setActiveTab(store.tabs[1].id);
    setMockFile('/tmp/other.md', 'other');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('discard');

    await loadFileFromPath(store, '/tmp/other.md');
    await vi.advanceTimersByTimeAsync(5000);

    expect(store.filePath).toBe('/tmp/other.md');
    expect(vi.mocked(writeTextFile)).not.toHaveBeenCalled();
  });
});

describe('activateTabWithPath', () => {
  it('switches to the tab that holds the file', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    const a = store.activeTabId;
    const b = store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.setActiveTab(a);

    expect(await activateTabWithPath(store, '/tmp/b.md')).toBe(true);
    expect(store.activeTabId).toBe(b);
  });

  it('matches a path spelled with another separator style or a trailing slash', async () => {
    const store = useEditorStore();
    store.loadFile('A', 'C:\\Docs\\a.md');
    const a = store.activeTabId;
    const b = store.addTab({ content: 'B', filePath: 'C:\\Docs\\b.md' });
    store.setActiveTab(a);

    expect(await activateTabWithPath(store, 'C:/Docs/b.md/')).toBe(true);
    expect(store.activeTabId).toBe(b);
  });

  it('leaves the window alone when it has no such file', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    store.addTab(); // untitled: never matches
    const active = store.activeTabId;

    expect(await activateTabWithPath(store, '/tmp/elsewhere.md')).toBe(false);
    expect(store.activeTabId).toBe(active);
    expect(store.tabs).toHaveLength(2);
  });
});
