//! What a page's scripts have done beside them (3.2): WebSockets.

use super::*;
use crate::mail::{Letter, Mailbox};
use cognet_browser::socket::{SocketCall, SocketOrder, SocketPart};
use cognet_script::{Ask, Datum};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

/// Most connections one page keeps open.
const MAX_SOCKETS: usize = 200;

/// A thread of the page shown, by its number.
pub(crate) enum Beside {
    Socket(Sender<SocketOrder>),
}

/// All that runs beside a page. Dropping it ends it.
pub(crate) type AllBeside = HashMap<u64, Beside>;

impl BrowserApp {
    /// Where threads leave word for the pages; the window gives it a way to
    /// wake it up.
    pub fn mail(&self) -> &Arc<Mailbox> {
        &self.mail
    }

    /// Whether anything runs beside the page shown.
    pub fn has_beside(&self) -> bool {
        !self.beside.is_empty()
    }

    /// Do what the page's scripts asked for.
    pub(crate) fn take_asks(&mut self, asks: Vec<Ask>) {
        for a in asks {
            match a.kind.as_str() {
                "socket" => self.open_socket(a),
                "socket-send" => {
                    let Some(Beside::Socket(s)) = self.beside.get(&a.id) else {
                        continue;
                    };
                    let _ = match a.values.into_iter().next() {
                        Some(Datum::Text(t)) => s.send(SocketOrder::Text(t)),
                        Some(Datum::Bytes(b)) => s.send(SocketOrder::Binary(b)),
                        _ => continue,
                    };
                }
                "socket-close" => {
                    if let Some(Beside::Socket(s)) = self.beside.get(&a.id) {
                        let why = match a.values.as_slice() {
                            [Datum::Number(code), reason] => {
                                Some((*code as u16, reason.text().to_string()))
                            }
                            _ => None,
                        };
                        let _ = s.send(SocketOrder::Close(why));
                    }
                }
                _ => {}
            }
        }
    }

    fn open_socket(&mut self, a: Ask) {
        let (Some(page), [url, protocols]) = (self.page.as_ref(), a.values.as_slice()) else {
            return;
        };
        let (page_url, page, id) = (page.url.clone(), self.page_generation, a.id);
        let mail = self.mail.clone();
        let closed = |why: &str| Letter {
            page,
            id,
            kind: "closed",
            values: vec![
                Datum::Number(1006.0),
                "".into(),
                Datum::Flag(false),
                why.into(),
            ],
        };
        let open = |b: &&Beside| matches!(b, Beside::Socket(_));
        if self.beside.values().filter(open).count() >= MAX_SOCKETS {
            return mail.put(closed("the page has too many of them open"));
        }
        let call = SocketCall {
            url: url.text().to_string(),
            protocols: protocols
                .text()
                .lines()
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect(),
        };
        let (tell, orders) = channel();
        self.beside.insert(id, Beside::Socket(tell));
        let fetcher = self.fetcher.clone();
        // Until it is open or won't be, there is something to wait for.
        let connecting = Mutex::new(Some(mail.work()));
        let spawned = std::thread::Builder::new()
            .name("socket".into())
            .spawn(move || {
                fetcher.socket(&page_url, &call, orders, &|part| {
                    let (kind, values) = match part {
                        SocketPart::Open { protocol } => ("open", vec![protocol.into()]),
                        SocketPart::Text(t) => ("text", vec![t.into()]),
                        SocketPart::Binary(b) => ("bytes", vec![b.into()]),
                        SocketPart::Sent(n) => ("sent", vec![(n as f64).into()]),
                        SocketPart::Closed {
                            code,
                            reason,
                            clean,
                            why,
                        } => (
                            "closed",
                            vec![
                                (code as f64).into(),
                                reason.into(),
                                Datum::Flag(clean),
                                why.into(),
                            ],
                        ),
                    };
                    connecting.lock().unwrap_or_else(|e| e.into_inner()).take();
                    mail.put(Letter {
                        page,
                        id,
                        kind,
                        values,
                    });
                });
            });
        if let Err(e) = spawned {
            self.beside.remove(&id);
            self.mail.put(closed(&e.to_string()));
        }
    }

    /// Tell the pages what was left for them.
    pub fn read_mail(&mut self) {
        for l in self.mail.take() {
            if l.page == self.page_generation {
                self.hand_over(l);
            } else if let Some(i) = self.tab_where(|t| t.page_generation == l.page) {
                self.with_tab(i, |app| app.hand_over(l));
            }
        }
    }

    fn hand_over(&mut self, l: Letter) {
        if l.kind == "closed" {
            self.beside.remove(&l.id);
        }
        if self.script.is_none() || self.page.is_none() {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.news(doc, env, l.id, l.kind, &l.values));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }
}
