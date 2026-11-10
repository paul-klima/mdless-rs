use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crate::theme::{self, Rgb, Syntax, SyntaxMode, Theme};
use crossterm::style::Color;
use std::sync::LazyLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

/// Syntax definitions, loaded once per process. syntect compiles each
/// syntax's regexes lazily inside the set, so sharing one set means the
/// regexes are compiled only once, not on every render/resize.
static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// syntect's built-in highlighting themes, loaded once per process.
static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);

/// Highlight a code block. Returns one styled line per source line.
///
/// `lang` is the language hint (e.g. "rust", "python"); it is matched
/// case-insensitively against syntax names and file extensions. Unknown
/// languages fall back to plain text. A trailing newline does not produce an
/// extra empty line, but a real trailing blank line is kept.
///
/// Token colours follow the theme's [`Syntax`] settings: muted toward the
/// text colour, mapped to ANSI hues, or dropped (`mono`). syntect's
/// background colours are ignored; the code panel provides the background.
pub fn highlight_code(code: &str, lang: &str, theme: &Theme) -> Vec<StyledLine> {
    let syntax_set = &*SYNTAX_SET;
    let lang = lang.to_ascii_lowercase();
    let syntax = if lang.is_empty() {
        None
    } else {
        syntax_set.find_syntax_by_token(&lang)
    }
    .unwrap_or_else(|| syntax_set.find_syntax_plain_text());

    let syntax_style = theme.syntax;
    let Some(syn_theme) = THEMES.themes.get(syntax_style.theme) else {
        return code
            .lines()
            .map(|l| StyledLine::new(vec![StyledSpan::plain(l)]))
            .collect();
    };
    let mut h = HighlightLines::new(syntax, syn_theme);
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
                            .then(|| StyledSpan::new(text, token_style(style, syntax_style)))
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

/// The six ANSI hues by hue angle (red, yellow, green, cyan, blue, magenta).
const ANSI_HUES: [(f64, Color); 6] = [
    (0.0, Color::DarkRed),
    (60.0, Color::DarkYellow),
    (120.0, Color::DarkGreen),
    (180.0, Color::DarkCyan),
    (240.0, Color::Blue),
    (300.0, Color::DarkMagenta),
];

/// Map a token colour to an ANSI colour: greys become `None` (text colour)
/// or dark grey (comments and other dim tokens), colours the nearest hue.
fn ansi_for(c: Rgb) -> Option<Color> {
    let (hue, sat, light) = theme::to_hsl(c);
    if sat < 0.2 {
        return (light < 0.5).then_some(Color::DarkGrey);
    }
    let dist = |a: f64| {
        let d = (a - hue).rem_euclid(360.0);
        d.min(360.0 - d)
    };
    ANSI_HUES
        .iter()
        .min_by(|a, b| dist(a.0).total_cmp(&dist(b.0)))
        .map(|&(_, color)| color)
}

fn token_style(style: Style, syntax: Syntax) -> SpanStyle {
    let token = Rgb::new(style.foreground.r, style.foreground.g, style.foreground.b);
    let italic = style.font_style.contains(FontStyle::ITALIC);
    let fg = match syntax.mode {
        SyntaxMode::Rgb => Some(
            syntax
                .toward
                .map_or(token, |t| theme::mix(token, t, syntax.mute))
                .color(),
        ),
        SyntaxMode::Ansi => ansi_for(token),
        SyntaxMode::Mono => {
            return SpanStyle {
                italic,
                ..SpanStyle::PLAIN
            };
        }
    };
    SpanStyle {
        fg,
        bold: style.font_style.contains(FontStyle::BOLD),
        italic,
        underline: style.font_style.contains(FontStyle::UNDERLINE),
        ..SpanStyle::PLAIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plain_text_highlight() {
        let lines = highlight_code("hello world", "txt", &Theme::dark());
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_rust_highlight() {
        let lines = highlight_code("fn main() {}\n", "rust", &Theme::dark());
        assert!(!lines.is_empty());
        // Should have some styled spans
        assert!(!lines[0].spans.is_empty());
    }

    #[test]
    fn test_unknown_language() {
        let lines = highlight_code("some code", "notareallang", &Theme::dark());
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_empty_code() {
        let lines = highlight_code("", "rust", &Theme::dark());
        assert!(lines.len() <= 1);
    }

    #[test]
    fn test_trailing_newline_trimmed() {
        let lines = highlight_code("fn main() {}\n", "rust", &Theme::dark());
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].plain_text().is_empty());
    }

    #[test]
    fn test_real_trailing_blank_line_kept() {
        let lines = highlight_code("a\n\n", "txt", &Theme::dark());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].plain_text(), "");
    }

    #[test]
    fn test_no_newline_in_output() {
        let lines = highlight_code("x = 1\ny = 2\n", "python", &Theme::dark());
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
            let lines = highlight_code(code, lang, &Theme::dark());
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
    fn test_tokens_are_muted_toward_text() {
        let raw = highlight_code("fn main() {}\n", "rust", &Theme::classic());
        let calm = highlight_code("fn main() {}\n", "rust", &Theme::dark());
        let fg = theme::DARK_FG;
        let dist = |line: &StyledLine| -> u32 {
            line.spans
                .iter()
                .filter_map(|s| s.style.fg.and_then(Rgb::from_color))
                .map(|c| u32::from(c.r.abs_diff(fg.r)) + u32::from(c.g.abs_diff(fg.g)))
                .sum()
        };
        assert!(dist(&calm[0]) < dist(&raw[0]));
        assert!(calm[0].spans.iter().all(|s| s.style.bg.is_none()));
    }

    #[test]
    fn test_ansi_and_mono_syntax() {
        let ansi = highlight_code("// c\nfn main() {}\n", "rust", &Theme::ansi());
        for line in &ansi {
            for span in &line.spans {
                assert!(
                    !matches!(span.style.fg, Some(Color::Rgb { .. })),
                    "{span:?}"
                );
            }
        }
        let mono = highlight_code("// c\nfn main() {}\n", "rust", &Theme::mono());
        assert!(
            mono[0].spans.iter().any(|s| s.style.italic),
            "comment italic"
        );
        for line in &mono {
            assert!(line.spans.iter().all(|s| s.style.fg.is_none()));
        }
    }

    #[test]
    fn test_ansi_hue_mapping() {
        assert_eq!(ansi_for(Rgb::new(200, 60, 60)), Some(Color::DarkRed));
        assert_eq!(ansi_for(Rgb::new(60, 180, 70)), Some(Color::DarkGreen));
        assert_eq!(ansi_for(Rgb::new(100, 100, 100)), Some(Color::DarkGrey));
        assert_eq!(ansi_for(Rgb::new(200, 200, 200)), None);
    }

    #[test]
    fn test_language_case_insensitive() {
        let lower = highlight_code("fn main() {}\n", "rust", &Theme::dark());
        let upper = highlight_code("fn main() {}\n", "Rust", &Theme::dark());
        assert_eq!(lower[0].spans.len(), upper[0].spans.len());
        assert!(upper[0].spans.len() > 1, "Rust should be highlighted");
    }
}
