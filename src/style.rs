use std::sync::Arc;

use crossterm::style::{Attribute, Color, ContentStyle};

use crate::theme::{self, ColorDepth, Rgb};

/// Shape of an underline. Non-plain shapes are only written when the
/// terminal supports styled underlines; otherwise a plain underline is used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UnderlineStyle {
    #[default]
    Plain,
    Dotted,
    /// Supported by the writer; no role uses it yet.
    #[allow(dead_code)]
    Curly,
}

/// How styles are written: the colour depth and whether styled underlines
/// (shape and colour) are supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    pub depth: ColorDepth,
    pub styled_underline: bool,
}

impl Output {
    pub const TRUECOLOR: Self = Self {
        depth: ColorDepth::TrueColor,
        styled_underline: false,
    };
    pub const MONO: Self = Self {
        depth: ColorDepth::Mono,
        styled_underline: false,
    };

    /// Convert a colour to this output's depth; `None` when colours are off.
    pub fn color(self, color: Color) -> Option<Color> {
        match (self.depth, Rgb::from_color(color)) {
            (ColorDepth::Mono, _) => None,
            (ColorDepth::TrueColor, _) | (_, None) => Some(color),
            (ColorDepth::Ansi256, Some(rgb)) => Some(Color::AnsiValue(theme::quantize_256(rgb))),
            (ColorDepth::Ansi16, Some(rgb)) => Some(theme::nearest_ansi16(rgb)),
        }
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub underline_style: UnderlineStyle,
    pub underline_color: Option<Color>,
    pub strikethrough: bool,
    pub dim: bool,
}

impl SpanStyle {
    /// No colours, no attributes (usable in `const` context, unlike `Default`).
    pub const PLAIN: Self = Self {
        fg: None,
        bg: None,
        bold: false,
        italic: false,
        underline: false,
        underline_style: UnderlineStyle::Plain,
        underline_color: None,
        strikethrough: false,
        dim: false,
    };

    /// Only a foreground colour.
    pub const fn fg(color: Color) -> Self {
        Self {
            fg: Some(color),
            ..Self::PLAIN
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub const fn dim(mut self) -> Self {
        self.dim = true;
        self
    }

    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// A dotted underline in `color` (plain underline where unsupported).
    pub const fn dotted_underline(mut self, color: Option<Color>) -> Self {
        self.underline = true;
        self.underline_style = UnderlineStyle::Dotted;
        self.underline_color = color;
        self
    }

    pub const fn on(mut self, bg: Color) -> Self {
        self.bg = Some(bg);
        self
    }

    pub fn to_content_style(self, out: Output) -> ContentStyle {
        let mut s = ContentStyle::new();
        s.foreground_color = self.fg.and_then(|c| out.color(c));
        s.background_color = self.bg.and_then(|c| out.color(c));
        if self.bold {
            s.attributes.set(Attribute::Bold);
        }
        if self.italic {
            s.attributes.set(Attribute::Italic);
        }
        if self.underline {
            let attr = match (out.styled_underline, self.underline_style) {
                (true, UnderlineStyle::Dotted) => Attribute::Underdotted,
                (true, UnderlineStyle::Curly) => Attribute::Undercurled,
                _ => Attribute::Underlined,
            };
            s.attributes.set(attr);
            if out.styled_underline {
                s.underline_color = self.underline_color.and_then(|c| out.color(c));
            }
        }
        if self.strikethrough {
            s.attributes.set(Attribute::CrossedOut);
        }
        if self.dim {
            s.attributes.set(Attribute::Dim);
        }
        s
    }

    pub fn merge_over(&self, base: &Self) -> Self {
        Self {
            fg: self.fg.or(base.fg),
            bg: self.bg.or(base.bg),
            bold: self.bold || base.bold,
            italic: self.italic || base.italic,
            underline: self.underline || base.underline,
            underline_style: if self.underline {
                self.underline_style
            } else {
                base.underline_style
            },
            underline_color: if self.underline {
                self.underline_color
            } else {
                base.underline_color
            },
            strikethrough: self.strikethrough || base.strikethrough,
            dim: self.dim || base.dim,
        }
    }

    pub const fn with_search_highlight(mut self) -> Self {
        self.bg = Some(Color::Rgb {
            r: 100,
            g: 80,
            b: 30,
        });
        self.fg = Some(Color::Rgb {
            r: 240,
            g: 235,
            b: 220,
        });
        self
    }

    pub const fn with_current_search_highlight(mut self) -> Self {
        self.bg = Some(Color::Rgb {
            r: 180,
            g: 120,
            b: 30,
        });
        self.fg = Some(Color::Rgb {
            r: 240,
            g: 235,
            b: 220,
        });
        self
    }
}

#[derive(Debug, Clone)]
pub struct StyledSpan {
    pub text: String,
    pub style: SpanStyle,
    /// OSC 8 hyperlink target (already sanitized, see [`hyperlink_target`]).
    pub link: Option<Arc<str>>,
}

impl StyledSpan {
    pub fn new(text: impl Into<String>, style: SpanStyle) -> Self {
        Self {
            text: text.into(),
            style,
            link: None,
        }
    }

    /// A span with other text but the same style and link (for wrapping,
    /// truncation and padding of an existing span).
    pub fn with_text(&self, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: self.style,
            link: self.link.clone(),
        }
    }

    /// Whether `other` has the same style and link (so the two can merge).
    pub fn same_format(&self, style: SpanStyle, link: Option<&Arc<str>>) -> bool {
        self.style == style && self.link.as_ref() == link
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self::new(text, SpanStyle::default())
    }

    pub fn display_width(&self) -> usize {
        use unicode_width::UnicodeWidthStr;
        UnicodeWidthStr::width(self.text.as_str())
    }
}

// Used by the parser from T7.4 on.
#[allow(dead_code)]
/// Longest URL that is turned into an OSC 8 hyperlink.
const MAX_LINK_LEN: usize = 2048;
#[allow(dead_code)]
/// URL schemes a terminal can open.
const LINK_SCHEMES: [&str; 5] = ["http://", "https://", "mailto:", "ftp://", "file://"];

/// The OSC 8 target for a link URL, or `None` if it should not be a
/// hyperlink: relative or unknown-scheme URLs, overlong URLs, and URLs with
/// control characters. Spaces and non-ASCII bytes are percent-encoded so
/// the result is printable ASCII and cannot end the escape sequence.
#[allow(dead_code)]
pub fn hyperlink_target(url: &str) -> Option<Arc<str>> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !LINK_SCHEMES.iter().any(|s| lower.starts_with(s)) || url.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        match b {
            0x21..=0x7e => out.push(char::from(b)),
            b' ' | 0x80..=0xff => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
            _ => return None,
        }
    }
    (out.len() <= MAX_LINK_LEN).then(|| Arc::from(out))
}

#[derive(Debug, Clone)]
pub struct StyledLine {
    pub spans: Vec<StyledSpan>,
    /// Total display width of all spans. Read by `mermaid.rs` tests; kept
    /// for the pager to clip lines.
    #[allow(dead_code)]
    pub display_width: usize,
}

impl StyledLine {
    pub fn new(spans: Vec<StyledSpan>) -> Self {
        let display_width = spans.iter().map(StyledSpan::display_width).sum();
        Self {
            spans,
            display_width,
        }
    }

    pub const fn empty() -> Self {
        Self {
            spans: vec![],
            display_width: 0,
        }
    }

    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A line in a rendered document.
#[derive(Debug, Clone)]
pub enum DocumentLine {
    /// A normal styled text line.
    Text(StyledLine),
}

pub struct Document {
    /// All document content — one entry per terminal row.
    pub doc_lines: Vec<DocumentLine>,
}

impl Document {
    pub const fn from_document_lines(doc_lines: Vec<DocumentLine>) -> Self {
        Self { doc_lines }
    }

    /// Build a document from text-only lines (used by tests).
    #[cfg(test)]
    pub fn from_lines(lines: Vec<StyledLine>) -> Self {
        Self::from_document_lines(lines.into_iter().map(DocumentLine::Text).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_span_style_default() {
        let s = SpanStyle::default();
        assert_eq!(s.fg, None);
        assert!(!s.bold);
    }

    #[test]
    fn test_styled_line_plain_text() {
        let line = StyledLine::new(vec![
            StyledSpan::plain("hello "),
            StyledSpan::new(
                "world",
                SpanStyle {
                    bold: true,
                    ..Default::default()
                },
            ),
        ]);
        assert_eq!(line.plain_text(), "hello world");
    }

    #[test]
    fn test_no_color() {
        let style = SpanStyle {
            fg: Some(Color::Red),
            bold: true,
            ..Default::default()
        };
        let cs = style.to_content_style(Output::MONO);
        assert_eq!(cs.foreground_color, None);
        assert!(cs.attributes.has(Attribute::Bold));
    }

    #[test]
    fn test_merge_over_precedence() {
        let self_style = SpanStyle {
            fg: Some(Color::Red),
            ..Default::default()
        };
        let base_style = SpanStyle {
            fg: Some(Color::Blue),
            ..Default::default()
        };
        let merged = self_style.merge_over(&base_style);
        assert_eq!(merged.fg, Some(Color::Red));
    }

    #[test]
    fn test_with_search_highlight() {
        let style = SpanStyle::default().with_search_highlight();
        assert_eq!(
            style.bg,
            Some(Color::Rgb {
                r: 100,
                g: 80,
                b: 30
            })
        );
        assert_eq!(
            style.fg,
            Some(Color::Rgb {
                r: 240,
                g: 235,
                b: 220
            })
        );
    }

    #[test]
    fn test_depth_conversion() {
        let style = SpanStyle::fg(Color::Rgb { r: 255, g: 0, b: 0 }).on(Color::DarkBlue);
        let at = |depth| {
            style.to_content_style(Output {
                depth,
                styled_underline: false,
            })
        };
        let tc = at(ColorDepth::TrueColor);
        assert_eq!(tc.foreground_color, Some(Color::Rgb { r: 255, g: 0, b: 0 }));
        let c256 = at(ColorDepth::Ansi256);
        assert_eq!(c256.foreground_color, Some(Color::AnsiValue(196)));
        assert_eq!(c256.background_color, Some(Color::DarkBlue), "named kept");
        let c16 = at(ColorDepth::Ansi16);
        assert_eq!(c16.foreground_color, Some(Color::Red));
        let mono = at(ColorDepth::Mono);
        assert_eq!(mono.foreground_color, None);
        assert_eq!(mono.background_color, None);
    }

    #[test]
    fn test_styled_underline() {
        let grey = Color::Rgb { r: 9, g: 9, b: 9 };
        let style = SpanStyle::PLAIN.dotted_underline(Some(grey));
        let fancy = style.to_content_style(Output {
            depth: ColorDepth::TrueColor,
            styled_underline: true,
        });
        assert!(fancy.attributes.has(Attribute::Underdotted));
        assert_eq!(fancy.underline_color, Some(grey));
        let plain = style.to_content_style(Output::TRUECOLOR);
        assert!(plain.attributes.has(Attribute::Underlined));
        assert!(!plain.attributes.has(Attribute::Underdotted));
        assert_eq!(plain.underline_color, None);
    }

    #[test]
    fn test_hyperlink_target() {
        assert_eq!(
            hyperlink_target("https://example.com/a?b=1#c").as_deref(),
            Some("https://example.com/a?b=1#c")
        );
        assert_eq!(
            hyperlink_target("HTTPS://x.org/a b/ü").as_deref(),
            Some("HTTPS://x.org/a%20b/%C3%BC")
        );
        assert!(hyperlink_target("mailto:a@b.c").is_some());
        for bad in [
            "relative/path.md",
            "#anchor",
            "javascript:alert(1)",
            "https://x\x1b]8;;evil\x1b\\",
            "https://x\u{9b}y",
            "https://x\ny",
        ] {
            assert!(hyperlink_target(bad).is_none(), "{bad:?}");
        }
        let long = format!("https://x.org/{}", "a".repeat(3000));
        assert!(hyperlink_target(&long).is_none());
    }

    #[test]
    fn test_with_text_keeps_link() {
        let mut span = StyledSpan::new("abc", SpanStyle::PLAIN.bold());
        span.link = hyperlink_target("https://a.b");
        let piece = span.with_text("a");
        assert_eq!(piece.text, "a");
        assert!(piece.style.bold);
        assert_eq!(piece.link, span.link);
    }

    #[test]
    fn test_unicode_display_width() {
        let span = StyledSpan::plain("你好");
        assert_eq!(span.display_width(), 4);
    }

    #[test]
    fn test_empty_styled_line_width() {
        let line = StyledLine::empty();
        assert_eq!(line.display_width, 0);
    }

    #[test]
    fn test_document_line_text_variant() {
        let line = DocumentLine::Text(StyledLine::new(vec![StyledSpan::plain("hello")]));
        assert!(matches!(line, DocumentLine::Text(_)));
    }

    #[test]
    fn test_document_from_lines_backward_compat() {
        let lines = vec![
            StyledLine::new(vec![StyledSpan::plain("abc")]),
            StyledLine::new(vec![StyledSpan::plain("de")]),
        ];
        let doc = Document::from_lines(lines);
        assert_eq!(doc.doc_lines.len(), 2);
    }
}
