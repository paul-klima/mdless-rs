use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "mdless-rs", about = "Terminal markdown pager", version)]
pub struct Args {
    /// Markdown file to display
    pub file: Option<String>,

    /// Show detected terminal capabilities and exit
    #[arg(long)]
    pub info: bool,
}

pub fn parse() -> Args {
    Args::parse()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_no_args() {
        let args = Args::try_parse_from(["mdless-rs"]).unwrap();
        assert!(args.file.is_none());
    }

    #[test]
    fn test_with_file() {
        let args = Args::try_parse_from(["mdless-rs", "test.md"]).unwrap();
        assert_eq!(args.file, Some("test.md".to_string()));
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
        assert_eq!(args.file, Some("test.md".to_string()));
    }
}
