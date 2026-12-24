//! Which site an address belongs to. Besides those of the web, each
//! extension is one.

use crate::extensions::SCHEME;
use url::{Host, Origin, Url};

pub trait Place {
    fn site(&self) -> Origin;
    /// As scripts see it.
    fn site_text(&self) -> String;
}

impl Place for Url {
    fn site(&self) -> Origin {
        match self.host_str() {
            Some(h) if self.scheme() == SCHEME => {
                Origin::Tuple(SCHEME.into(), Host::Domain(h.to_string()), 0)
            }
            _ => self.origin(),
        }
    }

    fn site_text(&self) -> String {
        match self.host_str() {
            Some(h) if self.scheme() == SCHEME => format!("{SCHEME}://{h}"),
            _ => self.origin().ascii_serialization(),
        }
    }
}
