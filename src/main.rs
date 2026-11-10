#![allow(missing_docs)]
#[cfg(feature = "ascii")]
mod ascii_render;
mod cli;
mod help;
mod highlight;
mod info;
mod input;
#[cfg(feature = "ascii")]
mod mermaid;
mod pager;
mod parser;
mod renderer;
mod search;
mod style;
mod table;
mod termcaps;
mod theme;
mod wrap;

use std::io::{self, BufWriter, IsTerminal, Read, Write};
use std::process::ExitCode;

use anyhow::{Context, Result};
use crossterm::terminal;

/// Maximum input size: 100 MiB. Prevents OOM from huge files or infinite streams.
const MAX_INPUT_BYTES: u64 = 100 * 1024 * 1024;

/// Width limits for piped (non-TTY) output.
const MIN_PIPE_WIDTH: usize = 20;
const MAX_PIPE_WIDTH: usize = 1000;
const DEFAULT_PIPE_WIDTH: usize = 80;

const TRUNCATED_WARNING: &str = "warning: input truncated at 100 MiB";

/// Input text plus where it came from.
struct Input {
    text: String,
    name: Option<String>,
    truncated: bool,
}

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
        let caps = detect_caps(choice == theme::ThemeName::Auto);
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
        let options = parser::RenderOptions {
            theme: &theme::Theme::mono(),
            hyperlinks: false,
        };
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
        &caps,
        width,
        height,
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
/// The query is only sent when stdin and stdout are terminals, colours are
/// on and the terminal has more than 16 colours.
fn detect_caps(query: bool) -> termcaps::Caps {
    let mut caps = termcaps::detect_from_env();
    if query
        && !caps.no_color
        && caps.depth != theme::ColorDepth::Ansi16
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
    {
        caps.colors = termcaps::query_colors(termcaps::QUERY_TIMEOUT);
    }
    caps
}

fn read_input(args: &cli::Args) -> Result<Input> {
    if let Some(path) = args.input_path() {
        let name = path.display().to_string();
        let file = std::fs::File::open(path).with_context(|| name.clone())?;
        let metadata = file.metadata().with_context(|| name.clone())?;
        if metadata.is_dir() {
            anyhow::bail!("{name}: is a directory");
        }
        if metadata.is_file() && metadata.len() > MAX_INPUT_BYTES {
            anyhow::bail!(
                "{name}: file too large ({} bytes, limit {MAX_INPUT_BYTES} bytes)",
                metadata.len()
            );
        }
        let (text, truncated) = read_limited(file).with_context(|| name.clone())?;
        Ok(Input {
            text,
            name: Some(name),
            truncated,
        })
    } else {
        let stdin = io::stdin();
        if args.file.is_none() && stdin.is_terminal() {
            cli::usage_error("no input: give a markdown file, or pipe markdown into stdin");
        }
        let (text, truncated) = read_limited(stdin.lock()).context("standard input")?;
        Ok(Input {
            text,
            name: None,
            truncated,
        })
    }
}

/// Read at most [`MAX_INPUT_BYTES`]; returns the (lossily decoded) text and
/// whether the input was longer and therefore truncated.
fn read_limited(reader: impl Read) -> io::Result<(String, bool)> {
    let mut buf = Vec::new();
    reader.take(MAX_INPUT_BYTES + 1).read_to_end(&mut buf)?;
    let truncated = buf.len() as u64 > MAX_INPUT_BYTES;
    if truncated {
        buf.truncate(usize::try_from(MAX_INPUT_BYTES).unwrap_or(usize::MAX));
        trim_partial_utf8_tail(&mut buf);
    }
    Ok((decode_lossy(buf), truncated))
}

/// Decode UTF-8, replacing invalid sequences with U+FFFD instead of failing.
fn decode_lossy(buf: Vec<u8>) -> String {
    String::from_utf8(buf).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Drop an incomplete multi-byte UTF-8 sequence at the end of `buf` (left
/// over from cutting the input at a byte limit).
fn trim_partial_utf8_tail(buf: &mut Vec<u8>) {
    let len = buf.len();
    // The lead byte of the last sequence is at most 4 bytes back.
    for back in 1..=len.min(4) {
        let Some(&b) = buf.get(len - back) else {
            return;
        };
        if b & 0xC0 == 0x80 {
            continue; // continuation byte
        }
        let needed = match b {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        if needed > back {
            buf.truncate(len - back);
        }
        return;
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
fn write_plain(lines: &[style::DocumentLine]) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(64 * 1024, io::stdout().lock());
    for dl in lines {
        let style::DocumentLine::Text(line) = dl;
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
    fn test_trim_partial_utf8_tail() {
        let mut v = "aé".as_bytes().to_vec();
        v.pop(); // cut inside 'é'
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"a");

        let mut v = "a日".as_bytes().to_vec();
        v.pop();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"a");

        let mut v = "a日".as_bytes().to_vec();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, "a日".as_bytes());

        let mut v = b"ab".to_vec();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"ab");

        let mut v: Vec<u8> = Vec::new();
        trim_partial_utf8_tail(&mut v);
        assert!(v.is_empty());
    }

    #[test]
    fn test_decode_lossy() {
        assert_eq!(decode_lossy(b"caf\xe9".to_vec()), "caf\u{fffd}");
        assert_eq!(decode_lossy(b"ok".to_vec()), "ok");
    }

    #[test]
    fn test_read_limited_small() {
        let (text, truncated) = read_limited(&b"# hi\n"[..]).unwrap();
        assert_eq!(text, "# hi\n");
        assert!(!truncated);
    }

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
