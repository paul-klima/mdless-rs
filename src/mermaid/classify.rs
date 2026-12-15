//! Colour roles for the cells of figurehead's character grids.
//!
//! figurehead returns plain text, so every cell is classified here (see
//! the diagram-colours spec):
//!
//! 1. **Boxes** are found by their corners and perimeter. Perimeter cells
//!    are `Border` (arrowheads on it are `Arrow`); everything strictly
//!    inside is `Node`, or `Title` for sequence participants and the first
//!    row of a class box. Box-drawing characters inside a box (compartment
//!    separators) are `Border`.
//! 2. **Arrowheads** outside boxes are `Arrow` when they touch structure (a
//!    line or a box outline).
//! 3. **Lines**: remaining box-drawing characters outside boxes.
//! 4. **Labels**: everything else outside boxes.
//!
//! The grid is a `Vec<char>` per row in display columns: the right half of
//! a wide character is [`WIDE`]. Rows may be ragged. Classification is
//! linear in the number of cells and never panics.

use crate::style::SpanStyle;
use crate::theme::DiagramStyles;

/// Colour role of a diagram cell; maps onto [`DiagramStyles`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Border,
    Line,
    Arrow,
    Node,
    Title,
    Label,
    NoteBorder,
    NoteText,
    Caption,
}

impl Role {
    /// The style of this role in `styles`.
    pub const fn style(self, styles: &DiagramStyles) -> SpanStyle {
        match self {
            Self::Border => styles.border,
            Self::Line => styles.line,
            Self::Arrow => styles.arrow,
            Self::Node => styles.node,
            Self::Title => styles.title,
            Self::Label => styles.label,
            Self::NoteBorder => styles.note_border,
            Self::NoteText => styles.note_text,
            Self::Caption => styles.caption,
        }
    }
}

/// Diagram type, for the title rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    Flowchart,
    /// Box text is a participant name (`Title`).
    Sequence,
    /// The first row inside a box is the class name (`Title`).
    Class,
    #[default]
    Other,
}

/// The right half of a wide character.
pub const WIDE: char = '\0';

/// Arrowheads and markers that are never ordinary text.
const HEADS: &[char] = &[
    '▶', '◀', '▲', '▼', '►', '◄', '▷', '◁', '△', '▽', '▸', '◂', '▴', '▾', '→', '←', '↑', '↓', '◆',
    '◇', '○', '●', '◉',
];

/// Arrowheads that may replace a box edge cell (`│  Done  >`).
fn is_edge_head(ch: char) -> bool {
    HEADS.contains(&ch) || matches!(ch, '<' | '>' | 'v' | '^')
}

/// Markers that figurehead frames in parentheses (`(●)` state start/end).
const MARKERS: &[char] = &['◆', '◇', '○', '●', '◉'];

/// A box outline: corner characters, edge characters, and how far the
/// vertical sides sit outside the corners (the hexagon `<  text  >`).
struct Shape {
    tl: &'static [char],
    tr: &'static [char],
    bl: &'static [char],
    br: &'static [char],
    horizontal: &'static [char],
    left: &'static [char],
    right: &'static [char],
    side: usize,
    /// Arrowheads may replace edge cells (`│  Done  >`).
    heads_on_edges: bool,
    /// Tallest box searched for. Only shapes whose corner and side sets
    /// are disjoint may be unbounded (that keeps the scan linear).
    max_rows: usize,
}

const SHAPES: [Shape; 3] = [
    // ┌──┐ ╭⠒⠒╮ ◆──◆ (decision) with │ ├ ┤ sides
    Shape {
        tl: &['┌', '╭', '◆'],
        tr: &['┐', '╮', '◆'],
        bl: &['└', '╰', '◆'],
        br: &['┘', '╯', '◆'],
        horizontal: &['─', '━', '═', '⠒', '┬', '┴', '┼', '╌', '┄', '┈'],
        left: &['│', '├', '┃', '║', '┆', '┊'],
        right: &['│', '┤', '┃', '║', '┆', '┊'],
        side: 0,
        heads_on_edges: true,
        max_rows: usize::MAX,
    },
    // (-----) ( text ) (-----)
    Shape {
        tl: &['('],
        tr: &[')'],
        bl: &['('],
        br: &[')'],
        horizontal: &['-'],
        left: &['('],
        right: &[')'],
        side: 0,
        heads_on_edges: false,
        max_rows: 8,
    },
    //  /------\
    // <  text  >
    //  \------/
    Shape {
        tl: &['/'],
        tr: &['\\'],
        bl: &['\\'],
        br: &['/'],
        horizontal: &['-'],
        left: &['<'],
        right: &['>'],
        side: 1,
        heads_on_edges: false,
        max_rows: 8,
    },
];

/// A detected box: top/bottom rows, corner columns and side offset.
#[derive(Debug, Clone, Copy)]
struct Rect {
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
    side: usize,
    /// Arrowheads on the outline are arrows (not the hexagon's `<` `>`).
    heads: bool,
}

/// The grid padded to a rectangle (out-of-range reads give a space).
struct Grid<'a> {
    rows: &'a [Vec<char>],
    width: usize,
}

impl Grid<'_> {
    fn get(&self, r: usize, c: usize) -> char {
        self.rows
            .get(r)
            .and_then(|row| row.get(c))
            .copied()
            .unwrap_or(' ')
    }

    /// Character at `(r, c + dc)` / `(r + dr, c)` with signed offsets;
    /// a space when out of range.
    fn at(&self, r: usize, c: usize, dr: isize, dc: isize) -> char {
        match (r.checked_add_signed(dr), c.checked_add_signed(dc)) {
            (Some(r), Some(c)) => self.get(r, c),
            _ => ' ',
        }
    }
}

const fn is_box_drawing(ch: char) -> bool {
    matches!(ch, '\u{2500}'..='\u{257F}' | '\u{2800}'..='\u{28FF}')
}

impl Shape {
    fn is_edge(&self, ch: char, set: &[char]) -> bool {
        set.contains(&ch) || (self.heads_on_edges && is_edge_head(ch))
    }

    /// Is `(row, l)`..`(row, r)` a bottom edge?
    fn bottom_at(&self, g: &Grid<'_>, row: usize, l: usize, r: usize) -> bool {
        self.bl.contains(&g.get(row, l))
            && self.br.contains(&g.get(row, r))
            && (l + 1..r).all(|c| self.is_edge(g.get(row, c), self.horizontal))
    }

    /// The box whose top edge runs from `(top, l)` to `(top, r)`, if its
    /// sides and bottom edge are complete.
    fn box_at(&self, g: &Grid<'_>, top: usize, l: usize, r: usize) -> Option<Rect> {
        let lc = l.checked_sub(self.side)?;
        let rc = r + self.side;
        let last = top.saturating_add(self.max_rows).min(g.rows.len());
        for row in top + 1..last {
            if self.bottom_at(g, row, l, r) {
                return Some(Rect {
                    top,
                    bottom: row,
                    left: l,
                    right: r,
                    side: self.side,
                    heads: self.heads_on_edges,
                });
            }
            if !self.is_edge(g.get(row, lc), self.left) || !self.is_edge(g.get(row, rc), self.right)
            {
                return None;
            }
        }
        None
    }

    /// Every box of this shape. Linear: top edges on a row don't overlap,
    /// and a side scan stops at the next corner.
    fn find(&self, g: &Grid<'_>, out: &mut Vec<Rect>) {
        for (top, row) in g.rows.iter().enumerate() {
            let mut c = 0;
            while c < row.len() {
                if !self.tl.contains(&row[c]) {
                    c += 1;
                    continue;
                }
                let mut e = c + 1;
                while e < row.len()
                    && !self.tr.contains(&row[e])
                    && self.is_edge(row[e], self.horizontal)
                {
                    e += 1;
                }
                if e < row.len()
                    && self.tr.contains(&row[e])
                    && let Some(rect) = self.box_at(g, top, c, e)
                {
                    out.push(rect);
                }
                c = e;
            }
        }
    }
}

/// What the boxes say about each cell (all `h × w`).
struct Marks {
    /// On a box outline.
    perimeter: Vec<Vec<bool>>,
    /// On an outline where an arrowhead is an arrow (not a corner, not a
    /// hexagon side).
    head_ok: Vec<Vec<bool>>,
    /// Strictly inside a box.
    inside: Vec<Vec<bool>>,
    /// Inside a box, on a title row.
    title: Vec<Vec<bool>>,
}

impl Marks {
    /// Mark outlines directly and interiors via a 2D difference array, so
    /// nested boxes stay linear.
    fn new(boxes: &[Rect], kind: Kind, h: usize, w: usize) -> Self {
        let mut perimeter = vec![vec![false; w]; h];
        let mut head_ok = vec![vec![false; w]; h];
        let mut title = vec![vec![false; w]; h];
        let mut diff = vec![vec![0i32; w + 1]; h + 1];
        for b in boxes {
            let lc = b.left - b.side;
            let rc = b.right + b.side;
            for r in [b.top, b.bottom] {
                perimeter[r][b.left..=b.right].fill(true);
                if b.heads {
                    head_ok[r][b.left + 1..b.right].fill(true);
                }
            }
            for row in &mut perimeter[b.top + 1..b.bottom] {
                row[lc] = true;
                row[rc] = true;
            }
            if b.heads {
                for row in &mut head_ok[b.top + 1..b.bottom] {
                    row[lc] = true;
                    row[rc] = true;
                }
            }
            if b.bottom > b.top + 1 && rc > lc + 1 {
                diff[b.top + 1][lc + 1] += 1;
                diff[b.top + 1][rc] -= 1;
                diff[b.bottom][lc + 1] -= 1;
                diff[b.bottom][rc] += 1;
                let title_rows = match kind {
                    Kind::Sequence => b.top + 1..b.bottom,
                    Kind::Class => b.top + 1..b.top + 2,
                    Kind::Flowchart | Kind::Other => 0..0,
                };
                for row in &mut title[title_rows] {
                    row[lc + 1..rc].fill(true);
                }
            }
        }
        let mut inside = vec![vec![false; w]; h];
        let mut above = vec![0i32; w + 1];
        for (diff_row, inside_row) in diff.iter().zip(&mut inside) {
            let mut run = 0;
            for ((acc, d), cell) in above.iter_mut().zip(diff_row).zip(inside_row) {
                *acc += d;
                run += *acc;
                *cell = run > 0;
            }
        }
        Self {
            perimeter,
            head_ok,
            inside,
            title,
        }
    }
}

/// Classify every cell of `rows`. The result has the same shape as `rows`;
/// spaces get `Line` (callers give them the role of their neighbours).
pub fn classify(rows: &[Vec<char>], kind: Kind) -> Vec<Vec<Role>> {
    let g = Grid {
        rows,
        width: rows.iter().map(Vec::len).max().unwrap_or(0),
    };
    let mut boxes = Vec::new();
    for shape in &SHAPES {
        shape.find(&g, &mut boxes);
    }
    let marks = Marks::new(&boxes, kind, rows.len(), g.width);

    let mut out: Vec<Vec<Role>> = Vec::with_capacity(rows.len());
    for (r, row) in rows.iter().enumerate() {
        let mut roles: Vec<Role> = Vec::with_capacity(row.len());
        for (c, &ch) in row.iter().enumerate() {
            let role = match ch {
                ' ' => Role::Line,
                WIDE => roles.last().copied().unwrap_or(Role::Label),
                _ if marks.perimeter[r][c] => {
                    if marks.head_ok[r][c] && is_edge_head(ch) {
                        Role::Arrow
                    } else {
                        Role::Border
                    }
                }
                _ if marks.inside[r][c] => {
                    if is_box_drawing(ch) {
                        Role::Border
                    } else if marks.title[r][c] {
                        Role::Title
                    } else {
                        Role::Node
                    }
                }
                _ => outside_role(&g, &marks, r, c, ch),
            };
            roles.push(role);
        }
        out.push(roles);
    }
    out
}

/// Role of a cell outside every box: line, arrowhead or label.
fn outside_role(g: &Grid<'_>, marks: &Marks, r: usize, c: usize, ch: char) -> Role {
    // a line or a box outline
    let near = |dr: isize, dc: isize| {
        r.checked_add_signed(dr)
            .zip(c.checked_add_signed(dc))
            .is_some_and(|(r, c)| {
                is_box_drawing(g.get(r, c))
                    || marks
                        .perimeter
                        .get(r)
                        .and_then(|row| row.get(c))
                        .copied()
                        .unwrap_or(false)
            })
    };
    let alnum = |dc: isize| g.at(r, c, 0, dc).is_alphanumeric();
    let line_at = |dc: isize| is_box_drawing(g.at(r, c, 0, dc));
    let framed = |dc: isize| MARKERS.contains(&g.at(r, c, 0, dc));

    if is_box_drawing(ch) {
        return Role::Line;
    }
    let arrow = if HEADS.contains(&ch) {
        near(-1, 0)
            || near(1, 0)
            || near(0, -1)
            || near(0, 1)
            || (MARKERS.contains(&ch) && g.at(r, c, 0, -1) == '(' && g.at(r, c, 0, 1) == ')')
    } else {
        match ch {
            '<' | '>' => near(0, -1) || near(0, 1),
            'v' | '^' => (near(-1, 0) || near(1, 0)) && !alnum(-1) && !alnum(1),
            // attached to a line end (`──x`, `o──`, `──)`, `(╌╌`), or the
            // parentheses of a `(●)` marker
            'x' | 'o' | '(' | ')' => {
                (line_at(-1) && !alnum(1))
                    || (line_at(1) && !alnum(-1))
                    || (ch == '(' && framed(1) && g.at(r, c, 0, 2) == ')')
                    || (ch == ')' && framed(-1) && g.at(r, c, 0, -2) == '(')
            }
            _ => false,
        }
    };
    if arrow {
        Role::Arrow
    } else if matches!(ch, '-' | '.' | '=' | '|') && (line_at(-1) || line_at(1)) {
        Role::Line
    } else {
        Role::Label
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Rows of display cells; the right half of a wide char is `WIDE`.
    fn grid(text: &str) -> Vec<Vec<char>> {
        text.lines()
            .map(|line| {
                let mut row = Vec::new();
                for (cluster, w) in crate::width::clusters(line) {
                    row.push(cluster.chars().next().unwrap_or(' '));
                    row.extend(std::iter::repeat_n(WIDE, w.saturating_sub(1)));
                }
                row
            })
            .collect()
    }

    /// One letter per cell: `#` border, `-` line, `>` arrow, `n` node,
    /// `T` title, `L` label; spaces stay spaces.
    fn map(text: &str, kind: Kind) -> String {
        let g = grid(text);
        let roles = classify(&g, kind);
        assert_eq!(roles.len(), g.len());
        g.iter()
            .zip(&roles)
            .map(|(chars, roles)| {
                assert_eq!(chars.len(), roles.len());
                chars
                    .iter()
                    .zip(roles)
                    .map(|(&ch, role)| match (ch, role) {
                        (' ', _) => ' ',
                        (_, Role::Border) => '#',
                        (_, Role::Line) => '-',
                        (_, Role::Arrow) => '>',
                        (_, Role::Node) => 'n',
                        (_, Role::Title) => 'T',
                        (_, Role::Label) => 'L',
                        (_, other) => panic!("classifier never assigns {other:?}"),
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn flowchart_two_boxes_labelled_edge_and_arrow() {
        let text = "\
┌───────┐
│ Start │
└───┬───┘
    │
   yes
    ▼
┌───────┐
│  End  │
└───────┘";
        let expected = "\
#########
# nnnnn #
#########
    -
   LLL
    >
#########
#  nnn  #
#########";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    #[test]
    fn sequence_participants_message_and_dashed_reply() {
        let text = "\
┌───────┐      ┌─────┐
│ Alice │      │ Bob │
└───────┘      └─────┘
    │───hello────▶
    │            │
    ◀╌╌╌╌hi╌╌╌╌╌╌│
    │───ping─────)";
        let expected = "\
#########      #######
# TTTTT #      # TTT #
#########      #######
    ----LLLLL---->
    -            -
    >----LL-------
    ----LLLL----->";
        assert_eq!(map(text, Kind::Sequence), expected);
    }

    #[test]
    fn class_box_title_and_compartment_separator() {
        let text = "\
┌────────┐  ┌──────┐
│ Animal │─◁│ Duck │
├────────┤  ├──────┤
│ +age   │  │ +swim│
└────────┘  └──────┘";
        let expected = "\
##########  ########
# TTTTTT #-># TTTT #
##########  ########
# nnnn   #  # nnnnn#
##########  ########";
        assert_eq!(map(text, Kind::Class), expected);
        // flowchart boxes have no title row
        assert!(!map(text, Kind::Flowchart).contains('T'));
    }

    #[test]
    fn ragged_rows_and_cjk_labels() {
        let text = "\
┌──────┐
│ 日本 │
└──────┘
   │
  ラベル x
   ▼
┌──────┐
└──────┘";
        let expected = "\
########
# nnnn #
########
   -
  LLLLLL L
   >
########
########";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    #[test]
    fn arrowheads_need_to_touch_structure() {
        let text = "\
──▶ ──> ──x o──
│  │
▼  v
a->b via ▶ x";
        let expected = "\
--> --> --> >--
-  -
>  >
LLLL LLL L L";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    #[test]
    fn figurehead_shapes_are_boxes() {
        let text = "\
◆──────◆ (------)   /--\\   ╭⠒⠒⠒⠒╮
│ Pick │ ( sync )  < ok >  │ DB │
◆──────◆ (------)   \\--/   ╰⠒⠒⠒⠒╯
┌──────┐
│ Done >
└──────┘
(●)";
        let expected = "\
######## ########   ####   ######
# nnnn # # nnnn #  # nn #  # nn #
######## ########   ####   ######
########
# nnnn >
########
>>>";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    #[test]
    fn open_boxes_are_lines_not_boxes() {
        // a connector that looks like a box top, and a box missing a side
        let text = "\
┌──┴──┐
 a   b
┌───┐
│ x
└───┘";
        let expected = "\
-------
 L   L
-----
- L
-----";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    #[test]
    fn nested_boxes_keep_inner_borders() {
        let text = "\
┌───────┐
│ ┌───┐ │
│ │ a │ │
│ └───┘ │
└───────┘";
        let expected = "\
#########
# ##### #
# # n # #
# ##### #
#########";
        assert_eq!(map(text, Kind::Flowchart), expected);
    }

    /// Small deterministic generator for the fuzz test.
    fn lcg(seed: &mut u64) -> usize {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(*seed >> 33).unwrap()
    }

    #[test]
    fn random_grids_never_panic_and_keep_shape() {
        let alphabet: Vec<char> = "┌┐└┘─│├┤┬┴◆╭╮╰╯⠒()/\\<>-vx o▶▼◀●a日 ".chars().collect();
        let mut seed = 7;
        for _ in 0..300 {
            let rows = lcg(&mut seed) % 12;
            let g: Vec<Vec<char>> = (0..rows)
                .map(|_| {
                    let len = lcg(&mut seed) % 20;
                    (0..len)
                        .map(|_| alphabet[lcg(&mut seed) % alphabet.len()])
                        .collect()
                })
                .collect();
            for kind in [Kind::Flowchart, Kind::Sequence, Kind::Class] {
                let roles = classify(&g, kind);
                assert_eq!(roles.len(), g.len());
                for (a, b) in roles.iter().zip(&g) {
                    assert_eq!(a.len(), b.len());
                }
            }
        }
        assert!(
            classify(&[], Kind::Other).is_empty(),
            "{:?}",
            classify(&[], Kind::Other)
        );
        assert_eq!(classify(&[vec![WIDE, '┌']], Kind::Other).len(), 1);
    }

    fn timed(f: impl FnOnce()) -> Duration {
        let start = Instant::now();
        f();
        start.elapsed()
    }

    #[test]
    fn classification_is_linear() {
        // 300 nested boxes and rows of round-box tops: both stay fast.
        let n = 300;
        let size = 2 * n + 1;
        let mut nested = vec![vec![' '; size]; size];
        for k in 0..n {
            let (lo, hi) = (k, size - 1 - k);
            nested[lo][lo + 1..hi].fill('─');
            nested[hi][lo + 1..hi].fill('─');
            for row in &mut nested[lo + 1..hi] {
                row[lo] = '│';
                row[hi] = '│';
            }
            nested[lo][lo] = '┌';
            nested[lo][hi] = '┐';
            nested[hi][lo] = '└';
            nested[hi][hi] = '┘';
        }
        nested[n][n] = 'a';
        let rounds: Vec<Vec<char>> = (0..600)
            .map(|_| "(------".repeat(100).chars().collect())
            .collect();
        let t = timed(|| {
            let roles = classify(&nested, Kind::Flowchart);
            assert_eq!(roles[n][n], Role::Node);
            assert_eq!(roles[0][0], Role::Border);
            classify(&rounds, Kind::Other);
        });
        assert!(t < Duration::from_secs(2), "{t:?}");
    }
}
