//! Search the text of every document in a folder.
use crate::{
    files,
    search::{Options, expression},
    workspace,
};
use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 5000;
const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Characters shown before the match, and in total.
const LEAD: usize = 40;
const WIDTH: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Byte range in the normalized text of the editor.
    pub range: Range<usize>,
    /// Starts at one.
    pub line: usize,
    /// The first line of the match, shortened around it.
    pub excerpt: String,
    /// The match inside `excerpt`.
    pub mark: Range<usize>,
    /// Matched text, used to find the place again after an edit.
    pub matched: String,
}
impl Hit {
    /// Where the match is now. An edit elsewhere in the document only shifts it.
    pub fn locate(&self, text: &str) -> Option<Range<usize>> {
        if text.get(self.range.clone()) == Some(&self.matched) {
            return Some(self.range.clone());
        }
        text.match_indices(&self.matched)
            .map(|(i, _)| i)
            .min_by_key(|i| i.abs_diff(self.range.start))
            .map(|i| i..i + self.matched.len())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHits {
    pub path: PathBuf,
    pub hits: Vec<Hit>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Not all files or matches are included.
    pub limited: bool,
    /// Files and folders that could not be read as text.
    pub skipped: usize,
}

fn excerpt(line: &str, at: Range<usize>) -> (String, Range<usize>) {
    let indent = line.len() - line.trim_start().len();
    let from = line[..at.start]
        .char_indices()
        .rev()
        .nth(LEAD)
        .map_or(0, |(i, _)| i)
        .max(indent.min(at.start));
    let mut text = String::new();
    if from > indent {
        text.push('…');
    }
    let shift = text.len();
    let rest = &line[from..];
    let to = rest
        .char_indices()
        .nth(WIDTH)
        .map_or(rest.len(), |(i, _)| i);
    // Keep one row: tabs and other controls would break the layout.
    text.extend(
        rest[..to]
            .chars()
            .map(|c| if c.is_ascii_control() { ' ' } else { c }),
    );
    let end = (at.end - from).min(to);
    if to < rest.len() {
        text.push('…');
    }
    (text, at.start - from + shift..end + shift)
}
fn hits(text: &str, regex: &regex::Regex, limit: usize) -> Vec<Hit> {
    let mut result = vec![];
    let (mut line, mut counted) = (1, 0);
    for m in regex.find_iter(text) {
        // Patterns such as ^ match everywhere without selecting anything.
        if m.is_empty() {
            continue;
        }
        if result.len() == limit {
            break;
        }
        line += text[counted..m.start()].matches('\n').count();
        counted = m.start();
        let start = text[..m.start()].rfind('\n').map_or(0, |i| i + 1);
        let end = text[m.start()..]
            .find('\n')
            .map_or(text.len(), |i| m.start() + i);
        let (excerpt, mark) = excerpt(
            &text[start..end],
            m.start() - start..m.end().min(end) - start,
        );
        result.push(Hit {
            range: m.range(),
            line,
            excerpt,
            mark,
            matched: m.as_str().into(),
        });
    }
    result
}
/// `open` returns the current text of documents that are open in the editor.
/// `found` receives each file with matches and returns false to stop.
pub fn search(
    root: &Path,
    query: &str,
    options: Options,
    open: impl Fn(&Path) -> Option<String>,
    mut found: impl FnMut(Option<FileHits>) -> bool,
) -> Result<Summary, String> {
    let mut summary = Summary::default();
    if query.is_empty() {
        return Ok(summary);
    }
    let regex = expression(query, options)?;
    let index = workspace::index(root).map_err(|e| e.to_string())?;
    summary.limited = index.limited;
    summary.skipped = index.skipped;
    let mut left = LIMIT;
    for path in index.paths {
        let text = match open(&path) {
            Some(text) => text,
            None => match read(&path) {
                Ok(text) => text,
                Err(_) => {
                    summary.skipped += 1;
                    continue;
                }
            },
        };
        // One more than allowed tells a full list from a shortened one.
        let mut hits = hits(&text, &regex, left + 1);
        if hits.len() > left {
            hits.truncate(left);
            summary.limited = true;
        }
        left -= hits.len();
        let more = found((!hits.is_empty()).then_some(FileHits { path, hits }));
        if !more || left == 0 && summary.limited {
            break;
        }
    }
    Ok(summary)
}
fn read(path: &Path) -> io::Result<String> {
    if path.metadata()?.len() > MAX_BYTES {
        return Err(io::Error::other("File is too large"));
    }
    Ok(files::Format::decode(&files::read(path)?)?.1)
}
