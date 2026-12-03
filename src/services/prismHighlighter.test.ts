import { describe, expect, it, vi } from 'vitest';
import Prism from 'prismjs';
import { ensurePrismLanguages, hasPendingHighlights, highlightUnder } from './prismHighlighter';

function makeContainer(html: string): HTMLElement {
  const container = document.createElement('div');
  container.innerHTML = html;
  return container;
}

describe('prismHighlighter', () => {
  it('loads a non-core language component on demand and highlights', async () => {
    const container = makeContainer(
      '<pre><code class="language-python">def foo():\n    return 1</code></pre>',
    );
    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(container.querySelector('.token.keyword')?.textContent).toBe('def');
  });

  it('resolves fence aliases the component does not register itself', async () => {
    const container = makeContainer(
      '<pre><code class="language-zsh">echo "hi"</code></pre>',
    );
    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(container.querySelector('.token.string')).not.toBeNull();
  });

  it('loads dependency chains (tsx → jsx + typescript)', async () => {
    const container = makeContainer(
      '<pre><code class="language-tsx">const x: number = 1;</code></pre>',
    );
    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(container.querySelector('.token.keyword')).not.toBeNull();
  });

  it('leaves unknown languages unhighlighted without throwing', async () => {
    const container = makeContainer(
      '<pre><code class="language-nosuchlang">plain text</code></pre>',
    );
    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(container.querySelector('.token')).toBeNull();
    expect(container.textContent).toContain('plain text');
  });

  it('still highlights core languages without extra components', async () => {
    const container = makeContainer(
      '<pre><code class="language-javascript">const x = 1;</code></pre>',
    );
    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(container.querySelector('.token.keyword')?.textContent).toBe('const');
  });
});

// The preview keeps unchanged blocks across renders and calls these on every
// one: a block must be highlighted once, however many passes follow.
describe('highlighting blocks only once', () => {
  const block = (language: string, code: string) =>
    `<pre><code class="language-${language}">${code}</code></pre>`;

  async function highlighted(html: string): Promise<HTMLElement> {
    const container = makeContainer(html);
    await ensurePrismLanguages(container);
    highlightUnder(container);
    return container;
  }

  it('does not rewrite a block it has already highlighted', async () => {
    const container = await highlighted(block('javascript', 'const x = 1;'));
    const token = container.querySelector('.token')!;
    const spy = vi.spyOn(Prism, 'highlightElement');

    await ensurePrismLanguages(container);
    highlightUnder(container);

    expect(spy).not.toHaveBeenCalled();
    expect(container.querySelector('.token')).toBe(token);
    spy.mockRestore();
  });

  it('highlights a block added later and leaves the earlier ones alone', async () => {
    const container = await highlighted(block('javascript', 'const x = 1;'));
    const first = container.querySelector('code')!;
    const token = first.querySelector('.token')!;

    container.insertAdjacentHTML('beforeend', block('python', 'def f(): pass'));
    const spy = vi.spyOn(Prism, 'highlightElement');
    await ensurePrismLanguages(container);
    highlightUnder(container);

    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0][0]).toBe(container.querySelector('code.language-python'));
    expect(first.querySelector('.token')).toBe(token);
    expect(container.querySelector('code.language-python .token.keyword')?.textContent).toBe('def');
    spy.mockRestore();
  });

  // A render superseded right after it wrote the DOM never gets to highlight,
  // and its successor, seeing identical HTML, inserts nothing: the blocks it
  // finds are in the DOM but unmarked, and it must still do the work.
  it('picks up blocks that reached the DOM but were never highlighted', async () => {
    const container = makeContainer(block('javascript', 'let a = 1;') + block('javascript', 'let b = 2;'));

    await ensurePrismLanguages(container);
    highlightUnder(container);

    expect(container.querySelectorAll('.token.keyword')).toHaveLength(2);
  });

  it('highlights a block that is replaced by one with new text', async () => {
    const container = await highlighted(block('javascript', 'const x = 1;'));
    container.querySelector('pre')!.replaceWith(
      makeContainer(block('javascript', 'const y = 2;')).firstElementChild!,
    );

    await ensurePrismLanguages(container);
    highlightUnder(container);

    expect(container.querySelector('.token.number')?.textContent).toBe('2');
  });

  it('does not rewrite a block with no grammar on every pass', async () => {
    const container = await highlighted(block('nosuchlang', 'plain text'));
    const spy = vi.spyOn(Prism, 'highlightElement');

    highlightUnder(container);
    highlightUnder(container);

    expect(spy).not.toHaveBeenCalled();
    expect(container.textContent).toContain('plain text');
    spy.mockRestore();
  });

  it('does not load languages for blocks that are already highlighted', async () => {
    // A rare language, so nothing earlier in this file has loaded it.
    expect(Prism.languages.nginx).toBeUndefined();
    const container = makeContainer(block('nginx', 'worker_processes 1;'));
    container.querySelector('code')!.setAttribute('data-highlighted', '');

    await ensurePrismLanguages(container);

    expect(Prism.languages.nginx).toBeUndefined();
  });

  it('reports whether anything is left to highlight', async () => {
    const container = makeContainer(block('javascript', 'const x = 1;') + '<pre><code>no language</code></pre>');
    expect(hasPendingHighlights(container)).toBe(true);

    await ensurePrismLanguages(container);
    highlightUnder(container);
    expect(hasPendingHighlights(container)).toBe(false); // the block with no language never counts

    container.insertAdjacentHTML('beforeend', block('javascript', 'let y;'));
    expect(hasPendingHighlights(container)).toBe(true);
  });
});
