//! Terminal capability information display.
//!
//! Implements the `--info` flag: gathers environment variables and prints
//! a human-readable summary to stderr.

use anyhow::Result;

/// Returns a list of compiled feature names.
fn compiled_features() -> String {
    let mut features = Vec::new();
    if cfg!(feature = "ascii") {
        features.push("ascii");
    }
    if features.is_empty() {
        "none".to_owned()
    } else {
        features.join(", ")
    }
}

/// Gathers relevant environment variable values for display.
fn gather_env_vars() -> Vec<(&'static str, String)> {
    const VARS: &[&str] = &["TERM", "TERM_PROGRAM", "COLORTERM", "NO_COLOR"];

    VARS.iter()
        .map(|&name| {
            let value = std::env::var(name).unwrap_or_else(|_| "(not set)".to_owned());
            (name, value)
        })
        .collect()
}

/// Prints detected terminal capabilities to stderr and returns.
pub fn print_info() -> Result<()> {
    use std::io::Write;

    let mut stderr = std::io::stderr();

    // Environment variables
    writeln!(stderr, "Terminal Info")?;
    let vars = gather_env_vars();
    for (name, value) in &vars {
        let label = format!("{name}:");
        writeln!(stderr, "  {label:<18}{value}")?;
    }

    writeln!(stderr)?;

    // Compiled features
    writeln!(stderr, "Compiled features: {}", compiled_features())?;

    // Terminal size
    let size_str = crossterm::terminal::size()
        .map_or_else(|_| "unavailable".to_owned(), |(w, h)| format!("{w}x{h}"));
    writeln!(stderr, "Terminal size:     {size_str}")?;

    // Color status
    let color = if std::env::var("NO_COLOR").is_ok() {
        "disabled"
    } else {
        "enabled"
    };
    writeln!(stderr, "Color:             {color}")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ascii")]
    #[test]
    fn test_compiled_features_ascii() {
        assert_eq!(compiled_features(), "ascii");
    }

    #[cfg(not(feature = "ascii"))]
    #[test]
    fn test_compiled_features_none() {
        assert_eq!(compiled_features(), "none");
    }

    #[test]
    fn test_gather_env_vars_returns_expected_names() {
        let vars = gather_env_vars();
        let names: Vec<&str> = vars.iter().map(|(name, _)| *name).collect();
        assert!(names.contains(&"TERM"));
        assert!(names.contains(&"TERM_PROGRAM"));
        assert!(names.contains(&"COLORTERM"));
        assert!(names.contains(&"NO_COLOR"));
    }

    #[test]
    fn test_gather_env_vars_length() {
        let vars = gather_env_vars();
        assert_eq!(vars.len(), 4);
    }
}
