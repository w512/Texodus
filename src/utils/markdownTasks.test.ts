import { describe, expect, it } from 'vitest';
import { lexMarkdown, parseMarkdownTokens } from '../services/markdownSanitizer';
import { collectMarkdownTaskCheckboxes } from './markdownTasks';

const collect = (markdown: string) => collectMarkdownTaskCheckboxes(markdown, lexMarkdown(markdown));

/** The `checked` state of every `<input data-task>` the preview would render,
 *  in DOM order — what a click's index is resolved against. */
function renderedTaskStates(markdown: string): boolean[] {
  const html = parseMarkdownTokens(lexMarkdown(markdown));
  return [...html.matchAll(/<input [^>]*data-task[^>]*>/g)].map((m) => m[0].includes('checked=""'));
}

/** What clicking the `index`-th rendered checkbox does to the source. */
function toggle(markdown: string, index: number): string {
  const checkbox = collect(markdown)[index];
  if (!checkbox) return markdown;
  return markdown.slice(0, checkbox.markerStart)
    + (checkbox.checked ? '[ ]' : '[x]')
    + markdown.slice(checkbox.markerStart + 3);
}

describe('collectMarkdownTaskCheckboxes', () => {
  it('finds task checkboxes and checked state', () => {
    const out = collect('- [ ] one\n1. [x] two\n> - [X] three');
    expect(out.map((c) => c?.checked)).toEqual([false, true, true]);
  });

  it('ignores checkbox-looking text inside backtick and tilde fences', () => {
    const markdown = [
      '- [ ] real',
      '```',
      '- [ ] ignored',
      '```',
      '~~~',
      '- [x] ignored too',
      '~~~',
      '- [x] real too',
    ].join('\n');

    expect(collect(markdown).map((c) => c?.checked)).toEqual([false, true]);
  });

  it('returns source offsets for the checkbox marker', () => {
    const markdown = 'intro\n> - [ ] quoted';
    const [checkbox] = collect(markdown);
    expect(markdown.slice(checkbox!.markerStart, checkbox!.markerStart + 3)).toBe('[ ]');
  });

  it('ignores a marker with no space after `]` (Marked renders it as plain text)', () => {
    // `- [ ]nospace` is NOT a task in GFM/Marked — only the second item is a
    // real checkbox, so it must be the only one collected (otherwise DOM and
    // source indices drift and clicks toggle the wrong line).
    expect(collect('- [ ]nospace\n- [x] ok').map((c) => c?.checked)).toEqual([true]);
  });

  it('points the offset at the right marker when an earlier line is not a task', () => {
    const markdown = '- [ ]nospace\n- [x] ok';
    const [checkbox] = collect(markdown);
    expect(markdown.slice(checkbox!.markerStart, checkbox!.markerStart + 3)).toBe('[x]');
  });

  it('counts a task only when text follows the bracket (Marked: `[ ] +\\S`)', () => {
    expect(collect('- [ ]')).toHaveLength(0);
    expect(collect('- [ ] ')).toHaveLength(0);
    expect(collect('- [ ] a')).toHaveLength(1);
  });

  it('returns nothing for a document without tasks', () => {
    expect(collect('# Title\n\njust text\n')).toEqual([]);
    expect(collect('')).toEqual([]);
  });

  // B20: these look like tasks to a line scan but Marked renders no checkbox,
  // so counting them shifted the index of every later (real) checkbox.
  describe('text that only looks like a task', () => {
    const real = '- [ ] real one\n';

    it.each([
      ['indented code', 'Intro paragraph.\n\n    - [ ] inside indented code\n\n'],
      ['an HTML block', '<div>\n- [ ] inside html block\n</div>\n\n'],
      ['a $ math block', '$\n- [ ] inside math\n$\n\n'],
      ['a \\[ \\] math block', '\\[\n- [ ] inside math\n\\]\n\n'],
      ['a LaTeX environment', '\\begin{align}\n- [ ] inside math\n\\end{align}\n\n'],
      ['a paragraph continuation', 'text line\n    - [ ] lazy continuation\n\n'],
    ])('does not count a task inside %s', (_name, prefix) => {
      const markdown = prefix + real;
      expect(collect(markdown)).toHaveLength(1);
      // Clicking the one rendered checkbox must change the real line only.
      expect(toggle(markdown, 0)).toBe(prefix + '- [x] real one\n');
    });

    it('does not count indented code inside a list item', () => {
      const markdown = '- item\n\n      - [ ] code in item\n\n- [ ] real\n';
      expect(collect(markdown)).toHaveLength(1);
      expect(toggle(markdown, 0)).toBe('- item\n\n      - [ ] code in item\n\n- [x] real\n');
    });

    it('does not count a task inside an HTML block inside a blockquote', () => {
      const markdown = '> <div>\n> - [ ] in html\n> </div>\n\n- [ ] real\n';
      expect(collect(markdown)).toHaveLength(1);
      expect(toggle(markdown, 0)).toBe('> <div>\n> - [ ] in html\n> </div>\n\n- [x] real\n');
    });
  });

  describe('nesting', () => {
    it('locates tasks in nested lists, quotes and loose lists', () => {
      const markdown = [
        '- [ ] a',
        '  - [x] b',
        '    - [ ] c',
        '- [ ] d',
        '',
        '> quote',
        '> - [x] e',
        '>   - [ ] f',
        '',
        '1. [ ] g',
        '',
        '2. [x] h',
        '',
        '- plain',
        '  > - [ ] i',
      ].join('\n');

      const out = collect(markdown);
      expect(out.map((c) => c?.checked)).toEqual([false, true, false, false, true, false, false, true, false]);
      const lines = out.map((c) => markdown.slice(markdown.lastIndexOf('\n', c!.markerStart) + 1).split('\n')[0]);
      expect(lines.map((l) => l.trim())).toEqual([
        '- [ ] a', '- [x] b', '- [ ] c', '- [ ] d', '> - [x] e', '>   - [ ] f', '1. [ ] g', '2. [x] h', '> - [ ] i',
      ]);
    });

    it('keeps line accounting across multi-line items and blank lines', () => {
      const markdown = [
        '- [ ] first',
        '  continued line',
        '',
        '  another paragraph',
        '',
        '  ```',
        '  - [ ] fenced',
        '  ```',
        '',
        '- [x] second',
      ].join('\n');
      expect(collect(markdown).map((c) => c?.checked)).toEqual([false, true]);
      expect(toggle(markdown, 1)).toBe(markdown.replace('- [x] second', '- [ ] second'));
    });

    it('treats a second marker on the same line as text, like Marked does', () => {
      // Marked strips the marker only after lexing, so the rest of the line is
      // never re-parsed as a nested task: one checkbox, at the first marker.
      const markdown = '- [ ] - [x] both';
      expect(collect(markdown)).toEqual([{ markerStart: 2, checked: false }]);
      expect(renderedTaskStates(markdown)).toEqual([false]);
      expect(toggle(markdown, 0)).toBe('- [x] - [x] both');
    });

    it('finds a task behind several bullets and quote markers on one line', () => {
      const markdown = '> - > - [x] deep\n\n- - [ ] sibling bullets\n';
      expect(collect(markdown).map((c) => c?.checked)).toEqual(renderedTaskStates(markdown));
      expect(toggle(markdown, 1)).toBe('> - > - [x] deep\n\n- - [x] sibling bullets\n');
    });
  });

  // The invariant the preview depends on: the n-th collected entry is the
  // n-th `<input data-task>` in the rendered HTML, and points at its marker.
  describe('alignment with the rendered checkboxes', () => {
    const documents: Record<string, string> = {
      plain: '- [ ] a\n- [x] b\n- c\n',
      'tasks after non-tasks': '- [ ]nospace\n- [ ] \n- [x] ok\n',
      'indented code first': 'Intro.\n\n    - [ ] code\n\n- [ ] real\n- [x] real 2\n',
      'html block first': '<div>\n- [ ] html\n</div>\n\n- [ ] real\n',
      'math first': '$\n- [ ] math\n$\n\n- [ ] real\n',
      'mixed containers': '> - [x] q\n\n```\n- [ ] fenced\n```\n\n    - [ ] code\n\n1. [ ] n\n   - [x] nested\n',
      loose: '- [ ] a\n\n- [x] b\n\n  more\n\n- [ ] c\n',
      'blockquote in list': '- [ ] a\n  > - [x] quoted\n- [ ] b\n',
      frontmatterFreeHeadings: '# Title\n\n## Tasks\n\n- [ ] one\n- [x] two\n\n---\n\n- [ ] three\n',
      table: '| a | b |\n|---|---|\n| - [ ] x | y |\n\n- [ ] real\n',
    };

    for (const [name, markdown] of Object.entries(documents)) {
      it(name, () => {
        const rendered = renderedTaskStates(markdown);
        const collected = collect(markdown);
        expect(collected.map((c) => c?.checked)).toEqual(rendered);
        for (const checkbox of collected) {
          expect(checkbox).not.toBeNull();
          expect(markdown.slice(checkbox!.markerStart, checkbox!.markerStart + 3))
            .toBe(checkbox!.checked ? '[x]' : '[ ]');
        }
      });
    }
  });

  it('keeps indices aligned and refuses to guess when a marker cannot be located', () => {
    const markdown = '- [ ] a\n- [ ] b\n';
    const tokens = lexMarkdown(markdown);
    // A source that no longer matches the tokens must not yield a wrong offset.
    const out = collectMarkdownTaskCheckboxes('- [x] a\n- [ ] b\n', tokens);
    expect(out).toHaveLength(2);
    expect(out[0]).toBeNull();
    expect(out[1]).toEqual({ markerStart: 10, checked: false });
  });
});
