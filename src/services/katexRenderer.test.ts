import { beforeEach, describe, expect, it, vi } from 'vitest';
import katex from 'katex';
import {
  clearKatexCache,
  ensureKatex,
  KATEX_CACHE_LIMITS,
  renderTexToMathml,
} from './katexRenderer';
import { ensureTexRendering, lexMarkdown, parseMarkdownTokens } from './markdownSanitizer';

// KaTeX output is a pure function of the formula and the display mode, and the
// preview renders every formula of the document again at each pause in typing.
// Formulas it has rendered before come from a cache.
beforeEach(async () => {
  await ensureKatex();
  clearKatexCache();
});

function countRenders() {
  return vi.spyOn(katex, 'renderToString');
}

describe('renderTexToMathml cache', () => {
  it('renders a formula once however often it is asked for', () => {
    const renders = countRenders();
    const first = renderTexToMathml('x^2 + y^2', false);
    const second = renderTexToMathml('x^2 + y^2', false);
    const third = renderTexToMathml('x^2 + y^2', false);

    expect(renders).toHaveBeenCalledTimes(1);
    expect(second).toBe(first);
    expect(third).toBe(first);
    expect(first).toContain('<math');
  });

  it('keeps inline and display renderings of one formula apart', () => {
    const renders = countRenders();
    const inline = renderTexToMathml('\\int_0^1 f', false);
    const display = renderTexToMathml('\\int_0^1 f', true);

    expect(renders).toHaveBeenCalledTimes(2);
    expect(display).not.toBe(inline);
    expect(display).toContain('display="block"');
    expect(inline).not.toContain('display="block"');
    expect(renderTexToMathml('\\int_0^1 f', false)).toBe(inline);
    expect(renderTexToMathml('\\int_0^1 f', true)).toBe(display);
    expect(renders).toHaveBeenCalledTimes(2);
  });

  it('keeps different formulas apart', () => {
    expect(renderTexToMathml('a', false)).not.toBe(renderTexToMathml('b', false));
  });

  it('remembers a formula that did not parse, and shows the same error', () => {
    const renders = countRenders();
    const first = renderTexToMathml('\\frac{1}{', false);
    const second = renderTexToMathml('\\frac{1}{', false);

    expect(first).toContain('katex-error');
    expect(second).toBe(first);
    expect(renders).toHaveBeenCalledTimes(1);
  });

  describe('its size', () => {
    const { entries } = KATEX_CACHE_LIMITS;

    it('forgets the least recently used formula once it holds too many', () => {
      for (let i = 0; i < entries; i++) renderTexToMathml(`a_{${i}}`, false);
      renderTexToMathml('a_{0}', false); // used again: no longer the oldest
      const renders = countRenders();

      renderTexToMathml('one_more', false); // over the limit: the oldest goes
      expect(renders).toHaveBeenCalledTimes(1);
      renders.mockClear();

      renderTexToMathml('a_{0}', false);
      expect(renders).not.toHaveBeenCalled(); // kept, being recently used
      renderTexToMathml('a_{1}', false);
      expect(renders).toHaveBeenCalledTimes(1); // evicted
    });

    it('is also bounded by how much text it keeps, not only by how many formulas', () => {
      // MathML of a big formula can run to hundreds of kilobytes.
      const big = (n: number) => `\\sum_{i=1}^{n} ${Array.from({ length: 400 }, (_, k) => `x_{${n}${k}}`).join(' + ')}`;
      const first = renderTexToMathml(big(0), false);
      expect(first.length * 2).toBeLessThan(KATEX_CACHE_LIMITS.characters);

      const count = Math.ceil(KATEX_CACHE_LIMITS.characters / first.length) + 5;
      for (let n = 1; n <= count; n++) renderTexToMathml(big(n), false);
      const renders = countRenders();

      renderTexToMathml(big(0), false); // the first, long since pushed out
      expect(renders).toHaveBeenCalledTimes(1);
      renders.mockClear();
      renderTexToMathml(big(count), false); // the last is still there
      expect(renders).not.toHaveBeenCalled();
    });

    it('does not keep a single formula that would take a large share of the budget', () => {
      const huge = Array.from({ length: 9000 }, (_, k) => `y_{${k}}`).join(' + ');
      const first = renderTexToMathml(huge, false);
      expect(first.length).toBeGreaterThan(KATEX_CACHE_LIMITS.characters / 8);
      const renders = countRenders();

      renderTexToMathml(huge, false);
      expect(renders).toHaveBeenCalledTimes(1); // rendered again: it was not kept
    });
  });
});

describe('rendering a document again', () => {
  // A render walks the whole document in order — the worst case for LRU. A
  // document with more formulas than the cache holds would evict each one just
  // before it is needed again and get no hits; the limits keep real documents
  // clear of that.
  it('serves a document of several hundred formulas entirely from the cache', async () => {
    const many = Array.from({ length: 800 }, (_, i) => `$a_{${i}} + b^{${i}}$`).join('\n\n') + '\n';
    const tokens = lexMarkdown(many);
    await ensureTexRendering(tokens);
    parseMarkdownTokens(tokens);
    const renders = countRenders();

    parseMarkdownTokens(tokens);

    expect(renders).not.toHaveBeenCalled();
  });

  const doc = Array.from({ length: 60 }, (_, i) => `Formula ${i}: $a_{${i}} + b^{${i}}$ and \\(c_${i}\\).`).join('\n\n') + '\n\n$$\\int_0^1 x\\,dx$$\n';

  async function render(markdown: string): Promise<string> {
    const tokens = lexMarkdown(markdown);
    await ensureTexRendering(tokens);
    return parseMarkdownTokens(tokens);
  }

  it('renders no formula a second time when nothing changed', async () => {
    const renders = countRenders();
    const first = await render(doc);
    const afterFirst = renders.mock.calls.length;
    expect(afterFirst).toBeGreaterThanOrEqual(121); // 60 + 60 + the display formula

    const second = await render(doc);

    expect(renders.mock.calls.length).toBe(afterFirst);
    expect(second).toBe(first);
  });

  it('renders only the formula that was edited', async () => {
    await render(doc);
    const renders = countRenders();

    await render(doc.replace('a_{7} + b^{7}', 'a_{7} + b^{8}'));

    expect(renders).toHaveBeenCalledTimes(1);
  });
});
