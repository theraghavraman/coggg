//! How long the scripts of a room's pages may work (5.2).
//!
//! Once a script has had its usual time (`EVENT_TIME_LIMIT`), it may go on if
//! its page is one that the user looks at: they see that it is busy, and the
//! window, which is another process, lets them stop it. Pages that nobody
//! sees get a while longer and are then stopped, and so are those that the
//! user wants to leave.
//!
//! The page's thread says here what it does, and asks when time is up; the
//! thread that hears the window says what the user wants.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How much longer than usual a page may work that isn't shown.
const UNSEEN: Duration = Duration::from_secs(30);
/// How soon a script that goes on has to ask again.
const AGAIN: Duration = Duration::from_millis(250);

/// Whose scripts the user wants to end.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// Those of a tab, or a frame of another room's page, that is closed or
    /// goes to another page.
    Of(u64),
    /// Those of the page shown.
    Shown,
    /// Any, or the window is gone.
    All,
}

/// Most memory one run of a page's scripts may add: three eighths of the
/// computer's, but no less than usual and no more than twice that.
pub fn memory() -> usize {
    let share = crate::tidy::whole_memory().map_or(0, |all| all / 8 * 3);
    share.clamp(coggg_script::SCRIPT_MEMORY, 2 * coggg_script::SCRIPT_MEMORY)
}

struct Watch {
    /// The pages the user sees, by the window's numbers for their tabs and
    /// frames.
    front: Vec<u64>,
    /// What the user wants and the page's thread hasn't come to yet.
    ends: Vec<End>,
    run: Option<Run>,
}

/// Scripts that work now.
struct Run {
    /// The tab or frame of another room's page that they are in.
    tab: u64,
    /// The user stopped seeing it meanwhile.
    unseen: Option<Instant>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    front: Vec::new(),
    ends: Vec::new(),
    run: None,
});

fn watch() -> MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// Scripts of `tab` work until this is dropped.
pub struct Working(bool);

pub fn begin(tab: u64) -> Working {
    let mut w = watch();
    let first = w.run.is_none();
    if first {
        w.run = Some(Run { tab, unseen: None });
    }
    Working(first)
}

impl Drop for Working {
    fn drop(&mut self) {
        if self.0 {
            watch().run = None;
        }
    }
}

/// The usual time of the scripts that work was up at `over`: until when they
/// may go on.
pub fn more(over: Instant) -> Option<Instant> {
    let w = watch();
    let run = w.run.as_ref()?;
    let seen = w.front.contains(&run.tab);
    let ends = |e: &End| match e {
        End::Of(tab) => *tab == run.tab,
        End::Shown => seen,
        End::All => true,
    };
    if w.ends.iter().any(ends) {
        return None;
    }
    let now = Instant::now();
    if seen {
        return Some(now + AGAIN);
    }
    let last = run.unseen.map_or(over, |t| t.max(over)) + UNSEEN;
    (now < last).then(|| last.min(now + AGAIN))
}

/// The user sees these pages now, and no others of the room.
pub fn in_front(tabs: Vec<u64>) {
    let mut w = watch();
    let was = std::mem::replace(&mut w.front, tabs);
    let Watch { front, run, .. } = &mut *w;
    if let Some(r) = run {
        if was.contains(&r.tab) && !front.contains(&r.tab) {
            r.unseen = Some(Instant::now());
        }
    }
}

/// What the user wants waits for the scripts that work. They have to end when
/// their usual time is up, and not before, as others may share their
/// objects.
pub fn wants(e: End) {
    watch().ends.push(e);
}

/// That has its turn now.
pub fn has_turn(e: &End) {
    let mut w = watch();
    if let Some(i) = w.ends.iter().position(|x| x == e) {
        w.ends.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_user_sees_and_wants_goes_on() {
        // One test: there is one watch for the whole process.
        let now = Instant::now();
        let long_ago = now.checked_sub(UNSEEN + AGAIN).unwrap();
        assert!(more(now).is_none(), "nothing works");
        in_front(vec![1, 3]);
        let seen = begin(1);
        assert!(more(long_ago).is_some());
        {
            // One that begins inside it is part of it.
            let _inner = begin(2);
            assert!(more(long_ago).is_some());
        }
        wants(End::Of(2));
        assert!(more(long_ago).is_some(), "another tab was closed");
        in_front(vec![2]);
        assert!(more(long_ago).is_some(), "it was seen until now");
        wants(End::Of(1));
        assert!(more(now).is_none());
        drop(seen);
        let again = begin(1);
        assert!(more(now).is_none(), "it isn't closed yet");
        drop(again);
        has_turn(&End::Of(1));
        let unseen = begin(1);
        assert!(more(now).is_some_and(|t| t <= Instant::now() + AGAIN));
        assert!(more(long_ago).is_none());
        wants(End::All);
        assert!(more(now).is_none());
        has_turn(&End::All);
        drop(unseen);
        has_turn(&End::Of(2));
        let _next = begin(2);
        assert!(more(long_ago).is_some());
        wants(End::Shown);
        assert!(more(now).is_none());
    }
}
