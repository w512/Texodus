//! Navigation is indexed independently of the preview limit and layout mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub label: String,
    pub slug: String,
    pub line: usize,
    pub byte: usize,
}

#[derive(Default)]
pub struct Index {
    pub words: usize,
    pub headings: Vec<Heading>,
    pub colors: Vec<crate::markdown::Color>,
}

impl Index {
    pub fn build(text: &str) -> Self {
        Self::from_model(text, &crate::document::parse(text))
    }
    pub fn from_model(text: &str, model: &crate::document::Preview) -> Self {
        Self {
            words: text
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .count(),
            headings: model.headings.clone(),
            colors: crate::markdown::colors(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headings_have_exact_offsets_and_skip_metadata_and_code() {
        let text = "---\n# metadata\n---\n# Берег\n~~~js\n# hidden\n~~~~\n    # indented\n#tag\n  ### C# ###\n";
        let index = Index::build(text);
        assert_eq!(index.headings.len(), 2);
        let h = &index.headings[1];
        assert_eq!((h.label.as_str(), h.level, h.line), ("C#", 3, 9));
        assert_eq!(&text[h.byte..], "  ### C# ###\n");
        assert_eq!(Index::build("Привет, мир! 🌊\n42").words, 3);
        assert_eq!(Index::build("").words, 0);
    }
    #[test]
    fn index_covers_full_document() {
        let text = format!(
            "{}## Last\n{}",
            "line\n".repeat(100_000),
            "\x60\x60\x60\n# hidden\n"
        );
        assert_eq!(Index::build(&text).headings[0].line, 100_000);
        let index = Index::build(include_str!("../../../fixtures/basic.md"));
        assert_eq!((index.words, index.headings.len()), (106, 6));
    }
}
