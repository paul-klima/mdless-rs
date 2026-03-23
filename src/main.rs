#![allow(missing_docs)]
#[cfg(feature = "ascii")]
mod ascii_render;
mod cli;
#[cfg(feature = "graphics")]
mod graphics_render;
mod help;
mod info;
mod highlight;
mod input;
#[cfg(any(feature = "ascii", feature = "graphics"))]
mod mermaid;
mod pager;
mod parser;
#[cfg(feature = "graphics")]
mod protocols;
mod renderer;
mod search;
mod style;
mod table;
mod wrap;

use std::io::{self, IsTerminal, Read, Write};

use anyhow::{Context, Result};
use crossterm::terminal;

/// Maximum input size: 100 MiB. Prevents OOM from huge files or infinite streams.
const MAX_INPUT_BYTES: u64 = 100 * 1024 * 1024;

fn main() -> Result<()> {
    let args = cli::parse();
    if args.info {
        return info::print_info();
    }
    let no_color = std::env::var("NO_COLOR").is_ok();

    let (content, filename) = if let Some(path) = args.file {
        let metadata =
            std::fs::metadata(&path).with_context(|| format!("Failed to stat {path}"))?;
        if metadata.is_file() && metadata.len() > MAX_INPUT_BYTES {
            anyhow::bail!(
                "File too large: {} bytes (max {} bytes)",
                metadata.len(),
                MAX_INPUT_BYTES
            );
        }
        let file = std::fs::File::open(&path).with_context(|| format!("Failed to open {path}"))?;
        let mut content = String::new();
        file.take(MAX_INPUT_BYTES)
            .read_to_string(&mut content)
            .with_context(|| format!("Failed to read {path}"))?;
        (content, Some(path))
    } else if !io::stdin().is_terminal() {
        let mut content = String::new();
        io::stdin()
            .take(MAX_INPUT_BYTES)
            .read_to_string(&mut content)
            .context("Failed to read stdin")?;
        (content, None)
    } else {
        let _ = writeln!(std::io::stderr(), "Usage: mdless-rs <file.md>");
        let _ = writeln!(std::io::stderr(), "       cat file.md | mdless-rs");
        std::process::exit(1);
    };

    // Detect terminal capabilities and resolve renderer
    let protocol = renderer::detect_protocol();
    let diagram_renderer = renderer::resolve_renderer(protocol);

    // If stdout is not a terminal (piped output), just render and print
    if !io::stdout().is_terminal() {
        let w = std::env::var("COLUMNS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(80);
        let doc_lines = parser::render(&content, w, diagram_renderer.as_ref());
        let mut stdout = io::stdout();
        for dl in &doc_lines {
            if let style::DocumentLine::Text(line) = dl {
                for span in &line.spans {
                    write!(stdout, "{}", span.to_styled_content(no_color))?;
                }
                writeln!(stdout)?;
            }
            // Skip Image and ImageContinuation in piped output
        }
        return Ok(());
    }

    let (width, height) = terminal::size().context("Failed to get terminal size")?;
    let mut pager = pager::Pager::new(content, filename, no_color, width, height, diagram_renderer);
    pager.run()
}
