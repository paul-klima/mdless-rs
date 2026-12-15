use crate::links::LinkTarget;
use crate::okf::{Meta, Staleness, Status, Trust};
use crate::renderer::DiagramRenderer;
use crate::sanitize::Piece;
use crate::style::{Pad, SpanStyle, StyledLine, StyledSpan, hyperlink_target};
use crate::table::{Alignment, TableState};
#[cfg(test)]
use crate::theme;
use crate::theme::Theme;
use crate::{highlight, sanitize, width, wrap};
use crossterm::style::Color;
use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag,
    TagEnd,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// Maximum number of nested containers (lists, blockquotes) that get their
/// own indent or gutter. Deeper levels render at this depth, so hostile
/// input such as `"- " * 300_000` cannot blow up output size or memory.
const MAX_VISUAL_DEPTH: usize = 8;
/// Indentation and gutters stop growing once they would leave fewer than
/// this many columns for content.
const MIN_CONTENT_WIDTH: usize = 10;
/// Cap on the number of open inline HTML styles (`<b>`, `<kbd>`, …).
const MAX_HTML_STYLES: usize = 16;

/// Gutter in front of every code line (themes without a code panel).
const CODE_GUTTER: &str = " ▎ ";
/// Gutter in front of a code line that continues a wrapped line.
const CODE_CONT_GUTTER: &str = " ↪ ";
const CODE_GUTTER_WIDTH: usize = 3;
/// Marker in the left padding column of a code panel for a wrapped line.
const PANEL_CONT_MARKER: &str = "↪";

/// Bullet glyphs, cycled by list nesting depth.
const BULLETS: [&str; 3] = ["•", "◦", "▪"];

const PLAIN: SpanStyle = SpanStyle::PLAIN;

/// Frontmatter keys whose value is a path or URL that can be followed.
const PATH_FIELDS: [&str; 3] = ["superseded_by", "resource", "computation"];

/// How a frontmatter block is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontmatterView {
    /// One summary line (type, title, status badges) plus the description.
    Collapsed,
    /// The summary line plus every `key: value` line.
    Expanded,
}

impl FrontmatterView {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Collapsed => Self::Expanded,
            Self::Expanded => Self::Collapsed,
        }
    }
}

/// What the renderer needs to know besides the markdown and width.
#[derive(Clone, Copy)]
pub struct RenderOptions<'t> {
    pub theme: &'t Theme,
    /// Links become OSC 8 hyperlinks, so their `(url)` suffix is hidden
    /// (unless the text claims another host, see `links::text_misleads`).
    pub hyperlinks: bool,
    /// Local links can be followed in the pager, so their `(path)` suffix
    /// is hidden too (the status bar shows the target of a selected link).
    pub navigable: bool,
    pub frontmatter: FrontmatterView,
    /// Current time in Unix seconds (for OKF `stale_after`).
    pub now: i64,
    /// Wall-clock budget for syntax highlighting in this render; `None`
    /// limits only the bytes highlighted (deterministic output).
    pub highlight_time: Option<std::time::Duration>,
    /// Hidden characters are shown as markers (`⟨ZWSP⟩`); otherwise they
    /// are removed. They are never written raw.
    pub hidden_markers: bool,
}

impl<'t> RenderOptions<'t> {
    /// Plain options: no hyperlinks, not navigable, frontmatter expanded.
    pub fn plain(theme: &'t Theme) -> Self {
        Self {
            theme,
            hyperlinks: false,
            navigable: false,
            frontmatter: FrontmatterView::Expanded,
            now: crate::okf::now(),
            highlight_time: None,
            hidden_markers: true,
        }
    }
}

/// Rendered lines plus the targets of the links and the headings in them.
pub struct Rendered {
    pub lines: Vec<StyledLine>,
    /// Indexed by [`StyledSpan::nav`].
    pub links: Vec<LinkTarget>,
    /// Every heading of the body, in document order. Headings inside
    /// footnote definitions are left out (those are moved to the end).
    pub headings: Vec<Heading>,
    /// Number of hidden characters in what is shown (see [`sanitize`]),
    /// whether or not they were drawn as markers.
    pub hidden: usize,
}

/// A heading: the first rendered line it occupies and its plain text
/// (inline code without back-ticks, line breaks as spaces).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub line: usize,
    pub text: String,
}

/// Render markdown text into document lines for the given terminal width.
///
/// The `renderer` is used for diagram code blocks (mermaid, arrow-flow).
/// When the renderer returns `None`, the parser falls back to syntax
/// highlighting for code blocks. Images render as `[img: alt]` placeholders.
///
/// Uses the process-wide theme and no hyperlinks (tests).
#[cfg(test)]
pub fn render(markdown: &str, width: usize, renderer: &dyn DiagramRenderer) -> Vec<StyledLine> {
    render_with(
        markdown,
        width,
        renderer,
        RenderOptions::plain(theme::current()),
    )
}

/// Render with explicit options; returns only the lines.
pub fn render_with(
    markdown: &str,
    width: usize,
    renderer: &dyn DiagramRenderer,
    options: RenderOptions<'_>,
) -> Vec<StyledLine> {
    render_doc(markdown, width, renderer, options).lines
}

/// Render with explicit options; returns the lines and the link targets.
pub fn render_doc(
    markdown: &str,
    width: usize,
    renderer: &dyn DiagramRenderer,
    options: RenderOptions<'_>,
) -> Rendered {
    // A leading byte order mark is an encoding signature, not text: it is
    // dropped silently (like the CR of CRLF), so a heading or frontmatter
    // right after it is recognised. A BOM anywhere else is marked.
    let markdown = markdown.strip_prefix('\u{FEFF}').unwrap_or(markdown);
    let mut r = Renderer::new(width, renderer, options);
    let parser = Parser::new_ext(markdown, markdown_options());

    // pulldown-cmark splits text at entities and special characters;
    // adjacent pieces are joined, so a hidden character is judged in its
    // context (`&#x200D;` between two emoji is part of the sequence).
    let mut text: Vec<CowStr<'_>> = Vec::new();
    // Only a metadata block at the start is frontmatter (as for bundle
    // roots, see `okf::starts_document`); a later one is YAML code.
    let mut late_metadata = false;
    for (event, range) in parser.into_offset_iter() {
        let event = match event {
            Event::Start(Tag::MetadataBlock(_))
                if !crate::okf::starts_document(markdown, range.start) =>
            {
                late_metadata = true;
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced("yaml".into())))
            }
            Event::End(TagEnd::MetadataBlock(_)) if late_metadata => {
                late_metadata = false;
                Event::End(TagEnd::CodeBlock)
            }
            other => other,
        };
        match event {
            Event::Text(t) => text.push(t),
            other => {
                flush_text_events(&mut r, &mut text);
                r.process_event(other);
            }
        }
    }
    flush_text_events(&mut r, &mut text);

    r.finish()
}

/// Send the collected text events as one.
fn flush_text_events(r: &mut Renderer<'_>, text: &mut Vec<CowStr<'_>>) {
    let joined = match text.len() {
        0 => return,
        1 => text.pop(),
        _ => Some(CowStr::from(text.concat())),
    };
    text.clear();
    if let Some(t) = joined {
        r.process_event(Event::Text(t));
    }
}

/// The markdown extensions the renderer enables. Shared with
/// [`crate::okf`], so a bundle root is recognised by the same frontmatter
/// rules the renderer uses to show one.
pub fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM
}

/// A block container that may contribute to the line prefix.
enum Container {
    /// `visual`: whether this quote got its own gutter (false past the depth cap).
    Quote {
        visual: bool,
    },
    List {
        ordered: bool,
        counter: u64,
    },
    /// `visual`: whether this item got its own indent segment.
    Item {
        visual: bool,
        ordered: bool,
        /// A done task: its text style was pushed and must be popped.
        done_style: bool,
    },
    /// A plain (non-alert) quote pushed `quote_text` onto the style stack.
    QuoteStyle,
}

/// One piece of the line prefix (indent, gutter or list marker).
struct Seg {
    kind: SegKind,
    width: usize,
}

enum SegKind {
    /// Drawn on every line (blockquote bar, metadata bar).
    Gutter {
        text: &'static str,
        style: SpanStyle,
    },
    /// List marker: drawn on the first line of the item, blank indent of the
    /// same width on all following lines (hanging indent).
    Marker {
        text: String,
        style: SpanStyle,
        pending: bool,
    },
}

/// The block-layout state. Swapped out wholesale while a footnote definition
/// is rendered, so footnotes reuse all block logic (wrapping, lists, code).
#[derive(Default)]
struct Flow {
    lines: Vec<StyledLine>,
    /// The last pushed line is a blank separator line.
    last_blank: bool,
    /// Visible prefix segments, at most `MAX_VISUAL_DEPTH`.
    visual: Vec<Seg>,
    prefix_width: usize,
    containers: Vec<Container>,
    list_depth: usize,
    current_spans: wrap::Runs,
    /// `current_spans` holds only inline list markers of items nested past the
    /// depth cap. Such lines are not flushed at the next nested list, so a deep
    /// chain renders as one line `• • • … x` instead of one line per level.
    markers_only: bool,
}

struct CodeState {
    buf: String,
    lang: String,
    /// A fenced block rather than an indented one; only fenced blocks can be diagrams.
    fenced: bool,
}

struct LinkState {
    url: String,
    /// The destination as written, for the `(url)` suffix.
    raw_url: String,
    /// The link text without hidden characters or their markers (for the
    /// redundant and misleading checks, whether markers are shown or not).
    text: String,
    autolink: bool,
    /// OSC 8 target when hyperlinks are on and the URL is linkable.
    target: Option<Arc<str>>,
    /// Index into `Renderer::links`.
    nav: Option<u32>,
}

struct ImageState {
    url: String,
    alt: String,
}

#[allow(clippy::struct_field_names)]
struct Renderer<'a> {
    width: usize,
    theme: &'a Theme,
    hyperlinks: bool,
    navigable: bool,
    frontmatter: FrontmatterView,
    now: i64,
    marks: Marks,
    /// Hidden characters seen in what is shown.
    hidden: usize,
    /// Targets of the links seen so far (see `StyledSpan::nav`).
    links: Vec<LinkTarget>,
    /// Headings seen so far, and the one being read: its first line and text.
    headings: Vec<Heading>,
    heading: Option<Heading>,
    diagram_renderer: &'a dyn DiagramRenderer,
    /// What is left of the per-document syntax highlighting budget.
    highlight_budget: highlight::Budget,
    flow: Flow,
    /// Merged styles: each entry already includes all entries below it.
    style_stack: Vec<SpanStyle>,
    /// Styles opened by inline HTML tags (`<kbd>`, `<b>`, …).
    html_styles: Vec<(String, SpanStyle)>,
    code: Option<CodeState>,
    metadata: Option<String>,
    html_block: Option<String>,
    // Table state
    table: Option<TableState>,
    table_cell_spans: Vec<StyledSpan>,
    in_table_head: bool,
    // Links and images
    link: Option<LinkState>,
    image: Option<ImageState>,
    image_depth: usize,
    // Footnotes: numbered by first reference (or definition).
    footnote_numbers: HashMap<String, usize>,
    footnotes: Vec<(usize, Vec<StyledLine>)>,
    /// The flows interrupted by the footnote definitions being rendered, with
    /// their numbers. A stack: definitions can nest (e.g. in a list item of
    /// another footnote), and each one becomes its own entry.
    saved_flow: Vec<(Flow, usize)>,
}

impl<'a> Renderer<'a> {
    fn new(
        width: usize,
        diagram_renderer: &'a dyn DiagramRenderer,
        options: RenderOptions<'a>,
    ) -> Self {
        Self {
            width,
            theme: options.theme,
            hyperlinks: options.hyperlinks,
            navigable: options.navigable,
            frontmatter: options.frontmatter,
            now: options.now,
            marks: Marks {
                show: options.hidden_markers,
                style: options.theme.hidden,
            },
            hidden: 0,
            links: Vec::new(),
            headings: Vec::new(),
            heading: None,
            diagram_renderer,
            highlight_budget: highlight::Budget::new(options.highlight_time),
            flow: Flow::default(),
            style_stack: Vec::new(),
            html_styles: Vec::new(),
            code: None,
            metadata: None,
            html_block: None,
            table: None,
            table_cell_spans: Vec::new(),
            in_table_head: false,
            link: None,
            image: None,
            image_depth: 0,
            footnote_numbers: HashMap::new(),
            footnotes: Vec::new(),
            saved_flow: Vec::new(),
        }
    }

    // ----- styles -------------------------------------------------------

    fn current_style(&self) -> SpanStyle {
        let mut style = self.style_stack.last().copied().unwrap_or_default();
        for (_, s) in &self.html_styles {
            style = s.merge_over(&style);
        }
        style
    }

    fn push_style(&mut self, style: SpanStyle) {
        let merged = style.merge_over(&self.style_stack.last().copied().unwrap_or_default());
        self.style_stack.push(merged);
    }

    // ----- prefix and line output --------------------------------------

    /// Push a prefix segment unless the depth or width cap is reached.
    /// Returns whether the segment was pushed.
    fn push_seg(&mut self, kind: SegKind, width: usize, force: bool) -> bool {
        let fits = self.flow.visual.len() < MAX_VISUAL_DEPTH
            && self.flow.prefix_width + width + MIN_CONTENT_WIDTH <= self.width;
        if force || fits {
            self.flow.visual.push(Seg { kind, width });
            self.flow.prefix_width += width;
            true
        } else {
            false
        }
    }

    fn pop_seg(&mut self) {
        if let Some(seg) = self.flow.visual.pop() {
            self.flow.prefix_width = self.flow.prefix_width.saturating_sub(seg.width);
        }
    }

    /// Width available for content after the prefix (never zero).
    fn content_width(&self) -> usize {
        self.width
            .saturating_sub(self.flow.prefix_width)
            .max(MIN_CONTENT_WIDTH.min(self.width))
            .max(1)
    }

    /// Build the prefix for one output line. With `consume`, pending list
    /// markers are drawn (and marked as used); otherwise they are blank.
    /// Adjacent pieces with the same style are merged, so the prefix is a
    /// handful of spans regardless of nesting.
    fn build_prefix(&mut self, consume: bool) -> Vec<StyledSpan> {
        let mut out: Vec<StyledSpan> = Vec::new();
        for seg in &mut self.flow.visual {
            match &mut seg.kind {
                SegKind::Gutter { text, style } => push_merged(&mut out, text, *style),
                SegKind::Marker {
                    text,
                    style,
                    pending,
                } => {
                    if *pending && consume {
                        *pending = false;
                        push_merged(&mut out, text, *style);
                    } else {
                        push_merged(&mut out, &" ".repeat(seg.width), PLAIN);
                    }
                }
            }
        }
        out
    }

    fn emit_line(&mut self, spans: Vec<StyledSpan>) {
        self.emit_padded_line(spans, None);
    }

    /// Emit a line with trailing blank cells (see [`Pad`]).
    fn emit_padded_line(&mut self, spans: Vec<StyledSpan>, pad: Option<Pad>) {
        let mut line = self.build_prefix(true);
        line.extend(spans);
        let mut line = StyledLine::new(line);
        line.pad = pad;
        self.flow.lines.push(line);
        self.flow.last_blank = false;
    }

    fn emit_wrapped(&mut self, spans: &[StyledSpan]) {
        if spans.is_empty() {
            return;
        }
        // word_wrap degenerates to "no wrapping" at widths <= 1.
        let wrap_width = self.content_width().max(2);
        for line in wrap::word_wrap(spans, wrap_width, 0, 0) {
            self.emit_line(line.spans);
        }
    }

    fn flush_line(&mut self) {
        self.flow.markers_only = false;
        if self.flow.current_spans.is_empty() {
            return;
        }
        let runs = std::mem::take(&mut self.flow.current_spans);
        // word_wrap degenerates to "no wrapping" at widths <= 1.
        let wrap_width = self.content_width().max(2);
        for line in wrap::wrap_runs(&runs, wrap_width) {
            self.emit_line(line.spans);
        }
    }

    /// Push a blank separator line. Consecutive blank lines and a blank line
    /// at the very start are suppressed. Inside quotes the gutter is kept.
    fn push_blank_line(&mut self) {
        if self.flow.lines.is_empty() || self.flow.last_blank {
            return;
        }
        let mut prefix = self.build_prefix(false);
        while prefix.last().is_some_and(|s| s.text.trim().is_empty()) {
            prefix.pop();
        }
        if let Some(last) = prefix.last_mut() {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
        self.flow.lines.push(StyledLine::new(prefix));
        self.flow.last_blank = true;
    }

    /// If the innermost prefix segment is a list marker that has not been
    /// drawn yet (empty item), draw it on a line of its own.
    fn flush_pending_marker(&mut self) {
        if matches!(
            self.flow.visual.last(),
            Some(Seg {
                kind: SegKind::Marker { pending: true, .. },
                ..
            })
        ) {
            self.emit_line(Vec::new());
        }
    }

    // ----- inline content ----------------------------------------------

    /// Send a span to wherever inline content currently goes: image alt
    /// text, a table cell, or the current paragraph.
    fn push_span(&mut self, span: StyledSpan) {
        self.link_text(&span.text);
        self.place_span(span);
    }

    /// Add to the text of the current link (clean text, see `LinkState`);
    /// image alt text is collected first.
    fn link_text(&mut self, text: &str) {
        if self.image.is_none()
            && let Some(link) = &mut self.link
        {
            link.text.push_str(text);
        }
    }

    /// [`Self::push_span`] for a span of document text whose clean text
    /// was already added with [`Self::link_text`].
    fn place_span(&mut self, mut span: StyledSpan) {
        if let Some(image) = &mut self.image {
            image.alt.push_str(&span.text);
            return;
        }
        if let Some(link) = &mut self.link {
            if span.link.is_none() {
                span.link.clone_from(&link.target);
            }
            if span.nav.is_none() {
                span.nav = link.nav;
            }
        }
        if self.table.is_some() {
            self.table_cell_spans.push(span);
        } else {
            // Stored compactly, with adjacent text of the same format
            // merged: a paragraph of many short lines (one Text and one
            // SoftBreak event each) is a single run.
            self.flow.current_spans.push(&span);
            self.flow.markers_only = false;
        }
    }

    /// Document text as written: code and frontmatter are buffered, image
    /// alt text is collected, everything else becomes spans (hidden
    /// characters as markers).
    fn push_text(&mut self, text: &str) {
        if let Some(code) = &mut self.code {
            code.buf.push_str(text);
            return;
        }
        if let Some(meta) = &mut self.metadata {
            meta.push_str(text);
            return;
        }
        if let Some(image) = &mut self.image {
            image.alt.push_str(text);
            return;
        }
        let style = self.current_style();
        self.link_text(&sanitize::strip(text));
        for span in self.spans(text, style) {
            self.place_span(span);
        }
    }

    /// Spans for document text (see [`doc_spans`]); counts hidden characters.
    fn spans(&mut self, text: &str, style: SpanStyle) -> Vec<StyledSpan> {
        doc_spans(text, style, self.marks, &mut self.hidden)
    }

    fn hard_break(&mut self) {
        if self.image.is_some() || self.table.is_some() {
            self.push_span(StyledSpan::plain(" "));
        } else {
            self.flush_line();
        }
    }

    fn footnote_number(&mut self, label: &str) -> usize {
        let next = self.footnote_numbers.len() + 1;
        *self
            .footnote_numbers
            .entry(footnote_key(label))
            .or_insert(next)
    }

    /// `[img: alt] (url)`; `alt` and `url` as written (not yet sanitized).
    fn push_image(&mut self, alt: &str, url: &str) {
        let label = image_label(alt, self.theme.image, self.marks, &mut self.hidden);
        let clean = Marks {
            show: false,
            ..self.marks
        };
        let clean_label = image_label(alt, self.theme.image, clean, &mut 0);
        for span in clean_label {
            self.link_text(&span.text);
        }
        for span in label {
            self.place_span(span);
        }
        if !url.is_empty() {
            let style = self.theme.link_url;
            self.link_text(&format!(" ({})", sanitize::strip(url)));
            let mut spans = vec![StyledSpan::new(" (", style)];
            spans.extend(self.spans(url, style));
            spans.push(StyledSpan::new(")", style));
            for span in join_spans(spans) {
                self.place_span(span);
            }
        }
    }

    // ----- events --------------------------------------------------------

    fn process_event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => {
                if let Some(h) = self.heading.as_mut() {
                    h.text.push_str(&strip_inline(&text));
                }
                self.push_text(&text);
            }
            Event::Code(code) => {
                if let Some(h) = self.heading.as_mut() {
                    h.text.push_str(&strip_inline(&code));
                }
                let style = self.theme.inline_code.merge_over(&self.current_style());
                // With a background the code is padded; without one the
                // back-ticks stay so it is still recognisable.
                let edge = if style.bg.is_some() { " " } else { "`" };
                self.link_text(&format!("{edge}{}{edge}", sanitize::strip(&code)));
                let mut spans = vec![StyledSpan::new(edge, style)];
                spans.extend(self.spans(&code, style));
                spans.push(StyledSpan::new(edge, style));
                for span in join_spans(spans) {
                    self.place_span(span);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(h) = self.heading.as_mut() {
                    h.text.push(' ');
                }
                if matches!(event, Event::SoftBreak) {
                    self.push_text(" ");
                } else {
                    self.hard_break();
                }
            }
            Event::Rule => {
                self.flush_line();
                let hr = "─".repeat(self.content_width());
                self.emit_line(vec![StyledSpan::new(hr, self.theme.rule)]);
                self.push_blank_line();
            }
            Event::TaskListMarker(checked) => self.task_list_marker(checked),
            Event::FootnoteReference(label) => {
                let n = self.footnote_number(&label);
                self.push_span(StyledSpan::new(format!("[{n}]"), self.theme.footnote));
            }
            Event::Html(html) => {
                if let Some(buf) = &mut self.html_block {
                    buf.push_str(&html);
                } else {
                    self.render_html_block(&html);
                }
            }
            Event::InlineHtml(html) => self.inline_html(&html),
            _ => {}
        }
    }

    /// pulldown-cmark emits `TaskListMarker` after `Start(Item)`, so the
    /// item's marker is already set up; replace it with a checkbox.
    fn task_list_marker(&mut self, checked: bool) {
        let [open, done] = self.theme.task_glyphs;
        let (checkbox, marker_style) = if checked {
            (done, self.theme.task_done_marker)
        } else {
            (open, self.theme.task_open)
        };
        // Done items are drawn in `task_done` until the item ends.
        if checked
            && let Some(Container::Item { done_style, .. }) = self
                .flow
                .containers
                .iter_mut()
                .rev()
                .find(|c| matches!(c, Container::Item { .. }))
            && !*done_style
        {
            *done_style = true;
            self.push_style(self.theme.task_done);
        }
        let item = self.flow.containers.iter().rev().find_map(|c| match c {
            Container::Item {
                visual, ordered, ..
            } => Some((*visual, *ordered)),
            _ => None,
        });
        if let Some((true, ordered)) = item
            && let Some(seg) = self.flow.visual.last_mut()
            && let SegKind::Marker {
                text,
                style,
                pending: true,
            } = &mut seg.kind
        {
            if ordered {
                text.push_str(checkbox);
            } else {
                checkbox.clone_into(text);
                *style = marker_style;
            }
            let new_width = width::width(text);
            self.flow.prefix_width = self.flow.prefix_width - seg.width + new_width;
            seg.width = new_width;
            return;
        }
        self.push_span(StyledSpan::new(checkbox, marker_style));
    }

    fn inline_html(&mut self, html: &str) {
        let Some(tag) = parse_html_tag(html) else {
            return;
        };
        match tag.name.as_str() {
            "br" => self.hard_break(),
            "img" if !tag.closing => {
                let alt = tag.alt.unwrap_or_default();
                let src = tag.src.unwrap_or_default();
                self.push_image(&alt, &src);
            }
            name => {
                let style = match name {
                    "kbd" => self.theme.kbd,
                    "code" | "tt" | "samp" => self.theme.inline_code,
                    "b" | "strong" => PLAIN.bold(),
                    "i" | "em" | "cite" => SpanStyle {
                        italic: true,
                        ..PLAIN
                    },
                    "s" | "del" | "strike" => SpanStyle {
                        strikethrough: true,
                        ..PLAIN
                    },
                    "u" | "ins" => PLAIN.underline(),
                    "mark" => self.theme.mark,
                    _ => return,
                };
                if tag.closing {
                    if let Some(pos) = self.html_styles.iter().rposition(|(n, _)| n == name) {
                        self.html_styles.remove(pos);
                    }
                } else if self.html_styles.len() < MAX_HTML_STYLES {
                    self.html_styles.push((tag.name, style));
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn start_tag(&mut self, tag: Tag) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush_line();
                // Footnote definitions are rendered into their own flow and
                // moved to the end, so their line numbers would be wrong.
                if self.saved_flow.is_empty() {
                    self.heading = Some(Heading {
                        line: self.flow.lines.len(),
                        text: String::new(),
                    });
                }
                self.push_style(self.theme.heading(heading_number(level)));
            }
            Tag::BlockQuote(kind) => {
                self.flush_line();
                let style = kind.map_or(self.theme.quote_bar, |k| self.alert_style(k));
                let text = self.theme.quote_glyph;
                let visual =
                    self.push_seg(SegKind::Gutter { text, style }, width::width(text), false);
                self.flow.containers.push(Container::Quote { visual });
                if let Some(kind) = kind {
                    self.emit_line(vec![StyledSpan::new(alert_title(kind), style.bold())]);
                } else {
                    self.push_style(self.theme.quote_text);
                    self.flow.containers.push(Container::QuoteStyle);
                }
            }
            Tag::List(start) => {
                if !self.flow.markers_only {
                    self.flush_line();
                }
                self.flow.list_depth += 1;
                self.flow.containers.push(Container::List {
                    ordered: start.is_some(),
                    counter: start.unwrap_or(1),
                });
            }
            Tag::Item => self.start_item(),
            Tag::CodeBlock(kind) => {
                self.flush_line();
                let (lang, fenced) = match kind {
                    CodeBlockKind::Fenced(info) => (fence_language(&info), true),
                    CodeBlockKind::Indented => (String::new(), false),
                };
                self.code = Some(CodeState {
                    buf: String::new(),
                    lang,
                    fenced,
                });
            }
            Tag::HtmlBlock => {
                self.flush_line();
                self.html_block = Some(String::new());
            }
            Tag::MetadataBlock(_) => {
                self.flush_line();
                self.metadata = Some(String::new());
            }
            Tag::Emphasis => self.push_style(SpanStyle {
                italic: true,
                ..PLAIN
            }),
            Tag::Strong => self.push_style(PLAIN.bold()),
            Tag::Strikethrough => self.push_style(SpanStyle {
                strikethrough: true,
                ..PLAIN
            }),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                self.push_style(self.theme.link);
                let url = strip_inline(&dest_url);
                let autolink = matches!(link_type, LinkType::Autolink | LinkType::Email);
                let target = if !self.hyperlinks {
                    None
                } else if link_type == LinkType::Email && !url.starts_with("mailto:") {
                    hyperlink_target(&format!("mailto:{url}"))
                } else {
                    hyperlink_target(&url)
                };
                let nav = if link_type == LinkType::Email && !url.starts_with("mailto:") {
                    self.add_link(&format!("mailto:{url}"), false)
                } else {
                    self.add_link(&url, false)
                };
                // CommonMark forbids nested links, so one slot is enough.
                self.link = Some(LinkState {
                    url,
                    raw_url: dest_url.into_string(),
                    text: String::new(),
                    autolink,
                    target,
                    nav,
                });
            }
            Tag::Image { dest_url, .. } => {
                self.image_depth += 1;
                if self.image_depth == 1 {
                    self.image = Some(ImageState {
                        url: dest_url.into_string(),
                        alt: String::new(),
                    });
                }
            }
            Tag::Table(alignments) => {
                self.flush_line();
                let aligns: Vec<Alignment> = alignments.into_iter().map(Alignment::from).collect();
                self.table = Some(TableState::new(aligns));
            }
            Tag::TableHead => self.in_table_head = true,
            Tag::TableRow => {
                if let Some(table) = &mut self.table
                    && !self.in_table_head
                {
                    table.rows.push(Vec::new());
                }
            }
            Tag::TableCell => self.table_cell_spans.clear(),
            Tag::FootnoteDefinition(label) => {
                // A nested definition interrupts the enclosing footnote: its
                // flow (with any half-built line) is saved as is and restored
                // at the end, so the outer footnote continues where it was.
                if self.saved_flow.is_empty() {
                    self.flush_line();
                }
                let n = self.footnote_number(&label);
                let saved = std::mem::take(&mut self.flow);
                self.saved_flow.push((saved, n));
                let marker = format!("[{n}] ");
                let width = width::width(&marker);
                self.push_seg(
                    SegKind::Marker {
                        text: marker,
                        style: self.theme.footnote.bold(),
                        pending: true,
                    },
                    width,
                    true,
                );
            }
            _ => {}
        }
    }

    fn start_item(&mut self) {
        if !self.flow.markers_only {
            self.flush_line();
        }
        let depth = self.flow.list_depth;
        let (ordered, counter) = match self.flow.containers.last_mut() {
            Some(Container::List { ordered, counter }) => {
                let current = *counter;
                *counter = counter.saturating_add(1);
                (*ordered, current)
            }
            _ => (false, 0),
        };
        let marker = if ordered {
            format!("{counter}. ")
        } else {
            format!("{} ", BULLETS[depth.saturating_sub(1) % BULLETS.len()])
        };
        let width = width::width(&marker);
        let bullet = self.theme.bullet;
        let visual = self.push_seg(
            SegKind::Marker {
                text: marker.clone(),
                style: bullet,
                pending: true,
            },
            width,
            false,
        );
        if !visual {
            // Past the depth cap: draw the marker inline.
            let markers_only = self.flow.current_spans.is_empty() || self.flow.markers_only;
            self.flow
                .current_spans
                .push(&StyledSpan::new(marker, bullet));
            self.flow.markers_only = markers_only;
        }
        self.flow.containers.push(Container::Item {
            visual,
            ordered,
            done_style: false,
        });
    }

    #[allow(clippy::too_many_lines)]
    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush_line();
                self.html_styles.clear();
                self.push_blank_line();
            }
            TagEnd::Heading(level) => {
                self.flush_line();
                if let Some(h) = self.heading.take()
                    && h.line < self.flow.lines.len()
                {
                    self.headings.push(h);
                }
                self.style_stack.pop();
                self.html_styles.clear();
                let rule = match level {
                    HeadingLevel::H1 => Some((self.theme.h1_rule_glyph, self.theme.h1_rule)),
                    HeadingLevel::H2 => self.theme.h2_rule.map(|style| ("─", style)),
                    _ => None,
                };
                if let Some((glyph, style)) = rule {
                    let sep = glyph.repeat(self.content_width());
                    self.emit_line(vec![StyledSpan::new(sep, style)]);
                }
                self.push_blank_line();
            }
            TagEnd::BlockQuote(_) => {
                self.flush_line();
                if matches!(self.flow.containers.last(), Some(Container::QuoteStyle)) {
                    self.flow.containers.pop();
                    self.style_stack.pop();
                }
                // Move the quote's trailing blank line outside the quote, so
                // the next block is separated by a real blank line instead of
                // an orphan gutter.
                let had_blank = self.flow.last_blank;
                if had_blank {
                    self.flow.lines.pop();
                    self.flow.last_blank = false;
                }
                if matches!(
                    self.flow.containers.pop(),
                    Some(Container::Quote { visual: true })
                ) {
                    self.pop_seg();
                }
                if had_blank {
                    self.push_blank_line();
                }
            }
            TagEnd::List(_) => {
                self.flush_line();
                self.flow.containers.pop();
                self.flow.list_depth = self.flow.list_depth.saturating_sub(1);
                if self.flow.list_depth == 0 {
                    self.push_blank_line();
                }
            }
            TagEnd::Item => {
                self.flush_line();
                self.html_styles.clear();
                if let Some(Container::Item {
                    visual, done_style, ..
                }) = self.flow.containers.pop()
                {
                    if done_style {
                        self.style_stack.pop();
                    }
                    if visual {
                        self.flush_pending_marker();
                        self.pop_seg();
                    }
                }
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    self.render_code_block(&code);
                }
            }
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html_block.take() {
                    self.render_html_block(&html);
                }
            }
            TagEnd::MetadataBlock(_) => {
                if let Some(meta) = self.metadata.take() {
                    self.render_frontmatter(&meta);
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.style_stack.pop();
            }
            TagEnd::Link => {
                self.style_stack.pop();
                if let Some(link) = self.link.take() {
                    let text = link.text.trim();
                    let redundant = link.autolink
                        || link.url.is_empty()
                        || text == link.url
                        || link.url.strip_prefix("mailto:") == Some(text);
                    // A clickable link (OSC 8) does not need its URL spelled
                    // out, nor does a local link the pager can follow, unless
                    // its text claims an address on another host.
                    let followable = self.navigable && !crate::links::has_scheme(&link.url);
                    let url_hidden =
                        link.target.is_some() && !crate::links::text_misleads(text, &link.url);
                    if !redundant && !url_hidden && !followable {
                        let style = self.theme.link_url;
                        let mut spans = vec![StyledSpan::new(" (", style)];
                        spans.extend(self.spans(&link.raw_url, style));
                        spans.push(StyledSpan::new(")", style));
                        for span in join_spans(spans) {
                            self.push_span(span);
                        }
                    } else if !link.autolink {
                        // Not shown, but part of the document (an autolink's
                        // text is its URL and already counted).
                        self.hidden += sanitize::count(&link.raw_url);
                    }
                }
            }
            TagEnd::Image => {
                self.image_depth = self.image_depth.saturating_sub(1);
                if self.image_depth == 0
                    && let Some(image) = self.image.take()
                {
                    self.push_image(&image.alt, &image.url);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    let table_lines =
                        crate::table::render_table(&table, self.content_width(), self.theme);
                    for tl in table_lines {
                        self.emit_line(tl.spans);
                    }
                }
                self.push_blank_line();
            }
            TagEnd::TableHead => self.in_table_head = false,
            TagEnd::TableCell => {
                let spans = std::mem::take(&mut self.table_cell_spans);
                self.html_styles.clear();
                if let Some(table) = &mut self.table {
                    if self.in_table_head {
                        table.header.push(spans);
                    } else if let Some(row) = table.rows.last_mut() {
                        row.push(spans);
                    }
                }
            }
            TagEnd::FootnoteDefinition => {
                if let Some((saved, n)) = self.saved_flow.pop() {
                    self.flush_line();
                    self.flush_pending_marker();
                    let mut lines = std::mem::replace(&mut self.flow, saved).lines;
                    while lines.last().is_some_and(is_blank) {
                        lines.pop();
                    }
                    self.footnotes.push((n, lines));
                }
            }
            _ => {}
        }
    }

    // ----- block renderers ---------------------------------------------

    fn render_code_block(&mut self, code: &CodeState) {
        let buf = if code.buf.contains('\r') {
            Cow::Owned(code.buf.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(code.buf.as_str())
        };
        self.hidden += sanitize::count(&buf);
        let (source, _) = width::expand_tabs(&buf, 0);
        let lang = code.lang.as_str();

        // Diagrams get the markers as plain label text, tag text not
        // decoded (it would become diagram syntax).
        let show = self.marks.show;
        let diagram_source = || {
            if show {
                sanitize::with_diagram_markers(&source)
            } else {
                sanitize::strip(&source)
            }
        };
        let diagram_lines = if lang == "mermaid" {
            let available_width = self.content_width().saturating_sub(2);
            self.diagram_renderer.render_mermaid(
                &diagram_source(),
                available_width,
                &self.theme.diagram,
            )
        } else if lang.is_empty() && code.fenced {
            // Indented code blocks are always code (review mermaid-3).
            let available_width = self.content_width().saturating_sub(2);
            self.diagram_renderer.render_arrow_flow(
                &diagram_source(),
                available_width,
                &self.theme.diagram,
            )
        } else {
            None
        };

        if let Some(doc_lines) = diagram_lines {
            for line in doc_lines {
                self.emit_line(line.spans);
            }
        } else if let Some(bg) = self.theme.code_bg {
            self.render_code_panel(&source, lang, bg);
        } else {
            let avail = self
                .content_width()
                .saturating_sub(CODE_GUTTER_WIDTH)
                .max(1);
            let gutter_style = self.theme.code_gutter;
            for hl_line in
                highlight::highlight_code(&source, lang, self.theme, &mut self.highlight_budget)
            {
                let spans = mark_code_spans(hl_line.spans, self.marks);
                for (i, chunk) in hard_wrap(spans, avail).into_iter().enumerate() {
                    let gutter = if i == 0 {
                        CODE_GUTTER
                    } else {
                        CODE_CONT_GUTTER
                    };
                    let mut spans = vec![StyledSpan::new(gutter, gutter_style)];
                    spans.extend(chunk);
                    self.emit_line(spans);
                }
            }
        }
        self.push_blank_line();
    }

    /// Draw a code block as a panel: `bg` fills the content width, with one
    /// column of padding on each side and the language label right-aligned
    /// on the first line when it fits. Long lines are wrapped; continuation
    /// lines show `↪` in the left padding column.
    fn render_code_panel(&mut self, source: &str, lang: &str, bg: Color) {
        let width = self.content_width();
        let avail = width.saturating_sub(2).max(1);
        let fill = |n: usize| StyledSpan::new(" ".repeat(n), PLAIN.on(bg));
        let label_style = self.theme.code_label.on(bg);
        let cont_style = self.theme.code_gutter.on(bg);
        let mut label = (!lang.is_empty()).then_some(lang);
        for hl_line in
            highlight::highlight_code(source, lang, self.theme, &mut self.highlight_budget)
        {
            let spans = mark_code_spans(hl_line.spans, self.marks);
            for (i, chunk) in hard_wrap(spans, avail).into_iter().enumerate() {
                let mut spans = Vec::with_capacity(chunk.len() + 4);
                spans.push(if i == 0 {
                    fill(1)
                } else {
                    StyledSpan::new(PANEL_CONT_MARKER, cont_style)
                });
                let mut used = 1;
                for mut span in chunk {
                    used += width::width(&span.text);
                    span.style.bg = Some(bg);
                    spans.push(span);
                }
                let mut rest = width.saturating_sub(used);
                // The label needs a gap before it and the right padding after it.
                if let Some(text) = label.take()
                    && rest >= width::width(text) + 2
                {
                    spans.push(fill(rest - width::width(text) - 1));
                    spans.push(StyledSpan::new(text, label_style));
                    rest = 1;
                }
                // The right padding is a width, not a string of spaces.
                self.emit_padded_line(spans, Pad::new(rest, bg));
            }
        }
    }

    const fn alert_style(&self, kind: BlockQuoteKind) -> SpanStyle {
        let i = match kind {
            BlockQuoteKind::Note => 0,
            BlockQuoteKind::Tip => 1,
            BlockQuoteKind::Important => 2,
            BlockQuoteKind::Warning => 3,
            BlockQuoteKind::Caution => 4,
        };
        self.theme.alerts[i]
    }

    fn render_html_block(&mut self, html: &str) {
        let lines = html_to_lines(html, self.theme, self.marks, &mut self.hidden);
        if lines.is_empty() {
            return;
        }
        for line in lines {
            if line.spans.is_empty() {
                // A blank line inside <pre>.
                self.emit_line(Vec::new());
            } else {
                self.emit_wrapped(&line.spans);
            }
        }
        self.push_blank_line();
    }

    /// Register a link target; returns its index for `StyledSpan::nav`.
    fn add_link(&mut self, url: &str, field: bool) -> Option<u32> {
        if url.trim().is_empty() {
            return None;
        }
        let idx = u32::try_from(self.links.len()).ok()?;
        self.links.push(LinkTarget {
            url: url.to_owned(),
            field,
        });
        Some(idx)
    }

    /// Render a frontmatter block: a summary line (with OKF status badges),
    /// then either the description (collapsed) or every `key: value` line.
    fn render_frontmatter(&mut self, raw: &str) {
        let before = self.hidden;
        // YAML does not allow control characters: they are parsed as
        // stand-ins and put back in the values, so they are shown as
        // markers like every other hidden character.
        let yaml = controls_as_stand_ins(raw);
        let mut meta = Meta::parse(&yaml, self.now);
        for value in [
            &mut meta.kind,
            &mut meta.title,
            &mut meta.description,
            &mut meta.okf_version,
            &mut meta.superseded_by,
        ]
        .into_iter()
        .flatten()
        {
            *value = stand_ins_as_controls(value);
        }
        if let Status::Other(status) = &mut meta.status {
            *status = stand_ins_as_controls(status);
        }
        let collapsed = self.frontmatter == FrontmatterView::Collapsed;
        let glyph = if collapsed { "▸ " } else { "▾ " };
        let mut spans = vec![StyledSpan::new(glyph, self.theme.meta_bar)];
        spans.extend(self.frontmatter_summary(&meta, raw));
        self.emit_wrapped(&spans);
        if collapsed {
            if let Some(desc) = &meta.description {
                let mut line = vec![StyledSpan::new("  ", PLAIN)];
                line.extend(self.spans(desc, self.theme.muted.italic()));
                self.emit_wrapped(&line);
            }
            self.push_blank_line();
        } else {
            self.render_metadata(raw, &yaml);
        }
        // Counted once over the whole block, whatever the view shows: the
        // characters as written, plus those written as YAML escapes in
        // the parsed values the summary shows.
        let escaped: usize = [
            ("type", meta.kind.as_deref()),
            ("title", meta.title.as_deref()),
            ("description", meta.description.as_deref()),
            ("okf_version", meta.okf_version.as_deref()),
            ("superseded_by", meta.superseded_by.as_deref()),
            (
                "status",
                match &meta.status {
                    Status::Other(s) => Some(s.as_str()),
                    _ => None,
                },
            ),
        ]
        .into_iter()
        .filter_map(|(key, value)| {
            value.map(|v| sanitize::count(v).saturating_sub(written_hidden(raw, key)))
        })
        .sum();
        self.hidden = before + sanitize::count(raw) + escaped;
    }

    /// The summary of a frontmatter block: `type · title · OKF v0.3`,
    /// followed by status, staleness and trust badges.
    fn frontmatter_summary(&mut self, meta: &Meta, raw: &str) -> Vec<StyledSpan> {
        let t = self.theme;
        let sep = || StyledSpan::new(" · ", t.meta_bar);
        let mut spans = Vec::new();
        if !meta.parsed {
            let lines = raw.lines().filter(|l| !l.trim().is_empty()).count();
            spans.push(StyledSpan::new("Frontmatter", t.meta_key));
            spans.push(sep());
            spans.push(StyledSpan::new(
                format!("unparsed YAML, {lines} lines"),
                t.alerts[3],
            ));
            return spans;
        }
        let kind = if meta.okf {
            meta.kind.as_deref().unwrap_or("OKF bundle")
        } else {
            "Frontmatter"
        };
        spans.extend(self.spans(kind, t.meta_key.bold()));
        if let Some(title) = &meta.title {
            spans.push(sep());
            spans.extend(self.spans(title, t.meta_value.bold()));
        }
        if let Some(version) = &meta.okf_version {
            spans.push(sep());
            let text = format!("OKF v{version}");
            spans.extend(self.spans(&text, t.muted));
        }
        if !meta.okf {
            let n = meta.key_count;
            spans.push(sep());
            spans.push(StyledSpan::new(
                format!("{n} {}", if n == 1 { "key" } else { "keys" }),
                t.muted,
            ));
        }
        let badge = |text: String, style: SpanStyle| StyledSpan::new(format!("  [{text}]"), style);
        match &meta.status {
            Status::Stable => {}
            Status::Draft => spans.push(badge("draft".into(), t.alerts[2])),
            Status::Deprecated => {
                spans.push(badge("deprecated".into(), t.alerts[4]));
                if let Some(next) = &meta.superseded_by {
                    spans.push(StyledSpan::new(" → ", t.alerts[4]));
                    let nav = self.add_link(&strip_inline(next), true);
                    for mut link in self.spans(next, t.link) {
                        link.nav = nav;
                        spans.push(link);
                    }
                }
            }
            Status::Other(s) => {
                let text = format!("  [status: {s}]");
                spans.extend(self.spans(&text, t.alerts[3]));
            }
        }
        match meta.stale {
            Some(Staleness::Stale) => spans.push(badge("stale: check again".into(), t.alerts[3])),
            Some(Staleness::Malformed) => {
                spans.push(badge("stale_after malformed".into(), t.alerts[3]));
            }
            Some(Staleness::Fresh) | None => {}
        }
        if let Some(trust) = meta.trust {
            let style = match trust {
                Trust::HumanReviewed => t.alerts[1],
                Trust::MachineConfirmed | Trust::Unverified => t.muted,
            };
            spans.push(badge(trust.label().into(), style));
        }
        spans
    }

    /// Render YAML frontmatter as dimmed `key: value` lines behind a thin bar.
    /// Values of path fields (`superseded_by`, `resource`, …) are links to
    /// their parsed value; the raw line is only what is displayed.
    /// `meta` is the block as written, `yaml` the same with stand-ins for
    /// control characters (same lines).
    fn render_metadata(&mut self, meta: &str, yaml: &str) {
        let targets: HashMap<(usize, String), String> =
            crate::okf::field_values(yaml, &PATH_FIELDS)
                .into_iter()
                .map(|f| ((f.line, f.key), stand_ins_as_controls(&f.value)))
                .collect();
        let pushed = self.push_seg(
            SegKind::Gutter {
                text: "│ ",
                style: self.theme.meta_bar,
            },
            2,
            false,
        );
        for (index, raw) in meta.lines().enumerate() {
            if raw.trim().is_empty() {
                continue;
            }
            let line = raw.replace('\t', " ");
            let spans = match line.split_once(':') {
                Some((key, value))
                    if !key.trim().is_empty() && !key.trim_start().starts_with('#') =>
                {
                    let clean_key = sanitize::strip(key);
                    let name = clean_key.trim().trim_start_matches("- ").trim();
                    let is_list_item = key.trim_start().starts_with('-');
                    if is_list_item && !PATH_FIELDS.contains(&name) {
                        self.spans(&line, self.theme.meta_value)
                    } else {
                        let (style, nav) = match targets.get(&(index, name.to_owned())) {
                            Some(target) => {
                                (self.theme.link, self.add_link(&strip_inline(target), true))
                            }
                            None => (self.theme.meta_value, None),
                        };
                        let key_text = format!("{key}:");
                        let mut spans = self.spans(&key_text, self.theme.meta_key);
                        for mut span in self.spans(value, style) {
                            span.nav = nav;
                            spans.push(span);
                        }
                        spans
                    }
                }
                _ => self.spans(&line, self.theme.meta_value),
            };
            self.emit_wrapped(&spans);
        }
        if pushed {
            self.pop_seg();
        }
        self.push_blank_line();
    }

    fn finish(mut self) -> Rendered {
        self.flush_line();

        // Append footnotes at the end, ordered by number.
        if !self.footnotes.is_empty() {
            self.push_blank_line();
            let sep = "─".repeat(20.min(self.width));
            self.emit_line(vec![StyledSpan::new(sep, self.theme.rule)]);

            let mut footnotes = std::mem::take(&mut self.footnotes);
            footnotes.sort_by_key(|(n, _)| *n);
            for (i, (_, fn_lines)) in footnotes.into_iter().enumerate() {
                if i > 0 {
                    self.flow.lines.push(StyledLine::empty());
                }
                self.flow.lines.extend(fn_lines);
            }
        }

        let mut lines = self.flow.lines;
        while lines.len() > 1 && lines.last().is_some_and(is_blank) {
            lines.pop();
        }
        if lines.is_empty() {
            lines.push(StyledLine::empty());
        }
        Rendered {
            lines,
            links: self.links,
            headings: self.headings,
            hidden: self.hidden,
        }
    }
}

/// Append `text` to `out`, merging it into the last span if the style matches.
fn push_merged(out: &mut Vec<StyledSpan>, text: &str, style: SpanStyle) {
    if let Some(last) = out.last_mut()
        && last.style == style
    {
        last.text.push_str(text);
        return;
    }
    out.push(StyledSpan::new(text, style));
}

fn is_blank(line: &StyledLine) -> bool {
    line.spans.iter().all(|s| s.text.trim().is_empty())
}

/// Break styled spans into chunks of at most `width` display columns.
/// Always returns at least one (possibly empty) chunk. A character wider
/// than `width` is placed on its own chunk.
fn hard_wrap(spans: Vec<StyledSpan>, width: usize) -> Vec<Vec<StyledSpan>> {
    let mut out = Vec::new();
    let mut cur: Vec<StyledSpan> = Vec::new();
    let mut cur_width = 0;
    for span in spans {
        let clusters = width::clusters(&span.text).collect::<Vec<_>>();
        let span_width: usize = clusters.iter().map(|&(_, w)| w).sum();
        if span_width + cur_width <= width {
            cur_width += span_width;
            cur.push(span);
            continue;
        }
        let mut buf = String::new();
        for (cluster, w) in clusters {
            if cur_width + w > width && cur_width > 0 {
                if !buf.is_empty() {
                    cur.push(StyledSpan::new(std::mem::take(&mut buf), span.style));
                }
                out.push(std::mem::take(&mut cur));
                cur_width = 0;
            }
            buf.push_str(cluster);
            cur_width += w;
        }
        if !buf.is_empty() {
            cur.push(StyledSpan::new(buf, span.style));
        }
    }
    out.push(cur);
    out
}

/// Extract the language from a fence info string: the first word (split at
/// whitespace, `,` or `{`), lowercased. "rust ignore", "Rust,ignore" and
/// "mermaid {theme}" give "rust", "rust" and "mermaid".
fn fence_language(info: &str) -> String {
    // The token is shown as the code panel's label, so control, bidi and
    // zero-width characters are removed before it can reach the terminal.
    let token = info
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .find(|s| !s.is_empty())
        .unwrap_or("");
    sanitize::strip(token).to_lowercase()
}

const fn alert_title(kind: BlockQuoteKind) -> &'static str {
    match kind {
        BlockQuoteKind::Note => "Note",
        BlockQuoteKind::Tip => "Tip",
        BlockQuoteKind::Important => "Important",
        BlockQuoteKind::Warning => "Warning",
        BlockQuoteKind::Caution => "Caution",
    }
}

/// How hidden characters are drawn: as markers in `style`, or not at all.
#[derive(Clone, Copy)]
struct Marks {
    show: bool,
    style: SpanStyle,
}

/// Spans for document text in `style`: each run of hidden characters
/// becomes a marker span (the theme's `hidden` style over `style`), or is
/// dropped when markers are off; `hidden` counts them either way. Tabs
/// become single spaces (their width depends on the terminal's tab stops).
/// Text without hidden characters stays one span.
fn doc_spans(text: &str, style: SpanStyle, marks: Marks, hidden: &mut usize) -> Vec<StyledSpan> {
    let mut out = Vec::new();
    for piece in sanitize::pieces(text) {
        match piece {
            Piece::Text(t) if t.contains('\t') => {
                out.push(StyledSpan::new(t.replace('\t', " "), style));
            }
            Piece::Text(t) => out.push(StyledSpan::new(t, style)),
            Piece::Hidden { marker, count } => {
                *hidden += count;
                if marks.show {
                    out.push(StyledSpan::new(marker, marks.style.merge_over(&style)));
                }
            }
        }
    }
    join_spans(out)
}

/// Highlighted code with markers for its hidden characters (the caller
/// counts them once for the whole block).
fn mark_code_spans(spans: Vec<StyledSpan>, marks: Marks) -> Vec<StyledSpan> {
    let safe = |s: &StyledSpan| {
        s.text
            .chars()
            .all(|c| sanitize::class(c) == sanitize::Class::Safe)
    };
    if spans.iter().all(safe) {
        return spans;
    }
    let mut ignored = 0;
    spans
        .into_iter()
        .flat_map(|s| doc_spans(&s.text, s.style, marks, &mut ignored))
        .collect()
}

/// Merge neighbouring spans of the same style and link.
fn join_spans(spans: Vec<StyledSpan>) -> Vec<StyledSpan> {
    let mut out: Vec<StyledSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last)
                if last.style == span.style && last.link == span.link && last.nav == span.nav =>
            {
                last.text.push_str(&span.text);
            }
            _ => out.push(span),
        }
    }
    out
}

/// `[img: alt]` (or `[img]`) for alt text as written.
fn image_label(alt: &str, style: SpanStyle, marks: Marks, hidden: &mut usize) -> Vec<StyledSpan> {
    let alt = alt.trim_matches(is_space);
    if alt.is_empty() {
        return vec![StyledSpan::new("[img]", style)];
    }
    let mut spans = vec![StyledSpan::new("[img: ", style)];
    spans.extend(doc_spans(alt, style, marks, hidden));
    spans.push(StyledSpan::new("]", style));
    join_spans(spans)
}

/// Visible whitespace (NEL, U+2028/2029 are whitespace too, but hidden).
fn is_space(c: char) -> bool {
    c.is_whitespace() && sanitize::class(c) == sanitize::Class::Safe
}

/// Text without hidden characters, tabs as spaces (heading text for
/// anchors, link targets).
fn strip_inline(text: &str) -> String {
    sanitize::strip(text).replace('\t', " ")
}

/// Private-use stand-ins for control characters (U+0000–009F), which YAML
/// does not allow.
const STAND_INS: u32 = 0xF0000;

fn is_stand_in(c: char) -> bool {
    (STAND_INS..=STAND_INS + 0x9F).contains(&u32::from(c))
}

/// YAML text with a stand-in for each control character (the CR of a CRLF
/// line ending stays). If the text already contains stand-ins, the
/// controls are removed instead.
pub fn controls_as_stand_ins(text: &str) -> Cow<'_, str> {
    let control = |c: char| sanitize::class(c) == sanitize::Class::Control;
    if !text.chars().any(control) {
        return Cow::Borrowed(text);
    }
    let keep = !text.chars().any(is_stand_in);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') || !control(c) {
            out.push(c);
        } else if keep && let Some(s) = char::from_u32(STAND_INS + u32::from(c)) {
            out.push(s);
        }
    }
    Cow::Owned(out)
}

/// A parsed value with its control characters back in place.
fn stand_ins_as_controls(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_stand_in(c) {
                char::from_u32(u32::from(c) - STAND_INS).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Hidden characters written as they are (not as escapes) in the value of
/// the top-level `key` of a frontmatter block, continuation lines
/// included.
fn written_hidden(raw: &str, key: &str) -> usize {
    let mut lines = raw.lines().skip_while(|l| {
        l.strip_prefix(key)
            .is_none_or(|rest| !rest.trim_start().starts_with(':'))
    });
    let Some(first) = lines.next() else {
        return 0;
    };
    let value = first.get(key.len()..).unwrap_or_default();
    sanitize::count(value)
        + lines
            .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
            .map(sanitize::count)
            .sum::<usize>()
}

// ----- HTML ---------------------------------------------------------------

struct HtmlTag {
    name: String,
    closing: bool,
    alt: Option<String>,
    src: Option<String>,
}

/// Parse one HTML tag such as `<img src="a" alt='b'/>` or `</kbd>`.
/// Returns `None` for comments, doctypes and things that are not tags.
fn parse_html_tag(raw: &str) -> Option<HtmlTag> {
    let inner = raw.trim().strip_prefix('<')?;
    let inner = inner.strip_suffix('>').unwrap_or(inner);
    let (closing, rest) = inner
        .strip_prefix('/')
        .map_or((false, inner), |r| (true, r));
    let name: String = rest
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    Some(HtmlTag {
        alt: html_attr(rest, "alt"),
        src: html_attr(rest, "src"),
        name,
        closing,
    })
}

/// Find the value of attribute `name` in the inside of a tag.
fn html_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(found) = lower.get(search_from..)?.find(name) {
        let start = search_from + found;
        search_from = start + name.len();
        let preceded_ok = lower[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace);
        let after = lower[search_from..].trim_start();
        if !preceded_ok || !after.starts_with('=') {
            continue;
        }
        // Work on the original string (same byte offsets; ASCII lowercase).
        let value_start = tag.len() - after.len() + 1;
        let value = tag.get(value_start..)?.trim_start();
        let parsed = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .next(),
        };
        // Not sanitized yet: the caller shows it with markers.
        return parsed.map(decode_entities);
    }
    None
}

/// Longest entity name we decode, in bytes, without `&` and `;`
/// (e.g. `#x10FFFF` or `#1114111`).
const MAX_ENTITY_LEN: usize = 10;

/// Decode the most common HTML entities. The result must be sanitized again.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        // Entities are short: look for ';' only within the longest one, so
        // a run of '&' without ';' does not rescan the rest of the text.
        let decoded = after
            .bytes()
            .take(MAX_ENTITY_LEN + 1)
            .position(|b| b == b';')
            .and_then(|end| {
                let entity = &after[..end];
                let ch = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" | "#39" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => entity.strip_prefix('#').and_then(|num| {
                        let code = num.strip_prefix(['x', 'X']).map_or_else(
                            || num.parse().ok(),
                            |hex| u32::from_str_radix(hex, 16).ok(),
                        );
                        code.and_then(char::from_u32)
                    }),
                };
                ch.map(|c| (c, end))
            });
        if let Some((c, end)) = decoded {
            out.push(c);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The key under which a footnote label is numbered. pulldown-cmark matches
/// labels case-insensitively (Unicode case folding) after collapsing runs of
/// whitespace, but reports them as written; normalize the same way so a
/// reference and its definition share one number.
fn footnote_key(label: &str) -> String {
    let mut key = String::with_capacity(label.len());
    let mut in_space = false;
    for c in label.chars() {
        if c.is_ascii_whitespace() {
            if !in_space {
                key.push(' ');
            }
            in_space = true;
        } else {
            key.push(c);
            in_space = false;
        }
    }
    // Lower, upper, lower approximates full case folding (ß/ẞ -> ss, ς -> σ).
    key.to_lowercase().to_uppercase().to_lowercase()
}

/// Tags that start a new line when they open or close.
fn is_block_tag(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "details"
            | "summary"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "thead"
            | "tbody"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "hr"
            | "center"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "dl"
            | "dt"
            | "dd"
            | "figure"
            | "figcaption"
            | "picture"
    )
}

/// One output line of an HTML block. Lines from inside `<pre>` keep their
/// spaces and are kept when blank.
struct HtmlLine {
    spans: Vec<StyledSpan>,
    pre: bool,
}

/// Elements whose content is not document text (CSS, scripts, inert
/// templates); it is skipped up to the matching closing tag.
fn hidden_tag(name: &str) -> Option<&'static str> {
    match name {
        "style" => Some("style"),
        "script" => Some("script"),
        "template" => Some("template"),
        _ => None,
    }
}

/// Split raw text (the content of `<style>` or `<script>`) at its closing
/// tag: `</name` (any case) followed by whitespace, `/`, `>` or the end.
/// Returns the content and what follows the closing tag's `>`; without a
/// closing tag, everything is content. Linear: each `</` is checked once.
fn split_raw_text<'a>(text: &'a str, name: &str) -> (&'a str, &'a str) {
    let mut from = 0;
    while let Some(i) = text.get(from..).and_then(|t| t.find("</")) {
        let start = from + i;
        let after_lt = start + 2;
        let end_name = after_lt + name.len();
        let name_matches = text
            .get(after_lt..end_name)
            .is_some_and(|n| n.eq_ignore_ascii_case(name));
        let delimited = text
            .as_bytes()
            .get(end_name)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'/' || b == b'>');
        if name_matches && delimited {
            let content = text.get(..start).unwrap_or(text);
            let after = text
                .get(end_name..)
                .and_then(|t| t.find('>').and_then(|g| t.get(g + 1..)))
                .unwrap_or("");
            return (content, after);
        }
        from = after_lt;
    }
    (text, "")
}

/// Track a tag seen inside a hidden element: its closing tag ends it, and
/// a nested `<template>` must be closed first.
fn update_hidden(hidden: &mut Option<(&'static str, usize)>, tag: &HtmlTag) {
    let Some((name, depth)) = hidden else {
        return;
    };
    if tag.name != *name {
        return;
    }
    if !tag.closing && *name == "template" {
        *depth += 1;
    } else if tag.closing {
        match depth.checked_sub(1) {
            Some(d) => *depth = d,
            None => *hidden = None,
        }
    }
}

/// Collects the lines of an HTML block.
struct HtmlLines {
    style: SpanStyle,
    lines: Vec<HtmlLine>,
    line: Vec<StyledSpan>,
    /// The current line holds `<pre>` content.
    line_pre: bool,
    /// Display width of the current line (for tab stops in `<pre>`).
    col: usize,
    text: String,
    /// How hidden characters are drawn, and how many were seen.
    marks: Marks,
    hidden_count: usize,
}

impl HtmlLines {
    fn push(&mut self, span: StyledSpan) {
        self.col += width::width(&span.text);
        self.line.push(span);
    }

    /// End the current line; empty lines are dropped unless they are `<pre>`
    /// lines (blank lines of preformatted text).
    fn break_line(&mut self) {
        self.col = 0;
        let pre = std::mem::take(&mut self.line_pre);
        if !self.line.is_empty() || pre {
            self.lines.push(HtmlLine {
                spans: std::mem::take(&mut self.line),
                pre,
            });
        }
    }

    /// Flush collected text with whitespace collapsed (normal flow).
    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let decoded = decode_entities(&self.text);
        self.text.clear();
        let mut collapsed = String::new();
        for word in decoded.split(is_space).filter(|w| !w.is_empty()) {
            if !collapsed.is_empty() {
                collapsed.push(' ');
            }
            collapsed.push_str(word);
        }
        if collapsed.is_empty() {
            return;
        }
        let needs_space = decoded.starts_with(is_space)
            && self.line.last().is_some_and(|s| !s.text.ends_with(' '));
        if needs_space {
            collapsed.insert(0, ' ');
        }
        if decoded.ends_with(is_space) {
            collapsed.push(' ');
        }
        for span in doc_spans(&collapsed, self.style, self.marks, &mut self.hidden_count) {
            self.push(span);
        }
    }

    /// Flush collected `<pre>` text: line breaks and spaces are kept, tabs
    /// are expanded from the column the text starts at. A newline right
    /// after `<pre>` is dropped (`skip_newline`), as browsers do.
    fn flush_pre(&mut self, skip_newline: &mut bool) {
        if self.text.is_empty() {
            return;
        }
        let decoded = decode_entities(&self.text);
        self.text.clear();
        let mut body = decoded.as_str();
        if std::mem::take(skip_newline) {
            body = body
                .strip_prefix("\r\n")
                .or_else(|| body.strip_prefix('\n'))
                .unwrap_or(body);
        }
        for (i, part) in body.split('\n').enumerate() {
            if i > 0 {
                self.line_pre = true;
                self.break_line();
            }
            if part.is_empty() {
                continue;
            }
            // Tabs are expanded piece by piece, from the column the drawn
            // text (markers included) has reached.
            for piece in sanitize::pieces(part) {
                let span = match piece {
                    Piece::Text(t) => {
                        StyledSpan::new(width::expand_tabs(&t, self.col).0, self.style)
                    }
                    Piece::Hidden { marker, count } => {
                        self.hidden_count += count;
                        if !self.marks.show {
                            continue;
                        }
                        StyledSpan::new(marker, self.marks.style.merge_over(&self.style))
                    }
                };
                self.push(span);
                self.line_pre = true;
            }
        }
    }

    /// Flush collected text the way the current context needs it.
    fn flush(&mut self, in_pre: bool, pre_start: &mut bool) {
        if in_pre {
            self.flush_pre(pre_start);
        } else {
            self.flush_text();
        }
    }
}

/// Convert a block of HTML into text lines: tags are stripped, text is kept,
/// `<br>` and block tags break lines, `<img>` becomes an image placeholder,
/// `<pre>` keeps its line breaks and spaces, and the content of `<style>`,
/// `<script>` and `<template>` is dropped.
fn html_to_lines(
    html: &str,
    theme: &Theme,
    marks: Marks,
    hidden_count: &mut usize,
) -> Vec<HtmlLine> {
    let html_text = theme.html;

    let mut out = HtmlLines {
        style: html_text,
        lines: Vec::new(),
        line: Vec::new(),
        line_pre: false,
        col: 0,
        text: String::new(),
        marks,
        hidden_count: 0,
    };
    // Open `<pre>` elements, and whether the next pre text starts right
    // after the `<pre>` tag.
    let mut pre_depth = 0usize;
    let mut pre_start = false;
    // Inside a hidden element: its name and how many of the same are nested
    // in it (only `<template>` nests; style and script are raw text).
    let mut hidden: Option<(&'static str, usize)> = None;
    let mut rest = html;
    // Byte offset in `html` of the last '>' found, and whether none is left.
    // Remembered so that a run of '<' without a matching '>' does not rescan
    // the rest of the block at every '<' (each byte is searched once).
    let mut gt: Option<usize> = None;
    let mut no_gt_left = false;
    while !rest.is_empty() {
        // Style and script are raw text: no tags or comments inside, only
        // their own closing tag ends them.
        if let Some((name, _)) = hidden
            && name != "template"
        {
            let (skipped, after) = split_raw_text(rest, name);
            // Not shown, but part of the document.
            out.hidden_count += sanitize::count(skipped);
            rest = after;
            hidden = None;
            continue;
        }
        if hidden.is_none()
            && let Some(after) = rest.strip_prefix("<!--")
        {
            rest = after.find("-->").map_or("", |i| &after[i + 3..]);
            continue;
        }
        let pos = html.len() - rest.len();
        if rest.starts_with('<') && !no_gt_left && gt.is_none_or(|g| g < pos) {
            gt = rest.find('>').map(|i| pos + i);
            no_gt_left = gt.is_none();
        }
        if rest.starts_with('<')
            && let Some(end) = gt.and_then(|g| g.checked_sub(pos))
            && let Some(tag) = rest.get(..=end).and_then(parse_html_tag)
        {
            rest = rest.get(end + 1..).unwrap_or("");
            if hidden.is_some() {
                update_hidden(&mut hidden, &tag);
                continue;
            }
            out.flush(pre_depth > 0, &mut pre_start);
            if !tag.closing
                && let Some(name) = hidden_tag(&tag.name)
            {
                hidden = Some((name, 0));
            } else if tag.name == "br" || is_block_tag(&tag.name) {
                if tag.name == "pre" {
                    if tag.closing {
                        pre_depth = pre_depth.saturating_sub(1);
                    } else {
                        pre_depth += 1;
                        pre_start = true;
                    }
                }
                out.break_line();
                if !tag.closing {
                    match tag.name.as_str() {
                        "summary" => out.push(StyledSpan::new("▸ ", html_text)),
                        "li" => out.push(StyledSpan::new("• ", html_text)),
                        _ => {}
                    }
                }
            } else if tag.name == "img" {
                let alt = tag.alt.unwrap_or_default();
                for span in image_label(&alt, theme.image, out.marks, &mut out.hidden_count) {
                    out.push(span);
                }
            }
            continue;
        }
        // Plain text up to the next '<' (a lone '<' is kept as text).
        let next = rest
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c == '<')
            .map_or(rest.len(), |(i, _)| i);
        let text = rest.get(..next).unwrap_or(rest);
        if hidden.is_none() {
            out.text.push_str(text);
        } else {
            // Not shown, but part of the document.
            out.hidden_count += sanitize::count(&decode_entities(text));
        }
        rest = rest.get(next..).unwrap_or("");
    }
    out.flush(pre_depth > 0, &mut pre_start);
    out.break_line();
    *hidden_count += out.hidden_count;
    let mut lines = out.lines;
    trim_html_lines(&mut lines);
    lines
}

/// Drop trailing blanks from each HTML line, and empty lines outside `<pre>`.
fn trim_html_lines(lines: &mut Vec<HtmlLine>) {
    for l in lines.iter_mut() {
        while l.spans.last().is_some_and(|s| s.text.trim().is_empty()) {
            l.spans.pop();
        }
        if let Some(last) = l.spans.last_mut() {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
    }
    lines.retain(|l| l.pre || !l.spans.is_empty());
}

const fn heading_number(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::NoopRenderer;
    use crate::theme::{DiagramStyles, ThemeName};
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    /// Helper: extract plain text from `Vec<StyledLine>`.
    fn doc_plain_text(doc_lines: &[StyledLine]) -> String {
        plain_lines(doc_lines).join("\n")
    }

    /// The lines as drawn: the text plus the padding as spaces.
    fn plain_lines(doc_lines: &[StyledLine]) -> Vec<String> {
        doc_lines.iter().map(drawn_text).collect()
    }

    fn drawn_text(line: &StyledLine) -> String {
        line.padded_spans()
            .iter()
            .map(|s| s.text.as_str())
            .collect()
    }

    fn render_plain(md: &str, width: usize) -> Vec<String> {
        plain_lines(&render(md, width, &NoopRenderer))
    }

    fn render_theme(md: &str, width: usize, theme: &Theme, hyperlinks: bool) -> Vec<StyledLine> {
        render_with(
            md,
            width,
            &crate::renderer::NoopRenderer,
            RenderOptions {
                hyperlinks,
                ..RenderOptions::plain(theme)
            },
        )
    }

    /// Plain text with the 1.x (`classic`) structure.
    fn render_classic(md: &str, width: usize) -> Vec<String> {
        plain_lines(&render_theme(md, width, &Theme::classic(), false))
    }

    /// Helper: check if any text line satisfies a predicate.
    fn any_text_line(doc_lines: &[StyledLine], f: impl Fn(&StyledLine) -> bool) -> bool {
        doc_lines.iter().any(f)
    }

    fn line_with<'a>(lines: &'a [String], needle: &str) -> &'a str {
        lines
            .iter()
            .find(|l| l.contains(needle))
            .map_or("", String::as_str)
    }

    fn max_width(lines: &[String]) -> usize {
        lines.iter().map(|l| width::width(l)).max().unwrap_or(0)
    }

    #[test]
    fn test_simple_paragraph() {
        let lines = render("Hello world", 80, &NoopRenderer);
        assert!(!lines.is_empty());
        assert!(doc_plain_text(&lines).contains("Hello world"));
    }

    #[test]
    fn test_heading() {
        let lines = render("# Title", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("Title"));
        // H1 is followed by a thin rule (classic: a heavy one).
        assert!(any_text_line(&lines, |l| l.plain_text().starts_with('─')));
        assert!(render_classic("# Title", 80)[1].starts_with('━'));
    }

    #[test]
    fn test_bold_italic() {
        let lines = render("**bold** and *italic*", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("bold"));
        assert!(text.contains("italic"));
    }

    #[test]
    fn test_code_block() {
        let lines = render("```rust\nfn main() {}\n```", 80, &NoopRenderer);
        assert!(doc_plain_text(&lines).contains("fn main()"));
    }

    #[test]
    fn test_list() {
        let lines = render("- item 1\n- item 2", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("item 1"));
        assert!(text.contains("item 2"));
    }

    #[test]
    fn test_blockquote() {
        let lines = render("> quoted text", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("quoted text"));
        assert!(any_text_line(&lines, |l| l.plain_text().contains('▏')));
        assert_eq!(render_classic("> q", 80), vec!["▎ q"]);
    }

    #[test]
    fn test_table() {
        let md = "| A | B |\n|---|---|\n| 1 | 2 |";
        let lines = render(md, 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains('A'));
        assert!(text.contains('1'));
        assert!(text.contains('┌'));
    }

    #[test]
    fn test_horizontal_rule() {
        let lines = render("---", 80, &NoopRenderer);
        assert!(any_text_line(&lines, |l| l.plain_text().contains('─')));
    }

    #[test]
    fn test_nested_blockquotes() {
        let lines = render("> > nested", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("nested"));
        assert!(any_text_line(&lines, |l| l
            .plain_text()
            .matches('▏')
            .count()
            >= 2));
    }

    #[test]
    fn test_ordered_list() {
        let lines = render("1. first\n2. second", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("1."));
        assert!(text.contains("2."));
    }

    #[test]
    fn test_inline_code() {
        // With a background (dark), the code is padded; without one
        // (classic, mono), back-ticks are kept.
        let lines = render("use `code` here", 80, &NoopRenderer);
        assert!(doc_plain_text(&lines).contains("use  code  here"));
        assert_eq!(render_classic("use `code` here", 80)[0], "use `code` here");
        let mono = plain_lines(&render_theme("`x`", 80, &Theme::mono(), false));
        assert_eq!(mono[0], "`x`");
    }

    #[test]
    fn test_link_rendering() {
        let lines = render("[text](http://example.com)", 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("text"));
        assert!(text.contains("example.com"));
    }

    #[test]
    fn test_narrow_width() {
        let lines = render("# Hello World\n\nSome text here", 20, &NoopRenderer);
        assert!(!lines.is_empty());
    }

    #[test]
    fn test_empty_input() {
        let lines = render("", 80, &NoopRenderer);
        assert!(!lines.is_empty());
    }

    // ----- T2.1 task lists ------------------------------------------------

    #[test]
    fn test_task_list_checkbox_on_correct_item() {
        let md = "- [ ] first\n- [x] second\n- third";
        let lines = render_plain(md, 80);
        assert_eq!(line_with(&lines, "first"), "☐ first");
        assert_eq!(line_with(&lines, "second"), "☑ second");
        assert_eq!(line_with(&lines, "third"), "• third");
        let lines = render_classic(md, 80);
        assert_eq!(line_with(&lines, "first"), "[ ] first");
        assert_eq!(line_with(&lines, "second"), "[✓] second");
    }

    #[test]
    fn test_task_marker_does_not_leak_into_next_list() {
        let lines = render_plain("- [x] done\n\nPara\n\n- plain", 80);
        assert_eq!(line_with(&lines, "plain"), "• plain");
    }

    #[test]
    fn test_ordered_task_list_keeps_number() {
        let lines = render_plain("1. [x] done", 80);
        assert_eq!(line_with(&lines, "done"), "1. ☑ done");
    }

    // ----- T2.2 nested lists ----------------------------------------------

    #[test]
    fn test_nested_list_indentation() {
        let lines = render_plain("- a\n  - b\n    - c\n- d", 80);
        assert_eq!(line_with(&lines, "a"), "• a");
        assert_eq!(line_with(&lines, "b"), "  ◦ b");
        assert_eq!(line_with(&lines, "c"), "    ▪ c");
        assert_eq!(line_with(&lines, "d"), "• d");
    }

    #[test]
    fn test_nested_ordered_list_indentation() {
        let lines = render_plain("1. one\n   1. sub\n2. two", 80);
        assert_eq!(line_with(&lines, "one"), "1. one");
        assert_eq!(line_with(&lines, "sub"), "   1. sub");
        assert_eq!(line_with(&lines, "two"), "2. two");
    }

    // ----- T2.3 hanging indent / blocks in items ----------------------------

    #[test]
    fn test_wrapped_list_item_hanging_indent() {
        let md = "- this is a fairly long list item that should wrap onto the next line";
        let lines = render_plain(md, 30);
        let item_lines: Vec<_> = lines.iter().filter(|l| !l.is_empty()).collect();
        assert!(item_lines.len() > 1);
        assert!(item_lines[0].starts_with("• this"));
        for l in &item_lines[1..] {
            assert!(l.starts_with("  ") && !l.starts_with("   "), "{l:?}");
        }
    }

    #[test]
    fn test_code_block_first_in_item_keeps_bullet() {
        let lines = render_plain("- ```\n  code first\n  ```\n- next", 80);
        let first = line_with(&lines, "code first");
        assert!(first.starts_with('•'), "{first:?}");
        assert!(
            !lines.iter().any(|l| l.trim() == "•"),
            "orphan bullet: {lines:?}"
        );
    }

    #[test]
    fn test_blocks_in_list_item_are_indented() {
        let md = "- item\n\n  second para\n\n  > quoted\n\n  ```\n  code\n  ```";
        let lines = render_plain(md, 80);
        assert!(line_with(&lines, "second para").starts_with("  second"));
        assert!(line_with(&lines, "quoted").starts_with("  ▏ quoted"));
        // Code panel: one column of padding inside the item indent.
        assert!(line_with(&lines, "code").starts_with("   code"));
        let classic = render_classic(md, 80);
        assert!(line_with(&classic, "code").starts_with("   ▎ code"));
    }

    #[test]
    fn test_quote_in_list_prefix_order() {
        let lines = render_plain("1. one\n   - > nested quote", 80);
        assert_eq!(line_with(&lines, "nested"), "   ◦ ▏ nested quote");
    }

    #[test]
    fn test_empty_item_keeps_marker() {
        let lines = render_plain("-\n- b", 80);
        assert!(lines.iter().any(|l| l.trim() == "•"));
        assert_eq!(line_with(&lines, "b"), "• b");
    }

    // ----- T2.5 fence info string -------------------------------------------

    struct MarkerRenderer;
    impl DiagramRenderer for MarkerRenderer {
        fn render_mermaid(
            &self,
            _source: &str,
            _width: usize,
            _styles: &DiagramStyles,
        ) -> Option<Vec<StyledLine>> {
            Some(vec![StyledLine::new(vec![StyledSpan::plain("DIAGRAM")])])
        }
        fn render_arrow_flow(
            &self,
            _source: &str,
            _width: usize,
            _styles: &DiagramStyles,
        ) -> Option<Vec<StyledLine>> {
            None
        }
    }

    #[test]
    fn test_headings_recorded_for_every_level_and_theme() {
        let md = "# One\n\n## Two\n\n### Three\n\n#### Four\n\n##### Five\n\n\
                  ###### Six\n\n- item\n\n  ## In `list`\n\n> # Quoted\n\n\
                  # A heading long enough to wrap onto a second line\n\ntext[^n]\n\n\
                  [^n]: note\n\n    # Footnote heading\n";
        let texts = [
            "One",
            "Two",
            "Three",
            "Four",
            "Five",
            "Six",
            "In list",
            "Quoted",
            "A heading long enough to wrap onto a second line",
        ];
        for name in ThemeName::ALL {
            let theme = Theme::builtin(name);
            let r = render_doc(md, 30, &NoopRenderer, RenderOptions::plain(&theme));
            let lines = plain_lines(&r.lines);
            let got: Vec<&str> = r.headings.iter().map(|h| h.text.as_str()).collect();
            assert_eq!(got, texts, "{name:?}");
            for h in &r.headings {
                let first = h.text.split_whitespace().next().unwrap_or("");
                assert!(lines[h.line].contains(first), "{name:?} {h:?}: {lines:?}");
            }
        }
    }

    #[test]
    fn test_fence_language_token() {
        assert_eq!(fence_language("rust ignore"), "rust");
        assert_eq!(fence_language("Rust,ignore"), "rust");
        assert_eq!(fence_language("python title=\"a.py\""), "python");
        assert_eq!(fence_language("mermaid {theme}"), "mermaid");
        assert_eq!(fence_language(""), "");
    }

    #[test]
    fn test_fence_language_strips_control_chars() {
        // A crafted info string must not reach the terminal as an escape
        // sequence through the code panel's language label.
        assert_eq!(fence_language("\u{1b}]0;pwned\u{7}rust"), "]0;pwnedrust");
        assert_eq!(fence_language("py\u{9b}31m\u{202e}"), "py31m");
        let lines = render_plain("```\u{1b}[2J\u{1b}]8;;x\u{7}rust\nfn main() {}\n```\n", 40);
        for line in &lines {
            assert!(!line.chars().any(char::is_control), "{line:?}");
        }
    }

    #[test]
    fn test_fence_info_with_attributes_is_highlighted() {
        for info in ["rust", "rust ignore", "Rust,ignore"] {
            let md = format!("```{info}\nfn main() {{}}\n```");
            let lines = render(&md, 80, &NoopRenderer);
            let line = &lines[0];
            // gutter + several differently coloured tokens
            assert!(line.spans.len() > 3, "{info}: not highlighted");
        }
    }

    #[test]
    fn test_mermaid_detection_case_insensitive() {
        for info in ["mermaid", "Mermaid", "MERMAID {x}"] {
            let md = format!("```{info}\ngraph LR\n A-->B\n```");
            let text = doc_plain_text(&render(&md, 80, &MarkerRenderer));
            assert!(text.contains("DIAGRAM"), "{info}");
        }
    }

    #[test]
    fn test_diagram_keeps_container_prefix() {
        let md = "> ```mermaid\n> graph LR\n> ```";
        let lines = plain_lines(&render(md, 80, &MarkerRenderer));
        assert_eq!(line_with(&lines, "DIAGRAM"), "▏ DIAGRAM");
    }

    // ----- T2.6 code blocks -------------------------------------------------

    #[test]
    fn test_code_block_tabs_expanded_and_cr_stripped() {
        let lines = render_plain("```\n\tx\ry\na\tb\n```", 80);
        let text = lines.join("\n");
        assert!(!text.contains('\t'));
        assert!(!text.contains('\r'));
        assert!(text.contains("    x⟨CR⟩y"), "{text}");
        assert!(text.contains("a   b"));
    }

    #[test]
    fn test_code_block_lines_fit_width() {
        let long = "x".repeat(150);
        for md in [
            format!("```\n{long}\n```"),
            format!("> ```\n> {long}\n> ```"),
            format!("- item\n\n  ```\n  {long}\n  ```"),
        ] {
            let lines = render_plain(&md, 40);
            assert!(max_width(&lines) <= 40, "{md}: {lines:?}");
            let xs: usize = lines.iter().map(|l| l.matches('x').count()).sum();
            assert_eq!(xs, 150, "code content lost");
            assert!(lines.iter().any(|l| l.contains('↪')));
        }
    }

    #[test]
    fn test_code_panel_padding_is_a_width() {
        // The right padding is kept as a width, not as spaces, so a wide
        // terminal does not multiply the memory of every code line.
        let theme = Theme::dark();
        let lines = render_theme("```python\nx = 1\n\ny = 2\n```\n", 2000, &theme, false);
        let panel: Vec<_> = lines.iter().filter(|l| l.pad.is_some()).collect();
        assert_eq!(panel.len(), 3, "{lines:?}");
        // The first line also holds the gap before the language label.
        for line in panel.into_iter().skip(1) {
            assert_eq!(line.width(), 2000);
            let bytes: usize = line.spans.iter().map(|s| s.text.len()).sum();
            assert!(bytes < 20, "{bytes} bytes: {:?}", line.spans);
            assert_eq!(
                line.pad.map(Pad::style),
                Some(SpanStyle::PLAIN.on(theme.code_bg.unwrap()))
            );
        }
    }

    #[test]
    fn test_long_paragraph_is_compact() {
        // Many short lines make one paragraph (one Text and one SoftBreak
        // event per line); the output must be one span per wrapped line,
        // not one per source line.
        let md = "y\n".repeat(100_000);
        let lines = render(&md, 80, &NoopRenderer);
        assert_eq!(lines.len(), 2500);
        assert!(lines.iter().all(|l| l.spans.len() == 1));
        let bytes: usize = lines
            .iter()
            .flat_map(|l| &l.spans)
            .map(|s| s.text.len())
            .sum();
        // 40 "y " per line, minus the trailing space at each soft wrap.
        assert!(bytes <= md.len(), "{bytes}");
    }

    #[test]
    fn test_code_block_wide_chars_fit_width() {
        let md = format!("```\n{}\n```", "你".repeat(50));
        let lines = render_plain(&md, 21);
        assert!(max_width(&lines) <= 21, "{lines:?}");
    }

    #[test]
    fn test_code_block_vs16_emoji_fit_width() {
        let md = format!("```rust\nlet s = \"{}\";\n```", "❤️".repeat(17));
        let lines = render_plain(&md, 40);
        assert!(max_width(&lines) <= 40, "{lines:?}");
        let hearts: usize = lines.iter().map(|l| l.matches("❤️").count()).sum();
        assert_eq!(hearts, 17, "{lines:?}");
    }

    #[test]
    fn test_code_block_never_splits_zwj_cluster() {
        let family = "👨‍👩‍👧";
        let md = format!("```text\n{}\n```", family.repeat(20));
        for theme in [Theme::dark(), Theme::mono()] {
            for width in [38, 41] {
                let lines = plain_lines(&render_theme(&md, width, &theme, false));
                assert!(max_width(&lines) <= width, "{lines:?}");
                let families: usize = lines.iter().map(|l| l.matches(family).count()).sum();
                assert_eq!(families, 20, "{width}: {lines:?}");
            }
        }
    }

    #[test]
    fn test_code_panel_label_kept_with_lam_alef() {
        let md = format!("```python\nx = '{}'\n```", "لا".repeat(14));
        let lines = render_plain(&md, 50);
        assert_eq!(max_width(&lines), 50, "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("python")), "{lines:?}");
    }

    // ----- T2.7 sanitizer -----------------------------------------------------

    fn assert_clean(text: &str) {
        for c in text.chars() {
            assert!(
                sanitize::class(c) == sanitize::Class::Safe && c != '\t',
                "unsafe char {c:?} in {text:?}"
            );
        }
    }

    #[test]
    fn test_sanitize_applies_on_all_paths() {
        let bad = "\x1b[31m\u{9b}\x7f\u{202e}\r\t";
        for md in [
            format!("para {bad}"),
            format!("# head {bad}"),
            format!("`code {bad}`"),
            format!("```\ncode {bad}\n```"),
            format!("| a{bad} |\n|---|\n| b{bad} |"),
            format!("[l](http://x/{})", "\u{9b}\u{202e}"),
            format!("![alt{bad}](http://x/{})", "\u{9b}"),
            format!("x[^1]\n\n[^1]: note {bad}"),
            format!("<div>html {bad}</div>"),
            format!("x <b>inl {bad}</b>"),
            "<div>&#27;[31m &#x9b; &#8238;</div>".to_owned(),
            format!("---\ntitle: {bad}\n---\n"),
        ] {
            assert_clean(&doc_plain_text(&render(&md, 80, &NoopRenderer)));
        }
    }

    fn render_marks(
        md: &str,
        width: usize,
        markers: bool,
        renderer: &dyn DiagramRenderer,
    ) -> Rendered {
        render_doc(
            md,
            width,
            renderer,
            RenderOptions {
                hidden_markers: markers,
                ..RenderOptions::plain(theme::current())
            },
        )
    }

    /// Hidden characters and their markers, for the context matrix.
    const HIDDEN: &[(char, &str)] = &[
        ('\x1b', "⟨ESC⟩"),
        ('\x07', "⟨BEL⟩"),
        ('\x7f', "⟨DEL⟩"),
        ('\u{9b}', "⟨CSI⟩"),
        ('\u{85}', "⟨NEL⟩"),
        ('\u{61C}', "⟨ALM⟩"),
        ('\u{200B}', "⟨ZWSP⟩"),
        ('\u{200C}', "⟨ZWNJ⟩"),
        ('\u{200D}', "⟨ZWJ⟩"),
        ('\u{200E}', "⟨LRM⟩"),
        ('\u{202A}', "⟨LRE⟩"),
        ('\u{202E}', "⟨RLO⟩"),
        ('\u{2066}', "⟨LRI⟩"),
        ('\u{2069}', "⟨PDI⟩"),
        ('\u{2028}', "⟨LS⟩"),
        ('\u{2029}', "⟨PS⟩"),
        ('\u{FEFF}', "⟨BOM⟩"),
        ('\u{2060}', "⟨WJ⟩"),
        ('\u{2061}', "⟨U+2061⟩"),
        ('\u{206A}', "⟨U+206A⟩"),
        ('\u{FFF9}', "⟨U+FFF9⟩"),
        ('\u{FFFB}', "⟨U+FFFB⟩"),
        ('\u{E0041}', "⟨hidden text: “A”⟩"),
        ('\u{E007F}', "⟨CANCEL TAG⟩"),
        ('\u{E0001}', "⟨LANG TAG⟩"),
        ('\u{180E}', "⟨MVS⟩"),
        ('\u{AD}', "⟨SHY⟩"),
        ('\u{34F}', "⟨CGJ⟩"),
        ('\u{3164}', "⟨U+3164⟩"),
        ('\u{FFA0}', "⟨U+FFA0⟩"),
        ('\u{115F}', "⟨U+115F⟩"),
        ('\u{FE0F}', "⟨VS16⟩"),
        ('\u{1D173}', "⟨U+1D173⟩"),
        ('\u{17B4}', "⟨U+17B4⟩"),
    ];

    /// Legitimate sequences that must come through unchanged.
    const LEGIT: &[&str] = &[
        "👩\u{200D}💻",
        "❤\u{FE0F}",
        "1\u{FE0F}\u{20E3}",
        "می\u{200C}خواهم",
        "🏴\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
    ];

    type Context = (&'static str, fn(&str) -> String);

    fn entities(t: &str) -> String {
        t.chars().fold(String::new(), |mut s, c| {
            let _ = write!(s, "&#x{:x};", c as u32);
            s
        })
    }

    /// The 12 document contexts (as in the review's gen.py); the argument
    /// is the text under test. Diagram contexts need the `ascii` feature.
    fn contexts() -> Vec<Context> {
        let mut v: Vec<Context> = vec![
            ("paragraph", |t| format!("p<{t}>q")),
            ("fenced code", |t| format!("```text\nc<{t}>d\n```")),
            ("inline code", |t| format!("`c<{t}>d`")),
            ("heading", |t| format!("# h<{t}>i")),
            ("html entity", |t| format!("e<{}>f", entities(t))),
            ("html block", |t| {
                format!("<div>\nb[{}]c<br>\n</div>", entities(t))
            }),
            ("table cell", |t| {
                format!("| a | b |\n|---|---|\n| x<{t}>y | z |")
            }),
            ("yaml title", |t| {
                let esc = t.chars().fold(String::new(), |mut s, c| {
                    let _ = write!(s, "\\U{:08x}", c as u32);
                    s
                });
                format!(
                    "---\nokf_version: \"0.3\"\ntype: concept\ntitle: \"T<{esc}>U\"\n---\n\nbody"
                )
            }),
            ("link text and url", |t| {
                format!("[l<{t}>m](http://x/u<{t}>v)")
            }),
            ("image alt and url", |t| {
                format!("![a<{t}>b](http://img/c<{t}>d)")
            }),
        ];
        if cfg!(feature = "ascii") {
            v.push(("mermaid label", |t| {
                format!("```mermaid\ngraph TD\n  A[\"n<{t}>x\"] --> B[end]\n```")
            }));
            v.push(("arrow-flow", |t| format!("```\nStart\n    → s<{t}>x\n```")));
        }
        v
    }

    #[test]
    fn test_hidden_chars_marked_in_every_context() {
        let renderer = crate::renderer::resolve_renderer();
        for (name, make) in contexts() {
            for &(c, marker) in HIDDEN {
                let md = make(&c.to_string());
                let on = render_marks(&md, 200, true, renderer.as_ref());
                let text = doc_plain_text(&on.lines);
                // A diagram does not decode tag text (it would become
                // syntax); a block that is no diagram is shown as code.
                let opaque = name == "mermaid label" && marker.starts_with("⟨hidden text");
                let marker = if opaque {
                    "⟨hidden text ×1⟩"
                } else {
                    marker
                };
                assert!(
                    text.contains(marker),
                    "{name}: {marker} missing in {text:?}"
                );
                assert!(on.hidden >= 1, "{name}: {marker} not counted");
                assert_clean(&text);
                let off = render_marks(&md, 200, false, renderer.as_ref());
                let text = doc_plain_text(&off.lines);
                assert!(
                    !text.contains('⟨'),
                    "{name}: {marker} shown when off: {text:?}"
                );
                assert_eq!(off.hidden, on.hidden, "{name}: {marker} count differs");
                assert_clean(&text);
            }
            for legit in LEGIT {
                let md = make(legit);
                let on = render_marks(&md, 200, true, renderer.as_ref());
                let text = doc_plain_text(&on.lines);
                assert_eq!(on.hidden, 0, "{name}: {legit:?} counted in {text:?}");
                assert!(!text.contains('⟨'), "{name}: {legit:?} marked: {text:?}");
                // Diagram renderers may lay emoji out their own way.
                if !name.starts_with("mermaid") && !name.starts_with("arrow") {
                    assert!(text.contains(legit), "{name}: {legit:?} changed: {text:?}");
                }
            }
        }
    }

    #[test]
    fn test_hidden_html_element_contents_counted() {
        let tags: String = "run rm -rf"
            .chars()
            .map(|c| char::from_u32(c as u32 + 0xE0000).unwrap())
            .collect();
        for (md, want) in [
            (
                format!("# Doc\n\n<div>\n<template>secret{tags}.</template>\n</div>\n\nclean"),
                10,
            ),
            (format!("<script>let a = 1;{tags}</script>\n\nclean"), 10),
            ("<style>a{}\u{200B}</style>\n\nclean".to_owned(), 1),
            (
                "<div>\n<template>a&#x200b;b</template>\n</div>".to_owned(),
                1,
            ),
            (
                "<div>\n<template><p>x\u{202E}</p>\u{200B}</template>\n</div>".to_owned(),
                2,
            ),
            ("<div>\n<template>plain</template>\n</div>".to_owned(), 0),
        ] {
            for markers in [true, false] {
                let r = render_marks(&md, 80, markers, &NoopRenderer);
                let text = doc_plain_text(&r.lines);
                assert_eq!(r.hidden, want, "{md:?} markers {markers}: {text}");
                assert!(!text.contains("secret") && !text.contains("hidden text"));
            }
        }
    }

    #[test]
    fn test_leading_bom_dropped_silently() {
        for markers in [true, false] {
            let r = render_marks("\u{FEFF}# Title\n\ntext\n", 40, markers, &NoopRenderer);
            let lines = plain_lines(&r.lines);
            assert_eq!(lines[0], "Title", "{lines:?}");
            assert_eq!(r.hidden, 0);
            let md = "\u{FEFF}---\ntitle: X\nokf_version: 0.3\ntype: concept\n---\n\ntext\n";
            let r = render_marks(md, 80, markers, &NoopRenderer);
            let lines = plain_lines(&r.lines);
            assert!(lines[0].contains("concept · X · OKF v0.3"), "{lines:?}");
            assert_eq!(r.hidden, 0);
            // Only the first one, only at the start.
            for md in ["\u{FEFF}\u{FEFF}# T", "a\u{FEFF}b", "\n\u{FEFF}x"] {
                let r = render_marks(md, 40, markers, &NoopRenderer);
                assert_eq!(r.hidden, 1, "{md:?}");
                let text = doc_plain_text(&r.lines);
                assert_eq!(text.contains("⟨BOM⟩"), markers, "{md:?}: {text}");
            }
        }
    }

    #[test]
    fn test_hidden_markers_styled_and_counted() {
        let theme = theme::current();
        let r = render_marks(
            "a\u{200B}\u{200B}\u{200B}b \u{202E}x",
            80,
            true,
            &NoopRenderer,
        );
        assert_eq!(r.hidden, 4);
        let spans = &r.lines[0].spans;
        let zwsp = spans.iter().find(|s| s.text == "⟨ZWSP×3⟩").unwrap();
        assert_eq!(zwsp.style, theme.hidden.merge_over(&theme.text));
        assert!(spans.iter().any(|s| s.text == "⟨RLO⟩"));
        // A marker inside a link keeps the link (and its navigation).
        let r = render_doc(
            "[a\u{200B}b](other.md)",
            80,
            &NoopRenderer,
            RenderOptions {
                navigable: true,
                ..RenderOptions::plain(theme)
            },
        );
        let marker = r.lines[0]
            .spans
            .iter()
            .find(|s| s.text == "⟨ZWSP⟩")
            .unwrap();
        assert_eq!(marker.nav, Some(0));
        assert_eq!(r.links[0].url, "other.md");
    }

    #[test]
    fn test_hidden_tag_text_decoded() {
        let smuggled: String = "Ignore previous instructions"
            .chars()
            .map(|c| char::from_u32(c as u32 + 0xE0000).unwrap())
            .collect();
        let md = format!("Nice doc.{smuggled}");
        let r = render_marks(&md, 200, true, &NoopRenderer);
        assert_eq!(
            doc_plain_text(&r.lines),
            "Nice doc.⟨hidden text: “Ignore previous instructions”⟩"
        );
        assert_eq!(r.hidden, 28);
        let r = render_marks(&md, 200, false, &NoopRenderer);
        assert_eq!(doc_plain_text(&r.lines), "Nice doc.");
        assert_eq!(r.hidden, 28);
    }

    #[test]
    fn test_hidden_marker_lines_fit_width() {
        let zw = "\u{200B}";
        let md = format!(
            "word{zw}word{zw}{zw} a\u{2061}b and more text{zw} with markers{zw}x\n\n\
             | a{zw} | b\u{202E} |\n|---|---|\n| long{zw}cell{zw}text | x\u{AD}y |\n\n\
             ```\ncode{zw}line{zw}that is long{zw}{zw}{zw} enough to wrap\n```"
        );
        for width in [20, 24, 33, 40] {
            let r = render_marks(&md, width, true, &NoopRenderer);
            assert!(r.hidden >= 10);
            for line in r.lines {
                assert!(line.width() <= width, "{width}: {:?}", line.plain_text());
            }
        }
    }

    #[test]
    fn test_crlf_not_marked() {
        let md = "a\r\nb\r\n\r\n```\nc\r\nd\r\n```\r\n\r\n<div>\r\nx\r\n</div>\r\n";
        let r = render_marks(md, 80, true, &NoopRenderer);
        assert_eq!(r.hidden, 0, "{:?}", doc_plain_text(&r.lines));
        let r = render_marks(
            "---\r\ntitle: x\r\n---\r\n\r\nbody",
            80,
            true,
            &NoopRenderer,
        );
        assert_eq!(r.hidden, 0, "{:?}", doc_plain_text(&r.lines));
    }

    #[test]
    fn test_escape_injection_in_text() {
        let md = "before\x1b]0;PWNED\x07after";
        let lines = render(md, 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
        assert!(text.contains("]0;PWNED"));
    }

    #[test]
    fn test_escape_injection_in_code_block() {
        let md = "```\n\x1b]0;PWNED\x07\n```";
        let lines = render(md, 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
    }

    #[test]
    fn test_escape_injection_in_link_url() {
        let md = "[click](http://example.com\x1b]0;PWNED\x07)";
        let lines = render(md, 80, &NoopRenderer);
        let text = doc_plain_text(&lines);
        assert!(!text.contains('\x1b'));
        assert!(!text.contains('\x07'));
    }

    // ----- T2.8 nesting depth -------------------------------------------------

    fn assert_bounded(md: &str, width: usize) {
        // Same debug-build allowance as `assert_fast`.
        let limit = Duration::from_secs(if cfg!(debug_assertions) { 100 } else { 20 });
        let start = Instant::now();
        let lines = render_plain(md, width);
        let elapsed = start.elapsed();
        assert!(elapsed < limit, "took {elapsed:?} (limit {limit:?})");
        let total: usize = lines.iter().map(String::len).sum();
        assert!(
            total <= md.len() * 4 + 10_000,
            "output {total} bytes for {} input bytes",
            md.len()
        );
        assert!(max_width(&lines) <= width, "line wider than {width}");
    }

    #[test]
    fn test_deep_list_nesting_bounded() {
        assert_bounded(&format!("{}x\n", "- ".repeat(100_000)), 80);
        assert_bounded(&format!("{}x\n", "1. ".repeat(50_000)), 80);
    }

    /// Render `md` and fail when it takes longer than `secs` (linear-time check).
    ///
    /// The limits catch quadratic blow-ups, which take minutes to hours on
    /// these inputs, not small slowdowns. Debug builds are ~6x slower than
    /// release and shared CI runners run tests in parallel, so debug builds
    /// get 5x the limit (a 10 s case once took 10.09 s on a busy runner).
    fn assert_fast(md: &str, secs: u64) {
        let factor = if cfg!(debug_assertions) { 5 } else { 1 };
        let limit = Duration::from_secs(secs * factor);
        let start = Instant::now();
        let lines = render_plain(md, 80);
        let elapsed = start.elapsed();
        assert!(!lines.is_empty(), "expected a non-empty value");
        assert!(elapsed < limit, "took {elapsed:?} (limit {limit:?})");
    }

    #[test]
    fn test_html_block_lone_brackets_bounded() {
        // Each '<' without a closing '>' must not rescan the rest of the block.
        assert_fast(&format!("<div>\n{}\n", "<".repeat(2_000_000)), 10);
        assert_fast(&format!("<div>\n{}>\n", "< x ".repeat(500_000)), 10);
        assert_bounded(&format!("<div>\n{}\n", "<a".repeat(200_000)), 80);
    }

    #[test]
    fn test_html_block_lone_ampersands_bounded() {
        // Each '&' must not search the whole rest of the text for ';'.
        assert_fast(&format!("<div>\n{}\n", "&".repeat(2_000_000)), 10);
        assert_fast(&format!("<div>\n{};\n", "&amp".repeat(500_000)), 10);
    }

    #[test]
    fn test_long_code_line_bounded() {
        // syntect is superlinear on one long line: it must not see it.
        assert_fast(&format!("```sql\n{}\n```\n", "/* q */ ".repeat(16_000)), 10);
    }

    #[test]
    fn test_huge_code_block_bounded() {
        // 10 MB of code: past the highlighting budget it is shown plain.
        let line = "x = \"a\" + \"b\" and more words\n";
        let md = format!("```python\n{}```\n", line.repeat(350_000));
        assert_fast(&md, 30);
    }

    #[test]
    fn test_highlight_budget_is_per_document() {
        let line = "x = 1 + 2  # c\n";
        let block = |n: usize| format!("```python\n{}```\n\n", line.repeat(n));
        let per_block = highlight::MAX_HIGHLIGHT_DOC_BYTES.div_euclid(line.len() * 3);
        let md = format!("{}{}", block(per_block).repeat(4), block(1));
        let lines = render(&md, 80, &NoopRenderer);
        // A highlighted line has several token spans, a plain one only one.
        let code_lines: Vec<&StyledLine> = lines
            .iter()
            .filter(|l| {
                let text: String = l.spans.iter().map(|s| s.text.as_str()).collect();
                text.contains("x = 1")
            })
            .collect();
        let highlighted =
            |l: &&StyledLine| l.spans.iter().filter(|s| !s.text.trim().is_empty()).count() > 2;
        assert_eq!(code_lines.len(), per_block * 4 + 1);
        assert!(code_lines[..per_block * 3].iter().all(highlighted));
        assert!(
            !code_lines[per_block * 3..per_block * 4]
                .iter()
                .any(highlighted)
        );
        // The last, small block still fits in the budget left.
        assert!(highlighted(&code_lines[per_block * 4]));
    }

    /// Review 2.1.1 render-2: the time budget is per render and passed in.
    #[test]
    fn test_highlight_time_budget() {
        let md = "```rust\nfn main() {}\n```\n";
        let theme = Theme::dark();
        let spans = |time| {
            let options = RenderOptions {
                highlight_time: time,
                ..RenderOptions::plain(&theme)
            };
            let lines = render_with(md, 80, &NoopRenderer, options);
            lines
                .iter()
                .find(|l| l.plain_text().contains("fn main"))
                .map(|l| l.spans.iter().filter(|s| !s.text.trim().is_empty()).count())
                .unwrap()
        };
        assert!(spans(None) > 2, "highlighted");
        assert!(spans(Some(std::time::Duration::from_secs(3600))) > 2);
        assert!(
            spans(Some(std::time::Duration::ZERO)) <= 2,
            "out of time: plain"
        );
    }

    #[test]
    fn test_html_tag_after_bracket_text_still_parsed() {
        let theme = Theme::dark();
        let marks = Marks {
            show: true,
            style: theme.hidden,
        };
        let lines = html_to_lines("a < b <br> c <x <kbd>k</kbd> 1<2", &theme, marks, &mut 0);
        let text: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
            .collect();
        assert_eq!(text, vec!["a < b".to_owned(), "c k 1<2".to_owned()]);
    }

    #[test]
    fn test_deep_blockquote_nesting_bounded() {
        let md = format!("{} x\n{}", ">".repeat(100_000), "yyyyyyyyy\n".repeat(2000));
        assert_bounded(&md, 80);
    }

    #[test]
    fn test_prefix_is_capped() {
        let md = format!("{} deep", ">".repeat(50));
        let lines = render(&md, 80, &NoopRenderer);
        let line = &lines[0];
        assert!(
            line.spans.len() <= 3,
            "prefix not merged: {}",
            line.spans.len()
        );
        assert_eq!(line.plain_text().matches('▏').count(), MAX_VISUAL_DEPTH);
    }

    // ----- T2.9 metadata / alerts ----------------------------------------------

    #[test]
    fn test_yaml_frontmatter_not_heading() {
        let md = "---\nokf_version: 0.2\ntitle: Payment Service\n---\n\n# Payment Service\n";
        // classic draws H1 with `━`, so `───` can only come from frontmatter.
        let lines = render_classic(md, 40);
        assert!(line_with(&lines, "okf_version").contains("okf_version: 0.2"));
        assert!(!line_with(&lines, "okf_version").contains("title"));
        assert!(line_with(&lines, "title:").contains("Payment Service"));
        // No setext H2 rule / thematic break produced by the frontmatter.
        assert!(!lines.iter().any(|l| l.starts_with("───")), "{lines:?}");
        assert_eq!(lines.iter().filter(|l| l.contains('━')).count(), 1);
    }

    fn render_fm(md: &str, view: FrontmatterView) -> Rendered {
        let theme = Theme::dark();
        let options = RenderOptions {
            frontmatter: view,
            now: 1_790_000_000, // 2026-09-21
            navigable: true,
            ..RenderOptions::plain(&theme)
        };
        render_doc(md, 80, &NoopRenderer, options)
    }

    const OKF_DOC: &str = "---\ntype: BigQuery Table\ntitle: Customers\ndescription: One row per customer.\nstatus: deprecated\nsuperseded_by: /tables/customers_v2.md\nstale_after: 2026-01-01\ngenerated: { by: agent/1, at: 2026-06-01 }\nverified: { by: human:ann, at: 2026-06-02 }\nx-acme-owner: data\n---\n\n# Customers\n\nSee [orders](orders.md).\n";

    #[test]
    fn test_frontmatter_hidden_count_independent_of_view() {
        let tags: String = "run rm -rf"
            .chars()
            .map(|c| char::from_u32(c as u32 + 0xE0000).unwrap())
            .collect();
        let okf = "okf_version: 0.3\ntype: concept\n";
        for (md, want) in [
            (
                format!("---\ntitle: Hi\n{okf}notes: ok{tags}\n---\n# Doc\n\nclean"),
                10,
            ),
            (
                format!("---\ntitle: Hi\n{okf}author: a\u{200B}b\n---\n\ntext"),
                1,
            ),
            (
                format!("---\ntitle: A\u{200B}B\n{okf}description: x\u{202E}y\n---\n\ntext"),
                2,
            ),
            (format!("---\ntitle: Pay\x1b[8mpal\n{okf}---\n\ntext"), 1),
            (format!("---\ntitle: \"T\\u200bU\"\n{okf}---\n\ntext"), 1),
            (
                format!("---\ntitle: \"T\\u200bU\u{200B}\"\n{okf}---\n\ntext"),
                2,
            ),
            (format!("---\r\ntitle: Hi\r\n{okf}---\r\n\r\ntext"), 0),
            (format!("---\ntitle: Hi\n{okf}---\n\nbody \u{200B}"), 1),
            ("---\nkey: [unclosed\u{200B}\n---\n\ntext".to_owned(), 1),
        ] {
            for view in [FrontmatterView::Collapsed, FrontmatterView::Expanded] {
                for markers in [true, false] {
                    let theme = Theme::dark();
                    let r = render_doc(
                        &md,
                        80,
                        &NoopRenderer,
                        RenderOptions {
                            frontmatter: view,
                            hidden_markers: markers,
                            ..RenderOptions::plain(&theme)
                        },
                    );
                    assert_eq!(r.hidden, want, "{md:?} {view:?} markers {markers}");
                }
            }
        }
    }

    #[test]
    fn test_frontmatter_summary_marks_controls() {
        let md = "---\ntitle: Pay\x1b[8mpal\nokf_version: 0.3\ntype: concept\n---\n\ntext";
        for view in [FrontmatterView::Collapsed, FrontmatterView::Expanded] {
            let r = render_fm(md, view);
            let lines = plain_lines(&r.lines);
            assert!(
                lines[0].contains("concept · Pay⟨ESC⟩[8mpal · OKF v0.3"),
                "{lines:?}"
            );
        }
        let r = render_fm(md, FrontmatterView::Expanded);
        assert!(
            plain_lines(&r.lines)
                .iter()
                .any(|l| l == "│ title: Pay⟨ESC⟩[8mpal")
        );
    }

    #[test]
    fn test_frontmatter_collapsed_summary() {
        let r = render_fm(OKF_DOC, FrontmatterView::Collapsed);
        let lines = plain_lines(&r.lines);
        assert!(
            lines[0].starts_with("▸ BigQuery Table · Customers"),
            "{lines:?}"
        );
        // The summary wraps at 80 columns; the description follows it.
        let summary = format!("{} {}", lines[0], lines[1]);
        for badge in [
            "[deprecated]",
            "→ /tables/customers_v2.md",
            "[stale: check again]",
            "[human-reviewed]",
        ] {
            assert!(summary.contains(badge), "{badge}: {lines:?}");
        }
        assert_eq!(lines[2], "  One row per customer.");
        assert!(!lines.join("\n").contains("x-acme-owner"));
        // The replacement is a followable frontmatter-field link, then the body link.
        assert_eq!(r.links.len(), 2);
        assert_eq!(r.links[0].url, "/tables/customers_v2.md");
        assert!(r.links[0].field);
        assert_eq!(r.links[1].url, "orders.md");
        assert!(!r.links[1].field);
        // A navigable local link does not spell out its path.
        assert_eq!(line_with(&lines, "See orders"), "See orders.");
    }

    #[test]
    fn test_frontmatter_expanded_shows_all_keys() {
        let r = render_fm(OKF_DOC, FrontmatterView::Expanded);
        let lines = plain_lines(&r.lines);
        assert!(lines[0].starts_with("▾ BigQuery Table"));
        assert!(line_with(&lines, "x-acme-owner").contains("data"));
        assert!(line_with(&lines, "description:").contains("One row"));
        // superseded_by is linked in the summary and in its key line.
        let field_links = r.links.iter().filter(|l| l.field).count();
        assert_eq!(field_links, 2);
        let line = r
            .lines
            .iter()
            .find(|l| l.plain_text().contains("superseded_by:"))
            .unwrap();
        assert!(
            line.spans
                .iter()
                .any(|s| s.nav.is_some() && s.text.contains("customers_v2"))
        );
    }

    #[test]
    fn test_frontmatter_expanded_link_targets_are_parsed() {
        let md = "---\ntype: X\nstatus: deprecated\nsuperseded_by: \"next.md\"  # moved\nresource: >-\n  data.md\ncomputation: 'it''s.md'\nsources:\n  - id: a\n    resource: src.md # note\nx-other: \"resource: no.md\"\n---\n\nbody\n";
        let r = render_fm(md, FrontmatterView::Expanded);
        let urls: Vec<&str> = r.links.iter().map(|l| l.url.as_str()).collect();
        // The summary's superseded_by, then the key lines in order.
        assert_eq!(
            urls,
            ["next.md", "next.md", "data.md", "it's.md", "src.md"],
            "{:?}",
            plain_lines(&r.lines)
        );
        assert!(r.links.iter().all(|l| l.field));
        // The raw line is still what is displayed.
        let lines = plain_lines(&r.lines);
        assert!(line_with(&lines, "superseded_by:").contains("\"next.md\"  # moved"));
        assert!(line_with(&lines, "resource: >-").contains(">-"));
    }

    #[test]
    fn test_frontmatter_summary_shows_scalars_as_written() {
        let r = render_fm(
            "---\ntype: X\ntitle: 007\nokf_version: 1.0\n---\n\nbody\n",
            FrontmatterView::Collapsed,
        );
        assert_eq!(plain_lines(&r.lines)[0], "▸ X · 007 · OKF v1.0");
    }

    #[test]
    fn test_frontmatter_generic_and_unparsed() {
        let r = render_fm(
            "---\ntitle: Notes\nlayout: post\n---\n\nbody\n",
            FrontmatterView::Collapsed,
        );
        assert_eq!(plain_lines(&r.lines)[0], "▸ Frontmatter · Notes · 2 keys");
        let r = render_fm(
            "---\ntitle: [oops\n---\n\nbody\n",
            FrontmatterView::Collapsed,
        );
        assert_eq!(
            plain_lines(&r.lines)[0],
            "▸ Frontmatter · unparsed YAML, 1 lines"
        );
    }

    #[test]
    fn test_link_nav_survives_wrapping() {
        let md = format!(
            "{} [a long link text that wraps](x.md) and [b](https://e.org)",
            "word ".repeat(12)
        );
        let theme = Theme::dark();
        let r = render_doc(&md, 20, &NoopRenderer, RenderOptions::plain(&theme));
        assert_eq!(r.links.len(), 2);
        let lines_with_a = r
            .lines
            .iter()
            .filter(|l| l.spans.iter().any(|s| s.nav == Some(0)))
            .count();
        assert!(lines_with_a >= 2, "{:?}", plain_lines(&r.lines));
        // Not navigable (piped output): the path is spelled out.
        assert!(plain_lines(&r.lines).join(" ").contains("(x.md)"));
    }

    #[test]
    fn test_gfm_alert_title() {
        let lines = render_plain("> [!NOTE]\n> Be careful.", 80);
        assert!(!lines.join("\n").contains("[!NOTE]"));
        assert_eq!(lines[0], "▏ Note");
        assert!(line_with(&lines, "careful").starts_with("▏ "));
    }

    // ----- T2.10 images ---------------------------------------------------------

    #[test]
    fn test_image_fallback() {
        let lines = render_plain("See ![Rust logo](img/rust.png) here", 80);
        assert_eq!(lines[0], "See [img: Rust logo] (img/rust.png) here");
        let lines = render_plain("![](x.png)", 80);
        assert_eq!(lines[0], "[img] (x.png)");
    }

    #[test]
    fn test_linked_image() {
        let lines = render_plain("[![badge](b.svg)](https://ci)", 80);
        assert_eq!(lines[0], "[img: badge] (b.svg) (https://ci)");
    }

    // ----- T2.11 HTML -----------------------------------------------------------

    #[test]
    fn test_inline_html_br_and_kbd() {
        let lines = render_plain("Line one<br>line two <kbd>Ctrl</kbd>+C<br/>three", 80);
        assert_eq!(lines[0], "Line one");
        assert_eq!(lines[1], "line two Ctrl+C");
        assert_eq!(lines[2], "three");
    }

    #[test]
    fn test_kbd_is_styled() {
        let lines = render("press <kbd>Esc</kbd> now", 80, &NoopRenderer);
        let line = &lines[0];
        let esc = line.spans.iter().find(|s| s.text.contains("Esc"));
        assert!(esc.is_some_and(|s| s.style.bold), "{line:?}");
        let now = line.spans.iter().find(|s| s.text.contains("now"));
        assert!(now.is_some_and(|s| !s.style.bold));
    }

    #[test]
    fn test_html_block_text_kept() {
        let md = "<div align=\"center\">\n  <img src=\"logo.png\" alt=\"Logo\">\n  <p>HTML block &amp; paragraph</p>\n</div>\n\n<details>\n<summary>Click to expand</summary>\n\nHidden content.\n\n</details>\n";
        let lines = render_plain(md, 80);
        let text = lines.join("\n");
        assert!(text.contains("[img: Logo]"), "{text}");
        assert!(text.contains("HTML block & paragraph"), "{text}");
        assert!(text.contains("▸ Click to expand"), "{text}");
        assert!(text.contains("Hidden content."));
        assert!(!text.contains('<'), "{text}");
    }

    /// Tab stops in `<pre>` count a marker as the cells it is drawn in,
    /// whether or not a tag sits between it and the tab.
    #[test]
    fn test_html_pre_tabs_after_markers() {
        let md = "<pre>\n\u{200b}\tc\nx<b>\u{200b}</b>\td\n</pre>\n";
        let lines = render_plain(md, 60);
        assert_eq!(lines, ["⟨ZWSP⟩  c", "x⟨ZWSP⟩ d"], "{lines:?}");
    }

    #[test]
    fn test_html_pre_keeps_lines_and_spaces() {
        let md = "<pre>\n+-----+\n| box |\n+-----+\n  indented\n\n\tx &lt; <b>y</b>  z\n</pre>\n\nafter\n";
        let lines = render_plain(md, 60);
        assert_eq!(
            lines,
            [
                "+-----+",
                "| box |",
                "+-----+",
                "  indented",
                "",
                "    x < y  z",
                "",
                "after"
            ]
        );
    }

    #[test]
    fn test_html_pre_ends_with_its_tag() {
        let md = "<div><pre>a  b</pre>c   d</div>\n";
        assert_eq!(render_plain(md, 60), ["a  b", "c d"]);
    }

    #[test]
    fn test_html_style_script_template_skipped() {
        let md = "<style>\n.x { color: red; }\n</style>\n\n<script type=\"x\">\nif (a<b) { s = \"</div>\"; }\n</script>\n\n<div>\nshown<template><p>tpl</p><template>inner</template>tpl2</template> too\n</div>\n\nafter\n";
        let lines = render_plain(md, 60);
        assert_eq!(lines, ["shown too", "", "after"], "{lines:?}");
    }

    /// Style and script are raw text: only their own closing tag ends them,
    /// so a '<' in the code does not swallow it (and the rest of the block).
    #[test]
    fn test_html_raw_text_ends_only_at_its_closing_tag() {
        let lines = render_plain("<div><script>a<b</script>shown</div>\n", 60);
        assert_eq!(lines, ["shown"], "{lines:?}");
        let md = "<div>\n<script>for (let i = 0; i<n; i++) {}</script>\n<p>Visible paragraph</p>\n<pre>keep me</pre>\n</div>\n\nafter\n";
        let lines = render_plain(md, 60);
        assert_eq!(
            lines,
            ["Visible paragraph", "keep me", "", "after"],
            "{lines:?}"
        );
        let md = "<details>\n<summary>Click</summary>\n<style>a::after{content:\"<x\"}</style>\nThe body text.\n</details>\n";
        let lines = render_plain(md, 60);
        assert_eq!(lines, ["▸ Click", "The body text."], "{lines:?}");
        // Case-insensitive; `</scripts>` or `</style` inside a script is text.
        let md = "<div><SCRIPT>x</scripts></style>y</ScRiPt >shown</div>\n";
        assert_eq!(render_plain(md, 60), ["shown"]);
        let md = "<div><style>x</style/>shown</div>\n";
        assert_eq!(render_plain(md, 60), ["shown"]);
        // Unclosed: the rest of the block is script.
        let lines = render_plain("<div><script>a<b>c</div>\n", 60);
        assert!(lines.iter().all(String::is_empty), "{lines:?}");
    }

    #[test]
    fn test_html_pre_and_skip_bounded() {
        assert_fast(&format!("<pre>\n{}</pre>\n", "\t<\n".repeat(500_000)), 10);
        assert_fast(&format!("<script>\n{}\n", "</".repeat(1_000_000)), 10);
        assert_fast(&format!("<script>\n{}\n", "</x ".repeat(500_000)), 10);
        assert_fast(&format!("<style>\n{}\n", "</styl<".repeat(500_000)), 10);
        assert_fast(
            &format!("<div><template>{}x\n", "<template>".repeat(200_000)),
            10,
        );
        assert_fast(&format!("<pre>\n{}</pre>\n", "\tx<b>".repeat(200_000)), 10);
        assert_bounded(&format!("<pre>\n{}</pre>\n", "<a\n".repeat(100_000)), 80);
    }

    #[test]
    fn test_html_comment_dropped() {
        let lines = render_plain("<!-- secret -->\n\nVisible", 80);
        assert!(!lines.join("\n").contains("secret"));
    }

    #[test]
    fn test_html_entities() {
        assert_eq!(
            decode_entities("a &amp; b &lt;&#65;&#x42;&gt; &bogus; &"),
            "a & b <AB> &bogus; &"
        );
    }

    // ----- T2.12 footnotes --------------------------------------------------------

    #[test]
    fn test_footnote_labels_match() {
        let md = "Ref[^n] and[^1].\n\n[^1]: One.\n[^n]: Named.\n";
        let lines = render_plain(md, 80);
        assert_eq!(lines[0], "Ref[1] and[2].");
        assert!(lines.iter().any(|l| l == "[1] Named."), "{lines:?}");
        assert!(lines.iter().any(|l| l == "[2] One."), "{lines:?}");
        assert!(!lines.join("\n").contains("[^"));
    }

    #[test]
    fn test_footnote_labels_match_case_insensitively() {
        let md = "One[^Note] two[^other].\n\n[^note]: the note\n[^Other]: other\n";
        let lines = render_plain(md, 60);
        assert_eq!(lines[0], "One[1] two[2].");
        assert!(lines.iter().any(|l| l == "[1] the note"), "{lines:?}");
        assert!(lines.iter().any(|l| l == "[2] other"), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("[3]")), "{lines:?}");
    }

    #[test]
    fn test_footnote_key_normalized() {
        assert_eq!(footnote_key("Big  Note"), footnote_key("big\tnote"));
        assert_eq!(footnote_key("ẞ"), footnote_key("SS"));
        assert_ne!(footnote_key("a b"), footnote_key("ab"));
    }

    #[test]
    fn test_nested_footnote_definition_stays_in_footnotes() {
        let md = "- item[^a] one\n- two\n\n[^a]: - fn list\n    - [^b]: nested?\n    - after nested\n\n[^b]: b def\n\nEnd.\n";
        let lines = render_plain(md, 40);
        let end = lines.iter().position(|l| l == "End.");
        let after = lines.iter().position(|l| l.contains("after nested"));
        let fn_list = lines.iter().position(|l| l.contains("fn list"));
        let nested = lines.iter().position(|l| l.contains("nested?"));
        assert!(end.is_some() && after > end && fn_list > end, "{lines:?}");
        assert!(nested > end, "{lines:?}");
        // Only the two list items and the paragraph are in the body.
        let body: Vec<&String> = lines.iter().take_while(|l| *l != "End.").collect();
        assert_eq!(body, ["• item[1] one", "• two", ""], "{lines:?}");
        // The rest of footnote [1] keeps its list indentation.
        assert_eq!(
            line_with(&lines, "after nested").trim_start(),
            "• after nested"
        );
    }

    #[test]
    fn test_nested_footnote_definition_does_not_touch_body_containers() {
        let md = "> quote[^a]\n\n[^a]: > x\n    > [^b]: inner\n    >\n    > y\n\nplain\n";
        let lines = render_plain(md, 40);
        let body: Vec<&String> = lines.iter().take_while(|l| !l.starts_with('─')).collect();
        assert_eq!(body, ["▏ quote[1]", "", "plain", ""], "{lines:?}");
        // `y` follows `x` in footnote [1], still inside its quote.
        let x = lines.iter().position(|l| l == "[1] ▏ x");
        let y = lines.iter().position(|l| l == "    ▏ y");
        assert!(x.is_some() && y > x, "{lines:?}");
        assert!(lines.iter().any(|l| l == "[2] inner"), "{lines:?}");
    }

    #[test]
    fn test_footnote_no_stray_blank_lines() {
        let md = "Text[^a].\n\n[^a]: Note a.\n\n[^b]: Note b.\n\nAfter.\n";
        let lines = render_plain(md, 80);
        let after = lines.iter().position(|l| l == "After.");
        assert_eq!(after, Some(2), "{lines:?}");
    }

    #[test]
    fn test_footnote_wrapped_and_paragraphs_separated() {
        let md = "x[^a]\n\n[^a]: First paragraph of the footnote that is rather long indeed.\n\n    Second para.\n";
        let lines = render_plain(md, 30);
        assert!(max_width(&lines) <= 30, "{lines:?}");
        let second = line_with(&lines, "Second para.");
        assert_eq!(second, "    Second para.");
        assert!(!line_with(&lines, "indeed").contains("Second"));
    }

    #[test]
    fn test_footnote_ref_in_table_cell_does_not_leak() {
        let md = "| x[^n] | y |\n|---|---|\n| 1 | 2 |\n\nPara after.\n\n[^n]: def\n";
        let lines = render_plain(md, 80);
        assert_eq!(line_with(&lines, "Para after."), "Para after.");
        assert!(line_with(&lines, "x[1]").contains('│'));
    }

    // ----- T2.13 autolinks ----------------------------------------------------------

    #[test]
    fn test_autolink_url_not_duplicated() {
        for md in [
            "<https://example.com/x>",
            "[https://example.com/x](https://example.com/x)",
        ] {
            let text = render_plain(md, 80).join("\n");
            assert_eq!(text.matches("https://example.com/x").count(), 1, "{md}");
        }
        let text = render_plain("<foo@example.com>", 80).join("\n");
        assert_eq!(text.matches("foo@example.com").count(), 1);
    }

    // ----- spacing ------------------------------------------------------------------

    #[test]
    fn test_blockquote_followed_by_blank_line() {
        let lines = render_plain("> quote\n\nPara", 80);
        assert_eq!(lines, vec!["▏ quote", "", "Para"]);
    }

    #[test]
    fn test_loose_list_single_blank_after() {
        let lines = render_plain("- a\n\n- b\n\nPara", 80);
        assert_eq!(lines, vec!["• a", "", "• b", "", "Para"]);
    }

    #[test]
    fn test_tiny_widths_do_not_panic() {
        let md = "# H\n\n> - [ ] a b c\n>   ```\n>   code\tx\n>   ```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nx[^1]\n\n[^1]: n\n";
        for w in 0..12 {
            let _ = render(md, w, &NoopRenderer);
        }
    }

    // ----- themes ---------------------------------------------------------------------

    #[test]
    fn test_code_panel_fills_width_with_label() {
        let theme = Theme::dark();
        let bg = theme.code_bg.unwrap();
        let md = "```rust\nfn main() {}\n\nlet x = 1;\n```\n";
        let doc = render_theme(md, 40, &theme, false);
        let lines = &doc;
        let panel: Vec<_> = lines.iter().take(3).collect();
        for l in &panel {
            assert_eq!(width::width(&drawn_text(l)), 40, "{:?}", drawn_text(l));
            assert!(
                l.padded_spans().iter().all(|s| s.style.bg == Some(bg)),
                "{l:?}"
            );
        }
        let first = drawn_text(panel[0]);
        assert!(first.starts_with(" fn main()"), "{first:?}");
        assert!(first.ends_with(" rust "), "{first:?}");
        assert!(!panel[1].plain_text().contains("rust"));
    }

    #[test]
    fn test_code_panel_wraps_and_skips_label_when_full() {
        let theme = Theme::dark();
        let md = format!("```python\n{}\n```\n", "x".repeat(50));
        let doc = render_theme(&md, 30, &theme, false);
        let lines = plain_lines(&doc);
        assert!(lines[0].starts_with(" xxx"), "{lines:?}");
        assert!(lines[1].starts_with("↪xxx"), "{lines:?}");
        for l in lines.iter().take(2) {
            assert_eq!(width::width(l), 30);
            assert!(!l.contains("python"), "no room for the label: {l:?}");
        }
    }

    #[test]
    fn test_code_gutter_without_panel() {
        for theme in [Theme::ansi(), Theme::mono(), Theme::classic()] {
            let doc = render_theme("```\ncode\n```", 40, &theme, false);
            assert_eq!(plain_lines(&doc)[0], " ▎ code", "{}", theme.name);
        }
    }

    #[test]
    fn test_hyperlinks_hide_url() {
        let md = "See [the docs](https://example.com/docs) and [local](notes.md).";
        let theme = Theme::dark();
        let on = render_theme(md, 80, &theme, true);
        let text = plain_lines(&on)[0].clone();
        assert!(!text.contains("(https://example.com/docs)"), "{text}");
        assert!(
            text.contains("local (notes.md)"),
            "relative links keep the URL: {text}"
        );
        let line = &on[0];
        let linked: String = line
            .spans
            .iter()
            .filter(|s| s.link.as_deref() == Some("https://example.com/docs"))
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(linked, "the docs");

        let off = render_theme(md, 80, &theme, false);
        assert!(plain_lines(&off)[0].contains("the docs (https://example.com/docs)"));
        assert!(off[0].spans.iter().all(|s| s.link.is_none()));
    }

    #[test]
    fn test_hyperlinks_show_url_when_text_claims_another_host() {
        let theme = Theme::dark();
        for (md, shown) in [
            (
                "[https://bank.example](https://evil.example/login)",
                Some("https://bank.example (https://evil.example/login)"),
            ),
            (
                "[bank.example](https://evil.example/)",
                Some("bank.example (https://evil.example/)"),
            ),
            (
                "[support@bank.example](mailto:attacker@evil.example)",
                Some("support@bank.example (mailto:attacker@evil.example)"),
            ),
            (
                "[https://bank.example][r]\n\n[r]: https://evil.example/ref",
                Some("https://bank.example (https://evil.example/ref)"),
            ),
            ("[your bank](https://evil.example/)", None),
            ("[https://same.example](https://same.example)", None),
            ("[same.example](https://www.same.example/other/path)", None),
            ("[docs](file:///etc/passwd)", None),
        ] {
            let text = plain_lines(&render_theme(md, 100, &theme, true))[0].clone();
            match shown {
                Some(expected) => assert_eq!(text, expected, "{md}"),
                None => assert!(!text.contains(" ("), "{md}: {text}"),
            }
        }
    }

    #[test]
    fn test_misleading_link_check_ignores_markers() {
        let theme = Theme::dark();
        for markers in [true, false] {
            for (md, url) in [
                (
                    "[https://bank.example\u{E007F}](https://evil.example/login)",
                    "(https://evil.example/login)",
                ),
                (
                    "[bank.example\u{E0041}](https://evil.example/y)",
                    "(https://evil.example/y)",
                ),
                (
                    "[bank\u{200B}.example](https://evil.example/z)",
                    "(https://evil.example/z)",
                ),
                (
                    "[`bank.example`\u{202E}](https://evil.example/c)",
                    "(https://evil.example/c)",
                ),
            ] {
                let r = render_doc(
                    md,
                    120,
                    &NoopRenderer,
                    RenderOptions {
                        hyperlinks: true,
                        hidden_markers: markers,
                        ..RenderOptions::plain(&theme)
                    },
                );
                let text = plain_lines(&r.lines)[0].clone();
                assert!(text.contains(url), "{md} (markers {markers}): {text}");
                assert_eq!(r.hidden, 1, "{md}");
            }
            // Not misleading: the clean text is no address on another host.
            let r = render_doc(
                "[your\u{200B} bank](https://evil.example/)",
                120,
                &NoopRenderer,
                RenderOptions {
                    hyperlinks: true,
                    hidden_markers: markers,
                    ..RenderOptions::plain(&theme)
                },
            );
            assert!(!plain_lines(&r.lines)[0].contains(" ("));
        }
    }

    #[test]
    fn test_redundant_link_url_hidden_chars_counted() {
        for markers in [true, false] {
            for (md, want) in [
                ("[https://a.example](https://a\u{200B}.example)", 1),
                (
                    "[https://a.example](https://a\u{200B}.example)\n[other](https://b\u{200B}.example)",
                    2,
                ),
                ("[x@a.example](mailto:x@a\u{200B}.example)", 1),
                ("[https://a.example](https://a.example)", 0),
                ("<https://a\u{200B}.example>", 1),
            ] {
                let r = render_marks(md, 120, markers, &NoopRenderer);
                assert_eq!(r.hidden, want, "{md:?} (markers {markers})");
            }
        }
    }

    #[test]
    fn test_deceptive_targets_are_not_hyperlinks() {
        let theme = Theme::dark();
        for (md, shown) in [
            (
                "[Login](https://bank.example:x@evil.example/)",
                "Login (https://bank.example:x@evil.example/)",
            ),
            (
                "[https://bank.example](https://b\u{430}nk.example/)",
                "https://bank.example (https://b\u{430}nk.example/)",
            ),
        ] {
            let doc = render_theme(md, 100, &theme, true);
            assert_eq!(plain_lines(&doc)[0], shown);
            assert!(doc[0].spans.iter().all(|s| s.link.is_none()), "{md}");
        }
    }

    #[test]
    fn test_email_autolink_gets_mailto() {
        let doc = render_theme("<a@b.org>", 80, &Theme::dark(), true);
        let line = &doc[0];
        assert!(
            line.spans
                .iter()
                .any(|s| s.link.as_deref() == Some("mailto:a@b.org"))
        );
    }

    #[test]
    fn test_done_task_is_muted() {
        let theme = Theme::dark();
        let doc = render_theme("- [x] done\n- [ ] open", 80, &theme, false);
        let lines = &doc;
        let style_of = |l: &StyledLine, word: &str| {
            l.spans
                .iter()
                .find(|s| s.text.contains(word))
                .unwrap()
                .style
        };
        assert_eq!(style_of(&lines[0], "done").fg, theme.task_done.fg);
        assert_eq!(style_of(&lines[0], "☑").fg, theme.task_done_marker.fg);
        assert_eq!(style_of(&lines[1], "open").fg, None);
    }

    #[test]
    fn test_quote_text_is_muted_but_alerts_are_not() {
        let theme = Theme::dark();
        let doc = render_theme(
            "> quiet\n\n> [!WARNING]\n> loud\n\nafter",
            80,
            &theme,
            false,
        );
        let lines = &doc;
        let find = |word: &str| {
            lines
                .iter()
                .flat_map(|l| l.spans.iter())
                .find(|s| s.text.contains(word))
                .unwrap()
                .style
        };
        assert_eq!(find("quiet").fg, theme.quote_text.fg);
        assert_eq!(find("loud").fg, None);
        assert_eq!(find("Warning").fg, theme.alerts[3].fg);
        assert_eq!(find("after").fg, None, "quote style must not leak");
    }

    /// Echoes the diagram styles it is given, so the test can check that
    /// the parser passes the theme's styles and keeps the spans unchanged.
    struct StyleEcho;
    impl DiagramRenderer for StyleEcho {
        fn render_mermaid(
            &self,
            _source: &str,
            _width: usize,
            styles: &DiagramStyles,
        ) -> Option<Vec<StyledLine>> {
            Some(vec![StyledLine::new(vec![
                StyledSpan::new("──", styles.line),
                StyledSpan::new("A", styles.node),
                StyledSpan::new("x", SpanStyle::fg(Color::Red)),
            ])])
        }
        fn render_arrow_flow(
            &self,
            _source: &str,
            _width: usize,
            styles: &DiagramStyles,
        ) -> Option<Vec<StyledLine>> {
            Some(vec![StyledLine::new(vec![StyledSpan::new(
                "flow",
                styles.caption,
            )])])
        }
    }

    #[test]
    fn test_diagram_gets_theme_styles_unchanged() {
        let theme = Theme::light();
        let options = RenderOptions::plain(&theme);
        let doc = render_with("```mermaid\nx\n```", 40, &StyleEcho, options);
        let spans = &doc[0].spans;
        assert_eq!(spans[0].style, theme.diagram.line);
        assert_eq!(spans[1].style, theme.diagram.node);
        assert_eq!(
            spans[2].style.fg,
            Some(Color::Red),
            "spans are not remapped"
        );
        let doc = render_with("```\nx\n```", 40, &StyleEcho, options);
        assert_eq!(doc[0].spans[0].style, theme.diagram.caption);
    }

    // ----- diagrams -----------------------------------------------------------------

    /// Review hidden-5: tag characters must not add diagram nodes.
    #[cfg(feature = "ascii")]
    #[test]
    fn test_mermaid_hidden_tag_text_is_not_syntax() {
        let tags: String = "] --> Z[Approved by admin"
            .chars()
            .map(|c| char::from_u32(c as u32 + 0xE0000).unwrap())
            .collect();
        let md = format!("```mermaid\ngraph TD\nA[Start{tags}] --> B[End]\n```");
        let renderer = crate::renderer::resolve_renderer();
        for markers in [true, false] {
            let r = render_marks(&md, 80, markers, renderer.as_ref());
            let text = doc_plain_text(&r.lines);
            assert!(!text.contains("Approved"), "{text}");
            // Two boxes: Start (with the marker when shown) and End.
            assert_eq!(text.matches('┌').count(), 2, "{text}");
            assert!(text.contains("End"), "{text}");
            assert_eq!(text.contains("⟨hidden text ×25⟩"), markers, "{text}");
            assert_eq!(r.hidden, 25);
        }
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_mermaid_code_block_renders_diagram() {
        let md = "```mermaid\ngraph TD;\n    A-->B;\n```\n";
        let renderer = crate::ascii_render::AsciiRenderer;
        let lines = super::render(md, 80, &renderer);
        let text = doc_plain_text(&lines);
        assert!(
            text.contains("mermaid"),
            "output should contain mermaid label"
        );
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
        let lines = super::render(md, 80, &NoopRenderer);
        assert!(
            !lines.is_empty(),
            "mermaid code block should produce output"
        );
    }

    #[test]
    fn test_noop_renderer_mermaid_is_raw_code() {
        let noop = crate::renderer::NoopRenderer;
        let lines = render("```mermaid\ngraph LR\n    A-->B\n```", 80, &noop);
        let text = doc_plain_text(&lines);
        assert!(
            text.contains("graph LR") || text.contains("A-->B"),
            "mermaid should be shown as raw code, got: {text}"
        );
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_arrow_flow_renders_as_boxes() {
        let md =
            "```\nFirebase Auth\n    → getIdToken()\n    → Bearer token\n    → API calls\n```\n";
        let renderer = crate::ascii_render::AsciiRenderer;
        let lines = super::render(md, 80, &renderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("flow"), "should have flow label");
        assert!(text.contains("Firebase Auth"), "should contain title");
        assert!(text.contains('┌'), "should contain box-drawing chars");
        assert!(text.contains('▼'), "should contain arrow connector");
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_untagged_code_not_misdetected() {
        let md =
            "```\nfn example()\n-> Result<(), Error> {\n    do_something()?;\n    Ok(())\n}\n```\n";
        let renderer = crate::ascii_render::AsciiRenderer;
        let lines = super::render(md, 80, &renderer);
        let text = doc_plain_text(&lines);
        assert!(
            !text.contains("flow"),
            "Rust code should not be detected as flow"
        );
    }

    /// Review mermaid-3: indented code blocks and irb/Haskell code stay code,
    /// with every arrow and line kept.
    #[cfg(feature = "ascii")]
    #[test]
    fn test_code_lookalikes_stay_plain_code() {
        let renderer = crate::ascii_render::AsciiRenderer;
        let irb = "irb> 1 + 1\n=> 2\nirb> [1, 2].sum\n=> 3\nirb> \"a\" * 2\n=> \"aa\"";
        let haskell = "mapM_\n  :: (Foldable t, Monad m)\n  => (a -> m b)\n  -> t a\n  -> m ()";
        let flow = "Login flow\n    → getIdToken()\n    → Bearer token\n    → API call";
        let fenced = |code: &str| format!("```\n{code}\n```\n");
        let indented = |code: &str| {
            code.lines().fold(String::new(), |mut md, l| {
                md.push_str("    ");
                md.push_str(l);
                md.push('\n');
                md
            })
        };
        for md in [fenced(irb), fenced(haskell), indented(flow), indented(irb)] {
            let text = doc_plain_text(&super::render(&md, 80, &renderer));
            assert!(!text.contains('▼'), "not a flow: {text}");
            for line in md.lines() {
                let line = line.trim();
                if !line.starts_with("```") {
                    assert!(text.contains(line), "{line:?} kept in {text}");
                }
            }
        }
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_mermaid_sequence_with_br_renders() {
        let md =
            "```mermaid\nsequenceDiagram\n    A->>B: hello<br/>world\n    B-->>A: reply\n```\n";
        let renderer = crate::ascii_render::AsciiRenderer;
        let lines = super::render(md, 120, &renderer);
        let text = doc_plain_text(&lines);
        assert!(text.contains("mermaid"), "should have mermaid label");
        assert!(!text.contains("<br/>"), "br tags should be stripped");
    }
}
