use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    ScrollDown(usize),
    ScrollUp(usize),
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    GoTop,
    GoBottom,
    StartSearch,
    NextMatch,
    PrevMatch,
    ToggleHelp,
    Quit,
    Resize(u16, u16),
    // Search mode actions
    SearchInput(char),
    SearchBackspace,
    SearchConfirm,
    SearchCancel,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Search,
}

pub const fn map_event(event: &Event, mode: InputMode) -> Action {
    match mode {
        InputMode::Normal => map_normal(event),
        InputMode::Search => map_search(event),
    }
}

const fn map_normal(event: &Event) -> Action {
    match *event {
        Event::Key(KeyEvent {
            code, modifiers, ..
        }) => match (code, modifiers) {
            (KeyCode::Char('q'), KeyModifiers::NONE)
            | (KeyCode::Char('c'), KeyModifiers::CONTROL) => Action::Quit,
            (KeyCode::Char('j') | KeyCode::Enter, KeyModifiers::NONE) | (KeyCode::Down, _) => {
                Action::ScrollDown(1)
            }
            (KeyCode::Char('k'), KeyModifiers::NONE) | (KeyCode::Up, _) => Action::ScrollUp(1),
            (KeyCode::Char('d'), KeyModifiers::NONE | KeyModifiers::CONTROL) => {
                Action::HalfPageDown
            }
            (KeyCode::Char('u'), KeyModifiers::NONE | KeyModifiers::CONTROL) => Action::HalfPageUp,
            (KeyCode::Char('f' | ' '), KeyModifiers::NONE) | (KeyCode::PageDown, _) => {
                Action::PageDown
            }
            (KeyCode::Char('b'), KeyModifiers::NONE) | (KeyCode::PageUp, _) => Action::PageUp,
            (KeyCode::Char('g'), KeyModifiers::NONE) | (KeyCode::Home, _) => Action::GoTop,
            (KeyCode::Char('G'), KeyModifiers::SHIFT) | (KeyCode::End, _) => Action::GoBottom,
            (KeyCode::Char('/'), KeyModifiers::NONE) => Action::StartSearch,
            (KeyCode::Char('n'), KeyModifiers::NONE) => Action::NextMatch,
            (KeyCode::Char('N'), KeyModifiers::SHIFT) => Action::PrevMatch,
            (KeyCode::Char('h'), KeyModifiers::NONE) => Action::ToggleHelp,
            _ => Action::None,
        },
        Event::Resize(w, h) => Action::Resize(w, h),
        _ => Action::None,
    }
}

const fn map_search(event: &Event) -> Action {
    match *event {
        Event::Key(KeyEvent {
            code, modifiers, ..
        }) => match (code, modifiers) {
            (KeyCode::Enter, _) => Action::SearchConfirm,
            (KeyCode::Esc, _) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => Action::SearchCancel,
            (KeyCode::Backspace, _) => Action::SearchBackspace,
            (KeyCode::Char(c), _) => Action::SearchInput(c),
            _ => Action::None,
        },
        Event::Resize(w, h) => Action::Resize(w, h),
        _ => Action::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        })
    }

    fn key_shift(code: KeyCode) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers: KeyModifiers::SHIFT,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        })
    }

    #[test]
    fn test_normal_quit() {
        assert_eq!(
            map_event(&key(KeyCode::Char('q')), InputMode::Normal),
            Action::Quit
        );
    }

    #[test]
    fn test_normal_scroll() {
        assert_eq!(
            map_event(&key(KeyCode::Char('j')), InputMode::Normal),
            Action::ScrollDown(1)
        );
        assert_eq!(
            map_event(&key(KeyCode::Char('k')), InputMode::Normal),
            Action::ScrollUp(1)
        );
    }

    #[test]
    fn test_normal_search() {
        assert_eq!(
            map_event(&key(KeyCode::Char('/')), InputMode::Normal),
            Action::StartSearch
        );
    }

    #[test]
    fn test_normal_go_bottom() {
        assert_eq!(
            map_event(&key_shift(KeyCode::Char('G')), InputMode::Normal),
            Action::GoBottom
        );
    }

    #[test]
    fn test_search_input() {
        assert_eq!(
            map_event(&key(KeyCode::Char('a')), InputMode::Search),
            Action::SearchInput('a')
        );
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
    }

    fn key_ctrl(code: KeyCode) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        })
    }

    #[test]
    fn test_ctrl_c_quits_normal() {
        assert_eq!(
            map_event(&key_ctrl(KeyCode::Char('c')), InputMode::Normal),
            Action::Quit
        );
    }

    #[test]
    fn test_space_page_down() {
        assert_eq!(
            map_event(&key(KeyCode::Char(' ')), InputMode::Normal),
            Action::PageDown
        );
    }

    #[test]
    fn test_resize_event() {
        assert_eq!(
            map_event(&Event::Resize(120, 40), InputMode::Normal),
            Action::Resize(120, 40)
        );
    }
}
