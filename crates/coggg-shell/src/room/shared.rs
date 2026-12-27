//! Memory that two of CoGgg's processes see (4.3): the window makes it and
//! hands it to those it starts. Pictures go this way; through a pipe a large
//! one took several milliseconds.
//!
//! The other side may write into it at any time, also when it shouldn't. So
//! nothing here ever lends out a part of it: bytes are copied in and copied
//! out, and only the copy is looked at.

use std::collections::VecDeque;
use std::process::{Child, Command};
use std::sync::Mutex;

/// How large each is. Only what is written to takes up memory.
pub const SIZE: usize = 128 << 20;

/// The argument that says where they are.
pub const ARG: &str = "--memory=";

pub struct Shared {
    at: *mut u8,
    len: usize,
    #[cfg(windows)]
    handle: usize,
    #[cfg(unix)]
    fd: i32,
}

// SAFETY: it is only copied from and to, and stays mapped while it lives.
unsafe impl Send for Shared {}
// SAFETY: as above; who writes where at one time is settled by messages, and
// if the other side doesn't keep to that, only pixels are wrong.
unsafe impl Sync for Shared {}

impl Shared {
    fn fits(&self, at: u64, n: usize) -> Option<usize> {
        let at = usize::try_from(at).ok()?;
        (at.checked_add(n)? <= self.len).then_some(at)
    }

    pub fn write(&self, at: u64, b: &[u8]) -> bool {
        let Some(at) = self.fits(at, b.len()) else {
            return false;
        };
        // SAFETY: `at + b.len()` is inside the mapping; `b` is not part of
        // it, as nobody gets a reference into it.
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.at.add(at), b.len()) };
        true
    }

    pub fn read(&self, at: u64, b: &mut [u8]) -> bool {
        let Some(at) = self.fits(at, b.len()) else {
            return false;
        };
        // SAFETY: as in `write`.
        unsafe { std::ptr::copy_nonoverlapping(self.at.add(at), b.as_mut_ptr(), b.len()) };
        true
    }

    /// A new one, all zeros.
    pub fn new() -> std::io::Result<Shared> {
        // For tests of what happens without it.
        if std::env::var_os("COGGG_NO_SHARED_MEMORY").is_some() {
            return Err(std::io::Error::other("asked for none"));
        }
        platform::make_new()
    }

    fn number(&self) -> usize {
        #[cfg(unix)]
        return self.fd as usize;
        #[cfg(windows)]
        return self.handle;
        #[cfg(not(any(unix, windows)))]
        return 0;
    }
}

/// Start `c` with these within its reach.
pub fn spawn_with(mut c: Command, all: &[&Shared]) -> std::io::Result<Child> {
    let numbers: Vec<String> = all.iter().map(|s| s.number().to_string()).collect();
    if !numbers.is_empty() {
        c.arg(format!("{ARG}{}", numbers.join(",")));
    }
    platform::spawn(c, all)
}

/// Those this process was started with, in their order.
pub fn handed() -> Vec<Shared> {
    let args = std::env::args().find_map(|a| a.strip_prefix(ARG).map(str::to_string));
    let args = args.unwrap_or_default();
    let numbers = args.split(',').filter_map(|n| n.parse().ok());
    numbers.filter_map(platform::open).collect()
}

/// The number of a part that is in use, where it begins and how long it is.
type Taken = (u64, usize, usize);

/// Who has which part of it now.
pub struct Lane {
    pub memory: Shared,
    busy: Mutex<(u64, VecDeque<Taken>)>,
}

impl Lane {
    pub fn new(memory: Shared) -> Lane {
        Lane {
            memory,
            busy: Default::default(),
        }
    }

    /// Room for `n` bytes until [`Lane::free`] is called with the number
    /// that comes with it. `None` if there is none.
    pub fn take(&self, n: usize) -> Option<(u64, u64)> {
        let mut b = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        let ends = b.1.iter().map(|b| b.2);
        let clear = |at: usize| {
            let apart = |b: &(u64, usize, usize)| at + n <= b.1 || at >= b.2;
            at + n <= self.memory.len && b.1.iter().all(apart)
        };
        let at = std::iter::once(0).chain(ends).find(|at| clear(*at))?;
        // Parts begin where numbers do.
        let end = (at + n).next_multiple_of(64);
        b.0 += 1;
        let turn = b.0;
        b.1.push_back((turn, at, end));
        Some((turn, at as u64))
    }

    pub fn free(&self, turn: u64) {
        let mut b = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        b.1.retain(|b| b.0 != turn);
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::process::CommandExt;

    pub fn make_new() -> std::io::Result<Shared> {
        let fd = make()?;
        // SAFETY: `fd` was just made.
        if unsafe { libc::ftruncate(fd, SIZE as libc::off_t) } != 0 {
            let e = std::io::Error::last_os_error();
            // SAFETY: closed once.
            unsafe { libc::close(fd) };
            return Err(e);
        }
        map(fd)
    }

    #[cfg(target_os = "linux")]
    fn make() -> std::io::Result<i32> {
        // SAFETY: a name that ends with a NUL.
        let fd = unsafe { libc::memfd_create(c"coggg".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(fd)
    }

    /// Under a name nobody knows, and at once without one.
    #[cfg(not(target_os = "linux"))]
    fn make() -> std::io::Result<i32> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("/coggg.{}.{n}\0", std::process::id());
        let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL;
        // SAFETY: a name that ends with a NUL; it is taken away again.
        let fd = unsafe {
            let fd = libc::shm_open(name.as_ptr().cast(), flags, 0o600 as libc::c_uint);
            libc::shm_unlink(name.as_ptr().cast());
            fd
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `fd` was just made.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        Ok(fd)
    }

    fn map(fd: i32) -> std::io::Result<Shared> {
        // SAFETY: a new mapping of `SIZE` bytes, which `fd` has.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if at == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Shared {
            at: at.cast(),
            len: SIZE,
            fd,
        })
    }

    pub fn open(number: usize) -> Option<Shared> {
        let fd = i32::try_from(number).ok().filter(|f| *f > 2)?;
        // SAFETY: asks for what a file is, into room that is there.
        let size = unsafe {
            let mut s: libc::stat = std::mem::zeroed();
            (libc::fstat(fd, &mut s) == 0).then_some(s.st_size)
        };
        // Shorter, and reading would end the process.
        if (size? as usize) < SIZE {
            return None;
        }
        map(fd).ok()
    }

    pub fn spawn(mut c: Command, all: &[&Shared]) -> std::io::Result<Child> {
        let fds: Vec<i32> = all.iter().map(|s| s.fd).collect();
        // SAFETY: only `fcntl` is called between fork and exec.
        unsafe {
            c.pre_exec(move || {
                for fd in &fds {
                    if libc::fcntl(*fd, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        c.spawn()
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: mapped and opened by us, and gone with this.
            unsafe {
                libc::munmap(self.at.cast(), self.len);
                libc::close(self.fd);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows_sys::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };

    pub fn make_new() -> std::io::Result<Shared> {
        // SAFETY: memory of the system's paging file, without a name.
        let h = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                SIZE as u32,
                std::ptr::null(),
            )
        };
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        open(h as usize).ok_or_else(std::io::Error::last_os_error)
    }

    pub fn open(number: usize) -> Option<Shared> {
        // SAFETY: fails if it isn't such a handle, or is smaller.
        let at =
            unsafe { MapViewOfFile(number as HANDLE, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, SIZE) };
        (!at.Value.is_null()).then(|| Shared {
            at: at.Value.cast(),
            len: SIZE,
            handle: number,
        })
    }

    pub fn spawn(mut c: Command, all: &[&Shared]) -> std::io::Result<Child> {
        // Nobody else is started while these can be inherited.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let inherit = |on: u32| {
            for s in all {
                // SAFETY: a handle of ours.
                unsafe { SetHandleInformation(s.handle as HANDLE, HANDLE_FLAG_INHERIT, on) };
            }
        };
        inherit(HANDLE_FLAG_INHERIT);
        let r = c.spawn();
        inherit(0);
        r
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: mapped and opened by us, and gone with this.
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.at.cast(),
                });
                CloseHandle(self.handle as HANDLE);
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod platform {
    use super::*;

    pub fn make_new() -> std::io::Result<Shared> {
        Err(std::io::Error::other("no shared memory on this system"))
    }
    pub fn open(_: usize) -> Option<Shared> {
        None
    }
    pub fn spawn(mut c: Command, _: &[&Shared]) -> std::io::Result<Child> {
        c.spawn()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_and_nothing_beyond_the_end() {
        let s = Shared::new().unwrap();
        assert!(s.write(100, &[1, 2, 3]));
        let mut b = [0; 3];
        assert!(s.read(100, &mut b));
        assert_eq!(b, [1, 2, 3]);
        assert!(!s.write(SIZE as u64 - 2, &[1, 2, 3]));
        assert!(!s.read(u64::MAX, &mut b));
        assert!(s.write(SIZE as u64 - 3, &[1, 2, 3]));
    }

    #[test]
    fn parts_in_use_are_left_alone() {
        let l = Lane::new(Shared::new().unwrap());
        let (a, at) = l.take(1000).unwrap();
        assert_eq!(at, 0);
        let (b, at) = l.take(10).unwrap();
        assert_eq!(at, 1024);
        assert!(l.take(SIZE).is_none());
        l.free(a);
        assert_eq!(l.take(500).unwrap().1, 0);
        let (_, at) = l.take(2000).unwrap();
        assert_eq!(at, 1088);
        l.free(b);
        assert_eq!(l.take(400).unwrap().1, 512);
    }
}
