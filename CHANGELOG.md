# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.2.4] - 2026-12-15

### Changed
- Dependencies and GitHub Actions updated (signal-hook stays on 0.3 until crossterm moves to 0.4).

## [2.2.3] - 2026-12-15

### Security
- pulldown-cmark 0.13.6: fixes RUSTSEC-2026-0414 and RUSTSEC-2026-0433.
- serde_json 1.0.157: fixes RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659.

### Fixed
- Clean build with clippy 1.100 (`assert_is_empty`, `byte_char_slices`).

## [2.2.2] - 2026-12-15

### Added
- Releases ship a CycloneDX SBOM (`*.cdx.json`) and a build provenance
  attestation for every asset (`gh attestation verify <file> --repo paul-klima/mdless-rs`).
- `cargo audit` gates CI and runs weekly; Dependabot keeps dependencies and
  GitHub Actions up to date.
- `SECURITY.md` with private vulnerability reporting.

## [2.2.1] - 2026-12-15

### Added
- Prebuilt Linux binaries (x86_64, aarch64, with diagram support) on GitHub releases.

### Changed
- Licensed under MIT OR Apache-2.0 (was MIT).
- The repository moved to https://github.com/paul-klima/mdless-rs.

## [2.2.0] - 2026-11-29

### Added

- Hidden characters are shown as visible markers (`⟨ZWSP⟩`, `⟨RLO⟩`,
  `⟨U+2061⟩`; tag characters decoded as `⟨hidden text: “…”⟩`), a document
  that contains them opens with a warning, and `i` hides or shows the
  markers. One shared character list (`src/sanitize.rs`) replaces the two
  diverging ones and now also covers tag characters, U+2060–206F, the soft
  hyphen and others; a last filter at the output never writes a control
  character from a document. Legitimate uses stay untouched (emoji sequences,
  keycaps, real subdivision flags, standardized and ideographic variation
  selectors after a fitting base, joiners in scripts that need them, a
  leading byte order mark). Hidden characters in frontmatter, link URLs and
  `<template>`/`<script>`/`<style>` contents are counted even when not shown;
  in diagrams, hidden tag text is shown as `⟨hidden text ×N⟩` and never
  becomes diagram syntax. Overlong grapheme clusters (over 64 bytes, e.g.
  endless ZWJ chains) are drawn as `�`.

### Changed

- The `auto` theme decides between dark and light from the terminal's own
  text colour instead of a fixed background threshold, so code stays readable
  on mid-grey backgrounds with dark text (contrast was 1.1–1.6:1). Syntax
  tokens get a 3:1 contrast floor against the code panel, and every theme
  role is checked against the background it is drawn on (inline code, status
  bar, search matches).
- Clickable links (OSC 8) show their real URL when the link text looks like
  a URL, domain or e-mail address on a different host
  (`[https://bank.example](https://evil.example)`), also when the address is
  quoted or bracketed, an IP literal, or one of several mailto recipients.
  Targets with userinfo or a non-ASCII or percent-encoded host are no longer
  clickable, and the `Tab` message shows the target's scheme and host before
  anything else in the status bar (non-ASCII hosts as punycode, userinfo and
  invalid hosts flagged, every mailto recipient listed).
- `--info` names the real reason when the terminal's colours were not asked
  (NO_COLOR, 16 colours, no terminal) and shows whether `auto` resolved to
  dark or light; `--list-themes` always asks the terminal.
- CI also runs on `develop` and release branches, including the MSRV job,
  plus a report-only `cargo audit` job; `make msrv` (part of `make ci`) checks
  the minimum Rust version when that toolchain is installed.
- The help overlay's keys are tested against the key bindings and `--help`.
- Only a metadata block at the very start of a document is frontmatter; a
  later `---` block is shown as YAML code.
- Much lower memory for very large paragraphs (`yes | mdless-rs`: 4.7 GB →
  1.1 GB per 20 MB of input) and for code panels in wide terminals: paragraphs
  are wrapped in one pass and code-panel padding is drawn, not stored.
- Changing only the terminal's height no longer re-renders the document.
- The back stack keeps file paths instead of whole documents; a file is read
  again on `Backspace` (a vanished file, or one that now leads outside the
  bundle, is skipped with a message; a changed one is shown as it is now).

### Fixed

- A soft-wrapped line no longer ends in an underlined space after a link;
  inline code keeps its padding at a soft wrap.
- A search match inside an emoji sequence no longer splits it.
- Text no longer disappears at the right edge of wrapped lines with
  skin-tone or ZWJ emoji (👍🏽, 👩‍💻), and emoji are no longer cut in half.
  Code blocks with VS16 emoji (❤️, ✔️) wrap instead of running past the
  edge, the status bar fits file names with emoji, and arrow-flow boxes line
  up when steps contain emoji. All display widths are now measured one way,
  by grapheme cluster (`src/width.rs`).
- Footnote references and definitions whose labels differ only in case or
  spacing get the same number; a footnote definition nested in another one
  no longer leaks into the body.
- HTML blocks: `<pre>` keeps its line breaks and spaces, and the contents of
  `<style>`, `<script>` and `<template>` are no longer shown as text (a `<`
  inside a script no longer hides the rest of the block).
- Link following can no longer leave an OKF bundle whose `index.md` differs
  in small ways (trailing whitespace on the opening `---`, a byte order mark,
  control characters, frontmatter over 64 KiB): bundle roots are detected by
  the same rules used to display frontmatter, from at most the first 1 MiB of
  each ancestor `index.md`, and an `index.md` that exists but cannot be read
  counts as a root. A large ancestor `index.md` no longer delays opening a
  file (7.7 MB: 28 s), and large frontmatter renders in linear time.
- Relative links in a file opened through a symlink resolve from the
  symlink's target.
- The frontmatter summary shows numbers as written (`title: 007`,
  `okf_version: 1.0`).
- In the expanded frontmatter view, `superseded_by`, `resource` and
  `computation` links follow the parsed YAML value; comments, quotes and
  block scalars no longer break them.

## [2.1.1] - 2026-11-29

### Changed

- `docs/` is now an OKF v0.3 bundle: the themes and diagram-colours specs, two
  decision records and a backlog (`docs/backlog.md`, replacing
  `docs/review/TASKS.md`). Executed plans, obsolete specs, the 2026-11-10
  review reports and the v0.1 security audit were removed (they remain in git
  history).
- The `auto` theme also asks the terminal for its colours when the document
  is piped in (`cat x.md | mdless-rs`); only stdout must be a terminal. The
  query waits up to 400 ms (was 100 ms); replies that arrive later are
  ignored instead of being read as keys.
- Arrow-flow detection is stricter: only fenced blocks without a language
  qualify (indented code blocks stay code), lines after the first arrow must
  be arrows or indented continuations, and titles that look like code or a
  prompt (`name :: Type`, `irb>`, `$`) are excluded, so irb/pry transcripts
  and Haskell signatures stay code. Qualified names (`Auth::login flow`),
  `;` and continuation lines in titles still work.
- Sequence diagrams with `loop`/`alt`/`opt`/`par`/`critical`/`break`/`rect`/
  `box` blocks or `autonumber` are shown as code instead of silently losing
  those frames.
- Syntax highlighting is limited: a code line over 4 KiB and the rest of its
  block are shown plain, as is code past 128 KiB per document or past 300 ms
  of highlighting per render in the pager. Very large or minified code shows
  without colours instead of freezing the pager.
- Stacked tables cut headers wider than the screen with `…` and stop after
  100 000 lines with a "… N more rows" line.

### Fixed

- The language label of a code panel is stripped of control, bidi and
  zero-width characters, so a crafted fence info string can no longer send
  escape sequences to the terminal.
- `]`/`[` heading navigation reaches every heading level (H5 and H6 were
  skipped in most themes). The parser now records the heading lines, so the
  pager no longer parses the document a second time on every render.
- Mermaid preprocessing is linear again on malformed flowchart edges with
  long runs of `-`/`.`/`=` after a label (a 64 KB line took seconds).
- Ctrl-W in the search prompt no longer crashes after a multi-byte space
  (NBSP, U+3000).
- Closing the terminal window or losing the ssh connection ends the pager;
  before, it kept running at 100 % CPU. A SIGHUP while the terminal is still
  alive restores it before exiting.
- A FIFO or a symlink to `/dev/tty` named `index.md` in a parent directory
  (possible in a cloned repository) no longer hangs the pager; only regular
  files are read when looking for the bundle root and following links.
- A colour reply from a slow terminal (over ssh) no longer moves the view,
  opens the search prompt or swallows `q`. The filter is only active for a
  few seconds after an unanswered query, so real keys are never swallowed.
- Small hostile inputs can no longer freeze the pager or use gigabytes of
  memory: Mermaid `&` groups are expanded within the line and byte budget,
  diagrams wider than the screen are rejected before post-processing (a
  31 KB sequence diagram used 7 GB), HTML blocks with many `<` or `&` are
  processed in linear time (1.6 MB took 38 s), and the stacked table layout
  is bounded (336 KB of input produced 468 MB).
- classDiagram: a class with both a body and `X : member` lines is drawn
  once, and `name : Type` inside a body stays a member instead of becoming a
  class.

## [2.1.0] - 2026-11-27

### Added

- OKF (Open Knowledge Format) v0.1–v0.3 support. The frontmatter is
  collapsed to a summary line with type, title and badges for draft,
  deprecated (with a followable `superseded_by`), stale (`stale_after`) and
  the trust tier from current `verified` events; `m` expands it to every
  `key: value` line. Any other YAML frontmatter gets the same collapsible
  summary. Piped output shows it expanded.
- Following links between documents: `Tab` / `Shift+Tab` select a link,
  `Enter` opens a local markdown file (a directory opens its `index.md`),
  `Backspace` goes back to the previous document and scroll position, and
  `#fragment` jumps to the heading. Inside an OKF bundle links are only
  followed within the bundle root (OKF v0.3 §6); broken, external and
  outside links show a message. The status bar shows `<bundle>:/path` and
  the back-stack depth.
- A directory argument opens its `index.md` (else `README.md`).
- `samples/okf/`: a small OKF bundle with v0.1, v0.2 and v0.3 concepts.

### Changed

- `Enter` follows the selected link; without a visible selection it still
  scrolls one line.
- New dependency: `saphyr` (YAML 1.2) for reading frontmatter.

## [2.0.0] - 2026-11-12

### Added

- Themes: `auto` (default; derives a calm palette from the terminal's
  background and foreground, queried with OSC 11/10), `dark`, `light`, `ansi`
  (16 ANSI colours), `mono` (no colours) and `classic` (the 1.x palette).
  Selected with `--theme` or `MDLESS_THEME`; `--list-themes` shows a sample
  of each.
- Terminal capability detection: colour depth (truecolor, 256 with
  nearest-colour mapping, 16 → `ansi`), OSC 8 hyperlinks and dotted,
  coloured link underlines in known modern terminals (off inside tmux and
  screen). `--info` reports them together with the resolved theme.
- Clickable links (OSC 8): where supported, link text is a hyperlink and the
  `(url)` suffix is hidden.
- Code blocks are drawn as a full-width panel with a language label.
- Structured, calm diagram colours: Mermaid and arrow-flow output is
  classified cell by cell into borders, lines, arrowheads, node text, titles
  (participants, class names, the arrow-flow title), labels and notes, each
  with its own theme style. Borders and lines are quiet, node text uses the
  text colour, only arrowheads carry the accent, labels are muted italic and
  sequence notes are warm. Every built-in theme defines these roles
  (`classic` keeps the 1.x cyan diagrams).
- Mermaid diagrams rendered as Unicode box-drawing text via the `figurehead`
  crate, behind the optional `ascii` feature: flowcharts (`graph`/`flowchart`),
  sequence, class, state and git-graph diagrams. Unsupported or malformed
  diagrams fall back to a normal code block.
- Arrow-flow diagrams: untagged code blocks with a title and `→`/`->`/`=>`
  step lines are drawn as a vertical chain of boxes (`ascii` feature).
- Mermaid preprocessing: `<br/>` in sequence messages, `Note over` boxes,
  self-messages, classDiagram `Class : member` shorthand, and flowchart quoted
  labels, literal `\n` and `style`/`classDef` directives.
- `--info` flag: prints terminal environment, compiled features, terminal size
  and color status, then exits.
- `clippy.toml` (unwrap/expect/panic/print allowed in tests only), `make ci`
  and `make release` targets, and a GitHub Actions workflow running fmt,
  clippy `--all-targets` and tests for both feature sets, plus an MSRV job.
- `rust-version = "1.88"` in `Cargo.toml`.

### Changed

- Calmer default look: one accent colour for H1/H2 and links, typography for
  everything else, thin `─` H1 rule and no H2 rule, `▏` quote bar with muted
  quote text, ☐/☑ task markers, padded inline code on a tinted background,
  syntax colours muted toward the text colour (`InspiredGitHub` on light
  backgrounds). The previous colourful palette is available as `--theme
  classic`.
- Piped output now uses the `mono` layout (code-block gutter and back-ticked
  inline code, as before).
- Release profile uses `opt-level = 3` instead of `"z"` (rendering 1.6–2.5×
  faster, binary about 0.8 MB larger).
- The Makefile runs `cargo` directly instead of Docker, and every cargo call
  runs under `nice -n 10` (override with `make NICE= ...`). `make build` no
  longer runs the checks; `make ci` is the gate.
- `make lint` now lints all targets (including tests) for both feature sets.
- README and CLAUDE.md rewritten to match the current feature set.

### Removed

- Kitty/iTerm2 inline graphics support and the `graphics` feature (added and
  removed again during development, never released; see `1dff698`). Images
  are shown as their alt text.

### Fixed

Follow-up to the project review (the reports and `TASKS.md` were in `docs/review/`; removed after 2.1.0, see git history).

- Task-list checkboxes now appear on the correct item; nested lists are indented correctly, with a hanging indent and depth-dependent bullets.
- Syntax-highlighted comments no longer bleed into the next line; the syntect sets are loaded once per process.
- Long words, code lines (tabs expanded, ` ↪ ` continuation) and tables now always fit the terminal width; tables truncate with `…` (CJK-safe) and switch to a stacked layout when narrow.
- Hardened control-character sanitizing (DEL, C1, bidi, `\r`) for document text and file names; nesting depth is capped, so deeply nested input can no longer exhaust memory.
- YAML frontmatter (e.g. OKF) renders as metadata instead of a heading; GFM alerts, image placeholders, HTML text, `<br>`, footnote numbering and autolinks are fixed.
- Pager: the status bar and search prompt fit the width; lines are clipped; frames are buffered; resizes are coalesced; the terminal is restored on SIGTERM/SIGHUP/SIGINT and by a drop guard; Ctrl-Z suspends.
- New keys: Ctrl-F/B/E/Y, `?`/`H`, Esc, count prefixes (`50g`, `5j`), `[`/`]` heading navigation, Ctrl-L. Search is smart-case, with "not found" and "wrapped" messages.
- `NO_COLOR` uses reverse video for the status bar and matches; piped output is plain text; a broken pipe exits quietly; `-` reads stdin; invalid UTF-8 input is accepted lossily.

### Known issues

- `]`/`[` heading navigation skips H5 and H6 headings in the `auto`, `dark`,
  `light`, `ansi` and `mono` themes (they are italic, and headings are found
  by their bold text).
- The language label of a code panel is not stripped of control characters,
  so a crafted fence info string can send escape sequences to the terminal.
- Some malformed flowchart edges (long runs of `-`/`.` after a label) make
  Mermaid preprocessing quadratic: a 60 KB block can take seconds, and it is
  rendered again on every resize.

## [1.0.0] - 2026-03-14

### Added

- Interactive terminal pager with vi-like key bindings (j/k, g/G, d/u, f/b)
- Syntax-highlighted code blocks via syntect (base16-ocean.dark theme)
- Regex-based search with match highlighting and wraparound navigation
- Unicode-aware word wrapping with continuation indentation
- Table rendering with box-drawing borders and column alignment
- Nested blockquote rendering with colored gutters
- Footnote support with labeled references
- Task list checkboxes
- Heading styles with underline rules (h1-h6)
- Link and image URL display
- `NO_COLOR` environment variable support
- `COLUMNS` environment variable for piped output width
- Piped output mode (renders without pager when stdout is not a terminal)
- 100 MiB input size limit for security hardening
- Terminal escape sequence sanitization (prevents injection attacks)
- Panic hook for safe terminal state restoration
- Help overlay (press `h`)
