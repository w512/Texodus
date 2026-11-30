import { expect, it } from 'vitest';
import { formattingShortcuts, shortcutLabel } from './keyboardShortcuts';

it.each([
  ['bold', '⌘B', 'Ctrl+B'],
  ['link', '⌃⇧L', 'Ctrl+Shift+L'],
  ['list', '⌃U', 'Ctrl+Alt+U'],
  ['heading1', '⌘1', 'Ctrl+1'],
])('labels the actual macOS and Windows/Linux bindings for %s', (format, mac, win) => {
  const binding = formattingShortcuts.find((shortcut) => shortcut.format === format)!;
  expect(shortcutLabel(binding.mac, true)).toBe(mac);
  expect(shortcutLabel(binding.win, false)).toBe(win);
});
