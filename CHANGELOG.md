# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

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

- Color palette overhauled with custom RGB values for headings, code, quotes,
  links and the status bar.
- Release profile uses `opt-level = 3` instead of `"z"` (rendering 1.6–2.5×
  faster, binary about 0.8 MB larger).
- The Makefile runs `cargo` directly instead of Docker, and every cargo call
  runs under `nice -n 10` (override with `make NICE= ...`). `make build` no
  longer runs the checks; `make ci` is the gate.
- `make lint` now lints all targets (including tests) for both feature sets.
- README and CLAUDE.md rewritten to match the current feature set.

### Removed

- Kitty/iTerm2 inline graphics support and the `graphics` feature (added and
  removed again during development, never released; see `aab15b8`). Images
  are shown as their alt text.

### Fixed (review follow-up)

<!-- Filled in as the 2026-11-10 review tasks (docs/review/TASKS.md) are merged. -->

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
