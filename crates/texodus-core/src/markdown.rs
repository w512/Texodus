use regex::Regex;
use std::{collections::HashSet, ops::Range, sync::LazyLock};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    CodeBlock,
    Link,
    Image,
    Table,
    Rule,
    Toc,
    Heading(u8),
    Bullet,
    Ordered,
    Task,
    Quote,
    Paragraph,
    Indent,
    Outdent,
}
#[derive(Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}
fn edit(range: Range<usize>, text: String, start: usize, end: usize) -> Edit {
    Edit {
        range,
        text,
        selection: start..end,
    }
}
fn boundary(s: &str, n: usize) -> bool {
    n == s.len() || s.grapheme_indices(true).any(|(i, _)| i == n)
}
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[-*+] +\[[ xX]\] +|[-*+] +|[0-9]{1,9}[.)] +|#{1,6} +)").unwrap()
});
fn context(line: &str) -> (usize, usize) {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let mut n = indent;
    while line[n..].starts_with('>') {
        n += 1;
        if line[n..].starts_with(' ') {
            n += 1
        }
    }
    (indent, n)
}
fn marker(line: &str) -> (usize, usize, &str) {
    let (indent, context) = context(line);
    let end = MARKER
        .find(&line[context..])
        .map(|m| context + m.end())
        .unwrap_or(context);
    (indent, context, &line[context..end])
}
pub fn fenced(s: &str, at: usize) -> bool {
    let mut fence = None;
    for line in s[..s.floor_char_boundary(at.min(s.len()))].lines() {
        let l = line.trim_start();
        let c = l.chars().next();
        if let Some(c @ ('\x60' | '~')) = c {
            let n = l.len() - l.trim_start_matches(c).len();
            if n >= 3 {
                match fence {
                    None => fence = Some((c, n)),
                    Some((ch, count)) if ch == c && n >= count && l[n..].trim().is_empty() => {
                        fence = None
                    }
                    _ => {}
                }
            }
        }
    }
    fence.is_some()
}
pub fn format(s: &str, r: Range<usize>, command: Format) -> Option<Edit> {
    if r.start > r.end || !boundary(s, r.start) || !boundary(s, r.end) {
        return None;
    }
    let selected = &s[r.clone()];
    let pair = match command {
        Format::Bold => Some(("**", "**", "")),
        Format::Italic => Some(("*", "*", "")),
        Format::Underline => Some(("<u>", "</u>", "")),
        Format::Strike => Some(("~~", "~~", "")),
        Format::Code => Some(("\x60", "\x60", "")),
        Format::CodeBlock => Some(("\n\x60\x60\x60\n", "\n\x60\x60\x60\n", "code")),
        Format::Link => Some(("[", "](https://)", "link text")),
        Format::Image => Some(("![", "](https://)", "image description")),
        _ => None,
    };
    if let Some((before, after, default)) = pair {
        let toggle = !matches!(command, Format::Link | Format::Image);
        let run = if before.chars().all(|c| before.starts_with(c)) {
            before.chars().next()
        } else {
            None
        };
        if toggle
            && selected.len() >= before.len() + after.len()
            && selected.starts_with(before)
            && selected.ends_with(after)
            && !run.is_some_and(|c| selected[before.len()..].starts_with(c))
        {
            let inner = selected[before.len()..selected.len() - after.len()].to_owned();
            let end = r.start + inner.len();
            return Some(edit(r.clone(), inner, r.start, end));
        }
        if toggle
            && r.start >= before.len()
            && s[..r.start].ends_with(before)
            && s[r.end..].starts_with(after)
            && !run.is_some_and(|c| s[..r.start - before.len()].ends_with(c))
        {
            let start = r.start - before.len();
            return Some(edit(
                start..r.end + after.len(),
                selected.into(),
                start,
                start + selected.len(),
            ));
        }
        let body = if selected.is_empty() {
            default
        } else {
            selected
        };
        let start = r.start + before.len();
        return Some(edit(
            r,
            format!("{before}{body}{after}"),
            start,
            start + body.len(),
        ));
    }
    let snippet = match command {
        Format::Table => Some(format!(
            "\n| Column 1 | Column 2 |\n| --- | --- |\n| Text | Text |\n{selected}"
        )),
        Format::Rule => Some(format!("\n\n---\n\n{selected}")),
        Format::Toc => {
            let toc = table_of_contents(s);
            if toc.is_empty() {
                return None;
            }
            Some(format!("\n\n{toc}\n\n"))
        }
        _ => None,
    };
    if let Some(text) = snippet {
        let end = r.start + text.len();
        return Some(edit(r, text, end, end));
    }
    let start = s[..r.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let last = if r.end > r.start && s[..r.end].ends_with('\n') {
        r.end - 1
    } else {
        r.end
    };
    let end = s[last..].find('\n').map(|i| last + i).unwrap_or(s.len());
    let lines = s[start..end].split('\n').collect::<Vec<_>>();
    let applied = |line: &str| {
        let (_, ctx, m) = marker(line);
        match command {
            Format::Heading(n) => m == format!("{} ", "#".repeat(n as usize)),
            Format::Bullet => ["- ", "* ", "+ "].contains(&m),
            Format::Ordered => m.chars().next().is_some_and(|c| c.is_ascii_digit()),
            Format::Task => m.contains("["),
            Format::Quote => ctx > context(line).0,
            _ => false,
        }
    };
    let mut filled = lines.iter().filter(|l| !l.trim().is_empty()).peekable();
    let removing =
        command == Format::Paragraph || filled.peek().is_some() && filled.all(|l| applied(l));
    let mut number = 0;
    let output = lines
        .iter()
        .map(|line| {
            if lines.len() > 1 && line.trim().is_empty() {
                return line.to_string();
            }
            if command == Format::Indent {
                return format!("  {line}");
            }
            if command == Format::Outdent {
                return line
                    .strip_prefix("  ")
                    .or_else(|| line.strip_prefix([' ', '\t']))
                    .unwrap_or(line)
                    .to_string();
            }
            let (indent, ctx, m) = marker(line);
            let body = &line[ctx + m.len()..];
            number += 1;
            if command == Format::Quote {
                return if removing {
                    format!("{}{}", &line[..indent], &line[ctx..])
                } else {
                    format!("{}> {}", &line[..indent], &line[indent..])
                };
            }
            let prefix = if removing {
                String::new()
            } else {
                match command {
                    Format::Heading(n) => format!("{} ", "#".repeat(n.clamp(1, 6) as usize)),
                    Format::Bullet => "- ".into(),
                    Format::Ordered => format!("{number}. "),
                    Format::Task => "- [ ] ".into(),
                    _ => String::new(),
                }
            };
            let ctx = if command == Format::Paragraph {
                indent
            } else {
                ctx
            };
            format!("{}{prefix}{body}", &line[..ctx])
        })
        .collect::<Vec<_>>()
        .join("\n");
    if output == s[start..end] {
        return None;
    }
    let selection = if r.is_empty() {
        let delta = output.len() as isize - (end - start) as isize;
        let pos = r
            .start
            .saturating_add_signed(delta)
            .clamp(start, start + output.len());
        pos..pos
    } else {
        start..start + output.len()
    };
    Some(Edit {
        range: start..end,
        text: output,
        selection,
    })
}
pub fn enter(s: &str, r: Range<usize>) -> Option<Edit> {
    if !r.is_empty() || !boundary(s, r.start) || fenced(s, r.start) {
        return None;
    }
    let start = s[..r.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before = &s[start..r.start];
    let (indent, ctx, m) = marker(before);
    let content = &before[ctx + m.len()..];
    let rest = s[r.start..].lines().next().unwrap_or("");
    if content.trim().is_empty() && !rest.trim().is_empty() {
        // The cursor is between the marker and its text. Open a line above, so that
        // a heading keeps its level and a finished task stays finished.
        let above = if m.starts_with('#') {
            Some(before[..ctx].to_string())
        } else if m.contains('[') {
            Some(format!("{}{} [ ] ", &before[..ctx], &m[..1]))
        } else {
            None
        };
        if let Some(above) = above {
            let text = format!("{above}\n{before}");
            let pos = start + text.len();
            return Some(edit(start..r.start, text, pos, pos));
        }
    } else if !m.is_empty() && content.trim().is_empty() {
        let text = before[..ctx].to_string();
        let pos = start + text.len();
        return Some(edit(start..r.start, text, pos, pos));
    }
    let mut prefix = before[..ctx].to_string();
    if !m.is_empty() {
        if m.contains('[') {
            prefix.push_str("- [ ] ")
        } else if m.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            let digits = m
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>();
            let n = digits.parse::<u64>().ok()?.checked_add(1)?;
            prefix.push_str(&format!("{n}{} ", m.as_bytes()[digits.len()] as char));
        } else if m.starts_with('#') {
            prefix = before[..indent].into()
        } else {
            prefix.push_str(m)
        }
    } else if ctx > indent && content.trim().is_empty() && rest.trim().is_empty() {
        let text = before[..indent].to_string();
        let pos = start + text.len();
        return Some(edit(start..r.start, text, pos, pos));
    }
    if prefix.is_empty() {
        return None;
    }
    let text = format!("\n{prefix}");
    let pos = r.start + text.len();
    Some(edit(r, text, pos, pos))
}
pub fn pair(
    before: Option<char>,
    after: Option<char>,
    selected: &str,
    key: char,
) -> Option<(String, usize, usize, bool)> {
    if selected.is_empty() && Some(key) == after && ")]}'\"".contains(key) {
        return Some((String::new(), key.len_utf8(), key.len_utf8(), true));
    }
    let close = match key {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '\'' => '\'',
        _ => return None,
    };
    if selected.is_empty()
        && ((key == '\'' || key == '"') && before.is_some_and(char::is_alphanumeric)
            || after.is_some_and(char::is_alphanumeric))
    {
        return None;
    }
    Some((
        format!("{key}{selected}{close}"),
        key.len_utf8(),
        key.len_utf8() + selected.len(),
        false,
    ))
}
pub fn table_of_contents(s: &str) -> String {
    let headings = crate::outline::Index::build(s).headings;
    let base = headings.iter().map(|h| h.level).min().unwrap_or(1);
    headings
        .into_iter()
        .map(|h| {
            format!(
                "{}- [{}](#{})",
                "  ".repeat(h.level - base),
                h.label.replace('[', r"\[").replace(']', r"\]"),
                h.slug
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn slug(label: &str, used: &mut HashSet<String>) -> String {
    let base = label
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect::<String>()
        .to_lowercase();
    let base = if base.is_empty() {
        "section".into()
    } else {
        base
    };
    let mut result = base.clone();
    let mut n = 1;
    while !used.insert(result.clone()) {
        result = format!("{base}-{n}");
        n += 1;
    }
    result
}
#[derive(Debug, PartialEq, Eq)]
pub struct Color {
    pub range: Range<usize>,
    pub literal: String,
    pub rgba: u32,
}
pub fn colors(s: &str) -> Vec<Color> {
    static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)#[0-9a-f]{3,8}\b").unwrap());
    HEX.find_iter(s)
        .filter_map(|m| {
            let raw = &m.as_str()[1..];
            let expanded = match raw.len() {
                3 | 4 => raw.chars().flat_map(|c| [c, c]).collect::<String>(),
                6 | 8 => raw.into(),
                _ => return None,
            };
            let rgba = u32::from_str_radix(&expanded, 16).ok()?;
            Some(Color {
                range: m.range(),
                literal: m.as_str().into(),
                rgba: if expanded.len() == 6 {
                    (rgba << 8) | 255
                } else {
                    rgba
                },
            })
        })
        .take(10000)
        .collect()
}
/// Visible text for preview search, using the same Markdown parser as the widget.
pub fn visible_text(s: &str) -> String {
    fn walk(node: &::markdown::mdast::Node, out: &mut String) {
        use ::markdown::mdast::Node;
        match node {
            Node::Text(n) => out.push_str(&n.value),
            Node::InlineCode(n) => out.push_str(&n.value),
            Node::Code(n) => out.push_str(&n.value),
            Node::Image(n) => out.push_str(&n.alt),
            Node::Break(_) => out.push('\n'),
            _ => {
                if let Some(children) = node.children() {
                    for child in children {
                        walk(child, out);
                    }
                    if matches!(
                        node,
                        Node::Paragraph(_)
                            | Node::Heading(_)
                            | Node::TableCell(_)
                            | Node::ListItem(_)
                    ) {
                        out.push('\n');
                    }
                }
            }
        }
    }
    let Ok(node) = ::markdown::to_mdast(s, &::markdown::ParseOptions::gfm()) else {
        return s.into();
    };
    let mut out = String::new();
    walk(&node, &mut out);
    out
}
pub fn decode_anchor(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .to_string()
}
