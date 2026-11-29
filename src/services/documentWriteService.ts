import { writeTextFile } from '@tauri-apps/plugin-fs';
import { normalizePath } from '../utils/path';
import { markFileWritten } from '../utils/writeSuppression';

// Manual saves and auto-saves share a queue per file. A slow older write must
// finish before a newer one opens/truncates the same file.
const writes = new Map<string, Promise<void>>();

export function writeDocumentFile(path: string, data: string): Promise<void> {
  const key = normalizePath(path);
  const previous = writes.get(key);
  const perform = async () => {
    await writeTextFile(path, data);
    markFileWritten(path, data);
  };
  const write = previous ? previous.catch(() => {}).then(perform) : perform();
  const completed = write.finally(() => {
    if (writes.get(key) === completed) writes.delete(key);
  });
  writes.set(key, completed);
  return completed;
}
