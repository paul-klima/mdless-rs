//! ASCII art renderer — wraps figurehead for mermaid and custom box-drawing for arrow-flow.

use crate::renderer::DiagramRenderer;
use crate::style::DocumentLine;

/// Renderer that produces Unicode art text output via figurehead.
pub struct AsciiRenderer;

impl DiagramRenderer for AsciiRenderer {
    fn render_mermaid(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>> {
        let lines = crate::mermaid::render_mermaid(source, width)?;
        Some(lines.into_iter().map(DocumentLine::Text).collect())
    }

    fn render_image(&self, _path: &str, _alt: &str, _width: usize) -> Option<Vec<DocumentLine>> {
        None // ASCII renderer cannot display images
    }

    fn render_arrow_flow(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>> {
        let lines = crate::mermaid::render_arrow_flow(source, width)?;
        Some(lines.into_iter().map(DocumentLine::Text).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ascii_render_image_returns_none() {
        let renderer = AsciiRenderer;
        assert!(renderer.render_image("test.png", "alt", 80).is_none());
    }

    #[test]
    fn test_ascii_render_arrow_flow() {
        let renderer = AsciiRenderer;
        let source = "Payment Flow\n-> Validate\n-> Process\n-> Complete";
        let result = renderer.render_arrow_flow(source, 80);
        if let Some(lines) = result {
            assert!(!lines.is_empty());
            for line in &lines {
                assert!(matches!(line, DocumentLine::Text(_)));
            }
        }
    }

    #[test]
    fn test_ascii_render_mermaid() {
        let renderer = AsciiRenderer;
        // figurehead should render a basic sequence diagram
        let result = renderer.render_mermaid("sequenceDiagram\n    A->>B: hello", 80);
        if let Some(lines) = result {
            assert!(!lines.is_empty());
            for line in &lines {
                assert!(matches!(line, DocumentLine::Text(_)));
            }
        }
    }
}
