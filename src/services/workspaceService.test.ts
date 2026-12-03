import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';

import { readDir, type DirEntry } from '@tauri-apps/plugin-fs';
import {
  loadWorkspaceTree,
  loadWorkspaceDirectoryChildren,
  refreshWorkspaceTree,
  refreshWorkspaceTreeIfPathInside,
  expandAndLoadParentDirectories,
  openRememberedWorkspaceFolder,
} from './workspaceService';
import { useWorkspaceStore, WORKSPACE_UI_STORAGE_KEY } from '../stores/workspace';
import { useSettingsStore } from '../stores/settings';

const mockedReadDir = vi.mocked(readDir);

function entry(name: string, isDirectory: boolean): DirEntry {
  return { name, isDirectory, isFile: !isDirectory, isSymlink: false };
}

beforeEach(() => {
  localStorage.clear();
  setActivePinia(createPinia());
});

describe('loadWorkspaceTree', () => {
  it('builds a sorted tree with directories first', async () => {
    mockedReadDir.mockResolvedValue([
      entry('z.md', false),
      entry('docs', true),
      entry('a.md', false),
    ]);
    const tree = await loadWorkspaceTree('/root');
    expect(tree).toHaveLength(3);
    // directories come first, then files alphabetically
    expect(tree[0].name).toBe('docs');
    expect(tree[0].kind).toBe('directory');
    expect(tree[1].name).toBe('a.md');
    expect(tree[2].name).toBe('z.md');
  });

  it('filters to md, markdown, txt extensions only', async () => {
    mockedReadDir.mockResolvedValue([
      entry('note.md', false),
      entry('note.MARKDOWN', false),
      entry('readme.txt', false),
      entry('image.png', false),
      entry('script.js', false),
    ]);
    const tree = await loadWorkspaceTree('/root');
    expect(tree).toHaveLength(3);
    expect(tree.map((n) => n.name).sort()).toEqual(['note.MARKDOWN', 'note.md', 'readme.txt']);
  });

  it('skips hidden and ignored directories', async () => {
    mockedReadDir.mockResolvedValue([
      entry('.hidden', true),
      entry('.git', true),
      entry('node_modules', true),
      entry('docs', true),
    ]);
    const tree = await loadWorkspaceTree('/root');
    expect(tree).toHaveLength(1);
    expect(tree[0].name).toBe('docs');
  });

  it('creates directory nodes without children (lazy loading)', async () => {
    mockedReadDir.mockResolvedValue([entry('docs', true)]);
    const tree = await loadWorkspaceTree('/root');
    expect(tree[0].children).toBeUndefined();
  });

  it('uses forward-slash paths via resolveLocalPath', async () => {
    mockedReadDir.mockResolvedValue([entry('a.md', false)]);
    const tree = await loadWorkspaceTree('/root');
    expect(tree[0].path).toBe('/root/a.md');
  });
});

describe('remembered workspace restore', () => {
  it('quietly restores the tree, expanded directories, and selection', async () => {
    useSettingsStore().setLastWorkspacePath('/root');
    localStorage.setItem(WORKSPACE_UI_STORAGE_KEY, JSON.stringify({
      rootPath: '/root',
      expandedPaths: ['/root', '/root/docs', '/root/docs/sub'],
      selectedPath: '/root/docs/sub/note.md',
    }));
    mockedReadDir.mockImplementation(async (path) => {
      if (path === '/root') return [entry('docs', true)];
      if (path === '/root/docs') return [entry('sub', true)];
      if (path === '/root/docs/sub') return [entry('note.md', false)];
      return [];
    });

    await openRememberedWorkspaceFolder(true);

    const store = useWorkspaceStore();
    expect(store.rootPath).toBe('/root');
    expect(store.expandedPaths).toEqual(['/root', '/root/docs', '/root/docs/sub']);
    expect(store.selectedPath).toBe('/root/docs/sub/note.md');
    expect(store.tree[0].children?.[0].children?.[0].name).toBe('note.md');
  });

  it('leaves the sidebar empty without a startup error when restore fails', async () => {
    useSettingsStore().setLastWorkspacePath('/missing');
    mockedReadDir.mockRejectedValue(new Error('Folder not found'));

    await openRememberedWorkspaceFolder(true);

    const store = useWorkspaceStore();
    expect(store.rootPath).toBeNull();
    expect(store.error).toBeNull();
    expect(store.isLoading).toBe(false);
  });
});

describe('loadWorkspaceDirectoryChildren', () => {
  it('sets children on the directory node in the store', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', [
      { name: 'root', path: '/root', kind: 'directory', children: [
        { name: 'docs', path: '/root/docs', kind: 'directory' },
      ]},
    ]);
    mockedReadDir.mockResolvedValue([entry('b.md', false)]);
    await loadWorkspaceDirectoryChildren('/root/docs');
    const node = store.tree[0].children![0];
    expect(node.children).toHaveLength(1);
    expect(node.children![0].name).toBe('b.md');
  });

  it('does not reload if children are already loaded', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', [
      { name: 'root', path: '/root', kind: 'directory', children: [
        { name: 'docs', path: '/root/docs', kind: 'directory', children: [
          { name: 'existing.md', path: '/root/docs/existing.md', kind: 'file' },
        ]},
      ]},
    ]);
    await loadWorkspaceDirectoryChildren('/root/docs');
    expect(mockedReadDir).not.toHaveBeenCalled();
  });

  it('sets error on store when readDir throws', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', [
      { name: 'root', path: '/root', kind: 'directory', children: [
        { name: 'docs', path: '/root/docs', kind: 'directory' },
      ]},
    ]);
    mockedReadDir.mockRejectedValue(new Error('Permission denied'));
    await loadWorkspaceDirectoryChildren('/root/docs');
    expect(store.error).toBe('Permission denied');
  });
});

describe('refreshWorkspaceTree', () => {
  it('loads tree, sets workspace, and clears loading', async () => {
    mockedReadDir.mockResolvedValue([entry('a.md', false)]);
    await refreshWorkspaceTree('/root');
    const store = useWorkspaceStore();
    expect(store.rootPath).toBe('/root');
    expect(store.tree).toHaveLength(1);
    expect(store.isLoading).toBe(false);
    expect(store.error).toBeNull();
  });

  it('sets error and clears loading on failure', async () => {
    mockedReadDir.mockRejectedValue(new Error('Access denied'));
    await refreshWorkspaceTree('/root');
    const store = useWorkspaceStore();
    expect(store.error).toBe('Access denied');
    expect(store.isLoading).toBe(false);
  });

  it('does nothing without a rootPath argument or store rootPath', async () => {
    await refreshWorkspaceTree();
    expect(mockedReadDir).not.toHaveBeenCalled();
  });

  it('raises the loading flag while a foreground refresh is in flight', async () => {
    const store = useWorkspaceStore();
    let release: (() => void) | undefined;
    mockedReadDir.mockReturnValue(new Promise((resolve) => {
      release = () => resolve([entry('a.md', false)]);
    }));

    const pending = refreshWorkspaceTree('/root');
    expect(store.isLoading).toBe(true);
    release!();
    await pending;
    expect(store.isLoading).toBe(false);
  });

  it('never raises the loading flag for a background refresh', async () => {
    const store = useWorkspaceStore();
    let release: (() => void) | undefined;
    mockedReadDir.mockReturnValue(new Promise((resolve) => {
      release = () => resolve([entry('a.md', false)]);
    }));

    const pending = refreshWorkspaceTree('/root', { background: true });
    expect(store.isLoading).toBe(false);
    release!();
    await pending;
    expect(store.isLoading).toBe(false);
    expect(store.tree).toHaveLength(1);
  });

  it('leaves a concurrent foreground refresh loading when a background one finishes', async () => {
    const store = useWorkspaceStore();
    store.setLoading(true);
    mockedReadDir.mockResolvedValue([entry('a.md', false)]);

    await refreshWorkspaceTree('/root', { background: true });

    expect(store.isLoading).toBe(true);
  });
});

describe('refreshWorkspaceTreeIfPathInside', () => {
  it('refreshes when path is inside the workspace root', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', [
      { name: 'root', path: '/root', kind: 'directory', children: [
        { name: 'a.md', path: '/root/a.md', kind: 'file' },
      ]},
    ]);
    mockedReadDir.mockResolvedValue([]);
    await refreshWorkspaceTreeIfPathInside('/root/docs/new.md');
    expect(store.selectedPath).toBe('/root/docs/new.md');
  });

  it('does nothing when path is outside the workspace', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', []);
    mockedReadDir.mockResolvedValue([]);
    await refreshWorkspaceTreeIfPathInside('/other/file.md');
    expect(mockedReadDir).not.toHaveBeenCalled();
  });

  it('does nothing when no workspace is open', async () => {
    await refreshWorkspaceTreeIfPathInside('/anywhere/file.md');
    expect(mockedReadDir).not.toHaveBeenCalled();
  });
});

describe('expandAndLoadParentDirectories', () => {
  it('expands all parent directories from root to the file parent', async () => {
    const store = useWorkspaceStore();
    store.setWorkspace('/root', [
      { name: 'root', path: '/root', kind: 'directory', children: [
        { name: 'docs', path: '/root/docs', kind: 'directory', children: [
          { name: 'sub', path: '/root/docs/sub', kind: 'directory' },
        ]},
      ]},
    ]);
    mockedReadDir.mockResolvedValue([]);
    await expandAndLoadParentDirectories('/root/docs/sub/file.md', '/root');
    expect(store.expandedPaths).toContain('/root');
    expect(store.expandedPaths).toContain('/root/docs');
    expect(store.expandedPaths).toContain('/root/docs/sub');
  });
});
// The sidebar renders whatever the store holds at any moment. Swapping in a
// root-only tree and filling the expanded folders in afterwards shows the tree
// collapsed for as long as those reads take: the content shrinks, the scroll
// position is clamped and never comes back. A refresh has to commit once, with
// the expanded folders already read.
describe('refreshing a workspace that is already open', () => {
  const tree: Record<string, DirEntry[]> = {
    '/root': [entry('docs', true), entry('notes', true), entry('a.md', false)],
    '/root/docs': [entry('guide', true), entry('b.md', false)],
    '/root/docs/guide': [entry('c.md', false)],
    '/root/notes': [entry('d.md', false)],
  };

  /** `/root`, `/root/docs`, `/root/docs/guide` and `/root/notes` open. */
  async function openWorkspace() {
    mockedReadDir.mockImplementation(async (path) => tree[path as string] ?? []);
    const store = useWorkspaceStore();
    await refreshWorkspaceTree('/root');
    for (const dir of ['/root/docs', '/root/docs/guide', '/root/notes']) store.expandPath(dir);
    await refreshWorkspaceTree('/root');
    return store;
  }

  /** Expanded directories whose contents the store tree does not hold. */
  function unloadedExpanded(store: ReturnType<typeof useWorkspaceStore>): string[] {
    const missing: string[] = [];
    const walk = (nodes: typeof store.tree) => {
      for (const node of nodes) {
        if (node.kind !== 'directory' || !store.expandedPaths.includes(node.path)) continue;
        if (node.children === undefined) missing.push(node.path);
        else walk(node.children);
      }
    };
    walk(store.tree);
    return missing;
  }

  it('never shows an expanded folder before its contents are in the tree', async () => {
    const store = await openWorkspace();
    expect(unloadedExpanded(store)).toEqual([]);

    const seen: string[][] = [];
    store.$subscribe(() => seen.push(unloadedExpanded(store)), { flush: 'sync' });
    await refreshWorkspaceTree('/root', { background: true });

    expect(seen.length).toBeGreaterThan(0);
    expect(seen.filter((missing) => missing.length > 0)).toEqual([]);
    expect(store.tree[0].children?.map((n) => n.name)).toEqual(['guide', 'b.md']);
  });

  function deferred<T>() {
    let resolve!: (value: T) => void;
    let reject!: (error: unknown) => void;
    const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
    return { promise, resolve, reject };
  }

  it('reads the expanded folders of one level in parallel', async () => {
    const store = await openWorkspace();
    const docs = deferred<DirEntry[]>();
    const notes = deferred<DirEntry[]>();
    mockedReadDir.mockClear();
    mockedReadDir.mockImplementation(async (path) => {
      if (path === '/root/docs') return docs.promise;
      if (path === '/root/notes') return notes.promise;
      return tree[path as string] ?? [];
    });

    const refreshing = refreshWorkspaceTree('/root', { background: true });
    // Neither read has finished, yet both have started.
    await vi.waitFor(() => {
      expect(mockedReadDir).toHaveBeenCalledWith('/root/docs');
      expect(mockedReadDir).toHaveBeenCalledWith('/root/notes');
    });
    docs.resolve(tree['/root/docs']);
    notes.resolve(tree['/root/notes']);
    await refreshing;

    expect(unloadedExpanded(store)).toEqual([]);
  });

  it('keeps the old tree on screen until the new one is complete', async () => {
    const store = await openWorkspace();
    const before = store.tree;
    const docs = deferred<DirEntry[]>();
    mockedReadDir.mockClear(); // so the wait below sees only this refresh's reads
    mockedReadDir.mockImplementation(async (path) =>
      path === '/root/docs' ? docs.promise : (tree[path as string] ?? []));

    const refreshing = refreshWorkspaceTree('/root', { background: true });
    await vi.waitFor(() => expect(mockedReadDir).toHaveBeenCalledWith('/root/docs'));

    expect(store.tree).toBe(before); // nothing committed while a read is open
    docs.resolve(tree['/root/docs']);
    await refreshing;
    expect(store.tree).not.toBe(before);
  });

  it('picks up a folder the user opens while the refresh is still reading', async () => {
    const store = await openWorkspace();
    store.toggleExpanded('/root/notes'); // collapse it: not part of the refresh yet
    const docs = deferred<DirEntry[]>();
    mockedReadDir.mockClear();
    mockedReadDir.mockImplementation(async (path) =>
      path === '/root/docs' ? docs.promise : (tree[path as string] ?? []));

    const refreshing = refreshWorkspaceTree('/root', { background: true });
    await vi.waitFor(() => expect(mockedReadDir).toHaveBeenCalledWith('/root/docs'));
    store.expandPath('/root/notes'); // the user opens it mid-refresh
    docs.resolve(tree['/root/docs']);
    await refreshing;

    expect(unloadedExpanded(store)).toEqual([]);
    const notes = store.tree.find((node) => node.name === 'notes');
    expect(notes?.children?.map((node) => node.name)).toEqual(['d.md']);
  });

  it('does not let a slower, older refresh overwrite a newer one', async () => {
    const store = await openWorkspace();
    const slow = deferred<DirEntry[]>();
    let rootReads = 0;
    mockedReadDir.mockImplementation(async (path) => {
      if (path !== '/root') return tree[path as string] ?? [];
      // The first read is slow and sees the folder as it was; the second sees a new file.
      return ++rootReads === 1 ? slow.promise : [...tree['/root'], entry('new.md', false)];
    });

    const older = refreshWorkspaceTree('/root', { background: true });
    await vi.waitFor(() => expect(rootReads).toBe(1));
    await refreshWorkspaceTree('/root', { background: true });
    expect(store.tree.map((node) => node.name)).toContain('new.md');

    slow.resolve(tree['/root']);
    await older;

    expect(store.tree.map((node) => node.name)).toContain('new.md');
  });

  it('does not read folders the fresh listing no longer contains', async () => {
    const store = await openWorkspace();
    store.expandPath('/root/vanished'); // deleted outside the app
    mockedReadDir.mockClear();

    await refreshWorkspaceTree('/root', { background: true });

    expect(mockedReadDir).not.toHaveBeenCalledWith('/root/vanished');
    expect(store.error).toBeNull();
  });

  it('does not read a folder whose parent is collapsed', async () => {
    const store = await openWorkspace();
    store.toggleExpanded('/root/docs'); // collapsed, but /root/docs/guide stays in the set
    mockedReadDir.mockClear();

    await refreshWorkspaceTree('/root', { background: true });

    expect(mockedReadDir).not.toHaveBeenCalledWith('/root/docs');
    expect(mockedReadDir).not.toHaveBeenCalledWith('/root/docs/guide');
  });

  it('loads the rest of the tree when one folder cannot be read, and says why', async () => {
    const store = await openWorkspace();
    mockedReadDir.mockImplementation(async (path) => {
      if (path === '/root/docs') throw new Error('Permission denied');
      return tree[path as string] ?? [];
    });

    await refreshWorkspaceTree('/root');

    const find = (name: string) => store.tree.find((node) => node.name === name);
    expect(find('notes')?.children?.map((node) => node.name)).toEqual(['d.md']);
    expect(find('docs')?.children).toBeUndefined();
    expect(store.error).toBe('Permission denied');
  });

  it('keeps that error out of the sidebar for a silent refresh', async () => {
    const store = await openWorkspace();
    mockedReadDir.mockImplementation(async (path) => {
      if (path === '/root/docs') throw new Error('Permission denied');
      return tree[path as string] ?? [];
    });

    await refreshWorkspaceTree('/root', { silent: true });

    expect(store.error).toBeNull();
  });

  // The sidebar shows `error` *instead of* the tree. A refresh nobody asked for
  // — the fs watcher's — must not be able to do that: renaming the folder
  // outside the app used to swap the whole tree for a red message until the
  // user pressed refresh themselves.
  describe('a background refresh that fails', () => {
    it('leaves the tree on screen and raises no error when the root cannot be read', async () => {
      const store = await openWorkspace();
      const before = store.tree;
      mockedReadDir.mockRejectedValue(new Error('No such file or directory'));

      const ok = await refreshWorkspaceTree('/root', { background: true });

      expect(ok).toBe(false);
      expect(store.error).toBeNull();
      expect(store.tree).toBe(before);
    });

    it('raises no error when only a folder cannot be read, and still updates the rest', async () => {
      const store = await openWorkspace();
      mockedReadDir.mockImplementation(async (path) => {
        if (path === '/root/docs') throw new Error('Permission denied');
        if (path === '/root') return [...tree['/root'], entry('fresh.md', false)];
        return tree[path as string] ?? [];
      });

      await refreshWorkspaceTree('/root', { background: true });

      expect(store.error).toBeNull();
      expect(store.tree.map((node) => node.name)).toContain('fresh.md');
    });

    it('is still reported when the user asked for the refresh', async () => {
      const store = await openWorkspace();
      mockedReadDir.mockRejectedValue(new Error('No such file or directory'));

      await refreshWorkspaceTree('/root');

      expect(store.error).toBe('No such file or directory');
    });
  });

  it('opens a different workspace with its remembered folders already read', async () => {
    const store = await openWorkspace();
    localStorage.setItem(WORKSPACE_UI_STORAGE_KEY, JSON.stringify({
      rootPath: '/other',
      expandedPaths: ['/other', '/other/deep'],
      selectedPath: null,
    }));
    mockedReadDir.mockImplementation(async (path) => {
      if (path === '/other') return [entry('deep', true)];
      if (path === '/other/deep') return [entry('x.md', false)];
      return [];
    });

    const seen: string[][] = [];
    store.$subscribe(() => seen.push(unloadedExpanded(store)), { flush: 'sync' });
    await refreshWorkspaceTree('/other');

    expect(store.rootPath).toBe('/other');
    expect(seen.filter((missing) => missing.length > 0)).toEqual([]);
    expect(store.tree[0].children?.[0].name).toBe('x.md');
  });
});
