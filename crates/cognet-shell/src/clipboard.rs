//! Clipboard access for the text fields. Cognet touches the clipboard only on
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
}

/// A clipboard that lives only in this process.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    pub text: Option<String>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.text.clone()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.text = Some(text.to_string());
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
}
