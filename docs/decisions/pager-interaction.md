---
type: Decision
title: Pager interaction constraints
description: Deliberate choices in how the pager behaves (no mouse capture, less/vi keys, literal smart-case search, keys from the terminal when stdin is piped) that changes must keep.
tags: [pager, ux]
timestamp: 2026-11-29
verified: { by: agent:review-check, at: 2026-11-29 }
---

# Constraints

These behaviours were confirmed as right by the 2026-11-10 UX review and should
survive refactoring:

- **No mouse capture.** The pager never enables mouse reporting, so the
  terminal's own text selection and copy keep working. Mouse-wheel scrolling
  therefore depends on the terminal (many translate the wheel into arrow keys
  on the alternate screen).
- **less/vi keys.** Navigation follows `less` and vi (`j`/`k`, `g`/`G`,
  Ctrl-F/B/D/U, counts such as `50g`), so muscle memory transfers. New keys
  must not shadow these.
- **`q` closes an overlay first.** While the help overlay is open, `q`, `h`
  and Esc close it instead of quitting; the overlay swallows every other key.
- **Search is literal and smart-case**, not a regex: the query is escaped,
  and it is case-insensitive unless it contains an uppercase letter.
- **Keys come from the terminal.** When the document arrives on stdin
  (`cat x.md | mdless-rs`), crossterm reads keys from `/dev/tty`, so piping
  works like `less`.
- **Piped output is plain.** When stdout is not a terminal, the document is
  printed with the `mono` theme and no escape codes, so `mdless-rs x.md | grep`
  works.
- **The terminal is always restored**: by a drop guard, a panic hook, and on
  SIGTERM/SIGHUP/SIGINT; Ctrl-Z suspends and resumes cleanly.

# Where it lives

`src/pager.rs` (terminal setup, event loop), `src/input.rs` (key map),
`src/search.rs` (literal smart-case search), `src/help.rs` (overlay). The key
list is kept by hand in `help.rs`, `input.rs`, `cli.rs` (`AFTER_HELP`) and the
README; see the [backlog](../backlog.md).
