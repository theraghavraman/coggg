//! Choosing files to upload (3.8). A click on a file input, or
//! `showPicker()`, asks the window for the system's dialog; in a room the
//! window opens it only for the room in front, and only just after the user
//! clicked or typed there. The window keeps where the chosen files are (see
//! `coggg_browser::uploads`); the page gets their names, sizes and numbers.

use super::room_mode::RoomOut;
use super::*;
use coggg_engine::forms::PickedFile;
use std::path::PathBuf;

/// What a file input asks of the system's dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub multiple: bool,
    /// A folder, with all the files in it (`webkitdirectory`).
    pub folder: bool,
    /// The endings it takes (from `accept`); empty: any.
    pub endings: Vec<String>,
}

/// The chosen files as they go to a room, a line each.
pub fn wire(files: &[PickedFile]) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    files
        .iter()
        .map(|f| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                f.token,
                f.size,
                f.modified,
                clean(&f.mime),
                clean(&f.name),
                clean(&f.relative)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn unwire(text: &str) -> Vec<PickedFile> {
    text.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('\t').collect();
            let [token, size, modified, mime, name, relative] = p[..] else {
                return None;
            };
            Some(PickedFile {
                token: token.parse().ok()?,
                size: size.parse().ok()?,
                modified: modified.parse().ok()?,
                mime: mime.into(),
                name: name.into(),
                relative: relative.into(),
            })
        })
        .collect()
}

/// The files of a chosen folder, with their paths from the folder itself:
/// at most 10,000.
pub fn folder_files(folder: &std::path::Path) -> Vec<(PathBuf, String)> {
    let top = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut todo = vec![(folder.to_path_buf(), top)];
    while let Some((dir, rel)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            // Links aren't followed, so the walk stays inside the folder.
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                todo.push((path, format!("{rel}/{name}")));
            } else if kind.is_file() {
                out.push((path, format!("{rel}/{name}")));
                if out.len() >= 10_000 {
                    return out;
                }
            }
        }
    }
    out
}

impl BrowserApp {
    /// A click on a file input (or its label, or `showPicker()`): ask for
    /// the system's dialog.
    pub(crate) fn choose_files(&mut self, node: NodeId) {
        let Some(doc) = self.page.as_ref().map(|p| &p.styled.doc) else {
            return;
        };
        let Some(el) = doc.element(node) else { return };
        if el.attr("disabled").is_some() {
            return;
        }
        let wanted = Wanted {
            multiple: el.attr("multiple").is_some(),
            folder: el.attr("webkitdirectory").is_some(),
            endings: coggg_browser::uploads::endings(el.attr("accept").unwrap_or("")),
        };
        self.picking = Some(node);
        if self.room.is_some() {
            self.room_out(RoomOut::Order {
                what: crate::room::order::PICK_FILES,
                arg: format!(
                    "{}\t{}\t{}",
                    wanted.multiple as u8,
                    wanted.folder as u8,
                    wanted.endings.join(",")
                ),
            });
        } else {
            self.host_commands.push(HostCommand::PickFiles(wanted));
        }
    }

    /// In the window: a room asks for the dialog. Only the room in front
    /// may, once for each click or key there.
    pub(crate) fn room_wants_files(&mut self, room: u64, arg: &str) {
        if self.remote.as_ref().map(|r| r.room) != Some(room) {
            return;
        }
        let fresh = self
            .room_input_at
            .take()
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5));
        if !fresh {
            return;
        }
        let mut p = arg.split('\t');
        let mut flag = || p.next() == Some("1");
        let (multiple, folder) = (flag(), flag());
        let endings = arg
            .split('\t')
            .nth(2)
            .unwrap_or("")
            .split(',')
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(str::to_string)
            .collect();
        self.host_commands.push(HostCommand::PickFiles(Wanted {
            multiple,
            folder,
            endings,
        }));
    }

    /// The dialog closed: `paths` are what the user chose (none: they
    /// cancelled), with the path from a chosen folder.
    pub fn files_chosen(&mut self, paths: Vec<(PathBuf, String)>) {
        if let (Some(rooms), Some(r)) = (&self.rooms, &self.remote) {
            let site = rooms
                .with_room(r.room, |r| r.site.clone())
                .unwrap_or_default();
            let files = self.fetcher.add_picks(paths, &site);
            self.remote_command(crate::room::command::FILES, &wire(&files));
            return;
        }
        let files = self.fetcher.add_picks(paths, "");
        self.files_came(files);
    }

    /// The files for the input that asked: it shows them, and its page hears
    /// `input` and `change`, or `cancel` when none were chosen.
    pub fn files_came(&mut self, files: Vec<PickedFile>) {
        let Some(node) = self.picking.take() else {
            return;
        };
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if files.is_empty() {
            self.script_event(node, "cancel", coggg_script::EventInit::default());
            return;
        }
        page.styled.doc.picked.insert(node, files);
        self.page_changed(true);
        self.script_event(node, "input", coggg_script::EventInit::default());
        self.script_event(node, "change", coggg_script::EventInit::default());
    }

    /// Files dropped on the window: on a file input they are its files;
    /// elsewhere the page hears `dragenter`, `dragover` and, if it takes
    /// them, `drop`, with `dataTransfer.files`. False if the page didn't
    /// take them: the window then opens the first.
    pub fn files_dropped(&mut self, paths: Vec<PathBuf>) -> bool {
        if paths.is_empty() {
            return false;
        }
        let paths: Vec<(PathBuf, String)> = paths.into_iter().map(|p| (p, String::new())).collect();
        if let (Some(rooms), Some(r)) = (&self.rooms, &self.remote) {
            let top = self.chrome_height();
            let (x, y) = self.mouse;
            let (w, h, _) = self.room_size();
            if x < 0.0 || x >= w || y < top || y >= top + h {
                return false;
            }
            let site = rooms
                .with_room(r.room, |r| r.site.clone())
                .unwrap_or_default();
            let files = self.fetcher.add_picks(paths, &site);
            let arg = format!("{x} {}\n{}", y - top, wire(&files));
            self.remote_command(crate::room::command::DROPPED, &arg);
            return true;
        }
        let files = self.fetcher.add_picks(paths, "");
        self.drop_files(files)
    }

    /// Files dropped where the mouse is: on a file input, or for the page.
    pub(crate) fn drop_files(&mut self, files: Vec<PickedFile>) -> bool {
        let Some(node) = self.hit(self.mouse) else {
            return false;
        };
        let Some(doc) = self.page.as_ref().map(|p| &p.styled.doc) else {
            return false;
        };
        let is_file = |n: NodeId| {
            doc.element(n).is_some_and(|e| {
                e.tag == "input"
                    && e.attr("type")
                        .is_some_and(|t| t.eq_ignore_ascii_case("file"))
                    && e.attr("disabled").is_none()
            })
        };
        let input = std::iter::successors(Some(node), |&n| doc.parent(n)).find(|&n| is_file(n));
        if let Some(input) = input {
            let several = doc
                .element(input)
                .is_some_and(|e| e.attr("multiple").is_some());
            let take = if several { files.len() } else { 1 };
            self.picking = Some(input);
            self.files_came(files.into_iter().take(take).collect());
            return true;
        }
        let element = std::iter::successors(Some(node), |&n| doc.parent(n))
            .find(|&n| doc.element(n).is_some());
        let Some(element) = element else {
            return false;
        };
        let r = self.page_rect();
        let (x, y) = (
            (self.mouse.0 - r.x) / self.zoom,
            (self.mouse.1 - r.y) / self.zoom,
        );
        let list: Vec<String> = files
            .iter()
            .map(|f| {
                format!(
                    "[{},{},{},{},{},{}]",
                    f.token,
                    js_string(&f.name),
                    f.size,
                    js_string(&f.mime),
                    f.modified,
                    js_string(&f.relative)
                )
            })
            .collect();
        let call = format!(
            "__coggg_drop({}, {x}, {y}, [{}])",
            element.0,
            list.join(",")
        );
        self.eval_script(&call) == "true"
    }

    /// Which file input waits for files, for tests.
    pub fn picking(&self) -> Option<NodeId> {
        self.picking
    }
}

/// A text as JavaScript writes it.
fn js_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_files_go_to_a_room_and_back() {
        let f = PickedFile {
            token: 7,
            name: "a\tb.txt".into(),
            size: 3,
            mime: "text/plain".into(),
            modified: 9,
            relative: String::new(),
        };
        let back = unwire(&wire(std::slice::from_ref(&f)));
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].name, "a b.txt");
        assert_eq!((back[0].token, back[0].size), (7, 3));
    }
}
