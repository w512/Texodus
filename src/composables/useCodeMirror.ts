/**
 * CodeMirror 6 setup for the markdown editor. Owns:
 *   - Markdown syntax highlighting (via lang-markdown + lezer-markdown)
 *   - Lazy-loaded language support for fenced code blocks (language-data)
 *   - Bracket pair auto-close + matching
 *   - Smart list continuation on Enter (custom keymap, see continueList)
 *   - Reactive theme/font via Compartments so the editor reconfigures in
 *     place when settings change (no rebuild required).
 *
 * The view's lifecycle is managed by TextEditor.vue; this module exposes
 * pure factory + theme functions.
 */
import { EditorState, Compartment, EditorSelection, StateField, StateEffect, RangeSetBuilder } from '@codemirror/state';
import {
  EditorView,
  keymap,
  highlightActiveLine,
  lineNumbers,
  highlightActiveLineGutter,
  drawSelection,
  dropCursor,
  Decoration,
} from '@codemirror/view';
import type { KeyBinding, DecorationSet } from '@codemirror/view';
import {
  history,
  defaultKeymap,
  historyKeymap,
  indentWithTab,
} from '@codemirror/commands';
import {
  syntaxHighlighting,
  defaultHighlightStyle,
  bracketMatching,
  indentUnit,
} from '@codemirror/language';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
import { languages } from '@codemirror/language-data';
import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete';

// ── Search match highlighting ──────────────────────────────────────────────
// The app-level SearchBar pushes match ranges in via this effect; we render
// them with the .cm-searchMatch / .cm-searchMatch-selected classes the theme
// styles. We can't reuse @codemirror/search's own highlighter — it only paints
// while its search panel is open, which this app never uses.
export const setSearchHighlights = StateEffect.define<{
  matches: { from: number; to: number }[];
  current: number;
}>();

const searchMatchMark = Decoration.mark({ class: 'cm-searchMatch' });
const searchCurrentMark = Decoration.mark({ class: 'cm-searchMatch cm-searchMatch-selected' });

export const searchHighlightField = StateField.define<DecorationSet>({
  create() { return Decoration.none; },
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const effect of tr.effects) {
      if (effect.is(setSearchHighlights)) {
        const builder = new RangeSetBuilder<Decoration>();
        const { matches, current } = effect.value;
        for (let i = 0; i < matches.length; i++) {
          const m = matches[i];
          if (m.from < m.to) builder.add(m.from, m.to, i === current ? searchCurrentMark : searchMatchMark);
        }
        deco = builder.finish();
      }
    }
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// ── Smart list continuation ───────────────────────────────────────────────
// Matches a list line: indent + optional blockquote prefix(es) + bullet
// (- * + or N. N)) + optional task checkbox. Group capture is used in
// continueList() to reconstruct the next line's marker.
const LIST_MARKER = /^(\s*(?:>\s*)*)([-*+]\s|\d+[.)]\s)(\[[ xX]\]\s)?/;

function continueList(view: EditorView): boolean {
  const { state } = view;
  const sel = state.selection.main;
  if (!sel.empty) return false;

  const line = state.doc.lineAt(sel.head);
  const m = LIST_MARKER.exec(line.text);
  if (!m) return false;

  const [whole, indent, bullet, task = ''] = m;
  const cursorCol = sel.head - line.from;

  // Marker but no content + cursor at end → user wants out of the list.
  if (line.text === whole && cursorCol === whole.length) {
    view.dispatch({
      changes: { from: line.from, to: line.to, insert: '' },
      selection: EditorSelection.cursor(line.from),
    });
    return true;
  }

  // Increment ordered list number; reset task checkbox to unchecked.
  const ordered = /^(\d+)([.)])(\s)$/.exec(bullet);
  const nextBullet = ordered
    ? `${parseInt(ordered[1], 10) + 1}${ordered[2]}${ordered[3]}`
    : bullet;
  const nextTask = task ? '[ ] ' : '';

  const insert = `\n${indent}${nextBullet}${nextTask}`;
  view.dispatch({
    changes: { from: sel.head, to: sel.head, insert },
    selection: EditorSelection.cursor(sel.head + insert.length),
  });
  return true;
}

const continueListKeymap: KeyBinding[] = [
  { key: 'Enter', run: continueList },
];

// ── Theme / font compartments ─────────────────────────────────────────────
// Compartments let us live-reconfigure single extensions without rebuilding
// the entire EditorState — see https://codemirror.net/docs/ref/#state.Compartment

const themeCompartment = new Compartment();

export interface ThemeOpts {
  dark: boolean;
  font: string;
  fontSize: number;
  lineHeight: number;
}

function buildTheme(opts: ThemeOpts) {
  return EditorView.theme(
    {
      '&': {
        height: '100%',
        background: 'transparent',
        color: 'var(--text-color)',
      },
      '.cm-scroller': {
        fontFamily: opts.font,
        fontSize: opts.fontSize + 'pt',
        lineHeight: String(opts.lineHeight),
        padding: '2rem 2.5rem',
        overflowY: 'auto',
      },
      '.cm-content': {
        position: 'relative',
        padding: '0 0.75rem',
        caretColor: 'var(--accent-color)',
      },
      // Paint below CodeMirror's selection layer so selected text stays visible.
      '.cm-content::before': {
        content: '""',
        position: 'absolute',
        inset: '-0.75rem 0',
        zIndex: '-3',
        backgroundColor: 'var(--editor-bg)',
        borderRadius: '6px',
        pointerEvents: 'none',
      },
      '&.cm-focused': {
        outline: 'none',
      },
      '.cm-line': {
        padding: '0',
      },
      '.cm-cursor, .cm-dropCursor': {
        borderLeftColor: 'var(--accent-color)',
      },
      '&.cm-focused .cm-selectionBackground, ::selection': {
        background: 'var(--selection-bg, rgba(37, 99, 235, 0.22))',
      },
      '.cm-activeLine': {
        background: 'var(--active-line-bg, transparent)',
      },
      // Search match highlight. Defined in the (regular) theme so it overrides
      // @codemirror/search's base theme; colors come from the user-configurable
      // --search-highlight* vars (ThemeProvider), shared with the preview.
      '.cm-searchMatch': {
        backgroundColor: 'var(--search-highlight-soft)',
        borderRadius: '2px',
      },
      '.cm-searchMatch-selected': {
        backgroundColor: 'var(--search-highlight)',
        color: 'var(--search-highlight-fg)',
      },
      '.cm-gutters': {
        backgroundColor: 'var(--bg-color)',
        color: 'var(--text-muted)',
        border: 'none',
      },
      '.cm-lineNumbers .cm-gutterElement': {
        padding: '0 0.75rem 0 0',
        minWidth: '2.5ch',
      },
      '.cm-activeLineGutter': {
        backgroundColor: 'transparent',
        color: 'var(--accent-color)',
      },
    },
    { dark: opts.dark },
  );
}

// ── Editor factory ────────────────────────────────────────────────────────

export interface CreateStateOpts {
  initialDoc: string;
  theme: ThemeOpts;
  onChange: (value: string) => void;
  onScroll: () => void;
}

export interface CreateEditorOpts extends CreateStateOpts {
  parent: HTMLElement;
}

/**
 * Builds a fresh EditorState carrying all the editor's extensions. Exposed
 * separately from createMarkdownEditor so callers can pre-build states for
 * inactive tabs and swap them into a single view via `view.setState(...)`.
 */
export function createMarkdownState(opts: CreateStateOpts): EditorState {
  return EditorState.create({
    doc: opts.initialDoc,
    extensions: [
      history(),
      drawSelection(),
      dropCursor(),
      highlightActiveLine(),
      lineNumbers(),
      highlightActiveLineGutter(),
      bracketMatching(),
      closeBrackets(),
      searchHighlightField,
      EditorState.allowMultipleSelections.of(true),
      EditorView.lineWrapping,
      indentUnit.of('  '),
      markdown({ base: markdownLanguage, codeLanguages: languages }),
      syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
      keymap.of([
        ...continueListKeymap,
        indentWithTab,
        ...closeBracketsKeymap,
        ...defaultKeymap,
        ...historyKeymap,
      ]),
      themeCompartment.of(buildTheme(opts.theme)),
      EditorView.updateListener.of((u) => {
        if (u.docChanged) opts.onChange(u.state.doc.toString());
      }),
      EditorView.domEventHandlers({
        scroll: () => {
          opts.onScroll();
          return false;
        },
      }),
    ],
  });
}

export function createMarkdownEditor(opts: CreateEditorOpts): EditorView {
  return new EditorView({ parent: opts.parent, state: createMarkdownState(opts) });
}

export function reconfigureTheme(view: EditorView, theme: ThemeOpts): void {
  view.dispatch({
    effects: themeCompartment.reconfigure(buildTheme(theme)),
  });
}

/**
 * Applies a theme reconfiguration to a detached state (e.g. one cached for an
 * inactive tab). Returns the new state — caller must re-store it.
 */
export function reconfigureThemeOnState(state: EditorState, theme: ThemeOpts): EditorState {
  return state.update({
    effects: themeCompartment.reconfigure(buildTheme(theme)),
  }).state;
}
