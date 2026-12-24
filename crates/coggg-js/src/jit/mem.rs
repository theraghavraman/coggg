//! Memory for machine code. It can be written or run, never both at once:
//! pages are opened for writing while a function is put in, and then closed.

use std::rc::Rc;

/// Code is put into stretches of this size, or a larger one if it must be.
const CHUNK: usize = 1 << 20;

pub struct Chunk {
    start: *mut u8,
    size: usize,
}

impl Drop for Chunk {
    fn drop(&mut self) {
        // SAFETY: the stretch came from `os::map`, and whoever has code in it
        // holds an `Rc` of it, so nobody has.
        unsafe { os::unmap(self.start, self.size) }
    }
}

/// Where the next function goes.
#[derive(Default)]
pub struct Pool {
    chunk: Option<Rc<Chunk>>,
    used: usize,
}

/// A piece of machine code, there for as long as this is.
#[derive(Clone)]
pub struct Piece {
    at: *const u8,
    _chunk: Rc<Chunk>,
}

impl Piece {
    pub fn at(&self, offset: usize) -> usize {
        self.at as usize + offset
    }
}

impl Pool {
    /// Put code in; `None` if the system doesn't allow it.
    pub fn add(&mut self, code: &[u8]) -> Option<Piece> {
        let need = code.len().next_multiple_of(16);
        let fits = |c: &Rc<Chunk>| self.used + need <= c.size;
        if !self.chunk.as_ref().is_some_and(fits) {
            let size = need.next_multiple_of(CHUNK);
            // SAFETY: asks for new memory; what comes back is ours alone.
            let start = unsafe { os::map(size)? };
            self.chunk = Some(Rc::new(Chunk { start, size }));
            self.used = 0;
        }
        let chunk = self.chunk.as_ref()?;
        // SAFETY: `used + need` is within the chunk, and no code that was
        // handed out lies there. The pages are writable only until `close`;
        // nothing in this chunk runs meanwhile, as a chunk belongs to one
        // engine and an engine to one thread.
        unsafe {
            let at = chunk.start.add(self.used);
            if !os::open(at, need) {
                return None;
            }
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            if !os::close(at, need) {
                return None;
            }
            self.used += need;
            Some(Piece {
                at,
                _chunk: chunk.clone(),
            })
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use std::ffi::{c_int, c_long, c_void};
    extern "C" {
        fn mmap(a: *mut c_void, n: usize, prot: c_int, how: c_int, fd: c_int, at: i64) -> *mut u8;
        fn munmap(a: *mut c_void, n: usize) -> c_int;
        fn mprotect(a: *mut c_void, n: usize, prot: c_int) -> c_int;
        fn sysconf(name: c_int) -> c_long;
    }
    const READ: c_int = 1;
    const WRITE: c_int = 2;
    const RUN: c_int = 4;
    const PRIVATE_ANONYMOUS: c_int = 0x22;
    const PAGE_SIZE: c_int = 30;

    pub unsafe fn map(n: usize) -> Option<*mut u8> {
        let p = mmap(
            std::ptr::null_mut(),
            n,
            READ | WRITE,
            PRIVATE_ANONYMOUS,
            -1,
            0,
        );
        (p as isize != -1).then_some(p)
    }
    pub unsafe fn unmap(p: *mut u8, n: usize) {
        munmap(p.cast(), n);
    }
    unsafe fn protect(p: *mut u8, n: usize, prot: c_int) -> bool {
        let page = sysconf(PAGE_SIZE).max(4096) as usize;
        let from = p as usize & !(page - 1);
        let to = (p as usize + n).next_multiple_of(page);
        mprotect(from as *mut c_void, to - from, prot) == 0
    }
    pub unsafe fn open(p: *mut u8, n: usize) -> bool {
        protect(p, n, READ | WRITE)
    }
    pub unsafe fn close(p: *mut u8, n: usize) -> bool {
        #[cfg(target_arch = "aarch64")]
        super::flush(p as usize, n);
        protect(p, n, READ | RUN)
    }
}

/// Apple's way: the pages are for code from the beginning, and each thread
/// says whether it writes or runs. A signed program needs the entitlement
/// `com.apple.security.cs.allow-jit`; without it `map` fails, and everything
/// goes on without machine code.
#[cfg(target_os = "macos")]
mod os {
    use std::ffi::{c_int, c_void};
    extern "C" {
        fn mmap(a: *mut c_void, n: usize, prot: c_int, how: c_int, fd: c_int, at: i64) -> *mut u8;
        fn munmap(a: *mut c_void, n: usize) -> c_int;
        #[cfg(target_arch = "aarch64")]
        fn pthread_jit_write_protect_np(on: c_int);
        fn sys_icache_invalidate(p: *mut c_void, n: usize);
    }
    const READ_WRITE_RUN: c_int = 1 | 2 | 4;
    const PRIVATE_ANONYMOUS_JIT: c_int = 0x0002 | 0x1000 | 0x0800;

    pub unsafe fn map(n: usize) -> Option<*mut u8> {
        let p = mmap(
            std::ptr::null_mut(),
            n,
            READ_WRITE_RUN,
            PRIVATE_ANONYMOUS_JIT,
            -1,
            0,
        );
        (p as isize != -1).then_some(p)
    }
    pub unsafe fn unmap(p: *mut u8, n: usize) {
        munmap(p.cast(), n);
    }
    pub unsafe fn open(_: *mut u8, _: usize) -> bool {
        #[cfg(target_arch = "aarch64")]
        pthread_jit_write_protect_np(0);
        true
    }
    pub unsafe fn close(p: *mut u8, n: usize) -> bool {
        #[cfg(target_arch = "aarch64")]
        pthread_jit_write_protect_np(1);
        sys_icache_invalidate(p.cast(), n);
        true
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(p: *mut c_void, n: usize, kind: u32, protect: u32) -> *mut u8;
        fn VirtualFree(p: *mut c_void, n: usize, kind: u32) -> i32;
        fn VirtualProtect(p: *mut c_void, n: usize, protect: u32, old: *mut u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn FlushInstructionCache(process: *mut c_void, p: *const c_void, n: usize) -> i32;
    }
    const COMMIT_RESERVE: u32 = 0x3000;
    const RELEASE: u32 = 0x8000;
    const READ_WRITE: u32 = 4;
    const READ_RUN: u32 = 0x20;

    pub unsafe fn map(n: usize) -> Option<*mut u8> {
        let p = VirtualAlloc(std::ptr::null_mut(), n, COMMIT_RESERVE, READ_WRITE);
        (!p.is_null()).then_some(p)
    }
    pub unsafe fn unmap(p: *mut u8, _: usize) {
        VirtualFree(p.cast(), 0, RELEASE);
    }
    pub unsafe fn open(p: *mut u8, n: usize) -> bool {
        let mut old = 0;
        VirtualProtect(p.cast(), n, READ_WRITE, &mut old) != 0
    }
    pub unsafe fn close(p: *mut u8, n: usize) -> bool {
        let mut old = 0;
        let ok = VirtualProtect(p.cast(), n, READ_RUN, &mut old) != 0;
        FlushInstructionCache(GetCurrentProcess(), p.cast_const().cast(), n);
        ok
    }
}

/// ARM processors keep instructions and data apart: what was written must be
/// sent to memory, and the old instructions forgotten.
#[cfg(all(target_arch = "aarch64", unix, not(target_os = "macos")))]
unsafe fn flush(at: usize, n: usize) {
    use std::arch::asm;
    let kinds: u64;
    asm!("mrs {}, ctr_el0", out(reg) kinds);
    let data = 4usize << ((kinds >> 16) & 15);
    let code = 4usize << (kinds & 15);
    let mut p = at & !(data - 1);
    while p < at + n {
        asm!("dc cvau, {}", in(reg) p);
        p += data;
    }
    asm!("dsb ish");
    let mut p = at & !(code - 1);
    while p < at + n {
        asm!("ic ivau, {}", in(reg) p);
        p += code;
    }
    asm!("dsb ish", "isb");
}
