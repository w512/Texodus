pub mod assets;
pub mod document;
pub mod export;
pub mod files;
pub mod handoff;
pub mod markdown;
mod metadata;
pub mod outline;
pub mod preview;
pub mod project_search;
pub mod search;
pub mod session;
pub mod settings;
pub mod sync;
pub mod text;
pub mod workspace;

use files::{Disk, Hash, Loaded, WriteRequest, hash};
use std::path::PathBuf;

pub type Id = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub id: Id,
    pub revision: u64,
}
pub struct Document<T> {
    pub stamp: Stamp,
    pub disk: Option<Disk>,
    pub pinned: bool,
    pub external: Option<sync::External>,
    pub save_error: Option<String>,
    saved: Hash,
    saved_revision: u64,
    current: Hash,
    pub view: T,
}
impl<T> Document<T> {
    pub fn dirty(&self) -> bool {
        self.current != self.saved
    }
    pub fn change(&mut self, text: &str) {
        self.change_chunks([text])
    }
    pub fn change_chunks<'a>(&mut self, chunks: impl IntoIterator<Item = &'a str>) {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for part in chunks {
            digest.update(part.as_bytes())
        }
        self.current = digest.finalize().into();
        self.stamp.revision += 1;
    }
    pub fn title(&self) -> String {
        self.disk
            .as_ref()
            .and_then(|d| d.path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("Untitled {}", self.stamp.id))
    }
}
#[derive(Clone, Debug)]
pub struct ClosedTab {
    pub path: PathBuf,
    index: usize,
    pinned: bool,
}
pub struct Tabs<T> {
    pub docs: Vec<Document<T>>,
    pub active: Id,
    next: Id,
    closed: Vec<ClosedTab>,
}
impl<T> Tabs<T> {
    pub fn new(view: T) -> Self {
        let mut tabs = Self {
            docs: vec![],
            active: 0,
            next: 1,
            closed: vec![],
        };
        tabs.push(view, None, "");
        tabs
    }
    fn push(&mut self, view: T, disk: Option<Disk>, text: &str) {
        self.active = self.next;
        self.next += 1;
        let saved = hash(text);
        self.docs.push(Document {
            stamp: Stamp {
                id: self.active,
                revision: 0,
            },
            disk,
            pinned: false,
            external: None,
            save_error: None,
            saved,
            current: saved,
            saved_revision: 0,
            view,
        });
    }
    pub fn blank(&mut self, view: T) {
        self.push(view, None, "")
    }
    pub fn get(&self, id: Id) -> Option<&Document<T>> {
        self.docs.iter().find(|d| d.stamp.id == id)
    }
    pub fn get_mut(&mut self, id: Id) -> Option<&mut Document<T>> {
        self.docs.iter_mut().find(|d| d.stamp.id == id)
    }
    pub fn current(&self) -> &Document<T> {
        self.get(self.active).unwrap()
    }
    pub fn valid(&self, s: Stamp) -> bool {
        self.get(s.id).is_some_and(|d| d.stamp == s)
    }
    pub fn paths(&self) -> Vec<(Id, PathBuf)> {
        self.docs
            .iter()
            .filter_map(|d| Some((d.stamp.id, d.disk.as_ref()?.path.clone())))
            .collect()
    }
    /// Return the opened tab even when the user has since focused another tab.
    pub fn loaded(
        &mut self,
        origin: Stamp,
        file: Loaded,
        existing: Option<Id>,
        make: impl FnOnce(&str) -> T,
    ) -> Id {
        self.forget_closed(&file.disk.path);
        if let Some(id) = existing
            && self.get(id).is_some()
        {
            self.active = id;
            return id;
        }
        let unchanged = self.valid(origin) && self.active == origin.id;
        let previous = self.active;
        if unchanged
            && self.docs.len() == 1
            && !self.current().pinned
            && self.current().disk.is_none()
            && !self.current().dirty()
        {
            self.docs.clear()
        }
        self.push(make(&file.text), Some(file.disk), &file.text);
        let opened = self.active;
        if !unchanged {
            self.active = previous
        }
        opened
    }
    pub fn close(&mut self, id: Id, blank: impl FnOnce() -> T) {
        let Some(i) = self.docs.iter().position(|d| d.stamp.id == id) else {
            return;
        };
        let removed = self.docs.remove(i);
        if let Some(disk) = removed.disk {
            self.closed.retain(|c| c.path != disk.path);
            if self.closed.len() >= 24 {
                self.closed.remove(0);
            }
            self.closed.push(ClosedTab {
                path: disk.path,
                index: i,
                pinned: removed.pinned,
            });
        }
        if self.docs.is_empty() {
            self.blank(blank())
        } else if id == self.active {
            self.active = self.docs[i.min(self.docs.len() - 1)].stamp.id
        }
    }
    /// Pinned tabs always form one contiguous group at the left.
    pub fn pin(&mut self, id: Id) {
        let Some(i) = self.docs.iter().position(|d| d.stamp.id == id) else {
            return;
        };
        let mut d = self.docs.remove(i);
        d.pinned = !d.pinned;
        let boundary = self.docs.partition_point(|doc| doc.pinned);
        self.docs.insert(boundary, d);
    }
    pub fn move_tab(&mut self, id: Id, target: Id) {
        let Some(i) = self.docs.iter().position(|d| d.stamp.id == id) else {
            return;
        };
        let Some(j) = self.docs.iter().position(|d| d.stamp.id == target) else {
            return;
        };
        if i != j && self.docs[i].pinned == self.docs[j].pinned {
            let doc = self.docs.remove(i);
            self.docs.insert(j, doc);
        }
    }
    pub fn remap_closed(&mut self, from: &std::path::Path, to: Option<&std::path::Path>) {
        self.closed.retain_mut(|c| {
            if let Ok(suffix) = c.path.strip_prefix(from) {
                if let Some(to) = to {
                    c.path = if suffix.as_os_str().is_empty() {
                        to.to_owned()
                    } else {
                        to.join(suffix)
                    }
                } else {
                    return false;
                }
            }
            true
        });
    }
    pub fn recently_closed(&self) -> Option<&ClosedTab> {
        self.closed.last()
    }
    pub fn forget_closed(&mut self, path: &std::path::Path) {
        self.closed.retain(|c| c.path != path)
    }
    pub fn place_reopened(&mut self, id: Id, closed: ClosedTab) {
        let Some(i) = self.docs.iter().position(|d| d.stamp.id == id) else {
            return;
        };
        let mut doc = self.docs.remove(i);
        let boundary = self.docs.partition_point(|d| d.pinned);
        doc.pinned = closed.pinned;
        let index = if doc.pinned {
            closed.index.min(boundary)
        } else {
            closed.index.clamp(boundary, self.docs.len())
        };
        self.docs.insert(index, doc);
        self.forget_closed(&closed.path);
    }
    pub fn prepare(
        &self,
        id: Id,
        text: String,
        destination: Option<PathBuf>,
    ) -> Option<(Stamp, WriteRequest)> {
        let d = self.get(id)?;
        let disk = d.disk.as_ref();
        let expected = if destination.is_some() {
            None
        } else {
            disk.map(|f| f.hash)
        };
        let path = destination.or_else(|| Some(disk?.path.clone()))?;
        let occupied = self
            .paths()
            .into_iter()
            .filter_map(|(other, p)| (other != id).then_some(p))
            .collect();
        Some((
            d.stamp,
            WriteRequest {
                path,
                text,
                expected,
                occupied,
                format: disk.map(|f| f.format).unwrap_or_default(),
            },
        ))
    }
    pub fn saved(&mut self, stamp: Stamp, text: &str, disk: Disk) -> bool {
        let Some(d) = self.get_mut(stamp.id) else {
            return false;
        };
        if stamp.revision < d.saved_revision || stamp.revision > d.stamp.revision {
            return false;
        }
        d.saved_revision = stamp.revision;
        d.saved = hash(text);
        let path = disk.path.clone();
        d.disk = Some(disk);
        d.external = None;
        d.save_error = None;
        let clean = d.stamp.revision == stamp.revision && !d.dirty();
        self.forget_closed(&path);
        clean
    }
}
