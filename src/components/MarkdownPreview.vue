<template>
  <div
    ref="previewRef"
    tabindex="-1"
    class="preview-content markdown-body"
    :style="{ fontFamily: settingsStore.previewFont, fontSize: settingsStore.fontSize + 'pt', lineHeight: String(settingsStore.lineHeight) }"
    @click="handleLinkClick"
    @scroll="handleScroll"
  ></div>
</template>

<script setup lang="ts">
import { ref, watch, onMounted, onUnmounted, nextTick } from 'vue';
import { useEditorStore } from '../stores/editor';
import { useSettingsStore } from '../stores/settings';
import { useMarkdownPreview } from '../composables/useMarkdownPreview';
import { useDocumentSearch } from '../composables/useDocumentSearch';
import { useResolvedTheme } from '../composables/useResolvedTheme';
import { ensureTexRendering, lexMarkdown, parseMarkdownTokens, renderFrontmatterHtml, sanitizeMarkdownHtml, splitRenderableFrontmatter } from '../services/markdownSanitizer';
import { renderMermaidBlocks } from '../services/mermaidRenderer';
import { ensurePrismLanguages, hasPendingHighlights, highlightUnder } from '../services/prismHighlighter';
import { type Token } from 'marked';
import { convertFileSrc } from '@tauri-apps/api/core';
import { dirname, resolveLocalImagePath } from '../utils/path';
import { patchChildren, serializeNode } from '../utils/domPatch';
import { resolveLinkTarget } from '../utils/link';
import { anchorFragment } from '../utils/headingSlug';
import { collectMarkdownTaskCheckboxes } from '../utils/markdownTasks';
import { requestOpenFromPath } from '../services/fileService';
import { showToast } from '../utils/toast';

const editorStore = useEditorStore();
const settingsStore = useSettingsStore();
const { setPreviewElement, setPreviewFlush, syncFromPreview } = useMarkdownPreview();
const { refresh: refreshSearch } = useDocumentSearch();
const { isDarkTheme } = useResolvedTheme();
const previewRef = ref<HTMLElement | null>(null);

// Debounce rendering (§6.2)
let renderTimer: ReturnType<typeof setTimeout> | null = null;
const DEBOUNCE_MS = 120;

// `focus` hides the preview pane, and rendering it there is parse, sanitise,
// DOM patch, mermaid and Prism for nobody — on every pause in typing. While
// hidden a render is only *owed*: `stale` records that the DOM is behind the
// document, and it is paid the moment the pane is shown again.
let stale = false;
const isHidden = () => settingsStore.layoutMode === 'focus';

// Renders in flight, and the newest one. A run that a newer one superseded
// returns early, so "done" means no run is left.
let rendering = 0;
let latestRender: Promise<void> = Promise.resolve();

function startRender(): Promise<void> {
  rendering++;
  latestRender = renderMarkdown().finally(() => { rendering--; });
  return latestRender;
}

/** Asks for a render: debounced when the pane is visible, owed when it is not. */
function scheduleRender() {
  if (renderTimer) clearTimeout(renderTimer);
  renderTimer = null;
  if (isHidden()) {
    stale = true;
    return;
  }
  renderTimer = setTimeout(() => {
    renderTimer = null;
    void startRender();
  }, DEBOUNCE_MS);
}

/** Renders now, ahead of any debounce. */
function renderNow() {
  if (renderTimer) clearTimeout(renderTimer);
  renderTimer = null;
  stale = false;
  void startRender();
}

/**
 * For whoever positions the pane after a layout change (`useMarkdownPreview`):
 * brings the preview up to date and resolves once it is. Null when it already
 * is, so the common switch between split and preview stays synchronous.
 *
 * The scroll position is worked out from the `data-source-line` anchors, which
 * are attached at the very end of a render — an old render's anchors describe
 * the old text, so waiting is not optional.
 */
function flushRender(): Promise<void> | null {
  if (!stale && renderTimer === null && rendering === 0) return null;
  if (stale || renderTimer !== null) renderNow();
  return (async () => {
    while (rendering > 0) await latestRender;
  })();
}

// Cached last-rendered HTML — lets us skip a DOM thrash when content arrives
// unchanged (e.g. theme reflow re-triggers render but the markdown didn't
// change), avoiding flicker and preserving selection. `forceRerender` lets
// callers (tab switch, theme change) demand a write even when the diff says
// nothing changed — crucial for the empty→empty case where the cached
// sentinel and fresh output would otherwise both be '' and miss the swap.
let lastRenderedHtml = '';
let forceRerender = true;

// Per-node serialization of the previous render, aligned 1:1 with the
// preview's top-level childNodes — the diff input for patchChildren, so an
// edit only rebuilds the blocks that actually changed (and unchanged mermaid
// diagrams survive with their zoom/pan state). See utils/domPatch.ts.
let lastSerialized: string[] = [];

// Generation counter guarding the async render pipeline. The debounce only
// spaces out *starts*: a run parked at an await (mermaid can take hundreds of
// ms) can still overlap the next one. Each run captures its generation and
// bails after every await once a newer run has begun, so two runs never
// interleave their DOM writes.
let renderGeneration = 0;

// Walks block-level tokens and records the 0-indexed source line each block
// starts at. Used to attach `data-source-line` anchors for the line-based
// scroll sync. `space` tokens don't produce DOM output, so we skip them.
// `startLine` accounts for source lines (frontmatter) stripped before lexing.
function collectBlockLines(tokens: Token[], startLine: number): number[] {
  const lines: number[] = [];
  let line = startLine;
  for (const token of tokens) {
    if (token.type !== 'space') lines.push(line);
    const raw = (token as { raw?: string }).raw ?? '';
    for (const c of raw) if (c === '\n') line++;
  }
  return lines;
}

function attachLineAnchors(container: HTMLElement, lines: number[]) {
  let i = 0;
  for (const child of Array.from(container.children) as HTMLElement[]) {
    if (i >= lines.length) break;
    child.dataset.sourceLine = String(lines[i]);
    i++;
  }
}

// Rewrite local `<img>` sources (relative paths or absolute filesystem paths)
// into Tauri asset-protocol URLs so the webview can actually load them under
// the CSP. Relative paths resolve against the open file's directory; if no
// file is open we skip the rewrite and the image will fail to load until the
// user saves the document.
function rewriteLocalImages(container: HTMLElement, filePath: string | null) {
  const baseDir = filePath ? dirname(filePath) : '';
  for (const img of Array.from(container.querySelectorAll('img'))) {
    const src = img.getAttribute('src');
    const abs = src ? resolveLocalImagePath(baseDir, src) : null;
    if (!abs) continue;
    img.src = convertFileSrc(abs);
  }
}

const renderMarkdown = async () => {
  if (!previewRef.value) return;
  const generation = ++renderGeneration;

  // Frontmatter never reaches marked (it would misparse as hr + setext h2);
  // it renders as its own metadata block anchored at source line 0, and the
  // body's line anchors shift down by the lines it consumed.
  const { frontmatterYaml, body, bodyLineOffset } = splitRenderableFrontmatter(editorStore.content);

  // Lex first so we can record per-block source line numbers, then parse the
  // already-tokenised tree (avoids tokenising twice via marked.parse).
  const tokens = lexMarkdown(body);
  await ensureTexRendering(tokens);
  if (generation !== renderGeneration || !previewRef.value) return;

  const blockLines = collectBlockLines(tokens, bodyLineOffset);
  if (frontmatterYaml !== null) blockLines.unshift(0);
  const html = (frontmatterYaml !== null ? renderFrontmatterHtml(frontmatterYaml) : '')
    + parseMarkdownTokens(tokens);
  const clean = sanitizeMarkdownHtml(html);

  const htmlChanged = forceRerender || clean !== lastRenderedHtml;
  if (htmlChanged) {
    lastRenderedHtml = clean;
    const template = document.createElement('template');
    template.innerHTML = clean;
    const newNodes = Array.from(template.content.childNodes);
    const newSerialized = newNodes.map(serializeNode);
    if (forceRerender) {
      // Tab/theme switches rebuild everything — mermaid must re-render with
      // the new theme, and cross-document block reuse isn't meaningful.
      previewRef.value.replaceChildren(...newNodes);
    } else {
      patchChildren(previewRef.value, newNodes, newSerialized, lastSerialized);
    }
    lastSerialized = newSerialized;
    forceRerender = false;
    rewriteLocalImages(previewRef.value, editorStore.filePath);
  }

  await nextTick();
  if (generation !== renderGeneration || !previewRef.value) return;

  // Mermaid replaces matching `<pre>` blocks with new `<div>`s — attach line
  // anchors AFTER so the replacements get the data attribute too.
  await renderMermaidBlocks(previewRef.value, {
    theme: isDarkTheme.value ? 'dark' : 'default',
  });
  if (generation !== renderGeneration || !previewRef.value) return;

  // Attach unconditionally (cheap and idempotent): a run superseded right
  // after writing innerHTML never reaches this point, and its successor —
  // seeing identical HTML — would otherwise skip anchoring the fresh DOM.
  attachLineAnchors(previewRef.value, blockLines);

  // Lazy load Prism — core plus per-language components — only when
  // highlightable code blocks remain (§6.2); mermaid fences are gone by now.
  // Blocks a previous render already highlighted are left alone: the DOM patch
  // kept them for a reason.
  if (hasPendingHighlights(previewRef.value)) {
    await ensurePrismLanguages(previewRef.value);
    if (generation !== renderGeneration || !previewRef.value) return;
    highlightUnder(previewRef.value);
  }

  // Re-apply search highlights against the freshly rendered DOM — the previous
  // Range objects are detached once innerHTML is replaced.
  refreshSearch();
};

watch(
  () => editorStore.content,
  scheduleRender,
  { immediate: true }
);

watch(
  [() => isDarkTheme.value, () => settingsStore.colorScheme],
  () => {
    // Theme switch: force a fresh write so mermaid blocks pick up the new
    // theme. Without this the previous run's themed SVGs would persist.
    forceRerender = true;
    scheduleRender();
  }
);

// File path change ⇒ relative image paths resolve against a new base dir,
// AND the active tab may have flipped to a different (or empty) document.
// Force a fresh write so the new content reaches the DOM even when the
// diff is empty-vs-empty.
watch(
  () => editorStore.filePath,
  () => {
    forceRerender = true;
    scheduleRender();
  }
);

// Leaving `focus` brings the preview back: catch up before it is shown and
// positioned. Entering it, a render still waiting out its debounce is moot.
// Runs ahead of the DOM update, so the render's synchronous part is done by
// the time the pane appears.
watch(
  () => settingsStore.layoutMode,
  (mode) => {
    if (mode === 'focus') {
      if (renderTimer) {
        clearTimeout(renderTimer);
        renderTimer = null;
        stale = true;
      }
    } else if (stale) {
      renderNow();
    }
  },
  { flush: 'pre' }
);

const toggleMarkdownCheckbox = (index: number) => {
  const original = editorStore.content;
  // The preview renders only the body (frontmatter is a separate block), so
  // index against the body and shift positions back to full-document offsets.
  const { body, bodyCharOffset } = splitRenderableFrontmatter(original);
  // Same lexer as the render, so the index lines up with the DOM's checkboxes.
  const checkbox = collectMarkdownTaskCheckboxes(body, lexMarkdown(body))[index];
  if (!checkbox) return;

  const markerStart = checkbox.markerStart + bodyCharOffset;
  editorStore.updateContent(
    original.substring(0, markerStart)
    + (checkbox.checked ? '[ ]' : '[x]')
    + original.substring(markerStart + 3),
  );
};

// Intercept clicks in the preview (external links and checkboxes)
const handleLinkClick = async (e: MouseEvent) => {
  const target = e.target as HTMLElement | null;
  if (!target || !previewRef.value) return;

  // 1. Handle task list checkbox click. Only GFM task checkboxes (tagged
  // data-task by the marked renderer) map back to a source `[ ]` marker —
  // indexing over every input would let a raw-HTML checkbox in the document
  // shift the mapping and toggle the wrong item. Raw inputs are inert.
  if (target instanceof HTMLInputElement && target.type === 'checkbox') {
    e.preventDefault(); // Prevent visual toggle desync
    if (!target.hasAttribute('data-task')) return;
    const checkboxes = Array.from(
      previewRef.value.querySelectorAll<HTMLInputElement>('input[type="checkbox"][data-task]'),
    );
    const index = checkboxes.indexOf(target);
    if (index !== -1) {
      toggleMarkdownCheckbox(index);
    }
    return;
  }

  // 2. Handle link clicks
  const anchor = target.closest('a[href]');
  if (!anchor) return;
  const href = anchor.getAttribute('href');
  if (!href) return;

  e.preventDefault();

  // In-page anchors are resolved against the preview itself rather than left
  // to the browser: the webview would otherwise push the fragment onto the
  // app's own URL. Scrolling the preview also drives the editor through the
  // usual scroll sync, so both panes end up on the heading.
  const fragment = anchorFragment(href);
  if (fragment !== null) {
    scrollToAnchor(fragment, href.slice(1));
    return;
  }

  const baseDir = editorStore.filePath ? dirname(editorStore.filePath) : '';
  const link = resolveLinkTarget(href, baseDir);
  switch (link.kind) {
    case 'external':
      await openInOs(link.url); // http/https/mailto → OS browser (§3.2)
      break;
    case 'os-file':
      await openInOs(link.path); // non-markdown local file → OS default app
      break;
    case 'document':
      await requestOpenFromPath(editorStore, link.path); // markdown → open in-app
      break;
    case 'needs-base':
      showToast('Save this document to open linked files');
      break;
    case 'ignore':
      break;
  }
};

/** Scrolls the preview to the heading with this anchor id, if it exists.
 *  `rawId` is the undecoded fragment, tried as a fallback for a document whose
 *  own ids happen to be percent-encoded. */
function scrollToAnchor(id: string, rawId: string): void {
  const container = previewRef.value;
  if (!container) return;
  if (!id) {
    container.scrollTo({ top: 0, behavior: 'smooth' });
    return;
  }
  const target = findElementById(container, id) ?? findElementById(container, rawId);
  target?.scrollIntoView({ behavior: 'smooth', block: 'start' });
}

/** Matched by comparing ids rather than through a selector: anchors are
 *  user-supplied text and building a selector out of them needs escaping that
 *  isn't available everywhere (`CSS.escape`). */
function findElementById(container: HTMLElement, id: string): HTMLElement | null {
  for (const element of container.querySelectorAll<HTMLElement>('[id]')) {
    if (element.id === id) return element;
  }
  return null;
}

// Opens a URL or local file path with the OS default handler.
async function openInOs(pathOrUrl: string): Promise<void> {
  try {
    const { open } = await import('@tauri-apps/plugin-shell');
    await open(pathOrUrl);
  } catch {
    // fallback: do nothing
  }
}

const SCROLL_HIDE_DELAY = 1200;
let scrollHideTimer: ReturnType<typeof setTimeout> | null = null;
const handleScroll = (e: Event) => {
  syncFromPreview();
  const el = e.currentTarget as HTMLElement;
  el.classList.add('is-scrolling');
  if (scrollHideTimer) clearTimeout(scrollHideTimer);
  scrollHideTimer = setTimeout(() => el.classList.remove('is-scrolling'), SCROLL_HIDE_DELAY);
};

onMounted(() => {
  setPreviewElement(previewRef.value);
  setPreviewFlush(flushRender);
});

onUnmounted(() => {
  if (renderTimer) clearTimeout(renderTimer);
  if (scrollHideTimer) clearTimeout(scrollHideTimer);
  setPreviewElement(null);
  setPreviewFlush(null);
});
</script>

<style scoped>
.preview-content {
  padding: 2rem 2.5rem;
  height: 100%;
  line-height: var(--line-height, 1.75);
  color: var(--text-color);
  box-sizing: border-box;
  overflow-y: auto;
  transition: color 0.2s;
  /* position: relative makes `child.offsetTop` measure against this element
     (and `scrollTop`), which the line-anchor scroll sync depends on. */
  position: relative;
}

/* ── Markdown typography ──────────────────────────────────────── */
:deep(h1),
:deep(h2),
:deep(h3),
:deep(h4),
:deep(h5),
:deep(h6) {
  font-weight: 700;
  line-height: 1.3;
  color: var(--heading-color);
  /* Fixed top gap so larger headings don't get a disproportionate margin
     (em margins scale with the heading's own font-size). */
  margin: 1.6rem 0 0.6rem;
}

:deep(h1) { font-size: 1.85em; }
:deep(h2) { font-size: 1.45em; }
:deep(h3) { font-size: 1.2em; }
:deep(h4) { font-size: 1.05em; }
:deep(h5) { font-size: 0.95em; color: var(--text-muted); }
:deep(h6) { font-size: 0.875em; color: var(--text-muted); }

/* Underline only the top two levels — GitHub-style document structure. */
:deep(h1),
:deep(h2) {
  border-bottom: 1px solid var(--border-color);
  padding-bottom: 0.3em;
}

/* No runaway gap above the document's first block. */
.preview-content > :deep(:first-child) { margin-top: 0; }

:deep(p) { margin: 0.85em 0; }

:deep(a) {
  color: var(--accent-color);
  text-decoration: none;
  border-bottom: 1px solid transparent;
  transition: border-color 0.2s;
}
:deep(a:hover) { border-color: var(--accent-color); }

:deep(blockquote) {
  margin: 1em 0;
  padding: 0.5em 1.25em;
  border-left: 4px solid var(--accent-color);
  background: var(--blockquote-bg);
  border-radius: 0 6px 6px 0;
  color: var(--text-muted);
  font-style: italic;
}

:deep(pre) {
  background: var(--code-bg);
  color: var(--code-text);
  padding: 1.1rem 1.3rem;
  border-radius: 8px;
  overflow-x: auto;
  margin: 1em 0;
  font-size: 13px;
}

:deep(pre code) {
  color: var(--code-text);
  font-family: var(--editor-font, monospace);
}

/* ── YAML frontmatter ─────────────────────────────────────────── */
/* Metadata, not prose: a quiet hairline-framed block instead of the
   standard code-chip look. Prism still colors the yaml inside. */
:deep(pre.frontmatter) {
  background: transparent;
  border-top: 1px solid var(--border-color);
  border-bottom: 1px solid var(--border-color);
  border-radius: 0;
  padding: 0.75rem 0.15rem;
  margin: 0 0 1.6rem;
  font-size: 12px;
}

:deep(pre.frontmatter code) {
  color: var(--text-muted);
}

:deep(code):not(:where(pre *)) {
  background: var(--inline-code-bg);
  padding: 0.15em 0.45em;
  border-radius: 4px;
  font-size: 0.875em;
}

:deep(img) {
  max-width: 100%;
  border-radius: 6px;
}

:deep(table) {
  border-collapse: collapse;
  width: 100%;
  margin: 1em 0;
}
:deep(th),
:deep(td) {
  border: 1px solid var(--border-color);
  padding: 0.5em 0.85em;
}
:deep(th) { background: var(--toolbar-bg); font-weight: 600; }

:deep(.katex-error) {
  color: var(--danger-color, #cc0000);
}

:deep(math[display="block"]) {
  margin: 0.75em 0;
}

:deep(hr) {
  border: none;
  border-top: 2px solid var(--border-color);
  margin: 1.5em 0;
}

:deep(input[type="checkbox"]) {
  margin-right: 0.5em;
  cursor: pointer;
  accent-color: var(--accent-color);
  vertical-align: middle;
}

/* ── Mermaid Diagrams ───────────────────────────────────────── */
:deep(.mermaid-preview-container) {
  background: var(--bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: 8px;
  margin: 1.5em 0;
  overflow: hidden;
}

:deep(.mermaid-toolbar) {
  display: flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.45rem;
  border-bottom: 1px solid var(--border-color);
  background: var(--bg-color);
}

:deep(.mermaid-toolbar-spacer) {
  flex: 1;
}

:deep(.mermaid-action-button) {
  padding: 0.28rem 0.5rem;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: var(--bg-secondary);
  color: var(--text-color);
  font: inherit;
  font-size: 0.75rem;
  font-weight: 600;
  cursor: pointer;
}

:deep(.mermaid-action-button:hover) {
  background: var(--btn-hover);
  color: var(--accent-color);
}

:deep(.mermaid-zoom-label) {
  min-width: 3rem;
  color: var(--text-muted);
  font-size: 0.75rem;
  font-weight: 600;
  text-align: center;
}

:deep(.mermaid-viewport) {
  min-height: 220px;
  max-height: 70vh;
  padding: 1.5rem;
  display: flex;
  justify-content: center;
  align-items: center;
  overflow: auto;
  cursor: grab;
}

:deep(.mermaid-viewport.is-dragging) {
  cursor: grabbing;
  user-select: none;
}

:deep(.mermaid-canvas) {
  transform-origin: center center;
  transition: transform 0.12s ease;
  display: flex;
  justify-content: center;
  align-items: center;
}

:deep(.mermaid-preview-container svg) {
  max-width: 100%;
  height: auto;
  display: block;
  flex: 0 0 auto;
}

:deep(.mermaid-error-container) {
  background: rgba(239, 68, 68, 0.08);
  border: 1px solid rgba(239, 68, 68, 0.2);
  border-radius: 8px;
  padding: 1rem 1.25rem;
  margin: 1.5em 0;
  color: var(--text-color);
  font-family: inherit;
}

:deep(.mermaid-error-header) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
  margin-bottom: 0.45rem;
}

:deep(.mermaid-error-title) {
  font-weight: 700;
  color: var(--danger-color);
  font-size: 0.95rem;
}

:deep(.mermaid-error-hint) {
  margin-bottom: 0.75rem;
  color: var(--text-muted);
  font-size: 0.8125rem;
}

:deep(.mermaid-error-text) {
  margin: 0;
  padding: 0.75rem;
  background: rgba(0, 0, 0, 0.05);
  border-radius: 6px;
  font-family: var(--editor-font, monospace);
  font-size: 0.8125rem;
  color: var(--text-color);
  overflow-x: auto;
  white-space: pre-wrap;
}

.theme-root.dark :deep(.mermaid-error-text) {
  background: rgba(0, 0, 0, 0.2);
}
</style>
