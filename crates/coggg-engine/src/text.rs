//! Text measurement. Layout only needs advance widths and vertical metrics,
//! so it talks to fonts through [`TextMeasurer`]. [`FontSet`] measures with
//! the bundled Liberation faces via `fontdue` (the same faces the shell
//! rasterizes); [`FixedMeasurer`] is a deterministic stand-in for tests.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::shape::{self, Shaper, Word};
use crate::webfont::{self, Cut, Glyph, Seg, WebFont, WEB_FACES};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    pub serif: bool,
    /// Italic or oblique: the family's italic face (2.2), or a fallback
    /// face slanted by 14°.
    pub italic: bool,
    /// A font of the page (see [`crate::webfont`]), or 0. The fields above
    /// say what stands in for the characters it doesn't have.
    pub web: u32,
    /// `letter-spacing` and `word-spacing`: added after every character,
    /// and after every space, in px.
    pub letter: f32,
    pub word: f32,
    /// How wide a tab is where it stands. It is always a text of its own.
    pub tab: f32,
    /// The text is written from right to left.
    pub rtl: bool,
}

impl FontSpec {
    /// 16 px sans, upright and regular, with nothing added.
    pub const PLAIN: FontSpec = FontSpec {
        size: 16.0,
        bold: false,
        mono: false,
        serif: false,
        italic: false,
        web: 0,
        letter: 0.0,
        word: 0.0,
        tab: 0.0,
        rtl: false,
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

    /// Where the caret goes before each character, by the byte the character
    /// begins at, and after the last one: px from the text's left edge.
    fn stops(&self, text: &str, font: &FontSpec) -> Vec<(usize, f32)> {
        let whole = self.width(text, font);
        let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        ends.map(|i| {
            let x = self.width(&text[..i], font);
            (i, if font.rtl { whole - x } else { x })
        })
        .collect()
    }
}

/// A letter in its place: which one of which face, and px from the text's
/// left edge and its baseline (`y` upwards).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub face: usize,
    pub glyph: u16,
    pub x: f32,
    pub y: f32,
    /// The byte its characters begin at.
    pub at: usize,
}

/// Every character is `0.5 × size` wide; ascent 0.8, descent 0.2 of size.
/// Used by layout tests so expected positions are easy to compute.
pub struct FixedMeasurer;

impl TextMeasurer for FixedMeasurer {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        if text == "\t" {
            return font.tab;
        }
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
/// at most once. Set `COGGG_FONT_DIRS` to a list of folders to search
/// instead, or `COGGG_NO_SYSTEM_FONTS=1` to use only the bundled faces.
pub struct FontSet {
    faces: [OnceCell<fontdue::Font>; BUNDLED_FACES],
    advances: RefCell<HashMap<(usize, char), f32>>,
    fallback: RefCell<Fallback>,
    web: RefCell<WebCache>,
    glyphs: RefCell<HashMap<(usize, char), u16>>,
    shapers: RefCell<HashMap<usize, Option<Rc<Shaper>>>>,
    words: RefCell<Words>,
}

type WordsOf = (u32, u8, bool, bool);

/// Words that have been put into letters before, by font and direction, and
/// whether their letters stand apart.
#[derive(Default)]
struct Words {
    known: HashMap<WordsOf, HashMap<Box<str>, Rc<Word>>>,
    count: usize,
}

/// What is known of the pages' own fonts.
#[derive(Default)]
struct WebCache {
    fonts: HashMap<u32, Option<Arc<WebFont>>>,
    cuts: HashMap<usize, Option<Arc<Cut>>>,
    /// Which face draws a character: its id, or 0 when none does.
    faces: HashMap<(u32, char), usize>,
    kerns: HashMap<(usize, char, char), f32>,
}

#[derive(Default)]
struct Fallback {
    /// Loaded fallback faces; face id = BUNDLED_FACES + index.
    fonts: Vec<Rc<fontdue::Font>>,
    /// Display names of the loaded faces, for the inspector.
    names: Vec<String>,
    /// Font files to consider, best first (listed on first use).
    candidates: Option<Vec<PathBuf>>,
    /// Which candidates have been read.
    probed: Vec<bool>,
    /// Coverage of every face read so far: (file, index in collection,
    /// sorted codepoint ranges, loaded face id if loaded).
    index: Vec<Coverage>,
    /// Files whose outlines were asked for.
    files: HashMap<PathBuf, Rc<Vec<u8>>>,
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
    if let Some(v) = std::env::var_os("COGGG_FONT_DIRS") {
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

/// Where a room's fonts come from (3.4): it may not read the computer's
/// files itself, so the window lists and reads them.
pub trait FontSource: Send + Sync {
    fn list(&self) -> Vec<PathBuf>;
    fn read(&self, path: &Path) -> Option<Vec<u8>>;
}

static FONT_SOURCE: std::sync::OnceLock<Box<dyn FontSource>> = std::sync::OnceLock::new();

/// Read font files through `source` from now on, in this process.
pub fn set_font_source(source: Box<dyn FontSource>) {
    let _ = FONT_SOURCE.set(source);
}

/// The computer's font files that CoGgg may use.
pub fn system_font_files() -> Vec<PathBuf> {
    if let Some(s) = FONT_SOURCE.get() {
        return s.list();
    }
    let mut files = Vec::new();
    if std::env::var_os("COGGG_NO_SYSTEM_FONTS").is_none() {
        for d in font_dirs() {
            list_fonts(&d, 0, &mut files);
        }
    }
    files
}

fn read_font_file(path: &Path) -> Option<Vec<u8>> {
    match FONT_SOURCE.get() {
        Some(s) => s.read(path),
        None => std::fs::read(path).ok(),
    }
}

impl Fallback {
    fn candidates(&mut self) -> &[PathBuf] {
        if self.candidates.is_none() {
            let mut files = system_font_files();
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
        let bytes = read_font_file(&entry.path)?;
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

    /// A face id that has `c`, reading more font files if needed: first
    /// those whose names begin with one of `names`, or only those.
    fn find(&mut self, c: char, names: &[&str], only: bool) -> Option<usize> {
        if self.candidates.is_none() {
            let n = self.candidates().len();
            self.probed = vec![false; n];
        }
        let files = self.candidates.clone().unwrap_or_default();
        let name = |p: &Path| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n.to_ascii_lowercase().replace([' ', '-', '_'], "")
        };
        let known = |fb: &Fallback, first: Option<&str>| {
            fb.index
                .iter()
                .position(|e| e.has(c) && first.is_none_or(|n| name(&e.path).starts_with(n)))
        };
        for n in names {
            if let Some(i) = known(self, Some(n)) {
                return self.load(i);
            }
            for (i, file) in files.iter().enumerate() {
                if !self.probed[i] && name(file).starts_with(n) {
                    if let Some(i) = self.probe(i, file, c) {
                        return self.load(i);
                    }
                }
            }
        }
        if only {
            return None;
        }
        if let Some(i) = known(self, None) {
            return self.load(i);
        }
        for (i, file) in files.iter().enumerate() {
            if !self.probed[i] {
                if let Some(i) = self.probe(i, file, c) {
                    return self.load(i);
                }
            }
        }
        None
    }

    /// Read what a file has; the entry that has `c`, if one does.
    fn probe(&mut self, i: usize, path: &Path, c: char) -> Option<usize> {
        self.probed[i] = true;
        let data = read_font_file(path)?;
        let n = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
        let mut hit = None;
        for idx in 0..n.min(16) {
            if let Ok(face) = ttf_parser::Face::parse(&data, idx) {
                let cov = Coverage {
                    path: path.to_path_buf(),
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
        hit
    }
}

/// How the names of good fonts for a script begin, on macOS, Windows and
/// elsewhere, in lower case and without spaces.
fn fonts_for(c: char) -> &'static [&'static str] {
    match c as u32 {
        0x590..=0x5ff | 0xfb1d..=0xfb4f => {
            &["arialhebrew", "segoeui.ttf", "notosanshebrew", "arial.ttf"]
        }
        0x600..=0x6ff | 0x750..=0x77f | 0x8a0..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff => &[
            "geezapro",
            "sfarabic",
            "segoeui.ttf",
            "notonaskharabicregular",
            "notosansarabicregular",
            "notonaskharabic",
            "notosansarabic",
            "tahoma",
        ],
        0x900..=0x97f | 0xa8e0..=0xa8ff | 0x1cd0..=0x1cff => &[
            "kohinoor.ttc",
            "kohinoordevanagari",
            "nirmala",
            "notosansdevanagariregular",
            "notosansdevanagari",
            "lohitdevanagari",
            "mangal",
        ],
        0x980..=0x9ff => &[
            "kohinoorbangla",
            "nirmala",
            "notosansbengali",
            "lohitbengali",
        ],
        0xa00..=0xa7f => &["mukta", "nirmala", "notosansgurmukhi", "gurmukhi"],
        0xa80..=0xaff => &[
            "kohinoorgujarati",
            "nirmala",
            "notosansgujarati",
            "gujarati",
        ],
        0xb00..=0xb7f => &["notosansoriya", "nirmala", "oriya"],
        0xb80..=0xbff => &["tamilsangam", "nirmala", "notosanstamil", "lohittamil"],
        0xc00..=0xc7f => &["kohinoortelugu", "nirmala", "notosanstelugu", "lohittelugu"],
        0xc80..=0xcff => &["notosanskannada", "nirmala", "kannada"],
        0xd00..=0xd7f => &[
            "malayalamsangam",
            "nirmala",
            "notosansmalayalam",
            "malayalam",
        ],
        0xd80..=0xdff => &["sinhalasangam", "nirmala", "notosanssinhala"],
        0xe00..=0xe7f => &["thonburi", "leelawui", "leelawad", "notosansthai", "tahoma"],
        0xe80..=0xeff => &["laosangam", "leelawui", "notosanslao"],
        0xf00..=0xfff => &["kailasa", "himalaya", "notoseriftibetan"],
        0x1000..=0x109f => &["myanmarsangam", "mmrtext", "notosansmyanmar"],
        0x1780..=0x17ff => &["khmersangam", "leelawui", "notosanskhmer"],
        _ => &[],
    }
}

impl FontSet {
    pub fn new() -> FontSet {
        FontSet {
            faces: Default::default(),
            advances: RefCell::new(HashMap::new()),
            fallback: RefCell::new(Fallback::default()),
            web: Default::default(),
            glyphs: Default::default(),
            shapers: Default::default(),
            words: Default::default(),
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
        if font.web != 0 {
            if let Some(id) = self.web_face(font.web, c) {
                return id;
            }
        }
        let primary = font.face_index();
        if matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..) {
            return primary;
        }
        if c.is_whitespace() || c.is_control() || self.bundled(primary).lookup_glyph_index(c) != 0 {
            return primary;
        }
        let symbol = self.bundled(SYMBOL_FACE).lookup_glyph_index(c) != 0;
        let names = fonts_for(c);
        if symbol && names.is_empty() {
            return SYMBOL_FACE;
        }
        let mut fb = self.fallback.borrow_mut();
        if let Some(r) = fb.resolved.get(&(primary, c)) {
            return r.unwrap_or(primary);
        }
        // DejaVu has Arabic letters, too, but the system's are better.
        let found = fb.find(c, names, symbol).or(symbol.then_some(SYMBOL_FACE));
        fb.resolved.insert((primary, c), found);
        found.unwrap_or(primary)
    }

    fn web_font(&self, id: u32) -> Option<Arc<WebFont>> {
        let mut web = self.web.borrow_mut();
        // Fonts of pages long gone.
        if web.fonts.len() > 200 || web.kerns.len() > 200_000 || web.faces.len() > 200_000 {
            *web = WebCache::default();
            self.shapers.borrow_mut().retain(|id, _| *id < WEB_FACES);
            self.glyphs.borrow_mut().retain(|k, _| k.0 < WEB_FACES);
            *self.words.borrow_mut() = Words::default();
        }
        web.fonts
            .entry(id)
            .or_insert_with(|| webfont::font(id))
            .clone()
    }

    /// The page font's face that draws `c`.
    fn web_face(&self, font: u32, c: char) -> Option<usize> {
        if let Some(&id) = self.web.borrow().faces.get(&(font, c)) {
            return (id != 0).then_some(id);
        }
        let f = self.web_font(font)?;
        let blank = c.is_whitespace() || c.is_control();
        let id = match f.cut_for(c) {
            Some(cut) => cut.id,
            None if blank => f.first().id,
            None => 0,
        };
        self.web.borrow_mut().faces.insert((font, c), id);
        (id != 0).then_some(id)
    }

    fn cut(&self, id: usize) -> Option<Arc<Cut>> {
        let mut web = self.web.borrow_mut();
        let cut = web.cuts.entry(id).or_insert_with(|| webfont::cut(id));
        cut.clone()
    }

    /// Room between `a` and `b`, both drawn by `face`, in px.
    fn kern(&self, face: usize, a: char, b: char, size: f32) -> f32 {
        if face < BUNDLED_FACES {
            return self
                .bundled(face)
                .horizontal_kern(a, b, size)
                .unwrap_or(0.0);
        }
        if face < WEB_FACES {
            return 0.0;
        }
        if let Some(k) = self.web.borrow().kerns.get(&(face, a, b)) {
            return k * size;
        }
        let k = self.cut(face).map_or(0.0, |c| c.kern(a, b));
        self.web.borrow_mut().kerns.insert((face, a, b), k);
        k * size
    }

    /// The letter `face` has for `c`; 0 is the one for what it lacks.
    pub fn glyph(&self, face: usize, c: char) -> u16 {
        if let Some(g) = self.glyphs.borrow().get(&(face, c)) {
            return *g;
        }
        let g = if face >= WEB_FACES {
            self.cut(face).map_or(0, |k| k.glyph(c))
        } else {
            self.face_by_id(face).lookup_glyph_index(c)
        };
        let mut known = self.glyphs.borrow_mut();
        if known.len() > 200_000 {
            known.clear();
        }
        known.insert((face, c), g);
        g
    }

    /// Draw a letter of a face at `px` pixels.
    pub fn draw(&self, face: usize, glyph: u16, px: f32) -> Glyph {
        if face >= WEB_FACES {
            let cut = self.cut(face);
            return cut.map(|k| k.draw(glyph, px)).unwrap_or_default();
        }
        let (m, coverage) = self.face_by_id(face).rasterize_indexed(glyph, px);
        // `fontdue` reads only the letters that stand for a character and
        // those in `GSUB`. Fonts of macOS have joined ones in `morx`.
        if coverage.is_empty() && glyph != 0 && face >= BUNDLED_FACES {
            let drawn = self.file_of(face).and_then(|(file, index)| {
                let f = ttf_parser::Face::parse(&file, index).ok()?;
                webfont::draw(&f, glyph, px / f.units_per_em() as f32)
            });
            return drawn.unwrap_or_default();
        }
        Glyph {
            x: m.xmin,
            y: m.ymin,
            width: m.width,
            height: m.height,
            coverage,
        }
    }

    /// The file of a system font that is in use, read once more.
    fn file_of(&self, face: usize) -> Option<(Rc<Vec<u8>>, u32)> {
        let mut fb = self.fallback.borrow_mut();
        let k = fb.index.iter().find(|k| k.loaded == Some(face))?;
        let (path, index) = (k.path.clone(), k.collection_index);
        let file = fb.files.entry(path.clone()).or_insert_with(|| {
            let bytes = read_font_file(&path).unwrap_or_default();
            Rc::new(bytes)
        });
        Some((file.clone(), index))
    }

    /// A letter's shape, in parts of the font's size, `y` upwards.
    pub fn outline(&self, face: usize, glyph: u16) -> Vec<Seg> {
        if face >= WEB_FACES {
            let cut = self.cut(face);
            return cut.map(|k| k.outline(glyph)).unwrap_or_default();
        }
        if face < BUNDLED_FACES {
            let parsed = ttf_parser::Face::parse(BUNDLED[face], 0);
            return parsed
                .map(|f| webfont::outline(&f, glyph))
                .unwrap_or_default();
        }
        let Some((file, index)) = self.file_of(face) else {
            return Vec::new();
        };
        ttf_parser::Face::parse(&file, index)
            .map(|f| webfont::outline(&f, glyph))
            .unwrap_or_default()
    }

    /// The rules of a face.
    fn shaper(&self, face: usize) -> Option<Rc<Shaper>> {
        if let Some(s) = self.shapers.borrow().get(&face) {
            return s.clone();
        }
        let made = if face >= WEB_FACES {
            self.cut(face).and_then(|c| {
                let (data, weight) = c.source();
                Shaper::new(shape::Bytes::Page(data), 0, weight)
            })
        } else if face < BUNDLED_FACES {
            Shaper::new(shape::Bytes::Built(BUNDLED[face]), 0, None)
        } else {
            let file = self.file_of(face);
            file.and_then(|(f, i)| Shaper::new(shape::Bytes::File(f), i, None))
        };
        let made = made.map(Rc::new);
        self.shapers.borrow_mut().insert(face, made.clone());
        made
    }

    /// Whether `face` draws upright letters that `font` wants slanted.
    pub fn slants(&self, face: usize, font: &FontSpec) -> bool {
        if face >= WEB_FACES {
            self.cut(face).is_some_and(|c| c.slant)
        } else {
            font.italic && face >= SYMBOL_FACE
        }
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
        face < WEB_FACES
            && matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..)
            && self.face_by_id(face).lookup_glyph_index(c) == 0
    }

    fn advance(&self, face: usize, c: char) -> f32 {
        if let Some(a) = self.advances.borrow().get(&(face, c)) {
            return *a;
        }
        let a = if self.is_blank(face, c) {
            0.0
        } else if face >= WEB_FACES {
            self.cut(face).map_or(0.5, |k| k.advance(c)) * REF_SIZE
        } else {
            self.face_by_id(face).metrics(c, REF_SIZE).advance_width
        };
        self.advances.borrow_mut().insert((face, c), a);
        a
    }

    /// Whether `text` can't be drawn one character after the other.
    fn is_shaped(&self, text: &str, font: &FontSpec) -> bool {
        if font.rtl || (!text.is_ascii() && text.chars().any(shape::is_complex)) {
            return true;
        }
        // A page's font may join letters of any kind: icons come as words.
        font.web != 0
            && self.web_font(font.web).is_some_and(|f| {
                let first = self.shaper(f.first().id);
                first.is_some_and(|s| s.has_rules())
            })
    }

    /// A word in letters, in parts of the font's size.
    fn word(&self, text: &str, font: &FontSpec, rtl: bool) -> Rc<Word> {
        let spaced = font.letter != 0.0;
        let key = (font.web, font.face_index() as u8, rtl, spaced);
        if let Some(w) = (self.words.borrow().known.get(&key)).and_then(|k| k.get(text)) {
            return w.clone();
        }
        let made = shape::word(text, rtl, spaced, &|c| self.face_id_for(font, c), &|id| {
            self.shaper(id)
        });
        let made = Rc::new(made);
        let mut words = self.words.borrow_mut();
        if words.count > 50_000 {
            *words = Words::default();
        }
        words.count += 1;
        let of = words.known.entry(key).or_default();
        of.insert(text.into(), made.clone());
        made
    }

    /// `text` in words and spaces, from left to right.
    fn parts<'t>(
        &self,
        text: &'t str,
        font: &FontSpec,
        mut each: impl FnMut(&'t str, usize, bool),
    ) {
        for (r, rtl) in shape::in_order(text, font.rtl) {
            let run = &text[r.clone()];
            let blank = |c: char| matches!(c, ' ' | '\u{a0}');
            let mut words = Vec::new();
            let mut from = 0;
            for (i, c) in run.char_indices().filter(|(_, c)| blank(*c)) {
                if from < i {
                    words.push(from..i);
                }
                from = i + c.len_utf8();
                words.push(i..from);
            }
            if from < run.len() {
                words.push(from..run.len());
            }
            if rtl {
                words.reverse();
            }
            for w in words {
                each(&run[w.clone()], r.start + w.start, rtl);
            }
        }
    }

    /// The letters of `text`, each in its place, so that painting puts them
    /// exactly where layout measured. Spaces have none.
    pub fn letters(&self, text: &str, font: &FontSpec) -> Vec<Placed> {
        let mut out = Vec::with_capacity(text.len());
        if text == "\t" {
            return out;
        }
        if self.is_shaped(text, font) {
            let mut pen = 0.0;
            self.parts(text, font, |t, at, rtl| {
                pen = self.put(t, at, font, rtl, pen, &mut out);
            });
            return out;
        }
        for (at, c, x, face) in self.simple(text, font).0 {
            if !c.is_whitespace() && !self.is_blank(face, c) {
                out.push(Placed {
                    face,
                    glyph: self.glyph(face, c),
                    x,
                    y: 0.0,
                    at,
                });
            }
        }
        out
    }

    /// One word or space at `pen`; returns where the next one goes.
    fn put(
        &self,
        text: &str,
        at: usize,
        font: &FontSpec,
        rtl: bool,
        pen: f32,
        out: &mut Vec<Placed>,
    ) -> f32 {
        let first = text.chars().next().unwrap_or(' ');
        if matches!(first, ' ' | '\u{a0}') {
            return pen + self.width_of(text, font, rtl);
        }
        let word = self.word(text, font, rtl);
        // What stands between letters comes after each character's last one.
        let mut more = 0.0;
        for (i, l) in word.letters.iter().enumerate() {
            let c = text[l.at..].chars().next().unwrap_or(' ');
            if !(l.id == 0 && self.is_blank(l.face, c)) && !shape::is_unseen(c) {
                out.push(Placed {
                    face: l.face,
                    glyph: l.id,
                    x: pen + l.x * font.size + more,
                    y: l.y * font.size,
                    at: at + l.at,
                });
            }
            if word.letters.get(i + 1).is_none_or(|n| n.at != l.at) {
                more += font.letter;
            }
        }
        pen + word.width * font.size + more
    }

    /// How wide a word or space is.
    fn width_of(&self, text: &str, font: &FontSpec, rtl: bool) -> f32 {
        let first = text.chars().next().unwrap_or(' ');
        if matches!(first, ' ' | '\u{a0}') {
            let face = self.face_id_for(font, first);
            return self.advance(face, first) * font.size / REF_SIZE + font.extra(first);
        }
        let word = self.word(text, font, rtl);
        let mut w = word.width * font.size;
        if font.letter != 0.0 {
            let l = &word.letters;
            let ends = (0..l.len()).filter(|i| l.get(i + 1).is_none_or(|n| n.at != l[*i].at));
            w += font.letter * ends.count() as f32;
        }
        w
    }

    /// Characters one after the other: the byte each begins at, its place
    /// and the face that draws it; and where the text ends.
    #[allow(clippy::type_complexity)]
    fn simple(&self, text: &str, font: &FontSpec) -> (Vec<(usize, char, f32, usize)>, f32) {
        let scale = font.size / REF_SIZE;
        let mut x = 0.0;
        let mut prev: Option<(char, usize)> = None;
        let mut out = Vec::with_capacity(text.len());
        for (at, c) in text.char_indices() {
            let face = self.face_id_for(font, c);
            if let Some((p, pf)) = prev {
                if pf == face {
                    x += self.kern(face, p, c, font.size);
                }
            }
            out.push((at, c, x, face));
            x += self.advance(face, c) * scale + font.extra(c);
            prev = Some((c, face));
        }
        (out, x)
    }
}

impl TextMeasurer for FontSet {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        if text == "\t" {
            return font.tab;
        }
        if self.is_shaped(text, font) {
            let mut w = 0.0;
            self.parts(text, font, |t, _, rtl| w += self.width_of(t, font, rtl));
            return w;
        }
        let scale = font.size / REF_SIZE;
        let mut w = 0.0;
        let mut prev: Option<(char, usize)> = None;
        for c in text.chars() {
            let face = self.face_id_for(font, c);
            if let Some((p, pf)) = prev {
                if pf == face {
                    w += self.kern(face, p, c, font.size);
                }
            }
            w += self.advance(face, c) * scale + font.extra(c);
            prev = Some((c, face));
        }
        w
    }

    fn stops(&self, text: &str, font: &FontSpec) -> Vec<(usize, f32)> {
        if text == "\t" {
            let ends = if font.rtl {
                (font.tab, 0.0)
            } else {
                (0.0, font.tab)
            };
            return vec![(0, ends.0), (1, ends.1)];
        }
        if !self.is_shaped(text, font) {
            let (all, end) = self.simple(text, font);
            let starts = all.into_iter().map(|(i, _, x, _)| (i, x));
            return starts.chain([(text.len(), end)]).collect();
        }
        let mut out: Vec<(usize, f32)> = Vec::new();
        let mut pen = 0.0;
        // The far edge of the last character.
        let mut last = (0, 0.0);
        self.parts(text, font, |t, at, rtl| {
            let wide = self.width_of(t, font, rtl);
            let mut add = |from: usize, to: usize, left: f32, right: f32| {
                // Several characters in one letter share its room.
                use unicode_segmentation::UnicodeSegmentation;
                let part = &t[from..to];
                let n = part.graphemes(true).count().max(1) as f32;
                for (k, (i, g)) in part.grapheme_indices(true).enumerate() {
                    let by = (right - left) * k as f32 / n;
                    let x = if rtl { right - by } else { left + by };
                    for (j, _) in g.char_indices() {
                        out.push((at + from + i + j, x));
                    }
                }
                if at + to > last.0 {
                    last = (at + to, if rtl { left } else { right });
                }
            };
            if matches!(t.chars().next(), Some(' ' | '\u{a0}') | None) {
                add(0, t.len(), pen, pen + wide);
            } else {
                let word = self.word(t, font, rtl);
                let mut spans: Vec<(usize, f32, f32)> = Vec::new();
                let mut x = pen;
                for (i, l) in word.letters.iter().enumerate() {
                    let begins = i == 0 || word.letters[i - 1].at != l.at;
                    if begins {
                        spans.push((l.at, x, x));
                    }
                    x += l.advance * font.size;
                    if word.letters.get(i + 1).is_none_or(|n| n.at != l.at) {
                        x += font.letter;
                    }
                    if let Some(s) = spans.last_mut() {
                        s.2 = x;
                    }
                }
                spans.sort_by_key(|s| s.0);
                for i in 0..spans.len() {
                    let end = spans.get(i + 1).map_or(t.len(), |s| s.0);
                    let from = if i == 0 { 0 } else { spans[i].0 };
                    add(from, end, spans[i].1, spans[i].2);
                }
            }
            pen += wide;
        });
        out.push((text.len(), last.1));
        out.sort_by_key(|s| s.0);
        out
    }

    fn metrics(&self, font: &FontSpec) -> VMetrics {
        if let Some(f) = (font.web != 0).then(|| self.web_font(font.web)).flatten() {
            let (ascent, descent) = f.heights();
            return VMetrics {
                ascent: ascent * font.size,
                descent: descent * font.size,
            };
        }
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
