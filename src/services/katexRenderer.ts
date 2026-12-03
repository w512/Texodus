/**
 * Lazy KaTeX entry point.
 *
 * The preview only pays for KaTeX when the open document contains TeX.
 * `mathRenderer.ts` is the separate MathJax path used for PDF export (SVG).
 */
type Katex = typeof import('katex').default;

let katex: Katex | null = null;
let loading: Promise<void> | null = null;

export function isKatexReady(): boolean {
  return katex !== null;
}

export function ensureKatex(): Promise<void> {
  loading ??= import('katex').then((module) => {
    katex = module.default;
  });
  return loading;
}

/**
 * KaTeX output is a pure function of the formula and the display mode, and the
 * preview renders every formula of the document again at each pause in typing
 * — the lexer's tokens are rebuilt from scratch, so nothing else remembers them.
 * Formulas rendered before come from here, in least-recently-used order.
 *
 * Two limits, because a formula's MathML can run to hundreds of kilobytes and
 * counting formulas alone would let a few of them fill memory: a number of
 * entries, and a number of characters kept. An entry that alone would take an
 * eighth of the character budget is not kept at all — it would push out the
 * rest of the document for one formula that is slow to render anyway.
 *
 * The limits are generous on purpose. A render walks the whole document in
 * order, which is the worst case for least-recently-used: a document with more
 * formulas than the cache holds evicts each one just before it is needed again
 * and gets no hits at all. A typical formula is ~1.4 k characters with its key,
 * so these hold well over a thousand of them in about 3 MB.
 */
export const KATEX_CACHE_LIMITS = { entries: 2000, characters: 4_000_000 };

const rendered = new Map<string, string>();
let cachedCharacters = 0;

/** Forgets every cached formula. For tests, which share this module. */
export function clearKatexCache(): void {
  rendered.clear();
  cachedCharacters = 0;
}

function forget(key: string): void {
  const value = rendered.get(key);
  if (value === undefined) return;
  rendered.delete(key);
  cachedCharacters -= key.length + value.length;
}

export function renderTexToMathml(tex: string, displayMode: boolean): string {
  if (!katex) throw new Error('KaTeX is not loaded; call ensureKatex() first');

  // Display and inline renderings of one formula differ, hence the prefix.
  const key = (displayMode ? 'D' : 'I') + tex;
  const known = rendered.get(key);
  if (known !== undefined) {
    // Used again: move it to the young end, where eviction comes last.
    rendered.delete(key);
    rendered.set(key, known);
    return known;
  }

  const mathml = katex.renderToString(tex, {
    throwOnError: false,
    output: 'mathml',
    displayMode,
  });

  const size = key.length + mathml.length;
  if (size <= KATEX_CACHE_LIMITS.characters / 8) {
    rendered.set(key, mathml);
    cachedCharacters += size;
    while (rendered.size > KATEX_CACHE_LIMITS.entries || cachedCharacters > KATEX_CACHE_LIMITS.characters) {
      forget(rendered.keys().next().value as string);
    }
  }
  return mathml;
}
