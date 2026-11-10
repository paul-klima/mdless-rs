use std::path::PathBuf;

use clap::{CommandFactory, Parser, error::ErrorKind};

const AFTER_HELP: &str = "\
Keys: j/k scroll, Space/b page, g/G top/bottom, ]/[ headings, / search,
      n/N next/prev match, h or ? help, q quit.

When stdout is not a terminal, the rendered document is written as plain text.

Environment:
  NO_COLOR   if set to a non-empty value, disable colors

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
    /// Markdown file to display (`-` or omitted: read standard input)
    pub file: Option<PathBuf>,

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

/// `NO_COLOR` is honoured only when present *and non-empty* (no-color.org).
pub fn no_color_requested() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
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
    fn test_command_is_valid() {
        Args::command().debug_assert();
    }
}
