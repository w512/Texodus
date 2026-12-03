use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::FsExt;
use tauri_plugin_opener::OpenerExt;

#[derive(Clone)]
pub struct WindowStatus {
    /// Every file open in the window, one per tab that has a path. In tabs
    /// mode only the active tab is on screen, but a file in a background tab is
    /// just as open: loading it again somewhere else makes a second buffer that
    /// silently diverges from the first on edit.
    pub file_paths: Vec<String>,
    /// Whether the *active* document has unsaved changes.
    pub is_dirty: bool,
}

// Mirrors the frontend `DocumentMode` (`'windows' | 'tabs'`). A global app
// preference (it lives in shared localStorage), reported by any window so the
// Rust side can decide whether an incoming file becomes a new window or a tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DocumentMode {
    Windows,
    Tabs,
}

impl Default for DocumentMode {
    fn default() -> Self {
        DocumentMode::Windows
    }
}

#[derive(Default)]
pub struct AppState {
    // Maps window_label -> current open file status
    pub window_statuses: Mutex<HashMap<String, WindowStatus>>,
    // Maps window_label -> queue of pending file paths to load. A queue (not
    // a single slot) because several "Open With" files can target the same
    // window (tabs mode, multi-select in Finder) before the frontend drains.
    pub pending_files: Mutex<HashMap<String, Vec<String>>>,
    // Latest documentMode reported by the frontend (shared across windows).
    pub document_mode: Mutex<DocumentMode>,
    quit: Mutex<QuitState>,
}

/// Quit closes one window at a time through its frontend save confirmation.
/// Cancellation leaves the remaining windows open; no forced process exit.
#[derive(Default)]
struct QuitState {
    requested: bool,
    closing: Option<String>,
    ready: HashSet<String>,
}

impl QuitState {
    fn next_window(&mut self, windows: &[(String, bool)]) -> Option<String> {
        if !self.requested || self.closing.is_some() {
            return None;
        }
        // A window that has not reported ready — still loading, or its frontend
        // failed — cannot be asked about its edits yet, so it cannot be closed.
        // It must not hold up the others either: pick among the ready ones.
        let ready: Vec<(String, bool)> = windows
            .iter()
            .filter(|(label, _)| self.ready.contains(label))
            .cloned()
            .collect();
        let label = pick_target_window_label(&ready)?;
        self.closing = Some(label.clone());
        Some(label)
    }

    fn cancel(&mut self) {
        self.requested = false;
        self.closing = None;
    }

    fn window_destroyed(&mut self, label: &str) {
        self.ready.remove(label);
        if self.closing.as_deref() == Some(label) {
            self.closing = None;
        }
    }
}

fn close_next_quit_window(app: &AppHandle) {
    let windows = app.webview_windows();
    let labels: Vec<_> = windows.iter()
        .map(|(label, win)| (label.clone(), win.is_focused().unwrap_or(false)))
        .collect();
    let state = app.state::<AppState>();
    let (requested, next) = {
        let mut quit = state.quit.lock().unwrap();
        (quit.requested, quit.next_window(&labels))
    };
    if !requested {
        return;
    }
    if windows.is_empty() {
        app.exit(0);
    } else if let Some(window) = next.and_then(|label| windows.get(&label)) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        if let Err(error) = window.close() {
            state.quit.lock().unwrap().cancel();
            eprintln!("Failed to close window during Quit: {error}");
        }
    }
}

#[tauri::command]
fn request_quit(app: AppHandle) {
    app.state::<AppState>().quit.lock().unwrap().requested = true;
    close_next_quit_window(&app);
}

#[tauri::command]
fn cancel_quit(state: tauri::State<'_, AppState>) {
    state.quit.lock().unwrap().cancel();
}

#[tauri::command]
fn window_close_ready(app: AppHandle, window: tauri::Window, state: tauri::State<'_, AppState>) {
    state.quit.lock().unwrap().ready.insert(window.label().to_string());
    close_next_quit_window(&app);
}

// Monotonic per-process counter for window labels. Replaces the previous
// `SystemTime::now().as_millis()` scheme, which could collide when two
// "Open With" invocations land in the same millisecond.
static WINDOW_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_window_label() -> String {
    let n = WINDOW_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("window_{}", n)
}

const SUPPORTED_DOCUMENT_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];

fn is_supported_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            SUPPORTED_DOCUMENT_EXTENSIONS
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

/// Grants runtime fs + asset-protocol scope for `path` and its parent
/// directory (recursively — relative images and sibling links live next to
/// documents, and the file watcher watches the parent directory).
///
/// Only call from trusted, user-initiated origins: native dialog picks, OS
/// "Open With"/argv routing, and drag-drop. Never expose this as a
/// webview-invokable command — a compromised webview could mint grants for
/// arbitrary paths and the whole scope model would collapse.
fn grant_path_scope<R: tauri::Runtime>(app: &AppHandle<R>, path: &Path) {
    // Never on a relative path: it names a different file for every process
    // that resolves it, and the parent of `notes.md` is the empty path, which
    // `allow_directory` reads as the *app's* working directory — recursively.
    // For an app started from the Dock or Finder that is `/`.
    if !path.is_absolute() {
        return;
    }
    if let Some(scope) = app.try_fs_scope() {
        let _ = scope.allow_file(path);
        if let Some(parent) = path.parent() {
            let _ = scope.allow_directory(parent, true);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = app.asset_protocol_scope().allow_directory(parent, true);
    }
}

/// Install grants for trusted startup argv after plugins initialize their
/// scopes, before the frontend drains the already-seeded pending-file queue.
fn with_initial_file_scopes<R: tauri::Runtime>(
    builder: tauri::Builder<R>,
    paths: Vec<String>,
) -> tauri::Builder<R> {
    builder.setup(move |app| {
        for path in &paths {
            grant_path_scope(app.handle(), Path::new(path));
        }
        Ok(())
    })
}

/// Collects every arg that looks like a supported file path (multi-select
/// "Open With" passes several). Skips argv[0] (the binary itself) and any
/// flags Tauri may inject.
///
/// A path typed in a terminal is relative to the directory the *launching*
/// process was in, which is not the directory of the process that ends up
/// handling it (a second launch is forwarded to the running instance). `cwd` is
/// that launching directory; every returned path is absolute.
#[cfg(desktop)]
fn extract_files_from_args<I: IntoIterator<Item = String>>(args: I, cwd: &Path) -> Vec<String> {
    args.into_iter()
        .skip(1)
        .filter(|a| is_supported_path(a))
        .map(|a| resolve_against(cwd, &a))
        .collect()
}

/// `path` made absolute against `cwd`, with `.` and `..` folded away.
///
/// Purely lexical on purpose, not `canonicalize`: that needs the file to exist,
/// swaps a symlink for its target (the tab would show a different file than
/// the one named) and on Windows yields `\\?\C:\…` paths that no longer
/// compare equal to the ones dialogs and drag-drop hand out, which is what the
/// duplicate-buffer guard relies on. A path that cannot be made absolute (a
/// Windows drive-relative `C:notes.md`) comes back unchanged.
#[cfg(desktop)]
fn resolve_against(cwd: &Path, path: &str) -> String {
    let mut resolved = PathBuf::new();
    // `components()` already drops every `.` and repeated separator that is not
    // leading, and nothing leads once `cwd` is absolute.
    for component in cwd.join(path).components() {
        match component {
            Component::ParentDir => {
                resolved.pop(); // a no-op at the root, as for the OS
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    if resolved.is_absolute() {
        resolved.to_string_lossy().into_owned()
    } else {
        path.to_string()
    }
}

/// Spawns a new Texodus window with the project's standard chrome.
/// Caller is responsible for seeding `AppState.pending_files` beforehand
/// if the new window should auto-load a file.
fn build_window(app: &AppHandle, label: &str) {
    let label = label.to_string();
    let app_handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let mut win_builder = tauri::WebviewWindowBuilder::new(
            &app_handle,
            &label,
            tauri::WebviewUrl::App("index.html".into()),
        )
        .title("Texodus")
        .inner_size(1280.0, 800.0)
        .min_inner_size(720.0, 480.0)
        .resizable(true)
        .decorations(true);

        #[cfg(target_os = "macos")]
        {
            win_builder = win_builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
        }

        if let Err(e) = win_builder.build() {
            eprintln!("Failed to build window {:?}: {}", label, e);
            // Clean up pending files so they don't hang forever waiting
            // for a window that will never mount and drain the queue.
            if let Some(state) = app_handle.try_state::<AppState>() {
                if let Ok(mut pending) = state.pending_files.lock() {
                    pending.remove(&label);
                }
            }
        }
    });
}

/// Returns true iff the main window is (or will be) empty and should receive
/// the incoming file rather than have a new window spawned for it.
fn main_window_is_empty(app: &AppHandle, state: &AppState) -> bool {
    let window_labels: Vec<String> = app.webview_windows().keys().cloned().collect();
    let pending = state.pending_files.lock().unwrap();
    let statuses = state.window_statuses.lock().unwrap();
    is_main_window_empty(&window_labels, &pending, &statuses)
}

/// Pure logic extracted from `main_window_is_empty` for testability.
///
/// `window_labels` is the list of currently open webview window labels.
/// `pending` and `statuses` are snapshots of the app state at call time.
fn is_main_window_empty(
    window_labels: &[String],
    pending: &HashMap<String, Vec<String>>,
    statuses: &HashMap<String, WindowStatus>,
) -> bool {
    // Cold-start race on macOS: Cocoa's `applicationOpenURLs` fires (and
    // Tauri emits `RunEvent::Opened`) BEFORE the main window from
    // `tauri.conf.json` has been built. Without this branch we'd treat the
    // missing window as "not empty" and spawn a redundant window_0 — main
    // would then appear from the config a moment later, empty.
    //
    // Main is guaranteed to be created by Tauri at startup, so it's safe to
    // queue `pending["main"]` here; the frontend drains it on mount.
    if window_labels.is_empty() {
        // Unless main already has a *different* pending file (e.g. Windows
        // seeded one from argv, or multiple Finder URLs arrived in this
        // launch), in which case let the caller spawn a separate window so
        // both files end up open.
        let main_has_other_pending = pending
            .get("main")
            .is_some_and(|q| !q.is_empty());
        return !main_has_other_pending;
    }

    if window_labels.len() != 1 || !window_labels.iter().any(|l| l == "main") {
        return false;
    }
    let has_pending = pending
        .get("main")
        .is_some_and(|q| !q.is_empty());
    if has_pending {
        return false;
    }
    match statuses.get("main") {
        None => true,
        Some(s) => s.file_paths.is_empty() && !s.is_dirty,
    }
}

/// In tabs mode an incoming file should land in an *existing* window as a new
/// tab. Picks the focused window, falling back to `main`, then any window.
/// Returns `None` when no window exists yet (cold start).
fn target_window_label(app: &AppHandle) -> Option<String> {
    let windows: Vec<(String, bool)> = app
        .webview_windows()
        .iter()
        .map(|(label, win)| (label.clone(), win.is_focused().unwrap_or(false)))
        .collect();
    pick_target_window_label(&windows)
}

/// Pure logic extracted from `target_window_label` for testability.
///
/// `windows` is a list of (label, is_focused) pairs for all open webview
/// windows. Returns the label of the window that should receive a new tab,
/// or `None` if no windows exist.
fn pick_target_window_label(windows: &[(String, bool)]) -> Option<String> {
    if windows.is_empty() {
        return None;
    }
    // Prefer the focused window.
    for (label, is_focused) in windows {
        if *is_focused {
            return Some(label.clone());
        }
    }
    // Fall back to "main" if it exists.
    if let Some((label, _)) = windows.iter().find(|(l, _)| l == "main") {
        return Some(label.clone());
    }
    // Last resort: the first window.
    windows.first().map(|(l, _)| l.clone())
}

/// Pure helper: label of the window whose pending-files queue already holds
/// `path`, if any. Used for idempotency in `handle_incoming_file` — and the
/// label matters, because that window (not necessarily `main`) is the one that
/// will load the file and therefore the one to focus.
fn find_window_with_pending_path(
    path: &str,
    pending: &HashMap<String, Vec<String>>,
) -> Option<String> {
    let needle = normalize_path_for_compare(path);
    pending
        .iter()
        .find(|(_, queue)| queue.iter().any(|queued| normalize_path_for_compare(queued) == needle))
        .map(|(label, _)| label.clone())
}

/// Where a file is, as far as the backend can tell.
#[derive(Debug, PartialEq, Eq)]
enum FileLocation {
    /// Open in this window.
    Open(String),
    /// Queued for this window, which has not loaded it yet.
    Queued(String),
}

/// Pure helper: the window that has `path` open, or is about to.
///
/// A window created for a file queues it and reports no status until its
/// frontend has loaded; in that gap the file is open nowhere yet, and a second
/// request for it (a double Cmd+click, Open Recent twice) would build a second
/// window with the same file — two buffers that diverge on edit.
fn locate_file(
    path: &str,
    statuses: &HashMap<String, WindowStatus>,
    pending: &HashMap<String, Vec<String>>,
) -> Option<FileLocation> {
    find_window_with_path(path, statuses)
        .map(FileLocation::Open)
        .or_else(|| find_window_with_pending_path(path, pending).map(FileLocation::Queued))
}

/// Forward slashes, no trailing separator — mirrors the frontend's
/// `normalizePath` so both sides agree on what counts as the same file.
fn normalize_path_for_compare(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// Pure helper: label of the window whose reported status says it has `path`
/// open — in any tab, active or not.
fn find_window_with_path(
    path: &str,
    statuses: &HashMap<String, WindowStatus>,
) -> Option<String> {
    let needle = normalize_path_for_compare(path);
    statuses.iter().find_map(|(label, status)| {
        status
            .file_paths
            .iter()
            .any(|p| normalize_path_for_compare(p) == needle)
            .then(|| label.clone())
    })
}

/// Best-effort show + unminimize + focus. Returns false when no window with
/// that label exists (e.g. its status entry outlived the window by a tick).
fn focus_window(app: &AppHandle, label: &str) -> bool {
    match app.get_webview_window(label) {
        Some(win) => {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
            true
        }
        None => false,
    }
}

/// Event telling a window to switch to the tab holding the given path.
const ACTIVATE_FILE_TAB_EVENT: &str = "activate-file-tab";

/// Raises the window that already has `path` open and asks it to show that
/// file. In tabs mode the file may sit in a background tab, and focusing the
/// window alone would leave the user looking at some other document.
fn focus_window_showing(app: &AppHandle, label: &str, path: &str) -> bool {
    if !focus_window(app, label) {
        return false;
    }
    let _ = app.emit_to(label, ACTIVATE_FILE_TAB_EVENT, path);
    true
}

fn handle_incoming_file(app: &AppHandle, path: String) {
    // OS-originated path ("Open With", argv, second launch) — a trusted,
    // user-initiated origin like a dialog pick. Grant scope before any
    // window's frontend tries to read the file.
    grant_path_scope(app, Path::new(&path));

    let state = app.state::<AppState>();

    // Idempotency: this exact path is already queued for some window (most
    // commonly: argv seeded `pending["main"]` at startup and now the single-
    // instance plugin is firing the callback for the same launch). Skip
    // spawning a duplicate — the existing handler will load the file when
    // its frontend mounts. Focus the window that owns the queue entry: in
    // windows mode the file may be queued for a freshly spawned `window_N`,
    // and blindly focusing `main` would raise the wrong window.
    let already_queued_in = state
        .pending_files
        .lock()
        .ok()
        .and_then(|p| find_window_with_pending_path(&path, &p));
    if let Some(label) = already_queued_in {
        // The window may not exist yet (spawn in flight) — fall back to main.
        if !focus_window(app, &label) {
            focus_window(app, "main");
        }
        return;
    }

    // Already open in some window? Focus it instead of loading a second
    // buffer of the same file that would silently diverge from the first
    // one on edit.
    let open_in = state
        .window_statuses
        .lock()
        .ok()
        .and_then(|statuses| find_window_with_path(&path, &statuses));
    if let Some(label) = open_in {
        if focus_window_showing(app, &label, &path) {
            return;
        }
    }

    // Tabs mode: route the file into an existing window so the frontend opens
    // it as a new tab (via `requestOpenFromPath`) instead of a new window. On
    // cold start (no window yet) `target_window_label` returns `None` and we
    // fall through to the empty-main / new-window logic below.
    let tabs_mode = state
        .document_mode
        .lock()
        .map(|m| *m == DocumentMode::Tabs)
        .unwrap_or(false);
    if tabs_mode {
        if let Some(label) = target_window_label(app) {
            if let Ok(mut pending) = state.pending_files.lock() {
                pending.entry(label.clone()).or_default().push(path);
            }
            let _ = app.emit_to(&label, "open-file-pending", ());
            focus_window(app, &label);
            return;
        }
    }

    if main_window_is_empty(app, &state) {
        if let Ok(mut pending) = state.pending_files.lock() {
            pending.entry("main".to_string()).or_default().push(path);
        }
        let _ = app.emit_to("main", "open-file-pending", ());
        focus_window(app, "main");
    } else {
        let label = next_window_label();
        if let Ok(mut pending) = state.pending_files.lock() {
            pending.insert(label.clone(), vec![path]);
        }
        build_window(app, &label);
    }
}

#[tauri::command]
fn take_pending_files(window: tauri::Window, state: tauri::State<'_, AppState>) -> Vec<String> {
    state
        .pending_files
        .lock()
        .ok()
        .and_then(|mut p| p.remove(window.label()))
        .unwrap_or_default()
}

#[tauri::command]
fn report_window_status(
    window: tauri::Window,
    paths: Vec<String>,
    is_dirty: bool,
    document_mode: Option<String>,
    state: tauri::State<'_, AppState>,
) {
    if let Ok(mut statuses) = state.window_statuses.lock() {
        statuses.insert(
            window.label().to_string(),
            WindowStatus { file_paths: paths, is_dirty },
        );
    }
    if let Some(mode) = document_mode {
        if let Ok(mut current) = state.document_mode.lock() {
            *current = match mode.as_str() {
                "tabs" => DocumentMode::Tabs,
                _ => DocumentMode::Windows,
            };
        }
    }
}

const DIALOG_FILTER_NAME: &str = "Markdown";
// Save As intentionally defaults to Markdown, while existing .txt documents
// remain directly saveable. This is not the list of supported documents.
const SAVE_EXTENSIONS: &[&str] = &["md", "markdown"];

/// Native "Open…" dialog run on the Rust side. Unlike the JS dialog plugin
/// (which only auto-grants the picked file itself), the pick also grants
/// scope for the file's directory via `grant_path_scope` — relative images,
/// sibling links and directory watching all need it. Async so the blocking
/// dialog call runs off the main thread.
///
/// `start_in` powers the scope-recovery flow: when the frontend hits a scope
/// denial on a known path (e.g. a recent file from before the hardening), it
/// re-opens this dialog pre-navigated to that file so one pick re-grants it.
#[tauri::command]
async fn pick_document(app: AppHandle, start_in: Option<String>) -> Option<String> {
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(DIALOG_FILTER_NAME, SUPPORTED_DOCUMENT_EXTENSIONS);
    if let Some(start) = start_in {
        let start = PathBuf::from(start);
        if let Some(dir) = start.parent().filter(|d| !d.as_os_str().is_empty()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(name) = start.file_name() {
            // Pre-fills the name field where the platform supports it on
            // open panels; harmlessly ignored elsewhere.
            dialog = dialog.set_file_name(name.to_string_lossy());
        }
    }
    let picked = dialog.blocking_pick_file()?;
    let path = picked.into_path().ok()?;
    grant_path_scope(&app, &path);
    Some(path.to_string_lossy().into_owned())
}

/// Native "Save As…" dialog on the Rust side; grants scope for the picked
/// path and its directory (see `pick_document`).
#[tauri::command]
async fn pick_save_path(app: AppHandle, default_path: Option<String>) -> Option<String> {
    let mut dialog = app
        .dialog()
        .file()
        .add_filter(DIALOG_FILTER_NAME, SAVE_EXTENSIONS);
    if let Some(default) = default_path {
        let default = PathBuf::from(default);
        match (default.parent(), default.file_name()) {
            (Some(dir), Some(name)) if !dir.as_os_str().is_empty() => {
                dialog = dialog
                    .set_directory(dir)
                    .set_file_name(name.to_string_lossy());
            }
            _ => {
                dialog = dialog.set_file_name(default.to_string_lossy());
            }
        }
    }
    let picked = dialog.blocking_save_file()?;
    let path = picked.into_path().ok()?;
    grant_path_scope(&app, &path);
    Some(path.to_string_lossy().into_owned())
}

/// Cached system font list. `fontdb::Database::load_system_fonts()` is
/// expensive (iterates all system font files); the result doesn't change
/// during the app's lifetime, so we compute it once and reuse.
static FONTS_CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

#[tauri::command]
fn list_system_fonts() -> Vec<String> {
    FONTS_CACHE
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();

            let mut names = BTreeSet::new();
            for face in db.faces() {
                for (family, _) in &face.families {
                    let trimmed = family.trim();
                    if !trimmed.is_empty() {
                        names.insert(trimmed.to_string());
                    }
                }
            }

            names.into_iter().collect()
        })
        .clone()
}

/// Focuses the window that already has `path` open in any of its tabs (as
/// reported through `report_window_status`) and has it show that file — or the
/// one that is still starting up with the file queued for it. Returns true
/// when one was found, so the frontend can skip
/// opening a duplicate buffer of the same file. Safe to expose to the webview:
/// it grants no scope and reads no file — worst case a hostile call shuffles
/// window focus or switches a tab.
#[tauri::command]
fn focus_window_with_path(
    app: AppHandle,
    path: String,
    state: tauri::State<'_, AppState>,
) -> bool {
    // Same lock order as `main_window_is_empty`: queue first, then statuses.
    let location = match (state.pending_files.lock(), state.window_statuses.lock()) {
        (Ok(pending), Ok(statuses)) => locate_file(&path, &statuses, &pending),
        _ => None,
    };
    match location {
        Some(FileLocation::Open(label)) => focus_window_showing(&app, &label, &path),
        // The window is on its way and will open the file itself. Raising it is
        // best-effort — it may not exist yet — but the file is taken care of
        // either way, so the caller must not open it again.
        Some(FileLocation::Queued(label)) => {
            focus_window(&app, &label);
            true
        }
        None => false,
    }
}

/// Reveals only paths already covered by the trusted runtime fs scope. Scope
/// grants originate from native file/folder dialogs or OS drag-and-drop, so a
/// compromised webview cannot use this command to probe arbitrary locations.
#[tauri::command]
fn reveal_scoped_item(app: AppHandle, path: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("reveal path must be absolute".to_string());
    }
    let scope = app
        .try_fs_scope()
        .ok_or_else(|| "filesystem scope is unavailable".to_string())?;
    if !scope.is_allowed(&path) {
        return Err("path is outside the granted filesystem scope".to_string());
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn open_new_window(
    app: tauri::AppHandle,
    path: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let label = next_window_label();
    if let Some(p) = path {
        if let Ok(mut pending) = state.pending_files.lock() {
            pending.insert(label.clone(), vec![p]);
        }
    }
    build_window(&app, &label);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Capture any paths from the initial launch's argv (Windows/Linux double-
    // clicks land here). macOS instead delivers files via `RunEvent::Opened`.
    #[cfg(desktop)]
    let initial = extract_files_from_args(
        std::env::args(),
        &std::env::current_dir().unwrap_or_default(),
    );
    #[cfg(not(desktop))]
    let initial: Vec<String> = Vec::new();

    let state = AppState::default();
    if !initial.is_empty() {
        // Init-time, no other threads yet — unwrap is sound. All paths queue
        // for `main`; the frontend drains them one by one (tabs mode keeps
        // them as tabs, windows mode forwards the extras to new windows).
        state
            .pending_files
            .lock()
            .unwrap()
            .insert("main".to_string(), initial.clone());
    }

    let builder = tauri::Builder::default()
        .manage(state)
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_fs::init())
        // Persists the runtime fs/asset scope grants that native dialogs issue
        // (picked files, workspace folders) across restarts. remove/rename/
        // mkdir have no static scope in capabilities/default.json — without
        // this, sidebar file ops on a remembered workspace would fail until
        // the user re-picked the folder. Must init after the fs plugin.
        .plugin(tauri_plugin_persisted_scope::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        // Persists window size/position/maximized state across restarts.
        // Saves on exit, restores automatically when the window is created.
        .plugin(tauri_plugin_window_state::Builder::default().build())
        // Files dragged into a window are a trusted user gesture — grant
        // scope up front, before the webview's own drag-drop event fires and
        // its handler tries to read/copy the dropped files.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                for path in paths {
                    let supported = path.to_str().map(is_supported_path).unwrap_or(false);
                    if supported {
                        grant_path_scope(window.app_handle(), path);
                    }
                }
            }
        });
    let mut builder = with_initial_file_scopes(builder, initial);

    // Single-instance: when a user double-clicks a .md while Texodus is already
    // running, Windows/Linux spawn a second process; this plugin forwards its
    // argv into the running instance and lets us exit the duplicate cleanly.
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            // `cwd` is the second process's directory, which relative paths in
            // `args` refer to — not this process's.
            let paths = extract_files_from_args(args, Path::new(&cwd));
            if paths.is_empty() {
                focus_window(app, "main");
            } else {
                for path in paths {
                    handle_incoming_file(app, path);
                }
            }
        }));
    }

    let app = builder
        .invoke_handler(tauri::generate_handler![
            take_pending_files,
            report_window_status,
            list_system_fonts,
            open_new_window,
            focus_window_with_path,
            reveal_scoped_item,
            pick_document,
            pick_save_path,
            request_quit,
            cancel_quit,
            window_close_ready
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| match event {
        tauri::RunEvent::ExitRequested { api, .. } => {
            if !app_handle.webview_windows().is_empty() {
                api.prevent_exit();
                request_quit(app_handle.clone());
            }
        }
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } => {
            let state = app_handle.state::<AppState>();
            if let Ok(mut statuses) = state.window_statuses.lock() {
                statuses.remove(&label);
            };
            if let Ok(mut pending) = state.pending_files.lock() {
                pending.remove(&label);
            };
            state.quit.lock().unwrap().window_destroyed(&label);
            close_next_quit_window(app_handle);
        }
        // macOS: Finder/dock "Open With" — and the initial double-click that
        // launched us — both arrive here as file:// URLs.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => {
            for url in urls {
                if let Ok(path) = url.to_file_path() {
                    if let Some(s) = path.to_str() {
                        handle_incoming_file(app_handle, s.to_string());
                    }
                }
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_waits_for_each_window_confirmation_and_stops_on_cancel() {
        let windows = vec![("main".into(), true), ("window_0".into(), false)];
        let mut quit = QuitState::default();
        quit.ready.extend(["main".into(), "window_0".into()]);
        assert_eq!(quit.next_window(&windows), None);
        quit.requested = true;
        assert_eq!(quit.next_window(&windows), Some("main".into()));
        // A second Quit must not create another close/prompt for this window.
        assert_eq!(quit.next_window(&windows), None);
        quit.window_destroyed("main");
        assert_eq!(quit.next_window(&windows[1..]), Some("window_0".into()));
        quit.cancel();
        assert_eq!(quit.next_window(&windows[1..]), None);
        // A later explicit Quit can retry the cancelled window.
        quit.requested = true;
        assert_eq!(quit.next_window(&windows[1..]), Some("window_0".into()));
    }

    #[test]
    fn quit_does_not_close_a_starting_window_before_its_save_listener_is_ready() {
        let windows = vec![("main".into(), true)];
        let mut quit = QuitState { requested: true, ..Default::default() };
        assert_eq!(quit.next_window(&windows), None);
        quit.ready.insert("main".into());
        assert_eq!(quit.next_window(&windows), Some("main".into()));
        quit.window_destroyed("main");
        assert!(quit.ready.is_empty());
        assert_eq!(quit.next_window(&[]), None);
    }

    // A window whose frontend never reported ready — it is still loading, or
    // it failed to — used to be picked as the one to close (it is focused, or
    // `main`) and, not being ready, stopped the whole quit: Cmd+Q did nothing
    // while every other window was waiting to be asked about its edits.
    #[test]
    fn quit_goes_on_with_the_windows_that_are_ready() {
        let windows = vec![("main".into(), true), ("window_0".into(), false)];
        let mut quit = QuitState { requested: true, ..Default::default() };
        quit.ready.insert("window_0".into()); // `main` never reports
        assert_eq!(quit.next_window(&windows), Some("window_0".into()));
    }

    #[test]
    fn quit_prefers_the_focused_window_among_those_ready() {
        let windows = vec![
            ("main".into(), false),
            ("window_0".into(), false),
            ("window_1".into(), true),
        ];
        let mut quit = QuitState { requested: true, ..Default::default() };
        quit.ready.extend(["main".into(), "window_1".into()]);
        assert_eq!(quit.next_window(&windows), Some("window_1".into()));
        quit.window_destroyed("window_1");
        assert_eq!(quit.next_window(&windows[..2]), Some("main".into()));
    }

    #[test]
    fn quit_waits_while_no_window_is_ready() {
        let windows = vec![("main".into(), true), ("window_0".into(), false)];
        let mut quit = QuitState { requested: true, ..Default::default() };
        assert_eq!(quit.next_window(&windows), None);
        // …and picks one up the moment it reports.
        quit.ready.insert("main".into());
        assert_eq!(quit.next_window(&windows), Some("main".into()));
    }

    #[cfg(desktop)]
    #[test]
    #[allow(deprecated)] // Run setup once without starting a real OS event loop.
    fn startup_files_gain_fs_and_asset_scope_before_the_queue_is_consumed() {
        let root = std::env::temp_dir().join(format!("texodus-startup-scope-{}", std::process::id()));
        std::fs::create_dir_all(root.join("first")).unwrap();
        std::fs::create_dir_all(root.join("second")).unwrap();
        let files = vec![root.join("first/note.md"), root.join("second/log.txt")];
        for path in &files {
            std::fs::write(path, "test").unwrap();
        }
        let paths: Vec<_> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let state = AppState::default();
        state.pending_files.lock().unwrap().insert("main".to_string(), paths.clone());
        let mut app = with_initial_file_scopes(
            tauri::test::mock_builder().manage(state).plugin(tauri_plugin_fs::init()),
            paths.clone(),
        )
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
        assert!(!app.fs_scope().is_allowed(&files[0]));
        app.run_iteration(|_, _| {});

        for file in &files {
            assert!(app.fs_scope().is_allowed(file));
            let image = file.parent().unwrap().join("images/picture.png");
            assert!(app.fs_scope().is_allowed(&image));
            assert!(app.asset_protocol_scope().is_allowed(&image));
        }
        assert!(!app.fs_scope().is_allowed(root.join("unpicked/secret.md")));
        assert_eq!(app.state::<AppState>().pending_files.lock().unwrap()["main"], paths);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn supported_document_paths_match_extensions_case_insensitively() {
        assert!(is_supported_path("/tmp/notes.md"));
        assert!(is_supported_path("/tmp/notes.MD"));
        assert!(is_supported_path("C:\\Docs\\Read Me.Markdown"));
        assert!(is_supported_path("/tmp/log.txt"));

        assert!(!is_supported_path("/tmp/main.rs"));
        assert!(!is_supported_path("/tmp/md")); // ".md" must be a suffix with the dot
        assert!(!is_supported_path("/tmp/notes.md.bak"));
        assert!(!is_supported_path(""));
    }

    #[cfg(desktop)]
    #[test]
    fn extract_files_picks_every_supported_arg_after_argv0() {
        let args = vec![
            "/Applications/Texodus.app/Contents/MacOS/texodus".to_string(),
            "--some-flag".to_string(),
            "/tmp/a.md".to_string(),
            "/tmp/b.md".to_string(),
        ];
        assert_eq!(
            extract_files_from_args(args, Path::new("/work")),
            vec!["/tmp/a.md".to_string(), "/tmp/b.md".to_string()]
        );
    }

    #[cfg(desktop)]
    #[test]
    fn extract_files_skips_argv0_even_when_it_looks_supported() {
        let args = vec!["./texodus.md".to_string()];
        assert!(extract_files_from_args(args, Path::new("/work")).is_empty());
    }

    #[cfg(desktop)]
    #[test]
    fn extract_files_returns_empty_without_a_supported_path() {
        let args = vec!["texodus".to_string(), "--verbose".to_string()];
        assert!(extract_files_from_args(args, Path::new("/work")).is_empty());
    }

    // A path typed in a terminal means what it means in the directory the
    // *launching* process was in — for a second launch that is not the
    // directory of the instance that handles it.
    #[cfg(all(desktop, unix))]
    #[test]
    fn extract_files_resolves_relative_paths_against_the_launching_directory() {
        let args = ["texodus", "notes.md", "./docs/a.md", "../b.markdown", "sub/../c.txt", "/abs/d.md"]
            .map(String::from);
        assert_eq!(
            extract_files_from_args(args, Path::new("/home/u/proj")),
            vec![
                "/home/u/proj/notes.md",
                "/home/u/proj/docs/a.md",
                "/home/u/b.markdown",
                "/home/u/proj/c.txt",
                "/abs/d.md",
            ]
        );
    }

    #[cfg(all(desktop, unix))]
    #[test]
    fn resolve_folds_dots_in_absolute_paths_too() {
        // So two spellings of one file compare equal in the duplicate-buffer guard.
        assert_eq!(resolve_against(Path::new("/work"), "/tmp/x/../y.md"), "/tmp/y.md");
        assert_eq!(resolve_against(Path::new("/work"), "/tmp/./z.md"), "/tmp/z.md");
        assert_eq!(resolve_against(Path::new("/work"), "/tmp//w.md"), "/tmp/w.md");
    }

    #[cfg(all(desktop, unix))]
    #[test]
    fn resolve_cannot_climb_above_the_root() {
        assert_eq!(resolve_against(Path::new("/"), "../../a.md"), "/a.md");
        assert_eq!(resolve_against(Path::new("/one"), "../../../a.md"), "/a.md");
    }

    #[cfg(all(desktop, unix))]
    #[test]
    fn resolve_keeps_spaces_and_non_ascii_names() {
        assert_eq!(
            resolve_against(Path::new("/home/u"), "My Notes/Заметки.md"),
            "/home/u/My Notes/Заметки.md"
        );
    }

    #[cfg(all(desktop, unix))]
    #[test]
    fn resolve_does_not_need_the_file_to_exist_or_follow_symlinks() {
        // `canonicalize` would fail here, and would turn /tmp into /private/tmp on macOS.
        assert_eq!(resolve_against(Path::new("/tmp"), "no-such-file.md"), "/tmp/no-such-file.md");
    }

    #[cfg(all(desktop, windows))]
    #[test]
    fn resolve_handles_windows_paths() {
        let cwd = Path::new(r"C:\Users\u\proj");
        assert_eq!(resolve_against(cwd, "notes.md"), r"C:\Users\u\proj\notes.md");
        assert_eq!(resolve_against(cwd, r"..\b.md"), r"C:\Users\u\b.md");
        assert_eq!(resolve_against(cwd, r"D:\x\.\y.md"), r"D:\x\y.md");
        // A drive-relative path cannot be made absolute from `cwd`: left for the
        // caller to reject rather than guessed at.
        assert_eq!(resolve_against(cwd, "D:y.md"), "D:y.md");
    }

    // The empty parent of `notes.md` is read by the scope as the app's own
    // working directory — `/` for an app started from the Dock — and granted
    // recursively. A relative path must grant nothing at all.
    #[cfg(desktop)]
    #[test]
    fn relative_paths_never_widen_the_scope() {
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_fs::init())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let cwd = std::env::current_dir().unwrap();

        for relative in ["notes.md", "sub/notes.md", "./notes.md", "../notes.md", ""] {
            grant_path_scope(app.handle(), Path::new(relative));
        }

        for probe in [cwd.join("anything.md"), cwd.join("sub/deep.md"), cwd.parent().unwrap().join("up.md")] {
            assert!(!app.fs_scope().is_allowed(&probe), "{probe:?} became readable");
            assert!(!app.asset_protocol_scope().is_allowed(&probe), "{probe:?} became servable");
        }
        assert!(!app.fs_scope().is_allowed("notes.md"));
    }

    // ── is_main_window_empty ─────────────────────────────────────────────

    fn empty_status() -> WindowStatus {
        WindowStatus { file_paths: vec![], is_dirty: false }
    }

    fn dirty_status() -> WindowStatus {
        WindowStatus { file_paths: vec!["/tmp/x.md".to_string()], is_dirty: true }
    }

    #[test]
    fn main_window_empty_when_no_windows_and_no_pending() {
        let pending = HashMap::new();
        let statuses = HashMap::new();
        assert!(is_main_window_empty(&[], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_when_no_windows_but_main_has_pending() {
        let mut pending = HashMap::new();
        pending.insert("main".to_string(), vec!["/tmp/a.md".to_string()]);
        let statuses = HashMap::new();
        assert!(!is_main_window_empty(&[], &pending, &statuses));
    }

    #[test]
    fn main_window_empty_with_single_main_no_pending_no_status() {
        let pending = HashMap::new();
        let statuses = HashMap::new();
        assert!(is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_empty_with_single_main_no_pending_empty_status() {
        let pending = HashMap::new();
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), empty_status());
        assert!(is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_with_dirty_main() {
        let pending = HashMap::new();
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), dirty_status());
        assert!(!is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_with_pending_file() {
        let mut pending = HashMap::new();
        pending.insert("main".to_string(), vec!["/tmp/a.md".to_string()]);
        let statuses = HashMap::new();
        assert!(!is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_with_multiple_windows() {
        let pending = HashMap::new();
        let statuses = HashMap::new();
        assert!(!is_main_window_empty(&["main".to_string(), "window_0".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_with_only_non_main_window() {
        let pending = HashMap::new();
        let statuses = HashMap::new();
        assert!(!is_main_window_empty(&["window_0".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_when_only_a_background_tab_has_a_file() {
        let pending = HashMap::new();
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/other.md".to_string()],
            is_dirty: false,
        });
        assert!(!is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    #[test]
    fn main_window_not_empty_with_file_loaded_but_not_dirty() {
        let pending = HashMap::new();
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/loaded.md".to_string()],
            is_dirty: false,
        });
        assert!(!is_main_window_empty(&["main".to_string()], &pending, &statuses));
    }

    // ── pick_target_window_label ────────────────────────────────────────

    #[test]
    fn target_window_none_when_no_windows() {
        assert_eq!(pick_target_window_label(&[]), None);
    }

    #[test]
    fn target_window_prefers_focused() {
        let windows = vec![
            ("main".to_string(), false),
            ("window_0".to_string(), true),
        ];
        assert_eq!(pick_target_window_label(&windows), Some("window_0".to_string()));
    }

    #[test]
    fn target_window_falls_back_to_main() {
        let windows = vec![
            ("window_0".to_string(), false),
            ("main".to_string(), false),
        ];
        assert_eq!(pick_target_window_label(&windows), Some("main".to_string()));
    }

    #[test]
    fn target_window_falls_back_to_first_when_no_main_no_focus() {
        let windows = vec![
            ("window_0".to_string(), false),
            ("window_1".to_string(), false),
        ];
        assert_eq!(pick_target_window_label(&windows), Some("window_0".to_string()));
    }

    #[test]
    fn target_window_main_takes_priority_over_first_even_if_first() {
        let windows = vec![
            ("main".to_string(), false),
            ("window_0".to_string(), false),
        ];
        assert_eq!(pick_target_window_label(&windows), Some("main".to_string()));
    }

    // ── find_window_with_path ───────────────────────────────────────────

    #[test]
    fn find_window_matches_exact_path() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/a.md".to_string()],
            is_dirty: false,
        });
        statuses.insert("window_0".to_string(), WindowStatus {
            file_paths: vec!["/tmp/b.md".to_string()],
            is_dirty: true,
        });
        assert_eq!(find_window_with_path("/tmp/b.md", &statuses), Some("window_0".to_string()));
        assert_eq!(find_window_with_path("/tmp/a.md", &statuses), Some("main".to_string()));
    }

    #[test]
    fn find_window_none_when_path_not_open() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/a.md".to_string()],
            is_dirty: false,
        });
        statuses.insert("window_0".to_string(), empty_status());
        assert_eq!(find_window_with_path("/tmp/other.md", &statuses), None);
        assert_eq!(find_window_with_path("/tmp/other.md", &HashMap::new()), None);
    }

    #[test]
    fn find_window_normalizes_separators_and_trailing_slashes() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["C:\\Docs\\note.md".to_string()],
            is_dirty: false,
        });
        assert_eq!(find_window_with_path("C:/Docs/note.md", &statuses), Some("main".to_string()));
        assert_eq!(find_window_with_path("C:/Docs/note.md/", &statuses), Some("main".to_string()));
    }

    #[test]
    fn find_window_matches_a_file_in_a_background_tab() {
        // Tabs mode: the window shows one document, but every tab's file is open.
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/a.md".to_string(), "/tmp/b.md".to_string(), "/tmp/c.md".to_string()],
            is_dirty: false,
        });
        statuses.insert("window_0".to_string(), WindowStatus {
            file_paths: vec!["/tmp/d.md".to_string()],
            is_dirty: false,
        });
        assert_eq!(find_window_with_path("/tmp/b.md", &statuses), Some("main".to_string()));
        assert_eq!(find_window_with_path("/tmp/c.md", &statuses), Some("main".to_string()));
        assert_eq!(find_window_with_path("/tmp/d.md", &statuses), Some("window_0".to_string()));
        assert_eq!(find_window_with_path("/tmp/e.md", &statuses), None);
    }

    #[test]
    fn find_window_ignores_windows_without_a_file() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), empty_status());
        assert_eq!(find_window_with_path("/tmp/a.md", &statuses), None);
    }

    // ── locate_file ─────────────────────────────────────────────────────

    #[test]
    fn locate_file_finds_an_open_file() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/a.md".to_string(), "/tmp/b.md".to_string()],
            is_dirty: false,
        });
        assert_eq!(
            locate_file("/tmp/b.md", &statuses, &HashMap::new()),
            Some(FileLocation::Open("main".to_string()))
        );
    }

    // The gap this exists for: `open_new_window(path)` queues the file and the
    // new window reports nothing until its frontend has loaded.
    #[test]
    fn locate_file_finds_a_file_queued_for_a_window_that_is_still_starting() {
        let mut pending = HashMap::new();
        pending.insert("window_3".to_string(), vec!["/tmp/c.md".to_string()]);
        assert_eq!(
            locate_file("/tmp/c.md", &HashMap::new(), &pending),
            Some(FileLocation::Queued("window_3".to_string()))
        );
    }

    #[test]
    fn locate_file_prefers_the_window_that_has_it_open() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), WindowStatus {
            file_paths: vec!["/tmp/a.md".to_string()],
            is_dirty: false,
        });
        let mut pending = HashMap::new();
        pending.insert("window_1".to_string(), vec!["/tmp/a.md".to_string()]);
        assert_eq!(
            locate_file("/tmp/a.md", &statuses, &pending),
            Some(FileLocation::Open("main".to_string()))
        );
    }

    #[test]
    fn locate_file_is_none_for_a_file_nobody_has() {
        let mut statuses = HashMap::new();
        statuses.insert("main".to_string(), empty_status());
        let mut pending = HashMap::new();
        pending.insert("window_1".to_string(), vec!["/tmp/other.md".to_string()]);
        pending.insert("window_2".to_string(), vec![]);
        assert_eq!(locate_file("/tmp/a.md", &statuses, &pending), None);
    }

    #[test]
    fn locate_file_matches_a_queued_path_spelled_with_other_separators() {
        // The queue holds what `open_new_window` was given (forward slashes
        // from the frontend); an "Open With" arrives with the OS spelling.
        let mut pending = HashMap::new();
        pending.insert("window_0".to_string(), vec!["C:/Docs/note.md".to_string()]);
        assert_eq!(
            locate_file("C:\\Docs\\note.md", &HashMap::new(), &pending),
            Some(FileLocation::Queued("window_0".to_string()))
        );
    }

    // ── find_window_with_pending_path ───────────────────────────────────

    #[test]
    fn already_pending_detected() {
        let mut pending = HashMap::new();
        pending.insert("main".to_string(), vec!["/tmp/a.md".to_string(), "/tmp/b.md".to_string()]);
        assert_eq!(
            find_window_with_pending_path("/tmp/a.md", &pending),
            Some("main".to_string())
        );
        assert_eq!(
            find_window_with_pending_path("/tmp/b.md", &pending),
            Some("main".to_string())
        );
    }

    #[test]
    fn not_pending_when_absent() {
        let mut pending = HashMap::new();
        pending.insert("main".to_string(), vec!["/tmp/a.md".to_string()]);
        assert_eq!(find_window_with_pending_path("/tmp/c.md", &pending), None);
    }

    #[test]
    fn not_pending_when_empty() {
        let pending = HashMap::new();
        assert_eq!(find_window_with_pending_path("/tmp/any.md", &pending), None);
        let mut empty_queue = HashMap::new();
        empty_queue.insert("main".to_string(), Vec::new());
        assert_eq!(find_window_with_pending_path("/tmp/any.md", &empty_queue), None);
    }

    // The whole point of returning the label: the queue owner is the window
    // that will load the file, and it isn't always `main`.
    #[test]
    fn already_pending_returns_the_owning_window() {
        let mut pending = HashMap::new();
        pending.insert("main".to_string(), vec!["/tmp/a.md".to_string()]);
        pending.insert("window_0".to_string(), vec!["/tmp/b.md".to_string()]);
        assert_eq!(
            find_window_with_pending_path("/tmp/b.md", &pending),
            Some("window_0".to_string())
        );
        assert_eq!(
            find_window_with_pending_path("/tmp/a.md", &pending),
            Some("main".to_string())
        );
    }
}
