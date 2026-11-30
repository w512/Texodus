import { beforeEach, describe, expect, it, vi } from 'vitest';
import { readTextFile, writeTextFile } from '@tauri-apps/plugin-fs';
import { invoke } from '@tauri-apps/api/core';
import { effectScope, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { setMockFile } from '../mock-tauri';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { parseSavedSession, restoreSession, saveSession, useSessionRestore } from './useSessionRestore';
import { saveFileAs } from '../services/fileService';

const SESSION_KEY = 'texodus.session.tabs.v1';

beforeEach(() => {
  localStorage.clear();
  setActivePinia(createPinia());
});

function enableTabSessions(): void {
  useSettingsStore().setDocumentMode('tabs');
}

describe('session restore', () => {
  it('persists the full session after a draft is typed before restoration starts', async () => {
    enableTabSessions();
    const store = useEditorStore();
    setMockFile('/docs/a.md', 'A');
    localStorage.setItem(SESSION_KEY, JSON.stringify({ tabs: [{ filePath: '/docs/a.md' }] }));
    const scope = effectScope();
    const restore = scope.run(() => useSessionRestore(store))!;
    store.updateContent('startup draft');
    await nextTick();
    await restore();
    expect(store.content).toBe('startup draft');
    expect(store.tabs.map((tab) => tab.filePath)).toEqual([null, '/docs/a.md']);
    store.setActiveTab(store.tabs[1].id);
    await nextTick();
    expect(JSON.parse(localStorage.getItem(SESSION_KEY)!)).toEqual({
      tabs: [{ filePath: '/docs/a.md' }], activeFilePath: '/docs/a.md',
    });
    scope.stop();
  });

  it('waits for an overlapping Save As instead of adding a duplicate target buffer', async () => {
    enableTabSessions();
    const store = useEditorStore();
    store.updateContent('draft');
    localStorage.setItem(SESSION_KEY, JSON.stringify({ tabs: [{ filePath: '/docs/copy.md' }] }));
    let finishRead!: (data: string) => void;
    vi.mocked(readTextFile).mockImplementationOnce(() => new Promise<string>((resolve) => { finishRead = resolve; }));
    const restoring = restoreSession(store);
    vi.mocked(invoke).mockResolvedValueOnce('/docs/copy.md').mockResolvedValueOnce(false);
    let finishWrite!: () => void;
    const started = new Promise<void>((resolveStarted) => {
      vi.mocked(writeTextFile).mockImplementationOnce(() => new Promise<void>((resolve) => {
        finishWrite = resolve;
        resolveStarted();
      }));
    });
    const saving = saveFileAs(store);
    await started;
    finishRead('old disk text');
    await Promise.resolve();
    finishWrite();
    await Promise.all([saving, restoring]);

    expect(store.tabs).toHaveLength(1);
    expect(store.filePath).toBe('/docs/copy.md');
    expect(store.content).toBe('draft');
  });

  it('restores in the background when a new draft is typed during the first read', async () => {
    enableTabSessions();
    localStorage.setItem(SESSION_KEY, JSON.stringify({
      tabs: [{ filePath: '/docs/a.md' }], activeFilePath: '/docs/a.md',
    }));
    let finish!: (data: string) => void;
    vi.mocked(readTextFile).mockImplementationOnce(() => new Promise<string>((resolve) => { finish = resolve; }));
    const store = useEditorStore();
    const draftId = store.activeTabId;
    const restoring = restoreSession(store);
    store.updateContent('new draft');
    finish('A');
    await restoring;

    expect(store.activeTabId).toBe(draftId);
    expect(store.content).toBe('new draft');
    expect(store.isDirty).toBe(true);
    expect(store.tabs.find((tab) => tab.filePath === '/docs/a.md')?.content).toBe('A');
  });

  it('keeps an existing draft and appends restored files in their original order', async () => {
    enableTabSessions();
    const store = useEditorStore();
    store.updateContent('draft');
    const draftId = store.activeTabId;
    setMockFile('/docs/a.md', 'A');
    setMockFile('/docs/b.md', 'B');
    localStorage.setItem(SESSION_KEY, JSON.stringify({
      tabs: [{ filePath: '/docs/a.md' }, { filePath: '/docs/b.md' }], activeFilePath: '/docs/b.md',
    }));
    await restoreSession(store);

    expect(store.activeTabId).toBe(draftId);
    expect(store.tabs.map((tab) => tab.content)).toEqual(['draft', 'A', 'B']);
  });

  it('does not duplicate or replace a file the user opened while restoration was reading it', async () => {
    enableTabSessions();
    localStorage.setItem(SESSION_KEY, JSON.stringify({ tabs: [{ filePath: '/docs/a.md' }] }));
    let finish!: (data: string) => void;
    vi.mocked(readTextFile).mockImplementationOnce(() => new Promise<string>((resolve) => { finish = resolve; }));
    const store = useEditorStore();
    const restoring = restoreSession(store);
    store.loadFile('user version', '/docs/a.md');
    store.updateContent('user edit');
    finish('old version');
    await restoring;

    expect(store.tabs).toHaveLength(1);
    expect(store.content).toBe('user edit');
    expect(store.isDirty).toBe(true);
  });

  it('deduplicates repeated paths in the saved session', async () => {
    enableTabSessions();
    setMockFile('/docs/a.md', 'A');
    localStorage.setItem(SESSION_KEY, JSON.stringify({ tabs: [{ filePath: '/docs/a.md' }, { filePath: '/docs/a.md' }] }));
    await restoreSession(useEditorStore());
    expect(useEditorStore().tabs).toHaveLength(1);
  });

  it('persists only saved tabs and remembers the active file', () => {
    enableTabSessions();
    const store = useEditorStore();
    store.loadFile('a', '/docs/a.md');
    store.addTab({ content: 'draft', filePath: null, isDirty: true });
    store.addTab({ content: 'b', filePath: '/docs/b.md', isDirty: false });

    saveSession(store);

    expect(JSON.parse(localStorage.getItem(SESSION_KEY)!)).toEqual({
      tabs: [{ filePath: '/docs/a.md' }, { filePath: '/docs/b.md' }],
      activeFilePath: '/docs/b.md',
    });
  });

  it('restores readable files, skips missing files, and reactivates the saved tab', async () => {
    enableTabSessions();
    setMockFile('/docs/a.md', 'A');
    setMockFile('/docs/b.md', 'B');
    localStorage.setItem(SESSION_KEY, JSON.stringify({
      tabs: [
        { filePath: '/docs/missing.md' },
        { filePath: '/docs/a.md' },
        { filePath: '/docs/b.md' },
      ],
      activeFilePath: '/docs/a.md',
    }));
    const store = useEditorStore();

    await restoreSession(store);

    expect(store.tabs.map((tab) => [tab.filePath, tab.content])).toEqual([
      ['/docs/a.md', 'A'],
      ['/docs/b.md', 'B'],
    ]);
    expect(store.filePath).toBe('/docs/a.md');
  });

  it('does nothing outside main-window tabs mode', async () => {
    setMockFile('/docs/a.md', 'A');
    localStorage.setItem(SESSION_KEY, JSON.stringify({
      tabs: [{ filePath: '/docs/a.md' }],
      activeFilePath: '/docs/a.md',
    }));
    const store = useEditorStore();

    await restoreSession(store);

    expect(store.filePath).toBeNull();
  });

  it('validates persisted JSON instead of trusting its shape', () => {
    expect(parseSavedSession('{bad')).toBeNull();
    expect(parseSavedSession('{"tabs":{}}')).toBeNull();
    expect(parseSavedSession(JSON.stringify({
      tabs: [{ filePath: '/ok.md' }, {}, { filePath: 7 }, { filePath: '' }],
      activeFilePath: 7,
    }))).toEqual({ tabs: [{ filePath: '/ok.md' }], activeFilePath: null });
  });
});
