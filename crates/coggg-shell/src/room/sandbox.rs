//! The walls around a room (3.4).
//!
//! A room asks the window for everything it needs from outside its process
//! (see [`super`]), so its process can be shut in once it has started:
//!
//! * Linux: no new privileges, Landlock (no file may be opened, no TCP
//!   connection made, no signal sent outside the room), and a seccomp
//!   allowlist of the system calls a room makes; everything else fails.
//! * macOS: `sandbox_init` with a profile that denies files, the network and
//!   other processes.
//! * Windows: low integrity, a job object that allows no other process, and
//!   mitigation policies (no win32k system calls, no images from the
//!   network or of low integrity, no extension points, strict handles).
//!
//! Each part that can't be put up is said in the report, and the room goes
//! on without it: the window shows what is in place (`coggg://processes`).
//! After the walls go up, a self-test tries what they should stop.

/// Put the room's process in its sandbox. Call it while the process has one
/// thread. Says what is in place, and what the self-test found.
pub fn enter() -> String {
    // What the walls would keep from being read later: read now.
    let _ = coggg_js::date::system_offset(0.0, false);
    let _ = coggg_js::date::system_zone();
    tested(platform::enter())
}

/// The same for `coggg --media`, which needs the system's decoders and its
/// loudspeaker as well.
pub fn enter_media() -> String {
    tested(platform::enter_media())
}

/// The same for `coggg --graphics`, which has the card's driver loaded and
/// has drawn with it before.
pub fn enter_graphics() -> String {
    tested(platform::enter_graphics())
}

/// The same for `coggg --microphone`, which has the microphone open.
pub fn enter_microphone() -> String {
    tested(platform::enter_microphone())
}

/// The same for `coggg --network`, which may connect to any server and read
/// what is needed to find it, but no other file.
pub fn enter_network() -> String {
    // Loads what looks names up, as far as it isn't there yet.
    let before = finds_names();
    let mut parts = platform::enter_network();
    if before && !finds_names() {
        parts.push("names are looked up by the window".into());
    }
    match test_all(false) {
        Ok(()) => parts.push("self-test passed".into()),
        Err(e) => parts.push(format!("self-test FAILED: {e}")),
    }
    parts.join("; ")
}

fn finds_names() -> bool {
    use std::net::ToSocketAddrs;
    ("localhost", 80).to_socket_addrs().is_ok()
}

fn tested(mut parts: Vec<String>) -> String {
    match self_test() {
        Ok(()) => parts.push("self-test passed".into()),
        Err(e) => parts.push(format!("self-test FAILED: {e}")),
    }
    parts.join("; ")
}

/// Try what the sandbox should stop. `Err` says what got through.
pub fn self_test() -> Result<(), String> {
    test_all(true)
}

/// `alone`: without the network as well.
fn test_all(alone: bool) -> Result<(), String> {
    let mut through = Vec::new();
    let probe = if cfg!(windows) {
        "C:\\Windows\\win.ini"
    } else if alone {
        "/etc/hosts"
    } else {
        "/etc/passwd"
    };
    if std::fs::File::open(probe).is_ok() {
        through.push(format!("opened {probe}"));
    }
    if std::fs::read_dir(if cfg!(windows) { "C:\\" } else { "/" }).is_ok() {
        through.push("listed the disk".into());
    }
    let tmp = std::env::temp_dir().join(format!("coggg-room-{}", std::process::id()));
    if std::fs::write(&tmp, b"x").is_ok() {
        let _ = std::fs::remove_file(&tmp);
        through.push("wrote a file".into());
    }
    // Port 9 (discard) on this computer: the connection only has to start.
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 9));
    let r = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200));
    match r {
        _ if !alone => {}
        Ok(_) => through.push("connected to the network".into()),
        // Refused by the other side means the socket was made.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            through.push("made a network connection".into())
        }
        Err(_) => {}
    }
    let shell = if cfg!(windows) {
        "C:\\Windows\\System32\\cmd.exe"
    } else {
        "/bin/sh"
    };
    let ran = std::process::Command::new(shell)
        .arg(if cfg!(windows) { "/c" } else { "-c" })
        .arg("exit 0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut c) = ran {
        let _ = c.kill();
        let _ = c.wait();
        through.push("started a program".into());
    }
    if through.is_empty() {
        Ok(())
    } else {
        Err(through.join(", "))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    /// GStreamer and its plugins are loaded and the loudspeaker is open
    /// before this: afterwards they need a few more system calls than a
    /// room, but no files and no new connections.
    pub fn enter_media() -> Vec<String> {
        if std::env::var_os("COGGG_MEDIA_NO_SECCOMP").is_some() {
            return with(None);
        }
        with(Some(MEDIA))
    }

    /// The microphone is open, by the same means as a loudspeaker.
    pub fn enter_microphone() -> Vec<String> {
        enter_media()
    }

    /// Drivers speak to the card through what they have open already, and
    /// start threads. They get no files and no connections.
    pub fn enter_graphics() -> Vec<String> {
        if std::env::var_os("COGGG_GRAPHICS_NO_SECCOMP").is_some() {
            return with(None);
        }
        with(Some(GRAPHICS))
    }

    /// Servers may be connected to; what says where they are may be read.
    pub fn enter_network() -> Vec<String> {
        let calls = match std::env::var_os("COGGG_NETWORK_NO_SECCOMP") {
            Some(_) => None,
            None => Some(NETWORK),
        };
        put_up(calls, true)
    }

    use libc::{c_long, c_ulong};

    pub fn enter() -> Vec<String> {
        with(Some(&[]))
    }

    fn with(more: Option<&[c_long]>) -> Vec<String> {
        put_up(more, false)
    }

    fn put_up(more: Option<&[c_long]>, network: bool) -> Vec<String> {
        let mut parts = Vec::new();
        // SAFETY: a plain system call with constant arguments.
        let nnp = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
        if nnp != 0 {
            parts.push(format!(
                "no-new-privs FAILED ({})",
                std::io::Error::last_os_error()
            ));
            // Without it, neither of the others can go up.
            return parts;
        }
        parts.push("Linux: no-new-privs".into());
        parts.push(match landlock(network) {
            Ok(abi) => format!("Landlock ABI {abi}"),
            Err(e) => format!("Landlock not in place ({e})"),
        });
        let Some(more) = more else {
            parts.push("no seccomp (asked for)".into());
            return parts;
        };
        parts.push(match seccomp(more, network) {
            Ok(n) => format!("seccomp allowlist of {n} system calls"),
            Err(e) => format!("seccomp FAILED ({e})"),
        });
        parts
    }

    /// What `coggg --media` needs beyond a room: GStreamer's threads wake
    /// each other with eventfds and pipes and poll them, and the sound
    /// server's connection, opened before, sends and receives.
    const MEDIA: &[c_long] = &[
        libc::SYS_socketpair,
        libc::SYS_pipe2,
        libc::SYS_eventfd2,
        libc::SYS_fcntl,
        libc::SYS_ioctl,
        libc::SYS_sendmsg,
        libc::SYS_recvmsg,
        libc::SYS_sendto,
        libc::SYS_recvfrom,
        libc::SYS_getsockopt,
        libc::SYS_setsockopt,
        libc::SYS_getsockname,
        libc::SYS_getpeername,
        libc::SYS_shutdown,
        libc::SYS_restart_syscall,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_prlimit64,
        libc::SYS_uname,
        libc::SYS_ftruncate,
        libc::SYS_memfd_create,
        libc::SYS_epoll_create1,
        libc::SYS_epoll_ctl,
        libc::SYS_epoll_pwait,
        libc::SYS_timerfd_create,
        libc::SYS_timerfd_settime,
        libc::SYS_sched_getparam,
        libc::SYS_sched_setscheduler,
        libc::SYS_getpriority,
        libc::SYS_setpriority,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_epoll_wait,
    ];

    /// What `coggg --graphics` needs beyond a room: talking to the card,
    /// memory it shares with it, and waiting for it.
    const GRAPHICS: &[c_long] = &[
        libc::SYS_ioctl,
        libc::SYS_fcntl,
        libc::SYS_dup,
        libc::SYS_dup3,
        libc::SYS_pipe2,
        libc::SYS_eventfd2,
        libc::SYS_memfd_create,
        libc::SYS_ftruncate,
        libc::SYS_fallocate,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_prlimit64,
        libc::SYS_uname,
        libc::SYS_restart_syscall,
        libc::SYS_sched_setaffinity,
        libc::SYS_sched_getparam,
        libc::SYS_sched_getscheduler,
        libc::SYS_sched_setscheduler,
        libc::SYS_getpriority,
        libc::SYS_setpriority,
        libc::SYS_getrusage,
        libc::SYS_mincore,
        libc::SYS_msync,
        libc::SYS_epoll_create1,
        libc::SYS_epoll_ctl,
        libc::SYS_epoll_pwait,
        libc::SYS_pread64,
        libc::SYS_pwrite64,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_epoll_wait,
    ];

    /// What `coggg --network` needs beyond a room: connections, and what the
    /// C library does to look a name up. `socket` is allowed for the network
    /// only (see [`seccomp`]).
    const NETWORK: &[c_long] = &[
        libc::SYS_connect,
        libc::SYS_sendto,
        libc::SYS_recvfrom,
        libc::SYS_sendmsg,
        libc::SYS_recvmsg,
        libc::SYS_sendmmsg,
        libc::SYS_recvmmsg,
        libc::SYS_getsockopt,
        libc::SYS_setsockopt,
        libc::SYS_getsockname,
        libc::SYS_getpeername,
        libc::SYS_shutdown,
        libc::SYS_fcntl,
        libc::SYS_ioctl,
        libc::SYS_openat,
        libc::SYS_readlinkat,
        libc::SYS_faccessat,
        libc::SYS_faccessat2,
        libc::SYS_pread64,
        libc::SYS_uname,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_restart_syscall,
        // For the kernel's list of this computer's addresses.
        libc::SYS_bind,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_access,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_stat,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_readlink,
    ];

    /// What may still be read, to find servers.
    const NAMES: &[&str] = &[
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/host.conf",
        "/etc/nsswitch.conf",
        "/etc/gai.conf",
        "/etc/services",
        "/etc/protocols",
        "/etc/ld.so.cache",
        "/run/systemd/resolve",
        "/run/NetworkManager",
        "/run/resolvconf",
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        // NixOS keeps its libraries here.
        "/nix/store",
    ];

    const SYS_LANDLOCK_CREATE_RULESET: c_long = 444;
    const SYS_LANDLOCK_ADD_RULE: c_long = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: c_long = 446;

    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
        handled_access_net: u64,
        scoped: u64,
    }

    #[repr(C, packed)]
    struct PathRule {
        allowed: u64,
        parent: i32,
    }

    /// Let `path` and what is in it be read. Nothing if it isn't there.
    fn may_read(rules: i32, path: &str) {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        let mut how = std::fs::OpenOptions::new();
        how.read(true).custom_flags(libc::O_PATH | libc::O_CLOEXEC);
        let Ok(f) = how.open(path) else {
            return;
        };
        let dir = f.metadata().is_ok_and(|m| m.is_dir());
        const READ_FILE: u64 = 1 << 2;
        const READ_DIR: u64 = 1 << 3;
        let rule = PathRule {
            allowed: if dir { READ_FILE | READ_DIR } else { READ_FILE },
            parent: f.as_raw_fd(),
        };
        // SAFETY: `rule` lives across the call; 1 is LANDLOCK_RULE_PATH_BENEATH.
        unsafe {
            libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                rules,
                1,
                &rule as *const PathRule,
                0u32,
            )
        };
    }

    /// Landlock with no rules: every kind of access it knows of is denied.
    /// For the `network`'s process, connections and [`NAMES`] aren't.
    fn landlock(network: bool) -> Result<i64, String> {
        // SAFETY: asking for the ABI version takes no pointer.
        let abi = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                1u32,
            )
        };
        if abi < 1 {
            return Err(format!(
                "the kernel has no Landlock: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut fs: u64 = (1 << 13) - 1;
        if abi >= 2 {
            fs |= 1 << 13; // REFER
        }
        if abi >= 3 {
            fs |= 1 << 14; // TRUNCATE
        }
        if abi >= 5 {
            fs |= 1 << 15; // IOCTL_DEV
        }
        let attr = RulesetAttr {
            handled_access_fs: fs,
            // Taking connections, and making them.
            handled_access_net: match abi {
                ..=3 => 0,
                _ if network => 0b01,
                _ => 0b11,
            },
            scoped: if abi >= 6 { 0b11 } else { 0 },
        };
        let size: usize = match abi {
            1..=3 => 8,
            4 | 5 => 16,
            _ => 24,
        };
        // SAFETY: `attr` lives across the call and `size` is at most its size.
        let fd = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                &attr as *const RulesetAttr,
                size,
                0u32,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if network {
            NAMES.iter().for_each(|p| may_read(fd as i32, p));
        }
        // SAFETY: `fd` is the ruleset just made.
        let r = unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, fd as i32, 0u32) };
        let why = std::io::Error::last_os_error();
        // SAFETY: closing what was opened above.
        unsafe { libc::close(fd as i32) };
        if r != 0 {
            return Err(why.to_string());
        }
        Ok(abi)
    }

    /// The system calls a room makes: memory, threads, time, randomness, its
    /// pipes. Every other one fails with "operation not permitted".
    fn allowed() -> Vec<c_long> {
        use libc::*;
        #[allow(unused_mut)]
        let mut v = vec![
            SYS_read,
            SYS_write,
            SYS_readv,
            SYS_writev,
            SYS_close,
            SYS_futex,
            SYS_mmap,
            SYS_munmap,
            SYS_mprotect,
            SYS_mremap,
            SYS_madvise,
            SYS_brk,
            SYS_rt_sigaction,
            SYS_rt_sigprocmask,
            SYS_rt_sigreturn,
            SYS_sigaltstack,
            SYS_clone,
            SYS_clone3,
            SYS_set_robust_list,
            SYS_rseq,
            SYS_set_tid_address,
            SYS_exit,
            SYS_exit_group,
            SYS_gettid,
            SYS_getpid,
            SYS_tgkill,
            SYS_sched_yield,
            SYS_sched_getaffinity,
            SYS_getrandom,
            SYS_clock_gettime,
            SYS_clock_getres,
            SYS_gettimeofday,
            SYS_nanosleep,
            SYS_clock_nanosleep,
            SYS_ppoll,
            SYS_fstat,
            SYS_newfstatat,
            SYS_statx,
            SYS_lseek,
            SYS_prctl,
            SYS_membarrier,
            SYS_getuid,
            SYS_geteuid,
            SYS_sysinfo,
        ];
        #[cfg(target_arch = "x86_64")]
        v.extend([SYS_poll, SYS_arch_prctl]);
        v
    }

    #[repr(C)]
    struct Filter {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }

    #[repr(C)]
    struct Program {
        len: u16,
        filter: *const Filter,
    }

    const LD_W_ABS: u16 = 0x20;
    const JEQ_K: u16 = 0x15;
    const RET_K: u16 = 0x06;
    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_KILL_PROCESS: u32 = 0x8000_0000;
    const RET_ERRNO: u32 = 0x0005_0000;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;

    /// For the `network`'s process `socket` as well, but only for the
    /// internet and the kernel's own news, not for other programs here.
    fn seccomp(more: &[c_long], network: bool) -> Result<usize, String> {
        let mut calls = allowed();
        calls.extend(more);
        let op = |code, jt, jf, k| Filter { code, jt, jf, k };
        let mut p = vec![
            // Another architecture's numbers mean other calls.
            op(LD_W_ABS, 0, 0, 4),
            op(JEQ_K, 1, 0, ARCH),
            op(RET_K, 0, 0, RET_KILL_PROCESS),
            op(LD_W_ABS, 0, 0, 0),
        ];
        for nr in &calls {
            p.push(op(JEQ_K, 0, 1, *nr as u32));
            p.push(op(RET_K, 0, 0, RET_ALLOW));
        }
        if network {
            // The kind is its first argument, 16 bytes in.
            p.push(op(JEQ_K, 0, 5, libc::SYS_socket as u32));
            p.push(op(LD_W_ABS, 0, 0, 16));
            p.push(op(JEQ_K, 2, 0, libc::AF_INET as u32));
            p.push(op(JEQ_K, 1, 0, libc::AF_INET6 as u32));
            p.push(op(JEQ_K, 0, 1, libc::AF_NETLINK as u32));
            p.push(op(RET_K, 0, 0, RET_ALLOW));
        }
        p.push(op(RET_K, 0, 0, RET_ERRNO | libc::EPERM as u32));
        let prog = Program {
            len: p.len() as u16,
            filter: p.as_ptr(),
        };
        // SAFETY: `prog` points into `p`, which lives across the call. TSYNC
        // puts every thread of the process under the filter.
        let r = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                1 as c_ulong, // SECCOMP_SET_MODE_FILTER
                1 as c_ulong, // SECCOMP_FILTER_FLAG_TSYNC
                &prog as *const Program,
            )
        };
        if r != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(calls.len())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{c_char, c_int, CStr, CString};

    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }

    /// Nothing outside the process: no files, no network, no other programs.
    const PROFILE: &str = "(version 1)
(deny default)
(allow signal (target self))
(allow sysctl-read)
(allow process-info* (target self))
(allow mach-lookup (global-name \"com.apple.system.logger\"))
";

    /// What was found to be the least that VideoToolbox, AudioToolbox and
    /// AudioQueue work with: Apple's own decoder process, the loudspeaker,
    /// the memory that pictures come in, and code that comes with macOS.
    const MEDIA: &str = "(version 1)
(deny default)
(allow signal (target self))
(allow sysctl-read)
(allow process-info* (target self))
(allow mach-lookup
    (global-name \"com.apple.system.logger\")
    (global-name \"com.apple.coremedia.videodecoder\")
    (global-name \"com.apple.audio.AudioComponentRegistrar\")
    (global-name \"com.apple.audio.audiohald\"))
(allow iokit-open (iokit-user-client-class \"IOSurfaceRootUserClient\"))
(allow file-read* file-map-executable (subpath \"/System/Library\") (subpath \"/usr/lib\"))
";

    /// The card, Apple's compiler for its programs, memory that is shared
    /// with it, and what comes with macOS. Not tried on a Mac yet: if it is
    /// too little, the trial picture fails and the processor draws.
    const GRAPHICS: &str = "(version 1)
(deny default)
(allow signal (target self))
(allow sysctl-read)
(allow process-info* (target self))
(allow mach-lookup
    (global-name \"com.apple.system.logger\")
    (global-name \"com.apple.gpumemd.source\")
    (global-name \"com.apple.cvmsServ\")
    (global-name \"com.apple.MTLCompilerService\")
    (xpc-service-name \"com.apple.MTLCompilerService\"))
(allow iokit-open
    (iokit-connection \"IOAccelerator\")
    (iokit-user-client-class \"IOSurfaceRootUserClient\" \"AGXDeviceUserClient\" \"AGPMClient\" \"AppleGraphicsControlClient\"))
(allow iokit-get-properties)
(allow file-read* file-map-executable (subpath \"/System/Library\") (subpath \"/usr/lib\") (subpath \"/Library/GPUBundles\"))
";

    pub fn enter_graphics() -> Vec<String> {
        let what = "macOS: sandbox_init (only the graphics card; no files, network or programs)";
        put_up(GRAPHICS, what)
    }

    /// Connections out, and what macOS looks names up with. Not tried on a
    /// Mac yet: if it is too little, the window looks names up.
    const NETWORK: &str = "(version 1)
(deny default)
(allow signal (target self))
(allow sysctl-read)
(allow process-info* (target self))
(allow system-socket)
(allow network-outbound (remote ip))
(allow network-bind (local udp \"*:*\"))
(allow network-inbound (local udp \"*:*\"))
(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))
(allow mach-lookup
    (global-name \"com.apple.system.logger\")
    (global-name \"com.apple.SystemConfiguration.configd\")
    (global-name \"com.apple.SystemConfiguration.DNSConfiguration\")
    (global-name \"com.apple.dnssd.service\"))
(allow file-read* file-map-executable (subpath \"/System/Library\") (subpath \"/usr/lib\"))
(allow file-read*
    (literal \"/private/etc/hosts\")
    (literal \"/private/etc/resolv.conf\")
    (literal \"/private/var/run/resolv.conf\")
    (literal \"/private/etc/services\"))
";

    /// The microphone, which is open already, and what AudioToolbox goes on
    /// to speak to. Not tried on a Mac yet.
    const MICROPHONE: &str = "(version 1)
(deny default)
(allow signal (target self))
(allow sysctl-read)
(allow process-info* (target self))
(allow device-microphone)
(allow mach-lookup
    (global-name \"com.apple.system.logger\")
    (global-name \"com.apple.tccd\")
    (global-name \"com.apple.tccd.system\")
    (global-name \"com.apple.audio.AudioComponentRegistrar\")
    (global-name \"com.apple.audio.coreaudiod\")
    (global-name \"com.apple.audio.audiohald\"))
(allow file-read* file-map-executable (subpath \"/System/Library\") (subpath \"/usr/lib\"))
";

    pub fn enter_microphone() -> Vec<String> {
        let what = "macOS: sandbox_init (only the microphone; no files, network or programs)";
        put_up(MICROPHONE, what)
    }

    pub fn enter_network() -> Vec<String> {
        let what = "macOS: sandbox_init (only connections; no files or programs)";
        put_up(NETWORK, what)
    }

    pub fn enter() -> Vec<String> {
        put_up(
            PROFILE,
            "macOS: sandbox_init (no files, network or programs)",
        )
    }

    pub fn enter_media() -> Vec<String> {
        let what = "macOS: sandbox_init (only decoders and sound; no files, network or programs)";
        put_up(MEDIA, what)
    }

    fn put_up(profile: &str, what: &str) -> Vec<String> {
        let profile = CString::new(profile).expect("no NUL");
        let mut err: *mut c_char = std::ptr::null_mut();
        // SAFETY: `profile` is a C string; `err` is set by the call, freed
        // below.
        let r = unsafe { sandbox_init(profile.as_ptr(), 0, &mut err) };
        if r != 0 {
            let why = if err.is_null() {
                "unknown error".to_string()
            } else {
                // SAFETY: a C string from sandbox_init.
                let s = unsafe { CStr::from_ptr(err) }
                    .to_string_lossy()
                    .into_owned();
                // SAFETY: freed once.
                unsafe { sandbox_free_error(err) };
                s
            };
            return vec![format!("macOS sandbox_init FAILED ({why})")];
        }
        vec![what.into()]
    }
}

#[cfg(windows)]
mod platform {
    /// The same as a room, but that Media Foundation and COM may call into
    /// win32k, as parts of them do. COM, Media Foundation and the
    /// loudspeaker are started before this.
    pub fn enter_media() -> Vec<String> {
        with(false)
    }

    /// The same for the microphone.
    pub fn enter_microphone() -> Vec<String> {
        with(false)
    }

    /// As a room: low integrity leaves it the network.
    pub fn enter_network() -> Vec<String> {
        with(true)
    }

    /// Direct3D calls into win32k as well.
    pub fn enter_graphics() -> Vec<String> {
        with(false)
    }

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        AllocateAndInitializeSid, FreeSid, GetLengthSid, SetTokenInformation, TokenIntegrityLevel,
        SID_IDENTIFIER_AUTHORITY, TOKEN_ADJUST_DEFAULT, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
        JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
        JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
        JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
        JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcessToken, ProcessExtensionPointDisablePolicy,
        ProcessImageLoadPolicy, ProcessStrictHandleCheckPolicy, ProcessSystemCallDisablePolicy,
        SetProcessMitigationPolicy, PROCESS_MITIGATION_POLICY,
    };

    pub fn enter() -> Vec<String> {
        with(true)
    }

    fn with(no_win32k: bool) -> Vec<String> {
        let mut parts = vec!["Windows".to_string()];
        parts.push(match job() {
            Ok(()) => "job object (no other process)".into(),
            Err(e) => format!("job object FAILED ({e})"),
        });
        let mut on = Vec::new();
        let mut off = Vec::new();
        for (name, policy, flags) in [
            ("no win32k", ProcessSystemCallDisablePolicy, 1u32),
            (
                "no extension points",
                ProcessExtensionPointDisablePolicy,
                1u32,
            ),
            // No images from the network or of low integrity.
            ("image loading", ProcessImageLoadPolicy, 0b11u32),
            ("strict handles", ProcessStrictHandleCheckPolicy, 0b11u32),
        ] {
            if policy == ProcessSystemCallDisablePolicy && !no_win32k {
                continue;
            }
            if mitigate(policy, flags) {
                on.push(name);
            } else {
                off.push(name);
            }
        }
        parts.push(format!("mitigations: {}", on.join(", ")));
        if !off.is_empty() {
            parts.push(format!("not in place: {}", off.join(", ")));
        }
        // Last: a low process can't change its own token any more.
        parts.push(match low_integrity() {
            Ok(()) => "low integrity".into(),
            Err(e) => format!("low integrity FAILED ({e})"),
        });
        parts
    }

    fn last() -> String {
        std::io::Error::last_os_error().to_string()
    }

    fn mitigate(policy: PROCESS_MITIGATION_POLICY, flags: u32) -> bool {
        // SAFETY: each of these policies is a 32-bit field of flags.
        unsafe { SetProcessMitigationPolicy(policy, &flags as *const u32 as *const _, 4) != 0 }
    }

    fn job() -> Result<(), String> {
        // SAFETY: the job's handle is kept open for the life of the process,
        // which ends the job's processes with it.
        unsafe {
            let job: HANDLE = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(last());
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                return Err(last());
            }
            let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                    | JOB_OBJECT_UILIMIT_EXITWINDOWS
                    | JOB_OBJECT_UILIMIT_GLOBALATOMS
                    | JOB_OBJECT_UILIMIT_HANDLES
                    | JOB_OBJECT_UILIMIT_READCLIPBOARD
                    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
            };
            SetInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                &ui as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            );
            if AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                return Err(last());
            }
        }
        Ok(())
    }

    fn low_integrity() -> Result<(), String> {
        // SAFETY: the SID is freed and the token closed below.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_DEFAULT | TOKEN_QUERY,
                &mut token,
            ) == 0
            {
                return Err(last());
            }
            // S-1-16-4096: low integrity.
            let authority = SID_IDENTIFIER_AUTHORITY {
                Value: [0, 0, 0, 0, 0, 16],
            };
            let mut sid = std::ptr::null_mut();
            if AllocateAndInitializeSid(&authority, 1, 0x1000, 0, 0, 0, 0, 0, 0, 0, &mut sid) == 0 {
                CloseHandle(token);
                return Err(last());
            }
            let mut label: TOKEN_MANDATORY_LABEL = std::mem::zeroed();
            label.Label.Sid = sid;
            label.Label.Attributes = SE_GROUP_INTEGRITY as u32;
            let size = std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid);
            let ok = SetTokenInformation(
                token,
                TokenIntegrityLevel,
                &label as *const _ as *const _,
                size,
            );
            FreeSid(sid);
            CloseHandle(token);
            if ok == 0 {
                return Err(last());
            }
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    pub fn enter() -> Vec<String> {
        vec!["no sandbox on this system".into()]
    }
    pub fn enter_microphone() -> Vec<String> {
        enter()
    }
    pub fn enter_media() -> Vec<String> {
        enter()
    }
    pub fn enter_graphics() -> Vec<String> {
        enter()
    }
    pub fn enter_network() -> Vec<String> {
        enter()
    }
}
