//! What scripts used is given back when they are gone (5.2).

use coggg_engine::dom::Document;
use coggg_script::{allocated, CountingAllocator, Env, PageScript};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// How much memory `f` leaves behind each time.
fn left(f: fn()) -> usize {
    f();
    f();
    let before = allocated();
    for _ in 0..8 {
        f();
    }
    allocated().saturating_sub(before) / 8
}

fn page() {
    drop(PageScript::new());
}

fn worker(text: &str) {
    let mut w = PageScript::new();
    let env = || Env {
        ratio: 1.0,
        ..Default::default()
    };
    w.become_worker(env(), "dedicated", "", Default::default());
    let mut doc = Document::new();
    let _ = w.eval(&mut doc, env(), text);
}

#[test]
fn scripts_that_are_gone_leave_nothing() {
    let all: [(&str, fn()); 6] = [
        ("page", page),
        ("worker", || worker("1")),
        ("worker that worked", || {
            worker("function f(a) { return a + 1 } let s = 0; for (let i = 0; i < 1e6; i++) s = f(s); s")
        }),
        ("fonts", || {
            drop(std::rc::Rc::new(coggg_engine::text::FontSet::new()))
        }),
        ("page thread", || std::thread::spawn(page).join().unwrap()),
        ("worker thread", || {
            std::thread::spawn(|| worker("1")).join().unwrap()
        }),
    ];
    let left: Vec<_> = all.iter().map(|(n, f)| (n, left(*f))).collect();
    assert!(left.iter().all(|l| l.1 < 100_000), "{left:?}");
}
