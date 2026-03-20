//! Mermaid diagram rendering via the `figurehead` crate.
//!
//! Converts mermaid source into styled terminal lines. Returns `None`
//! on parse/render failure so the caller can fall back to plain code display.

use crate::parser::sanitize_control_chars;
use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use unicode_width::UnicodeWidthChar;

/// Attempt to render mermaid `source` as Unicode art constrained to `width` columns.
///
/// Returns `Some(lines)` on success (including a "mermaid" label as the first line),
/// or `None` if figurehead cannot parse/render the input.
pub fn render_mermaid(source: &str, width: usize) -> Option<Vec<StyledLine>> {
    // figurehead can panic on certain inputs (e.g. sequence diagrams with
    // edge-case layouts), so catch panics and fall back to plain code display.
    let rendered = std::panic::catch_unwind(|| figurehead::render(source))
        .ok()?
        .ok()?;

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
    lines.push(StyledLine::new(vec![StyledSpan::new(
        "mermaid",
        label_style,
    )]));

    // Diagram lines — sanitize, truncate, style
    for line in rendered.lines() {
        let clean = sanitize_control_chars(line);
        let truncated = truncate_to_width(&clean, width);
        lines.push(StyledLine::new(vec![StyledSpan::new(
            truncated,
            diagram_style,
        )]));
    }

    Some(lines)
}

/// Truncate `text` to fit within `max_width` display columns (unicode-aware).
fn truncate_to_width(text: &str, max_width: usize) -> String {
    let mut result = String::new();
    let mut current_width = 0;
    for ch in text.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if current_width + ch_width > max_width {
            break;
        }
        result.push(ch);
        current_width += ch_width;
    }
    result
}

/// Strip a leading arrow pattern from `trimmed` text, returning the remainder.
/// Checks longer patterns first to avoid prefix conflicts.
#[allow(dead_code)]
fn strip_arrow_prefix(trimmed: &str) -> Option<&str> {
    for prefix in &["==>", "-->", "\u{2192}", "->", "=>"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(rest.trim_start());
        }
    }
    None
}

/// Check if a trimmed line starts with a recognized arrow pattern.
#[allow(dead_code)]
fn starts_with_arrow(trimmed: &str) -> bool {
    strip_arrow_prefix(trimmed).is_some()
}

/// Parse arrow-flow source into a list of steps.
///
/// Returns `Some(steps)` where the first element is the title and the rest
/// are step labels. Returns `None` if there are fewer than 2 arrow steps.
#[allow(dead_code)]
pub fn parse_arrow_flow(source: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = source.lines().collect();

    // Find title (first non-empty line)
    let title_idx = lines.iter().position(|l| !l.trim().is_empty())?;
    let title = lines[title_idx].trim().to_owned();

    let mut steps = vec![title];

    for line in &lines[title_idx + 1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(text) = strip_arrow_prefix(trimmed) {
            steps.push(text.to_owned());
        } else {
            // Merge into previous step
            if let Some(last) = steps.last_mut() {
                last.push(' ');
                last.push_str(trimmed);
            }
        }
    }

    // Need title + at least 2 steps
    if steps.len() < 3 {
        return None;
    }

    Some(steps)
}

/// Check whether `source` looks like an arrow-style flow diagram.
///
/// Returns `true` if the text has a title line followed by at least 3 lines
/// whose first non-whitespace token is an arrow pattern (`→`, `->`, `=>`,
/// `==>`, `-->`), and none of those lines contain code-like characters
/// (`{`, `}`, `;`).
#[allow(dead_code)]
pub fn is_arrow_flow(source: &str) -> bool {
    let lines: Vec<&str> = source.lines().filter(|l| !l.trim().is_empty()).collect();

    // Need at least a title + 3 arrow lines
    if lines.len() < 4 {
        return false;
    }

    let non_title_lines = &lines[1..];
    let mut arrow_count = 0;

    for line in non_title_lines {
        let trimmed = line.trim_start();
        if starts_with_arrow(trimmed) {
            // Reject if line contains code-like characters
            if trimmed.contains('{') || trimmed.contains('}') || trimmed.contains(';') {
                return false;
            }
            arrow_count += 1;
        }
    }

    // At least 3 arrow-prefixed lines, and >=50% of non-title lines
    arrow_count >= 3 && arrow_count * 2 >= non_title_lines.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_simple_flowchart() {
        let source = "graph TD;\n    A-->B;";
        let result = render_mermaid(source, 80);
        assert!(
            result.is_some(),
            "simple flowchart should render successfully"
        );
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

    #[test]
    fn test_figurehead_panic_returns_none() {
        // figurehead panics on certain sequence diagrams due to a slice
        // index bug in its layout code. Verify we catch it gracefully.
        let source = "sequenceDiagram\n    A->>B: x\n    B-->>A: y\n    A->>B: z\n    B-->>A: w";
        // Should not panic — returns Some or None depending on figurehead behavior
        let _result = render_mermaid(source, 20);
    }

    #[test]
    fn test_is_arrow_flow_simple() {
        let source = "Firebase Auth\n    \u{2192} getIdToken()\n    \u{2192} Bearer token\n    \u{2192} API calls";
        assert!(is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_mixed_arrows() {
        let source = "Title\n-> step1\n=> step2\n--> step3";
        assert!(is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_not_enough_arrows() {
        let source = "Title\n-> step1\n-> step2";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_empty() {
        assert!(!is_arrow_flow(""));
    }

    #[test]
    fn test_is_arrow_flow_single_line() {
        assert!(!is_arrow_flow("just a title"));
    }

    #[test]
    fn test_is_arrow_flow_rust_return_type() {
        let source = "fn example()\n-> Result<(), Error> {\n    do_something()?;\n    Ok(())\n}";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_js_arrow_functions() {
        let source = "const add = (a, b) => a + b;\nconst mul = (a, b) => a * b;\nconst div = (a, b) => a / b;";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_rust_match_arms() {
        let source = "match x {\n    1 => \"one\",\n    2 => \"two\",\n    _ => \"other\",\n}";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_html_comments() {
        let source = "<!-- comment -->\n<!-- another -->\n<!-- third -->";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_code_with_braces() {
        let source = "Flow\n-> doThing() { return; }\n-> next() { ok; }\n-> done() { fin; }";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_shell_redirects() {
        let source = "echo hello >> file.txt\necho world >> file.txt\ncat file.txt >> output.txt";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_parse_arrow_flow_simple() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(steps, vec!["Title", "step1", "step2", "step3"]);
    }

    #[test]
    fn test_parse_arrow_flow_unicode_arrows() {
        let source = "Auth Flow\n    \u{2192} getIdToken()\n    \u{2192} Bearer token\n    \u{2192} API calls";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(
            steps,
            vec!["Auth Flow", "getIdToken()", "Bearer token", "API calls"]
        );
    }

    #[test]
    fn test_parse_arrow_flow_mixed_arrows() {
        let source = "Flow\n-> step1\n=> step2\n==> step3\n--> step4";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(
            steps,
            vec!["Flow", "step1", "step2", "step3", "step4"]
        );
    }

    #[test]
    fn test_parse_arrow_flow_multiline_merge() {
        let source = "Flow\n-> step1\n   continued\n-> step2\n-> step3";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(
            steps,
            vec!["Flow", "step1 continued", "step2", "step3"]
        );
    }

    #[test]
    fn test_parse_arrow_flow_too_few_steps() {
        let source = "Title\n-> only_one";
        assert!(parse_arrow_flow(source).is_none());
    }

    #[test]
    fn test_parse_arrow_flow_empty() {
        assert!(parse_arrow_flow("").is_none());
    }
}
