/**
 * Lazy Prism singleton shared by the preview pane (§6.2) and exports.
 *
 * The `prismjs` core entry ships only markup/css/clike/javascript, while the
 * editor pane lazy-loads full language support via @codemirror/language-data.
 * To keep the panes consistent this module loads Prism language components on
 * demand, based on the `language-*` classes actually present in the rendered
 * DOM. Unknown languages simply stay unhighlighted.
 *
 * Split into two calls so MarkdownPreview's render pipeline can re-check its
 * generation guard between the (async) loading and the (sync) DOM mutation:
 *   await ensurePrismLanguages(container)  → loads core + css + components
 *   highlightUnder(container)              → applies the highlight
 */
import type Prism from 'prismjs';

type PrismInstance = typeof Prism;

let prism: PrismInstance | null = null;
let prismPromise: Promise<PrismInstance> | null = null;

function loadPrismCore(): Promise<PrismInstance> {
  if (!prismPromise) {
    prismPromise = import('prismjs').then((mod) => {
      prism = mod.default;
      return prism;
    });
  }
  return prismPromise;
}

// Maps common fence-info aliases to the Prism component that implements them.
// Most components register their own runtime aliases (py, ts, sh, yml, …);
// ensureLanguage additionally aliases the raw fence name after loading, so
// the ones they don't cover (zsh, c++, golang, …) still highlight.
const LANGUAGE_ALIASES: Record<string, string> = {
  'c++': 'cpp',
  'cs': 'csharp',
  'dockerfile': 'docker',
  'golang': 'go',
  'hs': 'haskell',
  'html': 'markup',
  'js': 'javascript',
  'kt': 'kotlin',
  'md': 'markdown',
  'pl': 'perl',
  'ps1': 'powershell',
  'py': 'python',
  'rb': 'ruby',
  'rs': 'rust',
  'sh': 'bash',
  'shell': 'bash',
  'svg': 'markup',
  'ts': 'typescript',
  'xml': 'markup',
  'yml': 'yaml',
  'zsh': 'bash',
};

interface ComponentDef {
  load: () => Promise<unknown>;
  /** Prism components that must be registered first. Core languages
   *  (markup/css/clike/javascript) ship in the main entry and never
   *  need to be listed. */
  deps?: string[];
}

const COMPONENTS: Record<string, ComponentDef> = {
  'bash':       { load: () => import('prismjs/components/prism-bash') },
  'c':          { load: () => import('prismjs/components/prism-c') },
  'cpp':        { load: () => import('prismjs/components/prism-cpp'), deps: ['c'] },
  'csharp':     { load: () => import('prismjs/components/prism-csharp') },
  'dart':       { load: () => import('prismjs/components/prism-dart') },
  'diff':       { load: () => import('prismjs/components/prism-diff') },
  'docker':     { load: () => import('prismjs/components/prism-docker') },
  'elixir':     { load: () => import('prismjs/components/prism-elixir') },
  'go':         { load: () => import('prismjs/components/prism-go') },
  'graphql':    { load: () => import('prismjs/components/prism-graphql') },
  'haskell':    { load: () => import('prismjs/components/prism-haskell') },
  'http':       { load: () => import('prismjs/components/prism-http') },
  'ini':        { load: () => import('prismjs/components/prism-ini') },
  'java':       { load: () => import('prismjs/components/prism-java') },
  'json':       { load: () => import('prismjs/components/prism-json') },
  'jsx':        { load: () => import('prismjs/components/prism-jsx') },
  'kotlin':     { load: () => import('prismjs/components/prism-kotlin') },
  'lua':        { load: () => import('prismjs/components/prism-lua') },
  'makefile':   { load: () => import('prismjs/components/prism-makefile') },
  'markdown':   { load: () => import('prismjs/components/prism-markdown') },
  'markup-templating': { load: () => import('prismjs/components/prism-markup-templating') },
  'nginx':      { load: () => import('prismjs/components/prism-nginx') },
  'perl':       { load: () => import('prismjs/components/prism-perl') },
  'php':        { load: () => import('prismjs/components/prism-php'), deps: ['markup-templating'] },
  'powershell': { load: () => import('prismjs/components/prism-powershell') },
  'python':     { load: () => import('prismjs/components/prism-python') },
  'r':          { load: () => import('prismjs/components/prism-r') },
  'ruby':       { load: () => import('prismjs/components/prism-ruby') },
  'rust':       { load: () => import('prismjs/components/prism-rust') },
  'scss':       { load: () => import('prismjs/components/prism-scss') },
  'sql':        { load: () => import('prismjs/components/prism-sql') },
  'swift':      { load: () => import('prismjs/components/prism-swift') },
  'toml':       { load: () => import('prismjs/components/prism-toml') },
  'tsx':        { load: () => import('prismjs/components/prism-tsx'), deps: ['jsx', 'typescript'] },
  'typescript': { load: () => import('prismjs/components/prism-typescript') },
  'yaml':       { load: () => import('prismjs/components/prism-yaml') },
};

// One in-flight/settled promise per component so concurrent renders (or a
// document with many blocks of one language) never double-load a script.
const componentLoads = new Map<string, Promise<void>>();

// Set on a block once it has been through Prism. The preview patches its DOM
// block by block, so most code blocks outlive the render that highlighted them;
// Prism has no notion of "already done" and would re-tokenise and rewrite every
// block on every pass — on each pause in typing, and throwing away the nodes
// and any text selected inside them. Marking the block rather than tracking
// which nodes a render inserted also heals a render that was superseded right
// after it wrote the DOM: its successor sees identical HTML, inserts nothing,
// and the blocks are still unmarked, so it highlights them.
const HIGHLIGHTED = 'data-highlighted';
const PENDING = `pre code[class*="language-"]:not([${HIGHLIGHTED}])`;

async function ensureLanguage(mod: PrismInstance, rawLang: string): Promise<void> {
  const lang = Object.hasOwn(LANGUAGE_ALIASES, rawLang) ? LANGUAGE_ALIASES[rawLang] : rawLang;
  if (!mod.languages[lang]) {
    const def = Object.hasOwn(COMPONENTS, lang) ? COMPONENTS[lang] : undefined;
    if (!def) return; // not a language we bundle — leave the block plain
    let load = componentLoads.get(lang);
    if (!load) {
      load = (async () => {
        try {
          for (const dep of def.deps ?? []) await ensureLanguage(mod, dep);
          await def.load();
        } catch (e) {
          console.warn('Failed to load Prism language component:', lang, e);
        }
      })();
      componentLoads.set(lang, load);
    }
    await load;
  }
  // Alias the raw fence name so highlightAllUnder resolves the block's own
  // class (`language-zsh`) even when the component didn't register it.
  if (rawLang !== lang && !mod.languages[rawLang] && mod.languages[lang]) {
    mod.languages[rawLang] = mod.languages[lang];
  }
}

function collectLanguages(container: HTMLElement): Set<string> {
  const langs = new Set<string>();
  for (const block of Array.from(container.querySelectorAll(PENDING))) {
    for (const cls of Array.from(block.classList)) {
      if (cls.startsWith('language-')) langs.add(cls.slice('language-'.length).toLowerCase());
    }
  }
  return langs;
}

/** True when a fenced block under `container` has not been highlighted yet. */
export function hasPendingHighlights(container: HTMLElement): boolean {
  return container.querySelector(PENDING) !== null;
}

/**
 * Loads the Prism core (plus theme CSS) and every language component needed
 * for the fenced blocks under `container` that are not highlighted yet. Does
 * not touch the DOM.
 */
export async function ensurePrismLanguages(container: HTMLElement): Promise<void> {
  const langs = collectLanguages(container);
  const [mod] = await Promise.all([loadPrismCore(), import('../themes/prism.css')]);
  await Promise.all([...langs].map((lang) => ensureLanguage(mod, lang)));
}

/** Tokenizes a fence using the same languages and aliases as the preview.
 *  Plain/unknown languages stay as text. Export callers don't load app CSS. */
export async function tokenizeCode(text: string, info?: string): Promise<(string | import('prismjs').PrismToken)[]> {
  const lang = info?.trim().split(/\s+/)[0].toLowerCase();
  if (!lang || lang === 'mermaid') return [text];
  const mod = await loadPrismCore();
  await ensureLanguage(mod, lang);
  const grammar = Object.hasOwn(mod.languages, lang) ? mod.languages[lang] : undefined;
  return grammar && typeof grammar === 'object' ? mod.tokenize(text, grammar) : [text];
}

/** Highlights the fenced blocks under `container` that are not highlighted
 *  yet, leaving the rest as they are. Synchronous; a no-op until the first
 *  `ensurePrismLanguages()` has loaded the core.
 *
 *  A block whose language has no grammar (plain text, or a component that
 *  failed to load) is marked all the same: it will not be retried until its
 *  text changes, which is what keeps `text`/`console` fences from being
 *  rewritten on every render. */
export function highlightUnder(container: HTMLElement): void {
  if (!prism) return;
  for (const block of Array.from(container.querySelectorAll(PENDING))) {
    prism.highlightElement(block);
    block.setAttribute(HIGHLIGHTED, '');
  }
}
