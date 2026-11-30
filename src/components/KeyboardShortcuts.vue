<!-- Renderless component: only installs global keydown shortcuts. -->
<template />

<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue';
import { useMarkdownPreview } from '../composables/useMarkdownPreview';
import { useDocumentSearch } from '../composables/useDocumentSearch';
import { applyFormat } from "../composables/useFormatting";
import { formattingShortcuts, type ShortcutKey } from '../utils/keyboardShortcuts';
import { isMac } from '../utils/platform';

const { getEditorView } = useMarkdownPreview();
const {
  open: openSearch,
  openReplace,
  isOpen: searchIsOpen,
  close: closeSearch,
} = useDocumentSearch();

function modsMatch(e: KeyboardEvent, key: ShortcutKey): boolean {
  return e.code === key.code
    && !!e.metaKey  === !!key.meta
    && !!e.ctrlKey  === !!key.ctrl
    && !!e.shiftKey === !!key.shift
    && !!e.altKey   === !!key.alt;
}

// Find (Cmd/Ctrl+F) opens the app-level search bar (useDocumentSearch). Owned
// here — not via the editor's own Mod-f binding — so it works in every layout
// mode, including preview-only where the editor isn't mounted.
const FIND_KEY: { mac: ShortcutKey; win: ShortcutKey } = {
  mac: { meta: true, code: 'KeyF' },
  win: { ctrl: true, code: 'KeyF' },
};

const REPLACE_KEY: { mac: ShortcutKey; win: ShortcutKey } = {
  mac: { meta: true, alt: true, code: 'KeyF' },
  win: { ctrl: true, code: 'KeyH' },
};

const handleKeydown = (e: KeyboardEvent) => {
  // Close the search bar on Escape regardless of focus location.
  if (e.key === 'Escape' && searchIsOpen.value) {
    e.preventDefault();
    closeSearch();
    return;
  }

  if (modsMatch(e, isMac ? FIND_KEY.mac : FIND_KEY.win)) {
    e.preventDefault();
    openSearch();
    return;
  }

  if (modsMatch(e, isMac ? REPLACE_KEY.mac : REPLACE_KEY.win)) {
    e.preventDefault();
    openReplace();
    return;
  }

  const view = getEditorView();
  if (!view || !view.hasFocus) return;

  for (const sc of formattingShortcuts) {
    if (modsMatch(e, isMac ? sc.mac : sc.win)) {
      e.preventDefault();
      applyFormat(sc.format, view);
      return;
    }
  }
};

onMounted(() => window.addEventListener('keydown', handleKeydown));
onUnmounted(() => window.removeEventListener('keydown', handleKeydown));
</script>
