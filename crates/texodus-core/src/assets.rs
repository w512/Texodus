//! Store images beside a document and link to them.
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use std::{
    fs,
    io::{self, Write},
    path::{Component, Path},
};

/// Escape characters with a meaning in Markdown links or URLs. Letters of any
/// alphabet stay readable.
fn escape(name: &str) -> String {
    let mut url = String::new();
    for c in name.chars() {
        if c.is_whitespace() || c.is_control() || r##""#%()<>?[\]"##.contains(c) {
            url.extend(percent_encode(
                c.encode_utf8(&mut [0; 4]).as_bytes(),
                NON_ALPHANUMERIC,
            ));
        } else {
            url.push(c);
        }
    }
    url
}

pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        [
            "png", "jpg", "jpeg", "gif", "svg", "webp", "bmp", "tif", "tiff",
        ]
        .iter()
        .any(|e| s.eq_ignore_ascii_case(e))
    })
}
pub fn markdown(alt: &str, url: &str) -> String {
    let mut text = String::from("![");
    for c in alt.chars() {
        if matches!(c, '[' | ']' | '\\') {
            text.push('\\');
        }
        text.push(c);
    }
    text + "](" + url + ")"
}
/// The URL of an image that already lies in the document's folder or below it.
pub fn nearby(document: &Path, file: &Path) -> Option<String> {
    let folder = document.parent()?.canonicalize().ok()?;
    let file = file.canonicalize().ok()?;
    let mut parts = vec![];
    for part in file.strip_prefix(folder).ok()?.components() {
        let Component::Normal(name) = part else {
            return None;
        };
        let name = name.to_str()?;
        // The preview rejects these characters.
        if name.contains([':', '\\']) {
            return None;
        }
        parts.push(escape(name));
    }
    Some(parts.join("/"))
}
fn file_stem(name: &str) -> String {
    let mut stem = String::new();
    for c in name.trim().trim_matches('.').chars() {
        let c = if c.is_whitespace() || c.is_control() || r#"/\:*?"<>|"#.contains(c) {
            '-'
        } else {
            c
        };
        if stem.len() + c.len_utf8() > 120 {
            break;
        }
        stem.push(c);
    }
    if stem.is_empty() {
        "image".into()
    } else {
        stem
    }
}
/// Write an image to `folder` beside the document without replacing any file, and return
/// its URL. The same image under the same name is reused.
pub fn store(
    document: &Path,
    folder: &str,
    name: &str,
    extension: &str,
    bytes: &[u8],
) -> io::Result<String> {
    let dir = document
        .parent()
        .ok_or_else(|| io::Error::other("Missing document folder"))?
        .join(folder);
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ if !dir.is_dir() => {
            return Err(io::Error::other(format!("“{folder}” is not a folder")));
        }
        _ => {}
    }
    let stem = file_stem(name);
    let mut tmp = crate::files::new_file().tempfile_in(&dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem}-{n}.{extension}")
        };
        let path = dir.join(&name);
        let reused = path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
            && fs::read(&path).is_ok_and(|data| data == bytes);
        if !reused {
            match tmp.persist_noclobber(&path) {
                Ok(_) => {}
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                    tmp = e.file;
                    continue;
                }
                Err(e) => return Err(e.error),
            }
        }
        return Ok(format!("{}/{}", escape(folder), escape(&name)));
    }
    unreachable!()
}
