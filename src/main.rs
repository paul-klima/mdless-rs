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

use std::io::{self, IsTerminal, Read};

use anyhow::{Context, Result};
use crossterm::terminal;

fn main() -> Result<()> {
    let args = cli::parse();
    let no_color = std::env::var("NO_COLOR").is_ok();

    let (content, filename) = if let Some(ref path) = args.file {
        let content =
            std::fs::read_to_string(path).with_context(|| format!("Failed to read {}", path))?;
        (content, Some(path.clone()))
    } else if !io::stdin().is_terminal() {
        let mut content = String::new();
        io::stdin()
            .read_to_string(&mut content)
            .context("Failed to read stdin")?;
        (content, None)
    } else {
        eprintln!("Usage: mdless <file.md>");
        eprintln!("       cat file.md | mdless");
        std::process::exit(1);
    };

    // If stdout is not a terminal (piped output), just render and print
    if !io::stdout().is_terminal() {
        let (w, _) = (80, 24);
        let lines = parser::render(&content, w);
        for line in &lines {
            for span in &line.spans {
                if no_color {
                    print!("{}", span.text);
                } else {
                    print!("{}", span.to_styled_content(no_color));
                }
            }
            println!();
        }
        return Ok(());
    }

    // For piped stdin, reopen /dev/tty for keyboard input
    if args.file.is_none() {
        // stdin was piped — crossterm will need the real terminal.
        // On Linux, crossterm reads from /dev/tty when stdin isn't a terminal,
        // as long as we've already consumed stdin above.
    }

    let (width, height) = terminal::size().context("Failed to get terminal size")?;
    let mut pager = pager::Pager::new(content, filename, no_color, width, height);
    pager.run()
}
