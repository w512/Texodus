/**
 * Single source of truth for converting markdown to safe HTML.
 *
 * Both the live preview (MarkdownPreview.vue) and the HTML/PDF export
 * pipeline (exportService.ts) used to duplicate the DOMPurify whitelist
 * and the `marked` options. Keeping them in one place ensures sanitization
 * rules can't quietly drift between the two surfaces.
 */
import { marked, Renderer, type MarkedExtension, type MarkedOptions, type Token, type Tokens } from 'marked';
import { ensureKatex, isKatexReady, renderTexToMathml } from './katexRenderer';
import DOMPurify from 'dompurify';
import { detectFrontmatterState, extractFrontmatterBody, splitFrontmatter } from '../utils/frontmatter';
import { createHeadingSlugger, htmlToPlainText } from '../utils/headingSlug';

export const MARKED_OPTIONS = {
  breaks: true,
  gfm: true,
  async: false,
} satisfies MarkedOptions & { async: false };

// Heading anchors: marked has emitted plain `<h2>` since v7, so `#section`
// links had no target and clicking a table-of-contents entry did nothing in
// the preview *and* in exported HTML (issue #8). Slugs are GitHub-compatible
// and de-duplicated per document, so the slugger has to be reset at the start
// of every render — see `startDocument` below.
const slugger = createHeadingSlugger();

// GFM task-list checkboxes carry a `data-task` marker so the preview can map
// a clicked checkbox back to its source `[ ]`/`[x]` by index. Without it, a
// raw-HTML `<input type="checkbox">` in the document shifts the DOM index
// against `collectMarkdownTaskCheckboxes` and clicks toggle the wrong item.
// (`disabled` is emitted like stock marked but stripped by the sanitizer —
// that's what makes the checkboxes clickable in the preview.)
//
// MARKED_OPTIONS is folded into the defaults here, and lexMarkdown /
// parseMarkdownTokens below call marked without an options argument: marked's
// `lexer(src, options)` / `parser(tokens, options)` *replace* the defaults
// with explicit options (`options ?? this.defaults`, no merge), which silently
// drops this renderer override — data-task disappears and preview checkbox
// clicks stop mapping back to source markers.
// KaTeX emits MathML only: no stylesheet or font files, so the same output
// works in the live preview and in self-contained HTML exports. The engine is
// loaded lazily the first time a document actually contains TeX.

interface MultilineKatexToken extends Tokens.Generic {
  type: 'inlineKatexMultiline' | 'blockKatexDollar';
  text: string;
  displayMode: boolean;
}

// The upstream extension refuses newlines inside `$...$`, treats `$` on its
// own line as inline rather than display math, and closes on nested `$` inside
// `\text{…$…$…}`. All three are easy to hit while writing TeX in prose, so
// this extension runs first and handles them.
const INLINE_TEX_END = /[\s?!.,:;？！。，：)\]}]/;
const BLOCK_DOLLAR_TEX = /^\$[ \t]*\n([\s\S]+?)\n\$[ \t]*(?:\n|$)/;
const BLOCK_BRACKET_TEX = /^\\\[[ \t]*(?:\n)?([\s\S]+?)\\\][ \t]*(?:\n|$)/;

const TEX_ENVIRONMENTS = [
  'equation\\*?', 'align\\*?', 'alignat\\*?', 'gather\\*?',
  'aligned', 'gathered', 'split', 'multline\\*?', 'eqnarray\\*?',
  'displaymath', 'matrix', 'pmatrix', 'bmatrix', 'Bmatrix',
  'vmatrix', 'Vmatrix', 'cases', 'dcases', 'rcases', 'array', 'smallmatrix',
];
const BLOCK_ENVIRONMENT_TEX = new RegExp(
  `^\\\\begin\\{(${TEX_ENVIRONMENTS.join('|')})\\}([\\s\\S]+?)\\\\end\\{\\1\\}[ \\t]*(?:\\n|$)`,
);

// ponytail: support opaque #RGB/#RRGGBB only; add alpha forms when requested.
const HEX_COLOR_AT = /#[\da-f]{3}(?:[\da-f]{3})?(?![\w])/iy;

/**
 * Index of the first `#rgb` / `#rrggbb` colour that does not continue a word —
 * what `(?<![\w])#[\da-f]{3}(?:[\da-f]{3})?(?![\w])` finds, without scanning for it.
 * The lexer asks this about the *rest of the paragraph* for every piece of text
 * it cuts, and a regex with a lookbehind walks the whole rest each time even
 * when there is no `#` in it: a long paragraph cost its length squared.
 * `indexOf` runs at memory speed, and only a real `#` gets looked at.
 */
export function findHexColorStart(src: string): number | undefined {
  for (let i = src.indexOf('#'); i >= 0; i = src.indexOf('#', i + 1)) {
    if (i > 0 && /\w/.test(src[i - 1])) continue;
    HEX_COLOR_AT.lastIndex = i;
    if (HEX_COLOR_AT.test(src)) return i;
  }
  return undefined;
}

interface HexColorToken extends Tokens.Generic {
  type: 'inlineColorSwatch';
  text: string;
  color: string;
}

export function normalizeHexColor(value: string): string | null {
  if (!/^#(?:[\da-f]{3}|[\da-f]{6})$/i.test(value)) return null;
  const digits = value.slice(1).toLowerCase();
  return digits.length === 3
    ? `#${digits.split('').map((digit) => digit + digit).join('')}`
    : `#${digits}`;
}

function colorSwatchHtml(color: string): string {
  return `<span aria-hidden="true" data-color-swatch="${color}"></span>`;
}

const defaultRenderer = new Renderer();

function colorSwatches(): MarkedExtension {
  return {
    extensions: [{
      name: 'inlineColorSwatch',
      level: 'inline',
      start: findHexColorStart,
      tokenizer(src) {
        const match = /^#[\da-f]{3}(?:[\da-f]{3})?(?![\w])/i.exec(src);
        if (!match) return;
        const color = normalizeHexColor(match[0]);
        if (!color) return;
        return {
          type: 'inlineColorSwatch',
          raw: match[0],
          text: match[0],
          color,
        };
      },
      renderer(token) {
        const colorToken = token as HexColorToken;
        return `${colorSwatchHtml(colorToken.color)}${escapeHtmlText(colorToken.text)}`;
      },
    }],
  };
}

/**
 * How many characters of formula may sit between an inline opening delimiter
 * and its closing one. Prose is full of lone dollars — "$5", "$HOME" — and each
 * one sets off a search for a partner; with nothing to stop it, that search
 * runs to the end of the paragraph and fails, so a paragraph with n of them
 * cost n² (4000 prices took 1.2 s on every render). Inline math is short, so
 * the search gives up after a bound. A lone `$` is the ambiguous one and gets
 * the tight bound; `$$`, `\(` and `\[` are opened on purpose and may be long.
 */
export const INLINE_TEX_MAX_SPAN = { dollar: 1000, explicit: 20000 };

type TexDelimiter = { open: string; close: string; displayMode: boolean; maxSpan: number };

const INLINE_TEX_DELIMITERS: TexDelimiter[] = [
  { open: '$$', close: '$$', displayMode: true, maxSpan: INLINE_TEX_MAX_SPAN.explicit },
  { open: '\\(', close: '\\)', displayMode: false, maxSpan: INLINE_TEX_MAX_SPAN.explicit },
  { open: '\\[', close: '\\]', displayMode: true, maxSpan: INLINE_TEX_MAX_SPAN.explicit },
  { open: '$', close: '$', displayMode: false, maxSpan: INLINE_TEX_MAX_SPAN.dollar },
];

/** Finds the closing delimiter of inline TeX. Dollars inside braces are part
 *  of `\text{…$…$…}` (math embedded in text mode), and escaped delimiters are
 *  literal, so neither can close the formula. The formula is at most `maxSpan`
 *  characters long: a closing delimiter further away is not looked for. */
export function findTexEnd(
  src: string,
  openLength: number,
  close: string,
  maxSpan = Infinity,
): number | null {
  let braceDepth = 0;
  const limit = Math.min(src.length, openLength + maxSpan + 1);
  for (let i = openLength; i < limit; i++) {
    const char = src[i];
    if (char === '\\') {
      if (close !== '$' && braceDepth === 0 && src.startsWith(close, i)) return i;
      i++;
      continue;
    }
    if (char === '{') {
      braceDepth++;
      continue;
    }
    if (char === '}' && braceDepth > 0) {
      braceDepth--;
      continue;
    }
    if (char === '\n') {
      let next = i + 1;
      while (src[next] === ' ' || src[next] === '\t') next++;
      if (src[next] === '\n') return null;
      continue;
    }
    if (braceDepth > 0 || !src.startsWith(close, i)) continue;
    if (close === '$') {
      const next = src[i + 1];
      if (next !== undefined && !INLINE_TEX_END.test(next)) continue;
    }
    return i;
  }
  return null;
}

/** Where a delimiter can start: any `$` (which covers `$$` too), or a
 *  backslash that opens `\(` or `\[`. One pattern, so a text with none of them
 *  is scanned once rather than once per delimiter. */
const TEX_OPENER = /\$|\\[([]/g;

/** True when the character at `index` is preceded by an odd number of
 *  backslashes: `\$` is a literal dollar, but in `\\$` the backslashes pair up
 *  and the dollar is free. */
function isEscaped(src: string, index: number): boolean {
  let backslashes = 0;
  for (let i = index - 1; i >= 0 && src[i] === '\\'; i--) backslashes++;
  return backslashes % 2 === 1;
}

/** Index of the first inline-TeX opening delimiter that is not escaped. The
 *  lexer asks this about the rest of the paragraph at every piece of text it
 *  cuts, so it stops at the first hit instead of listing them all. */
export function findInlineTexStart(src: string): number | undefined {
  TEX_OPENER.lastIndex = 0;
  for (let match = TEX_OPENER.exec(src); match; match = TEX_OPENER.exec(src)) {
    if (!isEscaped(src, match.index)) return match.index;
  }
  return undefined;
}

/** KaTeX lacks a few LaTeX environment wrappers that MathJax understands.
 *  Normalize only those wrappers for the preview/HTML renderer. */
function normalizeTexForKatex(tex: string): string {
  return tex.replace(
    /\\begin\{(displaymath|multline\*?|eqnarray\*?)\}([\s\S]*?)\\end\{\1\}/g,
    (_match, env: string, body: string) => {
      if (env === 'displaymath') return body;
      if (env === 'multline') return `\\begin{gather}${body}\\end{gather}`;
      if (env === 'multline*') return `\\begin{gather*}${body}\\end{gather*}`;
      if (env === 'eqnarray' || env === 'eqnarray*') {
        return `\\begin{aligned}${body}\\end{aligned}`;
      }
      return _match;
    },
  );
}

function renderKatexToken(token: MultilineKatexToken): string {
  // HTML render paths await ensureTexRendering() first. Sync plain-text
  // callers keep the source as a fallback until the lazy engine is ready.
  const html = isKatexReady()
    ? renderTexToMathml(normalizeTexForKatex(token.text.trim()), token.displayMode)
    : escapeHtmlText(token.raw.trim());
  return token.type === 'blockKatexDollar' ? `${html}\n` : html;
}

function multilineKatex(): MarkedExtension {
  return {
    extensions: [
      {
        name: 'blockKatexDollar',
        level: 'block',
        tokenizer(src) {
          const match = BLOCK_DOLLAR_TEX.exec(src);
          if (!match) return;
          return {
            type: 'blockKatexDollar',
            raw: match[0],
            text: match[1],
            displayMode: true,
          };
        },
        renderer(token) {
          return renderKatexToken(token as MultilineKatexToken);
        },
      },
      {
        name: 'blockLatexBracket',
        level: 'block',
        tokenizer(src) {
          const match = BLOCK_BRACKET_TEX.exec(src);
          if (!match) return;
          return {
            type: 'blockKatexDollar',
            raw: match[0],
            text: match[1],
            displayMode: true,
          };
        },
        renderer(token) {
          return renderKatexToken(token as MultilineKatexToken);
        },
      },
      {
        name: 'blockLatexEnvironment',
        level: 'block',
        tokenizer(src) {
          const match = BLOCK_ENVIRONMENT_TEX.exec(src);
          if (!match) return;
          return {
            type: 'blockKatexDollar',
            raw: match[0],
            text: match[0].trimEnd(),
            displayMode: true,
          };
        },
        renderer(token) {
          return renderKatexToken(token as MultilineKatexToken);
        },
      },
      {
        name: 'inlineKatexMultiline',
        level: 'inline',
        start: findInlineTexStart,
        tokenizer(src) {
          const delimiter = INLINE_TEX_DELIMITERS.find(({ open }) => src.startsWith(open));
          if (!delimiter) return;
          if (delimiter.open === '$' && src[1] === '$') return;
          const end = findTexEnd(src, delimiter.open.length, delimiter.close, delimiter.maxSpan);
          if (end === null || end === delimiter.open.length) return;
          return {
            type: 'inlineKatexMultiline',
            raw: src.slice(0, end + delimiter.close.length),
            text: src.slice(delimiter.open.length, end),
            displayMode: delimiter.displayMode,
          };
        },
        renderer(token) {
          return renderKatexToken(token as MultilineKatexToken);
        },
      },
    ],
  };
}

marked.use(multilineKatex());
marked.use(colorSwatches());

marked.use({
  ...MARKED_OPTIONS,
  renderer: {
    checkbox({ checked }: Tokens.Checkbox): string {
      return `<input ${checked ? 'checked="" ' : ''}disabled="" type="checkbox" data-task="">`;
    },
    heading({ tokens, depth }: Tokens.Heading): string {
      const inlineHtml = this.parser.parseInline(tokens);
      const id = slugger.slug(plainInlineText(tokens));
      // Emitted as data-anchor, promoted to `id` by the hook below — DOMPurify
      // drops an `id` outright when its value names a document property
      // ("title", "body", "images", …), and a heading called "Title" losing
      // its anchor is exactly the case a table of contents hits first.
      return `<h${depth} data-anchor="${escapeHtmlAttribute(id)}">${inlineHtml}</h${depth}>\n`;
    },
    codespan(token: Tokens.Codespan): string {
      const html = defaultRenderer.codespan(token);
      const color = normalizeHexColor(token.text);
      return color ? `${colorSwatchHtml(color)}${html}` : html;
    },
  },
});

function escapeHtmlAttribute(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
}

const ALLOWED_TAGS = [
  'h1','h2','h3','h4','h5','h6','p','br','hr',
  'ul','ol','li','blockquote','pre','code',
  // 'u' backs the Underline formatting command (useFormatting inserts <u>…</u>).
  'strong','em','del','u','a','img','table','thead',
  'tbody','tr','th','td','sup','sub','span','div',
  'input',
  // KaTeX MathML output.
  'math','semantics','annotation','mrow','mi','mn','mo','mtext','mspace',
  'msup','msub','msubsup','mfrac','msqrt','mroot','mover','munder',
  'munderover','mtable','mtr','mtd','mstyle','mpadded','mphantom','menclose',
  'mmultiscripts','mprescripts','none',
];

const ALLOWED_ATTR = [
  'href','src','alt','title','class','id','rel','type','checked','data-task','data-anchor','data-color-swatch','aria-hidden',
  // MathML attributes emitted by KaTeX. None can carry a URL or a script.
  'xmlns','display','encoding','mathvariant','displaystyle','scriptlevel',
  'stretchy','fence','separator','lspace','rspace','accent','accentunder',
  'columnalign','columnlines','columnspacing','rowlines','rowspacing',
  'frame','framespacing','width','height','depth','voffset','linethickness',
  'notation','mathcolor','mathbackground','mathsize',
];

/** Exactly the shape `slugifyHeadingText` can produce: letters, digits,
 *  combining marks, `_` and `-`. No quotes, no colons, no dots — nothing that
 *  could carry script or a URL scheme. */
const ANCHOR_ID = /^[\p{L}\p{N}\p{M}_-]+$/u;

/**
 * Promotes the heading renderer's `data-anchor` to a real `id`, after
 * DOMPurify has finished with the element.
 *
 * DOMPurify's anti-clobbering rule strips any `id` whose value is a property
 * name on `document` — which silently killed the anchor on every heading
 * called "Title", "Body" or "Images". Re-applying it here is narrow by
 * construction: only h1–h6, only from an attribute our own renderer writes,
 * and only for slug-shaped values, so no user-authored `id` can reach this
 * path and the value can never be anything but an anchor name.
 */
DOMPurify.addHook('afterSanitizeAttributes', (node) => {
  if (node.nodeType !== 1) return;
  const element = node as Element;
  const anchor = element.getAttribute('data-anchor');
  if (anchor !== null) {
    element.removeAttribute('data-anchor');
    if (/^h[1-6]$/i.test(element.tagName) && ANCHOR_ID.test(anchor)) {
      element.setAttribute('id', anchor);
    }
  }

  const color = element.getAttribute('data-color-swatch');
  if (color && element.tagName.toLowerCase() === 'span' && /^#[\da-f]{6}$/i.test(color)) {
    const swatch = element as HTMLElement;
    swatch.style.display = 'inline-block';
    swatch.style.width = '0.85em';
    swatch.style.height = '0.85em';
    swatch.style.backgroundColor = color;
    swatch.style.border = '1px solid currentColor';
    swatch.style.borderRadius = '2px';
    swatch.style.verticalAlign = '-0.08em';
    swatch.style.marginRight = '0.3em';
  } else if (color !== null) {
    element.removeAttribute('data-color-swatch');
  }
});

export function sanitizeMarkdownHtml(rawHtml: string): string {
  return DOMPurify.sanitize(rawHtml, { ALLOWED_TAGS, ALLOWED_ATTR });
}

export function lexMarkdown(markdown: string): Token[] {
  return marked.lexer(markdown);
}

/**
 * Resets the per-document anchor state. Every entry point that produces HTML
 * calls it first: duplicate heading text is numbered in document order, so a
 * slugger carried over from the previous render would start counting at the
 * wrong place and shift every repeated anchor.
 */
export function startDocument(): void {
  slugger.reset();
}

export function parseMarkdownTokens(tokens: Token[]): string {
  startDocument();
  return marked.parser(tokens) as string;
}

/** True when the token tree contains one of the TeX tokens produced above. */
function hasTexTokens(tokens: Token[]): boolean {
  const containsTex = (value: unknown): boolean => {
    if (Array.isArray(value)) return value.some(containsTex);
    if (!value || typeof value !== 'object') return false;
    const node = value as { type?: string };
    if (node.type === 'inlineKatexMultiline' || node.type === 'blockKatexDollar') return true;
    return Object.values(value).some(containsTex);
  };
  return containsTex(tokens);
}

/** Loads KaTeX only when the document actually needs to render TeX. */
export async function ensureTexRendering(tokens: Token[]): Promise<void> {
  if (hasTexTokens(tokens)) await ensureKatex();
}

/**
 * The visible text of an inline markdown fragment, produced by the same
 * pipeline the heading renderer uses. Callers that need to reproduce a
 * heading's anchor (the table-of-contents builder) must slug *this* string,
 * or their links drift from the ids in the rendered HTML.
 *
 * Called without an options argument on purpose — see the note above
 * `marked.use`: passing options replaces the configured defaults.
 */
// Heading text must not depend on whether the lazy math engine has loaded.
// Keep TeX source in labels and ignore KaTeX's duplicated visual/annotation
// text when assigning anchors or generating the table of contents.
function plainInlineText(tokens: Token[]): string {
  return htmlToPlainText(tokens.map((token) => {
    if (token.type === 'inlineKatexMultiline' || token.type === 'blockKatexDollar') {
      return escapeHtmlText(token.raw.trim());
    }
    if ('tokens' in token && Array.isArray(token.tokens)) return escapeHtmlText(plainInlineText(token.tokens));
    if (token.type === 'html') return token.raw;
    if (token.type === 'br') return ' ';
    const text = 'text' in token && typeof token.text === 'string' ? token.text : '';
    return token.type === 'text' || token.type === 'escape' ? text : escapeHtmlText(text);
  }).join(''));
}

export function inlineMarkdownToPlainText(markdown: string): string {
  return plainInlineText(marked.Lexer.lexInline(markdown));
}

export async function renderMarkdownToSafeHtml(markdown: string): Promise<string> {
  const { frontmatterYaml, body } = splitRenderableFrontmatter(markdown);
  const tokens = lexMarkdown(body);
  await ensureTexRendering(tokens);
  const frontmatterHtml = frontmatterYaml !== null ? renderFrontmatterHtml(frontmatterYaml) : '';
  return sanitizeMarkdownHtml(frontmatterHtml + parseMarkdownTokens(tokens));
}

/**
 * YAML frontmatter isn't markdown: fed straight to `marked`, its `---`
 * delimiters parse as `<hr>`s and the `key: value` lines collapse into a
 * setext `<h2>` — giant bold text at the top of the document. Every render
 * surface (live preview, HTML export, PDF export) must split it off first
 * and render it as a dedicated metadata block.
 */
export interface RenderableMarkdown {
  /** Raw YAML between the `---` delimiters, or null when the document has none. */
  frontmatterYaml: string | null;
  /** The markdown that should reach the marked lexer. */
  body: string;
  /** Source lines consumed by the frontmatter block — shift body line anchors by this. */
  bodyLineOffset: number;
  /** Source chars consumed by the frontmatter block — shift body char positions by this. */
  bodyCharOffset: number;
}

const NO_FRONTMATTER: RenderableMarkdown = Object.freeze({
  frontmatterYaml: null,
  body: '',
  bodyLineOffset: 0,
  bodyCharOffset: 0,
});

export function splitRenderableFrontmatter(markdown: string): RenderableMarkdown {
  // Only a block detected as real frontmatter (opens on the first line and
  // has at least one `key:` line) is split off; an empty or key-less block is
  // more likely deliberate markdown (`---` rules) and stays untouched.
  if (detectFrontmatterState(markdown) !== 'valid') {
    return { ...NO_FRONTMATTER, body: markdown };
  }
  const [raw, body] = splitFrontmatter(markdown);
  let lineOffset = 0;
  for (const c of raw) if (c === '\n') lineOffset++;
  return {
    frontmatterYaml: extractFrontmatterBody(markdown) ?? '',
    body,
    bodyLineOffset: lineOffset,
    bodyCharOffset: raw.length,
  };
}

function escapeHtmlText(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/** Renders split-off frontmatter as a muted metadata block. The
 *  `language-yaml` class lets the preview's lazy Prism loader pick it up for
 *  key/value highlighting; `frontmatter` styles it apart from real code. */
export function renderFrontmatterHtml(frontmatterYaml: string): string {
  return `<pre class="frontmatter"><code class="language-yaml">${escapeHtmlText(frontmatterYaml)}</code></pre>\n`;
}
