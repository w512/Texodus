import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { effectScope, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { readTextFile, writeTextFile } from '@tauri-apps/plugin-fs';
import { invoke } from '@tauri-apps/api/core';
import { hasPendingSave, flushPendingSave, useAutoSave } from './useAutoSave';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { saveFile, saveFileAs } from '../services/fileService';
import { mockFs, setMockFile } from '../mock-tauri';

describe('hasPendingSave', () => {
  it('returns false initially', () => {
    expect(hasPendingSave()).toBe(false);
  });
});

describe('flushPendingSave', () => {
  it('returns false when nothing is pending', async () => {
    const result = await flushPendingSave();
    expect(result).toBe(false);
  });
});

describe('flushPendingSave with a write in flight', () => {
  let scope: ReturnType<typeof effectScope>;
  let warn: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    setActivePinia(createPinia());
    // useAutoSave registers onUnmounted; outside a component Vue only warns.
    warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    scope = effectScope();
  });

  afterEach(() => {
    scope.stop();
    warn.mockRestore();
  });

  /** Enables auto-save, installs the composable, and dirties a file-backed tab
   *  so one debounced save is pending. */
  async function pendingEdit(): Promise<void> {
    const settings = useSettingsStore();
    settings.setAutoSave(true);
    const store = useEditorStore();
    store.loadFile('original', '/tmp/note.md');
    scope.run(() => useAutoSave(store));
    store.updateContent('edited');
    await nextTick();
    expect(hasPendingSave()).toBe(true);
  }

  // Every destructive action (closing a window, switching or closing a tab,
  // opening another document) awaits flushPendingSave and then reads isDirty.
  // Returning false while the write was still in the air let those flows act on
  // stale state — e.g. the close path skipping the unsaved-changes prompt.
  it('joins the running flush instead of reporting "nothing to do"', async () => {
    let releaseWrite: () => void = () => {};
    const writeStarted = new Promise<void>((resolveStarted) => {
      vi.mocked(writeTextFile).mockImplementation(() => new Promise<void>((resolveWrite) => {
        resolveStarted();
        releaseWrite = () => resolveWrite();
      }));
    });

    await pendingEdit();

    const first = flushPendingSave();
    await writeStarted; // the write is now in flight, `pending` already drained
    const second = flushPendingSave();

    releaseWrite();
    expect(await first).toBe(true);
    expect(await second).toBe(true);
    expect(useEditorStore().isDirty).toBe(false);
  });

  it('picks up an edit made while the previous write was in flight', async () => {
    const writes: [string, string][] = [];
    let releaseFirstWrite: () => void = () => {};
    const firstWriteStarted = new Promise<void>((resolveStarted) => {
      vi.mocked(writeTextFile).mockImplementation(async (path: string | URL, content: string) => {
        writes.push([String(path), content]);
        if (writes.length === 1) {
          resolveStarted();
          await new Promise<void>((resolveWrite) => { releaseFirstWrite = () => resolveWrite(); });
        }
      });
    });

    await pendingEdit();
    const store = useEditorStore();

    const flush = flushPendingSave();
    await firstWriteStarted;

    // A keystroke lands while the first write is still open.
    store.updateContent('edited again');
    await nextTick();
    releaseFirstWrite();

    expect(await flush).toBe(true);
    expect(writes.map(([, content]) => content)).toEqual(['edited', 'edited again']);
    expect(hasPendingSave()).toBe(false);
    expect(store.isDirty).toBe(false);
  });

  // The debounce captures the ending alongside the content: by the time the
  // write fires the tab may be gone, and an auto-save must never be the thing
  // that quietly converts a Windows file to LF.
  it('auto-saves with the file own line endings', async () => {
    const writes: [string, string][] = [];
    vi.mocked(writeTextFile).mockImplementation(async (path: string | URL, content: string) => {
      writes.push([String(path), content]);
    });

    const settings = useSettingsStore();
    settings.setAutoSave(true);
    const store = useEditorStore();
    store.loadFile('a\r\nb\r\n', '/tmp/crlf.md');
    scope.run(() => useAutoSave(store));
    store.updateContent('a\nb\nc\n');
    await nextTick();

    expect(await flushPendingSave()).toBe(true);
    expect(writes).toEqual([['/tmp/crlf.md', 'a\r\nb\r\nc\r\n']]);
  });

  describe('writes started by the debounce timer', () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it('saves edits made during Save As at the new path without modifying the original', async () => {
      vi.mocked(writeTextFile).mockImplementation((path, data) => mockFs.writeTextFile(String(path), data));
      await pendingEdit();
      setMockFile('/tmp/note.md', 'original');
      vi.mocked(invoke).mockResolvedValueOnce('/tmp/copy.md').mockResolvedValueOnce(false);
      let finish!: () => void;
      const started = new Promise<void>((resolveStarted) => {
        vi.mocked(writeTextFile).mockImplementationOnce(async (path, data) => {
          resolveStarted();
          await new Promise<void>((resolve) => { finish = resolve; });
          await mockFs.writeTextFile(String(path), data);
        });
      });
      const saving = saveFileAs(useEditorStore());
      await started;
      useEditorStore().updateContent('latest copy text');
      await nextTick();
      await vi.advanceTimersByTimeAsync(1500);
      finish();
      await saving;
      await flushPendingSave();

      expect(await readTextFile('/tmp/note.md')).toBe('original');
      expect(await readTextFile('/tmp/copy.md')).toBe('latest copy text');
      expect(useEditorStore().isDirty).toBe(false);
    });

    it('resumes auto-saving the original if Save As fails', async () => {
      vi.mocked(writeTextFile).mockImplementation((path, data) => mockFs.writeTextFile(String(path), data));
      await pendingEdit();
      setMockFile('/tmp/note.md', 'original');
      vi.mocked(invoke).mockResolvedValueOnce('/tmp/copy.md').mockResolvedValueOnce(false);
      vi.mocked(writeTextFile).mockRejectedValueOnce(new Error('Disk full'));
      expect(await saveFileAs(useEditorStore())).toBe(false);
      await flushPendingSave();

      expect(useEditorStore().filePath).toBe('/tmp/note.md');
      expect(await readTextFile('/tmp/note.md')).toBe('edited');
    });

    it('joins a timed write even after its pending entry has been removed', async () => {
      let finish!: () => void;
      vi.mocked(writeTextFile).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
      await pendingEdit();
      await vi.advanceTimersByTimeAsync(1500);

      let flushed = false;
      const flush = flushPendingSave().then((saved) => { flushed = true; return saved; });
      await Promise.resolve();
      const returnedBeforeWrite = flushed;
      finish();

      expect(await flush).toBe(true);
      expect(returnedBeforeWrite).toBe(false);
      expect(hasPendingSave()).toBe(false);
    });

    it('does not mark a newer edit clean when the old timed write finishes', async () => {
      let finish!: () => void;
      vi.mocked(writeTextFile).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
      await pendingEdit();
      await vi.advanceTimersByTimeAsync(1500);
      const store = useEditorStore();
      store.updateContent('newer edit');
      await nextTick();
      finish();
      await vi.advanceTimersByTimeAsync(0);
      const newerEditIsDirty = store.isDirty;

      await flushPendingSave();
      expect(newerEditIsDirty).toBe(true);
      expect(store.isDirty).toBe(false);
    });

    it('serializes a flush behind the older timed write so the newest text wins', async () => {
      let finish!: () => void;
      const completed: string[] = [];
      vi.mocked(writeTextFile).mockImplementation(async (_path, content) => {
        if (content === 'edited') await new Promise<void>((resolve) => { finish = resolve; });
        completed.push(content);
      });
      await pendingEdit();
      await vi.advanceTimersByTimeAsync(1500);
      useEditorStore().updateContent('newest text');
      await nextTick();
      const flush = flushPendingSave();
      await Promise.resolve();
      const startedBeforeRelease = vi.mocked(writeTextFile).mock.calls.length;
      finish();
      await flush;

      expect(startedBeforeRelease).toBe(1);
      expect(completed).toEqual(['edited', 'newest text']);
      expect(useEditorStore().isDirty).toBe(false);
    });

    it('orders a manual save after the older timed write and removes its stale debounce', async () => {
      let finish!: () => void;
      const completed: string[] = [];
      vi.mocked(writeTextFile).mockImplementation(async (_path, content) => {
        if (content === 'edited') await new Promise<void>((resolve) => { finish = resolve; });
        completed.push(content);
      });
      await pendingEdit();
      await vi.advanceTimersByTimeAsync(1500);
      const store = useEditorStore();
      store.updateContent('manual edit');
      await nextTick();
      const saving = saveFile(store);
      finish();

      expect(await saving).toBe(true);
      await vi.advanceTimersByTimeAsync(1500);
      expect(completed).toEqual(['edited', 'manual edit']);
      expect(hasPendingSave()).toBe(false);
    });

    it('allows the next queued write to recover after an older write fails', async () => {
      let fail!: (reason: Error) => void;
      vi.mocked(writeTextFile)
        .mockImplementationOnce(() => new Promise<void>((_resolve, reject) => { fail = reject; }))
        .mockResolvedValueOnce();
      await pendingEdit();
      await vi.advanceTimersByTimeAsync(1500);
      useEditorStore().updateContent('retry text');
      await nextTick();
      const flush = flushPendingSave();
      fail(new Error('Temporary failure'));

      expect(await flush).toBe(true);
      expect(writeTextFile).toHaveBeenLastCalledWith('/tmp/note.md', 'retry text');
      expect(useEditorStore().isDirty).toBe(false);
    });
  });
});
