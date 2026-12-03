import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { effectScope, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { invoke } from '@tauri-apps/api/core';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';

// The shared event mock ignores callbacks; capture them to play Rust's part.
const events = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
    events.handlers.set(name, handler);
    return () => { events.handlers.delete(name); };
  }),
}));

import { ACTIVATE_FILE_TAB_EVENT, listenForTabActivation, useWindowStatus } from './useWindowStatus';

type Report = { paths: string[]; isDirty: boolean; documentMode: string };

/** Every `report_window_status` payload sent so far, oldest first. */
function reports(): Report[] {
  return vi.mocked(invoke).mock.calls
    .filter(([command]) => command === 'report_window_status')
    .map(([, args]) => args as unknown as Report);
}

describe('useWindowStatus', () => {
  let scope: ReturnType<typeof effectScope>;

  beforeEach(() => {
    setActivePinia(createPinia());
    events.handlers.clear();
    scope = effectScope();
  });

  afterEach(() => scope.stop());

  function install() {
    const store = useEditorStore();
    scope.run(() => useWindowStatus(store));
    return store;
  }

  it('reports the file of every tab, not just the active one', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.addTab({ content: 'C', filePath: '/tmp/c.md' });
    store.setActiveTab(store.tabs[0].id);
    scope.run(() => useWindowStatus(store));
    await nextTick();

    expect(reports()).toEqual([
      { paths: ['/tmp/a.md', '/tmp/b.md', '/tmp/c.md'], isDirty: false, documentMode: 'windows' },
    ]);
  });

  it('leaves untitled tabs out', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    store.addTab();
    scope.run(() => useWindowStatus(store));
    await nextTick();

    expect(reports().at(-1)?.paths).toEqual(['/tmp/a.md']);
  });

  // The regression: the old report followed only the active tab's path, so
  // opening or closing a background tab changed nothing Rust could see.
  it('reports again when a tab is closed without the active tab changing', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.setActiveTab(store.tabs[0].id);
    scope.run(() => useWindowStatus(store));
    await nextTick();
    expect(reports()).toHaveLength(1);

    store.closeTab(store.tabs[1].id); // the background tab
    await nextTick();

    expect(store.filePath).toBe('/tmp/a.md');
    expect(reports()).toHaveLength(2);
    expect(reports().at(-1)?.paths).toEqual(['/tmp/a.md']);
  });

  it('reports a file opened as a background tab', async () => {
    const store = install();
    store.loadFile('A', '/tmp/a.md');
    await nextTick();
    const before = reports().length;

    store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.setActiveTab(store.tabs[0].id);
    await nextTick();

    expect(reports().length).toBeGreaterThan(before);
    expect(reports().at(-1)?.paths).toEqual(['/tmp/a.md', '/tmp/b.md']);
  });

  it('does not report when the set of open files is unchanged', async () => {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    const a = store.activeTabId;
    store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.updateContent('B edited'); // active and dirty already: typing is not news
    scope.run(() => useWindowStatus(store));
    await nextTick();
    const sent = reports().length;

    store.updateContent('B edited more');
    store.moveTab(a, ''); // reorder: the same files, in another order
    await nextTick();

    expect(reports()).toHaveLength(sent);
  });

  it('reports the active document dirty state and the document mode', async () => {
    const store = install();
    store.loadFile('A', '/tmp/a.md');
    await nextTick();

    store.updateContent('A edited');
    await nextTick();
    expect(reports().at(-1)).toEqual({ paths: ['/tmp/a.md'], isDirty: true, documentMode: 'windows' });

    useSettingsStore().setDocumentMode('tabs');
    await nextTick();
    expect(reports().at(-1)?.documentMode).toBe('tabs');
  });

  it('survives Rust rejecting the report', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    vi.mocked(invoke).mockRejectedValueOnce(new Error('no such command'));

    install();
    await nextTick();
    await Promise.resolve();

    expect(warn).toHaveBeenCalledWith('Failed to report window status:', expect.any(Error));
  });
});

describe('listenForTabActivation', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    events.handlers.clear();
  });

  function twoTabs() {
    const store = useEditorStore();
    store.loadFile('A', '/tmp/a.md');
    const a = store.activeTabId;
    const b = store.addTab({ content: 'B', filePath: '/tmp/b.md' });
    store.setActiveTab(a);
    return { store, a, b };
  }

  it('listens for the event Rust emits', async () => {
    await listenForTabActivation(useEditorStore());
    expect(events.handlers.has(ACTIVATE_FILE_TAB_EVENT)).toBe(true);
    expect(ACTIVATE_FILE_TAB_EVENT).toBe('activate-file-tab');
  });

  it('brings the tab holding the file to the front', async () => {
    const { store, b } = twoTabs();
    await listenForTabActivation(store);

    events.handlers.get(ACTIVATE_FILE_TAB_EVENT)!({ payload: '/tmp/b.md' });
    await nextTick();

    expect(store.activeTabId).toBe(b);
  });

  it('matches the path however its separators are spelled', async () => {
    const store = useEditorStore();
    store.loadFile('A', 'C:\\Docs\\a.md');
    const a = store.activeTabId;
    store.addTab({ content: 'B', filePath: 'C:\\Docs\\b.md' });
    store.setActiveTab(a);
    await listenForTabActivation(store);

    events.handlers.get(ACTIVATE_FILE_TAB_EVENT)!({ payload: 'C:/Docs/b.md' });
    await nextTick();

    expect(store.filePath).toBe('C:\\Docs\\b.md');
  });

  it('does nothing for a file this window does not have', async () => {
    const { store, a } = twoTabs();
    await listenForTabActivation(store);

    events.handlers.get(ACTIVATE_FILE_TAB_EVENT)!({ payload: '/tmp/elsewhere.md' });
    await nextTick();

    expect(store.activeTabId).toBe(a);
    expect(store.tabs).toHaveLength(2);
  });
});
