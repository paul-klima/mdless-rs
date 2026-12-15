//! Full-text search over the rendered document.
//!
//! The query is matched **literally** (regex metacharacters are escaped), which
//! is friendlier for prose than regex syntax. Matching is **smart-case**:
//! case-insensitive unless the query contains an uppercase letter. Each
//! rendered (wrapped) line is searched separately, so a match cannot span a
//! line break.

use crate::style::Document;
use regex::RegexBuilder;

/// Upper bound on the compiled pattern size; a literal query can only exceed
/// it if it is absurdly long.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct SearchMatch {
    pub line_idx: usize,
    /// Byte offset within the line's plain text where the match starts
    pub start_col: usize,
    /// Byte offset within the line's plain text where the match ends
    pub end_col: usize,
}

#[derive(Debug)]
pub struct SearchState {
    pub query: String,
    /// All matches, sorted by `(line_idx, start_col)`.
    pub matches: Vec<SearchMatch>,
    pub current_idx: Option<usize>,
}

/// Result of moving to another match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jump {
    /// There are no matches at all.
    NoMatches,
    /// Moved to a match without wrapping around the document.
    Moved,
    /// Moved to a match after wrapping around the end (or start).
    Wrapped,
}

/// Smart-case: case-insensitive unless the query has an uppercase letter.
fn is_case_insensitive(query: &str) -> bool {
    !query.chars().any(char::is_uppercase)
}

impl SearchState {
    /// Build a search over `document`. Returns an error message for an empty
    /// or unusable query. A query with zero matches is not an error; check
    /// [`SearchState::match_count`].
    pub fn new(query: String, document: &Document) -> Result<Self, String> {
        if query.is_empty() {
            return Err("Empty search".to_owned());
        }
        let regex = RegexBuilder::new(&regex::escape(&query))
            .case_insensitive(is_case_insensitive(&query))
            .size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map_err(|e| format!("Invalid search: {e}"))?;
        let matches = find_matches(&regex, document);
        let current_idx = if matches.is_empty() { None } else { Some(0) };
        Ok(Self {
            query,
            matches,
            current_idx,
        })
    }

    /// Index of the first match on or after `line`.
    fn first_at_or_after(&self, line: usize) -> usize {
        self.matches.partition_point(|m| m.line_idx < line)
    }

    /// Select the first match at or after `line`, wrapping to the first match
    /// of the document if there is none.
    pub fn select_from_line(&mut self, line: usize) -> Jump {
        if self.matches.is_empty() {
            self.current_idx = None;
            return Jump::NoMatches;
        }
        let idx = self.first_at_or_after(line);
        if idx < self.matches.len() {
            self.current_idx = Some(idx);
            Jump::Moved
        } else {
            self.current_idx = Some(0);
            Jump::Wrapped
        }
    }

    /// Move to the next match. If the current match is inside the visible
    /// range `[top, bottom)`, step from it; otherwise start at the first match
    /// at or after `top` (like `less`, which searches from the screen).
    pub fn next_from(&mut self, top: usize, bottom: usize) -> Jump {
        let len = self.matches.len();
        if len == 0 {
            return Jump::NoMatches;
        }
        match self.visible_current(top, bottom) {
            Some(idx) if idx + 1 < len => {
                self.current_idx = Some(idx + 1);
                Jump::Moved
            }
            Some(_) => {
                self.current_idx = Some(0);
                Jump::Wrapped
            }
            None => self.select_from_line(top),
        }
    }

    /// Mirror of [`SearchState::next_from`]: step back from a visible current
    /// match, otherwise pick the last match above `top`.
    pub fn prev_from(&mut self, top: usize, bottom: usize) -> Jump {
        let len = self.matches.len();
        if len == 0 {
            return Jump::NoMatches;
        }
        let from = self
            .visible_current(top, bottom)
            .unwrap_or_else(|| self.first_at_or_after(top));
        let candidate = from.checked_sub(1);
        if let Some(idx) = candidate {
            self.current_idx = Some(idx);
            Jump::Moved
        } else {
            self.current_idx = Some(len - 1);
            Jump::Wrapped
        }
    }

    fn visible_current(&self, top: usize, bottom: usize) -> Option<usize> {
        self.current_idx.filter(|&i| {
            self.matches
                .get(i)
                .is_some_and(|m| m.line_idx >= top && m.line_idx < bottom)
        })
    }

    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.current_idx.and_then(|i| self.matches.get(i))
    }

    /// Matches on one line as `(start, end, is_current)` byte ranges.
    pub fn matches_on_line(&self, line_idx: usize) -> Vec<(usize, usize, bool)> {
        let start = self.first_at_or_after(line_idx);
        self.matches[start..]
            .iter()
            .take_while(|m| m.line_idx == line_idx)
            .enumerate()
            .map(|(i, m)| (m.start_col, m.end_col, self.current_idx == Some(start + i)))
            .collect()
    }

    pub const fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn current_match_number(&self) -> Option<usize> {
        self.current_idx.map(|i| i + 1)
    }
}

fn find_matches(regex: &regex::Regex, document: &Document) -> Vec<SearchMatch> {
    let mut matches = Vec::new();

    for (line_idx, doc_line) in document.lines.iter().enumerate() {
        let line = doc_line;
        let plain = line.plain_text();
        for mat in regex.find_iter(&plain) {
            matches.push(SearchMatch {
                line_idx,
                start_col: mat.start(),
                end_col: mat.end(),
            });
        }
    }

    matches
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::style::{StyledLine, StyledSpan};

    fn make_doc(texts: &[&str]) -> Document {
        let lines: Vec<StyledLine> = texts
            .iter()
            .map(|t| StyledLine::new(vec![StyledSpan::plain(*t)]))
            .collect();
        Document::new(lines)
    }

    #[test]
    fn test_basic_search() {
        let doc = make_doc(&["hello world", "hello again"]);
        let state = SearchState::new("hello".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 2);
        assert_eq!(state.current_idx, Some(0));
    }

    #[test]
    fn test_smart_case() {
        let doc = make_doc(&["Hello", "hello", "HELLO"]);
        assert_eq!(
            SearchState::new("hello".into(), &doc)
                .unwrap()
                .match_count(),
            3
        );
        assert_eq!(
            SearchState::new("Hello".into(), &doc)
                .unwrap()
                .match_count(),
            1
        );
    }

    #[test]
    fn test_empty_query() {
        let doc = make_doc(&["hello"]);
        assert!(SearchState::new(String::new(), &doc).is_err());
    }

    #[test]
    fn test_no_matches() {
        let doc = make_doc(&["hello"]);
        let state = SearchState::new("xyz".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 0);
        assert_eq!(state.current_idx, None);
    }

    #[test]
    fn test_special_regex_chars_are_literal() {
        let doc = make_doc(&["[test].foo", "item two"]);
        let state = SearchState::new("[test]".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 1);
        let state = SearchState::new("item.*two".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 0);
    }

    #[test]
    fn test_matches_on_line() {
        let doc = make_doc(&["cc", "aa bb aa", "cc"]);
        let state = SearchState::new("aa".into(), &doc).unwrap();
        let line_matches = state.matches_on_line(1);
        assert_eq!(line_matches, vec![(0, 2, true), (6, 8, false)]);
        assert!(
            state.matches_on_line(0).is_empty(),
            "{:?}",
            state.matches_on_line(0)
        );
        assert!(
            state.matches_on_line(2).is_empty(),
            "{:?}",
            state.matches_on_line(2)
        );
    }

    #[test]
    fn test_current_match_number() {
        let doc = make_doc(&["aa", "aa"]);
        let mut state = SearchState::new("aa".into(), &doc).unwrap();
        assert_eq!(state.current_match_number(), Some(1));
        assert_eq!(state.next_from(0, 2), Jump::Moved);
        assert_eq!(state.current_match_number(), Some(2));
    }

    #[test]
    fn test_select_from_line() {
        let doc = make_doc(&["aa", "bb", "aa", "bb"]);
        let mut state = SearchState::new("aa".into(), &doc).unwrap();
        assert_eq!(state.select_from_line(1), Jump::Moved);
        assert_eq!(state.current_match().unwrap().line_idx, 2);
        assert_eq!(state.select_from_line(3), Jump::Wrapped);
        assert_eq!(state.current_match().unwrap().line_idx, 0);
    }

    #[test]
    fn test_next_steps_from_visible_current_and_wraps() {
        let doc = make_doc(&["aa", "bb", "aa"]);
        let mut state = SearchState::new("aa".into(), &doc).unwrap();
        // Whole doc visible: step through matches and wrap.
        assert_eq!(state.next_from(0, 3), Jump::Moved);
        assert_eq!(state.current_idx, Some(1));
        assert_eq!(state.next_from(0, 3), Jump::Wrapped);
        assert_eq!(state.current_idx, Some(0));
        assert_eq!(state.prev_from(0, 3), Jump::Wrapped);
        assert_eq!(state.current_idx, Some(1));
        assert_eq!(state.prev_from(0, 3), Jump::Moved);
        assert_eq!(state.current_idx, Some(0));
    }

    #[test]
    fn test_next_starts_from_viewport() {
        let lines: Vec<&str> = (0..100)
            .map(|i| if i % 10 == 0 { "hit" } else { "x" })
            .collect();
        let doc = make_doc(&lines);
        let mut state = SearchState::new("hit".into(), &doc).unwrap();
        assert_eq!(state.current_idx, Some(0));
        // Viewport moved to lines 45..55; current match (line 0) not visible.
        assert_eq!(state.next_from(45, 55), Jump::Moved);
        assert_eq!(state.current_match().unwrap().line_idx, 50);
        // Viewport moved away again; N picks the last match above the top.
        assert_eq!(state.prev_from(75, 85), Jump::Moved);
        assert_eq!(state.current_match().unwrap().line_idx, 70);
        // Current match visible: step back from it.
        assert_eq!(state.prev_from(65, 75), Jump::Moved);
        assert_eq!(state.current_match().unwrap().line_idx, 60);
        // Nothing above the top: wrap to the last match.
        assert_eq!(state.prev_from(0, 5), Jump::Wrapped);
        assert_eq!(state.current_match().unwrap().line_idx, 90);
        // Nothing at/after top: wrap to the first match.
        assert_eq!(state.next_from(95, 100), Jump::Wrapped);
        assert_eq!(state.current_match().unwrap().line_idx, 0);
    }

    #[test]
    fn test_jump_without_matches() {
        let doc = make_doc(&["aa"]);
        let mut state = SearchState::new("zz".into(), &doc).unwrap();
        assert_eq!(state.next_from(0, 1), Jump::NoMatches);
        assert_eq!(state.prev_from(0, 1), Jump::NoMatches);
        assert_eq!(state.select_from_line(0), Jump::NoMatches);
    }
}
