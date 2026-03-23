use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;

pub fn help_lines() -> Vec<StyledLine> {
    let title_style = SpanStyle {
        fg: Some(Color::Rgb {
            r: 126,
            g: 178,
            b: 148,
        }),
        bold: true,
        ..Default::default()
    };
    let key_style = SpanStyle {
        fg: Some(Color::Rgb {
            r: 210,
            g: 168,
            b: 120,
        }),
        bold: true,
        ..Default::default()
    };
    let desc_style = SpanStyle::default();

    let mut lines = Vec::new();

    lines.push(StyledLine::new(vec![StyledSpan::new(
        "  mdless-rs — Help",
        title_style,
    )]));
    lines.push(StyledLine::empty());

    let entries = [
        ("  Navigation", ""),
        ("    j / Down / Enter", "  Scroll down one line"),
        ("    k / Up", "  Scroll up one line"),
        ("    d / Ctrl+D", "  Half page down"),
        ("    u / Ctrl+U", "  Half page up"),
        ("    f / Space / PgDn", "  Page down"),
        ("    b / PgUp", "  Page up"),
        ("    g / Home", "  Go to top"),
        ("    G / End", "  Go to bottom"),
        ("", ""),
        ("  Search", ""),
        ("    /", "  Start search"),
        ("    n", "  Next match"),
        ("    N", "  Previous match"),
        ("    Esc", "  Cancel search"),
        ("", ""),
        ("  Other", ""),
        ("    h", "  Toggle this help"),
        ("    q", "  Quit"),
    ];

    for (key, desc) in entries {
        if key.is_empty() {
            lines.push(StyledLine::empty());
        } else if desc.is_empty() {
            lines.push(StyledLine::new(vec![StyledSpan::new(key, title_style)]));
        } else {
            lines.push(StyledLine::new(vec![
                StyledSpan::new(key, key_style),
                StyledSpan::new(desc, desc_style),
            ]));
        }
    }

    lines.push(StyledLine::empty());
    lines.push(StyledLine::new(vec![StyledSpan::new(
        "  Press h or q to close",
        SpanStyle {
            dim: true,
            ..Default::default()
        },
    )]));

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_help_non_empty() {
        let lines = help_lines();
        assert!(!lines.is_empty());
    }

    #[test]
    fn test_help_contains_sections() {
        let lines = help_lines();
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Navigation"));
        assert!(text.contains("Search"));
        assert!(text.contains("Quit") || text.contains("quit"));
    }

    #[test]
    fn test_help_title() {
        let lines = help_lines();
        let first = lines[0].plain_text();
        assert!(first.contains("mdless-rs"));
    }
}
