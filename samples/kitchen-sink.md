# The Kitchen Sink

Everything in one file to stress-test `mdless-rs`.

## Inline Formatting Combos

Normal, **bold**, *italic*, ***bold italic***, ~~struck~~, `code`, **`bold code`**, *`italic code`*, ~~`struck code`~~.

A paragraph with a [link](https://example.com) in the middle and some **bold [linked text](https://example.com/bold)** too.

## Blockquote with Lists and Code

> Here's a quoted section with structure:
>
> 1. First ordered item
> 2. Second with `code`
> 3. Third item
>
> And an unordered list:
>
> - Alpha
> - Beta
> - Gamma
>
> Finally some code:
>
> ```go
> func main() {
>     fmt.Println("Hello from a blockquote!")
> }
> ```

## Nested Lists with Formatting

- **Top level bold item**
  - *Italic sub-item*
    - `Code sub-sub-item`
    - ~~Struck sub-sub-item~~
  - Normal sub-item
- Another top item
  1. Ordered inside unordered
  2. Second ordered
  3. Third ordered

## Complex Table

| # | Feature | Parser | Pager | Tests |
|---|---------|:------:|:-----:|:-----:|
| 1 | Headings h1-h6 | Yes | Yes | 2 |
| 2 | **Bold**/`italic` | Yes | Yes | 1 |
| 3 | Code blocks | Yes | Yes | 3 |
| 4 | Tables | Yes | Yes | 2 |
| 5 | Blockquotes | Yes | Yes | 1 |
| 6 | Task lists | Yes | Yes | 0 |

## Multiple Code Blocks Back to Back

```rust
struct Point { x: f64, y: f64 }
```

```python
point = {"x": 1.0, "y": 2.0}
```

```json
{"x": 1.0, "y": 2.0}
```

## Long Wrapping Paragraph

Supercalifragilisticexpialidocious — this paragraph is designed to test word wrapping with both short words and very long words like pneumonoultramicroscopicsilicovolcanoconiosis that might need to be broken mid-word if the terminal is narrow enough. It also mixes in `inline code spans` and **bold text** and *italic text* to make sure wrapping preserves style boundaries correctly across line breaks. Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.

---

## Task List Progress

- [x] Parse markdown events
- [x] Render headings with color
- [x] Syntax highlight code blocks
- [x] Word wrap with unicode width
- [x] Box-drawing tables
- [x] Search with regex
- [ ] Scrollbar indicator
- [ ] Mouse support
- [ ] Config file

## Footnotes

This has a footnote reference[^1] and another[^note].

[^1]: This is the first footnote.

[^note]: This is a named footnote with more detail.

## The End

That's everything. Try searching for `code` or `table` with `/` to test the search feature!
