import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import { nextTick } from 'vue';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import EditorLayout from './EditorLayout.vue';
import TextEditor from './TextEditor.vue';
import MarkdownPreview from './MarkdownPreview.vue';

// The preview does not render while the layout is `focus`, and the pane is
// positioned from the anchors a render attaches. Both halves are tested apart
// elsewhere, each against a stand-in for the other; this puts the real ones
// together: coming back from `focus` must position the preview from the text
// as it is now, not as it was when the pane was last on screen.
let wrapper: VueWrapper | null = null;

beforeEach(() => {
  localStorage.clear();
  setActivePinia(createPinia());
  vi.useFakeTimers();
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
  vi.useRealTimers();
  localStorage.clear();
});

async function mountInFocus(markdown: string) {
  const settings = useSettingsStore();
  settings.setLayoutMode('focus');
  const store = useEditorStore();
  store.loadFile(markdown, '/docs/note.md');
  wrapper = mount(EditorLayout, {
    props: { layoutMode: 'focus' },
    slots: { editor: TextEditor, preview: MarkdownPreview },
    attachTo: document.body,
  });
  await vi.advanceTimersByTimeAsync(300);
  await flushPromises();
  return { settings, store };
}

/** Records what the preview holds each time its scroll position is written. */
function watchPositioning() {
  const preview = wrapper!.get('.preview-content').element as HTMLElement;
  const writes: { text: string; anchored: number }[] = [];
  Object.defineProperty(preview, 'scrollTop', {
    configurable: true,
    get: () => 0,
    set: () => {
      writes.push({
        text: preview.textContent ?? '',
        anchored: preview.querySelectorAll('[data-source-line]').length,
      });
    },
  });
  return { preview, writes };
}

async function switchTo(settings: ReturnType<typeof useSettingsStore>, layout: 'split' | 'preview' | 'focus') {
  settings.setLayoutMode(layout);
  await wrapper!.setProps({ layoutMode: layout });
  await nextTick();
  await flushPromises();
  await vi.advanceTimersByTimeAsync(50);
  await flushPromises();
}

describe('leaving focus', () => {
  it('has rendered nothing while focus lasted', async () => {
    const { store } = await mountInFocus('# Title\n\nold text');
    store.updateContent('# Title\n\nnew text');
    await vi.advanceTimersByTimeAsync(500);

    expect(wrapper!.get('.preview-content').element.innerHTML).toBe('');
  });

  it('positions the preview only after it shows the text typed in focus', async () => {
    const { settings, store } = await mountInFocus('# Title\n\nold text');
    store.updateContent('# Title\n\nnew text, typed in focus');
    await vi.advanceTimersByTimeAsync(500);
    const { preview, writes } = watchPositioning();

    await switchTo(settings, 'preview');

    expect(writes.length).toBeGreaterThan(0);
    // Every write found the finished render: the new text with its anchors.
    for (const write of writes) {
      expect(write.text).toContain('new text, typed in focus');
      expect(write.anchored).toBeGreaterThan(0);
    }
    expect(preview.textContent).not.toContain('old text');
  });

  it('does the same when the preview comes back beside the editor', async () => {
    const { settings, store } = await mountInFocus('# Title\n\nold text');
    store.updateContent('# Title\n\nnew text, typed in focus');
    await vi.advanceTimersByTimeAsync(500);
    const { writes } = watchPositioning();

    await switchTo(settings, 'split');
    // The editor is measured on the next frame; let it run.
    await vi.advanceTimersByTimeAsync(50);
    await flushPromises();

    expect(wrapper!.get('.preview-content').element.textContent).toContain('new text, typed in focus');
    for (const write of writes) expect(write.text).toContain('new text, typed in focus');
  });

  it('has the preview up to date without a delay once it is shown', async () => {
    const { settings, store } = await mountInFocus('# Title\n\nold text');
    store.updateContent('# Title\n\nnew text, typed in focus');
    await vi.advanceTimersByTimeAsync(500);

    settings.setLayoutMode('preview');
    await wrapper!.setProps({ layoutMode: 'preview' });
    await flushPromises();

    expect(wrapper!.get('.preview-content').element.textContent).toContain('new text, typed in focus');
  });
});
