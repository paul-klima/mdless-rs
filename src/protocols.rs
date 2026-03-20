//! Terminal image protocol encoders.
//!
//! Encodes images as escape sequences for Kitty and iTerm2 protocols.
//! All functions write to a `Vec<u8>` buffer — never to stdout.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Maximum chunk size for Kitty protocol (4096 bytes of base64 data per chunk).
const KITTY_CHUNK_SIZE: usize = 4096;

/// Encode PNG data as a Kitty graphics protocol escape sequence.
///
/// Uses chunked transmission for large images. `cols` and `rows` specify
/// the display size in terminal cells.
#[allow(dead_code)]
pub fn encode_kitty(png_data: &[u8], cols: u32, rows: u32) -> Vec<u8> {
    let b64 = BASE64.encode(png_data);
    let mut buf = Vec::with_capacity(b64.len() + 256);

    if b64.len() <= KITTY_CHUNK_SIZE {
        // Single chunk
        let header = format!("\x1b_Ga=T,f=100,t=d,c={cols},r={rows},m=0;");
        buf.extend_from_slice(header.as_bytes());
        buf.extend_from_slice(b64.as_bytes());
        buf.extend_from_slice(b"\x1b\\");
    } else {
        // Multiple chunks — split base64 string
        let b64_bytes = b64.as_bytes();
        let mut offset = 0;
        let mut first = true;

        while offset < b64_bytes.len() {
            let end = (offset + KITTY_CHUNK_SIZE).min(b64_bytes.len());
            let is_last = end == b64_bytes.len();
            let m = u8::from(!is_last);

            if first {
                let header = format!("\x1b_Ga=T,f=100,t=d,c={cols},r={rows},m={m};");
                buf.extend_from_slice(header.as_bytes());
                first = false;
            } else {
                let header = format!("\x1b_Gm={m};");
                buf.extend_from_slice(header.as_bytes());
            }

            buf.extend_from_slice(&b64_bytes[offset..end]);
            buf.extend_from_slice(b"\x1b\\");
            offset = end;
        }
    }

    buf
}

/// Encode image data as an iTerm2 inline image escape sequence.
///
/// `cols` and `rows` specify the display size in terminal cells.
#[allow(dead_code)]
pub fn encode_iterm2(image_data: &[u8], cols: u32, rows: u32) -> Vec<u8> {
    let b64 = BASE64.encode(image_data);
    let mut buf = Vec::with_capacity(b64.len() + 128);

    let header = format!(
        "\x1b]1337;File=inline=1;size={};width={cols};height={rows}:",
        image_data.len()
    );
    buf.extend_from_slice(header.as_bytes());
    buf.extend_from_slice(b64.as_bytes());
    buf.extend_from_slice(b"\x07");

    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kitty_encode_small_image() {
        let png_data = vec![0x89, 0x50, 0x4E, 0x47]; // PNG magic bytes (fake)
        let result = encode_kitty(&png_data, 10, 5);
        assert!(result.starts_with(b"\x1b_G"));
        assert!(result.ends_with(b"\x1b\\"));
        let result_str = String::from_utf8_lossy(&result);
        assert!(result_str.contains("a=T"));
        assert!(result_str.contains("f=100"));
        assert!(result_str.contains("c=10"));
        assert!(result_str.contains("r=5"));
        assert!(result_str.contains("m=0"));
    }

    #[test]
    fn test_iterm2_encode() {
        let png_data = vec![0x89, 0x50, 0x4E, 0x47];
        let result = encode_iterm2(&png_data, 10, 5);
        assert!(result.starts_with(b"\x1b]1337;File="));
        assert!(result.ends_with(b"\x07"));
        let result_str = String::from_utf8_lossy(&result);
        assert!(result_str.contains("inline=1"));
        assert!(result_str.contains("width=10"));
        assert!(result_str.contains("height=5"));
    }

    #[test]
    fn test_kitty_chunking_large_image() {
        let png_data = vec![0xAA; 5000];
        let result = encode_kitty(&png_data, 10, 5);
        let result_str = String::from_utf8_lossy(&result);
        assert!(
            result_str.contains("m=1"),
            "should have continuation chunks"
        );
        assert!(result_str.contains("m=0"), "should have final chunk");
    }

    #[test]
    fn test_kitty_encode_contains_valid_base64() {
        let data = b"Hello, World!";
        let result = encode_kitty(data, 5, 3);
        let result_str = String::from_utf8_lossy(&result);
        // Extract the base64 payload (between ; and ESC\)
        if let Some(start) = result_str.find(';') {
            if let Some(end) = result_str.rfind("\x1b\\") {
                let payload = &result_str[start + 1..end];
                let decoded = base64::engine::general_purpose::STANDARD.decode(payload);
                assert!(decoded.is_ok(), "base64 payload should be valid");
                assert_eq!(decoded.unwrap_or_default(), data);
            }
        }
    }
}
