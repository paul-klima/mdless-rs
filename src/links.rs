//! Resolving link targets to local documents (OKF v0.3 §6 rules).
//!
//! A target with a URI scheme is external. `/x` resolves from the bundle
//! root, anything else from the directory of the current file (where a
//! symlink to it points, like the bundle root). Inside an
//! OKF bundle nothing outside the bundle root is opened (also not through
//! `..` or symlinks); outside a bundle every local markdown file may be
//! opened. Broken links are not errors, they resolve to [`Resolved::Missing`].

use std::path::{Path, PathBuf};

/// Documents opened for a directory link, in order of preference.
const DIRECTORY_DOCUMENTS: [&str; 2] = ["index.md", "README.md"];

/// A link target collected while rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkTarget {
    /// The raw target as written.
    pub url: String,
    /// From a frontmatter path field (`superseded_by`, …): a bare path that
    /// is missing next to the file is retried from the bundle root.
    pub field: bool,
}

/// Where a link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// A local markdown document, with an optional `#fragment`.
    Doc {
        path: PathBuf,
        fragment: Option<String>,
    },
    /// `#fragment` in the current document.
    Anchor(String),
    /// A URL with a scheme (`https:`, `mailto:`, …).
    External(String),
    /// Leaves the bundle root, or a `/` link outside a bundle.
    Outside,
    /// The target does not exist.
    Missing,
    /// Exists, but is not a markdown file.
    NotMarkdown,
    /// The current document has no path (standard input).
    NoBase,
}

/// Resolve `target`, written in `current` (`None` for stdin), against the
/// bundle `root` (`None` outside a bundle).
pub fn resolve(current: Option<&Path>, link: &LinkTarget, root: Option<&Path>) -> Resolved {
    let resolved = resolve_url(current, &link.url, root);
    // v0.3 §12.1: a bare path field that is missing next to the file is
    // retried from the bundle root (v0.2 resolved them from there).
    if link.field && resolved == Resolved::Missing && root.is_some() && !link.url.starts_with('/') {
        return resolve_url(current, &format!("/{}", link.url), root);
    }
    resolved
}

fn resolve_url(current: Option<&Path>, url: &str, root: Option<&Path>) -> Resolved {
    let url = url.trim();
    if has_scheme(url) {
        return Resolved::External(url.to_owned());
    }
    let (rest, fragment) = match url.split_once('#') {
        Some((p, f)) => (p, (!f.is_empty()).then(|| percent_decode(f))),
        None => (url, None),
    };
    let path_part = rest.split_once('?').map_or(rest, |(p, _)| p);
    if path_part.is_empty() {
        return fragment.map_or(Resolved::Missing, Resolved::Anchor);
    }
    let Some(current) = current else {
        return Resolved::NoBase;
    };
    let decoded = percent_decode(path_part);
    let candidate = if let Some(abs) = decoded.strip_prefix('/') {
        match root {
            Some(root) => root.join(abs.trim_start_matches('/')),
            None => return Resolved::Outside,
        }
    } else {
        // From the real location of the current file (as `find_bundle_root`
        // uses it): a document opened through a symlink belongs where its
        // target is, and its links are written relative to that.
        let current = current
            .canonicalize()
            .unwrap_or_else(|_| current.to_path_buf());
        let dir = current.parent().unwrap_or_else(|| Path::new("."));
        dir.join(&decoded)
    };
    let candidate = if candidate.is_dir() {
        let docs = if root.is_some() {
            &DIRECTORY_DOCUMENTS[..1]
        } else {
            &DIRECTORY_DOCUMENTS[..]
        };
        match docs.iter().map(|d| candidate.join(d)).find(|p| p.is_file()) {
            Some(doc) => doc,
            None => return Resolved::Missing,
        }
    } else {
        candidate
    };
    let Ok(path) = candidate.canonicalize() else {
        return Resolved::Missing;
    };
    if let Some(root) = root {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if !path.starts_with(&root) {
            return Resolved::Outside;
        }
    }
    if !path.is_file() || !is_markdown(&path) {
        return Resolved::NotMarkdown;
    }
    Resolved::Doc { path, fragment }
}

/// `scheme:` per RFC 3986 (a letter, then letters, digits, `+`, `-`, `.`).
pub fn has_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// Decode `%XX` escapes; invalid escapes are kept, invalid UTF-8 replaced.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        if let (b'%', Some(v)) = (b, hex) {
            out.push(v);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// GitHub-style heading anchor: lowercase, spaces to `-`, punctuation
/// other than `-` and `_` dropped.
pub fn slug(text: &str) -> String {
    text.trim()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                Some(c.to_lowercase().collect::<String>())
            } else if c == ' ' {
                Some("-".to_owned())
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::source::test_dir;

    fn link(url: &str) -> LinkTarget {
        LinkTarget {
            url: url.to_owned(),
            field: false,
        }
    }

    fn doc(path: PathBuf, fragment: Option<&str>) -> Resolved {
        Resolved::Doc {
            path,
            fragment: fragment.map(str::to_owned),
        }
    }

    /// bundle/{index.md, a.md, my file.md, tables/{index.md, t.md}, img.png}
    /// next to outside.md.
    fn bundle() -> (PathBuf, PathBuf) {
        let dir = test_dir("links");
        let b = dir.join("bundle");
        std::fs::create_dir_all(b.join("tables")).unwrap();
        for f in [
            "index.md",
            "a.md",
            "my file.md",
            "tables/index.md",
            "tables/t.md",
            "img.png",
        ] {
            std::fs::write(b.join(f), "x").unwrap();
        }
        std::fs::write(dir.join("outside.md"), "x").unwrap();
        (dir, b)
    }

    #[test]
    fn test_scheme_and_anchor() {
        let r = resolve(None, &link("https://example.com/a.md"), None);
        assert_eq!(r, Resolved::External("https://example.com/a.md".into()));
        assert_eq!(
            resolve(None, &link("mailto:a@b"), None),
            Resolved::External("mailto:a@b".into())
        );
        assert_eq!(
            resolve(None, &link("#usage"), None),
            Resolved::Anchor("usage".into())
        );
        assert_eq!(resolve(None, &link("a.md"), None), Resolved::NoBase);
        assert_eq!(resolve(None, &link(""), None), Resolved::Missing);
    }

    #[test]
    fn test_relative_absolute_and_directories() {
        let (_, b) = bundle();
        let cur = b.join("tables/t.md");
        let root = Some(b.as_path());
        assert_eq!(
            resolve(Some(&cur), &link("../a.md"), root),
            doc(b.join("a.md"), None)
        );
        assert_eq!(
            resolve(Some(&cur), &link("/a.md#x"), root),
            doc(b.join("a.md"), Some("x"))
        );
        assert_eq!(
            resolve(Some(&cur), &link("./"), root),
            doc(b.join("tables/index.md"), None)
        );
        assert_eq!(
            resolve(Some(&b.join("a.md")), &link("tables/"), root),
            doc(b.join("tables/index.md"), None)
        );
        assert_eq!(
            resolve(Some(&cur), &link("/my%20file.md"), root),
            doc(b.join("my file.md"), None)
        );
        assert_eq!(
            resolve(Some(&cur), &link("/nope.md"), root),
            Resolved::Missing
        );
        assert_eq!(
            resolve(Some(&cur), &link("/img.png"), root),
            Resolved::NotMarkdown
        );
    }

    #[test]
    fn test_bundle_boundary() {
        let (dir, b) = bundle();
        let cur = b.join("a.md");
        let root = Some(b.as_path());
        assert_eq!(
            resolve(Some(&cur), &link("../outside.md"), root),
            Resolved::Outside
        );
        assert_eq!(
            resolve(Some(&cur), &link("/../outside.md"), root),
            Resolved::Outside
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("outside.md"), b.join("sneaky.md")).unwrap();
            assert_eq!(
                resolve(Some(&cur), &link("sneaky.md"), root),
                Resolved::Outside
            );
        }
        // Outside a bundle every local markdown file may be opened, but `/`
        // has no meaning.
        let loose = dir.join("outside.md");
        assert_eq!(
            resolve(Some(&loose), &link("bundle/a.md"), None),
            doc(b.join("a.md"), None)
        );
        assert_eq!(
            resolve(Some(&loose), &link("/a.md"), None),
            Resolved::Outside
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_symlinked_current_file_resolves_from_its_target() {
        // A document opened through a symlink belongs to the bundle of its
        // target, so its relative links resolve from the target's directory,
        // the same location the bundle root is found from.
        let (dir, b) = bundle();
        std::fs::write(b.join("index.md"), "---\nokf_version: \"0.3\"\n---\n").unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let cur = dir.join("notes/t.md");
        std::os::unix::fs::symlink(b.join("tables/t.md"), &cur).unwrap();
        // A decoy next to the symlink must not be picked up.
        std::fs::write(dir.join("notes/index.md"), "x").unwrap();
        let root = crate::okf::find_bundle_root(&cur);
        assert_eq!(root.as_deref(), Some(b.as_path()));
        let root = root.as_deref();
        assert_eq!(
            resolve(Some(&cur), &link("../a.md"), root),
            doc(b.join("a.md"), None)
        );
        assert_eq!(
            resolve(Some(&cur), &link("index.md"), root),
            doc(b.join("tables/index.md"), None)
        );
    }

    #[test]
    fn test_field_fallback_to_root() {
        let (_, b) = bundle();
        let cur = b.join("tables/t.md");
        let root = Some(b.as_path());
        let field = LinkTarget {
            url: "a.md".into(),
            field: true,
        };
        assert_eq!(resolve(Some(&cur), &field, root), doc(b.join("a.md"), None));
        assert_eq!(resolve(Some(&cur), &link("a.md"), root), Resolved::Missing);
    }

    #[test]
    fn test_readme_only_outside_bundles() {
        let dir = test_dir("links-readme");
        std::fs::create_dir_all(dir.join("d")).unwrap();
        std::fs::write(dir.join("d/README.md"), "x").unwrap();
        std::fs::write(dir.join("top.md"), "x").unwrap();
        let cur = dir.join("top.md");
        assert_eq!(
            resolve(Some(&cur), &link("d/"), None),
            doc(dir.join("d/README.md"), None)
        );
        assert_eq!(
            resolve(Some(&cur), &link("d"), Some(&dir)),
            Resolved::Missing
        );
    }

    #[test]
    fn test_slug_and_decode() {
        assert_eq!(slug("Hello, World!"), "hello-world");
        assert_eq!(slug("API v2 — Notes_x"), "api-v2--notes_x");
        assert_eq!(percent_decode("a%20b%zz%"), "a b%zz%");
        assert!(has_scheme("HTTPS://x"));
        assert!(!has_scheme("dir/a:b.md"));
        assert!(!has_scheme("1http:x"));
    }
}
