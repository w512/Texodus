import { cleanupTauriEventListener, type TauriUnlisten } from './tauriEventCleanup';

/** A set of live watchers kept in line with the keys the caller wants. */
export interface WatcherSet<K> {
  /** Starts a watcher for every wanted key that has none and stops the ones
   *  no longer wanted. May be called as often as the wanted keys change. */
  sync(keys: Iterable<K>): void;
  /** Stops every watcher, including ones still starting, which are stopped the
   *  moment they are ready. Later `sync` calls do nothing. */
  dispose(): void;
}

interface Entry {
  /** Set once the watcher is ready; null while it is still starting. */
  stop: TauriUnlisten | null;
  /** The key was dropped (or the set disposed) before the watcher was ready. */
  cancelled: boolean;
}

/**
 * Keeps one watcher per key, however slowly the watchers start.
 *
 * Starting an fs watcher takes a round trip, so the decision "this directory
 * needs a watcher" is made well before the watcher exists. Acting on that
 * decision after the `await` goes wrong three ways: a second change of mind
 * during the wait starts a second watcher for the same key and overwrites the
 * first one's handle, which is then never stopped; a key dropped during the
 * wait gets its watcher anyway; and a caller that is gone by the time the
 * watcher arrives keeps it for the life of the process. Here a key has an
 * entry from the moment its start is *requested*, so a repeat request is a
 * no-op, and an entry dropped while starting stops its watcher as soon as it
 * is ready.
 */
export function createWatcherSet<K>(
  open: (key: K) => Promise<TauriUnlisten>,
  onError: (key: K, error: unknown) => void = () => {},
): WatcherSet<K> {
  const entries = new Map<K, Entry>();
  let disposed = false;

  function release(entry: Entry): void {
    entry.cancelled = true;
    if (entry.stop) cleanupTauriEventListener(entry.stop);
    entry.stop = null;
  }

  return {
    sync(keys) {
      if (disposed) return;
      const wanted = new Set(keys);

      for (const [key, entry] of entries) {
        if (wanted.has(key)) continue;
        entries.delete(key);
        release(entry);
      }

      for (const key of wanted) {
        if (entries.has(key)) continue;
        const entry: Entry = { stop: null, cancelled: false };
        entries.set(key, entry);
        // The executor runs `open` synchronously and turns a throw into a rejection.
        new Promise<TauriUnlisten>((resolve) => resolve(open(key))).then(
          (stop) => {
            if (entry.cancelled) cleanupTauriEventListener(stop);
            else entry.stop = stop;
          },
          (error) => {
            if (entry.cancelled) return; // nobody is waiting for this one any more
            // Forget the entry so the next `sync` tries again.
            if (entries.get(key) === entry) entries.delete(key);
            onError(key, error);
          },
        );
      }
    },

    dispose() {
      disposed = true;
      for (const entry of entries.values()) release(entry);
      entries.clear();
    },
  };
}
