# mdless

A terminal markdown pager with syntax highlighting.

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

## Installation

```sh
cargo build --release
```

Or using Docker (outputs to `dist/mdless`):

```sh
make build
```

## Usage

```sh
mdless <file.md>
cat file.md | mdless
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

## License

MIT
