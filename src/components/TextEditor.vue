<template>
  <div ref="containerRef" class="editor-textarea"></div>
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue';
import { type Tab, useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { useMarkdownPreview } from '../composables/useMarkdownPreview';
import { useResolvedTheme } from '../composables/useResolvedTheme';
import {
  createMarkdownEditor,
  createMarkdownState,
  reconfigureTheme,
  reconfigureThemeOnState,
  type ThemeOpts,
} from '../composables/useCodeMirror';
import { minimalChange } from '../utils/textDiff';
import type { EditorView } from '@codemirror/view';
import type { EditorState } from '@codemirror/state';

const editorStore = useEditorStore();
const settingsStore = useSettingsStore();
const { setEditorView, syncFromEditor } = useMarkdownPreview();
const { isDarkTheme } = useResolvedTheme();
const containerRef = ref<HTMLElement | null>(null);

let view: EditorView | null = null;

// Saved CodeMirror states for tabs that aren't currently in the view. The
// active tab's state lives in `view.state`; inactive tabs dehydrate here so
// switching back restores undo history, selection, and scroll position.
const tabStates = new Map<Tab, EditorState>();
let lastActiveTab: Tab | null = null;

const SCROLL_HIDE_DELAY = 1200;
let scrollHideTimer: ReturnType<typeof setTimeout> | null = null;

function currentThemeOpts(): ThemeOpts {
  return {
    dark: isDarkTheme.value,
    font: settingsStore.editorFont,
    fontSize: settingsStore.fontSize,
    lineHeight: settingsStore.lineHeight,
  };
}

function handleScroll() {
  if (!view) return;
  syncFromEditor();
  const el = view.scrollDOM;
  el.classList.add('is-scrolling');
  if (scrollHideTimer) clearTimeout(scrollHideTimer);
  scrollHideTimer = setTimeout(() => el.classList.remove('is-scrolling'), SCROLL_HIDE_DELAY);
}

function buildStateForContent(content: string): EditorState {
  return createMarkdownState({
    initialDoc: content,
    theme: currentThemeOpts(),
    onChange: (value) => editorStore.updateContent(value),
    onScroll: handleScroll,
  });
}

onMounted(() => {
  if (!containerRef.value) return;
  view = createMarkdownEditor({
    parent: containerRef.value,
    initialDoc: editorStore.content,
    theme: currentThemeOpts(),
    onChange: (value) => editorStore.updateContent(value),
    onScroll: handleScroll,
  });
  lastActiveTab = editorStore.activeTab;
  setEditorView(view);
});

// Opening a different file in the same tab creates a new document object.
watch(
  () => [editorStore.activeTab, editorStore.content] as const,
  ([tab, newContent]) => {
    if (!view) return;

    if (lastActiveTab !== tab) {
      if (lastActiveTab && editorStore.tabs.includes(lastActiveTab)) {
        tabStates.set(lastActiveTab, view.state);
      }
      const cached = tabStates.get(tab);
      tabStates.delete(tab);
      const target = cached?.doc.toString() === newContent
        ? cached
        : buildStateForContent(newContent);
      view.setState(target);
    } else {
      // Same tab, new text from outside the editor (a preview checkbox, a
      // reload after the file changed on disk). Only the span that differs is
      // replaced: swapping the whole document would send the caret to the top
      // and drop the selection and search highlights, because none of them can
      // be mapped through a change that deletes everything.
      const change = minimalChange(view.state.doc.toString(), newContent);
      if (change) view.dispatch({ changes: change });
    }
    lastActiveTab = tab;
  },
);

// Prune cached states for closed tabs so they don't pin memory.
watch(
  () => editorStore.tabs.slice(),
  () => {
    const live = new Set(editorStore.tabs);
    for (const tab of tabStates.keys()) {
      if (!live.has(tab)) tabStates.delete(tab);
    }
  },
);

// Reactive theme + font: reconfigure the theme compartment in place rather
// than rebuilding state, so cursor/selection survive the swap. Apply the
// reconfigure to dehydrated tab states too — otherwise switching to an old
// tab after a theme change would show the previous theme.
watch(
  [
    () => isDarkTheme.value,
    () => settingsStore.colorScheme,
    () => settingsStore.editorFont,
    () => settingsStore.fontSize,
    () => settingsStore.lineHeight,
  ],
  () => {
    if (!view) return;
    const opts = currentThemeOpts();
    reconfigureTheme(view, opts);
    for (const [tab, st] of tabStates) {
      tabStates.set(tab, reconfigureThemeOnState(st, opts));
    }
  },
);

// The text column width is applied as padding on .cm-scroller, which resizes
// the content without resizing the scroller — the only box CodeMirror
// observes. Without a re-measure its height map stays on the old wrapping and
// clicks/selection land on the wrong lines until something else triggers one.
watch(
  [() => settingsStore.contentWidthMode, () => settingsStore.contentWidth],
  () => { view?.requestMeasure(); },
  { flush: 'post' },
);

onUnmounted(() => {
  view?.destroy();
  view = null;
  tabStates.clear();
  setEditorView(null);
  if (scrollHideTimer) clearTimeout(scrollHideTimer);
});
</script>

<style scoped>
.editor-textarea {
  width: 100%;
  height: 100%;
  background: var(--bg-color);
  color: var(--text-color);
  transition: background-color 0.25s, color 0.2s;
}
</style>
