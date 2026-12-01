import { writeTextFile } from '@tauri-apps/plugin-fs';
import { isSameOrInside, normalizePath } from '../utils/path';
import { markFileWritten } from '../utils/writeSuppression';

// Manual saves and auto-saves share a queue per file. A slow older write must
// finish before a newer one opens/truncates the same file.
const writes = new Map<string, Promise<void>>();
const mutations = new Map<string, number>();
const versions = new Map<string, number>();

/** Changes when a write starts or settles, including failed writes. Reads
 *  spanning one of these changes must fetch a fresh disk snapshot. */
export function getDocumentWriteVersion(path: string): number {
  return versions.get(normalizePath(path)) ?? 0;
}

/** Includes manual writes and every queued write beneath a folder. Rejected
 *  saves remain dirty; a mutation may still proceed after its own confirmation. */
export async function waitForDocumentWrites(path: string): Promise<void> {
  while (true) {
    const pending = [...writes.entries()].filter(([target]) => isSameOrInside(target, path));
    if (!pending.length) return;
    await Promise.allSettled(pending.map(([, writing]) => writing));
  }
}

/** Once a filesystem mutation starts, reject new writes to the old path
 *  instead of queueing them to recreate a deleted/moved file afterwards. */
export async function withDocumentWritesPaused<T>(path: string, operation: () => Promise<T>): Promise<T> {
  const key = normalizePath(path);
  mutations.set(key, (mutations.get(key) ?? 0) + 1);
  try {
    await waitForDocumentWrites(path);
    return await operation();
  } finally {
    const count = mutations.get(key)! - 1;
    if (count) mutations.set(key, count);
    else mutations.delete(key);
  }
}

export function writeDocumentFile(path: string, data: string): Promise<void> {
  if ([...mutations.keys()].some((root) => isSameOrInside(path, root))) {
    return Promise.reject(new Error('The file is being moved or deleted. Try saving after the operation finishes.'));
  }
  const key = normalizePath(path);
  versions.set(key, getDocumentWriteVersion(path) + 1);
  const previous = writes.get(key);
  const perform = async () => {
    await writeTextFile(path, data);
    markFileWritten(path, data);
  };
  const write = previous ? previous.catch(() => {}).then(perform) : perform();
  const completed = write.finally(() => {
    versions.set(key, getDocumentWriteVersion(path) + 1);
    if (writes.get(key) === completed) writes.delete(key);
  });
  writes.set(key, completed);
  return completed;
}
