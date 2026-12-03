import { describe, expect, it, vi } from 'vitest';
import { createWatcherSet } from './watcherSet';

/** A watcher factory whose start-up the test finishes by hand. */
function pendingOpener() {
  const starts: {
    key: string;
    stop: ReturnType<typeof vi.fn>;
    ready: () => void;
    fail: (error: Error) => void;
  }[] = [];
  const open = vi.fn((key: string) => new Promise<() => void>((resolve, reject) => {
    const stop = vi.fn();
    starts.push({ key, stop, ready: () => resolve(stop), fail: reject });
  }));
  return { open, starts };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('createWatcherSet', () => {
  it('opens one watcher per wanted key', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);

    set.sync(['/a', '/b']);

    expect(open.mock.calls.map(([key]) => key)).toEqual(['/a', '/b']);
    starts.forEach((start) => start.ready());
    await settle();
    expect(starts.every((start) => start.stop.mock.calls.length === 0)).toBe(true);
  });

  it('does not open a second watcher for a key that is still starting', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);

    set.sync(['/a']);
    set.sync(['/a']);
    set.sync(['/a', '/b']);

    expect(open.mock.calls.map(([key]) => key)).toEqual(['/a', '/b']);
    starts.forEach((start) => start.ready());
    await settle();
    set.sync(['/a', '/b']); // and none once they are running
    expect(open).toHaveBeenCalledTimes(2);
  });

  it('stops the watchers of keys that are no longer wanted', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);
    set.sync(['/a', '/b']);
    starts.forEach((start) => start.ready());
    await settle();

    set.sync(['/b']);

    expect(starts[0].stop).toHaveBeenCalledOnce();
    expect(starts[1].stop).not.toHaveBeenCalled();
  });

  it('stops a watcher that is ready only after its key was dropped', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);
    set.sync(['/a']);
    set.sync([]);
    expect(starts[0].stop).not.toHaveBeenCalled(); // not ready: nothing to stop yet

    starts[0].ready();
    await settle();

    expect(starts[0].stop).toHaveBeenCalledOnce();
  });

  it('keeps exactly one watcher for a key dropped and wanted again while starting', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);
    set.sync(['/a']);
    set.sync([]);
    set.sync(['/a']);
    expect(starts).toHaveLength(2);

    starts[1].ready(); // the newer start may finish first
    starts[0].ready();
    await settle();

    expect(starts[0].stop).toHaveBeenCalledOnce();
    expect(starts[1].stop).not.toHaveBeenCalled();
    set.dispose();
    expect(starts[1].stop).toHaveBeenCalledOnce();
  });

  describe('dispose', () => {
    it('stops running watchers and those still starting', async () => {
      const { open, starts } = pendingOpener();
      const set = createWatcherSet(open);
      set.sync(['/running', '/starting']);
      starts[0].ready();
      await settle();

      set.dispose();
      expect(starts[0].stop).toHaveBeenCalledOnce();
      expect(starts[1].stop).not.toHaveBeenCalled();

      starts[1].ready();
      await settle();
      expect(starts[1].stop).toHaveBeenCalledOnce();
    });

    it('ignores later syncs and is safe to call twice', async () => {
      const { open, starts } = pendingOpener();
      const set = createWatcherSet(open);
      set.sync(['/a']);
      starts[0].ready();
      await settle();

      set.dispose();
      set.dispose();
      set.sync(['/b']);

      expect(open).toHaveBeenCalledTimes(1);
      expect(starts[0].stop).toHaveBeenCalledOnce();
    });
  });

  describe('when a watcher cannot start', () => {
    it('reports the failure and starts the key again on the next sync', async () => {
      const { open, starts } = pendingOpener();
      const onError = vi.fn();
      const set = createWatcherSet(open, onError);
      set.sync(['/a']);

      const error = new Error('no inotify watches left');
      starts[0].fail(error);
      await settle();
      expect(onError).toHaveBeenCalledExactlyOnceWith('/a', error);
      expect(open).toHaveBeenCalledTimes(1);

      set.sync(['/a']);
      expect(open).toHaveBeenCalledTimes(2);
    });

    it('stays quiet about a failure nobody was waiting for any more', async () => {
      const { open, starts } = pendingOpener();
      const onError = vi.fn();
      const set = createWatcherSet(open, onError);
      set.sync(['/a']);
      set.sync([]);

      starts[0].fail(new Error('too late to matter'));
      await settle();

      expect(onError).not.toHaveBeenCalled();
    });

    it('treats a factory that throws outright like a rejected start', async () => {
      const onError = vi.fn();
      const error = new Error('sync failure');
      const set = createWatcherSet<string>(() => { throw error; }, onError);

      expect(() => set.sync(['/a'])).not.toThrow();
      await settle();

      expect(onError).toHaveBeenCalledExactlyOnceWith('/a', error);
    });
  });

  it('keeps stopping the others when one stop function throws', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);
    set.sync(['/a', '/b']);
    starts.forEach((start) => start.ready());
    await settle();
    starts[0].stop.mockImplementation(() => { throw new Error('already gone'); });

    expect(() => set.dispose()).not.toThrow();

    expect(starts[0].stop).toHaveBeenCalledOnce();
    expect(starts[1].stop).toHaveBeenCalledOnce();
  });

  it('accepts any iterable of keys', async () => {
    const { open, starts } = pendingOpener();
    const set = createWatcherSet(open);

    set.sync(new Set(['/a', '/a', '/b']));
    set.sync(function* () { yield '/b'; }());
    starts.forEach((start) => start.ready());
    await settle();

    expect(open).toHaveBeenCalledTimes(2);
    expect(starts[0].stop).toHaveBeenCalledOnce(); // '/a' dropped by the generator sync
  });
});
