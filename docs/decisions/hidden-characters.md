---
type: Decision
title: Hidden characters are shown, not silently removed
description: Invisible and control characters in documents are rendered as visible markers with a warning, and a key hides the markers like a word processor's formatting marks.
tags: [security, ux]
timestamp: 2026-11-29
verified: { by: human:paul, at: 2026-11-29 }
---

# Decision

Characters that draw nothing but change the text are shown as compact markers
(`⟨ZWSP⟩`, `⟨RLO⟩`, `⟨U+2061⟩`), and runs of Unicode tag characters are decoded
(`⟨hidden text: “…”⟩`). A document that contains them opens with a warning in
the status bar. `i` hides the markers, like the "show formatting marks" toggle
of a word processor; the characters are still never written to the terminal,
and a `⚠N` indicator stays in the status bar. Markers are on by default and
piped output always shows them.

# Why

Until 2.1 the characters were stripped silently. That kept the terminal safe
but hid the fact that the document contained something invisible. mdless-rs is
also a viewer for [OKF](../index.md) knowledge bundles that agents read: tag
characters can smuggle instructions an LLM follows while a person reviewing the
file sees nothing. A reviewer must be able to see them, so stripping is not
enough. Bidi overrides (Trojan Source) and zero-width characters can also make
text look different from what it is.

# Consequences

- One classifier in `src/sanitize.rs` decides what is hidden; legitimate uses
  are left alone (ZWJ/ZWNJ inside emoji and in scripts that need them,
  variation selectors after a non-ASCII base or in keycaps, tag characters in
  subdivision flags, the CR of CRLF).
- One-line UI strings (status bar, file names, messages) still replace unsafe
  characters with `?` instead of markers.
- Open: HTML comments can hide text in the same way and are not shown yet (see
  the [backlog](../backlog.md)).
