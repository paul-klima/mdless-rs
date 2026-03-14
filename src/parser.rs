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
    Heading(HeadingLevel),
    BlockQuote(usize), // nesting depth
    List {
        ordered: bool,
        counter: u64,
        indent: usize,
    },
    CodeBlock {
        lang: String,
    },
    Table,
    FootnoteDefinition(String),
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
            match ctx {
                BlockContext::BlockQuote(_) => indent += 2,
                BlockContext::List { indent: i, .. } => indent += i,
                _ => {}
            }
        }
        indent
    }

    fn blockquote_depth(&self) -> usize {
        self.block_stack
            .iter()
            .filter(|b| matches!(b, BlockContext::BlockQuote(_)))
            .count()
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

        let usable_width = self.width.saturating_sub(indent + bq_depth * 2);
        let wrapped = wrap::word_wrap(&spans, usable_width.max(10), 0, 0);

        for line in wrapped {
            let mut prefixed_spans = Vec::new();

            // Add blockquote gutters
            for _ in 0..bq_depth {
                prefixed_spans.push(StyledSpan::new(
                    "│ ",
                    SpanStyle {
                        fg: Some(Color::DarkGrey),
                        ..Default::default()
                    },
                ));
            }

            // Add indentation (for lists etc.)
            if indent > 0 {
                prefixed_spans.push(StyledSpan::new(
                    " ".repeat(indent),
                    SpanStyle::default(),
                ));
            }

            prefixed_spans.extend(line.spans);
            self.lines.push(StyledLine::new(prefixed_spans));
        }
    }

    fn push_blank_line(&mut self) {
        let bq_depth = self.blockquote_depth();
        if bq_depth > 0 {
            let mut spans = Vec::new();
            for _ in 0..bq_depth {
                spans.push(StyledSpan::new(
                    "│ ",
                    SpanStyle {
                        fg: Some(Color::DarkGrey),
                        ..Default::default()
                    },
                ));
            }
            self.lines.push(StyledLine::new(spans));
        } else {
            self.lines.push(StyledLine::empty());
        }
    }

    fn push_prefixed_line(&mut self, spans: Vec<StyledSpan>) {
        let bq_depth = self.blockquote_depth();
        let indent = self.block_indent();

        let mut prefixed = Vec::new();
        for _ in 0..bq_depth {
            prefixed.push(StyledSpan::new(
                "│ ",
                SpanStyle {
                    fg: Some(Color::DarkGrey),
                    ..Default::default()
                },
            ));
        }
        if indent > 0 {
            prefixed.push(StyledSpan::new(
                " ".repeat(indent),
                SpanStyle::default(),
            ));
        }
        prefixed.extend(spans);
        self.lines.push(StyledLine::new(prefixed));
    }

    fn process_event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => self.push_text(&text),
            Event::Code(code) => {
                let style = SpanStyle {
                    fg: Some(Color::Yellow),
                    ..Default::default()
                };
                if self.table_state.is_some() {
                    self.table_cell_spans.push(StyledSpan::new(
                        format!("`{}`", code),
                        style,
                    ));
                } else if self.in_footnote {
                    self.footnote_spans.push(StyledSpan::new(
                        format!("`{}`", code),
                        style,
                    ));
                } else {
                    self.current_spans.push(StyledSpan::new(
                        format!("`{}`", code),
                        style,
                    ));
                }
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => {
                self.flush_line();
            }
            Event::Rule => {
                self.flush_line();
                let hr = "─".repeat(self.width.saturating_sub(self.block_indent()));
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
                self.current_spans.push(StyledSpan::new(
                    format!("[^{}]", label),
                    SpanStyle {
                        fg: Some(Color::Cyan),
                        ..Default::default()
                    },
                ));
            }
            _ => {}
        }
    }

    fn start_tag(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                self.block_stack.push(BlockContext::Paragraph);
            }
            Tag::Heading { level, .. } => {
                self.block_stack.push(BlockContext::Heading(level));
                let style = heading_style(level);
                self.style_stack.push(style);
            }
            Tag::BlockQuote(_) => {
                let depth = self.blockquote_depth() + 1;
                self.block_stack.push(BlockContext::BlockQuote(depth));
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
                        "[x] ".to_string()
                    } else {
                        "[ ] ".to_string()
                    }
                } else if ordered {
                    format!("{}. ", counter)
                } else {
                    "• ".to_string()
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
                self.code_lang = lang.clone();
                self.block_stack.push(BlockContext::CodeBlock { lang });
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
                // Store URL for end tag - use a simple approach
                // We'll handle it in End tag by peeking at the tag
                let _ = dest_url;
            }
            Tag::Image { dest_url, .. } => {
                self.current_spans.push(StyledSpan::new(
                    "[img: ",
                    SpanStyle {
                        fg: Some(Color::Magenta),
                        ..Default::default()
                    },
                ));
                let _ = dest_url;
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
                self.footnote_label = label.to_string();
                self.footnote_spans.clear();
            }
            _ => {}
        }
    }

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
                        let sep = "═".repeat(self.width.saturating_sub(self.block_indent()));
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
                        let sep = "─".repeat(self.width.saturating_sub(self.block_indent()));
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

                let highlighted = self.highlighter.highlight_code(&code, &lang);
                let indent = self.block_indent();
                let bq_depth = self.blockquote_depth();

                for hl_line in highlighted {
                    let mut prefixed = Vec::new();
                    for _ in 0..bq_depth {
                        prefixed.push(StyledSpan::new(
                            "│ ",
                            SpanStyle {
                                fg: Some(Color::DarkGrey),
                                ..Default::default()
                            },
                        ));
                    }
                    if indent > 0 {
                        prefixed.push(StyledSpan::new(
                            " ".repeat(indent),
                            SpanStyle::default(),
                        ));
                    }
                    prefixed.push(StyledSpan::new(
                        "  ",
                        SpanStyle::default(),
                    ));
                    prefixed.extend(hl_line.spans);
                    self.lines.push(StyledLine::new(prefixed));
                }
                self.push_blank_line();
            }
            TagEnd::Emphasis => {
                self.style_stack.pop();
            }
            TagEnd::Strong => {
                self.style_stack.pop();
            }
            TagEnd::Strikethrough => {
                self.style_stack.pop();
            }
            TagEnd::Link => {
                self.style_stack.pop();
            }
            TagEnd::Image => {
                self.current_spans.push(StyledSpan::new(
                    "]",
                    SpanStyle {
                        fg: Some(Color::Magenta),
                        ..Default::default()
                    },
                ));
            }
            TagEnd::Table => {
                if let Some(table) = self.table_state.take() {
                    let table_lines =
                        crate::table::render_table(&table, self.width.saturating_sub(self.block_indent()));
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
            TagEnd::TableRow => {}
            TagEnd::TableCell => {
                let spans = std::mem::take(&mut self.table_cell_spans);
                if let Some(ref mut table) = self.table_state {
                    if self.in_table_head {
                        table.header.push(spans);
                    } else {
                        // Ensure current row exists
                        if table.rows.is_empty()
                            || self.table_cell_count == 0
                        {
                            if self.table_cell_count == 0 {
                                table.rows.push(Vec::new());
                            }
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
                let mut first_line_spans = vec![StyledSpan::new(
                    format!("[^{}]: ", label),
                    fn_label_style,
                )];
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

            for (_label, fn_lines) in std::mem::take(&mut self.footnotes) {
                for line in fn_lines {
                    self.lines.push(line);
                }
            }
            self.lines.push(StyledLine::empty());
        }

        // Remove trailing empty lines (but keep at least one line)
        while self.lines.len() > 1
            && self
                .lines
                .last()
                .map_or(false, |l| l.spans.is_empty())
        {
            self.lines.pop();
        }

        if self.lines.is_empty() {
            self.lines.push(StyledLine::empty());
        }

        self.lines
    }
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
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Hello world"));
    }

    #[test]
    fn test_heading() {
        let lines = render("# Title", 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Title"));
        // H1 should have separator
        assert!(lines.iter().any(|l| l.plain_text().contains('═')));
    }

    #[test]
    fn test_bold_italic() {
        let lines = render("**bold** and *italic*", 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("bold"));
        assert!(text.contains("italic"));
    }

    #[test]
    fn test_code_block() {
        let lines = render("```rust\nfn main() {}\n```", 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("fn main()"));
    }

    #[test]
    fn test_list() {
        let lines = render("- item 1\n- item 2", 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("item 1"));
        assert!(text.contains("item 2"));
    }

    #[test]
    fn test_blockquote() {
        let lines = render("> quoted text", 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("quoted text"));
        // Should have blockquote gutter
        assert!(lines.iter().any(|l| l.plain_text().contains('│')));
    }

    #[test]
    fn test_table() {
        let md = "| A | B |\n|---|---|\n| 1 | 2 |";
        let lines = render(md, 80);
        let text: String = lines.iter().map(|l| l.plain_text()).collect::<Vec<_>>().join("\n");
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
}
