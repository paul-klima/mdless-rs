//! Terminal capability detection.
//!
//! Detection is conservative: a feature is only enabled for terminals that
//! are positively identified from the environment (`TERM`, `TERM_PROGRAM`,
//! `KITTY_WINDOW_ID`, …). Inside tmux or screen, hyperlinks and styled
//! underlines are off because the multiplexer drops or mangles them by
//! default. The environment is read through a lookup closure so tests can
//! run detection against fixed maps without touching the process env.
//!
//! The terminal's background and foreground colours are queried separately
//! ([`query_colors`]) with OSC 11/10 via `terminal-colorsaurus`, which also
//! sends a DA1 query so terminals that don't answer OSC 11 are detected
//! without waiting for the timeout.

use std::time::Duration;

use crate::theme::{ColorDepth, Rgb, ThemeContext};

/// How long to wait for the terminal's OSC 10/11 answer. Terminals that
/// answer (or answer only the DA1 sentinel) return at once, so this mostly
/// matters on slow links (ssh); replies later than this are dropped by
/// [`crate::input::ReplyFilter`].
pub const QUERY_TIMEOUT: Duration = Duration::from_millis(400);

/// Why the terminal was not asked for its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Nothing needed them (the theme is not `auto`).
    NotNeeded,
    /// `NO_COLOR` is set: the theme is `mono` anyway.
    NoColor,
    /// Only 16 colours: the theme is `ansi` anyway.
    Ansi16,
    /// Stdout is not a terminal.
    NotTty,
}

/// The result of asking the terminal for its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorQuery {
    /// Not asked, and why.
    NotAsked(SkipReason),
    /// Asked, but the terminal did not answer (or answered garbage).
    NoAnswer,
    /// The terminal reported its background and foreground.
    Answered { bg: Rgb, fg: Rgb },
}

/// What the terminal can do.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub depth: ColorDepth,
    /// OSC 8 hyperlinks.
    pub hyperlinks: bool,
    /// Dotted/curly underlines (`4:4`, `4:3`) and underline colour (`58`).
    pub styled_underline: bool,
    /// Synchronized output (`CSI ? 2026 h/l`). Always on: terminals that
    /// don't know it ignore it.
    pub sync_output: bool,
    /// `NO_COLOR` is set to a non-empty value.
    pub no_color: bool,
    /// Running inside tmux or GNU screen.
    pub multiplexer: bool,
    /// The identified modern terminal, if any.
    pub terminal: Option<&'static str>,
    /// Light (`Some(true)`) or dark background according to `COLORFGBG`.
    pub colorfgbg_light: Option<bool>,
    /// The OSC 10/11 answer.
    pub colors: ColorQuery,
}

impl Default for Caps {
    /// Plain capabilities: truecolor, no hyperlinks, no styled underlines.
    fn default() -> Self {
        Self {
            depth: ColorDepth::TrueColor,
            hyperlinks: false,
            styled_underline: false,
            sync_output: true,
            no_color: false,
            multiplexer: false,
            terminal: None,
            colorfgbg_light: None,
            colors: ColorQuery::NotAsked(SkipReason::NotNeeded),
        }
    }
}

impl Caps {
    /// The terminal's bg/fg, if it answered the query.
    pub const fn bg_fg(&self) -> Option<(Rgb, Rgb)> {
        match self.colors {
            ColorQuery::Answered { bg, fg } => Some((bg, fg)),
            _ => None,
        }
    }

    /// What theme resolution needs to know.
    pub const fn theme_context(&self) -> ThemeContext {
        ThemeContext {
            no_color: self.no_color,
            only_16_colors: matches!(self.depth, ColorDepth::Ansi16),
            colors: self.bg_fg(),
            light_hint: self.colorfgbg_light,
        }
    }

    /// Why the terminal's colours must not be asked for, or `None` if they
    /// may be. The query is only sent when stdout is a terminal, colours are
    /// on and the terminal has more than 16 colours.
    pub const fn query_skip(&self, stdout_tty: bool) -> Option<SkipReason> {
        if self.no_color {
            Some(SkipReason::NoColor)
        } else if matches!(self.depth, ColorDepth::Ansi16) {
            Some(SkipReason::Ansi16)
        } else if !stdout_tty {
            Some(SkipReason::NotTty)
        } else {
            None
        }
    }

    /// Ask the terminal for its colours (see [`query_colors`]) unless
    /// [`Caps::query_skip`] gives a reason not to; that reason is recorded.
    pub fn ask_colors(&mut self, stdout_tty: bool) {
        self.colors = self
            .query_skip(stdout_tty)
            .map_or_else(|| query_colors(QUERY_TIMEOUT), ColorQuery::NotAsked);
    }
}

/// Look up a variable; empty values count as unset.
fn var(env: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    env(name).filter(|v| !v.is_empty())
}

/// Identify a terminal known to support truecolor, OSC 8 and styled underlines.
fn modern_terminal(env: &impl Fn(&str) -> Option<String>) -> Option<&'static str> {
    let term = var(env, "TERM").unwrap_or_default();
    let program = var(env, "TERM_PROGRAM").unwrap_or_default();
    let has = |name: &str| var(env, name).is_some();
    if has("KITTY_WINDOW_ID") || term == "xterm-kitty" {
        Some("kitty")
    } else if has("GHOSTTY_RESOURCES_DIR") || program == "ghostty" || term == "xterm-ghostty" {
        Some("ghostty")
    } else if has("WEZTERM_PANE") || program == "WezTerm" {
        Some("wezterm")
    } else if program == "iTerm.app" {
        Some("iterm2")
    } else if has("WT_SESSION") {
        Some("windows-terminal")
    } else if term.contains("foot") {
        Some("foot")
    } else if term.contains("alacritty") {
        Some("alacritty")
    } else if var(env, "VTE_VERSION")
        .and_then(|v| v.trim().parse::<u32>().ok())
        .is_some_and(|v| v >= 5000)
    {
        Some("vte")
    } else {
        None
    }
}

/// `COLORFGBG` is `fg;bg` (sometimes `fg;default;bg`) with ANSI colour
/// indices. Background 7 or 9..=15 is light, 0..=6 and 8 are dark.
pub fn colorfgbg_is_light(value: &str) -> Option<bool> {
    let bg: u8 = value.rsplit(';').next()?.trim().parse().ok()?;
    match bg {
        0..=6 | 8 => Some(false),
        7 | 9..=15 => Some(true),
        _ => None,
    }
}

/// Detect the capabilities from environment variables (no terminal I/O).
pub fn detect(env: impl Fn(&str) -> Option<String>) -> Caps {
    let term = var(&env, "TERM").unwrap_or_default();
    let multiplexer = var(&env, "TMUX").is_some()
        || var(&env, "STY").is_some()
        || term.starts_with("screen")
        || term.starts_with("tmux");
    let terminal = modern_terminal(&env);
    let modern = terminal.is_some() && !multiplexer;
    let colorterm = var(&env, "COLORTERM").unwrap_or_default();
    let depth = if colorterm.eq_ignore_ascii_case("truecolor")
        || colorterm.eq_ignore_ascii_case("24bit")
        || modern
    {
        ColorDepth::TrueColor
    } else if term.contains("256color") {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    };
    Caps {
        depth,
        hyperlinks: modern,
        styled_underline: modern,
        sync_output: true,
        no_color: var(&env, "NO_COLOR").is_some(),
        multiplexer,
        terminal,
        colorfgbg_light: var(&env, "COLORFGBG").and_then(|v| colorfgbg_is_light(&v)),
        colors: ColorQuery::NotAsked(SkipReason::NotNeeded),
    }
}

/// Detect from the real process environment.
pub fn detect_from_env() -> Caps {
    detect(|name| std::env::var(name).ok())
}

/// Ask the terminal for its background and foreground (OSC 11/10).
///
/// Call only when stdout is a TTY and before the pager enters raw mode (stdin
/// may be a pipe: the library talks to the terminal through stderr, stdout
/// or `/dev/tty`).
/// Returns `NoAnswer` if the terminal does not support the query or
/// does not answer within `timeout`.
pub fn query_colors(timeout: Duration) -> ColorQuery {
    let mut options = terminal_colorsaurus::QueryOptions::default();
    options.timeout = timeout;
    terminal_colorsaurus::color_palette(options).map_or(ColorQuery::NoAnswer, |palette| {
        let rgb = |c: &terminal_colorsaurus::Color| {
            let (r, g, b) = c.scale_to_8bit();
            Rgb::new(r, g, b)
        };
        ColorQuery::Answered {
            bg: rgb(&palette.background),
            fg: rgb(&palette.foreground),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn caps(vars: &[(&str, &str)]) -> Caps {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        detect(move |name| map.get(name).cloned())
    }

    /// `(name, env, depth, hyperlinks and styled underline, multiplexer)`.
    type Case = (
        &'static str,
        &'static [(&'static str, &'static str)],
        ColorDepth,
        bool,
        bool,
    );

    #[test]
    #[allow(clippy::too_many_lines)]
    fn test_detection_table() {
        use ColorDepth::{Ansi16, Ansi256, TrueColor};
        let cases: &[Case] = &[
            (
                "kitty",
                &[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")],
                TrueColor,
                true,
                false,
            ),
            (
                "ghostty",
                &[("TERM", "xterm-ghostty"), ("TERM_PROGRAM", "ghostty")],
                TrueColor,
                true,
                false,
            ),
            (
                "wezterm",
                &[("TERM", "xterm-256color"), ("WEZTERM_PANE", "0")],
                TrueColor,
                true,
                false,
            ),
            (
                "iterm2",
                &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "iTerm.app")],
                TrueColor,
                true,
                false,
            ),
            ("foot", &[("TERM", "foot")], TrueColor, true, false),
            (
                "vte new",
                &[("TERM", "xterm-256color"), ("VTE_VERSION", "7600")],
                TrueColor,
                true,
                false,
            ),
            (
                "vte old",
                &[("TERM", "xterm-256color"), ("VTE_VERSION", "4000")],
                Ansi256,
                false,
                false,
            ),
            (
                "kitty inside tmux",
                &[
                    ("TERM", "tmux-256color"),
                    ("TMUX", "/tmp/tmux-1000/default,1,0"),
                    ("KITTY_WINDOW_ID", "1"),
                ],
                Ansi256,
                false,
                true,
            ),
            (
                "tmux with COLORTERM",
                &[
                    ("TERM", "screen-256color"),
                    ("TMUX", "1"),
                    ("COLORTERM", "truecolor"),
                ],
                TrueColor,
                false,
                true,
            ),
            (
                "screen",
                &[("TERM", "screen"), ("STY", "123.pts-0")],
                Ansi16,
                false,
                true,
            ),
            (
                "xterm-256color",
                &[("TERM", "xterm-256color")],
                Ansi256,
                false,
                false,
            ),
            (
                "xterm + COLORTERM",
                &[("TERM", "xterm-256color"), ("COLORTERM", "24bit")],
                TrueColor,
                false,
                false,
            ),
            ("linux console", &[("TERM", "linux")], Ansi16, false, false),
            ("nothing", &[], Ansi16, false, false),
            (
                "empty values are unset",
                &[("TERM", "xterm"), ("KITTY_WINDOW_ID", ""), ("TMUX", "")],
                Ansi16,
                false,
                false,
            ),
        ];
        for &(name, env, depth, modern, mux) in cases {
            let c = caps(env);
            assert_eq!(c.depth, depth, "{name}: depth");
            assert_eq!(c.hyperlinks, modern, "{name}: hyperlinks");
            assert_eq!(c.styled_underline, modern, "{name}: styled underline");
            assert_eq!(c.multiplexer, mux, "{name}: multiplexer");
            assert!(c.sync_output, "{name}: sync output");
            assert!(!c.no_color, "{name}: no_color");
        }
    }

    #[test]
    fn test_no_color() {
        assert!(caps(&[("NO_COLOR", "1"), ("TERM", "xterm-kitty")]).no_color);
        assert!(!caps(&[("NO_COLOR", "")]).no_color);
    }

    #[test]
    fn test_colorfgbg() {
        assert_eq!(colorfgbg_is_light("0;15"), Some(true));
        assert_eq!(colorfgbg_is_light("15;0"), Some(false));
        assert_eq!(colorfgbg_is_light("0;default;7"), Some(true));
        assert_eq!(colorfgbg_is_light("7;8"), Some(false));
        assert_eq!(colorfgbg_is_light("default"), None);
        assert_eq!(colorfgbg_is_light("0;99"), None);
        assert_eq!(caps(&[("COLORFGBG", "0;15")]).colorfgbg_light, Some(true));
    }

    #[test]
    fn test_default_caps_are_plain() {
        let c = Caps::default();
        assert!(!c.hyperlinks && !c.styled_underline);
        assert_eq!(c.depth, ColorDepth::TrueColor);
        assert_eq!(c.bg_fg(), None);
        assert_eq!(c.colors, ColorQuery::NotAsked(SkipReason::NotNeeded));
    }

    #[test]
    fn test_query_skip_reason() {
        let kitty = caps(&[("TERM", "xterm-kitty")]);
        assert_eq!(kitty.query_skip(true), None);
        assert_eq!(kitty.query_skip(false), Some(SkipReason::NotTty));
        let no_color = caps(&[("NO_COLOR", "1"), ("TERM", "xterm-kitty")]);
        assert_eq!(no_color.query_skip(true), Some(SkipReason::NoColor));
        let ansi16 = caps(&[("TERM", "xterm")]);
        assert_eq!(ansi16.depth, ColorDepth::Ansi16);
        assert_eq!(ansi16.query_skip(true), Some(SkipReason::Ansi16));
    }
}
