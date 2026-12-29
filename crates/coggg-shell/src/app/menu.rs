//! The main menu (the button at the right end of the toolbar) and the menus
//! of a right click (2.2). Both are a [`PopupMenu`]: a list of commands
//! drawn over the window and used with the mouse or the arrow keys.

use super::*;

/// Something a menu entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    NewTab,
    NewPrivateWindow,
    ReopenTab,
    CloseTab(usize),
    CloseOtherTabs(usize),
    Back,
    Forward,
    Reload,
    ToggleBookmark,
    /// One of CoGgg's own pages.
    Open(&'static str),
    OpenInTab(Url),
    CopyText(String),
    /// Copy, cut, paste or select all in whatever has the keyboard.
    Edit(&'static str),
    Find,
    Print,
    SavePdf,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    Inspect,
    InspectNode(NodeId),
    RestoreSession,
    /// An item of an extension: whose it is, and what it is told, as JSON.
    Extension(String, String),
    /// To what an extension asks.
    Answer(bool),
    /// An entry of a room's menu: the room, the menu, the entry.
    Room(u64, u64, u32),
    /// The same, and the entry is Paste: the room may read the clipboard.
    RoomPaste(u64, u64, u32),
    /// For the page of a frame, by its window.
    InFrame(u64, Box<Command>),
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// Empty for a separating line.
    pub label: String,
    pub keys: String,
    pub enabled: bool,
    pub command: Option<Command>,
}

pub struct PopupMenu {
    pub items: Vec<MenuItem>,
    pub rect: Rect,
    pub hover: Option<usize>,
}

const ITEM_H: f32 = 28.0;
const LINE_H: f32 = 9.0;
const PAD: f32 = 5.0;
const FONT: FontSpec = FontSpec {
    size: 13.5,
    bold: false,
    mono: false,
    serif: false,
    italic: false,
    ..FontSpec::PLAIN
};

fn item(label: &str, keys: &str, enabled: bool, command: Command) -> MenuItem {
    MenuItem {
        label: label.into(),
        keys: keys.into(),
        enabled,
        command: Some(command),
    }
}

fn line() -> MenuItem {
    MenuItem {
        label: String::new(),
        keys: String::new(),
        enabled: false,
        command: None,
    }
}

/// "Ctrl+T", or "Cmd+T" on a Mac.
fn key(k: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Cmd+{k}")
    } else {
        format!("Ctrl+{k}")
    }
}

impl PopupMenu {
    fn height_of(i: &MenuItem) -> f32 {
        if i.command.is_none() {
            LINE_H
        } else {
            ITEM_H
        }
    }

    /// Entry rectangles, in order.
    pub fn rows(&self) -> Vec<Rect> {
        let mut y = self.rect.y + PAD;
        self.items
            .iter()
            .map(|i| {
                let h = Self::height_of(i);
                let r = Rect::new(self.rect.x + PAD, y, self.rect.width - 2.0 * PAD, h);
                y += h;
                r
            })
            .collect()
    }

    pub fn is_question(&self) -> bool {
        let answer = |i: &MenuItem| matches!(i.command, Some(Command::Answer(_)));
        self.items.iter().any(answer)
    }

    fn at(&self, p: (f32, f32)) -> Option<usize> {
        self.rows()
            .iter()
            .position(|r| rect_contains(*r, p))
            .filter(|&i| self.items[i].enabled)
    }

    fn step(&mut self, forward: bool) {
        let n = self.items.len();
        let mut i = self.hover.unwrap_or(if forward { n - 1 } else { 0 });
        for _ in 0..n {
            i = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            if self.items[i].enabled {
                self.hover = Some(i);
                return;
            }
        }
    }
}

impl BrowserApp {
    /// Show a menu near `at`, moved to stay inside the window. `right`
    /// lines its right edge up with `at` (the toolbar's menu).
    fn show_menu(&mut self, items: Vec<MenuItem>, at: (f32, f32), right: bool) {
        if self.room_menu(&items, at) {
            return;
        }
        if let Some(w) = self.within.as_mut() {
            w.up.push(super::frames::Up::Menu(items, at));
            return;
        }
        self.suggestions = None;
        self.dropdown = None;
        let mut w: f32 = 180.0;
        for i in &items {
            let keys = if i.keys.is_empty() {
                0.0
            } else {
                self.fonts.width(&i.keys, &FONT) + 28.0
            };
            w = w.max(self.fonts.width(&i.label, &FONT) + keys + 2.0 * PAD + 24.0);
        }
        let w = w.min(self.width - 8.0);
        let h: f32 = items.iter().map(PopupMenu::height_of).sum::<f32>() + 2.0 * PAD;
        let x = if right { at.0 - w } else { at.0 };
        let rect = Rect::new(
            x.min(self.width - w - 4.0).max(4.0),
            at.1.min(self.height - h - 4.0).max(4.0),
            w,
            h,
        );
        self.menu = Some(PopupMenu {
            items,
            rect,
            hover: None,
        });
    }

    /// Something to say yes or no to, below the toolbar.
    pub(crate) fn show_question(&mut self, what: &str, points: &[String]) {
        let mut items = vec![item(what, "", false, Command::Answer(false))];
        let point = |p: &String| {
            item(
                &format!("  \u{2022} {p}"),
                "",
                false,
                Command::Answer(false),
            )
        };
        items.extend(points.iter().map(point));
        items.push(line());
        items.push(item("Allow", "", true, Command::Answer(true)));
        items.push(item("Don't allow", "Esc", true, Command::Answer(false)));
        let r = self.button_rect(Button::Inspect);
        self.show_menu(items, (r.x - 40.0, r.bottom() + 4.0), true);
    }

    /// A room's menu, drawn by the window.
    pub(crate) fn show_room_menu(&mut self, items: Vec<MenuItem>, at: (f32, f32)) {
        self.show_menu(items, at, false);
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn menu(&self) -> Option<&PopupMenu> {
        self.menu.as_ref()
    }

    /// The menu button: open the main menu, or close it.
    pub fn toggle_main_menu(&mut self) {
        if self.menu.take().is_some() {
            return;
        }
        let mac = cfg!(target_os = "macos");
        let mark = self.page.as_ref().is_some_and(bookmarkable);
        let zoom = format!("Reset zoom ({}%)", self.zoom_percent());
        let mut items = vec![
            item("New tab", &key("T"), true, Command::NewTab),
            item(
                "New private window",
                &key("Shift+N"),
                true,
                Command::NewPrivateWindow,
            ),
            item(
                "Reopen closed tab",
                &key("Shift+T"),
                !self.closed_tabs.is_empty(),
                Command::ReopenTab,
            ),
        ];
        if self.can_restore_session() {
            items.push(item(
                "Reopen last session's tabs",
                "",
                true,
                Command::RestoreSession,
            ));
        }
        items.extend([
            line(),
            item(
                if self.is_bookmarked() {
                    "Remove bookmark"
                } else {
                    "Bookmark this page"
                },
                &key("D"),
                mark,
                Command::ToggleBookmark,
            ),
            item(
                "Bookmarks",
                &key("Shift+B"),
                true,
                Command::Open("coggg://bookmarks"),
            ),
            item(
                "History",
                if mac { "Cmd+Y" } else { "Ctrl+H" },
                true,
                Command::Open("coggg://history"),
            ),
            item(
                "Downloads",
                &key("Shift+J"),
                true,
                Command::Open("coggg://downloads"),
            ),
            line(),
            item(
                "Find in page",
                &key("F"),
                self.page.is_some(),
                Command::Find,
            ),
            item("Print…", &key("P"), self.page.is_some(), Command::Print),
            item(
                "Save as PDF…",
                &key("Shift+P"),
                self.page.is_some(),
                Command::SavePdf,
            ),
            item("Zoom in", &key("Plus"), true, Command::ZoomIn),
            item("Zoom out", &key("Minus"), true, Command::ZoomOut),
            item(
                &zoom,
                &key("0"),
                self.zoom_percent() != 100,
                Command::ZoomReset,
            ),
            item("Full screen", "F11", true, Command::Fullscreen),
            line(),
            item(
                if self.inspect {
                    "Stop inspecting"
                } else {
                    "Inspect this page"
                },
                "F12",
                true,
                Command::Inspect,
            ),
            item(
                "Settings",
                &key("Comma"),
                true,
                Command::Open("coggg://settings"),
            ),
            item("Extensions", "", true, Command::Open("coggg://extensions")),
            item(
                "Keyboard shortcuts",
                "",
                true,
                Command::Open("coggg://help"),
            ),
            item(
                "Check for updates",
                "",
                true,
                Command::Open("coggg://update"),
            ),
            line(),
            item("Quit CoGgg", &key("Q"), true, Command::Quit),
        ]);
        let r = self.button_rect(Button::Menu);
        self.show_menu(items, (r.right(), r.bottom() + 4.0), true);
    }

    /// A right click: a menu for what is under the mouse.
    pub fn context_menu(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.menu = None;
        self.page_press = None;
        if self.remote.is_some() {
            // The room's menu has the extensions' newest entries.
            self.tell_rooms_extensions_if(true);
        }
        if self.tab_hit((x, y)).is_none() && self.remote_mouse(crate::room::mouse::RIGHT, x, y) {
            return;
        }
        if self.guest_mouse(crate::room::mouse::RIGHT, x, y) {
            return;
        }
        if let Some(TabHit::Tab(i) | TabHit::Close(i)) = self.tab_hit((x, y)) {
            let items = vec![
                item("New tab", &key("T"), true, Command::NewTab),
                item("Close tab", "", true, Command::CloseTab(i)),
                item(
                    "Close other tabs",
                    "",
                    self.tabs.len() > 1,
                    Command::CloseOtherTabs(i),
                ),
            ];
            return self.show_menu(items, (x, y), false);
        }
        if self.over_address((x, y)) {
            if !self.address.focused {
                self.focus_address();
            }
            return self.show_edit_menu((x, y), false);
        }
        if self.find.is_some() && self.find_bar_rect().contains(x, y) {
            if self.focused_field() != Some(Field::Find) {
                self.open_find();
            }
            return self.show_edit_menu((x, y), false);
        }
        if !self.page_rect().contains(x, y) || self.page.is_none() {
            return;
        }
        self.blur_address();
        if let Some(n) = self.frame_at((x, y)) {
            self.focus_frame(Some(n));
            self.with_frame(n, |app| app.context_menu(x, y));
            return;
        }
        let node = self.hit((x, y));
        if let Some(n) = node.filter(|_| !self.inspect) {
            if self.other_button(n, 2, "contextmenu") || self.page.is_none() {
                return;
            }
            if let Some(host) = self.edited_at(n) {
                // The caret goes there, unless something is marked.
                if self.edited() != Some(host) || !self.has_field_selection() {
                    self.focus_pressed(Some(n));
                    self.mark_at((x, y), super::editing::How::Put, Some(host));
                }
                return self.show_edit_menu((x, y), false);
            }
            if let Some(password) = self.focus_text_control_at(n) {
                return self.show_edit_menu((x, y), password);
            }
        }
        let page = self.page.as_ref().expect("checked above");
        let link = node.and_then(|n| page.link_target(n)).and_then(Result::ok);
        let image = node.and_then(|n| {
            let doc = &page.styled.doc;
            doc.element(n).filter(|e| e.tag == "img")?;
            url::Url::parse(page.images.get(n)?.url.as_deref()?).ok()
        });
        let mut items = Vec::new();
        if let Some(u) = link {
            items.push(item(
                "Open link in new tab",
                "",
                true,
                Command::OpenInTab(u.clone()),
            ));
            items.push(item(
                "Copy link address",
                "",
                true,
                Command::CopyText(u.to_string()),
            ));
            items.push(line());
        }
        if let Some(u) = image {
            items.push(item(
                "Open image in new tab",
                "",
                true,
                Command::OpenInTab(u.clone()),
            ));
            items.push(item(
                "Copy image address",
                "",
                true,
                Command::CopyText(u.to_string()),
            ));
            items.push(line());
        }
        if self.page_selection_text().is_some() {
            items.push(item("Copy", &key("C"), true, Command::Edit("c")));
            items.push(line());
        }
        if items.is_empty() {
            items.push(item(
                "Back",
                "",
                self.nav.history.can_go_back(),
                Command::Back,
            ));
            items.push(item(
                "Forward",
                "",
                self.nav.history.can_go_forward(),
                Command::Forward,
            ));
            items.push(item("Reload", &key("R"), true, Command::Reload));
            items.push(line());
            items.push(item("Select all", &key("A"), true, Command::Edit("a")));
            items.push(line());
        }
        let more = self.extension_menu(node);
        if !more.is_empty() {
            items.extend(more);
            items.push(line());
        }
        if let Some(n) = node.filter(|_| self.within.is_none()) {
            items.push(item("Inspect element", "", true, Command::InspectNode(n)));
        }
        while items.last().is_some_and(|i| i.command.is_none()) {
            items.pop();
        }
        if !items.is_empty() {
            self.show_menu(items, (x, y), false);
        }
    }

    fn show_edit_menu(&mut self, at: (f32, f32), password: bool) {
        let selected = self.has_field_selection();
        let items = vec![
            item("Cut", &key("X"), selected && !password, Command::Edit("x")),
            item("Copy", &key("C"), selected && !password, Command::Edit("c")),
            item("Paste", &key("V"), true, Command::Edit("v")),
            line(),
            item("Select all", &key("A"), true, Command::Edit("a")),
        ];
        self.show_menu(items, at, false);
    }

    /// Do what a menu entry says.
    pub fn run_command(&mut self, c: Command) {
        match c {
            Command::Room(room, menu, item) => {
                if let Some(rooms) = &self.rooms {
                    rooms.send(room, &crate::room::ToRoom::Picked { menu, item });
                }
            }
            Command::RoomPaste(room, menu, item) => {
                if let Some(rooms) = &self.rooms {
                    rooms.paste_allowed(room);
                    rooms.send(room, &crate::room::ToRoom::Picked { menu, item });
                }
            }
            Command::InFrame(window, c) => {
                self.in_window(window, |app| app.run_command(*c));
            }
            Command::NewTab => self.open_new_tab(),
            Command::NewPrivateWindow => {
                self.host_commands.push(HostCommand::NewPrivateWindow);
            }
            Command::ReopenTab => self.reopen_closed_tab(),
            Command::CloseTab(i) => self.close_tab(i),
            Command::CloseOtherTabs(i) => {
                self.select_tab(i);
                while self.tabs.len() > self.active + 1 {
                    self.close_tab(self.tabs.len() - 1);
                }
                while self.active > 0 {
                    self.close_tab(0);
                }
            }
            Command::Extension(id, info) => self.extension_item(&id, &info),
            Command::Back => self.press(Button::Back),
            Command::Forward => self.press(Button::Forward),
            Command::Reload => self.press(Button::Reload),
            Command::ToggleBookmark => self.toggle_bookmark(),
            Command::Open(a) => self.open_internal(a),
            Command::OpenInTab(u) => self.open_in_background(u),
            Command::CopyText(t) => {
                self.clipboard.set_text(&t);
                self.status_message = Some("Copied".into());
            }
            Command::Edit(k) => self.key(
                Key::Char(k.into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            ),
            Command::Find => self.open_find(),
            Command::Print => self.print_page(false),
            Command::SavePdf => self.print_page(true),
            Command::ZoomIn => self.zoom_step(1),
            Command::ZoomOut => self.zoom_step(-1),
            Command::ZoomReset => self.set_zoom_percent(100),
            Command::Fullscreen => self.toggle_fullscreen(),
            Command::Inspect => self.press(Button::Inspect),
            Command::InspectNode(n) => {
                if !self.inspect {
                    self.set_inspect(true);
                }
                self.rendering();
                self.select(Some(n));
            }
            Command::RestoreSession => self.restore_last_session(),
            Command::Answer(yes) => self.answer_extension(yes),
            Command::Quit => self.quit_requested = true,
        }
    }

    pub(crate) fn menu_hover(&mut self, x: f32, y: f32) {
        if let Some(m) = self.menu.as_mut() {
            m.hover = m.at((x, y));
        }
    }

    /// A press while a menu is open: run the entry, or just close the menu.
    /// Returns false when no menu was open.
    pub(crate) fn menu_press(&mut self, x: f32, y: f32) -> bool {
        let Some(m) = self.menu.take() else {
            return false;
        };
        if let Some(c) = m.at((x, y)).and_then(|i| m.items[i].command.clone()) {
            self.run_command(c);
        } else if m.rect.contains(x, y) {
            // A line or a grey entry: nothing happens.
            self.menu = Some(m);
        }
        true
    }

    /// Returns false when no menu is open.
    pub(crate) fn menu_key(&mut self, key: &Key) -> bool {
        let Some(m) = self.menu.as_mut() else {
            return false;
        };
        match key {
            Key::Down => m.step(true),
            Key::Up => m.step(false),
            Key::Enter | Key::Space => {
                let c = m.hover.and_then(|i| m.items[i].command.clone());
                if let Some(c) = c {
                    self.menu = None;
                    self.run_command(c);
                }
            }
            _ => self.menu = None,
        }
        true
    }

    pub(crate) fn draw_menu(&self, canvas: &mut Canvas) {
        let Some(m) = &self.menu else { return };
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        draw_popup(canvas, m.rect, all);
        for (i, (it, r)) in m.items.iter().zip(m.rows()).enumerate() {
            if it.command.is_none() {
                canvas.fill_rect(
                    Rect::new(r.x + 6.0, r.y + LINE_H / 2.0, r.width - 12.0, 1.0),
                    theme::c(theme::POPUP_EDGE),
                    all,
                );
                continue;
            }
            let hover = m.hover == Some(i);
            if hover {
                theme::glow(canvas, r, 8.0, all);
            }
            let color = match (it.enabled, hover) {
                (false, _) => theme::c(theme::INK_OFF),
                (_, true) => rgb(0xffffff),
                _ => theme::c(theme::INK),
            };
            let base = r.y + 19.0;
            canvas.draw_text(&self.fonts, &it.label, r.x + 10.0, base, FONT, color, r);
            if !it.keys.is_empty() {
                let w = self.fonts.width(&it.keys, &FONT);
                let c = if hover {
                    color
                } else {
                    theme::c(theme::INK_FAINT)
                };
                canvas.draw_text(
                    &self.fonts,
                    &it.keys,
                    r.right() - 10.0 - w,
                    base,
                    FONT,
                    c,
                    r,
                );
            }
        }
    }
}

/// A dark glassy box with a soft shadow for menus and suggestions.
pub(crate) fn draw_popup(canvas: &mut Canvas, r: Rect, clip: Rect) {
    canvas.draw_shadow(
        Rect::new(r.x, r.y + 3.0, r.width, r.height),
        [12.0; 4],
        18.0,
        rgba(0x000000, 110),
        false,
        r,
        [12.0; 4],
        clip,
    );
    canvas.rounded_rect(
        r,
        12.0,
        theme::c(theme::POPUP),
        Some(theme::c(theme::POPUP_EDGE)),
    );
}
