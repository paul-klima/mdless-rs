//! Terminal capability information display (`--info`) and the theme list
//! (`--list-themes`).

use std::io::Write;

use anyhow::Result;
use crossterm::style::StyledContent;

use crate::cli::ThemeSource;
use crate::style::{Output, SpanStyle};
use crate::termcaps::{Caps, ColorQuery, SkipReason};
use crate::theme::{ColorDepth, Theme, ThemeName};

/// Returns a list of compiled feature names.
fn compiled_features() -> String {
    let mut features = Vec::new();
    if cfg!(feature = "ascii") {
        features.push("ascii");
    }
    if features.is_empty() {
        "none".to_owned()
    } else {
        features.join(", ")
    }
}

/// Environment variables that influence detection.
const VARS: &[&str] = &[
    "TERM",
    "TERM_PROGRAM",
    "COLORTERM",
    "COLORFGBG",
    "NO_COLOR",
    "MDLESS_THEME",
    "TMUX",
    "STY",
    "KITTY_WINDOW_ID",
    "GHOSTTY_RESOURCES_DIR",
    "WEZTERM_PANE",
    "VTE_VERSION",
    "WT_SESSION",
];

/// Gathers relevant environment variable values for display.
fn gather_env_vars() -> Vec<(&'static str, String)> {
    VARS.iter()
        .map(|&name| {
            let value = std::env::var(name).map_or_else(
                |_| "(not set)".to_owned(),
                |v| crate::pager::sanitize_for_display(&v),
            );
            (name, value)
        })
        .collect()
}

const fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn query_text(colors: ColorQuery, bg: bool) -> String {
    match colors {
        ColorQuery::NotAsked(reason) => {
            let why = match reason {
                SkipReason::NotNeeded => "the theme is not auto",
                SkipReason::NoColor => "NO_COLOR is set",
                SkipReason::Ansi16 => {
                    "only 16 colours; COLORTERM=truecolor or a 256-colour TERM enables it"
                }
                SkipReason::NotTty => "stdout is not a terminal",
            };
            format!("not asked ({why})")
        }
        ColorQuery::NoAnswer => "no answer".to_owned(),
        ColorQuery::Answered { bg: b, fg: f } => {
            let (c, osc) = if bg { (b, 11) } else { (f, 10) };
            format!("{c} (OSC {osc})")
        }
    }
}

const fn source_text(source: &ThemeSource) -> &'static str {
    match source {
        ThemeSource::Flag => "--theme",
        ThemeSource::Env => "MDLESS_THEME",
        ThemeSource::InvalidEnv(_) => "default; MDLESS_THEME is not a theme name",
        ThemeSource::Default => "default",
    }
}

/// What a theme resolved to, e.g. `auto (dark, derived from the terminal's
/// colours)`. The light/dark side decides the syntax-highlighting palette.
fn resolved_text(choice: ThemeName, theme: &Theme) -> String {
    match (choice, theme.name) {
        (ThemeName::Auto, ThemeName::Auto) => {
            let side = if theme.dark { "dark" } else { "light" };
            format!("auto ({side}, derived from the terminal's colours)")
        }
        (ThemeName::Auto, other) => format!("auto → {other}"),
        (chosen, other) if chosen == other => other.to_string(),
        (chosen, other) => format!("{chosen} → {other} (forced by NO_COLOR or 16 colours)"),
    }
}

/// What `auto` resolves to right now, for `--list-themes`. Unless forced
/// (`NO_COLOR`, 16 colours), that depends on the terminal's colours, so it
/// is not known when the terminal was not asked.
fn auto_now_text(caps: &Caps, theme: &Theme) -> String {
    let forced = matches!(theme.name, ThemeName::Mono | ThemeName::Ansi);
    if matches!(caps.colors, ColorQuery::NotAsked(_)) && !forced {
        "not known (the terminal's colours were not asked)".to_owned()
    } else {
        resolved_text(ThemeName::Auto, theme)
    }
}

/// Prints detected terminal capabilities to stderr.
pub fn print_info(caps: &Caps, choice: ThemeName, source: &ThemeSource) -> Result<()> {
    let mut stderr = std::io::stderr().lock();
    let theme = crate::theme::resolve(choice, &caps.theme_context());
    write_info(&mut stderr, caps, choice, source, &theme)
}

fn write_info(
    out: &mut impl Write,
    caps: &Caps,
    choice: ThemeName,
    source: &ThemeSource,
    theme: &Theme,
) -> Result<()> {
    writeln!(out, "Terminal Info")?;
    for (name, value) in gather_env_vars() {
        let label = format!("{name}:");
        writeln!(out, "  {label:<23}{value}")?;
    }
    writeln!(out)?;
    writeln!(out, "Compiled features:  {}", compiled_features())?;
    let size_str = crossterm::terminal::size()
        .map_or_else(|_| "unavailable".to_owned(), |(w, h)| format!("{w}x{h}"));
    writeln!(out, "Terminal size:      {size_str}")?;
    let color = if caps.no_color {
        "disabled (NO_COLOR)"
    } else {
        "enabled"
    };
    writeln!(out, "Color:              {color}")?;
    writeln!(out, "Colour depth:       {}", caps.depth)?;
    writeln!(out, "Background:         {}", query_text(caps.colors, true))?;
    writeln!(
        out,
        "Foreground:         {}",
        query_text(caps.colors, false)
    )?;
    let fgbg = match caps.colorfgbg_light {
        Some(true) => "light background",
        Some(false) => "dark background",
        None => "unknown",
    };
    writeln!(out, "COLORFGBG:          {fgbg}")?;
    writeln!(
        out,
        "Theme:              {} (from {})",
        resolved_text(choice, theme),
        source_text(source)
    )?;
    writeln!(
        out,
        "Terminal:           {}",
        caps.terminal.unwrap_or("not identified")
    )?;
    writeln!(out, "Multiplexer:        {}", yes_no(caps.multiplexer))?;
    writeln!(out, "Hyperlinks (OSC 8): {}", yes_no(caps.hyperlinks))?;
    writeln!(out, "Styled underlines:  {}", yes_no(caps.styled_underline))?;
    Ok(())
}

/// A short sample of a theme's roles.
fn sample(theme: &Theme) -> Vec<(&'static str, SpanStyle)> {
    let code = if theme.inline_code.bg.is_some() {
        " code "
    } else {
        "`code`"
    };
    vec![
        ("Heading", theme.headings[0]),
        ("  ", SpanStyle::PLAIN),
        ("link", theme.link),
        ("  ", SpanStyle::PLAIN),
        (code, theme.inline_code),
        ("  ", SpanStyle::PLAIN),
        ("note", theme.alerts[0]),
        (" ", SpanStyle::PLAIN),
        ("tip", theme.alerts[1]),
        (" ", SpanStyle::PLAIN),
        ("warning", theme.alerts[3]),
        (" ", SpanStyle::PLAIN),
        ("caution", theme.alerts[4]),
        ("  ", SpanStyle::PLAIN),
        ("muted", theme.muted),
        ("  ", SpanStyle::PLAIN),
        ("match", theme.search_match),
    ]
}

/// Write the theme list to `out`. With `styled`, each theme gets a sample
/// line drawn in its colours (at the terminal's colour depth).
pub fn list_themes(
    out: &mut impl Write,
    caps: &Caps,
    choice: ThemeName,
    styled: bool,
) -> Result<()> {
    let ctx = caps.theme_context();
    for name in ThemeName::ALL {
        let marker = if name == choice { "*" } else { " " };
        writeln!(out, "{marker} {:<8} {}", name.as_str(), name.description())?;
        if !styled {
            continue;
        }
        let theme = crate::theme::resolve(name, &ctx);
        if name == ThemeName::Auto {
            writeln!(out, "  {:<8} now: {}", "", auto_now_text(caps, &theme))?;
        }
        let output = Output {
            depth: if theme.is_mono() {
                ColorDepth::Mono
            } else {
                caps.depth
            },
            styled_underline: caps.styled_underline,
        };
        write!(out, "  {:<8} ", "")?;
        for (text, style) in sample(&theme) {
            write!(
                out,
                "{}",
                StyledContent::new(style.to_content_style(output), text)
            )?;
        }
        writeln!(out)?;
    }
    if styled {
        writeln!(out)?;
    }
    writeln!(
        out,
        "Select with --theme <name> or MDLESS_THEME=<name>. NO_COLOR forces mono."
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ascii")]
    #[test]
    fn test_compiled_features_ascii() {
        assert_eq!(compiled_features(), "ascii");
    }

    #[cfg(not(feature = "ascii"))]
    #[test]
    fn test_compiled_features_none() {
        assert_eq!(compiled_features(), "none");
    }

    #[test]
    fn test_gather_env_vars_returns_expected_names() {
        let vars = gather_env_vars();
        let names: Vec<&str> = vars.iter().map(|(name, _)| *name).collect();
        for expected in [
            "TERM",
            "TERM_PROGRAM",
            "COLORTERM",
            "NO_COLOR",
            "MDLESS_THEME",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
        assert_eq!(vars.len(), VARS.len());
    }

    #[test]
    fn test_info_reports_caps_and_theme() {
        let caps = Caps {
            hyperlinks: true,
            colors: ColorQuery::Answered {
                bg: crate::theme::Rgb::new(0, 0, 0),
                fg: crate::theme::Rgb::new(255, 255, 255),
            },
            ..Caps::default()
        };
        let theme = crate::theme::resolve(ThemeName::Auto, &caps.theme_context());
        let mut buf = Vec::new();
        write_info(
            &mut buf,
            &caps,
            ThemeName::Auto,
            &ThemeSource::Default,
            &theme,
        )
        .unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(
            text.contains("Background:         #000000 (OSC 11)"),
            "{text}"
        );
        assert!(text.contains("Foreground:         #ffffff (OSC 10)"));
        assert!(
            text.contains("auto (dark, derived from the terminal's colours) (from default)"),
            "{text}"
        );
        let light = crate::theme::Theme::derived(
            ThemeName::Auto,
            crate::theme::Rgb::new(0x80, 0x80, 0x80),
            crate::theme::Rgb::new(0, 0, 0),
        );
        assert_eq!(
            resolved_text(ThemeName::Auto, &light),
            "auto (light, derived from the terminal's colours)"
        );
        assert!(text.contains("Hyperlinks (OSC 8): yes"));
        assert!(text.contains("Styled underlines:  no"));
        assert!(text.contains("Colour depth:       truecolor"));
    }

    #[test]
    fn test_query_text_gives_the_reason() {
        use crate::termcaps::SkipReason;
        let text = |r| query_text(ColorQuery::NotAsked(r), true);
        assert!(text(SkipReason::NoColor).contains("NO_COLOR"));
        assert!(text(SkipReason::Ansi16).contains("16 colours"));
        assert!(text(SkipReason::NotTty).contains("stdout is not a terminal"));
        assert!(!text(SkipReason::NoColor).contains("terminal on"));
        assert_eq!(query_text(ColorQuery::NoAnswer, false), "no answer");
    }

    #[test]
    fn test_resolved_text() {
        assert_eq!(
            resolved_text(ThemeName::Auto, &Theme::light()),
            "auto → light"
        );
        assert_eq!(resolved_text(ThemeName::Dark, &Theme::dark()), "dark");
        assert!(resolved_text(ThemeName::Dark, &Theme::ansi()).contains("forced"));
    }

    #[test]
    fn test_list_themes_plain_and_styled() {
        let caps = Caps::default();
        let mut plain = Vec::new();
        list_themes(&mut plain, &caps, ThemeName::Auto, false).unwrap();
        let plain = String::from_utf8(plain).unwrap();
        for name in ThemeName::ALL {
            assert!(plain.contains(name.as_str()), "{name}");
        }
        assert!(plain.starts_with("* auto"));
        assert!(!plain.contains('\x1b'));

        let mut styled = Vec::new();
        list_themes(&mut styled, &caps, ThemeName::Light, true).unwrap();
        let styled = String::from_utf8(styled).unwrap();
        assert!(styled.contains('\x1b'));
        assert!(styled.contains("* light"));
        // The terminal was not asked: auto's result is not known.
        assert!(!styled.contains("now: auto → dark"), "{styled}");
        assert!(styled.contains("now: not known"), "{styled}");

        // Asked without an answer: auto falls back to dark.
        let no_answer = Caps {
            colors: ColorQuery::NoAnswer,
            ..Caps::default()
        };
        let mut out = Vec::new();
        list_themes(&mut out, &no_answer, ThemeName::Light, true).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("now: auto → dark"));

        // Forced by NO_COLOR: known without asking.
        let no_color = Caps {
            no_color: true,
            ..Caps::default()
        };
        let mut out = Vec::new();
        list_themes(&mut out, &no_color, ThemeName::Light, true).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("now: auto → mono"));
    }
}
