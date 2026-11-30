import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { beforeEach, expect, it, vi } from 'vitest';
import { useSettingsStore } from '../stores/settings';
import { promptUnsavedChanges } from '../composables/useUnsavedPrompt';
import UnsavedChangesDialog from './UnsavedChangesDialog.vue';

const focusEditor = vi.hoisted(() => vi.fn());
const focusPreview = vi.hoisted(() => vi.fn());
vi.mock('../composables/useMarkdownPreview', () => ({
  useMarkdownPreview: () => ({
    getEditorView: () => ({ focus: focusEditor }),
    getPreviewElement: () => ({ focus: focusPreview }),
  }),
}));

beforeEach(() => setActivePinia(createPinia()));

function mountDialog() {
  const wrapper = mount(UnsavedChangesDialog, { attachTo: document.body });
  const dialog = wrapper.get('dialog').element;
  // jsdom does not implement the native dialog lifecycle.
  dialog.showModal = () => { dialog.open = true; };
  dialog.close = () => { dialog.open = false; };
  return wrapper;
}

it('cycles focus in both directions and leaves Enter to the focused button', async () => {
  const wrapper = mountDialog();
  const choice = promptUnsavedChanges();
  await flushPromises();
  const [cancel, discard, save] = wrapper.findAll('button');
  expect(document.activeElement).toBe(save.element);
  await save.trigger('keydown', { key: 'Tab' });
  expect(document.activeElement).toBe(cancel.element);
  await cancel.trigger('keydown', { key: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(save.element);
  await save.trigger('keydown', { key: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(discard.element);
  const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
  expect(discard.element.dispatchEvent(enter)).toBe(true);
  await discard.trigger('click');
  expect(await choice).toBe('discard');
  expect(focusEditor).toHaveBeenCalledOnce();
  wrapper.unmount();
});

it('focuses the safe conflict choice and returns Escape to the visible preview', async () => {
  useSettingsStore().setLayoutMode('preview');
  const wrapper = mountDialog();
  const choice = promptUnsavedChanges({ defaultChoice: 'cancel', cancelLabel: 'Keep Local' });
  await flushPromises();
  const primary = wrapper.get('.btn-primary');
  expect(document.activeElement).toBe(primary.element);
  expect(primary.text()).toBe('Keep Local');
  await primary.trigger('keydown', { key: 'Escape' });
  expect(await choice).toBe('cancel');
  expect(focusPreview).toHaveBeenCalledOnce();
  wrapper.unmount();
});
