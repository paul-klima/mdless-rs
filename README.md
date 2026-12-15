# mdless-rs

A terminal markdown pager with syntax highlighting, written in Rust — and it
**draws your Mermaid diagrams as text, right in the terminal**.

````markdown
```mermaid
graph LR
    A[Write] --> B[Render] --> C[Read]
```
````

renders as

```text
┌───────┐    ┌────────┐    ┌──────┐
│ Write │───▶│ Render │───▶│ Read │
└───────┘    └────────┘    └──────┘
```

No browser, no image protocol, no external process: diagrams are rendered in
pure Rust (via [figurehead](https://crates.io/crates/figurehead)) as Unicode
box-drawing text that works in any terminal, over SSH, and in `tmux`.

## AI Disclosure

> This project was built entirely with AI assistance. All code, documentation, tests, security audits, and code reviews were generated using AI tools. Human oversight was applied throughout.

## Features

- **Diagrams as text** (with the `ascii` feature, see below): Mermaid
  flowcharts, sequence, class, state and git-graph diagrams, plus "arrow-flow"
  step lists
- **Calm, adaptive themes**: colour is used for meaning (one accent, code,
  alerts, search), everything else is typography. The default `auto` theme
  asks the terminal for its colours and fits dark and light backgrounds
  (see [Themes](#themes))
- Code blocks drawn as panels with a language label, syntax-highlighted via
  syntect with colours muted toward the text colour
- Search with match highlighting (literal, smart-case), heading navigation with `[` / `]`
- **Follow links between documents**: `Tab` selects a link, `Enter` opens a
  local markdown file (or a directory's `index.md`), `Backspace` goes back
- **Frontmatter and OKF**: YAML frontmatter is collapsed to one summary line
  (`m` expands it). For [OKF](https://github.com/open-knowledge-format/open-knowledge-format)
  v0.1–v0.3 documents the line shows type, title and badges for draft,
  deprecated (with a followable `superseded_by`), stale (`stale_after`) and
  the trust tier (`verified`); see [OKF bundles](#okf-bundles)
- Word wrap with proper Unicode support
- Tables with box-drawing borders
- Blockquotes and GitHub alerts (`> [!NOTE]`, …) with a thin gutter
- Footnote support
- Task list checkboxes (☐ / ☑)
- Clickable links (OSC 8) in terminals that support them; elsewhere the URL
  is shown after the link text
- Truecolor, 256- and 16-colour terminals; `NO_COLOR` support

## Diagrams

Diagram rendering is behind the optional **`ascii`** Cargo feature. It adds no
system dependencies. Without it, diagram blocks are shown as ordinary code
blocks.

```sh
cargo install --git https://github.com/paul-klima/mdless-rs --features ascii   # with diagram rendering (recommended)
cargo install --git https://github.com/paul-klima/mdless-rs                    # minimal, no diagram rendering
```

Run `mdless-rs --info` to check whether your binary was built with `ascii`.

### Mermaid

Fenced code blocks tagged `mermaid` are rendered as diagrams. Supported types:

| Diagram | Header |
|---------|--------|
| Flowchart | `graph TD` / `graph LR` / `flowchart ...` |
| Sequence diagram | `sequenceDiagram` |
| Class diagram | `classDiagram` (including `Class : member` shorthand) |
| State diagram | `stateDiagram` / `stateDiagram-v2` |
| Git graph | `gitGraph` |

Diagrams are coloured like a technical drawing: box outlines and connector
lines are quiet greys, node text is in the normal text colour (participant and
class names bold), only arrowheads use the accent colour, edge and message
labels are muted italic, and sequence notes use a warm tone. Every theme
defines these roles (see [Themes](#themes)).

Other diagram types (e.g. `pie`, `gantt`) and anything that fails to parse
fall back to a normal code block, so nothing is lost.

### Mermaid support: supported syntax and known limitations

Diagrams are drawn by the [`figurehead`](https://crates.io/crates/figurehead)
crate. mdless-rs rewrites the source into the subset figurehead handles and
checks the result. **When a diagram can't be drawn faithfully, the raw
source is shown as a code block** rather than a broken or incomplete diagram.

Supported beyond plain figurehead:

- **All types:** a YAML front-matter block, `%%` comments and
  `%%{init}%%` directives are ignored. A bare `flowchart` header is accepted.
- **Flowcharts:**
  - Edge labels in all forms: `-->|text|`, `-- text -->`, `-. text .->`,
    `== text ==>` and `A--text-->B`.
  - Chains (`A --> B --> C`), `&` groups (`A & B --> C`) and any connector
    length.
  - `"quoted"` labels, `<br>` and simple HTML tags (`<b>`, `<i>`, …).
  - `subgraph … end` is flattened (nodes are kept, the grouping box is not
    drawn).
  - `style`/`classDef`/`class`/`linkStyle`/`click`/`direction` lines are
    ignored.
- **Sequence diagrams:**
  - All arrow forms (`->>`, `-->>`, `->`, `-->`, `-)`, `--)`, `-x`, `--x`).
    The cross head is drawn as a normal arrow.
  - Hyphenated participant names and `participant`/`actor … as` aliases.
  - Activation markers (`->>+B`) are accepted.
  - Self-messages (`A->>A`) are drawn as a loop on the lifeline.
  - Notes: `Note over A`, `Note over A,B`, `Note left of A` and
    `Note right of A`, with `<br>` line breaks.
- **Class diagrams:** the `Class : member` shorthand.

Falls back to the raw source:

- the diagram is wider than the space available (after any quote or list
  indent);
- the source is larger than 64 KiB or 2000 lines;
- figurehead fails or panics. The panic is contained silently and the
  terminal is not affected;
- a flowchart statement can't be read, or a node is missing from the output
  (for example `A <--> B`, or ids figurehead rejects such as `API-GW` in
  flowcharts);
- a sequence diagram loses a participant or a message.

Known limitations:

- Labels containing CJK or emoji make figurehead's flowchart, class and
  participant boxes a little too wide or misaligned. Notes, self-messages and
  arrow-flow boxes are drawn by mdless-rs and stay aligned.
- figurehead may shorten edge labels in `LR` flowcharts, overlap labels on
  edges that converge on one node, and route back-edges awkwardly.
- Sequence diagrams with `loop`/`alt`/`opt`/`par`/`critical`/`break`/`rect`/`box`
  blocks or `autonumber` are shown as code (figurehead would drop them);
  `activate`/`deactivate` are ignored.
- Class and state diagrams and git graphs are not checked for content that
  figurehead silently drops.
- Labels with nested brackets inside quotes (`A["f(x)"]`) are not supported.
- Rendering is synchronous and repeats on every resize.

### Arrow-flow

A **fenced** code block without a language tag that looks like a step list is
drawn as a vertical chain of boxes (indented code blocks always stay code). It
needs a title (lines before the first arrow are joined into it) followed by at
least three lines that start with an arrow (`→`, `->`, `=>`, `==>` or `-->`).
After the first arrow, any other line must be a continuation, indented deeper
than the arrow line above it. Step lines must not contain `{`, `}` or `;`. A
title that looks like code or a prompt (a spaced ` :: ` as in `name :: Type`,
or a first word such as `$`, `#`, `irb>`, `>>`) is left alone, so irb
transcripts and type signatures stay code; `Auth::login flow` is fine:

````markdown
```
Login flow
    → getIdToken()
    → Bearer token in headers
    → API call
```
````

```text
┌─────────────────────────┐
│ Login flow              │
└────────────┬────────────┘
             │
             ▼
┌─────────────────────────┐
│ getIdToken()            │
└────────────┬────────────┘
             ...
```

See [`samples/mermaid.md`](samples/mermaid.md) for more examples.

## Installation

Prebuilt Linux binaries (x86_64, aarch64, built with diagram support) are on
the [releases page](https://github.com/paul-klima/mdless-rs/releases/latest).

mdless-rs is not published on crates.io. To build it from source with diagram
support (recommended):

```sh
cargo install --git https://github.com/paul-klima/mdless-rs --features ascii
```

Or build locally:

```sh
make build          # release build with --features ascii, copied to dist/mdless-rs
# or
cargo build --release --features ascii
cp target/release/mdless-rs /usr/local/bin/
```

Requires Rust 1.88 or newer.

## Usage

```sh
mdless-rs <file.md>
cat file.md | mdless-rs
mdless-rs --theme light notes.md
mdless-rs --list-themes # list the themes (with a sample in each theme's colours)
mdless-rs --info        # show detected terminal info, theme and compiled features, then exit
```

When stdout is not a terminal (e.g. `mdless-rs file.md | head`), the document
is rendered once and printed without the pager (with the frontmatter expanded).

A directory opens its `index.md` (else `README.md`): `mdless-rs samples/okf`.

### OKF bundles

An [OKF](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md)
bundle is a directory of markdown files with YAML frontmatter whose root
`index.md` declares `okf_version`. mdless-rs reads OKF v0.1, v0.2 and v0.3:

- The collapsed frontmatter line shows `type · title`, `OKF vX.Y` for a bundle
  root, and badges: `[draft]`, `[deprecated] → <superseded_by>`, an unknown
  `status`, `[stale: check again]` (or `[stale_after malformed]`) and the trust
  tier (`unverified`, `machine-confirmed`, `human-reviewed`). Only
  verifications at or after `generated.at` count (v0.1: `timestamp`).
- Links follow the v0.3 rules: `/path` from the bundle root, anything else from
  the file's directory, `#fragment` jumps to a heading. Links that leave the
  bundle root (also through `..` or symlinks) are not followed. Broken links
  only show a message. Outside a bundle every local markdown link can be
  followed.
- Path fields in the expanded frontmatter (`superseded_by`, `resource`,
  `sources[].resource`, `computation`) are links too.
- The status bar shows the document as `<bundle>:/path` and the depth of the
  back stack (`‹2`).

Try it with the sample bundle: `mdless-rs samples/okf`.

## Themes

| Theme | Description |
|-------|-------------|
| `auto` (default) | Asks the terminal for its background and foreground (OSC 11/10, up to 400 ms, when stdout is a terminal — stdin may be piped; late answers are ignored) and derives the palette from them. If the terminal does not answer: `COLORFGBG`, then dark. On a 16-colour terminal: `ansi`. |
| `dark` | Calm palette for dark backgrounds |
| `light` | Calm palette for light backgrounds |
| `ansi` | Only the 16 ANSI colours, so it follows your terminal's own colour scheme |
| `mono` | No colours: bold, italic, dim, underline, reverse. Used when `NO_COLOR` is set |
| `classic` | The colourful palette of mdless-rs 1.x |

Choose with `--theme <name>` or `MDLESS_THEME=<name>` (the flag wins).
`mdless-rs --list-themes` shows a sample of each.

The `dark` and `light` palettes (and `auto`) share one design: headings H1/H2
in a blue accent, H3 bold, H4–H6 progressively quieter; body text in the
terminal's own colour; bullets, rules, quote bars and table borders in a faint
grey; inline code and code panels on a slightly tinted background. Every
coloured role has at least 4.5:1 contrast against the background.

Diagrams use their own calm roles in every theme: quiet borders and lines,
node text in the text colour, the accent only on arrowheads, muted labels and
warm notes. `ansi` uses grey, blue and yellow from the terminal's palette,
`mono` uses bold, italic and dim, and `classic` keeps the cyan diagrams of
1.x.

Terminal features are detected conservatively from the environment:

- **Colour depth**: truecolor if `COLORTERM` is `truecolor`/`24bit` or the
  terminal is a known modern one, 256 colours if `TERM` contains `256color`
  (colours are mapped to the nearest xterm-256 entry), else 16 (`ansi` theme).
- **Hyperlinks (OSC 8) and dotted, coloured link underlines**: only in
  kitty, Ghostty, WezTerm, iTerm2, foot, Alacritty, VTE ≥ 0.50 (GNOME
  Terminal, …) and Windows Terminal, and never inside tmux or screen (they
  drop these sequences by default).
- Every frame is drawn inside synchronized output (`CSI ? 2026`), which
  avoids tearing and is ignored by terminals that don't know it.

`mdless-rs --info` shows what was detected.

## Key Bindings

<!-- KEYS-TABLE -->
Most motion keys accept a count prefix, like `less`/vi: `5j`, `3n`, `2]`, and `50g` jumps to line 50.

| Key | Action |
|-----|--------|
| j / Down / Ctrl+E / Ctrl+N | Scroll down one line (Enter too, unless a link is selected) |
| k / Up / Ctrl+Y / Ctrl+P | Scroll up one line |
| d / Ctrl+D | Half page down |
| u / Ctrl+U | Half page up |
| f / Space / PgDn / Ctrl+F | Page down |
| b / PgUp / Ctrl+B | Page up |
| g / Home | Go to top (`Ng`: go to line N) |
| G / End | Go to bottom (`NG`: go to line N) |
| ] / [ | Next / previous heading |
| / | Start search (empty Enter repeats the last search) |
| n / N | Next / previous match, starting from the visible screen |
| Tab / Shift+Tab | Select the next / previous link (its target shows in the status bar) |
| Enter | Follow the selected link |
| Backspace | Back to the previous document (and its scroll position) |
| m | Collapse / expand the frontmatter |
| i | Show / hide the hidden-character markers |
| Esc | Clear search highlighting and link selection / close help |
| h / ? / H | Toggle help (j/k scroll it; Esc or q closes it) |
| Ctrl+L | Redraw the screen |
| Ctrl+Z | Suspend (resume with `fg`) |
| q / Ctrl+C | Quit |

In the search prompt: Ctrl+U clears the query, Ctrl+W deletes a word, and Backspace on an empty prompt or Esc/Ctrl+C cancels.
Search is **literal** (not a regex) and **smart-case**: it ignores case unless the query contains an uppercase letter.

## Environment Variables

- `MDLESS_THEME` - Theme to use when `--theme` is not given (`auto`, `dark`, `light`, `ansi`, `mono`, `classic`). An unknown value prints a warning and `auto` is used.
- `NO_COLOR` - When set to a non-empty value, disables colors (the `mono` theme). The status bar and search matches then use reverse video.
- `COLORFGBG` - Used by `auto` as a light/dark hint when the terminal does not report its colours.
- `COLUMNS` - Overrides the output width when output is piped (clamped to 20–1000). Piped output is plain text without escape codes.

## Development

```sh
make ci        # the quality gate: fmt check, clippy --all-targets and tests for both feature sets, MSRV check
make msrv      # cargo check with the rust-version toolchain (skipped if it is not installed)
make test      # cargo test, with and without --features ascii
make lint      # clippy --all-targets -D warnings, with and without --features ascii
make release   # make ci, then make build
```

`make build` alone is a fast release build and runs no checks; `make ci` (also
run by GitHub Actions) is the gate. All cargo commands in the Makefile run
under `nice -n 10`; use `make NICE= <target>` to run at normal priority.

## Hidden characters

Some characters draw nothing but change the text: zero-width spaces, bidi
overrides that reorder what you see, soft hyphens, control codes, and Unicode
tag characters, which can carry invisible instructions that an AI agent reads
but a person does not see. mdless-rs shows each run of them as a marker, such
as `⟨ZWSP⟩`, `⟨RLO⟩`, `⟨U+2061⟩` or, for tag characters, the decoded text
`⟨hidden text: “…”⟩`. A document that contains hidden characters opens with a
warning in the status bar (`⚠ 4 hidden characters (i: hide markers)`).

`i` hides the markers, like turning off formatting marks in a word processor.
The characters themselves are still removed, never sent to the terminal, and
the status bar keeps a `⚠4` indicator while the markers are hidden. Piped
output always shows the markers. Hidden characters in frontmatter, link URLs
and `<template>`/`<script>`/`<style>` contents are counted even when they are
not displayed. In diagrams, hidden tag text is shown as `⟨hidden text ×N⟩`
without decoding it, so it cannot add diagram syntax.

Left alone, because they are legitimate: ZWJ/ZWNJ between two non-Latin
characters (emoji sequences such as 👩‍💻, Persian and Indic joiners); VS15/VS16
after an emoji or symbol (❤️, ©️) or in a keycap (1️⃣); VS1–VS14 after a
character with standardized variants; VS17–VS256 only after a CJK ideograph;
tag characters only in a real subdivision flag (🏴 + 2–6 lowercase letters or
digits + cancel tag); the CR of CRLF and a leading byte order mark (dropped
silently); TAB and LF.

## Security

Documents are untrusted input. Control, bidi, zero-width and tag characters
never reach the terminal (they are shown as markers, see
[Hidden characters](#hidden-characters)); OSC 8 hyperlinks only carry
`http`, `https`, `mailto`, `ftp` and `file` targets. A clickable link hides
its URL, except when the link text looks like an address (URL, domain or
e-mail) on a different host, even quoted or in brackets, or when any
recipient of a `mailto:` link is: then the real URL is shown next to it.
Targets with userinfo (`user@host`) or a non-ASCII or percent-encoded host are
never made clickable, and `Tab` shows the selected link's scheme and host
before anything else in the status bar (non-ASCII hosts as punycode, every
mailto recipient). Links are followed only
inside the document's OKF bundle (`..` and symlinks are resolved first); input
is capped at 100 MiB and Mermaid sources at 64 KiB / 2000 lines. Open security
work is tracked in the [backlog](docs/backlog.md).

## Contributing

Branching and releases follow git-flow, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
