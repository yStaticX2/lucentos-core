//! lsys – eigene Linux-Systemaufrufe für LucentOS Core.
//!
//! Bewusst ohne das `libc`-Crate: Die wenigen Aufrufe, die die Rust-Standardbibliothek nicht
//! anbietet, gehen hier direkt an den Kernel (`syscall` auf x86_64, `svc #0` auf AArch64).

#![allow(clippy::missing_safety_doc)]

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
use core::arch::asm;
#[cfg(unix)]
pub mod dbus;
#[cfg(unix)]
pub mod mixer;
/// Ohne Linux (Browser-Vorschau): keine Soundkarte
#[cfg(not(unix))]
pub mod mixer {
    pub struct Mixer {
        pub card: String,
    }
    impl Mixer {
        pub fn open() -> Option<Mixer> {
            None
        }
        pub fn volume(&self) -> u8 {
            0
        }
        pub fn set_volume(&self, _: u8) -> bool {
            false
        }
        pub fn muted(&self) -> bool {
            false
        }
        pub fn set_muted(&self, _: bool) -> bool {
            false
        }
    }
}

use core::mem::{size_of, zeroed};

#[cfg(not(target_arch = "aarch64"))]
pub mod nr {
    pub const READ: usize = 0;
    pub const WRITE: usize = 1;
    pub const OPEN: usize = 2;
    pub const CLOSE: usize = 3;
    pub const POLL: usize = 7;
    pub const MMAP: usize = 9;
    pub const MUNMAP: usize = 11;
    pub const RT_SIGPROCMASK: usize = 14;
    pub const IOCTL: usize = 16;
    pub const DUP2: usize = 33;
    pub const PAUSE: usize = 34;
    pub const GETPID: usize = 39;
    pub const SOCKET: usize = 41;
    pub const SOCKETPAIR: usize = 53;
    pub const CONNECT: usize = 42;
    pub const SENDTO: usize = 44;
    pub const PRLIMIT64: usize = 302;
    pub const RECVFROM: usize = 45;
    pub const SENDMSG: usize = 46;
    pub const RECVMSG: usize = 47;
    pub const BIND: usize = 49;
    pub const LISTEN: usize = 50;
    pub const SETSOCKOPT: usize = 54;
    pub const GETSOCKOPT: usize = 55;
    pub const PIPE2: usize = 293;
    pub const WAIT4: usize = 61;
    pub const KILL: usize = 62;
    pub const FCNTL: usize = 72;
    pub const FTRUNCATE: usize = 77;
    pub const GETUID: usize = 102;
    pub const SETUID: usize = 105;
    pub const SETGID: usize = 106;
    pub const SETSID: usize = 112;
    pub const SETGROUPS: usize = 116;
    pub const SYNC: usize = 162;
    pub const STATFS: usize = 137;
    pub const MOUNT: usize = 165;
    pub const UMOUNT2: usize = 166;
    pub const SWAPON: usize = 167;
    pub const REBOOT: usize = 169;
    pub const SETHOSTNAME: usize = 170;
    pub const CLOCK_GETTIME: usize = 228;
    pub const CLOCK_SETTIME: usize = 227;
    pub const TIMERFD_CREATE: usize = 283;
    pub const TIMERFD_SETTIME: usize = 286;
    pub const RT_SIGACTION: usize = 13;
    pub const INOTIFY_ADD_WATCH: usize = 254;
    pub const INOTIFY_INIT1: usize = 294;
    pub const ACCEPT4: usize = 288;
    pub const SIGNALFD4: usize = 289;
    pub const MEMFD_CREATE: usize = 319;
    pub const GETRANDOM: usize = 318;
    pub const UNSHARE: usize = 272;
    pub const SETNS: usize = 308;
    pub const CHROOT: usize = 161;
    pub const PIVOT_ROOT: usize = 155;
    pub const GETEUID: usize = 107;
}
#[cfg(target_arch = "aarch64")]
pub mod nr {
    // asm-generic: OPEN, POLL, DUP2 und PAUSE gibt es nicht (siehe open/poll/dup2/pause)
    pub const DUP3: usize = 24;
    pub const FCNTL: usize = 25;
    pub const INOTIFY_INIT1: usize = 26;
    pub const INOTIFY_ADD_WATCH: usize = 27;
    pub const IOCTL: usize = 29;
    pub const UMOUNT2: usize = 39;
    pub const MOUNT: usize = 40;
    pub const FTRUNCATE: usize = 46;
    pub const CHROOT: usize = 51;
    pub const SWAPON: usize = 224;
    pub const PIVOT_ROOT: usize = 41;
    pub const OPENAT: usize = 56;
    pub const CLOSE: usize = 57;
    pub const READ: usize = 63;
    pub const WRITE: usize = 64;
    pub const PPOLL: usize = 73;
    pub const SIGNALFD4: usize = 74;
    pub const SYNC: usize = 81;
    pub const STATFS: usize = 43;
    pub const TIMERFD_CREATE: usize = 85;
    pub const TIMERFD_SETTIME: usize = 86;
    pub const UNSHARE: usize = 97;
    pub const SETNS: usize = 268;
    pub const CLOCK_SETTIME: usize = 112;
    pub const CLOCK_GETTIME: usize = 113;
    pub const KILL: usize = 129;
    pub const RT_SIGACTION: usize = 134;
    pub const RT_SIGPROCMASK: usize = 135;
    pub const REBOOT: usize = 142;
    pub const SETGID: usize = 144;
    pub const SETUID: usize = 146;
    pub const SETSID: usize = 157;
    pub const SETGROUPS: usize = 159;
    pub const SETHOSTNAME: usize = 161;
    pub const GETPID: usize = 172;
    pub const GETUID: usize = 174;
    pub const GETEUID: usize = 175;
    pub const SOCKET: usize = 198;
    pub const SOCKETPAIR: usize = 199;
    pub const BIND: usize = 200;
    pub const LISTEN: usize = 201;
    pub const CONNECT: usize = 203;
    pub const SENDTO: usize = 206;
    pub const PRLIMIT64: usize = 261;
    pub const RECVFROM: usize = 207;
    pub const SETSOCKOPT: usize = 208;
    pub const GETSOCKOPT: usize = 209;
    pub const PIPE2: usize = 59;
    pub const SENDMSG: usize = 211;
    pub const RECVMSG: usize = 212;
    pub const MUNMAP: usize = 215;
    pub const MMAP: usize = 222;
    pub const ACCEPT4: usize = 242;
    pub const WAIT4: usize = 260;
    pub const GETRANDOM: usize = 278;
    pub const MEMFD_CREATE: usize = 279;
}

pub type Result<T> = core::result::Result<T, Errno>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Errno(pub i32);

impl Errno {
    pub const EINTR: Errno = Errno(4);
    pub const EAGAIN: Errno = Errno(11);
    pub const EBUSY: Errno = Errno(16);
    pub const ECHILD: Errno = Errno(10);
}

impl core::fmt::Display for Errno {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", std::io::Error::from_raw_os_error(self.0))
    }
}

#[inline]
#[allow(dead_code)]
fn ret(r: isize) -> Result<usize> {
    if (-4095..0).contains(&r) {
        Err(Errno(-r as i32))
    } else {
        Ok(r as usize)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[inline]
pub unsafe fn syscall6(n: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> Result<usize> {
    let r: isize;
    asm!(
        "syscall",
        inlateout("rax") n as isize => r,
        in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret(r)
}

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
#[inline]
pub unsafe fn syscall6(n: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> Result<usize> {
    let r: isize;
    asm!(
        "svc #0",
        in("x8") n,
        inlateout("x0") a as isize => r,
        in("x1") b, in("x2") c, in("x3") d, in("x4") e, in("x5") f,
        options(nostack)
    );
    ret(r)
}

/// Auf anderen Systemen (z. B. macOS für die Vorschau) gibt es keine Linux-Aufrufe.
#[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
pub unsafe fn syscall6(_n: usize, _a: usize, _b: usize, _c: usize, _d: usize, _e: usize, _f: usize) -> Result<usize> {
    Err(Errno(38)) // ENOSYS
}

#[inline]
pub unsafe fn syscall(n: usize, a: usize, b: usize, c: usize) -> Result<usize> {
    syscall6(n, a, b, c, 0, 0, 0)
}

/// Nullterminierte Kopie eines Pfads auf dem Stack (bis 255 Bytes) bzw. im Heap.
pub struct CPath(Vec<u8>);
impl CPath {
    pub fn new(s: &str) -> Self {
        let mut v = Vec::with_capacity(s.len() + 1);
        v.extend_from_slice(s.as_bytes());
        v.push(0);
        CPath(v)
    }
    pub fn ptr(&self) -> usize {
        self.0.as_ptr() as usize
    }
}

// ---------------------------------------------------------------- Dateien

pub const O_RDONLY: usize = 0;
pub const O_WRONLY: usize = 1;
pub const O_RDWR: usize = 2;
pub const O_CREAT: usize = 0o100;
pub const O_NOCTTY: usize = 0o400;
pub const O_TRUNC: usize = 0o1000;
pub const O_NONBLOCK: usize = 0o4000;
pub const O_CLOEXEC: usize = 0o2000000;

pub fn open(path: &str, flags: usize, mode: usize) -> Result<i32> {
    let p = CPath::new(path);
    #[cfg(not(target_arch = "aarch64"))]
    return unsafe { syscall(nr::OPEN, p.ptr(), flags, mode).map(|f| f as i32) };
    #[cfg(target_arch = "aarch64")]
    return unsafe { syscall6(nr::OPENAT, (-100isize) as usize /* AT_FDCWD */, p.ptr(), flags, mode, 0, 0).map(|f| f as i32) };
}
pub fn close(fd: i32) {
    unsafe {
        let _ = syscall(nr::CLOSE, fd as usize, 0, 0);
    }
}
pub fn read(fd: i32, buf: &mut [u8]) -> Result<usize> {
    unsafe { syscall(nr::READ, fd as usize, buf.as_mut_ptr() as usize, buf.len()) }
}
/// Pipe (lesen, schreiben), mit O_CLOEXEC
pub fn pipe() -> Result<(i32, i32)> {
    let mut f = [0i32; 2];
    unsafe { syscall(nr::PIPE2, f.as_mut_ptr() as usize, O_CLOEXEC, 0) }?;
    Ok((f[0], f[1]))
}
pub fn write(fd: i32, buf: &[u8]) -> Result<usize> {
    unsafe { syscall(nr::WRITE, fd as usize, buf.as_ptr() as usize, buf.len()) }
}
pub fn dup2(old: i32, new: i32) -> Result<i32> {
    #[cfg(not(target_arch = "aarch64"))]
    return unsafe { syscall(nr::DUP2, old as usize, new as usize, 0).map(|f| f as i32) };
    #[cfg(target_arch = "aarch64")]
    {
        // dup3 lehnt gleiche Nummern ab; dup2 prüft dann nur, ob old gültig ist.
        if old == new {
            return fcntl(old, 1 /* F_GETFD */, 0).map(|_| new);
        }
        unsafe { syscall(nr::DUP3, old as usize, new as usize, 0).map(|f| f as i32) }
    }
}
pub unsafe fn ioctl(fd: i32, req: usize, arg: usize) -> Result<usize> {
    syscall(nr::IOCTL, fd as usize, req, arg)
}
pub fn ftruncate(fd: i32, len: usize) -> Result<usize> {
    unsafe { syscall(nr::FTRUNCATE, fd as usize, len, 0) }
}
pub const F_GETFL: usize = 3;
pub const F_SETFL: usize = 4;
pub const F_SETFD: usize = 2;
pub const FD_CLOEXEC: usize = 1;
pub fn fcntl(fd: i32, cmd: usize, arg: usize) -> Result<usize> {
    unsafe { syscall(nr::FCNTL, fd as usize, cmd, arg) }
}
/// Deskriptor duplizieren (mit CLOEXEC).
pub fn dup(fd: i32) -> Result<i32> {
    fcntl(fd, 1030 /* F_DUPFD_CLOEXEC */, 0).map(|f| f as i32)
}
pub fn set_nonblocking(fd: i32) {
    if let Ok(fl) = fcntl(fd, F_GETFL, 0) {
        let _ = fcntl(fd, F_SETFL, fl | O_NONBLOCK);
    }
}

pub const MFD_CLOEXEC: usize = 1;
pub const MFD_ALLOW_SEALING: usize = 2;
/// Zufallsbytes vom Kernel; wartet beim Systemstart, bis der Zufallsgenerator bereit ist.
pub fn getrandom(buf: &mut [u8]) {
    let mut off = 0;
    while off < buf.len() {
        match unsafe { syscall(nr::GETRANDOM, buf[off..].as_mut_ptr() as usize, buf.len() - off, 0) } {
            Ok(n) => off += n,
            Err(Errno::EINTR) => {}
            Err(e) => panic!("getrandom: {e}"),
        }
    }
}

pub fn memfd_create(name: &str, flags: usize) -> Result<i32> {
    let p = CPath::new(name);
    unsafe { syscall(nr::MEMFD_CREATE, p.ptr(), flags, 0).map(|f| f as i32) }
}

// ---------------------------------------------------------------- Speicher

pub const PROT_READ: usize = 1;
pub const PROT_WRITE: usize = 2;
pub const MAP_SHARED: usize = 1;
pub const MAP_PRIVATE: usize = 2;
pub const MAP_ANONYMOUS: usize = 0x20;

pub unsafe fn mmap(len: usize, prot: usize, flags: usize, fd: i32, off: usize) -> Result<*mut u8> {
    syscall6(nr::MMAP, 0, len, prot, flags, fd as isize as usize, off).map(|p| p as *mut u8)
}
pub unsafe fn munmap(ptr: *mut u8, len: usize) {
    let _ = syscall(nr::MUNMAP, ptr as usize, len, 0);
}

// ---------------------------------------------------------------- Prozesse

/// Serielle Konsole für Testläufe: Abbilder mit `/etc/lucent/debug` schreiben dort mit. Auf echten
/// PCs nie: Die Schnittstelle schafft nur 11 KB/s und hält jeden an, der mehr schreibt – die
/// Oberfläche stand dadurch still, während Steam beim Start viel zu melden hatte.
pub fn serial_debug() -> Option<&'static str> {
    if !std::path::Path::new("/etc/lucent/debug").exists() {
        return None;
    }
    if cfg!(target_arch = "aarch64") {
        return Some("/dev/ttyAMA0");
    }
    is_test_vm(&std::fs::read_to_string("/sys/class/dmi/id/sys_vendor").unwrap_or_default()).then_some("/dev/ttyS0")
}

fn is_test_vm(vendor: &str) -> bool {
    vendor.trim() == "QEMU"
}

#[test]
fn seriell_nur_im_test() {
    assert!(is_test_vm("QEMU\n"));
    assert!(!is_test_vm("ASUS\n") && !is_test_vm(""));
}

pub fn getpid() -> i32 {
    unsafe { syscall(nr::GETPID, 0, 0, 0).unwrap_or(0) as i32 }
}
pub fn getuid() -> u32 {
    unsafe { syscall(nr::GETUID, 0, 0, 0).unwrap_or(0) as u32 }
}
pub fn geteuid() -> u32 {
    unsafe { syscall(nr::GETEUID, 0, 0, 0).unwrap_or(0) as u32 }
}
pub fn unshare(flags: usize) -> Result<usize> {
    unsafe { syscall(nr::UNSHARE, flags, 0, 0) }
}
/// Einem bestehenden Namespace beitreten (Datei aus /proc/<pid>/ns)
pub fn setns(fd: i32, kind: usize) -> Result<usize> {
    unsafe { syscall(nr::SETNS, fd as usize, kind, 0) }
}
/// Wurzel wechseln (neue Wurzel muss ein Einhängepunkt sein); alte landet unter `put_old`
pub fn pivot_root(new_root: &str, put_old: &str) -> Result<usize> {
    let (a, b) = (CPath::new(new_root), CPath::new(put_old));
    unsafe { syscall(nr::PIVOT_ROOT, a.ptr(), b.ptr(), 0) }
}

pub fn chroot(path: &str) -> Result<usize> {
    let p = CPath::new(path);
    unsafe { syscall(nr::CHROOT, p.ptr(), 0, 0) }
}
pub fn setsid() -> Result<usize> {
    unsafe { syscall(nr::SETSID, 0, 0, 0) }
}
pub fn setuid(uid: u32) -> Result<usize> {
    unsafe { syscall(nr::SETUID, uid as usize, 0, 0) }
}
pub fn setgid(gid: u32) -> Result<usize> {
    unsafe { syscall(nr::SETGID, gid as usize, 0, 0) }
}
pub fn setgroups(groups: &[u32]) -> Result<usize> {
    unsafe { syscall(nr::SETGROUPS, groups.len(), groups.as_ptr() as usize, 0) }
}
pub fn kill(pid: i32, sig: i32) -> Result<usize> {
    unsafe { syscall(nr::KILL, pid as isize as usize, sig as usize, 0) }
}
pub fn pause() {
    unsafe {
        #[cfg(not(target_arch = "aarch64"))]
        let _ = syscall(nr::PAUSE, 0, 0, 0);
        // ohne Deskriptoren und ohne Zeitlimit: schläft bis zum nächsten Signal
        #[cfg(target_arch = "aarch64")]
        let _ = syscall6(nr::PPOLL, 0, 0, 0, 0, 0, 0);
    }
}
pub const WNOHANG: usize = 1;
/// Wartet auf ein Kind. Gibt (pid, status) zurück; pid 0 = keins beendet (WNOHANG).
pub fn wait_any(flags: usize) -> Result<(i32, i32)> {
    let mut status: i32 = 0;
    unsafe {
        syscall6(nr::WAIT4, (-1isize) as usize, &mut status as *mut i32 as usize, flags, 0, 0, 0)
            .map(|p| (p as i32, status))
    }
}
pub fn exited_cleanly(status: i32) -> bool {
    status & 0x7f == 0 && (status >> 8) & 0xff == 0
}

// ---------------------------------------------------------------- Signale

pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGKILL: i32 = 9;
pub const SIGUSR1: i32 = 10;
pub const SIGUSR2: i32 = 12;
pub const SIGPIPE: i32 = 13;
pub const SIGTERM: i32 = 15;
pub const SIGCHLD: i32 = 17;

pub type SigSet = u64;
pub fn sigset(sigs: &[i32]) -> SigSet {
    sigs.iter().fold(0u64, |s, &n| s | 1 << (n - 1))
}
pub const SIG_BLOCK: usize = 0;
pub const SIG_SETMASK: usize = 2;
pub fn sigprocmask(how: usize, set: SigSet) -> Result<usize> {
    unsafe { syscall6(nr::RT_SIGPROCMASK, how, &set as *const u64 as usize, 0, 8, 0, 0) }
}
pub const SFD_NONBLOCK: usize = O_NONBLOCK;
pub const SFD_CLOEXEC: usize = O_CLOEXEC;
pub fn signalfd(set: SigSet) -> Result<i32> {
    unsafe {
        syscall6(nr::SIGNALFD4, (-1isize) as usize, &set as *const u64 as usize, 8, SFD_NONBLOCK | SFD_CLOEXEC, 0, 0)
            .map(|f| f as i32)
    }
}
/// Liest ein Signal aus einem signalfd (128-Byte-Struktur, Signalnummer steht vorn).
pub fn read_signal(fd: i32) -> Option<i32> {
    let mut buf = [0u8; 128];
    match read(fd, &mut buf) {
        Ok(128) => Some(u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as i32),
        _ => None,
    }
}

/// Ein Signal ignorieren (z. B. SIGCHLD: der Kernel sammelt beendete Kinder dann selbst ein).
pub fn ignore_signal(sig: i32) {
    // struct kernel_sigaction { handler, flags, restorer, mask }
    let act: [u64; 4] = [1 /* SIG_IGN */, 0, 0, 0];
    unsafe {
        let _ = syscall6(nr::RT_SIGACTION, sig as usize, act.as_ptr() as usize, 0, 8, 0, 0);
    }
}

/// Standardverhalten eines Signals wiederherstellen (z. B. im Kind vor exec).
pub fn default_signal(sig: i32) {
    let act: [u64; 4] = [0 /* SIG_DFL */, 0, 0, 0];
    unsafe {
        let _ = syscall6(nr::RT_SIGACTION, sig as usize, act.as_ptr() as usize, 0, 8, 0, 0);
    }
}

// ---------------------------------------------------------------- inotify

pub const IN_MODIFY: u32 = 0x2;
pub const IN_CLOSE_WRITE: u32 = 0x8;
pub const IN_MOVED_TO: u32 = 0x80;
pub const IN_CREATE: u32 = 0x100;
pub const IN_ATTRIB: u32 = 0x4;
pub const IN_DELETE: u32 = 0x200;

pub fn inotify_init() -> Result<i32> {
    unsafe { syscall(nr::INOTIFY_INIT1, O_NONBLOCK | O_CLOEXEC, 0, 0).map(|f| f as i32) }
}
pub fn inotify_add_watch(fd: i32, path: &str, mask: u32) -> Result<i32> {
    let p = CPath::new(path);
    unsafe { syscall(nr::INOTIFY_ADD_WATCH, fd as usize, p.ptr(), mask as usize).map(|w| w as i32) }
}
/// Liest alle anstehenden inotify-Ereignisse weg; gibt die betroffenen Dateinamen zurück.
pub fn inotify_drain(fd: i32) -> Vec<String> {
    let mut names = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = read(fd, &mut buf) {
        if n == 0 {
            break;
        }
        let mut off = 0;
        while off + 16 <= n {
            let len = u32::from_ne_bytes(buf[off + 12..off + 16].try_into().unwrap()) as usize;
            let name = &buf[off + 16..(off + 16 + len).min(n)];
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            names.push(String::from_utf8_lossy(&name[..end]).into_owned());
            off += 16 + len;
        }
    }
    names
}

// ---------------------------------------------------------------- System

pub const MS_NOSUID: usize = 2;
pub const MS_NODEV: usize = 4;
pub const MS_NOEXEC: usize = 8;
pub const MS_NOATIME: usize = 1024;
pub const MS_BIND: usize = 4096;
pub const MS_REMOUNT: usize = 32;
pub const MS_REC: usize = 16384;
pub const MS_PRIVATE: usize = 1 << 18;
/// Neues vom Original übernehmen, aber nichts zurückgeben
pub const MS_SLAVE: usize = 1 << 19;
pub const MS_SHARED: usize = 1 << 20;
pub const CLONE_NEWNS: usize = 0x20000;
pub const MS_RDONLY: usize = 1;
pub const MNT_DETACH: usize = 2;

pub fn mount(src: &str, target: &str, fstype: &str, flags: usize, data: &str) -> Result<usize> {
    let (s, t, f, d) = (CPath::new(src), CPath::new(target), CPath::new(fstype), CPath::new(data));
    unsafe { syscall6(nr::MOUNT, s.ptr(), t.ptr(), f.ptr(), flags, d.ptr(), 0) }
}
pub fn umount(target: &str, flags: usize) -> Result<usize> {
    let t = CPath::new(target);
    unsafe { syscall(nr::UMOUNT2, t.ptr(), flags, 0) }
}
pub fn swapon(path: &str) -> Result<usize> {
    let p = CPath::new(path);
    unsafe { syscall(nr::SWAPON, p.ptr(), 0, 0) }
}
/// Freier und gesamter Platz des Dateisystems, in dem `path` liegt (Bytes)
pub fn disk_space(path: &str) -> Option<(u64, u64)> {
    // struct statfs: Art, Blockgröße, Blöcke, frei, frei für Benutzer, …
    let mut b = [0u64; 32];
    let p = CPath::new(path);
    unsafe { syscall(nr::STATFS, p.ptr(), b.as_mut_ptr() as usize, 0).ok()? };
    Some((b[4].checked_mul(b[1])?, b[2].checked_mul(b[1])?)).filter(|s| s.1 > 0)
}

pub fn sync() {
    unsafe {
        let _ = syscall(nr::SYNC, 0, 0, 0);
    }
}
pub fn sethostname(name: &str) -> Result<usize> {
    unsafe { syscall(nr::SETHOSTNAME, name.as_ptr() as usize, name.len(), 0) }
}

const REBOOT_MAGIC1: usize = 0xfee1dead;
const REBOOT_MAGIC2: usize = 672274793;
pub const RB_AUTOBOOT: usize = 0x01234567;
pub const RB_POWER_OFF: usize = 0x4321fedc;
pub const RB_DISABLE_CAD: usize = 0;
pub fn reboot(cmd: usize) -> Result<usize> {
    unsafe { syscall6(nr::REBOOT, REBOOT_MAGIC1, REBOOT_MAGIC2, cmd, 0, 0, 0) }
}

// ---------------------------------------------------------------- Zeit

pub const CLOCK_REALTIME: usize = 0;
pub const CLOCK_MONOTONIC: usize = 1;
/// Wie MONOTONIC, zählt aber auch im Ruhemodus weiter
pub const CLOCK_BOOTTIME: usize = 7;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timespec {
    pub sec: i64,
    pub nsec: i64,
}
pub fn clock_gettime(clock: usize) -> Timespec {
    let mut t = Timespec::default();
    unsafe {
        let _ = syscall(nr::CLOCK_GETTIME, clock, &mut t as *mut Timespec as usize, 0);
    }
    t
}
/// Uhr stellen (braucht root bzw. CAP_SYS_TIME).
pub fn clock_settime(clock: usize, t: &Timespec) -> Result<usize> {
    unsafe { syscall(nr::CLOCK_SETTIME, clock, t as *const Timespec as usize, 0) }
}
pub fn timerfd_create() -> Result<i32> {
    unsafe { syscall(nr::TIMERFD_CREATE, CLOCK_MONOTONIC, O_NONBLOCK | O_CLOEXEC, 0).map(|f| f as i32) }
}
/// Einmaliger Timer in `ns` Nanosekunden (0 = aus).
pub fn timerfd_set(fd: i32, ns: u64) {
    let spec = [
        Timespec::default(),
        Timespec { sec: (ns / 1_000_000_000) as i64, nsec: (ns % 1_000_000_000) as i64 },
    ];
    unsafe {
        let _ = syscall6(nr::TIMERFD_SETTIME, fd as usize, 0, spec.as_ptr() as usize, 0, 0, 0);
    }
}

// ---------------------------------------------------------------- poll

pub const POLLIN: i16 = 1;
pub const POLLOUT: i16 = 4;
pub const POLLERR: i16 = 8;
pub const POLLHUP: i16 = 16;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PollFd {
    pub fd: i32,
    pub events: i16,
    pub revents: i16,
}
impl PollFd {
    pub fn new(fd: i32) -> Self {
        PollFd { fd, events: POLLIN, revents: 0 }
    }
    pub fn readable(&self) -> bool {
        self.revents & POLLIN != 0
    }
    pub fn hangup(&self) -> bool {
        self.revents & (POLLHUP | POLLERR) != 0
    }
}
/// Gibt die Anzahl bereiter Dateideskriptoren zurück; `timeout_ms < 0` wartet unbegrenzt.
pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> Result<usize> {
    #[cfg(not(target_arch = "aarch64"))]
    return unsafe { syscall(nr::POLL, fds.as_mut_ptr() as usize, fds.len(), timeout_ms as isize as usize) };
    #[cfg(target_arch = "aarch64")]
    {
        let ts: [i64; 2] = [(timeout_ms / 1000) as i64, (timeout_ms % 1000) as i64 * 1_000_000];
        let tp = if timeout_ms < 0 { 0 } else { ts.as_ptr() as usize };
        unsafe { syscall6(nr::PPOLL, fds.as_mut_ptr() as usize, fds.len(), tp, 0, 8, 0) }
    }
}

// ---------------------------------------------------------------- Sockets

pub const AF_UNIX: usize = 1;
pub const AF_NETLINK: usize = 16;
pub const SOCK_STREAM: usize = 1;
pub const SOCK_DGRAM: usize = 2;
pub const SOCK_NONBLOCK: usize = O_NONBLOCK;
pub const SOCK_CLOEXEC: usize = O_CLOEXEC;
pub const NETLINK_KOBJECT_UEVENT: usize = 15;
pub const SOL_SOCKET: usize = 1;
pub const SO_PASSCRED: usize = 16;
pub const SCM_RIGHTS: i32 = 1;
pub const SCM_CREDENTIALS: i32 = 2;
pub const MSG_DONTWAIT: usize = 0x40;
pub const MSG_NOSIGNAL: usize = 0x4000;
pub const MSG_CMSG_CLOEXEC: usize = 0x40000000;

pub const AF_INET: usize = 2;
pub const AF_PACKET: usize = 17;
pub const NETLINK_ROUTE: usize = 0;

/// Bindet einen Socket an eine beliebige Adressstruktur.
pub fn bind_raw<T>(fd: i32, addr: &T) -> Result<usize> {
    unsafe { syscall(nr::BIND, fd as usize, addr as *const T as usize, size_of::<T>()) }
}

/// Sendet ein Datagramm an eine beliebige Adressstruktur.
pub fn sendto_raw<T>(fd: i32, data: &[u8], addr: &T) -> Result<usize> {
    unsafe { syscall6(nr::SENDTO, fd as usize, data.as_ptr() as usize, data.len(), MSG_NOSIGNAL, addr as *const T as usize, size_of::<T>()) }
}

/// setsockopt mit beliebigem Wert (z. B. Gerätename für SO_BINDTODEVICE).
pub fn setsockopt_bytes(fd: i32, level: usize, opt: usize, val: &[u8]) -> Result<usize> {
    unsafe { syscall6(nr::SETSOCKOPT, fd as usize, level, opt, val.as_ptr() as usize, val.len(), 0) }
}

pub fn socket(domain: usize, ty: usize, proto: usize) -> Result<i32> {
    unsafe { syscall(nr::SOCKET, domain, ty, proto).map(|f| f as i32) }
}
/// Verbundenes Socket-Paar (für Kind-Prozesse wie Xwayland)
pub fn socketpair(domain: usize, ty: usize) -> Result<(i32, i32)> {
    let mut fds = [0i32; 2];
    unsafe { syscall6(nr::SOCKETPAIR, domain, ty, 0, fds.as_mut_ptr() as usize, 0, 0)? };
    Ok((fds[0], fds[1]))
}
/// Prozessnummer am anderen Ende eines Unix-Sockets (SO_PEERCRED)
pub fn peer_pid(fd: i32) -> Option<i32> {
    peer(fd).map(|p| p.0)
}
/// Prozess und Benutzer am anderen Ende eines Unix-Sockets
pub fn peer(fd: i32) -> Option<(i32, u32)> {
    let mut cred = [0i32; 3];
    let mut len: u32 = 12;
    unsafe { syscall6(nr::GETSOCKOPT, fd as usize, 1, 17, cred.as_mut_ptr() as usize, &mut len as *mut u32 as usize, 0) }.ok()?;
    (cred[0] > 0).then_some((cred[0], cred[1] as u32))
}
pub fn setsockopt_int(fd: i32, level: usize, opt: usize, val: i32) -> Result<usize> {
    unsafe { syscall6(nr::SETSOCKOPT, fd as usize, level, opt, &val as *const i32 as usize, 4, 0) }
}

#[repr(C)]
struct SockaddrNl {
    family: u16,
    pad: u16,
    pid: u32,
    groups: u32,
}

#[repr(C)]
pub struct SockaddrUn {
    pub family: u16,
    pub path: [u8; 108],
}
impl SockaddrUn {
    pub fn new(path: &str) -> Self {
        let mut a = SockaddrUn { family: AF_UNIX as u16, path: [0; 108] };
        for (i, b) in path.bytes().enumerate().take(107) {
            a.path[i] = b;
        }
        a
    }
}

pub fn bind_netlink(fd: i32, groups: u32) -> Result<usize> {
    let a = SockaddrNl { family: AF_NETLINK as u16, pad: 0, pid: 0, groups };
    unsafe { syscall(nr::BIND, fd as usize, &a as *const _ as usize, size_of::<SockaddrNl>()) }
}
pub fn bind_unix(fd: i32, path: &str) -> Result<usize> {
    let a = SockaddrUn::new(path);
    unsafe { syscall(nr::BIND, fd as usize, &a as *const _ as usize, size_of::<SockaddrUn>()) }
}
pub fn connect_unix(fd: i32, path: &str) -> Result<usize> {
    let a = SockaddrUn::new(path);
    unsafe { syscall(nr::CONNECT, fd as usize, &a as *const _ as usize, size_of::<SockaddrUn>()) }
}
pub fn listen(fd: i32, backlog: usize) -> Result<usize> {
    unsafe { syscall(nr::LISTEN, fd as usize, backlog, 0) }
}
pub fn accept(fd: i32) -> Result<i32> {
    unsafe { syscall6(nr::ACCEPT4, fd as usize, 0, 0, SOCK_CLOEXEC | SOCK_NONBLOCK, 0, 0).map(|f| f as i32) }
}
pub fn recv(fd: i32, buf: &mut [u8]) -> Result<usize> {
    read(fd, buf)
}
/// Sendet ein Datagramm an einen Unix-Socket-Pfad.
pub fn sendto_unix(fd: i32, data: &[u8], path: &str) -> Result<usize> {
    let a = SockaddrUn::new(path);
    unsafe {
        syscall6(nr::SENDTO, fd as usize, data.as_ptr() as usize, data.len(), MSG_NOSIGNAL, &a as *const _ as usize, size_of::<SockaddrUn>())
    }
}

#[repr(C)]
struct IoVec {
    base: usize,
    len: usize,
}
#[repr(C)]
struct MsgHdr {
    name: usize,
    namelen: u32,
    iov: *mut IoVec,
    iovlen: usize,
    control: usize,
    controllen: usize,
    flags: i32,
}
const CMSG_HDR: usize = 16; // len (usize) + level (i32) + type (i32)

fn cmsg_align(n: usize) -> usize {
    (n + 7) & !7
}

/// Ergebnis von `recvmsg`: gelesene Bytes, übergebene Dateideskriptoren und ggf. die UID.
pub struct Received {
    pub len: usize,
    pub fds: Vec<i32>,
    pub uid: Option<u32>,
    /// Absenderadresse (für Antworten auf Datagramm-Sockets)
    pub addr: [u8; 112],
    pub addrlen: usize,
}

/// Empfängt Daten samt Zusatzdaten (Dateideskriptoren, Absender-Rechte).
pub fn recvmsg(fd: i32, buf: &mut [u8]) -> Result<Received> {
    let mut cbuf = [0u64; 32]; // 256 Byte, 8-Byte-ausgerichtet
    let mut addr = [0u8; 112];
    let mut iov = IoVec { base: buf.as_mut_ptr() as usize, len: buf.len() };
    let mut msg = MsgHdr {
        name: addr.as_mut_ptr() as usize,
        namelen: addr.len() as u32,
        iov: &mut iov,
        iovlen: 1,
        control: cbuf.as_mut_ptr() as usize,
        controllen: core::mem::size_of_val(&cbuf),
        flags: 0,
    };
    let n = unsafe { syscall(nr::RECVMSG, fd as usize, &mut msg as *mut MsgHdr as usize, MSG_CMSG_CLOEXEC | MSG_DONTWAIT)? };
    let mut out = Received { len: n, fds: Vec::new(), uid: None, addr, addrlen: (msg.namelen as usize).min(112) };
    let control = unsafe { core::slice::from_raw_parts(cbuf.as_ptr() as *const u8, msg.controllen) };
    let mut off = 0;
    while off + CMSG_HDR <= control.len() {
        let len = usize::from_ne_bytes(control[off..off + 8].try_into().unwrap());
        let level = i32::from_ne_bytes(control[off + 8..off + 12].try_into().unwrap());
        let ty = i32::from_ne_bytes(control[off + 12..off + 16].try_into().unwrap());
        if len < CMSG_HDR || off + len > control.len() {
            break;
        }
        let data = &control[off + CMSG_HDR..off + len];
        if level == SOL_SOCKET as i32 && ty == SCM_RIGHTS {
            for c in data.chunks_exact(4) {
                out.fds.push(i32::from_ne_bytes(c.try_into().unwrap()));
            }
        } else if level == SOL_SOCKET as i32 && ty == SCM_CREDENTIALS && data.len() >= 12 {
            out.uid = Some(u32::from_ne_bytes(data[4..8].try_into().unwrap()));
        }
        off += cmsg_align(len);
    }
    Ok(out)
}

/// Sendet Daten und optional Dateideskriptoren (SCM_RIGHTS).
pub fn sendmsg(fd: i32, data: &[u8], fds: &[i32]) -> Result<usize> {
    let mut cbuf = [0u64; 16];
    let mut iov = IoVec { base: data.as_ptr() as usize, len: data.len() };
    let mut controllen = 0;
    if !fds.is_empty() {
        let fds = &fds[..fds.len().min(28)];
        let len = CMSG_HDR + fds.len() * 4;
        let c = unsafe { core::slice::from_raw_parts_mut(cbuf.as_mut_ptr() as *mut u8, 128) };
        c[0..8].copy_from_slice(&len.to_ne_bytes());
        c[8..12].copy_from_slice(&(SOL_SOCKET as i32).to_ne_bytes());
        c[12..16].copy_from_slice(&SCM_RIGHTS.to_ne_bytes());
        for (i, f) in fds.iter().enumerate() {
            c[16 + i * 4..20 + i * 4].copy_from_slice(&f.to_ne_bytes());
        }
        controllen = cmsg_align(len);
    }
    let msg = MsgHdr {
        name: 0,
        namelen: 0,
        iov: &mut iov,
        iovlen: 1,
        control: if controllen > 0 { cbuf.as_mut_ptr() as usize } else { 0 },
        controllen,
        flags: 0,
    };
    unsafe { syscall(nr::SENDMSG, fd as usize, &msg as *const MsgHdr as usize, MSG_NOSIGNAL | MSG_DONTWAIT) }
}

/// Grenze für offene Dateien setzen (wird an alle Kindprozesse vererbt)
pub fn set_nofile(soft: u64, hard: u64) -> Result<usize> {
    const RLIMIT_NOFILE: usize = 7;
    let lim = [soft, hard];
    unsafe { syscall6(nr::PRLIMIT64, 0, RLIMIT_NOFILE, lim.as_ptr() as usize, 0, 0, 0) }
}

/// Kernel-Uevents (Geräte-Hotplug) abonnieren.
pub fn uevent_socket() -> Result<i32> {
    let fd = socket(AF_NETLINK, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, NETLINK_KOBJECT_UEVENT)?;
    if let Err(e) = bind_netlink(fd, 1) {
        close(fd);
        return Err(e);
    }
    Ok(fd)
}

/// Null-initialisierte POD-Struktur (für ioctl-Argumente).
pub fn zeroed_pod<T>() -> T {
    unsafe { zeroed() }
}

// ---------------------------------------------------------------- ioctl-Kodierung

pub const fn ioc(dir: usize, ty: u8, nr: u8, size: usize) -> usize {
    (dir << 30) | (size << 16) | ((ty as usize) << 8) | nr as usize
}
pub const fn io(ty: u8, nr: u8) -> usize {
    ioc(0, ty, nr, 0)
}
pub const fn iow(ty: u8, nr: u8, size: usize) -> usize {
    ioc(1, ty, nr, size)
}
pub const fn ior(ty: u8, nr: u8, size: usize) -> usize {
    ioc(2, ty, nr, size)
}
pub const fn iowr(ty: u8, nr: u8, size: usize) -> usize {
    ioc(3, ty, nr, size)
}

// ---------------------------------------------------------------- Antworten auf Datagramme

/// Antwort an den Absender eines empfangenen Datagramms schicken.
pub fn reply(fd: i32, data: &[u8], to: &Received) -> Result<usize> {
    if to.addrlen <= 2 {
        return Err(Errno(107)); // ENOTCONN: Absender hat keine Adresse
    }
    unsafe { syscall6(nr::SENDTO, fd as usize, data.as_ptr() as usize, data.len(), MSG_NOSIGNAL | MSG_DONTWAIT, to.addr.as_ptr() as usize, to.addrlen) }
}

/// Unix-Datagramm-Socket mit automatisch vergebener (abstrakter) Adresse, damit ein
/// Dienst antworten kann.
pub fn autobound_dgram() -> Result<i32> {
    let fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0)?;
    let family = AF_UNIX as u16;
    if let Err(e) = unsafe { syscall(nr::BIND, fd as usize, &family as *const u16 as usize, 2) } {
        close(fd);
        return Err(e);
    }
    Ok(fd)
}

/// Anfrage an einen Datagramm-Dienst schicken und auf die Antwort warten.
pub fn request(path: &str, data: &[u8], timeout_ms: i32) -> Result<Vec<u8>> {
    let fd = autobound_dgram()?;
    let r = (|| {
        let _ = setsockopt_int(fd, SOL_SOCKET, SO_PASSCRED, 1);
        sendto_unix(fd, data, path)?;
        let mut p = [PollFd::new(fd)];
        poll(&mut p, timeout_ms)?;
        if !p[0].readable() {
            return Err(Errno(110)); // ETIMEDOUT
        }
        let mut buf = vec![0u8; 512];
        let n = unsafe { syscall6(nr::RECVFROM, fd as usize, buf.as_mut_ptr() as usize, buf.len(), MSG_DONTWAIT, 0, 0)? };
        buf.truncate(n);
        Ok(buf)
    })();
    close(fd);
    r
}
