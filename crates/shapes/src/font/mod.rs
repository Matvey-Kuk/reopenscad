//! `text()` and `textmetrics()`: strings turned into 2D shapes from real
//! fonts.
//!
//! * Fonts are found through a [`FontSource`]. [`Fonts`] is the standard
//!   one: the bundled Liberation Sans (regular, bold, italic; the default
//!   font, so a design builds the same on every machine) and then the fonts
//!   installed on the system.
//! * Outlines are TrueType (quadratic) or OpenType PostScript (`CFF `,
//!   cubic); curves are flattened to `$fe`. Every glyph is
//!   cleaned with the exact 2D union, so fonts whose strokes overlap or
//!   touch inside a glyph give a valid shape, and glyphs that run into each
//!   other are merged.
//! * Characters are placed one after another with the font's advance widths
//!   and pair kerning. Scripts that need shaping (Arabic joining, Indic
//!   reordering, ligatures) are not shaped: each character gets its plain
//!   glyph. This is a known gap, planned with the importers.
//! * A font or glyph that is missing is an error that names it. Nothing is
//!   silently replaced.

pub mod cff;
pub mod truetype;

use crate::bool2d::{resolve, union_all, FillRule, FxMap};
use crate::error::{finite, Result, ShapeError};
use crate::predicates::P2;
use crate::shape2d::{fmt_num, Shape2D};
use crate::tess::Tess;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
pub use truetype::{Face, FaceError};

/// The font used when `font=` is not given.
pub const DEFAULT_FONT: &str = "Liberation Sans";

/// Looks fonts up by family and style name.
pub trait FontSource {
    /// The face for a family (as in `font = "Family:style=Bold"`) and style.
    /// `style` is `None` when the design did not ask for one.
    fn face(&self, family: &str, style: Option<&str>) -> Result<Arc<Face>>;
}

static LIBERATION_REGULAR: &[u8] = include_bytes!("../../fonts/LiberationSans-Regular.ttf");
static LIBERATION_BOLD: &[u8] = include_bytes!("../../fonts/LiberationSans-Bold.ttf");
static LIBERATION_ITALIC: &[u8] = include_bytes!("../../fonts/LiberationSans-Italic.ttf");

/// One font file face known to a [`Fonts`] source.
#[derive(Clone, Debug)]
struct Entry {
    family: String,
    style: String,
    from: From,
}

#[derive(Clone, Debug)]
enum From {
    Bundled(&'static [u8]),
    File(PathBuf, u32),
}

/// Bundled fonts first, then the fonts installed on the system.
///
/// The system's font folders are listed the first time a font is asked for
/// that is not bundled (only the name table of each file is read), and
/// parsed faces are kept, so one `Fonts` should live as long as the
/// program.
pub struct Fonts {
    dirs: Vec<PathBuf>,
    system: OnceLock<Vec<Entry>>,
    faces: Mutex<FxMap<(String, String), Arc<Face>>>,
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '_').flat_map(|c| c.to_lowercase()).collect()
}

/// Style names that mean "the plain one".
fn is_regular(style: &str) -> bool {
    matches!(norm(style).as_str(), "regular" | "book" | "roman" | "normal" | "plain" | "")
}

impl Fonts {
    /// Bundled fonts plus the standard font folders of this system.
    pub fn new() -> Fonts {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if cfg!(target_os = "macos") {
            dirs.push("/System/Library/Fonts".into());
            dirs.push("/Library/Fonts".into());
            if let Some(h) = &home {
                dirs.push(h.join("Library/Fonts"));
            }
        } else if cfg!(target_os = "windows") {
            if let Some(w) = std::env::var_os("WINDIR") {
                dirs.push(PathBuf::from(w).join("Fonts"));
            }
        } else {
            dirs.push("/usr/share/fonts".into());
            dirs.push("/usr/local/share/fonts".into());
            if let Some(h) = &home {
                dirs.push(h.join(".fonts"));
                dirs.push(h.join(".local/share/fonts"));
            }
        }
        Fonts::with_dirs(dirs)
    }

    /// Bundled fonts plus the fonts in the given folders (searched with
    /// their subfolders).
    pub fn with_dirs(dirs: Vec<PathBuf>) -> Fonts {
        Fonts { dirs, system: OnceLock::new(), faces: Mutex::new(FxMap::default()) }
    }

    /// Only the bundled fonts: the same result on every machine.
    pub fn bundled_only() -> Fonts {
        Fonts::with_dirs(Vec::new())
    }

    fn bundled() -> [Entry; 3] {
        let e = |style: &str, data: &'static [u8]| Entry {
            family: DEFAULT_FONT.to_string(),
            style: style.to_string(),
            from: From::Bundled(data),
        };
        [e("Regular", LIBERATION_REGULAR), e("Bold", LIBERATION_BOLD), e("Italic", LIBERATION_ITALIC)]
    }

    fn system(&self) -> &[Entry] {
        self.system.get_or_init(|| {
            let mut out = Vec::new();
            for d in &self.dirs {
                scan_dir(d, 0, &mut out);
            }
            // folder order is not stable between runs: sort for determinism
            out.sort_by(|a, b| {
                (norm(&a.family), norm(&a.style), entry_path(a)).cmp(&(norm(&b.family), norm(&b.style), entry_path(b)))
            });
            out
        })
    }

    /// Family names this source can find, for error messages and listings.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = Fonts::bundled().iter().chain(self.system()).map(|e| e.family.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    fn pick<'a>(entries: impl Iterator<Item = &'a Entry>, family: &str, style: Option<&str>) -> (Option<&'a Entry>, Vec<String>) {
        let fam = norm(family);
        let mut styles: Vec<String> = Vec::new();
        let mut found = None;
        for e in entries {
            if norm(&e.family) != fam {
                continue;
            }
            let hit = match style {
                Some(s) => norm(&e.style) == norm(s) || (is_regular(s) && is_regular(&e.style)),
                None => is_regular(&e.style),
            };
            if hit && found.is_none() {
                found = Some(e);
            }
            if !styles.contains(&e.style) {
                styles.push(e.style.clone());
            }
        }
        (found, styles)
    }
}

fn entry_path(e: &Entry) -> PathBuf {
    match &e.from {
        From::Bundled(_) => PathBuf::new(),
        From::File(p, _) => p.clone(),
    }
}

fn scan_dir(dir: &Path, depth: u32, out: &mut Vec<Entry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for item in rd.flatten() {
        let path = item.path();
        let Ok(kind) = item.file_type() else { continue };
        if kind.is_dir() {
            if depth < 6 {
                scan_dir(&path, depth + 1, out);
            }
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
        if !matches!(ext.as_deref(), Some("ttf" | "ttc" | "otf" | "otc")) {
            continue;
        }
        scan_file(&path, out);
    }
}

/// Reads only the table directories and `name` tables of a font file.
fn scan_file(path: &Path, out: &mut Vec<Entry>) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let mut header: Vec<u8> = Vec::new();
    let read_to = |f: &mut std::fs::File, header: &mut Vec<u8>, n: usize| -> bool {
        if n > (1 << 20) {
            return false;
        }
        if header.len() >= n {
            return true;
        }
        let have = header.len();
        header.resize(n, 0);
        f.seek(SeekFrom::Start(have as u64)).is_ok() && f.read_exact(&mut header[have..]).is_ok()
    };
    if !read_to(&mut f, &mut header, 12) {
        return;
    }
    let faces = truetype::face_count(&header).min(256);
    for index in 0..faces {
        let loc = loop {
            match truetype::name_table_location(&header, index) {
                Ok(l) => break l,
                Err(need) => {
                    if !read_to(&mut f, &mut header, need) {
                        return;
                    }
                }
            }
        };
        let Some((off, len)) = loc else { continue };
        if len > (4 << 20) {
            continue;
        }
        let mut name = vec![0u8; len];
        if f.seek(SeekFrom::Start(off as u64)).is_err() || f.read_exact(&mut name).is_err() {
            continue;
        }
        if let Some((family, style)) = truetype::names_from_table(&name) {
            out.push(Entry { family, style, from: From::File(path.to_path_buf(), index) });
        }
    }
}

impl FontSource for Fonts {
    fn face(&self, family: &str, style: Option<&str>) -> Result<Arc<Face>> {
        let key = (norm(family), style.map(norm).unwrap_or_default());
        if let Some(f) = self.faces.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(f.clone());
        }
        let bundled = Fonts::bundled();
        let (mut entry, mut styles) = Fonts::pick(bundled.iter(), family, style);
        let mut family_known = !styles.is_empty();
        if entry.is_none() {
            let (e, s) = Fonts::pick(self.system().iter(), family, style);
            entry = e;
            family_known |= !s.is_empty();
            for x in s {
                if !styles.contains(&x) {
                    styles.push(x);
                }
            }
        }
        let wanted = match style {
            Some(s) => format!("{family}:style={s}"),
            None => family.to_string(),
        };
        let Some(entry) = entry else {
            if family_known {
                return Err(ShapeError::param(format!(
                    "text: the font \"{family}\" has no style \"{}\"; it has: {}",
                    style.unwrap_or("Regular"),
                    styles.join(", ")
                )));
            }
            // name the closest families, to catch typos
            let fam = norm(family);
            let mut near: Vec<String> = self
                .families()
                .into_iter()
                .filter(|n| {
                    let m = norm(n);
                    m.contains(&fam) || fam.contains(&m) || m.chars().zip(fam.chars()).take_while(|(a, b)| a == b).count() >= 4
                })
                .take(6)
                .collect();
            near.dedup();
            let hint = if near.is_empty() { String::new() } else { format!(" Similar names: {}.", near.join(", ")) };
            return Err(ShapeError::param(format!(
                "text: the font \"{family}\" is not installed (looked in the bundled fonts and {}).{hint}",
                if self.dirs.is_empty() {
                    "no system folders".to_string()
                } else {
                    self.dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
                }
            )));
        };
        let (bytes, index): (Arc<[u8]>, u32) = match &entry.from {
            From::Bundled(b) => (Arc::from(*b), 0),
            From::File(p, i) => (
                std::fs::read(p)
                    .map(Arc::from)
                    .map_err(|e| ShapeError::param(format!("text: cannot read the font file {}: {e}", p.display())))?,
                *i,
            ),
        };
        let face = Face::parse(bytes, index).map_err(|e| {
            ShapeError::param(match e {
                FaceError::PostScriptOutlines => format!(
                    "text: the font \"{wanted}\" is a variable font with PostScript (CFF2) outlines, \
                     which are not supported yet; use a TrueType or plain OpenType font"
                ),
                FaceError::Damaged => format!("text: the font file for \"{wanted}\" is damaged or not a TrueType font"),
            })
        })?;
        let face = Arc::new(face);
        self.faces.lock().unwrap_or_else(|e| e.into_inner()).insert(key, face.clone());
        Ok(face)
    }
}

/// `halign=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// `valign=`. Top, centre and bottom refer to the inked height of this
/// string, not of the font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VAlign {
    Top,
    Center,
    #[default]
    Baseline,
    Bottom,
}

/// `direction=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Direction {
    /// left to right
    #[default]
    Ltr,
    /// right to left: the first character is the rightmost
    Rtl,
    /// top to bottom, one character per line, centred
    Ttb,
    /// bottom to top
    Btt,
}

impl HAlign {
    pub fn parse(s: &str) -> Result<HAlign> {
        match s {
            "left" => Ok(HAlign::Left),
            "center" => Ok(HAlign::Center),
            "right" => Ok(HAlign::Right),
            _ => Err(ShapeError::param(format!("text: unknown halign \"{s}\"; use \"left\", \"center\" or \"right\""))),
        }
    }
}

impl VAlign {
    pub fn parse(s: &str) -> Result<VAlign> {
        match s {
            "top" => Ok(VAlign::Top),
            "center" => Ok(VAlign::Center),
            "baseline" => Ok(VAlign::Baseline),
            "bottom" => Ok(VAlign::Bottom),
            _ => Err(ShapeError::param(format!(
                "text: unknown valign \"{s}\"; use \"top\", \"center\", \"baseline\" or \"bottom\""
            ))),
        }
    }
}

impl Direction {
    pub fn parse(s: &str) -> Result<Direction> {
        match s {
            "ltr" => Ok(Direction::Ltr),
            "rtl" => Ok(Direction::Rtl),
            "ttb" => Ok(Direction::Ttb),
            "btt" => Ok(Direction::Btt),
            _ => Err(ShapeError::param(format!("text: unknown direction \"{s}\"; use \"ltr\", \"rtl\", \"ttb\" or \"btt\""))),
        }
    }
}

/// `text(string, size, font, halign, valign, spacing, direction)`.
#[derive(Clone, Debug, PartialEq)]
pub struct TextParams {
    pub text: String,
    /// Height of the letters, roughly the height of a capital, in mm. As in
    /// OpenSCAD the font's em square is `size / 0.72`.
    pub size: f64,
    /// `"Family"` or `"Family:style=Bold"`. `None` is [`DEFAULT_FONT`].
    pub font: Option<String>,
    pub halign: HAlign,
    pub valign: VAlign,
    /// Factor on the distance from one character to the next.
    pub spacing: f64,
    pub direction: Direction,
}

impl TextParams {
    pub fn new(text: &str) -> TextParams {
        TextParams {
            text: text.to_string(),
            size: 10.0,
            font: None,
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            spacing: 1.0,
            direction: Direction::Ltr,
        }
    }
    pub fn size(mut self, size: f64) -> Self {
        self.size = size;
        self
    }
    pub fn font(mut self, font: &str) -> Self {
        self.font = Some(font.to_string());
        self
    }
    pub fn halign(mut self, h: HAlign) -> Self {
        self.halign = h;
        self
    }
    pub fn valign(mut self, v: VAlign) -> Self {
        self.valign = v;
        self
    }
    pub fn spacing(mut self, s: f64) -> Self {
        self.spacing = s;
        self
    }
    pub fn direction(mut self, d: Direction) -> Self {
        self.direction = d;
        self
    }
}

/// Splits `"Family:style=Bold"` into family and style.
pub fn parse_font_spec(spec: &str) -> Result<(String, Option<String>)> {
    let mut parts = spec.split(':');
    let family = parts.next().unwrap_or("").trim();
    if family.is_empty() {
        return Err(ShapeError::param(format!("text: the font \"{spec}\" has no family name")));
    }
    let mut style = None;
    for p in parts {
        let p = p.trim();
        if let Some(v) = p.strip_prefix("style=") {
            style = Some(v.trim().to_string());
        } else if !p.is_empty() {
            return Err(ShapeError::param(format!(
                "text: cannot read \"{p}\" in the font \"{spec}\"; write it as \"Family:style=Bold\""
            )));
        }
    }
    Ok((family.to_string(), style))
}

/// What `textmetrics()` reports, in mm. All of it is independent of `$fe`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMetrics {
    /// Lower left corner of the inked box.
    pub position: P2,
    /// Width and height of the inked box.
    pub size: P2,
    /// How far the ink reaches above the baseline.
    pub ascent: f64,
    /// How far it reaches below (negative when it does).
    pub descent: f64,
    /// Where the first character's origin is.
    pub offset: P2,
    /// From the origin of the first character to where the next string
    /// would start.
    pub advance: P2,
}

struct Placed {
    glyph: u16,
    /// origin of the glyph in mm, before alignment
    at: P2,
}

struct Layout {
    face: Arc<Face>,
    scale: f64,
    glyphs: Vec<Placed>,
    advance: P2,
    /// inked box [x min, y min, x max, y max] before alignment
    ink: Option<[f64; 4]>,
    shift: P2,
}

fn layout(p: &TextParams, fonts: &dyn FontSource) -> Result<Layout> {
    finite("text size", p.size)?;
    if !(p.size > 0.0) {
        return Err(ShapeError::param(format!("text size must be greater than 0, got {}", fmt_num(p.size))));
    }
    finite("text spacing", p.spacing)?;
    if !(p.spacing > 0.0) {
        return Err(ShapeError::param(format!("text spacing must be greater than 0, got {}", fmt_num(p.spacing))));
    }
    let spec = p.font.as_deref().unwrap_or(DEFAULT_FONT);
    let (family, style) = parse_font_spec(spec)?;
    let face = fonts.face(&family, style.as_deref())?;
    let scale = p.size / 0.72 / face.units_per_em;
    let mut ids: Vec<u16> = Vec::with_capacity(p.text.len());
    for ch in p.text.chars() {
        if ch == '\n' || ch == '\r' {
            return Err(ShapeError::param(
                "text does not break lines: the string contains a line break; use one text() per line",
            ));
        }
        let ch = if ch == '\t' { ' ' } else { ch };
        match face.glyph_index(ch) {
            Some(g) => ids.push(g),
            None => {
                return Err(ShapeError::param(format!(
                    "text: the font \"{spec}\" has no glyph for \"{ch}\" (U+{:04X})",
                    ch as u32
                )))
            }
        }
    }
    let vertical = matches!(p.direction, Direction::Ttb | Direction::Btt);
    let mut glyphs: Vec<Placed> = Vec::with_capacity(ids.len());
    let mut pen = 0.0f64;
    let line = (face.ascender - face.descender + face.line_gap) * scale;
    for (i, &g) in ids.iter().enumerate() {
        let adv = face.advance(g) * scale;
        if vertical {
            // one character per line, centred on the line's axis
            let y = if p.direction == Direction::Ttb { -pen - face.ascender * scale } else { pen - face.descender * scale };
            glyphs.push(Placed { glyph: g, at: [-adv / 2.0, y] });
            pen += line * p.spacing;
        } else {
            let kern = match ids.get(i + 1) {
                Some(&next) if p.direction == Direction::Ltr => face.kerning(g, next),
                _ => 0.0,
            } * scale;
            if p.direction == Direction::Rtl {
                pen += adv * p.spacing;
                glyphs.push(Placed { glyph: g, at: [-pen, 0.0] });
            } else {
                glyphs.push(Placed { glyph: g, at: [pen, 0.0] });
                pen += (adv + kern) * p.spacing;
            }
        }
    }
    let advance = match p.direction {
        Direction::Ltr => [pen, 0.0],
        Direction::Rtl => [-pen, 0.0],
        Direction::Ttb => [0.0, -pen],
        Direction::Btt => [0.0, pen],
    };
    let mut ink: Option<[f64; 4]> = None;
    for pl in &glyphs {
        if let Some(b) = face.bbox(pl.glyph) {
            let b = [pl.at[0] + b[0] * scale, pl.at[1] + b[1] * scale, pl.at[0] + b[2] * scale, pl.at[1] + b[3] * scale];
            ink = Some(match ink {
                None => b,
                Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
            });
        }
    }
    // horizontal: by the advance width; vertical text: by its column
    let (x0, x1) = if vertical { (0.0, 0.0) } else { (advance[0].min(0.0), advance[0].max(0.0)) };
    let sx = match p.halign {
        HAlign::Left => -x0,
        HAlign::Center => -(x0 + x1) / 2.0,
        HAlign::Right => -x1,
    };
    let (y0, y1) = ink.map_or((0.0, 0.0), |b| (b[1], b[3]));
    let sy = match p.valign {
        VAlign::Baseline => 0.0,
        VAlign::Top => -y1,
        VAlign::Center => -(y0 + y1) / 2.0,
        VAlign::Bottom => -y0,
    };
    Ok(Layout { face, scale, glyphs, advance, ink, shift: [sx + 0.0, sy + 0.0] })
}

/// `textmetrics(...)`.
pub fn textmetrics(p: &TextParams, fonts: &dyn FontSource) -> Result<TextMetrics> {
    let l = layout(p, fonts)?;
    let b = l.ink.unwrap_or([0.0; 4]);
    Ok(TextMetrics {
        position: [b[0] + l.shift[0], b[1] + l.shift[1]],
        size: [b[2] - b[0], b[3] - b[1]],
        ascent: b[3] + l.shift[1],
        descent: b[1] + l.shift[1],
        offset: l.shift,
        advance: l.advance,
    })
}

/// Flattens one TrueType contour (quadratic curves with implied on-curve
/// points) into a polygon that stays within `fe` of the curve.
fn flatten(points: &[truetype::OutlinePoint], scale: f64, tess: &Tess, out: &mut Vec<P2>) {
    let n = points.len();
    if n < 2 {
        return;
    }
    let pt = |i: usize| -> P2 { [points[i % n].x * scale, points[i % n].y * scale] };
    let mid = |a: P2, b: P2| -> P2 { [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0] };
    // start on an on-curve point, or between two off-curve ones
    let first = points.iter().position(|p| p.on_curve);
    let (start, from) = match first {
        Some(i) => (pt(i), i),
        None => (mid(pt(0), pt(1)), 0),
    };
    let quad = |out: &mut Vec<P2>, a: P2, c: P2, b: P2| {
        // chords of a parabola split in n are |a - 2c + b| / (4 n^2) off
        let dd = (a[0] - 2.0 * c[0] + b[0]).hypot(a[1] - 2.0 * c[1] + b[1]);
        let segs = match tess.fn_ {
            Some(f) => f.max(1) as usize,
            None => ((dd / (4.0 * tess.fe)).sqrt().ceil() as usize).clamp(1, 1 << 14),
        };
        for k in 1..segs {
            let t = k as f64 / segs as f64;
            let u = 1.0 - t;
            out.push([u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1]]);
        }
        out.push(b);
    };
    let begin = out.len();
    out.push(start);
    let mut cur = start;
    let mut ctrl: Option<P2> = None;
    let steps = if first.is_some() { n } else { n + 1 };
    for s in 1..=steps {
        let idx = from + s;
        let p = pt(idx);
        if points[idx % n].on_curve && !(first.is_none() && s == steps) {
            match ctrl.take() {
                Some(c) => quad(out, cur, c, p),
                None => out.push(p),
            }
            cur = p;
        } else if first.is_none() && s == steps {
            // all points off-curve: close onto the start midpoint
            if let Some(c) = ctrl.take() {
                quad(out, cur, c, start);
            }
            cur = start;
        } else {
            if let Some(c) = ctrl {
                let m = mid(c, p);
                quad(out, cur, c, m);
                cur = m;
            }
            ctrl = Some(p);
        }
    }
    if let Some(c) = ctrl {
        quad(out, cur, c, start);
    }
    // the closing point repeats the start
    while out.len() > begin + 1 && out[out.len() - 1] == out[begin] {
        out.pop();
    }
}

/// Flattens a contour of lines and cubic curves so that it stays within
/// `fe` of the curves.
fn flatten_cubic(c: &cff::Contour, scale: f64, tess: &Tess, out: &mut Vec<P2>) {
    let s = |p: [f64; 2]| -> P2 { [p[0] * scale, p[1] * scale] };
    let mut cur = s(c.start);
    out.push(cur);
    for seg in &c.segs {
        match *seg {
            cff::Seg::Line(p) => {
                cur = s(p);
                out.push(cur);
            }
            cff::Seg::Cubic(c1, c2, p) => {
                let (c1, c2, p) = (s(c1), s(c2), s(p));
                // n chords are off by at most 3/4 of the largest second
                // difference of the control points, divided by n^2
                let dd = |a: P2, b: P2, c: P2| (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1]);
                let m = dd(cur, c1, c2).max(dd(c1, c2, p));
                let segs = match tess.fn_ {
                    Some(f) => f.max(1) as usize,
                    None => ((0.75 * m / tess.fe).sqrt().ceil() as usize).clamp(1, 1 << 14),
                };
                for k in 1..segs {
                    let t = k as f64 / segs as f64;
                    let u = 1.0 - t;
                    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    out.push([
                        w[0] * cur[0] + w[1] * c1[0] + w[2] * c2[0] + w[3] * p[0],
                        w[0] * cur[1] + w[1] * c1[1] + w[2] * c2[1] + w[3] * p[1],
                    ]);
                }
                out.push(p);
                cur = p;
            }
        }
    }
}

/// `text(...)` as a 2D shape.
pub fn text(p: &TextParams, fonts: &dyn FontSource, tess: &Tess) -> Result<Shape2D> {
    let l = layout(p, fonts)?;
    // every distinct glyph is flattened and cleaned once
    let mut cache: FxMap<u16, Shape2D> = FxMap::default();
    let mut placed: Vec<Shape2D> = Vec::with_capacity(l.glyphs.len());
    for pl in &l.glyphs {
        if !cache.contains_key(&pl.glyph) {
            let mut contours: Vec<Vec<P2>> = Vec::new();
            if l.face.has_cubic_outlines() {
                let Some(paths) = l.face.cubic_outline(pl.glyph) else {
                    return Err(ShapeError::param(format!(
                        "text: the outline of glyph {} in the font \"{}\" is damaged",
                        pl.glyph,
                        p.font.as_deref().unwrap_or(DEFAULT_FONT)
                    )));
                };
                for c in paths {
                    let mut flat = Vec::with_capacity(c.segs.len() * 4 + 1);
                    flatten_cubic(&c, l.scale, tess, &mut flat);
                    flat.dedup();
                    while flat.len() > 1 && flat[0] == flat[flat.len() - 1] {
                        flat.pop();
                    }
                    if flat.len() >= 3 {
                        contours.push(flat);
                    }
                }
            }
            for c in l.face.outline(pl.glyph) {
                let mut flat = Vec::with_capacity(c.len() * 3);
                flatten(&c, l.scale, tess, &mut flat);
                flat.dedup();
                if flat.len() >= 3 {
                    contours.push(flat);
                }
            }
            // TrueType fills by non-zero winding; strokes of one glyph may
            // overlap, and either winding direction may be the outside
            let shape = if contours.is_empty() { Shape2D::default() } else { resolve(&contours, FillRule::NonZero)? };
            cache.insert(pl.glyph, shape);
        }
        let g = &cache[&pl.glyph];
        if !g.is_empty() {
            placed.push(g.translated([pl.at[0] + l.shift[0], pl.at[1] + l.shift[1]])?);
        }
    }
    let refs: Vec<&Shape2D> = placed.iter().collect();
    union_all(&refs)
}
