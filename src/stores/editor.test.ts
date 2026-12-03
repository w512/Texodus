import { beforeEach, describe, expect, it } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useEditorStore } from './editor';
import { defaultLineEnding } from '../utils/lineEndings';

beforeEach(() => {
  setActivePinia(createPinia());
});

describe('editor store', () => {
  it('starts with a single blank active tab', () => {
    const store = useEditorStore();
    expect(store.tabs).toHaveLength(1);
    expect(store.activeTabId).toBe(store.tabs[0].id);
    expect(store.content).toBe('');
    expect(store.filePath).toBeNull();
    expect(store.isDirty).toBe(false);
  });

  it('updateContent marks the active tab dirty', () => {
    const store = useEditorStore();
    store.updateContent('hello');
    expect(store.content).toBe('hello');
    expect(store.isDirty).toBe(true);
  });

  it('loadFile replaces content and clears the dirty flag', () => {
    const store = useEditorStore();
    store.updateContent('draft');
    store.loadFile('# saved', '/tmp/a.md');
    expect(store.content).toBe('# saved');
    expect(store.filePath).toBe('/tmp/a.md');
    expect(store.isDirty).toBe(false);
  });

  it('addTab inserts after the active tab and focuses it', () => {
    const store = useEditorStore();
    const first = store.activeTabId;
    const second = store.addTab({ content: 'b' });
    expect(store.activeTabId).toBe(second);

    // Insert a third while the *first* tab is active — it must land between.
    store.setActiveTab(first);
    const third = store.addTab({ content: 'c' });
    expect(store.tabs.map((t) => t.id)).toEqual([first, third, second]);
  });

  it('closing the only tab resets it in place instead of emptying the array', () => {
    const store = useEditorStore();
    const id = store.activeTabId;
    store.loadFile('content', '/tmp/a.md');
    store.closeTab(id);
    expect(store.tabs).toHaveLength(1);
    expect(store.tabs[0].id).toBe(id);
    expect(store.content).toBe('');
    expect(store.filePath).toBeNull();
  });

  it('closing the active tab focuses the right neighbour, then falls back left', () => {
    const store = useEditorStore();
    const a = store.activeTabId;
    const b = store.addTab();
    const c = store.addTab();
    // Order is [a, b, c] (each added right after the then-active tab).

    store.setActiveTab(b);
    store.closeTab(b);
    expect(store.activeTabId).toBe(c);

    store.closeTab(c);
    expect(store.activeTabId).toBe(a);
  });

  it('closing an inactive tab keeps the current focus', () => {
    const store = useEditorStore();
    const a = store.activeTabId;
    const b = store.addTab();
    store.closeTab(a);
    expect(store.activeTabId).toBe(b);
  });

  it('cycles through tabs in both directions', () => {
    const store = useEditorStore();
    const a = store.activeTabId;
    const b = store.addTab();
    store.activateNextTab();
    expect(store.activeTabId).toBe(a);
    store.activatePreviousTab();
    expect(store.activeTabId).toBe(b);
  });

  it('anyTabDirty reflects background tabs', () => {
    const store = useEditorStore();
    store.updateContent('x');
    store.addTab();
    expect(store.isDirty).toBe(false);
    expect(store.anyTabDirty).toBe(true);
  });

  describe('closeOtherTabs', () => {
    it('removes every tab except the given one', () => {
      const store = useEditorStore();
      const _a = store.activeTabId;
      const b = store.addTab({ content: 'b' });
      const _c = store.addTab({ content: 'c' });
      store.closeOtherTabs(b);
      expect(store.tabs[0].id).toBe(b);
      expect(store.activeTabId).toBe(b);
    });

    // The store promises at least one tab. An id that is no longer there — a
    // tab closed while the prompts ahead of "Close Other Tabs" were open —
    // used to leave none, and `activeTab` with it.
    it('changes nothing for an id that is not a tab', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      const b = store.addTab({ content: 'b' });
      store.closeOtherTabs('gone');
      expect(store.tabs.map((t) => t.id)).toEqual([a, b]);
      expect(store.activeTabId).toBe(b);
      expect(store.activeTab.content).toBe('b');
    });
  });

  describe('closeTabsToTheRight', () => {
    it('removes tabs after the given one', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      const b = store.addTab();
      const _c = store.addTab();
      const _d = store.addTab();
      store.closeTabsToTheRight(b);
      expect(store.tabs.map((t) => t.id)).toEqual([a, b]);
      expect(store.activeTabId).toBe(b);
    });

    it('changes nothing for an id that is not a tab', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      const b = store.addTab();
      store.closeTabsToTheRight('gone');
      expect(store.tabs.map((t) => t.id)).toEqual([a, b]);
    });

    it('does nothing when the tab is already last', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      const b = store.addTab();
      store.closeTabsToTheRight(b);
      expect(store.tabs.map((t) => t.id)).toEqual([a, b]);
    });
  });

  describe('duplicateTab', () => {
    it('creates a copy after the original and activates it', () => {
      const store = useEditorStore();
      store.loadFile('hello', '/tmp/a.md');
      const a = store.activeTabId;
      const dup = store.duplicateTab(a);
      expect(dup).not.toBe(a);
      expect(store.tabs).toHaveLength(2);
      expect(store.tabs[0].id).toBe(a);
      expect(store.tabs[1].id).toBe(dup);
      expect(store.activeTabId).toBe(dup);
    });

    // Inheriting filePath would create a second buffer of the same file: the
    // two tabs diverge on edit and race to overwrite each other on save.
    it('copies the content but not the file path, and marks the copy dirty', () => {
      const store = useEditorStore();
      store.loadFile('world', '/tmp/note.md');
      const a = store.activeTabId;
      store.duplicateTab(a);
      const dup = store.tabs[1];
      expect(dup.content).toBe('world');
      expect(dup.filePath).toBeNull();
      expect(dup.isDirty).toBe(true);
      // The original is untouched.
      expect(store.tabs[0].filePath).toBe('/tmp/note.md');
      expect(store.tabs[0].isDirty).toBe(false);
    });

    it('never leaves two tabs pointing at one file', () => {
      const store = useEditorStore();
      store.loadFile('world', '/tmp/note.md');
      store.duplicateTab(store.activeTabId);
      const paths = store.tabs.map((t) => t.filePath).filter(Boolean);
      expect(new Set(paths).size).toBe(paths.length);
    });

    it('keeps an empty duplicate clean', () => {
      const store = useEditorStore();
      const dup = store.duplicateTab(store.activeTabId);
      expect(store.tabs.find((t) => t.id === dup)?.isDirty).toBe(false);
    });

    it('can duplicate a non-active tab', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      store.addTab({ content: 'b' });
      const b = store.activeTabId;
      store.setActiveTab(a);
      store.duplicateTab(b);
      // [a, b, dup-of-b]
      expect(store.tabs[1].id).toBe(b);
      expect(store.tabs[2].content).toBe('b');
    });
  });

  describe('moveTab', () => {
    it('moves a tab before the target', () => {
      const store = useEditorStore();
      const a = store.activeTabId;
      const b = store.addTab();
      const c = store.addTab();
      // [a, b, c] → move c before a → [c, a, b]
      store.moveTab(c, a);
      expect(store.tabs.map((t) => t.id)).toEqual([c, a, b]);
    });

    it('moves a tab to end when beforeId not found', () => {
      const store = useEditorStore();
        const a = store.activeTabId;
        const b = store.addTab();
        const c = store.addTab();
        // [a, b, c] → move a before 'nonexistent' → [b, c, a]
      store.moveTab(a, 'nonexistent');
      expect(store.tabs.map((t) => t.id)).toEqual([b, c, a]);
    });
  });
});

// Regression: CodeMirror normalises every document to LF, so a buffer holding
// raw CRLF is reported back as an edit the moment the view is populated — the
// tab goes dirty on open and the file watcher then sees buffer ≠ disk and
// raises a bogus "File changed on disk" conflict (GitHub issue #7, Windows).
describe('line endings', () => {
  it('loadFile keeps the buffer LF and remembers the file ending', () => {
    const store = useEditorStore();
    store.loadFile('# Title\r\n\r\nBody\r\n', '/docs/note.md');
    expect(store.content).toBe('# Title\n\nBody\n');
    expect(store.lineEnding).toBe('\r\n');
    expect(store.isDirty).toBe(false);
  });

  it('re-applies the original ending when writing back to disk', () => {
    const store = useEditorStore();
    store.loadFile('a\r\nb\r\n', '/docs/note.md');
    store.updateContent('a\nb\nc\n');
    expect(store.diskContent).toBe('a\r\nb\r\nc\r\n');
  });

  it('leaves an LF document alone', () => {
    const store = useEditorStore();
    store.loadFile('a\nb\n', '/docs/note.md');
    expect(store.lineEnding).toBe('\n');
    expect(store.diskContent).toBe('a\nb\n');
  });

  it('does not report a phantom edit when the editor echoes a CRLF file back', () => {
    const store = useEditorStore();
    store.loadFile('a\r\nb\r\n', '/docs/note.md');
    // What CodeMirror hands back from its (normalised) document.
    store.updateContent(store.content);
    expect(store.isDirty).toBe(false);
  });

  it('loadTabFile records the ending of the tab it targets', () => {
    const store = useEditorStore();
    const id = store.addTab();
    store.loadTabFile(id, 'x\r\ny', '/docs/other.md');
    const tab = store.tabs.find((t) => t.id === id)!;
    expect(tab.content).toBe('x\ny');
    expect(tab.lineEnding).toBe('\r\n');
  });

  it('addTab detects the ending of the text it is given', () => {
    const store = useEditorStore();
    const id = store.addTab({ content: 'x\r\ny', filePath: '/docs/other.md', isDirty: false });
    const tab = store.tabs.find((t) => t.id === id)!;
    expect(tab.content).toBe('x\ny');
    expect(tab.lineEnding).toBe('\r\n');
  });

  it('duplicateTab inherits the source ending despite copying LF text', () => {
    const store = useEditorStore();
    store.loadFile('a\r\nb', '/docs/note.md');
    const copy = store.duplicateTab(store.activeTabId);
    expect(store.tabs.find((t) => t.id === copy)!.lineEnding).toBe('\r\n');
  });

  it('resets a blank tab back to the platform default', () => {
    const store = useEditorStore();
    store.loadFile('a\r\nb', '/docs/note.md');
    store.reset();
    expect(store.lineEnding).toBe(defaultLineEnding());
  });
});
