//! Cognet patch: limits on time, stack and memory for script work on this
//! thread.
//!
//! The host sets a deadline before it runs page scripts. The matcher (here)
//! and the interpreter (`boa_engine`) call [`passed`] from their inner loops
//! and stop once it is over, so one page can't freeze the browser. In the
//! same way it says how far down the stack may grow: recursive code checks
//! [`stack_low`] and fails with an error instead of ending the process.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// The clock is read once in this many checks.
const EVERY: u32 = 1024;

std::thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    static HIT: Cell<bool> = const { Cell::new(false) };
    static STACK_END: Cell<usize> = const { Cell::new(0) };
}

/// Longest chain of operators or calls (`a + b + c`, `a.b().c()`) accepted:
/// it becomes a tree this deep.
pub const MAX_CHAIN: usize = 20_000;

/// Bytes the process has allocated, kept up to date by the host's allocator
/// (0 when it doesn't count).
pub static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

std::thread_local! {
    static MEMORY_END: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// Stop the script when the process has allocated `room` bytes more than
/// now; `None` removes the limit.
pub fn set_memory_room(room: Option<usize>) {
    let end = room.map_or(usize::MAX, |r| {
        ALLOCATED.load(Ordering::Relaxed).saturating_add(r)
    });
    MEMORY_END.with(|m| m.set(end));
}

/// About where the stack is now.
#[inline(always)]
fn here() -> usize {
    let mark = 0u8;
    std::hint::black_box(std::ptr::addr_of!(mark)) as usize
}

/// Allow this thread's stack to grow by `room` bytes from here; 0 removes
/// the limit. Returns the earlier limit for [`restore_stack`].
pub fn set_stack_room(room: usize) -> usize {
    let end = if room == 0 {
        0
    } else {
        here().saturating_sub(room)
    };
    STACK_END.with(|e| e.replace(end))
}

/// Put back what [`set_stack_room`] returned.
pub fn restore_stack(end: usize) {
    STACK_END.with(|e| e.set(end));
}

/// Whether the stack has grown past what was allowed.
#[inline]
#[must_use]
pub fn stack_low() -> bool {
    here() < STACK_END.with(Cell::get)
}

/// Set (or with `None` remove) this thread's deadline and forget whether
/// the last one was reached.
pub fn set(deadline: Option<Instant>) {
    DEADLINE.with(|d| d.set(deadline));
    TICKS.with(|t| t.set(0));
    HIT.with(|h| h.set(false));
}

/// Whether the deadline was reached since it was set.
#[must_use]
pub fn was_hit() -> bool {
    HIT.with(Cell::get)
}

/// Count one step of work; true once the deadline is over or too much
/// memory is used.
#[inline]
pub fn passed() -> bool {
    if ALLOCATED.load(Ordering::Relaxed) > MEMORY_END.with(Cell::get) {
        HIT.with(|h| h.set(true));
        return true;
    }
    let t = TICKS.with(|t| {
        let v = t.get().wrapping_add(1);
        t.set(v);
        v
    });
    if t % EVERY != 0 {
        return was_hit();
    }
    let over = DEADLINE.with(Cell::get).is_some_and(|d| Instant::now() >= d);
    if over {
        HIT.with(|h| h.set(true));
    }
    over
}
