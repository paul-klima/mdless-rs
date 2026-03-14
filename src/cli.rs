use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "mdless", about = "Terminal markdown pager", version)]
pub struct Args {
    /// Markdown file to display
    pub file: Option<String>,
}

pub fn parse() -> Args {
    Args::parse()
}
