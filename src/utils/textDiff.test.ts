import { describe, expect, it } from 'vitest';
import { minimalChange, type TextChange } from './textDiff';

const apply = (before: string, { from, to, insert }: TextChange): string =>
  before.slice(0, from) + insert + before.slice(to);

describe('minimalChange', () => {
  it('is null for equal texts', () => {
    expect(minimalChange('', '')).toBeNull();
    expect(minimalChange('same text', 'same text')).toBeNull();
  });

  it('narrows a tick of a task checkbox to the one character that changed', () => {
    const before = 'intro\n- [ ] task\nlast line\n';
    const after = 'intro\n- [x] task\nlast line\n';
    expect(minimalChange(before, after)).toEqual({ from: 9, to: 10, insert: 'x' });
  });

  it.each([
    ['inserts at the start', 'world', 'hello world', { from: 0, to: 0, insert: 'hello ' }],
    ['inserts in the middle', 'ac', 'abc', { from: 1, to: 1, insert: 'b' }],
    ['appends at the end', 'abc', 'abcdef', { from: 3, to: 3, insert: 'def' }],
    ['deletes at the start', 'hello world', 'world', { from: 0, to: 6, insert: '' }],
    ['deletes in the middle', 'abc', 'ac', { from: 1, to: 2, insert: '' }],
    ['deletes at the end', 'abcdef', 'abc', { from: 3, to: 6, insert: '' }],
    ['replaces in the middle', 'one two three', 'one 2 three', { from: 4, to: 7, insert: '2' }],
    ['fills an empty text', '', 'new', { from: 0, to: 0, insert: 'new' }],
    ['empties a text', 'gone', '', { from: 0, to: 4, insert: '' }],
    ['replaces everything when nothing is shared', 'abc', 'xyz', { from: 0, to: 3, insert: 'xyz' }],
  ])('%s', (_name, before, after, expected) => {
    expect(minimalChange(before, after)).toEqual(expected);
  });

  it('does not count the same characters twice when prefix and suffix could overlap', () => {
    // 'aa' -> 'aaa' shares 2 characters as a prefix and 2 as a suffix, but
    // there are only 2 to share: one character was inserted, not two.
    expect(minimalChange('aa', 'aaa')).toEqual({ from: 2, to: 2, insert: 'a' });
    expect(minimalChange('aaa', 'aa')).toEqual({ from: 2, to: 3, insert: '' });
    expect(minimalChange('abab', 'ababab')).toEqual({ from: 4, to: 4, insert: 'ab' });
    expect(minimalChange('ababab', 'abab')).toEqual({ from: 4, to: 6, insert: '' });
  });

  describe('surrogate pairs', () => {
    it('replaces a whole emoji rather than half of it', () => {
      // 😀 is D83D DE00 and 😁 is D83D DE01: they share a first half.
      expect(minimalChange('a😀b', 'a😁b')).toEqual({ from: 1, to: 3, insert: '😁' });
    });

    it('does not start the suffix on the second half of a pair', () => {
      // Different first halves, identical second halves.
      expect(minimalChange('😀', '🨀')).toEqual({
        from: 0, to: 2, insert: '🨀',
      });
    });

    it('still narrows to the emoji when the text around it is shared', () => {
      expect(minimalChange('keep 😀 keep', 'keep keep')).toEqual({ from: 5, to: 8, insert: '' });
    });
  });

  // Randomised against a brute-force reference, over an alphabet that mixes
  // BMP letters with two emoji so pair boundaries get exercised.
  describe('properties', () => {
    const alphabet = ['a', 'b', 'c', '\n', '😀', '😁'];
    let seed = 20260703;
    const random = (n: number): number => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed % n;
    };
    const text = (maxLength: number): string =>
      Array.from({ length: random(maxLength + 1) }, () => alphabet[random(alphabet.length)]).join('');

    /** The longest total of shared prefix and suffix that do not overlap. */
    const bestShared = (before: string, after: string): number => {
      let best = 0;
      const limit = Math.min(before.length, after.length);
      for (let prefix = 0; prefix <= limit; prefix++) {
        if (before.slice(0, prefix) !== after.slice(0, prefix)) break;
        let suffix = 0;
        while (
          prefix + suffix < limit
          && before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
        ) suffix++;
        best = Math.max(best, prefix + suffix);
      }
      return best;
    };

    const insidePair = (value: string, index: number): boolean =>
      index > 0 && index < value.length
      && value.charCodeAt(index - 1) >= 0xd800 && value.charCodeAt(index - 1) <= 0xdbff
      && value.charCodeAt(index) >= 0xdc00 && value.charCodeAt(index) <= 0xdfff;

    it('turns `before` into `after`, never cuts a pair, and is minimal up to pair boundaries', () => {
      for (let i = 0; i < 4000; i++) {
        const before = text(10);
        // Half the time derive `after` from `before` so near-misses are common.
        const after = random(2) === 0 ? text(10) : (() => {
          const from = random(before.length + 1);
          const to = from + random(before.length - from + 1);
          return before.slice(0, from) + text(3) + before.slice(to);
        })();

        const change = minimalChange(before, after);
        if (before === after) {
          expect(change).toBeNull();
          continue;
        }
        expect(change).not.toBeNull();
        const { from, to, insert } = change!;
        expect(from).toBeGreaterThanOrEqual(0);
        expect(from).toBeLessThanOrEqual(to);
        expect(to).toBeLessThanOrEqual(before.length);
        expect(apply(before, change!), `${JSON.stringify(before)} -> ${JSON.stringify(after)}`).toBe(after);
        expect(insidePair(before, from)).toBe(false);
        expect(insidePair(before, to)).toBe(false);
        // Only an emoji boundary may make the span wider than the reference.
        const shared = before.length - (to - from);
        expect(shared).toBeLessThanOrEqual(bestShared(before, after));
        if (!/[\uD800-\uDFFF]/.test(before + after)) {
          expect(shared).toBe(bestShared(before, after));
          expect(insert.length).toBe(after.length - shared);
        }
      }
    });
  });
});
