//! HTML projection of the exact sanitized tree used by the native preview.
use crate::document::Preview;
use markdown::mdast::{AlignKind, Node};
use std::fmt::Write;
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
pub fn html(_source: &str, page: &Preview) -> String {
    let mut out = String::from("<!doctype html><meta charset=utf-8><title>Texodus</title>\n");
    out.push_str(&body(page, &mut |_, _| false));
    out
}
/// The resource renderer may append trusted markup and return true to replace a node.
pub fn body(page: &Preview, media: &mut dyn FnMut(&Node, &mut String) -> bool) -> String {
    let mut out = String::new();
    render(&page.ast, page, &mut out, media);
    out
}
fn children(
    node: &Node,
    page: &Preview,
    out: &mut String,
    media: &mut dyn FnMut(&Node, &mut String) -> bool,
) {
    if let Some(c) = node.children() {
        for n in c {
            render(n, page, out, media)
        }
    }
}
fn render(
    node: &Node,
    page: &Preview,
    out: &mut String,
    media: &mut dyn FnMut(&Node, &mut String) -> bool,
) {
    if media(node, out) {
        return;
    }
    match node {
        Node::Root(_) => children(node, page, out, media),
        Node::Paragraph(_) => {
            out.push_str("<p>");
            children(node, page, out, media);
            out.push_str("</p>\n")
        }
        Node::Heading(n) => {
            let line = n.position.as_ref().map(|p| p.start.line.saturating_sub(1));
            let id = page
                .headings
                .iter()
                .find(|h| Some(h.line) == line)
                .map(|h| h.slug.as_str())
                .unwrap_or("");
            write!(out, "<h{} id=\"{}\">", n.depth, escape(id)).unwrap();
            children(node, page, out, media);
            writeln!(out, "</h{}>", n.depth).unwrap();
        }
        Node::Blockquote(_) => {
            out.push_str("<blockquote");
            if let Some(anchor) = node.position().and_then(|p| {
                page.anchors
                    .iter()
                    .find(|a| a.byte == p.start.offset && a.slug.starts_with("texodus-fn-"))
            }) {
                write!(out, " id=\"{}\"", escape(&anchor.slug)).unwrap();
            }
            out.push('>');
            children(node, page, out, media);
            out.push_str("</blockquote>\n")
        }
        Node::List(n) => {
            if n.ordered {
                write!(out, "<ol start=\"{}\">", n.start.unwrap_or(1)).unwrap()
            } else {
                out.push_str("<ul>")
            }
            children(node, page, out, media);
            out.push_str(if n.ordered { "</ol>\n" } else { "</ul>\n" });
        }
        Node::ListItem(n) => {
            out.push_str("<li>");
            if let Some(checked) = n.checked {
                out.push_str(if checked {
                    "<input type=\"checkbox\" disabled checked>"
                } else {
                    "<input type=\"checkbox\" disabled>"
                })
            }
            children(node, page, out, media);
            out.push_str("</li>\n");
        }
        Node::Strong(_) | Node::Emphasis(_) | Node::Delete(_) => {
            let tag = match node {
                Node::Strong(_) => "strong",
                Node::Emphasis(_) => "em",
                _ => "del",
            };
            write!(out, "<{tag}>").unwrap();
            children(node, page, out, media);
            write!(out, "</{tag}>").unwrap();
        }
        Node::Text(n) => out.push_str(&escape(&n.value)),
        Node::Math(n) => {
            writeln!(out, "<pre><code>{}</code></pre>", escape(&n.value)).unwrap();
        }
        Node::InlineMath(n) => {
            write!(out, "<code>${}$</code>", escape(&n.value)).unwrap();
        }
        Node::InlineCode(n) => {
            write!(out, "<code>{}</code>", escape(&n.value)).unwrap();
        }
        Node::Code(n) => {
            writeln!(
                out,
                "<pre><code class=\"language-{}\">{}</code></pre>",
                escape(n.lang.as_deref().unwrap_or("")),
                escape(&n.value)
            )
            .unwrap();
        }
        Node::Link(n) => {
            write!(out, "<a href=\"{}\"", escape(&n.url)).unwrap();
            if let Some(anchor) = n.position.as_ref().and_then(|p| {
                page.anchors
                    .iter()
                    .find(|a| a.byte == p.start.offset && a.slug.starts_with("texodus-fnref-"))
            }) {
                write!(out, " id=\"{}\"", escape(&anchor.slug)).unwrap();
            }
            if let Some(t) = &n.title {
                write!(out, " title=\"{}\"", escape(t)).unwrap()
            }
            out.push('>');
            children(node, page, out, media);
            out.push_str("</a>");
        }
        Node::Image(n) => {
            // Local SVGs are validated and rasterized only in native preview.
            if crate::preview::image_path(Some(std::path::Path::new("doc.md")), &n.url).is_ok_and(
                |path| {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
                },
            ) {
                out.push_str(&escape(&n.alt));
                return;
            }
            write!(
                out,
                "<img src=\"{}\" alt=\"{}\"",
                escape(&n.url),
                escape(&n.alt)
            )
            .unwrap();
            if let Some(t) = &n.title {
                write!(out, " title=\"{}\"", escape(t)).unwrap()
            }
            out.push('>')
        }
        Node::Break(_) => out.push_str("<br>\n"),
        Node::ThematicBreak(_) => out.push_str("<hr>\n"),
        Node::Table(n) => {
            out.push_str("<table>\n");
            for (i, row) in n.children.iter().enumerate() {
                out.push_str(if i == 0 {
                    "<thead><tr>"
                } else if i == 1 {
                    "<tbody><tr>"
                } else {
                    "<tr>"
                });
                if let Some(cells) = row.children() {
                    for (j, cell) in cells.iter().enumerate() {
                        let tag = if i == 0 { "th" } else { "td" };
                        let align = match n.align.get(j) {
                            Some(AlignKind::Left) => "left",
                            Some(AlignKind::Right) => "right",
                            Some(AlignKind::Center) => "center",
                            _ => "",
                        };
                        write!(out, "<{tag}").unwrap();
                        if !align.is_empty() {
                            write!(out, " align=\"{align}\"").unwrap()
                        }
                        out.push('>');
                        children(cell, page, out, media);
                        write!(out, "</{tag}>").unwrap();
                    }
                }
                out.push_str(if i == 0 { "</tr></thead>\n" } else { "</tr>\n" });
            }
            if n.children.len() > 1 {
                out.push_str("</tbody>")
            }
            out.push_str("</table>\n");
        }
        // Raw HTML is never passed through, including for callers with a hand-built tree.
        Node::Html(n) => out.push_str(&escape(&n.value)),
        _ => children(node, page, out, media),
    }
}

pub fn txt(page: &Preview) -> String {
    fn join(node: &Node, sep: &str) -> String {
        node.children()
            .into_iter()
            .flatten()
            .map(project)
            .collect::<Vec<_>>()
            .join(sep)
    }
    fn project(node: &Node) -> String {
        match node {
            Node::Root(_) | Node::Blockquote(_) => join(node, "\n\n"),
            Node::Table(_) => join(node, "\n"),
            Node::TableRow(_) => join(node, "\t"),
            Node::ListItem(n) => {
                let check = match n.checked {
                    Some(true) => "[x] ",
                    Some(false) => "[ ] ",
                    None => "",
                };
                format!("{check}{}", join(node, "\n"))
            }
            Node::List(n) => n
                .children
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let bullet = if n.ordered {
                        format!("{}. ", n.start.unwrap_or(1) as usize + i)
                    } else {
                        "- ".to_owned()
                    };
                    format!(
                        "{bullet}{}",
                        project(item).replace('\n', &format!("\n{}", " ".repeat(bullet.len())))
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Node::Break(_) => "\n".into(),
            Node::ThematicBreak(_) => "———".into(),
            Node::Image(n) => {
                if n.alt.is_empty() {
                    n.url.clone()
                } else {
                    n.alt.clone()
                }
            }
            Node::Link(n) => {
                let label = join(node, "");
                if label == n.url || n.url.starts_with('#') {
                    label
                } else {
                    format!("{label} ({})", n.url)
                }
            }
            _ if node.children().is_some() => join(node, ""),
            _ => crate::document::plain(node),
        }
    }
    let mut text = project(&page.ast);
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n')
    }
    text
}

#[test]
fn full_text_export() {
    let source = format!(
        "# Заголовок\n\n- [x] **done**\n  - next\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n{}[конец](https://example.org)",
        "p\n\n".repeat(4010)
    );
    let page = crate::document::parse(&source);
    assert!(!page.limited);
    assert!(page.blocks.last().unwrap().text.contains("конец"));
    let text = txt(&page);
    assert!(text.starts_with("Заголовок\n\n- [x] done\n  - next\n\nA\tB\n1\t2"));
    assert!(text.ends_with("конец (https://example.org/)\n"));
}
