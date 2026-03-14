use crossterm::style::{Attribute, Color, ContentStyle, StyledContent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanStyle {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub dim: bool,
}

impl Default for SpanStyle {
    fn default() -> Self {
        Self {
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            dim: false,
        }
    }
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

    pub fn merge_over(&self, base: &SpanStyle) -> SpanStyle {
        SpanStyle {
            fg: self.fg.or(base.fg),
            bg: self.bg.or(base.bg),
            bold: self.bold || base.bold,
            italic: self.italic || base.italic,
            underline: self.underline || base.underline,
            strikethrough: self.strikethrough || base.strikethrough,
            dim: self.dim || base.dim,
        }
    }

    pub fn inverted(mut self) -> SpanStyle {
        let fg = self.fg.unwrap_or(Color::White);
        let bg = self.bg.unwrap_or(Color::Black);
        self.fg = Some(bg);
        self.bg = Some(fg);
        self
    }

    pub fn with_search_highlight(mut self) -> SpanStyle {
        self.bg = Some(Color::Yellow);
        self.fg = Some(Color::Black);
        self
    }

    pub fn with_current_search_highlight(mut self) -> SpanStyle {
        self.bg = Some(Color::Rgb { r: 255, g: 140, b: 0 });
        self.fg = Some(Color::Black);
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
    pub display_width: usize,
}

impl StyledLine {
    pub fn new(spans: Vec<StyledSpan>) -> Self {
        let display_width = spans.iter().map(|s| s.display_width()).sum();
        Self {
            spans,
            display_width,
        }
    }

    pub fn empty() -> Self {
        Self {
            spans: vec![],
            display_width: 0,
        }
    }

    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

pub struct Document {
    pub lines: Vec<StyledLine>,
    pub plain_text: String,
    pub plain_line_offsets: Vec<usize>,
}

impl Document {
    pub fn from_lines(lines: Vec<StyledLine>) -> Self {
        let mut plain_text = String::new();
        let mut plain_line_offsets = Vec::with_capacity(lines.len());
        for line in &lines {
            plain_line_offsets.push(plain_text.len());
            plain_text.push_str(&line.plain_text());
            plain_text.push('\n');
        }
        Self {
            lines,
            plain_text,
            plain_line_offsets,
        }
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
            StyledSpan::new("world", SpanStyle { bold: true, ..Default::default() }),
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
}
