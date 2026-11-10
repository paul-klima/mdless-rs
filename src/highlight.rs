use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use std::sync::LazyLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

const DEFAULT_THEME: &str = "base16-ocean.dark";

/// Syntax definitions, loaded once per process. syntect compiles each
/// syntax's regexes lazily inside the set, so sharing one set means the
/// regexes are compiled only once, not on every render/resize.
static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// The highlighting theme, resolved once per process.
static THEME: LazyLock<Option<Theme>> = LazyLock::new(|| {
    let mut themes = ThemeSet::load_defaults().themes;
    themes.remove(DEFAULT_THEME)
});

/// Highlight a code block. Returns one styled line per source line.
///
/// `lang` is the language hint (e.g. "rust", "python"); it is matched
/// case-insensitively against syntax names and file extensions. Unknown
/// languages fall back to plain text. A trailing newline does not produce an
/// extra empty line, but a real trailing blank line is kept.
pub fn highlight_code(code: &str, lang: &str) -> Vec<StyledLine> {
    let syntax_set = &*SYNTAX_SET;
    let lang = lang.to_ascii_lowercase();
    let syntax = if lang.is_empty() {
        None
    } else {
        syntax_set.find_syntax_by_token(&lang)
    }
    .unwrap_or_else(|| syntax_set.find_syntax_plain_text());

    let Some(theme) = THEME.as_ref() else {
        return code
            .lines()
            .map(|l| StyledLine::new(vec![StyledSpan::plain(l)]))
            .collect();
    };
    let mut h = HighlightLines::new(syntax, theme);
    let mut lines = Vec::new();

    // The `newlines` syntax set requires each line to keep its trailing `\n`;
    // otherwise scopes that end at end-of-line (line comments, some strings)
    // never close and bleed into the following lines.
    for line in LinesWithEndings::from(code) {
        let content = line.strip_suffix('\n').unwrap_or(line);
        // On a highlighter error keep the text rather than dropping it.
        let spans: Vec<StyledSpan> = h.highlight_line(line, syntax_set).map_or_else(
            |_| vec![StyledSpan::plain(content)],
            |regions| {
                regions
                    .into_iter()
                    .filter_map(|(style, text)| {
                        let text = text.strip_suffix('\n').unwrap_or(text);
                        (!text.is_empty())
                            .then(|| StyledSpan::new(text, syntect_to_span_style(style)))
                    })
                    .collect()
            },
        );

        if spans.is_empty() {
            lines.push(StyledLine::new(vec![StyledSpan::plain("")]));
        } else {
            lines.push(StyledLine::new(spans));
        }
    }

    lines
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
        let lines = highlight_code("hello world", "txt");
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_rust_highlight() {
        let lines = highlight_code("fn main() {}\n", "rust");
        assert!(!lines.is_empty());
        // Should have some styled spans
        assert!(!lines[0].spans.is_empty());
    }

    #[test]
    fn test_unknown_language() {
        let lines = highlight_code("some code", "notareallang");
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_empty_code() {
        let lines = highlight_code("", "rust");
        assert!(lines.len() <= 1);
    }

    #[test]
    fn test_trailing_newline_trimmed() {
        let lines = highlight_code("fn main() {}\n", "rust");
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].plain_text().is_empty());
    }

    #[test]
    fn test_real_trailing_blank_line_kept() {
        let lines = highlight_code("a\n\n", "txt");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].plain_text(), "");
    }

    #[test]
    fn test_no_newline_in_output() {
        let lines = highlight_code("x = 1\ny = 2\n", "python");
        for l in &lines {
            assert!(!l.plain_text().contains('\n'));
        }
    }

    /// Regression: a line comment's scope must end at the newline. Before the
    /// fix, lines were fed without `\n`, so the following line was coloured
    /// as a comment too.
    #[test]
    fn test_line_comment_does_not_bleed() {
        for (lang, code) in [
            ("python", "# comment\nx = 1\n"),
            ("bash", "# comment\necho hi\n"),
            ("js", "// comment\nlet x = 1;\n"),
        ] {
            let lines = highlight_code(code, lang);
            assert_eq!(lines.len(), 2, "{lang}");
            let comment_fg = lines[0].spans[0].style.fg;
            let next_fg = lines[1].spans[0].style.fg;
            assert_ne!(
                comment_fg, next_fg,
                "{lang}: comment colour bled into line 2"
            );
        }
    }

    #[test]
    fn test_language_case_insensitive() {
        let lower = highlight_code("fn main() {}\n", "rust");
        let upper = highlight_code("fn main() {}\n", "Rust");
        assert_eq!(lower[0].spans.len(), upper[0].spans.len());
        assert!(upper[0].spans.len() > 1, "Rust should be highlighted");
    }
}
