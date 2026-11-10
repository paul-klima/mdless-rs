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
- Syntax-highlighted code blocks (via syntect)
- Search with match highlighting (literal, smart-case), heading navigation with `[` / `]`
- Word wrap with proper Unicode support
- Tables with box-drawing borders
- Blockquote rendering with gutters
- Footnote support
- Task list checkboxes
- Link URLs displayed inline
- `NO_COLOR` environment variable support

## Diagrams

Diagram rendering is behind the optional **`ascii`** Cargo feature. It adds no
system dependencies. Without it, diagram blocks are shown as ordinary code
blocks.

```sh
cargo install mdless-rs --features ascii   # with diagram rendering (recommended)
cargo install mdless-rs                    # minimal, no diagram rendering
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
- Sequence `loop`/`alt`/`opt`/`par`/`rect` blocks, `activate` and
  `autonumber` are ignored (their messages are still drawn). Notes use the
  diagram colours, not a separate note colour.
- Class and state diagrams and git graphs are not checked for content that
  figurehead silently drops.
- Labels with nested brackets inside quotes (`A["f(x)"]`) are not supported.
- Rendering is synchronous and repeats on every resize.

### Arrow-flow

An **untagged** fenced code block that looks like a step list is drawn as a
vertical chain of boxes. It needs a title line followed by at least three
lines that start with an arrow (`→`, `->`, `=>`, `==>` or `-->`), and the
arrow lines must not contain `{`, `}` or `;` (so ordinary code is left alone):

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

From source with diagram support (recommended):

```sh
cargo install mdless-rs --features ascii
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
mdless-rs --info        # show detected terminal info and compiled features, then exit
```

When stdout is not a terminal (e.g. `mdless-rs file.md | head`), the document
is rendered once and printed without the pager.

## Key Bindings

<!-- KEYS-TABLE -->
Most motion keys accept a count prefix, like `less`/vi: `5j`, `3n`, `2]`, and `50g` jumps to line 50.

| Key | Action |
|-----|--------|
| j / Down / Enter / Ctrl+E / Ctrl+N | Scroll down one line |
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
| Esc | Clear search highlighting / close help |
| h / ? / H | Toggle help (j/k scroll it; Esc or q closes it) |
| Ctrl+L | Redraw the screen |
| Ctrl+Z | Suspend (resume with `fg`) |
| q / Ctrl+C | Quit |

In the search prompt: Ctrl+U clears the query, Ctrl+W deletes a word, and Backspace on an empty prompt or Esc/Ctrl+C cancels.
Search is **literal** (not a regex) and **smart-case**: it ignores case unless the query contains an uppercase letter.

## Environment Variables

- `NO_COLOR` - When set to a non-empty value, disables colors. The status bar and search matches then use reverse video.
- `COLUMNS` - Overrides the output width when output is piped (clamped to 20–1000). Piped output is plain text without escape codes.

## Development

```sh
make ci        # the quality gate: fmt check, clippy --all-targets and tests for both feature sets
make test      # cargo test, with and without --features ascii
make lint      # clippy --all-targets -D warnings, with and without --features ascii
make release   # make ci, then make build
```

`make build` alone is a fast release build and runs no checks; `make ci` (also
run by GitHub Actions) is the gate. All cargo commands in the Makefile run
under `nice -n 10`; use `make NICE= <target>` to run at normal priority.

## Security

See [SECURITY_AUDIT.md](SECURITY_AUDIT.md) for a full security audit report.

## License

MIT - see [LICENSE](LICENSE).
