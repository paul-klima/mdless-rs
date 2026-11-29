use crate::style::{StyledLine, StyledSpan};
use crate::width;

/// Formats [`Runs::push`] looks back through before adding a new one.
const FORMAT_LOOKBACK: usize = 8;

/// Inline text waiting to be wrapped, stored compactly: one string, and for
/// each run of equally formatted text its end offset and an index into a
/// small table of formats (style and link, with empty text). A paragraph
/// that alternates styles (`*a* *a* …`) costs a few bytes per run instead
/// of a whole [`StyledSpan`] with its own allocation.
#[derive(Default)]
pub struct Runs {
    text: String,
    /// `(end byte offset into text, index into formats)`, in order.
    ends: Vec<(usize, usize)>,
    formats: Vec<StyledSpan>,
}

impl Runs {
    pub const fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Append a span, merging it into the last run if the format matches.
    pub fn push(&mut self, span: &StyledSpan) {
        self.text.push_str(&span.text);
        let end = self.text.len();
        if let Some(last) = self.ends.last_mut()
            && self
                .formats
                .get(last.1)
                .is_some_and(|f| f.same_format(span))
        {
            last.0 = end;
            return;
        }
        let known = self
            .formats
            .iter()
            .enumerate()
            .rev()
            .take(FORMAT_LOOKBACK)
            .find(|(_, f)| f.same_format(span))
            .map(|(i, _)| i);
        let format = known.unwrap_or_else(|| {
            self.formats.push(span.with_text(String::new()));
            self.formats.len() - 1
        });
        self.ends.push((end, format));
    }

    /// The runs as `(text, format)` pairs.
    fn pieces(&self) -> impl Iterator<Item = (&str, &StyledSpan)> {
        let mut start = 0;
        self.ends.iter().filter_map(move |&(end, format)| {
            let text = self.text.get(start..end);
            start = end;
            Some((text?, self.formats.get(format)?))
        })
    }

    /// The runs as spans (for tests).
    #[cfg(test)]
    pub fn to_spans(&self) -> Vec<StyledSpan> {
        self.pieces().map(|(t, f)| f.with_text(t)).collect()
    }
}

/// The part of a word that lies in one piece of input: a byte range of the
/// piece's text and its display width. A word keeps one part per piece it
/// touches (not one entry per cluster), so wrapping a paragraph needs
/// memory for the current word only, however long the paragraph is.
struct WordPart<'a> {
    piece: usize,
    text: &'a str,
    src: &'a StyledSpan,
    start: usize,
    end: usize,
    width: usize,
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
            Some(last) if last.same_format(src) => {
                last.text.push_str(text);
            }
            _ => self.spans.push(src.with_text(text)),
        }
        self.width = self.width.saturating_add(width);
    }

    fn break_line(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        // Lines live as long as the document: drop the growth slack.
        spans.shrink_to_fit();
        self.lines.push(StyledLine::new(spans));
        self.width = self.cont_indent;
    }

    /// End the line at a soft wrap: the spaces before the break are
    /// dropped, so a link underline or code background does not run past
    /// the last word. A span with a background (an inline-code chip) keeps
    /// one space: its right padding.
    fn soft_break(&mut self) {
        while let Some(last) = self.spans.last_mut() {
            let trimmed = last.text.trim_end_matches(' ').len();
            let pad = usize::from(last.style.bg.is_some() && trimmed < last.text.len());
            last.text.truncate(trimmed + pad);
            if !last.text.is_empty() {
                break;
            }
            self.spans.pop();
        }
        self.break_line();
    }
}

/// The wrapping state machine, fed one token (space, newline, word) at a time.
struct Wrapper {
    out: LineBuilder,
    max_width: usize,
    cont_indent: usize,
    /// True right after a soft wrap: leading spaces on the new line are dropped.
    after_soft_wrap: bool,
}

impl Wrapper {
    fn newline(&mut self) {
        self.out.break_line();
        self.after_soft_wrap = false;
    }

    fn space(&mut self, src: &StyledSpan) {
        if self.after_soft_wrap {
            return;
        }
        if self.out.width.saturating_add(1) <= self.max_width {
            self.out.push(" ", 1, src);
        } else if !self.out.spans.is_empty() {
            self.out.soft_break();
            self.after_soft_wrap = true;
        }
    }

    fn word(&mut self, parts: &[WordPart<'_>], word_width: usize) {
        let max_width = self.max_width;
        // A word that fits on a fresh line moves there; a word too wide for
        // any line starts right here so no short orphan line is left behind.
        let fits_fresh_line = self.cont_indent.saturating_add(word_width) <= max_width;
        if self.out.width.saturating_add(word_width) > max_width
            && fits_fresh_line
            && !self.out.spans.is_empty()
        {
            self.out.soft_break();
        }
        self.after_soft_wrap = false;
        let fits = self.out.width.saturating_add(word_width) <= max_width;
        for part in parts {
            let Some(text) = part.text.get(part.start..part.end) else {
                continue;
            };
            if fits {
                self.out.push(text, part.width, part.src);
                continue;
            }
            // Force-break the word between clusters.
            for (cluster, w) in width::clusters(text) {
                if self.out.width.saturating_add(w) > max_width && !self.out.spans.is_empty() {
                    self.out.soft_break();
                }
                self.out.push(cluster, w, part.src);
            }
        }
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
    wrap_pieces(
        spans.iter().map(|s| (s.text.as_str(), s)),
        max_width,
        first_indent,
        cont_indent,
    )
}

/// [`word_wrap`] for text collected in [`Runs`].
pub fn wrap_runs(runs: &Runs, max_width: usize) -> Vec<StyledLine> {
    wrap_pieces(runs.pieces(), max_width, 0, 0)
}

/// The wrapping itself. The input is scanned once and only the current
/// word is buffered (as byte ranges), so the extra memory does not grow
/// with the paragraph.
fn wrap_pieces<'a>(
    pieces: impl Iterator<Item = (&'a str, &'a StyledSpan)>,
    max_width: usize,
    first_indent: usize,
    cont_indent: usize,
) -> Vec<StyledLine> {
    let max_width = if max_width == 0 {
        usize::MAX
    } else {
        max_width
    };

    let mut wrapper = Wrapper {
        out: LineBuilder {
            lines: Vec::new(),
            spans: Vec::new(),
            width: first_indent,
            cont_indent,
        },
        max_width,
        cont_indent,
        after_soft_wrap: false,
    };
    let mut word: Vec<WordPart<'a>> = Vec::new();
    let mut word_width = 0usize;

    for (index, (text, src)) in pieces.enumerate() {
        let mut pos = 0;
        for (cluster, w) in width::clusters(text) {
            let start = pos;
            pos += cluster.len();
            if matches!(cluster, " " | "\t" | "\n") {
                if !word.is_empty() {
                    wrapper.word(&word, word_width);
                    word.clear();
                    word_width = 0;
                }
                if cluster == "\n" {
                    wrapper.newline();
                } else {
                    wrapper.space(src);
                }
                continue;
            }
            match word.last_mut() {
                Some(part) if part.piece == index && part.end == start => {
                    part.end = pos;
                    part.width += w;
                }
                _ => word.push(WordPart {
                    piece: index,
                    text,
                    src,
                    start,
                    end: pos,
                    width: w,
                }),
            }
            word_width = word_width.saturating_add(w);
        }
    }
    if !word.is_empty() {
        wrapper.word(&word, word_width);
    }

    let mut out = wrapper.out;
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
    fn test_runs_merge_and_share_formats() {
        use crate::style::SpanStyle;
        let italic = SpanStyle {
            italic: true,
            ..Default::default()
        };
        let mut runs = Runs::default();
        let mut spans = Vec::new();
        for _ in 0..1000 {
            for span in [
                StyledSpan::plain("y"),
                StyledSpan::plain(" "),
                StyledSpan::new("a", italic),
                StyledSpan::plain(" "),
            ] {
                runs.push(&span);
                spans.push(span);
            }
        }
        // "y " merges with the following plain text; the two formats are
        // stored once, not once per run.
        assert_eq!(runs.ends.len(), 2001);
        assert_eq!(runs.formats.len(), 2);
        assert_eq!(runs.text.len(), 4000);
        let a: Vec<String> = wrap_runs(&runs, 13).iter().map(line_text).collect();
        let b: Vec<String> = word_wrap(&spans, 13, 0, 0).iter().map(line_text).collect();
        assert_eq!(a, b);
        assert_eq!(runs.to_spans().len(), 2001);
    }

    #[test]
    fn test_runs_keep_empty_input() {
        let mut runs = Runs::default();
        runs.push(&StyledSpan::plain(""));
        assert!(!runs.is_empty());
        assert_eq!(wrap_runs(&runs, 80).len(), 1);
    }

    #[test]
    fn test_force_broken_word_across_spans() {
        use crate::style::SpanStyle;
        let bold = SpanStyle {
            bold: true,
            ..Default::default()
        };
        let spans = vec![
            StyledSpan::plain("ab "),
            StyledSpan::plain("cdef"),
            StyledSpan::new("ghij", bold),
            StyledSpan::plain("kl"),
        ];
        let lines: Vec<String> = word_wrap(&spans, 4, 0, 0).iter().map(line_text).collect();
        assert_eq!(lines, ["ab c", "defg", "hijk", "l"]);
    }

    #[test]
    fn test_soft_wrap_drops_trailing_space() {
        use crate::style::SpanStyle;
        // The space before a soft wrap would carry the link underline or
        // the inline-code background past the last word.
        let mut link = StyledSpan::plain("the quick brown fox jumps over");
        link.link = crate::style::hyperlink_target("https://example.com");
        let code = StyledSpan::new(
            " some inline code ",
            SpanStyle {
                bold: true,
                ..Default::default()
            },
        );
        let spans = vec![
            StyledSpan::plain("See "),
            link,
            StyledSpan::plain(" and"),
            code,
        ];
        let lines = word_wrap(&spans, 20, 0, 0);
        let texts: Vec<String> = lines.iter().map(line_text).collect();
        assert_eq!(
            texts,
            [
                "See the quick brown",
                "fox jumps over and",
                "some inline code "
            ]
        );
        for line in &lines {
            assert!(line.spans.iter().all(|s| !s.text.is_empty()), "{line:?}");
        }
        // Hard newlines keep a trailing space.
        let lines = word_wrap(&[StyledSpan::plain("a \nb")], 20, 0, 0);
        assert_eq!(line_text(&lines[0]), "a ");
    }

    /// A code chip (padded, on a background) that ends a soft-wrapped line
    /// keeps its right padding; only the plain space after it is dropped.
    #[test]
    fn test_soft_wrap_keeps_chip_padding() {
        use crate::style::SpanStyle;
        use crossterm::style::Color;
        let chip = SpanStyle {
            bg: Some(Color::DarkGrey),
            ..Default::default()
        };
        let spans = vec![
            StyledSpan::plain("aaaa bbbb cccc "),
            StyledSpan::new(" code ", chip),
            StyledSpan::plain(" dddd eeee"),
        ];
        for width in [21, 22] {
            let lines = word_wrap(&spans, width, 0, 0);
            let texts: Vec<String> = lines.iter().map(line_text).collect();
            assert_eq!(texts, ["aaaa bbbb cccc  code ", "dddd eeee"], "{width}");
            assert_eq!(
                lines[0].spans.last().map(|s| s.text.as_str()),
                Some(" code ")
            );
        }
        // Spaces inside a chip at a wrap: one is kept as its padding.
        let spans = vec![StyledSpan::new(" foo   bar ", chip)];
        let texts: Vec<String> = word_wrap(&spans, 8, 0, 0).iter().map(line_text).collect();
        assert_eq!(texts, [" foo ", "bar "]);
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
        assert_eq!(line_text(&lines[0]), "hello world");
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
        width::width(&line_text(l))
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
