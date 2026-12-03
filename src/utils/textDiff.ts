/** One replacement over a document: `[from, to)` is swapped for `insert`.
 *  Offsets are UTF-16 code units, the unit CodeMirror positions use. */
export interface TextChange {
  from: number;
  to: number;
  insert: string;
}

const isHighSurrogate = (code: number): boolean => code >= 0xd800 && code <= 0xdbff;
const isLowSurrogate = (code: number): boolean => code >= 0xdc00 && code <= 0xdfff;

/**
 * The smallest single replacement that turns `before` into `after`: what is
 * left once the common prefix and the common suffix are trimmed away. `null`
 * when the texts are equal.
 *
 * It exists for edits that arrive from outside the editor (a checkbox ticked
 * in the preview, a file reloaded after it changed on disk). Applied as a
 * replacement of the whole document, CodeMirror has no way to tell which text
 * survived, so the caret, the selection and every decoration are thrown away;
 * applied as the changed span only, they all map through it and stay put.
 *
 * The span is never cut inside a surrogate pair, so the replacement does not
 * leave half an emoji on either side.
 */
export function minimalChange(before: string, after: string): TextChange | null {
  if (before === after) return null;

  const shortest = Math.min(before.length, after.length);
  let start = 0;
  while (start < shortest && before.charCodeAt(start) === after.charCodeAt(start)) start++;

  // `> start` keeps the suffix from running back into the prefix, so
  // 'aa' -> 'aaa' is one inserted character rather than two overlapping scans.
  let endBefore = before.length;
  let endAfter = after.length;
  while (
    endBefore > start && endAfter > start
    && before.charCodeAt(endBefore - 1) === after.charCodeAt(endAfter - 1)
  ) {
    endBefore--;
    endAfter--;
  }

  // The prefix may stop after the first half of a pair whose second halves
  // differ ('😀' -> '😁'), and the suffix may start on a second half.
  if (start > 0 && isHighSurrogate(before.charCodeAt(start - 1))) start--;
  if (endBefore < before.length && isLowSurrogate(before.charCodeAt(endBefore))) {
    endBefore++;
    endAfter++;
  }

  return { from: start, to: endBefore, insert: after.slice(start, endAfter) };
}
