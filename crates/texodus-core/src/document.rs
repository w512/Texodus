//! One GFM syntax tree and resource policy for native preview and export.
use crate::{
    files::{Hash, hash},
    outline::Heading,
    preview,
};
use markdown::{
    ParseOptions,
    mdast::{self, Node},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Extra {
    Link(String, String),
    Image(String, String),
    Note(String),
    InlineMath(String),
}
#[derive(Clone, Debug)]
pub struct Anchor {
    pub slug: String,
    pub byte: usize,
}
#[derive(Clone, Debug)]
pub struct Task {
    pub item: usize,
    pub marker: Range<usize>,
    pub checked: bool,
}
#[derive(Clone, Debug)]
pub struct Block {
    pub id: u64,
    pub bytes: Range<usize>,
    /// Zero-based source line where the block starts. Positions in `ast` count from it.
    pub line: usize,
    /// Source lines of the block itself.
    pub rows: usize,
    /// Lines before the first block and after this one that no other block shows: blank lines,
    /// link definitions, comments.
    pub before: usize,
    pub after: usize,
    /// Original source is retained for identity and source tools, never reparsed for rendering.
    pub source: Arc<str>,
    /// A complete top-level display equation, never an inline span or a code sample.
    pub display_math: bool,
    pub ast: Arc<Node>,
    pub text: String,
    pub extras: Vec<Extra>,
    pub tasks: Vec<Task>,
    digest: Hash,
}
#[derive(Clone, Debug)]
pub struct Preview {
    /// Sanitized full-document AST. Preview limits affect only the block projection.
    pub ast: Arc<Node>,
    pub blocks: Vec<Block>,
    pub headings: Vec<Heading>,
    pub anchors: Vec<Anchor>,
    pub limited: bool,
    pub reused: usize,
    pub source_bytes: usize,
    ordered: bool,
}
impl Default for Preview {
    fn default() -> Self {
        Self {
            ast: Arc::new(Node::Root(mdast::Root {
                children: vec![],
                position: None,
            })),
            blocks: vec![],
            headings: vec![],
            anchors: vec![],
            limited: false,
            reused: 0,
            source_bytes: 0,
            ordered: true,
        }
    }
}
impl Preview {
    pub fn anchor(&self, byte: usize) -> usize {
        if self.ordered {
            return self
                .blocks
                .partition_point(|b| b.bytes.start <= byte)
                .saturating_sub(1);
        }

        if let Some(i) = self.blocks.iter().position(|b| b.bytes.contains(&byte)) {
            return i;
        }
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.bytes.start <= byte)
            .max_by_key(|(_, b)| b.bytes.start)
            .map(|(i, _)| i)
            .unwrap_or(0)
    }
    /// Start of the block that follows the given one in the source.
    pub fn next_start(&self, ix: usize) -> Option<usize> {
        if self.ordered {
            return self.blocks.get(ix + 1).map(|b| b.bytes.start);
        }
        let start = self.blocks.get(ix)?.bytes.start;
        self.blocks
            .iter()
            .map(|b| b.bytes.start)
            .filter(|next| *next > start)
            .min()
    }
    pub fn update(source: &str, previous: &Self) -> Self {
        build(source, Some(previous), true)
    }
    /// Lightweight live view. Export always calls parse to obtain the absolute AST.
    pub fn live(source: &str, previous: &Self) -> Self {
        build(source, Some(previous), false)
    }
    pub fn anchor_byte(&self, slug: &str) -> Option<usize> {
        self.anchors.iter().find(|a| a.slug == slug).map(|a| a.byte)
    }
}
pub fn parse(source: &str) -> Preview {
    build(source, None, true)
}
pub fn plain(node: &Node) -> String {
    match node {
        Node::Text(n) => n.value.clone(),
        Node::Code(n) => n.value.clone(),
        Node::InlineCode(n) => n.value.clone(),
        Node::Html(n) => n.value.clone(),
        Node::Math(n) => n.value.clone(),
        Node::InlineMath(n) => format!("${}$", n.value),
        Node::Image(n) => n.alt.clone(),
        Node::Break(_) => "\n".into(),
        _ => node
            .children()
            .map(|children| {
                let separator = if matches!(
                    node,
                    Node::Root(_)
                        | Node::Blockquote(_)
                        | Node::List(_)
                        | Node::ListItem(_)
                        | Node::Table(_)
                        | Node::TableRow(_)
                ) {
                    "\n"
                } else {
                    ""
                };
                children
                    .iter()
                    .map(plain)
                    .collect::<Vec<_>>()
                    .join(separator)
            })
            .unwrap_or_default(),
    }
}
fn text(value: String, position: Option<markdown::unist::Position>) -> Node {
    Node::Text(mdast::Text { value, position })
}
fn code(value: String, lang: Option<String>, position: Option<markdown::unist::Position>) -> Node {
    Node::Code(mdast::Code {
        value,
        lang,
        meta: None,
        position,
    })
}
fn walk(node: &Node, f: &mut impl FnMut(&Node)) {
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        f(node);
        if let Some(children) = node.children() {
            pending.extend(children.iter().rev());
        }
    }
}
fn cap_depth(node: &mut Node, depth: usize) -> bool {
    if depth >= 64 && node.children().is_some_and(|c| !c.is_empty()) {
        let replacement = text(
            "[Nested content limit reached]".into(),
            node.position().cloned(),
        );
        let mut pending = vec![std::mem::replace(node, replacement)];
        // Destroy an overdeep input iteratively as well as traversing it iteratively.
        while let Some(mut old) = pending.pop() {
            if let Some(children) = old.children_mut() {
                pending.append(children);
            }
        }
        return true;
    }
    let mut limited = false;
    if let Some(children) = node.children_mut() {
        for child in children {
            limited |= cap_depth(child, depth + 1)
        }
    }
    limited
}

fn shift(node: &mut Node, offset: usize, line: usize) {
    // Only the GPUI block projection needs a code fallback.
    if let Node::Math(n) = node {
        *node = code(
            std::mem::take(&mut n.value),
            Some("tex".into()),
            n.position.take(),
        );
    }
    if let Some(p) = node.position_mut() {
        p.start.offset = p.start.offset.saturating_sub(offset);
        p.end.offset = p.end.offset.saturating_sub(offset);
        p.start.line = p.start.line.saturating_sub(line);
        p.end.line = p.end.line.saturating_sub(line);
    }
    if let Some(children) = node.children_mut() {
        for c in children {
            shift(c, offset, line)
        }
    }
}
fn normalized_id(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
type Definitions = HashMap<String, (String, Option<String>)>;
fn safe_link(s: &str) -> Option<String> {
    if s.starts_with('#') && s.len() > 1 {
        Some(format!("#{}", crate::markdown::decode_anchor(&s[1..])))
    } else {
        preview::link(s)
    }
}
/// Syntax policy; filesystem validation happens when loading.
pub fn local_image(s: &str) -> bool {
    preview::image_path(Some(std::path::Path::new("document.md")), s).is_ok()
}
fn sanitize(
    mut node: Node,
    definitions: &Definitions,
    notes: &mut Vec<Extra>,
    depth: usize,
) -> Node {
    if depth > 64 {
        notes.push(Extra::Note("Nested content limit reached".into()));
        return text(
            "[Nested content limit reached]".into(),
            node.position().cloned(),
        );
    }
    node = match node {
        Node::LinkReference(n) => {
            if let Some((url, title)) = definitions.get(&normalized_id(&n.identifier)) {
                Node::Link(mdast::Link {
                    children: n.children,
                    url: url.clone(),
                    title: title.clone(),
                    position: n.position,
                })
            } else {
                text(n.label.unwrap_or(n.identifier), n.position)
            }
        }
        Node::ImageReference(n) => {
            if let Some((url, title)) = definitions.get(&normalized_id(&n.identifier)) {
                Node::Image(mdast::Image {
                    alt: n.alt,
                    url: url.clone(),
                    title: title.clone(),
                    position: n.position,
                })
            } else {
                text(n.alt, n.position)
            }
        }
        other => other,
    };
    node = match node {
        Node::Link(mut n) => {
            if let Some(url) = safe_link(&n.url) {
                n.url = url;
                notes.push(Extra::Link(
                    plain(&Node::Paragraph(mdast::Paragraph {
                        children: n.children.clone(),
                        position: None,
                    })),
                    n.url.clone(),
                ));
                Node::Link(n)
            } else {
                notes.push(Extra::Note(format!("Blocked link · {}", n.url)));
                Node::Paragraph(mdast::Paragraph {
                    children: n.children,
                    position: n.position,
                })
            }
        }
        Node::Image(n) => {
            if local_image(&n.url) {
                notes.push(Extra::Image(n.alt.clone(), n.url.clone()));
                Node::Image(n)
            } else {
                notes.push(Extra::Note(format!("Blocked image · {}", n.url)));
                text(n.alt, n.position)
            }
        }
        Node::Html(n) => {
            notes.push(Extra::Note("HTML · source only".into()));
            text(n.value, n.position)
        }
        Node::Math(n) => {
            notes.push(Extra::Note("Formula · source only".into()));
            Node::Math(n)
        }
        Node::InlineMath(n) => {
            notes.push(Extra::InlineMath(n.value.clone()));
            Node::InlineMath(n)
        }
        Node::Yaml(n) => {
            notes.push(Extra::Note("YAML metadata".into()));
            code(n.value, Some("yaml".into()), n.position)
        }
        Node::Toml(n) => {
            notes.push(Extra::Note("TOML metadata".into()));
            code(n.value, Some("toml".into()), n.position)
        }
        Node::Code(n) => {
            if n.lang
                .as_deref()
                .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"))
            {
                notes.push(Extra::Note("Mermaid · source only".into()))
            }
            Node::Code(n)
        }
        other => other,
    };
    if let Some(children) = node.children_mut() {
        *children = std::mem::take(children)
            .into_iter()
            .map(|c| sanitize(c, definitions, notes, depth + 1))
            .collect();
        if matches!(
            node,
            Node::Paragraph(_)
                | Node::Heading(_)
                | Node::Strong(_)
                | Node::Emphasis(_)
                | Node::Delete(_)
                | Node::Link(_)
                | Node::TableCell(_)
        ) {
            let children = node.children_mut().unwrap();
            *children = std::mem::take(children)
                .into_iter()
                .flat_map(|c| {
                    if let Node::Paragraph(n) = c {
                        n.children
                    } else {
                        vec![c]
                    }
                })
                .collect();
        }
    }
    node
}
fn task(source: &str, n: &mdast::ListItem) -> Option<Task> {
    let checked = n.checked?;
    let item = n.position.as_ref()?.start.offset;
    let line = source.get(item..)?.split('\n').next()?;
    let at = line.find('[')?;
    let value = line.as_bytes().get(at + 1)?;
    if !matches!(value, b' ' | b'x' | b'X') || line.as_bytes().get(at + 2) != Some(&b']') {
        return None;
    }
    Some(Task {
        item,
        marker: item + at + 1..item + at + 2,
        checked,
    })
}
pub fn toggle_task(source: &str, task: &Task) -> Option<crate::markdown::Edit> {
    let current = source.get(task.marker.clone())?;
    if (task.checked && !matches!(current, "x" | "X")) || (!task.checked && current != " ") {
        return None;
    }
    Some(crate::markdown::Edit {
        range: task.marker.clone(),
        text: if task.checked { " " } else { "x" }.into(),
        selection: task.marker.end..task.marker.end,
    })
}
fn footnotes(root: &mut Node) -> Vec<Anchor> {
    let mut numbers = HashMap::<String, usize>::new();
    let mut references = HashMap::<String, Vec<usize>>::new();
    walk(root, &mut |node| {
        if let Node::FootnoteReference(n) = node {
            let id = normalized_id(&n.identifier);
            let next = numbers.len() + 1;
            numbers.entry(id.clone()).or_insert(next);
            references
                .entry(id)
                .or_default()
                .push(n.position.as_ref().map(|p| p.start.offset).unwrap_or(0));
        }
    });
    let mut anchors = vec![];
    fn convert(
        node: &mut Node,
        numbers: &HashMap<String, usize>,
        references: &HashMap<String, Vec<usize>>,
        anchors: &mut Vec<Anchor>,
    ) {
        match node {
            Node::FootnoteReference(n) => {
                let id = normalized_id(&n.identifier);
                let number = numbers.get(&id).copied().unwrap_or(1);
                let byte = n.position.as_ref().map(|p| p.start.offset).unwrap_or(0);
                let occurrence = references[&id].iter().position(|&b| b == byte).unwrap_or(0) + 1;
                anchors.push(Anchor {
                    slug: format!("texodus-fnref-{number}-{occurrence}"),
                    byte,
                });
                *node = Node::Link(mdast::Link {
                    children: vec![text(format!("[{number}]"), None)],
                    url: format!("#texodus-fn-{number}"),
                    title: None,
                    position: n.position.clone(),
                });
            }
            Node::FootnoteDefinition(n) => {
                let id = normalized_id(&n.identifier);
                if let Some(&number) = numbers.get(&id) {
                    let byte = n.position.as_ref().map(|p| p.start.offset).unwrap_or(0);
                    anchors.push(Anchor {
                        slug: format!("texodus-fn-{number}"),
                        byte,
                    });
                    let mut children = n.children.clone();
                    if let Some(Node::Paragraph(p)) = children.first_mut() {
                        p.children.insert(0, text(format!("[{number}] "), None));
                    }
                    let backlinks = references[&id]
                        .iter()
                        .enumerate()
                        .map(|(i, _)| {
                            Node::Link(mdast::Link {
                                children: vec![text(format!(" ↩{}", i + 1), None)],
                                url: format!("#texodus-fnref-{number}-{}", i + 1),
                                title: Some("Back to reference".into()),
                                position: None,
                            })
                        })
                        .collect();
                    children.push(Node::Paragraph(mdast::Paragraph {
                        children: backlinks,
                        position: None,
                    }));
                    *node = Node::Blockquote(mdast::Blockquote {
                        children,
                        position: n.position.clone(),
                    });
                }
            }
            _ => {}
        }
        if let Some(children) = node.children_mut() {
            for child in children {
                convert(child, numbers, references, anchors)
            }
        }
    }
    // Definitions appear at the end in first-reference order, regardless of source location.
    if let Some(children) = root.children_mut() {
        let mut definitions = vec![];
        children.retain(|node| {
            if let Node::FootnoteDefinition(n) = node {
                if let Some(&number) = numbers.get(&normalized_id(&n.identifier)) {
                    definitions.push((number, node.clone()));
                }
                false
            } else {
                true
            }
        });
        definitions.sort_by_key(|(n, _)| *n);
        children.extend(definitions.into_iter().map(|(_, n)| n));
    }
    convert(root, &numbers, &references, &mut anchors);
    anchors
}
/// Keep the existing per-block resource bounds before tokenization as well as after it.
/// Very long paragraphs can otherwise make Markdown tokenization quadratic.
fn bounded_input(source: &str) -> (std::borrow::Cow<'_, str>, Vec<Range<usize>>) {
    let mut ranges = vec![];
    let mut start = 0;
    let mut byte = 0;
    let mut fence: Option<(char, usize)> = None;
    // HTML flow containers must remain opaque, even when they contain headings or blank lines.
    let mut html: Option<String> = None;
    let oversized = |range: Range<usize>| {
        range.len() > 128000 || source[range].lines().any(|l| l.len() > 64000)
    };
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let before = byte;
        byte += line.len();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(end) = &html {
            if end.is_empty() && trimmed.trim().is_empty() {
                if oversized(start..before) {
                    ranges.push(start..before)
                }
                start = before;
                html = None;
            } else {
                if !end.is_empty() && lower.contains(end.as_str()) {
                    if oversized(start..byte) {
                        ranges.push(start..byte)
                    }
                    start = byte;
                    html = None;
                }
                continue;
            }
        }
        let marker = trimmed
            .chars()
            .next()
            .filter(|c| matches!(c, '~' | '\x60' | '$'))
            .map(|c| (c, trimmed.chars().take_while(|x| *x == c).count()))
            .filter(|(c, n)| *n >= if *c == '$' { 2 } else { 3 });
        let heading =
            trimmed.starts_with('#') && trimmed.trim_start_matches('#').starts_with([' ', '\t']);
        if fence.is_none() {
            let tag = trimmed
                .strip_prefix('<')
                .unwrap_or("")
                .trim_start_matches('/');
            let name = tag
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            let html_start = trimmed.starts_with("<!--")
                || trimmed.starts_with("<?")
                || trimmed.starts_with("<!")
                || (!name.is_empty()
                    && trimmed.starts_with('<')
                    && tag[name.len()..].starts_with([' ', '\t', '>', '/']));
            if html_start {
                if oversized(start..before) {
                    ranges.push(start..before)
                }
                start = before;
                let end = if lower.starts_with("<!--") {
                    "-->".into()
                } else if lower.starts_with("<?") {
                    "?>".into()
                } else if lower.starts_with("<![cdata[") {
                    "]]>".into()
                } else if lower.starts_with("<!") {
                    ">".into()
                } else if ["script", "pre", "style", "textarea"].contains(&name.as_str()) {
                    format!("</{name}")
                } else {
                    String::new()
                };
                if end.is_empty() || !lower.contains(&end) {
                    html = Some(end);
                }
                continue;
            }
            if trimmed.trim().is_empty() || heading || marker.is_some() {
                if oversized(start..before) {
                    ranges.push(start..before)
                }
                start = before;
            }
        }
        if let Some((c, n)) = marker {
            if let Some((ch, count)) = fence {
                if c == ch && n >= count && trimmed.trim().trim_matches(c).is_empty() {
                    if oversized(start..byte) {
                        ranges.push(start..byte)
                    }
                    start = byte;
                    fence = None;
                }
            } else {
                // A single-line display formula already closes itself.
                if c != '$' || trimmed.trim().len() == n || !trimmed.trim_end().ends_with("$$") {
                    fence = Some((c, n));
                }
            }
        }
    }
    if oversized(start..byte) {
        ranges.push(start..byte)
    }
    ranges.retain(|r| !r.is_empty());
    if ranges.is_empty() {
        return (std::borrow::Cow::Borrowed(source), ranges);
    }
    let mut bytes = source.as_bytes().to_vec();
    for range in &ranges {
        for b in &mut bytes[range.clone()] {
            if *b != b'\n' && *b != b'\r' {
                *b = b' '
            }
        }
    }
    (
        std::borrow::Cow::Owned(String::from_utf8(bytes).unwrap()),
        ranges,
    )
}

fn build(source: &str, previous: Option<&Preview>, keep_tree: bool) -> Preview {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    options.math_text_strict_single_dollar = true;
    let (input, clipped) = bounded_input(source);
    let mut root = markdown::to_mdast(&input, &options).unwrap_or_else(|_| {
        Node::Root(mdast::Root {
            children: vec![code(source.into(), None, None)],
            position: None,
        })
    });
    if !clipped.is_empty() {
        let mut lines = vec![0];
        lines.extend(source.match_indices('\n').map(|(i, _)| i + 1));
        if let Some(children) = root.children_mut() {
            for range in clipped {
                let position = markdown::unist::Position {
                    start: markdown::unist::Point {
                        line: lines.partition_point(|&b| b <= range.start),
                        column: 1,
                        offset: range.start,
                    },
                    end: markdown::unist::Point {
                        line: lines.partition_point(|&b| b <= range.end),
                        column: 1,
                        offset: range.end,
                    },
                };
                children.push(code(source[range].to_owned(), None, Some(position)));
            }
            children.sort_by_key(|n| n.position().map(|p| p.start.offset).unwrap_or(0));
        }
    }
    let depth_limited = cap_depth(&mut root, 0);
    let mut definitions = Definitions::new();
    walk(&root, &mut |n| {
        if let Node::Definition(n) = n {
            definitions
                .entry(normalized_id(&n.identifier))
                .or_insert((n.url.clone(), n.title.clone()));
        }
    });
    let mut result = Preview {
        source_bytes: source.len(),
        anchors: footnotes(&mut root),
        limited: depth_limited,
        ..Default::default()
    };
    let mut used = result
        .anchors
        .iter()
        .map(|a| a.slug.clone())
        .collect::<HashSet<_>>();
    let mut nodes = vec![];
    let mut old: HashMap<Hash, VecDeque<&Block>> = HashMap::new();
    if let Some(previous) = previous {
        for b in &previous.blocks {
            old.entry(b.digest).or_default().push_back(b)
        }
    }
    let mut line_offsets = vec![0];
    line_offsets.extend(source.match_indices('\n').map(|(i, _)| i + 1));
    let children = root.children_mut().map(std::mem::take).unwrap_or_default();
    for original in children {
        if matches!(original, Node::Definition(_)) {
            continue;
        }
        let mut extras = vec![];
        let mut tasks = vec![];
        walk(&original, &mut |n| {
            if let Node::ListItem(n) = n
                && let Some(t) = task(source, n)
            {
                tasks.push(t)
            }
        });
        let position = original.position().cloned();
        let start = position.as_ref().map(|p| p.start.offset).unwrap_or(0);
        let line = position
            .as_ref()
            .map(|p| p.start.line.saturating_sub(1))
            .unwrap_or(0);
        let start = line_offsets.get(line).copied().unwrap_or(start);
        let mut end = position
            .as_ref()
            .map(|p| p.end.offset)
            .unwrap_or(source.len());
        if source.as_bytes().get(end) == Some(&b'\n') {
            end += 1
        }
        let raw = &source[start..end];
        // markdown-rs represents a standalone $$...$$ on one line as InlineMath.
        // Promote only a whole paragraph with a matching pair of double delimiters.
        let original = match original {
            Node::Paragraph(ref p)
                if matches!(p.children.as_slice(), [Node::InlineMath(_)])
                    && raw.trim().starts_with("$$")
                    && raw.trim().ends_with("$$")
                    && raw.trim().len() >= 4
                    && !raw.trim().contains('\n') =>
            {
                let line = raw.trim();
                Node::Math(mdast::Math {
                    value: line[2..line.len() - 2].trim().into(),
                    meta: None,
                    position: p.position.clone(),
                })
            }
            other => other,
        };
        let display_math =
            matches!(original, Node::Math(_)) && raw.trim().ends_with("$$") && raw.trim().len() > 4;
        let flow_html = matches!(original, Node::Html(_));
        let mut clean = sanitize(original, &definitions, &mut extras, 0);
        if flow_html && let Node::Text(n) = clean {
            clean = code(n.value, None, n.position)
        }
        walk(&clean, &mut |n| {
            if let Node::Heading(h) = n {
                let label = plain(n).trim().replace('\n', " ");
                let pos = h.position.as_ref();
                let line = pos.map(|p| p.start.line.saturating_sub(1)).unwrap_or(0);
                let byte = line_offsets.get(line).copied().unwrap_or(0);
                let slug = crate::markdown::slug(&label, &mut used);
                result.anchors.push(Anchor {
                    slug: slug.clone(),
                    byte,
                });
                result.headings.push(Heading {
                    level: h.depth as usize,
                    label: label.chars().take(180).collect(),
                    slug,
                    line,
                    byte,
                });
            }
        });
        if raw.len() > 128000 || raw.lines().any(|l| l.len() > 64000) {
            result.limited = true;
            if keep_tree {
                nodes.push(clean);
            }
            continue;
        }
        if keep_tree {
            nodes.push(clean.clone());
        }
        let digest = hash(raw);
        shift(&mut clean, start, line);
        let ast = Node::Root(mdast::Root {
            children: vec![clean],
            position: None,
        });
        let reusable = old
            .get_mut(&digest)
            .and_then(|queue| queue.pop_front())
            .filter(|b| *b.ast == ast);
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (id, ast, source, text) = if let Some(b) = reusable {
            result.reused += 1;
            (b.id, b.ast.clone(), b.source.clone(), b.text.clone())
        } else {
            let text = plain(&ast);
            (
                NEXT.fetch_add(1, Ordering::Relaxed),
                Arc::new(ast),
                Arc::from(raw),
                text,
            )
        };
        result.blocks.push(Block {
            id,
            bytes: start..end,
            line,
            // A list also covers the blank lines under it.
            rows: raw.trim_end().lines().count().max(1),
            before: 0,
            after: 0,
            source,
            display_math,
            text,
            ast,
            extras,
            tasks,
            digest,
        });
    }
    result.ordered = result
        .blocks
        .windows(2)
        .all(|pair| pair[0].bytes.end <= pair[1].bytes.start);
    // Footnotes are shown at the end, away from their lines.
    let mut order = (0..result.blocks.len()).collect::<Vec<_>>();
    order.sort_by_key(|&ix| result.blocks[ix].line);
    if let Some(&first) = order.first() {
        result.blocks[first].before = result.blocks[first].line;
    }
    for (at, &ix) in order.iter().enumerate() {
        let next = order
            .get(at + 1)
            .map_or(line_offsets.len(), |&next| result.blocks[next].line);
        let block = &mut result.blocks[ix];
        block.after = next.saturating_sub(block.line + block.rows);
    }
    result.ast = Arc::new(Node::Root(mdast::Root {
        children: nodes,
        position: root.position().cloned(),
    }));
    result
}
