//! Reading markdown input (files and stdin) with a size limit.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Maximum input size in MiB (see [`MAX_INPUT_BYTES`]).
const MAX_INPUT_MIB: u64 = 100;

/// Maximum input size: 100 MiB. Prevents OOM from huge files or infinite streams.
pub const MAX_INPUT_BYTES: u64 = MAX_INPUT_MIB * 1024 * 1024;

/// Files opened for a directory, in order of preference. A directory given
/// on the command line (or opened outside a bundle) uses all of them; a
/// directory link inside an OKF bundle only the first (`links::resolve`).
pub const DIRECTORY_DOCUMENTS: [&str; 2] = ["index.md", "README.md"];

/// Message shown when [`read_limited`] truncated the input.
pub fn truncated_warning() -> String {
    format!("warning: input truncated at {MAX_INPUT_MIB} MiB")
}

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
                "{}: is a directory (no {})",
                path.display(),
                DIRECTORY_DOCUMENTS.join(" or ")
            )
        })
}

/// Open `path` only if it is a regular file (following symlinks).
///
/// Checked before opening, so a FIFO is never opened (`open` would block
/// until a writer appears), and again on the opened file, so a swap in
/// between cannot hand back a FIFO or device (a symlink to `/dev/tty` would
/// otherwise read the user's keystrokes).
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    let not_regular = || io::Error::new(io::ErrorKind::InvalidInput, "not a regular file");
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_regular());
    }
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

/// Read a markdown file (a directory opens its index document), at most
/// [`MAX_INPUT_BYTES`]. The path given on the command line may be any
/// readable file (`<(cmd)`, `/dev/stdin`); a directory's index document must
/// be a regular file.
pub fn read_file(path: &Path) -> Result<Source> {
    let doc = document_path(path)?;
    read_path(doc.clone(), doc != path)
}

/// Read a document reached by following a link: only regular files, so a
/// FIFO or a symlink to a device inside a bundle cannot block the pager.
pub fn read_document(path: &Path) -> Result<Source> {
    let doc = document_path(path)?;
    read_path(doc, true)
}

fn read_path(path: PathBuf, regular_only: bool) -> Result<Source> {
    let name = path.display().to_string();
    let file = if regular_only {
        open_regular(&path)
    } else {
        std::fs::File::open(&path)
    }
    .with_context(|| name.clone())?;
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

/// Create a FIFO at `path` (for tests that must not block on one).
#[cfg(test)]
#[cfg(unix)]
pub fn mkfifo(path: &Path) {
    let status = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "mkfifo failed");
}

/// Run `f` on a thread and fail if it takes longer than 5 s (instead of
/// hanging the test run when a FIFO open blocks).
#[cfg(test)]
pub fn within_timeout<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .expect("blocked: timed out")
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
        assert!(v.is_empty(), "{v:?}");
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

    #[cfg(unix)]
    #[test]
    fn test_open_regular_rejects_special_files() {
        let dir = test_dir("source-special");
        mkfifo(&dir.join("fifo.md"));
        std::os::unix::fs::symlink(dir.join("fifo.md"), dir.join("link.md")).unwrap();
        std::fs::write(dir.join("ok.md"), "# ok\n").unwrap();
        within_timeout(move || {
            assert!(open_regular(&dir.join("fifo.md")).is_err());
            assert!(open_regular(&dir.join("link.md")).is_err());
            assert!(open_regular(&dir).is_err());
            assert!(open_regular(Path::new("/dev/null")).is_err());
            assert!(open_regular(&dir.join("ok.md")).is_ok());
            // Following a link reads only regular files.
            assert!(read_document(&dir.join("fifo.md")).is_err());
            assert!(read_document(&dir.join("link.md")).is_err());
            assert_eq!(read_document(&dir.join("ok.md")).unwrap().text, "# ok\n");
        });
    }

    #[cfg(unix)]
    #[test]
    fn test_directory_index_must_be_regular() {
        // A directory's index.md that is a FIFO is skipped; README.md is used.
        let dir = test_dir("source-dir-fifo");
        mkfifo(&dir.join("index.md"));
        std::fs::write(dir.join("README.md"), "readme").unwrap();
        let text = within_timeout(move || read_file(&dir).unwrap().text);
        assert_eq!(text, "readme");
    }
}
