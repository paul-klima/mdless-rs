//! Themes: semantic colour roles, colour maths and the built-in palettes.
//!
//! The renderer never uses colours directly, only the roles of the
//! [`Theme`] returned by [`current`]. Colours are stored as RGB (or, for the
//! `ansi` theme, as the 16 named ANSI colours) and converted to the
//! terminal's colour depth when they are written (see [`ColorDepth`]).
//!
//! `dark` and `light` are not hand-picked palettes: they are the adaptive
//! derivation ([`Theme::derived`]) applied to a reference background and
//! foreground, so `auto` with a known terminal bg/fg looks the same as the
//! fixed theme on its reference colours.

use std::fmt;
use std::sync::{LazyLock, OnceLock};

use crossterm::style::Color;

use crate::style::SpanStyle;

// ---------------------------------------------------------------------------
// Colour maths
// ---------------------------------------------------------------------------

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn color(self) -> Color {
        Color::Rgb {
            r: self.r,
            g: self.g,
            b: self.b,
        }
    }

    /// The RGB value of a `Color::Rgb`; `None` for named/indexed colours.
    pub const fn from_color(color: Color) -> Option<Self> {
        match color {
            Color::Rgb { r, g, b } => Some(Self::new(r, g, b)),
            _ => None,
        }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// Round and clamp a channel value to `0..=255`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn channel(x: f64) -> u8 {
    x.round().clamp(0.0, 255.0) as u8
}

/// Linear interpolation in sRGB: `t = 0` gives `a`, `t = 1` gives `b`.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| channel((f64::from(y) - f64::from(x)).mul_add(t, f64::from(x)));
    Rgb::new(lerp(a.r, b.r), lerp(a.g, b.g), lerp(a.b, b.b))
}

fn linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance (0 = black, 1 = white).
pub fn luminance(c: Rgb) -> f64 {
    0.0722f64.mul_add(
        linear(c.b),
        0.2126f64.mul_add(linear(c.r), 0.7152 * linear(c.g)),
    )
}

/// WCAG contrast ratio between two colours (1 ..= 21).
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// HSL to RGB. `h` in degrees, `s` and `l` in `0..=1`.
#[allow(clippy::many_single_char_names)]
pub fn hsl(h: f64, s: f64, l: f64) -> Rgb {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - 2.0f64.mul_add(l, -1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h {
        h if h < 1.0 => (c, x, 0.0),
        h if h < 2.0 => (x, c, 0.0),
        h if h < 3.0 => (0.0, c, x),
        h if h < 4.0 => (0.0, x, c),
        h if h < 5.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Rgb::new(
        channel((r + m) * 255.0),
        channel((g + m) * 255.0),
        channel((b + m) * 255.0),
    )
}

/// RGB to HSL: `(hue in degrees, saturation, lightness)`.
#[allow(clippy::many_single_char_names)]
pub fn to_hsl(c: Rgb) -> (f64, f64, f64) {
    let r = f64::from(c.r) / 255.0;
    let g = f64::from(c.g) / 255.0;
    let b = f64::from(c.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = f64::midpoint(max, min);
    let d = max - min;
    if d < 1e-9 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - 2.0f64.mul_add(l, -1.0).abs());
    let h = if (max - r).abs() < 1e-9 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() < 1e-9 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

/// Target contrast for derived foreground colours.
const MIN_CONTRAST: f64 = 4.5;
const IDEAL_CONTRAST: f64 = 5.0;

/// A colour of the given hue and saturation whose contrast against `bg` is
/// at least 4.5:1 and as close to 5:1 as possible (searching the lightness).
/// If no lightness reaches 4.5:1, the one with the highest contrast is used.
pub fn readable(bg: Rgb, hue: f64, sat: f64) -> Rgb {
    readable_on(&[bg], hue, sat)
}

/// Like [`readable`], for a colour drawn on several backgrounds (e.g. the
/// page and the inline-code background): the weakest contrast counts.
pub fn readable_on(bgs: &[Rgb], hue: f64, sat: f64) -> Rgb {
    let mut best: Option<(f64, Rgb)> = None; // (distance from ideal, colour)
    let mut strongest = (0.0, Rgb::new(0, 0, 0));
    for step in 0..=400u16 {
        let c = hsl(hue, sat, f64::from(step) / 400.0);
        let cr = bgs
            .iter()
            .map(|&bg| contrast(c, bg))
            .fold(f64::INFINITY, f64::min);
        if cr > strongest.0 {
            strongest = (cr, c);
        }
        if cr >= MIN_CONTRAST {
            let dist = (cr - IDEAL_CONTRAST).abs();
            if best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, c));
            }
        }
    }
    best.map_or(strongest.1, |(_, c)| c)
}

/// Like [`readable_on`], for a colour that must also stand out in a
/// 256-colour terminal: after quantization it keeps 4.5:1 on the quantized
/// backgrounds and differs from each quantized colour in `avoid`. Falls
/// back to [`readable_on`] if no lightness qualifies.
pub fn readable_on_256(bgs: &[Rgb], hue: f64, sat: f64, avoid: &[Rgb]) -> Rgb {
    let q_bgs: Vec<u8> = bgs.iter().map(|&bg| quantize_256(bg)).collect();
    let q_avoid: Vec<u8> = avoid.iter().map(|&c| quantize_256(c)).collect();
    let min_contrast = |c: Rgb, bgs: &mut dyn Iterator<Item = Rgb>| {
        bgs.map(|bg| contrast(c, bg)).fold(f64::INFINITY, f64::min)
    };
    let mut best: Option<(f64, Rgb)> = None; // (distance from ideal, colour)
    for step in 0..=400u16 {
        let c = hsl(hue, sat, f64::from(step) / 400.0);
        let q = quantize_256(c);
        if q_avoid.contains(&q) {
            continue;
        }
        let cr = min_contrast(c, &mut bgs.iter().copied());
        let q_cr = min_contrast(palette_256(q), &mut q_bgs.iter().map(|&b| palette_256(b)));
        if cr >= MIN_CONTRAST && q_cr >= MIN_CONTRAST {
            let dist = (cr - IDEAL_CONTRAST).abs();
            if best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, c));
            }
        }
    }
    best.map_or_else(|| readable_on(bgs, hue, sat), |(_, c)| c)
}

/// `mix(bg, fg, t)`, with `t` raised until the contrast against `bg` is at
/// least `min` (or `fg` is reached).
pub fn mix_with_contrast(bg: Rgb, fg: Rgb, t: f64, min: f64) -> Rgb {
    let mut t = t;
    loop {
        let c = mix(bg, fg, t);
        if t >= 1.0 || contrast(c, bg) >= min {
            return c;
        }
        t = (t + 0.01).min(1.0);
    }
}

// ---------------------------------------------------------------------------
// Colour depth
// ---------------------------------------------------------------------------

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    /// No colours at all (`NO_COLOR`, `mono`): only attributes are written.
    Mono,
    /// The 16 named ANSI colours.
    Ansi16,
    /// The xterm 256-colour palette.
    Ansi256,
    /// 24-bit RGB.
    TrueColor,
}

impl fmt::Display for ColorDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Mono => "none",
            Self::Ansi16 => "16 colours",
            Self::Ansi256 => "256 colours",
            Self::TrueColor => "truecolor (24-bit)",
        })
    }
}

/// Channel levels of the xterm 6×6×6 colour cube (indices 16..=231).
const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn distance2(a: Rgb, b: Rgb) -> u32 {
    let d = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
    d(a.r, b.r) + d(a.g, b.g) + d(a.b, b.b)
}

/// Index of the nearest cube level for one channel.
fn cube_index(v: u8) -> u8 {
    let mut best = 0u8;
    for (i, &level) in (0u8..).zip(CUBE_LEVELS.iter()) {
        if level.abs_diff(v) < CUBE_LEVELS[usize::from(best)].abs_diff(v) {
            best = i;
        }
    }
    best
}

/// The colour of xterm-256 palette index `i` (16..=231 the cube,
/// 232..=255 the grey ramp; the 16 named colours are not fixed, they are
/// read as the cube's first entries).
#[allow(clippy::integer_division)]
pub fn palette_256(i: u8) -> Rgb {
    if let Some(step) = i.checked_sub(232) {
        let v = 8 + 10 * step;
        return Rgb::new(v, v, v);
    }
    let c = i.saturating_sub(16);
    let level = |x: u8| CUBE_LEVELS.get(usize::from(x % 6)).copied().unwrap_or(0);
    Rgb::new(level(c / 36), level(c / 6), level(c))
}

/// The nearest xterm-256 palette index: the 6×6×6 cube (16..=231) or the
/// greyscale ramp (232..=255), whichever is closer.
#[allow(clippy::integer_division)]
pub fn quantize_256(c: Rgb) -> u8 {
    let (ri, gi, bi) = (cube_index(c.r), cube_index(c.g), cube_index(c.b));
    let level = |i: u8| CUBE_LEVELS[usize::from(i)];
    let cube = Rgb::new(level(ri), level(gi), level(bi));
    let cube_idx = 16 + 36 * ri + 6 * gi + bi;

    // Grey ramp: 232 + i is 8 + 10 i.
    let avg = (u16::from(c.r) + u16::from(c.g) + u16::from(c.b)) / 3;
    let gi_ramp = u8::try_from(avg.saturating_sub(3) / 10)
        .unwrap_or(23)
        .min(23);
    let grey_v = 8 + 10 * gi_ramp;
    let grey = Rgb::new(grey_v, grey_v, grey_v);

    if distance2(grey, c) < distance2(cube, c) {
        232 + gi_ramp
    } else {
        cube_idx
    }
}

/// The 16 ANSI colours with xterm's default RGB values.
const ANSI16: [(Color, Rgb); 16] = [
    (Color::Black, Rgb::new(0, 0, 0)),
    (Color::DarkRed, Rgb::new(205, 0, 0)),
    (Color::DarkGreen, Rgb::new(0, 205, 0)),
    (Color::DarkYellow, Rgb::new(205, 205, 0)),
    (Color::DarkBlue, Rgb::new(0, 0, 238)),
    (Color::DarkMagenta, Rgb::new(205, 0, 205)),
    (Color::DarkCyan, Rgb::new(0, 205, 205)),
    (Color::Grey, Rgb::new(229, 229, 229)),
    (Color::DarkGrey, Rgb::new(127, 127, 127)),
    (Color::Red, Rgb::new(255, 0, 0)),
    (Color::Green, Rgb::new(0, 255, 0)),
    (Color::Yellow, Rgb::new(255, 255, 0)),
    (Color::Blue, Rgb::new(92, 92, 255)),
    (Color::Magenta, Rgb::new(255, 0, 255)),
    (Color::Cyan, Rgb::new(0, 255, 255)),
    (Color::White, Rgb::new(255, 255, 255)),
];

/// The nearest of the 16 ANSI colours (only a fallback: on 16-colour
/// terminals the `ansi` theme is used, so RGB colours are rare there).
pub fn nearest_ansi16(c: Rgb) -> Color {
    ANSI16
        .iter()
        .min_by_key(|(_, rgb)| distance2(*rgb, c))
        .map_or(Color::Reset, |(color, _)| *color)
}

// ---------------------------------------------------------------------------
// Theme names
// ---------------------------------------------------------------------------

/// The selectable themes (`--theme`, `MDLESS_THEME`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ThemeName {
    Auto,
    Dark,
    Light,
    Ansi,
    Mono,
    Classic,
}

impl ThemeName {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Dark,
        Self::Light,
        Self::Ansi,
        Self::Mono,
        Self::Classic,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Ansi => "ansi",
            Self::Mono => "mono",
            Self::Classic => "classic",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Auto => "adapts to the terminal's background and foreground (default)",
            Self::Dark => "calm palette for dark backgrounds",
            Self::Light => "calm palette for light backgrounds",
            Self::Ansi => "16 ANSI colours only; follows the terminal's own palette",
            Self::Mono => "no colours, attributes only (used for NO_COLOR)",
            Self::Classic => "the colourful 1.x palette",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL
            .into_iter()
            .find(|t| t.as_str().eq_ignore_ascii_case(name))
    }
}

impl fmt::Display for ThemeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// How syntax-highlighted code is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxMode {
    /// syntect's RGB token colours, muted toward `Syntax::toward`.
    Rgb,
    /// Each token mapped to the nearest of the 6 ANSI hues.
    Ansi,
    /// No colours; only italic (comments) is kept.
    Mono,
}

/// Syntax-highlighting settings of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Syntax {
    /// Name of the syntect theme (one of syntect's default themes).
    pub theme: &'static str,
    pub mode: SyntaxMode,
    /// How far token colours are pulled toward `toward` (0 = unchanged).
    pub mute: f64,
    /// The text colour token colours are muted toward.
    pub toward: Option<Rgb>,
    /// The code panel colour. When set (with `toward`), a token is pulled
    /// further toward `toward` until it reaches [`CODE_TOKEN_CONTRAST`]
    /// against it.
    pub panel: Option<Rgb>,
}

/// Minimum contrast of a syntax token against the code panel. Higher floors
/// collapse all tokens into the text colour on mid-grey backgrounds.
pub const CODE_TOKEN_CONTRAST: f64 = 3.0;

impl Syntax {
    /// Highlighting for a derived theme: a syntect theme for the dark or
    /// light side, token colours muted toward the text colour and kept
    /// readable on the code panel.
    const fn derived(dark: bool, text_fg: Rgb, code_bg: Rgb) -> Self {
        Self {
            theme: if dark {
                "base16-ocean.dark"
            } else {
                "InspiredGitHub"
            },
            mode: SyntaxMode::Rgb,
            mute: 0.35,
            toward: Some(text_fg),
            panel: Some(code_bg),
        }
    }

    /// The colour of a syntect token colour in [`SyntaxMode::Rgb`]: muted
    /// toward the text colour, then raised to the contrast floor.
    pub fn token_color(&self, token: Rgb) -> Rgb {
        let Some(toward) = self.toward else {
            return token;
        };
        let mut t = self.mute;
        loop {
            let c = mix(token, toward, t);
            let enough = self
                .panel
                .is_none_or(|panel| contrast(c, panel) >= CODE_TOKEN_CONTRAST);
            if enough || t >= 1.0 {
                return c;
            }
            t = (t + 0.01).min(1.0);
        }
    }
}

/// Styles of the parts of a rendered diagram (Mermaid, arrow-flow).
///
/// Structure recedes (`border`, `line`), content reads like text (`node`,
/// `title`), only direction gets the accent (`arrow`), annotations are
/// secondary (`label`) and notes use the warm tone (`note_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagramStyles {
    /// Outlines of node, participant and class boxes.
    pub border: SpanStyle,
    /// Connectors, lifelines and message lines.
    pub line: SpanStyle,
    /// Arrowheads and markers at line ends.
    pub arrow: SpanStyle,
    /// Text inside boxes.
    pub node: SpanStyle,
    /// Participant and class names.
    pub title: SpanStyle,
    /// Text outside boxes: edge labels, message texts.
    pub label: SpanStyle,
    /// Outline of a sequence note.
    pub note_border: SpanStyle,
    /// Text of a sequence note.
    pub note_text: SpanStyle,
    /// The `mermaid` / `flow` caption above a diagram.
    pub caption: SpanStyle,
}

/// A complete theme: one style per semantic role.
///
/// Roles are [`SpanStyle`]s rather than bare colours so that themes without
/// colours (`mono`) or with only ANSI colours can use attributes (dim, bold)
/// for the same role.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// The theme this was built as (`Auto` = derived from the terminal's colours).
    pub name: ThemeName,
    /// Whether the theme is meant for a dark background.
    pub dark: bool,
    /// Reference (or detected) background and foreground, if known.
    pub bg: Option<Rgb>,
    pub fg: Option<Rgb>,

    pub text: SpanStyle,
    pub muted: SpanStyle,
    pub subtle: SpanStyle,
    pub accent: SpanStyle,

    /// Code panel background; `None` = draw a gutter instead of a panel.
    pub code_bg: Option<Color>,
    /// Gutter in front of code lines when there is no panel.
    pub code_gutter: SpanStyle,
    /// Plain (unhighlighted) code text.
    pub code_text: SpanStyle,
    /// Language label on a code panel.
    pub code_label: SpanStyle,
    /// Inline `code`. With a background it is padded instead of back-ticked.
    pub inline_code: SpanStyle,

    /// H1..H6.
    pub headings: [SpanStyle; 6],
    /// Rule under H1, and the glyph it is drawn with.
    pub h1_rule: SpanStyle,
    pub h1_rule_glyph: &'static str,
    /// Rule under H2 (`None` = no rule).
    pub h2_rule: Option<SpanStyle>,
    /// Thematic breaks and the footnote separator.
    pub rule: SpanStyle,

    pub quote_bar: SpanStyle,
    pub quote_glyph: &'static str,
    pub quote_text: SpanStyle,

    pub bullet: SpanStyle,
    pub task_open: SpanStyle,
    pub task_done_marker: SpanStyle,
    pub task_done: SpanStyle,
    /// Checkbox glyphs: `[open, done]`, each including the trailing space.
    pub task_glyphs: [&'static str; 2],

    pub link: SpanStyle,
    pub link_url: SpanStyle,
    pub image: SpanStyle,
    pub footnote: SpanStyle,
    pub meta_key: SpanStyle,
    pub meta_value: SpanStyle,
    pub meta_bar: SpanStyle,
    pub table_border: SpanStyle,
    pub table_header: SpanStyle,
    pub html: SpanStyle,
    pub kbd: SpanStyle,
    pub mark: SpanStyle,
    /// Markers for hidden characters in the text (`⟨ZWSP⟩`).
    pub hidden: SpanStyle,

    /// GFM alerts: note, tip, important, warning, caution.
    pub alerts: [SpanStyle; 5],

    pub search_match: SpanStyle,
    pub search_current: SpanStyle,
    /// The link selected with Tab (followed with Enter).
    pub link_selected: SpanStyle,
    pub status_bar: SpanStyle,
    pub status_name: SpanStyle,
    pub status_dim: SpanStyle,
    pub help_title: SpanStyle,
    pub help_key: SpanStyle,
    pub help_text: SpanStyle,

    /// Diagram parts (see [`DiagramStyles`]).
    pub diagram: DiagramStyles,

    pub syntax: Syntax,
}

const PLAIN: SpanStyle = SpanStyle::PLAIN;

/// Reference colours of the fixed `dark` and `light` themes.
pub const DARK_BG: Rgb = Rgb::new(0x1c, 0x1e, 0x22);
pub const DARK_FG: Rgb = Rgb::new(0xd4, 0xd7, 0xdc);
pub const LIGHT_BG: Rgb = Rgb::new(0xfa, 0xfa, 0xfa);
pub const LIGHT_FG: Rgb = Rgb::new(0x2a, 0x2d, 0x33);

const fn fg(c: Rgb) -> SpanStyle {
    SpanStyle::fg(c.color())
}

/// Whether a terminal with this background and text colour is in dark mode:
/// the text is lighter than the background. Only when the two are about
/// equally light does the background decide (the WCAG crossover, 0.179).
/// A fixed threshold on the background alone gets mid-grey and pastel
/// backgrounds wrong for one of dark or light text.
fn is_dark(bg: Rgb, text_fg: Rgb) -> bool {
    let (lb, lf) = (luminance(bg), luminance(text_fg));
    if (lf - lb).abs() < 1e-3 {
        lb < 0.179
    } else {
        lf > lb
    }
}

/// Search matches keep the text colour on their tinted background unless
/// that makes the text less readable than 4.5:1 (or than on the page, if
/// the text colour itself is weaker); then black or white, whichever reads
/// better, is used.
fn search_match_style(bg: Rgb, text_fg: Rgb, match_bg: Rgb) -> SpanStyle {
    let target = MIN_CONTRAST.min(contrast(text_fg, bg));
    if contrast(text_fg, match_bg) >= target {
        return PLAIN.on(match_bg.color());
    }
    let black = Rgb::new(0, 0, 0);
    let white = Rgb::new(255, 255, 255);
    let text = if contrast(black, match_bg) >= contrast(white, match_bg) {
        black
    } else {
        white
    };
    fg(text).on(match_bg.color())
}

impl Theme {
    /// The calm palette derived from a background and foreground colour.
    pub fn derived(name: ThemeName, bg: Rgb, text_fg: Rgb) -> Self {
        let dark = is_dark(bg, text_fg);
        let muted = mix_with_contrast(bg, text_fg, 0.62, MIN_CONTRAST);
        let subtle = mix_with_contrast(bg, text_fg, 0.30, 1.8);
        let rule = mix(bg, text_fg, 0.20);
        // URLs are content when they can't be clicked: dimmer than text, but
        // readable (subtle is only ~1.8:1 on light backgrounds).
        let url = mix_with_contrast(bg, text_fg, 0.45, 3.0);
        let code_bg = mix(bg, text_fg, if dark { 0.06 } else { 0.045 });
        let inline_bg = mix(bg, text_fg, 0.10);
        let status_bg = mix(bg, text_fg, 0.08);
        let accent = readable(bg, 212.0, 0.38);
        // Inline code draws `warm` on `inline_bg`, everything else on `bg`.
        let warm = readable_on(&[bg, inline_bg], 35.0, 0.35);
        // Muted/subtle tones derived from the status bar's own background.
        let on_status =
            |t, min| fg(mix_with_contrast(status_bg, text_fg, t, min)).on(status_bg.color());
        let match_s = search_match_style(bg, text_fg, mix(bg, warm, 0.28));
        let alert = |hue: f64| fg(readable(bg, hue, 0.35));

        let accent_s = fg(accent);
        let muted_s = fg(muted);
        let subtle_s = fg(subtle);
        Self {
            name,
            dark,
            bg: Some(bg),
            fg: Some(text_fg),
            text: PLAIN,
            muted: muted_s,
            subtle: subtle_s,
            accent: accent_s,
            code_bg: Some(code_bg.color()),
            code_gutter: subtle_s,
            code_text: PLAIN,
            code_label: subtle_s,
            inline_code: fg(warm).on(inline_bg.color()),
            headings: [
                accent_s.bold(),
                accent_s.bold(),
                PLAIN.bold(),
                muted_s.bold(),
                muted_s.italic(),
                subtle_s.italic(),
            ],
            h1_rule: fg(rule),
            h1_rule_glyph: "─",
            h2_rule: None,
            rule: fg(rule),
            quote_bar: subtle_s,
            quote_glyph: "▏ ",
            quote_text: muted_s,
            bullet: subtle_s,
            task_open: subtle_s,
            task_done_marker: accent_s,
            task_done: muted_s,
            task_glyphs: ["☐ ", "☑ "],
            link: accent_s.dotted_underline(Some(subtle.color())),
            link_url: fg(url),
            image: muted_s.italic(),
            footnote: accent_s,
            meta_key: muted_s,
            meta_value: PLAIN,
            meta_bar: subtle_s,
            table_border: subtle_s,
            table_header: PLAIN.bold(),
            html: muted_s,
            kbd: PLAIN.bold().on(inline_bg.color()),
            mark: alert(40.0).bold(),
            // Drawn on the inline-code tint; also readable on the page and
            // on a code panel (which replaces the background).
            // Distinct from inline code and text at 256 colours too.
            hidden: fg(readable_on_256(
                &[bg, inline_bg, code_bg],
                15.0,
                0.45,
                &[warm, text_fg],
            ))
            .on(inline_bg.color()),
            alerts: [
                accent_s,
                alert(145.0),
                alert(270.0),
                alert(40.0),
                alert(0.0),
            ],
            search_match: match_s,
            search_current: fg(bg).on(warm.color()),
            link_selected: fg(bg).on(accent.color()),
            status_bar: on_status(0.62, MIN_CONTRAST),
            status_name: PLAIN.on(status_bg.color()),
            status_dim: on_status(0.30, 1.8),
            help_title: PLAIN.bold(),
            help_key: accent_s,
            help_text: PLAIN,
            diagram: DiagramStyles {
                border: fg(mix_with_contrast(bg, text_fg, 0.42, 2.2)),
                line: subtle_s,
                arrow: accent_s.bold(),
                node: PLAIN,
                title: PLAIN.bold(),
                label: muted_s.italic(),
                note_border: fg(mix(bg, warm, 0.55)),
                note_text: fg(warm),
                caption: subtle_s,
            },
            syntax: Syntax::derived(dark, text_fg, code_bg),
        }
    }

    pub fn dark() -> Self {
        Self::derived(ThemeName::Dark, DARK_BG, DARK_FG)
    }

    pub fn light() -> Self {
        Self::derived(ThemeName::Light, LIGHT_BG, LIGHT_FG)
    }

    /// Only the 16 named ANSI colours, so the terminal's own palette applies.
    pub const fn ansi() -> Self {
        let muted = PLAIN.dim();
        let subtle = SpanStyle::fg(Color::DarkGrey);
        let accent = SpanStyle::fg(Color::Blue);
        let code = SpanStyle::fg(Color::DarkCyan);
        Self {
            name: ThemeName::Ansi,
            dark: true,
            bg: None,
            fg: None,
            text: PLAIN,
            muted,
            subtle,
            accent,
            code_bg: None,
            code_gutter: subtle,
            code_text: PLAIN,
            code_label: subtle,
            inline_code: code,
            headings: [
                accent.bold(),
                accent.bold(),
                PLAIN.bold(),
                muted.bold(),
                PLAIN.italic(),
                muted.italic(),
            ],
            h1_rule: subtle,
            h1_rule_glyph: "─",
            h2_rule: None,
            rule: subtle,
            quote_bar: subtle,
            quote_glyph: "▏ ",
            quote_text: muted,
            bullet: subtle,
            task_open: subtle,
            task_done_marker: accent,
            task_done: muted,
            task_glyphs: ["☐ ", "☑ "],
            link: accent.dotted_underline(Some(Color::DarkGrey)),
            link_url: subtle,
            image: muted.italic(),
            footnote: accent,
            meta_key: muted,
            meta_value: PLAIN,
            meta_bar: subtle,
            table_border: subtle,
            table_header: PLAIN.bold(),
            html: muted,
            kbd: PLAIN.bold(),
            mark: SpanStyle::fg(Color::DarkYellow).bold(),
            hidden: SpanStyle::fg(Color::DarkRed).bold(),
            alerts: [
                accent,
                SpanStyle::fg(Color::DarkGreen),
                SpanStyle::fg(Color::DarkMagenta),
                SpanStyle::fg(Color::DarkYellow),
                SpanStyle::fg(Color::DarkRed),
            ],
            search_match: SpanStyle::fg(Color::Black).on(Color::DarkYellow),
            search_current: SpanStyle::fg(Color::Black).on(Color::DarkCyan).bold(),
            link_selected: SpanStyle::fg(Color::Black).on(Color::Blue),
            status_bar: muted,
            status_name: PLAIN.bold(),
            status_dim: subtle,
            help_title: PLAIN.bold(),
            help_key: accent,
            help_text: PLAIN,
            // The warm tone is DarkYellow (ANSI 3, as for `mark`): bright
            // Yellow is unreadable on light terminals.
            diagram: DiagramStyles {
                border: subtle,
                line: subtle.dim(),
                arrow: accent.bold(),
                node: PLAIN,
                title: PLAIN.bold(),
                label: PLAIN.dim().italic(),
                note_border: SpanStyle::fg(Color::DarkYellow).dim(),
                note_text: SpanStyle::fg(Color::DarkYellow),
                caption: subtle,
            },
            syntax: Syntax {
                theme: "base16-ocean.dark",
                mode: SyntaxMode::Ansi,
                mute: 0.0,
                toward: None,
                panel: None,
            },
        }
    }

    /// No colours at all: bold, italic, dim and underline only.
    pub const fn mono() -> Self {
        let muted = PLAIN.dim();
        Self {
            name: ThemeName::Mono,
            dark: true,
            bg: None,
            fg: None,
            text: PLAIN,
            muted,
            subtle: muted,
            accent: PLAIN,
            code_bg: None,
            code_gutter: muted,
            code_text: PLAIN,
            code_label: muted,
            inline_code: PLAIN,
            headings: [
                PLAIN.bold(),
                PLAIN.bold(),
                PLAIN.bold(),
                PLAIN.bold(),
                PLAIN.italic(),
                muted.italic(),
            ],
            h1_rule: muted,
            h1_rule_glyph: "─",
            h2_rule: None,
            rule: muted,
            quote_bar: muted,
            quote_glyph: "▏ ",
            quote_text: PLAIN,
            bullet: PLAIN,
            task_open: PLAIN,
            task_done_marker: PLAIN,
            task_done: muted,
            task_glyphs: ["☐ ", "☑ "],
            link: PLAIN.underline(),
            link_url: muted,
            image: PLAIN.italic(),
            footnote: PLAIN,
            meta_key: muted,
            meta_value: PLAIN,
            meta_bar: muted,
            table_border: muted,
            table_header: PLAIN.bold(),
            html: muted,
            kbd: PLAIN.bold(),
            mark: PLAIN.bold(),
            hidden: muted.underline(),
            alerts: [PLAIN; 5],
            // The pager draws search matches and the status bar in reverse
            // video for `mono` (see `Theme::is_mono`).
            search_match: PLAIN,
            search_current: PLAIN.bold().underline(),
            link_selected: PLAIN.bold().underline(),
            status_bar: PLAIN,
            status_name: PLAIN,
            status_dim: PLAIN,
            help_title: PLAIN.bold(),
            help_key: PLAIN.bold(),
            help_text: PLAIN,
            diagram: DiagramStyles {
                border: PLAIN,
                line: muted,
                arrow: PLAIN.bold(),
                node: PLAIN,
                title: PLAIN.bold(),
                label: PLAIN.italic(),
                note_border: muted,
                note_text: PLAIN.italic(),
                caption: muted,
            },
            syntax: Syntax {
                theme: "InspiredGitHub",
                mode: SyntaxMode::Mono,
                mute: 0.0,
                toward: None,
                panel: None,
            },
        }
    }

    /// The 1.x palette (commit `e1b5101`).
    pub fn classic() -> Self {
        let rgb = |r, g, b| fg(Rgb::new(r, g, b));
        let rule = rgb(70, 75, 80);
        let muted = rgb(140, 140, 150);
        let subtle = rgb(100, 100, 110).dim();
        let accent = rgb(110, 166, 220);
        let green = rgb(126, 178, 148);
        let blue = rgb(130, 170, 210);
        let purple = rgb(176, 154, 210);
        let orange = rgb(210, 168, 120);
        let teal = rgb(100, 170, 150);
        let search_fg = Rgb::new(240, 235, 220).color();
        let status_bg = Rgb::new(40, 42, 46).color();
        Self {
            name: ThemeName::Classic,
            dark: true,
            bg: Some(DARK_BG),
            fg: Some(DARK_FG),
            text: PLAIN,
            muted,
            subtle,
            accent,
            code_bg: None,
            code_gutter: rule,
            code_text: PLAIN,
            code_label: subtle,
            inline_code: rgb(210, 160, 100),
            headings: [
                rgb(224, 220, 210).bold(),
                green.bold(),
                blue.bold(),
                purple.bold(),
                orange.bold(),
                muted.bold(),
            ],
            h1_rule: rgb(180, 142, 100),
            h1_rule_glyph: "━",
            h2_rule: Some(rule),
            rule,
            quote_bar: rgb(80, 100, 120),
            quote_glyph: "▎ ",
            quote_text: PLAIN,
            bullet: teal,
            task_open: teal,
            task_done_marker: teal,
            task_done: PLAIN,
            task_glyphs: ["[ ] ", "[✓] "],
            link: accent.underline(),
            link_url: subtle,
            image: rgb(190, 140, 200),
            footnote: teal,
            meta_key: rgb(126, 150, 140),
            meta_value: muted,
            meta_bar: rule,
            table_border: rule,
            table_header: blue.bold(),
            html: PLAIN.dim(),
            kbd: PLAIN.bold().on(Rgb::new(60, 63, 68).color()),
            mark: rgb(230, 200, 120).bold(),
            hidden: rgb(225, 130, 120).on(Rgb::new(58, 40, 40).color()),
            alerts: [accent, green, purple, orange, rgb(220, 110, 110)],
            search_match: SpanStyle::fg(search_fg).on(Rgb::new(100, 80, 30).color()),
            search_current: SpanStyle::fg(search_fg).on(Rgb::new(180, 120, 30).color()),
            link_selected: SpanStyle::fg(search_fg).on(Rgb::new(40, 90, 150).color()),
            status_bar: rgb(160, 160, 165).on(status_bg),
            status_name: rgb(160, 160, 165).on(status_bg),
            status_dim: rgb(160, 160, 165).on(status_bg).dim(),
            help_title: green.bold(),
            help_key: orange.bold(),
            help_text: PLAIN,
            // The 1.x look: cyan diagrams, grey lines and labels.
            diagram: DiagramStyles {
                border: SpanStyle::fg(Color::Cyan),
                line: SpanStyle::fg(Color::DarkGrey),
                arrow: SpanStyle::fg(Color::Cyan),
                node: SpanStyle::fg(Color::Cyan),
                title: SpanStyle::fg(Color::Cyan).bold(),
                label: SpanStyle::fg(Color::DarkGrey),
                note_border: SpanStyle::fg(Color::DarkGrey),
                note_text: SpanStyle::fg(Color::Yellow),
                caption: SpanStyle::fg(Color::DarkGrey).dim(),
            },
            syntax: Syntax {
                theme: "base16-ocean.dark",
                mode: SyntaxMode::Rgb,
                mute: 0.0,
                toward: None,
                panel: None,
            },
        }
    }

    /// The built-in theme with this name. `Auto` without terminal colours
    /// gives `dark`.
    pub fn builtin(name: ThemeName) -> Self {
        match name {
            ThemeName::Auto | ThemeName::Dark => Self::dark(),
            ThemeName::Light => Self::light(),
            ThemeName::Ansi => Self::ansi(),
            ThemeName::Mono => Self::mono(),
            ThemeName::Classic => Self::classic(),
        }
    }

    /// `mono` uses reverse video for search matches and the status bar.
    pub fn is_mono(&self) -> bool {
        self.name == ThemeName::Mono
    }

    /// Style of a heading level (1..=6).
    pub fn heading(&self, level: usize) -> SpanStyle {
        self.headings[level.clamp(1, 6) - 1]
    }
}

/// What is known about the terminal when choosing a theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThemeContext {
    /// `NO_COLOR` is set.
    pub no_color: bool,
    /// The terminal has only 16 colours.
    pub only_16_colors: bool,
    /// Background and foreground reported by the terminal (OSC 11/10).
    pub colors: Option<(Rgb, Rgb)>,
    /// Light/dark hint without exact colours (`COLORFGBG`); `Some(true)` = light.
    pub light_hint: Option<bool>,
}

/// Pick the theme to use.
///
/// `NO_COLOR` forces `mono`. On a 16-colour terminal every RGB theme becomes
/// `ansi`. `auto` derives the palette from the terminal's colours if they
/// are known, else uses the light/dark hint, else `dark`.
pub fn resolve(choice: ThemeName, ctx: &ThemeContext) -> Theme {
    if ctx.no_color || choice == ThemeName::Mono {
        return Theme::mono();
    }
    if ctx.only_16_colors || choice == ThemeName::Ansi {
        return Theme::ansi();
    }
    match choice {
        ThemeName::Auto => match (ctx.colors, ctx.light_hint) {
            (Some((bg, fg)), _) => Theme::derived(ThemeName::Auto, bg, fg),
            (None, Some(true)) => Theme::light(),
            (None, _) => Theme::dark(),
        },
        other => Theme::builtin(other),
    }
}

// ---------------------------------------------------------------------------
// The process-wide theme
// ---------------------------------------------------------------------------

static CURRENT: OnceLock<Theme> = OnceLock::new();
static FALLBACK: LazyLock<Theme> = LazyLock::new(Theme::dark);

/// Set the theme for this process. Only the first call has an effect.
pub fn set_current(theme: Theme) {
    let _ = CURRENT.set(theme);
}

/// The theme set with [`set_current`], or `dark` if none was set (tests).
pub fn current() -> &'static Theme {
    CURRENT.get().unwrap_or_else(|| &FALLBACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Rgb = Rgb::new(0, 0, 0);
    const WHITE: Rgb = Rgb::new(255, 255, 255);
    const MID_GREY: Rgb = Rgb::new(0x80, 0x80, 0x80);

    fn rgb_of(style: SpanStyle) -> Option<Rgb> {
        style.fg.and_then(Rgb::from_color)
    }

    #[test]
    fn test_mix_endpoints_and_middle() {
        let a = Rgb::new(0, 100, 200);
        let b = Rgb::new(200, 100, 0);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), Rgb::new(100, 100, 100));
        assert_eq!(mix(a, b, 7.0), b, "t is clamped");
    }

    #[test]
    fn test_luminance_and_contrast() {
        assert!(luminance(BLACK).abs() < 1e-9);
        assert!((luminance(WHITE) - 1.0).abs() < 1e-9);
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 1e-9);
        assert!((contrast(WHITE, BLACK) - 21.0).abs() < 1e-9);
        assert!((contrast(MID_GREY, MID_GREY) - 1.0).abs() < 1e-9);
        // Known value: #767676 on white is 4.54:1.
        let c = contrast(Rgb::new(0x76, 0x76, 0x76), WHITE);
        assert!((c - 4.54).abs() < 0.01, "{c}");
    }

    #[test]
    fn test_hsl_round_trip() {
        assert_eq!(hsl(0.0, 1.0, 0.5), Rgb::new(255, 0, 0));
        assert_eq!(hsl(120.0, 1.0, 0.5), Rgb::new(0, 255, 0));
        assert_eq!(hsl(240.0, 1.0, 0.5), Rgb::new(0, 0, 255));
        assert_eq!(hsl(0.0, 0.0, 1.0), WHITE);
        for c in [
            Rgb::new(12, 200, 99),
            Rgb::new(250, 10, 128),
            Rgb::new(30, 30, 30),
        ] {
            let (h, s, l) = to_hsl(c);
            let back = hsl(h, s, l);
            let close = |x: u8, y: u8| x.abs_diff(y) <= 1;
            assert!(
                close(back.r, c.r) && close(back.g, c.g) && close(back.b, c.b),
                "{c} -> {back}"
            );
        }
    }

    #[test]
    fn test_readable_meets_contrast_on_any_background() {
        for bg in [DARK_BG, LIGHT_BG, BLACK, WHITE, MID_GREY] {
            for hue in [0.0, 35.0, 40.0, 145.0, 212.0, 270.0] {
                let c = readable(bg, hue, 0.38);
                let cr = contrast(c, bg);
                assert!(cr >= MIN_CONTRAST, "hue {hue} on {bg}: {c} has {cr:.2}");
            }
        }
    }

    #[test]
    fn test_readable_is_close_to_ideal() {
        let cr = contrast(readable(DARK_BG, 212.0, 0.38), DARK_BG);
        assert!((MIN_CONTRAST..5.5).contains(&cr), "{cr}");
    }

    /// Foreground roles that carry content must reach 4.5:1 against the
    /// theme's background; `subtle` (structure) at least 1.8:1.
    fn assert_theme_contrast(theme: &Theme) {
        let bg = theme.bg.expect("rgb theme has a bg");
        let mut roles: Vec<(&str, SpanStyle)> = vec![
            ("muted", theme.muted),
            ("accent", theme.accent),
            ("inline_code", theme.inline_code),
            ("quote_text", theme.quote_text),
            ("link", theme.link),
            ("image", theme.image),
            ("footnote", theme.footnote),
            ("meta_key", theme.meta_key),
            ("meta_value", theme.meta_value),
            ("table_header", theme.table_header),
            ("mark", theme.mark),
            ("help_key", theme.help_key),
        ];
        for (i, h) in theme.headings.iter().take(5).enumerate() {
            roles.push((["h1", "h2", "h3", "h4", "h5"][i], *h));
        }
        for (i, a) in theme.alerts.iter().enumerate() {
            roles.push((["note", "tip", "important", "warning", "caution"][i], *a));
        }
        for (name, style) in roles {
            if let Some(c) = rgb_of(style) {
                let cr = contrast(c, bg);
                assert!(cr >= MIN_CONTRAST, "{}: {name} {c} = {cr:.2}", theme.name);
            }
        }
        let subtle = rgb_of(theme.subtle).expect("subtle has a colour");
        assert!(contrast(subtle, bg) >= 1.8, "{}: subtle", theme.name);
        if theme.name != ThemeName::Classic {
            let url = rgb_of(theme.link_url).expect("link_url has a colour");
            assert!(contrast(url, bg) >= 3.0, "{}: link_url", theme.name);
        }
    }

    /// Roles drawn on their own background (inline code, kbd, status bar,
    /// search, selected link) are checked against that background: 4.5:1
    /// (structure 1.8:1), or the text colour's own contrast there if lower.
    /// Search and selection highlights must stay as readable as the text on
    /// the page.
    fn assert_role_backgrounds(theme: &Theme) {
        let page = theme.bg.expect("rgb theme has a bg");
        let text = theme.fg.expect("rgb theme has a fg");
        for (name, style, min, on_page) in [
            ("inline_code", theme.inline_code, MIN_CONTRAST, false),
            ("kbd", theme.kbd, MIN_CONTRAST, false),
            ("hidden", theme.hidden, MIN_CONTRAST, false),
            ("search_match", theme.search_match, MIN_CONTRAST, true),
            ("search_current", theme.search_current, MIN_CONTRAST, true),
            ("link_selected", theme.link_selected, MIN_CONTRAST, true),
            ("status_bar", theme.status_bar, MIN_CONTRAST, false),
            ("status_name", theme.status_name, MIN_CONTRAST, false),
            ("status_dim", theme.status_dim, 1.8, false),
        ] {
            let bg = style.bg.and_then(Rgb::from_color).expect(name);
            let c = rgb_of(style).unwrap_or(text);
            let min = min.min(contrast(text, if on_page { page } else { bg }));
            let cr = contrast(c, bg);
            assert!(
                cr >= min - 1e-9,
                "{}: {name} {c} on {bg} = {cr:.2}",
                theme.name
            );
        }
    }

    /// Hidden-character markers keep their colour on a code panel (which
    /// replaces their background) and on the page.
    #[test]
    fn test_hidden_marker_readable_everywhere() {
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::derived(ThemeName::Auto, MID_GREY, BLACK),
            Theme::derived(ThemeName::Auto, BLACK, WHITE),
        ] {
            let c = rgb_of(theme.hidden).expect("hidden has a colour");
            let panel = theme.code_bg.and_then(Rgb::from_color).expect("panel");
            for bg in [panel, theme.bg.expect("bg")] {
                assert!(
                    contrast(c, bg) >= MIN_CONTRAST,
                    "{}: {c} on {bg}",
                    theme.name
                );
            }
        }
        for theme in [Theme::ansi(), Theme::mono(), Theme::classic()] {
            assert_ne!(theme.hidden, PLAIN, "{}", theme.name);
        }
    }

    fn q256(c: Rgb) -> Rgb {
        palette_256(quantize_256(c))
    }

    /// At 256 colours the hidden marker still stands out: its colour
    /// differs from the inline-code and text colours, and stays at 4.5:1
    /// on its own background, the page and a code panel.
    #[test]
    fn test_hidden_marker_distinct_and_readable_at_256_colours() {
        assert_eq!(
            palette_256(16 + 36 * 2 + 6 * 3 + 4),
            Rgb::new(135, 175, 215)
        );
        assert_eq!(palette_256(233), Rgb::new(18, 18, 18));
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::classic(),
            // Not (MID_GREY, BLACK): at 256 colours only black and the two
            // darkest greys reach 4.5:1 on mid grey, so it cannot differ.
            Theme::derived(ThemeName::Auto, MID_GREY, WHITE),
            Theme::derived(ThemeName::Auto, BLACK, WHITE),
            Theme::derived(ThemeName::Auto, WHITE, BLACK),
            Theme::derived(
                ThemeName::Auto,
                Rgb::new(0x00, 0x2b, 0x36),
                Rgb::new(0x83, 0x94, 0x96),
            ),
        ] {
            let name = theme.name;
            let c = q256(rgb_of(theme.hidden).expect("hidden has a colour"));
            for other in [theme.inline_code, theme.text] {
                let other = rgb_of(other).or(theme.fg).expect("a colour");
                assert_ne!(c, q256(other), "{name} {:?}: hidden like text", theme.bg);
            }
            let bgs = [theme.hidden.bg, theme.code_bg, theme.bg.map(Rgb::color)];
            for bg in bgs.into_iter().flatten().filter_map(Rgb::from_color) {
                let cr = contrast(c, q256(bg));
                assert!(cr >= MIN_CONTRAST, "{name}: {c} on {bg} = {cr:.2}");
            }
        }
    }

    #[test]
    fn test_roles_contrast_on_their_own_background() {
        assert_role_backgrounds(&Theme::dark());
        assert_role_backgrounds(&Theme::light());
        for (bg, fg) in [
            (BLACK, WHITE),
            (WHITE, BLACK),
            (MID_GREY, BLACK),
            (MID_GREY, WHITE),
            (Rgb::new(0x00, 0x2b, 0x36), Rgb::new(0x83, 0x94, 0x96)), // solarized dark
            (Rgb::new(0xfd, 0xf6, 0xe3), Rgb::new(0x65, 0x7b, 0x83)), // solarized light
            (Rgb::new(0x28, 0x28, 0x28), Rgb::new(0xeb, 0xdb, 0xb2)), // gruvbox dark
        ] {
            assert_role_backgrounds(&Theme::derived(ThemeName::Auto, bg, fg));
        }
    }

    #[test]
    fn test_builtin_themes_contrast() {
        assert_theme_contrast(&Theme::dark());
        assert_theme_contrast(&Theme::light());
        assert_theme_contrast(&Theme::classic());
        for (bg, fg) in [
            (BLACK, WHITE),
            (WHITE, BLACK),
            (MID_GREY, BLACK),
            (Rgb::new(0x00, 0x2b, 0x36), Rgb::new(0x83, 0x94, 0x96)), // solarized dark
            (Rgb::new(0xfd, 0xf6, 0xe3), Rgb::new(0x65, 0x7b, 0x83)), // solarized light
        ] {
            let theme = Theme::derived(ThemeName::Auto, bg, fg);
            for style in [theme.accent, theme.inline_code, theme.alerts[4]] {
                let c = rgb_of(style).unwrap();
                assert!(contrast(c, bg) >= MIN_CONTRAST, "{c} on {bg}");
            }
        }
    }

    /// Contrast of highlighted code against the code panel: `(plain, min)`,
    /// where `plain` is the syntect theme's default text colour and `min`
    /// the weakest token of a short Rust snippet.
    fn code_contrast(theme: &Theme) -> (f64, f64) {
        use crate::highlight::{Budget, highlight_code};
        let panel = theme.code_bg.and_then(Rgb::from_color).unwrap();
        let text = theme.fg.unwrap();
        let tokens = |code: &str, lang: &str| -> Vec<f64> {
            highlight_code(code, lang, theme, &mut Budget::default())
                .iter()
                .flat_map(|l| l.spans.clone())
                .filter(|s| !s.text.trim().is_empty())
                .map(|s| contrast(rgb_of(s.style).unwrap_or(text), panel))
                .collect()
        };
        let plain = tokens("plain words", "txt")
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let snippet =
            "// sum\nfn add(a: u32, b: u32) -> u32 {\n    let s = \"x\";\n    a + b * 2\n}\n";
        let min = tokens(snippet, "rust")
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        (plain, min)
    }

    #[test]
    fn test_is_dark_follows_text_colour() {
        assert!(is_dark(BLACK, WHITE));
        assert!(!is_dark(WHITE, BLACK));
        // Same background, opposite text: opposite sides.
        assert!(is_dark(MID_GREY, WHITE));
        assert!(!is_dark(MID_GREY, BLACK));
        // Text as light as the background: the background decides.
        assert!(is_dark(DARK_BG, DARK_BG));
        assert!(!is_dark(MID_GREY, MID_GREY));
        assert!(is_dark(
            Rgb::new(0x70, 0x70, 0x70),
            Rgb::new(0x70, 0x70, 0x70)
        ));
    }

    /// The light/dark side (and so the syntect theme) follows the terminal's
    /// own text colour, not a fixed luminance threshold: dark text on a
    /// mid-grey or pastel background must not get the dark-mode palette.
    #[test]
    fn test_derived_code_readable_on_mid_backgrounds() {
        for (bg, fg, min) in [
            (MID_GREY, BLACK, 3.0),
            (Rgb::new(0xff, 0x8c, 0xd9), Rgb::new(0x0b, 0x0b, 0x0b), 3.0),
            (Rgb::new(0xaa, 0xaa, 0xaa), BLACK, 3.0),
            (MID_GREY, WHITE, 2.4),
        ] {
            let theme = Theme::derived(ThemeName::Auto, bg, fg);
            let (plain, _) = code_contrast(&theme);
            assert!(plain >= min, "{bg}/{fg}: plain code {plain:.2}");
        }
    }

    /// Every syntax token reaches 3:1 against the code panel when the text
    /// colour allows it, on any background.
    #[test]
    fn test_derived_code_tokens_have_contrast_floor() {
        for (bg, fg) in [
            (MID_GREY, BLACK),
            (MID_GREY, WHITE),
            (Rgb::new(0xff, 0x8c, 0xd9), Rgb::new(0x0b, 0x0b, 0x0b)),
            (Rgb::new(0xaa, 0xaa, 0xaa), BLACK),
            (Rgb::new(0x92, 0x92, 0x92), BLACK),
            (Rgb::new(0xfd, 0xf6, 0xe3), Rgb::new(0x65, 0x7b, 0x83)), // solarized light
            (BLACK, WHITE),
            (WHITE, BLACK),
        ] {
            let theme = Theme::derived(ThemeName::Auto, bg, fg);
            let (_, min) = code_contrast(&theme);
            assert!(min >= 3.0, "{bg}/{fg}: weakest token {min:.2}");
        }
    }

    /// The floor does not touch tokens that already pass: `dark` and
    /// `light` highlight valid code exactly as without it. (syntect's
    /// "invalid" scope, e.g. Rust code tagged `json`, is below 3:1 and is
    /// lifted.)
    #[test]
    fn test_code_floor_keeps_builtin_output() {
        use crate::highlight::{Budget, highlight_code};
        let samples = [
            (
                "rust",
                "// sum\nfn add(a: u32) -> u32 {\n    let s = \"x\";\n    a * 2\n}\n",
            ),
            (
                "python",
                "# sum\ndef add(a, b=2):\n    return f\"{a}\" + str(b)\n",
            ),
            ("sh", "# run\nfor f in *.md; do echo \"$f\" | wc -l; done\n"),
            ("json", "{\"a\": [1, true, null, \"x\"]}\n"),
        ];
        for theme in [Theme::dark(), Theme::light()] {
            let mut unfloored = theme.clone();
            unfloored.syntax.panel = None;
            let spans = |t: &Theme, lang: &str, code: &str| -> Vec<(String, SpanStyle)> {
                highlight_code(code, lang, t, &mut Budget::default())
                    .into_iter()
                    .flat_map(|l| l.spans)
                    .map(|s| (s.text, s.style))
                    .collect()
            };
            for (lang, code) in samples {
                assert_eq!(
                    spans(&theme, lang, code),
                    spans(&unfloored, lang, code),
                    "{} {lang}",
                    theme.name
                );
            }
        }
    }

    /// Diagram roles against the theme's background: content (node, title,
    /// label, note text) 4.5:1, arrowheads 3:1, borders 2.2:1, lines 1.8:1.
    /// Uncoloured roles use the terminal's text colour; no role has to beat
    /// the contrast of the text colour itself.
    fn assert_diagram_contrast(theme: &Theme) {
        let bg = theme.bg.expect("rgb theme has a bg");
        let text = theme.fg.expect("rgb theme has a fg");
        let d = theme.diagram;
        for (name, style, min) in [
            ("node", d.node, MIN_CONTRAST),
            ("title", d.title, MIN_CONTRAST),
            ("label", d.label, MIN_CONTRAST),
            ("note_text", d.note_text, MIN_CONTRAST),
            ("arrow", d.arrow, 3.0),
            ("border", d.border, 2.2),
            ("line", d.line, 1.8),
        ] {
            let c = rgb_of(style).unwrap_or(text);
            let min = min.min(contrast(text, bg));
            let cr = contrast(c, bg);
            assert!(
                cr >= min - 1e-9,
                "{}: diagram {name} {c} = {cr:.2}",
                theme.name
            );
        }
    }

    #[test]
    fn test_diagram_contrast() {
        assert_diagram_contrast(&Theme::dark());
        assert_diagram_contrast(&Theme::light());
        for (bg, fg) in [
            (BLACK, WHITE),
            (WHITE, BLACK),
            (MID_GREY, BLACK),
            (Rgb::new(0x00, 0x2b, 0x36), Rgb::new(0x83, 0x94, 0x96)), // solarized dark
            (Rgb::new(0xfd, 0xf6, 0xe3), Rgb::new(0x65, 0x7b, 0x83)), // solarized light
        ] {
            assert_diagram_contrast(&Theme::derived(ThemeName::Auto, bg, fg));
        }
    }

    #[test]
    fn test_diagram_roles_are_calm() {
        for t in [Theme::dark(), Theme::light()] {
            let d = t.diagram;
            // Only arrowheads carry the accent; node text is body text.
            assert_eq!(d.arrow.fg, t.accent.fg);
            assert!(d.arrow.bold);
            assert_eq!(d.node, SpanStyle::PLAIN);
            assert_eq!(d.title, SpanStyle::PLAIN.bold());
            assert_eq!(d.label, t.muted.italic());
            assert_eq!(d.line, t.subtle);
            assert_eq!(d.caption, t.code_label);
            // Notes use the warm tone of inline code.
            assert_eq!(d.note_text.fg, t.inline_code.fg);
            for s in [d.border, d.line, d.label, d.note_border] {
                assert_ne!(s.fg, t.accent.fg);
            }
        }
        let classic = Theme::classic().diagram;
        assert_eq!(classic.node.fg, Some(Color::Cyan));
        assert_eq!(classic.line.fg, Some(Color::DarkGrey));
        let mono = Theme::mono().diagram;
        for s in [
            mono.border,
            mono.line,
            mono.arrow,
            mono.label,
            mono.note_text,
        ] {
            assert!(s.fg.is_none() && s.bg.is_none());
        }
        let ansi = Theme::ansi().diagram;
        for s in [ansi.border, ansi.arrow, ansi.label, ansi.note_text] {
            assert!(rgb_of(s).is_none());
        }
    }

    #[test]
    fn test_classic_keeps_1x_palette() {
        let t = Theme::classic();
        assert_eq!(rgb_of(t.headings[1]), Some(Rgb::new(126, 178, 148)));
        assert_eq!(rgb_of(t.inline_code), Some(Rgb::new(210, 160, 100)));
        assert_eq!(rgb_of(t.h1_rule), Some(Rgb::new(180, 142, 100)));
        assert_eq!(t.h1_rule_glyph, "━");
        assert!(t.h2_rule.is_some());
        assert!(t.syntax.mute.abs() < f64::EPSILON);
    }

    #[test]
    fn test_dark_and_light_are_calm() {
        for t in [Theme::dark(), Theme::light()] {
            // H1/H2 share the accent; H3 has no colour; body text has none.
            assert_eq!(t.headings[0].fg, t.accent.fg);
            assert_eq!(t.headings[1].fg, t.accent.fg);
            assert_eq!(t.headings[2].fg, None);
            assert_eq!(t.text, SpanStyle::PLAIN);
            assert!(t.code_bg.is_some());
            assert!(t.h2_rule.is_none());
        }
        assert!(Theme::dark().dark);
        assert!(!Theme::light().dark);
        assert_eq!(Theme::light().syntax.theme, "InspiredGitHub");
    }

    #[test]
    fn test_mono_and_ansi_have_no_rgb() {
        for t in [Theme::mono(), Theme::ansi()] {
            assert!(t.code_bg.is_none());
            for s in [t.accent, t.muted, t.subtle, t.inline_code, t.link] {
                assert!(rgb_of(s).is_none(), "{}", t.name);
            }
        }
        let m = Theme::mono();
        for s in [m.accent, m.inline_code, m.link, m.headings[0], m.alerts[0]] {
            assert!(s.fg.is_none() && s.bg.is_none());
        }
    }

    #[test]
    fn test_resolve() {
        let ctx = ThemeContext::default();
        assert_eq!(resolve(ThemeName::Auto, &ctx).name, ThemeName::Dark);
        assert_eq!(resolve(ThemeName::Classic, &ctx).name, ThemeName::Classic);
        let light = ThemeContext {
            light_hint: Some(true),
            ..ctx
        };
        assert_eq!(resolve(ThemeName::Auto, &light).name, ThemeName::Light);
        assert_eq!(resolve(ThemeName::Dark, &light).name, ThemeName::Dark);
        let known = ThemeContext {
            colors: Some((WHITE, BLACK)),
            ..light
        };
        let t = resolve(ThemeName::Auto, &known);
        assert_eq!(t.name, ThemeName::Auto);
        assert!(!t.dark);
        let no_color = ThemeContext {
            no_color: true,
            ..known
        };
        assert_eq!(resolve(ThemeName::Classic, &no_color).name, ThemeName::Mono);
        let c16 = ThemeContext {
            only_16_colors: true,
            ..ctx
        };
        assert_eq!(resolve(ThemeName::Auto, &c16).name, ThemeName::Ansi);
        assert_eq!(resolve(ThemeName::Light, &c16).name, ThemeName::Ansi);
        assert_eq!(resolve(ThemeName::Mono, &c16).name, ThemeName::Mono);
    }

    #[test]
    fn test_quantize_256_cube_round_trip() {
        for ri in 0..6u8 {
            for gi in 0..6u8 {
                for bi in 0..6u8 {
                    let lv = |i: u8| CUBE_LEVELS[usize::from(i)];
                    let c = Rgb::new(lv(ri), lv(gi), lv(bi));
                    assert_eq!(quantize_256(c), 16 + 36 * ri + 6 * gi + bi, "{c}");
                }
            }
        }
    }

    #[test]
    fn test_quantize_256_greys_and_near_colours() {
        for i in 0..24u8 {
            let v = 8 + 10 * i;
            assert_eq!(quantize_256(Rgb::new(v, v, v)), 232 + i, "grey {v}");
        }
        assert_eq!(quantize_256(Rgb::new(250, 3, 2)), 196);
        // The dark reference bg is nearer to a grey than to the cube.
        let idx = quantize_256(DARK_BG);
        assert!((232..=235).contains(&idx), "{idx}");
    }

    #[test]
    fn test_nearest_ansi16() {
        assert_eq!(nearest_ansi16(Rgb::new(250, 10, 10)), Color::Red);
        assert_eq!(nearest_ansi16(Rgb::new(10, 10, 10)), Color::Black);
        assert_eq!(nearest_ansi16(Rgb::new(120, 120, 130)), Color::DarkGrey);
    }

    #[test]
    fn test_theme_name_parse() {
        assert_eq!(ThemeName::parse("Light"), Some(ThemeName::Light));
        assert_eq!(ThemeName::parse(" mono "), Some(ThemeName::Mono));
        assert_eq!(ThemeName::parse("solarized"), None);
        for t in ThemeName::ALL {
            assert_eq!(ThemeName::parse(t.as_str()), Some(t));
        }
    }

    /// Colours belong in themes: no `Color::Rgb` in the non-test code of
    /// any other module (diagrams get their styles from the theme). Every
    /// `.rs` file under `src/` is checked, so new modules are covered too.
    #[test]
    fn test_no_rgb_literals_outside_theme() {
        fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    rust_files(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let names: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(&src)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        for expected in [
            "main.rs",
            "wrap.rs",
            "ascii_render.rs",
            "mermaid/classify.rs",
        ] {
            assert!(names.iter().any(|n| n == expected), "{expected} not found");
        }
        for (name, path) in names.iter().zip(&files) {
            if name == "theme.rs" {
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
            assert!(!code.contains("Color::Rgb"), "{name} uses Color::Rgb");
        }
    }

    #[test]
    fn test_current_falls_back_to_dark() {
        // `set_current` is never called in unit tests.
        assert_eq!(current().name, ThemeName::Dark);
    }
}
