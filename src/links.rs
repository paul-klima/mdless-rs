//! Resolving link targets to local documents (OKF v0.3 §6 rules).
//!
//! A target with a URI scheme is external. `/x` resolves from the bundle
//! root, anything else from the directory of the current file (where a
//! symlink to it points, like the bundle root). Inside an
//! OKF bundle nothing outside the bundle root is opened (also not through
//! `..` or symlinks); outside a bundle every local markdown file may be
//! opened. Broken links are not errors, they resolve to [`Resolved::Missing`].

use std::path::{Path, PathBuf};

use crate::source::DIRECTORY_DOCUMENTS;
use crate::width;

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
    if !within_root(&path, root) {
        return Resolved::Outside;
    }
    if !path.is_file() || !is_markdown(&path) {
        return Resolved::NotMarkdown;
    }
    Resolved::Doc { path, fragment }
}

/// Whether the canonical `path` lies inside the bundle `root` (always
/// true outside a bundle).
fn within_root(path: &Path, root: Option<&Path>) -> bool {
    root.is_none_or(|root| {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        path.starts_with(&root)
    })
}

/// Check a document again before showing it from the back stack: where
/// `path` leads now (symlinks followed) must still be a file inside the
/// bundle `root`. Returns that real path.
pub fn recheck(path: &Path, root: Option<&Path>) -> Result<PathBuf, &'static str> {
    let real = path.canonicalize().map_err(|_| "not found")?;
    if !within_root(&real, root) {
        return Err("outside the bundle");
    }
    if !real.is_file() {
        return Err("not a file");
    }
    Ok(real)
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

// ---------------------------------------------------------------------------
// Hosts: does the link text claim another address than the target?
// ---------------------------------------------------------------------------

/// Bare-domain texts with these endings are file names, not addresses.
const FILE_ENDINGS: [&str; 30] = [
    "md", "markdown", "rs", "toml", "txt", "json", "yaml", "yml", "lock", "html", "htm", "py",
    "js", "ts", "sh", "png", "jpg", "jpeg", "svg", "gif", "pdf", "go", "rb", "css", "xml", "csv",
    "log", "zip", "gz", "tar",
];

/// The scheme and authority of `scheme://authority/…`. The authority ends
/// at `/`, `?`, `#` or `\` (browsers treat `\` as `/` in web URLs).
fn authority(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if !has_scheme(&format!("{scheme}:")) || scheme.contains(':') {
        return None;
    }
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    Some((scheme, rest.get(..end)?))
}

/// The host of an authority, without userinfo (up to the last `@`) and port.
fn authority_host(authority: &str) -> &str {
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host.starts_with('[') {
        host.find(']').and_then(|i| host.get(..=i)).unwrap_or(host)
    } else {
        host.split_once(':').map_or(host, |(h, _)| h)
    }
}

/// The address lists of a `mailto:` URL as written: the part before `?`
/// and the `to`, `cc` and `bcc` fields. `None` if it is no `mailto:` URL.
fn mailto_lists(url: &str) -> Option<Vec<&str>> {
    let scheme = url.get(..7)?;
    if !scheme.eq_ignore_ascii_case("mailto:") {
        return None;
    }
    let rest = url.get(7..)?;
    let rest = rest.split_once('#').map_or(rest, |(r, _)| r);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut lists = vec![path];
    for field in query.split('&') {
        if is_recipient_field(field) {
            lists.push(field.split_once('=').map_or("", |(_, v)| v));
        }
    }
    Some(lists)
}

/// A `mailto:` query field that adds recipients (`to`, `cc`, `bcc`).
fn is_recipient_field(field: &str) -> bool {
    let name = field.split_once('=').map_or(field, |(n, _)| n);
    let name = percent_decode(name);
    ["to", "cc", "bcc"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// Every recipient of a `mailto:` URL (see [`mailto_lists`]),
/// percent-decoded, in order. `None` if it is no `mailto:` URL.
fn mailto_recipients(url: &str) -> Option<Vec<String>> {
    let lists = mailto_lists(url)?;
    Some(
        lists
            .iter()
            .flat_map(|list| {
                percent_decode(list)
                    .split(',')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect(),
    )
}

/// The domain of an e-mail address (`Name <a@b>` too); empty if none.
fn address_domain(address: &str) -> &str {
    address
        .rsplit_once('@')
        .map_or("", |(_, d)| d.trim_end_matches('>').trim())
}

/// The host as written: the authority host.
fn raw_host(url: &str) -> Option<&str> {
    authority(url)
        .map(|(_, a)| authority_host(a))
        .filter(|h| !h.is_empty())
}

/// The hosts as written: the authority host, or the domain of every
/// `mailto:` recipient (empty for a recipient without one).
fn raw_hosts(url: &str) -> Vec<String> {
    mailto_recipients(url).map_or_else(
        || raw_host(url).map(str::to_owned).into_iter().collect(),
        |recipients| {
            recipients
                .iter()
                .map(|a| address_domain(a).to_owned())
                .collect()
        },
    )
}

/// True if the target hides its real host: userinfo (`user@host`) or a `\`
/// in the authority, or a non-ASCII or percent-encoded host.
pub fn deceptive_host(url: &str) -> bool {
    let url = url.trim();
    let tricky_authority = url.split_once("://").is_some_and(|(_, rest)| {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        rest.get(..end).is_some_and(|a| a.contains(['@', '\\']))
    }) && authority(url).is_some();
    // A raw `mailto:` domain with `%` is encoded, like an authority host.
    let encoded_mailto = mailto_lists(url).is_some_and(|lists| {
        lists
            .iter()
            .flat_map(|l| l.split(','))
            .any(|a| address_domain(a).contains('%'))
    });
    tricky_authority
        || encoded_mailto
        || raw_hosts(url)
            .iter()
            .any(|h| !h.is_ascii() || h.contains('%'))
}

/// Lowercase, without a trailing dot and a leading `www.`.
fn normalize_host(host: &str) -> String {
    let lower = with_dots(host).to_lowercase();
    let trimmed = lower.strip_suffix('.').unwrap_or(&lower);
    trimmed.strip_prefix("www.").unwrap_or(trimmed).to_owned()
}

/// The normalized host a link target leads to: `None` without a host, or
/// for a `mailto:` URL whose recipients are not all on one host.
pub fn target_host(url: &str) -> Option<String> {
    let mut hosts = raw_hosts(url.trim())
        .into_iter()
        .map(|h| normalize_host(&h));
    let first = hosts.next().filter(|h| !h.is_empty())?;
    hosts.all(|h| h == first).then_some(first)
}

/// `label.label.tld`: at least two non-empty labels of letters, digits and
/// `-`, the last one alphabetic and two or more characters long.
fn looks_like_domain(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = host.split('.').collect();
    let valid = |l: &&str| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-');
    labels.len() >= 2
        && labels.iter().all(valid)
        && labels
            .last()
            .is_some_and(|tld| tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic))
}

/// Full stops that browsers read as `.` in a host (IDNA) as `.`.
fn with_dots(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{3002}' | '\u{ff0e}' | '\u{ff61}' => '.',
            c => c,
        })
        .collect()
}

/// Quotes and brackets around an address in link text, and punctuation
/// after it: `"…"`, `(…)`, `<…>`, `‹…›`, `….`, `…!`.
const fn is_wrapping(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '.' | ',' | ';' | ':'
            | '!' | '?' | '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201f}' | '\u{2039}' | '\u{203a}'
            | '\u{300c}'..='\u{300f}' | '\u{ff08}' | '\u{ff09}' | '\u{ff01}' | '\u{ff0c}'
    )
}

/// The host that link text claims as its address: a URL, a `www.` or bare
/// domain, or an e-mail address. `None` for ordinary text and file names.
pub fn claimed_host(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let text = with_dots(text);
    // (`::1` starts with what is otherwise punctuation.)
    if let Ok(ip) = text
        .trim_matches(|c| c != ':' && is_wrapping(c))
        .parse::<std::net::Ipv6Addr>()
    {
        return Some(format!("[{ip}]"));
    }
    let text = text.trim_matches(is_wrapping);
    if text.contains("://") || mailto_lists(text).is_some() {
        return target_host(text);
    }
    let (domain, email) = match text.rsplit_once('@') {
        Some((_, d)) => (d, true),
        None => (text, false),
    };
    let end = domain
        .find(['/', '?', '#', ':', '\\'])
        .unwrap_or(domain.len());
    let host = domain.get(..end)?;
    let ip = host.parse::<std::net::Ipv4Addr>().is_ok();
    if !ip && !looks_like_domain(host) {
        return None;
    }
    let host = normalize_host(host);
    let explicit = email
        || ip
        || text
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("www."));
    let file_name = host
        .rsplit('.')
        .next()
        .is_some_and(|tld| FILE_ENDINGS.contains(&tld));
    (explicit || !file_name).then_some(host)
}

/// True if the link text claims an address (see [`claimed_host`]) on
/// another host than the target's, so the target must be shown.
pub fn text_misleads(text: &str, url: &str) -> bool {
    claimed_host(text).is_some_and(|claimed| target_host(url).is_none_or(|t| t != claimed))
}

// ---------------------------------------------------------------------------
// Describing a target for the status bar
// ---------------------------------------------------------------------------

/// Punycode (RFC 3492) of one label, without the `xn--` prefix. `None` on
/// overflow (absurdly long labels).
#[allow(clippy::integer_division)]
fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;

    const fn adapt(delta: u32, points: u32, first: bool) -> u32 {
        let mut delta = if first { delta / DAMP } else { delta / 2 };
        delta += delta / points;
        let mut step = 0;
        while delta > ((BASE - T_MIN) * T_MAX) / 2 {
            delta /= BASE - T_MIN;
            step += BASE;
        }
        step + (BASE - T_MIN + 1) * delta / (delta + SKEW)
    }
    fn digit(value: u32) -> Option<char> {
        let value = u8::try_from(value).ok().filter(|&v| v < 36)?;
        Some(char::from(if value < 26 {
            b'a' + value
        } else {
            b'0' + value - 26
        }))
    }

    let input: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = u32::try_from(out.len()).ok()?;
    let total = u32::try_from(input.len()).ok()?;
    if basic > 0 {
        out.push('-');
    }
    let (mut code, mut delta, mut bias, mut handled) = (128_u32, 0_u32, 72_u32, basic);
    while handled < total {
        let next = input.iter().copied().filter(|&cp| cp >= code).min()?;
        delta = delta.checked_add((next - code).checked_mul(handled + 1)?)?;
        code = next;
        for &cp in &input {
            if cp < code {
                delta = delta.checked_add(1)?;
            }
            if cp == code {
                let mut rest = delta;
                let mut step = BASE;
                loop {
                    let threshold = if step <= bias {
                        T_MIN
                    } else {
                        (step - bias).min(T_MAX)
                    };
                    if rest < threshold {
                        break;
                    }
                    out.push(digit(threshold + (rest - threshold) % (BASE - threshold))?);
                    rest = (rest - threshold) / (BASE - threshold);
                    step += BASE;
                }
                out.push(digit(rest)?);
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        code = code.checked_add(1)?;
    }
    Some(out)
}

/// The longest DNS host name and label, in bytes.
const MAX_HOST: usize = 253;
const MAX_LABEL: usize = 63;

/// The host in ASCII: lowercase, non-ASCII labels as `xn--` punycode (no
/// full IDNA mapping, enough to tell look-alikes apart). `None` for a host
/// too long for DNS (checked before encoding, which is quadratic in the
/// label length).
fn ascii_host(host: &str) -> Option<String> {
    if host.len() > MAX_HOST {
        return None;
    }
    let ascii = host
        .split('.')
        .map(|label| {
            let label = label.to_lowercase();
            if label.is_ascii() {
                Some(label)
            } else {
                punycode(&label).map(|p| format!("xn--{p}"))
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let valid = ascii.iter().all(|l| l.len() <= MAX_LABEL);
    let ascii = ascii.join(".");
    (valid && ascii.len() <= MAX_HOST).then_some(ascii)
}

/// `s` shortened to `max` cells by replacing its middle with `…`.
#[allow(clippy::integer_division)]
fn truncate_middle(s: &str, max: usize) -> String {
    if width::width(s) <= max {
        return s.to_owned();
    }
    let room = max.saturating_sub(1);
    let tail_room = room / 2;
    let (head, _) = width::fit_prefix(s, room - tail_room);
    let (tail, _) = width::fit_suffix(s, tail_room);
    format!("{head}…{tail}")
}

/// A link target for the status bar, at most `max` cells wide if its
/// `scheme://host:port` (or every `mailto:` recipient) fits: that part is
/// never cut, userinfo is left out, a non-ASCII host is shown as punycode,
/// the path is cut in the middle. Userinfo, non-ASCII, percent-encoded and
/// invalid hosts are flagged in front.
#[cfg(test)]
pub fn describe_target(url: &str, max: usize) -> String {
    describe_target_kept(url, max).0
}

/// [`describe_target`], and the width of its start that must stay
/// visible (the flags and the host part).
pub fn describe_target_kept(url: &str, max: usize) -> (String, usize) {
    let url = url.trim();
    let mut flags = Vec::new();
    let (head, path) = if let Some((scheme, auth)) = authority(url) {
        let host = authority_host(auth);
        let after_at = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
        let port = after_at.get(host.len()..).unwrap_or_default();
        if auth.contains('@') {
            flags.push("userinfo");
        }
        if !host.is_ascii() {
            flags.push("non-ASCII host");
        }
        let shown = if host.is_ascii() && host.len() <= MAX_HOST {
            Some(host.to_owned())
        } else {
            ascii_host(host)
        };
        if host.contains('%') {
            flags.push("encoded host");
        }
        // No valid host name: shown shortened (it cannot be reached).
        let shown = shown.unwrap_or_else(|| {
            flags.push("invalid host");
            truncate_middle(host, 24)
        });
        let rest = url.get(scheme.len() + 3 + auth.len()..).unwrap_or_default();
        (format!("{scheme}://{shown}{port}"), rest.to_owned())
    } else if let Some(recipients) = mailto_recipients(url) {
        if recipients.iter().any(|a| !address_domain(a).is_ascii()) {
            flags.push("non-ASCII host");
        }
        // Every recipient; if they do not fit, at least every domain.
        let full = format!("mailto:{}", recipients.join(", "));
        let head = if width::width(&full) <= max {
            full
        } else {
            let mut domains: Vec<&str> = Vec::new();
            for domain in recipients.iter().map(|a| address_domain(a)) {
                if !domains.contains(&domain) {
                    domains.push(domain);
                }
            }
            let short: Vec<String> = domains.iter().map(|d| format!("…@{d}")).collect();
            format!("mailto:{}", short.join(", "))
        };
        // The other fields (subject, body) after them.
        let query = url.split_once('?').map_or("", |(_, q)| q);
        let query = query.split_once('#').map_or(query, |(q, _)| q);
        let others: Vec<&str> = query
            .split('&')
            .filter(|f| !f.is_empty() && !is_recipient_field(f))
            .collect();
        let rest = if others.is_empty() {
            String::new()
        } else {
            format!("?{}", others.join("&"))
        };
        (head, rest)
    } else {
        (String::new(), url.to_owned())
    };
    let prefix = if flags.is_empty() {
        String::new()
    } else {
        format!("({}) ", flags.join(", "))
    };
    // At least one cell: `/` or `…` after a host that already fills `max`.
    let room = max
        .saturating_sub(width::width(&prefix) + width::width(&head))
        .max(1);
    let path = truncate_middle(&path, room);
    let keep = width::width(&prefix) + width::width(&head);
    (format!("{prefix}{head}{path}"), keep)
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

    #[test]
    fn test_target_host() {
        for (url, host) in [
            ("https://evil.example/login", Some("evil.example")),
            ("HTTPS://WWW.Evil.Example./x", Some("evil.example")),
            ("https://bank.example:x@evil.example/", Some("evil.example")),
            ("https://evil.example:8443?q", Some("evil.example")),
            ("http://[::1]:80/", Some("[::1]")),
            ("https://evil.example\\@bank.example/", Some("evil.example")),
            (
                "mailto:attacker@evil.example?subject=hi",
                Some("evil.example"),
            ),
            ("MAILTO:a@Evil.Example", Some("evil.example")),
            // Every recipient counts: one host only if they all share it.
            ("mailto:a@bank.example,b@bank.example", Some("bank.example")),
            ("mailto:a@bank.example?cc=x@evil.example", None),
            ("mailto:a@bank.example?bcc=x%40evil.example", None),
            ("mailto:x@evil.example,a@bank.example", None),
            ("mailto:?to=a@bank.example&CC=x@evil.example", None),
            (
                "mailto:a@bank.example?subject=x@evil.example",
                Some("bank.example"),
            ),
            ("mailto:a@bank.example?to=local", None),
            ("file:///etc/passwd", None),
            ("notes.md", None),
            ("javascript:alert(1)", None),
        ] {
            assert_eq!(target_host(url).as_deref(), host, "{url}");
        }
    }

    #[test]
    fn test_claimed_host() {
        for (text, host) in [
            ("https://bank.example", Some("bank.example")),
            ("https://bank.example/login?a", Some("bank.example")),
            ("bank.example", Some("bank.example")),
            ("Bank.Example.", Some("bank.example")),
            ("www.bank.example/path", Some("bank.example")),
            ("support@bank.example", Some("bank.example")),
            ("mailto:support@bank.example", Some("bank.example")),
            ("http://localhost:8080", Some("localhost")),
            ("b\u{430}nk.example", Some("b\u{430}nk.example")),
            // Wrapped in quotes, brackets or punctuation.
            ("\"https://bank.example\"", Some("bank.example")),
            ("(bank.example)", Some("bank.example")),
            ("<bank.example>", Some("bank.example")),
            ("\u{2039}bank.example\u{203a}", Some("bank.example")),
            ("\u{201c}www.bank.example\u{201d}", Some("bank.example")),
            ("bank.example.", Some("bank.example")),
            ("bank.example!", Some("bank.example")),
            ("(www.bank.example)", Some("bank.example")),
            ("[support@bank.example];", Some("bank.example")),
            ("'mailto:support@bank.example'", Some("bank.example")),
            // Full stops that browsers read as dots.
            ("bank\u{3002}example", Some("bank.example")),
            ("bank\u{ff0e}example", Some("bank.example")),
            // IP literals.
            ("127.0.0.1", Some("127.0.0.1")),
            ("(10.0.0.1)", Some("10.0.0.1")),
            ("[::1]", Some("[::1]")),
            ("(README.md)", None),
            ("\"docs\"", None),
            ("1.2.3", None),
            ("your bank", None),
            ("Visit bank.example", None),
            ("docs", None),
            ("@paul", None),
            ("v1.2.3", None),
            ("e.g.", None),
            ("README.md", None),
            ("Cargo.toml", None),
            ("Node.js", None),
            ("docs/README.md", None),
            ("", None),
        ] {
            assert_eq!(claimed_host(text).as_deref(), host, "{text:?}");
        }
    }

    #[test]
    fn test_text_misleads() {
        for (text, url, misleads) in [
            ("https://bank.example", "https://evil.example/login", true),
            ("bank.example", "https://evil.example/", true),
            ("your bank", "https://evil.example/", false),
            ("https://same.example", "https://same.example", false),
            ("same.example", "https://www.same.example/other/path", false),
            (
                "https://bank.example",
                "https://bank.example:x@evil.example/",
                true,
            ),
            ("https://bank.example", "https://b\u{430}nk.example/", true),
            ("support@bank.example", "mailto:attacker@evil.example", true),
            ("support@bank.example", "mailto:help@bank.example", false),
            (
                "support@bank.example",
                "mailto:support@bank.example?cc=x@evil.example",
                true,
            ),
            (
                "support@bank.example",
                "mailto:x@evil.example,support@bank.example",
                true,
            ),
            (
                "support@bank.example",
                "mailto:support@bank.example?to=x%40evil.example",
                true,
            ),
            (
                "support@bank.example",
                "mailto:support@bank.example?subject=hi&cc=help@bank.example",
                false,
            ),
            ("bank.example", "file:///etc/passwd", true),
            ("docs", "file:///etc/passwd", false),
            ("\"https://bank.example\"", "https://evil.example/a", true),
            ("(bank.example)", "https://evil.example/b", true),
            ("<bank.example>", "https://evil.example/", true),
            (
                "\u{2039}bank.example\u{203a}",
                "https://evil.example/e",
                true,
            ),
            ("bank\u{3002}example", "https://evil.example/d", true),
            ("bank\u{3002}example", "https://bank.example/", false),
            ("127.0.0.1", "https://evil.example/g", true),
            ("127.0.0.1", "http://127.0.0.1:8080/", false),
            ("[::1]", "http://[::1]/", false),
            ("(www.bank.example)", "https://bank.example/", false),
            ("bank.example.", "https://www.bank.example/", false),
        ] {
            assert_eq!(text_misleads(text, url), misleads, "{text:?} -> {url}");
        }
    }

    #[test]
    fn test_punycode() {
        for (label, encoded) in [
            ("b\u{430}nk", Some("bnk-6cd")),
            ("m\u{fc}nchen", Some("mnchen-3ya")),
            ("\u{fc}", Some("tda")),
            ("\u{4f8b}\u{3048}", Some("r8jz45g")),
        ] {
            assert_eq!(punycode(label).as_deref(), encoded, "{label}");
        }
        assert_eq!(
            ascii_host("b\u{430}nk.Example").as_deref(),
            Some("xn--bnk-6cd.example")
        );
        // No DNS host is longer than 253 bytes or has a label over 63.
        assert_eq!(
            ascii_host(&format!("{}.example", "\u{fc}".repeat(64))),
            None
        );
        assert_eq!(ascii_host(&"\u{fc}.".repeat(130)), None);
    }

    #[test]
    fn test_describe_huge_host_quickly() {
        // Dense consecutive code points made punycode quadratic.
        let label: String = (0x4e00..0x4e00 + 20_000)
            .filter_map(char::from_u32)
            .collect();
        let url = format!("https://{}.example/a", label.repeat(30));
        let start = std::time::Instant::now();
        let got = describe_target(&url, 60);
        assert!(start.elapsed().as_millis() < 1000, "{:?}", start.elapsed());
        assert!(
            got.starts_with("(non-ASCII host, invalid host) https://"),
            "{got}"
        );
        assert!(crate::width::width(&got) <= 80, "{got}");
        let long_ascii = format!("https://{}.example/", "a".repeat(300));
        let got = describe_target(&long_ascii, 60);
        assert!(got.starts_with("(invalid host) https://aaa"), "{got}");
        assert!(crate::width::width(&got) <= 80, "{got}");
    }

    #[test]
    fn test_describe_target() {
        let long_userinfo = format!(
            "https://bank.example.com%2F{}:pw@evil.example/",
            "a".repeat(80)
        );
        let long_path = format!("https://evil.example/{}/end.html", "p".repeat(100));
        for (url, max, expected) in [
            (
                "https://evil.example/login",
                60,
                "https://evil.example/login".to_owned(),
            ),
            (
                "https://bank.example:x@evil.example/",
                60,
                "(userinfo) https://evil.example/".to_owned(),
            ),
            (
                &long_userinfo,
                40,
                "(userinfo) https://evil.example/".to_owned(),
            ),
            (
                "https://b\u{430}nk.example/",
                60,
                "(non-ASCII host) https://xn--bnk-6cd.example/".to_owned(),
            ),
            (
                "https://b%61nk.example:8443/x",
                60,
                "(encoded host) https://b%61nk.example:8443/x".to_owned(),
            ),
            (
                &long_path,
                40,
                "https://evil.example/ppppppppp…/end.html".to_owned(),
            ),
            (
                "https://evil.example/abc",
                10,
                "https://evil.example…".to_owned(),
            ),
            ("notes/a.md", 60, "notes/a.md".to_owned()),
            (
                "mailto:support@b\u{430}nk.example",
                60,
                "(non-ASCII host) mailto:support@b\u{430}nk.example".to_owned(),
            ),
        ] {
            let got = describe_target(url, max);
            assert_eq!(got, expected, "{url}");
        }
        // Every mailto recipient is shown (cc, bcc, to and comma lists).
        assert_eq!(
            describe_target("mailto:support@bank.example?cc=x@evil.example", 60),
            "mailto:support@bank.example, x@evil.example"
        );
        assert_eq!(
            describe_target("mailto:x@evil.example,a@bank.example?subject=Hi", 60),
            "mailto:x@evil.example, a@bank.example?subject=Hi"
        );
        // The recipient's domain is never cut, only the other fields.
        let long = "mailto:help@evil.example?subject=Your%20account%20needs%20verification";
        let (got, keep) = describe_target_kept(long, 30);
        assert!(got.starts_with("mailto:help@evil.example?"), "{got}");
        assert!(got.contains('…'), "{got}");
        assert_eq!(keep, "mailto:help@evil.example".len());
        // Never longer than `max` when the host fits.
        for max in 22..80 {
            let got = describe_target(&long_path, max);
            assert!(got.starts_with("https://evil.example/"), "{got}");
            assert!(crate::width::width(&got) <= max, "{max}: {got}");
        }
    }
}
