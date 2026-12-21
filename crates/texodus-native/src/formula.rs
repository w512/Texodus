//! Math is rendered entirely in the background, using embedded glyphs.
use crate::svg::{self, Entry};
use latex_rust::{Color, Dim, MathFont, SvgOptions, render_svg_with_metrics};
use std::sync::OnceLock;

pub(super) fn render(source: &str, dark: bool, display: bool) -> Entry {
    static FONT: OnceLock<Result<MathFont, String>> = OnceLock::new();
    if source.trim().is_empty() {
        return Err("Empty formula".into());
    }
    if source.len() > 4096 || source.lines().count() > 64 {
        return Err("Formula too large".into());
    }
    let font = FONT
        .get_or_init(|| MathFont::stix_two_math().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Clone::clone)?;
    let options = SvgOptions {
        display,
        font_size_pt: Dim::from_i64(16),
        color: if dark {
            Color::rgb(235, 238, 245)
        } else {
            Color::rgb(30, 35, 46)
        },
    };
    let style = if display {
        latex_rust::MathStyle::Display
    } else {
        latex_rust::MathStyle::Text
    };
    let diagnostic = |e: latex_rust::Error| e.to_string().chars().take(180).collect::<String>();
    let ast = latex_rust::parse(source).map_err(|e| diagnostic(e.into()))?;
    let tree = latex_rust::layout_with_em_size_pt(&ast, font, style, &options.font_size_pt)
        .map_err(diagnostic)?;
    let art = render_svg_with_metrics(&tree, font, &options).map_err(diagnostic)?;
    if art.svg.len() > 2_000_000 {
        return Err("Formula too complex".into());
    }
    let mut image = svg::rasterize(&art.svg, 2.)?;
    if !display {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let em = |dim: &Dim| f32::from_bits((dim / &options.font_size_pt).to_ieee32_bits());
        let metrics = gpui_component::text::InlineImageMetrics {
            width: em(&art.width_pt),
            height: em(&art.height_pt),
            baseline: em(&art.baseline_pt),
        };
        let inline = svg::Inline {
            key: format!("texodus-math:{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            metrics,
        };
        std::sync::Arc::get_mut(&mut image)
            .expect("fresh raster")
            .inline = Some(inline);
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_metrics_and_cache_are_distinct_from_display() {
        let mut page = svg::Cache::default();
        let old = svg::Cache::default();
        let source = r"\frac{x^2}{y_1}";
        let display = page.get(svg::Kind::Formula, &old, source, false).unwrap();
        let inline = page.get(svg::Kind::Inline, &old, source, false).unwrap();
        assert!(display.inline.is_none());
        let metrics = inline.inline.as_ref().unwrap().metrics;
        assert!(metrics.baseline > 0. && metrics.height > metrics.baseline);
        assert!(metrics.width > 0. && inline.height < display.height);
        let same = page.get(svg::Kind::Inline, &old, source, false).unwrap();
        assert!(std::sync::Arc::ptr_eq(&same, &inline));
    }

    #[test]
    fn typesets_display_math_and_rejects_bad_input() {
        for source in [
            r"\frac{1}{\sqrt{2}}",
            r"\sum_{n=1}^{N}n",
            r"\int_0^1 x^2\,dx",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
        ] {
            let formula = render(source, false, true).unwrap();
            assert!(formula.width > 5. && formula.height > 5.);
        }
        for source in [r"\frac{", r"\unknowntexodus{x}", "", &"x".repeat(4097)] {
            assert!(render(source, true, true).is_err(), "{source}");
        }
    }
}
