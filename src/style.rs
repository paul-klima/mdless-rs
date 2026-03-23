use crossterm::style::{Attribute, Color, ContentStyle, StyledContent};

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub dim: bool,
}

impl SpanStyle {
    pub fn to_content_style(self, no_color: bool) -> ContentStyle {
        let mut s = ContentStyle::new();
        if !no_color {
            if let Some(fg) = self.fg {
                s.foreground_color = Some(fg);
            }
            if let Some(bg) = self.bg {
                s.background_color = Some(bg);
            }
        }
        if self.bold {
            s.attributes.set(Attribute::Bold);
        }
        if self.italic {
            s.attributes.set(Attribute::Italic);
        }
        if self.underline {
            s.attributes.set(Attribute::Underlined);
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
}

impl StyledSpan {
    pub fn new(text: impl Into<String>, style: SpanStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self::new(text, SpanStyle::default())
    }

    pub fn to_styled_content(&self, no_color: bool) -> StyledContent<String> {
        let cs = self.style.to_content_style(no_color);
        StyledContent::new(cs, self.text.clone())
    }

    pub fn display_width(&self) -> usize {
        use unicode_width::UnicodeWidthStr;
        UnicodeWidthStr::width(self.text.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct StyledLine {
    pub spans: Vec<StyledSpan>,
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
    #[allow(dead_code)]
    pub plain_text: String,
    #[allow(dead_code)]
    pub plain_line_offsets: Vec<usize>,
}

impl Document {
    pub fn from_document_lines(input_lines: Vec<DocumentLine>) -> Self {
        let mut doc_lines = Vec::new();
        let mut plain_text = String::new();
        let mut plain_line_offsets = Vec::new();

        for doc_line in input_lines {
            let DocumentLine::Text(ref line) = doc_line;
            plain_line_offsets.push(plain_text.len());
            plain_text.push_str(&line.plain_text());
            plain_text.push('\n');
            doc_lines.push(doc_line);
        }

        Self {
            doc_lines,
            plain_text,
            plain_line_offsets,
        }
    }

    /// Build a document from text-only lines (backward compatible).
    #[allow(dead_code)]
    pub fn from_lines(lines: Vec<StyledLine>) -> Self {
        let input: Vec<DocumentLine> = lines.into_iter().map(DocumentLine::Text).collect();
        Self::from_document_lines(input)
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
    fn test_document_plain_text_offsets() {
        let lines = vec![
            StyledLine::new(vec![StyledSpan::plain("abc")]),
            StyledLine::new(vec![StyledSpan::plain("de")]),
        ];
        let doc = Document::from_lines(lines);
        assert_eq!(doc.plain_text, "abc\nde\n");
        assert_eq!(doc.plain_line_offsets, vec![0, 4]);
    }

    #[test]
    fn test_no_color() {
        let style = SpanStyle {
            fg: Some(Color::Red),
            bold: true,
            ..Default::default()
        };
        let cs = style.to_content_style(true);
        assert_eq!(cs.foreground_color, None);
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
        assert_eq!(doc.plain_text, "abc\nde\n");
        assert_eq!(doc.plain_line_offsets, vec![0, 4]);
    }
}
