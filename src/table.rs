use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crate::theme::Theme;
use crate::wrap::{display_width, graphemes, word_wrap};

/// Represents a collected table ready for rendering.
pub struct TableState {
    pub header: Vec<Vec<StyledSpan>>,
    pub rows: Vec<Vec<Vec<StyledSpan>>>,
    pub alignments: Vec<Alignment>,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
}

impl From<pulldown_cmark::Alignment> for Alignment {
    fn from(a: pulldown_cmark::Alignment) -> Self {
        match a {
            pulldown_cmark::Alignment::Left | pulldown_cmark::Alignment::None => Self::Left,
            pulldown_cmark::Alignment::Center => Self::Center,
            pulldown_cmark::Alignment::Right => Self::Right,
        }
    }
}

impl TableState {
    pub const fn new(alignments: Vec<Alignment>) -> Self {
        Self {
            header: Vec::new(),
            rows: Vec::new(),
            alignments,
        }
    }
}

/// Columns are only shrunk down to `min(natural width, MIN_COL_WIDTH)` in the boxed
/// layout; if even that does not fit, the stacked layout is used instead.
const MIN_COL_WIDTH: usize = 3;
/// Tab stops inside table cells.
const TAB_WIDTH: usize = 4;
const ELLIPSIS: &str = "…";
/// The stacked layout stops after this many lines (at a row boundary) and
/// notes how many rows were left out, so a table cannot grow without bound.
const MAX_STACKED_LINES: usize = 100_000;

fn default_style() -> SpanStyle {
    SpanStyle::default()
}

/// Border and header styles of a table.
#[derive(Clone, Copy)]
struct Styles {
    border: SpanStyle,
    header: SpanStyle,
}

/// Render a table to styled lines no wider than `max_width` (`0` = no limit).
///
/// Layout strategy:
/// - Boxed layout with each column at its natural (widest cell) width when it fits.
/// - Otherwise the widest columns are shrunk first (a common cap is lowered until
///   the table fits), so short columns like `12345` stay intact. Truncated cells end
///   in `…`. Every row is padded to the exact column widths, so borders line up even
///   with wide (CJK/emoji) characters.
/// - If the table does not fit even with every column at `min(natural, 3)` columns,
///   it falls back to a stacked layout: each row is printed as wrapped
///   `Header: value` lines, rows separated by a rule.
pub fn render_table(table: &TableState, max_width: usize, theme: &Theme) -> Vec<StyledLine> {
    let st = Styles {
        border: theme.table_border,
        header: theme.table_header,
    };
    let num_cols = table.alignments.len();
    if num_cols == 0 {
        return vec![];
    }
    let limit = if max_width == 0 {
        usize::MAX
    } else {
        max_width
    };

    let header = normalize_row(&table.header, num_cols);
    let rows: Vec<Vec<Vec<StyledSpan>>> = table
        .rows
        .iter()
        .map(|r| normalize_row(r, num_cols))
        .collect();

    let mut natural = vec![1usize; num_cols];
    for row in std::iter::once(&header).chain(rows.iter()) {
        for (w, cell) in natural.iter_mut().zip(row) {
            *w = (*w).max(cell_width(cell));
        }
    }

    // 1 left border + per column: 1 left-pad + 1 right-pad + 1 right-border
    let overhead = num_cols.saturating_mul(3).saturating_add(1);
    let min_content: usize = natural.iter().map(|&w| w.min(MIN_COL_WIDTH)).sum();
    if overhead.saturating_add(min_content) > limit {
        return render_stacked(&header, &rows, limit, st);
    }
    let col_widths = fit_widths(&natural, limit - overhead);
    render_boxed(&header, &rows, &col_widths, &table.alignments, st)
}

/// Pad/trim a row to `num_cols` cells and expand tabs/newlines in each cell.
fn normalize_row(row: &[Vec<StyledSpan>], num_cols: usize) -> Vec<Vec<StyledSpan>> {
    (0..num_cols)
        .map(|i| row.get(i).map_or_else(Vec::new, |c| expand_tabs(c)))
        .collect()
}

/// Replace tabs with spaces up to the next tab stop and line breaks with spaces.
fn expand_tabs(cell: &[StyledSpan]) -> Vec<StyledSpan> {
    let mut col = 0usize;
    cell.iter()
        .map(|span| {
            let mut text = String::with_capacity(span.text.len());
            for (cluster, w) in graphemes(&span.text) {
                match cluster {
                    "\t" => {
                        let n = TAB_WIDTH - col % TAB_WIDTH;
                        text.extend(std::iter::repeat_n(' ', n));
                        col += n;
                    }
                    "\n" | "\r" | "\r\n" => {
                        text.push(' ');
                        col += 1;
                    }
                    _ => {
                        text.push_str(cluster);
                        col += w;
                    }
                }
            }
            span.with_text(text)
        })
        .collect()
}

fn cell_width(spans: &[StyledSpan]) -> usize {
    spans.iter().map(|s| display_width(&s.text)).sum()
}

/// Choose column widths summing to at most `available`, shrinking the widest
/// columns first. Requires `sum(min(w, MIN_COL_WIDTH)) <= available`.
fn fit_widths(natural: &[usize], available: usize) -> Vec<usize> {
    let total: usize = natural.iter().sum();
    if total <= available {
        return natural.to_vec();
    }
    let capped = |cap: usize| -> usize { natural.iter().map(|&w| w.min(cap)).sum() };
    // Largest cap that fits; MIN_COL_WIDTH is known to fit.
    let mut lo = MIN_COL_WIDTH;
    let mut hi = natural.iter().copied().max().unwrap_or(MIN_COL_WIDTH);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if capped(mid) <= available {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut widths: Vec<usize> = natural.iter().map(|&w| w.min(lo)).collect();
    // Hand out the remaining columns, one each, to columns that were capped.
    let mut leftover = available - capped(lo);
    for (w, &nat) in widths.iter_mut().zip(natural) {
        if leftover == 0 {
            break;
        }
        if nat > *w {
            *w += 1;
            leftover -= 1;
        }
    }
    widths
}

/// Fit styled spans into `width` columns. If they are wider, cut at a cluster
/// boundary and end with `…`. Returns the spans and their actual display width
/// (which can be less than `width` when a wide character didn't fit).
fn fit_cell(spans: &[StyledSpan], width: usize) -> (Vec<StyledSpan>, usize) {
    let total = cell_width(spans);
    if total <= width {
        return (spans.to_vec(), total);
    }
    if width == 0 {
        return (Vec::new(), 0);
    }
    let budget = width - 1; // room left for the ellipsis
    let mut out = Vec::new();
    let mut used = 0usize;
    let mut last_style = spans.first().map_or_else(default_style, |s| s.style);
    'outer: for span in spans {
        last_style = span.style;
        let mut text = String::new();
        for (cluster, w) in graphemes(&span.text) {
            if used + w > budget {
                if !text.is_empty() {
                    out.push(span.with_text(text));
                }
                break 'outer;
            }
            text.push_str(cluster);
            used += w;
        }
        if !text.is_empty() {
            out.push(span.with_text(text));
        }
    }
    out.push(StyledSpan::new(ELLIPSIS, last_style));
    (out, used + 1)
}

fn render_boxed(
    header: &[Vec<StyledSpan>],
    rows: &[Vec<Vec<StyledSpan>>],
    col_widths: &[usize],
    alignments: &[Alignment],
    st: Styles,
) -> Vec<StyledLine> {
    let mut lines = Vec::with_capacity(rows.len() + 4);
    lines.push(make_border_line(col_widths, ['┌', '┬', '┐'], st.border));
    lines.push(make_data_row(
        header, col_widths, alignments, st.header, st.border,
    ));
    lines.push(make_border_line(col_widths, ['├', '┼', '┤'], st.border));
    for row in rows {
        lines.push(make_data_row(
            row,
            col_widths,
            alignments,
            default_style(),
            st.border,
        ));
    }
    lines.push(make_border_line(col_widths, ['└', '┴', '┘'], st.border));
    lines
}

fn make_border_line(col_widths: &[usize], glyphs: [char; 3], border: SpanStyle) -> StyledLine {
    let [left, mid, right] = glyphs;
    let mut s = String::new();
    s.push(left);
    for (i, &w) in col_widths.iter().enumerate() {
        s.extend(std::iter::repeat_n('─', w + 2));
        if i + 1 < col_widths.len() {
            s.push(mid);
        }
    }
    s.push(right);
    StyledLine::new(vec![StyledSpan::new(s, border)])
}

#[allow(clippy::integer_division)]
fn make_data_row(
    cells: &[Vec<StyledSpan>],
    col_widths: &[usize],
    alignments: &[Alignment],
    cell_style: SpanStyle,
    border: SpanStyle,
) -> StyledLine {
    let mut spans = vec![StyledSpan::new("│", border)];

    for (i, &col_width) in col_widths.iter().enumerate() {
        let (content, content_width) = cells
            .get(i)
            .map_or_else(|| (Vec::new(), 0), |c| fit_cell(c, col_width));
        let total_pad = col_width.saturating_sub(content_width);
        let (pad_left, pad_right) = match alignments.get(i).copied().unwrap_or_default() {
            Alignment::Left => (1, total_pad + 1),
            Alignment::Right => (total_pad + 1, 1),
            Alignment::Center => (total_pad / 2 + 1, total_pad - total_pad / 2 + 1),
        };

        spans.push(StyledSpan::new(" ".repeat(pad_left), cell_style));
        spans.extend(content.into_iter().map(|cs| StyledSpan {
            style: cs.style.merge_over(&cell_style),
            ..cs
        }));
        spans.push(StyledSpan::new(" ".repeat(pad_right), cell_style));
        spans.push(StyledSpan::new("│", border));
    }

    StyledLine::new(spans)
}

/// Fallback for tables too wide for any boxed layout: one `Header: value` entry
/// per cell (wrapped, continuation lines indented by 2), rows separated by a rule.
/// Every line is clipped to `limit` as a last resort for absurdly narrow widths.
fn render_stacked(
    header: &[Vec<StyledSpan>],
    rows: &[Vec<Vec<StyledSpan>>],
    limit: usize,
    st: Styles,
) -> Vec<StyledLine> {
    let cont_indent = if limit > 4 { 2 } else { 0 };
    let mut lines = Vec::new();

    let push_wrapped = |spans: &[StyledSpan], lines: &mut Vec<StyledLine>| {
        for (n, line) in word_wrap(spans, limit, 0, cont_indent)
            .into_iter()
            .enumerate()
        {
            let mut out = Vec::with_capacity(line.spans.len() + 1);
            if n > 0 && cont_indent > 0 {
                out.push(StyledSpan::new(" ".repeat(cont_indent), default_style()));
            }
            out.extend(line.spans);
            lines.push(StyledLine::new(fit_cell(&out, limit).0));
        }
    };

    if rows.is_empty() {
        for cell in header {
            let spans: Vec<StyledSpan> = cell
                .iter()
                .map(|s| StyledSpan {
                    style: s.style.merge_over(&st.header),
                    ..s.clone()
                })
                .collect();
            push_wrapped(&spans, &mut lines);
        }
        return lines;
    }

    // The `Header: ` labels, built once. A header wider than the line is
    // cut (with `…`): it is repeated on every row, so a long header would
    // otherwise multiply the output by the number of rows.
    let labels: Vec<Vec<StyledSpan>> = header
        .iter()
        .map(|key| {
            let styled: Vec<StyledSpan> = key
                .iter()
                .map(|s| StyledSpan {
                    style: s.style.merge_over(&st.header),
                    ..s.clone()
                })
                .collect();
            let mut label = if cell_width(&styled) > limit {
                // Leave room for the ": " on the same line.
                fit_cell(&styled, limit.saturating_sub(2).max(1)).0
            } else {
                styled
            };
            if cell_width(key) > 0 {
                label.push(StyledSpan::new(": ", st.header));
            }
            label
        })
        .collect();

    for (r, row) in rows.iter().enumerate() {
        if lines.len() >= MAX_STACKED_LINES {
            let note = format!("{ELLIPSIS} {} more rows", rows.len() - r);
            lines.push(StyledLine::new(
                fit_cell(&[StyledSpan::new(note, st.border)], limit).0,
            ));
            break;
        }
        if r > 0 {
            let rule = "─".repeat(limit.min(20));
            lines.push(StyledLine::new(vec![StyledSpan::new(rule, st.border)]));
        }
        for (label, value) in labels.iter().zip(row) {
            let mut spans = label.clone();
            spans.extend(value.iter().cloned());
            push_wrapped(&spans, &mut lines);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn test_simple_table() {
        let mut table = TableState::new(vec![Alignment::Left, Alignment::Left]);
        table.header = vec![
            vec![StyledSpan::plain("Name")],
            vec![StyledSpan::plain("Value")],
        ];
        table.rows = vec![vec![
            vec![StyledSpan::plain("a")],
            vec![StyledSpan::plain("1")],
        ]];

        let lines = render_table(&table, 80, &Theme::dark());
        // Should have: top border, header, separator, 1 data row, bottom border = 5 lines
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn test_empty_table() {
        let table = TableState::new(vec![]);
        let lines = render_table(&table, 80, &Theme::dark());
        assert!(lines.is_empty());
    }

    #[test]
    fn test_right_aligned_column() {
        let mut table = TableState::new(vec![Alignment::Right, Alignment::Left]);
        table.header = vec![
            vec![StyledSpan::plain("Num")],
            vec![StyledSpan::plain("Name")],
        ];
        table.rows = vec![vec![
            vec![StyledSpan::plain("42")],
            vec![StyledSpan::plain("foo")],
        ]];

        let lines = render_table(&table, 40, &Theme::dark());
        assert_eq!(lines.len(), 5);
        let rendered: String = lines.iter().map(text).collect::<Vec<_>>().join("\n");
        assert!(rendered.contains("42"));
        assert!(rendered.contains("foo"));
    }

    #[test]
    fn test_center_aligned_column() {
        let mut table = TableState::new(vec![Alignment::Center, Alignment::Left]);
        table.header = vec![
            vec![StyledSpan::plain("Title")],
            vec![StyledSpan::plain("Val")],
        ];
        table.rows = vec![vec![
            vec![StyledSpan::plain("Hi")],
            vec![StyledSpan::plain("1")],
        ]];

        let lines = render_table(&table, 40, &Theme::dark());
        assert_eq!(lines.len(), 5);
        let rendered: String = lines.iter().map(text).collect::<Vec<_>>().join("\n");
        assert!(rendered.contains("Hi"));
    }

    #[test]
    fn test_table_wider_than_max_width() {
        let mut table = TableState::new(vec![Alignment::Left, Alignment::Left]);
        table.header = vec![
            vec![StyledSpan::plain("A".repeat(50))],
            vec![StyledSpan::plain("B".repeat(50))],
        ];
        table.rows = vec![vec![
            vec![StyledSpan::plain("short")],
            vec![StyledSpan::plain("text")],
        ]];

        let lines = render_table(&table, 40, &Theme::dark());
        assert!(!lines.is_empty());
        assert_box_table(&lines, 40);
    }

    fn text(l: &StyledLine) -> String {
        l.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn width(l: &StyledLine) -> usize {
        UnicodeWidthStr::width(text(l).as_str())
    }

    /// All lines of a boxed table have the same width, which fits `max_width`.
    fn assert_box_table(lines: &[StyledLine], max_width: usize) {
        let first = width(&lines[0]);
        assert!(first <= max_width, "table width {first} > {max_width}");
        for l in lines {
            assert_eq!(width(l), first, "ragged line {:?}", text(l));
        }
    }

    /// Boxed tables must be rectangular; any layout must fit `max_width`.
    fn assert_any_layout(lines: &[StyledLine], max_width: usize, expect_boxed: bool) {
        let boxed = text(&lines[0]).starts_with('┌');
        assert_eq!(boxed, expect_boxed, "unexpected layout at {max_width}");
        if boxed {
            assert_box_table(lines, max_width);
        } else {
            for l in lines {
                assert!(width(l) <= max_width, "{:?}", text(l));
            }
        }
    }

    fn make_table(header: &[&str], rows: &[&[&str]]) -> TableState {
        let mut table = TableState::new(vec![Alignment::Left; header.len()]);
        table.header = header.iter().map(|h| vec![StyledSpan::plain(*h)]).collect();
        table.rows = rows
            .iter()
            .map(|r| r.iter().map(|c| vec![StyledSpan::plain(*c)]).collect())
            .collect();
        table
    }

    #[test]
    fn test_cjk_truncation_keeps_borders_aligned() {
        let table = make_table(
            &["名前", "説明"],
            &[&["日本語", "これはとても長い説明文です。とても長いです。"]],
        );
        for w in 12..40 {
            let lines = render_table(&table, w, &Theme::dark());
            assert_any_layout(&lines, w, w >= 13);
        }
    }

    #[test]
    fn test_truncation_uses_ellipsis() {
        let table = make_table(&["Key", "Description"], &[&["a", &"word ".repeat(20)]]);
        let lines = render_table(&table, 30, &Theme::dark());
        assert_box_table(&lines, 30);
        assert!(text(&lines[3]).contains('…'), "{:?}", text(&lines[3]));
    }

    #[test]
    fn test_shrinks_widest_column_first() {
        let long = "This is a really long cell that needs to be shrunk a lot";
        let table = make_table(&["Num", "Text"], &[&["12345", long]]);
        let lines = render_table(&table, 40, &Theme::dark());
        assert_box_table(&lines, 40);
        assert!(text(&lines[3]).contains("12345"), "{:?}", text(&lines[3]));
    }

    #[test]
    fn test_tabs_expanded() {
        let table = make_table(&["A\tB"], &[&["x\ty"]]);
        let lines = render_table(&table, 80, &Theme::dark());
        for l in &lines {
            assert!(!text(l).contains('\t'));
        }
        assert_box_table(&lines, 80);
    }

    #[test]
    fn test_emoji_zwj_widths() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let cell = format!("{family}{family} ok \u{2764}\u{FE0F}");
        let table = make_table(&["E", "F"], &[&[&cell, "x"]]);
        for w in [80, 14, 12, 11, 10] {
            let lines = render_table(&table, w, &Theme::dark());
            assert_any_layout(&lines, w, w >= 11);
            for l in &lines {
                let t = text(l);
                assert!(!t.contains("\u{200D}│") && !t.contains("\u{200D}…"));
            }
        }
    }

    #[test]
    fn test_never_wider_than_max_width() {
        let table = make_table(
            &["Col1", "Col2", "Col3", "Col4", "Col5", "Col6", "Col7"],
            &[&[
                "long text here",
                "more",
                "x",
                "medium",
                "y",
                "12345",
                "the end",
            ]],
        );
        for w in 0..120 {
            let lines = render_table(&table, w, &Theme::dark());
            assert!(!lines.is_empty() || w == 0);
            for l in &lines {
                assert!(w == 0 || width(l) <= w, "w={w}: {:?}", text(l));
            }
        }
    }

    #[test]
    fn test_stacked_long_headers_bounded() {
        // Long headers repeated on every row must not explode the output.
        let head = "h ".repeat(2500);
        let header: Vec<&str> = vec![head.as_str(); 30];
        let row: Vec<&str> = vec!["x"; 30];
        let rows: Vec<&[&str]> = vec![row.as_slice(); 3000];
        let table = make_table(&header, &rows);
        let start = std::time::Instant::now();
        let lines = render_table(&table, 80, &Theme::dark());
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "took {elapsed:?}"
        );
        let total: usize = lines.iter().map(|l| text(l).len()).sum();
        assert!(total < 32 * 1024 * 1024, "{total} bytes of output");
        assert!(
            lines.len() <= MAX_STACKED_LINES + 200,
            "{} lines",
            lines.len()
        );
        let last = text(lines.last().unwrap());
        assert!(last.ends_with("more rows"), "{last:?}");
        assert!(lines.iter().all(|l| width(l) <= 80));
    }

    #[test]
    fn test_stacked_header_label_truncated() {
        let long = "word ".repeat(40);
        let table = make_table(
            &[long.trim_end(), "b", "c", "d", "e", "f"],
            &[&["v1", "2", "3", "4", "5", "6"]],
        );
        let lines = render_table(&table, 12, &Theme::dark());
        assert_eq!(text(&lines[0]).trim_end(), "word word…:");
        assert_eq!(text(&lines[1]), "  v1");
        assert_eq!(text(&lines[2]), "b: 2");
    }

    #[test]
    fn test_narrow_fallback_keeps_content() {
        let table = make_table(&["Name", "Value"], &[&["alpha", "1"], &["beta", "2"]]);
        let lines = render_table(&table, 8, &Theme::dark());
        let all: String = lines.iter().map(text).collect::<Vec<_>>().join("\n");
        for l in &lines {
            assert!(width(l) <= 8, "{:?}", text(l));
        }
        for needle in ["alpha", "beta", "1", "2"] {
            assert!(all.contains(needle), "missing {needle} in {all:?}");
        }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        #[allow(clippy::cast_possible_truncation)]
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const ALPHABET: &[&str] = &[
        "a",
        "b",
        "Z",
        "1",
        " ",
        "\t",
        "你",
        "好",
        "\u{1F600}",
        "e\u{301}",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{2764}\u{FE0F}",
    ];

    #[test]
    fn property_table_lines_equal_width_within_max() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..1500 {
            let cols = 1 + rng.below(6);
            let aligns = [Alignment::Left, Alignment::Center, Alignment::Right];
            let mut table = TableState::new((0..cols).map(|_| aligns[rng.below(3)]).collect());
            let cell = |rng: &mut Rng| -> Vec<StyledSpan> {
                (0..rng.below(3))
                    .map(|_| {
                        let len = rng.below(25);
                        StyledSpan::plain(
                            (0..len)
                                .map(|_| ALPHABET[rng.below(ALPHABET.len())])
                                .collect::<String>(),
                        )
                    })
                    .collect()
            };
            table.header = (0..cols).map(|_| cell(&mut rng)).collect();
            // Rows may be ragged (fewer cells than columns).
            table.rows = (0..rng.below(4))
                .map(|_| (0..rng.below(cols + 1)).map(|_| cell(&mut rng)).collect())
                .collect();
            let max_width = 1 + rng.below(90);
            let lines = render_table(&table, max_width, &Theme::dark());
            assert!(!lines.is_empty());
            for l in &lines {
                assert!(!text(l).contains('\t'));
                assert!(width(l) <= max_width, "w={max_width}: {:?}", text(l));
            }
            if text(&lines[0]).starts_with('┌') {
                assert_box_table(&lines, max_width);
            }
        }
    }
}
