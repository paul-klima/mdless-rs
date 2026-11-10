//! Help overlay content.

use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use unicode_width::UnicodeWidthStr;

/// Width of the key column (display cells), so descriptions line up.
const KEY_COLUMN: usize = 26;

/// `(keys, description)`; an empty description marks a section title, an
/// empty key a blank line.
const ENTRIES: &[(&str, &str)] = &[
    ("Navigation", ""),
    ("j / Down / Enter / C-e", "Scroll down one line"),
    ("k / Up / C-y", "Scroll up one line"),
    ("d / C-d", "Half page down"),
    ("u / C-u", "Half page up"),
    ("f / Space / PgDn / C-f", "Page down"),
    ("b / PgUp / C-b", "Page up"),
    ("g / Home", "Go to top (Ng: go to line N)"),
    ("G / End", "Go to bottom (NG: go to line N)"),
    ("] / [", "Next / previous heading"),
    ("N<key>", "Repeat N times, e.g. 5j, 3n"),
    ("", ""),
    ("Search", ""),
    ("/", "Search (literal, smart-case)"),
    ("n / N", "Next / previous match"),
    ("Esc", "Clear search highlight"),
    ("In prompt: Enter", "Search (empty: repeat last)"),
    ("In prompt: Esc / C-c", "Cancel"),
    ("In prompt: C-u / C-w", "Clear line / delete word"),
    ("", ""),
    ("Other", ""),
    ("h / H / ?", "Toggle this help"),
    ("C-l", "Redraw the screen"),
    ("C-z", "Suspend (resume with fg)"),
    ("q / C-c", "Quit"),
];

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

    let mut lines = Vec::with_capacity(ENTRIES.len() + 4);

    lines.push(StyledLine::new(vec![StyledSpan::new(
        "  mdless-rs — Help",
        title_style,
    )]));
    lines.push(StyledLine::empty());

    for &(key, desc) in ENTRIES {
        if key.is_empty() {
            lines.push(StyledLine::empty());
        } else if desc.is_empty() {
            lines.push(StyledLine::new(vec![StyledSpan::new(
                format!("  {key}"),
                title_style,
            )]));
        } else {
            let pad = KEY_COLUMN.saturating_sub(key.width()).max(2);
            lines.push(StyledLine::new(vec![
                StyledSpan::new(format!("    {key}"), key_style),
                StyledSpan::new(format!("{}{desc}", " ".repeat(pad)), desc_style),
            ]));
        }
    }

    lines.push(StyledLine::empty());
    lines.push(StyledLine::new(vec![StyledSpan::new(
        "  Press Esc, q, h or ? to close",
        SpanStyle {
            dim: true,
            ..Default::default()
        },
    )]));

    lines
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn all_text() -> String {
        help_lines()
            .iter()
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_help_non_empty() {
        assert!(!help_lines().is_empty());
    }

    #[test]
    fn test_help_contains_sections() {
        let text = all_text();
        assert!(text.contains("Navigation"));
        assert!(text.contains("Search"));
        assert!(text.contains("Quit"));
    }

    #[test]
    fn test_help_lists_new_keys() {
        let text = all_text();
        for k in [
            "C-f", "C-b", "C-e", "C-y", "] / [", "C-l", "C-z", "Esc", "?",
        ] {
            assert!(text.contains(k), "missing {k}");
        }
    }

    #[test]
    fn test_help_descriptions_aligned() {
        // Every key/description line starts its description at the same column.
        let cols: Vec<usize> = help_lines()
            .iter()
            .filter(|l| l.spans.len() == 2)
            .map(|l| {
                l.spans[0].display_width() + l.spans[1].text.len()
                    - l.spans[1].text.trim_start().len()
            })
            .collect();
        assert!(!cols.is_empty());
        assert!(cols.iter().all(|&c| c == cols[0]));
    }

    #[test]
    fn test_help_title() {
        let lines = help_lines();
        assert!(lines[0].plain_text().contains("mdless-rs"));
    }
}
