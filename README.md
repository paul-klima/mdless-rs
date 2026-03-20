# mdless-rs

A terminal markdown pager with syntax highlighting, written in Rust.

## AI Disclosure

> This project was built entirely with AI assistance. All code, documentation, tests, security audits, and code reviews were generated using AI tools. Human oversight was applied throughout.

## Features

- Syntax-highlighted code blocks (via syntect)
- Search with match highlighting
- Word wrap with proper Unicode support
- Tables with box-drawing borders
- Blockquote rendering with gutters
- Footnote support
- Task list checkboxes
- Link URLs displayed inline
- `NO_COLOR` environment variable support
- Diagram rendering (ASCII art and inline images, via optional features)

## Feature Flags

mdless-rs supports two optional feature flags for extended rendering capabilities:

- **`ascii`** — Enables rendering of diagrams (e.g. Mermaid) as ASCII art using a text-based backend. Works in any terminal. No additional system dependencies required.
- **`graphics`** — Enables inline image rendering for both diagrams and Markdown image references (`![alt](path)`). Requires a terminal that supports the Kitty graphics protocol or iTerm2 inline image protocol. Supported image formats: PNG, JPEG, GIF (first frame only), BMP, WebP. Only local file paths are supported; network URLs are not fetched.

The two features are independent and can be combined. When both are enabled, `graphics` takes precedence for terminals that support it and `ascii` is used as a fallback.

## Terminal Compatibility

| Terminal | Protocol | Image Support |
|----------|----------|---------------|
| Kitty | Kitty graphics | Full inline images |
| iTerm2 | iTerm2 inline | Full inline images |
| WezTerm | Kitty/iTerm2 | Full inline images |
| Any terminal | Text | Diagrams as ASCII art |

## Installation

Build from source with full features (recommended):

```bash
# Full features (recommended)
cargo install mdless-rs --features ascii,graphics

# Lightweight (text-only diagrams)
cargo install mdless-rs --features ascii

# Minimal (no diagram support)
cargo install mdless-rs
```

Or build locally:

```sh
cargo build --release
cp target/release/mdless-rs /usr/local/bin/
```

Or using Docker (outputs to `dist/mdless-rs`):

```sh
make build
```

## Usage

```sh
mdless-rs <file.md>
cat file.md | mdless-rs
```

## Key Bindings

| Key | Action |
|-----|--------|
| j / Down / Enter | Scroll down one line |
| k / Up | Scroll up one line |
| d / Ctrl+D | Half page down |
| u / Ctrl+U | Half page up |
| f / Space / PgDn | Page down |
| b / PgUp | Page up |
| g / Home | Go to top |
| G / End | Go to bottom |
| / | Start search |
| n | Next match |
| N | Previous match |
| Esc | Cancel search |
| h | Toggle help |
| q | Quit |

## Environment Variables

- `NO_COLOR` - When set, disables all color output.
- `COLUMNS` - Used as terminal width when output is piped.

## Security

See [SECURITY_AUDIT.md](SECURITY_AUDIT.md) for a full security audit report.

## License

MIT - see [LICENSE](LICENSE).
