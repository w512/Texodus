//! Commit immutable recovery copies before atomically switching the session manifest.
use crate::{
    Stamp, Tabs,
    files::{self, Disk, Hash},
    sync::{External, Observation, Probe},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub window: Option<[i32; 4]>,
    #[serde(default)]
    pub split: Option<i32>,
    pub paths: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    #[serde(default)]
    pub pinned: Vec<PathBuf>,
    #[serde(default)]
    pub workspace: crate::workspace::Workspace,
}
#[derive(Default)]
pub struct Restore {
    files: Vec<(Tab, String, Option<External>)>,
    pub recovered: usize,
    active: usize,
    pub errors: Vec<String>,
}
impl Session {
    pub fn capture<T>(tabs: &Tabs<T>) -> Self {
        Self {
            tabs: vec![],
            window: None,
            split: None,
            workspace: Default::default(),
            paths: tabs.paths().into_iter().map(|(_, p)| p).collect(),
            pinned: tabs
                .docs
                .iter()
                .filter(|d| d.pinned)
                .filter_map(|d| d.disk.as_ref().map(|f| f.path.clone()))
                .collect(),
            active: tabs.current().disk.as_ref().map(|d| d.path.clone()),
        }
    }
    pub fn store(&self, path: &Path) -> io::Result<()> {
        crate::settings::store_json(self, path)
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn remember<T>(
        &mut self,
        doc: &crate::Document<T>,
        active: bool,
        position: Position,
        include_changes: bool,
    ) -> Option<Hash> {
        let draft = (include_changes && doc.unsaved()).then_some(doc.current);
        if doc.disk.is_some() || draft.is_some() || (doc.pinned && include_changes) {
            self.tabs.push(Tab {
                disk: doc.disk.clone(),
                draft,
                saved: doc.saved,
                active,
                pinned: doc.pinned,
                position,
            });
        }
        draft
    }
    pub fn only_drafts(&mut self) {
        self.window = None;
        self.split = None;
        self.paths.clear();
        self.active = None;
        self.pinned.clear();
        self.tabs.retain(|t| t.draft.is_some());
    }
    pub fn drafts(&self) -> impl Iterator<Item = Hash> + '_ {
        self.tabs.iter().filter_map(|t| t.draft)
    }
    pub fn read_files(self, initial: Option<PathBuf>) -> Restore {
        self.recover(initial, None)
    }
    pub fn recover(self, initial: Option<PathBuf>, root: Option<&Path>) -> Restore {
        let mut result = Restore::default();
        let mut paths = Vec::new();
        if self.tabs.is_empty() {
            for path in self.paths {
                paths.push((
                    path.clone(),
                    self.pinned.contains(&path),
                    Some(&path) == self.active.as_ref(),
                ));
            }
        }
        for mut tab in self.tabs {
            let path = tab.disk.as_ref().map(|d| d.path.clone());
            if let Some(key) = tab.draft {
                let read = || {
                    let root = root.ok_or_else(|| io::Error::other("Missing recovery folder"))?;
                    let text = std::fs::read_to_string(draft_path(root, key))?;
                    if files::hash(&text) != key {
                        return Err(io::Error::other("Damaged recovery copy"));
                    }
                    Ok(text)
                };
                match read() {
                    Ok(text) => {
                        let problem = tab.disk.clone().and_then(|disk| {
                            let probe = Probe {
                                stamp: Stamp { id: 0, revision: 0 },
                                disk: disk.clone(),
                            };
                            match probe.read() {
                                Observation::Problem(reason) => Some(reason),
                                Observation::Updated(f) if f.text == text => {
                                    tab.saved = key;
                                    tab.draft = None;
                                    tab.disk = Some(f.disk);
                                    None
                                }
                                Observation::Updated(_) => Some(External::Changed),
                                Observation::Unchanged => None,
                            }
                        });
                        if tab.draft.is_some() {
                            result.recovered += 1;
                        }
                        result.add(tab, text, problem);
                        continue;
                    }
                    Err(e) => result
                        .errors
                        .push(format!("Recovery copy unavailable · {e}")),
                }
            }
            if let Some(path) = path {
                match files::open(&path) {
                    Ok(file) => {
                        tab.disk = Some(file.disk);
                        tab.draft = None;
                        result.add(tab, file.text, None);
                    }
                    Err(e) => result.errors.push(format!("{} · {e}", path.display())),
                }
            } else if tab.draft.is_none() {
                result.add(tab, String::new(), None);
            }
        }
        if let Some(path) = initial {
            paths.push((path, false, true));
        }
        for (path, pinned, active) in paths {
            if let Some(i) = result.files.iter().position(|(t, _, _)| {
                t.disk
                    .as_ref()
                    .is_some_and(|d| d.path == path || files::same(&d.path, &path).unwrap_or(false))
            }) {
                if active {
                    result.active = i;
                }
                continue;
            }
            match files::open(&path) {
                Ok(file) => result.add(
                    Tab {
                        disk: Some(file.disk),
                        active,
                        pinned,
                        ..Default::default()
                    },
                    file.text,
                    None,
                ),
                Err(e) => result.errors.push(format!("{} · {e}", path.display())),
            }
        }
        result
    }
}
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub disk: Option<Disk>,
    draft: Option<Hash>,
    saved: Hash,
    active: bool,
    pinned: bool,
    position: Position,
}
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub selection: std::ops::Range<usize>,
    pub x: i32,
    pub y: i32,
    pub block: usize,
    pub offset: i32,
}
pub fn draft_path(root: &Path, key: Hash) -> PathBuf {
    use std::fmt::Write;
    let mut name = String::with_capacity(64);
    for b in key {
        write!(&mut name, "{b:02x}").unwrap();
    }
    root.join("recovery").join(name)
}
/// Preserve an unreadable manifest and isolate its drafts from future orphan scans.
/// Called before the first replacement, while the profile lock is held.
pub fn archive_invalid_session(root: &Path) -> io::Result<Option<PathBuf>> {
    use std::fs;
    let manifest = root.join("session.json");
    let bytes = match fs::read(&manifest) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if serde_json::from_slice::<Session>(&bytes).is_ok() {
        return Ok(None);
    }
    let archive = tempfile::Builder::new()
        .prefix("damaged-session-")
        .tempdir_in(root)?;
    let mut backup = fs::File::create(archive.path().join("session.json"))?;
    std::io::Write::write_all(&mut backup, &bytes)?;
    backup.sync_all()?;
    // Never let TempDir cleanup own the only copy of user documents.
    let archive = archive.keep();
    let recovery = root.join("recovery");
    match fs::symlink_metadata(&recovery) {
        Ok(meta) if meta.is_dir() => fs::rename(recovery, archive.join("recovery"))?,
        Ok(_) => return Err(io::Error::other("Unexpected recovery directory type")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(Some(archive))
}

/// Run once after committing the first checkpoint for a readable profile.
/// A crash can strand a newer copy just before the manifest is replaced.
pub fn clean_orphan_drafts(root: &Path) -> io::Result<usize> {
    use sha2::{Digest, Sha256};
    use std::{collections::HashSet, fs, time::Duration};

    const GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    let dir = root.join("recovery");
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    }
    // Session::load treats absence as an empty session, unsafe for deletion.
    let manifest = root.join("session.json");
    let bytes = fs::read(&manifest)?;
    let session: Session = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let active: HashSet<_> = session.drafts().map(|key| draft_path(root, key)).collect();
    let mut removed = 0;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let raw = name.as_encoded_bytes();
        if raw.len() != 64
            || !raw.iter().all(u8::is_ascii_hexdigit)
            || active.contains(&path)
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        let modified = entry.metadata()?.modified()?;
        if modified.elapsed().unwrap_or_default() < GRACE {
            continue;
        }
        let mut digest = Sha256::new();
        io::copy(&mut fs::File::open(&path)?, &mut digest)?;
        if draft_path(root, digest.finalize().into()) != path {
            continue;
        }
        // Another instance may have published a new session during the scan.
        if fs::read(&manifest)? != bytes {
            break;
        }
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_file() && meta.modified()? == modified {
            fs::remove_file(path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn store_draft<'a>(
    root: &Path,
    key: Hash,
    chunks: impl Iterator<Item = &'a str>,
) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let path = draft_path(root, key);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    let mut hash = Sha256::new();
    {
        let mut out = std::io::BufWriter::new(&mut tmp);
        for chunk in chunks {
            hash.update(chunk.as_bytes());
            out.write_all(chunk.as_bytes())?;
        }
        out.flush()?;
    }
    if Hash::from(hash.finalize()) != key {
        return Err(io::Error::other("Text changed during checkpoint"));
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
impl Restore {
    fn add(&mut self, tab: Tab, text: String, problem: Option<External>) {
        if tab.active {
            self.active = self.files.len();
        }
        self.files.push((tab, text, problem));
    }
    pub fn install<T>(
        self,
        tabs: &mut Tabs<T>,
        origin: Stamp,
        mut view: impl FnMut(&str) -> T,
    ) -> Vec<String> {
        self.install_with(tabs, origin, |s, _| view(s))
    }
    pub fn install_with<T>(
        self,
        tabs: &mut Tabs<T>,
        origin: Stamp,
        mut view: impl FnMut(&str, Position) -> T,
    ) -> Vec<String> {
        if self.files.is_empty() {
            return self.errors;
        }
        let pristine = tabs.docs.len() == 1
            && tabs.valid(origin)
            && tabs.current().disk.is_none()
            && !tabs.current().pinned
            && !tabs.current().dirty();
        let mut selected = tabs.active;
        if pristine {
            tabs.docs.clear();
        }
        for (idx, (tab, text, external)) in self.files.into_iter().enumerate() {
            tabs.push(view(&text, tab.position), tab.disk, &text);
            let d = tabs.docs.last_mut().unwrap();
            if tab.draft.is_some() {
                d.saved = tab.saved;
                d.external = external;
                d.stamp.revision += 1;
            }
            if tab.pinned {
                tabs.pin(tabs.active);
            }
            if pristine && idx == self.active {
                selected = tabs.active;
            }
        }
        tabs.active = selected;
        self.errors
    }
}
