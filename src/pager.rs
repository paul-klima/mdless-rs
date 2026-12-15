//! Interactive pager: terminal setup/teardown, event loop, and frame drawing.
//!
//! Most logic is pure and unit-tested: status-bar layout ([`compose_status`]),
//! line clipping ([`clip_segments`]), search-highlight overlay
//! ([`line_segments`]) and the state machine ([`Pager::handle_action`]).
//! Each frame is built into a `Vec<u8>` and written with a single flush
//! inside synchronized-output mode (`CSI ? 2026 h/l`); identical frames are
//! not re-sent. Linked spans are
//! wrapped in OSC 8 hyperlinks when the terminal supports them.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::{
    cursor,
    event::{self, Event, KeyEventKind},
    execute, queue,
    style::{Attribute, ContentStyle, PrintStyledContent, StyledContent},
    terminal::{self, ClearType},
};

use crate::help;
use crate::input::{self, Action, InputMode};
use crate::links::{self, Resolved};
use crate::parser::{FrontmatterView, Heading};
use crate::renderer::DiagramRenderer;
use crate::sanitize;
use crate::search::{Jump, SearchState};
use crate::style::{Document, Output, SpanStyle, StyledLine};
use crate::termcaps::Caps;
use crate::theme::{ColorDepth, Theme};
use crate::width::{self, truncate_start_with_ellipsis, truncate_with_ellipsis};

/// How long the event loop blocks before re-checking signal flags.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// After SIGHUP the event loop gets this long to restore the terminal and
/// quit; then the process is ended anyway (a hung-up tty makes crossterm
/// spin inside `event::poll`, so the loop may never see the flag).
#[cfg(unix)]
const HANGUP_GRACE: Duration = Duration::from_millis(500);
/// How long the hangup watchdog waits for its terminal restore.
#[cfg(unix)]
const HANGUP_RESTORE_TIMEOUT: Duration = Duration::from_millis(300);
/// Upper bound on events drained in one batch (resize coalescing).
const MAX_EVENT_BATCH: usize = 4096;
/// Upper bound for a numeric count prefix.
const MAX_COUNT: usize = 9_999_999;
/// Upper bound on the search query length (chars).
const MAX_QUERY_CHARS: usize = 1024;
/// Minimum cells kept for the file name before optional status parts are dropped.
const MIN_NAME_CELLS: usize = 12;
/// Maximum cells the search query may take in the status bar.
const MAX_STATUS_QUERY_CELLS: usize = 24;
/// Documents kept on the back stack.
const MAX_HISTORY: usize = 100;

// ---------------------------------------------------------------------------
// Status bar (pure)
// ---------------------------------------------------------------------------

/// The status bar split into the main text and a dim help hint. The combined
/// display width never exceeds `width - 1`, so the last cell of the last row
/// is never written (which could scroll the screen).
#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusLine {
    text: String,
    /// Byte length of the left part (` name`) of `text`.
    name_len: usize,
    hint: String,
}

#[cfg(test)]
impl StatusLine {
    fn width(&self) -> usize {
        width::width(&self.text) + width::width(&self.hint)
    }
}

/// `"{top}-{bottom}/{total} {marker}"` where the marker is `ALL` (everything
/// visible), `TOP`, `END` (last line visible) or the percentage of the
/// document above the *bottom* visible line.
#[allow(clippy::integer_division)]
fn position_text(offset: usize, viewport: usize, total: usize) -> String {
    if total == 0 {
        return "(empty)".to_owned();
    }
    let top = (offset + 1).min(total);
    let bottom = offset.saturating_add(viewport.max(1)).min(total).max(top);
    let marker = match (offset == 0, bottom == total) {
        (true, true) => "ALL".to_owned(),
        (false, true) => "END".to_owned(),
        (true, false) => "TOP".to_owned(),
        (false, false) => format!("{}%", bottom.saturating_mul(100) / total),
    };
    format!("{top}-{bottom}/{total} {marker}")
}

/// Lay out `left` (file name, or a message) and the right-hand parts so the
/// result fits `width - 1` cells. Parts are dropped in this order: the help
/// hint, the search info; then the left text is truncated (file names from
/// the left with `…`, messages from the right) and finally everything is
/// clipped.
fn compose_status(
    left: &str,
    left_is_message: bool,
    search: Option<&str>,
    position: &str,
    show_hint: bool,
    width: usize,
) -> StatusLine {
    compose_status_keeping(left, left_is_message, search, position, show_hint, width, 0)
}

/// [`compose_status`], keeping the first `keep` cells of a message (the
/// host of a Tab message) visible: the hint, the search info and then the
/// position are dropped before the message is cut into them.
fn compose_status_keeping(
    left: &str,
    left_is_message: bool,
    search: Option<&str>,
    position: &str,
    show_hint: bool,
    width: usize,
    keep: usize,
) -> StatusLine {
    let avail = width.saturating_sub(1);
    let left_width = width::width(left);
    // The kept part, and a cell for `…` if the rest is cut.
    let kept = if keep < left_width {
        keep + 1
    } else {
        left_width
    };
    let min_left = left_width.min(MIN_NAME_CELLS).max(kept);

    // (search info, hint, position)
    let mut candidates: Vec<(Option<&str>, bool, bool)> = Vec::with_capacity(4);
    if search.is_some() {
        if show_hint {
            candidates.push((search, true, true));
        }
        candidates.push((search, false, true));
    } else if show_hint {
        candidates.push((None, true, true));
    }
    candidates.push((None, false, true));
    if keep > 0 {
        candidates.push((None, false, false));
    }

    let mut chosen = (String::new(), String::new());
    for (i, &(search_part, with_hint, with_position)) in candidates.iter().enumerate() {
        let right = match (search_part, with_position) {
            (_, false) => String::new(),
            (None, true) => format!("{position} "),
            (Some(s), true) => format!("{s}  {position} "),
        };
        let hint = if with_hint {
            format!(" {} ", "h:help")
        } else {
            String::new()
        };
        // Two spaces between the left text and what follows, if anything.
        let gap = if right.is_empty() && hint.is_empty() {
            0
        } else {
            2
        };
        let need = 1 + min_left + gap + width::width(&right) + width::width(&hint);
        chosen = (right, hint);
        if need <= avail || i + 1 == candidates.len() {
            break;
        }
    }
    let (right, hint) = chosen;

    let gap = if right.is_empty() && hint.is_empty() {
        0
    } else {
        2
    };
    let left_space = avail.saturating_sub(1 + gap + width::width(&right) + width::width(&hint));
    let left_text = if left_is_message {
        truncate_with_ellipsis(left, left_space)
    } else {
        truncate_start_with_ellipsis(left, left_space)
    };
    let mut text = format!(" {left_text}");
    let name_len = text.len();
    let pad =
        avail.saturating_sub(width::width(&text) + width::width(&right) + width::width(&hint));
    text.push_str(&" ".repeat(pad));
    text.push_str(&right);

    if width::width(&text) + width::width(&hint) > avail {
        let text = truncate_with_ellipsis(&text, avail);
        StatusLine {
            name_len: name_len.min(text.len()),
            text,
            hint: String::new(),
        }
    } else {
        StatusLine {
            text,
            name_len,
            hint,
        }
    }
}

/// The search prompt (`/query`), showing the tail of a long query, padded to
/// `width - 1` cells. Returns the text and the cursor column.
fn compose_prompt(query: &str, width: usize) -> (String, usize) {
    let avail = width.saturating_sub(1);
    if avail == 0 {
        return (String::new(), 0);
    }
    // One cell for '/', one for the cursor.
    let shown = truncate_start_with_ellipsis(query, avail.saturating_sub(2));
    let mut text = format!("/{shown}");
    let cursor_col = width::width(&text);
    text.push_str(&" ".repeat(avail.saturating_sub(cursor_col)));
    (text, cursor_col)
}

/// `1 hidden character`, `4 hidden characters`.
fn hidden_count_text(n: usize) -> String {
    format!("{n} hidden character{}", if n == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------------------
// Line drawing (pure)
// ---------------------------------------------------------------------------

/// A piece of a line: text, its style and its OSC 8 hyperlink target.
type Segment<'a> = (&'a str, ContentStyle, Option<&'a str>);

/// OSC 8: end the current hyperlink.
const OSC8_CLOSE: &[u8] = b"\x1b]8;;\x1b\\";

/// How the pager draws: the theme and what the terminal supports.
#[derive(Clone, Copy)]
struct Look {
    theme: &'static Theme,
    out: Output,
    hyperlinks: bool,
}

impl Look {
    fn new(theme: &'static Theme, caps: &Caps) -> Self {
        let mono = caps.no_color || theme.is_mono();
        Self {
            theme,
            out: Output {
                depth: if mono { ColorDepth::Mono } else { caps.depth },
                styled_underline: caps.styled_underline && !mono,
            },
            hyperlinks: caps.hyperlinks,
        }
    }

    /// No colours: matches and the status bar use reverse video.
    fn mono(self) -> bool {
        self.out.depth == ColorDepth::Mono
    }

    /// Style of a status-bar role.
    fn status(self, role: SpanStyle) -> ContentStyle {
        if self.mono() {
            with_attr(ContentStyle::new(), Attribute::Reverse)
        } else {
            role.to_content_style(self.out)
        }
    }
}

fn with_attr(mut cs: ContentStyle, attr: Attribute) -> ContentStyle {
    cs.attributes.set(attr);
    cs
}

/// Style for a search match. Without colours, matches use reverse video
/// (the current match also bold + underlined) so they stay visible.
fn highlight_style(base: SpanStyle, current: bool, look: Look) -> ContentStyle {
    if look.mono() {
        let cs = with_attr(base.to_content_style(look.out), Attribute::Reverse);
        if current {
            with_attr(with_attr(cs, Attribute::Bold), Attribute::Underlined)
        } else {
            cs
        }
    } else {
        let role = if current {
            look.theme.search_current
        } else {
            look.theme.search_match
        };
        role.merge_over(&base).to_content_style(look.out)
    }
}

/// Style for the selected link: the theme's role, reverse video without colours.
fn selected_link_style(base: SpanStyle, look: Look) -> ContentStyle {
    if look.mono() {
        with_attr(base.to_content_style(look.out), Attribute::Reverse)
    } else {
        look.theme
            .link_selected
            .merge_over(&base)
            .to_content_style(look.out)
    }
}

/// Split a line's spans into styled segments, overlaying search matches
/// (`(start, end, is_current)` byte ranges into the line's plain text).
fn line_segments<'a>(
    line: &'a StyledLine,
    matches: &[(usize, usize, bool)],
    selected: Option<u32>,
    look: Look,
) -> Vec<Segment<'a>> {
    let mut out = Vec::with_capacity(line.spans.len() + matches.len() * 2);
    // Matches cover whole clusters: a cluster is never split (measured or
    // drawn in two pieces).
    let snapped: Vec<(usize, usize, bool)> = if matches.is_empty() {
        Vec::new()
    } else {
        let ranges: Vec<(usize, usize)> = matches.iter().map(|&(s, e, _)| (s, e)).collect();
        width::snap_to_clusters(&line.plain_text(), &ranges)
            .into_iter()
            .zip(matches)
            .map(|((s, e), &(_, _, current))| (s, e, current))
            .collect()
    };
    let mut span_start = 0;
    for span in &line.spans {
        let base = if span.nav.is_some() && span.nav == selected {
            selected_link_style(span.style, look)
        } else {
            span.style.to_content_style(look.out)
        };
        let target = span.link.as_deref();
        let span_end = span_start + span.text.len();
        let slice = |a: usize, b: usize| span.text.get(a - span_start..b - span_start);
        let mut pos = span_start;
        for &(ms, me, current) in &snapped {
            if me <= pos || ms >= span_end {
                continue;
            }
            if ms > pos {
                if let Some(t) = slice(pos, ms) {
                    out.push((t, base, target));
                }
                pos = ms;
            }
            let end = me.min(span_end);
            if let Some(t) = slice(pos, end) {
                out.push((t, highlight_style(span.style, current, look), target));
            }
            pos = end;
        }
        if pos < span_end
            && let Some(t) = slice(pos, span_end)
        {
            out.push((t, base, target));
        }
        span_start = span_end;
    }
    out
}

/// Clip segments to `width` display cells. A wide character that would
/// straddle the edge is dropped. Returns the kept segments and their width.
fn clip_segments<'a>(segments: &[Segment<'a>], width: usize) -> (Vec<Segment<'a>>, usize) {
    let mut out = Vec::with_capacity(segments.len());
    let mut used = 0;
    for &(text, style, link) in segments {
        let (fit, w) = width::fit_prefix(text, width - used);
        if !fit.is_empty() {
            out.push((fit, style, link));
        }
        used += w;
        if fit.len() < text.len() {
            break;
        }
    }
    (out, used)
}

// ---------------------------------------------------------------------------
// Headings and links
// ---------------------------------------------------------------------------

/// GitHub-style anchors for headings: the slug, with `-1`, `-2`, … appended
/// to repeated slugs.
fn heading_anchors(headings: &[Heading]) -> Vec<(String, usize)> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    headings
        .iter()
        .map(|Heading { line, text }| {
            let slug = links::slug(text);
            let n = seen.entry(slug.clone()).or_insert(0);
            let anchor = if *n == 0 { slug } else { format!("{slug}-{n}") };
            *n += 1;
            (anchor, *line)
        })
        .collect()
}

/// The first line of every link, in document order: `(line, link index)`.
fn link_lines(document: &Document) -> Vec<(usize, u32)> {
    let mut seen = vec![false; document.links.len()];
    let mut out = Vec::new();
    for (i, line) in document.lines.iter().enumerate() {
        for nav in line.spans.iter().filter_map(|s| s.nav) {
            if let Some(slot) = seen.get_mut(nav as usize)
                && !*slot
            {
                *slot = true;
                out.push((i, nav));
            }
        }
    }
    out
}

/// Status-bar name of a document: `bundle:/path` inside an OKF bundle.
fn document_name(path: &Path, given: Option<&str>, root: Option<&Path>) -> String {
    let in_bundle = root.and_then(|root| {
        let rel = path
            .canonicalize()
            .ok()?
            .strip_prefix(root)
            .ok()?
            .to_path_buf();
        let name = root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Some(format!("{name}:/{}", rel.display()))
    });
    sanitize::for_display(
        &in_bundle
            .unwrap_or_else(|| given.map_or_else(|| path.display().to_string(), str::to_owned)),
    )
}

// ---------------------------------------------------------------------------
// Scroll math (pure)
// ---------------------------------------------------------------------------

/// Offset that makes `line` visible: unchanged if it already is, otherwise
/// the line is centred.
#[allow(clippy::integer_division)]
fn reveal_offset(offset: usize, line: usize, viewport: usize, max: usize) -> usize {
    let viewport = viewport.max(1);
    if line >= offset && line < offset + viewport {
        offset
    } else {
        line.saturating_sub(viewport / 2).min(max)
    }
}

// ---------------------------------------------------------------------------
// Terminal setup / teardown
// ---------------------------------------------------------------------------

/// Restore the terminal. Every step is attempted even if an earlier one fails.
fn restore_terminal() {
    let mut out = io::stdout();
    let _ = execute!(out, terminal::EndSynchronizedUpdate);
    let _ = execute!(
        out,
        crossterm::style::SetAttribute(Attribute::Reset),
        crossterm::style::ResetColor
    );
    let _ = execute!(out, cursor::Show);
    let _ = execute!(out, terminal::EnableLineWrap);
    let _ = execute!(out, terminal::LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

/// Restore the terminal from another thread right before the process ends,
/// best effort: the restoring thread keeps stdout locked afterwards so the
/// event loop cannot draw over the restored screen, and a terminal that
/// does not take the output (stalled, gone) delays the exit by at most
/// [`HANGUP_RESTORE_TIMEOUT`].
#[cfg(unix)]
fn restore_terminal_before_exit() {
    let (done, finished) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("restore".to_owned())
        .spawn(move || {
            let _stdout = io::stdout().lock();
            restore_terminal();
            let _ = done.send(());
            // Hold the lock until the process ends.
            loop {
                std::thread::park();
            }
        });
    if spawned.is_ok() {
        let _ = finished.recv_timeout(HANGUP_RESTORE_TIMEOUT);
    }
}

/// Raw mode + alternate screen, restored on drop.
struct TerminalGuard {
    active: bool,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        let mut guard = Self { active: false };
        guard.activate()?;
        Ok(guard)
    }

    fn activate(&mut self) -> io::Result<()> {
        // Drop any stale saved state (after an external stop/continue the
        // shell may have reset the tty), so raw mode really is re-applied.
        let _ = terminal::disable_raw_mode();
        terminal::enable_raw_mode()?;
        self.active = true;
        execute!(
            io::stdout(),
            terminal::EnterAlternateScreen,
            terminal::DisableLineWrap,
            cursor::Hide
        )
    }

    fn deactivate(&mut self) {
        if self.active {
            restore_terminal();
            self.active = false;
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.deactivate();
    }
}

type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static>;

/// Installs a panic hook that restores the terminal before the previous hook
/// prints the panic message, so the message lands on the normal screen and
/// not in the alternate screen in raw mode ([`TerminalGuard`] only runs
/// later, while unwinding). The previous hook is reinstalled on drop.
///
/// A panic that reaches this hook ends the pager: nothing in the pager
/// catches it. The only caught panics are the diagram renderer's
/// (`mermaid::catch_silently`), which swaps in a silent hook first, so this
/// hook never runs for them and the terminal stays set up.
struct PanicHookGuard {
    original: Arc<PanicHook>,
}

impl PanicHookGuard {
    fn install() -> Self {
        let original: Arc<PanicHook> = Arc::new(std::panic::take_hook());
        let chained = Arc::clone(&original);
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            chained(info);
        }));
        Self { original }
    }
}

impl Drop for PanicHookGuard {
    fn drop(&mut self) {
        // set_hook panics when called while panicking.
        if !std::thread::panicking() {
            let original = Arc::clone(&self.original);
            std::panic::set_hook(Box::new(move |info| original(info)));
        }
    }
}

/// Signal flags: SIGTERM/SIGHUP/SIGINT end the pager (after restoring the
/// terminal), SIGTSTP suspends it, SIGCONT forces a re-setup and redraw.
/// SIGHUP additionally starts a watchdog that ends the process after
/// [`HANGUP_GRACE`] if the event loop has not quit by then.
#[cfg(unix)]
struct Signals {
    terminate: Arc<std::sync::atomic::AtomicUsize>,
    suspend: Arc<AtomicBool>,
    resumed: Arc<AtomicBool>,
    ids: Vec<signal_hook::SigId>,
    hangup: signal_hook::iterator::Handle,
}

#[cfg(unix)]
impl Signals {
    fn install() -> io::Result<Self> {
        use signal_hook::consts::{SIGCONT, SIGHUP, SIGINT, SIGTERM, SIGTSTP};
        use signal_hook::flag;

        let mut hangup = signal_hook::iterator::Signals::new([SIGHUP])?;
        let mut signals = Self {
            terminate: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            suspend: Arc::new(AtomicBool::new(false)),
            resumed: Arc::new(AtomicBool::new(false)),
            ids: Vec::new(),
            hangup: hangup.handle(),
        };
        // Hangup watchdog: once the terminal is gone the event loop can be
        // stuck in crossterm (read() = 0 forever), so do not wait for it.
        // A SIGHUP can also come from `kill -HUP` while the terminal is
        // alive and the loop is busy (a long re-render), so restore the
        // terminal first; on a dead terminal that just fails.
        std::thread::Builder::new()
            .name("hangup".to_owned())
            .spawn(move || {
                if hangup.forever().next().is_some() {
                    std::thread::sleep(HANGUP_GRACE);
                    restore_terminal_before_exit();
                    let _ = signal_hook::low_level::emulate_default_handler(SIGHUP);
                    std::process::exit(128 + SIGHUP);
                }
            })?;
        for sig in [SIGTERM, SIGHUP, SIGINT] {
            let value = usize::try_from(sig).unwrap_or(usize::MAX);
            let id = flag::register_usize(sig, Arc::clone(&signals.terminate), value)?;
            signals.ids.push(id);
        }
        let id = flag::register(SIGTSTP, Arc::clone(&signals.suspend))?;
        signals.ids.push(id);
        let id = flag::register(SIGCONT, Arc::clone(&signals.resumed))?;
        signals.ids.push(id);
        Ok(signals)
    }

    fn take_terminate(&self) -> Option<i32> {
        match self.terminate.swap(0, Ordering::SeqCst) {
            0 => None,
            v => Some(i32::try_from(v).unwrap_or(signal_hook::consts::SIGTERM)),
        }
    }

    fn take_suspend(&self) -> bool {
        self.suspend.swap(false, Ordering::SeqCst)
    }

    fn take_resumed(&self) -> bool {
        self.resumed.swap(false, Ordering::SeqCst)
    }
}

#[cfg(unix)]
impl Drop for Signals {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            signal_hook::low_level::unregister(id);
        }
        // Ends the watchdog thread (its `forever()` returns `None`).
        self.hangup.close();
    }
}

#[cfg(not(unix))]
struct Signals;

#[cfg(not(unix))]
impl Signals {
    #[allow(clippy::unnecessary_wraps)]
    const fn install() -> io::Result<Self> {
        Ok(Self)
    }
    const fn take_terminate(&self) -> Option<i32> {
        None
    }
    const fn take_suspend(&self) -> bool {
        false
    }
    const fn take_resumed(&self) -> bool {
        false
    }
}

/// Terminate the process the way `sig` would by default (so the parent sees
/// "killed by signal"); falls back to exit status `128 + sig`.
pub fn exit_with_signal(sig: i32) -> std::process::ExitCode {
    #[cfg(unix)]
    {
        let _ = signal_hook::low_level::emulate_default_handler(sig);
    }
    std::process::ExitCode::from(u8::try_from(128 + sig).unwrap_or(1))
}

// ---------------------------------------------------------------------------
// Pager
// ---------------------------------------------------------------------------

/// What the event loop should do after an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Continue,
    Redraw,
    Suspend,
    Quit,
}

/// A document left by following a link (the back stack).
/// Where a page on the back stack gets its text from.
enum PageSource {
    /// Read again from the page's path on Back, so the stack holds paths,
    /// not whole documents; `len` and `hash` identify the text that was
    /// shown.
    File { len: usize, hash: u64 },
    /// Kept in memory: stdin, or a path that is not a regular file (a FIFO
    /// cannot be read twice).
    Text(String),
}

impl PageSource {
    fn new(path: Option<&Path>, text: String) -> Self {
        match path {
            Some(path) if std::fs::metadata(path).is_ok_and(|m| m.is_file()) => Self::File {
                len: text.len(),
                hash: text_hash(&text),
            },
            _ => Self::Text(text),
        }
    }
}

/// A hash of a document's text, to tell whether it changed.
fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

struct Page {
    source: PageSource,
    path: Option<PathBuf>,
    display_name: String,
    bundle_root: Option<PathBuf>,
    frontmatter: FrontmatterView,
    scroll_offset: usize,
    selected: Option<u32>,
}

pub struct Pager {
    markdown: String,
    /// The file shown (`None` for stdin): base for relative links.
    path: Option<PathBuf>,
    /// Root of the OKF bundle the file belongs to: links stay inside it.
    bundle_root: Option<PathBuf>,
    /// Sanitised file name for the status bar.
    display_name: String,
    frontmatter: FrontmatterView,
    history: Vec<Page>,
    look: Look,
    renderer: Box<dyn DiagramRenderer>,
    document: Document,
    headings: Vec<usize>,
    /// Heading anchors (`#slug`) and their lines.
    anchors: Vec<(String, usize)>,
    /// First line of every link, in document order.
    links: Vec<(usize, u32)>,
    /// The link selected with Tab (an index into `document.links`).
    selected: Option<u32>,
    term_width: usize,
    term_height: usize,
    viewport_height: usize,
    scroll_offset: usize,
    mode: InputMode,
    search_state: Option<SearchState>,
    search_input: String,
    help_lines: Vec<StyledLine>,
    help_scroll: usize,
    count: Option<usize>,
    message: Option<String>,
    /// The Tab message and how many of its first cells must stay visible
    /// (the target's host): other status parts are dropped first.
    link_note: Option<(String, usize)>,
    last_frame: Vec<u8>,
    /// Drops late answers to the start-up colour query (armed only when it
    /// got no answer in time).
    replies: input::ReplyFilter,
    /// Hidden characters are drawn as markers (`i` toggles; for every
    /// document). Off, they are removed; never written raw.
    hidden_markers: bool,
    /// Hidden characters in the current document.
    hidden: usize,
}

impl Pager {
    pub fn new(
        markdown: String,
        filename: Option<&str>,
        path: Option<PathBuf>,
        caps: &Caps,
        size: (u16, u16),
        renderer: Box<dyn DiagramRenderer>,
    ) -> Self {
        let (width, height) = size;
        let bundle_root = path.as_deref().and_then(crate::okf::find_bundle_root);
        let display_name = path.as_deref().map_or_else(
            || sanitize::for_display(filename.unwrap_or("[stdin]")),
            |p| document_name(p, filename, bundle_root.as_deref()),
        );
        let mut pager = Self {
            markdown,
            path,
            bundle_root,
            display_name,
            frontmatter: FrontmatterView::Collapsed,
            history: Vec::new(),
            look: Look::new(crate::theme::current(), caps),
            renderer,
            document: Document::new(Vec::new()),
            headings: Vec::new(),
            anchors: Vec::new(),
            links: Vec::new(),
            selected: None,
            term_width: usize::from(width),
            term_height: usize::from(height),
            viewport_height: usize::from(height).saturating_sub(1),
            scroll_offset: 0,
            mode: InputMode::Normal,
            search_state: None,
            search_input: String::new(),
            help_lines: help::help_lines(crate::theme::current()),
            help_scroll: 0,
            count: None,
            message: None,
            link_note: None,
            last_frame: Vec::new(),
            replies: input::ReplyFilter::new(
                caps.colors == crate::termcaps::ColorQuery::NoAnswer,
                std::time::Instant::now(),
            ),
            hidden_markers: true,
            hidden: 0,
        };
        pager.rebuild();
        pager.announce_hidden();
        pager
    }

    /// Show a one-off message in the status bar (cleared on the next key).
    pub fn set_message(&mut self, message: impl Into<String>) {
        self.message = Some(sanitize::for_display(&message.into()));
    }

    /// Run the pager. Returns `Some(signal)` if a terminating signal ended it;
    /// the caller should then call [`exit_with_signal`].
    pub fn run(&mut self) -> anyhow::Result<Option<i32>> {
        // Signals first: if this fails the terminal is still untouched.
        let signals = Signals::install()?;
        let hook = PanicHookGuard::install();
        let mut guard = TerminalGuard::enter()?;
        let mut out = io::stdout();

        let result = self.event_loop(&mut out, &mut guard, &signals);

        drop(guard);
        drop(hook);
        drop(signals);
        result
    }

    fn rebuild(&mut self) {
        let width = self.term_width.max(1);
        let options = crate::parser::RenderOptions {
            theme: self.look.theme,
            hyperlinks: self.look.hyperlinks,
            navigable: self.path.is_some(),
            frontmatter: self.frontmatter,
            now: crate::okf::now(),
            highlight_time: Some(crate::highlight::MAX_HIGHLIGHT_TIME),
            hidden_markers: self.hidden_markers,
        };
        // Free the old rendering first, so a re-render never holds two.
        self.document = Document::new(Vec::new());
        let rendered =
            crate::parser::render_doc(&self.markdown, width, self.renderer.as_ref(), options);
        self.document = Document {
            lines: rendered.lines,
            links: rendered.links,
        };
        self.headings = rendered.headings.iter().map(|h| h.line).collect();
        self.anchors = heading_anchors(&rendered.headings);
        self.links = link_lines(&self.document);
        self.hidden = rendered.hidden;
    }

    /// Warn about hidden characters in a document that was just opened.
    fn announce_hidden(&mut self) {
        if self.hidden > 0 {
            let action = if self.hidden_markers { "hide" } else { "show" };
            self.set_message(format!(
                "⚠ {} (i: {action} markers)",
                hidden_count_text(self.hidden)
            ));
        }
    }

    /// `i`: show or hide the markers for hidden characters.
    #[allow(clippy::integer_division)]
    fn toggle_hidden_markers(&mut self) {
        self.hidden_markers = !self.hidden_markers;
        let old_total = self.document.lines.len().max(1);
        let old_offset = self.scroll_offset;
        let current_visible = self.current_match_visible();
        self.rebuild();
        // Markers change the wrapping: keep the proportional position.
        let new_total = self.document.lines.len().max(1);
        self.scroll_offset = if new_total == old_total {
            old_offset
        } else {
            old_offset.saturating_mul(new_total) / old_total
        }
        .min(self.max_scroll());
        self.refresh_search(current_visible);
        let state = if self.hidden_markers { "on" } else { "off" };
        let message = match (self.hidden, self.hidden_markers) {
            (0, _) => format!("No hidden characters (markers {state})"),
            (n, true) => format!("Markers shown: {}", hidden_count_text(n)),
            (n, false) => format!("Markers hidden: {} removed (i: show)", hidden_count_text(n)),
        };
        self.set_message(message);
    }

    fn event_loop(
        &mut self,
        out: &mut io::Stdout,
        guard: &mut TerminalGuard,
        signals: &Signals,
    ) -> anyhow::Result<Option<i32>> {
        self.present(out, true)?;

        loop {
            if let Some(sig) = signals.take_terminate() {
                return Ok(Some(sig));
            }
            let mut dirty = false;
            let suspended = signals.take_suspend();
            if suspended {
                self.suspend(guard, signals)?;
            }
            let resumed = signals.take_resumed();
            if resumed {
                guard.activate()?;
                self.sync_size();
            }
            let mut force = suspended || resumed;

            if event::poll(POLL_INTERVAL)? {
                let mut events = vec![event::read()?];
                while events.len() < MAX_EVENT_BATCH && event::poll(Duration::ZERO)? {
                    events.push(event::read()?);
                }
                dirty = true;

                // Coalesce resizes: only the last size before a key (or at
                // the end of the batch) is rendered.
                let mut pending_resize = None;
                for ev in &events {
                    if let Event::Resize(w, h) = *ev {
                        pending_resize = Some((w, h));
                        continue;
                    }
                    if let Some((w, h)) = pending_resize.take() {
                        self.resize(w, h);
                    }
                    match self.handle_event(ev) {
                        Flow::Quit => return Ok(None),
                        Flow::Redraw => force = true,
                        Flow::Suspend => {
                            self.suspend(guard, signals)?;
                            force = true;
                        }
                        Flow::Continue => {}
                    }
                }
                if let Some((w, h)) = pending_resize {
                    self.resize(w, h);
                }
            }

            if dirty || force {
                self.present(out, force)?;
            }
        }
    }

    /// Ctrl-Z / SIGTSTP: restore the terminal, stop, and set it up again
    /// when continued.
    #[cfg_attr(not(unix), allow(clippy::unnecessary_wraps, clippy::unused_self))]
    fn suspend(&mut self, guard: &mut TerminalGuard, signals: &Signals) -> io::Result<()> {
        #[cfg(unix)]
        {
            guard.deactivate();
            // Stops the process (SIGSTOP); returns once continued.
            let _ = signal_hook::low_level::emulate_default_handler(signal_hook::consts::SIGTSTP);
            signals.take_suspend();
            signals.take_resumed();
            guard.activate()?;
            self.sync_size();
        }
        #[cfg(not(unix))]
        {
            let _ = (guard, signals);
            self.set_message("Suspend is not supported on this platform");
        }
        Ok(())
    }

    fn sync_size(&mut self) {
        if let Ok((w, h)) = terminal::size() {
            self.resize(w, h);
        }
    }

    /// Build the frame and write it with one flush, unless it is identical to
    /// the last one. `force` clears the screen first (Ctrl-L, resume).
    fn present(&mut self, out: &mut impl Write, force: bool) -> io::Result<()> {
        let frame = self.render_frame()?;
        if !force && frame == self.last_frame {
            return Ok(());
        }
        if force {
            queue!(out, terminal::Clear(ClearType::All))?;
        }
        out.write_all(&frame)?;
        out.flush()?;
        self.last_frame = frame;
        Ok(())
    }

    // -- state machine ------------------------------------------------------

    fn handle_event(&mut self, ev: &Event) -> Flow {
        if self.replies.discard(ev) {
            return Flow::Continue;
        }
        if let Event::Key(key) = ev {
            if key.kind == KeyEventKind::Release {
                return Flow::Continue;
            }
            // Messages are transient: any key press clears them.
            self.message = None;
        }
        let action = input::map_event(ev, self.mode);
        self.handle_action(&action)
    }

    fn handle_action(&mut self, action: &Action) -> Flow {
        if let Action::Digit(d) = *action {
            if d > 0 || self.count.is_some() {
                let c = self.count.unwrap_or(0);
                self.count = Some(
                    c.saturating_mul(10)
                        .saturating_add(usize::from(d))
                        .min(MAX_COUNT),
                );
            }
            return Flow::Continue;
        }
        let count = self.count.take();
        let n = count.unwrap_or(1).max(1);

        if self.apply_motion(action, count) {
            return Flow::Continue;
        }

        match action {
            Action::Quit => return Flow::Quit,
            Action::Redraw => return Flow::Redraw,
            Action::Suspend => return Flow::Suspend,
            Action::Resize(w, h) => self.resize(*w, *h),
            Action::ToggleHelp => {
                self.mode = if self.mode == InputMode::Help {
                    InputMode::Normal
                } else {
                    self.help_scroll = 0;
                    InputMode::Help
                };
            }
            Action::Escape => {
                self.search_state = None;
                self.message = None;
                self.selected = None;
            }
            Action::NextLink => self.step_link(true, n),
            Action::PrevLink => self.step_link(false, n),
            Action::FollowLink => {
                if !self.follow_selected() {
                    self.apply_motion(&Action::ScrollDown(1), count);
                }
            }
            Action::Back => self.back(),
            Action::ToggleFrontmatter => self.toggle_frontmatter(),
            Action::ToggleHiddenMarkers => self.toggle_hidden_markers(),
            Action::StartSearch => {
                self.mode = InputMode::Search;
                self.search_input.clear();
            }
            Action::SearchInput(c) => {
                if !c.is_control() && self.search_input.chars().count() < MAX_QUERY_CHARS {
                    self.search_input.push(*c);
                }
            }
            Action::SearchBackspace => {
                if self.search_input.pop().is_none() {
                    self.mode = InputMode::Normal;
                }
            }
            Action::SearchClearLine => self.search_input.clear(),
            Action::SearchDeleteWord => {
                let kept = self.search_input.trim_end().len();
                self.search_input.truncate(kept);
                // Keep up to and including the last whitespace character;
                // it may be multi-byte (NBSP, U+3000), so add its full length.
                let kept = self
                    .search_input
                    .char_indices()
                    .rev()
                    .find(|&(_, c)| c.is_whitespace())
                    .map_or(0, |(i, c)| i + c.len_utf8());
                self.search_input.truncate(kept);
            }
            Action::SearchCancel => {
                self.mode = InputMode::Normal;
                self.search_input.clear();
            }
            Action::SearchConfirm => self.confirm_search(),
            Action::NextMatch => self.step_match(true, n),
            Action::PrevMatch => self.step_match(false, n),
            Action::NextHeading => self.next_heading(n),
            Action::PrevHeading => self.prev_heading(n),
            _ => {}
        }
        Flow::Continue
    }

    const fn max_scroll(&self) -> usize {
        self.document
            .lines
            .len()
            .saturating_sub(self.viewport_height)
    }

    const fn help_max_scroll(&self) -> usize {
        self.help_lines.len().saturating_sub(self.viewport_height)
    }

    /// Scrolling actions, for the document or (in help mode) the help text.
    /// Returns `false` if `action` is not a motion.
    #[allow(clippy::integer_division)]
    fn apply_motion(&mut self, action: &Action, count: Option<usize>) -> bool {
        let n = count.unwrap_or(1).max(1);
        let vh = self.viewport_height;
        let page = vh.saturating_sub(1).max(1).saturating_mul(n);
        let half = (vh / 2).max(1).saturating_mul(n);
        let help = self.mode == InputMode::Help;
        let (cur, max) = if help {
            (self.help_scroll, self.help_max_scroll())
        } else {
            (self.scroll_offset, self.max_scroll())
        };
        let target = match action {
            Action::ScrollDown(k) => cur.saturating_add(k.saturating_mul(n)),
            Action::ScrollUp(k) => cur.saturating_sub(k.saturating_mul(n)),
            Action::HalfPageDown => cur.saturating_add(half),
            Action::HalfPageUp => cur.saturating_sub(half),
            Action::PageDown => cur.saturating_add(page),
            Action::PageUp => cur.saturating_sub(page),
            Action::GoTop => count.map_or(0, |line| line.saturating_sub(1)),
            Action::GoBottom => count.map_or(max, |line| line.saturating_sub(1)),
            _ => return false,
        }
        .min(max);
        if help {
            self.help_scroll = target;
        } else {
            self.scroll_offset = target;
        }
        true
    }

    fn reveal(&mut self, line: usize) {
        self.scroll_offset = reveal_offset(
            self.scroll_offset,
            line,
            self.viewport_height,
            self.max_scroll(),
        );
    }

    fn confirm_search(&mut self) {
        self.mode = InputMode::Normal;
        let query = std::mem::take(&mut self.search_input);
        if query.is_empty() {
            // Like less: an empty search repeats the previous one.
            if self.search_state.is_some() {
                self.step_match(true, 1);
            }
            return;
        }
        match SearchState::new(query, &self.document) {
            Err(msg) => self.message = Some(sanitize::for_display(&msg)),
            Ok(state) if state.match_count() == 0 => {
                self.message = Some(format!(
                    "Pattern not found: {}",
                    sanitize::for_display(&state.query)
                ));
            }
            Ok(mut state) => {
                // Search from the top of the screen, like less.
                if state.select_from_line(self.scroll_offset) == Jump::Wrapped {
                    self.message = Some("Search hit BOTTOM, continuing at TOP".to_owned());
                }
                let line = state.current_match().map(|m| m.line_idx);
                self.search_state = Some(state);
                if let Some(line) = line {
                    self.reveal(line);
                }
            }
        }
    }

    fn step_match(&mut self, forward: bool, n: usize) {
        let max = self.max_scroll();
        let vh = self.viewport_height.max(1);
        let Some(state) = self.search_state.as_mut() else {
            self.message = Some("No previous search".to_owned());
            return;
        };
        let mut wrapped = false;
        for _ in 0..n.min(state.match_count().max(1)) {
            let top = self.scroll_offset;
            let jump = if forward {
                state.next_from(top, top + vh)
            } else {
                state.prev_from(top, top + vh)
            };
            match jump {
                Jump::NoMatches => {
                    self.message = Some(format!(
                        "Pattern not found: {}",
                        sanitize::for_display(&state.query)
                    ));
                    return;
                }
                Jump::Wrapped => wrapped = true,
                Jump::Moved => {}
            }
            if let Some(m) = state.current_match() {
                self.scroll_offset = reveal_offset(self.scroll_offset, m.line_idx, vh, max);
            }
        }
        if wrapped {
            self.message = Some(
                if forward {
                    "Search hit BOTTOM, continuing at TOP"
                } else {
                    "Search hit TOP, continuing at BOTTOM"
                }
                .to_owned(),
            );
        }
    }

    fn next_heading(&mut self, n: usize) {
        let max = self.max_scroll();
        for _ in 0..n.min(self.headings.len().max(1)) {
            let idx = self.headings.partition_point(|&h| h <= self.scroll_offset);
            match self.headings.get(idx) {
                Some(&h) if h.min(max) > self.scroll_offset => self.scroll_offset = h.min(max),
                _ => {
                    self.message = Some("No next heading".to_owned());
                    return;
                }
            }
        }
    }

    fn prev_heading(&mut self, n: usize) {
        for _ in 0..n.min(self.headings.len().max(1)) {
            let idx = self.headings.partition_point(|&h| h < self.scroll_offset);
            let Some(&h) = idx.checked_sub(1).and_then(|i| self.headings.get(i)) else {
                self.message = Some("No previous heading".to_owned());
                return;
            };
            self.scroll_offset = h;
        }
    }

    // -- links and documents --------------------------------------------------

    /// Tab / Shift-Tab: select the next or previous link, starting from the
    /// selected link if it is on screen, else from the viewport; wraps.
    fn step_link(&mut self, forward: bool, n: usize) {
        if self.links.is_empty() {
            self.set_message("No links");
            return;
        }
        let len = self.links.len();
        let top = self.scroll_offset;
        let bottom = top + self.viewport_height;
        let current = self
            .selected
            .and_then(|nav| self.links.iter().position(|&(_, l)| l == nav))
            .filter(|&i| {
                self.links
                    .get(i)
                    .is_some_and(|&(line, _)| line >= top && line < bottom)
            });
        let idx = match (current, forward) {
            (Some(i), true) => (i + n % len) % len,
            (Some(i), false) => (i + len - n % len) % len,
            (None, true) => {
                let first = self
                    .links
                    .iter()
                    .position(|&(line, _)| line >= top)
                    .unwrap_or(0);
                (first + (n - 1) % len) % len
            }
            (None, false) => {
                let last = self
                    .links
                    .iter()
                    .rposition(|&(line, _)| line < bottom)
                    .unwrap_or(len - 1);
                (last + len - (n - 1) % len) % len
            }
        };
        if let Some(&(line, nav)) = self.links.get(idx) {
            self.selected = Some(nav);
            self.reveal(line);
            let (message, keep) = self.link_message(nav);
            self.set_message(message);
            self.link_note = self.message.clone().map(|m| (m, keep));
        }
    }

    /// `→ target  (Enter: follow)`, the target shortened (never its host)
    /// to fit the status bar next to the search, the position and the help
    /// hint; and the width of its start that must stay visible.
    fn link_message(&self, nav: u32) -> (String, usize) {
        const ARROW: &str = "→ ";
        const FOLLOW: &str = "  (Enter: follow)";
        let position = position_text(
            self.scroll_offset,
            self.viewport_height,
            self.document.lines.len(),
        );
        // compose_status: 1 cell kept free, ` ` + text + 2 spaces, then
        // `search  `, `pos ` and the hint, dropped in the reverse order
        // (as compose_status_keeping does) while the host does not fit.
        let base = 1 + 1 + 2 + width::width(ARROW);
        let hint = width::width(" h:help ");
        let search = self.search_part().map_or(0, |s| width::width(&s) + 2);
        let position = width::width(&position) + 1;
        let url = self.link_label(nav);
        let host = crate::links::describe_target_kept(&url, usize::MAX).1;
        let max = [position + search + hint, position + search, position, 0]
            .into_iter()
            .map(|parts| self.term_width.saturating_sub(base + parts))
            .find(|&max| host <= max)
            .unwrap_or(0);
        // The target comes first: drop the Enter hint before cutting it.
        let (short, kept) =
            crate::links::describe_target_kept(&url, max.saturating_sub(width::width(FOLLOW)));
        // (A mailto list is shortened to its domains if it does not fit.)
        let (message, kept) = if kept == host && width::width(&short) + width::width(FOLLOW) <= max
        {
            (format!("{ARROW}{short}{FOLLOW}"), kept)
        } else {
            let (short, kept) = crate::links::describe_target_kept(&url, max);
            (format!("{ARROW}{short}"), kept)
        };
        // Measured as shown (hidden characters become markers).
        let head = width::fit_prefix(&message, width::width(ARROW) + kept).0;
        let keep = width::width(&sanitize::for_display(head));
        (message, keep)
    }

    fn link_label(&self, nav: u32) -> String {
        self.document
            .links
            .get(nav as usize)
            .map_or_else(String::new, |l| l.url.clone())
    }

    /// Follow the selected link if one of its lines is on screen.
    fn follow_selected(&mut self) -> bool {
        let Some(nav) = self.selected else {
            return false;
        };
        let top = self.scroll_offset;
        let visible = self
            .document
            .lines
            .iter()
            .skip(top)
            .take(self.viewport_height)
            .any(|line| line.spans.iter().any(|s| s.nav == Some(nav)));
        if visible {
            self.follow(nav);
        }
        visible
    }

    fn follow(&mut self, nav: u32) {
        let Some(link) = self.document.links.get(nav as usize).cloned() else {
            return;
        };
        let url = &link.url;
        match links::resolve(self.path.as_deref(), &link, self.bundle_root.as_deref()) {
            Resolved::Anchor(fragment) => self.jump_to_anchor(&fragment),
            Resolved::Doc { path, fragment } => {
                let same = self
                    .path
                    .as_deref()
                    .and_then(|p| p.canonicalize().ok())
                    .is_some_and(|p| p == path);
                if same {
                    if let Some(fragment) = fragment {
                        self.jump_to_anchor(&fragment);
                    }
                } else {
                    self.open(&path, fragment.as_deref());
                }
            }
            Resolved::External(url) => self.set_message(format!("External link: {url}")),
            Resolved::Outside => {
                self.set_message(format!("Not followed (outside the bundle): {url}"));
            }
            Resolved::Missing => self.set_message(format!("Not found: {url}")),
            Resolved::NotMarkdown => self.set_message(format!("Not a markdown file: {url}")),
            Resolved::NoBase => self.set_message("Links cannot be followed from standard input"),
        }
    }

    /// Open `path` as a new document; the current one goes on the back stack.
    fn open(&mut self, path: &Path, fragment: Option<&str>) {
        let source = match crate::source::read_document(path) {
            Ok(source) => source,
            Err(err) => {
                self.set_message(format!("{err:#}"));
                return;
            }
        };
        if self.history.len() >= MAX_HISTORY {
            self.history.remove(0);
        }
        let root = crate::okf::find_bundle_root(path);
        let name = document_name(path, None, root.as_deref());
        let markdown = std::mem::replace(&mut self.markdown, source.text);
        let page = Page {
            source: PageSource::new(self.path.as_deref(), markdown),
            path: self.path.replace(path.to_path_buf()),
            display_name: std::mem::replace(&mut self.display_name, name),
            bundle_root: std::mem::replace(&mut self.bundle_root, root),
            frontmatter: std::mem::replace(&mut self.frontmatter, FrontmatterView::Collapsed),
            scroll_offset: std::mem::take(&mut self.scroll_offset),
            selected: self.selected.take(),
        };
        self.history.push(page);
        self.search_state = None;
        self.rebuild();
        self.announce_hidden();
        if source.truncated {
            self.set_message(crate::source::truncated_warning());
        }
        if let Some(fragment) = fragment {
            self.jump_to_anchor(fragment);
        }
    }

    /// Backspace: return to the previous document and its scroll position.
    /// A file is read again; if that fails the page is dropped (the next
    /// Backspace goes further back) and a message says why.
    fn back(&mut self) {
        let Some(page) = self.history.pop() else {
            self.set_message("No previous document");
            return;
        };
        let mut message = None;
        let (markdown, changed) = match page.source {
            PageSource::Text(text) => (text, false),
            PageSource::File { len, hash } => {
                // Checked again as when following a link: the path may now
                // lead elsewhere (a symlink out of the bundle).
                let read = page
                    .path
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("no path"))
                    .and_then(|path| {
                        crate::links::recheck(path, page.bundle_root.as_deref())
                            .map_err(|why| anyhow::anyhow!("{}: {why}", page.display_name))
                    })
                    .and_then(|real| crate::source::read_document(&real));
                match read {
                    Ok(source) => {
                        let changed = source.text.len() != len || text_hash(&source.text) != hash;
                        if source.truncated {
                            message = Some(crate::source::truncated_warning());
                        } else if changed {
                            message =
                                Some(format!("{} changed since it was shown", page.display_name));
                        }
                        (source.text, changed)
                    }
                    Err(err) => {
                        self.set_message(format!("Previous document skipped: {err:#}"));
                        return;
                    }
                }
            }
        };
        self.markdown = markdown;
        self.path = page.path;
        self.display_name = page.display_name;
        self.bundle_root = page.bundle_root;
        self.frontmatter = page.frontmatter;
        self.search_state = None;
        self.rebuild();
        self.scroll_offset = page.scroll_offset.min(self.max_scroll());
        // Link indices are only valid for the same text.
        self.selected = if changed { None } else { page.selected };
        if let Some(message) = message {
            self.set_message(message);
        }
    }

    fn jump_to_anchor(&mut self, fragment: &str) {
        let wanted = fragment.to_lowercase();
        match self.anchors.iter().find(|(a, _)| *a == wanted) {
            Some(&(_, line)) => self.scroll_offset = line.min(self.max_scroll()),
            None => self.set_message(format!("No heading #{fragment}")),
        }
    }

    /// `m`: collapse or expand the frontmatter. It is at the top, so the
    /// content below shifts by the change in line count.
    fn toggle_frontmatter(&mut self) {
        let current_visible = self.current_match_visible();
        let old_total = self.document.lines.len();
        self.frontmatter = self.frontmatter.toggled();
        // Link indices change with the frontmatter links.
        self.selected = None;
        self.rebuild();
        let new_total = self.document.lines.len();
        if self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + new_total)
                .saturating_sub(old_total)
                .min(self.max_scroll());
        }
        self.refresh_search(current_visible);
    }

    #[allow(clippy::integer_division)]
    fn resize(&mut self, width: u16, height: u16) {
        let (width, height) = (usize::from(width), usize::from(height));
        if width == self.term_width && height == self.term_height {
            return;
        }
        let old_total = self.document.lines.len().max(1);
        let old_offset = self.scroll_offset;
        let current_visible = self.current_match_visible();

        let width_changed = width != self.term_width;
        self.term_width = width;
        self.term_height = height;
        self.viewport_height = height.saturating_sub(1);
        if !width_changed {
            // The layout depends only on the width: keep the document and
            // just re-clamp the scroll positions.
            self.scroll_offset = self.scroll_offset.min(self.max_scroll());
            self.help_scroll = self.help_scroll.min(self.help_max_scroll());
            let line = self
                .search_state
                .as_ref()
                .and_then(SearchState::current_match)
                .map(|m| m.line_idx);
            if current_visible && let Some(line) = line {
                self.reveal(line);
            }
            return;
        }
        self.rebuild();

        // Restore the proportional scroll position.
        let new_total = self.document.lines.len().max(1);
        self.scroll_offset = old_offset
            .saturating_mul(new_total)
            .checked_div(old_total)
            .unwrap_or(0)
            .min(self.max_scroll());
        self.help_scroll = self.help_scroll.min(self.help_max_scroll());
        self.refresh_search(current_visible);
    }

    /// Whether the current search match is on screen.
    fn current_match_visible(&self) -> bool {
        let offset = self.scroll_offset;
        self.search_state.as_ref().is_some_and(|s| {
            s.current_match()
                .is_some_and(|m| m.line_idx >= offset && m.line_idx < offset + self.viewport_height)
        })
    }

    /// Re-run the search on a new layout and keep the current match.
    fn refresh_search(&mut self, current_visible: bool) {
        if let Some(old) = self.search_state.take()
            && let Ok(mut state) = SearchState::new(old.query.clone(), &self.document)
        {
            if state.match_count() == old.match_count() {
                state.current_idx = old.current_idx;
            } else {
                state.select_from_line(self.scroll_offset);
            }
            let line = state.current_match().map(|m| m.line_idx);
            self.search_state = Some(state);
            if current_visible && let Some(line) = line {
                self.reveal(line);
            }
        }
    }

    // -- drawing --------------------------------------------------------------

    fn render_frame(&self) -> io::Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(16 * 1024);
        queue!(buf, terminal::BeginSynchronizedUpdate, cursor::Hide)?;
        if self.term_height > 0 && self.term_width > 0 {
            for row in 0..self.viewport_height {
                queue!(buf, cursor::MoveTo(0, to_u16(row)))?;
                let used = if self.mode == InputMode::Help {
                    self.help_lines
                        .get(self.help_scroll + row)
                        .map_or(Ok(0), |line| self.draw_line(&mut buf, line, &[], None))?
                } else {
                    let idx = self.scroll_offset + row;
                    match self.document.lines.get(idx) {
                        Some(doc_line) => {
                            let matches = self
                                .search_state
                                .as_ref()
                                .map(|s| s.matches_on_line(idx))
                                .unwrap_or_default();
                            self.draw_line(&mut buf, doc_line, &matches, self.selected)?
                        }
                        None => 0,
                    }
                };
                if used < self.term_width {
                    queue!(buf, terminal::Clear(ClearType::UntilNewLine))?;
                }
            }
            self.draw_status(&mut buf)?;
        }
        queue!(buf, terminal::EndSynchronizedUpdate)?;
        Ok(buf)
    }

    /// Draw one line clipped to the terminal width; returns the cells used.
    fn draw_line(
        &self,
        buf: &mut Vec<u8>,
        line: &StyledLine,
        matches: &[(usize, usize, bool)],
        selected: Option<u32>,
    ) -> io::Result<usize> {
        // The padding is drawn as one run of spaces after the spans.
        let pad_text = " ".repeat(line.pad_width().min(self.term_width));
        let mut segments = line_segments(line, matches, selected, self.look);
        if let Some(pad) = line.pad.filter(|_| !pad_text.is_empty()) {
            segments.push((&pad_text, pad.style().to_content_style(self.look.out), None));
        }
        let (clipped, used) = clip_segments(&segments, self.term_width);
        // Hyperlinks are opened and closed around linked runs and always
        // closed before the end of the (clipped) line.
        let mut open: Option<&str> = None;
        for (text, style, target) in clipped {
            let wanted = target.filter(|_| self.look.hyperlinks);
            if wanted != open {
                if open.is_some() {
                    buf.extend_from_slice(OSC8_CLOSE);
                }
                if let Some(url) = wanted {
                    write!(buf, "\x1b]8;;{url}\x1b\\")?;
                }
                open = wanted;
            }
            // Oversized clusters as drawn (see `width`); and, as defence in
            // depth, no control character from a document.
            let text = width::drawable(text);
            let text = sanitize::output_safe(&text);
            queue!(buf, PrintStyledContent(StyledContent::new(style, &*text)))?;
        }
        if open.is_some() {
            buf.extend_from_slice(OSC8_CLOSE);
        }
        Ok(used)
    }

    fn status_line(&self) -> StatusLine {
        let width = self.term_width;
        if self.mode == InputMode::Help {
            let position = position_text(
                self.help_scroll,
                self.viewport_height,
                self.help_lines.len(),
            );
            return compose_status(
                "Help: j/k scroll, Esc/q close",
                true,
                None,
                &position,
                false,
                width,
            );
        }
        let position = position_text(
            self.scroll_offset,
            self.viewport_height,
            self.document.lines.len(),
        );
        let search = self.search_part();
        let pending;
        // While markers are off, a reminder that the text has hidden characters.
        let warn = if !self.hidden_markers && self.hidden > 0 {
            format!("⚠{} ", self.hidden)
        } else {
            String::new()
        };
        let (left, is_message) = match (&self.message, self.count) {
            (Some(m), _) => (m.as_str(), true),
            (None, Some(c)) => {
                pending = format!("{c}");
                (pending.as_str(), true)
            }
            (None, None) if self.history.is_empty() && warn.is_empty() => {
                (self.display_name.as_str(), false)
            }
            (None, None) if self.history.is_empty() => {
                pending = format!("{warn}{}", self.display_name);
                (pending.as_str(), false)
            }
            (None, None) => {
                pending = format!("{warn}‹{} {}", self.history.len(), self.display_name);
                (pending.as_str(), false)
            }
        };
        // The Tab message keeps the target's host: other parts go first.
        let keep = match (&self.message, &self.link_note) {
            (Some(m), Some((note, keep))) if m == note => *keep,
            _ => 0,
        };
        compose_status_keeping(
            left,
            is_message,
            search.as_deref(),
            &position,
            true,
            width,
            keep,
        )
    }

    /// The search info of the status bar: `/query [i/n]`.
    fn search_part(&self) -> Option<String> {
        self.search_state.as_ref().map(|s| {
            let q =
                truncate_with_ellipsis(&sanitize::for_display(&s.query), MAX_STATUS_QUERY_CELLS);
            s.current_match_number().map_or_else(
                || format!("/{q} [0/0]"),
                |i| format!("/{q} [{i}/{}]", s.match_count()),
            )
        })
    }

    fn draw_status(&self, buf: &mut Vec<u8>) -> io::Result<()> {
        let row = to_u16(self.viewport_height);
        let theme = self.look.theme;
        let style = self.look.status(theme.status_bar);
        queue!(buf, cursor::MoveTo(0, row))?;
        if self.mode == InputMode::Search {
            let (text, col) =
                compose_prompt(&sanitize::for_display(&self.search_input), self.term_width);
            queue!(
                buf,
                PrintStyledContent(StyledContent::new(style, width::drawable(&text))),
                terminal::Clear(ClearType::UntilNewLine),
                cursor::MoveTo(to_u16(col), row),
                cursor::Show
            )?;
            return Ok(());
        }
        let status = self.status_line();
        // The file name is drawn in the text colour, a message in bold.
        let (name, rest) = status
            .text
            .split_at_checked(status.name_len)
            .unwrap_or(("", status.text.as_str()));
        let name_style = if self.message.is_some() || self.count.is_some() {
            with_attr(style, Attribute::Bold)
        } else {
            self.look.status(theme.status_name)
        };
        queue!(
            buf,
            PrintStyledContent(StyledContent::new(name_style, width::drawable(name))),
            PrintStyledContent(StyledContent::new(style, width::drawable(rest)))
        )?;
        if !status.hint.is_empty() {
            let hint_style = if self.look.mono() {
                with_attr(style, Attribute::Dim)
            } else {
                self.look.status(theme.status_dim)
            };
            queue!(
                buf,
                PrintStyledContent(StyledContent::new(
                    hint_style,
                    width::drawable(&status.hint)
                ))
            )?;
        }
        queue!(buf, terminal::Clear(ClearType::UntilNewLine))?;
        Ok(())
    }
}

fn to_u16(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::renderer::NoopRenderer;
    use crate::style::{SpanStyle, StyledSpan};
    use std::fmt::Write as _;

    fn pager(md: &str, w: u16, h: u16) -> Pager {
        Pager::new(
            md.to_owned(),
            Some("doc.md"),
            None,
            &Caps::default(),
            (w, h),
            Box::new(NoopRenderer),
        )
    }

    fn long_doc(n: usize) -> String {
        (0..n).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "line {i}\n");
            s
        })
    }

    // -- status bar --

    #[test]
    fn test_position_text() {
        assert_eq!(position_text(0, 10, 0), "(empty)");
        assert_eq!(position_text(0, 10, 5), "1-5/5 ALL");
        assert_eq!(position_text(0, 10, 100), "1-10/100 TOP");
        assert_eq!(position_text(40, 10, 100), "41-50/100 50%");
        assert_eq!(position_text(90, 10, 100), "91-100/100 END");
        assert_eq!(position_text(0, 0, 100), "1-1/100 TOP");
    }

    #[test]
    fn test_status_never_exceeds_width() {
        let names = [
            "short.md",
            "/tmp/a_really_long_directory_name_for_testing_the_status_bar_layout/file.md",
            "日本語のドキュメント日本語のドキュメント.md",
        ];
        for name in names {
            for msg in [false, true] {
                for search in [None, Some("/日本語 [12/345]")] {
                    for width in 0..120 {
                        let s =
                            compose_status(name, msg, search, "1234-1260/99999 50%", true, width);
                        assert!(
                            s.width() < width.max(1),
                            "width {width}: {:?} ({})",
                            s,
                            s.width()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_status_fills_and_shows_hint_when_room() {
        let s = compose_status("doc.md", false, None, "1-10/100 TOP", true, 80);
        assert_eq!(s.width(), 79);
        assert!(s.text.starts_with(" doc.md"));
        assert!(s.text.ends_with("1-10/100 TOP "));
        assert_eq!(s.hint, " h:help ");
    }

    #[test]
    fn test_status_truncates_name_from_left() {
        let name = "/very/long/path/to/some/directory/README.md";
        let s = compose_status(name, false, None, "1-10/100 TOP", true, 40);
        assert!(s.text.contains("…"), "{s:?}");
        assert!(s.text.contains("README.md"));
        assert!(s.text.contains("1-10/100 TOP"));
        assert!(s.width() <= 39);
    }

    #[test]
    fn test_status_drops_hint_then_search() {
        let s = compose_status("a.md", false, Some("/foo [1/2]"), "1-10/100 TOP", true, 40);
        assert!(s.hint.is_empty(), "{:?}", s.hint);
        assert!(s.text.contains("/foo [1/2]"));
        let s = compose_status("a.md", false, Some("/foo [1/2]"), "1-10/100 TOP", true, 28);
        assert!(!s.text.contains("/foo"));
        assert!(s.text.contains("1-10/100 TOP"));
        let s = compose_status("a.md", false, None, "1-10/100 TOP", false, 80);
        assert!(s.hint.is_empty(), "{:?}", s.hint);
        assert_eq!(s.width(), 79);
    }

    #[test]
    fn test_prompt_fits_and_cursor() {
        let (text, col) = compose_prompt("abc", 20);
        assert_eq!(width::width(&text), 19);
        assert_eq!(col, 4);
        let long = "x".repeat(100);
        let (text, col) = compose_prompt(&long, 30);
        assert_eq!(width::width(&text), 29);
        assert!(text.starts_with("/…"));
        assert!(col <= 28);
        let (text, col) = compose_prompt("日本語日本語日本語日本語", 10);
        assert!(width::width(&text) <= 9);
        assert!(col <= 8);
        assert_eq!(compose_prompt("abc", 0), (String::new(), 0));
    }

    // -- line drawing --

    #[test]
    fn test_clip_segments_wide_chars() {
        let cs = ContentStyle::new();
        let segs = vec![("ab", cs, None), ("日本", cs, None), ("cd", cs, None)];
        let (out, used) = clip_segments(&segs, 5);
        assert_eq!(used, 4);
        let text: String = out.iter().map(|(t, _, _)| *t).collect();
        assert_eq!(text, "ab日");
        let (out, used) = clip_segments(&segs, 100);
        assert_eq!(used, 8);
        assert_eq!(out.len(), 3);
        let (out, used) = clip_segments(&segs, 0);
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(used, 0);
    }

    #[test]
    fn test_clip_segments_keeps_emoji_clusters() {
        let cs = ContentStyle::new();
        let segs = vec![("a👍🏽", cs, None), ("👩‍💻b", cs, None)];
        let (out, used) = clip_segments(&segs, 5);
        let text: String = out.iter().map(|(t, _, _)| *t).collect();
        assert_eq!((text.as_str(), used), ("a👍🏽👩‍💻", 5));
        // A cluster that does not fit is dropped whole, never split.
        let (out, used) = clip_segments(&segs, 4);
        let text: String = out.iter().map(|(t, _, _)| *t).collect();
        assert_eq!((text.as_str(), used), ("a👍🏽", 3));
    }

    /// Remove CSI and OSC escape sequences, leaving the drawn text.
    fn strip_escapes(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Every document line as the pager draws it, without escapes.
    fn drawn_rows(p: &Pager) -> Vec<String> {
        p.document
            .lines
            .iter()
            .map(|line| {
                let mut buf = Vec::new();
                let used = p.draw_line(&mut buf, line, &[], None).unwrap();
                assert!(used <= p.term_width);
                strip_escapes(&String::from_utf8(buf).unwrap())
            })
            .collect()
    }

    #[test]
    fn test_code_panel_padding_drawn_to_full_width() {
        let p = pager("```\nx = 1\n```\n", 50, 10);
        let line = p.document.lines.iter().find(|l| l.pad.is_some()).unwrap();
        let mut buf = Vec::new();
        let used = p.draw_line(&mut buf, line, &[], None).unwrap();
        assert_eq!(used, 50);
        let row = strip_escapes(&String::from_utf8(buf).unwrap());
        assert_eq!(row, format!(" x = 1{}", " ".repeat(44)));
    }

    #[test]
    fn test_wrapped_emoji_paragraph_loses_no_text() {
        let md = "Thanks to everyone who helped 👍🏽 especially the docs team 👩‍💻 \
                  who rewrote the whole getting started guide over the weekend, and \
                  the infra folks 🧑‍🔧 for the new CI runners.";
        for width in [60, 80] {
            let p = pager(md, width, 20);
            let rows = drawn_rows(&p);
            let drawn: Vec<&str> = rows.iter().flat_map(|r| r.split_whitespace()).collect();
            let words: Vec<&str> = md.split_whitespace().collect();
            assert_eq!(drawn, words, "width {width}: {rows:?}");
        }
    }

    #[test]
    fn test_table_with_zwj_emoji_drawn_whole() {
        let md = "| name | emoji |\n|------|-------|\n| family | 👨‍👩‍👧 👩‍💻 |\n\
                  | heart | ❤️❤️❤️ |\n| thumbs | 👍🏽 and a long cell that wraps |\n";
        for width in [24, 40] {
            let p = pager(md, width, 20);
            for (row, line) in drawn_rows(&p).iter().zip(&p.document.lines) {
                assert_eq!(row, &line.plain_text(), "width {width}");
                assert!(width::width(row) <= usize::from(width), "{row:?}");
            }
            let all = drawn_rows(&p).concat();
            assert!(all.contains("👨‍👩‍👧 👩‍💻") && all.contains("❤️❤️❤️"), "{all}");
        }
    }

    /// A 100 kB ZWJ chain is one cluster: it is drawn as one replacement
    /// cell, so a row stays short on terminals that draw it per codepoint.
    #[test]
    fn test_huge_zwj_chain_drawn_bounded() {
        let chain = format!("👩{}", "\u{200d}👩".repeat(15_000));
        let md = format!("x {chain} y\n");
        let p = pager(&md, 40, 8);
        let rows = drawn_rows(&p);
        assert_eq!(
            rows.first().map(String::as_str),
            Some("x \u{fffd} y"),
            "{:?}",
            rows.first().map(String::len)
        );
        let mut buf = Vec::new();
        let line = &p.document.lines[0];
        // Searching inside it highlights the whole (replaced) cluster.
        p.draw_line(&mut buf, line, &[(6, 10, true)], None).unwrap();
        assert!(buf.len() < 200, "{} bytes", buf.len());
    }

    /// A match inside a cluster highlights the whole cluster, so it is
    /// measured (and drawn) once, not as two pieces.
    #[test]
    fn test_search_match_inside_cluster_keeps_it_whole() {
        let md = format!("{}👩\u{200d}💻bcdefgh\n", "a".repeat(30));
        let p = pager(&md, 40, 8);
        let line = &p.document.lines[0];
        let start = 30 + "👩\u{200d}".len();
        let end = start + "💻".len();
        let mut buf = Vec::new();
        let used = p
            .draw_line(&mut buf, line, &[(start, end, true)], None)
            .unwrap();
        let row = strip_escapes(&String::from_utf8(buf).unwrap());
        assert_eq!(row, md.trim_end(), "{row:?}");
        assert_eq!(used, 39);
        let segments = line_segments(line, &[(start, end, true)], None, p.look);
        assert!(
            segments.iter().any(|s| s.0 == "👩\u{200d}💻"),
            "{segments:?}"
        );
    }

    #[test]
    fn test_status_name_with_vs16_emoji_fits() {
        let name = format!("{}.md", "❤️".repeat(30));
        let s = compose_status(&name, false, None, "1-2/2 ALL", true, 40);
        let shown = format!("{}{}", s.text, s.hint);
        assert!(width::width(&shown) <= 39, "{shown:?}");
        assert!(shown.contains(".md"));
        assert!(!shown.contains("…\u{fe0f}"), "split cluster: {shown:?}");
    }

    #[test]
    fn test_prompt_with_vs16_emoji_fits() {
        let (text, col) = compose_prompt(&"❤️".repeat(20), 20);
        assert_eq!(width::width(&text), 19, "{text:?}");
        assert!(col <= 18);
        assert!(!text.contains("…\u{fe0f}"), "split cluster: {text:?}");
    }

    #[test]
    fn test_line_segments_overlay() {
        let bold = SpanStyle {
            bold: true,
            ..Default::default()
        };
        let line = StyledLine::new(vec![
            StyledSpan::plain("hello "),
            StyledSpan::new("wörld", bold),
        ]);
        // Match "lo wö" spans the boundary; it is current.
        let start = "hel".len();
        let end = "hello wö".len();
        let look = Look::new(crate::theme::current(), &Caps::default());
        let segs = line_segments(&line, &[(start, end, true)], None, look);
        let texts: Vec<&str> = segs.iter().map(|(t, _, _)| *t).collect();
        assert_eq!(texts, vec!["hel", "lo ", "wö", "rld"]);
        let joined: String = texts.concat();
        assert_eq!(joined, line.plain_text());
    }

    #[test]
    fn test_no_color_highlight_uses_reverse() {
        let caps = Caps {
            no_color: true,
            ..Caps::default()
        };
        let mono = Look::new(crate::theme::current(), &caps);
        let cs = highlight_style(SpanStyle::default(), false, mono);
        assert!(cs.attributes.has(Attribute::Reverse));
        assert_eq!(cs.background_color, None);
        let cs = highlight_style(SpanStyle::default(), true, mono);
        assert!(cs.attributes.has(Attribute::Bold));
        assert!(
            mono.status(SpanStyle::PLAIN)
                .attributes
                .has(Attribute::Reverse)
        );

        let colour = Look::new(crate::theme::current(), &Caps::default());
        let theme = crate::theme::current();
        assert!(colour.status(theme.status_bar).background_color.is_some());
        let cs = highlight_style(SpanStyle::default(), true, colour);
        assert_eq!(cs.background_color, theme.search_current.bg);
        let cs = highlight_style(SpanStyle::default(), false, colour);
        assert_eq!(cs.background_color, theme.search_match.bg);
    }

    #[test]
    fn test_256_colour_output_is_quantized() {
        let caps = Caps {
            depth: ColorDepth::Ansi256,
            ..Caps::default()
        };
        let look = Look::new(crate::theme::current(), &caps);
        let style = look.status(crate::theme::current().status_bar);
        assert!(matches!(
            style.background_color,
            Some(crossterm::style::Color::AnsiValue(_))
        ));
    }

    fn frame_of(md: &str, caps: &Caps) -> String {
        let p = Pager::new(
            md.to_owned(),
            None,
            None,
            caps,
            (60, 6),
            Box::new(NoopRenderer),
        );
        String::from_utf8(p.render_frame().unwrap()).unwrap()
    }

    #[test]
    fn test_osc8_only_when_supported() {
        let md = "Read [the docs](https://example.com/d) now.";
        let on = Caps {
            hyperlinks: true,
            ..Caps::default()
        };
        let frame = frame_of(md, &on);
        let open = "\x1b]8;;https://example.com/d\x1b\\";
        assert_eq!(frame.matches(open).count(), 1, "{frame:?}");
        let after = &frame[frame.find(open).unwrap() + open.len()..];
        let close = after.find("\x1b]8;;\x1b\\").expect("link closed");
        assert!(after[..close].contains("docs"));
        assert!(!after[..close].contains("now"));
        assert!(!frame.contains("(https://example.com/d)"));

        let off = frame_of(md, &Caps::default());
        assert!(!off.contains("\x1b]8;"), "{off:?}");
        assert!(off.contains("(https://example.com/d)"));
    }

    #[test]
    fn test_osc8_closed_when_clipped() {
        // The link text is wrapped over several lines: each line opens and
        // closes its own hyperlink.
        let md = format!("[{}](https://e.org/x)\n", "word ".repeat(30).trim_end());
        let on = Caps {
            hyperlinks: true,
            ..Caps::default()
        };
        let p = Pager::new(md, None, None, &on, (20, 4), Box::new(NoopRenderer));
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        let opens = frame.matches("\x1b]8;;https://e.org/x\x1b\\").count();
        let closes = frame.matches("\x1b]8;;\x1b\\").count();
        assert!(opens > 0);
        assert_eq!(opens, closes, "{frame:?}");
    }

    #[test]
    fn test_frame_uses_synchronized_output() {
        let frame = frame_of("hello", &Caps::default());
        assert!(frame.starts_with("\x1b[?2026h"), "{frame:?}");
        assert!(frame.ends_with("\x1b[?2026l"), "{frame:?}");
    }

    // -- headings --

    #[test]
    fn test_heading_lines_detected() {
        let md = "# Title\n\nSome **bold** text.\n\n## Second\n\npara\n\n### Third `code`\n\nend\n";
        let p = pager(md, 60, 20);
        assert_eq!(p.headings.len(), 3);
        for (&idx, word) in p.headings.iter().zip(["Title", "Second", "Third"]) {
            let text = &p.document.lines[idx].plain_text();
            assert!(text.contains(word), "{text:?}");
        }
    }

    #[test]
    fn test_heading_navigation_reaches_h5_and_h6() {
        let md = format!(
            "# One\n\n{}##### Five\n\n{}###### Six\n\n{}",
            long_doc(30),
            long_doc(30),
            long_doc(30)
        );
        let mut p = pager(&md, 60, 10);
        assert_eq!(p.headings.len(), 3);
        for word in ["Five", "Six"] {
            p.handle_action(&Action::NextHeading);
            let text = p.document.lines[p.scroll_offset].plain_text();
            assert!(text.contains(word), "{text:?}");
        }
        assert_eq!(p.anchors[2].0, "six");
    }

    #[test]
    fn test_heading_navigation() {
        let mut md = String::from("# One\n\n");
        md.push_str(&long_doc(30));
        md.push_str("# Two\n\n");
        md.push_str(&long_doc(30));
        md.push_str("# Three\n\n");
        md.push_str(&long_doc(30));
        let mut p = pager(&md, 60, 10);
        let h = p.headings.clone();
        assert_eq!(h.len(), 3);
        assert_eq!(h[0], 0);
        p.handle_action(&Action::NextHeading);
        assert_eq!(p.scroll_offset, h[1]);
        p.handle_action(&Action::NextHeading);
        assert_eq!(p.scroll_offset, h[2]);
        p.handle_action(&Action::NextHeading);
        assert!(p.message.is_some());
        p.handle_action(&Action::PrevHeading);
        assert_eq!(p.scroll_offset, h[1]);
        p.handle_action(&Action::Digit(2));
        p.handle_action(&Action::PrevHeading);
        assert_eq!(p.scroll_offset, 0);
    }

    // -- links and documents --

    /// An OKF bundle in a scratch directory:
    /// `bundle/{index.md, tables/{index.md, t.md}}` and `outside.md`.
    fn bundle() -> PathBuf {
        let dir = crate::source::test_dir("pager");
        let b = dir.join("bundle");
        std::fs::create_dir_all(b.join("tables")).unwrap();
        let mut root = String::from("---\nokf_version: \"0.3\"\ntitle: Demo\n---\n\n# Demo\n\n");
        root.push_str(&long_doc(30));
        root.push_str("* [Tables](tables/) and [gone](gone.md)\n* [escape](../outside.md) [web](https://example.org)\n");
        std::fs::write(b.join("index.md"), root).unwrap();
        std::fs::write(b.join("tables/index.md"), "# Tables\n\n* [T](t.md#usage)\n").unwrap();
        let mut t = String::from(
            "---\ntype: Table\nstatus: deprecated\nsuperseded_by: /index.md\n---\n\n# T\n\n",
        );
        t.push_str(&long_doc(30));
        t.push_str("## Usage\n\nend\n");
        std::fs::write(b.join("tables/t.md"), t).unwrap();
        std::fs::write(dir.join("outside.md"), "# Outside\n").unwrap();
        b
    }

    fn open_pager(path: &Path, w: u16, h: u16) -> Pager {
        let text = std::fs::read_to_string(path).unwrap();
        Pager::new(
            text,
            Some("index.md"),
            Some(path.to_path_buf()),
            &Caps::default(),
            (w, h),
            Box::new(NoopRenderer),
        )
    }

    #[test]
    fn test_link_message_keeps_host_visible() {
        let md = format!(
            "[Login](https://bank.example.com%2F{}:pw@evil.example/)\n\n\
             [x](https://{}nk.example/)\n\n[y](https://evil.example/{}/end)\n",
            "a".repeat(200),
            "b\u{430}",
            "p".repeat(200)
        );
        let mut p = pager(&md, 80, 10);
        p.handle_action(&Action::NextLink);
        let s = p.status_line();
        assert!(s.text.contains("(userinfo) https://evil.example/"), "{s:?}");
        assert!(!s.text.contains("bank.example"), "{s:?}");
        p.handle_action(&Action::NextLink);
        let s = p.status_line();
        assert!(
            s.text
                .contains("(non-ASCII host) https://xn--bnk-6cd.example/"),
            "{s:?}"
        );
        p.handle_action(&Action::NextLink);
        let s = p.status_line();
        assert!(s.text.contains("https://evil.example/ppp"), "{s:?}");
        assert!(s.text.contains("…"), "{s:?}");
        assert!(s.text.contains("/end  (Enter: follow)"), "{s:?}");
        assert!(s.width() < 80);
    }

    #[test]
    fn test_link_message_host_survives_search_and_narrow_bars() {
        let host = "https://www.mybank.com.account-verify.attacker.example/";
        let mail = "mailto:help@evil.example?subject=Your%20account%20needs%20verification%20please%20reply%20today";
        let md = format!("[your bank]({host}login)\n\n[Write to us]({mail})\n\nfind me\n");
        for width in [100, 80, 60, 40] {
            for search in [false, true] {
                let mut p = pager(&md, width, 6);
                if search {
                    p.search_input = "find me".to_owned();
                    p.confirm_search();
                    assert!(p.search_state.is_some());
                }
                select_link(&mut p, &format!("{host}login"));
                let s = p.status_line();
                // (At 40 columns the host itself does not fit.)
                if width > 40 {
                    let host = host.trim_end_matches('/');
                    assert!(s.text.contains(host), "{width} {search}: {s:?}");
                }
                assert!(s.width() < usize::from(width), "{s:?}");
                select_link(&mut p, mail);
                let s = p.status_line();
                assert!(
                    s.text.contains("mailto:help@evil.example"),
                    "{width} {search}: {s:?}"
                );
                assert!(s.width() < usize::from(width), "{s:?}");
            }
        }
        // Wide enough: the search and the position stay.
        let mut p = pager(&md, 120, 6);
        p.search_input = "find me".to_owned();
        p.confirm_search();
        select_link(&mut p, &format!("{host}login"));
        let s = p.status_line();
        assert!(s.text.contains("/find me [1/1]"), "{s:?}");
    }

    fn select_link(p: &mut Pager, url: &str) {
        for _ in 0..p.links.len() {
            p.handle_action(&Action::NextLink);
            if p.selected.is_some_and(|nav| p.link_label(nav) == url) {
                return;
            }
        }
        panic!("no link {url}");
    }

    #[test]
    fn test_follow_link_and_back() {
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        assert_eq!(p.bundle_root.as_deref(), Some(b.as_path()));
        assert_eq!(p.display_name, "bundle:/index.md");
        p.handle_action(&Action::GoBottom);
        let bottom = p.scroll_offset;
        select_link(&mut p, "tables/");
        assert!(p.message.as_deref().unwrap().contains("tables/"));
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.display_name, "bundle:/tables/index.md");
        assert_eq!(p.history.len(), 1);
        // (A key press clears the Tab message first.)
        p.message = None;
        assert!(p.status_line().text.contains("‹1 bundle:/tables/index.md"));

        // Follow `t.md#usage`: opens scrolled to the heading.
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        let usage = p.anchors.iter().find(|(a, _)| a == "usage").unwrap().1;
        assert_eq!(p.scroll_offset, usage.min(p.max_scroll()));
        assert!(p.scroll_offset > 0);

        p.handle_action(&Action::Back);
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/index.md");
        assert_eq!(p.scroll_offset, bottom);
        assert!(p.history.is_empty());
        p.handle_action(&Action::Back);
        assert_eq!(p.message.as_deref(), Some("No previous document"));
    }

    #[test]
    fn test_back_stack_keeps_paths_not_text() {
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        p.handle_action(&Action::GoBottom);
        let bottom = p.scroll_offset;
        select_link(&mut p, "tables/");
        p.handle_action(&Action::FollowLink);
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        assert!(
            p.history
                .iter()
                .all(|page| matches!(page.source, PageSource::File { .. })),
            "file pages are re-read on Back"
        );
        // Re-read on Back: the page and its position come back.
        p.message = None;
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/tables/index.md");
        assert!(p.markdown.contains("[T](t.md#usage)"));
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/index.md");
        assert_eq!(p.scroll_offset, bottom);
        assert!(p.message.is_none(), "{:?}", p.message);
    }

    #[test]
    fn test_back_to_deleted_file_skips_it() {
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        p.handle_action(&Action::GoBottom);
        let bottom = p.scroll_offset;
        select_link(&mut p, "tables/");
        p.handle_action(&Action::FollowLink);
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        std::fs::remove_file(b.join("tables/index.md")).unwrap();

        p.handle_action(&Action::Back);
        // Still on t.md, with a message; the missing page is dropped.
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        let msg = p.message.clone().unwrap();
        assert!(msg.contains("index.md"), "{msg}");
        assert_eq!(p.history.len(), 1);
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/index.md");
        assert_eq!(p.scroll_offset, bottom);
    }

    #[test]
    fn test_back_to_changed_file_says_so() {
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        p.handle_action(&Action::GoBottom);
        select_link(&mut p, "tables/");
        p.handle_action(&Action::FollowLink);
        std::fs::write(b.join("index.md"), "# Demo\n\nShort now.\n").unwrap();
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/index.md");
        assert!(p.markdown.contains("Short now."));
        assert!(p.message.as_deref().unwrap().contains("changed"));
        assert!(p.scroll_offset <= p.max_scroll());
        assert_eq!(p.selected, None);
    }

    #[test]
    fn test_back_to_same_size_edit_says_so() {
        let b = bundle();
        let mut p = open_pager(&b.join("tables/index.md"), 60, 10);
        select_link(&mut p, "t.md#usage");
        p.handle_action(&Action::FollowLink);
        // Same length, another target.
        std::fs::write(b.join("tables/index.md"), "# Tables\n\n* [T](u.md#usage)\n").unwrap();
        p.handle_action(&Action::Back);
        assert!(p.markdown.contains("u.md"));
        assert!(
            p.message.as_deref().unwrap().contains("changed"),
            "{:?}",
            p.message
        );
        assert_eq!(p.selected, None);
    }

    #[test]
    #[cfg(unix)]
    fn test_back_rechecks_the_bundle_boundary() {
        // A page on the back stack swapped for a symlink out of the bundle
        // is not shown: Back checks it as following a link would.
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        select_link(&mut p, "tables/");
        p.handle_action(&Action::FollowLink);
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        let outside = b.parent().unwrap().join("outside.md");
        std::fs::remove_file(b.join("tables/index.md")).unwrap();
        std::os::unix::fs::symlink(&outside, b.join("tables/index.md")).unwrap();

        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        assert!(!p.markdown.contains("# Outside"));
        let msg = p.message.clone().unwrap();
        assert!(msg.contains("outside the bundle"), "{msg}");
        assert_eq!(p.history.len(), 1);
        // A directory in its place is no document either.
        std::fs::remove_file(b.join("index.md")).unwrap();
        std::fs::create_dir(b.join("index.md")).unwrap();
        p.handle_action(&Action::Back);
        assert_eq!(p.display_name, "bundle:/tables/t.md");
        assert!(p.history.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn test_back_keeps_text_of_non_regular_input() {
        let dir = crate::source::test_dir("pager-fifo");
        let fifo = dir.join("pipe.md");
        crate::source::mkfifo(&fifo);
        std::fs::write(dir.join("other.md"), "# Other\n").unwrap();
        let md = format!("{}[other](other.md)\n", long_doc(30));
        let mut p = Pager::new(
            md.clone(),
            Some("pipe.md"),
            Some(fifo),
            &Caps::default(),
            (60, 10),
            Box::new(NoopRenderer),
        );
        p.handle_action(&Action::GoBottom);
        let bottom = p.scroll_offset;
        select_link(&mut p, "other.md");
        p.handle_action(&Action::FollowLink);
        assert!(p.markdown.contains("# Other"));
        assert!(matches!(p.history[0].source, PageSource::Text(_)));
        // The text is kept, so Back does not open the FIFO again.
        p.handle_action(&Action::Back);
        assert_eq!(p.markdown, md);
        assert_eq!(p.scroll_offset, bottom);
    }

    #[test]
    fn test_unfollowable_links_give_messages() {
        let b = bundle();
        let mut p = open_pager(&b.join("index.md"), 60, 10);
        p.handle_action(&Action::GoBottom);
        for (url, msg) in [
            ("gone.md", "Not found: gone.md"),
            (
                "../outside.md",
                "Not followed (outside the bundle): ../outside.md",
            ),
            ("https://example.org", "External link: https://example.org"),
        ] {
            select_link(&mut p, url);
            p.handle_action(&Action::FollowLink);
            assert_eq!(p.message.as_deref(), Some(msg));
            assert!(p.history.is_empty());
        }
    }

    #[test]
    fn test_frontmatter_link_and_toggle() {
        let b = bundle();
        let mut p = open_pager(&b.join("tables/t.md"), 60, 10);
        let collapsed = p.document.lines.len();
        assert!(p.document.lines[0].plain_text().starts_with("▸ Table"));
        // The replacement in the summary line is followable.
        p.handle_action(&Action::NextLink);
        assert_eq!(p.link_label(p.selected.unwrap()), "/index.md");
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.display_name, "bundle:/index.md");
        p.handle_action(&Action::Back);

        p.handle_action(&Action::ScrollDown(5));
        p.handle_action(&Action::ToggleFrontmatter);
        let expanded = p.document.lines.len();
        assert!(expanded > collapsed);
        assert!(p.document.lines[0].plain_text().starts_with("▾ Table"));
        // The content stays where it was.
        assert_eq!(p.scroll_offset, 5 + expanded - collapsed);
        p.handle_action(&Action::ToggleFrontmatter);
        assert_eq!(p.scroll_offset, 5);
    }

    #[test]
    fn test_enter_scrolls_without_visible_selection() {
        let mut p = pager(&long_doc(50), 60, 10);
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.scroll_offset, 1);
        p.handle_action(&Action::NextLink);
        assert_eq!(p.message.as_deref(), Some("No links"));
        // Stdin: local links cannot be followed.
        let mut p = pager("[a](a.md)", 60, 10);
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        assert_eq!(
            p.message.as_deref(),
            Some("Links cannot be followed from standard input")
        );
    }

    // -- hidden characters --

    fn doc_text(p: &Pager) -> String {
        p.document
            .lines
            .iter()
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_hidden_chars_warning_toggle_and_indicator() {
        let md = format!("a\u{200B}b \u{202E}c\n\n{}", long_doc(40));
        let mut p = pager(&md, 60, 10);
        assert_eq!(p.hidden, 2);
        assert_eq!(
            p.message.as_deref(),
            Some("⚠ 2 hidden characters (i: hide markers)")
        );
        assert!(doc_text(&p).contains("a⟨ZWSP⟩b ⟨RLO⟩c"));
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert!(frame.contains("⟨ZWSP⟩"));
        assert!(!frame.contains('\u{200B}') && !frame.contains('\u{202E}'));

        p.handle_action(&Action::ScrollDown(10));
        p.handle_action(&Action::ToggleHiddenMarkers);
        assert!(!p.hidden_markers);
        assert!(doc_text(&p).contains("ab c"));
        assert!(!doc_text(&p).contains('⟨'));
        assert_eq!(p.scroll_offset, 10);
        assert_eq!(
            p.message.as_deref(),
            Some("Markers hidden: 2 hidden characters removed (i: show)")
        );
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert!(!frame.contains('\u{200B}') && !frame.contains('\u{202E}'));
        // Without a message, a persistent indicator.
        p.message = None;
        assert!(
            p.status_line().text.starts_with(" ⚠2 doc.md"),
            "{:?}",
            p.status_line()
        );

        p.handle_action(&Action::ToggleHiddenMarkers);
        assert!(p.hidden_markers);
        assert!(doc_text(&p).contains("a⟨ZWSP⟩b"));
        assert_eq!(
            p.message.as_deref(),
            Some("Markers shown: 2 hidden characters")
        );
        p.message = None;
        assert!(p.status_line().text.starts_with(" doc.md"));
    }

    #[test]
    fn test_no_hidden_chars_no_warning() {
        let mut p = pager("plain 👩\u{200D}💻 text", 60, 10);
        assert_eq!(p.hidden, 0);
        assert!(p.message.is_none());
        p.handle_action(&Action::ToggleHiddenMarkers);
        assert_eq!(
            p.message.as_deref(),
            Some("No hidden characters (markers off)")
        );
        p.message = None;
        assert!(p.status_line().text.starts_with(" doc.md"));
        assert_eq!(p.hidden, 0);
    }

    #[test]
    fn test_hidden_count_per_document() {
        let dir = crate::source::test_dir("pager-hidden");
        std::fs::write(dir.join("a.md"), "# A\n\n[b](b.md)\n").unwrap();
        std::fs::write(dir.join("b.md"), "# B\n\nx\u{2060}y\n").unwrap();
        let mut p = open_pager(&dir.join("a.md"), 60, 10);
        assert_eq!(p.hidden, 0);
        assert!(p.message.is_none());
        p.handle_action(&Action::ToggleHiddenMarkers);
        select_link(&mut p, "b.md");
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.hidden, 1);
        assert_eq!(
            p.message.as_deref(),
            Some("⚠ 1 hidden character (i: show markers)")
        );
        // Markers stay off for the new document.
        assert!(doc_text(&p).contains("xy"));
        p.handle_action(&Action::Back);
        assert_eq!(p.hidden, 0);
        p.message = None;
        assert!(!p.status_line().text.contains('⚠'));
    }

    #[test]
    fn test_decoded_fragment_sanitized_in_status() {
        let mut p = pager(
            "[jump](#a%E2%80%8B%E2%81%A0%1B%5D0%3Bx%07)\n\n# A\n",
            80,
            10,
        );
        p.handle_action(&Action::NextLink);
        p.handle_action(&Action::FollowLink);
        assert_eq!(p.message.as_deref(), Some("No heading #a???]0;x?"));
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert!(frame.contains("No heading #a???]0;x?"));
        assert!(!frame.contains('\u{200B}') && !frame.contains('\u{2060}'));
        assert!(!frame.contains('\x07'));
    }

    #[test]
    fn test_output_drops_control_chars() {
        let mut p = pager("x", 40, 4);
        p.document.lines = vec![StyledLine::new(vec![StyledSpan::plain(
            "a\x07b\u{9b}c\x1b",
        )])];
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert!(frame.contains("abc"));
        assert!(!frame.contains('\x07') && !frame.contains('\u{9b}'));
    }

    #[test]
    fn test_selected_link_is_highlighted() {
        let mut p = pager("[a](https://a.example) b", 40, 4);
        let before = String::from_utf8(p.render_frame().unwrap()).unwrap();
        p.handle_action(&Action::NextLink);
        let after = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert_ne!(before, after);
        p.handle_action(&Action::Escape);
        assert!(p.selected.is_none());
    }

    // -- state machine --

    #[test]
    fn test_count_prefix() {
        let mut p = pager(&long_doc(100), 60, 11);
        p.handle_action(&Action::Digit(5));
        p.handle_action(&Action::ScrollDown(1));
        assert_eq!(p.scroll_offset, 5);
        p.handle_action(&Action::Digit(5));
        p.handle_action(&Action::Digit(0));
        p.handle_action(&Action::GoTop);
        assert_eq!(p.scroll_offset, 49);
        p.handle_action(&Action::Digit(1));
        p.handle_action(&Action::GoBottom);
        assert_eq!(p.scroll_offset, 0);
        p.handle_action(&Action::GoBottom);
        assert_eq!(p.scroll_offset, p.max_scroll());
        // A leading 0 is not a count.
        p.handle_action(&Action::Digit(0));
        assert!(p.count.is_none());
    }

    #[test]
    fn test_paging_on_tiny_viewport() {
        let mut p = pager(&long_doc(20), 60, 2);
        p.handle_action(&Action::PageDown);
        assert_eq!(p.scroll_offset, 1);
        p.handle_action(&Action::HalfPageDown);
        assert_eq!(p.scroll_offset, 2);
    }

    #[test]
    fn test_help_mode_is_modal() {
        let mut p = pager(&long_doc(100), 60, 11);
        p.handle_action(&Action::ToggleHelp);
        assert_eq!(p.mode, InputMode::Help);
        p.handle_action(&Action::ScrollDown(1));
        assert_eq!(p.scroll_offset, 0);
        assert_eq!(p.help_scroll, 1);
        p.handle_action(&Action::ToggleHelp);
        assert_eq!(p.mode, InputMode::Normal);
    }

    #[test]
    fn test_search_flow_and_messages() {
        let mut md = long_doc(50);
        md.push_str("Needle here\n\n");
        md.push_str(&long_doc(50));
        let mut p = pager(&md, 60, 11);
        p.handle_action(&Action::StartSearch);
        for c in "needle".chars() {
            p.handle_action(&Action::SearchInput(c));
        }
        p.handle_action(&Action::SearchConfirm);
        let state = p.search_state.as_ref().unwrap();
        assert_eq!(state.match_count(), 1);
        let line = state.current_match().unwrap().line_idx;
        assert!(line >= p.scroll_offset && line < p.scroll_offset + p.viewport_height);

        p.handle_action(&Action::NextMatch);
        assert!(p.message.as_deref().unwrap().contains("BOTTOM"));

        p.handle_action(&Action::StartSearch);
        for c in "zzz".chars() {
            p.handle_action(&Action::SearchInput(c));
        }
        p.handle_action(&Action::SearchConfirm);
        assert_eq!(p.message.as_deref(), Some("Pattern not found: zzz"));
        // Old search kept.
        assert_eq!(p.search_state.as_ref().unwrap().query, "needle");

        p.handle_action(&Action::Escape);
        assert!(p.search_state.is_none());
        p.handle_action(&Action::NextMatch);
        assert_eq!(p.message.as_deref(), Some("No previous search"));
    }

    #[test]
    fn test_late_colour_reply_is_not_typed() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let key = |code, modifiers| Event::Key(KeyEvent::new(code, modifiers));
        let mut p = pager(&long_doc(200), 60, 11);
        p.scroll_offset = 50;
        // the start-up colour query got no answer in time
        p.replies = input::ReplyFilter::new(true, std::time::Instant::now());
        // ESC ] 11;rgb:ffff/ffff/ffff ESC \ as crossterm reports it.
        let mut events = vec![key(KeyCode::Char(']'), KeyModifiers::ALT)];
        events.extend(
            "11;rgb:ffff/ffff/ffff"
                .chars()
                .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE)),
        );
        events.push(key(KeyCode::Char('\\'), KeyModifiers::ALT));
        for e in &events {
            assert_eq!(p.handle_event(e), Flow::Continue);
        }
        assert_eq!(p.mode, InputMode::Normal);
        assert_eq!(p.scroll_offset, 50);
        assert_eq!(p.count, None);
        assert_eq!(
            p.handle_event(&key(KeyCode::Char('q'), KeyModifiers::NONE)),
            Flow::Quit
        );
    }

    #[test]
    fn test_search_prompt_editing() {
        let mut p = pager("x", 60, 11);
        p.handle_action(&Action::StartSearch);
        for c in "foo bar".chars() {
            p.handle_action(&Action::SearchInput(c));
        }
        p.handle_action(&Action::SearchInput('\u{9b}'));
        assert_eq!(p.search_input, "foo bar");
        p.handle_action(&Action::SearchDeleteWord);
        assert_eq!(p.search_input, "foo ");
        p.handle_action(&Action::SearchClearLine);
        assert_eq!(p.search_input, "");
        p.handle_action(&Action::SearchBackspace);
        assert_eq!(p.mode, InputMode::Normal);
    }

    #[test]
    fn test_search_delete_word_multibyte_whitespace() {
        // NBSP (2 bytes), U+2003 and U+3000 (3 bytes): Ctrl-W must cut after
        // the whole whitespace character, not inside it.
        for (input, expected) in [
            ("a\u{a0}b", "a\u{a0}"),
            ("foo\u{3000}bar", "foo\u{3000}"),
            ("x\u{2003}y\u{2003}", "x\u{2003}"),
            ("\u{3000}\u{a0}", ""),
            ("äöü", ""),
        ] {
            let mut p = pager("x", 60, 11);
            p.handle_action(&Action::StartSearch);
            for c in input.chars() {
                p.handle_action(&Action::SearchInput(c));
            }
            p.handle_action(&Action::SearchDeleteWord);
            assert_eq!(p.search_input, expected, "input {input:?}");
            p.handle_action(&Action::SearchBackspace);
            p.handle_action(&Action::SearchDeleteWord);
        }
    }

    #[test]
    fn test_resize_keeps_current_match() {
        let md = (0..40).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "para {i} foo\n");
            s
        });
        let mut p = pager(&md, 60, 11);
        p.handle_action(&Action::StartSearch);
        for c in "foo".chars() {
            p.handle_action(&Action::SearchInput(c));
        }
        p.handle_action(&Action::SearchConfirm);
        for _ in 0..5 {
            p.handle_action(&Action::NextMatch);
        }
        let before = p.search_state.as_ref().unwrap().current_idx;
        p.handle_action(&Action::Resize(70, 15));
        let state = p.search_state.as_ref().unwrap();
        assert_eq!(state.current_idx, before);
        let line = state.current_match().unwrap().line_idx;
        assert!(line >= p.scroll_offset && line < p.scroll_offset + p.viewport_height);
    }

    #[test]
    fn test_height_only_resize_does_not_rerender() {
        let mut p = pager(&long_doc(200), 60, 20);
        p.handle_action(&Action::GoBottom);
        let lines = p.document.lines.as_ptr();
        let total = p.document.lines.len();

        p.handle_action(&Action::Resize(60, 40));
        assert_eq!(p.document.lines.as_ptr(), lines, "document re-rendered");
        assert_eq!(p.viewport_height, 39);
        assert_eq!(p.scroll_offset, p.max_scroll(), "scroll clamped");

        p.handle_action(&Action::Resize(60, 10));
        assert_eq!(p.document.lines.as_ptr(), lines);
        assert_eq!(p.document.lines.len(), total);
        assert_eq!(p.viewport_height, 9);

        // A width change still re-renders.
        let md = "word ".repeat(400);
        let mut p = pager(&md, 60, 20);
        let before = p.document.lines.len();
        p.handle_action(&Action::Resize(30, 20));
        assert!(p.document.lines.len() > before);
    }

    #[test]
    fn test_height_only_resize_keeps_current_match_visible() {
        let md = (0..40).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "para {i} {}\n", if i == 12 { "foo" } else { "bar" });
            s
        });
        let mut p = pager(&md, 60, 31);
        p.handle_action(&Action::StartSearch);
        for c in "foo".chars() {
            p.handle_action(&Action::SearchInput(c));
        }
        p.handle_action(&Action::SearchConfirm);
        let line = p
            .search_state
            .as_ref()
            .unwrap()
            .current_match()
            .unwrap()
            .line_idx;
        assert!(line >= p.scroll_offset && line < p.scroll_offset + p.viewport_height);
        p.handle_action(&Action::Resize(60, 6));
        assert!(
            line >= p.scroll_offset && line < p.scroll_offset + p.viewport_height,
            "{line} not in {}+{}",
            p.scroll_offset,
            p.viewport_height
        );
    }

    #[test]
    fn test_frame_skips_last_cell_and_clips() {
        let md = format!("```\n{}\n```\n\n{}\n", "x".repeat(200), "word ".repeat(50));
        let p = Pager::new(
            md,
            Some("/a/very/long/path/name/that/does/not/fit/in/the/status/bar/at/all.md"),
            None,
            &Caps::default(),
            (30, 6),
            Box::new(NoopRenderer),
        );
        assert!(p.status_line().width() <= 29);
        let frame = String::from_utf8(p.render_frame().unwrap()).unwrap();
        assert!(frame.contains("all.md"));
    }
}
