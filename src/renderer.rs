use crate::style::DocumentLine;

/// Detected terminal image protocol.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageProtocol {
    /// Kitty terminal graphics protocol.
    Kitty,
    /// iTerm2 inline image protocol.
    ITerm2,
    /// Sixel graphics protocol.
    Sixel,
}

/// Terminal capabilities detected at startup.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TerminalCapabilities {
    /// The image protocol supported by the terminal, if any.
    pub image_protocol: Option<ImageProtocol>,
}

/// Trait for rendering diagrams and images into document lines.
#[allow(dead_code)]
pub trait DiagramRenderer {
    /// Render a Mermaid diagram source into document lines.
    fn render_mermaid(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>>;
    /// Render an image file into document lines.
    fn render_image(&self, path: &str, alt: &str, width: usize) -> Option<Vec<DocumentLine>>;
    /// Render an arrow-flow diagram source into document lines.
    fn render_arrow_flow(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>>;
}

/// Fallback renderer that produces nothing.
#[allow(dead_code)]
pub struct NoopRenderer;

impl DiagramRenderer for NoopRenderer {
    fn render_mermaid(&self, _source: &str, _width: usize) -> Option<Vec<DocumentLine>> {
        None
    }

    fn render_image(&self, _path: &str, _alt: &str, _width: usize) -> Option<Vec<DocumentLine>> {
        None
    }

    fn render_arrow_flow(&self, _source: &str, _width: usize) -> Option<Vec<DocumentLine>> {
        None
    }
}

/// Detect the image protocol supported by the current terminal.
///
/// When the `graphics` feature is compiled and stdout is a terminal, probes
/// environment variables to identify the protocol. Returns `None` otherwise.
#[cfg(feature = "graphics")]
#[allow(dead_code)]
pub fn detect_protocol() -> Option<ImageProtocol> {
    use std::io::IsTerminal;

    if !std::io::stdout().is_terminal() {
        return None;
    }

    // Kitty: KITTY_WINDOW_ID set, or TERM=xterm-kitty
    if std::env::var("KITTY_WINDOW_ID").is_ok()
        || std::env::var("TERM").ok().as_deref() == Some("xterm-kitty")
    {
        return Some(ImageProtocol::Kitty);
    }

    // iTerm2: TERM_PROGRAM=iTerm.app or LC_TERMINAL=iTerm2
    if std::env::var("TERM_PROGRAM").ok().as_deref() == Some("iTerm.app")
        || std::env::var("LC_TERMINAL").ok().as_deref() == Some("iTerm2")
    {
        return Some(ImageProtocol::ITerm2);
    }

    // Sixel detection deferred
    None
}

/// Detect the image protocol supported by the current terminal.
///
/// Returns `None` when the `graphics` feature is not compiled.
#[cfg(not(feature = "graphics"))]
#[allow(dead_code)]
pub const fn detect_protocol() -> Option<ImageProtocol> {
    None
}

/// Resolve the best available renderer for the given protocol.
///
/// Priority: graphics with protocol > ascii > graphics without protocol > noop.
#[allow(dead_code)]
pub fn resolve_renderer(
    #[allow(unused_variables)] protocol: Option<ImageProtocol>,
) -> Box<dyn DiagramRenderer> {
    // When `graphics` feature is enabled and a protocol is detected, use the
    // graphics renderer which supports actual image output.
    #[cfg(feature = "graphics")]
    if protocol.is_some() {
        return Box::new(crate::graphics_render::GraphicsRenderer::new(protocol));
    }

    // Fall back to ASCII renderer if available.
    #[cfg(feature = "ascii")]
    return Box::new(crate::ascii_render::AsciiRenderer);

    // When `graphics` is enabled but no protocol detected, still use it
    // (encode_image will return None gracefully for unsupported protocols).
    #[cfg(all(feature = "graphics", not(feature = "ascii")))]
    return Box::new(crate::graphics_render::GraphicsRenderer::new(protocol));

    // Final fallback: noop renderer.
    #[cfg(not(any(feature = "ascii", feature = "graphics")))]
    Box::new(NoopRenderer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "ascii", feature = "graphics"))]
    #[test]
    fn test_fallback_from_graphics_to_ascii() {
        // GraphicsRenderer with no protocol returns None for all rendering
        let graphics = crate::graphics_render::GraphicsRenderer::new(None);
        let ascii = crate::ascii_render::AsciiRenderer;

        let source = "sequenceDiagram\n    A->>B: hello";
        let result = graphics
            .render_mermaid(source, 80)
            .or_else(|| ascii.render_mermaid(source, 80));

        assert!(
            result.is_some(),
            "fallback chain should produce output from ascii renderer"
        );
    }

    #[test]
    fn test_noop_renderer_returns_none() {
        let renderer = NoopRenderer;
        assert!(renderer.render_mermaid("graph LR; A-->B", 80).is_none());
        assert!(renderer.render_image("test.png", "alt", 80).is_none());
        assert!(
            renderer
                .render_arrow_flow("Title\n-> A\n-> B\n-> C", 80)
                .is_none()
        );
    }

    #[test]
    fn test_image_protocol_enum() {
        let proto = ImageProtocol::Kitty;
        assert_eq!(proto, ImageProtocol::Kitty);
        assert_ne!(proto, ImageProtocol::ITerm2);
    }
}
