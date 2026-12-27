//! Pages and workers whose requests a service worker of their site may
//! answer instead of the network (3.3). Who those are and what they say is
//! the business of the program around ([`Guide`]); here is where requests
//! pass by.

use crate::framed::Framed;
use crate::net::Fetcher;
use crate::referrer::Policy;
use crate::scriptnet::{is_private_host, How, ScriptPart, ScriptResponse};
use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use url::Url;

/// A page or worker that makes requests.
pub struct Client {
    /// How service workers call it.
    pub id: String,
    pub url: Url,
    /// `window`, `worker` or `sharedworker`.
    pub kind: &'static str,
    /// In a frame.
    pub nested: bool,
    /// What its site's data is kept under.
    pub key: String,
    by: Mutex<Option<Arc<dyn Controller>>>,
    guide: Weak<dyn Guide>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Client({} {})", self.id, self.url)
    }
}

impl Client {
    fn by(&self) -> MutexGuard<'_, Option<Arc<dyn Controller>>> {
        self.by.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The service worker that answers for it.
    pub fn controller(&self) -> Option<Arc<dyn Controller>> {
        self.by().clone()
    }

    pub fn set_controller(&self, c: Option<Arc<dyn Controller>>) {
        let old = std::mem::replace(&mut *self.by(), c);
        drop(old);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(g) = self.guide.upgrade() {
            g.gone(self);
        }
    }
}

/// A request as a service worker sees it.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub how: How,
    /// Who asks, and who the page to be will be.
    pub client: String,
    pub resulting: String,
    pub reload: bool,
}

/// What a service worker makes of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// It leaves it to the network.
    Nothing,
    /// The reply was handed over, or that there is none.
    Something,
}

/// An active service worker.
pub trait Controller: Send + Sync {
    fn number(&self) -> u64;
    /// Ask it, and wait for its reply.
    fn answer(&self, wanted: Wanted, on: &mut dyn FnMut(ScriptPart) -> bool) -> Said;
}

/// Knows the service workers there are.
pub trait Guide: Send + Sync {
    /// The one that answers for pages at this address.
    fn controller(&self, key: &str, url: &Url) -> Option<Arc<dyn Controller>>;
    /// There is a new page or worker, and it goes again.
    fn arrived(&self, c: &Arc<Client>);
    fn gone(&self, c: &Client);
    /// Forget everything.
    fn clear(&self);
    fn any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}

impl std::fmt::Debug for dyn Guide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Guide")
    }
}

/// Whose requests they are: of a page in a frame, and with a service worker
/// that has a say.
#[derive(Clone, Debug, Default)]
pub struct Behalf {
    pub framed: Option<Arc<Framed>>,
    pub client: Option<Arc<Client>>,
    /// What servers may know of the page.
    pub policy: Policy,
    /// What the page may load (3.9).
    pub csp: Option<Arc<crate::csp::Csp>>,
}

/// Sites that nobody on the way can put words into the mouth of. Only they
/// have service workers.
pub fn trustworthy(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => {
            let local = |h: url::Host<&str>| match h {
                url::Host::Domain(d) => d == "localhost" || d.ends_with(".localhost"),
                url::Host::Ipv4(ip) => ip.is_loopback(),
                url::Host::Ipv6(ip) => ip.is_loopback(),
            };
            is_private_host(url) && url.host().is_some_and(local)
        }
        _ => false,
    }
}

/// A name that nobody can guess.
pub fn new_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 16];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let part = |a: usize, b: usize| &hex[a..b];
    [
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32),
    ]
    .join("-")
}

impl Fetcher {
    /// The same for somebody's requests.
    pub fn on_behalf(&self, b: &Behalf) -> Fetcher {
        let mut f = self.framed(b.framed.clone());
        f.client = b.client.clone();
        f.policy = b.policy;
        f.csp = b.csp.clone();
        f
    }

    pub fn frame(&self) -> Option<Arc<Framed>> {
        self.framed.clone()
    }

    pub fn client(&self) -> Option<&Arc<Client>> {
        self.client.as_ref()
    }

    pub fn of_client(&self, c: Option<Arc<Client>>) -> Fetcher {
        let mut f = self.clone();
        f.client = c;
        f
    }

    /// Have service workers from now on. The first guide stays.
    pub fn set_guide(&self, guide: Arc<dyn Guide>) {
        let _ = self.guide_cell().set(guide);
    }

    pub fn guide(&self) -> Option<Arc<dyn Guide>> {
        self.guide_cell().get().cloned()
    }

    /// What the page or worker at `url` is to service workers, if it may
    /// have to do with them at all.
    pub fn new_client(&self, id: String, url: &Url, kind: &'static str) -> Option<Arc<Client>> {
        let guide = self.guide()?;
        if !trustworthy(url) {
            return None;
        }
        let key = self.site_key(url)?;
        let c = Arc::new(Client {
            id,
            url: url.clone(),
            kind,
            nested: self.framed.is_some(),
            by: Mutex::new(guide.controller(&key, url)),
            key,
            guide: Arc::downgrade(&guide),
        });
        guide.arrived(&c);
        Some(c)
    }

    /// Who may answer a request for a new page at `url`.
    pub(crate) fn controller_of(&self, url: &Url) -> Option<Arc<dyn Controller>> {
        if !trustworthy(url) {
            return None;
        }
        self.guide()?.controller(&self.site_key(url)?, url)
    }

    /// The whole of a service worker's reply, or `None` if the network is to
    /// be asked.
    pub(crate) fn whole_answer(
        &self,
        by: &dyn Controller,
        wanted: Wanted,
        limit: u64,
    ) -> Option<Result<ScriptResponse, String>> {
        let (mut head, mut failed) = (None::<ScriptResponse>, None);
        let mut size = 0;
        let said = by.answer(wanted, &mut |part| {
            match part {
                ScriptPart::Head(r) => head = Some(r),
                ScriptPart::Body(b) => {
                    size += b.len() as u64;
                    if size > limit {
                        failed = Some(crate::NavError::TooLarge.to_string());
                        return false;
                    }
                    if let Some(h) = head.as_mut() {
                        h.body.extend(b);
                    }
                }
                ScriptPart::End => {}
                ScriptPart::Failed(e) => failed = Some(e),
            }
            true
        });
        match (said, failed, head) {
            (Said::Nothing, ..) => None,
            (_, None, Some(h)) => Some(Ok(h)),
            (_, e, _) => Some(Err(e.unwrap_or_else(|| "It gave no reply".into()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_may_have_service_workers() {
        let t = |s: &str| trustworthy(&Url::parse(s).unwrap());
        assert!(t("https://a.example/") && t("http://localhost:3000/") && t("http://127.0.0.1/"));
        assert!(!t("http://a.example/") && !t("http://192.168.1.4/") && !t("file:///x"));
        let (a, b) = (new_id(), new_id());
        assert!(a != b && a.len() == 36 && a.as_bytes()[14] == b'4');
    }
}
