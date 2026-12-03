import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import Prism from 'prismjs';
import { useEditorStore } from '../stores/editor';
import MarkdownPreview from './MarkdownPreview.vue';

// Unlike MarkdownPreview.test.ts this one keeps the real Prism: what it checks
// is how often the preview calls it.
vi.mock('../services/mermaidRenderer', () => ({
  renderMermaidBlocks: vi.fn().mockResolvedValue(undefined),
}));

const JS = '```js\nconst answer = 42;\n```';
const PY = '```python\nx = 1\n```';
const doc = (...parts: string[]) => parts.join('\n\nSome prose between the blocks.\n\n') + '\n';

let wrapper: VueWrapper | null = null;

beforeEach(() => setActivePinia(createPinia()));
afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** Lets the debounced render and its async tail (language loading) finish. */
async function settled() {
  await pause(220);
  await flushPromises();
  await pause(30);
}

const codeOf = (language: string) =>
  wrapper!.element.querySelector(`pre code.language-${language}`) as HTMLElement;

async function mountPreview(markdown: string) {
  const store = useEditorStore();
  store.loadFile(markdown, '/docs/note.md');
  wrapper = mount(MarkdownPreview, { attachTo: document.body });
  await settled();
  await vi.waitFor(() => {
    for (const code of wrapper!.element.querySelectorAll('pre code[class*="language-"]')) {
      expect(code.querySelector('.token')).not.toBeNull();
    }
  });
  return store;
}

describe('syntax highlighting while the document is edited', () => {
  it('highlights the code blocks of the first render', async () => {
    await mountPreview(doc(JS, PY));
    expect(codeOf('js').querySelector('.token.keyword')?.textContent).toBe('const');
    expect(codeOf('python').querySelector('.token.number')?.textContent).toBe('1');
  });

  // The preview swaps in only the top-level blocks that changed, so that
  // unchanged ones keep their DOM. Re-highlighting them anyway re-tokenises
  // every block on every pause in typing and throws away the nodes — and any
  // text selected inside them.
  it('does not touch code blocks an edit left alone', async () => {
    const store = await mountPreview(doc(JS, PY));
    const jsToken = codeOf('js').querySelector('.token')!;
    const pyToken = codeOf('python').querySelector('.token')!;
    const highlight = vi.spyOn(Prism, 'highlightElement');

    store.updateContent(doc(JS, PY) + '\nA new paragraph at the end.\n');
    await settled();

    expect(wrapper!.element.textContent).toContain('A new paragraph at the end.');
    expect(highlight).not.toHaveBeenCalled();
    expect(codeOf('js').querySelector('.token')).toBe(jsToken);
    expect(codeOf('python').querySelector('.token')).toBe(pyToken);
  });

  it('highlights only the block that changed', async () => {
    const store = await mountPreview(doc(JS, PY));
    const jsToken = codeOf('js').querySelector('.token')!;
    const highlight = vi.spyOn(Prism, 'highlightElement');

    store.updateContent(doc(JS, '```python\nx = 2\n```'));
    await settled();

    expect(highlight).toHaveBeenCalledTimes(1);
    expect(highlight.mock.calls[0][0]).toBe(codeOf('python'));
    expect(codeOf('python').querySelector('.token.number')?.textContent).toBe('2');
    expect(codeOf('js').querySelector('.token')).toBe(jsToken);
  });

  it('highlights a block added by an edit and leaves the others', async () => {
    const store = await mountPreview(doc(JS));
    const jsToken = codeOf('js').querySelector('.token')!;
    const highlight = vi.spyOn(Prism, 'highlightElement');

    store.updateContent(doc(JS, PY));
    await settled();
    await vi.waitFor(() => expect(codeOf('python').querySelector('.token')).not.toBeNull());

    expect(highlight).toHaveBeenCalledTimes(1);
    expect(codeOf('js').querySelector('.token')).toBe(jsToken);
  });

  it('highlights everything again when the whole preview is rebuilt', async () => {
    const store = await mountPreview(doc(JS, PY));
    const highlight = vi.spyOn(Prism, 'highlightElement');

    store.loadFile(doc(JS, PY), '/docs/other.md'); // a different file: nothing is reused
    await settled();
    await vi.waitFor(() => {
      expect(codeOf('js').querySelector('.token')).not.toBeNull();
      expect(codeOf('python').querySelector('.token')).not.toBeNull();
    });

    expect(highlight).toHaveBeenCalledTimes(2);
  });
});
