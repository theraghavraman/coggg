//! Text measurement. Layout only needs advance widths and vertical metrics,
//! so it talks to fonts through [`TextMeasurer`]. [`FontSet`] measures with
//! the bundled Liberation faces via `fontdue` (the same faces the shell
//! rasterizes); [`FixedMeasurer`] is a deterministic stand-in for tests.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    pub serif: bool,
    /// Italic or oblique: the family's italic face (2.2), or a fallback
    /// face slanted by 14°.
    pub italic: bool,
    /// `letter-spacing` and `word-spacing`: added after every character,
    /// and after every space, in px.
    pub letter: f32,
    pub word: f32,
}

impl FontSpec {
    /// 16 px sans, upright and regular, with nothing added.
    pub const PLAIN: FontSpec = FontSpec {
        size: 16.0,
        bold: false,
        mono: false,
        serif: false,
        italic: false,
        letter: 0.0,
        word: 0.0,
    };

    /// What `letter-spacing` and `word-spacing` add after `c`.
    fn extra(&self, c: char) -> f32 {
        self.letter
            + if matches!(c, ' ' | '\u{a0}') {
                self.word
            } else {
                0.0
            }
    }

    /// Index into [`BUNDLED`]: four faces per family (regular, bold,
    /// italic, bold italic).
    pub fn face_index(&self) -> usize {
        let family = if self.mono {
            2
        } else if self.serif {
            1
        } else {
            0
        };
        family * 4 + self.bold as usize + 2 * self.italic as usize
    }
}

/// Vertical font metrics in px for a given size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VMetrics {
    pub ascent: f32,
    pub descent: f32,
}

pub trait TextMeasurer {
    fn width(&self, text: &str, font: &FontSpec) -> f32;
    fn metrics(&self, font: &FontSpec) -> VMetrics;
}

/// Every character is `0.5 × size` wide; ascent 0.8, descent 0.2 of size.
/// Used by layout tests so expected positions are easy to compute.
pub struct FixedMeasurer;

impl TextMeasurer for FixedMeasurer {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        text.chars().map(|c| font.size * 0.5 + font.extra(c)).sum()
    }
    fn metrics(&self, font: &FontSpec) -> VMetrics {
        VMetrics {
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
        }
    }
}

macro_rules! font {
    ($name:literal) => {
        include_bytes!(concat!("../../../assets/fonts/", $name, ".ttf"))
    };
}

/// The bundled faces. Liberation has the same letter widths as Arial, Times
/// New Roman and Courier New, the fonts most pages are laid out for. DejaVu
/// Sans is last: it has the arrows and symbols the others lack.
pub const BUNDLED: [&[u8]; BUNDLED_FACES] = [
    font!("LiberationSans-Regular"),
    font!("LiberationSans-Bold"),
    font!("LiberationSans-Italic"),
    font!("LiberationSans-BoldItalic"),
    font!("LiberationSerif-Regular"),
    font!("LiberationSerif-Bold"),
    font!("LiberationSerif-Italic"),
    font!("LiberationSerif-BoldItalic"),
    font!("LiberationMono-Regular"),
    font!("LiberationMono-Bold"),
    font!("LiberationMono-Italic"),
    font!("LiberationMono-BoldItalic"),
    font!("DejaVuSans"),
];

const REF_SIZE: f32 = 1000.0;

/// Number of bundled faces; fallback faces get ids from here on.
pub const BUNDLED_FACES: usize = 13;
/// The bundled face with the widest coverage, tried before system fonts.
pub const SYMBOL_FACE: usize = BUNDLED_FACES - 1;

/// The bundled font faces (sans, serif and monospace, each in four styles,
/// parsed the first time they are used), plus fallback faces found among the system's fonts for characters the
/// bundled faces don't have (Chinese, Japanese, Korean, Devanagari,
/// Arabic, …).
///
/// Fallback fonts are looked up lazily, the first time a missing
/// character is measured: font folders are listed once, likely
/// candidates (Noto, PingFang, Hiragino, Microsoft YaHei, …) are checked
/// first, and each file's character coverage is remembered so it is read
/// at most once. Set `COGNET_FONT_DIRS` to a list of folders to search
/// instead, or `COGNET_NO_SYSTEM_FONTS=1` to use only the bundled faces.
pub struct FontSet {
    faces: [OnceCell<fontdue::Font>; BUNDLED_FACES],
    advances: RefCell<HashMap<(usize, char), f32>>,
    fallback: RefCell<Fallback>,
}

#[derive(Default)]
struct Fallback {
    /// Loaded fallback faces; face id = BUNDLED_FACES + index.
    fonts: Vec<Rc<fontdue::Font>>,
    /// Display names of the loaded faces, for the inspector.
    names: Vec<String>,
    /// Font files to consider, best first (listed on first use).
    candidates: Option<Vec<PathBuf>>,
    /// How many candidates have been read.
    probed: usize,
    /// Coverage of every face read so far: (file, index in collection,
    /// sorted codepoint ranges, loaded face id if loaded).
    index: Vec<Coverage>,
    /// Characters already resolved: face id, or None if no font has it.
    resolved: HashMap<(usize, char), Option<usize>>,
}

struct Coverage {
    path: PathBuf,
    collection_index: u32,
    ranges: Vec<(u32, u32)>,
    loaded: Option<usize>,
}

impl Coverage {
    fn has(&self, c: char) -> bool {
        let cp = c as u32;
        let i = self.ranges.partition_point(|r| r.1 < cp);
        self.ranges.get(i).is_some_and(|r| r.0 <= cp)
    }
}

/// Face of a glyph: a bundled face or a shared fallback face.
pub enum FaceRef<'a> {
    Bundled(&'a fontdue::Font),
    Fallback(Rc<fontdue::Font>),
}

impl std::ops::Deref for FaceRef<'_> {
    type Target = fontdue::Font;
    fn deref(&self) -> &fontdue::Font {
        match self {
            FaceRef::Bundled(f) => f,
            FaceRef::Fallback(f) => f,
        }
    }
}

impl Default for FontSet {
    fn default() -> Self {
        Self::new()
    }
}

/// Fonts searched first, by file-name fragment (case-insensitive).
const PREFERRED: &[&str] = &[
    "notosans-regular",
    "notosanscjk",
    "noto sans cjk",
    "sourcehansans",
    "wqy",
    "pingfang",
    "hiragino",
    "stheiti",
    "applesdgothicneo",
    "msyh",
    "yugoth",
    "malgun",
    "meiryo",
    "msgothic",
    "simsun",
    "arial unicode",
    "arialuni",
    "notosans",
    "noto",
    "nirmala",
    "kohinoor",
    "devanagari",
    "segoeui",
    "segoe ui",
    "geeza",
    "arabic",
    "hebrew",
    "thai",
    "symbol",
    "seguisym",
    "dejavu",
    "liberation",
    "freesans",
    "droid",
];

fn font_dirs() -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("COGNET_FONT_DIRS") {
        return std::env::split_paths(&v).collect();
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = env("HOME") {
            dirs.push(h.join("Library/Fonts"));
        }
    } else if cfg!(windows) {
        let win = env("WINDIR").unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        dirs.push(win.join("Fonts"));
        if let Some(l) = env("LOCALAPPDATA") {
            dirs.push(l.join("Microsoft\\Windows\\Fonts"));
        }
    } else {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(h) = env("HOME") {
            dirs.push(h.join(".local/share/fonts"));
            dirs.push(h.join(".fonts"));
        }
    }
    dirs
}

fn list_fonts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 || out.len() > 4000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            list_fonts(&p, depth + 1, out);
        } else if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
            if matches!(
                ext.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            ) {
                out.push(p);
            }
        }
    }
}

fn rank(path: &Path) -> (usize, usize, String) {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let pref = PREFERRED
        .iter()
        .position(|k| name.contains(k))
        .unwrap_or(PREFERRED.len());
    // Prefer the plain style of a family.
    let styled = [
        "bold",
        "italic",
        "oblique",
        "light",
        "thin",
        "black",
        "heavy",
        "medium",
        "condensed",
        "semi",
        "extra",
    ]
    .iter()
    .any(|k| name.contains(k)) as usize;
    (pref, styled, name)
}

fn coverage_of(face: &ttf_parser::Face) -> Vec<(u32, u32)> {
    let mut cps: Vec<u32> = Vec::new();
    if let Some(cmap) = face.tables().cmap {
        for st in cmap.subtables {
            if st.is_unicode() {
                st.codepoints(|cp| cps.push(cp));
            }
        }
    }
    cps.sort_unstable();
    cps.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for cp in cps {
        match ranges.last_mut() {
            Some(r) if r.1 + 1 == cp => r.1 = cp,
            _ => ranges.push((cp, cp)),
        }
    }
    ranges
}

impl Fallback {
    fn candidates(&mut self) -> &[PathBuf] {
        if self.candidates.is_none() {
            let mut files = Vec::new();
            if std::env::var_os("COGNET_NO_SYSTEM_FONTS").is_none() {
                for d in font_dirs() {
                    list_fonts(&d, 0, &mut files);
                }
            }
            files.retain(|p| {
                let n = p.to_string_lossy().to_ascii_lowercase();
                // Colour emoji fonts are bitmaps, which can't be drawn here.
                !(n.contains("emoji") && (n.contains("color") || n.contains("apple")))
                    && !n.contains("lastresort")
            });
            files.sort_by_key(|p| rank(p));
            files.dedup();
            self.candidates = Some(files);
        }
        self.candidates.as_deref().unwrap_or(&[])
    }

    fn load(&mut self, i: usize) -> Option<usize> {
        if let Some(id) = self.index[i].loaded {
            return Some(id);
        }
        let entry = &self.index[i];
        let bytes = std::fs::read(&entry.path).ok()?;
        let settings = fontdue::FontSettings {
            collection_index: entry.collection_index,
            ..Default::default()
        };
        let font = fontdue::Font::from_bytes(bytes, settings).ok()?;
        let name = entry
            .path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("system font")
            .to_string();
        self.fonts.push(Rc::new(font));
        self.names.push(name);
        let id = BUNDLED_FACES + self.fonts.len() - 1;
        self.index[i].loaded = Some(id);
        Some(id)
    }

    /// A face id that has `c`, reading more font files if needed.
    fn find(&mut self, c: char) -> Option<usize> {
        if let Some(i) = self.index.iter().position(|e| e.has(c)) {
            return self.load(i);
        }
        loop {
            let probed = self.probed;
            let path = {
                let cands = self.candidates();
                if probed >= cands.len() {
                    return None;
                }
                cands[probed].clone()
            };
            self.probed += 1;
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            let n = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
            let mut hit = None;
            for idx in 0..n.min(16) {
                if let Ok(face) = ttf_parser::Face::parse(&data, idx) {
                    let cov = Coverage {
                        path: path.clone(),
                        collection_index: idx,
                        ranges: coverage_of(&face),
                        loaded: None,
                    };
                    if hit.is_none() && cov.has(c) {
                        hit = Some(self.index.len());
                    }
                    self.index.push(cov);
                }
            }
            if let Some(i) = hit {
                return self.load(i);
            }
        }
    }
}

impl FontSet {
    pub fn new() -> FontSet {
        FontSet {
            faces: Default::default(),
            advances: RefCell::new(HashMap::new()),
            fallback: RefCell::new(Fallback::default()),
        }
    }

    /// A bundled face, parsed on first use.
    fn bundled(&self, id: usize) -> &fontdue::Font {
        self.faces[id].get_or_init(|| {
            fontdue::Font::from_bytes(BUNDLED[id], fontdue::FontSettings::default())
                .expect("bundled font parses")
        })
    }

    pub fn face(&self, font: &FontSpec) -> &fontdue::Font {
        self.bundled(font.face_index())
    }

    /// The face that draws `c` in `font`: the bundled face if it has the
    /// character, else a fallback face that does (or the bundled face,
    /// which draws a box, if none does).
    pub fn face_id_for(&self, font: &FontSpec, c: char) -> usize {
        let primary = font.face_index();
        if matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..) {
            return primary;
        }
        if c.is_whitespace() || c.is_control() || self.bundled(primary).lookup_glyph_index(c) != 0 {
            return primary;
        }
        if self.bundled(SYMBOL_FACE).lookup_glyph_index(c) != 0 {
            return SYMBOL_FACE;
        }
        let mut fb = self.fallback.borrow_mut();
        if let Some(r) = fb.resolved.get(&(primary, c)) {
            return r.unwrap_or(primary);
        }
        let found = fb.find(c);
        fb.resolved.insert((primary, c), found);
        found.unwrap_or(primary)
    }

    /// A face by id (see [`FontSet::face_id_for`]).
    pub fn face_by_id(&self, id: usize) -> FaceRef<'_> {
        if id < BUNDLED_FACES {
            FaceRef::Bundled(self.bundled(id))
        } else {
            match self.fallback.borrow().fonts.get(id - BUNDLED_FACES) {
                Some(f) => FaceRef::Fallback(f.clone()),
                None => FaceRef::Bundled(self.bundled(0)),
            }
        }
    }

    /// Names of the system fonts loaded so far for missing characters.
    pub fn fallback_names(&self) -> Vec<String> {
        self.fallback.borrow().names.clone()
    }

    /// Icon fonts put their pictures in Unicode's private use area. Without
    /// the font there is nothing to draw, and a row of boxes helps nobody.
    fn is_blank(&self, face: usize, c: char) -> bool {
        matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..)
            && self.face_by_id(face).lookup_glyph_index(c) == 0
    }

    fn advance(&self, face: usize, c: char) -> f32 {
        if let Some(a) = self.advances.borrow().get(&(face, c)) {
            return *a;
        }
        let a = if self.is_blank(face, c) {
            0.0
        } else {
            self.face_by_id(face).metrics(c, REF_SIZE).advance_width
        };
        self.advances.borrow_mut().insert((face, c), a);
        a
    }

    /// Per-character pen positions (x offsets) for `text`, including
    /// kerning, so painting places glyphs exactly where layout measured.
    pub fn positions(&self, text: &str, font: &FontSpec) -> Vec<(char, f32)> {
        self.layout_chars(text, font)
            .into_iter()
            .map(|(c, x, _)| (c, x))
            .collect()
    }

    /// Like [`FontSet::positions`], with the face id that draws each
    /// character.
    pub fn layout_chars(&self, text: &str, font: &FontSpec) -> Vec<(char, f32, usize)> {
        let scale = font.size / REF_SIZE;
        let mut x = 0.0;
        let mut prev: Option<(char, usize)> = None;
        let mut out = Vec::with_capacity(text.len());
        for c in text.chars() {
            let face = self.face_id_for(font, c);
            if let Some((p, pf)) = prev {
                if pf == face && face < BUNDLED_FACES {
                    if let Some(k) = self.bundled(face).horizontal_kern(p, c, font.size) {
                        x += k;
                    }
                }
            }
            if !self.is_blank(face, c) {
                out.push((c, x, face));
            }
            x += self.advance(face, c) * scale + font.extra(c);
            prev = Some((c, face));
        }
        out
    }
}

impl TextMeasurer for FontSet {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        let scale = font.size / REF_SIZE;
        let mut w = 0.0;
        let mut prev: Option<(char, usize)> = None;
        for c in text.chars() {
            let face = self.face_id_for(font, c);
            if let Some((p, pf)) = prev {
                if pf == face && face < BUNDLED_FACES {
                    if let Some(k) = self.bundled(face).horizontal_kern(p, c, font.size) {
                        w += k;
                    }
                }
            }
            w += self.advance(face, c) * scale + font.extra(c);
            prev = Some((c, face));
        }
        w
    }

    fn metrics(&self, font: &FontSpec) -> VMetrics {
        match self.face(font).horizontal_line_metrics(font.size) {
            Some(m) => VMetrics {
                ascent: m.ascent,
                descent: -m.descent,
            },
            None => VMetrics {
                ascent: font.size * 0.8,
                descent: font.size * 0.2,
            },
        }
    }
}
