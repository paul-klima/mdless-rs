use crate::highlight::Highlighter;
use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crate::table::{Alignment, TableState};
use crate::wrap;
use crossterm::style::Color;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Render markdown text into styled, wrapped lines for the given terminal width.
pub fn render(markdown: &str, width: usize) -> Vec<StyledLine> {
    let mut renderer = Renderer::new(width);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let parser = Parser::new_ext(markdown, options);

    for event in parser {
        renderer.process_event(event);
    }

    renderer.finish()
}

#[derive(Debug, Clone)]
enum BlockContext {
    Paragraph,
    Heading,
    BlockQuote,
    List {
        ordered: bool,
        counter: u64,
        indent: usize,
    },
    CodeBlock,
    Table,
}

struct Renderer {
    width: usize,
    lines: Vec<StyledLine>,
    style_stack: Vec<SpanStyle>,
    block_stack: Vec<BlockContext>,
    current_spans: Vec<StyledSpan>,
    highlighter: Highlighter,
    code_buffer: String,
    code_lang: String,
    in_code_block: bool,
    // Table state
    table_state: Option<TableState>,
    table_cell_spans: Vec<StyledSpan>,
    in_table_head: bool,
    table_cell_count: usize,
    // Footnotes
    footnotes: Vec<(String, Vec<StyledLine>)>,
    in_footnote: bool,
    footnote_label: String,
    footnote_spans: Vec<StyledSpan>,
    // Task list
    task_list_marker: Option<bool>,
    // Link URL tracking
    link_url: Option<String>,
}

impl Renderer {
    fn new(width: usize) -> Self {
        Self {
            width,
            lines: Vec::new(),
            style_stack: Vec::new(),
            block_stack: Vec::new(),
            current_spans: Vec::new(),
            highlighter: Highlighter::new(),
            code_buffer: String::new(),
            code_lang: String::new(),
            in_code_block: false,
            table_state: None,
            table_cell_spans: Vec::new(),
            in_table_head: false,
            table_cell_count: 0,
            footnotes: Vec::new(),
            in_footnote: false,
            footnote_label: String::new(),
            footnote_spans: Vec::new(),
            task_list_marker: None,
            link_url: None,
        }
    }

    fn current_style(&self) -> SpanStyle {
        let mut style = SpanStyle::default();
        for s in &self.style_stack {
            style = s.merge_over(&style);
        }
        style
    }

    fn block_indent(&self) -> usize {
        let mut indent = 0;
        for ctx in &self.block_stack {
            if let BlockContext::List { indent: i, .. } = ctx {
                indent += i;
            }
        }
        indent
    }

    fn blockquote_depth(&self) -> usize {
        self.block_stack
            .iter()
            .filter(|b| matches!(b, BlockContext::BlockQuote))
            .count()
    }

    fn content_width(&self) -> usize {
        self.width
            .saturating_sub(self.block_indent() + self.blockquote_depth() * 2)
    }

    fn blockquote_gutter_span() -> StyledSpan {
        StyledSpan::new(
            "│ ",
            SpanStyle {
                fg: Some(Color::DarkGrey),
                ..Default::default()
            },
        )
    }

    fn push_text(&mut self, text: &str) {
        if self.in_code_block {
            self.code_buffer.push_str(text);
            return;
        }

        if self.table_state.is_some() {
            self.table_cell_spans
                .push(StyledSpan::new(text, self.current_style()));
            return;
        }

        if self.in_footnote {
            self.footnote_spans
                .push(StyledSpan::new(text, self.current_style()));
            return;
        }

        self.current_spans
            .push(StyledSpan::new(text, self.current_style()));
    }

    fn flush_line(&mut self) {
        if self.current_spans.is_empty() {
            return;
        }

        let indent = self.block_indent();
        let bq_depth = self.blockquote_depth();
        let spans = std::mem::take(&mut self.current_spans);

        let usable_width = self.content_width();
        let wrapped = wrap::word_wrap(&spans, usable_width.max(10), 0, 0);

        for line in wrapped {
            let mut prefixed_spans = Vec::new();

            // Add blockquote gutters
            for _ in 0..bq_depth {
                prefixed_spans.push(Self::blockquote_gutter_span());
            }

            // Add indentation (for lists etc.)
            if indent > 0 {
                prefixed_spans.push(StyledSpan::new(" ".repeat(indent), SpanStyle::default()));
            }

            prefixed_spans.extend(line.spans);
            self.lines.push(StyledLine::new(prefixed_spans));
        }
    }

    fn push_blank_line(&mut self) {
        let bq_depth = self.blockquote_depth();
        if bq_depth > 0 {
            let spans: Vec<_> = (0..bq_depth)
                .map(|_| Self::blockquote_gutter_span())
                .collect();
            self.lines.push(StyledLine::new(spans));
        } else {
            self.lines.push(StyledLine::empty());
        }
    }

    fn push_prefixed_line(&mut self, spans: Vec<StyledSpan>) {
        let bq_depth = self.blockquote_depth();
        let indent = self.block_indent();

        let mut prefixed: Vec<_> = (0..bq_depth)
            .map(|_| Self::blockquote_gutter_span())
            .collect();
        if indent > 0 {
            prefixed.push(StyledSpan::new(" ".repeat(indent), SpanStyle::default()));
        }
        prefixed.extend(spans);
        self.lines.push(StyledLine::new(prefixed));
    }

    fn process_event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => self.push_text(&sanitize_control_chars(&text)),
            Event::Code(code) => {
                let code = sanitize_control_chars(&code);
                let style = SpanStyle {
                    fg: Some(Color::Yellow),
                    ..Default::default()
                };
                if self.table_state.is_some() {
                    self.table_cell_spans
                        .push(StyledSpan::new(format!("`{code}`"), style));
                } else if self.in_footnote {
                    self.footnote_spans
                        .push(StyledSpan::new(format!("`{code}`"), style));
                } else {
                    self.current_spans
                        .push(StyledSpan::new(format!("`{code}`"), style));
                }
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => {
                self.flush_line();
            }
            Event::Rule => {
                self.flush_line();
                let hr = "─".repeat(self.content_width());
                self.push_prefixed_line(vec![StyledSpan::new(
                    hr,
                    SpanStyle {
                        fg: Some(Color::DarkGrey),
                        dim: true,
                        ..Default::default()
                    },
                )]);
                self.push_blank_line();
            }
            Event::TaskListMarker(checked) => {
                self.task_list_marker = Some(checked);
            }
            Event::FootnoteReference(label) => {
                let label = sanitize_control_chars(&label);
                self.current_spans.push(StyledSpan::new(
                    format!("[^{label}]"),
                    SpanStyle {
                        fg: Some(Color::Cyan),
                        ..Default::default()
                    },
                ));
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_lines, clippy::option_if_let_else)]
    fn start_tag(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                self.block_stack.push(BlockContext::Paragraph);
            }
            Tag::Heading { level, .. } => {
                self.block_stack.push(BlockContext::Heading);
                let style = heading_style(level);
                self.style_stack.push(style);
            }
            Tag::BlockQuote(_) => {
                self.block_stack.push(BlockContext::BlockQuote);
            }
            Tag::List(start) => {
                let ordered = start.is_some();
                let counter = start.unwrap_or(0);
                let depth = self
                    .block_stack
                    .iter()
                    .filter(|b| matches!(b, BlockContext::List { .. }))
                    .count();
                let indent = if depth == 0 { 0 } else { 2 };
                self.block_stack.push(BlockContext::List {
                    ordered,
                    counter,
                    indent,
                });
            }
            Tag::Item => {
                self.flush_line();
                // Get list context
                let (ordered, counter) = self
                    .block_stack
                    .iter()
                    .rev()
                    .find_map(|b| match b {
                        BlockContext::List {
                            ordered, counter, ..
                        } => Some((*ordered, *counter)),
                        _ => None,
                    })
                    .unwrap_or((false, 0));

                let bullet = if let Some(checked) = self.task_list_marker.take() {
                    if checked {
                        "[x] ".to_owned()
                    } else {
                        "[ ] ".to_owned()
                    }
                } else if ordered {
                    format!("{counter}. ")
                } else {
                    "• ".to_owned()
                };

                let bullet_style = SpanStyle {
                    fg: Some(Color::Cyan),
                    bold: true,
                    ..Default::default()
                };
                self.current_spans
                    .push(StyledSpan::new(bullet, bullet_style));

                // Increment counter
                for ctx in self.block_stack.iter_mut().rev() {
                    if let BlockContext::List { counter, .. } = ctx {
                        *counter += 1;
                        break;
                    }
                }
            }
            Tag::CodeBlock(kind) => {
                self.in_code_block = true;
                self.code_buffer.clear();
                let lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) => lang.to_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                self.code_lang.clone_from(&lang);
                self.block_stack.push(BlockContext::CodeBlock);
            }
            Tag::Emphasis => {
                self.style_stack.push(SpanStyle {
                    italic: true,
                    ..Default::default()
                });
            }
            Tag::Strong => {
                self.style_stack.push(SpanStyle {
                    bold: true,
                    ..Default::default()
                });
            }
            Tag::Strikethrough => {
                self.style_stack.push(SpanStyle {
                    strikethrough: true,
                    ..Default::default()
                });
            }
            Tag::Link { dest_url, .. } => {
                self.style_stack.push(SpanStyle {
                    fg: Some(Color::Blue),
                    underline: true,
                    ..Default::default()
                });
                self.link_url = Some(sanitize_control_chars(&dest_url));
            }
            Tag::Image { dest_url, .. } => {
                self.current_spans.push(StyledSpan::new(
                    "[img: ",
                    SpanStyle {
                        fg: Some(Color::Magenta),
                        ..Default::default()
                    },
                ));
                self.link_url = Some(sanitize_control_chars(&dest_url));
            }
            Tag::Table(alignments) => {
                self.flush_line();
                let aligns: Vec<Alignment> = alignments.into_iter().map(Alignment::from).collect();
                self.table_state = Some(TableState::new(aligns));
                self.block_stack.push(BlockContext::Table);
            }
            Tag::TableHead => {
                self.in_table_head = true;
                self.table_cell_count = 0;
            }
            Tag::TableRow => {
                self.table_cell_count = 0;
            }
            Tag::TableCell => {
                self.table_cell_spans.clear();
            }
            Tag::FootnoteDefinition(label) => {
                self.in_footnote = true;
                self.footnote_label = sanitize_control_chars(&label);
                self.footnote_spans.clear();
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_lines)]
    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush_line();
                self.block_stack.pop();
                self.push_blank_line();
            }
            TagEnd::Heading(level) => {
                self.flush_line();
                self.style_stack.pop();
                // Add separator for h1/h2
                match level {
                    HeadingLevel::H1 => {
                        let sep = "═".repeat(self.content_width());
                        self.push_prefixed_line(vec![StyledSpan::new(
                            sep,
                            SpanStyle {
                                fg: Some(Color::Magenta),
                                bold: true,
                                ..Default::default()
                            },
                        )]);
                    }
                    HeadingLevel::H2 => {
                        let sep = "─".repeat(self.content_width());
                        self.push_prefixed_line(vec![StyledSpan::new(
                            sep,
                            SpanStyle {
                                fg: Some(Color::Green),
                                ..Default::default()
                            },
                        )]);
                    }
                    _ => {}
                }
                self.block_stack.pop();
                self.push_blank_line();
            }
            TagEnd::BlockQuote(_) => {
                self.flush_line();
                self.block_stack.pop();
            }
            TagEnd::List(_) => {
                self.flush_line();
                self.block_stack.pop();
                // Only add blank line after top-level list
                if !self
                    .block_stack
                    .iter()
                    .any(|b| matches!(b, BlockContext::List { .. }))
                {
                    self.push_blank_line();
                }
            }
            TagEnd::Item => {
                self.flush_line();
            }
            TagEnd::CodeBlock => {
                self.in_code_block = false;
                let code = std::mem::take(&mut self.code_buffer);
                let lang = std::mem::take(&mut self.code_lang);
                self.block_stack.pop();

                let indent = self.block_indent();
                let bq_depth = self.blockquote_depth();

                // Try mermaid / arrow-flow rendering when feature is enabled
                #[cfg(feature = "ascii")]
                let diagram_lines = if lang == "mermaid" {
                    let available_width = self.content_width().saturating_sub(2);
                    crate::mermaid::render_mermaid(&code, available_width)
                } else if lang.is_empty() {
                    // Untagged code block — try arrow-flow detection
                    let available_width = self.content_width().saturating_sub(2);
                    crate::mermaid::render_arrow_flow(&code, available_width)
                } else {
                    None
                };
                // graphics feature: no ascii mermaid rendering, but arrow-flow still works
                #[cfg(all(feature = "graphics", not(feature = "ascii")))]
                let diagram_lines = if lang.is_empty() {
                    let available_width = self.content_width().saturating_sub(2);
                    crate::mermaid::render_arrow_flow(&code, available_width)
                } else {
                    None
                };
                #[cfg(not(any(feature = "ascii", feature = "graphics")))]
                let diagram_lines: Option<Vec<StyledLine>> = None;

                #[allow(clippy::unnecessary_literal_unwrap)]
                let rendered_lines =
                    diagram_lines.unwrap_or_else(|| self.highlighter.highlight_code(&code, &lang));

                for hl_line in rendered_lines {
                    let mut prefixed: Vec<_> = (0..bq_depth)
                        .map(|_| Self::blockquote_gutter_span())
                        .collect();
                    if indent > 0 {
                        prefixed.push(StyledSpan::new(" ".repeat(indent), SpanStyle::default()));
                    }
                    prefixed.push(StyledSpan::new("  ", SpanStyle::default()));
                    prefixed.extend(hl_line.spans);
                    self.lines.push(StyledLine::new(prefixed));
                }
                self.push_blank_line();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.style_stack.pop();
            }
            TagEnd::Link => {
                self.style_stack.pop();
                if let Some(url) = self.link_url.take()
                    && !url.is_empty()
                {
                    let url_span = StyledSpan::new(
                        format!(" ({url})"),
                        SpanStyle {
                            fg: Some(Color::DarkGrey),
                            dim: true,
                            ..Default::default()
                        },
                    );
                    if self.table_state.is_some() {
                        self.table_cell_spans.push(url_span);
                    } else if self.in_footnote {
                        self.footnote_spans.push(url_span);
                    } else {
                        self.current_spans.push(url_span);
                    }
                }
            }
            TagEnd::Image => {
                self.current_spans.push(StyledSpan::new(
                    "]",
                    SpanStyle {
                        fg: Some(Color::Magenta),
                        ..Default::default()
                    },
                ));
                if let Some(url) = self.link_url.take()
                    && !url.is_empty()
                {
                    self.current_spans.push(StyledSpan::new(
                        format!(" ({url})"),
                        SpanStyle {
                            fg: Some(Color::DarkGrey),
                            dim: true,
                            ..Default::default()
                        },
                    ));
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table_state.take() {
                    let table_lines = crate::table::render_table(&table, self.content_width());
                    for tl in table_lines {
                        self.push_prefixed_line(tl.spans);
                    }
                }
                self.block_stack.pop();
                self.push_blank_line();
            }
            TagEnd::TableHead => {
                self.in_table_head = false;
            }
            TagEnd::TableCell => {
                let spans = std::mem::take(&mut self.table_cell_spans);
                if let Some(ref mut table) = self.table_state {
                    if self.in_table_head {
                        table.header.push(spans);
                    } else {
                        if self.table_cell_count == 0 {
                            table.rows.push(Vec::new());
                        }
                        if let Some(row) = table.rows.last_mut() {
                            row.push(spans);
                        }
                    }
                    self.table_cell_count += 1;
                }
            }
            TagEnd::FootnoteDefinition => {
                self.in_footnote = false;
                let label = std::mem::take(&mut self.footnote_label);
                let spans = std::mem::take(&mut self.footnote_spans);
                // Render footnote content
                let mut fn_lines = Vec::new();
                let fn_label_style = SpanStyle {
                    fg: Some(Color::Cyan),
                    bold: true,
                    ..Default::default()
                };
                let fn_number = self.footnotes.len() + 1;
                let mut first_line_spans =
                    vec![StyledSpan::new(format!("[{fn_number}] "), fn_label_style)];
                first_line_spans.extend(spans);
                fn_lines.push(StyledLine::new(first_line_spans));
                self.footnotes.push((label, fn_lines));
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<StyledLine> {
        self.flush_line();

        // Append footnotes at the end
        if !self.footnotes.is_empty() {
            self.lines.push(StyledLine::empty());
            let sep = "─".repeat(20.min(self.width));
            self.lines.push(StyledLine::new(vec![StyledSpan::new(
                sep,
                SpanStyle {
                    fg: Some(Color::DarkGrey),
                    dim: true,
                    ..Default::default()
                },
            )]));

            for (i, (_label, fn_lines)) in
                std::mem::take(&mut self.footnotes).into_iter().enumerate()
            {
                if i > 0 {
                    self.lines.push(StyledLine::empty());
                }
                for line in fn_lines {
                    self.lines.push(line);
                }
            }
            self.lines.push(StyledLine::empty());
        }

        // Remove trailing empty lines (but keep at least one line)
        while self.lines.len() > 1 && self.lines.last().is_some_and(|l| l.spans.is_empty()) {
            self.lines.pop();
        }

        if self.lines.is_empty() {
            self.lines.push(StyledLine::empty());
        }

        self.lines
    }
}

/// Strip terminal-unsafe control characters from text.
/// Preserves TAB (0x09), LF (0x0A), CR (0x0D). Removes ESC, BEL, and all
/// other C0/C1 control codes that could be used for terminal escape injection.
pub fn sanitize_control_chars(text: &str) -> String {
    if text
        .bytes()
        .all(|b| b >= 0x20 || b == b'\t' || b == b'\n' || b == b'\r')
    {
        return text.to_owned();
    }
    text.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n' || c == '\r')
        .collect()
}

fn heading_style(level: HeadingLevel) -> SpanStyle {
    let (fg, bold) = match level {
        HeadingLevel::H1 => (Color::Magenta, true),
        HeadingLevel::H2 => (Color::Green, true),
        HeadingLevel::H3 => (Color::Cyan, true),
        HeadingLevel::H4 => (Color::Blue, true),
        HeadingLevel::H5 => (Color::Yellow, true),
        HeadingLevel::H6 => (Color::Red, true),
    };
    SpanStyle {
        fg: Some(fg),
        bold,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_paragraph() {
        let lines = render("Hello world", 80);
        assert!(!lines.is_empty());
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Hello world"));
    }

    #[test]
    fn test_heading() {
        let lines = render("# Title", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Title"));
        // H1 should have separator
        assert!(lines.iter().any(|l| l.plain_text().contains('═')));
    }

    #[test]
    fn test_bold_italic() {
        let lines = render("**bold** and *italic*", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("bold"));
        assert!(text.contains("italic"));
    }

    #[test]
    fn test_code_block() {
        let lines = render("```rust\nfn main() {}\n```", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("fn main()"));
    }

    #[test]
    fn test_list() {
        let lines = render("- item 1\n- item 2", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("item 1"));
        assert!(text.contains("item 2"));
    }

    #[test]
    fn test_blockquote() {
        let lines = render("> quoted text", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("quoted text"));
        // Should have blockquote gutter
        assert!(lines.iter().any(|l| l.plain_text().contains('│')));
    }

    #[test]
    fn test_table() {
        let md = "| A | B |\n|---|---|\n| 1 | 2 |";
        let lines = render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("A"));
        assert!(text.contains("1"));
        // Should have box drawing chars
        assert!(text.contains("┌"));
    }

    #[test]
    fn test_horizontal_rule() {
        let lines = render("---", 80);
        assert!(lines.iter().any(|l| l.plain_text().contains('─')));
    }

    #[test]
    fn test_nested_blockquotes() {
        let lines = render("> > nested", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("nested"));
        // Should have two blockquote gutters
        assert!(
            lines
                .iter()
                .any(|l| l.plain_text().matches('│').count() >= 2)
        );
    }

    #[test]
    fn test_ordered_list() {
        let lines = render("1. first\n2. second", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("1."));
        assert!(text.contains("2."));
    }

    #[test]
    fn test_inline_code() {
        let lines = render("use `code` here", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("`code`"));
    }

    #[test]
    fn test_link_rendering() {
        let lines = render("[text](http://example.com)", 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("text"));
        assert!(text.contains("example.com"));
    }

    #[test]
    fn test_narrow_width() {
        let lines = render("# Hello World\n\nSome text here", 20);
        assert!(!lines.is_empty());
    }

    #[test]
    fn test_empty_input() {
        let lines = render("", 80);
        assert!(!lines.is_empty());
    }

    #[test]
    fn test_sanitize_strips_esc() {
        assert_eq!(
            sanitize_control_chars("hello\x1b]0;PWN\x07world"),
            "hello]0;PWNworld"
        );
    }

    #[test]
    fn test_sanitize_preserves_whitespace() {
        assert_eq!(sanitize_control_chars("a\tb\nc\rd"), "a\tb\nc\rd");
    }

    #[test]
    fn test_sanitize_fast_path() {
        let clean = "normal text";
        // Fast path: no allocation needed
        assert_eq!(sanitize_control_chars(clean), clean);
    }

    #[test]
    fn test_escape_injection_in_text() {
        let md = "before\x1b]0;PWNED\x07after";
        let lines = render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
        assert!(text.contains("]0;PWNED"));
    }

    #[test]
    fn test_escape_injection_in_code_block() {
        let md = "```\n\x1b]0;PWNED\x07\n```";
        let lines = render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
    }

    #[test]
    fn test_escape_injection_in_link_url() {
        let md = "[click](http://example.com\x1b]0;PWNED\x07)";
        let lines = render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
    }

    #[cfg(any(feature = "ascii", feature = "graphics"))]
    #[test]
    fn test_mermaid_code_block_renders_diagram() {
        let md = "```mermaid\ngraph TD;\n    A-->B;\n```\n";
        let lines = super::render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        // Should contain the "mermaid" label
        assert!(
            text.contains("mermaid"),
            "output should contain mermaid label"
        );
        // Rendered output should contain box-drawing characters (from figurehead),
        // not the raw source. If this fails, figurehead couldn't render the input.
        let has_box_drawing = text
            .chars()
            .any(|c| matches!(c, '┌'..='┘' | '─' | '│' | '├' | '┤' | '┬' | '┴' | '┼'));
        assert!(
            has_box_drawing,
            "rendered diagram should contain box-drawing characters"
        );
    }

    #[test]
    fn test_mermaid_code_block_without_feature_renders_as_code() {
        let md = "```mermaid\ngraph TD;\n    A-->B;\n```\n";
        let lines = super::render(md, 80);
        assert!(
            !lines.is_empty(),
            "mermaid code block should produce output"
        );
    }

    #[cfg(any(feature = "ascii", feature = "graphics"))]
    #[test]
    fn test_arrow_flow_renders_as_boxes() {
        let md =
            "```\nFirebase Auth\n    → getIdToken()\n    → Bearer token\n    → API calls\n```\n";
        let lines = super::render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("flow"), "should have flow label");
        assert!(text.contains("Firebase Auth"), "should contain title");
        assert!(text.contains('┌'), "should contain box-drawing chars");
        assert!(text.contains('▼'), "should contain arrow connector");
    }

    #[cfg(any(feature = "ascii", feature = "graphics"))]
    #[test]
    fn test_untagged_code_not_misdetected() {
        let md =
            "```\nfn example()\n-> Result<(), Error> {\n    do_something()?;\n    Ok(())\n}\n```\n";
        let lines = super::render(md, 80);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !text.contains("flow"),
            "Rust code should not be detected as flow"
        );
    }

    #[cfg(any(feature = "ascii", feature = "graphics"))]
    #[test]
    fn test_mermaid_sequence_with_br_renders() {
        let md =
            "```mermaid\nsequenceDiagram\n    A->>B: hello<br/>world\n    B-->>A: reply\n```\n";
        let lines = super::render(md, 120);
        let text: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("mermaid"), "should have mermaid label");
        assert!(!text.contains("<br/>"), "br tags should be stripped");
    }
}
