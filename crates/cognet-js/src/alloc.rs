//! An allocator for programs that use the engine: JavaScript makes and drops
//! small things all the time, and this is quicker at it than the system's.
//!
//! Small blocks come in sizes of 16 bytes apart. Each thread keeps lists of
//! free ones, so that most of the time taking one and giving it back is a
//! matter of a few instructions. When a thread has too many of a size it
//! passes some on to a list for all. Large blocks are the system's business.
//!
//! A program turns it on with
//! `#[global_allocator] static A: cognet_js::alloc::Quick = cognet_js::alloc::Quick;`

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;
use std::sync::Mutex;

/// Blocks up to this size come from here.
const LARGEST: usize = 512;
const STEP: usize = 16;
const KINDS: usize = LARGEST / STEP + 1;
/// How much is taken from the system at once.
const CHUNK: usize = 1 << 20;

pub struct Quick;

/// A free block: the next one of its list, and if it is the first of a list
/// for all, the next such list.
struct Free {
    next: *mut Free,
    more: *mut Free,
}

/// So many blocks of a size are passed on together.
const fn batch(kind: usize) -> i32 {
    let n = 16384 / (kind * STEP + 1);
    if n > 256 {
        256
    } else {
        n as i32
    }
}

struct Lists {
    first: [*mut Free; KINDS],
    /// About how many; fewer than none if that was wrong.
    count: [i32; KINDS],
}

struct Local(UnsafeCell<Lists>);

impl Drop for Local {
    fn drop(&mut self) {
        let l = self.0.get_mut();
        let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        for k in 1..KINDS {
            let first = std::mem::replace(&mut l.first[k], null_mut());
            l.count[k] = 0;
            if !first.is_null() {
                // SAFETY: a list of free blocks, which nobody else has.
                unsafe { all.give(k, first) };
            }
        }
    }
}

thread_local! {
    static LOCAL: Local = const {
        Local(UnsafeCell::new(Lists {
            first: [null_mut(); KINDS],
            count: [0; KINDS],
        }))
    };
}

/// What all threads share: lists that were passed on, and memory that was
/// never used.
struct Shared {
    lists: [*mut Free; KINDS],
    at: *mut u8,
    left: usize,
}

// SAFETY: the pointers lead to free memory that belongs to no thread.
unsafe impl Send for Shared {}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    lists: [null_mut(); KINDS],
    at: null_mut(),
    left: 0,
});

impl Shared {
    unsafe fn give(&mut self, kind: usize, list: *mut Free) {
        (*list).more = self.lists[kind];
        self.lists[kind] = list;
    }

    /// A list of free blocks and about how many there are.
    unsafe fn take(&mut self, kind: usize) -> (*mut Free, i32) {
        let list = self.lists[kind];
        if !list.is_null() {
            self.lists[kind] = (*list).more;
            return (list, batch(kind));
        }
        let size = kind * STEP;
        let want = size * (batch(kind) as usize / 4).max(1);
        if self.left < want {
            // What is left over is too little for this, and not worth the
            // trouble of keeping track.
            let p = System.alloc(Layout::from_size_align_unchecked(CHUNK, 4096));
            if p.is_null() {
                return (null_mut(), 0);
            }
            (self.at, self.left) = (p, CHUNK);
        }
        let n = want / size;
        let mut list: *mut Free = null_mut();
        for i in (0..n).rev() {
            let b = self.at.add(i * size).cast::<Free>();
            (*b).next = list;
            list = b;
        }
        self.at = self.at.add(want);
        self.left -= want;
        (list, n as i32)
    }
}

#[cold]
#[inline(never)]
unsafe fn refill(l: *mut Lists, kind: usize) -> *mut u8 {
    let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let (list, n) = all.take(kind);
    if list.is_null() {
        return null_mut();
    }
    (*l).first[kind] = (*list).next;
    (*l).count[kind] = n - 1;
    list.cast()
}

/// A thread has many free blocks of this kind: pass half of them on.
#[cold]
#[inline(never)]
unsafe fn pass_on(l: *mut Lists, kind: usize) {
    let n = batch(kind);
    let first = (*l).first[kind];
    let mut last = first;
    for _ in 1..n {
        if (*last).next.is_null() {
            break;
        }
        last = (*last).next;
    }
    (*l).first[kind] = (*last).next;
    (*l).count[kind] -= n;
    (*last).next = null_mut();
    let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    all.give(kind, first);
}

/// For a thread that is about to end, whose lists are gone already.
#[cold]
unsafe fn without_lists(kind: usize, back: *mut u8) -> *mut u8 {
    let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    if back.is_null() {
        let (list, _) = all.take(kind);
        if !list.is_null() && !(*list).next.is_null() {
            let rest = (*list).next;
            all.give(kind, rest);
        }
        return list.cast();
    }
    let b = back.cast::<Free>();
    (*b).next = null_mut();
    all.give(kind, b);
    null_mut()
}

fn small(l: &Layout) -> bool {
    l.size() <= LARGEST && l.align() <= STEP && l.size() > 0
}

// SAFETY: every block is handed out once until it comes back: it is either in
// a list, or in use. Its size is that of its kind, which is worked out from
// the layout both times.
unsafe impl GlobalAlloc for Quick {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !small(&l) {
            return System.alloc(l);
        }
        let kind = l.size().div_ceil(STEP);
        LOCAL
            .try_with(|x| {
                let x = x.0.get();
                let b = (*x).first[kind];
                if b.is_null() {
                    return refill(x, kind);
                }
                (*x).first[kind] = (*b).next;
                (*x).count[kind] -= 1;
                b.cast()
            })
            .unwrap_or_else(|_| without_lists(kind, null_mut()))
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if !small(&l) {
            // Fresh pages are zero already, which the system knows.
            return System.alloc_zeroed(l);
        }
        let p = self.alloc(l);
        if !p.is_null() {
            std::ptr::write_bytes(p, 0, l.size());
        }
        p
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if !small(&l) {
            return System.dealloc(p, l);
        }
        let kind = l.size().div_ceil(STEP);
        let ok = LOCAL.try_with(|x| {
            let x = x.0.get();
            let b = p.cast::<Free>();
            (*b).next = (*x).first[kind];
            (*x).first[kind] = b;
            let n = (*x).count[kind] + 1;
            (*x).count[kind] = n;
            // Up to 4 MB of each.
            if n > 256 * batch(kind) {
                pass_on(x, kind);
            }
        });
        if ok.is_err() {
            without_lists(kind, p);
        }
    }

    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(size, l.align());
        match (small(&l), small(&new)) {
            (false, false) => return System.realloc(p, l, size),
            (true, true) if l.size().div_ceil(STEP) == size.div_ceil(STEP) => return p,
            _ => {}
        }
        let q = self.alloc(new);
        if !q.is_null() {
            std::ptr::copy_nonoverlapping(p, q, l.size().min(size));
            self.dealloc(p, l);
        }
        q
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_apart() {
        let a = Quick;
        let one = |n: usize, seed: usize| {
            let mut have: Vec<(*mut u8, Layout, u8)> = Vec::new();
            let mut r = seed;
            for i in 0..n {
                r = r
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let x = r >> 33;
                if x % 3 != 0 || have.is_empty() {
                    let l = Layout::from_size_align(x % 700 + 1, 8).unwrap();
                    // SAFETY: the size isn't 0.
                    let p = unsafe { a.alloc(l) };
                    unsafe { std::ptr::write_bytes(p, i as u8, l.size()) };
                    have.push((p, l, i as u8));
                } else {
                    let (p, l, v) = have.swap_remove(x % have.len());
                    // SAFETY: it was handed out with this layout.
                    unsafe {
                        for k in 0..l.size() {
                            assert_eq!(*p.add(k), v);
                        }
                        if x % 2 == 0 {
                            a.dealloc(p, l);
                        } else {
                            let size = x % 600 + 1;
                            let p = a.realloc(p, l, size);
                            for k in 0..l.size().min(size) {
                                assert_eq!(*p.add(k), v);
                            }
                            let l = Layout::from_size_align(size, 8).unwrap();
                            std::ptr::write_bytes(p, v, size);
                            have.push((p, l, v));
                        }
                    }
                }
            }
            for (p, l, _) in have {
                // SAFETY: as above.
                unsafe { a.dealloc(p, l) };
            }
        };
        std::thread::scope(|s| {
            for t in 0..4 {
                s.spawn(move || one(100_000, t * 77 + 1));
            }
        });
    }
}
