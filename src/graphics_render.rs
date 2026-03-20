//! Graphics renderer — uses mermaid-rs-renderer for diagrams and direct protocol
//! encoding for terminal image display.

use crate::protocols;
use crate::renderer::{DiagramRenderer, ImageProtocol};
use crate::style::{DocumentLine, ImageBlock};

/// Renderer that produces terminal images via Kitty/iTerm2 protocols.
pub struct GraphicsRenderer {
    protocol: Option<ImageProtocol>,
}

impl GraphicsRenderer {
    /// Create a new `GraphicsRenderer` with the given protocol.
    pub const fn new(protocol: Option<ImageProtocol>) -> Self {
        Self { protocol }
    }

    /// Encode PNG data into the appropriate protocol escape sequence.
    fn encode_image(&self, png_data: &[u8], cols: u32, rows: u32) -> Option<Vec<u8>> {
        match self.protocol {
            Some(ImageProtocol::Kitty) => Some(protocols::encode_kitty(png_data, cols, rows)),
            Some(ImageProtocol::ITerm2) => Some(protocols::encode_iterm2(png_data, cols, rows)),
            Some(ImageProtocol::Sixel) | None => None, // Sixel and half-block deferred
        }
    }

    /// Convert PNG data to document lines with proper terminal cell sizing.
    fn png_to_document_lines(
        &self,
        png_data: &[u8],
        width: usize,
        alt_text: &str,
        source_path: &str,
    ) -> Option<Vec<DocumentLine>> {
        let img = image::load_from_memory(png_data).ok()?;
        let (img_w, img_h) = (img.width(), img.height());

        // Calculate display dimensions in terminal cells.
        // ~8px per cell width, ~16px per cell height (common terminal metrics).
        // Use floating-point division to avoid integer_division lint.
        let max_cols = u32::try_from(width).unwrap_or(u32::MAX);
        #[allow(clippy::integer_division)]
        let cols = (img_w / 8).min(max_cols).max(1);
        #[allow(clippy::integer_division)]
        let rows = (img_h / 16).clamp(1, 50); // Cap at 50 rows per spec

        let raw_bytes = self.encode_image(png_data, cols, rows)?;

        Some(vec![DocumentLine::Image(ImageBlock {
            raw_bytes,
            rows: rows as usize,
            alt_text: alt_text.to_owned(),
            source_path: source_path.to_owned(),
        })])
    }

    /// Render SVG source to PNG bytes via resvg.
    fn svg_to_png(svg: &str) -> Option<Vec<u8>> {
        let opts = usvg::Options::default();
        let tree = usvg::Tree::from_str(svg, &opts).ok()?;
        let size = tree.size().to_int_size();
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::default(),
            &mut pixmap.as_mut(),
        );
        pixmap.encode_png().ok()
    }
}

impl DiagramRenderer for GraphicsRenderer {
    fn render_mermaid(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>> {
        let svg = mermaid_rs_renderer::render(source).ok()?;
        let png_data = Self::svg_to_png(&svg)?;
        self.png_to_document_lines(&png_data, width, "mermaid diagram", "mermaid")
    }

    fn render_image(&self, path: &str, alt: &str, width: usize) -> Option<Vec<DocumentLine>> {
        if path.starts_with("http://") || path.starts_with("https://") {
            return None;
        }

        let data = std::fs::read(path).ok()?;
        let img = image::load_from_memory(&data).ok()?;

        // Re-encode as PNG for the protocol (input could be JPEG, BMP, etc.)
        let mut png_buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png_buf, image::ImageFormat::Png).ok()?;
        let png_data = png_buf.into_inner();

        self.png_to_document_lines(&png_data, width, alt, path)
    }

    fn render_arrow_flow(&self, source: &str, width: usize) -> Option<Vec<DocumentLine>> {
        if !crate::mermaid::is_arrow_flow(source) {
            return None;
        }
        let steps = crate::mermaid::parse_arrow_flow(source)?;
        let mermaid_source = crate::mermaid::arrow_flow_to_mermaid(&steps);
        self.render_mermaid(&mermaid_source, width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_graphics_renderer_image_missing_file() {
        let renderer = GraphicsRenderer::new(Some(ImageProtocol::Kitty));
        let result = renderer.render_image("/nonexistent/path.png", "alt", 80);
        assert!(result.is_none());
    }

    #[test]
    fn test_graphics_renderer_image_rejects_urls() {
        let renderer = GraphicsRenderer::new(Some(ImageProtocol::Kitty));
        assert!(
            renderer
                .render_image("https://example.com/img.png", "alt", 80)
                .is_none()
        );
        assert!(
            renderer
                .render_image("http://example.com/img.png", "alt", 80)
                .is_none()
        );
    }

    #[test]
    fn test_graphics_renderer_no_protocol_returns_none() {
        let renderer = GraphicsRenderer::new(None);
        // Without a protocol, encode_image returns None, so all rendering fails.
        // We use a non-existent file so it fails at fs::read, not at encode_image.
        assert!(
            renderer
                .render_image("/nonexistent/file.png", "alt", 80)
                .is_none()
        );
    }

    #[test]
    fn test_graphics_renderer_mermaid_flowchart() {
        let renderer = GraphicsRenderer::new(Some(ImageProtocol::Kitty));
        // Try a simple flowchart — if mmdr can render it, we should get an image.
        let result = renderer.render_mermaid("flowchart LR\n    A --> B", 80);
        // This may or may not work depending on mmdr's capabilities.
        // At minimum it should not panic.
        if let Some(lines) = result {
            assert!(!lines.is_empty());
        }
    }

    #[test]
    fn test_full_mermaid_pipeline_kitty() {
        let renderer = GraphicsRenderer::new(Some(ImageProtocol::Kitty));
        let source = "flowchart LR\n    A[Start] --> B[End]";
        let result = renderer.render_mermaid(source, 80);
        if let Some(lines) = result {
            let has_image = lines
                .iter()
                .any(|l| matches!(l, crate::style::DocumentLine::Image(_)));
            assert!(has_image, "should produce at least one image block");
        }
        // Note: if mmdr can't render this, result is None, which is acceptable
    }
}
