//! Frontmatter model for OKF (Open Knowledge Format) documents.
//!
//! Reads the fields of OKF v0.1–v0.3 that a pager shows in its collapsed
//! frontmatter header: identity (`type`, `title`, `okf_version`), lifecycle
//! (`status`, `superseded_by`, `stale_after`) and trust (`generated`,
//! `verified`). Every field is optional and parsing is tolerant: an
//! unparseable block yields `Meta { parsed: false, .. }` and the raw text is
//! shown instead. Also finds the root of the bundle a file belongs to.

use std::cell::OnceCell;
use std::io::Read;
use std::path::{Path, PathBuf};

use saphyr::{LoadableYamlNode, MarkedYaml, Scalar, YamlData};

/// A concept's `status` (absent means stable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Stable,
    Draft,
    Deprecated,
    /// An unknown value, shown as is and never treated as stable.
    Other(String),
}

/// Whether `stale_after` has passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staleness {
    Fresh,
    Stale,
    /// Not a timestamp; never treated as fresh.
    Malformed,
}

/// Trust tier from the current verification events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Unverified,
    MachineConfirmed,
    HumanReviewed,
}

impl Trust {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::MachineConfirmed => "machine-confirmed",
            Self::HumanReviewed => "human-reviewed",
        }
    }
}

/// What the pager shows about a frontmatter block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    /// The block parsed as a YAML mapping.
    pub parsed: bool,
    /// It carries `type` or `okf_version` (an OKF concept or bundle root).
    pub okf: bool,
    /// The `type` value.
    pub kind: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub okf_version: Option<String>,
    pub status: Status,
    pub superseded_by: Option<String>,
    pub stale: Option<Staleness>,
    pub trust: Option<Trust>,
    /// Number of top-level keys.
    pub key_count: usize,
}

impl Meta {
    /// Parse a frontmatter block (without the `---` fences). `now` is the
    /// current time in Unix seconds, for `stale_after`.
    pub fn parse(raw: &str, now: i64) -> Self {
        let mut meta = Self {
            parsed: false,
            okf: false,
            kind: None,
            title: None,
            description: None,
            okf_version: None,
            status: Status::Stable,
            superseded_by: None,
            stale: None,
            trust: None,
            key_count: 0,
        };
        let Some(root) = load_mapping(raw) else {
            return meta;
        };
        let YamlData::Mapping(map) = &root.data else {
            return meta;
        };
        let src = Source::new(raw);
        let get = |key: &str| root.data.as_mapping_get(key).filter(|v| !is_empty(v));
        let text = |key: &str| get(key).and_then(|v| src.scalar_text(v));

        meta.parsed = true;
        meta.key_count = map.len();
        meta.kind = text("type");
        meta.title = text("title");
        meta.description = text("description");
        meta.okf_version = text("okf_version");
        meta.okf = meta.kind.is_some() || meta.okf_version.is_some();
        meta.status = match text("status").as_deref() {
            None | Some("stable") => Status::Stable,
            Some("draft") => Status::Draft,
            Some("deprecated") => Status::Deprecated,
            Some(other) => Status::Other(other.to_owned()),
        };
        meta.superseded_by = text("superseded_by");
        meta.stale =
            get("stale_after").map(|v| match src.scalar_text(v).and_then(|s| timestamp(&s)) {
                Some(t) if now >= t => Staleness::Stale,
                Some(_) => Staleness::Fresh,
                None => Staleness::Malformed,
            });

        // v0.2+: `generated.at`; v0.1: `timestamp`.
        let generated = get("generated");
        let generated_at = generated
            .and_then(|g| untag(g).data.as_mapping_get("at"))
            .or_else(|| get("timestamp"))
            .and_then(|v| src.scalar_text(v));
        let verified = get("verified");
        if generated.is_some() || verified.is_some() {
            meta.trust = Some(trust(&src, generated_at.as_deref(), verified));
        }
        meta
    }
}

/// How deep [`field_values`] looks into nested mappings and lists.
const MAX_FIELD_DEPTH: usize = 32;

/// A scalar value of one of `keys`, found anywhere in a frontmatter block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldValue {
    /// The line (0-based, in the block) where the key is written.
    pub line: usize,
    pub key: String,
    /// The parsed value (quotes, escapes, comments and block scalars resolved).
    pub value: String,
}

/// The scalar values of `keys` at any depth of a frontmatter block, in
/// document order; empty if the block does not parse as a mapping.
pub fn field_values(raw: &str, keys: &[&str]) -> Vec<FieldValue> {
    fn walk(
        src: &Source<'_>,
        node: &Node<'_>,
        keys: &[&str],
        depth: usize,
        out: &mut Vec<FieldValue>,
    ) {
        // Bounded recursion: `- - - - …` nests a level per two characters.
        let Some(depth) = depth.checked_sub(1) else {
            return;
        };
        match &untag(node).data {
            YamlData::Mapping(map) => {
                for (key, value) in map {
                    let name = match &untag(key).data {
                        YamlData::Value(Scalar::String(s)) => Some(s.as_ref()),
                        _ => None,
                    };
                    if let Some(name) = name.filter(|n| keys.contains(n))
                        && !is_empty(value)
                        && let Some(text) = src.scalar_text(value)
                    {
                        out.push(FieldValue {
                            line: key.span.start.line().saturating_sub(1),
                            key: name.to_owned(),
                            value: text,
                        });
                    }
                    walk(src, value, keys, depth, out);
                }
            }
            YamlData::Sequence(seq) => {
                for item in seq {
                    walk(src, item, keys, depth, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(root) = load_mapping(raw) {
        walk(&Source::new(raw), &root, keys, MAX_FIELD_DEPTH, &mut out);
    }
    out
}

/// The trust tier: only events at or after the last meaningful change count.
/// Without a `generated.at` there is no change to be older than, so every
/// event counts; an unreadable `generated.at` makes no event provably
/// current.
fn trust(src: &Source<'_>, generated_at: Option<&str>, verified: Option<&Node<'_>>) -> Trust {
    let since = match generated_at {
        None => None,
        Some(s) => match timestamp(s) {
            Some(t) => Some(t),
            None => return Trust::Unverified,
        },
    };
    let mut tier = Trust::Unverified;
    for event in items(verified) {
        let field = |key: &str| {
            event
                .data
                .as_mapping_get(key)
                .and_then(|v| src.scalar_text(v))
        };
        let by = field("by");
        let at = field("at").and_then(|s| timestamp(&s));
        let (Some(by), Some(at)) = (by, at) else {
            continue;
        };
        if since.is_some_and(|since| at < since) {
            continue;
        }
        if by.starts_with("human:") {
            return Trust::HumanReviewed;
        }
        tier = Trust::MachineConfirmed;
    }
    tier
}

/// A YAML node with its position in the frontmatter source.
type Node<'y> = MarkedYaml<'y>;

/// The items of a list field; a single value is a one-item list.
fn items<'a, 'y>(value: Option<&'a Node<'y>>) -> Vec<&'a Node<'y>> {
    match value.map(untag) {
        None => Vec::new(),
        Some(Node {
            data: YamlData::Sequence(seq),
            ..
        }) => seq.iter().map(untag).collect(),
        Some(other) => vec![other],
    }
}

/// Parse the first YAML document; `None` unless it is a mapping.
fn load_mapping(raw: &str) -> Option<Node<'_>> {
    let docs = Node::load_from_str(raw).ok()?;
    let doc = docs.into_iter().next()?;
    matches!(doc.data, YamlData::Mapping(_)).then_some(doc)
}

fn untag<'a, 'y>(value: &'a Node<'y>) -> &'a Node<'y> {
    match &value.data {
        YamlData::Tagged(_, inner) => untag(inner),
        _ => value,
    }
}

/// Null and empty values count as absent.
fn is_empty(value: &Node<'_>) -> bool {
    match &untag(value).data {
        YamlData::Value(Scalar::Null) => true,
        YamlData::Value(Scalar::String(s)) => s.trim().is_empty(),
        YamlData::Sequence(seq) => seq.is_empty(),
        YamlData::Mapping(map) => map.is_empty(),
        _ => false,
    }
}

/// The frontmatter text the nodes were loaded from.
struct Source<'s> {
    text: &'s str,
    /// Character-to-byte index, built on first use.
    index: OnceCell<CharIndex>,
}

/// How [`Source::byte`] finds the byte offset of a character index.
enum CharIndex {
    /// ASCII text: characters are bytes.
    Ascii,
    /// The byte offset of every [`CHECKPOINT`]th character (and of the end).
    Checkpoints(Vec<usize>),
}

/// Characters between two entries of [`CharIndex::Checkpoints`].
const CHECKPOINT: usize = 64;

impl<'s> Source<'s> {
    const fn new(text: &'s str) -> Self {
        Self {
            text,
            index: OnceCell::new(),
        }
    }

    /// A scalar as text; `None` for collections and null. Numbers and
    /// booleans are shown as written (`007`, `1.0`, `True`), not as
    /// re-formatted values.
    fn scalar_text(&self, value: &Node<'_>) -> Option<String> {
        let value = untag(value);
        let text = match &value.data {
            YamlData::Value(Scalar::String(s)) | YamlData::Representation(s, ..) => s.to_string(),
            YamlData::Value(
                scalar @ (Scalar::Integer(_) | Scalar::FloatingPoint(_) | Scalar::Boolean(_)),
            ) => self
                .written(value)
                // The source text, if it still reads as this value (an alias
                // has the span of `*name`, not of the value).
                .filter(|w| Scalar::parse_from_cow((*w).into()) == *scalar)
                .map_or_else(|| scalar_to_string(scalar), str::to_owned),
            _ => return None,
        };
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// The source text of a node (spans count characters, not bytes).
    fn written(&self, node: &Node<'_>) -> Option<&'s str> {
        let start = self.byte(node.span.start.index())?;
        let end = self.byte(node.span.end.index())?;
        self.text.get(start..end).map(str::trim)
    }

    /// The byte offset of character `chars` (the text length just past the
    /// last one). Walks at most [`CHECKPOINT`] characters, so reading every
    /// scalar of a large block stays linear.
    #[allow(clippy::integer_division)]
    fn byte(&self, chars: usize) -> Option<usize> {
        let index = self.index.get_or_init(|| {
            if self.text.is_ascii() {
                CharIndex::Ascii
            } else {
                CharIndex::Checkpoints(
                    self.text
                        .char_indices()
                        .map(|(i, _)| i)
                        .chain(std::iter::once(self.text.len()))
                        .step_by(CHECKPOINT)
                        .collect(),
                )
            }
        });
        match index {
            CharIndex::Ascii => (chars <= self.text.len()).then_some(chars),
            CharIndex::Checkpoints(offsets) => {
                let from = *offsets.get(chars / CHECKPOINT)?;
                let rest = self.text.get(from..)?;
                rest.char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(rest.len()))
                    .nth(chars % CHECKPOINT)
                    .map(|i| from + i)
            }
        }
    }
}

fn scalar_to_string(scalar: &Scalar<'_>) -> String {
    match scalar {
        Scalar::Integer(i) => i.to_string(),
        Scalar::FloatingPoint(f) => f.to_string(),
        Scalar::Boolean(b) => b.to_string(),
        Scalar::String(s) => s.to_string(),
        Scalar::Null => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Timestamps
// ---------------------------------------------------------------------------

/// The current time in Unix seconds (0 if the clock is before 1970).
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Parse an RFC 3339 date-time or a date (`YYYY-MM-DD`, the start of that
/// UTC day) into Unix seconds.
pub fn timestamp(s: &str) -> Option<i64> {
    let s = s.trim();
    let date = s.get(..10)?;
    let rest = s.get(10..)?;
    let days = date_days(date)?;
    if rest.is_empty() {
        return Some(days * 86_400);
    }
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let hour = two_digits(rest.get(0..2)?)?;
    let minute = two_digits(rest.get(3..5)?)?;
    let second = two_digits(rest.get(6..8)?)?;
    if rest.get(2..3)? != ":" || rest.get(5..6)? != ":" || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut zone = rest.get(8..)?;
    if let Some(frac) = zone.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        zone = frac.get(digits..)?;
    }
    let offset = match zone {
        "Z" | "z" => 0,
        _ => {
            let sign = match zone.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            if zone.len() != 6 || zone.get(3..4)? != ":" {
                return None;
            }
            let (oh, om) = (two_digits(zone.get(1..3)?)?, two_digits(zone.get(4..6)?)?);
            if oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
    };
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

fn two_digits(s: &str) -> Option<i64> {
    if s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

/// Days since 1970-01-01 for `YYYY-MM-DD` (proleptic Gregorian calendar).
fn date_days(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let year: i64 = s
        .get(0..4)
        .filter(|y| y.bytes().all(|c| c.is_ascii_digit()))?
        .parse()
        .ok()?;
    let month = two_digits(s.get(5..7)?)?;
    let day = two_digits(s.get(8..10)?)?;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let month_len = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if day < 1 || day > month_len {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2).div_euclid(5) + day - 1;
    let doe = yoe * 365 + yoe.div_euclid(4) - yoe.div_euclid(100) + doy;
    Some(era * 146_097 + doe - 719_468)
}

// ---------------------------------------------------------------------------
// Bundles
// ---------------------------------------------------------------------------

/// The root of the OKF bundle containing `file`: the nearest ancestor
/// directory whose `index.md` declares `okf_version`.
///
/// Fails closed: an `index.md` that might declare it (one that cannot be
/// opened or read, or whose frontmatter is too large to check) also marks a
/// root, so link following never leaves a bundle because detection could
/// not tell. A missing `index.md` and one that is not a regular file (a
/// FIFO or device, which is never opened) mark none.
pub fn find_bundle_root(file: &Path) -> Option<PathBuf> {
    let file = file.canonicalize().ok()?;
    file.ancestors()
        .skip(1)
        .find(|dir| declares_okf_version(&dir.join("index.md")))
        .map(Path::to_path_buf)
}

fn declares_okf_version(index: &Path) -> bool {
    // Only regular files: a FIFO or a symlink to /dev/tty would block (and
    // the pager does not open them through links either), so those and a
    // missing index.md mark no root. One that exists but cannot be opened
    // (permissions, a symlink loop) might declare it: fail closed.
    let file = match crate::source::open_regular(index) {
        Ok(file) => file,
        Err(err) => {
            return !matches!(
                err.kind(),
                std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::NotADirectory
                    | std::io::ErrorKind::InvalidInput
            );
        }
    };
    let mut buf = Vec::new();
    if file.take(PROBE_BYTES + 1).read_to_end(&mut buf).is_err() {
        // Unreadable: undecidable.
        return true;
    }
    let complete = buf.len() as u64 <= PROBE_BYTES;
    buf.truncate(usize::try_from(PROBE_BYTES).unwrap_or(usize::MAX));
    text_declares_okf_version(&String::from_utf8_lossy(&buf), complete)
}

/// How much of an ancestor `index.md` is read to find its frontmatter.
const PROBE_BYTES: u64 = 1024 * 1024;

/// What the start of a text is, for [`leading_frontmatter_end`].
#[derive(Debug, PartialEq, Eq)]
enum Lead {
    /// No frontmatter.
    None,
    /// Frontmatter that ends (with its closing fence line) at this byte.
    Block(usize),
    /// Might be frontmatter, but the text ends before it can tell.
    Unknown,
}

/// pulldown-cmark's whitespace (`\t`, `\n`, VT, FF, `\r`, space).
const fn is_md_space(b: u8) -> bool {
    matches!(b, b'\t'..=b'\r' | b' ')
}

/// Whether the renderer treats a metadata block starting at byte `start`
/// as the document's frontmatter: only blank lines may come before it. A
/// later block is shown as YAML code, not as frontmatter.
pub fn starts_document(text: &str, start: usize) -> bool {
    text.as_bytes()
        .get(..start)
        .is_some_and(|before| before.iter().copied().all(is_md_space))
}

/// Where the leading metadata block of `text` ends, by pulldown-cmark's
/// rules for YAML metadata blocks (an unindented `---` line after blank
/// lines, a non-blank first line, closed by a line of exactly `---` or
/// `...` and spaces). `complete` is false if `text` is only a prefix: what
/// cannot be decided within it is [`Lead::Unknown`].
fn leading_frontmatter_end(text: &str, complete: bool) -> Lead {
    let b = text.as_bytes();
    let unknown = || if complete { Lead::None } else { Lead::Unknown };
    // The end of the line starting at `i` (after its `\n`), if in `b`.
    let line_end = |i: usize| {
        b.get(i..)
            .and_then(|rest| rest.iter().position(|&c| c == b'\n'))
            .map(|n| i + n + 1)
    };
    // The length of the line break at `i`; `Some(0)` at the end of `b`.
    let eol = |i: usize| match (b.get(i), b.get(i + 1)) {
        (None, _) => Some(0),
        (Some(b'\r'), Some(b'\n')) => Some(2),
        (Some(b'\n' | b'\r'), _) => Some(1),
        _ => None,
    };
    let spaces = |i: usize, set: &[u8]| {
        b.get(i..).map_or(0, |rest| {
            rest.iter().take_while(|c| set.contains(c)).count()
        })
    };
    let blank_set: &[u8] = b"\t\x0b\x0c ";
    // Leading blank lines.
    let mut i = 0;
    loop {
        let j = i + spaces(i, blank_set);
        match eol(j) {
            Some(0) => return unknown(),
            Some(n) => i = j + n,
            None => break,
        }
    }
    // The opening fence: exactly `---`, then only whitespace on the line.
    if b.get(i..i + 3) != Some(&b"---"[..]) || b.get(i + 3) == Some(&b'-') {
        return Lead::None;
    }
    let Some(mut j) = line_end(i) else {
        return unknown();
    };
    if !b
        .get(i + 3..j)
        .is_some_and(|r| r.iter().copied().all(is_md_space))
    {
        return Lead::None;
    }
    let mut first_line = true;
    loop {
        // A closing fence: exactly `---` or `...`, spaces, a line break.
        let fence = b"-.".iter().any(|&c| spaces(j, &[c]) == 3);
        let closed = if fence {
            let k = j + 3 + spaces(j + 3, b" ");
            match eol(k) {
                Some(0) if !complete => return Lead::Unknown,
                Some(_) => true,
                None => false,
            }
        } else {
            false
        };
        if first_line {
            let k = j + spaces(j, blank_set);
            match eol(k) {
                Some(0) if !complete => return Lead::Unknown,
                Some(_) => return Lead::None,
                None if closed => return Lead::None,
                None => {}
            }
            first_line = false;
        }
        match (closed, line_end(j)) {
            (true, end) => return Lead::Block(end.unwrap_or(b.len())),
            (false, Some(next)) => j = next,
            (false, None) => return unknown(),
        }
    }
}

/// Whether the leading frontmatter of `text` (as the renderer finds it)
/// declares `okf_version`. `complete` is false if `text` is only a prefix
/// of the file: frontmatter that does not end within it counts as
/// declaring (fail closed).
fn text_declares_okf_version(text: &str, complete: bool) -> bool {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};

    // One leading byte order mark is dropped, as `parser::render_doc` does.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let end = match leading_frontmatter_end(text, complete) {
        Lead::None => return false,
        Lead::Unknown => return true,
        Lead::Block(end) => end,
    };
    // Parse only the block: pulldown-cmark decides it from these lines alone,
    // so the result is the renderer's without parsing the rest.
    let Some(head) = text.get(..end) else {
        return true;
    };
    let mut events = Parser::new_ext(head, crate::parser::markdown_options()).into_offset_iter();
    match events.next() {
        Some((Event::Start(Tag::MetadataBlock(_)), range))
            if starts_document(head, range.start) => {}
        // The scan above and pulldown-cmark disagree: undecidable.
        _ => return true,
    }
    let mut raw = String::new();
    for (event, _) in events {
        match event {
            Event::Text(t) => raw.push_str(&t),
            Event::End(TagEnd::MetadataBlock(_)) => return block_declares_okf_version(&raw),
            _ => return true,
        }
    }
    true
}

/// Whether a frontmatter block declares `okf_version`, read exactly as the
/// renderer reads it for its summary (control characters as stand-ins).
fn block_declares_okf_version(raw: &str) -> bool {
    Meta::parse(&crate::parser::controls_as_stand_ins(raw), 0)
        .okf_version
        .is_some()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const NOW: i64 = 1_790_000_000; // 2026-09-21

    fn parse(raw: &str) -> Meta {
        Meta::parse(raw, NOW)
    }

    #[test]
    fn test_timestamps() {
        assert_eq!(timestamp("1970-01-01"), Some(0));
        assert_eq!(timestamp("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(timestamp("2000-03-01"), Some(951_868_800));
        assert_eq!(
            timestamp("2026-11-18T10:00:00+01:00"),
            timestamp("2026-11-18T09:00:00Z")
        );
        assert_eq!(
            timestamp("2026-11-18t09:00:00.123z"),
            timestamp("2026-11-18T09:00:00Z")
        );
        assert_eq!(timestamp("2024-02-29"), Some(1_709_164_800));
        for bad in [
            "2023-02-29",
            "2026-13-01",
            "2026-1-01",
            "soon",
            "2026-11-18T25:00:00Z",
            "2026-11-18T09:00:00",
            "2026-11-18T09:00:00+0100",
            "",
        ] {
            assert_eq!(timestamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn test_unparseable_and_non_okf() {
        assert!(!parse("type: [unclosed").parsed);
        assert!(!parse("- a list").parsed);
        let m = parse("title: Notes\nlayout: post");
        assert!(m.parsed && !m.okf);
        assert_eq!(m.title.as_deref(), Some("Notes"));
        assert_eq!(m.key_count, 2);
        assert_eq!(m.trust, None);
    }

    #[test]
    fn test_v01_concept() {
        let m = parse(
            "type: BigQuery Table\ntitle: Customers\ntimestamp: 2026-05-01T00:00:00Z\ntags: [a, b]",
        );
        assert!(m.okf);
        assert_eq!(m.kind.as_deref(), Some("BigQuery Table"));
        assert_eq!(m.status, Status::Stable);
        // No generated/verified: no trust tier shown.
        assert_eq!(m.trust, None);
    }

    #[test]
    fn test_okf_version_number_or_string() {
        assert_eq!(
            parse("okf_version: 0.3").okf_version.as_deref(),
            Some("0.3")
        );
        assert_eq!(
            parse("okf_version: \"0.2\"").okf_version.as_deref(),
            Some("0.2")
        );
        assert!(parse("okf_version: \"0.3\"").okf);
    }

    #[test]
    fn test_field_values() {
        let raw = "resource: \"a.md\" # c\nsources:\n  - resource: |\n      b.md\n  - { resource: 'c.md' }\nother: { x: 1 }\ncomputation:\n";
        let found: Vec<(usize, String)> = field_values(raw, &["resource", "computation"])
            .into_iter()
            .map(|f| (f.line, f.value))
            .collect();
        assert_eq!(
            found,
            [(0, "a.md".into()), (2, "b.md".into()), (4, "c.md".into())]
        );
        assert!(
            field_values("resource: [oops", &["resource"]).is_empty(),
            "{:?}",
            field_values("resource: [oops", &["resource"])
        );
        // Deep nesting is cut off, not followed into a stack overflow.
        let nested = |n: usize| format!("a:\n  {}resource: x\n", "- ".repeat(n));
        assert_eq!(field_values(&nested(10), &["resource"]).len(), 1);
        assert!(
            field_values(&nested(200), &["resource"]).is_empty(),
            "{:?}",
            field_values(&nested(200), &["resource"])
        );
    }

    #[test]
    fn test_scalars_shown_as_written() {
        let m = parse("type: X\ntitle: 007\nokf_version: 1.0\ndescription: 0x10 ");
        assert_eq!(m.title.as_deref(), Some("007"));
        assert_eq!(m.okf_version.as_deref(), Some("1.0"));
        assert_eq!(m.description.as_deref(), Some("0x10"));
        let m = parse("okf_version: 0.10 # comment\ntitle: True\ntype: 1e3");
        assert_eq!(m.okf_version.as_deref(), Some("0.10"));
        assert_eq!(m.title.as_deref(), Some("True"));
        assert_eq!(m.kind.as_deref(), Some("1e3"));
        // Non-ASCII before the value (spans count characters, not bytes).
        let m = parse("x-note: ünïcödé\ntitle: 007");
        assert_eq!(m.title.as_deref(), Some("007"));
        for pad in 0..150 {
            let m = parse(&format!("x-note: {}\ntitle: 007", "ü".repeat(pad)));
            assert_eq!(m.title.as_deref(), Some("007"), "{pad}");
            let m = parse(&format!("x-note: {}\ntitle: 1.50", "ü".repeat(pad)));
            assert_eq!(m.title.as_deref(), Some("1.50"), "{pad}");
        }
        // An alias shows its value (aliases have no source text of their own).
        let m = parse("x: &v 0.50\ntitle: *v");
        assert_eq!(m.title.as_deref(), Some("0.5"));
    }

    #[test]
    fn test_many_scalars_are_linear() {
        // Every numeric scalar maps its span to bytes; that must not rescan
        // the block from the start (quadratic on large frontmatter).
        let mut raw = String::from("okf_version: \"0.3\"\nx-note: ünï\nverified:\n");
        for _ in 0..40_000 {
            raw.push_str("  - by: 1\n    at: 1\n");
        }
        raw.push_str("title: 007\n");
        let start = std::time::Instant::now();
        let m = parse(&raw);
        assert_eq!(m.title.as_deref(), Some("007"));
        assert_eq!(m.trust, Some(Trust::Unverified));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn test_status() {
        assert_eq!(parse("type: X\nstatus: draft").status, Status::Draft);
        assert_eq!(parse("type: X\nstatus:").status, Status::Stable);
        assert_eq!(
            parse("type: X\nstatus: retired").status,
            Status::Other("retired".into())
        );
        let m = parse("type: X\nstatus: deprecated\nsuperseded_by: /tables/new.md");
        assert_eq!(m.status, Status::Deprecated);
        assert_eq!(m.superseded_by.as_deref(), Some("/tables/new.md"));
    }

    #[test]
    fn test_stale_after() {
        assert_eq!(
            parse("type: X\nstale_after: 2020-01-01").stale,
            Some(Staleness::Stale)
        );
        assert_eq!(
            parse("type: X\nstale_after: 2999-01-01T00:00:00Z").stale,
            Some(Staleness::Fresh)
        );
        assert_eq!(
            parse("type: X\nstale_after: next year").stale,
            Some(Staleness::Malformed)
        );
        assert_eq!(
            parse("type: X\nstale_after: 42").stale,
            Some(Staleness::Malformed)
        );
        assert_eq!(parse("type: X").stale, None);
    }

    #[test]
    fn test_trust_tiers() {
        let gen_ = "type: X\ngenerated: { by: agent/1.0, at: 2026-06-01T00:00:00Z }\n";
        assert_eq!(parse(gen_).trust, Some(Trust::Unverified));
        // A machine verification after the change counts.
        let m = parse(&format!(
            "{gen_}verified:\n  - {{ by: process:ci, at: 2026-06-02 }}"
        ));
        assert_eq!(m.trust, Some(Trust::MachineConfirmed));
        // A human verification before the change does not.
        let m = parse(&format!(
            "{gen_}verified:\n  - {{ by: human:ann, at: 2026-05-01 }}\n  - {{ by: team:data, at: 2026-06-01T00:00:00Z }}"
        ));
        assert_eq!(m.trust, Some(Trust::MachineConfirmed));
        // A single mapping is a one-item list.
        let m = parse(&format!(
            "{gen_}verified: {{ by: human:ann, at: 2026-07-01 }}"
        ));
        assert_eq!(m.trust, Some(Trust::HumanReviewed));
        // Events without `by` or a readable `at` are ignored.
        let m = parse(&format!(
            "{gen_}verified: [{{ at: 2026-07-01 }}, {{ by: human:x, at: later }}]"
        ));
        assert_eq!(m.trust, Some(Trust::Unverified));
        // No generated.at: every event counts.
        let m = parse("type: X\nverified: { by: human:ann, at: 2001-01-01 }");
        assert_eq!(m.trust, Some(Trust::HumanReviewed));
        // v0.1 timestamp is the fallback for generated.at.
        let m =
            parse("type: X\ntimestamp: 2026-06-01\nverified: { by: human:ann, at: 2026-05-01 }");
        assert_eq!(m.trust, Some(Trust::Unverified));
    }

    #[test]
    fn test_unknown_keys_tolerated() {
        let m =
            parse("type: X\nx-acme-owner: data-team\nsources:\n  - resource: https://a.example\n");
        assert!(m.parsed);
        assert_eq!(m.key_count, 3);
    }

    /// Whether the renderer shows `text` with an OKF version.
    fn shows_okf_version(text: &str) -> bool {
        crate::parser::render(text, 200, &crate::renderer::NoopRenderer)
            .iter()
            .map(crate::style::StyledLine::plain_text)
            .any(|line| line.contains("OKF v"))
    }

    #[test]
    fn test_declares_okf_version_like_the_parser() {
        let check = |text: &str, expected: bool| {
            assert_eq!(text_declares_okf_version(text, true), expected, "{text:?}");
            assert_eq!(shows_okf_version(text), expected, "renderer: {text:?}");
        };
        let yes = |text: &str| check(text, true);
        let no = |text: &str| check(text, false);
        yes("---\nokf_version: \"0.3\"\n---\n# x");
        yes("---\r\nokf_version: 0.3\r\n...\r\n");
        yes("---\nokf_version: 0.3\n---");
        yes("\n  \n\r\n---\nokf_version: 0.3\n---   \n");
        // pulldown-cmark accepts trailing whitespace on the opening fence.
        yes("--- \nokf_version: \"0.3\"\n---\n# Root\n");
        yes("---\t\nokf_version: \"0.3\"\n---\n# Root\n");
        // A closing fence is exactly three characters (`----` is block text).
        yes("---\nokf_version: 0.3\nx: |\n  ----\n---\n");
        no("---\nokf_version: 0.3\n----\n---\n");
        // Only the leading block is frontmatter; a later one is YAML code.
        no("# Root\n\n---\nokf_version: \"0.3\"\n---\n");
        no("[a]: /x\n\n---\nokf_version: \"0.3\"\n---\n");
        no(" ---\nokf_version: \"0.3\"\n---\n");
        no("----\nokf_version: \"0.3\"\n----\n");
        no("---\n\nokf_version: \"0.3\"\n---\n");
        no("---\nunclosed\nokf_version: 1\n");
        no("---\ntitle: x\n---\n");
        no("# Root\n");
        no("");
        // A long block still counts.
        yes(&format!(
            "---\ndescription: {}\nokf_version: \"0.3\"\n---\n",
            "x".repeat(70_000)
        ));
        // Control characters become stand-ins before parsing, as in the
        // renderer: a CR that breaks the raw YAML must not hide the version.
        yes("---\nokf_version: \"0.3\"\ntype\r: Bundle\n---\n# Root\n");
        yes("---\nokf_version: \"0.3\"\ntitle: a\rb\n---\n");
        no("---\nokf_\u{1}version: \"0.3\"\n---\n");
        // One leading byte order mark is dropped, as in the renderer.
        yes("\u{FEFF}---\nokf_version: \"0.3\"\n---\n# Root\n");
        no("\u{FEFF}\u{FEFF}---\nokf_version: \"0.3\"\n---\n");
        no("\n\u{FEFF}---\nokf_version: \"0.3\"\n---\n");
    }

    #[test]
    fn test_declares_okf_version_from_a_prefix() {
        // Only a prefix of a large file is read: what it cannot decide
        // counts as declaring (fail closed); what it can is exact.
        let prefix = |text: &str| text_declares_okf_version(text, false);
        assert!(prefix("---\nokf_version: 0.3\n---\n# Root\n"));
        assert!(!prefix("---\ntitle: x\n---\n# Root\n"));
        assert!(!prefix("# Root\n---\n"));
        assert!(!prefix("\n\n# Root"));
        // The block (or its closing line) does not end within the prefix.
        assert!(prefix("---\ntitle: x\n"));
        assert!(prefix("---\ntitle: x\n---"));
        assert!(prefix("---"));
        assert!(prefix("\n\n"));
        assert!(prefix("---\n"));
    }

    #[test]
    fn test_find_bundle_root() {
        let dir = crate::source::test_dir("okf-root");
        std::fs::create_dir_all(dir.join("b/sub")).unwrap();
        std::fs::write(
            dir.join("b/index.md"),
            "---\nokf_version: \"0.3\"\n---\n# B\n",
        )
        .unwrap();
        std::fs::write(dir.join("b/sub/index.md"), "# Sub\n").unwrap();
        std::fs::write(dir.join("b/sub/c.md"), "---\ntype: X\n---\n").unwrap();
        std::fs::write(dir.join("loose.md"), "x").unwrap();
        assert_eq!(
            find_bundle_root(&dir.join("b/sub/c.md")),
            Some(dir.join("b"))
        );
        assert_eq!(
            find_bundle_root(&dir.join("b/index.md")),
            Some(dir.join("b"))
        );
        assert_eq!(find_bundle_root(&dir.join("loose.md")), None);
        assert_eq!(find_bundle_root(&dir.join("missing.md")), None);
    }

    #[test]
    fn test_find_bundle_root_agrees_with_the_parser() {
        // Fences and sizes the parser accepts must mark a bundle root too,
        // or links could leave a bundle the user sees as one.
        let dir = crate::source::test_dir("okf-root-lenient");
        let long = format!(
            "---\ndescription: {}\nokf_version: \"0.3\"\n---\n",
            "x".repeat(70_000)
        );
        for (name, index) in [
            ("space", "--- \nokf_version: \"0.3\"\n---\n# Root\n"),
            ("tab", "---\t\nokf_version: \"0.3\"\n---\n# Root\n"),
            ("long", long.as_str()),
        ] {
            let root = dir.join(name);
            std::fs::create_dir_all(root.join("sub")).unwrap();
            std::fs::write(root.join("index.md"), index).unwrap();
            std::fs::write(root.join("sub/x.md"), "# X\n").unwrap();
            assert_eq!(
                find_bundle_root(&root.join("sub/x.md")),
                Some(root.clone()),
                "{name}"
            );
        }
    }

    #[test]
    fn test_find_bundle_root_reads_a_bounded_prefix() {
        // An ancestor index.md is never parsed whole: only its leading
        // frontmatter, within a bounded prefix, decides.
        let dir = crate::source::test_dir("okf-root-prefix");
        let footnotes = (0..300_000).fold(String::new(), |mut s, i| {
            s.push_str("[^");
            s.push_str(&i.to_string());
            s.push_str("]: x\n");
            s
        });
        let filler = "a: b\n".repeat(400_000);
        for (name, index, root) in [
            (
                "footnotes",
                format!("---\nokf_version: \"0.3\"\n---\n{footnotes}"),
                true,
            ),
            ("plain", format!("# Root\n\n{footnotes}"), false),
            ("unclosed", format!("---\ntitle: x\n{filler}"), true),
            ("closed-late", format!("---\ntitle: x\n{filler}---\n"), true),
        ] {
            let dir = dir.join(name);
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            std::fs::write(dir.join("index.md"), index).unwrap();
            std::fs::write(dir.join("sub/x.md"), "# X\n").unwrap();
            let start = std::time::Instant::now();
            let found = find_bundle_root(&dir.join("sub/x.md"));
            assert!(
                start.elapsed().as_secs() < 5,
                "{name}: {:?}",
                start.elapsed()
            );
            assert_eq!(found, root.then(|| dir.clone()), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_find_bundle_root_unopenable_index_is_a_root() {
        use std::os::unix::fs::PermissionsExt;
        // An index.md that exists but cannot be opened might declare
        // okf_version: fail closed.
        let dir = crate::source::test_dir("okf-root-unopenable");
        std::fs::create_dir_all(dir.join("b/sub")).unwrap();
        std::fs::write(dir.join("b/sub/x.md"), "# X\n").unwrap();
        let index = dir.join("b/index.md");
        std::fs::write(&index, "---\nokf_version: \"0.3\"\n---\n").unwrap();
        std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o000)).unwrap();
        let root = find_bundle_root(&dir.join("b/sub/x.md"));
        std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(root, Some(dir.join("b")));
        // A symlink loop cannot be opened either.
        std::fs::remove_file(&index).unwrap();
        std::os::unix::fs::symlink("index.md", &index).unwrap();
        assert_eq!(
            find_bundle_root(&dir.join("b/sub/x.md")),
            Some(dir.join("b"))
        );
        // A missing one (or a dangling symlink) is no root.
        std::fs::remove_file(&index).unwrap();
        std::os::unix::fs::symlink("gone.md", &index).unwrap();
        assert_eq!(find_bundle_root(&dir.join("b/sub/x.md")), None);
    }

    #[cfg(unix)]
    #[test]
    fn test_find_bundle_root_skips_special_index() {
        // An ancestor index.md that is a FIFO (or a symlink to one, or to a
        // device) must not be opened: that would block the pager.
        let dir = crate::source::test_dir("okf-root-fifo");
        for sub in ["fifo", "link", "dev"] {
            std::fs::create_dir_all(dir.join("b").join(sub)).unwrap();
            std::fs::write(dir.join("b").join(sub).join("page.md"), "# page\n").unwrap();
        }
        std::fs::write(dir.join("b/index.md"), "---\nokf_version: \"0.3\"\n---\n").unwrap();
        crate::source::mkfifo(&dir.join("b/fifo/index.md"));
        std::os::unix::fs::symlink(dir.join("b/fifo/index.md"), dir.join("b/link/index.md"))
            .unwrap();
        std::os::unix::fs::symlink("/dev/null", dir.join("b/dev/index.md")).unwrap();
        for sub in ["fifo", "link", "dev"] {
            let page = dir.join("b").join(sub).join("page.md");
            let root = crate::source::within_timeout(move || find_bundle_root(&page));
            assert_eq!(root, Some(dir.join("b")), "{sub}");
        }
    }
}
