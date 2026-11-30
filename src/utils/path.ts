/**
 * Cross-platform path helpers for the webview side. We avoid node's `path`
 * module so this stays usable in any Vite-built bundle.
 */

/** Strips everything up to the last `/` or `\`. */
export function basename(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

/** Directory portion — everything before the last separator, or `''`. */
export function dirname(path: string): string {
  const idx = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return idx < 0 ? '' : path.substring(0, idx);
}

/** Forward slashes, no trailing separator — canonical form for comparisons. */
export function normalizePath(path: string): string {
  return path.replace(/\\/g, '/').replace(/\/+$/, '');
}

/**
 * True when two paths denote the same file, ignoring separator style and a
 * trailing slash. Mirrors Rust's `normalize_path_for_compare`, so both sides
 * agree on identity.
 *
 * Use this instead of `===` whenever the two strings can come from different
 * sources: a folder rename rewrites open tabs to forward slashes
 * (`replaceOpenDocumentPathPrefix`), while queued auto-saves and watcher
 * bookkeeping still hold the spelling the path had when it was opened — on
 * Windows those differ only by `\` vs `/`. Comparison stays case-sensitive
 * (as on the Rust side); only separators are canonicalised.
 */
export function isSamePath(a: string, b: string): boolean {
  return normalizePath(a) === normalizePath(b);
}

/** True when `path` equals `parent` or lives anywhere inside it. */
export function isSameOrInside(path: string, parent: string): boolean {
  const normalizedPath = normalizePath(path);
  const normalizedParent = normalizePath(parent);
  return normalizedPath === normalizedParent || normalizedPath.startsWith(`${normalizedParent}/`);
}

/** True for Unix-style `/foo` and Windows-style `C:\foo` / `C:/foo`. */
export function isAbsolutePath(path: string): boolean {
  return path.startsWith('/') || /^[a-zA-Z]:[\\/]/.test(path);
}

/**
 * True if `value` begins with a URL scheme like `https:`, `data:`, `asset:`.
 * Requires ≥2 chars before the colon so `C:` (Windows drive) doesn't match.
 */
export function hasUrlScheme(value: string): boolean {
  return /^[a-z][a-z0-9+\-.]+:/i.test(value);
}

/** Image sources are URLs, unlike filesystem paths passed to resolveLocalPath.
 *  Strip URL suffixes before decoding so %23/%3F remain part of a filename. */
export function resolveLocalImagePath(baseDir: string, src: string): string | null {
  if (!src || src.startsWith('//') || hasUrlScheme(src)) return null;
  const raw = src.split(/[?#]/, 1)[0];
  if (!raw) return null;
  let path: string;
  try {
    path = decodeURIComponent(raw);
  } catch {
    path = raw;
  }
  if (hasUrlScheme(path) || (!isAbsolutePath(path) && !baseDir)) return null;
  return resolveLocalPath(baseDir, path);
}

/**
 * Joins `target` against `baseDir` and collapses `.` / `..` segments.
 * Always returns forward-slash separators — Tauri's asset protocol accepts
 * those on Windows too.
 */
export function resolveLocalPath(baseDir: string, target: string): string {
  const joined = isAbsolutePath(target)
    ? target
    : `${baseDir.replace(/\\/g, '/')}/${target.replace(/\\/g, '/')}`;

  const forward = joined.replace(/\\/g, '/');
  const isAbs = forward.startsWith('/') || /^[a-zA-Z]:\//.test(forward);

  // Preserve a leading drive (`C:`) as the first segment so it doesn't get
  // collapsed by the `..` logic.
  const drive = /^([a-zA-Z]:)\//.exec(forward)?.[1] ?? '';
  const body = drive ? forward.substring(drive.length) : forward;

  const segments = body.split('/');
  const out: string[] = [];
  for (const seg of segments) {
    if (seg === '' || seg === '.') continue;
    if (seg === '..') {
      if (out.length > 0 && out[out.length - 1] !== '..') out.pop();
      else if (!isAbs) out.push('..');
      continue;
    }
    out.push(seg);
  }

  const prefix = drive ? `${drive}/` : isAbs ? '/' : '';
  return prefix + out.join('/');
}
