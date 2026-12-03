import { describe, expect, it } from 'vitest';
import { tabDropIndex, type TabSpan } from './tabDrop';

// Four tabs of different widths: a [0–100], b [100–160], c [160–300], d [300–340].
// Their middles are 50, 130, 230 and 320.
const spans: TabSpan[] = [
  { left: 0, right: 100 },
  { left: 100, right: 160 },
  { left: 160, right: 300 },
  { left: 300, right: 340 },
];

describe('tabDropIndex', () => {
  describe('dragging the second tab (b)', () => {
    it.each([
      [10, 0],     // left half of a: before a
      [49, 0],
      [51, null],  // right half of a: right where b already is
      [129, null], // left half of b itself
      [131, null], // right half of b itself: before c is still b's slot
      [229, null], // left half of c: before c
      [231, 3],    // right half of c: after c, before d
      [319, 3],    // left half of d
      [321, 4],    // right half of d: the end
      [800, 4],    // far past the last tab
      [-50, 0],    // left of everything
    ])('x=%i → %s', (x, expected) => {
      expect(tabDropIndex(spans, 1, x)).toBe(expected);
    });
  });

  describe('the first tab (a)', () => {
    it('stays put anywhere before the middle of the tab after it', () => {
      expect(tabDropIndex(spans, 0, -20)).toBeNull();
      expect(tabDropIndex(spans, 0, 75)).toBeNull();
      expect(tabDropIndex(spans, 0, 129)).toBeNull();
    });

    it('moves right once the pointer passes the middle of the next tab', () => {
      expect(tabDropIndex(spans, 0, 131)).toBe(2);
    });
  });

  describe('the last tab (d)', () => {
    it('stays put in its own half of the strip, including past the end', () => {
      expect(tabDropIndex(spans, 3, 231)).toBeNull();
      expect(tabDropIndex(spans, 3, 330)).toBeNull();
      expect(tabDropIndex(spans, 3, 900)).toBeNull();
    });

    it('moves left from the left half of the tab before it', () => {
      expect(tabDropIndex(spans, 3, 229)).toBe(2);
      expect(tabDropIndex(spans, 3, 5)).toBe(0);
    });
  });

  it('puts a tab last when it is dragged past the end from earlier in the strip', () => {
    expect(tabDropIndex(spans, 0, 700)).toBe(4);
  });

  it('has nowhere to put a tab that is no longer there', () => {
    expect(tabDropIndex(spans, -1, 100)).toBeNull();
    expect(tabDropIndex(spans, 4, 100)).toBeNull();
    expect(tabDropIndex([], 0, 100)).toBeNull();
  });

  it('keeps the only tab where it is', () => {
    expect(tabDropIndex([{ left: 0, right: 100 }], 0, 10)).toBeNull();
    expect(tabDropIndex([{ left: 0, right: 100 }], 0, 90)).toBeNull();
    expect(tabDropIndex([{ left: 0, right: 100 }], 0, 400)).toBeNull();
  });

  it('never proposes the slot it already occupies', () => {
    for (let dragged = 0; dragged < spans.length; dragged++) {
      for (let x = -20; x <= 400; x += 7) {
        const index = tabDropIndex(spans, dragged, x);
        expect(index === dragged || index === dragged + 1).toBe(false);
      }
    }
  });
});
