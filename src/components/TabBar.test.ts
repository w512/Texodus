import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { mount, type VueWrapper } from '@vue/test-utils';
import { nextTick } from 'vue';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import TabBar from './TabBar.vue';

// Layout used by the geometry stub below: a 800×32 bar, tabs 100px wide laid
// out in store order — a [0–100], b [100–200], c [200–300], d [300–400].
const TAB_WIDTH = 100;
const BAR = { left: 0, right: 800, top: 0, bottom: 32 };
const MID_Y = 16;

let wrapper: VueWrapper | null = null;

function rect(left: number, right: number, top: number, bottom: number): DOMRect {
  return {
    left, right, top, bottom, x: left, y: top, width: right - left, height: bottom - top,
    toJSON: () => ({}),
  } as DOMRect;
}

/** Opens `names` as tabs (the first one active) and mounts the bar over them. */
function mountTabBar(names = ['a', 'b', 'c', 'd']) {
  setActivePinia(createPinia());
  useSettingsStore().setDocumentMode('tabs');
  const store = useEditorStore();
  store.loadFile('', `/t/${names[0]}.md`);
  const first = store.activeTabId;
  for (const name of names.slice(1)) store.addTab({ content: '', filePath: `/t/${name}.md` });
  store.setActiveTab(first);

  // jsdom lays nothing out: report the geometry the drag logic measures.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    if (this.classList.contains('tab-bar')) return rect(BAR.left, BAR.right, BAR.top, BAR.bottom);
    const index = store.tabs.findIndex((tab) => tab.id === this.dataset.tabId);
    if (index >= 0) return rect(index * TAB_WIDTH, (index + 1) * TAB_WIDTH, BAR.top, BAR.bottom);
    return rect(0, 0, 0, 0);
  });

  wrapper = mount(TabBar, { attachTo: document.body });

  // jsdom has no hit testing either. Answer like a browser would for this
  // layout, so code that asks the document what is under the pointer sees the
  // same thing as the geometry above.
  Object.defineProperty(document, 'elementFromPoint', {
    configurable: true,
    value: (x: number, y: number): Element | null => {
      const bar = wrapper!.get('.tab-bar').element;
      if (y < BAR.top || y > BAR.bottom || x < BAR.left || x > BAR.right) return document.body;
      const tab = store.tabs[Math.floor(x / TAB_WIDTH)];
      return tab ? bar.querySelector(`[data-tab-id="${tab.id}"]`) : bar;
    },
  });
  return { store, wrapper };
}

const order = (store: ReturnType<typeof useEditorStore>) =>
  store.tabs.map((tab) => tab.filePath!.replace(/^\/t\//, '').replace(/\.md$/, '')).join('');

const tabElement = (name: string): HTMLElement =>
  wrapper!.find(`[data-tab-id="${useEditorStore().tabs.find((t) => t.filePath === `/t/${name}.md`)!.id}"]`).element as HTMLElement;

function pointer(type: string, target: EventTarget, x: number, y = MID_Y) {
  target.dispatchEvent(new PointerEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0, pointerId: 1 }));
}

/** Presses on tab `name` at `fromX`, drags to each of `path` in turn and releases at the last. */
async function drag(name: string, fromX: number, path: number[], y = MID_Y) {
  pointer('pointerdown', tabElement(name), fromX);
  for (const x of path) {
    pointer('pointermove', window, x, y);
    await nextTick();
  }
  pointer('pointerup', window, path[path.length - 1], y);
  await nextTick();
}

beforeEach(() => vi.useFakeTimers());

afterEach(() => {
  delete (document as { elementFromPoint?: unknown }).elementFromPoint;
  wrapper?.unmount();
  wrapper = null;
  vi.useRealTimers();
});

describe('reordering tabs by dragging', () => {
  // The reported bug: a few pixels of movement while clicking a tab turned
  // into "drop at the end", because hovering the dragged tab itself and
  // hovering past the last tab were the same state.
  it('leaves a tab where it is when it is released over itself', async () => {
    const { store } = mountTabBar();
    await drag('b', 150, [154, 160, 148]);
    expect(order(store)).toBe('abcd');
  });

  it('leaves the tab in place for a drag that ends in the half it already occupies', async () => {
    const { store } = mountTabBar();
    await drag('c', 250, [230, 245]);
    expect(order(store)).toBe('abcd');
  });

  it('moves a tab right by one place once the pointer passes the middle of its neighbour', async () => {
    const { store } = mountTabBar();
    await drag('b', 150, [210, 260]);
    expect(order(store)).toBe('acbd');
  });

  it('does not move it yet while the pointer is still in the near half of that neighbour', async () => {
    const { store } = mountTabBar();
    await drag('b', 150, [210, 240]);
    expect(order(store)).toBe('abcd');
  });

  it('moves a tab left by one place from the near half of its neighbour', async () => {
    const { store } = mountTabBar();
    await drag('c', 250, [190, 120]);
    expect(order(store)).toBe('acbd');
  });

  it('moves a tab several places, to the side of the neighbour the pointer is on', async () => {
    const left = mountTabBar();
    await drag('d', 350, [200, 130]); // left half of b
    expect(order(left.store)).toBe('adbc');
    wrapper!.unmount();

    const right = mountTabBar();
    await drag('d', 350, [200, 170]); // right half of b
    expect(order(right.store)).toBe('abdc');
  });

  it('moves a tab to the very start from the left half of the first tab', async () => {
    const { store } = mountTabBar();
    await drag('c', 250, [100, 20]);
    expect(order(store)).toBe('cabd');
  });

  it('moves a tab to the end when released past the last tab', async () => {
    const { store } = mountTabBar();
    await drag('a', 50, [300, 700]);
    expect(order(store)).toBe('bcda');
  });

  it('moves a tab to the end from the far half of the last tab', async () => {
    const { store } = mountTabBar();
    await drag('a', 50, [390]);
    expect(order(store)).toBe('bcda');
  });

  it('keeps the last tab last when it is dragged past the end', async () => {
    const { store } = mountTabBar();
    await drag('d', 350, [600, 760]);
    expect(order(store)).toBe('abcd');
  });

  it('does nothing when released away from the tab bar', async () => {
    const { store } = mountTabBar();
    await drag('b', 150, [300, 500], 300); // dragged down into the editor
    expect(order(store)).toBe('abcd');
  });

  it('puts the tab back where it was if the pointer returns over itself or leaves and returns', async () => {
    const { store } = mountTabBar();
    pointer('pointerdown', tabElement('b'), 150);
    pointer('pointermove', window, 350); // would land after d …
    await nextTick();
    pointer('pointermove', window, 150, 300); // … then leaves the bar …
    await nextTick();
    pointer('pointerup', window, 150, 300); // … and is released there
    await nextTick();
    expect(order(store)).toBe('abcd');
  });

  it('abandons the drag when the browser cancels the pointer', async () => {
    const { store } = mountTabBar();
    pointer('pointerdown', tabElement('a'), 50);
    pointer('pointermove', window, 350);
    await nextTick();
    pointer('pointercancel', window, 350);
    await nextTick();
    expect(order(store)).toBe('abcd');
  });

  it('does not start a drag for movement under the threshold', async () => {
    const { store } = mountTabBar();
    pointer('pointerdown', tabElement('a'), 50);
    pointer('pointermove', window, 53);
    await nextTick();
    expect(tabElement('a').classList.contains('dragging')).toBe(false);
    pointer('pointerup', window, 390);
    expect(order(store)).toBe('abcd');
  });

  describe('drop indicator', () => {
    const marked = () => wrapper!.findAll('.tab').map((tab) => tab.classes().filter((c) => c.startsWith('drag-over')).join('+'));

    it('marks the tab the dragged one would land before', async () => {
      mountTabBar();
      pointer('pointerdown', tabElement('a'), 50);
      pointer('pointermove', window, 230); // left half of c
      await nextTick();
      expect(marked()).toEqual(['', '', 'drag-over', '']);
      expect(tabElement('a').classList.contains('dragging')).toBe(true);
    });

    it('marks the end of the bar when the tab would land last', async () => {
      mountTabBar();
      pointer('pointerdown', tabElement('a'), 50);
      pointer('pointermove', window, 700);
      await nextTick();
      expect(marked()).toEqual(['', '', '', 'drag-over-end']);
    });

    it('marks nothing where a release would leave the tab in place', async () => {
      mountTabBar();
      pointer('pointerdown', tabElement('b'), 150);
      pointer('pointermove', window, 160);
      await nextTick();
      expect(marked()).toEqual(['', '', '', '']);
      pointer('pointermove', window, 270); // right half of c → after c
      await nextTick();
      expect(marked()).toEqual(['', '', '', 'drag-over']);
      pointer('pointermove', window, 240); // left half of c → still b's own slot
      await nextTick();
      expect(marked()).toEqual(['', '', '', '']);
    });

    it('is gone once the drag ends', async () => {
      mountTabBar();
      await drag('a', 50, [230, 240]);
      expect(marked().every((classes) => classes === '')).toBe(true);
      expect(tabElement('c').classList.contains('dragging')).toBe(false);
    });
  });
});

describe('clicks after a drag', () => {
  /** The browser sends `click` to the nearest common ancestor of where the
   *  pointer went down and where it came up. */
  function clickOn(target: Element) {
    target.dispatchEvent(new MouseEvent('click', { bubbles: true, button: 0 }));
  }

  it('does not treat the click that ends a drag over the same tab as a selection', async () => {
    const { store } = mountTabBar();
    const active = store.activeTabId;
    await drag('b', 150, [160]);
    clickOn(tabElement('b')); // down and up on the same tab: the click lands on it
    await vi.advanceTimersByTimeAsync(0);

    expect(store.activeTabId).toBe(active);
  });

  it('still honours the next click, even though the one ending a reorder never reached a tab', async () => {
    const { store } = mountTabBar();
    await drag('a', 50, [230, 240]); // released over c: the click goes to the bar, not to a tab
    clickOn(wrapper!.get('.tab-bar').element);
    await vi.advanceTimersByTimeAsync(0);

    clickOn(tabElement('d'));
    await nextTick();

    expect(store.filePath).toBe('/t/d.md');
  });

  it('still honours the next click after a drag that was abandoned', async () => {
    const { store } = mountTabBar();
    pointer('pointerdown', tabElement('a'), 50);
    pointer('pointermove', window, 350);
    pointer('pointercancel', window, 350);
    await vi.advanceTimersByTimeAsync(0);

    clickOn(tabElement('c'));
    await nextTick();

    expect(store.filePath).toBe('/t/c.md');
  });

  it('selects a tab on a plain click', async () => {
    const { store } = mountTabBar();
    pointer('pointerdown', tabElement('c'), 250);
    pointer('pointerup', window, 250);
    clickOn(tabElement('c'));
    await nextTick();
    expect(store.filePath).toBe('/t/c.md');
  });
});
