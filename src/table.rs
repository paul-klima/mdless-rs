use crate::style::{SpanStyle, StyledLine, StyledSpan};
use crossterm::style::Color;
use unicode_width::UnicodeWidthStr;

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

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn render_table(table: &TableState, max_width: usize) -> Vec<StyledLine> {
    let border_style = SpanStyle {
        fg: Some(Color::Rgb {
            r: 70,
            g: 75,
            b: 80,
        }),
        ..Default::default()
    };
    let header_style = SpanStyle {
        bold: true,
        fg: Some(Color::Rgb {
            r: 130,
            g: 170,
            b: 210,
        }),
        ..Default::default()
    };

    let num_cols = table.alignments.len();
    if num_cols == 0 {
        return vec![];
    }

    // Calculate column widths
    let mut col_widths: Vec<usize> = vec![0; num_cols];

    for (i, cell) in table.header.iter().enumerate() {
        if i < num_cols {
            let w = cell_width(cell);
            col_widths[i] = col_widths[i].max(w);
        }
    }
    for row in &table.rows {
        for (i, cell) in row.iter().enumerate() {
            if i < num_cols {
                let w = cell_width(cell);
                col_widths[i] = col_widths[i].max(w);
            }
        }
    }

    // Ensure minimum column width of 3
    for w in &mut col_widths {
        *w = (*w).max(3);
    }

    // Truncate columns if total width exceeds max_width
    // 1 left border + per column: 1 left-pad + 1 right-pad + 1 right-border
    let overhead = 1 + num_cols * 3;
    let total_content: usize = col_widths.iter().sum();
    if total_content + overhead > max_width && max_width > overhead {
        let available = max_width - overhead;
        let scale = available as f64 / total_content as f64;
        for w in &mut col_widths {
            *w = ((*w as f64 * scale).floor() as usize).max(1);
        }
    }

    let mut lines = Vec::new();

    // Top border: ┌─┬─┐
    lines.push(make_border_line(
        &col_widths,
        '┌',
        '┬',
        '┐',
        '─',
        border_style,
    ));

    // Header row
    lines.push(make_data_row(
        &table.header,
        &col_widths,
        &table.alignments,
        border_style,
        header_style,
        num_cols,
    ));

    // Header separator: ├─┼─┤
    lines.push(make_border_line(
        &col_widths,
        '├',
        '┼',
        '┤',
        '─',
        border_style,
    ));

    // Data rows
    for row in &table.rows {
        lines.push(make_data_row(
            row,
            &col_widths,
            &table.alignments,
            border_style,
            SpanStyle::default(),
            num_cols,
        ));
    }

    // Bottom border: └─┴─┘
    lines.push(make_border_line(
        &col_widths,
        '└',
        '┴',
        '┘',
        '─',
        border_style,
    ));

    lines
}

fn cell_width(spans: &[StyledSpan]) -> usize {
    spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.text.as_str()))
        .sum()
}

fn make_border_line(
    col_widths: &[usize],
    left: char,
    mid: char,
    right: char,
    fill: char,
    style: SpanStyle,
) -> StyledLine {
    let mut s = String::new();
    s.push(left);
    for (i, &w) in col_widths.iter().enumerate() {
        for _ in 0..w + 2 {
            s.push(fill);
        }
        if i + 1 < col_widths.len() {
            s.push(mid);
        }
    }
    s.push(right);
    StyledLine::new(vec![StyledSpan::new(s, style)])
}

#[allow(clippy::integer_division)]
fn make_data_row(
    cells: &[Vec<StyledSpan>],
    col_widths: &[usize],
    alignments: &[Alignment],
    border_style: SpanStyle,
    default_cell_style: SpanStyle,
    num_cols: usize,
) -> StyledLine {
    let mut spans = Vec::new();
    spans.push(StyledSpan::new("│", border_style));

    for (i, &col_width) in col_widths.iter().enumerate().take(num_cols) {
        let cell = cells.get(i);
        let content_width = cell.map_or(0, |c| cell_width(c));
        let alignment = alignments.get(i).copied().unwrap_or_default();

        let (pad_left, pad_right) = match alignment {
            Alignment::Left => (1, col_width.saturating_sub(content_width) + 1),
            Alignment::Right => (col_width.saturating_sub(content_width) + 1, 1),
            Alignment::Center => {
                let total_pad = col_width.saturating_sub(content_width);
                let left = total_pad / 2 + 1;
                let right = total_pad - total_pad / 2 + 1;
                (left, right)
            }
        };

        spans.push(StyledSpan::new(" ".repeat(pad_left), default_cell_style));

        if let Some(cell_spans) = cell {
            let mut remaining = col_width;
            for cs in cell_spans {
                let w = UnicodeWidthStr::width(cs.text.as_str());
                if w <= remaining {
                    spans.push(StyledSpan::new(
                        &cs.text,
                        cs.style.merge_over(&default_cell_style),
                    ));
                    remaining -= w;
                } else {
                    // Truncate
                    let mut truncated = String::new();
                    let mut tw = 0;
                    for ch in cs.text.chars() {
                        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                        if tw + cw > remaining {
                            break;
                        }
                        truncated.push(ch);
                        tw += cw;
                    }
                    spans.push(StyledSpan::new(
                        truncated,
                        cs.style.merge_over(&default_cell_style),
                    ));
                    break;
                }
            }
        }

        spans.push(StyledSpan::new(" ".repeat(pad_right), default_cell_style));
        spans.push(StyledSpan::new("│", border_style));
    }

    StyledLine::new(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let lines = render_table(&table, 80);
        // Should have: top border, header, separator, 1 data row, bottom border = 5 lines
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn test_empty_table() {
        let table = TableState::new(vec![]);
        let lines = render_table(&table, 80);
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

        let lines = render_table(&table, 40);
        assert_eq!(lines.len(), 5);
        let rendered: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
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

        let lines = render_table(&table, 40);
        assert_eq!(lines.len(), 5);
        let rendered: String = lines
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("Hi"));
    }

    #[test]
    fn test_table_wider_than_max_width() {
        let mut table = TableState::new(vec![Alignment::Left, Alignment::Left]);
        table.header = vec![
            vec![StyledSpan::plain(&"A".repeat(50))],
            vec![StyledSpan::plain(&"B".repeat(50))],
        ];
        table.rows = vec![vec![
            vec![StyledSpan::plain("short")],
            vec![StyledSpan::plain("text")],
        ]];

        let lines = render_table(&table, 40);
        assert!(!lines.is_empty());
    }
}
