use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crate::theme::{self, Rgb, Syntax, SyntaxMode, Theme};
use crossterm::style::Color;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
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

/// Lines longer than this (in bytes) are not highlighted. syntect is
/// superlinear on long lines (a 128 KB SQL line takes 15 s); real code
/// lines are far shorter, so only minified or generated lines are affected.
pub const MAX_HIGHLIGHT_LINE_BYTES: usize = 4 * 1024;

/// Highlighting budget per document, in bytes of code. syntect costs about
/// 1–3 µs per byte for typical code but up to about 10 µs per byte with
/// deeply nested input (JSON, LaTeX, CSS), and it runs again on every
/// re-render (resize, `m`, links). Code blocks beyond this budget are shown
/// without highlighting; this bounds a render to roughly 1.3 s in the worst
/// case, and [`MAX_HIGHLIGHT_TIME`] bounds it further in the pager.
pub const MAX_HIGHLIGHT_DOC_BYTES: usize = 128 * 1024;

/// Wall-clock highlighting budget per render in the pager: once it is used
/// up, the rest of the code is shown without highlighting.
pub const MAX_HIGHLIGHT_TIME: Duration = Duration::from_millis(300);

/// What is left of the per-document highlighting budget: bytes of code and,
/// optionally, a deadline.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    bytes: usize,
    deadline: Option<Instant>,
}

impl Default for Budget {
    /// The byte budget only (deterministic output).
    fn default() -> Self {
        Self {
            bytes: MAX_HIGHLIGHT_DOC_BYTES,
            deadline: None,
        }
    }
}

impl Budget {
    /// The byte budget plus, with `time`, a deadline `time` from now.
    pub fn new(time: Option<Duration>) -> Self {
        Self {
            deadline: time.and_then(|t| Instant::now().checked_add(t)),
            ..Self::default()
        }
    }

    /// Is the deadline (if any) reached?
    fn expired(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

/// The code as plain lines, with the same line splitting as the highlighter.
fn plain_lines(code: &str) -> Vec<StyledLine> {
    LinesWithEndings::from(code)
        .map(|line| {
            let content = line.strip_suffix('\n').unwrap_or(line);
            StyledLine::new(vec![StyledSpan::plain(content)])
        })
        .collect()
}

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
///
/// A block larger than what is left of `budget` is returned unhighlighted
/// (and does not use the budget); otherwise its size is taken from it. Past
/// the budget's deadline, the rest of the code is left unhighlighted. A
/// line longer than [`MAX_HIGHLIGHT_LINE_BYTES`] and the rest of its block
/// are left unhighlighted.
pub fn highlight_code(
    code: &str,
    lang: &str,
    theme: &Theme,
    budget: &mut Budget,
) -> Vec<StyledLine> {
    if code.len() > budget.bytes || budget.expired() {
        return plain_lines(code);
    }
    budget.bytes -= code.len();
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
    let mut rest = code;
    for line in LinesWithEndings::from(code) {
        let content = line.strip_suffix('\n').unwrap_or(line);
        if line.len() > MAX_HIGHLIGHT_LINE_BYTES || budget.expired() {
            // Out of time, or syntect never sees this line, so its parse
            // state (an open string or comment) is unknown from here on:
            // the rest of the block stays plain.
            lines.extend(plain_lines(rest));
            break;
        }
        rest = rest.get(line.len()..).unwrap_or("");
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
        let lines = highlight_code("hello world", "txt", &Theme::dark(), &mut Budget::default());
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_rust_highlight() {
        let lines = highlight_code(
            "fn main() {}\n",
            "rust",
            &Theme::dark(),
            &mut Budget::default(),
        );
        assert!(!lines.is_empty());
        // Should have some styled spans
        assert!(!lines[0].spans.is_empty());
    }

    #[test]
    fn test_unknown_language() {
        let lines = highlight_code(
            "some code",
            "notareallang",
            &Theme::dark(),
            &mut Budget::default(),
        );
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_empty_code() {
        let lines = highlight_code("", "rust", &Theme::dark(), &mut Budget::default());
        assert!(lines.len() <= 1);
    }

    #[test]
    fn test_trailing_newline_trimmed() {
        let lines = highlight_code(
            "fn main() {}\n",
            "rust",
            &Theme::dark(),
            &mut Budget::default(),
        );
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].plain_text().is_empty());
    }

    #[test]
    fn test_real_trailing_blank_line_kept() {
        let lines = highlight_code("a\n\n", "txt", &Theme::dark(), &mut Budget::default());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].plain_text(), "");
    }

    #[test]
    fn test_no_newline_in_output() {
        let lines = highlight_code(
            "x = 1\ny = 2\n",
            "python",
            &Theme::dark(),
            &mut Budget::default(),
        );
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
            let lines = highlight_code(code, lang, &Theme::dark(), &mut Budget::default());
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
        let raw = highlight_code(
            "fn main() {}\n",
            "rust",
            &Theme::classic(),
            &mut Budget::default(),
        );
        let calm = highlight_code(
            "fn main() {}\n",
            "rust",
            &Theme::dark(),
            &mut Budget::default(),
        );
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
        let ansi = highlight_code(
            "// c\nfn main() {}\n",
            "rust",
            &Theme::ansi(),
            &mut Budget::default(),
        );
        for line in &ansi {
            for span in &line.spans {
                assert!(
                    !matches!(span.style.fg, Some(Color::Rgb { .. })),
                    "{span:?}"
                );
            }
        }
        let mono = highlight_code(
            "// c\nfn main() {}\n",
            "rust",
            &Theme::mono(),
            &mut Budget::default(),
        );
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
        let lower = highlight_code(
            "fn main() {}\n",
            "rust",
            &Theme::dark(),
            &mut Budget::default(),
        );
        let upper = highlight_code(
            "fn main() {}\n",
            "Rust",
            &Theme::dark(),
            &mut Budget::default(),
        );
        assert_eq!(lower[0].spans.len(), upper[0].spans.len());
        assert!(upper[0].spans.len() > 1, "Rust should be highlighted");
    }

    fn is_plain(lines: &[StyledLine]) -> bool {
        lines
            .iter()
            .all(|l| l.spans.len() == 1 && l.spans[0].style == SpanStyle::PLAIN)
    }

    #[test]
    fn test_long_line_not_highlighted() {
        let long = format!("let s = \"{}\";", "a".repeat(MAX_HIGHLIGHT_LINE_BYTES));
        let code = format!("fn main() {{}}\n{long}\nfn f() {{}}\n");
        let lines = highlight_code(&code, "rust", &Theme::dark(), &mut Budget::default());
        assert_eq!(lines.len(), 3);
        assert!(!is_plain(&lines[..1]));
        assert!(is_plain(&lines[1..2]));
        assert_eq!(lines[1].spans[0].text, long);
        // syntect never saw the long line, so its state is unknown after it
        assert!(is_plain(&lines[2..]));
        assert_eq!(lines[2].spans[0].text, "fn f() {}");
    }

    /// Review 2.1.1 render-1: a skipped long line that opens a multi-line
    /// string must not leave the rest of the block coloured as code (or
    /// code coloured as a string): the rest of the block is plain.
    #[test]
    fn test_long_line_opening_string_ends_highlighting() {
        let long = format!("s = \"\"\"{}", "x".repeat(MAX_HIGHLIGHT_LINE_BYTES));
        let code = format!("x = 1\n{long}\nstill inside the string\n\"\"\"\ndef f(): return 1\n");
        let lines = highlight_code(&code, "python", &Theme::dark(), &mut Budget::default());
        assert_eq!(lines.len(), 5);
        assert!(!is_plain(&lines[..1]));
        assert!(is_plain(&lines[1..]));
        assert_eq!(lines[4].plain_text(), "def f(): return 1");
    }

    #[test]
    fn test_block_over_budget_not_highlighted() {
        let mut budget = Budget {
            bytes: 20,
            deadline: None,
        };
        let big = "fn main() {}\nfn other() {}\n";
        let lines = highlight_code(big, "rust", &Theme::dark(), &mut budget);
        assert_eq!(lines.len(), 2);
        assert!(is_plain(&lines));
        assert_eq!(lines[1].spans[0].text, "fn other() {}");
        // The skipped block used nothing: a small one still fits.
        let small = highlight_code("fn main() {}\n", "rust", &Theme::dark(), &mut budget);
        assert!(!is_plain(&small));
        assert_eq!(budget.bytes, 20 - 13);
    }

    /// Review 2.1.1 render-2: past the deadline, code is shown plain.
    #[test]
    fn test_deadline_ends_highlighting() {
        let code = "fn main() {}\nfn other() {}\n";
        let mut budget = Budget::new(Some(Duration::ZERO));
        let lines = highlight_code(code, "rust", &Theme::dark(), &mut budget);
        assert_eq!(lines.len(), 2);
        assert!(is_plain(&lines));
        assert_eq!(budget.bytes, MAX_HIGHLIGHT_DOC_BYTES, "nothing used");
        let mut budget = Budget::new(Some(Duration::from_secs(3600)));
        let lines = highlight_code(code, "rust", &Theme::dark(), &mut budget);
        assert!(!is_plain(&lines));
        // without a deadline there is no time limit
        let mut budget = Budget::new(None);
        assert!(!is_plain(&highlight_code(
            code,
            "rust",
            &Theme::dark(),
            &mut budget
        )));
    }
}
