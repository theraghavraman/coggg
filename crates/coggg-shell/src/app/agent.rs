//! What AI agents read and do on a page (5.4): the page's parts as text
//! with a reference for each, the page as Markdown, its links, and acting
//! on a part by its reference. `coggg mcp` (see `crate::mcp`) offers these
//! as tools.
//!
//! Everything is read from the page's accessibility tree
//! (`coggg_engine::access`), so what is hidden is left out, frames of the
//! same process are read too, and a password reads as dots.

use super::*;
use coggg_engine::access::{state, AccessNode, AccessTree, Role};

/// How a part is named in a snapshot and found again: `e` and its number.
pub fn reference(id: u64) -> String {
    format!("e{id}")
}

/// The number in a reference: `e12` or `12`.
pub fn parse_reference(r: &str) -> Option<u64> {
    let r = r.trim();
    r.strip_prefix('e').unwrap_or(r).parse().ok()
}

impl BrowserApp {
    /// The page's title, if there is a page.
    pub fn page_title(&self) -> Option<String> {
        self.page.as_ref().and_then(|p| p.styled.doc.title())
    }

    /// A number that changes whenever another document is shown.
    pub fn page_number(&self) -> u64 {
        self.page_generation
    }

    /// Show only the page, with no toolbar, tabs or scroll bar, so that
    /// the window is the page's view: for programs that drive CoGgg.
    pub fn show_page_only(&mut self, on: bool) {
        if self.page_only != on {
            self.page_only = on;
            self.clamp_scroll();
        }
    }

    /// Why the page could not be opened, if it could not: CoGgg then
    /// shows a page of its own that says so.
    pub fn page_error(&self) -> Option<String> {
        self.page.as_ref()?.error.as_ref().map(|e| e.to_string())
    }

    /// The page's parts, one a line and indented as they are in each
    /// other: `- role "name" [ref=e12]` and what more there is to say of
    /// each. Text reads as `- text: ...`.
    pub fn agent_snapshot(&mut self) -> Option<String> {
        let (tree, ..) = self.page_access()?;
        let mut out = String::new();
        let mut todo = vec![(tree.root, 0usize)];
        while let Some((id, depth)) = todo.pop() {
            let Some(n) = tree.nodes.get(&id) else {
                continue;
            };
            // Groups with nothing to say are left out; their parts move up.
            let quiet = n.role == Role::Generic && n.name.is_empty() && n.states == 0;
            let deeper = if quiet { depth } else { depth + 1 };
            if !quiet {
                out.push_str(&"  ".repeat(depth));
                out.push_str(&describe(n, tree.focus == Some(id)));
                out.push('\n');
            }
            // Text that only says the name again is left out.
            if says_name(&tree, n) {
                continue;
            }
            for c in n.children.iter().rev() {
                todo.push((*c, deeper));
            }
        }
        Some(out)
    }

    /// The page as Markdown: headings, paragraphs, links, lists, tables,
    /// quotes and code. Controls are left out.
    pub fn agent_markdown(&mut self) -> Option<String> {
        let (tree, ..) = self.page_access()?;
        let base = self.current_url();
        let kept = self.kept_lines(&tree);
        let mut md = Markdown {
            tree: &tree,
            base,
            kept: &kept,
            out: String::new(),
            last: None,
            depth: 0,
        };
        md.node(tree.root);
        Some(tidy_markdown(&md.out))
    }

    /// The text of the page's `pre` elements as written, with its lines,
    /// which the tree reads as one line.
    fn kept_lines(&self, tree: &AccessTree) -> HashMap<u64, String> {
        let mut out = HashMap::new();
        let Some(page) = self.page.as_ref() else {
            return out;
        };
        let doc = &page.styled.doc;
        for n in tree.nodes.values().filter(|n| n.role == Role::Code) {
            // Parts of pages in frames have numbers past the page's own.
            let node = NodeId(n.id as usize);
            if (n.id as usize) < doc.nodes.len() && doc.tag(node) == Some("pre") {
                out.insert(n.id, doc.text_content(node));
            }
        }
        out
    }

    /// The page's links that are shown: their text and where they go, as
    /// full addresses, each once.
    pub fn agent_links(&mut self) -> Vec<(String, String)> {
        let Some((tree, ..)) = self.page_access() else {
            return Vec::new();
        };
        let base = self.current_url();
        let mut out: Vec<(String, String)> = Vec::new();
        let mut todo = vec![tree.root];
        while let Some(id) = todo.pop() {
            let Some(n) = tree.nodes.get(&id) else {
                continue;
            };
            if n.role == Role::Link {
                if let Some(u) = n.url.as_deref().map(|u| absolute(base.as_ref(), u)) {
                    if !out.iter().any(|(_, seen)| *seen == u) {
                        out.push((n.name.clone(), u));
                    }
                }
            }
            todo.extend(n.children.iter().rev().copied());
        }
        out
    }

    /// Where in the window the part `id` is, scrolled into view first; or
    /// `None` when it has no size or is not in the page's area.
    pub fn agent_point(&mut self, id: u64) -> Option<(f32, f32)> {
        self.access_do(id, "show", "");
        let (tree, scroll, zoom, _) = self.page_access()?;
        let b = tree.nodes.get(&id)?.bounds?;
        if b.2 <= 0.0 || b.3 <= 0.0 {
            return None;
        }
        let page = self.page_rect();
        let x = page.x + (b.0 + b.2 / 2.0 - scroll.0) * zoom;
        let y = page.y + (b.1 + b.3 / 2.0 - scroll.1) * zoom;
        let inside = x >= page.x && x < page.right() && y >= page.y && y < page.bottom();
        inside.then_some((x, y))
    }

    /// Whether the page has a part `id`.
    pub fn agent_has(&mut self, id: u64) -> bool {
        self.page_access()
            .is_some_and(|(t, ..)| t.nodes.contains_key(&id))
    }

    /// Click the part `id` without the mouse, as a screen reader does.
    pub fn agent_press(&mut self, id: u64) {
        self.access_do(id, "click", "");
    }

    /// Put the keyboard on the part `id`.
    pub fn agent_focus(&mut self, id: u64) {
        self.access_do(id, "focus", "");
    }

    /// Set what is in the field `id`, as typing all of it would; scripts
    /// hear `input` and `change`.
    pub fn agent_fill(&mut self, id: u64, text: &str) {
        self.access_do(id, "value", text);
    }
}

/// Whether all that is in `n` is text, and that text is its name.
fn says_name(tree: &AccessTree, n: &AccessNode) -> bool {
    if n.name.is_empty() || n.children.is_empty() {
        return false;
    }
    let mut words = Vec::new();
    for c in &n.children {
        match tree.nodes.get(c) {
            Some(t) if t.role == Role::Text => words.push(t.name.as_str()),
            _ => return false,
        }
    }
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    squeeze(&words.join(" ")) == squeeze(&n.name)
}

/// One line of a snapshot.
fn describe(n: &AccessNode, focused: bool) -> String {
    if n.role == Role::Text {
        return format!("- text: {}", n.name);
    }
    let mut s = format!("- {}", role_word(n.role));
    if !n.name.is_empty() {
        s.push_str(&format!(" {}", quoted(&n.name)));
    }
    if n.role != Role::Document {
        s.push_str(&format!(" [ref={}]", reference(n.id)));
    }
    if n.role == Role::Heading && n.level > 0 {
        s.push_str(&format!(" [level={}]", n.level));
    }
    let flags = [
        (state::CHECKED, "checked"),
        (state::MIXED, "mixed"),
        (state::DISABLED, "disabled"),
        (state::EXPANDED, "expanded"),
        (state::COLLAPSED, "collapsed"),
        (state::SELECTED, "selected"),
        (state::PRESSED, "pressed"),
        (state::REQUIRED, "required"),
        (state::INVALID, "invalid"),
        (state::READONLY, "readonly"),
    ];
    for (bit, word) in flags {
        if n.states & bit != 0 {
            s.push_str(&format!(" [{word}]"));
        }
    }
    if matches!(n.role, Role::CheckBox | Role::Radio | Role::Switch)
        && n.states & state::UNCHECKED != 0
    {
        s.push_str(" [unchecked]");
    }
    if focused {
        s.push_str(" [focused]");
    }
    if let Some(v) = &n.value {
        s.push_str(&format!(" value={}", quoted(v)));
    }
    if !n.placeholder.is_empty() {
        s.push_str(&format!(" placeholder={}", quoted(&n.placeholder)));
    }
    if let Some((least, most, now)) = n.range {
        s.push_str(&format!(" range={now}/{least}..{most}"));
    }
    if let Some(u) = &n.url {
        s.push_str(&format!(" url={}", quoted(u)));
    }
    if !n.description.is_empty() {
        s.push_str(&format!(" description={}", quoted(&n.description)));
    }
    s
}

fn quoted(t: &str) -> String {
    let mut s = String::new();
    let _ = coggg_browser::extensions::json::quote(t, &mut s);
    s
}

/// The ARIA word for a role, as agents know them.
fn role_word(r: Role) -> &'static str {
    match r {
        Role::Document => "document",
        Role::Text => "text",
        Role::Generic => "generic",
        Role::Paragraph => "paragraph",
        Role::Heading => "heading",
        Role::Link => "link",
        Role::Button => "button",
        Role::CheckBox => "checkbox",
        Role::Radio => "radio",
        Role::Switch => "switch",
        Role::TextInput => "textbox",
        Role::MultilineTextInput => "textbox multiline",
        Role::SearchInput => "searchbox",
        Role::NumberInput => "spinbutton",
        Role::ComboBox => "combobox",
        Role::ListBox => "listbox",
        Role::Option => "option",
        Role::List => "list",
        Role::ListItem => "listitem",
        Role::Image => "img",
        Role::Table => "table",
        Role::Row => "row",
        Role::Cell => "cell",
        Role::ColumnHeader => "columnheader",
        Role::RowHeader => "rowheader",
        Role::Caption => "caption",
        Role::Navigation => "navigation",
        Role::Main => "main",
        Role::Banner => "banner",
        Role::ContentInfo => "contentinfo",
        Role::Complementary => "complementary",
        Role::Region => "region",
        Role::Form => "form",
        Role::Search => "search",
        Role::Dialog => "dialog",
        Role::AlertDialog => "alertdialog",
        Role::Alert => "alert",
        Role::Status => "status",
        Role::Log => "log",
        Role::Group => "group",
        Role::Separator => "separator",
        Role::Slider => "slider",
        Role::ProgressBar => "progressbar",
        Role::Meter => "meter",
        Role::Tab => "tab",
        Role::TabList => "tablist",
        Role::TabPanel => "tabpanel",
        Role::Menu => "menu",
        Role::MenuBar => "menubar",
        Role::MenuItem => "menuitem",
        Role::Toolbar => "toolbar",
        Role::Tooltip => "tooltip",
        Role::Tree => "tree",
        Role::TreeItem => "treeitem",
        Role::Grid => "grid",
        Role::Article => "article",
        Role::Figure => "figure",
        Role::Frame => "iframe",
        Role::Video => "video",
        Role::Audio => "audio",
        Role::Label => "label",
        Role::Legend => "legend",
        Role::Details => "group details",
        Role::Summary => "button summary",
        Role::Code => "code",
        Role::Blockquote => "blockquote",
        Role::Note => "note",
        Role::Timer => "timer",
        Role::ColorWell => "colorwell",
        Role::Canvas => "canvas",
    }
}

/// `href` as a full address, from the page's.
fn absolute(base: Option<&Url>, href: &str) -> String {
    base.and_then(|b| b.join(href).ok())
        .map(|u| u.to_string())
        .unwrap_or_else(|| href.to_string())
}

struct Markdown<'a> {
    tree: &'a AccessTree,
    base: Option<Url>,
    /// The text of `pre` elements, with their lines.
    kept: &'a HashMap<u64, String>,
    out: String,
    /// Where the last piece of text was, to tell a new line from more of
    /// the same.
    last: Option<(f32, f32, f32, f32)>,
    /// How deep in lists.
    depth: usize,
}

impl Markdown<'_> {
    /// An empty line, unless there is one already.
    fn block(&mut self) {
        let t = self.out.trim_end_matches(' ');
        let cut = t.len();
        self.out.truncate(cut);
        if self.out.is_empty() || self.out.ends_with("\n\n") {
            return;
        }
        self.out.push_str(if self.out.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        });
        self.last = None;
    }

    fn line(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.last = None;
    }

    /// Words in a line: a space between them unless one is there or the
    /// words start with a mark that sits close.
    fn words(&mut self, t: &str, at: Option<(f32, f32, f32, f32)>) {
        if let (Some(a), Some(b)) = (self.last, at) {
            // Below what came before: a line of its own, or a paragraph
            // when a line's height is between them.
            if b.1 >= a.1 + a.3 - 1.0 {
                if b.1 > a.1 + a.3 + b.3 * 0.6 {
                    self.block();
                } else {
                    self.line();
                }
            }
        }
        let close = t.starts_with([',', '.', ';', ':', '!', '?', ')', ']', '%']);
        let open = self.out.is_empty()
            || self.out.ends_with([' ', '\n', '(', '[', '\u{a0}'])
            || self.out.ends_with("- ")
            || self.out.ends_with("> ");
        if !open && !close {
            self.out.push(' ');
        }
        self.out.push_str(t);
        if at.is_some() {
            self.last = at;
        }
    }

    /// All the text in `id`, on one line.
    fn flat(&self, id: u64) -> String {
        let mut parts = Vec::new();
        let mut todo = vec![id];
        while let Some(i) = todo.pop() {
            let Some(n) = self.tree.nodes.get(&i) else {
                continue;
            };
            match n.role {
                Role::Text => parts.push(n.name.clone()),
                Role::Image if !n.name.is_empty() => parts.push(n.name.clone()),
                _ => {}
            }
            todo.extend(n.children.iter().rev().copied());
        }
        parts.join(" ")
    }

    /// The text in `id` with its lines, for code.
    fn lines(&self, id: u64) -> String {
        let mut out = String::new();
        let mut last: Option<(f32, f32, f32, f32)> = None;
        let mut todo = vec![id];
        while let Some(i) = todo.pop() {
            let Some(n) = self.tree.nodes.get(&i) else {
                continue;
            };
            if n.role == Role::Text {
                if let (Some(a), Some(b)) = (last, n.bounds) {
                    if b.1 >= a.1 + a.3 - 1.0 {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                }
                out.push_str(&n.name);
                last = n.bounds.or(last);
            }
            todo.extend(n.children.iter().rev().copied());
        }
        out
    }

    fn children(&mut self, n: &AccessNode) {
        for c in &n.children {
            self.node(*c);
        }
    }

    fn node(&mut self, id: u64) {
        let Some(n) = self.tree.nodes.get(&id) else {
            return;
        };
        match n.role {
            Role::Text => self.words(&n.name, n.bounds),
            Role::Heading => {
                self.block();
                let level = n.level.clamp(1, 6) as usize;
                let text = self.flat(id);
                self.out
                    .push_str(&format!("{} {}", "#".repeat(level), text.trim()));
                self.block();
            }
            Role::Link => {
                let text = match self.flat(id) {
                    t if t.trim().is_empty() => n.name.clone(),
                    t => t,
                };
                match &n.url {
                    Some(u) if !text.trim().is_empty() => {
                        let u = absolute(self.base.as_ref(), u);
                        let t = format!("[{}]({u})", text.trim().replace(['[', ']'], ""));
                        self.words(&t, n.bounds);
                    }
                    _ => self.children(n),
                }
            }
            Role::Image => {
                if !n.name.is_empty() {
                    self.words(&format!("![{}]", n.name.replace(['[', ']'], "")), n.bounds);
                }
            }
            Role::List => {
                self.block();
                self.depth += 1;
                self.children(n);
                self.depth -= 1;
                self.block();
            }
            Role::ListItem => {
                self.line();
                let indent = "  ".repeat(self.depth.saturating_sub(1));
                self.out.push_str(&format!("{indent}- "));
                self.last = None;
                self.children(n);
                self.line();
            }
            Role::Code => {
                let text = match self.kept.get(&id) {
                    Some(t) => t.trim_matches('\n').to_string(),
                    None => self.lines(id),
                };
                if text.contains('\n') {
                    self.block();
                    self.out.push_str(&format!("```\n{}\n```", text.trim_end()));
                    self.block();
                } else if !text.trim().is_empty() {
                    self.words(&format!("`{}`", text.trim()), n.bounds);
                }
            }
            Role::Blockquote => {
                self.block();
                let mut inner = Markdown {
                    tree: self.tree,
                    base: self.base.clone(),
                    kept: self.kept,
                    out: String::new(),
                    last: None,
                    depth: 0,
                };
                inner.children(n);
                let quoted: Vec<String> = tidy_markdown(&inner.out)
                    .lines()
                    .map(|l| format!("> {l}").trim_end().to_string())
                    .collect();
                self.out.push_str(&quoted.join("\n"));
                self.block();
            }
            Role::Table => {
                self.block();
                let rows = rows_of(self.tree, id);
                let cells: Vec<Vec<String>> = rows
                    .iter()
                    .map(|r| {
                        let row = &self.tree.nodes[r];
                        row.children
                            .iter()
                            .map(|c| self.flat(*c).replace('|', "\\|").trim().to_string())
                            .collect()
                    })
                    .filter(|r: &Vec<String>| !r.is_empty())
                    .collect();
                let wide = cells.iter().map(Vec::len).max().unwrap_or(0);
                for (i, r) in cells.iter().enumerate() {
                    let mut r = r.clone();
                    r.resize(wide, String::new());
                    self.out.push_str(&format!("| {} |\n", r.join(" | ")));
                    if i == 0 {
                        self.out.push_str(&format!("|{}\n", " --- |".repeat(wide)));
                    }
                }
                self.block();
            }
            Role::Separator => {
                self.block();
                self.out.push_str("---");
                self.block();
            }
            // Controls are for doing, not reading.
            Role::Button
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::NumberInput
            | Role::ComboBox
            | Role::ListBox
            | Role::Slider
            | Role::ColorWell
            | Role::CheckBox
            | Role::Radio
            | Role::Switch
            | Role::ProgressBar
            | Role::Meter
            | Role::Canvas
            | Role::Video
            | Role::Audio => {}
            Role::Paragraph
            | Role::Main
            | Role::Article
            | Role::Region
            | Role::Navigation
            | Role::Banner
            | Role::ContentInfo
            | Role::Complementary
            | Role::Form
            | Role::Search
            | Role::Dialog
            | Role::AlertDialog
            | Role::Alert
            | Role::Figure
            | Role::Caption
            | Role::Details
            | Role::Summary
            | Role::Group
            | Role::Note
            | Role::TabPanel
            | Role::Frame => {
                self.block();
                self.children(n);
                self.block();
            }
            _ => self.children(n),
        }
    }
}

/// The rows of a table, also those in its row groups.
fn rows_of(tree: &AccessTree, table: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut todo = vec![table];
    while let Some(i) = todo.pop() {
        let Some(n) = tree.nodes.get(&i) else {
            continue;
        };
        if n.role == Role::Row {
            out.push(i);
            continue;
        }
        if i != table && n.role == Role::Table {
            continue;
        }
        todo.extend(n.children.iter().rev().copied());
    }
    out
}

/// No spaces at the ends of lines, and at most one empty line in a row.
fn tidy_markdown(t: &str) -> String {
    let mut out = String::new();
    let mut empty = 0;
    for l in t.lines() {
        let l = l.trim_end();
        if l.is_empty() {
            empty += 1;
            if empty > 1 || out.is_empty() {
                continue;
            }
        } else {
            empty = 0;
        }
        out.push_str(l);
        out.push('\n');
    }
    out.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_go_both_ways() {
        assert_eq!(parse_reference(&reference(42)), Some(42));
        assert_eq!(parse_reference("17"), Some(17));
        assert_eq!(parse_reference("x"), None);
    }

    #[test]
    fn markdown_is_tidied() {
        assert_eq!(tidy_markdown("\n\na  \n\n\n\nb\n\n"), "a\n\nb\n");
    }
}
