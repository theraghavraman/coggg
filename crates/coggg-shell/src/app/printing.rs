//! Printing a page (3.8): Ctrl+P or Cmd+P, the menu, `window.print()` and
//! `--print-to-pdf`. The page is laid out again for paper, with its
//! `beforeprint` and `afterprint` events around it, and written as a PDF
//! (see [`crate::print`]). In a room the room writes it and the window
//! saves it.

use super::*;
use crate::print::{Link, Paper};

impl BrowserApp {
    /// The page shown as a PDF on `paper`.
    pub fn print_pdf(&mut self, paper: &Paper) -> Option<Vec<u8>> {
        self.page.as_ref()?;
        self.window_event("beforeprint");
        self.run_page_scripts();
        let fonts = self.fonts.clone();
        let page = self.page.as_mut()?;
        let width = paper.layout_width();
        let backgrounds = paper.backgrounds;
        let sheet = paper.sheet_height();
        let was = page.styled.viewport_height;
        page.styled.viewport_height = sheet;
        // Paper shows more than a window does.
        let ratio = page.view.ratio;
        page.view.ratio = ratio.max(coggg_browser::images::SVG_DENSITY as f32);
        let url = page.url.clone();
        let built =
            coggg_browser::crash::guard("laying the page out for paper", Some(&url), || {
                coggg_engine::css::print_while(backgrounds, || page.render_to_show(width, &*fonts))
            });
        page.styled.viewport_height = was;
        page.view.ratio = ratio;
        let r = built.ok()?;
        let doc = &page.styled.doc;
        let sheets = coggg_engine::paper::sheets(Some(doc), &r.layout, &r.styles, sheet);
        let inside = |n: NodeId, head: NodeId| {
            let mut at = Some(n);
            while let Some(a) = at {
                if a == head {
                    return true;
                }
                at = doc.parent(a);
            }
            false
        };
        let links = links_of(page, &r.layout);
        let title = if page.title.is_empty() {
            page.url.to_string()
        } else {
            page.title.clone()
        };
        let pdf = crate::print::pdf(&r.display, &sheets, &inside, &links, &fonts, paper, &title);
        // The screen gets its own styles again.
        self.rendering = None;
        self.page_changed(true);
        self.window_event("afterprint");
        Some(pdf)
    }

    /// A4, or what the page's `@page` rules ask for.
    pub fn page_paper(&self) -> Paper {
        let mut rules = Vec::new();
        if let Some(page) = &self.page {
            fn add(
                sheet: &coggg_engine::css::Stylesheet,
                to: &mut Vec<coggg_engine::css::Declaration>,
            ) {
                sheet.imported.iter().for_each(|s| add(s, to));
                to.extend(sheet.page.iter().cloned());
            }
            page.styled.sheets.iter().for_each(|s| add(s, &mut rules));
        }
        Paper::default().with_page_rules(&rules)
    }

    /// Ctrl+P, the menu or `window.print()`: the system prints the PDF, or
    /// with `save`, the window saves it.
    pub(crate) fn print_page(&mut self, save: bool) {
        if self.remote.is_some() {
            self.printing_asked = Some(save);
            self.remote_command(crate::room::command::PRINT, "");
            return;
        }
        if self.room.is_some() {
            // A room writes it and gives it to the window.
            if let Some(pdf) = self.print_pdf(&self.page_paper()) {
                self.room_out(super::room_mode::RoomOut::Printed { pdf });
            }
            return;
        }
        if let Some(pdf) = self.print_pdf(&self.page_paper()) {
            let name = self.pdf_name();
            self.host_commands
                .push(HostCommand::Printed(pdf, name, save));
        }
    }

    /// In the window: a room wrote a PDF. Only one that was asked for, or
    /// one that a click or key in the page just led to.
    pub(crate) fn room_printed(&mut self, room: u64, pdf: Vec<u8>) {
        if self.remote.as_ref().map(|r| r.room) != Some(room) || !pdf.starts_with(b"%PDF-") {
            return;
        }
        let fresh = self
            .room_input_at
            .take()
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5));
        let save = match self.printing_asked.take() {
            Some(save) => save,
            None if fresh => false,
            None => return,
        };
        let name = self.pdf_name();
        self.host_commands
            .push(HostCommand::Printed(pdf, name, save));
    }

    /// A name for the PDF of the page shown: its title, or its address.
    fn pdf_name(&self) -> String {
        let (title, url) = match (&self.remote, &self.page) {
            (Some(r), _) => (r.title.clone(), r.url.clone()),
            (None, Some(p)) => (p.title.clone(), Some(p.url.clone())),
            _ => (String::new(), None),
        };
        let title = match url.as_ref().and_then(|u| u.host_str()) {
            Some(host) if title.trim().is_empty() => host.to_string(),
            _ => title,
        };
        let clean: String = title
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    ' '
                }
            })
            .collect();
        let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        let clean: String = clean.chars().take(80).collect();
        if clean.is_empty() {
            "page.pdf".into()
        } else {
            format!("{clean}.pdf")
        }
    }
}

/// The links of a page laid out for paper: where each is, and where it goes.
fn links_of(page: &coggg_browser::Page, layout: &coggg_engine::layout::LayoutTree) -> Vec<Link> {
    let doc = &page.styled.doc;
    let mut out = Vec::new();
    let href = |n: NodeId| -> Option<String> {
        let e = doc.element(n)?;
        if e.tag != "a" && e.tag != "area" {
            return None;
        }
        let h = e.attr("href")?;
        let url = page.resolve(h).ok()?;
        matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.to_string())
    };
    let mut todo: Vec<&coggg_engine::layout::LayoutBox> = layout.root.iter().collect();
    while let Some(b) = todo.pop() {
        if let Some(u) = b.node.and_then(href) {
            out.push((b.dims.border_box(), u));
        }
        for l in &b.lines {
            for frag in &l.fragments {
                if let Some(u) = frag.inline_path.iter().find_map(|&n| href(n)) {
                    out.push((frag.rect, u));
                }
            }
        }
        todo.extend(b.children.iter());
    }
    out
}
