import { Menu, Submenu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  saveFile,
  saveFileAs,
  requestNewDocument,
  requestOpenDocument,
  requestOpenFromPath,
  requestCloseDocument,
  showError,
} from '../services/fileService';
import { exportPdf, exportHtml, exportTxt } from "../services/exportService";
import { openWorkspaceFolder } from '../services/workspaceService';
import { openQuickOpen } from './useQuickOpen';
import type { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { invoke } from '@tauri-apps/api/core';
import { basename } from '../utils/path';
import { isMac } from '../utils/platform';

type EditorStore = ReturnType<typeof useEditorStore>;
type SettingsStore = ReturnType<typeof useSettingsStore>;

// macOS hangs submenus under the global menu bar and expects an "app" submenu
// (About / Hide / Quit) first; Windows/Linux render the menu in the window's
// own bar and have no such submenu.

// Anything the menu plugin keeps in its Rust-side resource table. The API has
// no finalizer: an item, submenu or menu stays there — alive, with its action
// closure on the JS side — until it is `close()`d, however long ago the JS
// object was forgotten. A menu is ~40 of them, and one is built per change of
// the recent files, so every one of them has to be accounted for.
interface NativeResource {
  close(): Promise<void>;
}

// The menu in use, the key it was built for, and every native resource behind
// it. Building costs dozens of IPC round-trips (one per MenuItem.new), while
// App.vue re-installs the menu on every window focus so this window's
// callbacks own the global menu again after another window replaced it —
// re-applying the cached instance is a single call. Holding the reference also
// prevents the menu's JS callbacks from being garbage collected by V8, which
// breaks menu actions on Windows.
let current: { key: string; menu: Menu; owned: NativeResource[] } | null = null;

// Resources of menus a newer one has replaced. They are released only once the
// replacement is installed, never before: until then the old menu may still be
// the one the OS is showing, and closing it would take its actions with it.
let retired: NativeResource[] = [];

// Calls to setupAppMenu run one after another. Focus changes and settings
// syncs fire it from several places at once; two overlapping builds would each
// install a menu, and whichever finished last would win with the other's
// resources forgotten.
let queue: Promise<unknown> = Promise.resolve();

/** Forgets the cached menu so the next call builds from scratch. For tests,
 *  which share this module between cases. */
export function resetAppMenuForTests(): void {
  current = null;
  retired = [];
  queue = Promise.resolve();
}

// Tauri dispatches menu events through one app-global HashMap keyed by the
// item id *string* (MenuChannels in tauri's menu plugin) — registered at item
// creation, not at setAsAppMenu. If two windows build items with the same id,
// the last build silently owns that id app-wide: accelerators and clicks then
// fire in the wrong window (or nowhere, once that window closes). Suffixing
// every action-carrying id with this window's label keeps each window's
// handlers on distinct keys, so events always route to the window whose menu
// is installed.
const windowLabel = getCurrentWindow().label;
const mid = (id: string): string => `${id}--${windowLabel}`;

/** Snapshot of every input that changes the menu's *structure* or the data
 *  captured in item closures (recent-file paths, Close vs Close Tab label).
 *  Everything else is read from live stores at click time. */
export function menuInputsKey(store: EditorStore, settingsStore: SettingsStore): string {
  return JSON.stringify({
    recentFiles: settingsStore.recentFiles,
    documentMode: settingsStore.documentMode,
    closeActsOnTab: settingsStore.documentMode === 'tabs' && store.tabCount > 1,
  });
}

/**
 * Builds (or reuses, when its inputs are unchanged) and installs the native
 * application menu.
 *
 * `setAsAppMenu()` replaces the default menu wholesale, so we also restate the
 * Edit submenu — otherwise the editor textarea would lose native clipboard /
 * undo shortcuts. File accelerators live here (not in KeyboardShortcuts.vue) so
 * they have a single owner and don't double-fire.
 *
 * Calls are queued, and every native resource a replaced menu held is closed
 * once its successor is in place (see `NativeResource`).
 */
export function setupAppMenu(store: EditorStore): Promise<void> {
  const run = queue.then(() => installAppMenu(store));
  queue = run.catch(() => {}); // a failed call must not wedge the ones behind it
  return run;
}

async function installAppMenu(store: EditorStore): Promise<void> {
  const settingsStore = useSettingsStore();
  const key = menuInputsKey(store, settingsStore);
  if (!current || key !== current.key) {
    const built = await buildAppMenu(store, settingsStore);
    if (current) retired.push(...current.owned);
    current = { key, ...built };
  }

  // Both setAs…Menu calls hand back the menu they replaced as a *new* resource
  // that nothing else owns — one more per call, so one per window focus, each
  // keeping a whole old menu alive.
  const replaced = await applyMenu(current.menu);
  const done = [replaced, ...retired];
  retired = [];
  await release(done);
}

async function applyMenu(menu: Menu): Promise<Menu | null> {
  if (isMac) return menu.setAsAppMenu();
  try {
    return await menu.setAsWindowMenu(getCurrentWindow());
  } catch {
    // Fallback if setAsWindowMenu fails
    return menu.setAsAppMenu();
  }
}

async function release(resources: readonly (NativeResource | null | undefined)[]): Promise<void> {
  await Promise.allSettled(resources.map((resource) => resource?.close()));
}

/** The menu constructors, each remembering what it made. */
interface MenuFactories {
  item: (options: Parameters<typeof MenuItem.new>[0]) => Promise<MenuItem>;
  predefined: (options: Parameters<typeof PredefinedMenuItem.new>[0]) => Promise<PredefinedMenuItem>;
  submenu: (options: Parameters<typeof Submenu.new>[0]) => Promise<Submenu>;
  menu: (options: Parameters<typeof Menu.new>[0]) => Promise<Menu>;
}

function trackingFactories(owned: NativeResource[]): MenuFactories {
  const own = <T extends NativeResource>(resource: T): T => {
    owned.push(resource);
    return resource;
  };
  return {
    item: async (options) => own(await MenuItem.new(options)),
    predefined: async (options) => own(await PredefinedMenuItem.new(options)),
    submenu: async (options) => own(await Submenu.new(options)),
    menu: async (options) => own(await Menu.new(options)),
  };
}

/** A new menu and every native resource it is made of. A build that fails
 *  part-way releases what it had already created. */
async function buildAppMenu(
  store: EditorStore,
  settingsStore: SettingsStore,
): Promise<{ menu: Menu; owned: NativeResource[] }> {
  const owned: NativeResource[] = [];
  try {
    const menu = await assembleAppMenu(store, settingsStore, trackingFactories(owned));
    return { menu, owned };
  } catch (error) {
    await release(owned);
    throw error;
  }
}

async function assembleAppMenu(
  store: EditorStore,
  settingsStore: SettingsStore,
  make: MenuFactories,
): Promise<Menu> {
  const quitItem = await make.item({
    id: mid('app-quit'),
    text: isMac ? 'Quit Texodus' : 'Exit',
    accelerator: 'CmdOrCtrl+Q',
    action: async () => {
      try { await invoke('request_quit'); }
      catch (error) { await showError('Failed to quit', error); }
    },
  });

  const recentMenuItems: (MenuItem | PredefinedMenuItem)[] = [];
  if (settingsStore.recentFiles.length === 0) {
    recentMenuItems.push(await make.item({
      id: mid('recent-empty'),
      text: 'No Recent Files',
      enabled: false,
      action: () => {},
    }));
  } else {
    for (let i = 0; i < settingsStore.recentFiles.length; i++) {
      const filePath = settingsStore.recentFiles[i];
      const parts = filePath.split(/[\\/]/);
      const label = parts.length >= 2
        ? `${basename(filePath)}  —  ${parts[parts.length - 2]}`
        : basename(filePath);
      recentMenuItems.push(await make.item({
        id: mid(`recent-${i}`),
        text: label,
        action: () => { void requestOpenFromPath(store, filePath); },
      }));
    }
    recentMenuItems.push(await make.predefined({ item: 'Separator' }));
    recentMenuItems.push(await make.item({
      id: mid('recent-clear'),
      text: 'Clear Recent Files',
      action: () => { settingsStore.clearRecentFiles(); },
    }));
  }

  const openRecentSubmenu = await make.submenu({
    text: 'Open Recent',
    items: recentMenuItems,
  });

  const inTabsMode = settingsStore.documentMode === 'tabs';

  const fileItems: (MenuItem | PredefinedMenuItem | Submenu)[] = [];

  if (inTabsMode) {
    fileItems.push(await make.item({
      id: mid('file-new-tab'),
      text: 'New Tab',
      accelerator: 'CmdOrCtrl+T',
      action: () => { void requestNewDocument(store); },
    }));
  }

  fileItems.push(
    await make.item({
      id: mid('file-new'),
      text: 'New Window',
      accelerator: 'CmdOrCtrl+N',
      action: async () => {
        try { await invoke('open_new_window'); }
        catch (e) { await showError('Failed to open new window', e); }
      },
    }),
    await make.item({
      id: mid('file-open'),
      text: 'Open…',
      accelerator: 'CmdOrCtrl+O',
      action: () => { void requestOpenDocument(store); },
    }),
    await make.item({
      id: mid('file-open-folder'),
      text: 'Open Folder…',
      accelerator: 'CmdOrCtrl+Shift+O',
      action: () => { void openWorkspaceFolder(); },
    }),
    openRecentSubmenu,
    await make.item({
      id: mid('file-quick-open'),
      text: 'Quick Open…',
      accelerator: 'CmdOrCtrl+P',
      action: () => { openQuickOpen(); },
    }),
    await make.item({
      id: mid('file-close'),
      text: inTabsMode && store.tabCount > 1 ? 'Close Tab' : 'Close',
      accelerator: 'CmdOrCtrl+W',
      action: () => { void requestCloseDocument(store); },
    }),
  );

  if (inTabsMode) {
    fileItems.push(
      await make.predefined({ item: 'Separator' }),
      await make.item({
        id: mid('file-next-tab'),
        text: 'Next Tab',
        accelerator: 'CmdOrCtrl+Alt+Right',
        action: () => { store.activateNextTab(); },
      }),
      await make.item({
        id: mid('file-prev-tab'),
        text: 'Previous Tab',
        accelerator: 'CmdOrCtrl+Alt+Left',
        action: () => { store.activatePreviousTab(); },
      }),
    );
  }

  fileItems.push(
    await make.predefined({ item: 'Separator' }),
    await make.item({
      id: mid('file-export-pdf'),
      text: 'Export as PDF…',
      accelerator: 'CmdOrCtrl+Shift+P',
      action: async () => { await exportPdf(store.content, store.filePath); },
    }),
    await make.item({
      id: mid('file-export-html'),
      text: 'Export as HTML…',
      accelerator: 'CmdOrCtrl+Shift+H',
      action: async () => { await exportHtml(store.content, store.filePath); },
    }),
    await make.item({
      id: mid('file-export-txt'),
      text: 'Export as TXT…',
      accelerator: 'CmdOrCtrl+Shift+X',
      action: async () => { await exportTxt(store.content, store.filePath); },
    }),
    await make.predefined({ item: 'Separator' }),
    await make.item({
      id: mid('file-save'),
      text: 'Save',
      accelerator: 'CmdOrCtrl+S',
      action: () => { void saveFile(store); },
    }),
    await make.item({
      id: mid('file-save-as'),
      text: 'Save As…',
      accelerator: 'CmdOrCtrl+Shift+S',
      action: () => { void saveFileAs(store); },
    }),
  );

  if (!isMac) {
    fileItems.push(await make.predefined({ item: 'Separator' }));
    fileItems.push(quitItem);
  }

  const fileSubmenu = await make.submenu({ text: 'File', items: fileItems });

  const editSubmenu = await make.submenu({
    text: 'Edit',
    items: [
      await make.predefined({ item: 'Undo' }),
      await make.predefined({ item: 'Redo' }),
      await make.predefined({ item: 'Separator' }),
      await make.predefined({ item: 'Cut' }),
      await make.predefined({ item: 'Copy' }),
      await make.predefined({ item: 'Paste' }),
      await make.predefined({ item: 'SelectAll' }),
    ],
  });

  const viewSubmenu = await make.submenu({
    text: 'View',
    items: [
      await make.item({
        id: mid('view-toggle-sidebar'),
        text: 'Toggle Sidebar',
        accelerator: 'CmdOrCtrl+Alt+B',
        action: () => { settingsStore.toggleSidebar(); },
      }),
      await make.predefined({ item: 'Separator' }),
      await make.item({
        id: mid('view-split'),
        text: 'Split View',
        accelerator: 'CmdOrCtrl+Alt+S',
        action: () => { settingsStore.setLayoutMode('split'); },
      }),
      await make.item({
        id: mid('view-focus-editor'),
        text: 'Focus Editor',
        accelerator: 'CmdOrCtrl+Alt+E',
        action: () => { settingsStore.setLayoutMode('focus'); },
      }),
      await make.item({
        id: mid('view-focus-preview'),
        text: 'Focus Preview',
        accelerator: 'CmdOrCtrl+Alt+P',
        action: () => { settingsStore.setLayoutMode('preview'); },
      }),
      await make.predefined({ item: 'Separator' }),
      await make.item({
        id: mid('view-toggle-full-width'),
        text: 'Toggle Full-Width Text',
        accelerator: 'CmdOrCtrl+Alt+W',
        action: () => { settingsStore.toggleContentWidthMode(); },
      }),
    ],
  });

  const helpSubmenu = await make.submenu({
    text: 'Help',
    items: [
      await make.item({
        id: mid('help-about'),
        text: isMac ? 'About Texodus' : 'About',
        action: () => { settingsStore.setAboutVisible(true); },
      }),
    ],
  });
  const submenus: Submenu[] = [];

  if (isMac) {
    submenus.push(await make.submenu({
      text: 'Texodus',
      items: [
        await make.item({
          id: mid('app-about'),
          text: 'About Texodus',
          action: () => { settingsStore.setAboutVisible(true); },
        }),
        await make.predefined({ item: 'Separator' }),
        await make.predefined({ item: 'Services' }),
        await make.predefined({ item: 'Separator' }),
        await make.predefined({ item: 'Hide' }),
        await make.predefined({ item: 'HideOthers' }),
        await make.predefined({ item: 'ShowAll' }),
        await make.predefined({ item: 'Separator' }),
        quitItem,
      ],
    }));
  }

  submenus.push(fileSubmenu, editSubmenu, viewSubmenu, helpSubmenu);

  return await make.menu({ items: submenus });
}
