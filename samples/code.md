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
