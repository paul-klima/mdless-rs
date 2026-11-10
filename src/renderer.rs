use crate::style::DocumentLine;
use crate::theme::DiagramStyles;

/// Trait for rendering diagrams into document lines.
pub trait DiagramRenderer {
    /// Render a Mermaid diagram source into document lines, coloured with
    /// `styles`.
    fn render_mermaid(
        &self,
        source: &str,
        width: usize,
        styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>>;
    /// Render an arrow-flow diagram source into document lines, coloured
    /// with `styles`.
    fn render_arrow_flow(
        &self,
        source: &str,
        width: usize,
        styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>>;
}

/// Fallback renderer that produces nothing (the default build's renderer;
/// with `ascii` it is only used by tests).
#[cfg_attr(feature = "ascii", allow(dead_code))]
pub struct NoopRenderer;

impl DiagramRenderer for NoopRenderer {
    fn render_mermaid(
        &self,
        _source: &str,
        _width: usize,
        _styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>> {
        None
    }

    fn render_arrow_flow(
        &self,
        _source: &str,
        _width: usize,
        _styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>> {
        None
    }
}

/// Resolve the best available renderer.
///
/// Uses ASCII renderer if the `ascii` feature is compiled, otherwise noop.
pub fn resolve_renderer() -> Box<dyn DiagramRenderer> {
    #[cfg(feature = "ascii")]
    return Box::new(crate::ascii_render::AsciiRenderer);

    #[cfg(not(feature = "ascii"))]
    Box::new(NoopRenderer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_noop_renderer_returns_none() {
        let renderer = NoopRenderer;
        let styles = crate::theme::Theme::dark().diagram;
        assert!(
            renderer
                .render_mermaid("graph LR; A-->B", 80, &styles)
                .is_none()
        );
        assert!(
            renderer
                .render_arrow_flow("Title\n-> A\n-> B\n-> C", 80, &styles)
                .is_none()
        );
    }
}
