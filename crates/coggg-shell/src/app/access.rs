//! Screen readers (3.8). While the system asks, the window tells it what it
//! shows through AccessKit: its own parts (the buttons, the address field,
//! the tabs) and the page's parts, which the page's room works out from the
//! HTML and its ARIA attributes (`coggg_engine::access`). The room sends
//! only what changed. What the screen reader asks for (a click, the
//! keyboard, a value, being shown) goes back to the page.

use super::*;
use accesskit::{
    Action, ActionData, ActionRequest, Affine, Live, Node, NodeId as AkId, Role as AkRole,
};
use accesskit::{
    Rect as AkRect, TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use coggg_engine::access::{state, AccessNode, AccessTree, Role};

/// The window's own parts.
const WINDOW: u64 = 1;
const TOOLBAR: u64 = 2;
const BACK: u64 = 3;
const FORWARD: u64 = 4;
const RELOAD: u64 = 5;
const ADDRESS: u64 = 6;
const TABS: u64 = 7;
const BOOKMARK: u64 = 8;
const NEW_TAB: u64 = 9;
const MENU: u64 = 10;
const STATUS: u64 = 11;
const ADDRESS_TEXT: u64 = 12;
const INSPECT: u64 = 13;
const MICROPHONE: u64 = 14;
/// Tab `i` is `TAB + i`.
const TAB: u64 = 100;
/// The sheet of a question, and what is in it: yes, no, the PIN, choices.
const ASKING: u64 = 1_000_000;
const ASKED: u64 = ASKING + 1;
/// The page's node `n` is `PAGE + n`.
const PAGE: u64 = 1 << 32;
/// The run of text of a page's field `n` is `RUN | (PAGE + n)`.
const RUN: u64 = 1 << 63;

/// What the screen reader has been told, and what the page's room said.
#[derive(Default)]
pub(crate) struct Access {
    /// The system asks for it.
    pub on: bool,
    /// The window's copy of the page's parts in its room.
    pub page: AccessTree,
    /// How the page is moved in its view: scrolled down by, and zoomed.
    pub scroll: (f32, f32),
    pub zoom: f32,
    /// The caret and selection in the page's text field with the keyboard,
    /// in characters.
    pub caret: Option<(u32, u32)>,
    /// In a room: what was last sent to the window.
    pub sent_page: Option<AccessTree>,
    /// What the screen reader has, by node.
    told: HashMap<AkId, Node>,
    told_focus: Option<AkId>,
}

impl BrowserApp {
    /// The system's screen reader started or stopped asking. The tree is
    /// worked out only while it asks.
    pub fn set_accessibility(&mut self, on: bool) {
        self.access.on = on;
        self.access.told.clear();
        self.access.told_focus = None;
        self.access.sent_page = None;
        if self.remote.is_some() {
            self.remote_command(crate::room::command::ACCESS, if on { "1" } else { "0" });
        }
    }

    /// The toolbar's button that has the keyboard (F6), if one does.
    pub fn bar_focus(&self) -> Option<Button> {
        self.bar_focus
    }

    pub fn accessibility_on(&self) -> bool {
        self.access.on
    }

    /// The page's parts as laid out now, with how it is scrolled and zoomed,
    /// and the caret of its text field.
    pub(crate) fn page_access(&mut self) -> Option<PageParts> {
        self.rendering()?;
        let (_, r) = self.rendering.as_ref()?;
        let page = self.page.as_ref()?;
        let mut tree = coggg_engine::access::build(&page.styled.doc, &r.styles, &r.layout);
        // Where the frames' pages are shown in this one.
        let mut places = Vec::new();
        for (k, f) in self.frames.iter().enumerate() {
            if let Some(b) = find_box(&r.layout, f.node) {
                places.push((k, f.node, b));
            }
        }
        // The parts of pages in frames of this process go under their
        // frames. Those of other sites are in other rooms: their frames
        // are read as frames with nothing in them.
        let depth = self.access_depth;
        if depth < 3 {
            for (k, node, at) in places {
                let Some(id) = Some(node.0 as u64).filter(|id| tree.nodes.contains_key(id)) else {
                    continue;
                };
                let inner = self.with_frame(node, |a| {
                    a.access_depth = depth + 1;
                    let t = a.page_access();
                    a.access_depth = 0;
                    t
                });
                let Some(Some((t, scroll, zoom, _))) = inner else {
                    continue;
                };
                let shift = (k as u64 + 1) << (36 + 6 * depth);
                let place = |b: (f32, f32, f32, f32)| {
                    (
                        at.0 + (b.0 - scroll.0) * zoom,
                        at.1 + (b.1 - scroll.1) * zoom,
                        b.2 * zoom,
                        b.3 * zoom,
                    )
                };
                for (_, mut n) in t.nodes {
                    n.id += shift;
                    n.children.iter_mut().for_each(|c| *c += shift);
                    n.bounds = n.bounds.map(place);
                    tree.nodes.insert(n.id, n);
                }
                if let Some(frame) = tree.nodes.get_mut(&id) {
                    frame.children = vec![t.root + shift];
                }
                if self.frame_focus == Some(node) {
                    tree.focus = t.focus.map(|f| f + shift);
                }
            }
        }
        let caret = self.control_focus.as_ref().and_then(|f| {
            let t = &f.field.text;
            let chars = |b: usize| t.get(..b).map_or(0, |s| s.chars().count()) as u32;
            f.kind.is_text_entry().then(|| {
                (
                    chars(f.field.anchor.unwrap_or(f.field.cursor)),
                    chars(f.field.cursor),
                )
            })
        });
        Some((tree, (self.scroll_x, self.scroll_y), self.zoom, caret))
    }

    /// In a room: what changed in the page's parts since they were last sent.
    pub(crate) fn access_news(&mut self) -> Option<AccessNews> {
        if !self.access.on {
            return None;
        }
        let (tree, scroll, zoom, caret) = self.page_access()?;
        let before = self.access.sent_page.take().unwrap_or_default();
        let changed = tree.changed_since(&before);
        let same = changed.is_empty()
            && before.root == tree.root
            && before.focus == tree.focus
            && (self.access.scroll.0 - scroll.0).abs() < 0.5
            && (self.access.scroll.1 - scroll.1).abs() < 0.5
            && self.access.zoom == zoom
            && self.access.caret == caret;
        (self.access.scroll, self.access.zoom, self.access.caret) = (scroll, zoom, caret);
        let news = AccessNews {
            root: tree.root,
            focus: tree.focus,
            scroll,
            zoom,
            caret,
            changed,
        };
        self.access.sent_page = Some(tree);
        (!same).then_some(news)
    }

    /// In the window: the page's room said what changed.
    pub(crate) fn access_came(&mut self, news: AccessNews) {
        let a = &mut self.access;
        a.page.apply(news.root, news.focus, news.changed);
        (a.scroll, a.zoom, a.caret) = (news.scroll, news.zoom, news.caret);
    }

    /// What changed for the screen reader since it was last told, or
    /// `None` if nothing did or it doesn't ask.
    pub fn access_update(&mut self) -> Option<TreeUpdate> {
        if !self.access.on {
            return None;
        }
        let (page, scroll, zoom, caret) = if self.remote.is_some() {
            let a = &self.access;
            (a.page.clone(), a.scroll, a.zoom, a.caret)
        } else {
            self.page_access().unwrap_or_default()
        };
        let mut nodes: Vec<(AkId, Node)> = Vec::new();
        let focus = self.window_parts(&mut nodes, &page);
        let page_rect = self.page_rect();
        let mut page_focus = None;
        if page.nodes.contains_key(&page.root) {
            let mut todo = vec![page.root];
            while let Some(id) = todo.pop() {
                let Some(n) = page.nodes.get(&id) else {
                    continue;
                };
                todo.extend(n.children.iter().copied());
                let mut node = page_node(n);
                if id == page.root {
                    // The page's place in the window, its zoom and how far
                    // down it is.
                    let t = Affine::translate((page_rect.x as f64, page_rect.y as f64))
                        * Affine::scale(zoom.max(0.1) as f64)
                        * Affine::translate((-scroll.0 as f64, -scroll.1 as f64));
                    node.set_transform(t);
                }
                if page.focus == Some(id) {
                    page_focus = Some(AkId(PAGE + id));
                }
                let typed = matches!(
                    n.role,
                    Role::TextInput
                        | Role::MultilineTextInput
                        | Role::SearchInput
                        | Role::NumberInput
                );
                if let (true, Some(text)) = (typed, n.value.as_ref()) {
                    // A field's text is in a run of its own, with the caret
                    // when the field has the keyboard.
                    let run_id = AkId(RUN | (PAGE + id));
                    let mut run = Node::new(AkRole::TextRun);
                    run.set_value(text.as_str());
                    let lengths: Vec<u8> = text.chars().map(|c| c.len_utf8() as u8).collect();
                    run.set_character_lengths(lengths);
                    if let Some(b) = n.bounds {
                        run.set_bounds(rect(b));
                    }
                    node.set_children(vec![run_id]);
                    if let (Some((anchor, at)), true) = (caret, page.focus == Some(id)) {
                        let pos = |i: u32| TextPosition {
                            node: run_id,
                            character_index: (i as usize).min(text.chars().count()),
                        };
                        node.set_text_selection(TextSelection {
                            anchor: pos(anchor),
                            focus: pos(at),
                        });
                    }
                    nodes.push((run_id, run));
                }
                nodes.push((AkId(PAGE + id), node));
            }
        }
        let focus = focus
            .or(page_focus)
            .unwrap_or(AkId(if page.nodes.is_empty() {
                WINDOW
            } else {
                PAGE + page.root
            }));
        // Only what changed.
        let first = self.access.told.is_empty();
        let mut now = HashMap::new();
        let mut changed = Vec::new();
        for (id, node) in nodes {
            if self.access.told.get(&id) != Some(&node) {
                changed.push((id, node.clone()));
            }
            now.insert(id, node);
        }
        let focus_moved = self.access.told_focus != Some(focus);
        self.access.told = now;
        self.access.told_focus = Some(focus);
        if changed.is_empty() && !focus_moved {
            return None;
        }
        Some(TreeUpdate {
            nodes: changed,
            tree: first.then(|| {
                let mut t = TreeInfo::new(AkId(WINDOW));
                t.toolkit_name = Some("CoGgg".into());
                t.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
                t
            }),
            tree_id: TreeId::ROOT,
            focus,
        })
    }

    /// The window's parts. Returns the one with the keyboard, if it has it.
    fn window_parts(&self, out: &mut Vec<(AkId, Node)>, page: &AccessTree) -> Option<AkId> {
        let r = |r: Rect| AkRect::new(r.x as f64, r.y as f64, r.right() as f64, r.bottom() as f64);
        let mut window = Node::new(AkRole::Window);
        window.set_label(self.window_title());
        window.set_bounds(AkRect::new(0.0, 0.0, self.width as f64, self.height as f64));
        let mut kids = vec![AkId(TOOLBAR)];
        let mut toolbar = Node::new(AkRole::Toolbar);
        toolbar.set_bounds(AkRect::new(
            0.0,
            0.0,
            self.width as f64,
            super::TOOLBAR_H as f64,
        ));
        let mut bar = Vec::new();
        let button = |id: u64,
                      label: &str,
                      b: Button,
                      on: bool,
                      out: &mut Vec<(AkId, Node)>,
                      bar: &mut Vec<AkId>| {
            let mut n = Node::new(AkRole::Button);
            n.set_label(label);
            n.set_bounds(r(self.button_rect(b)));
            if on {
                n.add_action(Action::Click);
                n.add_action(Action::Focus);
            } else {
                n.set_disabled();
            }
            bar.push(AkId(id));
            out.push((AkId(id), n));
        };
        button(
            BACK,
            "Back",
            Button::Back,
            self.nav.history.can_go_back() || self.remote_goes(true),
            out,
            &mut bar,
        );
        button(
            FORWARD,
            "Forward",
            Button::Forward,
            self.nav.history.can_go_forward() || self.remote_goes(false),
            out,
            &mut bar,
        );
        button(RELOAD, "Reload", Button::Reload, true, out, &mut bar);
        let mut address = Node::new(AkRole::TextInput);
        address.set_label("Address and search");
        address.set_value(self.address.text.as_str());
        address.set_bounds(r(self.address_rect()));
        address.add_action(Action::Focus);
        address.add_action(Action::SetValue);
        {
            let t = &self.address.text;
            let chars = |b: usize| t.get(..b).map_or(0, |s| s.chars().count());
            let mut run = Node::new(AkRole::TextRun);
            run.set_value(t.as_str());
            run.set_character_lengths(t.chars().map(|c| c.len_utf8() as u8).collect::<Vec<u8>>());
            run.set_bounds(r(self.address_rect()));
            address.set_children(vec![AkId(ADDRESS_TEXT)]);
            let pos = |b: usize| TextPosition {
                node: AkId(ADDRESS_TEXT),
                character_index: chars(b),
            };
            if self.address.focused {
                address.set_text_selection(TextSelection {
                    anchor: pos(self.address.anchor.unwrap_or(self.address.cursor)),
                    focus: pos(self.address.cursor),
                });
            }
            out.push((AkId(ADDRESS_TEXT), run));
        }
        bar.push(AkId(ADDRESS));
        out.push((AkId(ADDRESS), address));
        button(NEW_TAB, "New tab", Button::NewTab, true, out, &mut bar);
        button(
            BOOKMARK,
            "Bookmark this page",
            Button::Bookmark,
            true,
            out,
            &mut bar,
        );
        if self.is_heard() {
            let what = "The microphone is on: stop it";
            button(MICROPHONE, what, Button::Microphone, true, out, &mut bar);
        }
        button(INSPECT, "Inspect", Button::Inspect, true, out, &mut bar);
        button(MENU, "Menu", Button::Menu, true, out, &mut bar);
        toolbar.set_children(bar);
        out.push((AkId(TOOLBAR), toolbar));
        if self.tabs.len() > 1 {
            let (rects, _) = self.tab_rects();
            let mut list = Node::new(AkRole::TabList);
            let mut tabs = Vec::new();
            for (i, (rr, _)) in rects.iter().enumerate() {
                let mut t = Node::new(AkRole::Tab);
                t.set_label(self.tab_info(i).0);
                t.set_bounds(r(*rr));
                t.set_selected(i == self.active);
                t.add_action(Action::Click);
                tabs.push(AkId(TAB + i as u64));
                out.push((AkId(TAB + i as u64), t));
            }
            list.set_children(tabs);
            kids.push(AkId(TABS));
            out.push((AkId(TABS), list));
        }
        let asked = self.sheet.as_deref().zip(self.asking_parts());
        let mut asked_focus = None;
        if let Some((a, p)) = asked {
            let mut d = Node::new(AkRole::AlertDialog);
            let bad = a.bad.as_deref().unwrap_or("");
            d.set_label(format!("{} {} {bad}", a.title, a.text).trim());
            d.set_bounds(r(p.sheet));
            let mut inside = Vec::new();
            let mut add = |id: u64, n: Node, out: &mut Vec<(AkId, Node)>| {
                inside.push(AkId(id));
                out.push((AkId(id), n));
            };
            for (i, (at, (name, _))) in p.choices.iter().zip(&a.choices).enumerate() {
                let mut n = Node::new(AkRole::RadioButton);
                n.set_label(name.as_str());
                n.set_bounds(r(*at));
                n.set_toggled(if i == a.chosen {
                    Toggled::True
                } else {
                    Toggled::False
                });
                n.add_action(Action::Click);
                add(ASKED + 3 + i as u64, n, out);
            }
            if a.pin.is_some() {
                let mut n = Node::new(AkRole::PasswordInput);
                n.set_label("Passkey PIN");
                n.set_bounds(r(p.pin));
                add(ASKED + 2, n, out);
            }
            for (i, (at, name)) in [(p.yes, a.yes), (p.no, "Cancel")].into_iter().enumerate() {
                let mut n = Node::new(AkRole::Button);
                n.set_label(name);
                n.set_bounds(r(at));
                n.add_action(Action::Click);
                add(ASKED + i as u64, n, out);
            }
            d.set_children(inside);
            kids.push(AkId(ASKING));
            out.push((AkId(ASKING), d));
            asked_focus = Some(AkId(match a.button {
                Some(b) => ASKED + b as u64,
                None if a.pin.is_some() => ASKED + 2,
                None => ASKING,
            }));
        }
        if page.nodes.contains_key(&page.root) {
            kids.push(AkId(PAGE + page.root));
        }
        let mut status = Node::new(AkRole::Status);
        status.set_value(self.status_text());
        status.set_live(Live::Polite);
        status.set_bounds(AkRect::new(
            0.0,
            (self.height - super::STATUS_H) as f64,
            self.width as f64,
            self.height as f64,
        ));
        kids.push(AkId(STATUS));
        out.push((AkId(STATUS), status));
        window.set_children(kids);
        out.push((AkId(WINDOW), window));
        let bar = self.bar_focus.and_then(|b| match b {
            Button::Back => Some(BACK),
            Button::Forward => Some(FORWARD),
            Button::Reload => Some(RELOAD),
            Button::NewTab => Some(NEW_TAB),
            Button::Bookmark => Some(BOOKMARK),
            Button::Menu => Some(MENU),
            Button::Inspect => Some(INSPECT),
            Button::Microphone => Some(MICROPHONE),
            Button::Extension(_) => None,
        });
        let bar = bar.or(self.address.focused.then_some(ADDRESS)).map(AkId);
        bar.or(asked_focus)
    }

    /// F6 (Shift+F6 back): the keyboard goes from the page to the address
    /// field, to the toolbar's buttons and back to the page.
    pub(crate) fn next_region(&mut self, back: bool) {
        let region = if self.address.focused {
            1
        } else if self.bar_focus.is_some() {
            2
        } else {
            0
        };
        let to = if back {
            (region + 2) % 3
        } else {
            (region + 1) % 3
        };
        self.bar_focus = None;
        match to {
            1 => self.focus_address(),
            2 => {
                self.blur_address();
                self.bar_focus = self.bar_buttons().first().copied();
            }
            _ => self.blur_address(),
        }
    }

    /// The toolbar's buttons the keyboard goes through, in order.
    fn bar_buttons(&self) -> Vec<Button> {
        [
            Button::Back,
            Button::Forward,
            Button::Reload,
            Button::NewTab,
            Button::Bookmark,
            Button::Microphone,
            Button::Inspect,
            Button::Menu,
        ]
        .into_iter()
        .filter(|b| self.button_enabled(*b))
        .collect()
    }

    /// A key while a toolbar button has the keyboard: Tab and the arrows
    /// move along, Enter and Space press, Escape goes back to the page.
    pub(crate) fn bar_key(&mut self, key: &Key, mods: Mods) -> bool {
        let all = self.bar_buttons();
        let at = self
            .bar_focus
            .and_then(|b| all.iter().position(|x| *x == b));
        let Some(at) = at else {
            self.bar_focus = None;
            return false;
        };
        let step = |d: isize| all[(at as isize + d).rem_euclid(all.len() as isize) as usize];
        match key {
            Key::Tab if mods.shift => self.bar_focus = Some(step(-1)),
            Key::Tab | Key::Right => self.bar_focus = Some(step(1)),
            Key::Left => self.bar_focus = Some(step(-1)),
            Key::Enter | Key::Space => {
                let b = all[at];
                if b != Button::Menu {
                    self.bar_focus = None;
                }
                self.press(b);
            }
            Key::Escape => self.bar_focus = None,
            _ => return false,
        }
        true
    }

    fn remote_goes(&self, back: bool) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|r| if back { r.back } else { r.forward })
    }

    /// What the screen reader asked for.
    pub fn access_action(&mut self, req: ActionRequest) {
        let id = req.target_node.0;
        let value = match &req.data {
            Some(ActionData::Value(v)) => Some(v.to_string()),
            Some(ActionData::NumericValue(n)) => Some(n.to_string()),
            _ => None,
        };
        let what = match req.action {
            Action::Click => "click",
            Action::Focus => "focus",
            Action::SetValue => "value",
            Action::ScrollIntoView => "show",
            _ => return,
        };
        if id >= PAGE {
            let node = id - PAGE;
            if self.remote.is_some() {
                let arg = format!("{node} {what} {}", value.unwrap_or_default());
                self.remote_command(crate::room::command::ACCESS_DO, &arg);
            } else {
                self.access_do(node, what, value.as_deref().unwrap_or(""));
            }
            return;
        }
        match (id, what) {
            (BACK, "click") => self.press(Button::Back),
            (FORWARD, "click") => self.press(Button::Forward),
            (RELOAD, "click") => self.press(Button::Reload),
            (NEW_TAB, "click") => self.press(Button::NewTab),
            (BOOKMARK, "click") => self.press(Button::Bookmark),
            (MENU, "click") => self.press(Button::Menu),
            (INSPECT, "click") => self.press(Button::Inspect),
            (MICROPHONE, "click") => self.press(Button::Microphone),
            (ASKED, "click") => self.answer_asking(true),
            (i, "click") if i == ASKED + 1 => self.answer_asking(false),
            (i, "click") if (ASKED + 3..ASKED + 100).contains(&i) => {
                if let Some(a) = self.sheet.as_mut() {
                    let i = (i - ASKED - 3) as usize;
                    if i < a.choices.len() {
                        a.chosen = i;
                    }
                }
            }
            (ADDRESS, "focus") => self.focus_address(),
            (ADDRESS, "value") => {
                self.focus_address();
                self.address.set_text(value.as_deref().unwrap_or(""));
            }
            (i, "click") if (TAB..TAB + 1000).contains(&i) => {
                let i = (i - TAB) as usize;
                if i < self.tabs.len() {
                    self.select_tab(i);
                }
            }
            _ => {}
        }
    }

    /// Do on the page what the screen reader asked: `click`, `focus`,
    /// `value` or `show` the element `node`.
    pub(crate) fn access_do(&mut self, node: u64, what: &str, value: &str) {
        self.access_do_in(node, what, value, 0);
    }

    /// The same, for a page `depth` frames down: the part of a page in a
    /// frame has the frame's number in its own.
    fn access_do_in(&mut self, node: u64, what: &str, value: &str, depth: usize) {
        let shift = 36 + 6 * depth;
        let k = (node >> shift) & 63;
        if k > 0 && depth < 3 {
            let Some(frame) = self.frames.get(k as usize - 1).map(|f| f.node) else {
                return;
            };
            let inner = node - (k << shift);
            self.with_frame(frame, |a| a.access_do_in(inner, what, value, depth + 1));
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let doc = &page.styled.doc;
        let n = NodeId(node as usize);
        if node as usize >= doc.nodes.len() || doc.element(n).is_none() {
            return;
        }
        self.by_keys = true;
        match what {
            "click" => {
                if coggg_engine::forms::is_focusable(doc, n) {
                    self.focus_any(n);
                }
                self.click_node(n);
            }
            "focus" => self.focus_any(n),
            "value" => {
                if coggg_engine::forms::control_type(doc, n).is_some() {
                    self.focus_control(n);
                    if let Some(f) = self.control_focus.as_mut().filter(|f| f.node == n) {
                        f.field.set_text(value);
                    }
                    if let Some(p) = self.page.as_mut() {
                        coggg_engine::forms::set_value(&mut p.styled.doc, n, value);
                    }
                    self.script_event(n, "input", Default::default());
                    self.script_event(n, "change", Default::default());
                    self.page_changed(true);
                }
            }
            "show" => self.scroll_control_into_view(n),
            _ => {}
        }
    }
}

/// A page's parts, how far down it is scrolled, its zoom, and the caret
/// of its text field.
pub(crate) type PageParts = (AccessTree, (f32, f32), f32, Option<(u32, u32)>);

/// What a room sends of a page's parts.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessNews {
    pub root: u64,
    pub focus: Option<u64>,
    pub scroll: (f32, f32),
    pub zoom: f32,
    pub caret: Option<(u32, u32)>,
    pub changed: Vec<AccessNode>,
}

/// Where the content of the box of `node` is on the page.
fn find_box(layout: &coggg_engine::layout::LayoutTree, node: NodeId) -> Option<(f32, f32)> {
    let mut todo: Vec<&coggg_engine::layout::LayoutBox> = layout.root.iter().collect();
    while let Some(b) = todo.pop() {
        if b.node == Some(node) {
            return Some((b.dims.content.x, b.dims.content.y));
        }
        todo.extend(b.children.iter());
    }
    None
}

fn rect(b: (f32, f32, f32, f32)) -> AkRect {
    AkRect::new(
        b.0 as f64,
        b.1 as f64,
        (b.0 + b.2) as f64,
        (b.1 + b.3) as f64,
    )
}

/// A part of the page as AccessKit has it.
fn page_node(n: &AccessNode) -> Node {
    let role = match n.role {
        Role::Document => AkRole::Document,
        Role::Text => AkRole::Label,
        Role::Generic => AkRole::GenericContainer,
        Role::Paragraph => AkRole::Paragraph,
        Role::Heading => AkRole::Heading,
        Role::Link => AkRole::Link,
        Role::Button | Role::Summary => AkRole::Button,
        Role::CheckBox => AkRole::CheckBox,
        Role::Radio => AkRole::RadioButton,
        Role::Switch => AkRole::Switch,
        Role::TextInput => AkRole::TextInput,
        Role::MultilineTextInput => AkRole::MultilineTextInput,
        Role::SearchInput => AkRole::SearchInput,
        Role::NumberInput => AkRole::SpinButton,
        Role::ComboBox => AkRole::ComboBox,
        Role::ListBox => AkRole::ListBox,
        Role::Option => AkRole::ListBoxOption,
        Role::List => AkRole::List,
        Role::ListItem => AkRole::ListItem,
        Role::Image => AkRole::Image,
        Role::Table => AkRole::Table,
        Role::Row => AkRole::Row,
        Role::Cell => AkRole::Cell,
        Role::ColumnHeader => AkRole::ColumnHeader,
        Role::RowHeader => AkRole::RowHeader,
        Role::Caption => AkRole::Caption,
        Role::Navigation => AkRole::Navigation,
        Role::Main => AkRole::Main,
        Role::Banner => AkRole::Banner,
        Role::ContentInfo => AkRole::ContentInfo,
        Role::Complementary => AkRole::Complementary,
        Role::Region => AkRole::Region,
        Role::Form => AkRole::Form,
        Role::Search => AkRole::Search,
        Role::Dialog => AkRole::Dialog,
        Role::AlertDialog => AkRole::AlertDialog,
        Role::Alert => AkRole::Alert,
        Role::Status => AkRole::Status,
        Role::Log => AkRole::Log,
        Role::Group | Role::Details => AkRole::Group,
        Role::Separator => AkRole::Splitter,
        Role::Slider => AkRole::Slider,
        Role::ProgressBar => AkRole::ProgressIndicator,
        Role::Meter => AkRole::Meter,
        Role::Tab => AkRole::Tab,
        Role::TabList => AkRole::TabList,
        Role::TabPanel => AkRole::TabPanel,
        Role::Menu => AkRole::Menu,
        Role::MenuBar => AkRole::MenuBar,
        Role::MenuItem => AkRole::MenuItem,
        Role::Toolbar => AkRole::Toolbar,
        Role::Tooltip => AkRole::Tooltip,
        Role::Tree => AkRole::Tree,
        Role::TreeItem => AkRole::TreeItem,
        Role::Grid => AkRole::Grid,
        Role::Article => AkRole::Article,
        Role::Figure => AkRole::Figure,
        Role::Frame => AkRole::Iframe,
        Role::Video => AkRole::Video,
        Role::Audio => AkRole::Audio,
        Role::Label => AkRole::Label,
        Role::Legend => AkRole::Legend,
        Role::Code => AkRole::Code,
        Role::Blockquote => AkRole::Blockquote,
        Role::Note => AkRole::Note,
        Role::Timer => AkRole::Timer,
        Role::ColorWell => AkRole::ColorWell,
        Role::Canvas => AkRole::Canvas,
    };
    let mut node = Node::new(role);
    if !n.name.is_empty() {
        if matches!(n.role, Role::Text | Role::Label | Role::Legend) {
            node.set_value(n.name.as_str());
        } else {
            node.set_label(n.name.as_str());
        }
    }
    if let Some(v) = &n.value {
        node.set_value(v.as_str());
    }
    if !n.description.is_empty() {
        node.set_description(n.description.as_str());
    }
    if !n.placeholder.is_empty() {
        node.set_placeholder(n.placeholder.as_str());
    }
    if let Some(b) = n.bounds {
        node.set_bounds(rect(b));
    }
    node.set_children(
        n.children
            .iter()
            .map(|c| AkId(PAGE + c))
            .collect::<Vec<_>>(),
    );
    let s = n.states;
    if s & state::DISABLED != 0 {
        node.set_disabled();
    }
    if s & state::CHECKED != 0 || s & state::PRESSED != 0 {
        node.set_toggled(Toggled::True);
    } else if s & state::MIXED != 0 {
        node.set_toggled(Toggled::Mixed);
    } else if s & state::UNCHECKED != 0 {
        node.set_toggled(Toggled::False);
    }
    if s & state::EXPANDED != 0 {
        node.set_expanded(true);
    } else if s & state::COLLAPSED != 0 {
        node.set_expanded(false);
    }
    if s & state::SELECTED != 0 {
        node.set_selected(true);
    }
    if s & state::REQUIRED != 0 {
        node.set_required();
    }
    if s & state::INVALID != 0 {
        node.set_invalid(accesskit::Invalid::True);
    }
    if s & state::READONLY != 0 {
        node.set_read_only();
    }
    if s & state::MODAL != 0 {
        node.set_modal();
    }
    if s & state::BUSY != 0 {
        node.set_busy();
    }
    if s & state::FOCUSABLE != 0 {
        node.add_action(Action::Focus);
    }
    if s & state::CLICKABLE != 0 && s & state::DISABLED == 0 {
        node.add_action(Action::Click);
    }
    if matches!(
        n.role,
        Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::NumberInput
            | Role::Slider
    ) && s & (state::DISABLED | state::READONLY) == 0
    {
        node.add_action(Action::SetValue);
    }
    if n.role != Role::Text {
        node.add_action(Action::ScrollIntoView);
    }
    match n.live {
        2 => node.set_live(Live::Assertive),
        1 => node.set_live(Live::Polite),
        _ => {}
    }
    if n.level > 0 {
        node.set_level(n.level as usize);
    }
    if let Some(u) = &n.url {
        node.set_url(u.as_str());
    }
    if let Some((lo, hi, v)) = n.range {
        node.set_min_numeric_value(lo);
        node.set_max_numeric_value(hi);
        node.set_numeric_value(v);
    }
    node
}
