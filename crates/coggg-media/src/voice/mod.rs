//! Voices in calls (5.1): what stands between a microphone, the network and
//! whoever listens. All of it is worked out here, at 48 kHz; it knows nothing
//! of pages, sockets or microphones.
//!
//! * [`pipe`]: sound on its way from one maker to any number of listeners.
//! * [`echo`]: takes what the loudspeaker plays out of what the microphone
//!   hears.
//! * [`clean`]: takes out noise and what is left of the echo, and brings a
//!   voice to a usual loudness.
//! * [`pack`]: packs voices to be sent.
//! * [`jitter`]: packets that come late, twice, in the wrong order or never
//!   become an even stream again.

pub mod clean;
pub mod echo;
pub mod jitter;
pub mod pack;
pub mod pipe;

#[cfg(test)]
mod tests;

/// Moments a second, everywhere here.
pub const RATE: usize = 48_000;
/// Moments in ten thousandths of a second: the usual piece.
pub const TEN: usize = RATE / 100;

/// Blocks of another length than those that come.
#[derive(Default)]
pub struct Reblock(Vec<f32>);

impl Reblock {
    pub fn put(&mut self, v: &[f32]) {
        self.0.extend(v);
    }

    pub fn take<const N: usize>(&mut self) -> Option<[f32; N]> {
        let b = *self.0.first_chunk::<N>()?;
        self.0.drain(..N);
        Some(b)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
