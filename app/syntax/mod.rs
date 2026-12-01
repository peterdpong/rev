//! Syntax highlighting with Tree-sitter: the grammars the app ships, their
//! highlight queries, and the colour of each capture name.
use std::ops::Range;

use gpui::{FontStyle, FontWeight, HighlightStyle, SharedString, rgb};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

mod language;
pub(crate) use language::language_name;

/// The grammar and highlight queries for a canonical language name (see
/// [`language_name`]), or `None` for plain text and languages
/// without a bundled grammar.
fn grammar(language: &str) -> Option<(tree_sitter::Language, &'static str, &'static str)> {
    Some(match language {
        "rust" => (
            tree_sitter_rust::LANGUAGE.into(),
            include_str!("queries/rust/highlights.scm"),
            "",
        ),
        "javascript" => (
            tree_sitter_javascript::LANGUAGE.into(),
            include_str!("queries/javascript/highlights.scm"),
            tree_sitter_javascript::LOCALS_QUERY,
        ),
        "typescript" => (
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            include_str!("queries/typescript/highlights.scm"),
            tree_sitter_typescript::LOCALS_QUERY,
        ),
        "tsx" => (
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_typescript::LOCALS_QUERY,
        ),
        "python" => (
            tree_sitter_python::LANGUAGE.into(),
            tree_sitter_python::HIGHLIGHTS_QUERY,
            "",
        ),
        "json" => (
            tree_sitter_json::LANGUAGE.into(),
            include_str!("queries/json/highlights.scm"),
            "",
        ),
        "markdown" => (
            tree_sitter_md::LANGUAGE.into(),
            include_str!("queries/markdown/highlights.scm"),
            "",
        ),
        _ => return None,
    })
}

/// Splits text into the capture names of one language. Building one compiles the
/// language's queries, so callers keep one per language.
pub(crate) struct SyntaxHighlighter {
    config: Option<HighlightConfiguration>,
    names: Vec<SharedString>,
    highlighter: Highlighter,
}

impl SyntaxHighlighter {
    pub fn new(language: &str) -> Self {
        // Injections are omitted: diff hunks are independent fragments, and code
        // blocks are highlighted in their own language only.
        let config = grammar(language).and_then(|(grammar, highlights, locals)| {
            HighlightConfiguration::new(grammar, language, highlights, "", locals).ok()
        });
        let mut names = Vec::new();
        let config = config.map(|mut config| {
            names = config
                .query
                .capture_names()
                .iter()
                .map(|name| SharedString::from((*name).to_owned()))
                .collect();
            config.configure(&names);
            config
        });
        Self {
            config,
            names,
            highlighter: Highlighter::new(),
        }
    }

    /// The innermost capture name of each highlighted byte range of `text`.
    pub fn capture_names(&mut self, text: &str) -> Vec<(Range<usize>, SharedString)> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        let Ok(events) = self
            .highlighter
            .highlight(config, text.as_bytes(), None, |_| None)
        else {
            return Vec::new();
        };
        let mut stack = Vec::new();
        let mut captures = Vec::new();
        for event in events {
            match event {
                Ok(HighlightEvent::HighlightStart(highlight)) => stack.push(highlight.0),
                Ok(HighlightEvent::HighlightEnd) => {
                    stack.pop();
                }
                Ok(HighlightEvent::Source { start, end }) => {
                    if let Some(name) = stack.last().and_then(|ix| self.names.get(*ix)) {
                        captures.push((start..end, name.clone()));
                    }
                }
                Err(_) => break,
            }
        }
        captures
    }
}

/// The style of a capture name. A dotted name without its own style falls back
/// to its first segment, so `keyword.control` is styled like `keyword`.
///
/// Colours are the dark theme gpui-component shipped, which the app used until
/// it owned highlighting.
pub(crate) fn style(name: &str) -> Option<HighlightStyle> {
    let color = |hex: u32| HighlightStyle {
        color: Some(rgb(hex).into()),
        ..HighlightStyle::default()
    };
    Some(match name {
        "attribute" => color(0x7faef9),
        "boolean" | "constant" | "number" => color(0xcc9e00),
        "comment" | "comment.doc" => color(0x9d9d9d),
        "constructor" | "type" => color(0xcba6f7),
        "embedded" => color(0xcaccca),
        "emphasis" => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..HighlightStyle::default()
        },
        "emphasis.strong" => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        },
        "function" => color(0xb3c5f3),
        "keyword" => color(0x87b1f6),
        "link_text" => HighlightStyle {
            font_style: Some(FontStyle::Normal),
            ..color(0x419cff)
        },
        "link_uri" => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..color(0x7faef9)
        },
        "string"
        | "string.special"
        | "string.special.symbol"
        | "text.literal"
        | "text.code.span" => color(0xa3e09f),
        "string.escape" | "string.regex" => color(0x68dc7c),
        "tag" | "variable.special" => color(0x419cff),
        "title" => HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..color(0xcc9e00)
        },
        "property" => color(0xbcc4e0),
        _ => {
            let (prefix, _) = name.split_once('.')?;
            return style(prefix);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_grammar_compiles_its_queries() {
        for language in [
            "rust",
            "javascript",
            "typescript",
            "tsx",
            "python",
            "json",
            "markdown",
        ] {
            let mut highlighter = SyntaxHighlighter::new(language);
            assert!(highlighter.config.is_some(), "{language}");
            let _ = highlighter.capture_names("x");
        }
        assert!(SyntaxHighlighter::new("text").config.is_none());
    }

    #[test]
    fn rust_keywords_and_strings_are_styled() {
        let text = "fn main() { let s = \"hi\"; }";
        let captures = SyntaxHighlighter::new("rust").capture_names(text);
        let name_at = |needle: &str| {
            let start = text.find(needle).unwrap();
            captures
                .iter()
                .find(|(range, _)| range.start == start)
                .map(|(_, name)| name.to_string())
        };
        assert_eq!(name_at("fn").as_deref(), Some("keyword"));
        assert_eq!(name_at("\"hi\"").as_deref(), Some("string"));
        assert_eq!(style("keyword.control"), style("keyword"));
        assert_eq!(style("nothing"), None);
    }
}
