use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui_component::text::markdown_ast::Node;
use std::{collections::HashMap, fmt::Write as _, path::Path, sync::Arc};
use svg::Kind;
use texodus_core::{
    document, export,
    files::{self, Outcome, WriteRequest},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format {
    Html,
    Pdf,
    Txt,
}
impl Format {
    fn ext(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Pdf => "pdf",
            Self::Txt => "txt",
        }
    }
}

impl Desk {
    pub(super) fn export_to(
        &mut self,
        format: Format,
        target: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.begin(cx) {
            return;
        }
        let doc = self.tabs.current();
        if doc
            .view
            .input
            .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
        {
            return self.end(Some("Finish composing text before exporting.".into()), cx);
        }
        let source = doc.view.input.read(cx).text().to_string();
        let file = doc.disk.as_ref().map(|d| d.path.clone());
        let ext = format.ext();
        let stem = file
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled");
        let suffix = if file
            .as_deref()
            .and_then(Path::extension)
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            "-export"
        } else {
            ""
        };
        let name = format!("{stem}{suffix}.{ext}");
        cx.spawn_in(w, async move |this, cx| {
            let path = if let Some(path) = target {
                path
            } else {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .add_filter(ext.to_uppercase(), &[ext])
                    .set_file_name(name);
                if let Some(parent) = file.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(parent)
                }
                let Some(handle) = dialog.save_file().await else {
                    _ = this.update_in(cx, |d, _, cx| d.end(None, cx));
                    return;
                };
                handle.path().to_owned()
            };
            // Isolate layout from the UI and give deeply nested content enough stack.
            let result = cx
                .background_executor()
                .spawn(async move {
                    std::thread::Builder::new()
                        .name("export".into())
                        .stack_size(16 << 20)
                        .spawn(move || prepare(format, path, &source, file.as_deref()))
                        .map_err(|e| e.to_string())?
                        .join()
                        .map_err(|_| "Renderer stopped unexpectedly")?
                })
                .await;
            let result = match result {
                Ok((mut req, data, missing)) => {
                    // A second window might have opened the destination during layout.
                    if this
                        .update_in(cx, |d, _, cx| {
                            req.occupied = windows::open_paths(cx);
                            req.occupied
                                .extend(d.tabs.paths().into_iter().map(|(_, p)| p));
                        })
                        .is_err()
                    {
                        return;
                    }
                    cx.background_executor()
                        .spawn(async move {
                            match req.save_bytes(&data) {
                                Ok(Outcome::Written(_)) => Ok(missing),
                                Ok(Outcome::Conflict { .. }) => {
                                    Err("Destination changed during export".into())
                                }
                                Err(e) => Err(e.to_string()),
                            }
                        })
                        .await
                }
                Err(e) => Err(e),
            };
            let message = match result {
                Ok(0) => None,
                Ok(n) => Some(format!("Exported with {n} items shown as plain text.")),
                Err(e) => Some(format!("Export failed. {e}")),
            };
            _ = this.update_in(cx, |d, _, cx| d.end(message, cx));
        })
        .detach()
    }
}

fn prepare(
    format: Format,
    mut path: PathBuf,
    source: &str,
    file: Option<&Path>,
) -> Result<(WriteRequest, Vec<u8>, usize), String> {
    let added = path.extension().is_none();
    if added {
        path.set_extension(format.ext());
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(format.ext()))
    {
        return Err(format!("Choose a .{} file", format.ext()));
    }
    let expected = match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() || added => {
            return Err("Choose a regular file with the requested extension".into());
        }
        Ok(_) => {
            path = path.canonicalize().map_err(|e| e.to_string())?;
            Some(files::hash(
                std::fs::read(&path).map_err(|e| e.to_string())?,
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    if let Some(p) = file
        && files::same(p, &path)
    {
        return Err("Choose a destination other than the source".into());
    }
    let req = WriteRequest {
        path,
        expected,
        occupied: vec![],
        format: Default::default(),
        text: String::new(),
    };
    let page = document::parse(source);
    let mut assets = Assets {
        file,
        pixels: 40_000_000,
        ..Default::default()
    };
    let data = match format {
        Format::Txt => export::txt(&page).into_bytes(),
        Format::Html => html(&page, &mut assets)?,
        Format::Pdf => pdf(&page.ast, &mut assets)?,
    };
    Ok((req, data, assets.missing))
}

struct Media<'a> {
    image: Arc<gpui::Image>,
    alt: &'a str,
    width: f32,
    height: f32,
    inline: Option<f32>,
    block: bool,
}
#[derive(Default)]
struct Assets<'a> {
    file: Option<&'a Path>,
    pixels: u64,
    missing: usize,
    images: HashMap<String, Option<(Arc<gpui::Image>, u32, u32)>>,
    diagrams: svg::Cache,
}
impl Assets<'_> {
    fn media<'a>(&mut self, node: &'a Node) -> Option<Result<Media<'a>, &'a str>> {
        let (kind, alt) = match node {
            Node::Math(n) => (Kind::Formula, n.value.as_str()),
            Node::InlineMath(n) => (Kind::Inline, n.value.as_str()),
            Node::Code(n)
                if n.lang
                    .as_deref()
                    .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid")) =>
            {
                (Kind::Mermaid, n.value.as_str())
            }
            Node::Image(n) => {
                let entry = self.images.entry(n.url.clone()).or_insert_with(|| {
                    let (img, _) = reader::load_image(self.file, &n.url, &mut self.pixels).ok()?;
                    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&img.bytes))
                        .with_guessed_format()
                        .ok()?
                        .into_dimensions()
                        .ok()?;
                    Some((img, w, h))
                });
                if let Some((img, w, h)) = entry {
                    return Some(Ok(Media {
                        image: img.clone(),
                        alt: &n.alt,
                        width: *w as f32,
                        height: *h as f32,
                        inline: None,
                        block: false,
                    }));
                }
                self.missing += 1;
                return Some(Err(if n.alt.is_empty() { "[image]" } else { &n.alt }));
            }
            _ => return None,
        };
        let Ok(d) = self.diagrams.get(kind, &Default::default(), alt, false) else {
            self.missing += 1;
            return None;
        };
        let mut m = Media {
            image: d.image.clone(),
            alt,
            width: d.width,
            height: d.height,
            inline: None,
            block: true,
        };
        if let Some(i) = &d.inline {
            m.width = i.metrics.width;
            m.height = i.metrics.height;
            m.inline = Some(m.height - i.metrics.baseline);
            m.block = false;
        }
        Some(Ok(m))
    }
}
fn html(page: &document::Preview, assets: &mut Assets) -> Result<Vec<u8>, String> {
    let mut oversized = false;
    let body = export::body(page, &mut |node, out| {
        if oversized {
            return true;
        }
        let Some(media) = assets.media(node) else {
            return false;
        };
        match media {
            Err(alt) => out.push_str(&export::escape(alt)),
            Ok(m) => {
                if out.len() + m.image.bytes.len() * 4 / 3 > 128 << 20 {
                    oversized = true;
                    return true;
                }
                let mime = if matches!(m.image.format, gpui::ImageFormat::Jpeg) {
                    "jpeg"
                } else {
                    "png"
                };
                let style = if let Some(depth) = m.inline {
                    format!("width:{}em;vertical-align:-{depth}em", m.width)
                } else if m.block {
                    format!("display:block;margin:1em auto;width:{}px", m.width)
                } else {
                    String::new()
                };
                write!(
                    out,
                    r#"<img alt="{}" style="{style}" src="data:image/{mime};base64,"#,
                    export::escape(m.alt)
                )
                .unwrap();
                STANDARD.encode_string(&m.image.bytes, out);
                out.push_str("\">");
            }
        }
        true
    });
    if oversized {
        return Err("Embedded HTML exceeds 128 MiB".into());
    }
    Ok(format!(r#"<!doctype html>
<html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'">
<title>{}</title><style>{}</style></head><body><main>{body}</main></body></html>"#,
    export::escape(page.headings.first().map_or("Texodus",|h|&h.label)), include_str!("export.css")).into_bytes())
}

// All document strings go through Typst string literals. The only files
// visible to the compiler are the validated, named in-memory rasters.
fn literal(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    )
}
#[derive(Default)]
struct Pdf {
    src: String,
    files: HashMap<u64, (String, Arc<gpui::Image>)>,
}
impl Pdf {
    fn children(&mut self, node: &Node, assets: &mut Assets) {
        for child in node.children().into_iter().flatten() {
            self.node(child, assets)
        }
    }
    fn node(&mut self, node: &Node, assets: &mut Assets) {
        if let Some(media) = assets.media(node) {
            let m = match media {
                Ok(m) => m,
                Err(alt) => {
                    write!(self.src, "#text({})", literal(alt)).unwrap();
                    return;
                }
            };
            let alt = literal(m.alt);
            let (name, _) = self.files.entry(m.image.id).or_insert_with(|| {
                let ext = if matches!(m.image.format, gpui::ImageFormat::Jpeg) {
                    "jpg"
                } else {
                    "png"
                };
                (format!("img{}.{ext}", m.image.id), m.image)
            });
            if let Some(depth) = m.inline {
                write!(
                    self.src,
                    r#"#box(baseline: {depth}em)[#image("{name}",alt:{alt},width:{}em)]"#,
                    m.width.min(40.)
                )
                .unwrap();
            } else {
                let scale = 0.75f32.min(470. / m.width).min(600. / m.height);
                if m.block {
                    self.src.push_str("\n\n#align(center)[")
                }
                write!(
                    self.src,
                    r#"#image("{name}",alt:{alt},width:{}pt)"#,
                    scale * m.width
                )
                .unwrap();
                if m.block {
                    self.src.push_str("]\n\n")
                }
            }
            return;
        }
        let (prefix, end) = match node {
            Node::Paragraph(_) => ("".into(), "\n\n"),
            Node::Heading(n) => (format!("#heading(level:{})[", n.depth), "]\n\n"),
            Node::Strong(_) => ("#strong[".into(), "]"),
            Node::Emphasis(_) => ("#emph[".into(), "]"),
            Node::Delete(_) => ("#strike[".into(), "]"),
            Node::Blockquote(_) => (
                "#block(inset:9pt,fill:rgb(\"f1f5fa\"),width:100%)[".into(),
                "]\n\n",
            ),
            Node::Link(n) if !n.url.starts_with('#') => {
                (format!("#link({})[", literal(&n.url)), "]")
            }
            Node::List(n) if n.ordered => {
                (format!("#enum(start:{},", n.start.unwrap_or(1)), ")\n\n")
            }
            Node::List(_) => ("#list(".into(), ")\n\n"),
            Node::ListItem(n) => (
                match n.checked {
                    Some(true) => "[#text(\"[x] \")",
                    Some(false) => "[#text(\"[ ] \")",
                    None => "[",
                }
                .into(),
                "],",
            ),
            Node::Table(n) => {
                let columns = n
                    .children
                    .iter()
                    .filter_map(Node::children)
                    .map(Vec::len)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                use gpui_component::text::markdown_ast::AlignKind;
                if columns.saturating_mul(n.children.len()) > 100_000 {
                    // Avoid expanding sparse rows to millions of empty cells.
                    self.src.push_str("#raw(");
                    self.src.push_str(&literal(&document::plain(node)));
                    self.src.push_str(",block:true)\n\n");
                    assets.missing += 1;
                    return;
                }
                write!(
                    self.src,
                    "#table(columns:{columns},stroke:0.5pt + luma(180),align:("
                )
                .unwrap();
                for j in 0..columns {
                    self.src.push_str(match n.align.get(j) {
                        Some(AlignKind::Right) => "right,",
                        Some(AlignKind::Center) => "center,",
                        _ => "left,",
                    });
                }
                self.src.push_str("),");
                for (i, row) in n.children.iter().enumerate() {
                    if i == 0 {
                        self.src.push_str("table.header(")
                    }
                    self.children(row, assets);
                    for _ in row.children().map_or(0, Vec::len)..columns {
                        self.src.push_str("[],")
                    }
                    if i == 0 {
                        self.src.push_str("),")
                    }
                }
                self.src.push_str(")\n\n");
                return;
            }
            Node::TableCell(_) => ("[".into(), "],"),
            Node::ThematicBreak(_) => ("#line(length:100%)".into(), "\n\n"),
            Node::Break(_) => ("#linebreak()".into(), ""),
            Node::Code(_) | Node::Math(_) => {
                let value = document::plain(node);
                let mut lines = String::new();
                for line in value.split('\n') {
                    for (i, c) in line.chars().enumerate() {
                        if i > 0 && i % 85 == 0 {
                            lines.push('\n')
                        }
                        lines.push(c)
                    }
                    lines.push('\n')
                }
                (
                    format!(
                        "#block(fill:luma(245),inset:7pt,width:100%)[#text(size:9pt)[#raw({},block:true)]]",
                        literal(&lines)
                    ),
                    "\n\n",
                )
            }
            Node::InlineCode(n) => (format!("#raw({})", literal(&n.value)), ""),
            _ if node.children().is_none() => (
                format!(
                    "#text({})",
                    literal(&document::plain(node).replace('\n', " "))
                ),
                "",
            ),
            _ => (String::new(), ""),
        };
        self.src.push_str(&prefix);
        self.children(node, assets);
        self.src.push_str(end);
    }
}
fn pdf(root: &Node, assets: &mut Assets) -> Result<Vec<u8>, String> {
    let mut doc = Pdf::default();
    doc.src.push_str(
        r##"#set page(paper:"a4",margin:20mm,numbering:"1")
#set text(font:("Libertinus Serif","DejaVu Sans Mono"),size:11pt)
#set par(leading:0.72em)
#show link: set text(fill:rgb("125db5"))
#show table.header: set text(weight:"bold")
"##,
    );
    doc.node(root, assets);
    let engine = typst_as_lib::TypstEngine::builder()
        .main_file(doc.src.as_str())
        .fonts(typst_assets::fonts())
        .with_static_file_resolver(
            doc.files
                .values()
                .map(|(name, img)| (name.as_str(), img.bytes.as_slice())),
        )
        .build();
    let result = engine
        .compile()
        .output
        .map_err(|e| format!("PDF layout failed. {e:?}"))?;
    typst_pdf::pdf(&result, &Default::default())
        .map_err(|e| format!("PDF generation failed. {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::{Assets, Format, Outcome, document, html, pdf, prepare};
    use std::{fs, path::Path};
    #[test]
    fn inert_markup_and_missing_media() {
        let text = r##"# Урок

![Missing](missing.png)

<script>alert(1)</script>

~~~tex
\alpha
~~~

\#panic("oops") "] #read("example.txt")"
"##;
        let page = document::parse(text);
        let mut assets = Assets::default();
        let data = String::from_utf8(html(&page, &mut assets).unwrap()).unwrap();
        assert_eq!(assets.missing, 1);
        assert!(data.contains("Missing") && !data.contains("<script>") && !data.contains("<img "));
        assert!(data.contains("language-tex"));
        assert!(pdf(&page.ast, &mut assets).unwrap().starts_with(b"%PDF-"));
    }
    #[test]
    fn diagram_labels_ignore_case_like_the_preview() {
        for label in ["mermaid", "Mermaid"] {
            let page = document::parse(&format!("~~~{label}\nflowchart LR\nA --> B\n~~~\n"));
            let data = html(&page, &mut Assets::default()).unwrap();
            assert!(
                String::from_utf8(data).unwrap().contains("<img "),
                "{label}"
            );
        }
    }
    #[test]
    fn protect_source_open_files_and_concurrent_writes() {
        let root = std::env::temp_dir().join(format!(
            "texodus-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("note.txt");
        fs::write(&path, "keep").unwrap();
        assert!(prepare(Format::Txt, path.clone(), "replace", Some(&path)).is_err());
        assert!(prepare(Format::Txt, root.join("note"), "replace", None).is_err());
        let (mut req, data, _) = prepare(Format::Txt, path.clone(), "replace", None).unwrap();
        req.occupied.push(path.clone());
        assert!(req.save_bytes(&data).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"keep");
        req.occupied.clear();
        fs::write(&path, "later").unwrap();
        assert!(matches!(
            req.save_bytes(&data),
            Ok(Outcome::Conflict { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), b"later");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn export_corpus() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let text = include_str!("../../../fixtures/export.md").repeat(3);
        let page = document::parse(&text);
        let source = base.join("export.md");
        let mut assets = Assets {
            file: Some(&source),
            pixels: 40_000_000,
            ..Default::default()
        };
        let data = pdf(&page.ast, &mut assets).unwrap();
        assert_eq!(assets.missing, 0);
        assert!(data.starts_with(b"%PDF-"));
        let gfm = document::parse(include_str!("../../../fixtures/gfm.md"));
        assert!(pdf(&gfm.ast, &mut assets).unwrap().starts_with(b"%PDF-"));
        if let Some(path) = std::env::var_os("TEXODUS_TEST_PDF") {
            fs::write(path, data).unwrap();
        }
    }
}
