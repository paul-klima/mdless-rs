//! Mermaid diagram rendering via the `figurehead` crate.
//!
//! Converts mermaid source into styled terminal lines. Returns `None`
//! on parse/render failure so the caller can fall back to plain code display.

#[cfg(feature = "ascii")]
use crate::parser::sanitize_control_chars;
#[cfg(feature = "ascii")]
use crate::style::{SpanStyle, StyledLine, StyledSpan};
#[cfg(feature = "ascii")]
use crossterm::style::Color;
#[cfg(feature = "ascii")]
use regex::Regex;
#[cfg(feature = "ascii")]
use unicode_width::UnicodeWidthChar;

/// Attempt to render mermaid `source` as Unicode art constrained to `width` columns.
///
/// Returns `Some(lines)` on success (including a "mermaid" label as the first line),
/// or `None` if figurehead cannot parse/render the input.
#[cfg(feature = "ascii")]
pub fn render_mermaid(source: &str, width: usize) -> Option<Vec<StyledLine>> {
    // Pre-process: strip <br/>, extract notes
    let (cleaned_source, notes) = preprocess_mermaid(source);

    // Count expected messages in cleaned source for validation
    let expected_messages = cleaned_source
        .lines()
        .filter(|l| {
            let t = l.trim();
            t.contains("->>") || t.contains("-->>")
        })
        .count();

    // figurehead can panic on certain inputs, so catch panics
    let rendered = std::panic::catch_unwind(|| figurehead::render(&cleaned_source))
        .ok()?
        .ok()?;

    // Post-process: inject notes if possible
    let final_rendered = if notes.is_empty() {
        rendered
    } else {
        inject_notes(&rendered, &notes, expected_messages).unwrap_or(rendered)
    };

    let label_style = SpanStyle {
        fg: Some(Color::DarkGrey),
        dim: true,
        ..Default::default()
    };
    let diagram_style = SpanStyle {
        fg: Some(Color::Cyan),
        ..Default::default()
    };

    let mut lines = Vec::new();

    // "mermaid" label line
    lines.push(StyledLine::new(vec![StyledSpan::new(
        "mermaid",
        label_style,
    )]));

    // Diagram lines — sanitize, truncate, style
    for line in final_rendered.lines() {
        let clean = sanitize_control_chars(line);
        let truncated = truncate_to_width(&clean, width);
        lines.push(StyledLine::new(vec![StyledSpan::new(
            truncated,
            diagram_style,
        )]));
    }

    Some(lines)
}

/// Truncate `text` to fit within `max_width` display columns (unicode-aware).
#[cfg(feature = "ascii")]
fn truncate_to_width(text: &str, max_width: usize) -> String {
    let mut result = String::new();
    let mut current_width = 0;
    for ch in text.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if current_width + ch_width > max_width {
            break;
        }
        result.push(ch);
        current_width += ch_width;
    }
    result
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

/// Convert parsed arrow-flow steps into mermaid flowchart syntax.
///
/// Takes the output of `parse_arrow_flow()`: first element is the title,
/// rest are step labels. Produces a `flowchart TD` with sequential edges.
#[allow(dead_code)]
pub fn arrow_flow_to_mermaid(steps: &[String]) -> String {
    use std::fmt::Write as _;

    let mut output = String::from("flowchart TD\n");

    // Node declarations
    for (i, step) in steps.iter().enumerate() {
        let escaped = step.replace('"', "#quot;");
        let _ = writeln!(output, "    N{i}[\"{escaped}\"]");
    }

    // Sequential edges
    for i in 0..steps.len().saturating_sub(1) {
        let _ = writeln!(output, "    N{i} --> N{}", i + 1);
    }

    output
}

/// Check whether `source` looks like an arrow-style flow diagram.
///
/// Returns `true` if the text has a title line followed by at least 3 lines
/// whose first non-whitespace token is an arrow pattern (`→`, `->`, `=>`,
/// `==>`, `-->`), and none of those lines contain code-like characters
/// (`{`, `}`, `;`).
pub fn is_arrow_flow(source: &str) -> bool {
    let lines: Vec<&str> = source.lines().filter(|l| !l.trim().is_empty()).collect();

    // Need at least a title + 3 arrow lines
    if lines.len() < 4 {
        return false;
    }

    let non_title_lines = &lines[1..];
    let mut arrow_count = 0;

    for line in non_title_lines {
        let trimmed = line.trim_start();
        if starts_with_arrow(trimmed) {
            // Reject if line contains code-like characters
            if trimmed.contains('{') || trimmed.contains('}') || trimmed.contains(';') {
                return false;
            }
            arrow_count += 1;
        }
    }

    // At least 3 arrow-prefixed lines, and >=50% of non-title lines
    arrow_count >= 3 && arrow_count * 2 >= non_title_lines.len()
}

/// Attempt to render `source` as an arrow-flow box diagram.
///
/// Returns `Some(lines)` if the source is detected as an arrow-flow,
/// or `None` if it doesn't match the heuristic.
#[cfg(feature = "ascii")]
pub fn render_arrow_flow(source: &str, width: usize) -> Option<Vec<StyledLine>> {
    if !is_arrow_flow(source) {
        return None;
    }
    let steps = parse_arrow_flow(source)?;
    Some(render_boxes(&steps, width))
}

/// Render a list of steps as box-and-arrow ASCII art.
///
/// First step is the title, rest are flow steps. All boxes are the same width.
#[cfg(feature = "ascii")]
fn render_boxes(steps: &[String], width: usize) -> Vec<StyledLine> {
    let label_style = SpanStyle {
        fg: Some(Color::DarkGrey),
        dim: true,
        ..Default::default()
    };
    let box_style = SpanStyle {
        fg: Some(Color::Cyan),
        ..Default::default()
    };

    // Calculate box width: widest step + 4 (2 for padding, 2 for borders), capped at width
    let max_text_width = steps
        .iter()
        .map(|s| unicode_display_width(s))
        .max()
        .unwrap_or(0);
    let box_inner = max_text_width + 2; // 1 space padding each side
    let box_outer = (box_inner + 2).min(width); // +2 for borders
    let inner_width = box_outer.saturating_sub(2);
    let text_width = inner_width.saturating_sub(2); // usable text space

    let mut lines = Vec::new();

    // "flow" label
    lines.push(StyledLine::new(vec![StyledSpan::new("flow", label_style)]));

    let last_idx = steps.len() - 1;
    for (i, step) in steps.iter().enumerate() {
        let display_text = truncate_to_width(step, text_width);
        let text_display_w = unicode_display_width(&display_text);
        let pad_right = inner_width.saturating_sub(text_display_w + 2);

        // Top border
        let top = format!("\u{250c}{}\u{2510}", "\u{2500}".repeat(inner_width));
        lines.push(StyledLine::new(vec![StyledSpan::new(top, box_style)]));

        // Content
        let content = format!(
            "\u{2502} {}{} \u{2502}",
            display_text,
            " ".repeat(pad_right)
        );
        lines.push(StyledLine::new(vec![StyledSpan::new(
            truncate_to_width(&content, width),
            box_style,
        )]));

        // Bottom border
        if i < last_idx {
            // connector in center
            #[allow(clippy::integer_division)]
            let center = inner_width / 2;
            let bottom = format!(
                "\u{2514}{}\u{252c}{}\u{2518}",
                "\u{2500}".repeat(center),
                "\u{2500}".repeat(inner_width.saturating_sub(center + 1))
            );
            lines.push(StyledLine::new(vec![StyledSpan::new(bottom, box_style)]));

            // Vertical connector + arrow
            let pipe_pad = center + 1; // +1 for └ offset
            let pipe_line = format!("{}\u{2502}", " ".repeat(pipe_pad));
            lines.push(StyledLine::new(vec![StyledSpan::new(pipe_line, box_style)]));
            let arrow_line = format!("{}\u{25bc}", " ".repeat(pipe_pad));
            lines.push(StyledLine::new(vec![StyledSpan::new(
                arrow_line, box_style,
            )]));
        } else {
            // Last box: plain bottom
            let bottom = format!("\u{2514}{}\u{2518}", "\u{2500}".repeat(inner_width));
            lines.push(StyledLine::new(vec![StyledSpan::new(bottom, box_style)]));
        }
    }

    lines
}

/// Calculate the display width of a string (unicode-aware).
#[cfg(feature = "ascii")]
fn unicode_display_width(s: &str) -> usize {
    s.chars()
        .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

/// Extracted note information from a mermaid sequence diagram.
#[cfg(feature = "ascii")]
#[derive(Debug, Clone)]
pub struct NoteInfo {
    /// The participant name the note is over.
    pub participant: String,
    /// The note text split into display lines (from `<br/>` splits).
    pub lines: Vec<String>,
    /// Insert this note after the Nth message arrow (0-indexed).
    pub after_message_index: usize,
}

#[cfg(feature = "ascii")]
enum ExtractedNote {
    SingleParticipant {
        participant: String,
        lines: Vec<String>,
    },
    Unsupported,
}

#[cfg(feature = "ascii")]
fn try_extract_note(trimmed: &str, br_re: &Regex) -> Option<ExtractedNote> {
    if !trimmed.starts_with("Note ") {
        return None;
    }

    if trimmed.starts_with("Note left of") || trimmed.starts_with("Note right of") {
        return Some(ExtractedNote::Unsupported);
    }

    if let Some(rest) = trimmed.strip_prefix("Note over ") {
        let (participant_part, text) = rest.split_once(':')?;
        let participant_part = participant_part.trim();

        if participant_part.contains(',') {
            return Some(ExtractedNote::Unsupported);
        }

        let text = text.trim();
        let lines: Vec<String> = br_re.split(text).map(|s| s.trim().to_owned()).collect();

        return Some(ExtractedNote::SingleParticipant {
            participant: participant_part.to_owned(),
            lines,
        });
    }

    None
}

/// Pre-process mermaid source: strip `<br/>` variants from messages,
/// extract `Note over` lines for later injection.
///
/// Returns `(cleaned_source, extracted_notes)`.
#[cfg(feature = "ascii")]
pub fn preprocess_mermaid(source: &str) -> (String, Vec<NoteInfo>) {
    let trimmed = source.trim();
    if trimmed.starts_with("classDiagram") {
        return (preprocess_class_diagram(source), Vec::new());
    }
    if trimmed.starts_with("flowchart ") || trimmed.starts_with("graph ") {
        return (preprocess_flowchart(source), Vec::new());
    }
    if !trimmed.starts_with("sequenceDiagram") {
        return (source.to_owned(), Vec::new());
    }

    let Ok(br_re) = Regex::new(r"(?i)<br\s*/?>") else {
        return (source.to_owned(), Vec::new());
    };
    let Ok(self_msg_re) = Regex::new(r"^\s*(\w+)\s*(->>|-->>)\s*(\w+)\s*:\s*(.+)$") else {
        return (source.to_owned(), Vec::new());
    };

    // First pass: convert self-messages to Note over lines
    let converted_source: String = source
        .lines()
        .map(|line| {
            self_msg_re.captures(line).map_or_else(
                || line.to_owned(),
                |caps| {
                    let sender = &caps[1];
                    let receiver = &caps[3];
                    let message = &caps[4];
                    if sender == receiver {
                        format!("    Note over {sender}: {message}")
                    } else {
                        line.to_owned()
                    }
                },
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    // Second pass: existing logic (br strip, note extraction)
    let mut cleaned_lines = Vec::new();
    let mut notes = Vec::new();
    let mut message_index: usize = 0;

    for line in converted_source.lines() {
        let trimmed_line = line.trim();

        if let Some(note) = try_extract_note(trimmed_line, &br_re) {
            match note {
                ExtractedNote::SingleParticipant { participant, lines } => {
                    notes.push(NoteInfo {
                        participant,
                        lines,
                        after_message_index: message_index.saturating_sub(1),
                    });
                }
                ExtractedNote::Unsupported => {}
            }
            continue;
        }

        let is_message = trimmed_line.contains("->>") || trimmed_line.contains("-->>");
        if is_message {
            let cleaned = br_re.replace_all(line, " ");
            cleaned_lines.push(cleaned.into_owned());
            message_index += 1;
        } else {
            cleaned_lines.push(line.to_owned());
        }
    }

    (cleaned_lines.join("\n"), notes)
}

/// Inject note boxes into figurehead's rendered output.
///
/// Returns `Some(modified_output)` if injection succeeded, or `None` if
/// injection should be skipped (count mismatch or no notes).
#[cfg(feature = "ascii")]
pub fn inject_notes(
    rendered: &str,
    notes: &[NoteInfo],
    expected_message_count: usize,
) -> Option<String> {
    if notes.is_empty() {
        return None;
    }

    let rendered_lines: Vec<&str> = rendered.lines().collect();
    let arrow_count = rendered_lines
        .iter()
        .filter(|l| (l.contains("───") && l.contains('▶')) || l.contains("╌╌╌"))
        .count();

    if arrow_count != expected_message_count {
        return None;
    }

    let header_line = rendered_lines.first().unwrap_or(&"");

    let mut result_lines: Vec<String> = Vec::new();
    let mut current_arrow: usize = 0;

    for line in &rendered_lines {
        result_lines.push((*line).to_owned());

        let is_arrow = (line.contains("───") && line.contains('▶')) || line.contains("╌╌╌");

        if is_arrow {
            for note in notes {
                if note.after_message_index == current_arrow {
                    let indent =
                        find_participant_column(header_line, &note.participant).unwrap_or(4);
                    let note_box = format_note_box(&note.lines, indent);
                    for note_line in &note_box {
                        result_lines.push(note_line.clone());
                    }
                }
            }
            current_arrow += 1;
        }
    }

    for note in notes {
        if note.after_message_index >= current_arrow {
            let indent = find_participant_column(header_line, &note.participant).unwrap_or(4);
            let note_box = format_note_box(&note.lines, indent);
            for note_line in &note_box {
                result_lines.push(note_line.clone());
            }
        }
    }

    Some(result_lines.join("\n"))
}

#[cfg(feature = "ascii")]
fn find_participant_column(header: &str, participant: &str) -> Option<usize> {
    header.find(participant)
}

#[cfg(feature = "ascii")]
fn format_note_box(note_lines: &[String], indent: usize) -> Vec<String> {
    let max_width = note_lines
        .iter()
        .map(|l| unicode_display_width(l))
        .max()
        .unwrap_or(0);
    let inner_width = max_width + 2;
    let pad = " ".repeat(indent);

    let mut box_lines = Vec::new();

    box_lines.push(format!("{pad}┌{}┐", "─".repeat(inner_width)));

    for line in note_lines {
        let line_width = unicode_display_width(line);
        let right_pad = inner_width.saturating_sub(line_width + 2);
        box_lines.push(format!("{pad}│ {}{} │", line, " ".repeat(right_pad)));
    }

    box_lines.push(format!("{pad}└{}┘", "─".repeat(inner_width)));

    box_lines
}

/// Pre-process classDiagram source: convert `ClassName : member` shorthand
/// into `class ClassName { members }` body syntax that figurehead understands.
///
/// Returns the source unchanged if it's not a classDiagram or has no shorthand lines.
#[cfg(feature = "ascii")]
fn preprocess_class_diagram(source: &str) -> String {
    let trimmed = source.trim();
    if !trimmed.starts_with("classDiagram") {
        return source.to_owned();
    }

    // Pattern: `  ClassName : member_text`
    // Relationship lines use operators like <|--, -->, *--, etc. without `: `
    // so this pattern only matches shorthand member declarations.
    let Ok(shorthand_re) = Regex::new(r"^\s*(\w+)\s*:\s+(.+)$") else {
        return source.to_owned();
    };

    // Ordered collection: Vec of (class_name, members) preserving insertion order
    let mut class_members: Vec<(String, Vec<String>)> = Vec::new();
    let mut result_lines: Vec<String> = Vec::new();
    let mut found_shorthand = false;

    for line in source.lines() {
        if let Some(caps) = shorthand_re.captures(line) {
            found_shorthand = true;
            let class_name = &caps[1];
            let member = caps[2].trim().to_owned();

            // Find or create entry for this class
            if let Some(entry) = class_members
                .iter_mut()
                .find(|(name, _)| name == class_name)
            {
                entry.1.push(member);
            } else {
                class_members.push((class_name.to_owned(), vec![member]));
            }
        } else {
            result_lines.push(line.to_owned());
        }
    }

    if !found_shorthand {
        return source.to_owned();
    }

    // Append class blocks for collected members
    for (name, members) in &class_members {
        result_lines.push(String::new());
        result_lines.push(format!("    class {name} {{"));
        for member in members {
            result_lines.push(format!("        {member}"));
        }
        result_lines.push("    }".to_owned());
    }

    result_lines.join("\n")
}

/// Pre-process flowchart source: strip double quotes from node labels,
/// replace literal `\n` (backslash + n) with spaces, and remove style directives.
///
/// Returns the source unchanged if it's not a flowchart or has nothing to transform.
#[cfg(feature = "ascii")]
fn preprocess_flowchart(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut subgraph_depth: usize = 0;

    for line in source.lines() {
        let trimmed = line.trim();

        // Strip style directive lines
        if trimmed.starts_with("style ")
            || trimmed.starts_with("classDef ")
            || trimmed.starts_with("linkStyle ")
            || trimmed.starts_with("class ")
        {
            continue;
        }

        // Strip subgraph wrappers (figurehead can't parse them, inner nodes are fine)
        if trimmed.starts_with("subgraph ") || trimmed == "subgraph" {
            subgraph_depth += 1;
            continue;
        }
        if trimmed == "end" && subgraph_depth > 0 {
            subgraph_depth -= 1;
            continue;
        }

        if !result.is_empty() {
            result.push('\n');
        }

        // Strip double quotes and replace \n literal in node labels
        let mut processed = line.replace('"', "").replace("\\n", " ");

        // Strip <br/> variants → space
        processed = strip_br_tags(&processed);

        // Strip HTML tags (e.g. <i>, </i>, <b>, </b>)
        processed = strip_html_tags(&processed);

        // Convert edge labels: -- text --> to -->|text|
        processed = convert_edge_labels(&processed);

        result.push_str(&processed);
    }

    result
}

/// Replace `<br/>`, `<br>`, `<br />` (case-insensitive) with a space.
fn strip_br_tags(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if bytes[i] == b'<' {
            // Try to match <br/>, <br>, <br /> (case-insensitive)
            if let Some(end) = match_br_tag(line, i) {
                result.push(' ');
                i = end;
                continue;
            }
        }
        result.push(line[i..].chars().next().unwrap_or(' '));
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }

    result
}

/// If `line[start..]` begins with a `<br>` variant, return the index past the closing `>`.
fn match_br_tag(line: &str, start: usize) -> Option<usize> {
    let rest = &line[start..];
    let lower = rest.to_ascii_lowercase();
    for pat in &["<br/>", "<br>", "<br />"] {
        if lower.starts_with(pat) {
            return Some(start + pat.len());
        }
    }
    None
}

/// Strip simple HTML tags like `<i>`, `</i>`, `<b>`, `</b>`, `<em>`, `</em>`, etc.
fn strip_html_tags(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    let mut chars = line.chars();

    while let Some(ch) = chars.next() {
        if ch == '<' {
            // Peek ahead to see if this looks like a simple HTML tag
            let mut tag = String::new();
            let mut found_close = false;
            for inner in chars.by_ref() {
                if inner == '>' {
                    found_close = true;
                    break;
                }
                tag.push(inner);
            }
            if found_close && is_simple_html_tag(&tag) {
                // Skip the tag entirely
            } else {
                // Not a recognized tag, keep it
                result.push('<');
                result.push_str(&tag);
                if found_close {
                    result.push('>');
                }
            }
        } else {
            result.push(ch);
        }
    }

    result
}

/// Check if a tag body (without `<` `>`) is a simple formatting HTML tag.
fn is_simple_html_tag(tag: &str) -> bool {
    let tag = tag.trim();
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    let tag = tag.to_ascii_lowercase();
    matches!(
        tag.as_str(),
        "i" | "b" | "em" | "strong" | "u" | "s" | "sub" | "sup" | "small"
    )
}

/// Convert `-- "text" -->` and `-- text -->` edge labels to `-->|text|`.
/// Also handles `-.->`, `==>`, and unquoted variants.
fn convert_edge_labels(line: &str) -> String {
    // Pattern: `-- text -->` or `-- text ---` or `-- text -.->` or `-- text ==>`
    // We scan for ` -- ` then find the next arrow.
    let mut result = String::with_capacity(line.len());
    let mut rest: &str = line;

    while let Some(dash_pos) = rest.find(" -- ") {
        // Look for the arrow after the label text
        let after_dashes = &rest[dash_pos + 4..];
        if let Some((label, arrow, arrow_end)) = find_edge_arrow(after_dashes) {
            // Emit everything before the ` -- `
            result.push_str(&rest[..dash_pos]);
            // Emit ` arrow|label|`
            result.push(' ');
            result.push_str(arrow);
            result.push('|');
            result.push_str(label.trim());
            result.push('|');
            rest = &after_dashes[arrow_end..];
        } else {
            // No arrow found, keep as-is up to past ` -- `
            result.push_str(&rest[..dash_pos + 4]);
            rest = &rest[dash_pos + 4..];
        }
    }
    result.push_str(rest);

    result
}

/// Find the arrow at the end of an edge label.
/// Input is the text after ` -- `, e.g. `"Yes" --> B[End]` or `Yes --> B`.
/// Returns `(label_text, arrow, end_index_in_input)`.
fn find_edge_arrow(s: &str) -> Option<(&str, &str, usize)> {
    // Try each arrow pattern — longest first to avoid prefix conflicts
    for arrow in &[" -->", " --->", " -.->", " ==>"] {
        if let Some(pos) = s.find(arrow) {
            let label = &s[..pos];
            return Some((label, arrow.trim_start(), pos + arrow.len()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_simple_flowchart() {
        let source = "graph TD;\n    A-->B;";
        let result = render_mermaid(source, 80);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_invalid_mermaid_returns_none() {
        let source = "this is not valid mermaid syntax at all !!!@@@";
        let result = render_mermaid(source, 80);
        assert!(result.is_none(), "invalid mermaid should return None");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_width_truncation() {
        let source = "graph LR;\n    A-->B;\n    B-->C;\n    C-->D;\n    D-->E;";
        let width = 40;
        let result = render_mermaid(source, width);
        if let Some(lines) = result {
            for line in &lines {
                assert!(
                    line.display_width <= width,
                    "line display_width {} exceeds max {}",
                    line.display_width,
                    width
                );
            }
        }
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_sanitize_strips_control_chars() {
        assert_eq!(sanitize_control_chars("hello\x1bworld"), "helloworld");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_sanitize_preserves_normal_text() {
        let clean = "normal box ┌─┐";
        assert_eq!(sanitize_control_chars(clean), clean);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_truncate_to_width_ascii() {
        assert_eq!(truncate_to_width("hello world", 5), "hello");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_truncate_to_width_unicode() {
        // Box-drawing chars are 1 column wide
        assert_eq!(truncate_to_width("┌──┐", 3), "┌──");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_truncate_to_width_cjk() {
        // CJK chars are 2 columns wide
        assert_eq!(truncate_to_width("你好世界", 4), "你好");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_figurehead_panic_returns_none() {
        // figurehead panics on certain sequence diagrams due to a slice
        // index bug in its layout code. Verify we catch it gracefully.
        let source = "sequenceDiagram\n    A->>B: x\n    B-->>A: y\n    A->>B: z\n    B-->>A: w";
        // Should not panic — returns Some or None depending on figurehead behavior
        let _result = render_mermaid(source, 20);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_arrow_flow_basic() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let result = render_arrow_flow(source, 80);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_arrow_flow_not_detected() {
        let source = "just some\nplain text\nno arrows here";
        assert!(render_arrow_flow(source, 80).is_none());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_arrow_flow_width_respected() {
        let source = "Title\n-> step1\n-> step2\n-> step3";
        let width = 40;
        let result = render_arrow_flow(source, width);
        if let Some(lines) = result {
            for line in &lines {
                assert!(
                    line.display_width <= width,
                    "line '{}' display_width {} exceeds {}",
                    line.plain_text(),
                    line.display_width,
                    width
                );
            }
        }
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_arrow_flow_last_box_no_connector() {
        let source = "Title\n-> step1\n-> step2\n-> last";
        let result = render_arrow_flow(source, 80);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_arrow_flow_firebase_example() {
        let source = "Firebase Auth (signIn/signUp)\n    \u{2192} getIdToken()\n    \u{2192} Bearer token in prepareHeaders\n    \u{2192} API calls to app-api.example.com\n    \u{2192} baseQueryWithReauth handles token refresh";
        let result = render_arrow_flow(source, 80);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_strip_br_from_messages() {
        let source = "sequenceDiagram\n    A->>B: hello<br/>world\n    B-->>A: foo<br>bar<BR/>baz";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert!(cleaned.contains("hello world"));
        assert!(cleaned.contains("foo bar baz"));
        assert!(notes.is_empty());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_extract_note_over() {
        let source =
            "sequenceDiagram\n    A->>B: msg1\n    Note over A: note text\n    B-->>A: msg2";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert!(!cleaned.contains("Note over"));
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].participant, "A");
        assert_eq!(notes[0].lines, vec!["note text"]);
        assert_eq!(notes[0].after_message_index, 0);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_extract_note_with_br() {
        let source = "sequenceDiagram\n    A->>B: msg\n    Note over B: line1<br/>line2<br/>line3";
        let (_, notes) = preprocess_mermaid(source);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].lines, vec!["line1", "line2", "line3"]);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_note_left_right_stripped_not_injected() {
        let source = "sequenceDiagram\n    A->>B: msg\n    Note left of A: ignored\n    Note right of B: also ignored";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert!(!cleaned.contains("Note left"));
        assert!(!cleaned.contains("Note right"));
        assert!(notes.is_empty());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_note_over_multi_participant_stripped() {
        let source = "sequenceDiagram\n    A->>B: msg\n    Note over A,B: spanning note";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert!(!cleaned.contains("Note over"));
        assert!(notes.is_empty());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_non_sequence_passthrough() {
        let source = "graph TD;\n    A-->B;";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert_eq!(cleaned, source);
        assert!(notes.is_empty());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_message_count_after_preprocess() {
        let source =
            "sequenceDiagram\n    A->>B: m1\n    Note over A: note\n    B-->>A: m2\n    A->>B: m3";
        let (cleaned, _) = preprocess_mermaid(source);
        let msg_count = cleaned
            .lines()
            .filter(|l| l.contains("->>") || l.contains("-->>"))
            .count();
        assert_eq!(msg_count, 3);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_inject_notes_basic() {
        let rendered = "┌──────┐    ┌─────┐\n│ Alice │    │ Bob │\n└──────┘    └─────┘\n    │───Hello───▶\n    │           │\n    ◀╌╌╌╌Hi╌╌╌╌╌│\n    │           │";
        let notes = vec![NoteInfo {
            participant: "Alice".to_owned(),
            lines: vec!["thinking".to_owned()],
            after_message_index: 0,
        }];
        let result = inject_notes(rendered, &notes, 2);
        assert!(result.is_some());
        let output = result.unwrap();
        assert!(output.contains("thinking"), "note text should be injected");
        assert!(output.contains('┌'), "note should have box border");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_inject_notes_skipped_on_count_mismatch() {
        let rendered = "┌──────┐\n│ Alice │\n└──────┘\n    │───Hello───▶";
        let notes = vec![NoteInfo {
            participant: "Alice".to_owned(),
            lines: vec!["note".to_owned()],
            after_message_index: 0,
        }];
        let result = inject_notes(rendered, &notes, 3);
        assert!(result.is_none(), "should skip injection on count mismatch");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_inject_notes_empty_notes() {
        let rendered = "some output";
        let result = inject_notes(rendered, &[], 0);
        assert!(result.is_none());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_mermaid_with_notes_and_br() {
        let source = "sequenceDiagram\n    participant A\n    participant B\n    A->>B: hello<br/>world\n    Note over A: thinking<br/>hard\n    B-->>A: reply";
        let result = render_mermaid(source, 120);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_mermaid_br_stripped_from_messages() {
        let source = "sequenceDiagram\n    A->>B: first<br/>second\n    B-->>A: third<br/>fourth\n    A->>B: fifth";
        let result = render_mermaid(source, 120);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_inject_notes_multiline_note() {
        let rendered = "┌──────┐    ┌─────┐\n│ Alice │    │ Bob │\n└──────┘    └─────┘\n    │───Hello───▶\n    │           │";
        let notes = vec![NoteInfo {
            participant: "Alice".to_owned(),
            lines: vec!["line1".to_owned(), "line2".to_owned(), "line3".to_owned()],
            after_message_index: 0,
        }];
        let result = inject_notes(rendered, &notes, 1);
        assert!(result.is_some());
        let output = result.unwrap();
        assert!(output.contains("line1"));
        assert!(output.contains("line2"));
        assert!(output.contains("line3"));
    }

    #[cfg(feature = "ascii")]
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
        let result = render_mermaid(source, 120);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_firebase_arrow_flow() {
        let source = "Firebase Auth (signIn/signUp)\n    → getIdToken()\n    → Bearer token in prepareHeaders\n    → API calls to app-api.example.com\n    → baseQueryWithReauth handles token refresh";
        let result = render_arrow_flow(source, 80);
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
    fn test_arrow_flow_to_mermaid_basic() {
        let steps = vec![
            "SEPA Payment Flow".to_owned(),
            "Validate IBAN".to_owned(),
            "Check Balance".to_owned(),
            "Submit Transfer".to_owned(),
        ];
        let result = arrow_flow_to_mermaid(&steps);
        assert!(result.contains("flowchart TD"));
        assert!(result.contains("N0[\"SEPA Payment Flow\"]"));
        assert!(result.contains("N1[\"Validate IBAN\"]"));
        assert!(result.contains("N0 --> N1"));
        assert!(result.contains("N2 --> N3"));
    }

    #[test]
    fn test_arrow_flow_to_mermaid_escapes_quotes() {
        let steps = vec![
            "Title".to_owned(),
            "Step with \"quotes\"".to_owned(),
            "Another step".to_owned(),
            "Final".to_owned(),
        ];
        let result = arrow_flow_to_mermaid(&steps);
        assert!(
            !result.contains("\"quotes\""),
            "double quotes inside labels must be escaped"
        );
        assert!(result.contains("#quot;"));
    }

    #[test]
    fn test_arrow_flow_to_mermaid_empty() {
        let steps: Vec<String> = vec![];
        let result = arrow_flow_to_mermaid(&steps);
        assert!(result.contains("flowchart TD"));
        assert!(!result.contains("-->"));
    }

    #[test]
    fn test_arrow_flow_to_mermaid_single() {
        let steps = vec!["Only Title".to_owned()];
        let result = arrow_flow_to_mermaid(&steps);
        assert!(result.contains("N0[\"Only Title\"]"));
        assert!(!result.contains("-->"));
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_class_diagram() {
        let source = "classDiagram\n    Animal <|-- Duck\n    Animal <|-- Fish\n    Animal : +int age\n    Animal : +String gender\n    Duck : +String beakColor\n    Duck : +swim()";
        let result = render_mermaid(source, 80);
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

    #[cfg(feature = "ascii")]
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_class_diagram_ignores_non_class() {
        let source = "sequenceDiagram\n    A->>B: hello";
        assert_eq!(preprocess_class_diagram(source), source);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_class_diagram_no_shorthand() {
        let source = "classDiagram\n    Animal <|-- Duck\n    Animal <|-- Fish";
        assert_eq!(preprocess_class_diagram(source), source);
    }

    #[cfg(feature = "ascii")]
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_class_diagram_shorthand_only_class() {
        let source = "classDiagram\n    Foo : +bar()\n    Foo : +baz: string";
        let result = preprocess_class_diagram(source);
        assert!(result.contains("class Foo {"));
        assert!(result.contains("+bar()"));
        assert!(result.contains("+baz: string"));
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_flowchart_strips_quotes() {
        let source = "flowchart TD\n    A[\"Stripe API response\"] --> B[\"lpms.json processing\"]";
        let result = preprocess_flowchart(source);
        assert!(result.contains("A[Stripe API response]"));
        assert!(result.contains("B[lpms.json processing]"));
        assert!(!result.contains('"'));
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_flowchart_replaces_newline_literal() {
        let source = "flowchart TD\n    A[\"line1\\nline2\\nline3\"]";
        let result = preprocess_flowchart(source);
        assert!(result.contains("A[line1 line2 line3]"));
        assert!(!result.contains("\\n"));
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_flowchart_strips_style_directives() {
        let source = "flowchart TD\n    A[Start] --> B[End]\n    style A fill:#ff9900,color:#000\n    classDef highlight fill:#cc3300\n    linkStyle 0 stroke:#ff3\n    class B highlight";
        let result = preprocess_flowchart(source);
        assert!(result.contains("A[Start] --> B[End]"));
        assert!(!result.contains("style A"));
        assert!(!result.contains("classDef"));
        assert!(!result.contains("linkStyle"));
        assert!(!result.contains("class B"));
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_flowchart_passthrough_no_quotes() {
        let source = "flowchart TD\n    A[Start] --> B[End]";
        let result = preprocess_flowchart(source);
        assert_eq!(result, source);
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_self_message_to_note() {
        let source = "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>User: Select SEPA\n    User->>Webapp: confirmPayment";
        let (cleaned, notes) = preprocess_mermaid(source);
        // Self-message should be converted to Note over
        assert!(!cleaned.contains("User->>User"));
        // The real message should remain
        assert!(cleaned.contains("User->>Webapp: confirmPayment"));
        // Should have extracted a note from the converted self-message
        assert!(!notes.is_empty());
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_flowchart_with_quoted_labels() {
        let source = "flowchart TD\n    A[\"Start here\"] --> B[\"End here\"]";
        let result = render_mermaid(source, 80);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_render_sequence_with_self_messages() {
        let source = "sequenceDiagram\n    participant User\n    participant Webapp\n    User->>User: Select SEPA\n    User->>Webapp: confirmPayment\n    Webapp-->>User: result";
        let result = render_mermaid(source, 120);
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

    #[cfg(feature = "ascii")]
    #[test]
    fn test_preprocess_flowchart_dispatches() {
        let source = "flowchart TD\n    A[\"label\"] --> B[\"other\"]";
        let (cleaned, notes) = preprocess_mermaid(source);
        assert!(notes.is_empty());
        assert!(cleaned.contains("A[label]"));
        assert!(!cleaned.contains('"'));
    }
}
