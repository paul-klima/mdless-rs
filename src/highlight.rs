use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, ThemeSet};
use syntect::parsing::SyntaxSet;

const DEFAULT_THEME: &str = "base16-ocean.dark";

pub struct Highlighter {
    syntax_set: SyntaxSet,
    theme_set: ThemeSet,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            syntax_set: SyntaxSet::load_defaults_newlines(),
            theme_set: ThemeSet::load_defaults(),
        }
    }

    /// Highlight a code block. Returns styled lines.
    /// `lang` is the language hint (e.g., "rust", "python").
    pub fn highlight_code(&self, code: &str, lang: &str) -> Vec<StyledLine> {
        let syntax = self
            .syntax_set
            .find_syntax_by_token(lang)
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());

        let Some(theme) = self.theme_set.themes.get(DEFAULT_THEME) else {
            return vec![StyledLine::new(vec![StyledSpan::plain(code.to_owned())])];
        };
        let mut h = HighlightLines::new(syntax, theme);
        let mut lines = Vec::new();

        for line in code.lines() {
            let regions = h.highlight_line(line, &self.syntax_set).unwrap_or_default();

            let spans: Vec<StyledSpan> = regions
                .into_iter()
                .map(|(style, text)| StyledSpan::new(text, syntect_to_span_style(style)))
                .collect();

            if spans.is_empty() {
                lines.push(StyledLine::new(vec![StyledSpan::plain("")]));
            } else {
                lines.push(StyledLine::new(spans));
            }
        }

        // If code ends with a newline, the last split will be empty — don't add extra blank line
        if code.ends_with('\n') && lines.last().is_some_and(|l| l.plain_text().is_empty()) {
            lines.pop();
        }

        lines
    }
}

const fn syntect_to_span_style(style: Style) -> SpanStyle {
    let fg = Color::Rgb {
        r: style.foreground.r,
        g: style.foreground.g,
        b: style.foreground.b,
    };
    SpanStyle {
        fg: Some(fg),
        bg: None, // We handle code block bg separately
        bold: style.font_style.contains(FontStyle::BOLD),
        italic: style.font_style.contains(FontStyle::ITALIC),
        underline: style.font_style.contains(FontStyle::UNDERLINE),
        strikethrough: false,
        dim: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plain_text_highlight() {
        let h = Highlighter::new();
        let lines = h.highlight_code("hello world", "txt");
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_rust_highlight() {
        let h = Highlighter::new();
        let lines = h.highlight_code("fn main() {}\n", "rust");
        assert!(!lines.is_empty());
        // Should have some styled spans
        assert!(!lines[0].spans.is_empty());
    }

    #[test]
    fn test_unknown_language() {
        let h = Highlighter::new();
        let lines = h.highlight_code("some code", "notareallang");
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_empty_code() {
        let h = Highlighter::new();
        let lines = h.highlight_code("", "rust");
        assert!(lines.len() <= 1);
    }

    #[test]
    fn test_trailing_newline_trimmed() {
        let h = Highlighter::new();
        let lines = h.highlight_code("fn main() {}\n", "rust");
        if let Some(last) = lines.last() {
            assert!(!last.plain_text().is_empty());
        }
    }
}
