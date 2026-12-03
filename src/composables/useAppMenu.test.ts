import { beforeEach, describe, expect, it, vi } from 'vitest';
import { Menu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { stat } from '@tauri-apps/plugin-fs';
import { invoke } from '@tauri-apps/api/core';
import { createPinia, setActivePinia } from 'pinia';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { mockMenuLog, mockMenuResources } from '../mock-tauri';
import { menuInputsKey, resetAppMenuForTests, setupAppMenu } from './useAppMenu';

beforeEach(() => setActivePinia(createPinia()));

describe('app menu cache inputs', () => {
  it('routes Quit through the cancellable window close flow instead of native termination', async () => {
    const custom = vi.spyOn(MenuItem, 'new');
    const predefined = vi.spyOn(PredefinedMenuItem, 'new');
    await setupAppMenu(useEditorStore());
    const quit = custom.mock.calls.map(([options]) => options).find((options) => options.id?.startsWith('app-quit--'));
    expect(quit?.accelerator).toBe('CmdOrCtrl+Q');
    expect(predefined.mock.calls.some(([options]) => options?.item === 'Quit')).toBe(false);
    await quit?.action?.(quit.id!);
    expect(invoke).toHaveBeenCalledWith('request_quit');
  });
  it('changes for recent files and document mode', () => {
    const editor = useEditorStore();
    const settings = useSettingsStore();
    const initial = menuInputsKey(editor, settings);

    settings.addRecentFile('/docs/a.md');
    expect(menuInputsKey(editor, settings)).not.toBe(initial);

    const withRecent = menuInputsKey(editor, settings);
    settings.setDocumentMode('tabs');
    expect(menuInputsKey(editor, settings)).not.toBe(withRecent);
  });

  it('only includes tab count when it changes the Close action', () => {
    const editor = useEditorStore();
    const settings = useSettingsStore();
    const windowsKey = menuInputsKey(editor, settings);
    editor.addTab({ content: '', filePath: null });
    expect(menuInputsKey(editor, settings)).toBe(windowsKey);

    settings.setDocumentMode('tabs');
    const multiTabKey = menuInputsKey(editor, settings);
    editor.closeTab(editor.activeTabId);
    expect(menuInputsKey(editor, settings)).not.toBe(multiTabKey);
  });
});

// Native menu objects stay in the Rust-side resource table until they are
// closed — the API has no finalizer. A menu is ~40 of them (one per item), the
// menu plugin hands back the menu it replaced as one more on every install, and
// the menu is rebuilt whenever the recent files change and re-applied on every
// window focus. None of that may pile up.
describe('native menu resources', () => {
  beforeEach(() => resetAppMenuForTests());

  const open = () => mockMenuResources.size;
  const install = () => setupAppMenu(useEditorStore());
  const recents = (...names: string[]) => {
    const settings = useSettingsStore();
    for (const name of names) settings.addRecentFile(`/docs/${name}.md`);
  };

  it('holds one menu worth of resources however often the same menu is applied', async () => {
    await install();
    const oneMenu = open();
    expect(oneMenu).toBeGreaterThan(20); // the mock really is counting
    for (let focus = 0; focus < 10; focus++) await install();
    expect(open()).toBe(oneMenu);
  });

  it('releases the previous menu when the recent files change', async () => {
    recents('a', 'b', 'c');
    await install();
    const oneMenu = open();
    for (const name of ['a', 'b', 'c', 'a', 'b']) { // each one reorders the list: a rebuild
      recents(name);
      await install();
    }
    expect(open()).toBe(oneMenu);
  });

  it('closes the old menu only after the new one is installed', async () => {
    recents('a');
    await install();
    const oldMenu = new Set(mockMenuResources);
    mockMenuLog.length = 0;

    recents('b');
    await install();

    const installedAt = mockMenuLog.findIndex((entry) => entry.startsWith('install:'));
    const closedOld = mockMenuLog
      .map((entry, index) => ({ entry, index }))
      .filter(({ entry }) => entry.startsWith('close:') && oldMenu.has(Number(entry.split(':')[2])));
    expect(installedAt).toBeGreaterThanOrEqual(0);
    expect(closedOld.length).toBeGreaterThan(0);
    expect(closedOld.every(({ index }) => index > installedAt)).toBe(true);
  });

  it('leaves the installed menu alone when installing its replacement fails', async () => {
    recents('a', 'b');
    await install();
    const installed = new Set(mockMenuResources);
    const oneMenu = open();

    recents('a'); // reorders the list: a rebuild of the same size
    const real = Menu.new.bind(Menu);
    let failing = true;
    vi.spyOn(Menu, 'new').mockImplementationOnce(async (options) => {
      const menu = await real(options);
      const setAsWindowMenu = menu.setAsWindowMenu.bind(menu);
      const setAsAppMenu = menu.setAsAppMenu.bind(menu);
      menu.setAsWindowMenu = async (window) => {
        if (failing) throw new Error('no window menu');
        return setAsWindowMenu(window);
      };
      menu.setAsAppMenu = async () => {
        if (failing) throw new Error('no app menu');
        return setAsAppMenu();
      };
      return menu;
    });
    await expect(install()).rejects.toThrow('no app menu');
    expect([...installed].every((rid) => mockMenuResources.has(rid))).toBe(true); // still in use

    failing = false;
    await install(); // the next call installs it, and only then lets the old one go
    expect(open()).toBe(oneMenu);
    expect([...installed].some((rid) => mockMenuResources.has(rid))).toBe(false);
  });

  it('releases what a half-built menu had already created', async () => {
    recents('a');
    await install();
    const oneMenu = open();

    recents('b');
    const real = MenuItem.new.bind(MenuItem);
    let created = 0;
    vi.spyOn(MenuItem, 'new').mockImplementation(async (options) => {
      if (++created === 5) throw new Error('boom');
      return real(options);
    });
    await expect(install()).rejects.toThrow('boom');

    expect(open()).toBe(oneMenu);
  });

  // A build that started earlier can finish later. Unqueued, it would be the
  // last to land and leave the cache holding a menu for stale inputs.
  it('ends with one menu, built for the latest inputs, when an older build is slower', async () => {
    recents('a');
    let release!: () => void;
    const stalled = new Promise<void>((resolve) => { release = resolve; });
    const real = MenuItem.new.bind(MenuItem);
    let first = true;
    vi.spyOn(MenuItem, 'new').mockImplementation(async (options) => {
      if (first) {
        first = false;
        await stalled;
      }
      return real(options);
    });

    const older = install(); // builds for [a] and stalls on its first item
    recents('b');
    const newer = install(); // asks for [b, a] while the first is still stalled
    release();
    await Promise.all([older, newer]);
    const oneMenu = open();

    vi.mocked(MenuItem.new).mockClear();
    await install(); // the cached menu must already match the latest inputs
    expect(MenuItem.new).not.toHaveBeenCalled();
    expect(open()).toBe(oneMenu);
  });

  // Statting every recent file on each focus is N IPC calls for nothing; the
  // list is cleaned once at startup and when an entry fails to open.
  it('does not check the recent files on disk each time', async () => {
    recents('a', 'b');
    await install();
    await install();
    expect(stat).not.toHaveBeenCalled();
  });
});
