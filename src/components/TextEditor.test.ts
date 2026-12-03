import { undo } from '@codemirror/commands';
import { EditorView } from '@codemirror/view';
import { mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
import { describe, expect, it } from 'vitest';
import { useEditorStore } from '../stores/editor';
import { searchHighlightField, setSearchHighlights } from '../composables/useCodeMirror';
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

// The store changes the active document's text from outside the editor — a
// click on a preview checkbox, a reload after the file changed on disk. The
// editor has to take that as an edit to the changed span, not as a new
// document: replacing everything threw the caret to the top, so the next
// keystroke landed at the start of the file, and dropped the search highlights.
describe('external changes to the open document', () => {
  const doc = 'intro line\n- [ ] task\nmiddle line\nlast line here\n';

  /** Mounts the editor over `doc`, with the caret/selection placed by `place`. */
  function openEditor(place: { anchor: number; head?: number }) {
    setActivePinia(createPinia());
    const store = useEditorStore();
    store.loadFile(doc, '/docs/note.md');
    const wrapper = mount(TextEditor);
    const view = EditorView.findFromDOM(wrapper.get('.cm-content').element as HTMLElement)!;
    view.dispatch({ selection: place });
    return { store, wrapper, view };
  }

  it('keeps the caret where it was when text elsewhere is rewritten in place', async () => {
    const caret = doc.indexOf('last');
    const { store, wrapper, view } = openEditor({ anchor: caret });
    try {
      store.updateContent(doc.replace('[ ]', '[x]'));
      await nextTick();

      expect(view.state.doc.toString()).toBe(doc.replace('[ ]', '[x]'));
      expect(view.state.selection.main.head).toBe(caret);
    } finally {
      wrapper.unmount();
    }
  });

  it('moves the caret along with text inserted before it', async () => {
    const caret = doc.indexOf('last') + 2;
    const { store, wrapper, view } = openEditor({ anchor: caret });
    try {
      const added = 'a new first paragraph\n';
      store.updateContent(added + doc);
      await nextTick();

      expect(view.state.selection.main.head).toBe(caret + added.length);
      expect(view.state.sliceDoc(view.state.selection.main.head, view.state.selection.main.head + 2)).toBe('st');
    } finally {
      wrapper.unmount();
    }
  });

  it('leaves the caret alone when only later text changes', async () => {
    const caret = doc.indexOf('middle');
    const { store, wrapper, view } = openEditor({ anchor: caret });
    try {
      store.updateContent(doc.replace('last line here', 'last line, rewritten after a reload'));
      await nextTick();

      expect(view.state.selection.main.head).toBe(caret);
    } finally {
      wrapper.unmount();
    }
  });

  it('keeps a selection that the change does not touch', async () => {
    const anchor = doc.indexOf('middle');
    const { store, wrapper, view } = openEditor({ anchor, head: anchor + 6 });
    try {
      store.updateContent(doc.replace('[ ]', '[x]'));
      await nextTick();

      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe('middle');
    } finally {
      wrapper.unmount();
    }
  });

  it('does not send a caret inside the rewritten span to the top of the document', async () => {
    const caret = doc.indexOf('task') + 2;
    const { store, wrapper, view } = openEditor({ anchor: caret });
    try {
      store.updateContent(doc.replace('task', 'a much longer task'));
      await nextTick();

      expect(view.state.selection.main.head).toBeGreaterThan(doc.indexOf('- [ ]'));
      expect(view.state.selection.main.head).toBeLessThanOrEqual(view.state.doc.toString().indexOf('\nmiddle'));
    } finally {
      wrapper.unmount();
    }
  });

  it('keeps search highlights on text the change does not touch', async () => {
    const { store, wrapper, view } = openEditor({ anchor: 0 });
    try {
      const at = doc.indexOf('line', doc.indexOf('last'));
      view.dispatch({ effects: setSearchHighlights.of({ matches: [{ from: at, to: at + 4 }], current: 0 }) });
      expect(view.state.field(searchHighlightField).size).toBe(1);

      store.updateContent(doc.replace('[ ]', '[x]'));
      await nextTick();

      expect(view.state.field(searchHighlightField).size).toBe(1);
    } finally {
      wrapper.unmount();
    }
  });
});
