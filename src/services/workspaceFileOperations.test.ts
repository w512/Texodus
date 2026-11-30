import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { effectScope, nextTick } from 'vue';
import { flushPromises } from '@vue/test-utils';
import { readDir, readTextFile, rename, remove, stat, writeTextFile } from '@tauri-apps/plugin-fs';
import { confirm, message } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { mockFs, setMockFile } from '../mock-tauri';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { flushPendingSave, useAutoSave } from '../composables/useAutoSave';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { saveFile } from './fileService';
import type { FileTreeNode } from '../stores/workspace';
import {
  deleteWorkspaceNode,
  moveWorkspaceNode,
  renameWorkspaceNode,
  replaceWorkspaceItem,
  revealWorkspaceNode,
} from './workspaceFileOperations';

// Never render the unsaved-changes modal in tests; the flows under test use
// clean tabs, so this is only a safety net.
vi.mock('../composables/useUnsavedPrompt', () => ({
  promptUnsavedChanges: vi.fn().mockResolvedValue('discard'),
}));

function fileNode(path: string): FileTreeNode {
  return { path, name: path.split('/').pop() ?? path, kind: 'file' };
}

function dirNode(path: string): FileTreeNode {
  return { path, name: path.split('/').pop() ?? path, kind: 'directory' };
}

beforeEach(() => {
  setActivePinia(createPinia());
});

describe('replacing workspace items', () => {
  it('retains an identifiable backup if restoring the original also fails', async () => {
    setMockFile('/ws/note.md', 'important original');
    vi.mocked(rename)
      .mockImplementationOnce((from, to) => mockFs.rename(String(from), String(to)))
      .mockRejectedValueOnce(new Error('Restore denied'));
    await expect(replaceWorkspaceItem('/ws/note.md', async () => { throw new Error('Copy failed'); }))
      .rejects.toThrow(/original item is preserved at .*\.backup/);
    const backup = (await readDir('/ws')).find((entry) => entry.name.endsWith('.backup'))!;
    expect(await readTextFile(`/ws/${backup.name}`)).toBe('important original');
  });

  it('refuses to replace an open destination buffer instead of creating conflicting copies', async () => {
    setMockFile('/ws/note.md', 'original');
    useEditorStore().loadFile('original', '/ws/note.md');
    const operation = vi.fn();
    expect(await replaceWorkspaceItem('/ws/note.md', operation)).toBe(false);
    expect(operation).not.toHaveBeenCalled();
    expect(await readTextFile('/ws/note.md')).toBe('original');
  });

  it('restores the destination if the source move fails', async () => {
    setMockFile('/ws/source/note.md', 'source');
    setMockFile('/ws/target/note.md', 'important destination');
    vi.mocked(rename).mockImplementation(async (from, to) => {
      if (from === '/ws/source/note.md') throw new Error('EXDEV');
      await mockFs.rename(String(from), String(to));
    });

    await moveWorkspaceNode(fileNode('/ws/source/note.md'), '/ws/target');

    expect(await readTextFile('/ws/target/note.md')).toBe('important destination');
    expect(await readTextFile('/ws/source/note.md')).toBe('source');
    expect((await readDir('/ws/target')).map((entry) => entry.name)).toEqual(['note.md']);
  });

  it('restores the destination after a copy leaves a partial file and fails', async () => {
    setMockFile('/ws/note.md', 'original');
    await expect(replaceWorkspaceItem('/ws/note.md', async () => {
      await writeTextFile('/ws/note.md', 'partial');
      throw new Error('Disk full');
    })).rejects.toThrow('Disk full');
    expect(await readTextFile('/ws/note.md')).toBe('original');
  });

  it('keeps only the new item after a successful replacement', async () => {
    setMockFile('/ws/note.md', 'original');
    expect(await replaceWorkspaceItem('/ws/note.md', () => writeTextFile('/ws/note.md', 'new'))).toBe(true);
    expect(await readTextFile('/ws/note.md')).toBe('new');
    expect((await readDir('/ws')).map((entry) => entry.name)).toEqual(['note.md']);
  });

  it('does not mutate anything when the replacement is cancelled', async () => {
    setMockFile('/ws/note.md', 'original');
    vi.mocked(confirm).mockResolvedValueOnce(false);
    const operation = vi.fn();
    expect(await replaceWorkspaceItem('/ws/note.md', operation)).toBe(false);
    expect(operation).not.toHaveBeenCalled();
    expect(rename).not.toHaveBeenCalled();
    expect(await readTextFile('/ws/note.md')).toBe('original');
  });
});

describe('file mutations with manual writes', () => {
  it('saves through the shared document queue before renaming a dirty file', async () => {
    const store = useEditorStore();
    setMockFile('/ws/note.md', 'original');
    store.loadFile('original', '/ws/note.md');
    store.updateContent('edited');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('save');
    await renameWorkspaceNode(fileNode('/ws/note.md'), 'renamed.md');

    expect(await readTextFile('/ws/renamed.md')).toBe('edited');
    expect(store.isDirty).toBe(false);
    expect(store.filePath).toBe('/ws/renamed.md');
  });

  it('keeps the file and edits if saving before a mutation fails', async () => {
    const store = useEditorStore();
    setMockFile('/ws/note.md', 'original');
    store.loadFile('original', '/ws/note.md');
    store.updateContent('edited');
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('save');
    vi.mocked(writeTextFile).mockRejectedValueOnce(new Error('Disk full'));
    await deleteWorkspaceNode(fileNode('/ws/note.md'));

    expect(remove).not.toHaveBeenCalled();
    expect(store.content).toBe('edited');
    expect(store.isDirty).toBe(true);
    expect(await readTextFile('/ws/note.md')).toBe('original');
  });

  it.each(['file', 'directory'] as const)('waits for a manual save before deleting its %s', async (kind) => {
    const path = '/ws/folder/note.md';
    const store = useEditorStore();
    setMockFile(path, 'original');
    store.loadFile('original', path);
    store.updateContent('edited');
    let finish!: () => void;
    vi.mocked(writeTextFile).mockImplementationOnce(async (file, data) => {
      await new Promise<void>((resolve) => { finish = resolve; });
      await mockFs.writeTextFile(String(file), data);
    });
    const saving = saveFile(store);
    const deleting = deleteWorkspaceNode(kind === 'file' ? fileNode(path) : dirNode('/ws/folder'));
    await flushPromises();
    const removedBeforeSave = vi.mocked(remove).mock.calls.length > 0;
    finish();
    await Promise.all([saving, deleting]);

    expect(removedBeforeSave).toBe(false);
    await expect(stat(path)).rejects.toThrow();
    expect(store.filePath).toBeNull();
  });

  it('rejects a new manual save while the delete confirmation owns the file', async () => {
    const store = useEditorStore();
    setMockFile('/ws/note.md', 'original');
    store.loadFile('original', '/ws/note.md');
    let cancel!: (value: boolean) => void;
    const started = new Promise<void>((resolveStarted) => {
      vi.mocked(confirm).mockImplementationOnce(() => new Promise<boolean>((resolve) => {
        cancel = resolve;
        resolveStarted();
      }));
    });
    const deleting = deleteWorkspaceNode(fileNode('/ws/note.md'));
    await started;
    store.updateContent('new edit');
    const saved = await saveFile(store);
    cancel(false);
    await deleting;

    expect(saved).toBe(false);
    expect(writeTextFile).not.toHaveBeenCalled();
    expect(store.isDirty).toBe(true);
    expect(await readTextFile('/ws/note.md')).toBe('original');
  });
});

describe('file operations with pending auto-saves', () => {
  let scope: ReturnType<typeof effectScope>;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    vi.mocked(promptUnsavedChanges).mockResolvedValue('discard');
    scope = effectScope();
  });

  afterEach(async () => {
    scope.stop();
    await flushPendingSave();
    vi.clearAllTimers();
    vi.useRealTimers();
  });

  async function edit(path = '/ws/foo.md') {
    const store = useEditorStore();
    setMockFile(path, 'original');
    store.loadFile('original', path);
    useSettingsStore().setAutoSave(true);
    scope.run(() => useAutoSave(store));
    store.updateContent('edited');
    await nextTick();
    return store;
  }

  it('does not recreate a deleted file after its old debounce expires', async () => {
    await edit();
    await deleteWorkspaceNode(fileNode('/ws/foo.md'));
    await vi.advanceTimersByTimeAsync(1500);

    await expect(stat('/ws/foo.md')).rejects.toThrow();
    expect(writeTextFile).not.toHaveBeenCalled();
  });

  it('cancels pending saves for every file inside a deleted folder', async () => {
    const store = await edit('/ws/folder/a.md');
    setMockFile('/ws/folder/sub/b.md', 'original B');
    store.addTab({ filePath: '/ws/folder/sub/b.md', content: 'original B' });
    store.updateContent('edited B');
    await nextTick();
    await deleteWorkspaceNode(dirNode('/ws/folder'));
    await vi.advanceTimersByTimeAsync(1500);

    await expect(stat('/ws/folder/a.md')).rejects.toThrow();
    await expect(stat('/ws/folder/sub/b.md')).rejects.toThrow();
    expect(writeTextFile).not.toHaveBeenCalled();
  });

  it('reschedules dirty text at the renamed path without restoring the old name', async () => {
    await edit();
    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'renamed.md');
    await vi.advanceTimersByTimeAsync(1500);

    await expect(stat('/ws/foo.md')).rejects.toThrow();
    expect(await readTextFile('/ws/renamed.md')).toBe('edited');
    expect(useEditorStore().isDirty).toBe(false);
  });

  it('reschedules dirty text after moving a file to a different folder', async () => {
    await edit();
    await moveWorkspaceNode(fileNode('/ws/foo.md'), '/ws/sub');
    await vi.advanceTimersByTimeAsync(1500);

    await expect(stat('/ws/foo.md')).rejects.toThrow();
    expect(await readTextFile('/ws/sub/foo.md')).toBe('edited');
  });

  it('waits for an in-flight write before deleting its file', async () => {
    let finish!: () => void;
    vi.mocked(writeTextFile).mockImplementationOnce(async (path, data) => {
      await new Promise<void>((resolve) => { finish = resolve; });
      await mockFs.writeTextFile(String(path), data);
    });
    await edit();
    await vi.advanceTimersByTimeAsync(1500);
    const deleting = deleteWorkspaceNode(fileNode('/ws/foo.md'));
    await nextTick();
    const removedBeforeWrite = vi.mocked(remove).mock.calls.length > 0;
    finish();
    await deleting;
    await vi.advanceTimersByTimeAsync(1500);

    expect(removedBeforeWrite).toBe(false);
    await expect(stat('/ws/foo.md')).rejects.toThrow();
  });

  it('resumes the original pending edit when deletion is cancelled', async () => {
    await edit();
    vi.mocked(promptUnsavedChanges).mockResolvedValueOnce('cancel');
    await deleteWorkspaceNode(fileNode('/ws/foo.md'));
    await vi.advanceTimersByTimeAsync(1500);

    expect(remove).not.toHaveBeenCalled();
    expect(await readTextFile('/ws/foo.md')).toBe('edited');
  });

  it('resumes the original pending edit if renaming fails', async () => {
    await edit();
    vi.mocked(rename).mockRejectedValueOnce(new Error('Permission denied'));
    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'renamed.md');
    await vi.advanceTimersByTimeAsync(1500);

    expect(useEditorStore().filePath).toBe('/ws/foo.md');
    expect(await readTextFile('/ws/foo.md')).toBe('edited');
  });
});

describe('revealWorkspaceNode', () => {
  it('uses the Rust scope-checking wrapper instead of direct opener access', async () => {
    await revealWorkspaceNode(fileNode('/ws/note.md'));
    expect(invoke).toHaveBeenCalledWith('reveal_scoped_item', { path: '/ws/note.md' });
  });

  it('shows an error returned by the scoped wrapper', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('outside scope'));
    await revealWorkspaceNode(fileNode('/private/note.md'));
    expect(message).toHaveBeenCalled();
  });
});

describe('deleteWorkspaceNode — P2: resets every affected tab', () => {
  it('clears all tabs inside the deleted folder, leaving others intact', async () => {
    const store = useEditorStore();
    store.loadFile('a', '/ws/folder/a.md');                                 // active tab
    const idB = store.addTab({ content: 'b', filePath: '/ws/folder/sub/b.md' });
    const idC = store.addTab({ content: 'c', filePath: '/ws/other/c.md' });
    const idA = store.tabs.find((t) => t.filePath === '/ws/folder/a.md')!.id;

    await deleteWorkspaceNode(dirNode('/ws/folder'));

    expect(vi.mocked(remove)).toHaveBeenCalledWith('/ws/folder', { recursive: true });

    const tabA = store.tabs.find((t) => t.id === idA)!;
    const tabB = store.tabs.find((t) => t.id === idB)!;
    const tabC = store.tabs.find((t) => t.id === idC)!;

    expect(tabA.filePath).toBeNull();
    expect(tabA.content).toBe('');
    expect(tabB.filePath).toBeNull();
    expect(tabB.content).toBe('');

    // The tab outside the deleted folder is untouched.
    expect(tabC.filePath).toBe('/ws/other/c.md');
    expect(tabC.content).toBe('c');
  });
});

describe('renameWorkspaceNode — P3: case-only rename', () => {
  it('blocks a distinct existing file whose name differs only by case', async () => {
    setMockFile('/ws/foo.md', 'source');
    setMockFile('/ws/Foo.md', 'important destination');

    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'Foo.md');

    expect(rename).not.toHaveBeenCalled();
    expect(await readTextFile('/ws/Foo.md')).toBe('important destination');
    expect(message).toHaveBeenCalled();
  });

  it('allows a case-insensitive alias when the directory contains only the original entry', async () => {
    setMockFile('/ws/foo.md', 'source');
    vi.mocked(stat).mockResolvedValueOnce(await stat('/ws/foo.md'));
    vi.mocked(readDir).mockResolvedValueOnce([{ name: 'foo.md', isFile: true, isDirectory: false, isSymlink: false }]);

    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'Foo.md');

    expect(rename).toHaveBeenCalledWith('/ws/foo.md', '/ws/Foo.md');
    expect(message).not.toHaveBeenCalled();
  });

  it('stops safely if the destination check fails with a permission error', async () => {
    setMockFile('/ws/foo.md', 'source');
    vi.mocked(stat).mockRejectedValueOnce(new Error('Permission denied'));

    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'bar.md');

    expect(rename).not.toHaveBeenCalled();
    expect(message).toHaveBeenCalled();
  });

  it('proceeds with a case-only rename instead of reporting a conflict', async () => {
    setMockFile('/ws/foo.md', 'x');

    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'Foo.md');

    expect(vi.mocked(rename)).toHaveBeenCalledWith('/ws/foo.md', '/ws/Foo.md');
    expect(vi.mocked(message)).not.toHaveBeenCalled();
  });

  it('still blocks a rename onto a different existing file', async () => {
    setMockFile('/ws/foo.md', 'x');
    setMockFile('/ws/bar.md', 'y');

    await renameWorkspaceNode(fileNode('/ws/foo.md'), 'bar.md');

    expect(vi.mocked(rename)).not.toHaveBeenCalled();
    expect(vi.mocked(message)).toHaveBeenCalled();
  });
});
