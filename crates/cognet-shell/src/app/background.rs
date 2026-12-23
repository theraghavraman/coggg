//! What a page's scripts have done beside them (3.2): see [`crate::crew`].

use super::*;
use crate::crew::{part_of, Crew};
use crate::mail::{Address, Letter, Mailbox, What};
use cognet_script::{Db, Now};
use std::cell::RefCell;

impl BrowserApp {
    /// Where threads leave word for the pages; the window gives it a way to
    /// wake it up.
    pub fn mail(&self) -> &Arc<Mailbox> {
        &self.mail
    }

    /// Whether anything runs beside the page shown.
    pub fn has_beside(&self) -> bool {
        self.crew.as_ref().is_some_and(|c| !c.borrow().is_idle())
    }

    /// Nothing runs beside the page any more; what it begins from now on is
    /// for `url`.
    pub(crate) fn new_crew(&mut self, url: Url) {
        let home = Address {
            mail: self.mail.clone(),
            page: cognet_script::unique(),
        };
        let crew = Crew::new(home, self.fetcher.clone(), url);
        self.crew = Some(Rc::new(RefCell::new(crew)));
    }

    /// What does the things the page's scripts ask for, while they run.
    pub(crate) fn hands(&self) -> Option<Now> {
        let crew = self.crew.clone()?;
        Some(Now(Rc::new(move |a| crew.borrow_mut().take(a))))
    }

    /// The databases of the page's site.
    pub(crate) fn keeper(&self) -> Option<Db> {
        let crew = self.crew.clone()?;
        let run = move |kind: &str, values| crew.borrow_mut().database(kind, values);
        Some(Db(Rc::new(run)))
    }

    /// Tell the pages what was left for them.
    pub fn read_mail(&mut self) {
        let is = |c: &Option<Rc<RefCell<Crew>>>, l: &Letter| {
            c.as_ref().is_some_and(|c| c.borrow().home.page == l.page)
        };
        for l in self.mail.take() {
            if is(&self.crew, &l) {
                self.hand_over(l);
            } else if let Some(i) = self.tab_where(|t| is(&t.crew, &l)) {
                self.with_tab(i, |app| app.hand_over(l));
            }
        }
    }

    fn hand_over(&mut self, l: Letter) {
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
                let part = [part_of(p)];
                self.with_scripts(|ps, doc, env| ps.fetch_parts(doc, env, l.id, &part))
            }
            // The window is drawn again after each letter anyway.
            What::Painted => None,
        };
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }
}
