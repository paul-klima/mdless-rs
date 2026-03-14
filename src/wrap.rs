use crate::style::{StyledLine, StyledSpan};
use unicode_width::UnicodeWidthChar;

/// Word-wrap styled spans to fit within `max_width` columns.
/// `indent` is the number of columns reserved at the start of continuation lines.
/// `first_indent` is the indent for the first line (usually same as indent for paragraphs).
pub fn word_wrap(
    spans: &[StyledSpan],
    max_width: usize,
    first_indent: usize,
    cont_indent: usize,
) -> Vec<StyledLine> {
    if max_width <= first_indent + 1 {
        // Degenerate: just return a single line with all text
        return vec![StyledLine::new(spans.to_vec())];
    }

    let mut result: Vec<Vec<StyledSpan>> = Vec::new();
    let mut current_line: Vec<StyledSpan> = Vec::new();
    let mut current_width: usize = first_indent;

    for span in spans {
        let style = span.style;
        let text = &span.text;

        if text.is_empty() {
            continue;
        }

        let mut pending = String::new();
        let mut pending_width: usize = 0;

        for ch in text.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);

            if ch == ' ' {
                // Space is a potential break point. Flush pending word first.
                if !pending.is_empty() {
                    if current_width + pending_width > max_width && !current_line.is_empty() {
                        // Wrap before this word
                        result.push(std::mem::take(&mut current_line));
                        current_width = cont_indent;
                    }
                    current_line.push(StyledSpan::new(std::mem::take(&mut pending), style));
                    current_width += pending_width;
                    pending_width = 0;
                }
                // Add space
                if current_width < max_width {
                    current_line.push(StyledSpan::new(" ", style));
                    current_width += 1;
                } else if !current_line.is_empty() {
                    // Wrap at this space (don't include the space on new line)
                    result.push(std::mem::take(&mut current_line));
                    current_width = cont_indent;
                }
            } else if ch == '\n' {
                // Hard line break
                if !pending.is_empty() {
                    current_line.push(StyledSpan::new(std::mem::take(&mut pending), style));
                    pending_width = 0;
                }
                result.push(std::mem::take(&mut current_line));
                current_width = cont_indent;
            } else {
                // Regular character
                if current_width + pending_width + ch_width > max_width {
                    if pending.is_empty() && !current_line.is_empty() {
                        // Wrap before this character (word boundary wasn't found)
                        result.push(std::mem::take(&mut current_line));

                        current_width = cont_indent;
                    } else if current_width + pending_width + ch_width > max_width
                        && current_line.is_empty()
                        && !pending.is_empty()
                    {
                        // Force break mid-word: word is wider than the entire line
                        current_line.push(StyledSpan::new(std::mem::take(&mut pending), style));
                        pending_width = 0;
                        result.push(std::mem::take(&mut current_line));

                        current_width = cont_indent;
                    }
                }
                pending.push(ch);
                pending_width += ch_width;
            }
        }

        // Flush any remaining pending text
        if !pending.is_empty() {
            if current_width + pending_width > max_width && !current_line.is_empty() {
                result.push(std::mem::take(&mut current_line));
                current_width = cont_indent;
            }
            current_line.push(StyledSpan::new(pending, style));
            current_width += pending_width;
        }
    }

    // Final line
    if !current_line.is_empty() {
        result.push(current_line);
    }

    if result.is_empty() {
        vec![StyledLine::empty()]
    } else {
        result.into_iter().map(StyledLine::new).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_wrap_needed() {
        let spans = vec![StyledSpan::plain("hello world")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].plain_text(), "hello world");
    }

    #[test]
    fn test_basic_wrap() {
        let spans = vec![StyledSpan::plain("hello world foo")];
        let lines = word_wrap(&spans, 12, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].plain_text(), "hello world ");
        assert_eq!(lines[1].plain_text(), "foo");
    }

    #[test]
    fn test_empty_input() {
        let spans = vec![StyledSpan::plain("")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].plain_text(), "");
    }

    #[test]
    fn test_hard_newline() {
        let spans = vec![StyledSpan::plain("line1\nline2")];
        let lines = word_wrap(&spans, 80, 0, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].plain_text(), "line1");
        assert_eq!(lines[1].plain_text(), "line2");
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
        assert!(lines[1].plain_text().contains("foo"));
    }

    #[test]
    fn test_degenerate_width() {
        let spans = vec![StyledSpan::plain("hello world")];
        let lines = word_wrap(&spans, 1, 0, 0);
        assert!(!lines.is_empty());
    }
}
