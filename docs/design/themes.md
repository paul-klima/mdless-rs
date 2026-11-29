---
type: Design Spec
title: Themes and a calmer visual design
description: Semantic colour roles, the adaptive auto theme derived from the terminal's colours, the built-in themes and terminal capability detection.
tags: [theme, terminal]
timestamp: 2026-11-10
generated: { by: claude-opus, at: 2026-11-10 }
verified: { by: agent:spec-check, at: 2026-11-29 }
---

# Themes and a calmer visual design

**Status:** Implemented (WP7, T7.1–T7.7), released in v2.0.0 · 2026-11-10. Checked against the code on 2026-11-29.

> **Changes since v2.0.0.** The diagram part is replaced by [diagram colours](diagram-colors.md): `mermaid.rs` applies the theme's `DiagramStyles` itself, and the parser no longer remaps diagram colours. `muted` and `subtle` are mixed with a minimum contrast (`mix_with_contrast`: 4.5:1 and 1.8:1), not at a fixed ratio. `link_url` has its own 3:1 grey. A `link_selected` role was added for link navigation, and some roles are arrays now (`headings`, `alerts`). Code panels wrap long lines with `↪`, and `mono` uses reverse video for search matches and the status bar. The rationale, the capability matrix and the derivation still hold.

## Problem

The current palette (commit `e1b5101`) is loud, as both the user and review 07 found:
- every heading level has its own hue (cream, green, blue, purple, orange, grey);
- bullets are green, inline code orange, images purple, and the H1 rule is a heavy gold `━`;
- the syntax theme (`base16-ocean.dark`) is saturated;
- in total about ten competing hues and no single accent;
- everything is hard-coded truecolor RGB tuned for a dark background, so contrast on light terminals is 1.4:1;
- there is no 256-colour fallback and no way to choose a theme.

## Goals

1. A **calm default**: colour carries meaning (accent, code, alerts, search) and almost everything else is typography (bold, italic, brightness, spacing).
2. **Fits the user's terminal automatically**: dark or light, any colour scheme, no configuration.
3. **Uses modern terminal features where available** (Kitty, Ghostty, WezTerm, iTerm2, foot, VTE, Windows Terminal), with silent fallbacks everywhere else.
4. A **choice of themes**: `--theme`, `MDLESS_THEME`, `--list-themes`.

## Non-goals (for now)

- Config files and user-defined themes (the format can come later; built-in themes cover v2.0).
- The Kitty text-sizing protocol (OSC 66) for large H1 headings. It's only in kitty ≥ 0.40, and a scaled line takes several rows, which the pager's line model would need to handle. Noted as a future enhancement.
- Changing `mermaid.rs` (it has uncommitted user work). Diagram colours are remapped in the parser instead (see below).

## What terminals can do (capability matrix)

| Capability | Escape sequence | Kitty | Ghostty | WezTerm | iTerm2 | foot | VTE (GNOME) | Win Terminal | Alacritty | tmux |
|---|---|---|---|---|---|---|---|---|---|---|
| Truecolor | `38;2;r;g;b` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | if outer terminal supports it (`Tc`/`RGB`) |
| Report bg/fg colour | OSC 10/11 `?` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ (1.19+) | ✓ | ✓ (answers itself) |
| Hyperlinks | OSC 8 | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ (0.11+) | only with `hyperlinks` feature, so off by default |
| Styled underline (curly, dotted, dashed) | `4:3` / `4:4` / `4:5` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | passes through with `usstyle`, so off by default |
| Underline colour | `58:2::r:g:b` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | as above |
| Synchronized output | `CSI ? 2026 h/l` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ (0.68+?) | ✓ | ✓ | ✓ (3.4+); harmless when unknown |
| Italic | `3` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

Detection is conservative. A feature is enabled only for terminals identified by `TERM`, `TERM_PROGRAM`, `KITTY_WINDOW_ID`, `GHOSTTY_RESOURCES_DIR`, `WEZTERM_PANE`, `VTE_VERSION` (≥ 5000), `WT_SESSION`, or `TERM` containing `foot`/`alacritty`. Inside tmux or screen (`TMUX` or `STY` set, or `TERM` starting with `screen`/`tmux`), hyperlinks and styled underlines are off. Synchronized output is always sent, because terminals that don't know it ignore it.

Colour depth:
- truecolor if `COLORTERM` is `truecolor`/`24bit` or the terminal is a known modern one;
- else 256 colours if `TERM` contains `256color`;
- else 16 colours.

`NO_COLOR` (non-empty) forces the `mono` theme.

## Themes

| Name | Description |
|---|---|
| `auto` (default) | Adaptive. Asks the terminal for its background and foreground (OSC 11/10, up to 400 ms, when stdout is a TTY — stdin may be piped; since 2.1.1) and **derives** the palette from them. If the terminal doesn't answer: `COLORFGBG`, then assume dark → `dark`. If the terminal has only 16 colours → `ansi`. |
| `dark` | Fixed calm palette for dark backgrounds |
| `light` | Fixed calm palette for light backgrounds |
| `ansi` | Uses only the 16 named ANSI colours plus attributes, so it follows the terminal's own palette (e.g. a user's Catppuccin or Solarized setup) |
| `mono` | No colours, attributes only (bold, italic, underline, reverse). Used for `NO_COLOR` |
| `classic` | The 1.x palette (`e1b5101`), for users who liked it |

### Semantic roles (the `Theme` struct)

The renderer never uses colours directly, only roles:

`text` (None = terminal fg), `muted`, `subtle`, `accent`, `code_fg`, `code_bg` (panel), `inline_code_bg`, `h1`…`h6`, `rule`, `quote_bar`, `quote_text`, `bullet`, `task_done`, `task_open`, `link`, `link_url`, `image`, `footnote`, `meta_key`, `meta_value`, `table_border`, `table_header`, `html`, `kbd`, `mark`, `hidden` (markers for hidden characters, drawn on `inline_code_bg`; since 2.2.0), `alert_note`, `alert_tip`, `alert_important`, `alert_warning`, `alert_caution`, `search_match`, `search_current`, `status_bar`, `status_dim`, `help_key`, `help_text`, `diagram` (see the diagram colours spec), plus a `syntax` setting (the syntect theme name and a mute factor).

### Typography (all themes share the structure)

- **H1**: bold, accent; followed by a thin `─` rule in `rule` colour, as wide as the text column (not a heavy gold `━`).
- **H2**: bold, accent; no rule.
- **H3**: bold, `text`.
- **H4**: bold, `muted`.
- **H5**: italic, `muted`.
- **H6**: italic, `subtle`.
- Body text uses the terminal fg. *Emphasis* is italic; **strong** is bold. Neither gets a colour.
- Bullets, rules, quote bars and table borders use `subtle`; they are structure, not content.
- Blockquote text uses `quote_text` (= muted), with an italic-free gutter `▏`.
- Inline code uses `code_fg` on `inline_code_bg`, with a one-space pad when a background is available.
- **Code blocks** are drawn as a panel: `code_bg` fills the whole block width, with 1 column of padding and no coloured gutter, and a language label in `subtle` on the top-right of the first line. Without a panel background (16 colours or mono), the current `▎` gutter is used in `subtle`.
- **Links**: `link` colour (= accent). The underline is dotted in `subtle` where styled underlines are supported, otherwise plain underline. Where OSC 8 is supported, the text is clickable and the `(url)` suffix is **hidden**, unless the link text claims a different host (since 2.2.0, see the README's Security section); otherwise the URL is shown in `link_url` (= subtle).
- Tasks: `☐`/`☑`-style markers. Done items are `muted` with the marker in `accent`.
- Search: `search_match` is a soft tinted background; `search_current` is a strong accent background with the background colour as fg.
- Status bar: `status_bar` is a subtle panel (bg = slightly off the background, fg = muted, file name in text colour). No bright bar.

### Adaptive derivation (`auto` with a known bg and fg)

Let `mix(a, b, t)` be linear interpolation in sRGB, and `L` the relative luminance (WCAG). Dark mode is `L(fg) > L(bg)`: the terminal's text is lighter than its background; when the two are about equal, `L(bg) < 0.179` (since 2.2.0; before it was `L(bg) < 0.5`, which made code unreadable on mid-grey backgrounds with dark text).

- `muted = mix(bg, fg, 0.62)`, `subtle = mix(bg, fg, 0.30)`, `rule = mix(bg, fg, 0.20)`
- `code_bg = mix(bg, fg, 0.06)` (dark) / `0.045` (light); `inline_code_bg = mix(bg, fg, 0.10)`
- `status bg = mix(bg, fg, 0.08)`
- `accent`: hue 212°, saturation 0.38. Lightness is searched so that the contrast against bg is ≥ 4.5:1 and as close to 5:1 as possible.
- `code_fg`: hue 35° (warm sand), saturation 0.35, same contrast rule, readable on both `bg` and `inline_code_bg`.
- The status bar's muted and subtle tones are mixed from the status bar background, not the page.
- Alerts: note = accent, tip hue 145°, important hue 270°, warning hue 40°, caution hue 0°; all at saturation 0.35 with the contrast rule.
- `search_match bg = mix(bg, code_fg, 0.28)`, `search_current bg = code_fg` with fg = bg; a match switches to black or white text when the text colour would lose contrast on it.
- `hidden`: hue 15°, saturation 0.45, readable (≥ 4.5:1) on `bg`, `inline_code_bg` and `code_bg`, and still ≥ 4.5:1 and distinct from `code_fg` and the text colour after 256-colour quantization.
- Syntax tokens are mixed toward the text colour as before, then pulled further until each reaches 3:1 against the code panel.

The fixed `dark`/`light` palettes are the same derivation applied to a reference bg/fg: dark `#1c1e22`/`#d4d7dc`, light `#fafafa`/`#2a2d33`.

### Colour depth fallback

All colours are stored as RGB. When writing:
- **256 colours:** the nearest xterm-256 index (6×6×6 cube or greyscale ramp, chosen by distance).
- **16 colours:** the theme switches to `ansi` instead of converting.

### Syntax highlighting

syntect themes are fixed palettes. To keep them calm:
- dark → `base16-ocean.dark`, light → `InspiredGitHub`;
- every token colour is muted toward the text fg: `mix(token, fg, mute)` with `mute = 0.35` (`classic`: 0);
- background colours from syntect are ignored; the panel bg is used;
- `ansi` maps each token to the nearest of the 6 ANSI hues (red, green, yellow, blue, magenta, cyan) by hue angle; `mono` uses no colour, only italic for comments.

### Diagrams

> **Superseded** by [diagram colours](diagram-colors.md): the remap of `DarkGrey`/`Cyan` to `diagram_line`/`diagram_text` was replaced by per-theme `DiagramStyles` passed to the renderers, plus a cell classifier.

## Selection and CLI

- `--theme <name>` (`auto|dark|light|ansi|mono|classic`), env `MDLESS_THEME`; the CLI flag wins.
- `--list-themes` prints the names and a one-line description, each with a small sample when stdout is a TTY.
- `--info` additionally reports: detected colour depth, bg/fg from OSC 11/10 (or "no answer"), resolved theme, hyperlinks, styled underlines.
- Piped output stays plain text, as today.

## Architecture

- `src/theme.rs`: `Theme` (roles), the built-in themes, adaptive derivation, colour maths (mix, luminance, contrast, HSL), and the 256-colour quantizer. A process-wide `OnceLock<Theme>` is set once at startup; `theme::current()` returns a default `dark` when it isn't set (tests).
- `src/termcaps.rs`: `Caps { depth, hyperlinks, styled_underline, sync_output, bg, fg }` detection (env-based, plus the OSC query via the `terminal-colorsaurus` crate with a timeout).
- `style.rs`: `SpanStyle` gets `underline_style: UnderlineStyle` (Plain/Dotted/Curly) and `underline_color: Option<Color>`. `StyledSpan` gets `link: Option<Arc<str>>` for OSC 8. `to_content_style` applies the colour depth.
- `pager.rs`: wraps each frame in synchronized-output mode; emits OSC 8 open/close around linked spans (never cut mid-sequence when clipping); search highlight, status bar and help colours come from the theme.
- `parser.rs`, `table.rs`, `help.rs`, `highlight.rs`: replace every hard-coded colour with theme roles.

## Testing

- Unit tests for the colour maths (mix, luminance, contrast ≥ 4.5 for every derived accent on both reference backgrounds and on extreme ones: black, white, mid-grey).
- Every built-in theme: no foreground role (except `subtle`, `rule` and borders) below 4.5:1 contrast against its reference bg; `subtle` ≥ 1.8:1.
- 256-colour quantizer round-trips the cube colours exactly.
- Parser snapshots: no `Color::Rgb` literal remains outside `theme.rs` (checked by a grep-style test or code review).
- Capability detection: a table-driven test over env-var sets (kitty, ghostty, tmux, xterm-256color, linux console, NO_COLOR).
- Manual: real Kitty/Ghostty runs are the user's job. In the sandbox, a pty harness checks that the escape sequences are emitted correctly and that 2026/OSC 8 are not sent when unsupported.
