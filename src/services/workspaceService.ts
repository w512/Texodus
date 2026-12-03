import { open } from '@tauri-apps/plugin-dialog';
import { readDir } from '@tauri-apps/plugin-fs';
import { type FileTreeNode, restoredWorkspaceUi, useWorkspaceStore } from '../stores/workspace';
import { useSettingsStore } from '../stores/settings';
import { findNode } from '../utils/workspaceTree';
import { dirname, normalizePath, resolveLocalPath } from '../utils/path';
import { isSupportedDocument } from '../utils/documentExtensions';

const IGNORED_DIRECTORIES = new Set(['.git', '.obsidian', 'node_modules', 'dist', 'target']);

export async function selectWorkspaceFolder(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: true,
    // The dialog plugin extends the runtime fs scope with the picked folder;
    // `recursive` makes that grant cover subdirectories too. remove/rename/
    // mkdir have NO static scope in capabilities/default.json — sidebar file
    // ops anywhere inside the workspace depend on this recursive grant
    // (persisted across restarts by tauri-plugin-persisted-scope).
    recursive: true,
  });

  return typeof selected === 'string' ? selected : null;
}

export async function loadWorkspaceTree(rootPath: string): Promise<FileTreeNode[]> {
  return await readDirectoryNodes(rootPath);
}

/**
 * Eagerly reads the whole workspace and returns a flat list of every visible
 * file. Used by Quick Open, whose search must cover directories the sidebar
 * hasn't lazily expanded yet. Applies the same extension/ignore filters as
 * the sidebar tree; `seen` guards against symlink cycles. Unreadable
 * subdirectories are skipped rather than failing the whole scan.
 */
export async function listWorkspaceFilesRecursively(rootPath: string): Promise<FileTreeNode[]> {
  const files: FileTreeNode[] = [];
  const seen = new Set<string>([normalizePath(rootPath)]);

  async function walk(directoryPath: string): Promise<void> {
    const nodes = await readDirectoryNodes(directoryPath);
    for (const node of nodes) {
      if (node.kind === 'file') {
        files.push(node);
        continue;
      }
      const key = normalizePath(node.path);
      if (seen.has(key)) continue;
      seen.add(key);
      try {
        await walk(node.path);
      } catch {
        // Permission denied or the directory vanished mid-scan — skip it.
      }
    }
  }

  await walk(rootPath);
  return files;
}

export async function openWorkspaceFolder(): Promise<void> {
  const selected = await selectWorkspaceFolder();
  if (!selected) return;

  useSettingsStore().setLastWorkspacePath(selected);
  await refreshWorkspaceTree(selected);
}

export async function openRememberedWorkspaceFolder(silent = false): Promise<void> {
  const rememberedPath = useSettingsStore().lastWorkspacePath;
  if (!rememberedPath) return;

  await refreshWorkspaceTree(rememberedPath, { silent });
}

export async function loadWorkspaceDirectoryChildren(directoryPath: string): Promise<void> {
  const workspaceStore = useWorkspaceStore();
  const node = findNode(workspaceStore.tree, directoryPath);
  if (node?.kind === 'directory' && node.children !== undefined) return;

  try {
    const children = await readDirectoryNodes(directoryPath);
    workspaceStore.setDirectoryChildren(directoryPath, children);
  } catch (e) {
    workspaceStore.setError(e instanceof Error ? e.message : String(e));
  }
}

/**
 * Reads the root and every expanded directory into one finished tree, without
 * touching the store.
 *
 * Directories are read in waves, each wave in parallel: a directory can only
 * be found once its parent has been read, so the first wave is the expanded
 * folders at the root, the next the ones inside them, and so on. A folder in
 * `expandedPaths` that the fresh listing no longer reaches (deleted, moved,
 * inside a collapsed parent) is never read.
 *
 * `expandedPaths` is asked again for every wave, so a folder the user opens
 * while the earlier ones are still loading is picked up too — the caller
 * commits right after this resolves, with nothing in between that could miss
 * it. A directory that fails to read stays unloaded; the last error is
 * returned and the rest of the tree is unaffected.
 */
async function loadTreeWithExpandedDirectories(
  rootPath: string,
  expandedPaths: () => readonly string[],
): Promise<{ tree: FileTreeNode[]; error: string | null }> {
  const tree = await loadWorkspaceTree(rootPath);
  const attempted = new Set<string>();
  let error: string | null = null;

  for (;;) {
    const wave = expandedPaths()
      .filter((path) => !attempted.has(path))
      .map((path) => findNode(tree, path))
      .filter((node): node is FileTreeNode => node?.kind === 'directory' && node.children === undefined);
    if (wave.length === 0) return { tree, error };

    for (const node of wave) attempted.add(node.path);
    await Promise.all(wave.map(async (node) => {
      try {
        node.children = await readDirectoryNodes(node.path);
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
    }));
  }
}

// Refreshes are not serialised: a file operation, the fs watcher and the
// refresh button can each start one while another is still reading. Only the
// newest may commit, or a slow older read would overwrite a newer result.
let latestRefresh = 0;

/**
 * Re-reads the workspace root plus every expanded directory.
 *
 * The new tree is built completely before it reaches the store, and replaces
 * the old one in a single step. Committing the root first and filling the
 * expanded folders in afterwards leaves the tree collapsed for as long as those
 * reads take: the sidebar shrinks, its scroll position is clamped and does not
 * come back.
 *
 * `silent` swallows the error instead of surfacing it in the sidebar (startup
 * restore of a folder that may be gone). `background` is a refresh nobody asked
 * for — the fs watcher's — and is silent too: the sidebar shows `error`
 * *instead of* the tree, so a folder renamed outside the app would otherwise
 * swap the whole tree for a red message. It also skips the `isLoading` flag: it
 * must not blank the tree behind "Loading files…" (`Sidebar.vue`) or disable
 * the header buttons, and must not clear the flag out from under a concurrent
 * user-initiated refresh.
 */
export async function refreshWorkspaceTree(
  rootPath?: string,
  options: { silent?: boolean; background?: boolean } = {},
): Promise<boolean> {
  const workspaceStore = useWorkspaceStore();
  const path = rootPath ?? workspaceStore.rootPath;
  if (!path) return false;

  const ticket = ++latestRefresh;
  const showLoading = !options.background;
  const silent = options.silent || options.background;
  if (showLoading) workspaceStore.setLoading(true);
  workspaceStore.setError(null);
  try {
    // fs + asset scope for the workspace tree come from the folder-pick
    // dialog (recursive grant) and persist across restarts via
    // tauri-plugin-persisted-scope — no explicit grant needed here.
    //
    // Refreshing the open workspace keeps its folders as the user has them;
    // a different one opens the way it was left last time.
    const sameWorkspace = workspaceStore.rootPath === path;
    const restoredPaths = sameWorkspace ? [] : restoredWorkspaceUi(path).expandedPaths;
    const { tree, error } = await loadTreeWithExpandedDirectories(
      path,
      () => (sameWorkspace ? workspaceStore.expandedPaths : restoredPaths),
    );
    // A newer refresh started while this one was reading; its result stands.
    if (ticket !== latestRefresh) return true;

    workspaceStore.setWorkspace(path, tree);
    if (error && !silent) workspaceStore.setError(error);
    return true;
  } catch (e) {
    if (!silent) {
      workspaceStore.setError(e instanceof Error ? e.message : String(e));
    }
    return false;
  } finally {
    if (showLoading) workspaceStore.setLoading(false);
  }
}

export async function refreshWorkspaceTreeIfPathInside(filePath: string): Promise<void> {
  const workspaceStore = useWorkspaceStore();
  if (!workspaceStore.rootPath) return;
  if (!isPathInsideWorkspace(filePath, workspaceStore.rootPath)) return;

  await refreshWorkspaceTree(workspaceStore.rootPath);
  await expandAndLoadParentDirectories(filePath, workspaceStore.rootPath);
  workspaceStore.setSelectedPath(filePath);
}

export async function expandAndLoadParentDirectories(filePath: string, rootPath: string): Promise<void> {
  const workspaceStore = useWorkspaceStore();
  const parentDirs = getParentDirectoriesInsideWorkspace(filePath, rootPath);

  for (const dir of parentDirs) {
    workspaceStore.expandPath(dir);
    await loadWorkspaceDirectoryChildren(dir);
  }
}

function getParentDirectoriesInsideWorkspace(filePath: string, rootPath: string): string[] {
  const normalizedRoot = normalizePath(rootPath);
  const dirs: string[] = [];
  let current = normalizePath(dirname(filePath));

  while (current && current !== normalizedRoot && isPathInsideWorkspace(current, rootPath)) {
    dirs.unshift(current);
    const parent = normalizePath(dirname(current));
    if (parent === current) break;
    current = parent;
  }

  dirs.unshift(normalizedRoot);
  return dirs;
}

function isPathInsideWorkspace(path: string, rootPath: string): boolean {
  const normalizedPath = normalizePath(path);
  const normalizedRoot = normalizePath(rootPath);
  return normalizedPath === normalizedRoot || normalizedPath.startsWith(`${normalizedRoot}/`);
}

async function readDirectoryNodes(directoryPath: string): Promise<FileTreeNode[]> {
  const entries = await readDir(directoryPath);
  const nodes: FileTreeNode[] = [];

  for (const entry of entries) {
    const path = resolveLocalPath(directoryPath, entry.name);

    if (entry.isDirectory) {
      // Hidden/config/build folders can be huge or forbidden by Tauri scopes
      // (for example Obsidian's `.obsidian`). They are not useful for the
      // Markdown workspace tree, so skip them in the MVP.
      if (entry.name.startsWith('.') || IGNORED_DIRECTORIES.has(entry.name)) continue;

      // Lazy loading: do not recurse here. Children are loaded only when the
      // user expands this directory in the Sidebar.
      nodes.push({ name: entry.name, path, kind: 'directory' });
      continue;
    }

    if (entry.isFile && isSupportedDocument(entry.name)) {
      nodes.push({ name: entry.name, path, kind: 'file' });
    }
  }

  return sortTree(nodes);
}

function sortTree(nodes: FileTreeNode[]): FileTreeNode[] {
  return [...nodes].sort((a, b) => {
    if (a.kind !== b.kind) return a.kind === 'directory' ? -1 : 1;
    return a.name.localeCompare(b.name, undefined, { sensitivity: 'base' });
  });
}
