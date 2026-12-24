//! How much of the thread's stack is left. Deep recursion ends in an error a
//! script can catch, never in a crash.

use std::cell::Cell;

thread_local! {
    static LIMIT: Cell<usize> = const { Cell::new(0) };
}

/// Used until the host says how large the stack is: right for the 2 MB a new
/// thread gets.
const DEFAULT_ROOM: usize = 1200 * 1024;

#[inline(always)]
fn here() -> usize {
    let mark = 0u8;
    std::ptr::from_ref(&mark) as usize
}

/// From here on, `bytes` more of the stack may be used. Returns the former
/// limit for [`restore`].
pub fn set_room(bytes: usize) -> usize {
    LIMIT.replace(here().saturating_sub(bytes).max(1))
}

pub fn restore(limit: usize) {
    LIMIT.set(limit);
}

/// Whether there is no room for deeper recursion.
#[inline(always)]
pub fn low() -> bool {
    let limit = LIMIT.get();
    if limit == 0 {
        LIMIT.set(here().saturating_sub(DEFAULT_ROOM).max(1));
        return false;
    }
    here() < limit
}
