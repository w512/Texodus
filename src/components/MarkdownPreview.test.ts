import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount } from '@vue/test-utils';
import { nextTick } from 'vue';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { renderMermaidBlocks } from '../services/mermaidRenderer';
import MarkdownPreview from './MarkdownPreview.vue';
import { convertFileSrc } from '@tauri-apps/api/core';

// The heavy render extras are irrelevant to link handling and pull in large
// lazy chunks.
vi.mock('../services/mermaidRenderer', () => ({
  renderMermaidBlocks: vi.fn().mockResolvedValue(undefined),
}));
vi.mock('../services/prismHighlighter', () => ({
  ensurePrismLanguages: vi.fn().mockResolvedValue(undefined),
  hasPendingHighlights: vi.fn().mockReturnValue(false),
  highlightUnder: vi.fn(),
}));

const openInOs = vi.fn();
vi.mock('@tauri-apps/plugin-shell', () => ({ open: (target: string) => openInOs(target) }));

beforeEach(() => {
  setActivePinia(createPinia());
  vi.useFakeTimers();
});

/** Mounts the preview over `markdown` and waits out the render debounce. */
async function mountPreview(markdown: string) {
  const store = useEditorStore();
  store.loadFile(markdown, '/docs/note.md');
  const wrapper = mount(MarkdownPreview, { attachTo: document.body });
  await vi.advanceTimersByTimeAsync(200);
  await flushPromises();
  return wrapper;
}

describe('local image URL decoding', () => {
  it('converts the decoded filename to an asset URL', async () => {
    const wrapper = await mountPreview('![photo](my%20photo.png)');
    expect(convertFileSrc).toHaveBeenCalledWith('/docs/my photo.png');
    wrapper.unmount();
  });
});

describe('in-page anchors', () => {
  it('scrolls to the heading a table-of-contents link points at', async () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;

    const wrapper = await mountPreview('- [Second Section](#second-section)\n\n# First\n\n## Second Section\n');
    const heading = wrapper.element.querySelector('#second-section');
    expect(heading).not.toBeNull();

    await wrapper.get('a[href="#second-section"]').trigger('click');

    expect(scrollIntoView).toHaveBeenCalledOnce();
    expect(scrollIntoView.mock.instances[0]).toBe(heading);
    expect(openInOs).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it('resolves a percent-encoded fragment', async () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;

    const wrapper = await mountPreview('[go](#%D1%80%D0%B0%D0%B7%D0%B4%D0%B5%D0%BB)\n\n## Раздел\n');
    await wrapper.get('a').trigger('click');

    expect(scrollIntoView.mock.instances[0]).toBe(wrapper.element.querySelector('#раздел'));
    wrapper.unmount();
  });

  it('does nothing for a fragment with no matching heading', async () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;

    const wrapper = await mountPreview('[go](#nowhere)\n\n## Somewhere\n');
    await wrapper.get('a').trigger('click');

    expect(scrollIntoView).not.toHaveBeenCalled();
    expect(openInOs).not.toHaveBeenCalled();
    wrapper.unmount();
  });
});

describe('TeX preview', () => {
  it('renders inline math in the preview DOM', async () => {
    const wrapper = await mountPreview('Area: $\\pi r^2$');
    await vi.waitFor(() => {
      expect(wrapper.element.querySelector('math')).not.toBeNull();
    });
    expect(wrapper.element.querySelector('math msup')).not.toBeNull();
    wrapper.unmount();
  });
});

describe('hex color swatches', () => {
  it('shows swatches beside plain-text and inline-code colors, but not fenced code', async () => {
    // AC-COLOR-SWATCH-001: preview shows each text color as a swatch beside its hex value.
    const wrapper = await mountPreview('Palette: #f00 and #AABBCC; `#abc`\n\n```txt\n#def\n```');
    const swatches = Array.from(wrapper.element.querySelectorAll('[data-color-swatch]'));

    expect(swatches).toHaveLength(3);
    expect(swatches.map((swatch) => (swatch as HTMLElement).style.backgroundColor)).toEqual([
      'rgb(255, 0, 0)',
      'rgb(170, 187, 204)',
      'rgb(170, 187, 204)',
    ]);
    expect(wrapper.text()).toContain('#f00');
    expect(wrapper.text()).toContain('#AABBCC');
    expect(wrapper.element.querySelector('code')?.textContent).toBe('#abc');
    expect(wrapper.element.querySelector('[data-color-swatch] + code')?.textContent).toBe('#abc');
    expect(wrapper.element.querySelector('pre code')?.textContent).toBe('#def\n');
    expect(wrapper.element.querySelector('code [data-color-swatch]')).toBeNull();
    wrapper.unmount();
  });

  it('shows swatches for inline-code colors in table cells', async () => {
    // AC-COLOR-SWATCH-004: preview colors remain visible when hex values use inline code.
    const markdown = '| Rôle | Couleur |\n| --- | --- |\n| Primaire | `#315F70` |\n| Secondaire | `#52646C` |';
    const wrapper = await mountPreview(markdown);
    const swatches = Array.from(wrapper.element.querySelectorAll('td [data-color-swatch]'));

    expect(swatches.map((swatch) => (swatch as HTMLElement).style.backgroundColor)).toEqual([
      'rgb(49, 95, 112)',
      'rgb(82, 100, 108)',
    ]);
    expect(Array.from(wrapper.element.querySelectorAll('td code') as NodeListOf<HTMLElement>).map((code) => code.textContent)).toEqual([
      '#315F70',
      '#52646C',
    ]);
    wrapper.unmount();
  });
});

describe('task checkboxes', () => {
  // B20: text that only looks like a task (indented code, HTML and math blocks)
  // must not be counted, or the click lands on the wrong source line.
  it.each([
    ['indented code', 'Intro.\n\n    - [ ] in code\n\n- [ ] real\n', 'Intro.\n\n    - [ ] in code\n\n- [x] real\n'],
    ['an HTML block', '<div>\n- [ ] in html\n</div>\n\n- [ ] real\n', '<div>\n- [ ] in html\n</div>\n\n- [x] real\n'],
    ['a math block', '$\n- [ ] in math\n$\n\n- [ ] real\n', '$\n- [ ] in math\n$\n\n- [x] real\n'],
    [
      'a document with frontmatter',
      '---\ntitle: Notes\n---\n\n    - [ ] in code\n\n- [ ] real\n',
      '---\ntitle: Notes\n---\n\n    - [ ] in code\n\n- [x] real\n',
    ],
  ])('toggles the rendered checkbox, not a look-alike inside %s', async (_name, markdown, expected) => {
    const wrapper = await mountPreview(markdown);
    const inputs = wrapper.element.querySelectorAll('input[data-task]');
    expect(inputs).toHaveLength(1);

    await wrapper.get('input[data-task]').trigger('click');

    expect(useEditorStore().content).toBe(expected);
    wrapper.unmount();
  });

  it('toggles the clicked checkbox among several, in document order', async () => {
    const wrapper = await mountPreview('- [ ] a\n\nBreak.\n\n    - [ ] code\n\n- [x] b\n- [ ] c\n');
    const inputs = wrapper.element.querySelectorAll('input[data-task]');
    expect(inputs).toHaveLength(3);

    await wrapper.findAll('input[data-task]')[2].trigger('click');

    expect(useEditorStore().content).toBe('- [ ] a\n\nBreak.\n\n    - [ ] code\n\n- [x] b\n- [x] c\n');
    wrapper.unmount();
  });
});

// In `focus` the preview pane is not on screen, yet it re-rendered on every
// pause in typing: parse, sanitise, patch the DOM, mermaid, Prism, all for
// nobody. It now waits until it is shown again — and then renders at once,
// because the scroll position of the pane is restored from the new text.
describe('rendering while the preview is hidden', () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => localStorage.clear());

  /** Mounts the preview with the layout already set. */
  async function mountInLayout(layout: 'focus' | 'split' | 'preview', markdown: string) {
    setActivePinia(createPinia());
    const settings = useSettingsStore();
    settings.setLayoutMode(layout);
    const store = useEditorStore();
    store.loadFile(markdown, '/docs/note.md');
    const wrapper = mount(MarkdownPreview, { attachTo: document.body });
    await vi.advanceTimersByTimeAsync(300);
    await flushPromises();
    vi.mocked(renderMermaidBlocks).mockClear();
    return { settings, store, wrapper };
  }

  const settle = async () => {
    await vi.advanceTimersByTimeAsync(300);
    await flushPromises();
  };

  it('renders nothing in focus, however long the document is edited', async () => {
    const { store, wrapper } = await mountInLayout('focus', '# Title\n\nfirst version');
    expect(wrapper.element.innerHTML).toBe('');

    for (const text of ['one', 'two', 'three']) {
      store.updateContent(`# Title\n\n${text}`);
      await settle();
    }

    expect(wrapper.element.innerHTML).toBe('');
    expect(renderMermaidBlocks).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it('renders the latest text, once, as soon as focus is left', async () => {
    const { settings, store, wrapper } = await mountInLayout('focus', '# Title\n\nfirst version');
    for (const text of ['one', 'two', 'three']) {
      store.updateContent(`# Title\n\n${text}`);
      await settle();
    }

    settings.setLayoutMode('split');
    await nextTick();
    await flushPromises(); // no debounce to wait out: the pane is about to be positioned

    expect(wrapper.text()).toContain('three');
    expect(wrapper.text()).not.toContain('first version');
    expect(renderMermaidBlocks).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });

  it('does not render a pending edit that focus overtook', async () => {
    const { settings, store, wrapper } = await mountInLayout('split', 'before');
    store.updateContent('typed just before switching');
    await nextTick();
    settings.setLayoutMode('focus'); // inside the debounce window
    await settle();

    expect(wrapper.text()).toContain('before');
    expect(wrapper.text()).not.toContain('typed just before switching');
    expect(renderMermaidBlocks).not.toHaveBeenCalled();

    settings.setLayoutMode('preview');
    await nextTick();
    await flushPromises();
    expect(wrapper.text()).toContain('typed just before switching');
    wrapper.unmount();
  });

  it('keeps a theme or file change for later, and applies it when shown', async () => {
    const { settings, store, wrapper } = await mountInLayout('focus', 'one');
    store.loadFile('another file', '/docs/other.md');
    await settle();
    expect(wrapper.element.innerHTML).toBe('');

    settings.setLayoutMode('preview');
    await nextTick();
    await flushPromises();
    expect(wrapper.text()).toContain('another file');
    wrapper.unmount();
  });

  it.each(['split', 'preview'] as const)('still renders as before while the layout is %s', async (layout) => {
    const { store, wrapper } = await mountInLayout(layout, 'start');
    expect(wrapper.text()).toContain('start');

    store.updateContent('edited');
    await vi.advanceTimersByTimeAsync(50);
    expect(wrapper.text()).toContain('start'); // still inside the debounce
    await settle();

    expect(wrapper.text()).toContain('edited');
    wrapper.unmount();
  });

  it('does not delay a switch between the layouts that show the preview', async () => {
    const { settings, wrapper } = await mountInLayout('split', 'steady');
    settings.setLayoutMode('preview');
    await nextTick();

    expect(renderMermaidBlocks).not.toHaveBeenCalled(); // nothing was stale, nothing re-rendered
    expect(wrapper.text()).toContain('steady');
    wrapper.unmount();
  });
});
