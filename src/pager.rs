use std::io::{self, Write};

use crossterm::{
    cursor, event, execute, queue,
    style::Print,
    terminal::{self, ClearType},
};

use crate::help;
use crate::input::{self, Action, InputMode};
use crate::renderer::DiagramRenderer;
use crate::search::SearchState;
use crate::style::{Document, DocumentLine, SpanStyle, StyledLine, StyledSpan};

pub struct Pager {
    markdown: String,
    filename: Option<String>,
    no_color: bool,
    document: Document,
    scroll_offset: usize,
    viewport_height: usize,
    viewport_width: usize,
    input_mode: InputMode,
    search_state: Option<SearchState>,
    search_input: String,
    show_help: bool,
    renderer: Box<dyn DiagramRenderer>,
}

impl Pager {
    pub fn new(
        markdown: String,
        filename: Option<String>,
        no_color: bool,
        width: u16,
        height: u16,
        renderer: Box<dyn DiagramRenderer>,
    ) -> Self {
        let viewport_width = width as usize;
        let viewport_height = (height as usize).saturating_sub(1); // Reserve status bar
        let doc_lines = crate::parser::render(&markdown, viewport_width, renderer.as_ref());
        let document = Document::from_document_lines(doc_lines);

        Self {
            markdown,
            filename,
            no_color,
            document,
            scroll_offset: 0,
            viewport_height,
            viewport_width,
            input_mode: InputMode::Normal,
            search_state: None,
            search_input: String::new(),
            show_help: false,
            renderer,
        }
    }

    pub fn run(&mut self) -> anyhow::Result<()> {
        let mut stdout = io::stdout();

        // Install panic hook to restore terminal state on panic
        let original_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let mut stdout = io::stdout();
            let _ = execute!(stdout, cursor::Show, terminal::LeaveAlternateScreen);
            let _ = terminal::disable_raw_mode();
            original_hook(info);
        }));

        terminal::enable_raw_mode()?;
        execute!(stdout, terminal::EnterAlternateScreen, cursor::Hide)?;

        let result = self.event_loop(&mut stdout);

        execute!(stdout, cursor::Show, terminal::LeaveAlternateScreen)?;
        terminal::disable_raw_mode()?;

        // Remove custom panic hook; Rust re-installs the default one.
        let _ = std::panic::take_hook();

        result
    }

    #[allow(clippy::integer_division)]
    fn event_loop(&mut self, stdout: &mut io::Stdout) -> anyhow::Result<()> {
        self.draw(stdout)?;

        loop {
            let event = event::read()?;
            let action = input::map_event(&event, self.input_mode);

            match action {
                Action::Quit => {
                    if self.show_help {
                        self.show_help = false;
                    } else {
                        break;
                    }
                }
                Action::ScrollDown(n) => {
                    self.scroll_down(n);
                }
                Action::ScrollUp(n) => {
                    self.scroll_up(n);
                }
                Action::HalfPageDown => {
                    self.scroll_down(self.viewport_height / 2);
                }
                Action::HalfPageUp => {
                    self.scroll_up(self.viewport_height / 2);
                }
                Action::PageDown => {
                    self.scroll_down(self.viewport_height.saturating_sub(1));
                }
                Action::PageUp => {
                    self.scroll_up(self.viewport_height.saturating_sub(1));
                }
                Action::GoTop => {
                    self.scroll_offset = 0;
                }
                Action::GoBottom => {
                    self.scroll_offset = self.max_scroll();
                }
                Action::StartSearch => {
                    self.input_mode = InputMode::Search;
                    self.search_input.clear();
                }
                Action::SearchInput(c) => {
                    self.search_input.push(c);
                }
                Action::SearchBackspace => {
                    self.search_input.pop();
                }
                Action::SearchConfirm => {
                    self.input_mode = InputMode::Normal;
                    let query = std::mem::take(&mut self.search_input);
                    if let Some(state) = SearchState::new(query, &self.document) {
                        if let Some(m) = state.current_match() {
                            self.scroll_to_line(m.line_idx);
                        }
                        self.search_state = Some(state);
                    }
                }
                Action::SearchCancel => {
                    self.input_mode = InputMode::Normal;
                    self.search_input.clear();
                }
                Action::NextMatch => {
                    let line = self.search_state.as_mut().and_then(|s| {
                        s.next_match();
                        s.current_match().map(|m| m.line_idx)
                    });
                    if let Some(l) = line {
                        self.scroll_to_line(l);
                    }
                }
                Action::PrevMatch => {
                    let line = self.search_state.as_mut().and_then(|s| {
                        s.prev_match();
                        s.current_match().map(|m| m.line_idx)
                    });
                    if let Some(l) = line {
                        self.scroll_to_line(l);
                    }
                }
                Action::ToggleHelp => {
                    self.show_help = !self.show_help;
                }
                Action::Resize(w, h) => {
                    self.resize(w as usize, h as usize);
                }
                Action::None => continue,
            }

            self.draw(stdout)?;
        }

        Ok(())
    }

    const fn max_scroll(&self) -> usize {
        self.document
            .doc_lines
            .len()
            .saturating_sub(self.viewport_height)
    }

    fn scroll_down(&mut self, n: usize) {
        self.scroll_offset = (self.scroll_offset + n).min(self.max_scroll());
    }

    const fn scroll_up(&mut self, n: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(n);
    }

    #[allow(clippy::integer_division)]
    fn scroll_to_line(&mut self, line_idx: usize) {
        // Center the match in the viewport
        let half = self.viewport_height / 2;
        self.scroll_offset = line_idx.saturating_sub(half).min(self.max_scroll());
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn resize(&mut self, width: usize, height: usize) {
        let old_total = self.document.doc_lines.len().max(1);
        let proportion = self.scroll_offset as f64 / old_total as f64;

        self.viewport_width = width;
        self.viewport_height = height.saturating_sub(1);

        // Re-render
        let doc_lines =
            crate::parser::render(&self.markdown, self.viewport_width, self.renderer.as_ref());
        self.document = Document::from_document_lines(doc_lines);

        // Restore proportional scroll position
        let new_total = self.document.doc_lines.len().max(1);
        self.scroll_offset = ((proportion * new_total as f64) as usize).min(self.max_scroll());

        // Re-run search
        if let Some(ref state) = self.search_state {
            let query = state.query.clone();
            self.search_state = SearchState::new(query, &self.document);
        }
    }

    fn draw(&self, stdout: &mut io::Stdout) -> anyhow::Result<()> {
        queue!(
            stdout,
            terminal::Clear(ClearType::All),
            cursor::MoveTo(0, 0)
        )?;

        if self.show_help {
            self.draw_help(stdout)?;
        } else {
            self.draw_viewport(stdout)?;
        }

        self.draw_status_bar(stdout)?;
        stdout.flush()?;
        Ok(())
    }

    #[allow(clippy::cast_possible_truncation)]
    fn draw_viewport(&self, stdout: &mut io::Stdout) -> anyhow::Result<()> {
        let start = self.scroll_offset;
        let end = (start + self.viewport_height).min(self.document.doc_lines.len());

        for (row, line_idx) in (start..end).enumerate() {
            queue!(stdout, cursor::MoveTo(0, row as u16))?;
            match &self.document.doc_lines[line_idx] {
                DocumentLine::Text(line) => {
                    self.draw_line(stdout, line, line_idx)?;
                }
                DocumentLine::Image(block) => {
                    // Emit raw escape sequence bytes for the image
                    stdout.write_all(&block.raw_bytes)?;
                }
                DocumentLine::ImageContinuation => {
                    // Continuation rows are handled by the terminal protocol;
                    // nothing to render — the image occupies this space.
                }
            }
        }

        Ok(())
    }

    fn draw_line(
        &self,
        stdout: &mut io::Stdout,
        line: &StyledLine,
        line_idx: usize,
    ) -> anyhow::Result<()> {
        let search_matches = self
            .search_state
            .as_ref()
            .map(|s| s.matches_on_line(line_idx))
            .unwrap_or_default();

        if search_matches.is_empty() {
            // No search matches — render spans directly
            for span in &line.spans {
                queue!(stdout, Print(span.to_styled_content(self.no_color)))?;
            }
        } else {
            // Need to overlay search highlights
            let mut byte_pos = 0;

            for span in &line.spans {
                let span_start = byte_pos;
                let span_end = byte_pos + span.text.len();

                // Check if any search match overlaps this span
                let mut pos = span_start;
                for &(match_start, match_end, is_current) in &search_matches {
                    if match_end <= span_start || match_start >= span_end {
                        continue;
                    }

                    // Render portion before match
                    if pos < match_start && match_start < span_end {
                        let pre = &span.text[pos - span_start..match_start - span_start];
                        let s = StyledSpan::new(pre, span.style);
                        queue!(stdout, Print(s.to_styled_content(self.no_color)))?;
                        pos = match_start;
                    }

                    // Render matched portion
                    let hl_start = pos.max(match_start) - span_start;
                    let hl_end = match_end.min(span_end) - span_start;
                    if hl_start < hl_end {
                        let hl_text = &span.text[hl_start..hl_end];
                        let hl_style = if is_current {
                            span.style.with_current_search_highlight()
                        } else {
                            span.style.with_search_highlight()
                        };
                        let s = StyledSpan::new(hl_text, hl_style);
                        queue!(stdout, Print(s.to_styled_content(self.no_color)))?;
                        pos = match_end.min(span_end);
                    }
                }

                // Render remaining portion of span
                if pos < span_end {
                    let rest = &span.text[pos - span_start..];
                    let s = StyledSpan::new(rest, span.style);
                    queue!(stdout, Print(s.to_styled_content(self.no_color)))?;
                }

                byte_pos = span_end;
            }
        }

        Ok(())
    }

    #[allow(clippy::cast_possible_truncation)]
    fn draw_help(&self, stdout: &mut io::Stdout) -> anyhow::Result<()> {
        let help_lines = help::help_lines();
        let end = help_lines.len().min(self.viewport_height);

        for (row, line) in help_lines.iter().enumerate().take(end) {
            queue!(stdout, cursor::MoveTo(0, row as u16))?;
            for span in &line.spans {
                queue!(stdout, Print(span.to_styled_content(self.no_color)))?;
            }
        }

        Ok(())
    }

    #[allow(clippy::cast_possible_truncation, clippy::integer_division)]
    fn draw_status_bar(&self, stdout: &mut io::Stdout) -> anyhow::Result<()> {
        let row = self.viewport_height as u16;
        queue!(stdout, cursor::MoveTo(0, row))?;

        let status_style = SpanStyle {
            fg: Some(crossterm::style::Color::Black),
            bg: Some(crossterm::style::Color::White),
            ..Default::default()
        };

        if self.input_mode == InputMode::Search {
            let prompt = format!("/{}", self.search_input);
            let padded = format!("{:width$}", prompt, width = self.viewport_width);
            let span = StyledSpan::new(padded, status_style);
            queue!(stdout, Print(span.to_styled_content(self.no_color)))?;
        } else {
            let filename = self.filename.as_deref().unwrap_or("[stdin]");
            let total = self.document.doc_lines.len();
            let current = self.scroll_offset + 1;
            let pct = if total == 0 {
                100
            } else {
                ((self.scroll_offset + self.viewport_height).min(total) * 100) / total
            };

            let search_info = self
                .search_state
                .as_ref()
                .map_or_else(String::new, |state| {
                    state.current_match_number().map_or_else(
                        || format!("  /{} [0/0]", state.query),
                        |n| format!("  /{} [{}/{}]", state.query, n, state.match_count()),
                    )
                });

            let left = format!(" {filename}");
            let right = format!("{current}/{total} ({pct}%){search_info} ");
            let mid_len = self.viewport_width.saturating_sub(left.len() + right.len());
            let status = format!("{}{}{}", left, " ".repeat(mid_len), right);
            let span = StyledSpan::new(status, status_style);
            queue!(stdout, Print(span.to_styled_content(self.no_color)))?;
        }

        Ok(())
    }
}
