//! Guard a background read against edits, Save As, and newer writes to the same path.
use crate::{
    Document, Stamp,
    files::{self, Disk, Loaded},
};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum External {
    Changed,
    Missing,
    Unreadable,
    Redirected,
}
impl External {
    pub fn message(self) -> &'static str {
        match self {
            Self::Changed => "Changed on disk. Your edits are still here.",
            Self::Missing => "File removed or moved. Save a copy to keep this text.",
            Self::Unreadable => "Cannot read this file as UTF-8. Local text retained.",
            Self::Redirected => "The file now points to a different location.",
        }
    }
}
#[derive(Clone)]
pub struct Probe {
    pub stamp: Stamp,
    pub disk: Disk,
}
pub enum Observation {
    Unchanged,
    Problem(External),
    Updated(Loaded),
}
impl Probe {
    pub fn read(&self) -> Observation {
        self.observe(false)
    }
    pub fn reload(&self) -> Observation {
        self.observe(true)
    }
    fn observe(&self, force: bool) -> Observation {
        let load = || -> io::Result<Observation> {
            let path = self.disk.path.canonicalize()?;
            if self.disk.path != path {
                return Ok(Observation::Problem(External::Redirected));
            }
            let bytes = files::read(&path)?;
            let digest = files::hash(&bytes);
            if !force && digest == self.disk.hash {
                return Ok(Observation::Unchanged);
            }
            files::decode(path, &bytes, digest).map(Observation::Updated)
        };
        match load() {
            Ok(event) => event,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Observation::Problem(External::Missing)
            }
            Err(_) => Observation::Problem(External::Unreadable),
        }
    }
}
impl<T> Document<T> {
    pub fn probe(&self) -> Option<Probe> {
        Some(Probe {
            stamp: self.stamp,
            disk: self.disk.clone()?,
        })
    }
    pub fn accepts(&self, p: &Probe) -> bool {
        self.stamp == p.stamp
            && self
                .disk
                .as_ref()
                .is_some_and(|d| d.path == p.disk.path && d.hash == p.disk.hash)
    }
    pub fn unsaved(&self) -> bool {
        self.dirty() || self.external.is_some()
    }
    pub fn can_auto_save(&self) -> bool {
        self.disk.is_some() && self.dirty() && self.external.is_none() && self.save_error.is_none()
    }
    /// Only call after accepts(). The caller installs a returned snapshot into the editor.
    pub fn reconcile(
        &mut self,
        probe: &Probe,
        event: Observation,
        explicit: bool,
    ) -> Option<String> {
        if !self.accepts(probe) {
            return None;
        }
        match event {
            Observation::Unchanged => self.external = None,
            Observation::Problem(reason) => self.external = Some(reason),
            Observation::Updated(_) if !explicit && self.dirty() => {
                self.external = Some(External::Changed)
            }
            Observation::Updated(file) => {
                self.change(&file.text);
                self.saved_revision = self.stamp.revision;
                self.saved = self.current;
                self.disk = Some(file.disk);
                self.external = None;
                self.save_error = None;
                return Some(file.text);
            }
        }
        None
    }
}
