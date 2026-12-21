use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub fn byte_at_utf16(s: &str, n: usize) -> Option<usize> {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units == n {
            return Some(i);
        }
        units += c.len_utf16();
        if units > n {
            return None;
        }
    }
    (units == n).then_some(s.len())
}
pub fn coordinates(s: &str, byte: usize) -> Option<(usize, usize)> {
    let prefix = s.get(..byte)?;
    let line = prefix.bytes().filter(|&b| b == b'\n').count();
    let col = prefix.rsplit('\n').next()?.chars().count();
    Some((line, col))
}
pub struct Edit {
    pub replacement: String,
    pub caret: (usize, usize),
}
pub fn wrap(s: &str, selection: Range<usize>, marker: &str) -> Option<Edit> {
    let a = byte_at_utf16(s, selection.start)?;
    let b = byte_at_utf16(s, selection.end)?;
    let boundary = |i| i == s.len() || s.grapheme_indices(true).any(|(j, _)| i == j);
    if !boundary(a) || !boundary(b) {
        return None;
    }
    let body = s.get(a..b)?;
    let mut caret = coordinates(s, b)?;
    if body.is_empty() {
        caret.1 += marker.chars().count()
    } else {
        caret.1 += marker.chars().count() * if body.contains('\n') { 1 } else { 2 }
    }
    Some(Edit {
        replacement: format!("{marker}{body}{marker}"),
        caret,
    })
}
