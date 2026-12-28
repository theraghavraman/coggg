//! What a page's scripts have done beside them (3.2): see [`crate::crew`].

use super::*;
use crate::crew::{part_of, Crew};
use crate::mail::{Address, Letter, Mailbox, What};
use coggg_script::{Db, Now};
use std::cell::RefCell;

pub(crate) type Hold = Option<Rc<RefCell<Crew>>>;

fn hands_of(crew: &Hold) -> Option<Now> {
    let crew = crew.clone()?;
    Some(Now(Rc::new(move |a| crew.borrow_mut().take(a))))
}

fn keeper_of(crew: &Hold) -> Option<Db> {
    let crew = crew.clone()?;
    let run = move |kind: &str, values| crew.borrow_mut().database(kind, values);
    Some(Db(Rc::new(run)))
}

/// The same page for other scripts, which have a crew of their own.
pub(crate) fn env_for(env: &coggg_script::Env, crew: &Hold) -> coggg_script::Env {
    coggg_script::Env {
        ask: hands_of(crew),
        db: keeper_of(crew),
        near: None,
        ..env.clone()
    }
}

impl BrowserApp {
    /// Where threads leave word for the pages; the window gives it a way to
    /// wake it up.
    pub fn mail(&self) -> &Arc<Mailbox> {
        &self.mail
    }

    /// Whether anything runs beside the page shown.
    pub fn has_beside(&self) -> bool {
        self.crew.as_ref().is_some_and(|c| !c.borrow().is_idle())
            || self.frames.iter().any(|f| f.app.has_beside())
    }

    /// Nothing runs beside the page any more; what it begins from now on is
    /// for `url`.
    pub(crate) fn new_crew(&mut self, url: Url) {
        let home = Address {
            mail: self.mail.clone(),
            page: coggg_script::unique(),
        };
        let fetcher = self.fetcher.on_behalf(&self.behalf());
        let crew = Crew::new(home, fetcher, url, self.window.0);
        self.crew = Some(Rc::new(RefCell::new(crew)));
    }

    /// What an extension's scripts have beside the page at `url`.
    pub(crate) fn crew_beside(&self, url: Url, side: Arc<crate::extensions::Side>) -> Hold {
        let home = Address {
            mail: self.mail.clone(),
            page: coggg_script::unique(),
        };
        let fetcher = self.fetcher.on_behalf(&self.behalf());
        let mut crew = Crew::beside(home, fetcher, url, self.window.0);
        crew.side = Some(side);
        Some(Rc::new(RefCell::new(crew)))
    }

    /// What does the things the page's scripts ask for, while they run.
    pub(crate) fn hands(&self) -> Option<Now> {
        hands_of(&self.crew)
    }

    /// The databases of the page's site.
    pub(crate) fn keeper(&self) -> Option<Db> {
        keeper_of(&self.crew)
    }

    /// Tell the pages what was left for them.
    pub fn read_mail(&mut self) {
        // One by one: what is left may go on to somebody else meanwhile.
        for _ in 0..self.mail.len() {
            let Some(l) = self.mail.take_one() else { break };
            if let What::Wish(w) = l.what {
                self.do_wish(*w);
                continue;
            }
            let whose = Whose::Scripts(l.page);
            if self.has(whose) {
                self.hand_over(l);
            } else {
                self.elsewhere(whose, |app| app.hand_over(l));
            }
        }
        if !self.mail.is_empty() {
            self.mail.nudge_window();
        }
        self.sync_extensions();
    }

    /// Tell the page's script something with the number `id`.
    pub(crate) fn page_news(
        &mut self,
        id: u64,
        kind: &'static str,
        values: &[coggg_script::Datum],
    ) {
        if self.script.is_none() || self.page.is_none() {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.news(doc, env, id, kind, values));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }

    fn hand_over(&mut self, l: Letter) {
        let own = |c: &Hold| c.as_ref().is_some_and(|c| c.borrow().home.page == l.page);
        let world = self.worlds.iter().find(|w| own(&w.crew)).map(|w| w.number);
        if let Some(n) = world.filter(|_| !own(&self.crew)) {
            self.as_script(n, |app| app.hand_over(l));
            return;
        }
        if self.script.is_none() || self.page.is_none() {
            return;
        }
        let out = match l.what {
            What::News(kind, values) => {
                if matches!(kind, "closed" | "failed") {
                    if let Some(c) = &self.crew {
                        c.borrow_mut().ended(l.id);
                    }
                }
                self.with_scripts(|ps, doc, env| ps.news(doc, env, l.id, kind, &values))
            }
            What::Fetch(p) => {
                let part = [part_of(p.take())];
                self.with_scripts(|ps, doc, env| ps.fetch_parts(doc, env, l.id, &part))
            }
            // The window is drawn again after each letter anyway.
            What::Painted | What::Wish(_) => None,
        };
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }
}
