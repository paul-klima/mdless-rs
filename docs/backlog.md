---
type: Backlog
title: Backlog
description: Open work for mdless-rs — known issues, review findings not yet acted on, and feature ideas, grouped by area.
tags: [planning]
timestamp: 2026-11-29
stale_after: 2027-03-01
---

# How to use this list

This list replaces `docs/review/TASKS.md` (the task tracker of the 2026-11-10
project review, all of whose tasks were done in v2.0.0). Move an item to the
CHANGELOG when it ships and delete it here. *Unverified* means the item was
reported by a review but nobody has reproduced it yet.

# Needs a decision (being investigated)

Reported by the code review of 2026-11-12, never verified:

- OSC 8 links hide a target URL that differs from the link text (the `(url)`
  suffix is dropped when the terminal supports hyperlinks).
- The OSC 11/10 colour query is skipped when stdin is piped, so `auto` may pick
  the wrong palette for `cat x.md | mdless-rs`.
- Three different display-width models (pager, `wrap.rs`, mermaid grids).
- The list of characters that must not reach the terminal is duplicated in
  `pager.rs` and `parser.rs`.
- The light/dark decision uses a luminance threshold of 0.5.

# Performance

- Every re-render (resize, `m`, Backspace) parses and highlights the whole
  document again; nothing is cached and highlighting has no size cap. A 2.4 MB
  code block took 4 s; 20 MB of prose used about 830 MB RSS.
- Cache rendered diagrams across resizes.
- The scroll position is restored proportionally after a resize instead of
  being tied to a source position, so it drifts.

# Rendering

- In `mono` (and `NO_COLOR`) H1–H4 are all plain bold, and piped output has no
  heading cues at all; consider level prefixes or glyphs.
- Long table cells are cut with `…`, never wrapped; link URLs inflate cells
  when hyperlinks are off.
- Bare URLs in text (`https://…`) are not styled or linked.
- No binary-file detection: binary input is shown as lossily decoded junk.
- Mermaid: check class, state and git diagrams for content figurehead drops
  (flowcharts and sequences are checked); a key to toggle a diagram between
  rendered and source view.

# Pager features

- `--width` / a maximum text width for wide terminals.
- `-F`: quit if the document fits on one screen.
- Table of contents overlay; the current section in the status bar.
- Smaller `less` features: search history, cursor keys in the prompt,
  incremental search, opt-in regex search, `p`/`%` jump, `=` file info, `R`
  reload, several files (`:n`/`:p`).
- `--color=always|never|auto` (piped output is always plain now).
- User-defined themes; Kitty text sizing (OSC 66) for H1.

# Security and tooling

- No dependency audit: add `cargo audit` or `cargo deny` to `make ci` and CI.
  `Cargo.lock` has `bincode 1.3.3` (via syntect, unmaintained) and
  `tracing-subscriber 0.2.25` (via figurehead).
- No current security document. The v0.1 audit (2026-03-14) and the 2026-11-10
  security review were removed from `docs/`; write a short threat model
  covering link following inside the bundle, OSC 8 URL sanitizing, the OSC
  10/11 reply, YAML frontmatter and figurehead panics, and turn the old
  adversarial inputs (deep nesting, C1/OSC injection, hostile file names,
  large diagrams) into regression tests.
- No end-to-end CLI tests, coverage or benchmarks; split into a library and a
  binary and add snapshot tests (insta) for `samples/*.md`.
- `missing_docs` is set to warn in `Cargo.toml` but `#![allow(missing_docs)]`
  in `main.rs` turns it off for the whole crate.
- The key list is kept by hand in `help.rs`, `input.rs`, `cli.rs` and the
  README; generate it from one place or add a test that they match.
- `default = []`: `cargo install` builds without diagrams while `make build`
  and the README use `ascii`; decide and document.
- Distribution: no crates.io release, prebuilt binaries or Homebrew formula.

# Maintainability and upstream

- `parser.rs` `start_tag`/`end_tag` still need `too_many_lines`; `mermaid.rs`
  is 3,200 lines — split out the preprocessing.
- Report upstream to figurehead: CJK box sizing, LR label truncation, the
  self-message panic, and the shims mdless-rs carries.

# Related

- [Pager interaction constraints](decisions/pager-interaction.md) — what new
  pager features must not break.
- [Text-only diagrams](decisions/text-only-diagrams.md).
