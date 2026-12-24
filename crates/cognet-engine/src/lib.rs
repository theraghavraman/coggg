//! # Cognet engine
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

mod borders;
pub mod css;
pub mod display;
pub mod dom;
pub mod find;
pub mod forms;
pub mod hit;
pub mod html;
pub mod image;
pub mod inspect;
pub mod layout;
mod paint_control;
pub mod style;
pub mod text;
pub mod textmap;
pub mod top;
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
    /// Sheets whose element was turned off (`link.disabled`) or taken out by
    /// a script, in case it comes back.
    set_aside: Vec<css::Stylesheet>,
    /// The text each `<style>` element's sheet was made from, and the
    /// address each `<link>` was last loaded from.
    style_texts: std::collections::HashMap<NodeId, String>,
    /// The page's own fonts.
    fonts: Mutex<webfont::WebFonts>,
    /// Fonts that canvases use and nothing else may: family, weight, italic.
    canvas_fonts: Mutex<Vec<(String, u16, bool)>>,
}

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
            set_aside: self.set_aside.clone(),
            style_texts: self.style_texts.clone(),
            fonts: Mutex::new(self.fonts().clone()),
            canvas_fonts: Default::default(),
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
                style::SheetSource::StyleElement { node, text, .. } => (node, text),
                style::SheetSource::Link { node, href, .. } => (node, href),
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
            set_aside: Vec::new(),
            style_texts,
            fonts: Default::default(),
            canvas_fonts: Default::default(),
        };
        page.note_features();
        page.remember(style::DEFAULT_VIEWPORT_WIDTH, styles);
        page
    }

    /// What the sheets in use need to be told about.
    fn note_features(&mut self) {
        let sheets = || self.sheets.iter().flat_map(|s| s.with_imports(None));
        let rules = || sheets().flat_map(|s| &s.rules);
        let units = rules()
            .flat_map(|r| &r.declarations)
            .any(|d| style::vars::uses_viewport(&d.value));
        let dynamic = rules().flat_map(|r| &r.selectors).any(|s| s.is_dynamic());
        let faces = sheets().flat_map(|s| s.font_faces.iter().map(|f| (f, s.url.as_deref())));
        self.fonts().set_rules(faces);
        self.viewport_units = units;
        self.dynamic = dynamic;
    }

    fn fonts(&self) -> std::sync::MutexGuard<'_, webfont::WebFonts> {
        self.fonts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cascade, with each element's font.
    fn cascade(&self, width: f32, height: f32) -> Arc<Styles> {
        let mut styles = style::compute_styles(&self.doc, self.sheets.clone(), width, height);
        self.choose_fonts(&mut styles);
        Arc::new(styles)
    }

    /// Give each element the page's font it asks for, as far as loaded.
    fn choose_fonts(&self, styles: &mut Styles) {
        let mut fonts = self.fonts();
        if !fonts.is_empty() {
            for s in styles.all_mut() {
                let named = s.font_names.iter().find(|n| fonts.has_family(n));
                let found = named.and_then(|n| fonts.font(n, s.font_weight, s.is_italic()));
                if let Some(f) = found {
                    s.web_font = f.id;
                    s.normal_line = f.line();
                }
            }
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
                    Some(p) => (p, vec![t]),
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
                    style::TextTransform::None => set.extend(chars.filter(|c| !c.is_whitespace())),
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
        let known = |n: NodeId| {
            let of = |s: &css::Stylesheet| s.owner == Some(n);
            self.sheets.iter().any(of) || self.set_aside.iter().any(of)
        };
        let wanted: Vec<&style::SheetSource> = sources
            .iter()
            .filter(|s| match s {
                style::SheetSource::StyleElement { .. } => true,
                style::SheetSource::Link { node, .. } => known(*node),
            })
            .collect();
        let rewritten = |s: &style::SheetSource| match s {
            style::SheetSource::StyleElement { node, text, .. } => {
                self.style_texts.get(node) != Some(text) || !known(*node)
            }
            style::SheetSource::Link { .. } => false,
        };
        let same = wanted.len() == self.sheets.len()
            && wanted.iter().zip(&self.sheets).all(|(s, sheet)| {
                let media = sheet.media_attr.as_ref().map(|(m, _)| m.as_str());
                sheet.owner == Some(s.node())
                    && !rewritten(s)
                    && media.unwrap_or("all") == s.media().unwrap_or("all")
            });
        if same {
            return;
        }
        let fresh: Vec<bool> = wanted.iter().map(|s| rewritten(s)).collect();
        let mut pool: Vec<css::Stylesheet> = std::mem::take(&mut self.sheets);
        pool.append(&mut self.set_aside);
        for (source, fresh) in wanted.into_iter().zip(fresh) {
            let old = pool.iter().position(|s| s.owner == Some(source.node()));
            let old = old.map(|i| pool.swap_remove(i));
            match (source, old) {
                (
                    style::SheetSource::StyleElement {
                        node,
                        index,
                        text,
                        media,
                    },
                    _,
                ) if fresh => {
                    let mut sheet = style::style_element_sheet(*index, text);
                    sheet.owner = Some(*node);
                    if let Some(m) = media {
                        sheet.restrict_to_media(m);
                    }
                    self.sheets.push(sheet);
                    self.style_texts.insert(*node, text.clone());
                }
                (_, Some(mut sheet)) => {
                    sheet.change_media(source.media());
                    self.sheets.push(sheet);
                }
                _ => {}
            }
        }
        self.set_aside = pool;
        self.note_features();
    }

    /// `<link>` style sheets that scripts added or pointed at another file
    /// since the last call: the element and its `href`, to fetch.
    pub fn take_new_links(&mut self) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        for s in style::sheet_sources(&self.doc) {
            if let style::SheetSource::Link { node, href, .. } = s {
                if self.style_texts.get(&node) != Some(&href) {
                    self.style_texts.insert(node, href.clone());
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
        for list in [&mut self.sheets, &mut self.set_aside] {
            list.retain(|s| s.owner != Some(node));
        }
        self.set_aside.push(sheet);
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
        let doc = html::parse(html);
        let sheets = style::sheet_sources(&doc)
            .into_iter()
            .filter_map(|s| match s {
                style::SheetSource::StyleElement {
                    node,
                    index,
                    text,
                    media,
                } => {
                    let mut sheet = style::style_element_sheet(index, &text);
                    sheet.owner = Some(node);
                    if let Some(m) = media {
                        sheet.restrict_to_media(&m);
                    }
                    Some(sheet)
                }
                style::SheetSource::Link { .. } => None,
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

    fn signature(&self, viewport_width: f32) -> Signature {
        let inline = || {
            self.doc.nodes.iter().any(|n| match &n.data {
                dom::NodeData::Element(e) => {
                    e.attr("style").is_some_and(style::vars::uses_viewport)
                }
                _ => false,
            })
        };
        let size = (self.viewport_units || inline())
            .then(|| (viewport_width.to_bits(), self.viewport_height.to_bits()));
        (style::media_signature(&self.sheets, viewport_width), size)
    }

    fn remember(&self, viewport_width: f32, styles: Arc<Styles>) {
        let sig = self.signature(viewport_width);
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((sig, styles));
    }

    /// Stage 2 at a viewport width. The cascade is re-run only when the set
    /// of matching `@media` blocks differs from the cached result, or the
    /// window's size does and the page has viewport units.
    pub fn styles_at(&self, viewport_width: f32) -> Arc<Styles> {
        self.width.store(viewport_width.to_bits(), Relaxed);
        let sig = self.signature(viewport_width);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_sig, styles)) = cache.as_ref() {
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
        let styles = self.cascade(viewport_width, self.viewport_height);
        *cache = Some((sig, styles.clone()));
        styles
    }

    /// Forget the cached cascade after the document changed in a way
    /// selectors can see (a ticked box, a chosen option, a field that
    /// became empty). The next rendering runs the cascade again.
    pub fn restyle(&mut self) {
        self.update_sheets();
        style::generate_pseudo_elements(&mut self.doc, &self.sheets);
        let width = f32::from_bits(self.width.load(Relaxed));
        let fresh = self.cascade(width, self.viewport_height);
        self.remember(width, fresh.clone());
        self.styles = fresh;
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
        let styles = self.styles_at(viewport_width);
        let layout = layout::layout_document(
            &self.doc,
            &styles,
            (viewport_width, self.viewport_height),
            measurer,
            images,
        );
        let display = display::build_display_list(&self.doc, &styles, &layout);
        Rendering {
            viewport_width,
            styles,
            layout: Arc::new(layout),
            display,
        }
    }

    /// Move `rendering`'s sticky boxes to where they are with the page
    /// scrolled to `scroll`. Returns whether anything moved.
    pub fn scroll_to(&self, rendering: &mut Rendering, scroll: f32) -> bool {
        if !rendering.layout.sticky {
            return false;
        }
        let r = rendering;
        let layout = Arc::make_mut(&mut r.layout);
        let moved = layout.stick(&self.doc, &r.styles, scroll, self.viewport_height);
        if moved {
            r.display = display::build_display_list(&self.doc, &r.styles, &r.layout);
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
