import { stat } from '@tauri-apps/plugin-fs';
import type { useSettingsStore } from '../stores/settings';
import { dirname } from '../utils/path';

type SettingsStore = ReturnType<typeof useSettingsStore>;

/** True only for a definite missing-path error, not a scope or transient I/O failure. */
export function isMissingFileError(error: unknown): boolean {
  const message = String(error instanceof Error ? error.message : error).toLowerCase();
  return message.includes('enoent')
    || message.includes('not found')
    || message.includes('no such file or directory')
    || message.includes('cannot find the file')
    || message.includes('os error 2');
}

/**
 * Removes recent entries whose files definitely no longer exist. Permission,
 * scope, and transient I/O failures are retained so the user can retry or use
 * the existing scope-recovery flow instead of silently losing the entry.
 *
 * A file on a network share or external disk that is not mounted right now
 * reports "no such file" exactly like a deleted one, and dropping it would lose
 * it for good. So an entry only goes when the folder it lived in is still
 * there; an entry in a vanished folder stays until the user opens it, and
 * `showOpenError` removes it then if the file really is gone.
 */
export async function pruneMissingRecentFiles(settings: SettingsStore): Promise<void> {
  const snapshot = [...settings.recentFiles];

  // One answer per folder, however many of its files are missing.
  const folders = new Map<string, Promise<boolean>>();
  const folderExists = (path: string): Promise<boolean> => {
    const folder = dirname(path) || (path.startsWith('/') ? '/' : '');
    let known = folders.get(folder);
    if (!known) {
      known = folder ? stat(folder).then(() => true, () => false) : Promise.resolve(false);
      folders.set(folder, known);
    }
    return known;
  };

  const missing = await Promise.all(snapshot.map(async (path) => {
    try {
      await stat(path);
      return null;
    } catch (error) {
      if (!isMissingFileError(error)) return null;
      return (await folderExists(path)) ? path : null;
    }
  }));

  const missingPaths = new Set(missing.filter((path): path is string => path !== null));
  if (missingPaths.size > 0) settings.removeRecentFiles(missingPaths);
}
