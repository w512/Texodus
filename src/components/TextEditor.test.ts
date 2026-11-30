import { undo } from '@codemirror/commands';
import { EditorView } from '@codemirror/view';
import { mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
import { expect, it } from 'vitest';
import { useEditorStore } from '../stores/editor';
import TextEditor from './TextEditor.vue';

it('preserves undo across tab switches and starts fresh on opening another file in the tab', async () => {
  setActivePinia(createPinia());
  const store = useEditorStore();
  store.loadFile('A', '/docs/a.md');
  const original = store.activeTabId;
  const wrapper = mount(TextEditor);
  try {
    const view = EditorView.findFromDOM(wrapper.get('.cm-content').element as HTMLElement)!;
    view.dispatch({ changes: { from: 1, insert: ' edited' } });
    store.addTab();
    await nextTick();
    store.setActiveTab(original);
    await nextTick();
    expect(undo(view)).toBe(true);
    expect(store.content).toBe('A');

    view.dispatch({ changes: { from: 1, insert: ' again' } });
    store.loadFile('A again', '/docs/b.md');
    await nextTick();
    expect(undo(view)).toBe(false);
    expect(store.activeTab).toMatchObject({ content: 'A again', filePath: '/docs/b.md', isDirty: false });
  } finally {
    wrapper.unmount();
  }
});
