//! What a `<video>` or an `<audio>` shows (3.6). Whoever plays it writes
//! here; layout and painting read it.

use crate::image::Live;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    /// Its number with whoever plays it.
    pub number: u64,
    /// Where its pictures come, one after the other.
    pub screen: Live,
    /// The size of its pictures, once that is known. Those on the screen may
    /// be smaller, as large as they are shown.
    pub size: Option<(u32, u32)>,
    /// It has begun: its poster isn't shown any more.
    pub begun: bool,
    /// A script draws its pictures, which it wants as they are.
    pub whole: bool,
    /// Scripts may read its pictures: they are the page's own.
    pub clean: bool,
    /// The captions for now, line by line.
    pub words: String,
    pub state: State,
}

/// What its controls show.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Where it is, in seconds.
    pub time: f64,
    /// `None` while it isn't known; infinite for a radio station.
    pub duration: Option<f64>,
    pub paused: bool,
    pub ended: bool,
    /// It should go on, and waits for more to come.
    pub waits: bool,
    pub failed: bool,
    /// Why it failed, in words.
    pub why: String,
    pub muted: bool,
    pub volume: f64,
    /// It has sound.
    pub sound: bool,
    /// The parts that are loaded, in seconds.
    pub buffered: Vec<(f64, f64)>,
}

impl Default for State {
    fn default() -> State {
        State {
            time: 0.0,
            duration: None,
            paused: true,
            ended: false,
            waits: false,
            failed: false,
            why: String::new(),
            muted: false,
            volume: 1.0,
            sound: true,
            buffered: Vec::new(),
        }
    }
}

/// How large an `<audio>` with controls is.
pub const SOUND_SIZE: (f32, f32) = (300.0, 54.0);
