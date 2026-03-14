# Changelog

All notable changes to this project will be documented in this file.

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
