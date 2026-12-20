//! Clipboard access for the text fields. Cognet touches the clipboard only on
//! an explicit Copy, Cut or Paste: selecting text never copies it, and
//! nothing reads the clipboard in the background. The window uses the
//! system clipboard ([`SystemClipboard`], opened on first use); tests and
//! headless runs use [`MemoryClipboard`].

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
