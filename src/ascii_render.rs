//! ASCII art renderer — wraps figurehead for mermaid and custom box-drawing for arrow-flow.

use crate::renderer::DiagramRenderer;
use crate::style::DocumentLine;
use crate::theme::DiagramStyles;

/// Renderer that produces Unicode art text output via figurehead.
pub struct AsciiRenderer;

impl DiagramRenderer for AsciiRenderer {
    fn render_mermaid(
        &self,
        source: &str,
        width: usize,
        styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>> {
        let lines = crate::mermaid::render_mermaid(source, width, styles)?;
        Some(lines.into_iter().map(DocumentLine::Text).collect())
    }

    fn render_arrow_flow(
        &self,
        source: &str,
        width: usize,
        styles: &DiagramStyles,
    ) -> Option<Vec<DocumentLine>> {
        let lines = crate::mermaid::render_arrow_flow(source, width, styles)?;
        Some(lines.into_iter().map(DocumentLine::Text).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ascii_render_arrow_flow() {
        let renderer = AsciiRenderer;
        let source = "Payment Flow\n-> Validate\n-> Process\n-> Complete";
        let lines = renderer
            .render_arrow_flow(source, 80, &crate::mermaid::test_styles())
            .expect("arrow-flow should render");
        assert!(lines.len() > 3);
    }

    #[test]
    fn test_ascii_render_mermaid() {
        let renderer = AsciiRenderer;
        // figurehead should render a basic sequence diagram
        let lines = renderer
            .render_mermaid(
                "sequenceDiagram\n    A->>B: hello",
                80,
                &crate::mermaid::test_styles(),
            )
            .expect("sequence diagram should render");
        let text: Vec<String> = lines
            .iter()
            .map(|DocumentLine::Text(l)| l.plain_text())
            .collect();
        assert!(text.iter().any(|l| l.contains("hello")), "{text:?}");
    }
}
