use std::path::PathBuf;

use clap::{CommandFactory, Parser, error::ErrorKind};

use crate::theme::ThemeName;

/// Environment variable that selects the theme (the `--theme` flag wins).
pub const THEME_ENV: &str = "MDLESS_THEME";

/// `--help` epilogue; its key summary is checked against the help overlay
/// (`help.rs` tests).
pub const AFTER_HELP: &str = "\
Keys: j/k scroll, Space/b page, g/G top/bottom, ]/[ headings, / search,
      n/N next/prev match, Tab/Enter select and follow a link, Backspace
      back, m collapse/expand the frontmatter, i show/hide hidden-character
      markers, h or ? help, q quit.

A directory opens its index.md (else README.md). Inside an OKF bundle (a
root index.md with okf_version) links are only followed within the bundle.

Hidden characters (zero-width and bidi controls, Unicode tag characters,
control codes) are shown as markers such as ⟨ZWSP⟩ or ⟨hidden text: “…”⟩,
with a warning in the status bar; they are never written raw.

When stdout is not a terminal, the rendered document is written as plain text.

Themes: auto (default), dark, light, ansi, mono, classic. `auto` asks the
terminal for its colours and adapts; see --list-themes.

Environment:
  MDLESS_THEME  theme to use when --theme is not given
  NO_COLOR      if set to a non-empty value, disable colors (mono theme)
  COLORFGBG     light/dark hint for `auto` when the terminal does not answer
  COLUMNS       output width when stdout is not a terminal

Examples:
  mdless-rs README.md
  cat notes.md | mdless-rs
  mdless-rs - < notes.md";

#[derive(Parser, Debug)]
#[command(
    name = "mdless-rs",
    about = "Terminal markdown pager",
    version,
    after_help = AFTER_HELP
)]
pub struct Args {
    /// Markdown file or directory to display (`-` or omitted: read standard input)
    pub file: Option<PathBuf>,

    /// Colour theme
    #[arg(
        long,
        value_enum,
        ignore_case = true,
        value_name = "THEME",
        help = "Colour theme [default: auto; env: MDLESS_THEME]"
    )]
    pub theme: Option<ThemeName>,

    /// List the available themes and exit
    #[arg(long)]
    pub list_themes: bool,

    /// Show detected terminal capabilities and exit
    #[arg(long)]
    pub info: bool,
}

impl Args {
    /// The input file, or `None` for stdin (no argument or `-`).
    pub fn input_path(&self) -> Option<&PathBuf> {
        self.file.as_ref().filter(|p| p.as_os_str() != "-")
    }
}

/// Where the theme choice came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeSource {
    Flag,
    Env,
    /// `MDLESS_THEME` holds an unknown name (it is ignored).
    InvalidEnv(String),
    Default,
}

/// The theme to use: `--theme`, else `MDLESS_THEME`, else `auto`.
pub fn theme_choice(flag: Option<ThemeName>, env: Option<&str>) -> (ThemeName, ThemeSource) {
    let from_env = || {
        env.map(str::trim).filter(|v| !v.is_empty()).map_or(
            (ThemeName::Auto, ThemeSource::Default),
            |value| {
                ThemeName::parse(value).map_or_else(
                    || (ThemeName::Auto, ThemeSource::InvalidEnv(value.to_owned())),
                    |theme| (theme, ThemeSource::Env),
                )
            },
        )
    };
    flag.map_or_else(from_env, |theme| (theme, ThemeSource::Flag))
}

pub fn parse() -> Args {
    Args::parse()
}

/// Print a clap-style usage error (to stderr) and exit with status 2.
pub fn usage_error(message: &str) -> ! {
    Args::command()
        .error(ErrorKind::MissingRequiredArgument, message)
        .exit()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_no_args() {
        let args = Args::try_parse_from(["mdless-rs"]).unwrap();
        assert!(args.file.is_none());
        assert!(args.input_path().is_none());
    }

    #[test]
    fn test_with_file() {
        let args = Args::try_parse_from(["mdless-rs", "test.md"]).unwrap();
        assert_eq!(args.file, Some(PathBuf::from("test.md")));
        assert_eq!(args.input_path(), Some(&PathBuf::from("test.md")));
    }

    #[test]
    fn test_dash_is_stdin() {
        let args = Args::try_parse_from(["mdless-rs", "-"]).unwrap();
        assert!(args.input_path().is_none());
    }

    #[test]
    fn test_version_flag() {
        let result = Args::try_parse_from(["mdless-rs", "--version"]);
        assert!(result.is_err()); // --version causes early exit/error
    }

    #[test]
    fn test_info_flag() {
        let args = Args::try_parse_from(["mdless-rs", "--info"]).unwrap();
        assert!(args.info);
    }

    #[test]
    fn test_info_flag_with_file() {
        let args = Args::try_parse_from(["mdless-rs", "--info", "test.md"]).unwrap();
        assert!(args.info);
        assert_eq!(args.file, Some(PathBuf::from("test.md")));
    }

    #[test]
    fn test_theme_flag() {
        let args = Args::try_parse_from(["mdless-rs", "--theme", "light", "a.md"]).unwrap();
        assert_eq!(args.theme, Some(ThemeName::Light));
        let args = Args::try_parse_from(["mdless-rs", "--theme=Classic"]).unwrap();
        assert_eq!(args.theme, Some(ThemeName::Classic));
        assert!(Args::try_parse_from(["mdless-rs", "--theme", "solarized"]).is_err());
        assert!(
            Args::try_parse_from(["mdless-rs", "--list-themes"])
                .unwrap()
                .list_themes
        );
    }

    #[test]
    fn test_theme_choice_precedence() {
        use ThemeName::{Auto, Dark, Light};
        assert_eq!(
            theme_choice(Some(Dark), Some("light")),
            (Dark, ThemeSource::Flag)
        );
        assert_eq!(theme_choice(None, Some("light")), (Light, ThemeSource::Env));
        assert_eq!(
            theme_choice(None, Some(" LIGHT ")),
            (Light, ThemeSource::Env)
        );
        assert_eq!(theme_choice(None, None), (Auto, ThemeSource::Default));
        assert_eq!(theme_choice(None, Some("")), (Auto, ThemeSource::Default));
        assert_eq!(
            theme_choice(None, Some("neon")),
            (Auto, ThemeSource::InvalidEnv("neon".to_owned()))
        );
    }

    #[test]
    fn test_command_is_valid() {
        Args::command().debug_assert();
    }
}
