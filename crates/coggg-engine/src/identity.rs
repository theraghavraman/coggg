//! Who CoGgg says it is. Servers and scripts are told the same (3.9).

/// `Mozilla/5.0`, the system and the program: the form that sites have
/// expected of every browser for decades. It names no other browser.
pub const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (",
    system!(),
    ") CoGgg/",
    env!("CARGO_PKG_VERSION")
);

/// `navigator.platform`.
pub const PLATFORM: &str = if cfg!(target_os = "macos") {
    "MacIntel"
} else if cfg!(windows) {
    "Win32"
} else {
    "Linux x86_64"
};
