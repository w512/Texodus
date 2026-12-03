import type { Token, Tokens } from 'marked';

export interface MarkdownTaskCheckbox {
  /** Offset of the `[ ]` / `[x]` marker in the source text. */
  markerStart: number;
  checked: boolean;
}

/**
 * Source locations of the task-list checkboxes the preview actually renders.
 *
 * The result is aligned 1:1, in document order, with the `<input data-task>`
 * elements `marked` emits — the preview maps a clicked checkbox back to its
 * source marker purely by index, so *which* items count is decided by the
 * lexer's own `checkbox` tokens rather than by a look-alike pattern over the
 * source. A line scan cannot know that `    - [ ] x` is indented code, that
 * the same text inside an HTML block or a `$…$` math block is not a list, or
 * that `- [ ] ` with nothing after it is not a task — all of which used to
 * shift every later checkbox's index and toggle the wrong line.
 *
 * Positions come from line numbers: block containers (lists, blockquotes)
 * strip a per-line prefix from their content but never merge or drop lines,
 * so a token's source line is its parent's start line plus the newlines in the
 * `raw` of everything before it — the same accounting the preview uses for its
 * `data-source-line` anchors. Inside that line the marker is found by scanning
 * the chain of `>` and list bullets that leads to it.
 *
 * `source` must be exactly the text `tokens` were lexed from (LF-normalised).
 * An entry is `null` when its marker cannot be located or disagrees with the
 * token's checked state; the slot is kept so indices stay aligned, and a
 * caller must treat it as "do nothing" rather than guess.
 */
export function collectMarkdownTaskCheckboxes(
  source: string,
  tokens: Token[],
): (MarkdownTaskCheckbox | null)[] {
  const found: { line: number; checked: boolean }[] = [];
  walk(tokens, 0, found);
  if (found.length === 0) return [];

  const lineStarts = [0];
  for (let i = source.indexOf('\n'); i !== -1; i = source.indexOf('\n', i + 1)) {
    lineStarts.push(i + 1);
  }

  return found.map(({ line, checked }) => {
    const lineStart = lineStarts[line];
    if (lineStart === undefined) return null;
    const lineEnd = line + 1 < lineStarts.length ? lineStarts[line + 1] - 1 : source.length;
    const offset = taskMarkerOffset(source.slice(lineStart, lineEnd));
    if (offset === null) return null;

    const markerStart = lineStart + offset;
    if ((source[markerStart + 1] !== ' ') !== checked) return null;
    return { markerStart, checked };
  });
}

function countNewlines(text: string): number {
  let count = 0;
  for (let i = text.indexOf('\n'); i !== -1; i = text.indexOf('\n', i + 1)) count++;
  return count;
}

/** Records every `checkbox` token under `tokens` with the source line it sits
 *  on. `startLine` is the line `tokens[0]` starts on. Only list and blockquote
 *  tokens can hold task items; code, HTML and math blocks have no children and
 *  are skipped by construction. */
function walk(tokens: Token[], startLine: number, out: { line: number; checked: boolean }[]): void {
  let line = startLine;
  for (const token of tokens) {
    switch (token.type) {
      case 'checkbox':
        // Tight list item: the checkbox is a block-level sibling of its text.
        out.push({ line, checked: (token as Tokens.Checkbox).checked });
        break;
      case 'paragraph':
      case 'text': {
        // Loose list item: the checkbox leads the paragraph's inline tokens.
        const first = (token as Tokens.Paragraph).tokens?.[0];
        if (first?.type === 'checkbox') out.push({ line, checked: (first as Tokens.Checkbox).checked });
        break;
      }
      case 'blockquote':
        walk((token as Tokens.Blockquote).tokens, line, out);
        break;
      case 'list': {
        let itemLine = line;
        for (const item of (token as Tokens.List).items) {
          walk(item.tokens, itemLine, out);
          itemLine += countNewlines(item.raw);
        }
        break;
      }
    }
    line += countNewlines(token.raw);
  }
}

const BULLET = /(?:[-*+]|\d{1,9}[.)])[ \t]+/y;
// Marked's own task test (`listIsTask`): a marker, then spaces, then text.
const MARKER = /\[[ xX]\](?= +\S)/y;

/** Offset of the task marker at the end of the chain of `>` and list bullets
 *  that opens `line`, or null. A line holds at most one task — Marked strips
 *  the marker only after lexing, so `- [ ] - [x] y` is a single checkbox — and
 *  a marker only counts directly after a bullet, where Marked looks for it. */
function taskMarkerOffset(line: string): number | null {
  let pos = 0;
  for (;;) {
    while (pos < line.length && (line[pos] === ' ' || line[pos] === '\t' || line[pos] === '>')) pos++;
    BULLET.lastIndex = pos;
    if (!BULLET.test(line)) return null;
    pos = BULLET.lastIndex;
    MARKER.lastIndex = pos;
    if (MARKER.test(line)) return pos;
  }
}
