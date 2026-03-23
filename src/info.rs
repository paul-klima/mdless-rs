//! Terminal capability information display.
//!
//! Implements the `--info` flag: gathers environment variables, detects
//! the image protocol, and prints a human-readable summary to stderr.

use anyhow::Result;

use crate::renderer::ImageProtocol;

/// Maps a detected image protocol to a human-readable label.
#[allow(dead_code)]
const fn protocol_label(protocol: Option<ImageProtocol>) -> &'static str {
    match protocol {
        Some(ImageProtocol::Kitty) => "Kitty graphics",
        Some(ImageProtocol::ITerm2) => "iTerm2 inline images",
        Some(ImageProtocol::Sixel) => "Sixel",
        None => "None detected",
    }
}

/// Returns a list of compiled feature names.
#[allow(dead_code)]
fn compiled_features() -> String {
    let mut features = Vec::new();
    if cfg!(feature = "graphics") {
        features.push("graphics");
    }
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
#[allow(dead_code)]
fn gather_env_vars() -> Vec<(&'static str, String)> {
    const VARS: &[&str] = &[
        "TERM",
        "TERM_PROGRAM",
        "KITTY_WINDOW_ID",
        "LC_TERMINAL",
        "COLORTERM",
        "NO_COLOR",
    ];

    VARS.iter()
        .map(|&name| {
            let value = std::env::var(name).unwrap_or_else(|_| "(not set)".to_owned());
            (name, value)
        })
        .collect()
}

/// Prints detected terminal capabilities to stderr and returns.
#[allow(dead_code)]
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

    // Detected protocol
    let protocol = crate::renderer::detect_protocol_from_env();
    writeln!(stderr, "Detected protocol: {}", protocol_label(protocol))?;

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

    #[test]
    fn test_protocol_label_kitty() {
        assert_eq!(protocol_label(Some(ImageProtocol::Kitty)), "Kitty graphics");
    }

    #[test]
    fn test_protocol_label_iterm2() {
        assert_eq!(
            protocol_label(Some(ImageProtocol::ITerm2)),
            "iTerm2 inline images"
        );
    }

    #[test]
    fn test_protocol_label_sixel() {
        assert_eq!(protocol_label(Some(ImageProtocol::Sixel)), "Sixel");
    }

    #[test]
    fn test_protocol_label_none() {
        assert_eq!(protocol_label(None), "None detected");
    }

    #[cfg(all(feature = "graphics", feature = "ascii"))]
    #[test]
    fn test_compiled_features_both() {
        let features = compiled_features();
        assert!(features.contains("graphics"));
        assert!(features.contains("ascii"));
    }

    #[cfg(all(feature = "graphics", not(feature = "ascii")))]
    #[test]
    fn test_compiled_features_graphics_only() {
        assert_eq!(compiled_features(), "graphics");
    }

    #[cfg(all(feature = "ascii", not(feature = "graphics")))]
    #[test]
    fn test_compiled_features_ascii_only() {
        assert_eq!(compiled_features(), "ascii");
    }

    #[cfg(not(any(feature = "graphics", feature = "ascii")))]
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
        assert!(names.contains(&"KITTY_WINDOW_ID"));
        assert!(names.contains(&"LC_TERMINAL"));
        assert!(names.contains(&"COLORTERM"));
        assert!(names.contains(&"NO_COLOR"));
    }

    #[test]
    fn test_gather_env_vars_length() {
        let vars = gather_env_vars();
        assert_eq!(vars.len(), 6);
    }
}
