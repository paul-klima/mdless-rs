#![allow(missing_docs)]
mod cli;
mod help;
mod highlight;
mod input;
mod pager;
mod parser;
mod search;
mod style;
mod table;
mod wrap;

use std::io::{self, IsTerminal, Read, Write};

use anyhow::{Context, Result};
use crossterm::terminal;

fn main() -> Result<()> {
    let args = cli::parse();
    let no_color = std::env::var("NO_COLOR").is_ok();

    let (content, filename) = if let Some(path) = args.file {
        let content =
            std::fs::read_to_string(&path).with_context(|| format!("Failed to read {path}"))?;
        (content, Some(path))
    } else if !io::stdin().is_terminal() {
        let mut content = String::new();
        io::stdin()
            .read_to_string(&mut content)
            .context("Failed to read stdin")?;
        (content, None)
    } else {
        let _ = writeln!(std::io::stderr(), "Usage: mdless <file.md>");
        let _ = writeln!(std::io::stderr(), "       cat file.md | mdless");
        std::process::exit(1);
    };

    // If stdout is not a terminal (piped output), just render and print
    if !io::stdout().is_terminal() {
        let w = std::env::var("COLUMNS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(80);
        let lines = parser::render(&content, w);
        let mut stdout = io::stdout();
        for line in &lines {
            for span in &line.spans {
                write!(stdout, "{}", span.to_styled_content(no_color))?;
            }
            writeln!(stdout)?;
        }
        return Ok(());
    }

    let (width, height) = terminal::size().context("Failed to get terminal size")?;
    let mut pager = pager::Pager::new(content, filename, no_color, width, height);
    pager.run()
}
