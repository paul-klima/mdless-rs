//! Keyboard/terminal event → [`Action`] mapping.
//!
//! The mapping is pure (no I/O) so it can be unit-tested. Count prefixes
//! (`50g`, `5j`) are reported as [`Action::Digit`] and accumulated by the
//! pager.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Scroll down by `n` lines (multiplied by a count prefix).
    ScrollDown(usize),
    /// Scroll up by `n` lines (multiplied by a count prefix).
    ScrollUp(usize),
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    /// Go to the top, or to line N with a count prefix.
    GoTop,
    /// Go to the bottom, or to line N with a count prefix.
    GoBottom,
    StartSearch,
    NextMatch,
    PrevMatch,
    NextHeading,
    PrevHeading,
    /// Tab: select the next link (Shift-Tab: the previous one).
    NextLink,
    PrevLink,
    /// Enter: follow the selected link if it is visible, else scroll down.
    FollowLink,
    /// Backspace: back to the previous document.
    Back,
    /// `m`: collapse or expand the frontmatter.
    ToggleFrontmatter,
    /// `i`: show or hide the markers for hidden characters.
    ToggleHiddenMarkers,
    /// Open help (normal mode) or close it (help mode).
    ToggleHelp,
    /// Esc in normal mode: clear search highlight, count and message.
    Escape,
    /// Ctrl-L: full redraw.
    Redraw,
    /// Ctrl-Z: suspend to the shell.
    Suspend,
    /// A digit of a count prefix.
    Digit(u8),
    Quit,
    Resize(u16, u16),
    // Search mode actions
    SearchInput(char),
    SearchBackspace,
    SearchClearLine,
    SearchDeleteWord,
    SearchConfirm,
    SearchCancel,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Search,
    Help,
}

/// A normalised key: a plain character (Shift folded in), a Ctrl-chord, or
/// a special key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Char(char),
    Ctrl(char),
    Other(KeyCode),
}

/// Normalise a key event. Returns `None` for releases (Windows / kitty
/// protocol report both press and release) and for Alt-chords.
fn normalize(ev: &KeyEvent) -> Option<Key> {
    if ev.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    let alt = ev.modifiers.contains(KeyModifiers::ALT);
    match ev.code {
        KeyCode::Char(_) if alt => None,
        KeyCode::Char(c) if ctrl => Some(Key::Ctrl(c.to_ascii_lowercase())),
        KeyCode::Char(c) => Some(Key::Char(c)),
        code => Some(Key::Other(code)),
    }
}

pub fn map_event(event: &Event, mode: InputMode) -> Action {
    match event {
        Event::Resize(w, h) => Action::Resize(*w, *h),
        Event::Key(ev) => normalize(ev).map_or(Action::None, |key| match mode {
            InputMode::Normal => map_normal(key),
            InputMode::Search => map_search(key),
            InputMode::Help => map_help(key),
        }),
        _ => Action::None,
    }
}

/// Keys shared between normal mode and help mode (scrolling, quitting).
const fn map_motion(key: Key) -> Action {
    match key {
        Key::Ctrl('c') => Action::Quit,
        Key::Char('j') | Key::Ctrl('e' | 'n') | Key::Other(KeyCode::Down | KeyCode::Enter) => {
            Action::ScrollDown(1)
        }
        Key::Char('k') | Key::Ctrl('y' | 'p') | Key::Other(KeyCode::Up) => Action::ScrollUp(1),
        Key::Char('d') | Key::Ctrl('d') => Action::HalfPageDown,
        Key::Char('u') | Key::Ctrl('u') => Action::HalfPageUp,
        Key::Char('f' | ' ') | Key::Ctrl('f') | Key::Other(KeyCode::PageDown) => Action::PageDown,
        Key::Char('b') | Key::Ctrl('b') | Key::Other(KeyCode::PageUp) => Action::PageUp,
        Key::Char('g') | Key::Other(KeyCode::Home) => Action::GoTop,
        Key::Char('G') | Key::Other(KeyCode::End) => Action::GoBottom,
        Key::Ctrl('l') => Action::Redraw,
        Key::Ctrl('z') => Action::Suspend,
        _ => Action::None,
    }
}

const fn map_normal(key: Key) -> Action {
    match key {
        Key::Char('q') => Action::Quit,
        Key::Char(c @ '0'..='9') => Action::Digit(c as u8 - b'0'),
        Key::Char('/') => Action::StartSearch,
        Key::Char('n') => Action::NextMatch,
        Key::Char('N') => Action::PrevMatch,
        Key::Char(']') => Action::NextHeading,
        Key::Char('[') => Action::PrevHeading,
        Key::Char('h' | 'H' | '?') => Action::ToggleHelp,
        Key::Char('m') => Action::ToggleFrontmatter,
        Key::Char('i') => Action::ToggleHiddenMarkers,
        Key::Other(KeyCode::Tab) => Action::NextLink,
        Key::Other(KeyCode::BackTab) => Action::PrevLink,
        Key::Other(KeyCode::Enter) => Action::FollowLink,
        Key::Other(KeyCode::Backspace) => Action::Back,
        Key::Other(KeyCode::Esc) => Action::Escape,
        other => map_motion(other),
    }
}

const fn map_help(key: Key) -> Action {
    match key {
        Key::Char('q' | 'h' | 'H' | '?') | Key::Other(KeyCode::Esc) => Action::ToggleHelp,
        other => map_motion(other),
    }
}

const fn map_search(key: Key) -> Action {
    match key {
        Key::Other(KeyCode::Enter) => Action::SearchConfirm,
        Key::Other(KeyCode::Esc) | Key::Ctrl('c' | 'g') => Action::SearchCancel,
        Key::Other(KeyCode::Backspace) | Key::Ctrl('h') => Action::SearchBackspace,
        Key::Ctrl('u') => Action::SearchClearLine,
        Key::Ctrl('w') => Action::SearchDeleteWord,
        Key::Char(c) => Action::SearchInput(c),
        _ => Action::None,
    }
}

/// Longest colour-reply body swallowed after `ESC ]` (`11;rgb:ffff/ffff/ffff`
/// is 21 characters).
const MAX_REPLY_CHARS: usize = 64;

/// Discards terminal replies to the start-up colour query (OSC 10/11) that
/// arrive after its timeout, e.g. over a slow ssh link.
///
/// crossterm does not parse OSC: `ESC ] 11;rgb:…/…/… ESC \` reaches the
/// pager as Alt-`]`, plain characters (`1`, `g`, `b`, `/`, …, which would
/// scroll and start a search) and Alt-`\` (or Ctrl-G for a BEL terminator).
/// The DA1 answer (`CSI ? … c`) is already filtered by crossterm. Alt-`]`
/// does nothing in the pager, so after it every character that can occur in
/// a colour reply is dropped until the terminator; any other key, more than
/// [`MAX_REPLY_CHARS`] characters, or a pause longer than [`REPLY_GAP`]
/// ends the reply and counts again.
///
/// A late reply can only follow the start-up query and arrives as one
/// burst, so the filter is armed only when the query got no answer, and
/// only for [`REPLY_WINDOW`] after start-up. Keys typed after an accidental
/// Alt-`]` therefore still work.
#[derive(Debug, Default)]
pub struct ReplyFilter {
    /// Characters swallowed so far, while inside a reply, and when the last
    /// event of the reply was seen.
    swallowed: Option<(usize, Instant)>,
    /// Alt-`]` starts a reply only before this instant (`None`: never).
    armed_until: Option<Instant>,
}

/// How long after start-up a late colour reply is expected.
pub const REPLY_WINDOW: Duration = Duration::from_secs(5);

/// Longest pause between two events of one reply; a terminal sends the
/// reply in one write, so it arrives as a burst.
pub const REPLY_GAP: Duration = Duration::from_millis(50);

impl ReplyFilter {
    /// A filter armed for [`REPLY_WINDOW`] from `now` if `armed` (the
    /// start-up colour query got no answer in time), else a no-op filter.
    pub fn new(armed: bool, now: Instant) -> Self {
        Self {
            swallowed: None,
            armed_until: armed.then(|| now.checked_add(REPLY_WINDOW)).flatten(),
        }
    }

    /// Whether `event` belongs to a late terminal reply and must be ignored.
    pub fn discard(&mut self, event: &Event) -> bool {
        self.discard_at(event, Instant::now())
    }

    /// [`Self::discard`] for an event seen at `now`.
    pub fn discard_at(&mut self, event: &Event, now: Instant) -> bool {
        let Event::Key(ev) = event else {
            return false;
        };
        let alt = ev.modifiers == KeyModifiers::ALT;
        let plain = (ev.modifiers - KeyModifiers::SHIFT).is_empty();
        let ctrl = ev.modifiers == KeyModifiers::CONTROL;
        if let Some((n, last)) = self.swallowed.take()
            && now.saturating_duration_since(last) <= REPLY_GAP
        {
            match ev.code {
                KeyCode::Char('\\') if alt => return true,
                KeyCode::Char('g') if ctrl => return true,
                KeyCode::Char(c) if plain && n < MAX_REPLY_CHARS && is_reply_char(c) => {
                    self.swallowed = Some((n + 1, now));
                    return true;
                }
                _ => {}
            }
        }
        if alt && ev.code == KeyCode::Char(']') && self.armed_until.is_some_and(|t| now < t) {
            self.swallowed = Some((0, now));
            return true;
        }
        false
    }
}

/// Characters of an OSC 10/11 colour reply body (`11;rgb:ffff/ffff/ffff`,
/// `rgba:…`, `#rrggbb`).
const fn is_reply_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, 'r' | 'g' | 'b' | ';' | ':' | '/' | '#')
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventState;

    fn ev(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers,
            kind,
            state: KeyEventState::NONE,
        })
    }

    fn key(code: KeyCode) -> Event {
        ev(code, KeyModifiers::NONE, KeyEventKind::Press)
    }

    fn ch(c: char) -> Event {
        key(KeyCode::Char(c))
    }

    fn key_shift(c: char) -> Event {
        ev(KeyCode::Char(c), KeyModifiers::SHIFT, KeyEventKind::Press)
    }

    fn ctrl(c: char) -> Event {
        ev(KeyCode::Char(c), KeyModifiers::CONTROL, KeyEventKind::Press)
    }

    fn normal(e: &Event) -> Action {
        map_event(e, InputMode::Normal)
    }

    fn alt(c: char) -> Event {
        ev(KeyCode::Char(c), KeyModifiers::ALT, KeyEventKind::Press)
    }

    /// The events crossterm makes of `ESC ] body <terminator>`.
    fn osc_reply(body: &str, terminator: &Event) -> Vec<Event> {
        let mut events = vec![alt(']')];
        events.extend(body.chars().map(|c| {
            if c.is_ascii_uppercase() {
                key_shift(c)
            } else {
                ch(c)
            }
        }));
        events.push(terminator.clone());
        events
    }

    /// A filter armed at `t0`; events are fed at `t0 + ms`.
    struct Clock {
        filter: ReplyFilter,
        t0: Instant,
    }

    impl Clock {
        fn armed(armed: bool) -> Self {
            let t0 = Instant::now();
            Self {
                filter: ReplyFilter::new(armed, t0),
                t0,
            }
        }

        fn discard(&mut self, e: &Event, ms: u64) -> bool {
            self.filter
                .discard_at(e, self.t0 + Duration::from_millis(ms))
        }
    }

    #[test]
    fn test_reply_filter_discards_late_colour_replies() {
        let mut c = Clock::armed(true);
        let mut events = osc_reply("10;rgb:0000/0000/0000", &alt('\\'));
        events.extend(osc_reply("11;rgb:FFFF/ffff/ffff", &alt('\\')));
        events.extend(osc_reply("11;rgba:ff/ff/ff/ff", &ctrl('g')));
        events.extend(osc_reply("11;#ffffff", &ctrl('g')));
        for e in &events {
            assert!(c.discard(e, 1000), "{e:?} not discarded");
        }
        // Keys after the reply are real again.
        for k in ['q', '1', '0', 'g', '/'] {
            assert!(!c.discard(&ch(k), 1001));
        }
        assert!(!c.discard(&Event::Resize(80, 24), 1001));
    }

    #[test]
    fn test_reply_filter_lets_real_keys_through() {
        let mut c = Clock::armed(true);
        // Alt-] then a key that cannot be part of a reply: the key counts.
        assert!(c.discard(&alt(']'), 0));
        assert!(!c.discard(&ch('q'), 0));
        assert!(!c.discard(&ch('0'), 0));
        assert!(c.discard(&alt(']'), 0));
        assert!(!c.discard(&key(KeyCode::Enter), 0));
        assert!(c.discard(&alt(']'), 0));
        assert!(!c.discard(&ctrl('c'), 0));
        // An unterminated "reply" stops being swallowed after a bound.
        assert!(c.discard(&alt(']'), 0));
        let swallowed = (0..200).take_while(|_| c.discard(&ch('0'), 0)).count();
        assert_eq!(swallowed, MAX_REPLY_CHARS);
        assert!(!c.discard(&ch('0'), 0));
    }

    /// Review 2.1.1 terminal-1: after an accidental Alt-] (or a coalesced
    /// Esc + `]`), keys typed by a human are not swallowed.
    #[test]
    fn test_reply_filter_is_time_bounded() {
        // A pause longer than REPLY_GAP ends the reply.
        let mut c = Clock::armed(true);
        assert!(c.discard(&alt(']'), 100));
        assert!(c.discard(&ch('1'), 120), "within the burst");
        for (i, k) in ['d', '5', '0', 'g', 'd'].into_iter().enumerate() {
            let ms = 1600 + 400 * u64::try_from(i).unwrap();
            assert!(!c.discard(&ch(k), ms), "{k} swallowed");
        }
        // After the start-up window Alt-] is just a key.
        let late = u64::try_from(REPLY_WINDOW.as_millis()).unwrap() + 1;
        assert!(!c.discard(&alt(']'), late));
        assert!(!c.discard(&ch('d'), late));
        // Not armed (the query was answered or not sent): never swallows.
        let mut c = Clock::armed(false);
        assert!(!c.discard(&alt(']'), 0));
        assert!(!c.discard(&ch('d'), 0));
        let mut filter = ReplyFilter::default();
        assert!(!filter.discard(&alt(']')));
    }

    #[test]
    fn test_normal_quit() {
        assert_eq!(normal(&ch('q')), Action::Quit);
        assert_eq!(normal(&ctrl('c')), Action::Quit);
    }

    #[test]
    fn test_normal_scroll() {
        assert_eq!(normal(&ch('j')), Action::ScrollDown(1));
        assert_eq!(normal(&ch('k')), Action::ScrollUp(1));
        assert_eq!(normal(&key(KeyCode::Enter)), Action::FollowLink);
        assert_eq!(normal(&ctrl('e')), Action::ScrollDown(1));
        assert_eq!(normal(&ctrl('y')), Action::ScrollUp(1));
        assert_eq!(normal(&ctrl('n')), Action::ScrollDown(1));
        assert_eq!(normal(&ctrl('p')), Action::ScrollUp(1));
    }

    #[test]
    fn test_paging_keys() {
        assert_eq!(normal(&ctrl('f')), Action::PageDown);
        assert_eq!(normal(&ctrl('b')), Action::PageUp);
        assert_eq!(normal(&ch(' ')), Action::PageDown);
        assert_eq!(normal(&ch('f')), Action::PageDown);
        assert_eq!(normal(&ch('b')), Action::PageUp);
        assert_eq!(normal(&ctrl('d')), Action::HalfPageDown);
        assert_eq!(normal(&ctrl('u')), Action::HalfPageUp);
    }

    #[test]
    fn test_normal_search() {
        assert_eq!(normal(&ch('/')), Action::StartSearch);
        assert_eq!(normal(&ch('n')), Action::NextMatch);
        assert_eq!(normal(&key_shift('N')), Action::PrevMatch);
        // Without the SHIFT modifier flag (some terminals) N still works.
        assert_eq!(normal(&ch('N')), Action::PrevMatch);
    }

    #[test]
    fn test_normal_go_bottom() {
        assert_eq!(normal(&key_shift('G')), Action::GoBottom);
        assert_eq!(normal(&ch('G')), Action::GoBottom);
        assert_eq!(normal(&key(KeyCode::End)), Action::GoBottom);
    }

    #[test]
    fn test_help_keys() {
        assert_eq!(normal(&ch('h')), Action::ToggleHelp);
        assert_eq!(normal(&key_shift('H')), Action::ToggleHelp);
        assert_eq!(normal(&key_shift('?')), Action::ToggleHelp);
        assert_eq!(normal(&ch('?')), Action::ToggleHelp);
    }

    #[test]
    fn test_misc_normal_keys() {
        assert_eq!(normal(&key(KeyCode::Esc)), Action::Escape);
        assert_eq!(normal(&ctrl('l')), Action::Redraw);
        assert_eq!(normal(&ctrl('z')), Action::Suspend);
        assert_eq!(normal(&ch(']')), Action::NextHeading);
        assert_eq!(normal(&ch('[')), Action::PrevHeading);
        assert_eq!(normal(&ch('5')), Action::Digit(5));
        assert_eq!(normal(&ch('0')), Action::Digit(0));
    }

    #[test]
    fn test_link_and_frontmatter_keys() {
        assert_eq!(normal(&key(KeyCode::Tab)), Action::NextLink);
        assert_eq!(normal(&key(KeyCode::BackTab)), Action::PrevLink);
        assert_eq!(normal(&key(KeyCode::Enter)), Action::FollowLink);
        assert_eq!(normal(&key(KeyCode::Backspace)), Action::Back);
        assert_eq!(normal(&ch('m')), Action::ToggleFrontmatter);
        assert_eq!(normal(&ch('i')), Action::ToggleHiddenMarkers);
        // In help, Enter still scrolls and the link keys do nothing.
        assert_eq!(
            map_event(&key(KeyCode::Enter), InputMode::Help),
            Action::ScrollDown(1)
        );
        assert_eq!(map_event(&key(KeyCode::Tab), InputMode::Help), Action::None);
    }

    #[test]
    fn test_alt_chords_ignored() {
        let e = ev(KeyCode::Char('j'), KeyModifiers::ALT, KeyEventKind::Press);
        assert_eq!(normal(&e), Action::None);
    }

    #[test]
    fn test_release_events_ignored() {
        let e = ev(
            KeyCode::Char('j'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert_eq!(normal(&e), Action::None);
        let e = ev(KeyCode::Char('j'), KeyModifiers::NONE, KeyEventKind::Repeat);
        assert_eq!(normal(&e), Action::ScrollDown(1));
    }

    #[test]
    fn test_search_input() {
        assert_eq!(
            map_event(&ch('a'), InputMode::Search),
            Action::SearchInput('a')
        );
        assert_eq!(
            map_event(&key_shift('A'), InputMode::Search),
            Action::SearchInput('A')
        );
    }

    #[test]
    fn test_search_editing() {
        assert_eq!(
            map_event(&ctrl('u'), InputMode::Search),
            Action::SearchClearLine
        );
        assert_eq!(
            map_event(&ctrl('w'), InputMode::Search),
            Action::SearchDeleteWord
        );
        assert_eq!(
            map_event(&key(KeyCode::Backspace), InputMode::Search),
            Action::SearchBackspace
        );
        // Other ctrl chords are not inserted as text.
        assert_eq!(map_event(&ctrl('x'), InputMode::Search), Action::None);
    }

    #[test]
    fn test_search_confirm_cancel() {
        assert_eq!(
            map_event(&key(KeyCode::Enter), InputMode::Search),
            Action::SearchConfirm
        );
        assert_eq!(
            map_event(&key(KeyCode::Esc), InputMode::Search),
            Action::SearchCancel
        );
        assert_eq!(
            map_event(&ctrl('c'), InputMode::Search),
            Action::SearchCancel
        );
    }

    #[test]
    fn test_help_mode_swallows_keys() {
        let help = |e: &Event| map_event(e, InputMode::Help);
        assert_eq!(help(&ch('/')), Action::None);
        assert_eq!(help(&ch('n')), Action::None);
        assert_eq!(help(&ch('5')), Action::None);
        assert_eq!(help(&ch('q')), Action::ToggleHelp);
        assert_eq!(help(&key(KeyCode::Esc)), Action::ToggleHelp);
        assert_eq!(help(&ch('?')), Action::ToggleHelp);
        assert_eq!(help(&ch('j')), Action::ScrollDown(1));
        assert_eq!(help(&ctrl('c')), Action::Quit);
    }

    #[test]
    fn test_resize_event() {
        assert_eq!(normal(&Event::Resize(120, 40)), Action::Resize(120, 40));
        assert_eq!(
            map_event(&Event::Resize(1, 2), InputMode::Help),
            Action::Resize(1, 2)
        );
    }
}
