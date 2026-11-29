//! Mermaid diagram rendering via the `figurehead` crate, plus arrow-flow
//! step lists drawn as boxes.
//!
//! Pipeline: budget check → [`preprocess_mermaid`] (rewrite the source into
//! the subset figurehead handles, per diagram type) → `figurehead::render`
//! inside [`catch_silently`] → validation (flowchart nodes, sequence
//! participants/messages) and sequence overlays (notes, self-messages) →
//! width check → styled lines. Every step returns `None` when the diagram
//! cannot be shown faithfully, and the caller then shows the raw code block.

mod classify;

pub use classify::{Kind, Role};

use crate::parser::sanitize_control_chars;
use crate::style::{StyledLine, StyledSpan};
use crate::theme::DiagramStyles;
use crate::width;
use crate::wrap::word_wrap;
use regex::Regex;
use std::sync::LazyLock;

/// Diagram styles for tests (the `dark` theme's).
#[cfg(test)]
pub fn test_styles() -> DiagramStyles {
    crate::theme::Theme::dark().diagram
}

/// Largest mermaid source handed to figurehead (bytes); bigger blocks are
/// shown as raw code. Bounds figurehead's time and memory (review S7).
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// Largest mermaid / arrow-flow source (lines) that is rendered as a diagram.
pub const MAX_SOURCE_LINES: usize = 2000;

/// Largest figurehead output (rows × widest row) that is classified cell
/// by cell; bigger output is shown as raw code.
const MAX_GRID_CELLS: usize = 4_000_000;

/// Is `source` small enough to render as a diagram?
fn within_budget(source: &str) -> bool {
    source.len() <= MAX_SOURCE_BYTES && source.lines().nth(MAX_SOURCE_LINES).is_none()
}

/// Attempt to render mermaid `source` as Unicode art constrained to `width` columns.
///
/// Returns `Some(lines)` on success (including a "mermaid" label as the first line),
/// or `None` if figurehead cannot parse/render the input (or panics, or the
/// output is missing content), so the caller can show the raw source.
pub fn render_mermaid(
    source: &str,
    width: usize,
    styles: &DiagramStyles,
) -> Option<Vec<StyledLine>> {
    if !within_budget(source) {
        return None;
    }
    let prepared = preprocess_mermaid(source);
    // `&` groups and `;` lists can multiply the line count (review mermaid-1).
    if prepared.over_budget || !within_budget(&prepared.source) {
        return None;
    }

    // figurehead can panic on certain inputs: contain it without running
    // the (terminal-restoring) panic hook, then fall back to raw code.
    let rendered = catch_silently(|| figurehead::render(&prepared.source))?.ok()?;

    if !flowchart_complete(&prepared, &rendered) {
        return None;
    }

    // Reject a too-wide or huge output before the per-cell grid is built
    // (review mermaid-2 / security-3). Overlays only ever add columns (a
    // note right of the last lifeline can widen a row), so this never
    // rejects a diagram that would fit; the check below stays for them.
    if rendered
        .lines()
        .any(|l| width::exceeds(l.trim_end(), width))
    {
        return None;
    }
    let raw_widest = rendered
        .lines()
        .map(|l| width::width(l.trim_end()))
        .max()
        .unwrap_or(0);
    if rendered.lines().count().saturating_mul(raw_widest) > MAX_GRID_CELLS {
        return None;
    }

    let rows: Vec<Row> = match &prepared.sequence {
        Some(info) => overlay_sequence(&rendered, info)?,
        None => classified_cells(&rendered, prepared.kind)
            .into_iter()
            .map(cells_to_row)
            .collect(),
    };

    // Too wide for the space after the quote/list prefix: show the source
    // (which wraps) instead of clipping the diagram silently.
    let widest = rows
        .iter()
        .map(|row| {
            let text: String = row.iter().map(|(t, _)| t.as_str()).collect();
            width::width(text.trim_end())
        })
        .max()
        .unwrap_or(0);
    if widest > width {
        return None;
    }

    let mut lines = vec![StyledLine::new(vec![StyledSpan::new(
        "mermaid",
        Role::Caption.style(styles),
    )])];
    for row in rows {
        let mut remaining = width;
        let mut spans = Vec::new();
        let last = row.len().saturating_sub(1);
        for (i, (text, role)) in row.into_iter().enumerate() {
            let text = if i == last { text.trim_end() } else { &text };
            let clean = sanitize_control_chars(text);
            let (clean, w) = width::fit_prefix(&clean, remaining);
            remaining = remaining.saturating_sub(w);
            if !clean.is_empty() {
                spans.push(StyledSpan::new(clean, role.style(styles)));
            }
        }
        lines.push(StyledLine::new(spans));
    }
    Some(lines)
}

/// Did figurehead keep every flowchart node? figurehead skips statements it
/// cannot parse and still returns `Ok`, so a diagram could silently lose
/// nodes and edges (review F5). Checks that every statement was readable
/// and that the first word of each node's text (first 10 characters, since
/// long labels are wrapped) appears in the output.
fn flowchart_complete(prepared: &Prepared, rendered: &str) -> bool {
    !prepared.unreadable
        && prepared.expected.iter().all(|text| {
            text.split_whitespace().next().is_none_or(|word| {
                let end = word.char_indices().nth(10).map_or(word.len(), |(i, _)| i);
                rendered.contains(&word[..end])
            })
        })
}

/// Serializes panic-hook swaps so concurrent callers (tests run in
/// parallel) always restore the real hook rather than another caller's
/// silent one.
static HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f`, catching any panic **silently**: the global panic hook is
/// replaced by a no-op for the duration of the call and restored afterwards
/// (on the success and the panic path alike).
///
/// Panic hooks run *before* unwinding, so a plain `catch_unwind` would still
/// fire the pager's hook (which leaves the alternate screen and raw mode)
/// and print the message to stderr (review F1/S5). Returns `None` if `f`
/// panicked.
///
/// This relies on `panic = "unwind"`; never set `panic = "abort"` in a
/// Cargo profile, or every figurehead panic becomes a crash.
fn catch_silently<R>(f: impl FnOnce() -> R + std::panic::UnwindSafe) -> Option<R> {
    let _guard = HOOK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    catch_silently_unlocked(f)
}

/// [`catch_silently`] without taking [`HOOK_LOCK`] (caller must hold it).
fn catch_silently_unlocked<R>(f: impl FnOnce() -> R + std::panic::UnwindSafe) -> Option<R> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result = std::panic::catch_unwind(f);
    std::panic::set_hook(previous);
    result.ok()
}

/// Strip a leading arrow pattern from `trimmed` text, returning the remainder.
/// Checks longer patterns first to avoid prefix conflicts.
fn strip_arrow_prefix(trimmed: &str) -> Option<&str> {
    for prefix in &["==>", "-->", "\u{2192}", "->", "=>"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(rest.trim_start());
        }
    }
    None
}

/// Check if a trimmed line starts with a recognized arrow pattern.
fn starts_with_arrow(trimmed: &str) -> bool {
    strip_arrow_prefix(trimmed).is_some()
}

/// Parse arrow-flow source into a list of steps.
///
/// Returns `Some(steps)` where the first element is the title and the rest
/// are step labels. Returns `None` if there are fewer than 2 arrow steps.
pub fn parse_arrow_flow(source: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = source.lines().collect();

    // Find title (first non-empty line)
    let title_idx = lines.iter().position(|l| !l.trim().is_empty())?;
    let title = lines[title_idx].trim().to_owned();

    let mut steps = vec![title];

    for line in &lines[title_idx + 1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(text) = strip_arrow_prefix(trimmed) {
            steps.push(text.to_owned());
        } else {
            // Merge into previous step
            if let Some(last) = steps.last_mut() {
                last.push(' ');
                last.push_str(trimmed);
            }
        }
    }

    // Need title + at least 2 steps
    if steps.len() < 3 {
        return None;
    }

    Some(steps)
}

/// Check whether `source` looks like an arrow-style flow diagram.
///
/// Returns `true` if the text has a title line followed by at least 3 lines
/// whose first non-whitespace token is an arrow pattern (`→`, `->`, `=>`,
/// `==>`, `-->`), where
/// - the non-arrow lines before the first arrow continue the title (they
///   are merged into it);
/// - every non-arrow line after the first arrow is a continuation of the
///   step above it, i.e. indented deeper than that step's arrow line;
/// - no step line (arrow line or its continuation) contains code-like
///   characters (`{`, `}`, `;`); the title may;
/// - the title does not look like code or a prompt
///   ([`title_looks_like_code`]).
///
/// irb transcripts (`=> value` lines) and Haskell signatures (`::` as a
/// word, leading `=>`/`->`) are therefore left as code (review mermaid-3).
pub fn is_arrow_flow(source: &str) -> bool {
    let mut lines = source.lines().filter(|l| !l.trim().is_empty()).peekable();
    let Some(first) = lines.next() else {
        return false;
    };
    let mut title = first.trim().to_owned();
    while let Some(line) = lines.next_if(|l| !starts_with_arrow(l.trim_start())) {
        title.push(' ');
        title.push_str(line.trim());
    }
    if title_looks_like_code(&title) {
        return false;
    }
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut arrow_count: usize = 0;
    // indentation of the most recent arrow line
    let mut step_indent: Option<usize> = None;
    for line in lines {
        if has_code_chars(line) {
            return false;
        }
        if starts_with_arrow(line.trim_start()) {
            arrow_count += 1;
            step_indent = Some(indent(line));
        } else if step_indent.is_none_or(|i| indent(line) <= i) {
            // not a continuation of the step above
            return false;
        }
    }
    arrow_count >= 3
}

/// `{`, `}` or `;`: the line is code, not a step.
fn has_code_chars(line: &str) -> bool {
    line.contains(['{', '}', ';'])
}

/// Does an arrow-flow title (continuation lines merged in) look like code
/// or a REPL/shell prompt? A type annotation (`::` as a separate word, as
/// in `name :: Type`; `Auth::login` is fine), a title starting with an
/// arrow, a first word that is a prompt (`$`, `#`, `%`, `...`, `λ`) or ends
/// in `>` (`>`, `>>`, `>>>`, `irb>`, `pry(main)>`, `irb(main):001:0>`,
/// `ghci>`).
fn title_looks_like_code(title: &str) -> bool {
    let first = title.split_whitespace().next().unwrap_or("");
    title.split_whitespace().any(|w| w == "::")
        || starts_with_arrow(title)
        || matches!(first, "$" | "#" | "%" | "..." | "λ")
        || first.ends_with('>')
}

/// Attempt to render `source` as an arrow-flow box diagram.
///
/// Returns `Some(lines)` if the source is detected as an arrow-flow,
/// or `None` if it doesn't match the heuristic or `width` is too narrow
/// for even a one-character box.
pub fn render_arrow_flow(
    source: &str,
    width: usize,
    styles: &DiagramStyles,
) -> Option<Vec<StyledLine>> {
    if !within_budget(source) || !is_arrow_flow(source) {
        return None;
    }
    let steps = parse_arrow_flow(source)?;
    render_boxes(&steps, width, styles)
}

/// Narrowest box worth drawing: borders, padding and a few text columns.
const MIN_FLOW_WIDTH: usize = 8;

/// Render a list of steps as box-and-arrow art, every box the same width.
///
/// The first step is the title, the rest are flow steps. Labels wider than
/// the available width are word-wrapped inside their box (never clipped).
fn render_boxes(steps: &[String], width: usize, styles: &DiagramStyles) -> Option<Vec<StyledLine>> {
    if width < MIN_FLOW_WIDTH || steps.is_empty() {
        return None;
    }
    let line = |segments: &[(&str, Role)]| {
        StyledLine::new(
            segments
                .iter()
                .map(|(text, role)| StyledSpan::new(*text, role.style(styles)))
                .collect(),
        )
    };

    // `│ text │`: 4 columns of borders and padding
    let max_text = width - 4;
    let wrapped: Vec<Vec<String>> = steps
        .iter()
        .map(|step| {
            word_wrap(&[StyledSpan::plain(step.as_str())], max_text, 0, 0)
                .iter()
                .map(StyledLine::plain_text)
                .collect()
        })
        .collect();
    let text_width = wrapped
        .iter()
        .flatten()
        .map(|l| width::width(l))
        .max()
        .unwrap_or(0)
        .clamp(1, max_text);
    let inner_width = text_width + 2;
    #[allow(clippy::integer_division)]
    let center = inner_width / 2;

    // Roles: outlines border, the first step (the title) title, the other
    // steps node, connectors line, arrowheads arrow.
    let mut lines = vec![line(&[("flow", Role::Caption)])];
    let last_idx = wrapped.len() - 1;
    for (i, step_lines) in wrapped.iter().enumerate() {
        let text_role = if i == 0 { Role::Title } else { Role::Node };
        let top = format!("┌{}┐", "─".repeat(inner_width));
        lines.push(line(&[(&top, Role::Border)]));
        for text in step_lines {
            let pad = text_width.saturating_sub(width::width(text));
            let padded = format!("{text}{}", " ".repeat(pad));
            lines.push(line(&[
                ("│ ", Role::Border),
                (&padded, text_role),
                (" │", Role::Border),
            ]));
        }
        if i < last_idx {
            let bottom = format!(
                "└{}┬{}┘",
                "─".repeat(center),
                "─".repeat(inner_width - center - 1)
            );
            lines.push(line(&[(&bottom, Role::Border)]));
            let pipe_pad = " ".repeat(center + 1); // +1 for the └ column
            lines.push(line(&[(&format!("{pipe_pad}│"), Role::Line)]));
            lines.push(line(&[(&pipe_pad, Role::Line), ("▼", Role::Arrow)]));
        } else {
            let bottom = format!("└{}┘", "─".repeat(inner_width));
            lines.push(line(&[(&bottom, Role::Border)]));
        }
    }
    Some(lines)
}

/// One output row as `(text, role)` segments.
pub type Row = Vec<(String, Role)>;

/// Mermaid source rewritten for figurehead, plus what the post-render
/// steps need.
#[derive(Debug, Default)]
pub struct Prepared {
    /// Source handed to figurehead.
    pub source: String,
    /// Diagram type (for the colour roles of the output).
    pub kind: Kind,
    /// Sequence diagrams only: data for validation and note/self-message
    /// overlays.
    pub sequence: Option<SequenceInfo>,
    /// Flowcharts: node texts (label, or id) that must show up in
    /// figurehead's output; a missing one means figurehead dropped it.
    pub expected: Vec<String>,
    /// A statement could not be read (flowcharts) or holds content
    /// figurehead draws nothing for (sequence control blocks), so the
    /// diagram would silently lose it.
    pub unreadable: bool,
    /// The rewritten source would exceed [`MAX_SOURCE_LINES`] or
    /// [`MAX_SOURCE_BYTES`] (`&` groups expand to one line per edge, each
    /// repeating the node texts and the label); preprocessing stopped early.
    pub over_budget: bool,
}

/// What preprocessing learned about a sequence diagram.
#[derive(Debug, Default)]
pub struct SequenceInfo {
    /// Participant ids in figurehead's order (first appearance).
    pub participants: Vec<String>,
    /// Number of messages handed to figurehead.
    pub messages: usize,
    /// Notes and self-messages to draw after rendering.
    pub overlays: Vec<Overlay>,
}

/// A note or self-message drawn into figurehead's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    /// Number of messages that precede it.
    pub after_messages: usize,
    pub kind: OverlayKind,
    /// Text lines (`<br>` splits).
    pub lines: Vec<String>,
}

/// Where an [`Overlay`] goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayKind {
    /// `Note over A`
    Over(String),
    /// `Note over A,B`
    Span(String, String),
    /// `Note left of A`
    LeftOf(String),
    /// `Note right of A`
    RightOf(String),
    /// `A->>A: text` (figurehead panics on these); `dotted` for `-->>` etc.
    SelfMessage { participant: String, dotted: bool },
}

/// A parsed `From<arrow>To: text` sequence message.
#[derive(Debug, PartialEq, Eq)]
struct SeqMessage<'a> {
    from: &'a str,
    arrow: &'a str,
    to: &'a str,
    text: &'a str,
}

/// How many `-` positions [`parse_seq_message`] tries per line.
const MAX_ARROW_CANDIDATES: usize = 64;

/// Sequence arrows, longest first (mermaid syntax).
const SEQ_ARROWS: [&str; 8] = ["-->>", "--x", "--)", "-->", "->>", "-x", "-)", "->"];

/// Parse a sequence message line. The leftmost arrow whose target is a
/// plain participant token wins, so ids such as `API-GW` or `Max-xin` work.
/// Activation markers (`->>+B`, `-->>-A`) are dropped from the target.
fn parse_seq_message(line: &str) -> Option<SeqMessage<'_>> {
    let line = line.trim();
    // Only the first few `-` can start the arrow of a real message; the
    // bound keeps a line full of dashes linear (each candidate scans for `:`).
    for (pos, _) in line.match_indices('-').take(MAX_ARROW_CANDIDATES) {
        let Some(arrow) = SEQ_ARROWS.iter().find(|a| line[pos..].starts_with(*a)) else {
            continue;
        };
        let from = line[..pos].trim();
        let rest = &line[pos + arrow.len()..];
        let Some((to, text)) = rest.split_once(':') else {
            continue;
        };
        let to = to.trim().trim_start_matches(['+', '-']).trim();
        let plain = |s: &str| {
            !s.is_empty()
                && !s.contains(char::is_whitespace)
                // every arrow but `-x` contains `>` or `)`; ids may contain `-x`
                && !s.contains([':', '>', ')'])
        };
        if plain(from) && plain(to) {
            return Some(SeqMessage {
                from,
                arrow,
                to,
                text: text.trim(),
            });
        }
    }
    None
}

/// Parse `participant X [as Label]` / `actor X [as Label]`; returns the id.
fn parse_participant(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = line
        .strip_prefix("participant ")
        .or_else(|| line.strip_prefix("actor "))?
        .trim();
    let id = rest.find(" as ").map_or(rest, |i| rest[..i].trim());
    (!id.is_empty()).then_some(id)
}

/// Parse a `Note over|left of|right of …: text` line (keyword case-insensitive).
fn parse_note(line: &str, after_messages: usize) -> Option<Overlay> {
    let line = line.trim();
    let head = line.get(..5)?;
    if !head.eq_ignore_ascii_case("note ") {
        return None;
    }
    let (place, text) = line[5..].split_once(':')?;
    let place = place.trim();
    let lower = place.to_ascii_lowercase();
    let kind = if lower.starts_with("over ") {
        let who = place[5..].trim();
        match who.split_once(',') {
            Some((a, b)) if a.trim() == b.trim() => OverlayKind::Over(a.trim().to_owned()),
            Some((a, b)) => OverlayKind::Span(a.trim().to_owned(), b.trim().to_owned()),
            None => OverlayKind::Over(who.to_owned()),
        }
    } else if lower.starts_with("left of ") {
        OverlayKind::LeftOf(place[8..].trim().to_owned())
    } else if lower.starts_with("right of ") {
        OverlayKind::RightOf(place[9..].trim().to_owned())
    } else {
        return None;
    };
    Some(Overlay {
        after_messages,
        kind,
        lines: split_br(text),
    })
}

/// Split text at `<br>` variants into trimmed lines.
fn split_br(text: &str) -> Vec<String> {
    BR_RE.as_ref().map_or_else(
        || vec![text.trim().to_owned()],
        |re| re.split(text).map(|s| s.trim().to_owned()).collect(),
    )
}

/// Pre-process mermaid source for figurehead, dispatching on the diagram
/// type (front matter and `%%` lines are dropped first).
pub fn preprocess_mermaid(source: &str) -> Prepared {
    let body = strip_front_matter_and_comments(source);
    let source = body.as_str();
    match diagram_keyword(source) {
        "classDiagram" | "classDiagram-v2" => Prepared {
            source: preprocess_class_diagram(source),
            kind: Kind::Class,
            ..Prepared::default()
        },
        "flowchart" | "graph" => Prepared {
            kind: Kind::Flowchart,
            ..preprocess_flowchart(source)
        },
        "sequenceDiagram" => Prepared {
            kind: Kind::Sequence,
            ..preprocess_sequence(source)
        },
        _ => Prepared {
            source: source.to_owned(),
            ..Prepared::default()
        },
    }
}

/// Rewrite a sequence diagram for figurehead:
/// - messages are re-emitted in canonical `From->>To: text` form (`<br>`
///   → space, activation markers dropped, `-x`/`--x` mapped to
///   `->>`/`-->>` which figurehead understands);
/// - self-messages (any arrow form; figurehead panics on them) and
///   `Note …` lines are removed and recorded as overlays;
/// - participants only referenced by notes/self-messages are declared so
///   they still get a lifeline.
fn preprocess_sequence(source: &str) -> Prepared {
    let mut info = SequenceInfo::default();
    let mut out: Vec<String> = Vec::new();
    let mut unreadable = false;

    let ensure = |info: &mut SequenceInfo, out: &mut Vec<String>, id: &str, declare: bool| {
        if !info.participants.iter().any(|p| p == id) {
            info.participants.push(id.to_owned());
            if declare {
                out.push(format!("    participant {id}"));
            }
        }
    };

    for line in source.lines() {
        if let Some(id) = parse_participant(line) {
            ensure(&mut info, &mut out, id, false);
            out.push(line.to_owned());
            continue;
        }
        if let Some(note) = parse_note(line, info.messages) {
            match &note.kind {
                OverlayKind::Over(a) | OverlayKind::LeftOf(a) | OverlayKind::RightOf(a) => {
                    ensure(&mut info, &mut out, a, true);
                }
                OverlayKind::Span(a, b) => {
                    ensure(&mut info, &mut out, a, true);
                    ensure(&mut info, &mut out, b, true);
                }
                OverlayKind::SelfMessage { .. } => {}
            }
            info.overlays.push(note);
            continue;
        }
        if let Some(msg) = parse_seq_message(line) {
            if msg.from == msg.to {
                ensure(&mut info, &mut out, msg.from, true);
                info.overlays.push(Overlay {
                    after_messages: info.messages,
                    kind: OverlayKind::SelfMessage {
                        participant: msg.from.to_owned(),
                        dotted: msg.arrow.starts_with("--"),
                    },
                    lines: vec![split_br(msg.text).join(" ")],
                });
                continue;
            }
            ensure(&mut info, &mut out, msg.from, false);
            ensure(&mut info, &mut out, msg.to, false);
            let arrow = match msg.arrow {
                "-x" => "->>",
                "--x" => "-->>",
                a => a,
            };
            out.push(format!(
                "    {}{arrow}{}: {}",
                msg.from,
                msg.to,
                strip_br_tags(msg.text)
            ));
            info.messages += 1;
            continue;
        }
        if is_sequence_block_keyword(line) {
            // figurehead draws nothing for frames and numbering, so the
            // diagram would lose content and alternatives would look
            // sequential (review mermaid-4): show the raw code.
            unreadable = true;
        }
        out.push(line.to_owned());
    }

    Prepared {
        source: out.join("\n"),
        sequence: Some(info),
        unreadable,
        ..Prepared::default()
    }
}

/// Does `line` open, continue or close a sequence control block (`loop`,
/// `alt`/`else`, `opt`, `par`/`and`, `critical`/`option`, `break`, `rect`,
/// `box`, `end`) or turn on `autonumber`? Call only for lines that are not
/// messages, notes or participant declarations.
fn is_sequence_block_keyword(line: &str) -> bool {
    matches!(
        line.split_whitespace().next().unwrap_or(""),
        "loop"
            | "alt"
            | "else"
            | "opt"
            | "par"
            | "par_over"
            | "and"
            | "critical"
            | "option"
            | "break"
            | "rect"
            | "box"
            | "end"
            | "autonumber"
    )
}

/// One terminal cell of an overlay row. `text` is empty for the right
/// half of a wide character.
#[derive(Debug, Clone)]
struct Cell {
    text: String,
    role: Role,
}

impl Cell {
    fn blank() -> Self {
        Self {
            text: " ".to_owned(),
            role: Role::Line,
        }
    }
}

/// Write `s` into `row` starting at display column `col`: one grapheme
/// cluster per cell, followed by empty cells for the rest of a wide
/// cluster; zero-width clusters attach to the previous cell.
fn put(row: &mut Vec<Cell>, mut col: usize, s: &str, role: Role) {
    for (cluster, w) in width::clusters(s) {
        if w == 0 {
            if let Some(prev) = col.checked_sub(1).and_then(|c| row.get_mut(c)) {
                prev.text.push_str(cluster);
            }
            continue;
        }
        if row.len() < col + w {
            row.resize(col + w, Cell::blank());
        }
        // Don't leave part of a wide cluster behind: a cluster cut on its
        // left loses its start cell, one cut on its right its continuation.
        if row.get(col).is_some_and(|c| c.text.is_empty()) {
            let mut c = col;
            while let Some(prev) = c.checked_sub(1).and_then(|p| row.get_mut(p)) {
                let start = !prev.text.is_empty();
                *prev = Cell::blank();
                c -= 1;
                if start {
                    break;
                }
            }
        }
        let mut next = col + w;
        while let Some(cell) = row.get_mut(next)
            && cell.text.is_empty()
        {
            *cell = Cell::blank();
            next += 1;
        }
        if let Some(cells) = row.get_mut(col..col + w) {
            for (i, cell) in cells.iter_mut().enumerate() {
                *cell = Cell {
                    text: if i == 0 {
                        cluster.to_owned()
                    } else {
                        String::new()
                    },
                    role,
                };
            }
        }
        col += w;
    }
}

/// figurehead's output as rows of cells (display columns), each with the
/// role [`classify::classify`] gives it.
fn classified_cells(rendered: &str, kind: Kind) -> Vec<Vec<Cell>> {
    let mut rows: Vec<Vec<Cell>> = rendered
        .lines()
        .map(|line| {
            let mut cells = Vec::new();
            put(&mut cells, 0, line, Role::Label);
            cells
        })
        .collect();
    let grid: Vec<Vec<char>> = rows
        .iter()
        .map(|cells| {
            cells
                .iter()
                .map(|c| c.text.chars().next().unwrap_or(classify::WIDE))
                .collect()
        })
        .collect();
    for (cells, roles) in rows.iter_mut().zip(classify::classify(&grid, kind)) {
        for (cell, role) in cells.iter_mut().zip(roles) {
            cell.role = role;
        }
    }
    rows
}

/// Merge cells into `(text, role)` segments, dropping trailing blanks.
/// Blanks take the role of the cell before them (leading blanks: the
/// first non-blank), so a label or a box row stays one segment.
fn cells_to_row(mut cells: Vec<Cell>) -> Row {
    while cells.last().is_some_and(|c| c.text == " ") {
        cells.pop();
    }
    let mut prev = cells.iter().find(|c| c.text != " ").map(|c| c.role);
    for cell in &mut cells {
        if cell.text == " " {
            if let Some(role) = prev {
                cell.role = role;
            }
        } else {
            prev = Some(cell.role);
        }
    }
    let mut row: Row = Vec::new();
    for cell in cells {
        match row.last_mut() {
            Some((text, role)) if *role == cell.role => text.push_str(&cell.text),
            _ => row.push((cell.text, cell.role)),
        }
    }
    row
}

/// Display columns of the `┌`/`┐` pairs on figurehead's top row; the
/// lifeline of box `[l, r]` sits at `l + (r - l + 1) / 2`.
fn lifeline_columns(top_row: &str) -> Vec<usize> {
    let mut cols = Vec::new();
    let mut start = None;
    let mut col: usize = 0;
    for (cluster, w) in width::clusters(top_row) {
        match cluster {
            "┌" => start = Some(col),
            "┐" => {
                if let Some(l) = start.take() {
                    cols.push(l + (col - l).div_ceil(2));
                }
            }
            _ => {}
        }
        col += w;
    }
    cols
}

/// Validate figurehead's sequence output against what preprocessing
/// handed it and draw notes and self-messages into it.
///
/// figurehead's layout is fixed: 3 header rows, then message `i` on row
/// `3 + 2i` followed by a lifeline row. Overlays that follow `k` messages
/// are inserted after row `2 + 2k`, each followed by a spacer row.
///
/// Returns `None` when the output does not match (a participant box or a
/// message went missing), so the caller falls back to the raw source
/// rather than showing an incomplete diagram.
fn overlay_sequence(rendered: &str, info: &SequenceInfo) -> Option<Vec<Row>> {
    let rows: Vec<&str> = rendered.lines().collect();
    let lifelines = lifeline_columns(rows.first().copied().unwrap_or(""));
    if lifelines.len() != info.participants.len() {
        return None;
    }
    // Below the header, message rows contain more than lifelines (`│`);
    // there must be exactly one per message, at rows 3, 5, 7, …
    let is_lifeline_row = |r: &str| r.chars().all(|c| c == '│' || c == ' ');
    let message_rows: Vec<usize> = rows
        .iter()
        .enumerate()
        .skip(3)
        .filter(|(_, r)| !is_lifeline_row(r))
        .map(|(i, _)| i)
        .collect();
    if message_rows.len() != info.messages
        || message_rows
            .iter()
            .enumerate()
            .any(|(k, &row)| row != 3 + 2 * k)
    {
        return None;
    }

    let x_of = |id: &str| {
        info.participants
            .iter()
            .position(|p| p == id)
            .and_then(|i| lifelines.get(i).copied())
            .unwrap_or(0)
    };
    let template = || {
        let mut cells = Vec::new();
        for &x in &lifelines {
            put(&mut cells, x, "│", Role::Line);
        }
        cells
    };

    let mut out: Vec<Row> = Vec::new();
    let emit_overlays = |k: usize, out: &mut Vec<Row>| {
        for ov in info.overlays.iter().filter(|o| o.after_messages == k) {
            for cells in draw_overlay(ov, &x_of, &template) {
                out.push(cells_to_row(cells));
            }
            out.push(cells_to_row(template()));
        }
    };

    let mut next_k = 0;
    let grid = classified_cells(rendered, Kind::Sequence);
    for (i, cells) in grid.into_iter().enumerate() {
        out.push(cells_to_row(cells));
        // after row 2 + 2k (k = 0 is the header's bottom row)
        if i == 2 + 2 * next_k && next_k <= info.messages {
            emit_overlays(next_k, &mut out);
            next_k += 1;
        }
    }
    // Overlays past the last row (short output) still appear.
    for k in next_k..=info.messages {
        emit_overlays(k, &mut out);
    }
    Some(out)
}

/// Draw one overlay onto lifeline template rows.
fn draw_overlay(
    ov: &Overlay,
    x_of: &dyn Fn(&str) -> usize,
    template: &dyn Fn() -> Vec<Cell>,
) -> Vec<Vec<Cell>> {
    let text_w = ov.lines.iter().map(|l| width::width(l)).max().unwrap_or(0);

    if let OverlayKind::SelfMessage {
        participant,
        dotted,
    } = &ov.kind
    {
        // │──┐
        // │  │ text
        // │◀─┘
        let x = x_of(participant);
        let (h, top) = if *dotted {
            ("╌", "╌╌┐")
        } else {
            ("─", "──┐")
        };
        let mut rows = Vec::new();
        let mut r = template();
        put(&mut r, x + 1, top, Role::Line);
        rows.push(r);
        for line in &ov.lines {
            let mut r = template();
            put(&mut r, x + 3, "│", Role::Line);
            put(&mut r, x + 5, line, Role::Label);
            rows.push(r);
        }
        let mut r = template();
        put(&mut r, x + 1, "◀", Role::Arrow);
        put(&mut r, x + 2, &format!("{h}┘"), Role::Line);
        rows.push(r);
        return rows;
    }

    let box_w = text_w + 4;
    #[allow(clippy::integer_division)]
    let start = match &ov.kind {
        OverlayKind::Over(a) => x_of(a).saturating_sub(box_w / 2),
        OverlayKind::Span(a, b) => {
            let (lo, hi) = (x_of(a).min(x_of(b)), x_of(a).max(x_of(b)));
            let span_w = box_w.max(hi - lo + 3);
            return note_box(&ov.lines, lo.saturating_sub(1), span_w, template);
        }
        OverlayKind::LeftOf(a) => x_of(a).saturating_sub(box_w + 1),
        OverlayKind::RightOf(a) => x_of(a) + 2,
        OverlayKind::SelfMessage { .. } => 0,
    };
    note_box(&ov.lines, start, box_w, template)
}

/// A note box `box_w` columns wide at column `start` (`note_border` and
/// `note_text` roles).
fn note_box(
    lines: &[String],
    start: usize,
    box_w: usize,
    template: &dyn Fn() -> Vec<Cell>,
) -> Vec<Vec<Cell>> {
    let inner = box_w.saturating_sub(2);
    let mut rows = Vec::new();
    let mut top = template();
    put(
        &mut top,
        start,
        &format!("┌{}┐", "─".repeat(inner)),
        Role::NoteBorder,
    );
    rows.push(top);
    for line in lines {
        let pad = inner.saturating_sub(width::width(line) + 1);
        let mut r = template();
        put(&mut r, start, "│", Role::NoteBorder);
        put(
            &mut r,
            start + 1,
            &format!(" {line}{}", " ".repeat(pad)),
            Role::NoteText,
        );
        put(&mut r, start + 1 + inner, "│", Role::NoteBorder);
        rows.push(r);
    }
    let mut bottom = template();
    put(
        &mut bottom,
        start,
        &format!("└{}┘", "─".repeat(inner)),
        Role::NoteBorder,
    );
    rows.push(bottom);
    rows
}

/// Remove a leading YAML front-matter block (`---` … `---`) and `%%`
/// comment / directive lines; figurehead understands neither.
fn strip_front_matter_and_comments(source: &str) -> String {
    let mut lines = source.lines().peekable();
    while lines.peek().is_some_and(|l| l.trim().is_empty()) {
        lines.next();
    }
    let mut kept: Vec<&str> = Vec::new();
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        let rest: Vec<&str> = lines.collect();
        // Only treat it as front matter if it is closed.
        if let Some(close) = rest.iter().skip(1).position(|l| l.trim() == "---") {
            kept.extend(&rest[close + 2..]);
        } else {
            kept.extend(&rest);
        }
    } else {
        kept.extend(lines);
    }
    kept.retain(|l| !l.trim_start().starts_with("%%"));
    kept.join("\n")
}

/// The diagram type keyword: the first word of the first non-blank line
/// (call after [`strip_front_matter_and_comments`]).
fn diagram_keyword(source: &str) -> &str {
    source
        .lines()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| l.split_whitespace().next())
        .map_or("", |w| w.trim_end_matches(';'))
}

/// `ClassName : member` shorthand (relationship lines have no `: `).
static CLASS_SHORTHAND_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*(\w+)\s*:\s+(.+)$").ok());

/// `class Name {` (optionally with generics / annotations before the brace).
static CLASS_BODY_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*class\s+(\w+)[^{]*\{").ok());

/// Pre-process classDiagram source: convert `ClassName : member` shorthand
/// into `class ClassName { members }` body syntax that figurehead understands.
///
/// The generated blocks go directly after the `classDiagram` header, i.e.
/// before any relationship: figurehead creates a class from the first
/// mention, and a body that came after a relationship produced a second box
/// for the same class (review F14).
///
/// The shorthand is only recognised outside `class X { … }` bodies (a body
/// member such as `id : int` stays a member), and the members of a class
/// that already has a body are merged into that body instead of a second
/// block, which figurehead would draw as a second box (review mermaid-5).
///
/// Returns the source unchanged if it has no shorthand lines.
fn preprocess_class_diagram(source: &str) -> String {
    let (Some(shorthand_re), Some(body_re)) = (CLASS_SHORTHAND_RE.as_ref(), CLASS_BODY_RE.as_ref())
    else {
        return source.to_owned();
    };

    // (class_name, members) in first-mention order
    let mut class_members: Vec<(String, Vec<String>)> = Vec::new();
    let mut header: Vec<String> = Vec::new();
    // kept lines; `Some(name)` for a line that opens the body of class `name`
    let mut body: Vec<(&str, Option<&str>)> = Vec::new();
    let mut seen_header = false;
    let mut depth: usize = 0;

    for line in source.lines() {
        if !seen_header {
            header.push(line.to_owned());
            seen_header = line.trim_start().starts_with("classDiagram");
            continue;
        }
        let top_level = depth == 0;
        depth = (depth + line.matches('{').count()).saturating_sub(line.matches('}').count());
        if !top_level {
            body.push((line, None));
            continue;
        }
        if let Some(caps) = body_re.captures(line) {
            body.push((line, caps.get(1).map(|m| m.as_str())));
            continue;
        }
        let shorthand = shorthand_re
            .captures(line)
            .and_then(|caps| Some((caps.get(1)?.as_str(), caps.get(2)?.as_str().trim())));
        match shorthand {
            Some((name, member)) if !line.contains('{') => {
                if let Some(entry) = class_members.iter_mut().find(|(n, _)| n == name) {
                    entry.1.push(member.to_owned());
                } else {
                    class_members.push((name.to_owned(), vec![member.to_owned()]));
                }
            }
            _ => body.push((line, None)),
        }
    }

    if class_members.is_empty() {
        return source.to_owned();
    }

    let has_body = |name: &str| body.iter().any(|(_, n)| *n == Some(name));
    let mut out = header;
    for (name, members) in class_members.iter().filter(|(n, _)| !has_body(n)) {
        out.push(format!("    class {name} {{"));
        for member in members {
            out.push(format!("        {member}"));
        }
        out.push("    }".to_owned());
    }
    let mut merged: Vec<&str> = Vec::new();
    for (line, opens) in body {
        let members = opens
            .filter(|name| !merged.contains(name))
            .and_then(|name| class_members.iter().find(|(n, _)| n == name));
        let (Some((name, members)), Some(brace)) = (members, line.find('{')) else {
            out.push(line.to_owned());
            continue;
        };
        merged.push(name);
        // `class X {` [own members] [`}`]: shorthand members go after the
        // class's own members on a one-line body, else right after `{`.
        out.push(line[..=brace].to_owned());
        let rest = line[brace + 1..].trim();
        let (own, closed) = rest
            .strip_suffix('}')
            .map_or((rest, false), |inner| (inner.trim(), true));
        if !own.is_empty() {
            out.push(format!("        {own}"));
        }
        for member in members {
            out.push(format!("        {member}"));
        }
        if closed {
            out.push("    }".to_owned());
        }
    }
    out.join("\n")
}

/// Pre-process flowchart source into the subset figurehead parses reliably.
///
/// Per line, in order:
/// - drops `%%` comments, `style`/`classDef`/`linkStyle`/`class`/`click`
///   directives and `direction` lines (figurehead ignores or rejects them);
/// - drops `subgraph …`/`end` wrappers (the inner nodes and edges are kept,
///   the grouping is lost);
/// - replaces literal `\n` and `<br>` variants with a space and strips simple
///   inline HTML tags (`<b>`, `<i>`, …);
/// - splits `;`-separated statements and rewrites each statement with
///   [`convert_edge_labels`]: one edge per line, `&` groups expanded, and
///   `-- text -->`, `-. text .->`, `== text ==>` labels turned into
///   `-->|text|` form;
/// - strips double quotes (`A["label"]` → `A[label]`).
///
/// Statements that cannot be tokenized are passed through unchanged (minus
/// quotes) and flagged in [`Prepared::unreadable`]; the node texts of the
/// others are collected in [`Prepared::expected`] (review F5).
fn preprocess_flowchart(source: &str) -> Prepared {
    let mut prepared = Prepared::default();
    let mut out: Vec<String> = Vec::new();
    // bytes of `out` once joined (each line plus a newline)
    let mut out_bytes: usize = 0;
    // (id, displayed text) in first-mention order; a label wins over the id
    let mut nodes: Vec<(String, String)> = Vec::new();
    let mut subgraph_depth: usize = 0;

    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("%%") {
            continue;
        }

        // Strip subgraph wrappers (figurehead can't parse them, inner nodes are fine)
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if first_word == "subgraph" {
            subgraph_depth += 1;
            continue;
        }
        if trimmed == "end" && subgraph_depth > 0 {
            subgraph_depth -= 1;
            continue;
        }
        if is_flowchart_directive(first_word) {
            continue;
        }

        // `\n` literal, <br> and simple HTML tags inside labels
        let cleaned = strip_html_tags(&strip_br_tags(&line.replace("\\n", " ")));

        for statement in split_statements(&cleaned) {
            let statement = statement.trim();
            if statement.is_empty() {
                continue;
            }
            let word = statement.split_whitespace().next().unwrap_or("");
            if word == "graph" || word == "flowchart" {
                out.push(statement.to_owned());
                continue;
            }
            if is_flowchart_directive(word) {
                continue;
            }
            let parsed = parse_flow_statement(statement);
            let (count, bytes) = parsed.as_ref().map_or_else(
                || (1, statement.len().saturating_add(FLOW_LINE_OVERHEAD)),
                flow_statement_size,
            );
            if out.len().saturating_add(count) > MAX_SOURCE_LINES
                || out_bytes.saturating_add(bytes) > MAX_SOURCE_BYTES
            {
                prepared.over_budget = true;
                prepared.source = out.join("\n");
                return prepared;
            }
            let lines = if let Some(parsed) = parsed {
                for node in parsed.groups.iter().flatten() {
                    match nodes.iter_mut().find(|(id, _)| id == node.id) {
                        Some((_, shown)) => {
                            if let Some(label) = &node.label {
                                shown.clone_from(label);
                            }
                        }
                        None => nodes.push((
                            node.id.to_owned(),
                            node.label.clone().unwrap_or_else(|| node.id.to_owned()),
                        )),
                    }
                }
                flow_statement_lines(&parsed)
            } else {
                prepared.unreadable = true;
                vec![statement.to_owned()]
            };
            for line in lines {
                let line = format!("    {}", line.replace('"', ""));
                out_bytes = out_bytes.saturating_add(line.len() + 1);
                out.push(line);
            }
        }
    }

    prepared.source = out.join("\n");
    prepared.expected = nodes.into_iter().map(|(_, shown)| shown).collect();
    prepared
}

/// Statements figurehead cannot use (styling, interaction, sub-layout).
fn is_flowchart_directive(word: &str) -> bool {
    matches!(
        word,
        "style" | "classDef" | "linkStyle" | "class" | "click" | "direction"
    )
}

/// Split a line at `;` outside brackets and quotes.
fn split_statements(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut parts = Vec::new();
    let mut depth: usize = 0;
    let mut in_quote = false;
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b'[' | b'(' | b'{' if !in_quote => depth += 1,
            b']' | b')' | b'}' if !in_quote => depth = depth.saturating_sub(1),
            // ASCII byte, so `i` and `i + 1` are char boundaries
            b';' if !in_quote && depth == 0 => {
                parts.push(&line[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&line[start..]);
    parts
}

/// Matches `<br>`, `<br/>`, `<br />`, `<BR  />` … (compiled once).
static BR_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").ok());

/// Replace `<br>` variants (case-insensitive, any inner whitespace) with a space.
fn strip_br_tags(line: &str) -> String {
    BR_RE.as_ref().map_or_else(
        || line.to_owned(),
        |re| re.replace_all(line, " ").into_owned(),
    )
}

/// Strip simple HTML tags like `<i>`, `</i>`, `<b>`, `</b>`, `<em>`, `</em>`, etc.
/// Anything else that starts with `<` is kept verbatim.
fn strip_html_tags(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    let mut rest = line;

    while let Some(lt) = rest.find('<') {
        result.push_str(&rest[..lt]);
        let after = &rest[lt + 1..];
        // Only look a short way ahead: simple tags are at most `</strong>`.
        let close = after.as_bytes().iter().take(8).position(|&b| b == b'>');
        match close {
            Some(gt) if is_simple_html_tag(&after[..gt]) => rest = &after[gt + 1..],
            _ => {
                result.push('<');
                rest = after;
            }
        }
    }
    result.push_str(rest);
    result
}

/// Check if a tag body (without `<` `>`) is a simple formatting HTML tag.
fn is_simple_html_tag(tag: &str) -> bool {
    // no whitespace allowed after `<` (so `a < b > c` is kept)
    let tag = tag.trim_end();
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    ["i", "b", "em", "strong", "u", "s", "sub", "sup", "small"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

/// One node reference in a flowchart statement, e.g. `A[Label]:::cls`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FlowNode<'a> {
    /// Full source text of the reference (id, shape, class suffix).
    text: &'a str,
    /// Node id.
    id: &'a str,
    /// Shape label (quotes removed), if the reference has a shape.
    label: Option<String>,
}

/// One edge between two node groups.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FlowEdge {
    /// Connector in figurehead's vocabulary (`-->`, `-.->`, `==>`, …).
    connector: &'static str,
    label: Option<String>,
}

/// A tokenized flowchart statement: `groups[i] edges[i] groups[i+1] …`,
/// where each group is one or more `&`-joined nodes.
#[derive(Debug, Default, PartialEq, Eq)]
struct FlowStatement<'a> {
    groups: Vec<Vec<FlowNode<'a>>>,
    edges: Vec<FlowEdge>,
}

/// Rewrite one flowchart statement into figurehead-friendly lines:
/// one edge per line (chains and `&` groups expanded), labels in `|…|`
/// form. A statement that cannot be tokenized is returned unchanged.
///
/// `A -- yes --> B -- no --> C` becomes `A -->|yes| B` and `B -->|no| C`;
/// `A[foo -- bar] --> B` is left alone because `--` inside brackets or
/// quotes is label text, not an edge.
#[cfg(test)]
fn convert_edge_labels(statement: &str) -> Vec<String> {
    parse_flow_statement(statement)
        .map_or_else(|| vec![statement.to_owned()], |p| flow_statement_lines(&p))
}

/// Extra bytes per emitted line besides the node texts, connector and
/// label: the indent, two spaces, `|…|` and the newline.
const FLOW_LINE_OVERHEAD: usize = 4 + 2 + 2 + 1;

/// How many lines [`flow_statement_lines`] emits for `parsed`, and an upper
/// bound of their bytes once indented (computed without building them,
/// saturating).
fn flow_statement_size(parsed: &FlowStatement<'_>) -> (usize, usize) {
    let text_bytes = |g: &[FlowNode<'_>]| {
        g.iter()
            .map(|n| n.text.len())
            .fold(0, usize::saturating_add)
    };
    if parsed.edges.is_empty() {
        let lines = parsed.groups.iter().map(Vec::len).sum::<usize>();
        let bytes = parsed.groups.iter().map(|g| text_bytes(g)).fold(
            lines.saturating_mul(FLOW_LINE_OVERHEAD),
            usize::saturating_add,
        );
        return (lines, bytes);
    }
    let mut lines: usize = 0;
    let mut bytes: usize = 0;
    for (i, edge) in parsed.edges.iter().enumerate() {
        let (Some(from), Some(to)) = (parsed.groups.get(i), parsed.groups.get(i + 1)) else {
            continue;
        };
        let edges = from.len().saturating_mul(to.len());
        let per_edge = edge
            .label
            .as_ref()
            .map_or(0, String::len)
            .saturating_add(edge.connector.len() + FLOW_LINE_OVERHEAD);
        // every `from` text appears `to.len()` times and vice versa
        let edge_bytes = text_bytes(from)
            .saturating_mul(to.len())
            .saturating_add(text_bytes(to).saturating_mul(from.len()))
            .saturating_add(edges.saturating_mul(per_edge));
        lines = lines.saturating_add(edges);
        bytes = bytes.saturating_add(edge_bytes);
    }
    (lines, bytes)
}

/// Emit a parsed statement as one `from connector|label| to` line per edge
/// (or one line per node for a statement without edges).
fn flow_statement_lines(parsed: &FlowStatement<'_>) -> Vec<String> {
    if parsed.edges.is_empty() {
        return parsed
            .groups
            .iter()
            .flatten()
            .map(|n| n.text.to_owned())
            .collect();
    }
    let mut lines = Vec::new();
    for (i, edge) in parsed.edges.iter().enumerate() {
        let (Some(from), Some(to)) = (parsed.groups.get(i), parsed.groups.get(i + 1)) else {
            continue;
        };
        let label = edge
            .label
            .as_ref()
            .map_or_else(String::new, |l| format!("|{l}|"));
        for a in from {
            for b in to {
                lines.push(format!("{} {}{label} {}", a.text, edge.connector, b.text));
            }
        }
    }
    lines
}

/// Tokenize a flowchart statement. Returns `None` if it does not look like
/// `node (connector node)*` with optional `&` groups.
///
/// All delimiters are ASCII, so every index this function slices at is a
/// char boundary even when labels contain multi-byte characters.
fn parse_flow_statement(s: &str) -> Option<FlowStatement<'_>> {
    let mut stmt = FlowStatement::default();
    let mut pos = skip_ws(s, 0);
    loop {
        let mut group = Vec::new();
        loop {
            let (node, next) = parse_flow_node(s, pos)?;
            group.push(node);
            pos = skip_ws(s, next);
            if s.as_bytes().get(pos) == Some(&b'&') {
                pos = skip_ws(s, pos + 1);
                continue;
            }
            break;
        }
        stmt.groups.push(group);
        if pos >= s.len() {
            break;
        }
        let (edge, next) = find_edge_arrow(s, pos)?;
        stmt.edges.push(edge);
        pos = skip_ws(s, next);
        if pos >= s.len() {
            // dangling connector
            return None;
        }
    }
    Some(stmt)
}

fn skip_ws(s: &str, mut pos: usize) -> usize {
    let bytes = s.as_bytes();
    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    pos
}

/// Does a connector (or a label opener) start at `pos`?
fn connector_starts_at(s: &str, pos: usize) -> bool {
    let rest = &s.as_bytes()[pos.min(s.len())..];
    rest.starts_with(b"--")
        || rest.starts_with(b"-.")
        || rest.starts_with(b"==")
        || rest.starts_with(b"~~")
        || rest.starts_with(b"<-")
        || rest.starts_with(b"<=")
}

/// Parse `id`, an optional shape (`[…]`, `(…)`, `{…}`, `>…]`, nested forms)
/// and an optional `:::class` suffix starting at `pos`.
fn parse_flow_node(s: &str, pos: usize) -> Option<(FlowNode<'_>, usize)> {
    let bytes = s.as_bytes();
    let start = pos;
    let mut i = pos;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_whitespace()
            || matches!(b, b'[' | b'(' | b'{' | b'>' | b'&' | b'|' | b';' | b'"')
            || (b == b':' && bytes.get(i..i + 3) == Some(b":::"))
            || connector_starts_at(s, i)
        {
            break;
        }
        i += 1;
    }
    if i == start {
        return None;
    }
    let id = &s[start..i];
    let mut label = None;

    if let Some(&open) = bytes.get(i)
        && matches!(open, b'[' | b'(' | b'{' | b'>')
    {
        let end = shape_end(s, i)?;
        let inner = &s[i..end];
        label = Some(
            inner
                .trim_start_matches(['[', '(', '{', '>', '/', '\\'])
                .trim_end_matches([']', ')', '}', '/', '\\'])
                .replace('"', "")
                .trim()
                .to_owned(),
        );
        i = end;
    }
    if bytes.get(i..i + 3) == Some(b":::") {
        i += 3;
        while bytes
            .get(i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            i += 1;
        }
    }
    Some((
        FlowNode {
            text: &s[start..i],
            id,
            label,
        },
        i,
    ))
}

/// Index just past the shape that opens at `open` (bracket depth and
/// quotes respected). `>label]` (asymmetric) closes at the first `]`.
fn shape_end(s: &str, open: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth: usize = 0;
    let mut in_quote = false;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'"' => in_quote = !in_quote,
            b'>' if i == open => depth += 1,
            b'[' | b'(' | b'{' if !in_quote => depth += 1,
            b']' | b')' | b'}' if !in_quote => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parse the connector starting at `pos`: a complete connector with an
/// optional `|label|`, or a label opener (`--`, `-.`, `==`) followed by
/// label text and the matching closer (`-->`, `.->`, `==>`, …).
/// Returns the edge and the index just past it.
fn find_edge_arrow(s: &str, pos: usize) -> Option<(FlowEdge, usize)> {
    let bytes = s.as_bytes();
    let mut end = pos;
    while bytes
        .get(end)
        .is_some_and(|b| matches!(b, b'-' | b'=' | b'.' | b'~' | b'<' | b'>'))
    {
        end += 1;
    }
    let mut run = &s[pos..end];
    // `--o` / `--x`: circle / cross heads
    if run == "--"
        && bytes.get(end).is_some_and(|b| matches!(b, b'o' | b'x'))
        && bytes.get(end + 1).is_none_or(u8::is_ascii_whitespace)
    {
        end += 1;
        run = &s[pos..end];
    }

    if let Some(connector) = normalize_connector(run) {
        let after = skip_ws(s, end);
        if bytes.get(after) == Some(&b'|') {
            let close = s[after + 1..].find('|')? + after + 1;
            let label = clean_edge_label(&s[after + 1..close]);
            return Some((
                FlowEdge {
                    connector,
                    label: (!label.is_empty()).then_some(label),
                },
                close + 1,
            ));
        }
        return Some((
            FlowEdge {
                connector,
                label: None,
            },
            end,
        ));
    }

    // Label form: `-- text -->`, `-. text .->`, `== text ==>`
    let closer_char = match run {
        "--" => b'-',
        "-." => b'.',
        "==" => b'=',
        _ => return None,
    };
    let mut in_quote = false;
    let mut i = end;
    while let Some(&b) = bytes.get(i) {
        if b == b'"' {
            in_quote = !in_quote;
        } else if !in_quote && b == closer_char {
            // Each run of connector characters is handled in one pass: only
            // one position in it can start a valid closer, so `closer_at`
            // runs once per run instead of once per character (which was
            // quadratic on long mixed runs such as `-.-.-.`).
            let run_end = connector_run_end(bytes, i);
            let candidate = closer_candidate(bytes, i, run_end, closer_char);
            for j in i..run_end {
                if bytes.get(j) != Some(&closer_char) {
                    continue;
                }
                if j == candidate
                    && let Some((connector, close_end)) = closer_at(s, j, run)
                {
                    let label = clean_edge_label(&s[end..j]);
                    if label.is_empty() {
                        return None;
                    }
                    return Some((
                        FlowEdge {
                            connector,
                            label: Some(label),
                        },
                        close_end,
                    ));
                }
                if closer_char != b'.' && bytes.get(j + 1) == Some(&closer_char) {
                    // a second `--`/`==` that is not a valid closer: ambiguous, give up
                    return None;
                }
            }
            i = run_end;
            continue;
        }
        i += 1;
    }
    None
}

/// End of the run of closer characters (`-`, `=`, `.`, `>`) starting at `i`.
fn connector_run_end(bytes: &[u8], mut i: usize) -> usize {
    while bytes
        .get(i)
        .is_some_and(|b| matches!(b, b'-' | b'=' | b'.' | b'>'))
    {
        i += 1;
    }
    i
}

/// The only position in the run `start..end` where a closer for
/// `closer_char` can begin. A `.->`/`.-` closer holds exactly one `.`, so it
/// starts at the run's last `.`. A `-->`/`---`/`==>`/`===` closer is all
/// `-`/`=` up to an optional `>`, so the first valid start is the beginning
/// of the trailing block of that character (a longer block stays valid).
fn closer_candidate(bytes: &[u8], start: usize, end: usize, closer_char: u8) -> usize {
    if closer_char == b'.' {
        return (start..end)
            .rev()
            .find(|&k| bytes.get(k) == Some(&b'.'))
            .unwrap_or(end);
    }
    let body_end = if end > start && bytes.get(end - 1) == Some(&b'>') {
        end - 1
    } else {
        end
    };
    let mut k = body_end;
    while k > start && bytes.get(k - 1) == Some(&closer_char) {
        k -= 1;
    }
    k
}

/// If a closer matching `opener` starts at `i`, return its normalized
/// connector and end index.
fn closer_at(s: &str, i: usize, opener: &str) -> Option<(&'static str, usize)> {
    let bytes = s.as_bytes();
    let mut end = connector_run_end(bytes, i);
    let mut run = &s[i..end];
    if opener == "--"
        && run == "--"
        && bytes.get(end).is_some_and(|b| matches!(b, b'o' | b'x'))
        && bytes.get(end + 1).is_none_or(u8::is_ascii_whitespace)
    {
        end += 1;
        run = &s[i..end];
    }
    let connector = match opener {
        "--" => normalize_connector(run).filter(|c| matches!(*c, "-->" | "---" | "--o" | "--x")),
        "-." => {
            // `.->` / `.-` (with any number of dashes)
            let tail = run.strip_prefix('.')?;
            let dashes = tail.strip_suffix('>').unwrap_or(tail);
            if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
                return None;
            }
            Some(if tail.ends_with('>') { "-.->" } else { "-.-" })
        }
        "==" => normalize_connector(run).filter(|c| matches!(*c, "==>" | "===")),
        _ => None,
    }?;
    Some((connector, end))
}

/// Map a connector run (any length) onto figurehead's vocabulary.
fn normalize_connector(run: &str) -> Option<&'static str> {
    let all = |s: &str, c: u8| !s.is_empty() && s.bytes().all(|b| b == c);
    if let Some(body) = run.strip_suffix('>') {
        if body.len() >= 2 && all(body, b'-') {
            return Some("-->");
        }
        if body.len() >= 2 && all(body, b'=') {
            return Some("==>");
        }
        if let Some(dots) = body.strip_prefix('-').and_then(|b| b.strip_suffix('-'))
            && all(dots, b'.')
        {
            return Some("-.->");
        }
        return None;
    }
    match run {
        "--o" => return Some("--o"),
        "--x" => return Some("--x"),
        _ => {}
    }
    if run.len() >= 3 && all(run, b'-') {
        return Some("---");
    }
    if run.len() >= 3 && all(run, b'=') {
        return Some("===");
    }
    if run.len() >= 3 && all(run, b'~') {
        return Some("~~~");
    }
    if let Some(dots) = run.strip_prefix('-').and_then(|b| b.strip_suffix('-'))
        && all(dots, b'.')
    {
        return Some("-.-");
    }
    None
}

/// Edge label text in a form figurehead accepts: trimmed, without quotes
/// and without the characters its label grammar rejects (`[](){}|`).
fn clean_edge_label(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .filter(|c| !matches!(c, '"' | '[' | ']' | '(' | ')' | '{' | '}' | '|'))
        .collect();
    filtered.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_simple_flowchart() {
        let source = "graph TD;\n    A-->B;";
        let result = render_mermaid(source, 80, &test_styles());
        assert!(
            result.is_some(),
            "simple flowchart should render successfully"
        );
        let lines = result.unwrap();
        // First line should be the "mermaid" label
        assert!(lines[0].plain_text().contains("mermaid"));
        // Should have more than just the label
        assert!(lines.len() > 1);
    }

    #[test]
    fn test_render_invalid_mermaid_returns_none() {
        let source = "this is not valid mermaid syntax at all !!!@@@";
        let result = render_mermaid(source, 80, &test_styles());
        assert!(result.is_none(), "invalid mermaid should return None");
    }

    #[test]
    fn test_width_truncation() {
        let source = "graph LR;\n    A-->B;\n    B-->C;\n    C-->D;\n    D-->E;";
        let width = 40;
        let result = render_mermaid(source, width, &test_styles());
        if let Some(lines) = result {
            for line in &lines {
                assert!(
                    line.width() <= width,
                    "line display_width {} exceeds max {}",
                    line.width(),
                    width
                );
            }
        }
    }

    #[test]
    fn test_sanitize_strips_control_chars() {
        assert_eq!(sanitize_control_chars("hello\x1bworld"), "helloworld");
    }

    #[test]
    fn test_sanitize_preserves_normal_text() {
        let clean = "normal box ┌─┐";
        assert_eq!(sanitize_control_chars(clean), clean);
    }

    #[test]
    fn test_is_arrow_flow_simple() {
        let source = "Firebase Auth\n    \u{2192} getIdToken()\n    \u{2192} Bearer token\n    \u{2192} API calls";
        assert!(is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_mixed_arrows() {
        let source = "Title\n-> step1\n=> step2\n--> step3";
        assert!(is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_not_enough_arrows() {
        let source = "Title\n-> step1\n-> step2";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_empty() {
        assert!(!is_arrow_flow(""));
    }

    #[test]
    fn test_is_arrow_flow_single_line() {
        assert!(!is_arrow_flow("just a title"));
    }

    #[test]
    fn test_is_arrow_flow_rust_return_type() {
        let source = "fn example()\n-> Result<(), Error> {\n    do_something()?;\n    Ok(())\n}";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_js_arrow_functions() {
        let source = "const add = (a, b) => a + b;\nconst mul = (a, b) => a * b;\nconst div = (a, b) => a / b;";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_rust_match_arms() {
        let source = "match x {\n    1 => \"one\",\n    2 => \"two\",\n    _ => \"other\",\n}";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_html_comments() {
        let source = "<!-- comment -->\n<!-- another -->\n<!-- third -->";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_code_with_braces() {
        let source = "Flow\n-> doThing() { return; }\n-> next() { ok; }\n-> done() { fin; }";
        assert!(!is_arrow_flow(source));
    }

    #[test]
    fn test_is_arrow_flow_shell_redirects() {
        let source = "echo hello >> file.txt\necho world >> file.txt\ncat file.txt >> output.txt";
        assert!(!is_arrow_flow(source));
    }

    /// Review mermaid-3: code that only looks like a step list.
    const IRB: &str = "irb> 1 + 1\n=> 2\nirb> [1, 2].sum\n=> 3\nirb> \"a\" * 2\n=> \"aa\"";
    const HASKELL: &str = "mapM_\n  :: (Foldable t, Monad m)\n  => (a -> m b)\n  -> t a\n  -> m ()";

    #[test]
    fn test_is_arrow_flow_rejects_code_lookalikes() {
        for src in [
            IRB,
            HASKELL,
            // signature on the title line
            "mapM_ :: (Foldable t, Monad m)\n  => (a -> m b)\n  -> t a\n  -> m ()",
            // prompts
            ">> x = 1\n=> 1\n=> 2\n=> 3",
            "$ ls\n-> a\n-> b\n-> c",
            "pry(main)> foo\n=> 1\n=> 2\n=> 3",
            // a non-arrow line at the arrows' indentation is not a continuation
            "Flow\n-> a\nb\n-> c\n-> d",
        ] {
            assert!(!is_arrow_flow(src), "{src}");
            assert!(
                render_arrow_flow(src, 80, &test_styles()).is_none(),
                "{src}"
            );
        }
    }

    #[test]
    fn test_is_arrow_flow_keeps_indented_continuations() {
        assert!(is_arrow_flow(
            "Flow\n-> step1\n   continued\n-> step2\n-> step3"
        ));
        assert!(is_arrow_flow(
            "Login flow\n    → getIdToken()\n        (cached)\n    → Bearer token\n    → API call"
        ));
    }

    /// Review 2.1.1 mermaid-2: step lists that rendered in 2.1.0.
    #[test]
    fn test_is_arrow_flow_accepts_2_1_0_titles() {
        for (src, title) in [
            (
                "Auth::login flow\n\u{2192} check password\n\u{2192} issue token\n\u{2192} redirect",
                "Auth::login flow",
            ),
            (
                "UserService::create\n-> validate\n-> insert\n-> notify",
                "UserService::create",
            ),
            ("Steps (fast; safe)\n-> a\n-> b\n-> c", "Steps (fast; safe)"),
            (
                "Request lifecycle\n(simplified)\n\u{2192} parse\n\u{2192} route\n\u{2192} respond",
                "Request lifecycle (simplified)",
            ),
        ] {
            assert!(is_arrow_flow(src), "{src}");
            let steps = parse_arrow_flow(src).unwrap();
            assert_eq!(steps[0], title);
            assert_eq!(steps.len(), 4, "{src}");
            assert!(
                render_arrow_flow(src, 80, &test_styles()).is_some(),
                "{src}"
            );
        }
    }

    #[test]
    fn test_is_arrow_flow_step_lines_still_reject_code_chars() {
        assert!(!is_arrow_flow("Steps\n-> a;\n-> b\n-> c"));
        assert!(!is_arrow_flow("Steps\n-> a\n   b }\n-> c\n-> d"));
    }

    #[test]
    fn test_parse_arrow_flow_simple() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(steps, vec!["Title", "step1", "step2", "step3"]);
    }

    #[test]
    fn test_parse_arrow_flow_unicode_arrows() {
        let source = "Auth Flow\n    \u{2192} getIdToken()\n    \u{2192} Bearer token\n    \u{2192} API calls";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(
            steps,
            vec!["Auth Flow", "getIdToken()", "Bearer token", "API calls"]
        );
    }

    #[test]
    fn test_parse_arrow_flow_mixed_arrows() {
        let source = "Flow\n-> step1\n=> step2\n==> step3\n--> step4";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(steps, vec!["Flow", "step1", "step2", "step3", "step4"]);
    }

    #[test]
    fn test_parse_arrow_flow_multiline_merge() {
        let source = "Flow\n-> step1\n   continued\n-> step2\n-> step3";
        let flow = parse_arrow_flow(source);
        assert!(flow.is_some());
        let steps = flow.unwrap();
        assert_eq!(steps, vec!["Flow", "step1 continued", "step2", "step3"]);
    }

    #[test]
    fn test_parse_arrow_flow_too_few_steps() {
        let source = "Title\n-> only_one";
        assert!(parse_arrow_flow(source).is_none());
    }

    #[test]
    fn test_parse_arrow_flow_empty() {
        assert!(parse_arrow_flow("").is_none());
    }

    #[test]
    fn test_render_arrow_flow_basic() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let result = render_arrow_flow(source, 80, &test_styles());
        assert!(result.is_some());
        let lines = result.unwrap();
        assert!(lines[0].plain_text().contains("flow"));
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains('\u{250c}'));
        assert!(all_text.contains('\u{2518}'));
        assert!(all_text.contains('\u{25bc}'));
        assert!(all_text.contains("Title"));
        assert!(all_text.contains("step1"));
        assert!(all_text.contains("step3"));
    }

    #[test]
    fn test_render_arrow_flow_not_detected() {
        let source = "just some\nplain text\nno arrows here";
        assert!(render_arrow_flow(source, 80, &test_styles()).is_none());
    }

    #[test]
    fn test_render_arrow_flow_width_respected() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let width = 40;
        let lines = render_arrow_flow(source, width, &test_styles()).expect("fits in 40 columns");
        {
            for line in &lines {
                assert!(
                    line.width() <= width,
                    "line '{}' display_width {} exceeds {}",
                    line.plain_text(),
                    line.width(),
                    width
                );
            }
        }
    }

    #[test]
    fn test_render_arrow_flow_emoji_boxes_aligned() {
        let source = "Pipeline\n-> I ❤️ Rust ❤️❤️\n-> family 👨‍👩‍👧👨‍👩‍👧 step\n-> plain step";
        let lines = render_arrow_flow(source, 60, &test_styles()).expect("arrow flow");
        let border = width::width(&lines[1].plain_text());
        for line in &lines[1..] {
            let text = line.plain_text();
            if text.starts_with(['┌', '│', '└']) {
                assert_eq!(width::width(&text), border, "{text:?}");
            }
        }
        let all: String = lines.iter().map(StyledLine::plain_text).collect();
        assert!(all.contains("I ❤️ Rust ❤️❤️") && all.contains("👨‍👩‍👧👨‍👩‍👧"));
    }

    #[test]
    fn test_render_arrow_flow_last_box_no_connector() {
        let source = "Title\n-> step1\n-> step2\n-> last";
        let result = render_arrow_flow(source, 80, &test_styles());
        assert!(result.is_some());
        let lines = result.unwrap();
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        let connector_count = all_text.chars().filter(|&c| c == '\u{252c}').count();
        assert_eq!(
            connector_count, 3,
            "expected 3 \u{252c} connectors (all boxes except last)"
        );
    }

    #[test]
    fn test_render_arrow_flow_firebase_example() {
        let source = "Firebase Auth (signIn/signUp)\n    \u{2192} getIdToken()\n    \u{2192} Bearer token in prepareHeaders\n    \u{2192} API calls to app-api.example.com\n    \u{2192} baseQueryWithReauth handles token refresh";
        let result = render_arrow_flow(source, 80, &test_styles());
        assert!(result.is_some());
        let lines = result.unwrap();
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("Firebase Auth"));
        assert!(all_text.contains("getIdToken()"));
        assert!(all_text.contains("baseQueryWithReauth"));
    }

    #[test]
    fn test_preprocess_non_sequence_passthrough() {
        let source = "stateDiagram-v2\n    A --> B";
        let prepared = preprocess_mermaid(source);
        assert_eq!(prepared.source, source);
        assert!(prepared.sequence.is_none());
    }

    #[test]
    fn test_render_mermaid_with_notes_and_br() {
        let source = "sequenceDiagram\n    participant A\n    participant B\n    A->>B: hello<br/>world\n    Note over A: thinking<br/>hard\n    B-->>A: reply";
        let result = render_mermaid(source, 120, &test_styles());
        assert!(result.is_some(), "sequence with notes should render");
        let all_text: String = result
            .unwrap()
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains('A'));
        assert!(all_text.contains('B'));
    }

    #[test]
    fn test_render_mermaid_br_stripped_from_messages() {
        let source = "sequenceDiagram\n    A->>B: first<br/>second\n    B-->>A: third<br/>fourth\n    A->>B: fifth";
        let result = render_mermaid(source, 120, &test_styles());
        assert!(result.is_some());
        let all_text: String = result
            .unwrap()
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!all_text.contains("<br/>"));
        assert!(!all_text.contains("<br>"));
    }

    #[test]
    fn test_sepa_sequence_diagram() {
        let source = r"sequenceDiagram
    participant User
    participant Webapp
    participant SDK
    participant API
    User->>Webapp: confirmPayment(clientSecret)
    Note over Webapp: buildPaymentData()<br/>Extract IBAN<br/>Build billing details
    Webapp->>SDK: ConfirmPaymentIntentParams
    SDK->>API: POST /v1/payment_methods
    API-->>SDK: status processing
    SDK-->>Webapp: PaymentIntent result
    Webapp-->>User: Handle result";
        let result = render_mermaid(source, 120, &test_styles());
        assert!(result.is_some(), "SEPA sequence should render");
        let lines = result.unwrap();
        assert!(lines.len() > 5, "should produce multiple lines");
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("mermaid"));
        assert!(all_text.contains("User"));
        assert!(all_text.contains("Webapp"));
    }

    #[test]
    fn test_firebase_arrow_flow() {
        let source = "Firebase Auth (signIn/signUp)\n    → getIdToken()\n    → Bearer token in prepareHeaders\n    → API calls to app-api.example.com\n    → baseQueryWithReauth handles token refresh";
        let result = render_arrow_flow(source, 80, &test_styles());
        assert!(result.is_some(), "Firebase flow should render");
        let lines = result.unwrap();
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("flow"));
        assert!(all_text.contains("Firebase Auth"));
        assert!(all_text.contains("getIdToken()"));
        assert!(all_text.contains("baseQueryWithReauth"));
        assert!(all_text.contains('┌'));
        assert!(all_text.contains('▼'));
    }

    #[test]
    fn test_render_class_diagram() {
        let source = "classDiagram\n    Animal <|-- Duck\n    Animal <|-- Fish\n    Animal : +int age\n    Animal : +String gender\n    Duck : +String beakColor\n    Duck : +swim()";
        let result = render_mermaid(source, 80, &test_styles());
        assert!(
            result.is_some(),
            "classDiagram with shorthand should render successfully"
        );
        let lines = result.unwrap();
        assert!(lines[0].plain_text().contains("mermaid"));
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        // Should contain class names rendered by figurehead
        assert!(all_text.contains("Animal"), "should contain Animal class");
        assert!(all_text.contains("Duck"), "should contain Duck class");
    }

    #[test]
    fn test_preprocess_class_diagram_shorthand() {
        let source = "classDiagram\n    Animal <|-- Duck\n    Animal <|-- Fish\n    Animal : +int age\n    Animal : +String gender\n    Duck : +String beakColor\n    Duck : +swim()";
        let result = preprocess_class_diagram(source);
        // Relationships should be preserved
        assert!(result.contains("Animal <|-- Duck"));
        assert!(result.contains("Animal <|-- Fish"));
        // Shorthand lines should be removed
        assert!(!result.contains("Animal : +int age"));
        // Class blocks should be appended
        assert!(result.contains("class Animal {"));
        assert!(result.contains("+int age"));
        assert!(result.contains("+String gender"));
        assert!(result.contains("class Duck {"));
        assert!(result.contains("+String beakColor"));
        assert!(result.contains("+swim()"));
    }

    #[test]
    fn test_preprocess_class_diagram_ignores_non_class() {
        let source = "sequenceDiagram\n    A->>B: hello";
        assert_eq!(preprocess_class_diagram(source), source);
    }

    #[test]
    fn test_preprocess_class_diagram_no_shorthand() {
        let source = "classDiagram\n    Animal <|-- Duck\n    Animal <|-- Fish";
        assert_eq!(preprocess_class_diagram(source), source);
    }

    #[test]
    fn test_preprocess_class_diagram_mixed_with_body() {
        let source =
            "classDiagram\n    class Animal {\n        +name: string\n    }\n    Duck : +swim()";
        let result = preprocess_class_diagram(source);
        // Existing class body should be preserved
        assert!(result.contains("class Animal {"));
        assert!(result.contains("+name: string"));
        // Shorthand should be converted
        assert!(result.contains("class Duck {"));
        assert!(result.contains("+swim()"));
        // Shorthand line should be removed
        assert!(!result.contains("Duck : +swim()"));
    }

    /// Review mermaid-5: shorthand members of a class with a body go into
    /// that body; `name : Type` inside a body stays a member.
    #[test]
    fn test_preprocess_class_diagram_merges_into_existing_body() {
        let source = "classDiagram\n    class Animal {\n        +int age\n    }\n    Animal : +String name\n    Animal <|-- Duck";
        let result = preprocess_class_diagram(source);
        assert_eq!(result.matches("class Animal").count(), 1, "{result}");
        assert!(result.contains("+int age") && result.contains("+String name"));
        assert!(!result.contains("Animal : +String name"));

        let one_line = "classDiagram\n    class Animal { +int age }\n    Animal : +String name";
        let result = preprocess_class_diagram(one_line);
        assert_eq!(result.matches("class Animal").count(), 1, "{result}");
        assert!(result.contains("+int age") && result.contains("+String name"));
    }

    #[test]
    fn test_preprocess_class_diagram_body_member_with_colon() {
        let source = "classDiagram\n    class Animal {\n        id : int\n    }";
        assert_eq!(preprocess_class_diagram(source), source);
    }

    #[test]
    fn test_render_class_body_and_shorthand_once() {
        let render = |src: &str| {
            render_mermaid(src, 120, &test_styles())
                .unwrap()
                .iter()
                .map(StyledLine::plain_text)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = render(
            "classDiagram\n    class Animal {\n        +int age\n    }\n    Animal : +String name\n    Animal <|-- Duck",
        );
        assert_eq!(text.matches("Animal").count(), 1, "{text}");
        assert!(
            text.contains("+int age") && text.contains("+String name"),
            "{text}"
        );
        let text = render("classDiagram\n    class Animal {\n        id : int\n    }");
        assert!(
            text.contains("Animal") && text.contains("id: int"),
            "{text}"
        );
        assert_eq!(text.matches('┌').count(), 1, "one box: {text}");
    }

    #[test]
    fn test_preprocess_class_diagram_shorthand_only_class() {
        let source = "classDiagram\n    Foo : +bar()\n    Foo : +baz: string";
        let result = preprocess_class_diagram(source);
        assert!(result.contains("class Foo {"));
        assert!(result.contains("+bar()"));
        assert!(result.contains("+baz: string"));
    }

    #[test]
    fn test_preprocess_flowchart_strips_quotes() {
        let source = "flowchart TD\n    A[\"Stripe API response\"] --> B[\"lpms.json processing\"]";
        let result = preprocess_flowchart(source).source;
        assert!(result.contains("A[Stripe API response]"));
        assert!(result.contains("B[lpms.json processing]"));
        assert!(!result.contains('"'));
    }

    #[test]
    fn test_preprocess_flowchart_replaces_newline_literal() {
        let source = "flowchart TD\n    A[\"line1\\nline2\\nline3\"]";
        let result = preprocess_flowchart(source).source;
        assert!(result.contains("A[line1 line2 line3]"));
        assert!(!result.contains("\\n"));
    }

    #[test]
    fn test_preprocess_flowchart_strips_style_directives() {
        let source = "flowchart TD\n    A[Start] --> B[End]\n    style A fill:#ff9900,color:#000\n    classDef highlight fill:#cc3300\n    linkStyle 0 stroke:#ff3\n    class B highlight";
        let result = preprocess_flowchart(source).source;
        assert!(result.contains("A[Start] --> B[End]"));
        assert!(!result.contains("style A"));
        assert!(!result.contains("classDef"));
        assert!(!result.contains("linkStyle"));
        assert!(!result.contains("class B"));
    }

    #[test]
    fn test_preprocess_flowchart_passthrough_no_quotes() {
        let source = "flowchart TD\n    A[Start] --> B[End]";
        let result = preprocess_flowchart(source).source;
        assert_eq!(result, source);
    }

    #[test]
    fn test_render_flowchart_with_quoted_labels() {
        let source = "flowchart TD\n    A[\"Start here\"] --> B[\"End here\"]";
        let result = render_mermaid(source, 80, &test_styles());
        assert!(
            result.is_some(),
            "flowchart with quoted labels should render"
        );
        let lines = result.unwrap();
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all_text.contains("Start here"),
            "should contain label text, not just node ID"
        );
        assert!(
            all_text.contains("End here"),
            "should contain label text, not just node ID"
        );
    }

    #[test]
    fn test_render_sequence_with_self_messages() {
        let source = "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>User: Select SEPA\n    User->>Webapp: confirmPayment\n    Webapp-->>User: result";
        let result = render_mermaid(source, 120, &test_styles());
        assert!(
            result.is_some(),
            "sequence with self-messages should render (not panic)"
        );
        let lines = result.unwrap();
        let all_text: String = lines
            .iter()
            .map(super::super::style::StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("User"), "should contain User participant");
        assert!(
            all_text.contains("Webapp"),
            "should contain Webapp participant"
        );
    }

    #[test]
    fn test_preprocess_flowchart_dispatches() {
        let source = "flowchart TD\n    A[\"label\"] --> B[\"other\"]";
        let cleaned = preprocess_mermaid(source).source;
        assert!(cleaned.contains("A[label]"));
        assert!(!cleaned.contains('"'));
    }
}

/// Tests for the flowchart preprocessing helpers (T5.6, review F6–F9).
#[cfg(test)]
mod flowchart_tests {
    use super::*;

    fn render_text(source: &str, width: usize) -> Option<String> {
        render_mermaid(source, width, &test_styles()).map(|lines| {
            lines
                .iter()
                .map(StyledLine::plain_text)
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    // ----- strip_br_tags -------------------------------------------------

    #[test]
    fn br_variants_become_spaces() {
        assert_eq!(strip_br_tags("a<br>b"), "a b");
        assert_eq!(strip_br_tags("a<br/>b"), "a b");
        assert_eq!(strip_br_tags("a<br />b"), "a b");
        assert_eq!(strip_br_tags("a<BR  />b"), "a b");
        assert_eq!(strip_br_tags("a<br\t/>b"), "a b");
    }

    #[test]
    fn br_leaves_other_tags_and_utf8() {
        assert_eq!(strip_br_tags("<bra> ü<br>日本🎉"), "<bra> ü 日本🎉");
        assert_eq!(strip_br_tags("<<<"), "<<<");
        assert_eq!(strip_br_tags(""), "");
    }

    // ----- strip_html_tags / is_simple_html_tag --------------------------

    #[test]
    fn simple_tags_are_recognised() {
        for t in ["i", "b", "/b", "EM", "strong ", "/sup", "small"] {
            assert!(is_simple_html_tag(t), "{t}");
        }
        for t in ["", " b", "br", "script", "a href=x", "div", "日本"] {
            assert!(!is_simple_html_tag(t), "{t}");
        }
    }

    #[test]
    fn html_tags_are_stripped_others_kept() {
        assert_eq!(strip_html_tags("<b>Bold</b> <i>it</i>"), "Bold it");
        assert_eq!(strip_html_tags("a < b > c"), "a < b > c");
        assert_eq!(strip_html_tags("x<script>y"), "x<script>y");
        assert_eq!(strip_html_tags("unclosed <b"), "unclosed <b");
        assert_eq!(strip_html_tags("<b>Grüße 日本 🎉</b><"), "Grüße 日本 🎉<");
    }

    #[test]
    fn html_strip_does_not_cut_inside_multibyte_chars() {
        // `<` followed by multi-byte chars within the 8-byte look-ahead
        assert_eq!(strip_html_tags("<日本>"), "<日本>");
        assert_eq!(strip_html_tags("<ü>"), "<ü>");
        assert_eq!(strip_html_tags("<🎉🎉>"), "<🎉🎉>");
    }

    // ----- convert_edge_labels / find_edge_arrow --------------------------

    #[test]
    fn dash_label_is_converted() {
        assert_eq!(convert_edge_labels("A -- yes --> B"), vec!["A -->|yes| B"]);
        assert_eq!(
            convert_edge_labels("A -- \"go on\" --- B"),
            vec!["A ---|go on| B"]
        );
    }

    #[test]
    fn f6_double_dash_inside_brackets_is_label_text() {
        assert_eq!(
            convert_edge_labels("A[foo -- bar] --> B[baz]"),
            vec!["A[foo -- bar] --> B[baz]"]
        );
        assert_eq!(
            convert_edge_labels("A[\"x -- y\"] -- lbl --> B"),
            vec!["A[\"x -- y\"] -->|lbl| B"]
        );
        assert_eq!(convert_edge_labels("A{a -- b}"), vec!["A{a -- b}"]);
    }

    #[test]
    fn f7_chains_split_one_edge_per_line() {
        assert_eq!(
            convert_edge_labels("A -- yes --> B -- no --> C"),
            vec!["A -->|yes| B", "B -->|no| C"]
        );
        assert_eq!(
            convert_edge_labels("A[a] --> B[b] -->|x| C"),
            vec!["A[a] --> B[b]", "B[b] -->|x| C"]
        );
    }

    #[test]
    fn f8_dotted_thick_and_spaceless_labels() {
        assert_eq!(
            convert_edge_labels("A -. maybe .-> B"),
            vec!["A -.->|maybe| B"]
        );
        assert_eq!(
            convert_edge_labels("A -. dotted .- B"),
            vec!["A -.-|dotted| B"]
        );
        assert_eq!(
            convert_edge_labels("A == sure ==> B"),
            vec!["A ==>|sure| B"]
        );
        assert_eq!(
            convert_edge_labels("A == thick === B"),
            vec!["A ===|thick| B"]
        );
        assert_eq!(convert_edge_labels("A--yes-->B"), vec!["A -->|yes| B"]);
        assert_eq!(convert_edge_labels("A-.no.->B"), vec!["A -.->|no| B"]);
    }

    #[test]
    fn dots_inside_dotted_label() {
        assert_eq!(
            convert_edge_labels("A -. wait... .-> B"),
            vec!["A -.->|wait...| B"]
        );
    }

    #[test]
    fn leftmost_arrow_wins() {
        // review F8: `A -- x ==> B --> C` must not pick ` -->` as the closer
        assert_eq!(
            convert_edge_labels("A -- x --> B ==> C"),
            vec!["A -->|x| B", "B ==> C"]
        );
    }

    #[test]
    fn ampersand_groups_expand() {
        assert_eq!(
            convert_edge_labels("A & B --> C"),
            vec!["A --> C", "B --> C"]
        );
    }

    #[test]
    fn connectors_are_normalized() {
        assert_eq!(convert_edge_labels("A ----> B"), vec!["A --> B"]);
        assert_eq!(convert_edge_labels("A-..->B"), vec!["A -.-> B"]);
        assert_eq!(convert_edge_labels("A --o B"), vec!["A --o B"]);
        assert_eq!(convert_edge_labels("A --x B"), vec!["A --x B"]);
        assert_eq!(convert_edge_labels("A ~~~ B"), vec!["A ~~~ B"]);
        assert_eq!(convert_edge_labels("A -->|x| B"), vec!["A -->|x| B"]);
    }

    #[test]
    fn unparsable_statements_pass_through() {
        for s in [
            "A <--> B",
            "A -- dangling",
            "A -->",
            "-- x",
            "A -- a -- b --> C",
        ] {
            assert_eq!(convert_edge_labels(s), vec![s.to_owned()], "{s}");
        }
    }

    #[test]
    fn utf8_labels_do_not_panic_or_missplice() {
        assert_eq!(
            convert_edge_labels("Ä[Größe] -- ja, 日本 🎉 --> Ö(Ende)"),
            vec!["Ä[Größe] -->|ja, 日本 🎉| Ö(Ende)"]
        );
        assert_eq!(
            convert_edge_labels("日本 -- 🎉 --> 中国"),
            vec!["日本 -->|🎉| 中国"]
        );
        // every prefix of a multi-byte line must be handled without panicking
        let line = "Ä[ü -- ö] -- 日本🎉 --> B -. ß .-> C";
        for (i, _) in line.char_indices() {
            let _ = convert_edge_labels(&line[..i]);
            let _ = convert_edge_labels(&line[i..]);
        }
    }

    #[test]
    fn edge_label_rejected_chars_removed() {
        assert_eq!(
            convert_edge_labels("A -- call f(x) --> B"),
            vec!["A -->|call fx| B"]
        );
    }

    /// The label-closer search before it was made linear, kept as a reference.
    fn find_label_closer_reference(s: &str, end: usize, run: &str) -> Option<(FlowEdge, usize)> {
        let bytes = s.as_bytes();
        let closer_char = match run {
            "--" => b'-',
            "-." => b'.',
            "==" => b'=',
            _ => return None,
        };
        let mut in_quote = false;
        let mut i = end;
        while let Some(&b) = bytes.get(i) {
            if b == b'"' {
                in_quote = !in_quote;
            } else if !in_quote && b == closer_char && closer_at(s, i, run).is_some() {
                let (connector, close_end) = closer_at(s, i, run)?;
                let label = clean_edge_label(&s[end..i]);
                if label.is_empty() {
                    return None;
                }
                let edge = FlowEdge {
                    connector,
                    label: Some(label),
                };
                return Some((edge, close_end));
            } else if !in_quote
                && closer_char != b'.'
                && bytes.get(i + 1) == Some(&b)
                && b == closer_char
            {
                return None;
            }
            i += 1;
        }
        None
    }

    #[test]
    fn label_closer_search_matches_reference() {
        const ALPHABET: &[u8] = b"-.=>ox \"a";
        let mut checked = 0;
        for opener in ["--", "-.", "=="] {
            for len in 0..=5 {
                let total = ALPHABET.len().pow(len);
                for mut n in 0..total {
                    let mut tail = String::new();
                    for _ in 0..len {
                        tail.push(char::from(ALPHABET[n % ALPHABET.len()]));
                        n /= ALPHABET.len();
                    }
                    let s = format!("A {opener} t{tail}");
                    let got = find_edge_arrow(&s, 2).map(|(e, i)| (e.connector, e.label, i));
                    let want = find_label_closer_reference(&s, 4, opener)
                        .map(|(e, i)| (e.connector, e.label, i));
                    assert_eq!(got, want, "{s:?}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 100_000);
    }

    #[test]
    fn find_edge_arrow_reports_end_index() {
        let s = "A -- yes --> B";
        let (edge, end) = find_edge_arrow(s, 2).unwrap();
        assert_eq!(edge.connector, "-->");
        assert_eq!(edge.label.as_deref(), Some("yes"));
        assert_eq!(&s[end..], " B");
        assert!(find_edge_arrow("A B", 1).is_none());
    }

    // ----- preprocess_flowchart / dispatch ---------------------------------

    #[test]
    fn preprocess_strips_subgraphs_directives_and_comments() {
        let src = "flowchart LR\n  %% comment\n  subgraph one [First]\n    direction TB\n    A --> B\n  end\n  click A call\n  B --> C";
        let out = preprocess_flowchart(src).source;
        assert_eq!(out, "flowchart LR\n    A --> B\n    B --> C");
    }

    #[test]
    fn preprocess_splits_semicolons_outside_labels() {
        let out = preprocess_flowchart("graph TD; A[a;b]-->B; B-->C;").source;
        assert_eq!(out, "graph TD\n    A[a;b] --> B\n    B --> C");
    }

    #[test]
    fn dispatch_handles_bare_header_front_matter_and_init() {
        let out = preprocess_mermaid("---\ntitle: x\n---\nflowchart\n  A[\"q\"] --> B").source;
        assert_eq!(out, "flowchart\n    A[q] --> B");
        let out = preprocess_mermaid("%%{init: {}}%%\ngraph LR\n  A[\"q\"] --> B").source;
        assert_eq!(out, "graph LR\n    A[q] --> B");
    }

    // ----- end-to-end through figurehead -----------------------------------

    #[test]
    fn f6_render_label_with_double_dash() {
        let text = render_text("flowchart LR\n    A[foo -- bar] --> B[baz]", 100)
            .expect("must render, not fall back");
        assert!(text.contains("foo -- bar"), "{text}");
        assert!(text.contains("baz"), "{text}");
    }

    #[test]
    fn f7_render_chain_keeps_last_node() {
        let text = render_text("flowchart LR\n    A -- yes --> B -- no --> C", 100).unwrap();
        for n in ["A", "B", "C", "yes", "no"] {
            assert!(text.contains(n), "missing {n}:\n{text}");
        }
    }

    #[test]
    fn f8_render_dotted_and_thick_labels() {
        let text = render_text(
            "flowchart LR\n    A -. maybe .-> B\n    B == ok ==> C\n    C--yes-->D",
            120,
        )
        .unwrap();
        for n in ["A", "B", "C", "D", "ok", "yes"] {
            assert!(text.contains(n), "missing {n}:\n{text}");
        }
    }

    #[test]
    fn render_subgraph_html_sample() {
        let src = "flowchart LR\n    subgraph one [First]\n        A[Start] -- yes --> B[Mid<br/>line]\n    end\n    subgraph two\n        C[<b>Bold</b> end]\n    end\n    B -- \"go on\" --> C\n    B -. dotted .-> A\n    C == thick ==> A";
        let text = render_text(src, 120).unwrap();
        for n in ["Start", "Mid line", "Bold end"] {
            assert!(text.contains(n), "missing {n}:\n{text}");
        }
        assert!(!text.contains("<b>") && !text.contains("<br"), "{text}");
    }
}

/// Tests for panic containment around figurehead (T5.1, review F1/S5).
#[cfg(test)]
mod panic_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Known figurehead panic: a self-message that preprocessing does not
    /// rewrite (typo'd header, so no sequence preprocessing happens).
    const PANICS: &str = "sequenceDiaram\n    A->>A: self";

    #[test]
    fn input_really_panics_figurehead() {
        let r = catch_silently(|| figurehead::render(PANICS));
        assert!(r.is_none(), "fixture must make figurehead panic");
    }

    #[test]
    fn panic_falls_back_to_none() {
        assert!(render_mermaid(PANICS, 80, &test_styles()).is_none());
    }

    #[test]
    fn silent_hook_is_used_and_previous_hook_restored() {
        let _guard = HOOK_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let original = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        }));

        let r: Option<()> = catch_silently_unlocked(|| panic!("boom"));
        assert!(r.is_none());
        let during = calls.load(Ordering::SeqCst);

        // the counting hook must be back in place afterwards
        let _ = std::panic::catch_unwind(|| panic!("after"));
        let after = calls.load(Ordering::SeqCst);

        std::panic::set_hook(original);
        assert_eq!(during, 0, "the installed hook must not see a caught panic");
        assert_eq!(after, 1, "the previous hook must be restored");
    }

    #[test]
    fn non_panicking_closure_returns_value() {
        assert_eq!(catch_silently(|| 7), Some(7));
    }
}

/// Tests for sequence diagrams: self-messages (T5.2, review F4) and notes
/// (T5.3, review F2/F3).
#[cfg(test)]
mod sequence_tests {
    use super::*;
    use std::fmt::Write as _;

    fn render_lines(source: &str, width: usize) -> Vec<String> {
        render_mermaid(source, width, &test_styles())
            .expect("diagram should render")
            .iter()
            .map(StyledLine::plain_text)
            .collect()
    }

    /// Display column where `needle` starts in `line`.
    fn col_of(line: &str, needle: &str) -> Option<usize> {
        line.find(needle).map(|byte| width::width(&line[..byte]))
    }

    /// Lifeline columns from the rendered lines (line 0 is the label).
    fn lifelines(lines: &[String]) -> Vec<usize> {
        lifeline_columns(&lines[1])
    }

    // ----- control blocks (review mermaid-4) -------------------------------

    #[test]
    fn control_blocks_fall_back_to_raw_code() {
        for block in [
            "loop Every minute\n    A->>B: ping\nend",
            "alt ok\n    B-->>A: pong\nelse fail\n    B-xA: error\nend",
            "opt maybe\n    A->>B: extra\nend",
            "par one\n    A->>B: x\nand two\n    A->>C: y\nend",
            "critical setup\n    A->>B: x\noption fails\n    A->>C: y\nend",
            "break oops\n    A->>B: x\nend",
            "rect rgb(0, 0, 0)\n    A->>B: x\nend",
            "box Aqua Group\n    participant A\nend\n    A->>B: x",
            "autonumber\n    A->>B: x",
        ] {
            let src = format!("sequenceDiagram\n    A->>B: hi\n    {block}");
            assert!(
                render_mermaid(&src, 200, &test_styles()).is_none(),
                "{block}"
            );
        }
    }

    #[test]
    fn participants_named_like_keywords_still_render() {
        let lines = render_lines(
            "sequenceDiagram\n    loop->>endpoint: hi\n    endpoint-->>loop: ok",
            200,
        );
        assert!(lines.iter().any(|l| l.contains("hi")));
    }

    // ----- parse_seq_message ----------------------------------------------

    #[test]
    fn parses_all_arrow_forms() {
        for arrow in SEQ_ARROWS {
            let line = format!("  Alice{arrow}Bob: hi there");
            let m = parse_seq_message(&line).unwrap_or_else(|| panic!("{arrow}"));
            assert_eq!(
                (m.from, m.arrow, m.to, m.text),
                ("Alice", arrow, "Bob", "hi there")
            );
        }
    }

    #[test]
    fn parses_hyphenated_names_and_activation() {
        let m = parse_seq_message("API-GW->>API-GW: x").unwrap();
        assert_eq!((m.from, m.to), ("API-GW", "API-GW"));
        let m = parse_seq_message("Max-xin->>B: y").unwrap();
        assert_eq!((m.from, m.arrow, m.to), ("Max-xin", "->>", "B"));
        let m = parse_seq_message("A->>+B: go").unwrap();
        assert_eq!(m.to, "B");
        let m = parse_seq_message("B-->>-A: back").unwrap();
        assert_eq!((m.arrow, m.to), ("-->>", "A"));
        let m = parse_seq_message("A->>B: time: 5 -> 6").unwrap();
        assert_eq!(m.text, "time: 5 -> 6");
    }

    #[test]
    fn rejects_non_messages() {
        for l in [
            "loop every -> minute",
            "alt ok: A->B",
            "Note over A: x->y",
            "participant A",
            "A->>B",
            "->>B: x",
            "",
        ] {
            assert!(parse_seq_message(l).is_none(), "{l}");
        }
    }

    #[test]
    fn utf8_participants_and_text() {
        let m = parse_seq_message("Ä->>日本: grüße 🎉").unwrap();
        assert_eq!((m.from, m.to, m.text), ("Ä", "日本", "grüße 🎉"));
    }

    // ----- self-messages (T5.2) -------------------------------------------

    #[test]
    fn every_self_message_form_renders_without_figurehead_panic() {
        for arrow in SEQ_ARROWS {
            let src = format!("sequenceDiagram\n    A->>B: hi\n    A{arrow}A: self talk");
            let prepared = preprocess_mermaid(&src);
            assert!(
                !prepared.source.contains("A: self"),
                "{arrow}: self-message must not reach figurehead"
            );
            // figurehead must not panic on the rewritten source
            let direct = catch_silently(|| figurehead::render(&prepared.source));
            assert!(direct.is_some(), "{arrow}: figurehead panicked");
            let text = render_lines(&src, 100).join("\n");
            assert!(text.contains("self talk"), "{arrow}:\n{text}");
        }
    }

    #[test]
    fn hyphenated_and_aliased_self_messages() {
        let text = render_lines(
            "sequenceDiagram\n    participant GW as Gateway\n    API-GW->>API-GW: retry\n    GW->>GW: check\n    GW->>API-GW: call",
            100,
        )
        .join("\n");
        for s in ["retry", "check", "Gateway", "API-GW", "call"] {
            assert!(text.contains(s), "missing {s}:\n{text}");
        }
    }

    #[test]
    fn self_message_is_drawn_at_its_lifeline() {
        let lines = render_lines(
            "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>Webapp: go\n    Webapp->>Webapp: think",
            100,
        );
        let x = lifelines(&lines)[1];
        let row = lines.iter().position(|l| l.contains("think")).unwrap();
        assert_eq!(col_of(&lines[row - 1], "──┐"), Some(x + 1));
        assert_eq!(col_of(&lines[row + 1], "◀─┘"), Some(x + 1));
    }

    #[test]
    fn self_message_only_participant_gets_a_lifeline() {
        let lines = render_lines("sequenceDiagram\n    A->>B: x\n    C->>C: alone", 100);
        assert_eq!(lifelines(&lines).len(), 3, "{}", lines.join("\n"));
    }

    // ----- notes (T5.3) ---------------------------------------------------

    #[test]
    fn f2_notes_render_with_long_message_labels() {
        let src = "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>User: Select SEPA\n    User->>Webapp: confirmPayment(clientSecret)\n    Note over Webapp: buildPaymentData()<br/>Extract IBAN\n    Webapp-->>User: a rather long result label here";
        let text = render_lines(src, 120).join("\n");
        for s in ["Select SEPA", "buildPaymentData()", "Extract IBAN"] {
            assert!(text.contains(s), "missing {s}:\n{text}");
        }
    }

    #[test]
    fn f2_three_hundred_notes_all_render() {
        let mut src = String::from("sequenceDiagram\n");
        for i in 0..300 {
            writeln!(src, "    A->>B: confirmPayment number {i}").unwrap();
            writeln!(src, "    Note over B: note{i}x").unwrap();
        }
        let text = render_lines(&src, 200).join("\n");
        for i in 0..300 {
            assert!(text.contains(&format!("note{i}x")), "note {i} missing");
        }
    }

    #[test]
    fn f3_note_is_centred_on_its_participant() {
        let lines = render_lines(
            "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>Webapp: hello\n    Note over Webapp: thinking",
            100,
        );
        let xs = lifelines(&lines);
        let row = lines.iter().position(|l| l.contains("thinking")).unwrap();
        let left = col_of(&lines[row], "│ thinking").unwrap();
        let right = left + width::width("│ thinking │") - 1;
        assert!(left < xs[1] && xs[1] < right, "{}", lines.join("\n"));
        // the other lifeline is kept on note rows
        assert_eq!(col_of(&lines[row], "│"), Some(xs[0]));
    }

    #[test]
    fn note_placements_left_right_and_span() {
        let lines = render_lines(
            "sequenceDiagram\n    participant Alice\n    participant Bob\n    Alice->>Bob: hi\n    Note left of Bob: L\n    Note right of Alice: R\n    Note over Alice,Bob: both",
            100,
        );
        let xs = lifelines(&lines);
        let find = |s: &str| {
            let row = lines.iter().find(|l| l.contains(s)).unwrap();
            col_of(row, s).unwrap()
        };
        assert!(find("L") < xs[1], "left of Bob");
        assert!(find("R") > xs[0], "right of Alice");
        let both_row = lines.iter().position(|l| l.contains("both")).unwrap();
        let top = &lines[both_row - 1];
        let l = col_of(top, "┌").unwrap();
        let r = col_of(top, "┐").unwrap();
        assert!(l < xs[0] && xs[1] < r, "span covers both lifelines");
    }

    #[test]
    fn note_before_first_message_follows_header() {
        let lines = render_lines(
            "sequenceDiagram\n    Note over A: first\n    A->>B: msg",
            100,
        );
        let note = lines.iter().position(|l| l.contains("first")).unwrap();
        let msg = lines.iter().position(|l| l.contains("msg")).unwrap();
        assert!(note < msg, "{}", lines.join("\n"));
    }

    #[test]
    fn note_on_undeclared_participant_gets_lifeline() {
        let lines = render_lines(
            "sequenceDiagram\n    A->>B: m\n    Note over C: c-note",
            100,
        );
        assert_eq!(lifelines(&lines).len(), 3);
        assert!(lines.iter().any(|l| l.contains("c-note")));
    }

    #[test]
    fn wide_chars_in_notes_keep_box_aligned() {
        let lines = render_lines(
            "sequenceDiagram\n    A->>B: m\n    Note over B: 日本語<br/>🎉 ok<br/>plain",
            100,
        );
        let top = lines.iter().position(|l| l.contains("日本語")).unwrap() - 1;
        let right = |l: &str| {
            let b = l.rfind(['┐', '│', '┘']).unwrap();
            width::width(&l[..b])
        };
        // top border, three text rows and the bottom border end in one column
        let edge = right(&lines[top]);
        for l in &lines[top..top + 5] {
            assert_eq!(right(l), edge, "{}", lines.join("\n"));
        }
    }

    #[test]
    fn note_uses_note_roles() {
        let ds = test_styles();
        let styled = render_mermaid(
            "sequenceDiagram\n    A->>B: m\n    Note over A: n",
            80,
            &test_styles(),
        )
        .unwrap();
        let row = styled
            .iter()
            .find(|l| l.plain_text().contains("│ n"))
            .unwrap();
        assert!(
            row.spans
                .iter()
                .any(|s| s.text.contains('│') && s.style == ds.note_border)
        );
        assert!(
            row.spans
                .iter()
                .any(|s| s.text.contains('n') && s.style == ds.note_text)
        );
    }

    #[test]
    fn parse_note_forms() {
        let n = parse_note("note over A: x<br>y", 2).unwrap();
        assert_eq!(n.kind, OverlayKind::Over("A".into()));
        assert_eq!(n.lines, vec!["x", "y"]);
        assert_eq!(n.after_messages, 2);
        assert_eq!(
            parse_note("Note over A, B: s", 0).unwrap().kind,
            OverlayKind::Span("A".into(), "B".into())
        );
        assert_eq!(
            parse_note("Note left of A: s", 0).unwrap().kind,
            OverlayKind::LeftOf("A".into())
        );
        assert_eq!(
            parse_note("Note right of Ä: s", 0).unwrap().kind,
            OverlayKind::RightOf("Ä".into())
        );
        assert!(parse_note("Note: x", 0).is_none());
        assert!(parse_note("Noteß", 0).is_none());
    }

    // ----- validation -------------------------------------------------------

    #[test]
    fn mismatched_output_is_rejected() {
        let rendered = "┌───┐    ┌───┐\n│ A │    │ B │\n└───┘    └───┘\n  │───m───▶\n  │      │";
        let ok = SequenceInfo {
            participants: vec!["A".into(), "B".into()],
            messages: 1,
            overlays: Vec::new(),
        };
        assert!(overlay_sequence(rendered, &ok).is_some());
        let lost_message = SequenceInfo { messages: 2, ..ok };
        assert!(overlay_sequence(rendered, &lost_message).is_none());
        let lost_participant = SequenceInfo {
            participants: vec!["A".into(), "B".into(), "C".into()],
            messages: 1,
            overlays: Vec::new(),
        };
        assert!(overlay_sequence(rendered, &lost_participant).is_none());
    }

    #[test]
    fn lifeline_columns_use_display_width() {
        assert_eq!(lifeline_columns("┌──────┐   ┌─────┐"), vec![4, 14]);
        assert_eq!(lifeline_columns(""), Vec::<usize>::new());
    }

    #[test]
    fn put_handles_wide_chars_and_overlap() {
        let mut row = Vec::new();
        put(&mut row, 2, "日本", Role::Node);
        put(&mut row, 3, "x", Role::Line); // lands on the right half of 日
        let text: String = cells_to_row(row).into_iter().map(|(t, _)| t).collect();
        assert_eq!(text, "   x本");
    }

    #[test]
    fn br_in_messages_becomes_space() {
        let prepared = preprocess_mermaid(
            "sequenceDiagram\n    A->>B: hello<br/>world\n    B-->>A: foo<BR>bar",
        );
        assert!(prepared.source.contains("hello world"));
        assert!(prepared.source.contains("foo bar"));
        assert_eq!(prepared.sequence.unwrap().messages, 2);
    }
}

/// Tests for classDiagram shorthand (T5.4, review F14).
#[cfg(test)]
mod class_tests {
    use super::*;

    fn render_text(source: &str) -> String {
        render_mermaid(source, 200, &test_styles())
            .expect("class diagram should render")
            .iter()
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn f14_shorthand_members_do_not_duplicate_classes() {
        let text = render_text(
            "classDiagram\n    Animal <|-- Duck\n    Animal : +int age\n    Duck : +swim()",
        );
        assert_eq!(text.matches("Animal").count(), 1, "{text}");
        assert_eq!(text.matches("Duck").count(), 1, "{text}");
        assert!(
            text.contains("+int age") && text.contains("+swim()"),
            "{text}"
        );
    }

    #[test]
    fn generated_blocks_follow_the_header() {
        let out = preprocess_class_diagram("classDiagram\n    A <|-- B\n    A : +x");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "classDiagram");
        assert_eq!(lines[1].trim(), "class A {");
        assert!(out.find("class A {").unwrap() < out.find("A <|-- B").unwrap());
    }
}

/// Tests for width handling (T5.5, review F12/F13).
#[cfg(test)]
mod width_tests {
    use super::*;

    const WIDE: &str =
        "flowchart LR\n    A[Alpha] --> B[Bravo] --> C[Charlie] --> D[Delta] --> E[Echo]";

    #[test]
    fn diagram_wider_than_width_falls_back() {
        assert!(
            render_mermaid(WIDE, 30, &test_styles()).is_none(),
            "must not clip silently"
        );
        let lines = render_mermaid(WIDE, 200, &test_styles()).unwrap();
        let text: String = lines.iter().map(StyledLine::plain_text).collect();
        assert!(text.contains("Echo"));
    }

    #[test]
    fn rendered_lines_never_exceed_width() {
        for width in [0, 1, 5, 12, 20, 40, 60, 80, 120] {
            for src in [
                WIDE,
                "sequenceDiagram\n    A->>B: hello\n    Note over B: a long note text",
            ] {
                if let Some(lines) = render_mermaid(src, width, &test_styles()) {
                    for l in &lines[1..] {
                        assert!(l.width() <= width, "{width}: {}", l.plain_text());
                    }
                }
            }
        }
    }

    #[test]
    fn arrow_flow_wraps_labels_inside_boxes() {
        let src = "Deploy pipeline\n-> build the release binary with all features\n-> run the complete integration test suite\n-> publish";
        let lines = render_arrow_flow(src, 20, &test_styles()).expect("should wrap, not give up");
        let mut words = String::new();
        for l in &lines {
            assert!(l.width() <= 20, "{}", l.plain_text());
            words.push_str(&l.plain_text());
            words.push(' ');
        }
        for w in [
            "build",
            "release",
            "features",
            "integration",
            "suite",
            "publish",
        ] {
            assert!(words.contains(w), "missing {w}");
        }
        // every box row has the same width (borders line up)
        let box_rows: Vec<usize> = lines[1..]
            .iter()
            .filter(|l| l.plain_text().starts_with(['┌', '│', '└']))
            .map(StyledLine::width)
            .collect();
        assert!(box_rows.windows(2).all(|w| w[0] == w[1]), "{box_rows:?}");
    }

    #[test]
    fn arrow_flow_wide_chars_keep_borders_aligned() {
        let src = "標題\n-> 日本語のステップ\n-> 🎉 party time\n-> done";
        for width in [80, 14] {
            let lines = render_arrow_flow(src, width, &test_styles()).unwrap();
            let widths: Vec<usize> = lines[1..]
                .iter()
                .filter(|l| l.plain_text().starts_with(['┌', '│', '└']))
                .map(StyledLine::width)
                .collect();
            assert!(
                widths.windows(2).all(|w| w[0] == w[1]),
                "{width}: {widths:?}"
            );
            assert!(widths.iter().all(|&w| w <= width));
        }
    }

    #[test]
    fn arrow_flow_too_narrow_falls_back() {
        assert!(render_arrow_flow("T\n-> a\n-> b\n-> c", 4, &test_styles()).is_none());
    }

    fn doc_text(lines: &[StyledLine]) -> Vec<String> {
        lines.iter().map(StyledLine::plain_text).collect()
    }

    #[test]
    fn diagram_in_blockquote_fits_after_prefix() {
        let md = "> ```mermaid\n> graph LR\n>     A[Alpha] --> B[Bravo]\n> ```\n";
        let r = crate::ascii_render::AsciiRenderer;
        let wide = crate::parser::render(md, 80, &r);
        let text = doc_text(&wide).join("\n");
        assert!(text.contains("Bravo") && text.contains('┌'), "{text}");
        // too narrow for the diagram: raw source, not a clipped diagram
        let narrow = crate::parser::render(md, 22, &r);
        let text = doc_text(&narrow).join("\n");
        assert!(text.contains("graph LR"), "{text}");
        assert!(!text.contains('┌'), "{text}");
    }
}

/// Tests for input budgets and linear-time preprocessing (T5.7, review S6/S7).
#[cfg(test)]
mod perf_tests {
    use super::*;
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    /// Generous bound for debug builds; release is far faster.
    const BUDGET: Duration = Duration::from_secs(3);

    fn timed<R>(f: impl FnOnce() -> R) -> (R, Duration) {
        let start = Instant::now();
        let r = f();
        (r, start.elapsed())
    }

    #[test]
    fn oversized_diagram_falls_back_quickly() {
        let mut src = String::from("graph TD\n");
        for i in 0..5000 {
            writeln!(src, "    N{i} --> N{}", i + 1).unwrap();
        }
        let (r, t) = timed(|| render_mermaid(&src, 200, &test_styles()));
        assert!(r.is_none(), "over the line budget: raw code");
        assert!(t < Duration::from_millis(100), "{t:?}");

        let big_line = format!("graph LR\n    A[{}]", "x".repeat(MAX_SOURCE_BYTES));
        assert!(
            render_mermaid(&big_line, 200, &test_styles()).is_none(),
            "over the byte budget"
        );
    }

    #[test]
    fn diagram_within_budget_still_renders() {
        let mut src = String::from("graph TD\n");
        for i in 0..200 {
            writeln!(src, "    N{i} --> N{}", i + 1).unwrap();
        }
        let (r, t) = timed(|| render_mermaid(&src, 200, &test_styles()));
        assert!(r.is_some());
        assert!(t < BUDGET, "{t:?}");
    }

    /// `a0&…&a{n-1} --> b0&…&b{n-1}`: a few KB that expand to n² edges.
    fn ampersand_product(n: usize) -> String {
        let group = |p: char| {
            (0..n)
                .map(|i| format!("{p}{i}"))
                .collect::<Vec<_>>()
                .join("&")
        };
        format!("graph TD\n    {} --> {}", group('a'), group('b'))
    }

    #[test]
    fn ampersand_expansion_is_bounded() {
        let src = ampersand_product(2000);
        assert!(src.len() < MAX_SOURCE_BYTES);
        let (prepared, t) = timed(|| preprocess_mermaid(&src));
        assert!(prepared.over_budget, "4M edges: over the budget");
        assert!(prepared.source.lines().count() <= MAX_SOURCE_LINES);
        assert!(t < BUDGET, "{t:?}");
        let (r, t) = timed(|| render_mermaid(&src, 200, &test_styles()));
        assert!(r.is_none(), "raw code");
        assert!(t < BUDGET, "{t:?}");
        // n=200 (40,000 edges) took seconds in figurehead
        let (r, t) = timed(|| render_mermaid(&ampersand_product(200), 200, &test_styles()));
        assert!(r.is_none());
        assert!(t < BUDGET, "{t:?}");
    }

    /// A too-wide diagram is rejected right after figurehead, before the
    /// cell grid is built (review mermaid-2 / security-3): post-processing
    /// must cost little next to figurehead itself.
    #[test]
    fn too_wide_sequence_is_rejected_before_classifying() {
        let mut src = String::from("sequenceDiagram\n");
        for i in 0..400 {
            writeln!(src, "    P{i}->>P{}: m", i + 1).unwrap();
        }
        let prepared = preprocess_mermaid(&src);
        let (raw, t_fig) = timed(|| figurehead::render(&prepared.source).unwrap());
        assert!(raw.lines().count() > 800);
        let (r, t_all) = timed(|| render_mermaid(&src, 200, &test_styles()));
        assert!(r.is_none(), "too wide: raw code");
        assert!(
            t_all < t_fig * 3 + Duration::from_millis(100),
            "figurehead {t_fig:?}, total {t_all:?}"
        );
    }

    #[test]
    fn small_ampersand_group_still_renders() {
        let prepared = preprocess_mermaid(&ampersand_product(3));
        assert!(!prepared.over_budget);
        assert_eq!(prepared.source.lines().count(), 1 + 9);
    }

    /// One huge label repeated on every edge of an `&` group stays under
    /// the line budget but not the byte budget: the expansion must not be
    /// built (review 2.1.1 mermaid-1).
    #[test]
    fn ampersand_expansion_counts_bytes() {
        let targets = (0..999).map(|i| format!("c{i}")).collect::<Vec<_>>();
        let src = format!(
            "graph TD\n    A[\"{}\"] & B --> {}",
            "x".repeat(55_000),
            targets.join("&")
        );
        assert!(src.len() < MAX_SOURCE_BYTES);
        let prepared = preprocess_mermaid(&src);
        assert!(prepared.over_budget, "~110 MB expansion: over the budget");
        assert!(prepared.source.len() <= MAX_SOURCE_BYTES);
        let label = "y".repeat(60_000);
        let group = |p: char| {
            (0..44)
                .map(|i| format!("{p}{i}"))
                .collect::<Vec<_>>()
                .join("&")
        };
        let src = format!(
            "graph TD\n    {} -- \"{label}\" --> {}",
            group('a'),
            group('b')
        );
        let prepared = preprocess_mermaid(&src);
        assert!(prepared.over_budget, "edge label repeated 1936 times");
        assert!(prepared.source.len() <= MAX_SOURCE_BYTES);
    }

    #[test]
    fn semicolon_statements_count_against_line_budget() {
        let src = format!("graph LR\n{}", "A --> B; ".repeat(MAX_SOURCE_LINES + 1));
        assert!(preprocess_mermaid(&src).over_budget);
    }

    #[test]
    #[allow(clippy::integer_division)]
    fn preprocessing_is_linear_on_adversarial_lines() {
        let n = MAX_SOURCE_BYTES - 100;
        let cases = [
            format!("graph LR\nA{}", "<".repeat(n)),
            format!("graph LR\nA{}", " -- x".repeat(n / 5)),
            format!("graph LR\nA{}", "<b".repeat(n / 2)),
            format!("graph LR\nA[{}", "[".repeat(n)),
            format!("sequenceDiagram\nA{}", "-".repeat(n)),
            format!("sequenceDiagram\nA{}B: x", "-x".repeat(n / 2)),
            format!("sequenceDiagram\nNote over A: {}", "<br>".repeat(n / 4)),
            format!("classDiagram\n{}", "A : +x\n".repeat(n / 7)),
            // label edges whose closer search meets one long mixed run
            format!("graph LR\nA -- x {}y B", "-.".repeat(n / 2)),
            format!("graph LR\nA -. x {}y B", ".=".repeat(n / 2)),
            format!("graph LR\nA == x {}y B", "=-".repeat(n / 2)),
            format!("graph LR\nA -- x {}y B", "-".repeat(n - 20) + ">>"),
        ];
        for src in &cases {
            let (_, t) = timed(|| preprocess_mermaid(src));
            assert!(t < BUDGET, "{:?}… took {t:?}", &src[..20]);
        }
    }
}

/// Tests for detecting content figurehead silently drops (review F5).
#[cfg(test)]
mod completeness_tests {
    use super::*;

    #[test]
    fn unreadable_statement_falls_back() {
        // figurehead drops `B <--> C` without an error
        assert!(
            render_mermaid(
                "flowchart LR\n    A --> B\n    B <--> C",
                100,
                &test_styles()
            )
            .is_none()
        );
    }

    #[test]
    fn node_figurehead_drops_falls_back() {
        // figurehead's identifiers cannot contain `-`, so this edge vanishes
        assert!(
            render_mermaid(
                "flowchart LR\n    A --> B\n    API-GW --> C",
                100,
                &test_styles()
            )
            .is_none()
        );
    }

    #[test]
    fn complete_diagrams_still_render() {
        for src in [
            "flowchart TD\n    A{Decision?} -->|yes| B((circle))\n    A -->|no| C>flag]\n    C --> D[(db)]\n    B --> E{{hex}}",
            "flowchart LR\n    A[This is a very long label that goes on and on] --> B[short]",
            "graph TD\n    A[\"Stripe API response: status = processing\"] --> B --> C",
            "flowchart TD\n    A:::warn --> B\n    classDef warn fill:#f00\n    click A callback",
        ] {
            assert!(render_mermaid(src, 120, &test_styles()).is_some(), "{src}");
        }
    }

    #[test]
    fn expected_texts_come_from_labels_or_ids() {
        let p = preprocess_mermaid("flowchart LR\n    A[Start here] --> B\n    C");
        assert_eq!(p.expected, vec!["Start here", "B", "C"]);
        assert!(!p.unreadable);
    }
}

/// Colour roles of rendered diagrams (diagram-colours spec).
#[cfg(test)]
mod role_tests {
    use super::*;
    use crate::style::SpanStyle;
    use crate::theme::Theme;
    use crossterm::style::Color;

    fn all_roles(ds: &DiagramStyles) -> [SpanStyle; 9] {
        [
            ds.border,
            ds.line,
            ds.arrow,
            ds.node,
            ds.title,
            ds.label,
            ds.note_border,
            ds.note_text,
            ds.caption,
        ]
    }

    /// The style of the span containing the first `needle` on a line that
    /// contains `needle`.
    fn style_of(lines: &[StyledLine], needle: &str) -> SpanStyle {
        lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.text.contains(needle))
            .unwrap_or_else(|| panic!("no span with {needle:?}"))
            .style
    }

    fn mermaid_blocks() -> Vec<&'static str> {
        include_str!("../samples/mermaid.md")
            .split("```mermaid\n")
            .skip(1)
            .filter_map(|b| b.split("```").next())
            .collect()
    }

    #[test]
    fn every_sample_cell_gets_a_theme_role() {
        let ds = test_styles();
        let roles = all_roles(&ds);
        let mut rendered = 0;
        for src in mermaid_blocks() {
            let Some(lines) = render_mermaid(src, 200, &ds) else {
                continue;
            };
            rendered += 1;
            for span in lines.iter().flat_map(|l| &l.spans) {
                assert!(roles.contains(&span.style), "{src}: {span:?}");
                assert!(
                    !matches!(span.style.fg, Some(Color::Cyan | Color::DarkGrey)),
                    "{src}: leftover sentinel colour in {span:?}"
                );
            }
        }
        assert!(rendered >= 10, "only {rendered} samples rendered");
    }

    #[test]
    fn named_colours_only_where_the_theme_wants_them() {
        for theme in [Theme::dark(), Theme::light(), Theme::mono()] {
            for src in mermaid_blocks() {
                for line in render_mermaid(src, 200, &theme.diagram).unwrap_or_default() {
                    for span in &line.spans {
                        assert!(
                            !matches!(span.style.fg, Some(Color::Cyan | Color::DarkGrey)),
                            "{}: {span:?}",
                            theme.name
                        );
                    }
                }
            }
        }
        let classic = Theme::classic().diagram;
        let lines = render_mermaid("graph TD;\n    A[Alpha] --> B[Beta]", 80, &classic).unwrap();
        assert_eq!(style_of(&lines, "Alpha").fg, Some(Color::Cyan));
    }

    #[test]
    fn flowchart_roles() {
        let ds = test_styles();
        let lines = render_mermaid("graph TD;\n    A[Start] -->|go| B[End];", 80, &ds).unwrap();
        assert_eq!(lines[0].spans[0].style, ds.caption);
        assert_eq!(style_of(&lines, "Start"), ds.node);
        assert_eq!(style_of(&lines, "go"), ds.label);
        assert_eq!(style_of(&lines, "┌"), ds.border);
        assert_eq!(style_of(&lines, "▼"), ds.arrow);
        // the connector between the boxes
        let connector = lines
            .iter()
            .find(|l| l.plain_text().trim() == "│")
            .expect("a connector row");
        assert_eq!(connector.spans[0].style, ds.line);
    }

    #[test]
    fn sequence_roles_including_overlays() {
        let ds = test_styles();
        let lines = render_mermaid(
            "sequenceDiagram\n    Alice->>Bob: hello\n    Bob->>Bob: think\n    Note over Alice: memo\n    Bob-->>Alice: reply",
            120,
            &ds,
        )
        .unwrap();
        assert_eq!(style_of(&lines, "Alice"), ds.title);
        assert_eq!(style_of(&lines, "Bob"), ds.title);
        assert_eq!(style_of(&lines, "hello"), ds.label);
        assert_eq!(style_of(&lines, "reply"), ds.label);
        assert_eq!(style_of(&lines, "▶"), ds.arrow);
        assert_eq!(style_of(&lines, "╌"), ds.line);
        // self-message overlay
        assert_eq!(style_of(&lines, "think"), ds.label);
        let loop_top = lines
            .iter()
            .find(|l| l.plain_text().contains("│──┐"))
            .unwrap();
        assert!(loop_top.spans.iter().all(|s| s.style == ds.line));
        let loop_end = lines
            .iter()
            .find(|l| l.plain_text().contains("◀─┘"))
            .unwrap();
        let head = loop_end.spans.iter().find(|s| s.text == "◀").unwrap();
        assert_eq!(head.style, ds.arrow);
        // note overlay
        assert_eq!(style_of(&lines, "memo"), ds.note_text);
        let note_top = lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.text.contains("┌─") && s.style != ds.border)
            .unwrap();
        assert_eq!(note_top.style, ds.note_border);
    }

    #[test]
    fn arrow_flow_roles() {
        let ds = test_styles();
        let lines =
            render_arrow_flow("Payment\n-> Validate\n-> Process\n-> Done", 80, &ds).unwrap();
        assert_eq!(lines[0].spans[0].style, ds.caption);
        assert_eq!(style_of(&lines, "Payment"), ds.title);
        assert_eq!(style_of(&lines, "Validate"), ds.node);
        assert_eq!(style_of(&lines, "Done"), ds.node);
        assert_eq!(style_of(&lines, "┌"), ds.border);
        assert_eq!(style_of(&lines, "┬"), ds.border);
        assert_eq!(style_of(&lines, "│ "), ds.border);
        assert_eq!(style_of(&lines, "▼"), ds.arrow);
        let connector = lines.iter().find(|l| l.plain_text().trim() == "│").unwrap();
        assert_eq!(connector.spans[0].style, ds.line);
        let roles = all_roles(&ds);
        for span in lines.iter().flat_map(|l| &l.spans) {
            assert!(roles.contains(&span.style), "{span:?}");
        }
    }

    #[test]
    fn class_roles() {
        let ds = test_styles();
        let lines = render_mermaid(
            "classDiagram\n    Animal <|-- Duck\n    Animal : +int age\n    Duck : +swim()",
            120,
            &ds,
        )
        .unwrap();
        assert_eq!(style_of(&lines, "Animal"), ds.title);
        assert_eq!(style_of(&lines, "Duck"), ds.title);
        assert_eq!(style_of(&lines, "+int age"), ds.node);
        assert_eq!(style_of(&lines, "+swim()"), ds.node);
        assert_eq!(style_of(&lines, "├"), ds.border);
    }
}
