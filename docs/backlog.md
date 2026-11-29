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

# Release plan (decided 2026-11-29)

From the deep code review of 2026-11-29 (9 reviewers, each verified
adversarially; finding ids in brackets) and the investigation of the five
never-checked findings of 2026-11-12. Decisions: arrow-flow detection gets
stricter (no explicit tag needed); hidden characters are shown as visible
markers with a warning and a toggle (like the formatting marks in a word
processor); the OSC 8 heuristic below is enough (no setting); two releases.

## 2.1.1 — crashes, hangs and hostile input

- [x] Ctrl-W in the search prompt panics after a multi-byte space (NBSP, U+3000) [pager-1]
- [x] Terminal hangup leaves the pager spinning at 100 % CPU forever [robust-1]
- [x] An ancestor `index.md` that is a FIFO or a symlink to `/dev/tty` hangs the pager [security-1]
- [x] A late OSC 10/11/DA1 reply (> 100 ms, ssh) is read as keystrokes [theme-1]; raise the query timeout
- [x] Ask the terminal's colours also when stdin is piped (the query talks to the tty itself)
- [x] Mermaid `&` groups expand past the source budget (4 KB → 42 s) [mermaid-1]
- [x] Too-wide diagrams are classified cell by cell before the width check (31 KB → 7.3 GB) [mermaid-2, security-3]
- [x] Stacked tables repeat the header per row without a bound (336 KB → 3.5 GB) [security-2]
- [x] HTML blocks are quadratic (`<` without `>`, `&` without `;`) [parser-1, robust-2]
- [x] Syntax highlighting has no size cap (128 KB of SQL → 15 s) [layout-1, security-5]
- [x] Arrow-flow detection takes over irb transcripts and Haskell signatures: make it stricter [mermaid-3]
- [x] classDiagram: classes with a body and shorthand are drawn twice; body members become classes [mermaid-5]
- [x] Sequence `loop`/`alt`/`opt`/`par`/`rect` blocks are dropped silently: fall back to raw code [mermaid-4]

## 2.2.0 — one width model, visible hidden characters, safer links

- [x] One shared `width.rs` (grapheme clusters); the pager drops text after skin-tone/ZWJ emoji today
- [x] One shared `sanitize.rs`; add tag characters (U+E0000–E007F), U+2060–2064, U+206A–206F, U+FFF9–FFFB, U+180E, soft hyphen; a last-line Cc filter at the output
- [x] Show hidden characters as visible markers, warn when a document contains them, and a key to hide the markers
- [x] OSC 8: show `(url)`/host when the link text looks like a URL or domain with a different host; no OSC 8 for targets with userinfo or a non-ASCII host; the Tab message always shows scheme and host
- [x] Light/dark decision from the terminal's text colour instead of a 0.5 luminance threshold (mid-grey backgrounds get unreadable code)
- [x] Rendered memory is 30–240× the input [robust-4, security-4]; height-only resizes re-render everything [robust-3]; the back stack keeps 100 full documents [pager-2, arch-5]
- [x] Footnotes: label case [parser-2]; nested definitions leak into the body [parser-5]
- [x] HTML `<pre>` whitespace and `<style>`/`<script>` contents [parser-4]
- [x] Expanded frontmatter links use the raw YAML line as target [parser-3]
- [x] OKF: bundle detection fails open [okf-1]; symlinked start file [okf-2]; numeric scalars reformatted [okf-3]
- [x] Wrapped lines keep a trailing space that carries underline/background [layout-2]
- [x] Contrast checked against the page, not the role's own background [theme-2]; `--list-themes` "now:" [theme-3]; `--info` reason [theme-4, arch-1]
- [x] MSRV only checked on `main` [arch-2]; dead panic re-activation path [arch-3]; the Rgb guard test covers 10 of 20 modules [arch-4]; duplicated constants [arch-6]

Left open by 2.2.0 (follow-ups):

- Terminal-dependent width policy: ambiguous-wide characters (CJK locales),
  the DECRQM ?2027 grapheme-mode query, and terminals that measure per code
  point (VTE, xterm, Alacritty), where ZWJ emoji lines can now run past the
  edge instead of being clipped.
- figurehead measures boxes with its own unicode-width per character; Mermaid
  nodes with ZWJ emoji can lose their right border (compare row widths and
  fall back to the source).
- Punycode in the `Tab` message folds letter case only, not full IDNA
  mapping.
- The 300 ms highlighting limit applies only in the pager, not to piped
  output.
- Duplicate footnote definitions with the same label each get an entry
  under the same number; pulldown-cmark does not end a `<script>` HTML block
  at an uppercase `</SCRIPT>`.

Not planned: footnote definitions are quadratic inside pulldown-cmark 0.13.1 [robust-5] (report upstream).

# Performance

- Every re-render (resize, `m`, Backspace) parses and highlights the whole
  document again; nothing is cached (highlighting is capped since 2.1.1).
- figurehead's output is not deterministic: `samples/mermaid.md` renders one
  row differently from run to run (`▼` vs `│`); report upstream or sort its
  input.
- Cache rendered diagrams across resizes.
- The scroll position is restored proportionally after a resize instead of
  being tied to a source position, so it drifts.
- About 47 bytes per inline item remain in pulldown-cmark's parse tree (most
  of the 1.1 GB for 20 MB of one-word lines); one span per style change in
  the output.

# Rendering

- HTML comments (`<!-- … -->`) are not shown at all, so they can hide
  instructions for agents just like tag characters; consider a marker such as
  `⟨comment⟩` that `i` reveals.
- Hidden-character markers inside Mermaid labels are plain text, without the
  `hidden` style; markers are not counted in fence info strings.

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
