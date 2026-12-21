//! Background-only conversion of fenced Mermaid to inert preview images.
use mermaid_rs_renderer as mermaid;

use crate::svg::Entry;

pub(super) fn render(source: &str, dark: bool) -> Entry {
    if source.len() > 16_384
        || source.lines().count() > 256
        || source.lines().any(|l| l.len() > 1024)
    {
        return Err("Diagram source too large".into());
    }
    let parsed = mermaid::parse_mermaid_strict(source)
        .map_err(|e| e.to_string().chars().take(180).collect::<String>())?;
    let graph = &parsed.graph;
    if graph.nodes.len() > 128 || graph.edges.len() > 192 || graph.subgraphs.len() > 32 {
        return Err("Diagram too complex".into());
    }
    let mut theme = if dark {
        mermaid::Theme::dark()
    } else {
        mermaid::Theme::modern()
    };
    theme.font_family = "Arial, DejaVu Sans, Liberation Sans, sans-serif".into();
    let config = mermaid::LayoutConfig::default();
    let layout = mermaid::compute_layout(graph, &theme, &config);
    let svg = mermaid::render_svg(&layout, &theme, &config);
    if svg.len() > 1_000_000 {
        return Err("Generated SVG too large".into());
    }
    crate::svg::rasterize(&svg, 2.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::{Cache, Kind};
    use std::sync::Arc;
    #[test]
    fn reuses_only_matching_source_and_appearance() {
        let source = "flowchart LR\n A[Привет] --> B[World]";
        let mut first = Cache::default();
        let a = first
            .get(Kind::Mermaid, &Cache::default(), source, false)
            .unwrap();
        let mut next = Cache::default();
        let b = next.get(Kind::Mermaid, &first, source, false).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let dark = next.get(Kind::Mermaid, &first, source, true).unwrap();
        assert!(!Arc::ptr_eq(&a, &dark));
        let edit = next
            .get(Kind::Mermaid, &first, "flowchart LR\n A --> C", false)
            .unwrap();
        assert!(!Arc::ptr_eq(&a, &edit));
        assert!(render("sequenceDiagram\n Alice->>Bob: Hello", true).is_ok());
    }
    #[test]
    fn errors_and_limits_retain_source_fallback() {
        assert!(render("invalid !!!", false).is_err());
        assert!(render(&"A".repeat(16385), false).is_err());
        let mut page = Cache::default();
        let old = Cache::default();
        for n in 0..16 {
            assert!(
                page.get(Kind::Mermaid, &old, &format!("invalid {n}"), false)
                    .is_err()
            );
        }
        assert!(
            matches!(page.get(Kind::Mermaid, &old,"graph LR; A-->B",false),Err(e) if e.contains("Too many"))
        );
    }
}
