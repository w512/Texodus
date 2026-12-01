import { beforeEach, describe, expect, it, vi } from 'vitest';
import { MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { invoke } from '@tauri-apps/api/core';
import { createPinia, setActivePinia } from 'pinia';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { menuInputsKey, setupAppMenu } from './useAppMenu';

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
