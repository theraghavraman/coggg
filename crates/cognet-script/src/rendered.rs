//! `innerText`: the text of an element as a reader sees it, by the steps in
//! the HTML standard ("rendered text collection"). Unlike `textContent` it
//! leaves out what is hidden and has the line breaks that boxes make.

use cognet_engine::dom::{Document, NodeData, NodeId};
use cognet_engine::style::{ComputedStyle, Display, Float, Position, TextTransform, WhiteSpace};

/// What matters here of an element's style.
#[derive(Clone, Copy)]
pub struct Look {
    display: Display,
    /// `inline-block`, `inline-flex` and so on.
    inline_box: bool,
    /// Floating or out of the flow, which makes a block of anything.
    apart: bool,
    space: WhiteSpace,
    transform: TextTransform,
    hidden: bool,
}

impl From<&ComputedStyle> for Look {
    fn from(s: &ComputedStyle) -> Look {
        Look {
            display: s.display,
            inline_box: s.inline_level,
            apart: s.float != Float::None
                || matches!(s.position, Position::Absolute | Position::Fixed),
            space: s.white_space,
            transform: s.text_transform,
            hidden: s.invisible,
        }
    }
}

/// The text so far.
#[derive(Default)]
struct Page {
    out: String,
    /// Line breaks due before the next text, if any comes.
    breaks: usize,
    /// A space is due before the next text on this line.
    space: bool,
    /// Something is on this line already.
    line: bool,
}

impl Page {
    fn settle(&mut self) {
        if !self.out.is_empty() {
            self.out.extend(std::iter::repeat_n('\n', self.breaks));
        }
        self.breaks = 0;
        if std::mem::take(&mut self.space) {
            self.out.push(' ');
        }
    }

    /// At least `n` line breaks between what is before and what comes.
    fn need(&mut self, n: usize) {
        self.breaks = self.breaks.max(n);
        (self.space, self.line) = (false, false);
    }

    /// A line break, or the tab between two cells.
    fn mark(&mut self, c: char) {
        self.space = false;
        self.settle();
        self.out.push(c);
        self.line = false;
    }

    fn text(&mut self, text: &str, look: Look) {
        let made;
        let text = match look.transform {
            TextTransform::None => text,
            t => {
                made = t.apply(text, self.space || !self.line);
                &made
            }
        };
        if !look.space.collapses_spaces() {
            if !text.is_empty() && !look.hidden {
                self.settle();
                self.out.push_str(text);
                self.line = !text.ends_with('\n');
            }
            return;
        }
        for c in text.chars() {
            match c {
                '\n' if look.space.preserves_newlines() => {
                    if !look.hidden {
                        self.mark('\n');
                    }
                }
                ' ' | '\t' | '\n' | '\r' | '\x0c' => self.space = self.line,
                c => {
                    self.settle();
                    self.line = true;
                    if !look.hidden {
                        self.out.push(c);
                    }
                }
            }
        }
    }
}

enum Step {
    Node(NodeId, Look),
    /// Line breaks after a block.
    Need(usize),
    /// The end of an inline box: what follows is on its line.
    EndBox,
    /// A cell with another one after it.
    Tab,
    EndTable,
}

/// Elements whose place is taken by something that isn't their text.
fn replaced(tag: &str) -> bool {
    matches!(
        tag,
        "textarea" | "input" | "img" | "video" | "audio" | "canvas" | "iframe" | "object" | "svg"
    )
}

/// `None` when the element isn't shown at all; its `innerText` then is its
/// `textContent`. `look` gives an element's style.
pub fn text(
    doc: &Document,
    root: NodeId,
    mut look: impl FnMut(NodeId) -> Option<Look>,
) -> Option<String> {
    let mut at = root;
    let own = look(root)?;
    let mut here = own;
    loop {
        if here.display == Display::None {
            return None;
        }
        match doc.parent_element(at) {
            Some(p) => (at, here) = (p, look(p)?),
            None => break,
        }
    }
    if !matches!(
        doc.parent(at).map(|p| &doc.node(p).data),
        Some(NodeData::Document)
    ) {
        return None;
    }
    let mut page = Page::default();
    // For each table that is open: did it have a row yet?
    let mut rows = vec![false];
    let mut steps = Vec::new();
    into(doc, root, own, &mut steps);
    while let Some(step) = steps.pop() {
        let (id, around) = match step {
            Step::Node(id, around) => (id, around),
            Step::Need(n) => {
                page.need(n);
                continue;
            }
            Step::EndBox => {
                (page.space, page.line) = (false, true);
                continue;
            }
            Step::Tab => {
                page.mark('\t');
                continue;
            }
            Step::EndTable => {
                rows.pop();
                continue;
            }
        };
        let tag = match &doc.node(id).data {
            NodeData::Text(t) => {
                page.text(t, around);
                continue;
            }
            NodeData::Element(e) => e.tag.as_str(),
            _ => continue,
        };
        let Some(mut l) = look(id) else {
            continue;
        };
        // Lists to choose from give a line to each choice.
        if matches!(tag, "option" | "optgroup") {
            l.display = Display::Block;
        }
        if l.display == Display::None {
            continue;
        }
        if tag == "br" {
            page.mark('\n');
            continue;
        }
        let item = matches!(around.display, Display::Flex | Display::Grid);
        let block = match l.display {
            Display::Contents => false,
            _ if l.apart || item => true,
            Display::Block | Display::ListItem | Display::Flex | Display::Grid | Display::Table => {
                !l.inline_box
            }
            Display::TableCaption => true,
            _ => false,
        };
        let breaks = if tag == "p" { 2 } else { usize::from(block) };
        if breaks > 0 {
            page.need(breaks);
            steps.push(Step::Need(breaks));
        }
        if replaced(tag) {
            page.settle();
            page.line = true;
            continue;
        }
        match l.display {
            Display::TableRow => {
                if let Some(had) = rows.last_mut() {
                    if std::mem::replace(had, true) {
                        page.mark('\n');
                    }
                }
            }
            Display::TableCell if more_cells(doc, id, &mut look) => steps.push(Step::Tab),
            Display::Table => {
                rows.push(false);
                steps.push(Step::EndTable);
            }
            _ => {}
        }
        if l.inline_box && !block {
            if page.space {
                page.settle();
            }
            page.line = false;
            steps.push(Step::EndBox);
        }
        into(doc, id, l, &mut steps);
    }
    Some(page.out)
}

/// The children, the first one on top.
fn into(doc: &Document, id: NodeId, look: Look, steps: &mut Vec<Step>) {
    let e = doc.element(id);
    let tag = e.map_or("", |e| e.tag.as_str());
    if replaced(tag) {
        return;
    }
    let shut = tag == "details" && e.is_some_and(|e| e.attr("open").is_none());
    let summary = shut.then(|| doc.first_summary(id)).flatten();
    steps.extend(
        doc.node(id)
            .children
            .iter()
            .rev()
            .filter(|&&c| !doc.is_generated(c) && (!shut || Some(c) == summary))
            .map(|&c| Step::Node(c, look)),
    );
}

fn more_cells(doc: &Document, cell: NodeId, look: &mut impl FnMut(NodeId) -> Option<Look>) -> bool {
    let Some(row) = doc.parent(cell) else {
        return false;
    };
    let cells = &doc.node(row).children;
    // From the end, so that a long row isn't gone through for each cell.
    cells
        .iter()
        .rev()
        .take_while(|&&c| c != cell)
        .any(|&c| look(c).is_some_and(|l| l.display == Display::TableCell))
}
