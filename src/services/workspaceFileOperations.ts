import { mkdir, readDir, remove, rename, stat, writeTextFile } from '@tauri-apps/plugin-fs';
import { confirm, message } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { useEditorStore } from '../stores/editor';
import { type FileTreeNode, useWorkspaceStore } from '../stores/workspace';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import { basename, dirname, isSameOrInside, normalizePath, resolveLocalPath } from '../utils/path';
import { expandAndLoadParentDirectories, refreshWorkspaceTree } from './workspaceService';
import { updateWindowTitle } from './fileService';
import { showToast } from '../utils/toast';
import { applyLineEnding } from '../utils/lineEndings';
import { markFileWritten } from '../utils/writeSuppression';
import { withAutoSavePaused } from '../composables/useAutoSave';
import { isMissingFileError } from './recentFilesService';

async function ensurePathDoesNotExist(path: string, ignorePath?: string): Promise<boolean> {
  try {
    await stat(path);
    if (ignorePath && normalizePath(path).toLowerCase() === normalizePath(ignorePath).toLowerCase()) {
      // stat alone cannot distinguish a case-insensitive alias from a distinct
      // existing entry on Linux/case-sensitive APFS. The directory preserves
      // actual names on both: only allow an alias when no target entry exists.
      const entries = await readDir(dirname(path));
      if (entries.some((entry) => entry.name === basename(ignorePath))
        && !entries.some((entry) => entry.name === basename(path))) return true;
    }
    await message(`A file or folder already exists at:\n${path}`, { title: 'Already exists', kind: 'warning' });
    return false;
  } catch (e) {
    if (isMissingFileError(e)) return true;
    await message(`Failed to check destination: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
    return false;
  }
}

/**
 * When something already exists at `path`, asks the user whether to replace
 * it and — on confirm — removes it. Returns false when the user declined;
 * true when the path is free (or was just freed). Exported for the sidebar
 * drop-copy flow in App.vue, which shares the same overwrite semantics.
 */
export async function confirmReplaceExisting(path: string): Promise<boolean> {
  try {
    const info = await stat(path);
    const ok = await confirm(`Replace existing ${info.isDirectory ? 'folder' : 'file'} at:\n${path}?`, {
      title: 'Replace existing item',
      kind: 'warning',
      okLabel: 'Replace',
      cancelLabel: 'Cancel',
    });
    if (!ok) return false;
    await remove(path, { recursive: info.isDirectory });
    return true;
  } catch {
    return true;
  }
}

function targetDirectory(node: FileTreeNode): string {
  return node.kind === 'directory' ? node.path : dirname(node.path);
}

async function confirmCurrentDocumentIfAffected(path: string): Promise<boolean> {
  const editorStore = useEditorStore();
  const affectedDirtyTabs = editorStore.tabs.filter(
    (tab) => tab.filePath && isSameOrInside(tab.filePath, path) && tab.isDirty,
  );
  if (affectedDirtyTabs.length === 0) return true;

  for (const tab of affectedDirtyTabs) {
    editorStore.setActiveTab(tab.id);
    const choice = await promptUnsavedChanges();
    if (choice === 'cancel') return false;
    if (choice === 'save') {
      const data = applyLineEnding(tab.content, tab.lineEnding);
      await writeTextFile(tab.filePath!, data);
      markFileWritten(tab.filePath!, data);
      editorStore.setTabDirty(tab.id, false);
    }
  }
  return true;
}

function replaceOpenDocumentPathPrefix(oldPath: string, newPath: string): void {
  const editorStore = useEditorStore();
  const oldNormalized = normalizePath(oldPath);
  const newNormalized = normalizePath(newPath);
  const oldPrefix = `${oldNormalized}/`;

  for (const tab of editorStore.tabs) {
    if (!tab.filePath) continue;
    const normalized = normalizePath(tab.filePath);
    if (normalized === oldNormalized) {
      tab.filePath = newPath;
    } else if (normalized.startsWith(oldPrefix)) {
      tab.filePath = newNormalized + normalized.slice(oldNormalized.length);
    }
  }
}

async function refreshAndReveal(path: string): Promise<void> {
  const workspaceStore = useWorkspaceStore();
  if (!workspaceStore.rootPath) return;
  await refreshWorkspaceTree(workspaceStore.rootPath);
  await expandAndLoadParentDirectories(path, workspaceStore.rootPath);
  workspaceStore.setSelectedPath(path);
}

export async function createWorkspaceFile(node: FileTreeNode, name: string): Promise<void> {
  const dir = targetDirectory(node);
  if (!name) return;

  const path = resolveLocalPath(dir, name);
  if (!(await ensurePathDoesNotExist(path))) return;

  try {
    await writeTextFile(path, '');
    await refreshAndReveal(path);
  } catch (e) {
    await message(`Failed to create file: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
  }
}

export async function createWorkspaceFolder(node: FileTreeNode, name: string): Promise<void> {
  const dir = targetDirectory(node);
  if (!name) return;

  const path = resolveLocalPath(dir, name);
  if (!(await ensurePathDoesNotExist(path))) return;

  try {
    await mkdir(path);
    await refreshAndReveal(path);
  } catch (e) {
    await message(`Failed to create folder: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
  }
}

export async function renameWorkspaceNode(node: FileTreeNode, nextName: string): Promise<void> {
  await withAutoSavePaused(node.path, async () => {
    if (!(await confirmCurrentDocumentIfAffected(node.path))) return;
    if (!nextName || nextName === node.name) return;

    const nextPath = resolveLocalPath(dirname(node.path), nextName);
    if (!(await ensurePathDoesNotExist(nextPath, node.path))) return;

    try {
      await rename(node.path, nextPath);
      useWorkspaceStore().replaceExpandedPathPrefix(node.path, nextPath);
      replaceOpenDocumentPathPrefix(node.path, nextPath);
      await updateWindowTitle(useEditorStore());
      await refreshAndReveal(nextPath);
    } catch (e) {
      await message(`Failed to rename: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
    }
  });
}

export async function moveWorkspaceNode(source: FileTreeNode, targetDirectoryPath: string): Promise<void> {
  await withAutoSavePaused(source.path, async () => {
    if (source.path === targetDirectoryPath || isSameOrInside(targetDirectoryPath, source.path)) {
      await message('Cannot move a folder into itself or one of its subfolders.', { title: 'Invalid move', kind: 'warning' });
      return;
    }

    const currentParent = dirname(source.path);
    if (normalizePath(currentParent) === normalizePath(targetDirectoryPath)) return;
    if (!(await confirmCurrentDocumentIfAffected(source.path))) return;

    const nextPath = resolveLocalPath(targetDirectoryPath, source.name);
    if (!(await confirmReplaceExisting(nextPath))) return;

    try {
      await rename(source.path, nextPath);
      useWorkspaceStore().replaceExpandedPathPrefix(source.path, nextPath);
      replaceOpenDocumentPathPrefix(source.path, nextPath);
      await updateWindowTitle(useEditorStore());
      await refreshAndReveal(nextPath);
    } catch (e) {
      await message(`Failed to move: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
    }
  });
}

export async function deleteWorkspaceNode(node: FileTreeNode): Promise<void> {
  await withAutoSavePaused(node.path, async () => {
    if (!(await confirmCurrentDocumentIfAffected(node.path))) return;

    const ok = await confirm(`Delete ${node.kind} “${node.name}”?`, {
      title: 'Delete',
      kind: 'warning',
      okLabel: 'Delete',
      cancelLabel: 'Cancel',
    });
    if (!ok) return;

    const editorStore = useEditorStore();
    try {
      await remove(node.path, { recursive: node.kind === 'directory' });
      useWorkspaceStore().removeExpandedPathPrefix(node.path);
      // Reset every tab whose file lived inside the deleted path — not just the
      // active one — so their file-watchers don't keep failing to re-read a gone
      // file. Mirrors rename/move, which update all affected tabs.
      const affectedTabs = editorStore.tabs.filter(
        (tab) => tab.filePath && isSameOrInside(tab.filePath, node.path),
      );
      for (const tab of affectedTabs) {
        editorStore.loadTabFile(tab.id, '', null);
      }
      if (affectedTabs.some((tab) => tab.id === editorStore.activeTabId)) {
        await updateWindowTitle(editorStore);
      }
      const parent = dirname(node.path);
      await refreshAndReveal(parent);
    } catch (e) {
      await message(`Failed to delete: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
    }
  });
}

export async function revealWorkspaceNode(node: FileTreeNode): Promise<void> {
  try {
    await invoke('reveal_scoped_item', { path: node.path });
  } catch (e) {
    await message(`Failed to reveal item: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
  }
}

export async function copyWorkspaceRelativePath(node: FileTreeNode): Promise<void> {
  const root = useWorkspaceStore().rootPath;
  const full = node.path.replace(/\\/g, '/');
  const normalizedRoot = root?.replace(/\\/g, '/').replace(/\/+$/, '');
  const relative = normalizedRoot && full.startsWith(`${normalizedRoot}/`)
    ? full.slice(normalizedRoot.length + 1)
    : node.path;

  try {
    await navigator.clipboard.writeText(relative);
    showToast('Path copied');
  } catch (e) {
    await message(`Failed to copy path: ${e instanceof Error ? e.message : String(e)}`, { title: 'Error', kind: 'error' });
  }
}
