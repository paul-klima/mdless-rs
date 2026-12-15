//! Help overlay content.

use crate::style::{StyledLine, StyledSpan};
use crate::theme::Theme;
use crate::width;

/// Width of the key column (display cells), so descriptions line up.
const KEY_COLUMN: usize = 30;

/// `(keys, description)`; an empty description marks a section title, an
/// empty key a blank line.
const ENTRIES: &[(&str, &str)] = &[
    ("Navigation", ""),
    ("j / Down / C-e / C-n", "Scroll down one line (Enter too)"),
    ("k / Up / C-y / C-p", "Scroll up one line"),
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
    ("Links & frontmatter", ""),
    ("Tab / S-Tab", "Select next / previous link"),
    ("Enter", "Follow the selected link"),
    ("Backspace", "Back to the previous document"),
    ("m", "Collapse / expand the frontmatter"),
    ("", ""),
    ("Other", ""),
    ("i", "Show / hide hidden-character markers"),
    ("h / H / ?", "Toggle this help"),
    ("C-l", "Redraw the screen"),
    ("C-z", "Suspend (resume with fg)"),
    ("q / C-c", "Quit"),
];

pub fn help_lines(theme: &Theme) -> Vec<StyledLine> {
    let title_style = theme.help_title;
    let key_style = theme.help_key;
    let desc_style = theme.help_text;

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
            let pad = KEY_COLUMN.saturating_sub(width::width(key)).max(2);
            lines.push(StyledLine::new(vec![
                StyledSpan::new(format!("    {key}"), key_style),
                StyledSpan::new(format!("{}{desc}", " ".repeat(pad)), desc_style),
            ]));
        }
    }

    lines.push(StyledLine::empty());
    lines.push(StyledLine::new(vec![StyledSpan::new(
        "  Press Esc, q, h or ? to close",
        theme.muted,
    )]));

    lines
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn all_text() -> String {
        help_lines(&Theme::dark())
            .iter()
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_help_non_empty() {
        assert!(!help_lines(&Theme::dark()).is_empty());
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
        let cols: Vec<usize> = help_lines(&Theme::dark())
            .iter()
            .filter(|l| l.spans.len() == 2)
            .map(|l| {
                l.spans[0].display_width() + l.spans[1].text.len()
                    - l.spans[1].text.trim_start().len()
            })
            .collect();
        assert!(!cols.is_empty(), "expected a non-empty value");
        assert!(cols.iter().all(|&c| c == cols[0]));
    }

    #[test]
    fn test_help_title() {
        let lines = help_lines(&Theme::dark());
        assert!(lines[0].plain_text().contains("mdless-rs"));
    }

    // -- The help overlay, input.rs and cli.rs AFTER_HELP agree -------------

    use crate::input::{Action, InputMode, map_event};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    const PROMPT: &str = "In prompt: ";

    /// The key event for a key name as written in [`ENTRIES`].
    fn event(name: &str) -> Event {
        let (code, modifiers) = match name {
            "Down" => (KeyCode::Down, KeyModifiers::NONE),
            "Up" => (KeyCode::Up, KeyModifiers::NONE),
            "PgDn" => (KeyCode::PageDown, KeyModifiers::NONE),
            "PgUp" => (KeyCode::PageUp, KeyModifiers::NONE),
            "Home" => (KeyCode::Home, KeyModifiers::NONE),
            "End" => (KeyCode::End, KeyModifiers::NONE),
            "Esc" => (KeyCode::Esc, KeyModifiers::NONE),
            "Enter" => (KeyCode::Enter, KeyModifiers::NONE),
            "Tab" => (KeyCode::Tab, KeyModifiers::NONE),
            "S-Tab" => (KeyCode::BackTab, KeyModifiers::SHIFT),
            "Backspace" => (KeyCode::Backspace, KeyModifiers::NONE),
            "Space" => (KeyCode::Char(' '), KeyModifiers::NONE),
            _ => {
                let (ctrl, rest) = name
                    .strip_prefix("C-")
                    .map_or((false, name), |rest| (true, rest));
                let mut chars = rest.chars();
                let c = chars.next().unwrap();
                assert!(chars.next().is_none(), "unknown key name {name:?}");
                let modifiers = if ctrl {
                    KeyModifiers::CONTROL
                } else if c.is_ascii_uppercase() {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                (KeyCode::Char(c), modifiers)
            }
        };
        Event::Key(KeyEvent::new(code, modifiers))
    }

    /// What each help entry (by its keys) must do. One action: every key
    /// does it; several: the keys pair up with them (`] / [`).
    fn expected(keys: &str) -> Option<(InputMode, Vec<Action>)> {
        use Action as A;
        let normal = |actions: Vec<Action>| Some((InputMode::Normal, actions));
        let search = |actions: Vec<Action>| Some((InputMode::Search, actions));
        match keys {
            "j / Down / C-e / C-n" => normal(vec![A::ScrollDown(1)]),
            "k / Up / C-y / C-p" => normal(vec![A::ScrollUp(1)]),
            "d / C-d" => normal(vec![A::HalfPageDown]),
            "u / C-u" => normal(vec![A::HalfPageUp]),
            "f / Space / PgDn / C-f" => normal(vec![A::PageDown]),
            "b / PgUp / C-b" => normal(vec![A::PageUp]),
            "g / Home" => normal(vec![A::GoTop]),
            "G / End" => normal(vec![A::GoBottom]),
            "] / [" => normal(vec![A::NextHeading, A::PrevHeading]),
            "/" => normal(vec![A::StartSearch]),
            "n / N" => normal(vec![A::NextMatch, A::PrevMatch]),
            "Esc" => normal(vec![A::Escape]),
            "Enter" => search(vec![A::SearchConfirm]),
            "Esc / C-c" => search(vec![A::SearchCancel]),
            "C-u / C-w" => search(vec![A::SearchClearLine, A::SearchDeleteWord]),
            "Tab / S-Tab" => normal(vec![A::NextLink, A::PrevLink]),
            "Enter (normal)" => normal(vec![A::FollowLink]),
            "Backspace" => normal(vec![A::Back]),
            "m" => normal(vec![A::ToggleFrontmatter]),
            "i" => normal(vec![A::ToggleHiddenMarkers]),
            "h / H / ?" => normal(vec![A::ToggleHelp]),
            "C-l" => normal(vec![A::Redraw]),
            "C-z" => normal(vec![A::Suspend]),
            "q / C-c" => normal(vec![A::Quit]),
            _ => None,
        }
    }

    #[test]
    fn test_help_keys_match_input_bindings() {
        let mut checked = 0;
        for &(keys, desc) in ENTRIES {
            if keys.is_empty() || desc.is_empty() {
                continue;
            }
            if keys == "N<key>" {
                // Count prefix: digits are collected, not acted on.
                assert_eq!(map_event(&event("5"), InputMode::Normal), Action::Digit(5));
                continue;
            }
            // `Enter` is listed twice: in the prompt and (normal mode) to
            // follow a link.
            let lookup = match keys.strip_prefix(PROMPT) {
                Some(prompt_keys) => prompt_keys.to_owned(),
                None if keys == "Enter" => "Enter (normal)".to_owned(),
                None => keys.to_owned(),
            };
            let (mode, actions) = expected(&lookup)
                .unwrap_or_else(|| panic!("help entry {keys:?} has no expected action"));
            let names: Vec<&str> = keys.trim_start_matches(PROMPT).split(" / ").collect();
            assert!(
                actions.len() == 1 || actions.len() == names.len(),
                "{keys:?}: {} keys, {} actions",
                names.len(),
                actions.len()
            );
            for (i, name) in names.iter().enumerate() {
                let want = &actions[if actions.len() == 1 { 0 } else { i }];
                assert_eq!(
                    &map_event(&event(name), mode),
                    want,
                    "help says {name:?} does {desc:?}"
                );
            }
            checked += 1;
        }
        assert!(checked > 20, "only {checked} help entries checked");
    }

    #[test]
    fn test_help_toggle_keys_close_help() {
        for name in ["h", "H", "?", "q", "Esc"] {
            assert_eq!(
                map_event(&event(name), InputMode::Help),
                Action::ToggleHelp,
                "{name}"
            );
        }
    }

    /// Every key named in the `--help` key summary is a help overlay key
    /// with a normal-mode binding.
    #[test]
    fn test_cli_key_summary_matches_help() {
        let summary = crate::cli::AFTER_HELP
            .split("\n\n")
            .next()
            .and_then(|s| s.strip_prefix("Keys:"))
            .unwrap();
        let overlay: Vec<&str> = ENTRIES
            .iter()
            .filter(|(keys, desc)| !desc.is_empty() && !keys.starts_with(PROMPT))
            .flat_map(|(keys, _)| keys.split(" / "))
            .collect();
        let named = ["Space", "Tab", "Enter", "Backspace"];
        let mut keys = Vec::new();
        for word in summary.split_whitespace() {
            let word = word.trim_end_matches([',', '.']);
            let parts: Vec<&str> = if word == "/" {
                vec!["/"]
            } else {
                word.split('/').collect()
            };
            keys.extend(
                parts
                    .into_iter()
                    // Single characters are keys, except the article "a".
                    .filter(|p| (p.chars().count() == 1 && *p != "a") || named.contains(p)),
            );
        }
        assert!(keys.len() > 15, "parsed only {keys:?}");
        for key in keys {
            assert!(
                overlay.contains(&key),
                "--help names {key:?}, the help overlay does not"
            );
            assert_ne!(
                map_event(&event(key), InputMode::Normal),
                Action::None,
                "--help names {key:?}, which is not bound"
            );
        }
    }
}
