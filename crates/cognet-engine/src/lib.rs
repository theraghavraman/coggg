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

pub use display::{DisplayItem, DisplayList, Paint};
pub use dom::{Document, NodeId};
pub use layout::{LayoutTree, Rect};
pub use style::Styles;
pub use text::{FixedMeasurer, FontSet, FontSpec, TextMeasurer};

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
    /// Cascade result at [`style::DEFAULT_VIEWPORT_WIDTH`]. A rendering
    /// carries the styles for its own width in [`Rendering::styles`].
    pub styles: Arc<Styles>,
    cache: Mutex<Option<(Vec<bool>, Arc<Styles>)>>,
    /// Whether any sheet has a `:hover`/`:focus`/`:active`/`:target` rule.
    dynamic: bool,
}

impl Clone for StyledDocument {
    fn clone(&self) -> Self {
        StyledDocument {
            doc: self.doc.clone(),
            sheets: self.sheets.clone(),
            styles: self.styles.clone(),
            cache: Mutex::new(self.cache.lock().map(|c| c.clone()).unwrap_or(None)),
            dynamic: self.dynamic,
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
    pub layout: LayoutTree,
    pub display: DisplayList,
}

impl StyledDocument {
    /// Stage 1 output plus the page's style sheets in document order (see
    /// [`style::sheet_sources`]).
    pub fn new(mut doc: Document, author_sheets: Vec<css::Stylesheet>) -> StyledDocument {
        style::generate_pseudo_elements(&mut doc, &author_sheets);
        let styles = Arc::new(style::compute_styles(
            &doc,
            author_sheets.clone(),
            style::DEFAULT_VIEWPORT_WIDTH,
        ));
        let sig = style::media_signature(&author_sheets, style::DEFAULT_VIEWPORT_WIDTH);
        let dynamic = author_sheets
            .iter()
            .flat_map(|s| &s.rules)
            .flat_map(|r| &r.selectors)
            .any(|s| s.is_dynamic());
        StyledDocument {
            doc,
            sheets: author_sheets,
            cache: Mutex::new(Some((sig, styles.clone()))),
            styles,
            dynamic,
        }
    }

    /// Parse HTML whose only style sheets are its `<style>` elements.
    /// Linked sheets are ignored (the browser crate fetches those).
    pub fn from_html(html: &str) -> StyledDocument {
        let doc = html::parse(html);
        let sheets = style::sheet_sources(&doc)
            .into_iter()
            .filter_map(|s| match s {
                style::SheetSource::StyleElement { index, text, media } => {
                    let mut sheet = style::style_element_sheet(index, &text);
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

    /// Stage 2 at a viewport width. The cascade is re-run only when the set
    /// of matching `@media` blocks differs from the cached result.
    pub fn styles_at(&self, viewport_width: f32) -> Arc<Styles> {
        let sig = style::media_signature(&self.sheets, viewport_width);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_sig, styles)) = cache.as_ref() {
            if *cached_sig == sig {
                if styles.viewport_width == viewport_width {
                    return styles.clone();
                }
                // Same matching media blocks: identical cascade, only the
                // recorded viewport width differs.
                let mut s = (**styles).clone();
                s.viewport_width = viewport_width;
                let s = Arc::new(s);
                *cache = Some((sig, s.clone()));
                return s;
            }
        }
        let styles = Arc::new(style::compute_styles(
            &self.doc,
            self.sheets.clone(),
            viewport_width,
        ));
        *cache = Some((sig, styles.clone()));
        styles
    }

    /// Forget the cached cascade after the document changed in a way
    /// selectors can see (a ticked box, a chosen option, a field that
    /// became empty). The next rendering runs the cascade again.
    pub fn restyle(&mut self) {
        style::generate_pseudo_elements(&mut self.doc, &self.sheets);
        let fresh = Arc::new(style::compute_styles(
            &self.doc,
            self.sheets.clone(),
            style::DEFAULT_VIEWPORT_WIDTH,
        ));
        let sig = style::media_signature(&self.sheets, style::DEFAULT_VIEWPORT_WIDTH);
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((sig, fresh.clone()));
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
        let layout = layout::layout_document(&self.doc, &styles, viewport_width, measurer, images);
        let display = display::build_display_list(&self.doc, &styles, &layout);
        Rendering {
            viewport_width,
            styles,
            layout,
            display,
        }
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
