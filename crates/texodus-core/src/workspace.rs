//! Workspace paths and non-overwriting filesystem operations.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub root: Option<PathBuf>,
    pub expanded: Vec<PathBuf>,
    pub selected: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
}
impl Workspace {
    pub fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(40);
    }
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let map = |p: &mut PathBuf| {
            if let Ok(suffix) = p.strip_prefix(from) {
                *p = if suffix.as_os_str().is_empty() {
                    to.to_owned()
                } else {
                    to.join(suffix)
                }
            }
        };
        if let Some(p) = &mut self.root {
            map(p)
        }
        if let Some(p) = &mut self.selected {
            map(p)
        }
        for p in self.expanded.iter_mut().chain(&mut self.recent) {
            map(p)
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowList {
    pub slots: Vec<u64>,
    pub next: u64,
}
impl WindowList {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn store(&self, path: &Path) -> io::Result<()> {
        crate::settings::store_json(self, path)
    }
}
pub fn supported(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        ["md", "markdown", "txt", "mdown", "mkd"]
            .iter()
            .any(|e| s.eq_ignore_ascii_case(e))
    })
}
fn hidden(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}
/// Folders of generated or third-party files.
fn bulky(name: &OsStr) -> bool {
    ["node_modules", "target", "vendor"]
        .iter()
        .any(|n| name == *n)
}
/// Whether a changed path can affect the file tree or the preview. Builds and version
/// control write constantly to folders that are not shown.
pub fn relevant(root: &Path, expanded: &HashSet<PathBuf>, path: &Path) -> bool {
    let Ok(inside) = path.strip_prefix(root) else {
        return true;
    };
    if inside.iter().any(hidden) {
        return false;
    }
    path.parent().is_some_and(|p| expanded.contains(p))
        || !inside.parent().is_some_and(|p| p.iter().any(bulky))
}
pub struct Index {
    pub paths: Vec<PathBuf>,
    pub limited: bool,
    pub skipped: usize,
}
pub fn index(root: &Path) -> io::Result<Index> {
    let root = root.canonicalize()?;
    let mut pending = vec![(root, 0)];
    let mut result = Index {
        paths: vec![],
        limited: false,
        skipped: 0,
    };
    let mut visited = 0;
    while let Some((folder, depth)) = pending.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(it) => it,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => {
                result.skipped += 1;
                continue;
            }
        };
        for entry in entries {
            visited += 1;
            if visited > 50000 {
                result.limited = true;
                pending.clear();
                break;
            }
            let entry = match entry {
                Ok(e) => e,
                Err(_) => {
                    result.skipped += 1;
                    continue;
                }
            };
            let path = entry.path();
            let name = entry.file_name();
            if hidden(&name) || bulky(&name) {
                continue;
            }
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => {
                    result.skipped += 1;
                    continue;
                }
            };
            if kind.is_dir() {
                if depth < 64 {
                    pending.push((path, depth + 1))
                } else {
                    result.limited = true
                }
            } else if kind.is_file() && supported(&path) {
                result.paths.push(path)
            }
            if result.paths.len() + pending.len() >= 50000 {
                result.limited = true;
                pending.clear();
                break;
            }
        }
    }
    result.paths.sort();
    Ok(result)
}
pub fn child(parent: &Path, name: &str) -> io::Result<PathBuf> {
    if name.trim().is_empty() || name.contains(['/', '\\', '\0']) || name == "." || name == ".." {
        return Err(io::Error::other("Enter a single file or folder name"));
    }
    Ok(parent.canonicalize()?.join(name))
}
pub fn create(parent: &Path, name: &str, folder: bool) -> io::Result<PathBuf> {
    let path = child(parent, name)?;
    if folder {
        fs::create_dir(&path)?
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .sync_all()?
    }
    Ok(path)
}
/// On a case-insensitive disk the new spelling already "exists": it is the file itself.
fn changes_only_case(from: &Path, to: &Path) -> io::Result<bool> {
    let (Some(old), Some(new), Some(parent)) = (from.file_name(), to.file_name(), to.parent())
    else {
        return Ok(false);
    };
    if from.parent() != Some(parent)
        || old.to_string_lossy().to_lowercase() != new.to_string_lossy().to_lowercase()
        || !crate::files::same(from, to)
    {
        return Ok(false);
    }
    // A separate entry with this exact name can only be another hard link.
    for entry in fs::read_dir(parent)? {
        if entry?.file_name() == new {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::other("Moving symbolic links is not supported"));
    }
    if from == to {
        return Ok(());
    }
    let recased = changes_only_case(from, to)?;
    if !recased && fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Destination already exists",
        ));
    }
    if meta.is_dir()
        && to
            .parent()
            .ok_or_else(|| io::Error::other("Missing destination"))?
            .canonicalize()?
            .starts_with(from.canonicalize()?)
    {
        return Err(io::Error::other("Cannot move a folder into itself"));
    }
    if recased {
        // The destination is the same directory entry, so nothing can be replaced.
        return fs::rename(from, to);
    }
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let a = CString::new(from.as_os_str().as_bytes())?;
        let b = CString::new(to.as_os_str().as_bytes())?;
        if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let a = CString::new(from.as_os_str().as_bytes())?;
        let b = CString::new(to.as_os_str().as_bytes())?;
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fs::rename(from, to)?;
    Ok(())
}
pub fn file_url(s: &str) -> Option<PathBuf> {
    url::Url::parse(s).ok()?.to_file_path().ok()
}
pub fn rank(path: &str, query: &str) -> Option<u8> {
    let p = path.to_lowercase();
    let q = query.trim().to_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    if q.is_empty() || name == q {
        return Some(0);
    }
    if name.starts_with(&q) {
        return Some(1);
    }
    if name.contains(&q) {
        return Some(2);
    }
    let mut filename_chars = name.chars();
    if q.chars().all(|c| filename_chars.any(|x| x == c)) {
        return Some(3);
    }
    if q.split_whitespace().all(|w| p.contains(w)) {
        return Some(4);
    }
    let mut chars = p.chars();
    q.chars().all(|c| chars.any(|x| x == c)).then_some(5)
}
pub fn recycle(path: &Path) -> io::Result<()> {
    fs::symlink_metadata(path)?;
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::default();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete(path).map_err(io::Error::other)
    }
    #[cfg(not(target_os = "macos"))]
    trash::delete(path).map_err(io::Error::other)
}
