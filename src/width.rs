//! The one display-width model: text is measured in extended grapheme
//! clusters (`unicode-segmentation`), each cluster as wide as
//! `unicode-width` says the whole cluster is. An emoji ZWJ sequence (👩‍💻),
//! a skin-tone emoji (👍🏽) and a VS16 emoji (❤️) are each one 2-cell
//! glyph; combining marks add nothing.
//!
//! Wrapping, tables, code panels, diagrams and the pager's clipping all
//! measure with this module, so a line laid out to fit is never clipped by
//! a different count. It is the only module that uses `unicode_width`
//! (a test checks this).
//!
//! Terminals that draw emoji sequences codepoint by codepoint (or East
//! Asian Ambiguous characters two cells wide) are not modelled. A cluster
//! longer than [`MAX_CLUSTER_BYTES`] (an endless ZWJ chain or a pile of
//! combining marks) is one cell drawn as [`REPLACEMENT`] ([`drawable`]), so
//! what is written for one cell stays bounded on any terminal.

use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Columns between tab stops.
pub const TAB_WIDTH: usize = 4;

/// Longest cluster drawn as itself. The longest emoji sequences (a couple
/// with skin tones, a subdivision flag) take about 35 bytes.
const MAX_CLUSTER_BYTES: usize = 64;

/// Drawn in place of a longer cluster; one cell wide.
pub const REPLACEMENT: &str = "\u{fffd}";

/// Display width of one grapheme cluster.
fn cluster_width(cluster: &str) -> usize {
    if cluster.len() > MAX_CLUSTER_BYTES {
        1
    } else {
        UnicodeWidthStr::width(cluster)
    }
}

/// `text` as it is drawn: each cluster longer than [`MAX_CLUSTER_BYTES`]
/// becomes [`REPLACEMENT`] (the width every measurement here gives it).
pub fn drawable(text: &str) -> Cow<'_, str> {
    if text.len() <= MAX_CLUSTER_BYTES || !text.graphemes(true).any(|g| g.len() > MAX_CLUSTER_BYTES)
    {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len().min(4096));
    for g in text.graphemes(true) {
        out.push_str(if g.len() > MAX_CLUSTER_BYTES {
            REPLACEMENT
        } else {
            g
        });
    }
    Cow::Owned(out)
}

/// The grapheme clusters of `text`, each with its display width.
pub fn clusters(text: &str) -> impl DoubleEndedIterator<Item = (&str, usize)> {
    text.graphemes(true).map(|g| (g, cluster_width(g)))
}

/// Display width of `text`: the sum of its cluster widths.
pub fn width(text: &str) -> usize {
    clusters(text).map(|(_, w)| w).sum()
}

/// Whether `text` is wider than `max` cells; stops counting once it is.
#[cfg(feature = "ascii")]
pub fn exceeds(text: &str, max: usize) -> bool {
    let mut used = 0usize;
    clusters(text).any(|(_, w)| {
        used += w;
        used > max
    })
}

/// Longest prefix of `text` that fits in `max` cells, and its width. Never
/// splits a cluster.
pub fn fit_prefix(text: &str, max: usize) -> (&str, usize) {
    let mut used = 0;
    let mut end = 0;
    for (cluster, w) in clusters(text) {
        if used + w > max {
            break;
        }
        used += w;
        end += cluster.len();
    }
    (text.get(..end).unwrap_or(""), used)
}

/// Longest suffix of `text` that fits in `max` cells, and its width. Never
/// splits a cluster.
pub fn fit_suffix(text: &str, max: usize) -> (&str, usize) {
    let mut used = 0;
    let mut start = text.len();
    for (cluster, w) in clusters(text).rev() {
        if used + w > max {
            break;
        }
        used += w;
        start -= cluster.len();
    }
    (text.get(start..).unwrap_or(""), used)
}

/// Widen byte ranges into `text` (sorted by start, not overlapping) to
/// cluster boundaries, so a range never splits a cluster. One pass.
pub fn snap_to_clusters(text: &str, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut bounds = text
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .peekable();
    let mut last = 0;
    let mut out = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges {
        while let Some(&b) = bounds.peek()
            && b <= start
        {
            last = b;
            bounds.next();
        }
        let snapped_start = last;
        while let Some(&b) = bounds.peek()
            && b < end
        {
            last = b;
            bounds.next();
        }
        let snapped_end = bounds.peek().copied().unwrap_or(text.len());
        out.push((snapped_start, snapped_end));
    }
    out
}

/// Fit `text` into `max` cells, replacing the *end* with `…` if needed.
pub fn truncate_with_ellipsis(text: &str, max: usize) -> String {
    if width(text) <= max {
        text.to_owned()
    } else if max == 0 {
        String::new()
    } else {
        format!("{}…", fit_prefix(text, max - 1).0)
    }
}

/// Fit `text` into `max` cells, replacing the *start* with `…` if needed
/// (keeps the end of a path, which is the informative part).
pub fn truncate_start_with_ellipsis(text: &str, max: usize) -> String {
    if width(text) <= max {
        text.to_owned()
    } else if max == 0 {
        String::new()
    } else {
        format!("…{}", fit_suffix(text, max - 1).0)
    }
}

/// Expand tabs to spaces up to the next [`TAB_WIDTH`] stop, starting at
/// display column `col`; a newline restarts at column 0. Returns the text
/// and the column after it.
pub fn expand_tabs(text: &str, mut col: usize) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    for (cluster, w) in clusters(text) {
        match cluster {
            "\t" => {
                let n = TAB_WIDTH - col % TAB_WIDTH;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            "\n" | "\r\n" => {
                out.push_str(cluster);
                col = 0;
            }
            _ => {
                out.push_str(cluster);
                col += w;
            }
        }
    }
    (out, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cluster_widths() {
        for (text, w) in [
            ("abc", 3),
            ("日本", 4),
            ("👍🏽", 2),
            ("👩‍💻", 2),
            ("👨‍👩‍👧", 2),
            ("🏳️‍🌈", 2),
            ("❤️", 2),
            ("✔️", 2),
            ("1️⃣", 2),
            ("🇦🇹", 2),
            ("e\u{301}", 1),
            ("لا", 2),
            ("", 0),
        ] {
            assert_eq!(width(text), w, "{text:?}");
        }
        assert_eq!(clusters("a👩‍💻b").count(), 3);
    }

    /// A cluster can chain any number of emoji (or marks); one that long is
    /// one cell drawn as `�`, so a row never carries an unbounded glyph.
    #[test]
    fn test_oversized_cluster_is_one_replacement_cell() {
        let chain = format!("👩{}", "\u{200d}👩".repeat(15_000));
        assert!(chain.len() > 100_000);
        assert_eq!(clusters(&chain).count(), 1);
        assert_eq!(width(&chain), 1);
        let line = format!("x {chain} y");
        assert_eq!(width(&line), 5);
        assert_eq!(drawable(&line), "x \u{fffd} y");
        assert_eq!(fit_prefix(&line, 3), (format!("x {chain}").as_str(), 3));
        let zalgo = format!("e{}", "\u{301}".repeat(100));
        assert_eq!(width(&zalgo), 1);
        assert_eq!(drawable(&zalgo), "\u{fffd}");
        // Real sequences are kept: the longest RGI emoji, a tag flag.
        for ok in ["👨🏻\u{200d}❤️\u{200d}💋\u{200d}👨🏼", "🏴󠁧󠁢󠁳󠁣󠁴󠁿", "👨‍👩‍👧‍👦", "e\u{301}"]
        {
            assert_eq!(drawable(ok), ok);
            assert!(matches!(drawable(ok), std::borrow::Cow::Borrowed(_)));
        }
    }

    #[cfg(feature = "ascii")]
    #[test]
    fn test_exceeds() {
        assert!(exceeds("a👩‍💻b", 3));
        assert!(!exceeds("a👩‍💻b", 4));
        assert!(!exceeds("", 0));
    }

    #[test]
    fn test_fit_prefix_and_suffix_keep_clusters() {
        assert_eq!(fit_prefix("a👍🏽b", 2), ("a", 1));
        assert_eq!(fit_prefix("a👍🏽b", 3), ("a👍🏽", 3));
        assert_eq!(fit_prefix("abc", 0), ("", 0));
        assert_eq!(fit_suffix("a❤️b", 2), ("b", 1));
        assert_eq!(fit_suffix("a❤️b", 3), ("❤️b", 3));
        assert_eq!(fit_suffix("abc", 10), ("abc", 3));
    }

    #[test]
    fn test_snap_to_clusters() {
        let text = "a👩\u{200d}💻b";
        let zwj = 1 + "👩".len();
        let end = text.len() - 1;
        assert_eq!(snap_to_clusters(text, &[(zwj, zwj + 3)]), [(1, end)]);
        assert_eq!(
            snap_to_clusters(text, &[(0, 1), (end, end + 1)]),
            [(0, 1), (end, end + 1)]
        );
        assert_eq!(
            snap_to_clusters(text, &[(0, 2), (end, end + 1)]),
            [(0, end), (end, end + 1)]
        );
        assert_eq!(snap_to_clusters("", &[]), []);
    }

    #[test]
    fn test_truncate_with_ellipsis() {
        assert_eq!(truncate_with_ellipsis("hello world", 6), "hello…");
        assert_eq!(truncate_with_ellipsis("hi", 6), "hi");
        assert_eq!(truncate_with_ellipsis("hello", 0), "");
        assert_eq!(truncate_with_ellipsis("日本語", 4), "日…");
        assert_eq!(truncate_start_with_ellipsis("/a/b/file.md", 8), "…file.md");
        assert_eq!(truncate_start_with_ellipsis("日本語.md", 6), "…語.md");
        assert_eq!(truncate_start_with_ellipsis("❤️❤️❤️.md", 6), "…❤️.md");
        assert_eq!(truncate_start_with_ellipsis("x", 0), "");
    }

    #[test]
    fn test_expand_tabs() {
        assert_eq!(expand_tabs("a\tb", 0), ("a   b".to_owned(), 5));
        assert_eq!(expand_tabs("👍🏽\tx", 0), ("👍🏽  x".to_owned(), 5));
        assert_eq!(expand_tabs("\tx", 2), ("  x".to_owned(), 5));
        assert_eq!(expand_tabs("ab\n\tc", 0), ("ab\n    c".to_owned(), 5));
        assert_eq!(expand_tabs("no tabs", 0), ("no tabs".to_owned(), 7));
    }

    /// Every width goes through this module: `unicode_width` is used
    /// nowhere else (like theme.rs's guard for `Color::Rgb`).
    #[test]
    fn test_unicode_width_only_used_here() {
        fn visit(dir: &std::path::Path, offenders: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, offenders);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && path.file_name().is_some_and(|n| n != "width.rs")
                {
                    let src = std::fs::read_to_string(&path).unwrap();
                    if src.contains("unicode_width") || src.contains("UnicodeWidth") {
                        offenders.push(path.display().to_string());
                    }
                }
            }
        }
        let mut offenders = Vec::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        visit(&src, &mut offenders);
        assert!(offenders.is_empty(), "unicode_width used in {offenders:?}");
    }
}
