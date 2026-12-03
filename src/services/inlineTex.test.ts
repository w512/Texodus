import { describe, expect, it } from 'vitest';
import {
  ensureTexRendering,
  findHexColorStart,
  findInlineTexStart,
  findTexEnd,
  INLINE_TEX_MAX_SPAN,
  lexMarkdown,
  parseMarkdownTokens,
} from './markdownSanitizer';

async function render(markdown: string): Promise<string> {
  const tokens = lexMarkdown(markdown);
  await ensureTexRendering(tokens);
  return parseMarkdownTokens(tokens);
}

const hasMath = (html: string) => html.includes('<math');

/** Best of a few runs: the lowest time is the least disturbed by the machine. */
function bestOf(runs: number, work: () => void): number {
  let best = Infinity;
  for (let i = 0; i < runs; i++) {
    const start = performance.now();
    work();
    best = Math.min(best, performance.now() - start);
  }
  return best;
}

describe('findInlineTexStart', () => {
  it.each([
    ['a $x$', 2],
    ['a \\(x\\)', 2],
    ['a \\[x\\]', 2],
    ['a $$x$$', 2],
    ['plain prose', undefined],
    ['', undefined],
  ])('finds the start of %j at %s', (src, expected) => {
    expect(findInlineTexStart(src)).toBe(expected);
  });

  it('takes whichever delimiter comes first', () => {
    expect(findInlineTexStart('first \\( then $x$')).toBe(6);
    expect(findInlineTexStart('first $x$ then \\(')).toBe(6);
    expect(findInlineTexStart('a \\[b $c')).toBe(2);
  });

  it('skips an escaped delimiter and finds the next one', () => {
    expect(findInlineTexStart('\\$a $b$')).toBe(4);
    expect(findInlineTexStart('\\$ only')).toBeUndefined();
    expect(findInlineTexStart('\\\\(a \\(b')).toBe(5); // `\\(` is an escaped backslash and a paren, then a real `\(`
  });

  it('does not read the second dollar of an escaped pair as escaped too', () => {
    // `\$` is a literal dollar; the `$` after it opens a formula.
    expect(findInlineTexStart('\\$$x$')).toBe(2);
  });

  // `\\` is an escaped backslash, so the dollar after it is not escaped. (The
  // lexer happens to get this right anyway — its text rule stops at every
  // backslash — which is why it never showed up in a rendered document.)
  it('counts backslashes in pairs when deciding whether a delimiter is escaped', () => {
    expect(findInlineTexStart('\\\\$x$')).toBe(2); // two: the dollar is free
    expect(findInlineTexStart('\\\\\\$x$ y')).toBe(5); // three: the first dollar is escaped
    expect(findInlineTexStart('\\\\(x\\\\)')).toBeUndefined(); // `\\(` is not a delimiter
  });

  it('is fast on a long text with the first delimiter right at the start', () => {
    const src = '$' + 'price $5 '.repeat(50000);
    expect(bestOf(5, () => { for (let i = 0; i < 200; i++) findInlineTexStart(src); })).toBeLessThan(50);
  });

  it('is fast on a long text that has no delimiter at all', () => {
    const src = 'plain words '.repeat(50000);
    expect(bestOf(5, () => { for (let i = 0; i < 20; i++) findInlineTexStart(src); })).toBeLessThan(100);
  });
});

describe('findTexEnd', () => {
  it('finds a closing dollar followed by whitespace, punctuation or the end', () => {
    expect(findTexEnd('x^2$ and', 0, '$')).toBe(3);
    expect(findTexEnd('x^2$.', 0, '$')).toBe(3);
    expect(findTexEnd('x^2$', 0, '$')).toBe(3);
  });

  it('does not close on a dollar that sits right before a letter or digit', () => {
    expect(findTexEnd('5 usd and $6 usd', 0, '$')).toBeNull();
  });

  it('keeps dollars inside braces out of the way', () => {
    expect(findTexEnd('\\text{cost $5$ ok} $ end', 0, '$')).toBe(19);
  });

  it('stops at a blank line', () => {
    expect(findTexEnd('x\n\ny$ end', 0, '$')).toBeNull();
  });

  it('closes a LaTeX delimiter on its own backslash form', () => {
    expect(findTexEnd('x\\) tail', 0, '\\)')).toBe(1);
  });

  it('looks no further than the span it is given', () => {
    const body = 'x'.repeat(10);
    expect(findTexEnd(`${body}$ end`, 0, '$', 10)).toBe(10); // exactly maxSpan characters of formula
    expect(findTexEnd(`${body}$ end`, 0, '$', 9)).toBeNull(); // one more than allowed
  });
});

describe('how long inline TeX may be', () => {
  const { dollar, explicit } = INLINE_TEX_MAX_SPAN;

  it('renders a single-dollar formula up to the limit and leaves a longer one as text', async () => {
    expect(hasMath(await render(`$${'x'.repeat(dollar)}$ end\n`))).toBe(true);
    expect(hasMath(await render(`$${'x'.repeat(dollar + 1)}$ end\n`))).toBe(false);
  });

  it('allows the explicit delimiters much longer formulas', async () => {
    expect(explicit).toBeGreaterThan(dollar * 5);
    expect(hasMath(await render(`\\(${'x'.repeat(explicit)}\\) end\n`))).toBe(true);
    expect(hasMath(await render(`\\(${'x'.repeat(explicit + 1)}\\) end\n`))).toBe(false);
    expect(hasMath(await render(`$$${'x'.repeat(explicit)}$$ end\n`))).toBe(true);
  });

  it('renders a formula that comes ahead of a lot of prices, and only that one', async () => {
    const prices = Array.from({ length: 300 }, (_, i) => `price $${i} usd`).join(' ');
    const html = await render(`Energy $E = mc^2$ is famous. ${prices}\n`);
    expect(html.match(/<math/g)).toHaveLength(1);
    expect(html).toContain('price $299 usd');
  });

  it('leaves the existing reading of "$5 … $x^2$" alone', async () => {
    // Ambiguous prose: the first dollar opens a formula that the later one
    // closes. That has always been so, and the limit must not change it.
    const html = await render('cost $5 and $x^2$ end\n');
    expect(html).toContain('katex-error');
  });
});

describe('the cost of dollars in prose', () => {
  const prices = (n: number) => Array.from({ length: n }, (_, i) => `price $${i} usd`).join(' ') + '\n';

  // Every stray dollar used to scan to the end of the paragraph looking for a
  // partner, and every call to find the next opener rescanned it too: n
  // dollars cost n². 4000 of them took 1.2 s on every render. What is checked
  // is the *growth*, which does not depend on how fast the machine is: doubling
  // the text four times over costs about four times, not sixteen.
  it('grows in step with the number of dollars, not with its square', () => {
    const small = bestOf(5, () => lexMarkdown(prices(1000)));
    const large = bestOf(5, () => lexMarkdown(prices(4000)));
    expect(large / small).toBeLessThan(8); // linear ≈ 4, quadratic ≈ 16
  });

  // Longer still, where the other cost that scaled with the paragraph shows: the
  // colour-swatch extension re-scanning the rest of the text for a `#` at every
  // piece the lexer cut.
  it('stays close to linear in a very long paragraph too', () => {
    const medium = bestOf(3, () => lexMarkdown(prices(4000)));
    const huge = bestOf(3, () => lexMarkdown(prices(16000)));
    expect(huge / medium).toBeLessThan(8.5); // linear ≈ 4–5, quadratic ≈ 12–16
  });

  it('lexes a paragraph of thousands of prices without a visible stall', () => {
    expect(bestOf(3, () => lexMarkdown(prices(4000)))).toBeLessThan(400); // was ≈ 1250 ms
  });

  it('is just as cheap for shell variables as for prices', () => {
    const shell = Array.from({ length: 4000 }, (_, i) => `run $HOME/dir${i}`).join(' ') + '\n';
    expect(bestOf(3, () => lexMarkdown(shell))).toBeLessThan(400);
  });
});

// The colour-swatch extension is asked where its next colour starts at every
// piece of text the lexer cuts, so it shares the paragraph-length cost that
// dollars have. It was rewritten from a lookbehind regex to a search for `#`;
// these show the two agree, and that the new one is cheap.
describe('findHexColorStart', () => {
  /** The pattern it replaced, kept here as the reference. */
  const reference = (src: string) => /(?<![\w])#[\da-f]{3}(?:[\da-f]{3})?(?![\w])/i.exec(src)?.index;

  it.each([
    ['color #fff here', 6],
    ['#abc', 0],
    ['x #AABBCC y', 2],
    ['#abcd', undefined], // four digits is neither #rgb nor #rrggbb
    ['issue#123', undefined], // continues a word
    ['a #12 b', undefined], // too short
    ['no hash at all', undefined],
    ['', undefined],
    ['#zzz #abc', 5],
    ['_#abc', undefined],
  ])('%j → %s', (src, expected) => {
    expect(findHexColorStart(src)).toBe(expected);
  });

  it('agrees with the pattern it replaced on a large number of strings', () => {
    const alphabet = ['#', 'a', 'f', 'F', 'g', '0', '9', '_', ' ', '-', 'x', '\n', 'é'];
    let seed = 7;
    const random = (n: number) => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed % n;
    };
    for (let i = 0; i < 20000; i++) {
      const src = Array.from({ length: random(14) }, () => alphabet[random(alphabet.length)]).join('');
      expect(findHexColorStart(src), JSON.stringify(src)).toBe(reference(src));
    }
  });

  it('is cheap on a long text with no colour in it', () => {
    const src = 'plain words and prices $5 '.repeat(20000);
    expect(bestOf(5, () => { for (let i = 0; i < 20; i++) findHexColorStart(src); })).toBeLessThan(100);
  });
});
