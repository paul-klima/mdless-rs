---
type: Design Spec
title: "Diagram colours: calm, structured Mermaid and arrow-flow rendering"
description: Mermaid and arrow-flow output is classified cell by cell into diagram roles (border, line, arrow, node, title, label, note) that each theme colours quietly.
tags: [theme, diagrams]
timestamp: 2026-11-10
generated: { by: claude-opus, at: 2026-11-10 }
verified: { by: agent:spec-check, at: 2026-11-29 }
---

# Diagram colours: calm, structured Mermaid and arrow-flow rendering

**Status:** Implemented (WP8, T8.1–T8.4), released in v2.0.0 · 2026-11-10 · extends [themes](themes.md). Checked against the code on 2026-11-29.

> **Changes since v2.0.0.** The classifier is in `src/mermaid/classify.rs`, not in `mermaid.rs`. Besides square boxes it recognises round `( )`, hexagon `< >` and decision (`◆`) shapes. An arrowhead counts as an arrow when it touches a line *or* a box outline (figurehead puts edge labels between the line and the head), and `(`/`)` around markers are arrows too. In `ansi`, notes use `DarkYellow` instead of `Yellow`, which is unreadable on light terminals. Sequence notes and self-messages are overlays drawn by `mermaid.rs` with explicit roles.

## Problem

`mermaid.rs` colours every figurehead row as `Role::Text` (Cyan), which the themes map to the accent. Whole diagrams are therefore one solid blue block. Boxes, labels, arrows and edges are indistinguishable, and the diagram is the loudest thing on the page. The only exceptions are the sequence-diagram overlays (notes, self-loops) drawn in DarkGrey and Cyan.

## Design idea

Treat a diagram like a technical drawing:
- **Structure recedes:** borders and connector lines are quiet.
- **Content reads like text:** node labels use the normal text colour; participants and titles are bold.
- **Direction gets the colour:** only arrowheads use the accent, so the flow is easy to follow without a wall of blue.
- **Annotations are secondary:** edge and message labels are muted italic.
- **Notes stand apart:** they use the warm secondary tone (`code_fg`), which also fulfils the original "yellow notes" requirement of the Mermaid spec.

## Roles (new `DiagramStyles` in `theme.rs`, one per theme)

| Role | Applies to | dark / light / auto | ansi | mono | classic |
|---|---|---|---|---|---|
| `border` | node, participant and class box outlines (`┌┐└┘─│├┤┬┴┼╭╮╰╯` forming boxes) | `mix(bg, fg, 0.42)` (between subtle and muted) | DarkGrey | plain | Cyan (1.x look) |
| `line` | connectors, lifelines, dashed message lines (`─│╌┄┆┊`, `-`, `.` outside boxes) | `subtle` | DarkGrey + dim | dim | DarkGrey |
| `arrow` | arrowheads and markers `▶◀▲▼►◄→←↑↓><v^ ◆◇○●x` at line ends | `accent`, bold | Blue, bold | bold | Cyan |
| `node` | text inside boxes | `text` (terminal fg) | default | plain | Cyan |
| `title` | participant/actor names, class names (first text row of a class box), diagram title | `text`, bold | default, bold | bold | Cyan, bold |
| `label` | text outside boxes: edge labels, message texts, cardinalities | `muted`, italic | default, dim + italic | italic | DarkGrey |
| `note_border` | sequence note box outline | `mix(bg, code_fg, 0.55)` | Yellow, dim | dim | DarkGrey |
| `note_text` | sequence note text | `code_fg` | Yellow | italic | Yellow |
| `caption` | the `mermaid` / `flow` caption line above the diagram | `code_label` (= subtle) | DarkGrey | dim | DarkGrey + dim |

Contrast requirements (tested): `node`, `title`, `note_text` ≥ 4.5:1; `label` ≥ 4.5:1 (it's real content); `arrow` ≥ 3:1; `border` ≥ 2.2:1; `line` ≥ 1.8:1, all against the theme's reference bg.

## Classification of figurehead output

figurehead returns a plain character grid, so `mermaid.rs` classifies every cell (pure function, unit-tested):

1. **Box detection (2D):** find rectangles by their corners. A `┌` (or `╭`) whose row continues with `─` to a `┐`, whose column continues with `│`/`├` down to a `└`, and so on. Every cell on a rectangle's perimeter is `border`, and every non-space cell strictly inside is `node`. In sequence diagrams the participant boxes (top and bottom) are boxes, and their text is `title`. In class diagrams, the first text row inside a box is `title`; the rest (members) are `node`. Rows of `─` inside a box (compartment separators, `├──┤`) are `border`.
2. **Arrowheads:** any of `▶◀▲▼►◄>< v^ ◆◇○●` that touches a line cell (orthogonally) and is outside a box → `arrow`. `x`/`o` are only arrows when directly attached to a line end.
3. **Lines:** remaining box-drawing and dash characters outside boxes → `line`.
4. **Labels:** remaining non-space characters outside boxes → `label`. This covers edge labels, message texts and `|text|` labels.
5. **Overlays** that `mermaid.rs` draws itself (notes, self-message loops) set their roles directly: note → `note_border`/`note_text`; self-loop → `line`/`arrow`/`label`.
6. **Arrow-flow** (`render_boxes`): box outline `border`, step text `node`, first step (the title) `title`, connector `│` `line`, `▼` `arrow`, caption `flow` `caption`.

Classification must be linear in the grid size and must never panic (ragged rows, wide chars: work on a `Vec<Vec<char>>` padded per row, and map back to display columns only when building spans). Adjacent cells with the same role merge into one span.

## Plumbing

- `theme.rs`: `pub struct DiagramStyles { border, line, arrow, node, title, label, note_border, note_text, caption }` as `SpanStyle`s, defined for every built-in theme (adaptive derivation for dark, light and auto). This replaces `diagram_line` and `diagram_text`.
- `renderer.rs`: `DiagramRenderer::render_mermaid(&self, source, width, styles: &DiagramStyles)` and the same for `render_arrow_flow`. `mermaid.rs` uses the styles directly.
- `parser.rs`: pass `&self.theme.diagram`; **remove** the DarkGrey/Cyan remapping (`diagram_style`).
- Tests use `Theme::dark().diagram` (or a test helper).

## Testing

- Classifier unit tests on hand-written grids: a flowchart with two boxes, labelled edge and arrow; a sequence diagram with participants, message, dashed reply and note; a class box with a compartment separator; ragged rows and CJK labels; arrows `▶`, `▼`, `>`, `v`.
- Each sample in `samples/mermaid.md` renders, and every non-space cell gets a role: no cell keeps a leftover sentinel colour (test that no span has `Color::Cyan` or `Color::DarkGrey` outside the `classic`/`ansi` styles).
- Contrast tests for the diagram roles in every theme.
- Visual check in a pty for dark, light, ansi, mono and classic.
