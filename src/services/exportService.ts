import { save, message } from "@tauri-apps/plugin-dialog";
import { writeTextFile, writeFile, readFile } from "@tauri-apps/plugin-fs";
import { type Token, type Tokens } from "marked";
import type { Content, ContentText, Decoration, TDocumentDefinitions } from "pdfmake/interfaces";
import { lexMarkdown, normalizeHexColor, renderMarkdownToSafeHtml, splitRenderableFrontmatter } from "./markdownSanitizer";
import { renderMermaidBlocks, renderMermaidSvg } from "./mermaidRenderer";
import { highlightExportCode, highlightExportCodeBlocks } from "./exportCodeHighlighter";
import { collectHeadingAnchors, type HeadingAnchors } from "./tableOfContents";
import { anchorFragment } from "../utils/headingSlug";
import { dirname, resolveLocalImagePath } from "../utils/path";
import { showToast } from "../utils/toast";
import { applyLineEnding, defaultLineEnding } from '../utils/lineEndings';
import { inlineMathSlot, registerInlineMath, renderPdfWithInlineMath, type InlineMath } from './pdfInlineMath';

const HEADING_FONT_SIZES = [22, 18, 15, 13, 11, 10];

type PdfMakeModule = {
  createPdf: (def: TDocumentDefinitions) => { getBlob: () => Promise<Blob> };
  addVirtualFileSystem: (vfs: unknown) => void;
};

let pdfMakePromise: Promise<PdfMakeModule> | null = null;

// pdfmake + its Roboto VFS adds ~1 MB to the bundle; lazy-load on first export
// so initial app start stays light.
function loadPdfMake(): Promise<PdfMakeModule> {
  if (!pdfMakePromise) {
    pdfMakePromise = Promise.all([
      import("pdfmake/build/pdfmake"),
      import("pdfmake/build/vfs_fonts"),
    ]).then(([pdfMakeMod, vfsMod]) => {
      const pdfMake = (pdfMakeMod.default ?? pdfMakeMod) as PdfMakeModule;
      const vfs = (vfsMod as { default?: unknown }).default ?? vfsMod;
      pdfMake.addVirtualFileSystem(vfs);
      return pdfMake;
    });
  }
  return pdfMakePromise;
}

const EXPORT_DANGER_COLOR = '#dc2626';

const EXPORT_CSS = `
  body {
    max-width: 780px;
    margin: 2rem auto;
    padding: 0 1.5rem;
    font-family: 'Inter', system-ui, -apple-system, sans-serif;
    font-size: 16px;
    line-height: 1.75;
    color: #1a1d23;
    background: #fff;
  }
  h1,h2,h3,h4,h5,h6 { font-weight: 700; line-height: 1.3; color: #111; margin: 1.6rem 0 0.6rem; }
  h1 { font-size: 1.85em; border-bottom: 1px solid #e0e0e0; padding-bottom: 0.3em; }
  h2 { font-size: 1.45em; border-bottom: 1px solid #e0e0e0; padding-bottom: 0.3em; }
  h3 { font-size: 1.2em; }
  h4 { font-size: 1.05em; }
  h5 { font-size: 0.95em; color: #666; }
  h6 { font-size: 0.875em; color: #666; }
  p { margin: 0.85em 0; }
  a { color: #2563eb; text-decoration: none; }
  a:hover { text-decoration: underline; }
  blockquote { margin: 1em 0; padding: 0.5em 1.25em; border-left: 4px solid #2563eb; background: #f5f7fa; border-radius: 0 6px 6px 0; color: #555; font-style: italic; }
  pre { background: #f0f0f0; padding: 1.1rem 1.3rem; border-radius: 8px; overflow-x: auto; margin: 1em 0; font-size: 13px; }
  code { font-family: 'JetBrains Mono', 'Fira Code', monospace; }
  :not(pre) > code { background: #f0f0f0; padding: 0.15em 0.45em; border-radius: 4px; font-size: 0.875em; }
  img { max-width: 100%; border-radius: 6px; }
  table { border-collapse: collapse; width: 100%; margin: 1em 0; }
  th, td { border: 1px solid #ddd; padding: 0.5em 0.85em; }
  th { background: #f5f7fa; font-weight: 600; }
  hr { border: none; border-top: 2px solid #e0e0e0; margin: 1.5em 0; }
  .katex-error { color: ${EXPORT_DANGER_COLOR}; }
  math[display="block"] { margin: 0.75em 0; }
  pre.frontmatter { background: transparent; border-top: 1px solid #e0e0e0; border-bottom: 1px solid #e0e0e0; border-radius: 0; padding: 0.75rem 0.15rem; margin: 0 0 1.6rem; font-size: 12px; color: #666; }
  input[type="checkbox"] { margin-right: 0.5em; accent-color: #2563eb; vertical-align: middle; }
  .mermaid-preview-container {
    background: #f8fafc;
    border: 1px solid #e2e8f0;
    border-radius: 8px;
    padding: 1.5rem;
    margin: 1.5em 0;
    display: flex;
    justify-content: center;
    align-items: center;
    overflow-x: auto;
  }
  .mermaid-preview-container svg {
    max-width: 100%;
    height: auto;
    display: block;
  }
  .mermaid-error-container {
    background: rgba(239, 68, 68, 0.08);
    border: 1px solid rgba(239, 68, 68, 0.2);
    border-radius: 8px;
    padding: 1rem 1.25rem;
    margin: 1.5em 0;
    color: #1a1d23;
    font-family: inherit;
  }
  .mermaid-error-title { font-weight: 600; color: ${EXPORT_DANGER_COLOR}; margin-bottom: 0.5rem; font-size: 0.95rem; }
  .mermaid-error-text { margin: 0; padding: 0.75rem; background: rgba(0, 0, 0, 0.05); border-radius: 6px; font-family: 'JetBrains Mono', monospace; font-size: 0.8125rem; overflow-x: auto; white-space: pre-wrap; }
  @media print {
    body { margin: 0; padding: 0.5in; max-width: none; }
    pre, blockquote { break-inside: avoid; }
    h1,h2,h3,h4 { break-after: avoid; }
  }
`;

// Extensions we can embed as data: URIs, mapped to their MIME type.
const IMAGE_MIME_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  svg: "image/svg+xml",
  webp: "image/webp",
  bmp: "image/bmp",
  avif: "image/avif",
  ico: "image/x-icon",
};

/** Base64-encodes bytes in chunks to avoid blowing the call stack on large images. */
function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}

/**
 * Rewrites `<img>` elements with local paths to self-contained `data:` URIs so
 * the exported HTML renders anywhere, not just next to the source file. Mirrors
 * live preview's `rewriteLocalImages`, but embeds bytes instead of using the
 * asset protocol (which only resolves inside the app). Remote/`data:` sources
 * and unreadable/unknown files are left untouched.
 */
async function inlineLocalImages(container: HTMLElement, filePath: string | null): Promise<void> {
  const baseDir = filePath ? dirname(filePath) : "";
  const images = Array.from(container.querySelectorAll("img"));
  await Promise.all(
    images.map(async (img) => {
      const src = img.getAttribute("src");
      const abs = src ? resolveLocalImagePath(baseDir, src) : null;
      if (!abs) return;
      const ext = abs.split(".").pop()?.toLowerCase() ?? "";
      const mime = IMAGE_MIME_TYPES[ext];
      if (!mime) return;
      try {
        const bytes = await readFile(abs);
        img.setAttribute("src", `data:${mime};base64,${bytesToBase64(bytes)}`);
      } catch (e) {
        console.warn(`Failed to inline image for HTML export: ${abs}`, e);
      }
    }),
  );
}

/**
 * Renders the current markdown to a self-contained HTML document with
 * embedded styling. Mermaid diagrams are pre-rendered to inline SVG and local
 * images are embedded as data: URIs so the exported file works offline and
 * doesn't violate the app's strict CSP.
 */
export async function renderExportHtml(markdown: string, title: string, filePath: string | null = null): Promise<string> {
  // Same frontmatter split and lazy math load as the live preview.
  const bodyHtml = await renderMarkdownToSafeHtml(markdown);

  // Inline mermaid as SVG via a detached container so the export file has
  // zero external dependencies. The container is never attached to the DOM
  // — mermaid manages its own temporary render nodes in document.body.
  const tempContainer = document.createElement("div");
  tempContainer.innerHTML = bodyHtml;
  await renderMermaidBlocks(tempContainer, { theme: "default" });
  await highlightExportCodeBlocks(tempContainer);
  await inlineLocalImages(tempContainer, filePath);
  const finalBody = tempContainer.innerHTML;

  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>${escapeHtml(title)}</title>
<style>${EXPORT_CSS}</style>
</head>
<body>
${finalBody}
</body>
</html>`;
}

/** Escapes text for safe insertion into an HTML `<title>` element.
 *  DOMPurify.sanitize is not suitable here — it strips tags rather than
 *  escaping special characters, which would corrupt titles containing `<`. */
function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/**
 * Extracts a document title from the filename or falls back to 'Untitled'.
 */
export function getExportTitle(filePath: string | null): string {
  if (!filePath) return "Untitled";
  const parts = filePath.split(/[\\/]/);
  const name = parts[parts.length - 1];
  return name.replace(/\.[^.]+$/, "") || name;
}

/**
 * Exports the rendered HTML as a .html file via save dialog.
 * Returns true on success, false if the user cancelled or an error occurred.
 */
export async function exportHtml(markdown: string, filePath: string | null): Promise<boolean> {
  try {
    const title = getExportTitle(filePath);

    // Dialog first (like exportPdf): rendering — mermaid → SVG, images →
    // base64 — is the expensive part and is wasted work on cancel.
    const savePath = await save({
      filters: [{ name: "HTML Document", extensions: ["html", "htm"] }],
      defaultPath: `${title}.html`,
    });
    if (!savePath) return false;

    const html = await renderExportHtml(markdown, title, filePath);
    await writeTextFile(savePath as string, html);
    showToast('Exported as HTML');
    return true;
  } catch (e) {
    console.error("HTML export failed:", e);
    await message(`HTML export failed: ${e instanceof Error ? e.message : String(e)}`, { title: 'Export Error', kind: 'error' });
    return false;
  }
}

/**
 * Exports the raw markdown content as a .txt file via save dialog.
 * Returns true on success, false if the user cancelled or an error occurred.
 */
export async function exportTxt(markdown: string, filePath: string | null): Promise<boolean> {
  try {
    const title = getExportTitle(filePath);

    const savePath = await save({
      filters: [{ name: "Plain Text", extensions: ["txt"] }],
      defaultPath: `${title}.txt`,
    });
    if (!savePath) return false;

    // A freshly created plain-text file, so it follows the host OS rather than
    // the source document — .txt is the format where Windows tools still care.
    await writeTextFile(savePath as string, applyLineEnding(markdown, defaultLineEnding()));
    showToast('Exported as TXT');
    return true;
  } catch (e) {
    console.error("TXT export failed:", e);
    await message(`TXT export failed: ${e instanceof Error ? e.message : String(e)}`, { title: 'Export Error', kind: 'error' });
    return false;
  }
}

// ── PDF export ────────────────────────────────────────────────────────────

interface MermaidPngResult {
  pngUrl: string;
  width: number;
  height: number;
}

// Pre-render code blocks before the synchronous token walk: highlighted text
// for normal fences, PNGs for Mermaid. Never mutate the marked tokens.
type PdfCodeBlockMap = WeakMap<Tokens.Code, Content>;

interface EmbeddedImage {
  dataUrl: string;
  width: number;
  height: number;
}

// Per-export map of image-token → embedded data URI. Populated up-front so the
// synchronous token→content walk can look images up without awaiting.
type ImageMap = WeakMap<Tokens.Image, EmbeddedImage>;

type MathTokenType = 'inlineKatex' | 'blockKatex' | 'inlineKatexMultiline' | 'blockKatexDollar';

interface MathToken extends Tokens.Generic {
  type: MathTokenType;
  text: string;
  displayMode: boolean;
}

interface EmbeddedMath {
  svg: string;
  width: number;
  displayMode: boolean;
  height: number;
  descent: number;
  id: string;
  inlineAssets: Map<string, InlineMath>;
}

// Per-export map of math-token → rendered SVG. Populated up-front so the
// synchronous token→content walk can emit pdfmake's vector `svg` nodes.
type MathSvgMap = Map<Token, EmbeddedMath>;

const MATH_TOKEN_TYPES = new Set<string>([
  'inlineKatex',
  'blockKatex',
  'inlineKatexMultiline',
  'blockKatexDollar',
]);

function isMathToken(token: Token): token is MathToken {
  return MATH_TOKEN_TYPES.has(token.type);
}

// pdfmake/PDFKit only embeds PNG and JPEG bitmaps; other formats (gif/webp/svg)
// stay as the text placeholder.
const PDF_IMAGE_MIME_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
};

/** Reads pixel dimensions off a data URL so we can cap width to the page. */
function loadImageDimensions(dataUrl: string): Promise<{ width: number; height: number }> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve({ width: img.naturalWidth, height: img.naturalHeight });
    img.onerror = () => reject(new Error("Failed to load image for sizing"));
    img.src = dataUrl;
  });
}

/** Walks the token tree collecting every image token, including inside lists
 *  and table cells (which the generic `.tokens` recursion doesn't reach). */
function collectImageTokens(tokens: Token[]): Tokens.Image[] {
  const out: Tokens.Image[] = [];
  const walk = (list: Token[]) => {
    for (const t of list) {
      if (t.type === "image") {
        out.push(t as Tokens.Image);
        continue;
      }
      if (t.type === "list") {
        for (const item of (t as Tokens.List).items) {
          if (Array.isArray(item.tokens)) walk(item.tokens);
        }
      } else if (t.type === "table") {
        const tbl = t as Tokens.Table;
        for (const cell of tbl.header) if (Array.isArray(cell.tokens)) walk(cell.tokens);
        for (const row of tbl.rows) for (const cell of row) if (Array.isArray(cell.tokens)) walk(cell.tokens);
      } else if ("tokens" in t && Array.isArray((t as { tokens?: Token[] }).tokens)) {
        walk((t as { tokens: Token[] }).tokens);
      }
    }
  };
  walk(tokens);
  return out;
}

/** Reads local raster images and records them as data URIs for embedding.
 *  Remote/`data:` sources and unsupported/unreadable files are left untouched
 *  (they fall back to the `[alt]` text placeholder). */
async function preRenderImages(
  imageTokens: Tokens.Image[],
  baseDir: string,
  images: ImageMap,
): Promise<void> {
  for (const token of imageTokens) {
    const src = token.href;
    const abs = resolveLocalImagePath(baseDir, src);
    if (!abs) continue;
    const ext = abs.split(".").pop()?.toLowerCase() ?? "";
    const mime = PDF_IMAGE_MIME_TYPES[ext];
    if (!mime) continue;
    try {
      const bytes = await readFile(abs);
      const dataUrl = `data:${mime};base64,${bytesToBase64(bytes)}`;
      const { width, height } = await loadImageDimensions(dataUrl);
      images.set(token, { dataUrl, width, height });
    } catch (e) {
      console.warn(`Failed to embed image in PDF export: ${abs}`, e);
    }
  }
}

function mathToContent(math: EmbeddedMath): Content {
  return {
    svg: math.svg,
    width: Math.min(495, math.width),
    margin: [0, math.displayMode ? 6 : 2, 0, math.displayMode ? 6 : 2],
  };
}

function isTextContent(content: Content): content is ContentText {
  return typeof content === "object"
    && content !== null
    && !Array.isArray(content)
    && "text" in content;
}

/** Renders a run of inline tokens, splitting out any resolved images or math
 *  as block-level content (pdfmake can't inline images or SVG into a text
 *  run). Unresolved images stay as the inline `[alt]` placeholder and
 *  unresolved math stays as its source text. When there is nothing to split
 *  this yields a single styled text block. */
function inlineWithEmbedsToContent(
  tokens: Token[],
  images: ImageMap,
  mathSvgs: MathSvgMap,
  anchors: HeadingAnchors,
  style?: string,
): Content[] {
  const out: Content[] = [];
  let run: Token[] = [];
  const flush = () => {
    if (run.length === 0) return;
    const fontSize = style?.match(/^h([1-6])$/)
      ? HEADING_FONT_SIZES[Number(style[1]) - 1] : 11;
    const inline = inlineTokensToContent(run, anchors, mathSvgs, { fontSize });
    if (inline.length > 0) out.push(style ? { text: inline, style } : { text: inline });
    run = [];
  };
  for (const t of tokens) {
    const embedded = t.type === "image" ? images.get(t as Tokens.Image) : undefined;
    const math = isMathToken(t) ? mathSvgs.get(t) : undefined;
    if (embedded) {
      flush();
      const width = Math.min(495, embedded.width || 495);
      out.push({ image: embedded.dataUrl, width, margin: [0, 6, 0, 6] });
    } else if (math?.displayMode) {
      flush();
      out.push(mathToContent(math));
    } else {
      run.push(t);
    }
  }
  flush();
  return out.length > 0 ? out : [style ? { text: "", style } : { text: "" }];
}

/**
 * Text properties carried down to a leaf run.
 *
 * pdfmake flattens a node's `text` array before measuring it and **drops the
 * properties of every nested wrapper it collapses** (`flattenTextArray` in
 * TextInlines.js, which carries its own "TODO: Styling in nested text"). So
 * `{ text: [{ text: "x" }], bold: true }` renders as plain "x", and the same
 * goes for `link` and `linkToDestination` — a link nested that way produces no
 * annotation at all, which is why table-of-contents entries were dead in the
 * exported PDF. Only properties sitting on the leaf run survive, so inline
 * markup is resolved into these props and applied per run rather than by
 * nesting nodes.
 */
interface InlineStyle {
  bold?: boolean;
  italics?: boolean;
  decoration?: Decoration | Decoration[];
  style?: string;
  color?: string;
  background?: string;
  fontSize?: number;
  link?: string;
  linkToDestination?: string;
}

/** Combines decorations instead of replacing them, so a struck-through link
 *  keeps both its line and its underline. */
function withDecoration(style: InlineStyle, decoration: Decoration): Decoration | Decoration[] {
  const current = style.decoration;
  if (!current) return decoration;
  const list = Array.isArray(current) ? current : [current];
  return list.includes(decoration) ? current : [...list, decoration];
}

const LINK_STYLE = { color: "#2563eb", decoration: "underline" } as const satisfies { color: string; decoration: Decoration };

/** Resolves a link token to the props its text should carry: a destination
 *  jump for `#fragment`, a URL otherwise. A fragment naming no heading (a
 *  typo, an anchor that only exists on GitHub) would be a link that goes
 *  nowhere, so it renders as plain text. */
function linkStyleFor(token: Tokens.Link, inherited: InlineStyle, anchors: HeadingAnchors): InlineStyle {
  const fragment = anchorFragment(token.href ?? "");
  if (fragment !== null) {
    if (!anchors.ids.has(fragment)) return inherited;
    return {
      ...inherited,
      linkToDestination: fragment,
      color: LINK_STYLE.color,
      decoration: withDecoration(inherited, LINK_STYLE.decoration),
    };
  }
  return {
    ...inherited,
    link: token.href,
    color: LINK_STYLE.color,
    decoration: withDecoration(inherited, LINK_STYLE.decoration),
  };
}

/**
 * Renders inline tokens as a **flat** list of styled text runs — see
 * `InlineStyle` for why nesting can't be used.
 */
function inlineTokensToContent(
  tokens: Token[] | undefined,
  anchors: HeadingAnchors,
  mathSvgs: MathSvgMap,
  inherited: InlineStyle = {},
): Content[] {
  if (!tokens) return [];
  const out: Content[] = [];
  const leaf = (text: string, style: InlineStyle = inherited) => out.push({ text, ...style });

  for (const t of tokens) {
    switch (t.type) {
      case "text": {
        const tt = t as Tokens.Text;
        if (tt.tokens) out.push(...inlineTokensToContent(tt.tokens, anchors, mathSvgs, inherited));
        else leaf(tt.text);
        break;
      }
      case "strong":
        out.push(...inlineTokensToContent((t as Tokens.Strong).tokens, anchors, mathSvgs, { ...inherited, bold: true }));
        break;
      case "em":
        out.push(...inlineTokensToContent((t as Tokens.Em).tokens, anchors, mathSvgs, { ...inherited, italics: true }));
        break;
      case "del":
        out.push(...inlineTokensToContent((t as Tokens.Del).tokens, anchors, mathSvgs, {
          ...inherited,
          decoration: withDecoration(inherited, "lineThrough"),
        }));
        break;
      case "codespan": {
        const code = t as Tokens.Codespan;
        leaf(code.text, { ...inherited, style: "codespan" });
        const color = normalizeHexColor(code.text);
        if (color) out.push({ text: "  ", ...inherited, fontSize: 8, background: color });
        break;
      }
      case "inlineColorSwatch": {
        const colorToken = t as Token & { text: string; color: string };
        leaf(colorToken.text);
        out.push({ text: "  ", ...inherited, fontSize: 8, background: colorToken.color });
        break;
      }
      case "link": {
        const lt = t as Tokens.Link;
        out.push(...inlineTokensToContent(lt.tokens, anchors, mathSvgs, linkStyleFor(lt, inherited, anchors)));
        break;
      }
      case "br":
        leaf("\n");
        break;
      case "escape":
        leaf((t as Tokens.Escape).text);
        break;
      case "image": {
        const it = t as Tokens.Image;
        leaf(`[${it.text || it.href}]`, { ...inherited, italics: true, color: "#888" });
        break;
      }
      case "html":
        break;
      default: {
        const math = mathSvgs.get(t);
        if (math) {
          const fontSize = inherited.fontSize ?? 11;
          const scale = Math.min(fontSize / (math.displayMode ? 13 : 11), 495 / math.width, 700 / math.height);
          const asset: InlineMath = {
            svg: math.svg, width: math.width * scale, height: math.height * scale,
            descent: math.descent * scale, fontSize,
            link: inherited.link, linkToDestination: inherited.linkToDestination,
          };
          math.inlineAssets.set(math.id, asset);
          out.push(inlineMathSlot(asset, math.id));
          break;
        }
        const txt = (t as { text?: string }).text;
        if (txt) leaf(txt);
      }
    }
  }
  return out;
}

function blockTokensToContent(
  tokens: Token[],
  codeBlocks: PdfCodeBlockMap,
  images: ImageMap,
  mathSvgs: MathSvgMap,
  anchors: HeadingAnchors,
): Content[] {
  const out: Content[] = [];
  for (const token of tokens) {
    switch (token.type) {
      case "heading": {
        const h = token as Tokens.Heading;
        const depth = Math.min(Math.max(h.depth, 1), 6);
        // `id` makes the heading a named destination, which is what the
        // in-page links above jump to.
        const id = anchors.byToken.get(h);
        const heading = inlineWithEmbedsToContent(h.tokens, images, mathSvgs, anchors, `h${depth}`);
        const [first] = heading;
        out.push(heading.length === 1 && isTextContent(first)
          ? { ...first, ...(id ? { id } : {}) }
          : { stack: heading, ...(id ? { id } : {}) });
        break;
      }
      case "paragraph": {
        const p = token as Tokens.Paragraph;
        out.push(...inlineWithEmbedsToContent(p.tokens, images, mathSvgs, anchors, "paragraph"));
        break;
      }
      case "text": {
        const tt = token as Tokens.Text;
        if (tt.tokens) out.push(...inlineWithEmbedsToContent(tt.tokens, images, mathSvgs, anchors));
        else out.push({ text: tt.text });
        break;
      }
      case "list": {
        const l = token as Tokens.List;
        const items: Content[] = l.items.map((item) => {
          const inner = blockTokensToContent(item.tokens, codeBlocks, images, mathSvgs, anchors);
          const flat: Content = inner.length === 1 ? inner[0] : { stack: inner };
          if (item.task) {
            const marker = item.checked ? "☑  " : "☐  ";
            // Blocks (paragraphs, nested lists, images) cannot be children of
            // `text`: pdfmake silently drops them. Give the marker a column.
            return {
              columns: [
                { text: marker, width: 'auto' },
                { stack: inner, width: '*' },
              ],
              columnGap: 4,
            };
          }
          return flat;
        });
        out.push(l.ordered ? { ol: items } : { ul: items });
        break;
      }
      case "code": {
        const c = token as Tokens.Code;
        out.push(codeBlocks.get(c) ?? { text: c.text, style: "code", preserveLeadingSpaces: true });
        break;
      }
      case "blockquote": {
        const b = token as Tokens.Blockquote;
        out.push({ stack: blockTokensToContent(b.tokens, codeBlocks, images, mathSvgs, anchors), style: "blockquote", margin: [12, 4, 0, 4] });
        break;
      }
      case "hr":
        out.push({
          canvas: [{ type: "line", x1: 0, y1: 5, x2: 495, y2: 5, lineWidth: 0.5, lineColor: "#cccccc" }],
          margin: [0, 6, 0, 6],
        });
        break;
      case "table": {
        const tbl = token as Tokens.Table;
        const cellContent = (cell: Tokens.TableCell, header: boolean): Content => {
          const content = inlineWithEmbedsToContent(cell.tokens, images, mathSvgs, anchors);
          const [first] = content;
          const alignment = (cell.align ?? undefined) as "left" | "center" | "right" | undefined;
          if (content.length === 1 && isTextContent(first)) {
            return { ...first, alignment, ...(header ? { style: "tableHeader" } : {}) };
          }
          return { stack: content, alignment, ...(header ? { style: "tableHeader" } : {}) };
        };
        const header = tbl.header.map((cell) => cellContent(cell, true));
        const body = tbl.rows.map((row) => row.map((cell) => cellContent(cell, false)));
        out.push({
          table: {
            headerRows: 1,
            widths: Array(tbl.header.length).fill("*"),
            body: [header, ...body] as Content[][],
          },
          layout: "lightHorizontalLines",
          margin: [0, 6, 0, 6],
        });
        break;
      }
      case "inlineKatex":
      case "blockKatex":
      case "inlineKatexMultiline":
      case "blockKatexDollar": {
        const math = mathSvgs.get(token);
        if (math) out.push(mathToContent(math));
        else out.push({ text: (token as MathToken).text });
        break;
      }
      case "space":
      case "html":
      case "def":
        break;
      default: {
        const txt = (token as { text?: string }).text;
        if (txt) out.push({ text: txt });
      }
    }
  }
  return out;
}

function svgToPng(svgString: string): Promise<MermaidPngResult> {
  return new Promise((resolve, reject) => {
    const parser = new DOMParser();
    const svgDoc = parser.parseFromString(svgString, "image/svg+xml");
    const svgEl = svgDoc.documentElement;

    const viewBox = svgEl.getAttribute("viewBox");
    let width = 600;
    let height = 400;
    if (viewBox) {
      const parts = viewBox.split(/\s+/).map(Number);
      if (parts.length === 4) {
        width = parts[2];
        height = parts[3];
      }
    } else {
      const wAttr = svgEl.getAttribute("width");
      const hAttr = svgEl.getAttribute("height");
      if (wAttr && hAttr) {
        width = parseFloat(wAttr);
        height = parseFloat(hAttr);
      }
    }

    const encoded = encodeURIComponent(svgString)
      .replace(/'/g, "%27")
      .replace(/"/g, "%22");
    const dataUrl = "data:image/svg+xml;charset=utf-8," + encoded;

    const img = new Image();
    img.onload = () => {
      try {
        const canvas = document.createElement("canvas");
        const scale = 2; // high-DPI for crisp print output
        canvas.width = width * scale;
        canvas.height = height * scale;

        const ctx = canvas.getContext("2d");
        if (!ctx) {
          reject(new Error("Could not get canvas 2d context"));
          return;
        }

        ctx.scale(scale, scale);
        ctx.drawImage(img, 0, 0);
        resolve({
          pngUrl: canvas.toDataURL("image/png"),
          width,
          height,
        });
      } catch (err) {
        reject(err);
      }
    };
    img.onerror = (err) => {
      reject(new Error("Failed to load SVG into image: " + String(err)));
    };
    img.src = dataUrl;
  });
}

/**
 * Collect code blocks at every nesting level, including lists and quotes.
 */
function collectCodeTokens(tokens: Token[]): Tokens.Code[] {
  const out: Tokens.Code[] = [];
  const walk = (list: Token[]) => {
    for (const t of list) {
      if (t.type === "code") {
        out.push(t as Tokens.Code);
      }
      if (t.type === "list") {
        for (const item of (t as Tokens.List).items) {
          if (Array.isArray(item.tokens)) walk(item.tokens);
        }
      } else if ("tokens" in t && Array.isArray((t as { tokens?: Token[] }).tokens)) {
        walk((t as { tokens: Token[] }).tokens);
      }
    }
  };
  walk(tokens);
  return out;
}

/** Walks the token tree collecting every TeX token, including inside lists
 *  and table cells. */
function collectMathTokens(tokens: Token[]): MathToken[] {
  const out: MathToken[] = [];
  const walk = (list: Token[]) => {
    for (const t of list) {
      if (isMathToken(t)) {
        out.push(t);
        continue;
      }
      if (t.type === "list") {
        for (const item of (t as Tokens.List).items) {
          if (Array.isArray(item.tokens)) walk(item.tokens);
        }
      } else if (t.type === "table") {
        const tbl = t as Tokens.Table;
        for (const cell of tbl.header) if (Array.isArray(cell.tokens)) walk(cell.tokens);
        for (const row of tbl.rows) for (const cell of row) if (Array.isArray(cell.tokens)) walk(cell.tokens);
      } else if ("tokens" in t && Array.isArray((t as { tokens?: Token[] }).tokens)) {
        walk((t as { tokens: Token[] }).tokens);
      }
    }
  };
  walk(tokens);
  return out;
}

/** Converts MathJax's 1000-units-per-em viewBox into a print width at the
 *  document's font size. */
function measureMathSvg(svg: string, displayMode: boolean): { width: number; height: number; descent: number } {
  const viewBox = new DOMParser()
    .parseFromString(svg, "image/svg+xml")
    .documentElement.getAttribute("viewBox")
    ?.split(/[,\s]+/)
    .map(Number);
  const widthUnits = viewBox?.length === 4 ? viewBox[2] : 3000;
  const fontSize = displayMode ? 13 : 11;
  return {
    width: Math.max(1, (widthUnits / 1000) * fontSize),
    height: Math.max(1, ((viewBox?.[3] ?? 1000) / 1000) * fontSize),
    descent: Math.max(0, ((viewBox?.[1] ?? -800) + (viewBox?.[3] ?? 1000)) / 1000 * fontSize),
  };
}

async function preRenderMathSvgs(
  mathTokens: MathToken[],
  mathSvgs: MathSvgMap,
): Promise<void> {
  let renderMathSvg: typeof import("./mathRenderer").renderMathSvg;
  try {
    const { createMathRenderer } = await import("./mathRenderer");
    renderMathSvg = createMathRenderer();
  } catch (err) {
    console.error("Failed to load MathJax for PDF export:", err);
    return;
  }
  for (const token of mathTokens) {
    try {
      const svg = renderMathSvg(token.text, token.displayMode);
      mathSvgs.set(token, {
        svg,
        ...measureMathSvg(svg, token.displayMode),
        displayMode: token.displayMode,
        id: crypto.randomUUID(),
        inlineAssets: new Map(),
      });
    } catch (err) {
      console.error("Failed to render TeX for PDF:", err);
    }
  }
}

async function preRenderCodeBlocks(
  codeTokens: Tokens.Code[],
  codeBlocks: PdfCodeBlockMap,
): Promise<void> {
  for (let i = 0; i < codeTokens.length; i++) {
    const token = codeTokens[i];
    if (token.lang !== "mermaid") {
      codeBlocks.set(token, {
        text: await highlightExportCode(token.text, token.lang),
        style: "code",
        preserveLeadingSpaces: true,
        preserveTrailingSpaces: true,
      });
      continue;
    }
    const id = `mermaid-pdf-${Date.now()}-${i}`;
    try {
      const svg = await renderMermaidSvg(token.text, id, { theme: "default" });
      const png = await svgToPng(svg);
      codeBlocks.set(token, {
        image: png.pngUrl,
        width: Math.min(495, png.width || 495),
        margin: [0, 6, 0, 6],
        alignment: "center",
      });
    } catch (err) {
      console.error("Failed to render Mermaid diagram for PDF:", err);
      const tempEl = document.getElementById(id);
      if (tempEl) tempEl.remove();
    }
  }
}

export async function buildPdfDocDefinition(markdown: string, title: string, filePath: string | null): Promise<TDocumentDefinitions> {
  const { frontmatterYaml, body } = splitRenderableFrontmatter(markdown);
  const tokens = lexMarkdown(body);

  const codeBlocks: PdfCodeBlockMap = new WeakMap();
  const codeTokens = collectCodeTokens(tokens);
  if (codeTokens.length > 0) {
    await preRenderCodeBlocks(codeTokens, codeBlocks);
  }

  const images: ImageMap = new WeakMap();
  const imageTokens = collectImageTokens(tokens);
  if (imageTokens.length > 0) {
    await preRenderImages(imageTokens, filePath ? dirname(filePath) : "", images);
  }

  const mathSvgs: MathSvgMap = new Map();
  const mathTokens = collectMathTokens(tokens);
  if (mathTokens.length > 0) {
    await preRenderMathSvgs(mathTokens, mathSvgs);
  }

  const anchors = collectHeadingAnchors(tokens);
  const content = blockTokensToContent(tokens, codeBlocks, images, mathSvgs, anchors);
  if (frontmatterYaml !== null) {
    content.unshift({ text: frontmatterYaml, style: "frontmatter", preserveLeadingSpaces: true });
  }

  const definition: TDocumentDefinitions = {
    info: { title },
    content,
    defaultStyle: { font: "Roboto", fontSize: 11, lineHeight: 1.4, color: "#1a1d23" },
    pageMargins: [50, 50, 50, 50],
    styles: {
      h1: { fontSize: HEADING_FONT_SIZES[0], bold: true, color: "#111", margin: [0, 12, 0, 6] },
      h2: { fontSize: HEADING_FONT_SIZES[1], bold: true, color: "#111", margin: [0, 10, 0, 6] },
      h3: { fontSize: HEADING_FONT_SIZES[2], bold: true, color: "#111", margin: [0, 8, 0, 4] },
      h4: { fontSize: HEADING_FONT_SIZES[3], bold: true, color: "#111", margin: [0, 6, 0, 4] },
      h5: { fontSize: HEADING_FONT_SIZES[4], bold: true, color: "#666", margin: [0, 4, 0, 2] },
      h6: { fontSize: HEADING_FONT_SIZES[5], bold: true, color: "#666", margin: [0, 4, 0, 2] },
      paragraph: { margin: [0, 4, 0, 4] },
      code: { fontSize: 9.5, background: "#f0f0f0", margin: [0, 4, 0, 4] },
      codespan: { background: "#f0f0f0" },
      blockquote: { color: "#555", italics: true },
      frontmatter: { fontSize: 9, color: "#666", margin: [0, 0, 0, 12] },
      tableHeader: { bold: true, fillColor: "#f5f7fa" },
    },
  };
  registerInlineMath(definition, new Map([...mathSvgs.values()].flatMap((math) => [...math.inlineAssets])));
  return definition;
}

/**
 * Generates a vector PDF from the document via pdfmake and writes it to a
 * user-chosen path. Output is real selectable text (not a rasterized snapshot).
 */
export async function exportPdf(markdown: string, filePath: string | null): Promise<boolean> {
  try {
    const title = getExportTitle(filePath);

    const savePath = await save({
      filters: [{ name: "PDF Document", extensions: ["pdf"] }],
      defaultPath: `${title}.pdf`,
    });
    if (!savePath) return false;

    const docDef = await buildPdfDocDefinition(markdown, title, filePath);
    const pdfMake = await loadPdfMake();
    const bytes = await renderPdfWithInlineMath(docDef, async (definition) => {
      const blob = await pdfMake.createPdf(definition).getBlob();
      return new Uint8Array(await blob.arrayBuffer());
    });
    await writeFile(savePath as string, bytes);
    showToast('Exported as PDF');
    return true;
  } catch (e) {
    console.error("PDF export failed:", e);
    await message(`PDF export failed: ${e instanceof Error ? e.message : String(e)}`, { title: 'Export Error', kind: 'error' });
    return false;
  }
}
