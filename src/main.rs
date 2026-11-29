#![allow(missing_docs)]
#[cfg(feature = "ascii")]
mod ascii_render;
mod cli;
mod help;
mod highlight;
mod info;
mod input;
mod links;
#[cfg(feature = "ascii")]
mod mermaid;
mod okf;
mod pager;
mod parser;
mod renderer;
mod search;
mod source;
mod style;
mod table;
mod termcaps;
mod theme;
mod wrap;

use std::io::{self, BufWriter, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Context, Result};
use crossterm::terminal;

/// Width limits for piped (non-TTY) output.
const MIN_PIPE_WIDTH: usize = 20;
const MAX_PIPE_WIDTH: usize = 1000;
const DEFAULT_PIPE_WIDTH: usize = 80;

const TRUNCATED_WARNING: &str = "warning: input truncated at 100 MiB";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            if is_broken_pipe(&err) {
                return ExitCode::SUCCESS;
            }
            // One line, with control/bidi characters from paths neutralised.
            let msg = pager::sanitize_for_display(&format!("{err:#}"));
            let _ = writeln!(io::stderr(), "mdless-rs: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|e| {
        e.downcast_ref::<io::Error>()
            .is_some_and(|io| io.kind() == io::ErrorKind::BrokenPipe)
    })
}

fn run() -> Result<ExitCode> {
    let args = cli::parse();
    let env_theme = std::env::var(cli::THEME_ENV).ok();
    let (choice, source) = cli::theme_choice(args.theme, env_theme.as_deref());
    if let cli::ThemeSource::InvalidEnv(value) = &source {
        let value = pager::sanitize_for_display(value);
        let _ = writeln!(
            io::stderr(),
            "mdless-rs: ignoring {}={value}: not a theme (see --list-themes)",
            cli::THEME_ENV
        );
    }
    if args.list_themes {
        let styled = io::stdout().is_terminal();
        // The samples (and auto's "now:") need the terminal's colours,
        // whichever theme is selected.
        let caps = detect_caps(styled);
        let mut out = io::stdout().lock();
        return match info::list_themes(&mut out, &caps, choice, styled) {
            Err(e) if is_broken_pipe(&e) => Ok(ExitCode::SUCCESS),
            other => other.map(|()| ExitCode::SUCCESS),
        };
    }
    if args.info {
        info::print_info(&detect_caps(true), choice, &source)?;
        return Ok(ExitCode::SUCCESS);
    }
    let input = read_input(&args)?;

    // Resolve diagram renderer
    let diagram_renderer = renderer::resolve_renderer();

    // Not a terminal (piped/redirected): print plain text, no escape codes.
    if !io::stdout().is_terminal() {
        if input.truncated {
            let _ = writeln!(io::stderr(), "mdless-rs: {TRUNCATED_WARNING}");
        }
        let width = piped_width(std::env::var("COLUMNS").ok().as_deref(), || {
            terminal::size().ok().map(|(w, _)| usize::from(w))
        });
        // Plain text: the mono theme keeps the text markers (back-ticks,
        // gutters) and links keep their URL.
        let mono = theme::Theme::mono();
        let options = parser::RenderOptions::plain(&mono);
        let doc_lines = parser::render_with(&input.text, width, diagram_renderer.as_ref(), options);
        return match write_plain(&doc_lines) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
            other => other.map(|()| ExitCode::SUCCESS).map_err(Into::into),
        };
    }

    let caps = detect_caps(choice == theme::ThemeName::Auto);
    theme::set_current(theme::resolve(choice, &caps.theme_context()));
    let (width, height) = terminal::size().context("cannot get the terminal size")?;
    let mut pager = pager::Pager::new(
        input.text,
        input.name.as_deref(),
        input.path,
        &caps,
        (width, height),
        diagram_renderer,
    );
    if input.truncated {
        pager.set_message(TRUNCATED_WARNING);
    }
    let outcome = pager.run()?;
    Ok(outcome.map_or(ExitCode::SUCCESS, pager::exit_with_signal))
}

/// Detect the terminal's capabilities from the environment and, with
/// `query`, ask the terminal for its background and foreground (OSC 11/10).
/// The query is only sent when stdout is a terminal, colours are on and the
/// terminal has more than 16 colours. Stdin may be a pipe (`cat x.md |
/// mdless-rs`): the query goes to the terminal itself, and in the pager path
/// it runs only after stdin has been read.
fn detect_caps(query: bool) -> termcaps::Caps {
    let mut caps = termcaps::detect_from_env();
    if query
        && !caps.no_color
        && caps.depth != theme::ColorDepth::Ansi16
        && io::stdout().is_terminal()
    {
        caps.colors = termcaps::query_colors(termcaps::QUERY_TIMEOUT);
    }
    caps
}

fn read_input(args: &cli::Args) -> Result<source::Source> {
    if let Some(path) = args.input_path() {
        source::read_file(path)
    } else {
        let stdin = io::stdin();
        if args.file.is_none() && stdin.is_terminal() {
            cli::usage_error("no input: give a markdown file, or pipe markdown into stdin");
        }
        let (text, truncated) = source::read_limited(stdin.lock()).context("standard input")?;
        Ok(source::Source {
            text,
            name: None,
            path: None,
            truncated,
        })
    }
}

/// Width for piped output: `$COLUMNS` if it is a number (an explicit
/// override), else the controlling terminal's width, else 80; clamped to
/// 20..=1000.
fn piped_width(columns: Option<&str>, terminal_width: impl FnOnce() -> Option<usize>) -> usize {
    columns
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&w| w > 0)
        .or_else(|| terminal_width().filter(|&w| w > 0))
        .unwrap_or(DEFAULT_PIPE_WIDTH)
        .clamp(MIN_PIPE_WIDTH, MAX_PIPE_WIDTH)
}

/// Write the document as plain text (no escape sequences).
fn write_plain(lines: &[style::StyledLine]) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(64 * 1024, io::stdout().lock());
    for dl in lines {
        let line = dl;
        for span in &line.spans {
            out.write_all(span.text.as_bytes())?;
        }
        out.write_all(b"\n")?;
    }
    out.flush()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_piped_width() {
        assert_eq!(piped_width(Some("120"), || Some(50)), 120);
        assert_eq!(piped_width(Some("0"), || Some(50)), 50);
        assert_eq!(piped_width(Some("abc"), || None), 80);
        assert_eq!(piped_width(None, || Some(50)), 50);
        assert_eq!(piped_width(None, || None), 80);
        assert_eq!(piped_width(Some("5"), || None), 20);
        assert_eq!(piped_width(Some("1000000000"), || None), 1000);
    }

    #[test]
    fn test_broken_pipe_detection() {
        let err = anyhow::Error::from(io::Error::from(io::ErrorKind::BrokenPipe));
        assert!(is_broken_pipe(&err));
        let err = anyhow::anyhow!("other");
        assert!(!is_broken_pipe(&err));
    }
}
