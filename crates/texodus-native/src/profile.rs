//! A single ordered worker owns the OS watcher and profile writes.
//! Parent directories survive atomic replacement of individual documents.
use super::*;
use notify::{RecursiveMode, Watcher};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};
use texodus_core::{
    files::Hash,
    session::{self, Session},
    workspace::relevant,
};
type Copies = Vec<(Hash, gpui_component::input::Rope)>;

pub enum Signal {
    Check,
    Tree,
    Error(String),
}
enum Work {
    Update(Settings, Box<Session>, Copies),
    Flush(async_channel::Sender<bool>),
}
pub struct Profile {
    tx: mpsc::Sender<Work>,
    pulse: async_channel::Sender<Signal>,
    pub directory: PathBuf,
    pub bounds: Option<[i32; 4]>,
    pub split: Option<i32>,
    _quit: Subscription,
}
impl Profile {
    pub fn new(directory: PathBuf, cx: &mut App) -> (Self, async_channel::Receiver<Signal>) {
        let (tx, rx) = mpsc::channel();
        let (pulse, events) = async_channel::bounded(32);
        let root = directory.clone();
        let events_tx = pulse.clone();
        let on_quit = tx.clone();
        let quit = cx.on_app_quit(move |_| {
            let (done, wait) = async_channel::bounded(1);
            let _ = on_quit.send(Work::Flush(done));
            async move {
                let _ = wait.recv().await;
            }
        });
        std::thread::spawn(move || {
            let report = |msg: String| {
                eprintln!("{msg}");
                let _ = events_tx.try_send(Signal::Error(msg));
            };
            let mut project_root = None;
            let expanded = Arc::new(Mutex::new(HashSet::new()));
            let mut project_watcher = None;
            let mut last_settings = None;
            let mut settings_checked = false;
            let mut last_session = Session::load(&root.join("session.json"))
                .ok()
                .filter(|_| root.join("session.json").exists());
            let mut first = true;
            let mut committed = true;
            let mut watching = Vec::new();
            let mut watcher = None;
            while let Ok(work) = rx.recv() {
                let (prefs, mut session, copies) = match work {
                    Work::Flush(done) => {
                        let _ = done.try_send(committed);
                        continue;
                    }
                    Work::Update(p, s, c) => (p, *s, c),
                };
                *expanded.lock().unwrap() = session.workspace.expanded.iter().cloned().collect();
                if project_root != session.workspace.root {
                    project_watcher = None;
                    project_root = session.workspace.root.clone();
                    if let Some(root) = &project_root {
                        let out = events_tx.clone();
                        let (folder, expanded) = (root.clone(), expanded.clone());
                        match notify::recommended_watcher(
                            move |event: notify::Result<notify::Event>| {
                                if event.is_ok_and(|e| {
                                    let expanded = expanded.lock().unwrap();
                                    e.need_rescan()
                                        || !e.kind.is_access()
                                            && (e.paths.is_empty()
                                                || e.paths
                                                    .iter()
                                                    .any(|p| relevant(&folder, &expanded, p)))
                                }) {
                                    _ = out.try_send(Signal::Tree);
                                }
                            },
                        ) {
                            Ok(mut watcher) => {
                                match watcher.watch(root, RecursiveMode::Recursive) {
                                    Ok(()) => project_watcher = Some(watcher),
                                    Err(e) => report(format!("Cannot watch workspace · {e}")),
                                }
                            }
                            Err(e) => report(format!("Cannot watch workspace · {e}")),
                        }
                    }
                }
                if session.paths != watching {
                    let paths: HashSet<_> = session.paths.iter().cloned().collect();
                    let dirs: HashSet<_> = paths
                        .iter()
                        .filter_map(|p| p.parent().map(PathBuf::from))
                        .collect();
                    let out = events_tx.clone();
                    watcher = if paths.is_empty() {
                        None
                    } else {
                        match notify::recommended_watcher(
                            move |event: notify::Result<notify::Event>| match event {
                                Err(e) => {
                                    let _ =
                                        out.try_send(Signal::Error(format!("File watcher: {e}")));
                                }
                                Ok(e)
                                    if e.need_rescan()
                                        || (!e.kind.is_access()
                                            && e.paths.iter().any(|p| paths.contains(p))) =>
                                {
                                    let _ = out.try_send(Signal::Check);
                                }
                                _ => {}
                            },
                        ) {
                            Ok(mut w) => {
                                for dir in dirs {
                                    // Missing parent directories are expected for open buffers moved to Trash.
                                    // Reconciliation and the project watcher still observe their return.
                                    if std::fs::metadata(&dir)
                                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                                    {
                                        continue;
                                    }
                                    if let Err(e) = w.watch(&dir, RecursiveMode::NonRecursive)
                                        && !matches!(&e.kind, notify::ErrorKind::PathNotFound)
                                    {
                                        report(format!("Cannot watch {}: {e}", dir.display()));
                                    }
                                }
                                Some(w)
                            }
                            Err(e) => {
                                report(format!("File watcher unavailable: {e}"));
                                None
                            }
                        }
                    };
                    watching.clone_from(&session.paths);
                    // Cover the gap between the initial read and starting observation.
                    let _ = events_tx.try_send(Signal::Check);
                }
                if !settings_checked {
                    match Settings::preserve_unreadable(&root.join("settings.json")) {
                        Ok(copy) => {
                            settings_checked = true;
                            if let Some(copy) = copy {
                                report(format!(
                                    "Unrecognized settings were reset. Original preserved in {}",
                                    copy.display()
                                ));
                            }
                        }
                        Err(e) => report(format!("Cannot preserve previous settings · {e}")),
                    }
                }
                if settings_checked && last_settings != Some(prefs) {
                    match prefs.store(&root.join("settings.json")) {
                        Ok(()) => last_settings = Some(prefs),
                        Err(e) => report(format!("Cannot save preferences: {e}")),
                    }
                }
                if !prefs.restore_session {
                    session.only_drafts();
                }
                if first || !committed || last_session.as_ref() != Some(&session) {
                    committed = false;
                    if first && last_session.is_none() {
                        match session::archive_invalid_session(&root) {
                            Ok(Some(path)) => report(format!(
                                "Damaged session and drafts preserved in {}",
                                path.display()
                            )),
                            Ok(None) => {}
                            Err(e) => {
                                report(format!(
                                    "Recovery paused. Cannot preserve previous session · {e}"
                                ));
                                continue;
                            }
                        }
                    }
                    let old: HashSet<_> = last_session.iter().flat_map(Session::drafts).collect();
                    let save = || {
                        for (key, rope) in copies {
                            if !old.contains(&key) || !session::draft_path(&root, key).is_file() {
                                session::store_draft(&root, key, rope.chunks())?;
                            }
                        }
                        session.store(&root.join("session.json"))
                    };
                    if let Err(e) = save() {
                        report(format!("Cannot save recovery data · {e}"));
                        continue;
                    }
                    committed = true;
                    for key in old {
                        // Leave damaged or unreadable copies for manual salvage on first launch.
                        if first
                            && !session.drafts().any(|k| k == key)
                            && !std::fs::read(session::draft_path(&root, key))
                                .is_ok_and(|bytes| texodus_core::files::hash(bytes) == key)
                        {
                            continue;
                        }
                        if !session.drafts().any(|k| k == key) {
                            let path = session::draft_path(&root, key);
                            if let Err(e) = std::fs::remove_file(path)
                                && e.kind() != std::io::ErrorKind::NotFound
                            {
                                report(format!("Cannot remove recovery copy · {e}"));
                            }
                        }
                    }
                    if first
                        && last_session.is_some()
                        && let Err(e) = session::clean_orphan_drafts(&root)
                    {
                        report(format!("Cannot clean unused recovery copies · {e}"));
                    }
                    first = false;
                    last_session = Some(session);
                }
            }
            drop(project_watcher);
            drop(watcher);
        });
        (
            Self {
                tx,
                pulse,
                directory,
                bounds: None,
                split: None,
                _quit: quit,
            },
            events,
        )
    }
    pub fn persist(
        &self,
        prefs: Settings,
        tabs: &Tabs<Pane>,
        workspace: texodus_core::workspace::Workspace,
        discard: &[Stamp],
        cx: &App,
    ) {
        let mut session = Session::capture(tabs);
        session.workspace = workspace;
        session.window = self.bounds;
        session.split = self.split;
        let mut copies = vec![];
        for doc in &tabs.docs {
            if let Some(key) = session.remember(
                doc,
                doc.stamp.id == tabs.active,
                doc.view.position(cx),
                !discard.contains(&doc.stamp),
            ) {
                copies.push((key, doc.view.input.read(cx).text().clone()));
            }
        }
        if self
            .tx
            .send(Work::Update(prefs, Box::new(session), copies))
            .is_err()
        {
            let _ = self
                .pulse
                .try_send(Signal::Error("Profile worker stopped".into()));
        }
    }
    pub fn check(&self) {
        let _ = self.pulse.try_send(Signal::Check);
    }
    pub fn flush(&self) -> async_channel::Receiver<bool> {
        let (done, wait) = async_channel::bounded(1);
        let _ = self.tx.send(Work::Flush(done));
        wait
    }
}
