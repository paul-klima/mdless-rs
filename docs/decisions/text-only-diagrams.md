---
type: Decision
title: Diagrams are rendered as text, not images
description: Mermaid and arrow-flow diagrams are drawn with Unicode box characters behind the optional ascii feature; terminal image rendering was tried and removed.
tags: [diagrams]
timestamp: 2026-03-23
verified: { by: agent:spec-check, at: 2026-11-29 }
---

# Decision

Diagrams are drawn as Unicode box-drawing text via the
[`figurehead`](https://crates.io/crates/figurehead) crate, behind the optional
`ascii` cargo feature (see the README's "Mermaid support" section for the
supported syntax). mdless-rs does not render diagrams or markdown images as
pixels; an image shows as a `[img: alt]` placeholder with its URL.

# Why

Image output (Kitty graphics, iTerm2 inline images, sixel, with mermaid
rendered to PNG) was built in March 2026 and removed a few days later. It did
not work well across terminals, did not look good next to the text, scrolled
badly inside a pager, and added heavy dependencies (an image stack and a
mermaid-to-PNG renderer). Text output works in every terminal, inside tmux and
over ssh, can be searched and selected, and needs no protocol detection.

# Consequences

- Diagram quality depends on figurehead. Content that figurehead silently drops
  is detected for flowcharts and sequence diagrams and falls back to the raw
  code block; class, state and git diagrams are not checked yet (see the
  [backlog](../backlog.md)).
- Diagram colours come from the theme's diagram roles, see
  [diagram colours](../design/diagram-colors.md).
- `--info` reports terminal colours and hyperlink support; it no longer detects
  graphics protocols.

# Citations

[1] Removal of the graphics feature: commit `1dff698` (design spec
`2026-03-23-remove-graphics-fix-classdiagram-design.md`, deleted from `docs/`
on 2026-11-29, still in git history).
