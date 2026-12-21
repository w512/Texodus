use gpui_component::highlighter::LanguageRegistry;

/// The pinned Kit supports fixed injection languages; map supported fence labels to those rules.
pub(super) fn init() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let registry = LanguageRegistry::singleton();
        // Upstream TSX has only the TypeScript-specific query. Include its JavaScript token rules.
        if let (Some(mut tsx), Some(typescript)) =
            (registry.language("tsx"), registry.language("typescript"))
        {
            tsx.highlights = typescript.highlights;
            registry.register("tsx", &tsx);
        }
        let mut config = registry
            .language("markdown")
            .expect("Markdown grammar enabled");
        let mut query = config.injections.to_string();
        for (language, aliases) in [
            ("rust", "rust|rs"),
            ("javascript", "javascript|js|jsx"),
            ("typescript", "typescript|ts"),
            ("tsx", "tsx"),
            ("json", "json"),
            ("python", "python|py"),
            ("bash", "bash|sh|shell|zsh"),
            ("html", "html"),
            ("css", "css"),
            ("yaml", "yaml|yml"),
            ("toml", "toml"),
        ] {
            if registry.language(language).is_none() {
                continue;
            }
            if !config
                .injection_languages
                .iter()
                .any(|name| name == language)
            {
                config.injection_languages.push(language.into());
            }
            query.push_str(&format!(
                r#"
((fenced_code_block
    (info_string (language) @_fence_language)
    (code_fence_content) @injection.content)
 (#match? @_fence_language "(?i)^({aliases})$")
 (#set! injection.language "{language}"))
"#
            ));
        }
        // The upstream literal capture spans the entire fence and would cover injected token colors.
        config.highlights = config
            .highlights
            .replace("  (fenced_code_block)\n", "")
            .into();
        config.injections = query.into();
        registry.register("markdown", &config);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::{
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::Rope,
    };

    #[test]
    fn fenced_languages_use_their_own_token_colors() {
        init();
        let theme = HighlightTheme::default_light();
        for (label, language, code, token) in [
            (
                "PY",
                "python",
                "def greet(name):\n    return 'Hello'",
                "def",
            ),
            ("rs", "rust", "fn main() { let n = 42; }", "fn"),
            ("js", "javascript", "const answer = 42;", "const"),
            ("tsx", "tsx", "const element = <div />;", "const"),
        ] {
            let prefix = format!("~~~{label}\n");
            let markdown = format!("{prefix}{code}\n~~~\n");
            let mut plain = SyntaxHighlighter::new(language);
            assert!(plain.update(None, &Rope::from(code), None));
            let expected = plain.styles(&(0..token.len()), &theme)[0].1.color;
            assert!(expected.is_some(), "{language} keyword must have a color");
            let mut injected = SyntaxHighlighter::new("markdown");
            assert!(injected.update(None, &Rope::from(markdown.as_str()), None));
            let at = prefix.len();
            let styles = injected.styles(&(at..at + token.len()), &theme);
            assert_eq!(styles[0].1.color, expected, "fence label {label}");
        }
    }

    #[test]
    fn unicode_styles_during_background_parse() {
        use tree_sitter::{InputEdit, Point};
        init();
        let theme = HighlightTheme::default_light();
        let mut h = SyntaxHighlighter::new("markdown");
        let body = format!(
            "### 🔥 Снимать сейчас\n\n**Привет**\n\n{}",
            "Тест **🔥**\n\n".repeat(900)
        );
        let old = format!("\n{body}");
        assert!(h.update(None, &Rope::from(old.as_str()), None));
        let delete = InputEdit {
            start_byte: 0,
            old_end_byte: 1,
            new_end_byte: 0,
            start_position: Point::new(0, 0),
            old_end_position: Point::new(1, 0),
            new_end_position: Point::new(0, 0),
        };
        let completed = h.update(
            Some(delete),
            &Rope::from(body.as_str()),
            Some(std::time::Duration::ZERO),
        );
        assert!(!completed);
        for (range, _) in h.styles(&(0..body.len()), &theme) {
            assert!(body.get(range.clone()).is_some(), "invalid style {range:?}");
        }
    }
}
