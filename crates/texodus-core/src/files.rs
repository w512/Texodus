use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub type Hash = [u8; 32];
pub fn hash(data: impl AsRef<[u8]>) -> Hash {
    Sha256::digest(data).into()
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Format {
    pub bom: bool,
    pub crlf: bool,
}
pub fn normalize(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_owned();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}
impl Format {
    pub fn decode(bytes: &[u8]) -> io::Result<(Self, String)> {
        let bom = bytes.starts_with(b"\xef\xbb\xbf");
        let s = std::str::from_utf8(&bytes[if bom { 3 } else { 0 }..]).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8: {e}"))
        })?;
        let crlf = s
            .find(['\r', '\n'])
            .is_some_and(|i| s[i..].starts_with("\r\n"));
        Ok((Self { bom, crlf }, normalize(s)))
    }
    pub fn encode(self, text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        if self.bom {
            out.extend(b"\xef\xbb\xbf")
        }
        let text = if text.contains('\r') {
            std::borrow::Cow::Owned(normalize(text))
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        if self.crlf {
            out.extend(text.replace('\n', "\r\n").bytes())
        } else {
            out.extend(text.bytes())
        }
        out
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Disk {
    pub path: PathBuf,
    pub hash: Hash,
    pub format: Format,
}
#[derive(Debug)]
pub struct Loaded {
    pub disk: Disk,
    pub text: String,
}
fn resolve(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(_) => path.canonicalize(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("Missing file name"))?;
            Ok(std::path::absolute(path)?
                .parent()
                .ok_or_else(|| io::Error::other("Missing directory"))?
                .canonicalize()?
                .join(name))
        }
        Err(e) => Err(e),
    }
}
/// Whether both paths name one file. An unreachable path matches only itself, so
/// one inaccessible document never blocks work with the others.
pub fn same(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    // Metadata is available even when the file itself cannot be opened for reading.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino())
    }
    #[cfg(not(unix))]
    same_file::is_same_file(a, b).unwrap_or(false)
}
/// A temporary file with the usual permissions of a new file, limited by umask.
#[cfg(unix)]
pub(crate) fn new_file() -> tempfile::Builder<'static, 'static> {
    use std::os::unix::fs::PermissionsExt;
    let mut builder = tempfile::Builder::new();
    builder.permissions(fs::Permissions::from_mode(0o666));
    builder
}
/// Windows gives a new file the permissions of its folder.
#[cfg(not(unix))]
pub(crate) fn new_file() -> tempfile::Builder<'static, 'static> {
    tempfile::Builder::new()
}
pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    if !path.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    fs::read(path)
}
pub fn open(path: &Path) -> io::Result<Loaded> {
    let path = path.canonicalize()?;
    let bytes = read(&path)?;
    decode(path, &bytes, hash(&bytes))
}
pub(crate) fn decode(path: PathBuf, bytes: &[u8], hash: Hash) -> io::Result<Loaded> {
    let (format, text) = Format::decode(bytes)?;
    Ok(Loaded {
        disk: Disk { path, format, hash },
        text,
    })
}

#[derive(Debug)]
pub enum Outcome {
    Written(Disk),
    Conflict { path: PathBuf, actual: Option<Hash> },
}

#[derive(Clone)]
pub struct WriteRequest {
    pub path: PathBuf,
    pub format: Format,
    pub text: String,
    pub expected: Option<Hash>,
    pub occupied: Vec<PathBuf>,
}
impl WriteRequest {
    pub fn save(&self) -> io::Result<Outcome> {
        self.save_bytes(&self.format.encode(&self.text))
    }
    pub fn save_bytes(&self, data: &[u8]) -> io::Result<Outcome> {
        self.commit(
            data,
            |tmp, bytes| tmp.write_all(bytes),
            crate::metadata::publish,
        )
    }

    fn commit(
        &self,
        bytes: &[u8],
        write: impl FnOnce(&mut NamedTempFile, &[u8]) -> io::Result<()>,
        replace: impl FnOnce(NamedTempFile, &Path, bool) -> io::Result<()>,
    ) -> io::Result<Outcome> {
        let path = resolve(&self.path)?;
        for p in &self.occupied {
            if same(p, &path) {
                return Err(io::Error::other("File is open in another tab"));
            }
        }
        // Replacements stay private until the original permissions are copied.
        let builder = if self.expected.is_none() {
            new_file()
        } else {
            tempfile::Builder::new()
        };
        let mut tmp = builder.tempfile_in(
            path.parent()
                .ok_or_else(|| io::Error::other("Missing parent"))?,
        )?;
        write(&mut tmp, bytes)?;
        // Perform the potentially slow sync before the final content check.
        if self.expected.is_some() && path == self.path {
            match crate::metadata::stage(&path, tmp.as_file()) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok(Outcome::Conflict { path, actual: None });
                }
                Err(e) => return Err(e),
            }
        }
        tmp.as_file().sync_all()?;
        let actual = match read(&path) {
            Ok(data) => Some(hash(data)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if actual != self.expected || path != self.path && self.expected.is_some() {
            return Ok(Outcome::Conflict { path, actual });
        }
        replace(tmp, &path, actual.is_some())?;
        Ok(Outcome::Written(Disk {
            path,
            format: self.format,
            hash: hash(bytes),
        }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_before_or_during_replace() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("Тест 1.md");
        fs::write(&p, "old").unwrap();
        let req = WriteRequest {
            path: p.canonicalize().unwrap(),
            format: Format::default(),
            expected: Some(hash("old")),
            occupied: vec![],
            text: "new".into(),
        };
        let fail = || Err(io::Error::other("injected"));
        assert!(
            req.commit(b"new", |_, _| fail(), |_, _, _| panic!())
                .is_err()
        );
        assert!(
            req.commit(b"new", |f, b| f.write_all(b), |_, _, _| fail())
                .is_err()
        );
        assert_eq!(fs::read(&p).unwrap(), b"old");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
