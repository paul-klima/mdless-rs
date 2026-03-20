//! Mermaid diagram rendering via the `figurehead` crate.
//!
//! Converts mermaid source into styled terminal lines. Returns `None`
//! on parse/render failure so the caller can fall back to plain code display.

use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use unicode_width::UnicodeWidthStr;

/// Attempt to render mermaid `source` as Unicode art constrained to `width` columns.
///
/// Returns `Some(lines)` on success (including a "mermaid" label as the first line),
/// or `None` if figurehead cannot parse/render the input.
pub fn render_mermaid(source: &str, width: usize) -> Option<Vec<StyledLine>> {
    let rendered = figurehead::render(source).ok()?;

    let label_style = SpanStyle {
        fg: Some(Color::DarkGrey),
        dim: true,
        ..Default::default()
    };
    let diagram_style = SpanStyle {
        fg: Some(Color::Cyan),
        ..Default::default()
    };

    let mut lines = Vec::new();

    // "mermaid" label line
    lines.push(StyledLine::new(vec![StyledSpan::new("mermaid", label_style)]));

    // Diagram lines — sanitize, truncate, style
    for line in rendered.lines() {
        let clean = sanitize_control_chars(line);
        let truncated = truncate_to_width(&clean, width);
        lines.push(StyledLine::new(vec![StyledSpan::new(truncated, diagram_style)]));
    }

    Some(lines)
}

/// Sanitize control characters from figurehead output.
/// Mirrors `parser::sanitize_control_chars` — figurehead output is external/untrusted.
fn sanitize_control_chars(text: &str) -> String {
    if text.bytes().all(|b| b >= 0x20 || b == b'\t' || b == b'\n' || b == b'\r') {
        return text.to_owned();
    }
    text.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n' || c == '\r')
        .collect()
}

/// Truncate `text` to fit within `max_width` display columns (unicode-aware).
fn truncate_to_width(text: &str, max_width: usize) -> String {
    let mut result = String::new();
    let mut current_width = 0;
    for ch in text.chars() {
        let ch_width = UnicodeWidthStr::width(ch.to_string().as_str());
        if current_width + ch_width > max_width {
            break;
        }
        result.push(ch);
        current_width += ch_width;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_simple_flowchart() {
        let source = "graph TD;\n    A-->B;";
        let result = render_mermaid(source, 80);
        assert!(result.is_some(), "simple flowchart should render successfully");
        let lines = result.unwrap();
        // First line should be the "mermaid" label
        assert!(lines[0].plain_text().contains("mermaid"));
        // Should have more than just the label
        assert!(lines.len() > 1);
    }

    #[test]
    fn test_render_invalid_mermaid_returns_none() {
        let source = "this is not valid mermaid syntax at all !!!@@@";
        let result = render_mermaid(source, 80);
        assert!(result.is_none(), "invalid mermaid should return None");
    }

    #[test]
    fn test_width_truncation() {
        let source = "graph LR;\n    A-->B;\n    B-->C;\n    C-->D;\n    D-->E;";
        let width = 40;
        let result = render_mermaid(source, width);
        if let Some(lines) = result {
            for line in &lines {
                assert!(
                    line.display_width <= width,
                    "line display_width {} exceeds max {}",
                    line.display_width,
                    width
                );
            }
        }
    }

    #[test]
    fn test_sanitize_strips_control_chars() {
        assert_eq!(sanitize_control_chars("hello\x1bworld"), "helloworld");
    }

    #[test]
    fn test_sanitize_preserves_normal_text() {
        let clean = "normal box ┌─┐";
        assert_eq!(sanitize_control_chars(clean), clean);
    }

    #[test]
    fn test_truncate_to_width_ascii() {
        assert_eq!(truncate_to_width("hello world", 5), "hello");
    }

    #[test]
    fn test_truncate_to_width_unicode() {
        // Box-drawing chars are 1 column wide
        assert_eq!(truncate_to_width("┌──┐", 3), "┌──");
    }

    #[test]
    fn test_truncate_to_width_cjk() {
        // CJK chars are 2 columns wide
        assert_eq!(truncate_to_width("你好世界", 4), "你好");
    }
}
