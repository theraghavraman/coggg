//! Clipboard access for the text fields. CoGgg touches the clipboard only on
//! an explicit Copy, Cut or Paste: selecting text never copies it, and
//! nothing reads the clipboard in the background. The window uses the
//! system clipboard ([`SystemClipboard`], opened on first use); tests and
//! headless runs use [`MemoryClipboard`].

use std::cell::RefCell;
use std::rc::Rc;

pub trait Clipboard {
    /// Text on the clipboard, if any.
    fn get_text(&mut self) -> Option<String>;
    /// Put text on the clipboard. Returns false if that failed.
    fn set_text(&mut self, text: &str) -> bool;
    /// What is on the clipboard as HTML, if it is there in that form too.
    fn get_html(&mut self) -> Option<String> {
        None
    }
    /// Put HTML on the clipboard, and its text for what takes only that.
    fn set_html(&mut self, _html: &str, text: &str) -> bool {
        self.set_text(text)
    }
}

/// A clipboard that lives only in this process.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    pub text: Option<String>,
    pub html: Option<String>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.text.clone()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.text = Some(text.to_string());
        self.html = None;
        true
    }
    fn get_html(&mut self) -> Option<String> {
        self.html.clone()
    }
    fn set_html(&mut self, html: &str, text: &str) -> bool {
        self.set_text(text);
        self.html = Some(html.to_string());
        true
    }
}

/// One clipboard for the page and the pages in its frames.
#[derive(Clone)]
pub struct SharedClipboard(pub Rc<RefCell<Box<dyn Clipboard>>>);

impl Default for SharedClipboard {
    fn default() -> Self {
        SharedClipboard::new(Box::new(MemoryClipboard::default()))
    }
}

impl SharedClipboard {
    pub fn new(c: Box<dyn Clipboard>) -> SharedClipboard {
        SharedClipboard(Rc::new(RefCell::new(c)))
    }
}

impl Clipboard for SharedClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.0.borrow_mut().get_text()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.0.borrow_mut().set_text(text)
    }
    fn get_html(&mut self) -> Option<String> {
        self.0.borrow_mut().get_html()
    }
    fn set_html(&mut self, html: &str, text: &str) -> bool {
        self.0.borrow_mut().set_html(html, text)
    }
}

/// The operating system's clipboard (the macOS pasteboard, the Windows
/// clipboard, or the X11/Wayland CLIPBOARD selection), via `arboard`.
#[derive(Default)]
pub struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
}

impl SystemClipboard {
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.inner.is_none() {
            self.inner = arboard::Clipboard::new().ok();
        }
        self.inner.as_mut()
    }
}

impl Clipboard for SystemClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.open()?.get_text().ok()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.open()
            .map(|c| c.set_text(text.to_string()).is_ok())
            .unwrap_or(false)
    }
    fn get_html(&mut self) -> Option<String> {
        self.open()?.get().html().ok()
    }
    fn set_html(&mut self, html: &str, text: &str) -> bool {
        self.open()
            .map(|c| c.set_html(html, Some(text)).is_ok())
            .unwrap_or(false)
    }
}
