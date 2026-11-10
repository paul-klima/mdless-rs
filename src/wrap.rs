use crate::style::{StyledLine, StyledSpan};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const ZWJ: char = '\u{200D}';

const fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

const fn is_emoji_modifier(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

/// Split `text` into approximate extended grapheme clusters, each paired with its
/// display width.
///
/// The project has no `unicode-segmentation` dependency, so this is a pragmatic
/// approximation that keeps together what matters for terminal layout: a base
/// character plus combining marks / variation selectors (any zero-width char),
/// emoji ZWJ sequences, skin-tone modifiers and regional-indicator flag pairs.
/// The width of a cluster is `UnicodeWidthStr::width` of the whole cluster, which
/// for unicode-width 0.2 treats ZWJ sequences and VS16 emoji as a single glyph.
pub fn graphemes(text: &str) -> Vec<(&str, usize)> {
    let mut out: Vec<(&str, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    let mut prev: Option<char> = None;
    let mut ri_count = 0usize;

    for (idx, c) in text.char_indices() {
        let joins = !c.is_control()
            && prev.is_some_and(|p| {
                !p.is_control()
                    && (p == ZWJ
                        || c == ZWJ
                        || UnicodeWidthChar::width(c) == Some(0)
                        || is_emoji_modifier(c)
                        || (is_regional_indicator(c) && ri_count % 2 == 1))
            });
        if !joins {
            if let Some(st) = start {
                let cluster = &text[st..idx];
                out.push((cluster, UnicodeWidthStr::width(cluster)));
            }
            start = Some(idx);
            ri_count = 0;
        }
        if is_regional_indicator(c) {
            ri_count += 1;
        } else {
            ri_count = 0;
        }
        prev = Some(c);
    }
    if let Some(st) = start {
        let cluster = &text[st..];
        out.push((cluster, UnicodeWidthStr::width(cluster)));
    }
    out
}

/// Display width of `text`, measured cluster by cluster (see [`graphemes`]).
pub fn display_width(text: &str) -> usize {
    graphemes(text).iter().map(|&(_, w)| w).sum()
}

/// A piece of a word: one cluster with the span it came from (for the
/// style and link).
struct Piece<'a> {
    text: &'a str,
    width: usize,
    span: &'a StyledSpan,
}

enum Token<'a> {
    /// A run of non-whitespace clusters, possibly spanning several styled spans.
    Word(Vec<Piece<'a>>),
    Space(&'a StyledSpan),
    Newline,
}

fn tokenize(spans: &[StyledSpan]) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut word: Vec<Piece<'_>> = Vec::new();
    for span in spans {
        for (cluster, width) in graphemes(&span.text) {
            match cluster {
                " " | "\t" => {
                    if !word.is_empty() {
                        tokens.push(Token::Word(std::mem::take(&mut word)));
                    }
                    tokens.push(Token::Space(span));
                }
                "\n" => {
                    if !word.is_empty() {
                        tokens.push(Token::Word(std::mem::take(&mut word)));
                    }
                    tokens.push(Token::Newline);
                }
                _ => word.push(Piece {
                    text: cluster,
                    width,
                    span,
                }),
            }
        }
    }
    if !word.is_empty() {
        tokens.push(Token::Word(word));
    }
    tokens
}

/// Accumulates output lines, merging adjacent text with identical style.
struct LineBuilder {
    lines: Vec<StyledLine>,
    spans: Vec<StyledSpan>,
    width: usize,
    cont_indent: usize,
}

impl LineBuilder {
    fn push(&mut self, text: &str, width: usize, src: &StyledSpan) {
        match self.spans.last_mut() {
            Some(last) if last.same_format(src.style, src.link.as_ref()) => {
                last.text.push_str(text);
            }
            _ => self.spans.push(src.with_text(text)),
        }
        self.width = self.width.saturating_add(width);
    }

    fn break_line(&mut self) {
        self.lines
            .push(StyledLine::new(std::mem::take(&mut self.spans)));
        self.width = self.cont_indent;
    }
}

/// Word-wrap styled spans to fit within `max_width` columns.
///
/// `first_indent` / `cont_indent` are the columns the caller reserves at the start
/// of the first / continuation lines; they count against `max_width` but are not
/// emitted. Words are runs of non-whitespace text and may span several styled spans
/// (`foo**bar**baz` is one word). A word wider than the rest of the line moves to
/// the next line; a word wider than a whole line is force-broken at grapheme
/// cluster boundaries. Hard newlines (`\n`) always start a new line; tabs are
/// treated as a single space.
///
/// Small widths: no line exceeds `max_width` as long as the indent plus the widest
/// single cluster fits. If even that doesn't fit, each line still gets at least one
/// cluster, so the function always makes progress (no infinite loop, no panic).
/// `max_width == 0` means "no limit": the text is only split at hard newlines.
pub fn word_wrap(
    spans: &[StyledSpan],
    max_width: usize,
    first_indent: usize,
    cont_indent: usize,
) -> Vec<StyledLine> {
    let max_width = if max_width == 0 {
        usize::MAX
    } else {
        max_width
    };

    let mut out = LineBuilder {
        lines: Vec::new(),
        spans: Vec::new(),
        width: first_indent,
        cont_indent,
    };
    // True right after a soft wrap: leading spaces on the new line are dropped.
    let mut after_soft_wrap = false;

    for token in tokenize(spans) {
        match token {
            Token::Newline => {
                out.break_line();
                after_soft_wrap = false;
            }
            Token::Space(src) => {
                if after_soft_wrap {
                    continue;
                }
                if out.width.saturating_add(1) <= max_width {
                    out.push(" ", 1, src);
                } else if !out.spans.is_empty() {
                    out.break_line();
                    after_soft_wrap = true;
                }
            }
            Token::Word(pieces) => {
                let word_width: usize = pieces.iter().map(|p| p.width).sum();
                // A word that fits on a fresh line moves there; a word too wide for
                // any line starts right here so no short orphan line is left behind.
                let fits_fresh_line = cont_indent.saturating_add(word_width) <= max_width;
                if out.width.saturating_add(word_width) > max_width
                    && fits_fresh_line
                    && !out.spans.is_empty()
                {
                    out.break_line();
                }
                after_soft_wrap = false;
                // When the word fits, no check below triggers. Otherwise it is
                // force-broken between clusters.
                for p in &pieces {
                    if out.width.saturating_add(p.width) > max_width && !out.spans.is_empty() {
                        out.break_line();
                    }
                    out.push(p.text, p.width, p.span);
                }
            }
        }
    }

    if !out.spans.is_empty() {
        out.break_line();
    }
    if out.lines.is_empty() {
        vec![StyledLine::empty()]
    } else {
        out.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wrap_keeps_links() {
        let mut link = StyledSpan::plain("click this link");
        link.link = crate::style::hyperlink_target("https://example.com");
        let spans = vec![StyledSpan::plain("go "), link, StyledSpan::plain(" now")];
        let lines = word_wrap(&spans, 10, 0, 0);
        assert!(lines.len() > 1);
        for line in &lines {
            for span in &line.spans {
                let linked = span.link.is_some();
                let is_link_text = ["click", "this", "link"]
                    .iter()
                    .any(|w| span.text.contains(w));
                assert_eq!(linked, is_link_text, "{:?}", span.text);
            }
        }
    }

    #[test]
    fn test_no_wrap_needed() {
        let spans = vec![StyledSpan::plain("hello world")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 1);
        assert_eq!(line_text(&lines[0]), "hello world");
    }

    #[test]
    fn test_basic_wrap() {
        let spans = vec![StyledSpan::plain("hello world foo")];
        let lines = word_wrap(&spans, 12, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[0]), "hello world ");
        assert_eq!(line_text(&lines[1]), "foo");
    }

    #[test]
    fn test_empty_input() {
        let spans = vec![StyledSpan::plain("")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 1);
        assert_eq!(line_text(&lines[0]), "");
    }

    #[test]
    fn test_hard_newline() {
        let spans = vec![StyledSpan::plain("line1\nline2")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[0]), "line1");
        assert_eq!(line_text(&lines[1]), "line2");
    }

    #[test]
    fn test_long_word_forced_break() {
        let spans = vec![StyledSpan::plain("abcdefghij")];
        let lines = word_wrap(&spans, 5, 0, 0);
        assert!(lines.len() >= 2);
    }

    #[test]
    fn test_unicode_wide_chars() {
        // Each Chinese character has width 2, so "你好世界测试" = 6 chars * 2 = 12 columns
        let spans = vec![StyledSpan::plain("你好世界测试")];
        let lines = word_wrap(&spans, 8, 0, 0);
        assert!(lines.len() > 1);
    }

    #[test]
    fn test_multiple_spans_wrap() {
        use crate::style::SpanStyle;
        let spans = vec![
            StyledSpan::plain("hello "),
            StyledSpan::new(
                "world foo",
                SpanStyle {
                    bold: true,
                    ..Default::default()
                },
            ),
        ];
        let lines = word_wrap(&spans, 12, 0, 0);
        assert_eq!(lines.len(), 2);
        assert!(line_text(&lines[1]).contains("foo"));
    }

    #[test]
    fn test_degenerate_width() {
        let spans = vec![StyledSpan::plain("hello world")];
        let lines = word_wrap(&spans, 1, 0, 0);
        assert!(!lines.is_empty());
    }

    fn line_text(l: &StyledLine) -> String {
        l.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn line_width(l: &StyledLine) -> usize {
        unicode_width::UnicodeWidthStr::width(line_text(l).as_str())
    }

    #[test]
    fn test_long_word_after_text_is_force_broken() {
        let text = format!("hi {}", "a".repeat(30));
        let lines = word_wrap(&[StyledSpan::plain(text)], 15, 0, 0);
        for l in &lines {
            assert!(line_width(l) <= 15, "line too wide: {:?}", line_text(l));
        }
        let joined: String = lines.iter().map(line_text).collect();
        assert_eq!(joined.replace(' ', ""), format!("hi{}", "a".repeat(30)));
    }

    #[test]
    fn test_long_cjk_word_after_text_is_force_broken() {
        let text = format!("ab {}", "你".repeat(20));
        let lines = word_wrap(&[StyledSpan::plain(text)], 9, 0, 0);
        for l in &lines {
            assert!(line_width(l) <= 9, "line too wide: {:?}", line_text(l));
        }
    }

    #[test]
    fn test_no_break_at_style_boundaries() {
        use crate::style::SpanStyle;
        let bold = SpanStyle {
            bold: true,
            ..Default::default()
        };
        let spans = vec![
            StyledSpan::plain("xx foo"),
            StyledSpan::new("bar", bold),
            StyledSpan::plain("baz"),
        ];
        let lines = word_wrap(&spans, 10, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[0]).trim_end(), "xx");
        assert_eq!(line_text(&lines[1]), "foobarbaz");
    }

    #[test]
    fn test_continuation_indent_respected() {
        let text = "aaaa bbbb cccc dddd eeee ffff";
        let lines = word_wrap(&[StyledSpan::plain(text)], 12, 0, 4);
        for (i, l) in lines.iter().enumerate() {
            let indent = if i == 0 { 0 } else { 4 };
            assert!(line_width(l) + indent <= 12, "line {i}: {:?}", line_text(l));
        }
        let long = format!("x {}", "y".repeat(25));
        let lines = word_wrap(&[StyledSpan::plain(long)], 10, 2, 4);
        for (i, l) in lines.iter().enumerate() {
            let indent = if i == 0 { 2 } else { 4 };
            assert!(line_width(l) + indent <= 10, "line {i}: {:?}", line_text(l));
        }
    }

    #[test]
    fn test_emoji_zwj_not_split() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let text = family.repeat(6);
        let lines = word_wrap(&[StyledSpan::plain(text)], 5, 0, 0);
        for l in &lines {
            let t = line_text(l);
            assert!(!t.starts_with('\u{200D}'), "split inside ZWJ sequence");
            assert!(!t.ends_with('\u{200D}'), "split inside ZWJ sequence");
            assert_eq!(t.chars().count() % 5, 0, "partial cluster in {t:?}");
        }
    }

    #[test]
    fn test_tiny_widths_terminate() {
        let text = "hello 你好 world \u{1F600}x";
        for width in 0..4 {
            for indent in 0..3 {
                let lines = word_wrap(&[StyledSpan::plain(text)], width, indent, indent);
                assert!(!lines.is_empty());
                let joined: String = lines.iter().map(line_text).collect();
                assert_eq!(
                    joined.replace(' ', ""),
                    text.replace(' ', ""),
                    "width {width} indent {indent}"
                );
                if width >= 2 && indent == 0 {
                    for l in &lines {
                        assert!(line_width(l) <= width, "width {width}: {:?}", line_text(l));
                    }
                }
            }
        }
    }

    #[test]
    fn test_width_one_ascii() {
        let lines = word_wrap(&[StyledSpan::plain("ab cd")], 1, 0, 0);
        for l in &lines {
            assert!(line_width(l) <= 1, "{:?}", line_text(l));
        }
    }

    #[test]
    fn test_width_zero_returns_unwrapped() {
        let lines = word_wrap(&[StyledSpan::plain("hello world\nnext")], 0, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[0]), "hello world");
        assert_eq!(line_text(&lines[1]), "next");
    }

    /// Small deterministic PRNG (xorshift) so the property tests need no extra crates.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        #[allow(clippy::cast_possible_truncation)]
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const ALPHABET: &[&str] = &[
        "a",
        "b",
        "c",
        "x",
        "Z",
        "1",
        " ",
        " ",
        " ",
        "你",
        "好",
        "\u{1F600}",
        "e\u{301}",
        "-",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{2764}\u{FE0F}",
    ];

    fn random_spans(rng: &mut Rng) -> Vec<StyledSpan> {
        use crate::style::SpanStyle;
        let n_spans = 1 + rng.below(5);
        (0..n_spans)
            .map(|_| {
                let len = rng.below(40);
                let text: String = (0..len)
                    .map(|_| ALPHABET[rng.below(ALPHABET.len())])
                    .collect();
                let style = SpanStyle {
                    bold: rng.below(2) == 0,
                    ..Default::default()
                };
                StyledSpan::new(text, style)
            })
            .collect()
    }

    #[test]
    fn property_lines_fit_and_content_preserved() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..3000 {
            let spans = random_spans(&mut rng);
            let width = rng.below(30);
            let first = rng.below(4);
            let cont = rng.below(4);
            let lines = word_wrap(&spans, width, first, cont);
            let input: String = spans.iter().map(|s| s.text.as_str()).collect();
            let output: String = lines.iter().map(line_text).collect();
            assert_eq!(
                output.replace(' ', ""),
                input.replace(' ', ""),
                "content changed (width {width})"
            );
            // Widest cluster in the alphabet is 2 columns.
            if width > 0 && first.max(cont) + 2 <= width {
                for (i, l) in lines.iter().enumerate() {
                    let indent = if i == 0 { first } else { cont };
                    assert!(
                        line_width(l) + indent <= width,
                        "line {i} too wide at width {width}/{first}/{cont}: {:?}",
                        line_text(l)
                    );
                }
            }
        }
    }
}
