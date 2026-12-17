//! Hilfsfunktionen von init auf Basis von `lsys` und der Standardbibliothek.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub fn log(msg: &str) {
    // Ins Kernel-Log schreiben, damit es in `dmesg` landet.
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(f, "lucent-init: {msg}");
    } else {
        eprintln!("lucent-init: {msg}");
    }
    // Mac-App (virtio-Konsole): sie erkennt daran Neustart und Ausschalten
    if cfg!(target_arch = "aarch64") {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).custom_flags(0o400).open("/dev/hvc0") {
            let _ = writeln!(f, "lucent-init: {msg}\r");
        }
    }
    // Testabbild: zusätzlich auf die serielle Konsole
    if std::path::Path::new("/etc/lucent/debug").exists() {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).custom_flags(0o400).open(if cfg!(target_arch = "aarch64") { "/dev/ttyAMA0" } else { "/dev/ttyS0" }) {
            let _ = writeln!(f, "lucent-init: {msg}\r");
        }
    }
}

/// Wichtige Meldung (z. B. beim Herunterfahren): mit hoher Priorität ins Kernel-Log, der
/// Kernel gibt sie dann selbst auf der Konsole aus – ganz ohne Terminal dazwischen.
pub fn log_crit(msg: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(f, "<2>lucent-init: {msg}");
    }
}

pub fn mount(src: &str, target: &str, fstype: &str, flags: usize, data: &str) {
    if let Err(e) = lsys::mount(src, target, fstype, flags, data) {
        if e != lsys::Errno::EBUSY {
            log(&format!("mount {target} fehlgeschlagen: {e}"));
        }
    }
}

pub fn chown(path: &str, uid: u32, gid: u32) {
    let _ = std::os::unix::fs::chown(path, Some(uid), Some(gid));
}

pub fn chmod(path: &str, mode: u32) {
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

pub fn chown_recursive(path: &str, uid: u32, gid: u32) {
    chown(path, uid, gid);
    if let Ok(entries) = std::fs::read_dir(path) {
        for e in entries.flatten() {
            let s = e.path().to_string_lossy().to_string();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                chown_recursive(&s, uid, gid);
            } else {
                chown(&s, uid, gid);
            }
        }
    }
}

/// stdin/stdout/stderr auf /dev/console legen (falls der Kernel das nicht schon tat).
pub fn attach_console() {
    if let Ok(fd) = lsys::open("/dev/console", lsys::O_RDWR | lsys::O_NOCTTY, 0) {
        for target in 0..3 {
            let _ = lsys::dup2(fd, target);
        }
        if fd > 2 {
            lsys::close(fd);
        }
    }
}

/// Liest alle anstehenden Uevents. Gibt true zurück, wenn ein relevantes Gerät dabei war.
pub fn drain_uevents(fd: i32) -> bool {
    let mut relevant = false;
    let mut buf = [0u8; 4096];
    while let Ok(n) = lsys::recv(fd, &mut buf) {
        if n == 0 {
            break;
        }
        for part in buf[..n].split(|&b| b == 0) {
            if part.starts_with(b"SUBSYSTEM=drm")
                || part.starts_with(b"SUBSYSTEM=input")
                || part.starts_with(b"SUBSYSTEM=sound")
                || part.starts_with(b"SUBSYSTEM=backlight")
            {
                relevant = true;
            }
        }
    }
    relevant
}

pub fn control_socket(path: &str) -> Option<i32> {
    let _ = std::fs::remove_file(path);
    let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_NONBLOCK | lsys::SOCK_CLOEXEC, 0).ok()?;
    if lsys::bind_unix(fd, path).is_err() {
        lsys::close(fd);
        return None;
    }
    let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
    // Jeder darf senden; init prüft die Absender-UID selbst.
    chmod(path, 0o666);
    Some(fd)
}

