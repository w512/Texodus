/** The horizontal extent of one tab on screen. */
export interface TabSpan {
  left: number;
  right: number;
}

/**
 * Where a tab dragged to horizontal position `x` would land: the index, among
 * the tabs as they are now, of the tab it would be inserted *before* —
 * `spans.length` meaning after the last one. `null` when releasing there would
 * leave the tab where it already is, so there is nothing to show or to do.
 *
 * The side is decided by the middle of the tab under the pointer: in its left
 * half the dragged tab goes before it, in its right half after it. That is
 * what lets a tab move one place to the right (pointer into the right half of
 * its neighbour), and what keeps a tab put when it is merely pressed and wiggled
 * a little: every position from the middle of the tab before it to the middle
 * of the tab after it resolves to "no change".
 *
 * `draggedIndex` is the dragged tab's current index; with no such tab (it was
 * closed mid-drag) there is nowhere to put it.
 */
export function tabDropIndex(
  spans: readonly TabSpan[],
  draggedIndex: number,
  x: number,
): number | null {
  if (draggedIndex < 0 || draggedIndex >= spans.length) return null;

  let index = spans.length;
  for (let i = 0; i < spans.length; i++) {
    if (x < (spans[i].left + spans[i].right) / 2) {
      index = i;
      break;
    }
  }
  // Before itself or before the tab after it: the same place.
  return index === draggedIndex || index === draggedIndex + 1 ? null : index;
}
