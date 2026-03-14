# Basic Markdown Features

This file tests **bold**, *italic*, ***bold italic***, ~~strikethrough~~, and `inline code`.

## Paragraphs and Line Breaks

Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.

Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.

### Links and Images

Here is a [link to Rust](https://www.rust-lang.org) and another to [mdless-rs on GitHub](https://github.com/axtesys-GmbH/mdless-rs).

![Rust logo](https://www.rust-lang.org/logos/rust-logo-256x256.png)

#### Horizontal Rules

Above the rule.

---

Below the rule.

---

##### Heading Level 5

###### Heading Level 6

Back to normal text.

---

# Code Blocks

## Rust

```rust
use std::collections::HashMap;

fn main() {
    let mut scores: HashMap<&str, i32> = HashMap::new();
    scores.insert("Alice", 98);
    scores.insert("Bob", 87);
    scores.insert("Charlie", 92);

    for (name, score) in &scores {
        println!("{name}: {score}");
    }

    let total: i32 = scores.values().sum();
    println!("Average: {}", total / scores.len() as i32);
}
```

## Python

```python
from dataclasses import dataclass
from typing import Optional

@dataclass
class Task:
    title: str
    done: bool = False
    priority: Optional[int] = None

    def complete(self):
        self.done = True
        return self

def main():
    tasks = [
        Task("Write docs", priority=1),
        Task("Fix bug #42", priority=3),
        Task("Add tests", priority=2),
    ]

    for task in sorted(tasks, key=lambda t: t.priority or 999):
        print(f"[{'x' if task.done else ' '}] {task.title}")

if __name__ == "__main__":
    main()
```

## JavaScript

```javascript
async function fetchUsers(endpoint) {
  try {
    const response = await fetch(endpoint);
    if (!response.ok) {
      throw new Error(`HTTP ${response.status}`);
    }
    const users = await response.json();
    return users.filter(u => u.active).map(u => ({
      id: u.id,
      name: `${u.first} ${u.last}`,
      email: u.email,
    }));
  } catch (err) {
    console.error("Failed to fetch users:", err.message);
    return [];
  }
}
```

## Shell

```bash
#!/bin/bash
set -euo pipefail

LOG_DIR="/var/log/myapp"
MAX_AGE_DAYS=30

echo "Cleaning logs older than ${MAX_AGE_DAYS} days..."
find "$LOG_DIR" -name "*.log" -mtime +${MAX_AGE_DAYS} -print -delete

REMAINING=$(find "$LOG_DIR" -name "*.log" | wc -l)
echo "Done. ${REMAINING} log files remaining."
```

## SQL

```sql
SELECT
    d.name AS department,
    COUNT(e.id) AS headcount,
    ROUND(AVG(e.salary), 2) AS avg_salary
FROM employees e
JOIN departments d ON e.dept_id = d.id
WHERE e.active = true
GROUP BY d.name
HAVING COUNT(e.id) > 5
ORDER BY avg_salary DESC;
```

## Inline Code

Use `cargo build --release` to compile. The config lives in `~/.config/mdless-rs/config.toml`. Return type is `Result<Vec<String>, anyhow::Error>`.

---

# Lists

## Unordered List

- First item
- Second item
- Third item with **bold** and `code`

## Ordered List

1. Step one
2. Step two
3. Step three

## Nested Lists

- Fruits
  - Apple
  - Banana
    - Cavendish
    - Plantain
  - Cherry
- Vegetables
  - Carrot
  - Broccoli

## Mixed Nesting

1. First major point
   - Supporting detail A
   - Supporting detail B
2. Second major point
   - Detail with `code example`
   - Another detail
     - Even deeper
3. Third major point

## Task Lists

- [x] Set up project structure
- [x] Implement markdown parser
- [x] Add syntax highlighting
- [ ] Write documentation
- [ ] Publish to crates.io

## Long List Items

- This is a list item that contains quite a lot of text, enough that it should demonstrate word wrapping behavior when the terminal is not wide enough to fit it all on a single line.
- Short item.
- Another long item: Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam.

---

# Tables

## Simple Table

| Command | Description |
|---------|-------------|
| `j` / `Down` | Scroll down one line |
| `k` / `Up` | Scroll up one line |
| `q` | Quit |

## Alignment

| Left | Center | Right |
|:-----|:------:|------:|
| a | b | c |
| foo | bar | baz |
| longer text | centered | 42 |

## Wide Table

| Language | Typing | Paradigm | Year | Creator | Notable Feature |
|----------|--------|----------|------|---------|-----------------|
| Rust | Static | Multi | 2010 | Graydon Hoare | Ownership system |
| Python | Dynamic | Multi | 1991 | Guido van Rossum | Readability |
| Haskell | Static | Functional | 1990 | Committee | Lazy evaluation |
| Go | Static | Imperative | 2009 | Rob Pike et al. | Goroutines |
| JavaScript | Dynamic | Multi | 1995 | Brendan Eich | Event loop |

## Minimal Table

| A | B |
|---|---|
| 1 | 2 |

## Table with Formatted Content

| Feature | Status | Notes |
|---------|--------|-------|
| **Headings** | Done | All 6 levels |
| *Emphasis* | Done | Bold, italic, strikethrough |
| `Code` | Done | Inline and fenced blocks |
| ~~Removed~~ | N/A | Was never needed |

---

# Blockquotes

## Simple Quote

> The best way to predict the future is to invent it.
> — Alan Kay

## Multi-paragraph Quote

> Rust is a language empowering everyone to build reliable and efficient software.
>
> It achieves this through its ownership system, which eliminates data races at compile time without needing a garbage collector.

## Nested Quotes

> First level of quoting.
>
> > Second level. This is a nested blockquote.
> >
> > > Third level. Going deeper.
>
> Back to the first level.

## Quote with Other Elements

> ### Heading Inside a Quote
>
> This blockquote contains **bold text**, *italics*, and `inline code`.
>
> - Item one inside quote
> - Item two inside quote
>
> ```python
> print("code inside a blockquote")
> ```
>
> Even a horizontal rule:
>
> ---
>
> And continued text after it.

## Short Quotes

> Simple one-liner.

> Another one-liner right after.

---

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
