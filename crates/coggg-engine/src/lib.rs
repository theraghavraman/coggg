//! # CoGgg Engine
//!
//! An independently written rendering engine. The pipeline has four stages,
//! each with its own module and output type:
//!
//! ```text
//! HTML text ──html::parse──▶ dom::Document            (document tree)
//!           ──style::compute_styles──▶ style::Styles   (computed styles + why)
//!           ──layout::layout_document──▶ LayoutTree    (boxes, lines, fragments)
//!           ──display::build_display_list──▶ DisplayList (paint commands)
//! ```
//!
//! Every stage keys its output by [`dom::NodeId`], so [`hit::hit_test`] can
//! map a point to an element and [`inspect::explain`] can report the
//! decisions the engine made for it. The engine has no windowing or network
//! code and runs headless.

/// The system as browsers write it. The version is always the same one, as
/// elsewhere, so that it tells nobody apart.
#[cfg(target_os = "macos")]
macro_rules! system {
    () => {
        "Macintosh; Intel Mac OS X 10_15_7"
    };
}
#[cfg(windows)]
macro_rules! system {
    () => {
        "Windows NT 10.0; Win64; x64"
    };
}
#[cfg(not(any(target_os = "macos", windows)))]
macro_rules! system {
    () => {
        "X11; Linux x86_64"
    };
}

pub mod access;
pub mod animate;
mod borders;
pub mod caret;
pub mod changes;
pub mod choice;
pub mod css;
pub mod display;
pub mod dom;
pub mod face;
pub mod film;
pub mod find;
pub mod fontfile;
pub mod forms;
pub mod hit;
pub mod html;
pub mod identity;
pub mod image;
pub mod index;
pub mod inspect;
pub mod layout;
pub mod objects;
mod paint_control;
pub mod paper;
pub mod shadow;
pub mod shape;
pub mod style;
pub mod text;
pub mod textmap;
pub mod top;
pub mod unseen;
pub mod validity;
pub mod webfont;

pub use display::{Clip, DisplayItem, DisplayList, Paint};
pub use dom::{Document, NodeId};
pub use layout::{LayoutTree, Rect};
pub use style::Styles;
pub use text::{FixedMeasurer, FontSet, FontSpec, TextMeasurer};

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// A parsed document and its page style sheets, ready to be styled and
/// laid out at any viewport width. Style sheets are parsed (and, by the
/// browser crate, fetched) once; resizing re-runs the cascade from them.
#[derive(Debug)]
pub struct StyledDocument {
    pub doc: Document,
    /// Page style sheets in document order (excluding the UA sheet and
    /// `style` attributes, which the cascade adds itself).
    pub sheets: Vec<css::Stylesheet>,
    /// Cascade result at the width last rendered, at first
    /// [`style::DEFAULT_VIEWPORT_WIDTH`]. A rendering
    /// carries the styles for its own width in [`Rendering::styles`].
    pub styles: Arc<Styles>,
    cache: Mutex<Option<(Signature, Arc<Styles>)>>,
    /// The width last rendered, as bits.
    width: AtomicU32,
    /// Whether any sheet has a `:hover`/`:focus`/`:active`/`:target` rule.
    dynamic: bool,
    /// Height of the window's page area in CSS px: `vh`, percentage heights
    /// of the root element and `position: fixed` refer to it.
    pub viewport_height: f32,
    /// Whether any sheet uses `vw`, `vh` and the like.
    viewport_units: bool,
    /// Whether any sheet animates anything.
    moving: bool,
    /// Animations have begun: the page is shown.
    live: std::sync::atomic::AtomicBool,
    /// Sheets whose element was turned off (`link.disabled`) or taken out by
    /// a script, in case it comes back.
    set_aside: Vec<css::Stylesheet>,
    /// The text each `<style>` element's sheet was made from, and the
    /// address each `<link>` was last loaded from.
    style_texts: std::collections::HashMap<NodeId, Arc<str>>,
    /// Sheets of shadow trees by their text: copies of a component share
    /// them.
    parsed: std::collections::HashMap<Arc<str>, css::Stylesheet>,
    /// The page's own fonts.
    fonts: Mutex<webfont::WebFonts>,
    /// Fonts that canvases use and nothing else may: family, weight, italic.
    canvas_fonts: Mutex<Vec<(String, u16, bool)>>,
    /// How far the document's changes have found their way into `styles`,
    /// and what else those were made with (4.0).
    seen: changes::Mark,
    around: style::quick::Around,
    /// A `<link>`'s file has come: the list of sheets is made anew.
    sheets_due: bool,
    /// What is kept of the last layout.
    memo: Mutex<layout::Memo>,
}

/// Whether quick results are compared with those of doing everything again
/// (`COGGG_CHECK_QUICK=1`): slow, and stops at the first difference.
pub fn checks_quick() -> bool {
    if CHECKS.load(Relaxed) {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("COGGG_CHECK_QUICK").is_some_and(|v| v == "1"))
}

static CHECKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn that on, for tests.
pub fn check_quick(on: bool) {
    CHECKS.store(on, Relaxed);
}

/// How often a page is laid out for its container queries at most: sizes
/// that keep changing each other must come to an end.
const MOST_ROUNDS: usize = 4;

/// Sheets that aren't the page's belong to no element: to numbers beyond all
/// of these.
const ADDED: usize = usize::MAX / 2;

fn added_owner(number: u64) -> NodeId {
    NodeId(ADDED + 1 + (number as usize) % (ADDED - 1))
}

/// Which `@media` blocks apply, and the window's size if any value depends
/// on it: styles are the same as long as this is.
type Signature = (Vec<bool>, Option<(u32, u32)>);

impl Clone for StyledDocument {
    fn clone(&self) -> Self {
        StyledDocument {
            doc: self.doc.clone(),
            sheets: self.sheets.clone(),
            styles: self.styles.clone(),
            cache: Mutex::new(self.cache.lock().map(|c| c.clone()).unwrap_or(None)),
            width: AtomicU32::new(self.width.load(Relaxed)),
            dynamic: self.dynamic,
            viewport_height: self.viewport_height,
            viewport_units: self.viewport_units,
            moving: self.moving,
            live: self.live.load(Relaxed).into(),
            set_aside: self.set_aside.clone(),
            style_texts: self.style_texts.clone(),
            parsed: Default::default(),
            fonts: Mutex::new(self.fonts().clone()),
            canvas_fonts: Default::default(),
            seen: Default::default(),
            around: Default::default(),
            sheets_due: true,
            memo: Default::default(),
        }
    }
}

/// Styles, layout and paint output for one viewport width.
#[derive(Clone, Debug)]
pub struct Rendering {
    /// Viewport width in CSS px: the layout width and the width media
    /// queries were evaluated against.
    pub viewport_width: f32,
    pub styles: Arc<Styles>,
    pub layout: Arc<LayoutTree>,
    pub display: DisplayList,
}

impl StyledDocument {
    /// Stage 1 output plus the page's style sheets in document order (see
    /// [`style::sheet_sources`]).
    pub fn new(mut doc: Document, author_sheets: Vec<css::Stylesheet>) -> StyledDocument {
        validity::note_first_values(&mut doc, 0);
        style::generate_pseudo_elements(&mut doc, &author_sheets);
        let styles = Arc::new(style::compute_styles(
            &doc,
            author_sheets.clone(),
            style::DEFAULT_VIEWPORT_WIDTH,
            style::DEFAULT_VIEWPORT_HEIGHT,
        ));
        let style_texts = style::sheet_sources(&doc)
            .into_iter()
            .map(|s| match s {
                style::SheetSource::StyleElement { node, text, .. } => (node, text.into()),
                style::SheetSource::Link { node, href, .. } => (node, href.into()),
                style::SheetSource::Adopted { node, text, .. } => (node, text),
            })
            .collect();
        let mut page = StyledDocument {
            doc,
            sheets: author_sheets,
            cache: Mutex::new(None),
            width: AtomicU32::new(style::DEFAULT_VIEWPORT_WIDTH.to_bits()),
            styles: styles.clone(),
            dynamic: false,
            viewport_height: style::DEFAULT_VIEWPORT_HEIGHT,
            viewport_units: false,
            moving: false,
            live: false.into(),
            set_aside: Vec::new(),
            style_texts,
            parsed: Default::default(),
            fonts: Default::default(),
            canvas_fonts: Default::default(),
            seen: Default::default(),
            around: Default::default(),
            sheets_due: true,
            memo: Default::default(),
        };
        page.seen = page.doc.log.mark();
        page.around = style::quick::Around::of(&page.doc);
        page.note_features();
        page.remember(style::DEFAULT_VIEWPORT_WIDTH, styles);
        page
    }

    /// What the sheets in use need to be told about.
    fn note_features(&mut self) {
        // Copies of a component have the same rules.
        let mut seen = std::collections::HashSet::new();
        let all = self.sheets.iter().flat_map(|s| s.with_imports(None));
        let all: Vec<&css::Stylesheet> =
            all.filter(|s| seen.insert(Arc::as_ptr(&s.rules))).collect();
        let sheets = || all.iter().copied();
        let rules = || sheets().flat_map(|s| s.rules.iter());
        let units = rules()
            .flat_map(|r| &r.declarations)
            .any(|d| style::vars::uses_viewport(&d.value));
        let dynamic = rules().flat_map(|r| &r.selectors).any(|s| s.is_dynamic());
        let faces = sheets().flat_map(|s| s.font_faces.iter().map(|f| (f, s.url.as_deref())));
        self.fonts().set_rules(faces);
        self.viewport_units = units;
        self.moving = sheets().any(|s| !s.keyframes.is_empty())
            || rules()
                .flat_map(|r| &r.declarations)
                .any(|d| d.property.starts_with("transition"));
        self.dynamic = dynamic;
    }

    fn fonts(&self) -> std::sync::MutexGuard<'_, webfont::WebFonts> {
        self.fonts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cascade, with each element's font. `before` is what there was:
    /// transitions go on from there, and containers are as large as they
    /// were.
    fn cascade(&self, width: f32, before: Option<&Arc<Styles>>) -> Arc<Styles> {
        let boxes = before.map_or_else(Default::default, |b| b.boxes.clone());
        self.cascade_in(width, boxes, before)
    }

    fn cascade_in(
        &self,
        width: f32,
        boxes: style::Boxes,
        before: Option<&Arc<Styles>>,
    ) -> Arc<Styles> {
        let view = (width, self.viewport_height);
        let live = self.live.load(Relaxed);
        let nothing;
        let before = match before {
            _ if !live => None,
            Some(b) => Some(&**b),
            None => {
                nothing = Styles::default();
                Some(&nothing)
            }
        };
        let known = before.and_then(|b| b.ready());
        let mut styles = style::cascade(&self.doc, &self.sheets, view, boxes, before, known);
        self.choose_fonts(&mut styles);
        Arc::new(styles)
    }

    /// Whether the page's style sheets animate anything.
    pub fn moves(&self) -> bool {
        self.moving
    }

    /// The page is shown now: its animations begin.
    pub fn begin(&self) {
        if !self.live.swap(true, Relaxed) && self.moving {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Give each element the page's font it asks for, as far as loaded.
    fn choose_fonts(&self, styles: &mut Styles) {
        if !self.fonts().is_empty() {
            styles.complete(|s| self.choose_font(s));
        }
    }

    fn choose_font(&self, s: &mut Arc<style::ComputedStyle>) {
        let mut fonts = self.fonts();
        if fonts.is_empty() {
            return;
        }
        let named = s.font_names.iter().find(|n| fonts.has_family(n));
        let found = named.and_then(|n| fonts.font(n, s.font_weight, s.is_italic()));
        if let Some(f) = found {
            let s = Arc::make_mut(s);
            s.web_font = f.id;
            s.normal_line = f.line();
        }
    }

    /// The font a script names for a canvas, with the page's own fonts as
    /// far as they are loaded, and its name as the script reads it back.
    pub fn canvas_font(
        &self,
        text: &str,
        parent: Option<&style::ComputedStyle>,
    ) -> Option<(text::FontSpec, String)> {
        let plain;
        let parent = match parent {
            Some(p) => p,
            None => {
                plain = style::ComputedStyle::initial();
                &plain
            }
        };
        let (cs, read) = style::canvas_font(text, parent)?;
        let mut spec = cs.font();
        let mut fonts = self.fonts();
        if !fonts.is_empty() {
            let named = cs.font_names.iter().find(|n| fonts.has_family(n));
            let found = named.and_then(|n| fonts.font(n, cs.font_weight, cs.is_italic()));
            spec.web = found.map_or(0, |f| f.id);
            if let Some(n) = named.filter(|_| spec.web == 0) {
                let mut asked = self.canvas_fonts.lock().unwrap_or_else(|e| e.into_inner());
                let want = (n.clone(), cs.font_weight, cs.is_italic());
                if asked.len() < 100 && !asked.contains(&want) {
                    asked.push(want);
                }
            }
        }
        Some((spec, read))
    }

    /// How many of the page's font files are here.
    pub fn fonts_loaded(&self) -> usize {
        self.fonts().loaded()
    }

    /// Whether a canvas waits for a font of the page.
    pub fn canvas_wants_fonts(&self) -> bool {
        let asked = self.canvas_fonts.lock().unwrap_or_else(|e| e.into_inner());
        !asked.is_empty()
    }

    /// Font files the page's text needs that aren't loaded yet. Each is
    /// returned once; hand the file to [`StyledDocument::font_arrived`].
    pub fn fonts_wanted(&self) -> Vec<webfont::FontWanted> {
        let mut fonts = self.fonts();
        if fonts.is_empty() {
            return Vec::new();
        }
        let mut texts: std::collections::HashMap<_, std::collections::HashSet<char>> =
            Default::default();
        for (i, node) in self.doc.nodes.iter().enumerate() {
            let id = NodeId(i);
            let (owner, texts_of): (_, Vec<&str>) = match &node.data {
                dom::NodeData::Text(t) => match node.parent {
                    Some(_) => match self.doc.flat_parent(id) {
                        Some(p) => (p, vec![t]),
                        None => continue,
                    },
                    None => continue,
                },
                dom::NodeData::Element(e) if matches!(e.tag.as_str(), "input" | "textarea") => {
                    let shown = ["value", "placeholder"].iter().filter_map(|a| e.attr(a));
                    (id, shown.collect())
                }
                dom::NodeData::Element(_) => (id, Vec::new()),
                _ => continue,
            };
            let Some(s) = self
                .styles
                .get(owner)
                .filter(|s| s.display != style::Display::None)
            else {
                continue;
            };
            let made = Some(s.generated_text.as_str()).filter(|t| owner == id && !t.is_empty());
            let mut chars = texts_of
                .into_iter()
                .chain(made)
                .flat_map(str::chars)
                .peekable();
            if chars.peek().is_none() {
                continue;
            }
            if let Some(n) = s.font_names.iter().find(|n| fonts.has_family(n)) {
                let want = (n.clone(), s.font_weight, s.is_italic());
                let set = texts.entry(want).or_default();
                match s.text_transform {
                    t if t.is_none() => set.extend(chars.filter(|c| !c.is_whitespace())),
                    t => set.extend(t.apply(&chars.collect::<String>(), true).chars()),
                }
            }
        }
        let mut asked = self.canvas_fonts.lock().unwrap_or_else(|e| e.into_inner());
        for want in asked.drain(..) {
            texts.entry(want).or_default().extend(['A', 'a', '0']);
        }
        let mut wants: Vec<_> = texts.into_iter().filter(|(_, t)| !t.is_empty()).collect();
        wants.sort_by(|a, b| a.0.cmp(&b.0));
        wants
            .iter()
            .flat_map(|(want, text)| fonts.wanted(want, text))
            .collect()
    }

    /// A font file from [`StyledDocument::fonts_wanted`] arrived (`None` when
    /// it couldn't be loaded). The next rendering uses it.
    pub fn font_arrived(
        &mut self,
        wanted: &webfont::FontWanted,
        data: Option<Arc<webfont::FontData>>,
    ) {
        let use_it = data.is_some();
        self.fonts().arrived(wanted, data);
        if use_it {
            // Nothing else changes, so the cascade needn't run again.
            let again = |old: &Arc<Styles>| {
                let mut styles = (**old).clone();
                self.choose_fonts(&mut styles);
                Arc::new(styles)
            };
            let fresh = again(&self.styles);
            if let Some((_, s)) = &mut *self.cache.lock().unwrap_or_else(|e| e.into_inner()) {
                *s = if Arc::ptr_eq(s, &self.styles) {
                    fresh.clone()
                } else {
                    again(s)
                };
            }
            self.styles = fresh;
        }
    }

    /// Follow what scripts did to the page's `<link>` and `<style>` elements:
    /// one that is disabled or gone no longer counts, and a new or rewritten
    /// `<style>` does. A new `<link>` counts once its file has arrived
    /// ([`StyledDocument::take_new_links`]).
    fn update_sheets(&mut self) {
        let added = |s: &css::Stylesheet| s.owner.is_some_and(|o| o.0 > ADDED);
        let (more, own) = std::mem::take(&mut self.sheets)
            .into_iter()
            .partition(added);
        self.sheets = own;
        self.update_own_sheets();
        self.sheets.extend::<Vec<_>>(more);
    }

    fn update_own_sheets(&mut self) {
        if self.sheets.iter().any(|s| s.owner.is_none()) {
            return;
        }
        let sources = style::sheet_sources(&self.doc);
        let known: std::collections::HashSet<NodeId> = (self.sheets.iter())
            .chain(&self.set_aside)
            .filter_map(|s| s.owner)
            .collect();
        let wanted: Vec<&style::SheetSource> = sources
            .iter()
            .filter(|s| match s {
                style::SheetSource::Link { node, .. } => known.contains(node),
                _ => true,
            })
            .collect();
        let rewritten = |s: &style::SheetSource| match s {
            style::SheetSource::StyleElement { node, text, .. } => {
                self.style_texts.get(node).map(|t| &**t) != Some(text) || !known.contains(node)
            }
            style::SheetSource::Adopted { node, text, .. } => {
                self.style_texts.get(node) != Some(text) || !known.contains(node)
            }
            style::SheetSource::Link { .. } => false,
        };
        let same = wanted.len() == self.sheets.len()
            && wanted.iter().zip(&self.sheets).all(|(s, sheet)| {
                let media = sheet.media_attr.as_ref().map(|(m, _)| m.as_str());
                sheet.owner == Some(s.node())
                    && sheet.scope == s.scope()
                    && !rewritten(s)
                    && media.unwrap_or("all") == s.media().unwrap_or("all")
            });
        if same {
            return;
        }
        let fresh: Vec<bool> = wanted.iter().map(|s| rewritten(s)).collect();
        let mut pool: std::collections::HashMap<NodeId, css::Stylesheet> =
            std::mem::take(&mut self.sheets)
                .into_iter()
                .chain(std::mem::take(&mut self.set_aside))
                .filter_map(|s| Some((s.owner?, s)))
                .collect();
        let mut used = std::collections::HashSet::new();
        for (source, fresh) in wanted.into_iter().zip(fresh) {
            let node = source.node();
            let old = pool.remove(&node);
            let text: Arc<str> = match source {
                style::SheetSource::StyleElement { text, .. } => text.as_str().into(),
                style::SheetSource::Adopted { text, .. } => text.clone(),
                style::SheetSource::Link { .. } => "".into(),
            };
            let index = match source {
                style::SheetSource::StyleElement { index, .. } => Some(*index),
                _ => None,
            };
            if source.scope().is_some() {
                used.insert(text.clone());
            }
            if fresh {
                let made = match self.parsed.get(&text).filter(|_| source.scope().is_some()) {
                    Some(s) => s.clone(),
                    None => {
                        let s = match index {
                            Some(i) => style::style_element_sheet(i, &text),
                            None => style::adopted_sheet(&text),
                        };
                        if source.scope().is_some() {
                            self.parsed.insert(text.clone(), s.clone());
                        }
                        s
                    }
                };
                let mut sheet = made;
                sheet.owner = Some(node);
                sheet.scope = source.scope();
                if let Some(m) = source.media() {
                    sheet.restrict_to_media(m);
                }
                self.sheets.push(sheet);
                self.style_texts.insert(node, text);
            } else if let Some(mut sheet) = old {
                sheet.scope = source.scope();
                sheet.change_media(source.media());
                self.sheets.push(sheet);
            }
        }
        if self.parsed.len() > 2 * used.len() + 50 {
            self.parsed.retain(|t, _| used.contains(t));
        }
        let mut pool: Vec<css::Stylesheet> = pool.into_values().collect();
        pool.sort_by_key(|s| s.owner);
        self.set_aside = pool;
        self.note_features();
    }

    /// `<link>` style sheets that scripts added or pointed at another file
    /// since the last call: the element and its `href`, to fetch.
    pub fn take_new_links(&mut self) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        for s in style::sheet_sources(&self.doc) {
            if let style::SheetSource::Link { node, href, .. } = s {
                if self.style_texts.get(&node).map(|t| &**t) != Some(&href) {
                    self.style_texts.insert(node, href.as_str().into());
                    out.push((node, href));
                }
            }
        }
        out
    }

    /// The file of a `<link>` from [`StyledDocument::take_new_links`] has
    /// arrived. Takes effect with the next restyle.
    pub fn add_link_sheet(&mut self, node: NodeId, mut sheet: css::Stylesheet) {
        sheet.owner = Some(node);
        sheet.scope = self.doc.scope_of(node);
        for list in [&mut self.sheets, &mut self.set_aside] {
            list.retain(|s| s.owner != Some(node));
        }
        self.set_aside.push(sheet);
        self.sheets_due = true;
    }

    /// A style sheet that isn't the page's, by a number of its own. Takes
    /// effect with the next restyle.
    pub fn add_sheet(&mut self, number: u64, mut sheet: css::Stylesheet) {
        self.remove_sheet(number);
        sheet.owner = Some(added_owner(number));
        self.sheets.push(sheet);
        self.note_features();
    }

    pub fn remove_sheet(&mut self, number: u64) {
        let owner = Some(added_owner(number));
        self.sheets.retain(|s| s.owner != owner);
        self.note_features();
    }

    /// Whether the `<link>` element's style sheet is loaded.
    pub fn has_link_sheet(&self, node: NodeId) -> bool {
        self.sheets.iter().any(|s| s.owner == Some(node))
    }

    /// Parse HTML whose only style sheets are its `<style>` elements.
    /// Linked sheets are ignored (the browser crate fetches those).
    pub fn from_html(html: &str) -> StyledDocument {
        let mut doc = html::parse(html);
        doc.declare_shadows(None);
        let sheets = style::sheet_sources(&doc)
            .into_iter()
            .filter_map(|s| match s {
                style::SheetSource::StyleElement {
                    node,
                    index,
                    text,
                    media,
                    scope,
                } => {
                    let mut sheet = style::style_element_sheet(index, &text);
                    sheet.owner = Some(node);
                    sheet.scope = scope;
                    if let Some(m) = media {
                        sheet.restrict_to_media(&m);
                    }
                    Some(sheet)
                }
                _ => None,
            })
            .collect();
        StyledDocument::new(doc, sheets)
    }

    /// Whether any page style sheet uses `:hover`, `:focus`, `:active` or
    /// `:target`, so a change of [`dom::DynamicState`] needs a restyle.
    pub fn uses_dynamic_state(&self) -> bool {
        self.dynamic
    }

    /// Change the interaction state and restyle if any selector can see it.
    /// Returns whether the styles were recomputed.
    pub fn set_dynamic_state(&mut self, state: dom::DynamicState) -> bool {
        if self.doc.state == state {
            return false;
        }
        self.doc.state = state;
        if self.uses_dynamic_state() {
            self.restyle();
            true
        } else {
            false
        }
    }

    fn signature(&self, viewport_width: f32, styles: &Styles) -> Signature {
        let size = (self.viewport_units || styles.asks_view)
            .then(|| (viewport_width.to_bits(), self.viewport_height.to_bits()));
        (style::media_signature(&self.sheets, viewport_width), size)
    }

    fn remember(&self, viewport_width: f32, styles: Arc<Styles>) {
        let sig = self.signature(viewport_width, &styles);
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((sig, styles));
    }

    /// Stage 2 at a viewport width. The cascade is re-run only when the set
    /// of matching `@media` blocks differs from the cached result, or the
    /// window's size does and the page has viewport units.
    pub fn styles_at(&self, viewport_width: f32) -> Arc<Styles> {
        self.width.store(viewport_width.to_bits(), Relaxed);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_sig, styles)) = cache.as_ref() {
            let sig = self.signature(viewport_width, styles);
            if *cached_sig == sig {
                if styles.viewport_width == viewport_width {
                    return styles.clone();
                }
                // Same matching media blocks: identical cascade, only the
                // recorded viewport width differs.
                let mut s = (**styles).clone();
                s.set_width(viewport_width);
                let s = Arc::new(s);
                *cache = Some((sig, s.clone()));
                return s;
            }
        }
        let before = cache.take().map(|c| c.1);
        let styles = self.cascade(viewport_width, before.as_ref());
        let sig = self.signature(viewport_width, &styles);
        *cache = Some((sig, styles.clone()));
        styles
    }

    /// Stage 2 at the width last rendered.
    pub fn styles_now(&self) -> Arc<Styles> {
        self.styles_at(f32::from_bits(self.width.load(Relaxed)))
    }

    /// Forget the cached cascade after the document changed in a way
    /// selectors can see (a ticked box, a chosen option, a field that
    /// became empty). The next rendering runs the cascade again.
    pub fn restyle(&mut self) {
        let changes = self.doc.log.since(self.seen);
        let many = |c: &&[changes::Change]| changes::Log::too_many(c, self.doc.nodes.len());
        let changes = changes.filter(|c| !many(c)).map(<[_]>::to_vec);
        let around = style::quick::Around::of(&self.doc);
        let sheets_may = changes.as_ref().is_none_or(|c| self.touches_sheets(c));
        if self.sheets_due || sheets_may || around.off != self.around.off {
            self.update_sheets();
            self.sheets_due = false;
        }
        let width = f32::from_bits(self.width.load(Relaxed));
        let before = {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.as_ref().map(|c| c.1.clone())
        };
        let quick = changes.and_then(|c| self.restyle_quick(width, before.as_ref()?, c, &around));
        let quick = quick.map(|(styles, _)| Arc::new(styles));
        let fresh = quick.unwrap_or_else(|| {
            style::generate_pseudo_elements(&mut self.doc, &self.sheets);
            self.cascade(width, before.as_ref())
        });
        self.seen = self.doc.log.mark();
        let known = self.seen.min(self.memo().mark());
        self.doc.keep_index();
        self.doc.log.forget(known);
        self.around = around;
        self.remember(width, fresh.clone());
        self.styles = fresh;
    }

    /// Whether any of these can be about the page's style sheets.
    fn touches_sheets(&self, changes: &[changes::Change]) -> bool {
        use changes::Change;
        let sheet = |n: NodeId| matches!(self.doc.tag(n), Some("style" | "link"));
        let mut moved = Vec::new();
        let at_once = changes.iter().any(|c| match c {
            Change::Attr { node, .. } => sheet(*node),
            Change::Text(n) => self.doc.parent(*n).is_some_and(sheet),
            Change::Added(p, n) | Change::Removed(p, n) => {
                moved.push(*n);
                sheet(*p)
            }
            Change::Other(_) | Change::All => true,
        });
        at_once || self.doc.whole_of(moved).into_iter().any(sheet)
    }

    /// Style again only what the changes can have an effect on (4.0).
    fn restyle_quick(
        &mut self,
        width: f32,
        before: &Arc<Styles>,
        changes: Vec<changes::Change>,
        around: &style::quick::Around,
    ) -> Option<(Styles, Vec<NodeId>)> {
        let live = self.live.load(Relaxed);
        if before.viewport() != (width, self.viewport_height) || before.live != live {
            return None;
        }
        let ready = style::Ready::new(&self.doc, &self.sheets, width, before.ready());
        let mut doc = std::mem::take(&mut self.doc);
        // What a check does to animations must not be seen.
        let motion = checks_quick().then(|| doc.motion.copy());
        let made = style::quick::again(
            &mut doc,
            before,
            &ready,
            before.boxes.clone(),
            changes,
            (&self.around, around),
            &|s| self.choose_font(s),
        );
        self.doc = doc;
        if let (Some((styles, _)), Some(motion)) = (&made, motion) {
            let own = std::mem::replace(&mut self.doc.motion, motion);
            let nodes = self.doc.nodes.len();
            style::generate_pseudo_elements(&mut self.doc, &self.sheets);
            assert_eq!(nodes, self.doc.nodes.len(), "::before elements are missing");
            let whole = self.cascade(width, Some(before));
            self.doc.motion = own;
            if let Some(d) = styles.differs(&whole, &self.doc) {
                panic!("quick styles differ: {d}");
            }
        }
        made
    }

    fn memo(&self) -> std::sync::MutexGuard<'_, layout::Memo> {
        self.memo.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stage 3, as far as it isn't known from the last time.
    fn lay(
        &self,
        styles: &Arc<Styles>,
        view: (f32, f32),
        measurer: &dyn TextMeasurer,
        images: &image::ImageSet,
    ) -> LayoutTree {
        // Taken out, so that a crash leaves nothing behind that is half done.
        let mut memo = std::mem::take(&mut *self.memo());
        let made = layout::layout_again(&self.doc, styles, view, measurer, images, &mut memo);
        *self.memo() = memo;
        if checks_quick() {
            let whole = layout::layout_document(&self.doc, styles, view, measurer, images);
            if let Some(d) = made.differs(&whole, &self.doc) {
                panic!("quick layout differs: {d}");
            }
        }
        made
    }

    /// Stage 4, with what was painted before where nothing has changed.
    fn paint(&self, styles: &Styles, layout: &LayoutTree) -> display::DisplayList {
        let made = display::build_display_list(&self.doc, styles, layout);
        if checks_quick() {
            let whole = display::build_anew(&self.doc, styles, layout);
            if let Some(d) = made.differs(&whole) {
                panic!("quick painting differs: {d}");
            }
        }
        made
    }

    /// Stages 2 to 4 at a viewport width, with no image data (every
    /// `<img>` shows its fallback).
    pub fn render(&self, viewport_width: f32, measurer: &dyn TextMeasurer) -> Rendering {
        self.render_with_images(viewport_width, measurer, &image::ImageSet::default())
    }

    /// Stages 2 to 4 at a viewport width, using decoded images. The pixels
    /// in `images` are shared, so re-rendering after a resize reuses them.
    pub fn render_with_images(
        &self,
        viewport_width: f32,
        measurer: &dyn TextMeasurer,
        images: &image::ImageSet,
    ) -> Rendering {
        let mut styles = self.styles_at(viewport_width);
        let view = (viewport_width, self.viewport_height);
        let lay = |styles: &Arc<Styles>| self.lay(styles, view, measurer, images);
        let mut layout = lay(&styles);
        // What containers ask of their size is known only now, and may
        // change that of others.
        for _ in 0..MOST_ROUNDS {
            if !styles.asks_boxes {
                break;
            }
            let boxes = styles.containers(&layout);
            if style::same_boxes(&boxes, &styles.boxes) {
                break;
            }
            styles = self.cascade_in(viewport_width, Arc::new(boxes), Some(&styles));
            self.remember(viewport_width, styles.clone());
            layout = lay(&styles);
        }
        let display = self.paint(&styles, &layout);
        Rendering {
            viewport_width,
            styles,
            layout: Arc::new(layout),
            display,
        }
    }

    /// Whether nobody can see any of the animations that run, with this part
    /// of the page in view (see [`unseen`]).
    pub fn moves_unseen(&self, rendering: &Rendering, view: layout::Rect) -> bool {
        unseen::all_unseen(&self.doc, &rendering.styles, &rendering.layout, view)
    }

    /// Bring what is animated in `rendering` to the time of the page's clock
    /// (`doc.motion`). Returns how much that changed.
    pub fn animate(
        &self,
        rendering: &mut Rendering,
        measurer: &dyn TextMeasurer,
        images: &image::ImageSet,
    ) -> style::Moved {
        let r = rendering;
        let mut styles = (*r.styles).clone();
        let moved = styles.animate(&self.doc, &|s| self.choose_font(s));
        if moved == style::Moved::Nothing {
            return moved;
        }
        let before = std::mem::replace(&mut r.styles, Arc::new(styles));
        if let Some((_, s)) = &mut *self.cache.lock().unwrap_or_else(|e| e.into_inner()) {
            *s = r.styles.clone();
        }
        if moved == style::Moved::Layout {
            let view = (r.viewport_width, self.viewport_height);
            let layout = self.lay(&r.styles, view, measurer, images);
            r.layout = Arc::new(layout);
        } else {
            let layout = Arc::make_mut(&mut r.layout);
            // What these look like changes, though the boxes are the same.
            let others = r.styles.others(&before);
            let others = others.filter(|(_, a, b)| match (a, b) {
                (Some(a), Some(b)) => a.computed != b.computed,
                _ => true,
            });
            let changed = others
                .map(|(n, ..)| n)
                .chain(r.styles.moving().iter().copied());
            layout.look_at(&self.doc, &changed.collect());
            layout.move_again(&r.styles);
        }
        r.display = self.paint(&r.styles, &r.layout);
        moved
    }

    /// Pictures have changed, but not their sizes.
    pub fn show_images(&self, rendering: &mut Rendering, images: &image::ImageSet) {
        let r = rendering;
        let layout = Arc::make_mut(&mut r.layout);
        for (n, info) in &mut layout.images {
            let new = images.get(*n).map(|e| &e.status);
            if let (Some(image::ImageStatus::Loaded(img)), Some(_)) = (new, &info.pixels) {
                Arc::make_mut(info).pixels = Some(img.clone());
            }
        }
        r.display = self.paint(&r.styles, &r.layout);
    }

    /// Move `rendering`'s sticky boxes to where they are with the page
    /// scrolled to `scroll`. Returns whether anything moved.
    pub fn scroll_to(&self, rendering: &mut Rendering, scroll: f32) -> bool {
        self.scroll_both(rendering, (0.0, scroll))
    }

    /// The same for a page scrolled across and down.
    pub fn scroll_both(&self, rendering: &mut Rendering, scroll: (f32, f32)) -> bool {
        if !rendering.layout.sticky {
            return false;
        }
        let r = rendering;
        let layout = Arc::make_mut(&mut r.layout);
        let moved = layout.stick(
            &self.doc,
            &r.styles,
            scroll,
            (r.viewport_width, self.viewport_height),
        );
        if moved {
            r.display = self.paint(&r.styles, &r.layout);
        }
        moved
    }

    pub fn explain(&self, rendering: &Rendering, node: NodeId) -> Option<inspect::Explanation> {
        inspect::explain(
            &self.doc,
            &rendering.styles,
            &rendering.layout,
            &rendering.display,
            node,
        )
    }
}
