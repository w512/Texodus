use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

use std::collections::HashMap;
use texodus_core::files::{Hash, hash};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Mermaid,
    Formula,
    Inline,
}
impl Kind {
    fn limit(self) -> usize {
        match self {
            Self::Mermaid => 16,
            Self::Formula => 128,
            Self::Inline => 256,
        }
    }
}

pub(super) type Entry = Result<Arc<Diagram>, String>;

#[derive(Default)]
pub struct Cache {
    entries: HashMap<(Kind, Hash, bool), Entry>,
    pixels: u64,
    counts: HashMap<Kind, usize>,
}

impl Cache {
    pub fn get(&mut self, kind: Kind, previous: &Self, source: &str, dark: bool) -> Entry {
        let key = (kind, hash(source), dark);
        if let Some(result) = self.entries.get(&key) {
            return result.clone();
        }
        if self.counts.get(&kind).copied().unwrap_or_default() >= kind.limit() {
            return Err("Too many rendered blocks in this preview".into());
        }
        *self.counts.entry(kind).or_default() += 1;
        let result = previous
            .entries
            .get(&key)
            .filter(|entry| entry.is_ok())
            .cloned()
            .unwrap_or_else(|| {
                std::panic::catch_unwind(|| match kind {
                    Kind::Mermaid => crate::mermaid::render(source, dark),
                    Kind::Formula => crate::formula::render(source, dark, true),
                    Kind::Inline => crate::formula::render(source, dark, false),
                })
                .unwrap_or_else(|_| Err("Could not render block".into()))
            });
        if let Ok(diagram) = &result {
            let pixels = (diagram.width * diagram.height * 4.).ceil() as u64;
            if self.pixels + pixels > 16_000_000 {
                // Keep budget errors local to this page, so duplicates cannot
                // repeatedly trigger layout and a later edit can free space.
                let error = Err("Preview pixel budget exceeded".to_string());
                self.entries.insert(key, error.clone());
                return error;
            }
            self.pixels += pixels;
        }
        self.entries.insert(key, result.clone());
        result
    }
}

pub struct Inline {
    pub key: String,
    pub metrics: gpui_component::text::InlineImageMetrics,
}
pub struct Diagram {
    pub inline: Option<Inline>,
    pub image: Arc<gpui::Image>,
    pub width: f32,
    pub height: f32,
}
/// External SVG files use a restricted static subset. Mermaid produces its
/// own markup, but shares the resource-free rasterizer and output limits.
pub fn local(bytes: &[u8]) -> Result<Arc<Diagram>, String> {
    let source = std::str::from_utf8(bytes).map_err(|_| "Expected UTF-8 SVG")?;
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 8192,
        },
    )
    .map_err(|_| "Invalid or oversized SVG")?;
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.ancestors().take(65).count() > 64
            || !matches!(
                node.tag_name().name(),
                "svg"
                    | "g"
                    | "path"
                    | "rect"
                    | "ellipse"
                    | "circle"
                    | "line"
                    | "polyline"
                    | "polygon"
                    | "defs"
                    | "linearGradient"
                    | "radialGradient"
                    | "stop"
                    | "text"
                    | "tspan"
                    | "title"
                    | "desc"
                    | "clipPath"
            )
            || node
                .attributes()
                .any(|a| a.name() == "href" || a.name().starts_with("on"))
        {
            return Err("Unsupported SVG content".into());
        }
    }
    rasterize(source, 1.)
}

pub fn rasterize(svg: &str, density: f32) -> Result<Arc<Diagram>, String> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });
    let options = usvg::Options {
        fontdb: fonts.clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).map_err(|_| "Invalid diagram SVG")?;
    let size = tree.size();
    let scale = density
        .min(3072. / size.width().max(size.height()))
        .min((4_000_000. / (size.width() * size.height())).sqrt());
    if !scale.is_finite() || scale < 0.25 {
        return Err("Diagram dimensions too large".into());
    }
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut pixels = tiny_skia::Pixmap::new(width, height).ok_or("Invalid diagram dimensions")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let png = pixels
        .encode_png()
        .map_err(|_| "Could not encode diagram")?;
    Ok(Arc::new(Diagram {
        inline: None,
        image: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
        width: width as f32 / density,
        height: height as f32 / density,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_static_local_svg() {
        let make = |body: &str| {
            local(
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">{body}</svg>"#
                )
                .as_bytes(),
            )
        };
        let shape = make(r#"<circle cx="20" cy="20" r="15"/>"#).unwrap();
        assert_eq!((shape.width, shape.height), (80., 40.));
        for body in [
            r#"<script/>"#,
            r#"<image href="file:///tmp/x.png"/>"#,
            r#"<path onclick="alert(1)"/>"#,
            r#"<use href="remote.svg"/>"#,
        ] {
            assert!(make(body).is_err());
        }
    }
}
