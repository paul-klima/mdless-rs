//! Reading markdown input (files and stdin) with a size limit.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Maximum input size: 100 MiB. Prevents OOM from huge files or infinite streams.
pub const MAX_INPUT_BYTES: u64 = 100 * 1024 * 1024;

/// Files opened when a directory is given, in order of preference.
const DIRECTORY_DOCUMENTS: [&str; 2] = ["index.md", "README.md"];

/// Input text plus where it came from.
#[derive(Debug)]
pub struct Source {
    pub text: String,
    /// Display name (the path as given), `None` for stdin.
    pub name: Option<String>,
    /// The file that was read, `None` for stdin.
    pub path: Option<PathBuf>,
    pub truncated: bool,
}

/// The document to open for `path`: the path itself, or for a directory its
/// `index.md` (else `README.md`).
pub fn document_path(path: &Path) -> Result<PathBuf> {
    if !path.is_dir() {
        return Ok(path.to_path_buf());
    }
    DIRECTORY_DOCUMENTS
        .iter()
        .map(|name| path.join(name))
        .find(|p| p.is_file())
        .with_context(|| {
            format!(
                "{}: is a directory (no index.md or README.md)",
                path.display()
            )
        })
}

/// Read a markdown file (a directory opens its index document), at most
/// [`MAX_INPUT_BYTES`].
pub fn read_file(path: &Path) -> Result<Source> {
    let path = document_path(path)?;
    let name = path.display().to_string();
    let file = std::fs::File::open(&path).with_context(|| name.clone())?;
    let metadata = file.metadata().with_context(|| name.clone())?;
    if metadata.is_dir() {
        anyhow::bail!("{name}: is a directory");
    }
    if metadata.is_file() && metadata.len() > MAX_INPUT_BYTES {
        anyhow::bail!(
            "{name}: file too large ({} bytes, limit {MAX_INPUT_BYTES} bytes)",
            metadata.len()
        );
    }
    let (text, truncated) = read_limited(file).with_context(|| name.clone())?;
    Ok(Source {
        text,
        name: Some(name),
        path: Some(path),
        truncated,
    })
}

/// Read at most [`MAX_INPUT_BYTES`]; returns the (lossily decoded) text and
/// whether the input was longer and therefore truncated.
pub fn read_limited(reader: impl Read) -> io::Result<(String, bool)> {
    let mut buf = Vec::new();
    reader.take(MAX_INPUT_BYTES + 1).read_to_end(&mut buf)?;
    let truncated = buf.len() as u64 > MAX_INPUT_BYTES;
    if truncated {
        buf.truncate(usize::try_from(MAX_INPUT_BYTES).unwrap_or(usize::MAX));
        trim_partial_utf8_tail(&mut buf);
    }
    Ok((decode_lossy(buf), truncated))
}

/// Decode UTF-8, replacing invalid sequences with U+FFFD instead of failing.
fn decode_lossy(buf: Vec<u8>) -> String {
    String::from_utf8(buf).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Drop an incomplete multi-byte UTF-8 sequence at the end of `buf` (left
/// over from cutting the input at a byte limit).
fn trim_partial_utf8_tail(buf: &mut Vec<u8>) {
    let len = buf.len();
    // The lead byte of the last sequence is at most 4 bytes back.
    for back in 1..=len.min(4) {
        let Some(&b) = buf.get(len - back) else {
            return;
        };
        if b & 0xC0 == 0x80 {
            continue; // continuation byte
        }
        let needed = match b {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        if needed > back {
            buf.truncate(len - back);
        }
        return;
    }
}

/// A fresh, empty scratch directory for filesystem tests.
#[cfg(test)]
pub fn test_dir(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mdless-rs-test-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_trim_partial_utf8_tail() {
        let mut v = "aé".as_bytes().to_vec();
        v.pop(); // cut inside 'é'
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"a");

        let mut v = "a日".as_bytes().to_vec();
        v.pop();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"a");

        let mut v = "a日".as_bytes().to_vec();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, "a日".as_bytes());

        let mut v = b"ab".to_vec();
        trim_partial_utf8_tail(&mut v);
        assert_eq!(v, b"ab");

        let mut v: Vec<u8> = Vec::new();
        trim_partial_utf8_tail(&mut v);
        assert!(v.is_empty());
    }

    #[test]
    fn test_decode_lossy() {
        assert_eq!(decode_lossy(b"caf\xe9".to_vec()), "caf\u{fffd}");
        assert_eq!(decode_lossy(b"ok".to_vec()), "ok");
    }

    #[test]
    fn test_read_limited_small() {
        let (text, truncated) = read_limited(&b"# hi\n"[..]).unwrap();
        assert_eq!(text, "# hi\n");
        assert!(!truncated);
    }

    #[test]
    fn test_read_file_and_directory() {
        let dir = test_dir("source");
        std::fs::write(dir.join("a.md"), "# A\n").unwrap();
        let src = read_file(&dir.join("a.md")).unwrap();
        assert_eq!(src.text, "# A\n");
        assert_eq!(src.path.as_deref(), Some(dir.join("a.md").as_path()));

        // A directory without an index document is an error.
        assert!(read_file(&dir).is_err());
        std::fs::write(dir.join("README.md"), "readme").unwrap();
        assert_eq!(read_file(&dir).unwrap().text, "readme");
        std::fs::write(dir.join("index.md"), "index").unwrap();
        assert_eq!(read_file(&dir).unwrap().text, "index");

        assert!(read_file(&dir.join("missing.md")).is_err());
    }
}
