use crate::style::{Document, DocumentLine};
use regex::Regex;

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
    pub matches: Vec<SearchMatch>,
    pub current_idx: Option<usize>,
}

impl SearchState {
    pub fn new(query: String, document: &Document) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let regex = Regex::new(&regex::escape(&query)).ok()?;
        let matches = find_matches(&regex, document);
        let current_idx = if matches.is_empty() { None } else { Some(0) };
        Some(Self {
            query,
            matches,
            current_idx,
        })
    }

    pub const fn next_match(&mut self) {
        if let Some(idx) = self.current_idx
            && !self.matches.is_empty()
        {
            self.current_idx = Some((idx + 1) % self.matches.len());
        }
    }

    pub const fn prev_match(&mut self) {
        if let Some(idx) = self.current_idx
            && !self.matches.is_empty()
        {
            self.current_idx = Some(if idx == 0 {
                self.matches.len() - 1
            } else {
                idx - 1
            });
        }
    }

    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.current_idx.and_then(|i| self.matches.get(i))
    }

    /// Get matches for a specific line.
    pub fn matches_on_line(&self, line_idx: usize) -> Vec<(usize, usize, bool)> {
        let mut result = Vec::new();
        for (i, m) in self.matches.iter().enumerate() {
            if m.line_idx == line_idx {
                let is_current = self.current_idx == Some(i);
                result.push((m.start_col, m.end_col, is_current));
            }
        }
        result
    }

    pub const fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn current_match_number(&self) -> Option<usize> {
        self.current_idx.map(|i| i + 1)
    }
}

fn find_matches(regex: &Regex, document: &Document) -> Vec<SearchMatch> {
    let mut matches = Vec::new();

    for (line_idx, doc_line) in document.doc_lines.iter().enumerate() {
        if let DocumentLine::Text(line) = doc_line {
            let plain = line.plain_text();
            for mat in regex.find_iter(&plain) {
                matches.push(SearchMatch {
                    line_idx,
                    start_col: mat.start(),
                    end_col: mat.end(),
                });
            }
        }
    }

    matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{StyledLine, StyledSpan};

    fn make_doc(texts: &[&str]) -> Document {
        let lines: Vec<StyledLine> = texts
            .iter()
            .map(|t| StyledLine::new(vec![StyledSpan::plain(*t)]))
            .collect();
        Document::from_lines(lines)
    }

    #[test]
    fn test_basic_search() {
        let doc = make_doc(&["hello world", "hello again"]);
        let state = SearchState::new("hello".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 2);
        assert_eq!(state.current_idx, Some(0));
    }

    #[test]
    fn test_next_prev() {
        let doc = make_doc(&["aa", "bb", "aa"]);
        let mut state = SearchState::new("aa".into(), &doc).unwrap();
        assert_eq!(state.current_idx, Some(0));
        state.next_match();
        assert_eq!(state.current_idx, Some(1));
        state.next_match();
        assert_eq!(state.current_idx, Some(0)); // wrap
        state.prev_match();
        assert_eq!(state.current_idx, Some(1));
    }

    #[test]
    fn test_empty_query() {
        let doc = make_doc(&["hello"]);
        assert!(SearchState::new("".into(), &doc).is_none());
    }

    #[test]
    fn test_no_matches() {
        let doc = make_doc(&["hello"]);
        let state = SearchState::new("xyz".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 0);
        assert_eq!(state.current_idx, None);
    }

    #[test]
    fn test_special_regex_chars() {
        let doc = make_doc(&["[test].foo"]);
        let state = SearchState::new("[test]".into(), &doc).unwrap();
        assert_eq!(state.matches.len(), 1);
    }

    #[test]
    fn test_matches_on_line() {
        let doc = make_doc(&["aa bb aa", "cc"]);
        let state = SearchState::new("aa".into(), &doc).unwrap();
        let line_matches = state.matches_on_line(0);
        assert_eq!(line_matches.len(), 2);
        assert_eq!(line_matches[0].0, 0);
        assert_eq!(line_matches[0].1, 2);
        assert_eq!(line_matches[1].0, 6);
        assert_eq!(line_matches[1].1, 8);
    }

    #[test]
    fn test_current_match_number() {
        let doc = make_doc(&["aa", "aa"]);
        let mut state = SearchState::new("aa".into(), &doc).unwrap();
        assert_eq!(state.current_match_number(), Some(1));
        state.next_match();
        assert_eq!(state.current_match_number(), Some(2));
    }
}
