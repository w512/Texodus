import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { defineComponent, h } from 'vue';
import { flushPromises, mount } from '@vue/test-utils';
import { readTextFile, watch as watchFs, type WatchEvent } from '@tauri-apps/plugin-fs';
import { setMockFile } from '../mock-tauri';
import { useEditorStore, type Tab } from '../stores/editor';
import { mtimeValue, uniqueOpenPaths, useFileWatch, watchedDirectory } from './useFileWatch';
import { useSettingsStore } from '../stores/settings';
import { flushPendingSave, useAutoSave } from './useAutoSave';
import { promptUnsavedChanges } from './useUnsavedPrompt';
import { saveFile } from '../services/fileService';

vi.mock('./useUnsavedPrompt', () => ({
  promptUnsavedChanges: vi.fn(async () => 'discard'),
  whenPromptsIdle: vi.fn(async () => {}),
}));

function tab(id: string, filePath: string | null): Tab {
  return { id, filePath, content: '', isDirty: false, lineEnding: '\n' };
}

beforeEach(() => setActivePinia(createPinia()));

describe('file watcher helpers', () => {
  it('deduplicates and sorts open paths using normalized spellings', () => {
    expect(uniqueOpenPaths([
      tab('a', 'C:\\Docs\\b.md'),
      tab('b', 'C:/Docs/b.md'),
      tab('c', '/notes/a.md'),
      tab('d', null),
    ])).toEqual(['/notes/a.md', 'C:\\Docs\\b.md']);
  });

  it('normalizes the parent directory watched for a file', () => {
    expect(watchedDirectory('C:\\Docs\\note.md')).toBe('C:/Docs');
    expect(watchedDirectory('/note.md')).toBe('/');
  });

  it('builds stable mtime fingerprint values across plugin representations', () => {
    expect(mtimeValue(new Date(1234))).toBe('1234');
    expect(mtimeValue(1234)).toBe('1234');
    expect(mtimeValue('1970-01-01T00:00:01.234Z')).toBe('1234');
    expect(mtimeValue(null)).toBe('no-mtime');
  });
});

describe('useFileWatch', () => {
  async function mountWatcher(content: string, dirty: boolean, autoSave = false) {
    const store = useEditorStore();
    store.loadFile(content, '/docs/note.md');
    store.setDirty(dirty);

    let emitWatchEvent: ((event: WatchEvent) => void) | null = null;
    const unwatch = vi.fn();
    vi.mocked(watchFs).mockImplementation(async (_path, callback) => {
      emitWatchEvent = callback;
      return unwatch;
    });

    const Host = defineComponent({
      setup() {
        useFileWatch(store);
        if (autoSave) {
          useSettingsStore().autoSave = true;
          useAutoSave(store);
        }
        return () => h('div');
      },
    });
    const wrapper = mount(Host);
    await flushPromises();
    if (!emitWatchEvent) throw new Error('watch callback was not installed');
    const emit = emitWatchEvent as (event: WatchEvent) => void;
    return { store, wrapper, unwatch, emitWatchEvent: emit };
  }

  it('reloads a clean tab after an external filesystem event and cleans up', async () => {
    setMockFile('/docs/note.md', 'changed on disk');
    const { store, wrapper, unwatch, emitWatchEvent } = await mountWatcher('old', false);

    emitWatchEvent({ type: 'any', paths: ['/docs/note.md'], attrs: {} } as WatchEvent);
    await flushPromises();

    expect(store.content).toBe('changed on disk');
    expect(store.isDirty).toBe(false);
    expect(promptUnsavedChanges).not.toHaveBeenCalled();

    wrapper.unmount();
    expect(unwatch).toHaveBeenCalledOnce();
  });

  it('rejects a stale disk snapshot when a newer local save completes during the read', async () => {
    const path = '/docs/note.md';
    setMockFile(path, 'before');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('local draft', true);
    let finishRead!: (content: string) => void;
    vi.mocked(readTextFile).mockImplementationOnce(() => new Promise((resolve) => { finishRead = resolve; }));
    emitWatchEvent({ type: 'any', paths: [path], attrs: {} } as WatchEvent);
    await flushPromises();
    expect(await saveFile(store)).toBe(true);
    finishRead('stale external snapshot');
    await flushPromises();

    expect(store.content).toBe('local draft');
    expect(store.isDirty).toBe(false);
    expect(promptUnsavedChanges).not.toHaveBeenCalled();
    expect(await readTextFile(path)).toBe('local draft');
    wrapper.unmount();
  });

  it('rejects a stale Reload choice after saving newer text while the conflict prompt is open', async () => {
    const path = '/docs/note.md';
    setMockFile(path, 'old external text');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('local draft', true);
    let answer!: (choice: 'discard') => void;
    vi.mocked(promptUnsavedChanges).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    emitWatchEvent({ type: 'any', paths: [path], attrs: {} } as WatchEvent);
    await flushPromises();
    store.updateContent('newer saved text');
    expect(await saveFile(store)).toBe(true);
    answer('discard');
    await flushPromises();

    expect(store.content).toBe('newer saved text');
    expect(store.isDirty).toBe(false);
    expect(await readTextFile(path)).toBe('newer saved text');
    wrapper.unmount();
  });

  // Regression for GitHub issue #7: on Windows a CRLF file was reported as
  // "changed on disk" right after opening it. The buffer is LF (CodeMirror
  // normalises), so a raw byte compare against the CRLF file always differed.
  it('does not treat a CRLF file as an external change', async () => {
    setMockFile('/docs/note.md', 'a\r\nb\r\n');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('a\r\nb\r\n', true);
    expect(store.content).toBe('a\nb\n');

    emitWatchEvent({ type: 'any', paths: ['/docs/note.md'], attrs: {} } as WatchEvent);
    await flushPromises();

    expect(promptUnsavedChanges).not.toHaveBeenCalled();
    expect(store.content).toBe('a\nb\n');
    expect(store.isDirty).toBe(false);
    wrapper.unmount();
  });

  it('follows the file when an external tool only rewrites the endings', async () => {
    setMockFile('/docs/note.md', 'a\r\nb\r\n');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('a\nb\n', false);
    expect(store.lineEnding).toBe('\n');

    emitWatchEvent({ type: 'any', paths: ['/docs/note.md'], attrs: {} } as WatchEvent);
    await flushPromises();

    expect(store.lineEnding).toBe('\r\n');
    expect(store.content).toBe('a\nb\n');
    wrapper.unmount();
  });

  it('reloads a genuinely changed CRLF file with its ending intact', async () => {
    setMockFile('/docs/note.md', 'a\r\nb\r\nc\r\n');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('a\r\nb\r\n', false);

    emitWatchEvent({ type: 'any', paths: ['/docs/note.md'], attrs: {} } as WatchEvent);
    await flushPromises();

    expect(store.content).toBe('a\nb\nc\n');
    expect(store.lineEnding).toBe('\r\n');
    expect(store.diskContent).toBe('a\r\nb\r\nc\r\n');
    wrapper.unmount();
  });

  it('prompts before replacing a dirty tab and honors Reload', async () => {
    setMockFile('/docs/note.md', 'external');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('local draft', true);

    emitWatchEvent({ type: 'any', paths: ['/docs/note.md'], attrs: {} } as WatchEvent);
    await flushPromises();

    expect(promptUnsavedChanges).toHaveBeenCalledWith(expect.objectContaining({
      title: 'File changed on disk',
      discardLabel: 'Reload',
    }));
    expect(store.content).toBe('external');
    expect(store.isDirty).toBe(false);
    wrapper.unmount();
  });

  it.each(['discard', 'save'] as const)('applies %s to the conflicted document after switching tabs', async (choice) => {
    const path = '/docs/note.md';
    setMockFile(path, 'external');
    const { store, wrapper, emitWatchEvent } = await mountWatcher('original', false, true);
    const target = store.activeTab;
    store.updateContent('local');
    await flushPromises();

    let answer!: (value: typeof choice) => void;
    vi.mocked(promptUnsavedChanges).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    emitWatchEvent({ type: 'any', paths: [path], attrs: {} } as WatchEvent);
    await flushPromises();
    const draft = store.addTab({ content: 'unrelated draft', isDirty: true });
    await flushPendingSave();
    expect(await readTextFile(path)).toBe('external');
    answer(choice);
    await flushPromises();
    await flushPendingSave();

    const expected = choice === 'discard' ? 'external' : 'local';
    expect(await readTextFile(path)).toBe(expected);
    expect(target.content).toBe(expected);
    expect(target.isDirty).toBe(false);
    expect(store.activeTab).toMatchObject({ id: draft, content: 'unrelated draft', filePath: null, isDirty: true });
    wrapper.unmount();
  });
});
