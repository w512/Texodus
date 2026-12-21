use percent_encoding::percent_decode_str;
use std::path::{Path, PathBuf};
use url::Url;

pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 40_000_000;
pub fn dimensions_ok(w: u32, h: u32) -> bool {
    w != 0 && h != 0 && u64::from(w) * u64::from(h) <= MAX_PIXELS
}
pub fn link(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then(|| url.to_string())
}
pub fn image_path(file: Option<&Path>, raw: &str) -> Result<PathBuf, &'static str> {
    let path = percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| "Invalid image path")?;
    if path.contains([':', '\\', '\0']) || path.starts_with('/') {
        return Err("Only relative local images are supported");
    }
    let path = Path::new(path.as_ref());
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpeg" | "jpg" | "svg") {
        return Err("Only PNG, JPEG and SVG are supported");
    }
    Ok(file
        .and_then(Path::parent)
        .ok_or("Save the document before loading images")?
        .join(path))
}

pub use crate::document::{Block, Extra, Preview, parse};
