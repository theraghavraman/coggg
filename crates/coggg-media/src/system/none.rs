//! Where CoGgg doesn't know the system's decoders yet.

use super::{Microphone, Pictures, Sounds, Speaker};
use crate::film::{Codec, Track};

const NOT_YET: &str = "CoGgg can't play this on this system yet";

pub fn can(_: Codec, _: &[u8]) -> bool {
    false
}

pub fn pictures(_: &Track) -> Result<Box<dyn Pictures>, String> {
    Err(NOT_YET.into())
}

pub fn sounds(_: &Track) -> Result<Box<dyn Sounds>, String> {
    Err(NOT_YET.into())
}

pub fn speaker(_: u32, _: u16) -> Result<Box<dyn Speaker>, String> {
    Err(NOT_YET.into())
}

pub fn microphone() -> Result<Box<dyn Microphone>, String> {
    Err("CoGgg can't use the microphone on this system yet".into())
}
