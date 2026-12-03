import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { defineComponent, h } from 'vue';
import { flushPromises, mount } from '@vue/test-utils';
import { watch as watchFs, type WatchEvent } from '@tauri-apps/plugin-fs';
import { useWorkspaceStore } from '../stores/workspace';
import { changesTree, useWorkspaceWatch } from './useWorkspaceWatch';

function event(type: WatchEvent['type']): WatchEvent {
  return { type, paths: ['/ws/x'], attrs: {} } as WatchEvent;
}

describe('changesTree', () => {
  it('refreshes on structural events (create / remove / rename)', () => {
    expect(changesTree(event({ create: { kind: 'file' } }))).toBe(true);
    expect(changesTree(event({ remove: { kind: 'folder' } }))).toBe(true);
    expect(changesTree(event({ modify: { kind: 'rename', mode: 'both' } }))).toBe(true);
  });

  it('ignores read-access events', () => {
    expect(changesTree(event({ access: { kind: 'open', mode: 'any' } }))).toBe(false);
  });

  it('ignores content and metadata modifications', () => {
    expect(changesTree(event({ modify: { kind: 'data', mode: 'content' } }))).toBe(false);
    expect(changesTree(event({ modify: { kind: 'metadata', mode: 'write-time' } }))).toBe(false);
  });

  it('refreshes defensively for coarse / unknown event kinds', () => {
    expect(changesTree(event('any'))).toBe(true);
    expect(changesTree(event('other'))).toBe(true);
    expect(changesTree(event({ modify: { kind: 'any' } }))).toBe(true);
    expect(changesTree(event({ modify: { kind: 'other' } }))).toBe(true);
  });
});

// Opening a different folder while the previous root's watcher is still
// starting used to leave the old recursive watcher alive (and, if it finished
// last, the *only* one: the new root went unwatched).
describe('useWorkspaceWatch starting watchers', () => {
  beforeEach(() => setActivePinia(createPinia()));

  function pendingWatchers() {
    const starts: { path: string; unwatch: ReturnType<typeof vi.fn>; finish: () => void }[] = [];
    vi.mocked(watchFs).mockReset();
    vi.mocked(watchFs).mockImplementation((path) => new Promise((resolve) => {
      const unwatch = vi.fn();
      starts.push({ path: String(path), unwatch, finish: () => resolve(unwatch) });
    }));
    return starts;
  }

  function mountWatcher() {
    return mount(defineComponent({
      setup() {
        useWorkspaceWatch();
        return () => h('div');
      },
    }));
  }

  it('watches the root a workspace opens with, recursively', async () => {
    const starts = pendingWatchers();
    useWorkspaceStore().setWorkspace('/ws/a', []);
    const wrapper = mountWatcher();
    await flushPromises();

    expect(starts.map((start) => start.path)).toEqual(['/ws/a']);
    expect(vi.mocked(watchFs).mock.calls[0][2]).toMatchObject({ recursive: true });
    wrapper.unmount();
  });

  it.each([
    ['in order', [0, 1]],
    ['the newer root first', [1, 0]],
  ])('keeps only the newest root watched when a folder is replaced while starting (%s)', async (_name, order) => {
    const starts = pendingWatchers();
    const workspace = useWorkspaceStore();
    workspace.setWorkspace('/ws/a', []);
    const wrapper = mountWatcher();
    await flushPromises();

    workspace.setWorkspace('/ws/b', []);
    await flushPromises();
    expect(starts.map((start) => start.path)).toEqual(['/ws/a', '/ws/b']);

    for (const index of order) starts[index].finish();
    await flushPromises();

    expect(starts[0].unwatch).toHaveBeenCalledOnce();
    expect(starts[1].unwatch).not.toHaveBeenCalled();
    wrapper.unmount();
    expect(starts[1].unwatch).toHaveBeenCalledOnce();
  });

  it('stops the previous root watcher when the folder changes after it started', async () => {
    const starts = pendingWatchers();
    const workspace = useWorkspaceStore();
    workspace.setWorkspace('/ws/a', []);
    const wrapper = mountWatcher();
    await flushPromises();
    starts[0].finish();
    await flushPromises();

    workspace.setWorkspace('/ws/b', []);
    await flushPromises();

    expect(starts[0].unwatch).toHaveBeenCalledOnce();
    wrapper.unmount();
  });

  it('stops a watcher that becomes ready after the window is gone', async () => {
    const starts = pendingWatchers();
    useWorkspaceStore().setWorkspace('/ws/a', []);
    const wrapper = mountWatcher();
    await flushPromises();

    wrapper.unmount();
    starts[0].finish();
    await flushPromises();

    expect(starts[0].unwatch).toHaveBeenCalledOnce();
  });

  it('stops watching when the workspace is closed', async () => {
    const starts = pendingWatchers();
    const workspace = useWorkspaceStore();
    workspace.setWorkspace('/ws/a', []);
    const wrapper = mountWatcher();
    await flushPromises();
    starts[0].finish();
    await flushPromises();

    workspace.reset();
    await flushPromises();

    expect(starts[0].unwatch).toHaveBeenCalledOnce();
    wrapper.unmount();
  });
});
