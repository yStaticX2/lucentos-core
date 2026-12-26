//! Ist die letzte App zu, laufen ihre Hilfsdienste sonst bis zum Ausschalten weiter: Xwayland,
//! die Portale, die Bedienungshilfen, die Helfer von Flatpak. Hier werden sie beendet, sobald
//! niemand sie mehr braucht. Beim nächsten Bedarf starten sie von selbst wieder (Xwayland über
//! seinen Socket, die anderen über D-Bus).

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

/// Gehört zum laufenden System oder stört nicht: bleibt, hält das Aufräumen aber nicht auf.
/// Namen aus /proc sind auf 15 Zeichen gekürzt.
const STAYS: [&str; 17] = [
    "lucent-shell", "lucent-gpu", "lucent-files", "lucent-net", "init", "dbus-daemon", "pipewire", "wireplumber", "pipewire-pulse", "dconf-service",
    // Halten Kennwörter oder eingehängte Ordner
    "gnome-keyring-d", "ssh-agent", "gpg-agent", "gvfsd", "gvfsd-fuse", "fusermount3", "rclone",
];
/// Nur für Apps da
const HELPERS: [&str; 8] = ["Xwayland", "xdg-desktop-por", "xdg-document-po", "xdg-permission-", "at-spi-bus-laun", "at-spi2-registr", "flatpak-session", "p11-kit-server"];

#[derive(Clone, Debug, PartialEq)]
struct Proc {
    pid: i32,
    ppid: i32,
    name: String,
}

/// „PID (Name) Zustand PPID …“; der Name darf Klammern und Leerzeichen enthalten
fn parse(stat: &str) -> Option<Proc> {
    let (a, b) = (stat.find('(')?, stat.rfind(')')?);
    let mut rest = stat.get(b + 1..)?.split_whitespace();
    if rest.next()? == "Z" {
        return None; // schon beendet
    }
    Some(Proc { pid: stat[..a].trim().parse().ok()?, ppid: rest.next()?.parse().ok()?, name: stat.get(a + 1..b)?.to_string() })
}

/// Eigene Prozesse. Die von root (Bluetooth, Netz) gehen uns nichts an.
fn procs() -> Vec<Proc> {
    use std::os::unix::fs::MetadataExt;
    let me = lsys::getuid();
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(|c: char| c.is_ascii_digit()))
        .filter(|e| e.metadata().is_ok_and(|m| m.uid() == me))
        .filter_map(|e| parse(&std::fs::read_to_string(e.path().join("stat")).ok()?))
        .collect()
}

/// Was übrig ist. None: Es läuft noch ein anderes Programm (Steam im Hintergrund, ein Befehl aus
/// dem Terminal, ein startendes `lucent-box`), das die Dienste vielleicht braucht.
fn leftovers(all: &[Proc]) -> Option<Vec<i32>> {
    let mut v = Vec::new();
    for p in all {
        let helper = HELPERS.contains(&p.name.as_str())
            // Eigener D-Bus der Bedienungshilfen
            || p.name == "dbus-daemon" && all.iter().any(|q| q.pid == p.ppid && q.name == "at-spi-bus-laun");
        if helper {
            v.push(p.pid);
        } else if !STAYS.contains(&p.name.as_str()) {
            return None;
        }
    }
    v.sort_unstable();
    Some(v)
}

static OPEN: AtomicBool = AtomicBool::new(false);
static DIRTY: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);

/// In jeder Runde der Hauptschleife. true: gerade aufgeräumt, Vorräte können auch weg.
pub fn tick(open: bool, minute: bool) -> bool {
    let was = OPEN.swap(open, SeqCst);
    if open {
        DIRTY.store(true, SeqCst);
        DONE.store(false, SeqCst);
        return false;
    }
    if DIRTY.load(SeqCst) && (was || minute) && !RUNNING.swap(true, SeqCst) {
        // Gleich nach dem Schließen öfter nachsehen: Manche App braucht etwas zum Beenden
        let tries = if was { 10 } else { 1 };
        std::thread::spawn(move || {
            work(tries);
            RUNNING.store(false, SeqCst);
        });
    }
    DONE.swap(false, SeqCst)
}

fn work(tries: u32) {
    std::thread::sleep(Duration::from_secs(3));
    for _ in 0..tries {
        let first = leftovers(&procs());
        std::thread::sleep(Duration::from_secs(3));
        if OPEN.load(SeqCst) {
            return;
        }
        // Zweimal dasselbe Ergebnis: Es startet auch gerade nichts
        let Some(pids) = first.filter(|f| leftovers(&procs()).as_ref() == Some(f)) else { continue };
        DIRTY.store(false, SeqCst);
        DONE.store(true, SeqCst);
        if !pids.is_empty() {
            eprintln!("lucent-shell: keine App mehr offen, beende {} Hilfsdienste", pids.len());
        }
        for p in pids {
            let _ = lsys::kill(p, 15);
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[(i32, i32, &str)]) -> Vec<Proc> {
        names.iter().map(|&(pid, ppid, n)| Proc { pid, ppid, name: n.into() }).collect()
    }

    #[test]
    fn nur_uebrige_hilfsdienste() {
        // So sah der PC nach dem Schließen der ersten App aus
        let mut p = list(&[
            (224, 1, "lucent-shell"), (226, 1, "lucent-files"), (239, 224, "lucent-gpu"), (253, 1, "dbus-daemon"), (255, 1, "pipewire"),
            (256, 1, "wireplumber"), (257, 1, "pipewire-pulse"), (273, 1, "dconf-service"),
        ]);
        assert_eq!(leftovers(&p), Some(vec![]));
        // iCloud Drive bleibt eingehängt und hält das Aufräumen nicht auf
        p.extend(list(&[(1218, 1, "rclone")]));
        assert_eq!(leftovers(&p), Some(vec![]));
        p.extend(list(&[
            (2080, 224, "Xwayland"), (2092, 1, "xdg-desktop-por"), (2098, 1, "xdg-permission-"), (2104, 1, "xdg-document-po"), (2114, 1, "xdg-desktop-por"),
            (2122, 1, "at-spi-bus-laun"), (2128, 2122, "dbus-daemon"), (2130, 1, "at-spi2-registr"), (2137, 1, "xdg-desktop-por"), (3710, 1, "flatpak-session"), (3715, 1, "p11-kit-server"),
        ]));
        assert_eq!(leftovers(&p), Some(vec![2080, 2092, 2098, 2104, 2114, 2122, 2128, 2130, 2137, 3710, 3715]), "der D-Bus der Sitzung (253) bleibt");
        for busy in ["steam", "lucent-box", "bash", "lucent-term", "unbekannt"] {
            let mut q = p.clone();
            q.push(Proc { pid: 9000, ppid: 1, name: busy.into() });
            assert_eq!(leftovers(&q), None, "{busy}");
        }
    }

    #[test]
    fn prozesse_lesen() {
        assert_eq!(parse("12 (a (b) c) S 7 1 1"), Some(Proc { pid: 12, ppid: 7, name: "a (b) c".into() }));
        assert_eq!(parse("12 (weg) Z 7 1 1"), None);
        assert!(procs().iter().any(|p| p.pid == lsys::getpid()));
        assert!(STAYS.iter().chain(&HELPERS).all(|n| n.len() <= 15), "der Kernel kürzt auf 15 Zeichen");
    }
}
