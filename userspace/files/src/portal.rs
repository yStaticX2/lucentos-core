//! Dateidienst für andere Programme (`lucent-files --dienst`).
//!
//! Browser, Flatpak-Apps und Steam fragen über den D-Bus-Sitzungsbus nach Dateien:
//!  - org.freedesktop.impl.portal.FileChooser: „Öffnen“ und „Speichern unter“ – xdg-desktop-portal
//!    reicht die Wünsche der Apps hierher weiter, wir zeigen dafür unser Auswahlfenster.
//!  - org.freedesktop.FileManager1: „Im Ordner anzeigen“, „Lokale Dateien durchsuchen“.
//! D-Bus sprechen wir selbst, ohne fremde Bibliothek; nötig ist nur ein kleiner Teil davon.

use std::collections::HashMap;
use lsys::dbus::*;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use crate::tray::{self, Out, Tray};

const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const MANAGER: &str = "org.freedesktop.FileManager1";
const NAMES: [&str; 4] = ["org.freedesktop.impl.portal.desktop.lucent", MANAGER, tray::NOTES, tray::WATCHER];

struct Bus {
    out: Mutex<(UnixStream, u32)>,
    /// Offene Auswahlfenster nach Anfrage, damit die App sie schließen kann
    open: Mutex<HashMap<String, u32>>,
}

impl Bus {
    fn send(&self, kind: u8, fields: &[(u8, &str, &str)], reply: u32, sig: &str, body: &[u8]) -> u32 {
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        o.1 += 1;
        let m = frame(kind, o.1, fields, reply, sig, body);
        let _ = o.0.write_all(&m);
        o.1
    }

    fn call(&self, member: &str, sig: &str, body: &[u8]) {
        self.send(1, &[(1, "o", "/org/freedesktop/DBus"), (6, "s", "org.freedesktop.DBus"), (2, "s", "org.freedesktop.DBus"), (3, "s", member)], 0, sig, body);
    }

    /// Ein anderes Programm etwas fragen; liefert die Nummer der Nachricht
    fn ask(&self, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> u32 {
        self.send(1, &[(1, "o", path), (6, "s", dest), (2, "s", iface), (3, "s", member)], 0, sig, body)
    }

    fn reply(&self, to: &Msg, sig: &str, body: &[u8]) {
        if to.flags & 1 == 0 {
            self.send(2, &[(6, "s", &to.sender)], to.serial, sig, body);
        }
    }

    fn error(&self, to: &Msg) {
        if to.flags & 1 == 0 {
            let mut b = Vec::new();
            put_str(&mut b, "Unbekannte Methode");
            self.send(3, &[(6, "s", &to.sender), (4, "s", "org.freedesktop.DBus.Error.UnknownMethod")], to.serial, "s", &b);
        }
    }
}

/// Antwort des Portals: 0 = gewählt, 1 = abgebrochen; dazu die Adressen
fn chosen(uris: &[String]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend((uris.is_empty() as u32).to_le_bytes());
    let at = b.len();
    b.extend([0; 4]);
    pad(&mut b, 8);
    let start = b.len();
    if !uris.is_empty() {
        put_str(&mut b, "uris");
        put_sig(&mut b, "as");
        put_strs(&mut b, uris);
        pad(&mut b, 8);
        put_str(&mut b, "writable");
        put_sig(&mut b, "b");
        pad(&mut b, 4);
        b.extend(1u32.to_le_bytes());
    }
    let n = (b.len() - start) as u32;
    b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    b
}

/// Endungen zu einem Dateityp; leer = unbekannt, dann alles zeigen
fn mime_globs(m: &str) -> &'static [&'static str] {
    match m {
        "image/*" => &["*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.bmp", "*.svg", "*.avif", "*.heic", "*.tif", "*.tiff", "*.ico"],
        "audio/*" => &["*.mp3", "*.flac", "*.ogg", "*.opus", "*.wav", "*.m4a", "*.aac"],
        "video/*" => &["*.mp4", "*.mkv", "*.webm", "*.mov", "*.avi", "*.m4v"],
        "image/png" => &["*.png"],
        "image/jpeg" => &["*.jpg", "*.jpeg"],
        "image/gif" => &["*.gif"],
        "image/webp" => &["*.webp"],
        "image/svg+xml" => &["*.svg"],
        "video/mp4" => &["*.mp4", "*.m4v"],
        "video/webm" => &["*.webm"],
        "audio/mpeg" => &["*.mp3"],
        "application/pdf" => &["*.pdf"],
        "application/zip" => &["*.zip"],
        "application/json" => &["*.json"],
        "text/plain" => &["*.txt", "*.log", "*.md"],
        "text/html" => &["*.html", "*.htm"],
        "text/csv" => &["*.csv"],
        _ => &[],
    }
}

/// Wünsche der App als Argumente für das Auswahlfenster
fn chooser_args(member: &str, title: &str, o: &V) -> Vec<String> {
    let yes = |k: &str| o.get(k) == Some(&V::N(1));
    let kind = match member {
        "SaveFile" => "speichern",
        "SaveFiles" => "ordner",
        _ if yes("directory") => "ordner",
        _ => "oeffnen",
    };
    let mut a = vec!["--waehlen".to_string(), kind.into(), format!("titel={title}")];
    if yes("multiple") {
        a.push("mehrere".into());
    }
    if let Some(l) = o.get("accept_label").and_then(V::str) {
        a.push(format!("knopf={}", l.replace('_', "")));
    }
    let file = o.get("current_file").and_then(V::path);
    if let Some(d) = file.as_ref().and_then(|f| f.parent().map(Path::to_path_buf)).or_else(|| o.get("current_folder").and_then(V::path)) {
        a.push(format!("ordner={}", d.display()));
    }
    if let Some(n) = o.get("current_name").and_then(V::str).map(String::from).or_else(|| file.and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))) {
        a.push(format!("name={n}"));
    }
    let current = o.get("current_filter").and_then(|f| f.list().first()).and_then(V::str);
    for f in o.get("filters").map(V::list).unwrap_or(&[]) {
        let [V::S(name), rules] = f.list() else { continue };
        let mut globs = Vec::new();
        for r in rules.list() {
            match r.list() {
                [V::N(0), V::S(g)] => globs.push(g.as_str()),
                [V::N(_), V::S(m)] => match mime_globs(m) {
                    [] => globs.push("*"),
                    v => globs.extend(v),
                },
                _ => {}
            }
        }
        a.push(format!("{}={name}\t{}", if current == Some(name) { "filter!" } else { "filter" }, globs.join("\t")));
    }
    a
}

fn own(args: &[String]) -> std::io::Result<Child> {
    Command::new("/proc/self/exe").args(args).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()
}

/// Auswahlfenster zeigen und das Ergebnis melden (eigener Thread je Anfrage)
fn choose(bus: Arc<Bus>, m: Msg) {
    let empty = V::L(Vec::new());
    let handle = m.args.first().and_then(V::str).unwrap_or("").to_string();
    let opts = m.args.get(4).unwrap_or(&empty);
    let mut out = Vec::new();
    match own(&chooser_args(&m.member, m.args.get(3).and_then(V::str).unwrap_or(""), opts)) {
        Ok(mut c) => {
            bus.open.lock().unwrap_or_else(|e| e.into_inner()).insert(handle.clone(), c.id());
            if let Some(o) = &mut c.stdout {
                let _ = o.read_to_end(&mut out);
            }
            // Erst austragen, dann abholen: die Nummer gehört danach vielleicht einem anderen
            bus.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle);
            let _ = c.wait();
        }
        Err(e) => eprintln!("lucent-files: {e}"),
    }
    let mut uris: Vec<String> = String::from_utf8_lossy(&out).split('\0').filter_map(|u| from_uri(u).map(|_| u.to_string())).collect();
    if m.member == "SaveFiles" {
        // Gewählt wurde ein Ordner; darin bekommt jede Datei einen freien Namen
        let dir = uris.first().and_then(|u| from_uri(u));
        uris = dir.map(|d| opts.get("files").map(V::list).unwrap_or(&[]).iter().filter_map(V::path).filter_map(|f| f.file_name().map(|n| uri(&lucent_pack::archive::free_name(&d, &n.to_string_lossy())))).collect()).unwrap_or_default();
    }
    bus.reply(&m, "ua{sv}", &chosen(&uris));
}

/// „Im Ordner anzeigen“ und „Ordner öffnen“
fn show(m: &Msg) {
    for u in m.args.first().map(V::list).unwrap_or(&[]).iter().filter_map(V::str).take(5) {
        let Some(p) = from_uri(u) else { continue };
        let mut a = vec![p.to_string_lossy().into_owned()];
        if m.member == "ShowItems" {
            a.insert(0, "--zeigen".into());
        }
        if let Ok(mut c) = own(&a) {
            std::thread::spawn(move || c.wait());
        }
    }
}

fn serve(sock: &Path) -> std::io::Result<()> {
    let mut s = connect(sock)?;
    let bus = Arc::new(Bus { out: Mutex::new((s.try_clone()?, 0)), open: Mutex::default() });
    bus.call("Hello", "", &[]);
    for n in NAMES {
        let mut b = Vec::new();
        put_str(&mut b, n);
        pad(&mut b, 4);
        b.extend(0u32.to_le_bytes());
        bus.call("RequestName", "su", &b);
    }
    // Bescheid bekommen, wenn ein Programm geht
    let mut b = Vec::new();
    put_str(&mut b, "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged'");
    bus.call("AddMatch", "s", &b);
    let tray = Arc::new(Mutex::new(Tray::default()));
    tray.lock().unwrap_or_else(|e| e.into_inner()).publish();
    if let Ok(clicks) = tray::clicks() {
        let (bus, tray) = (Arc::downgrade(&bus), tray.clone());
        std::thread::spawn(move || {
            let mut buf = [0; 256];
            while let Ok(n) = clicks.recv(&mut buf) {
                let Some(bus) = bus.upgrade() else { return };
                let msg = String::from_utf8_lossy(&buf[..n]).into_owned();
                let (key, quit) = msg.strip_prefix("!ende ").map_or((msg.as_str(), false), |k| (k, true));
                let mut t = tray.lock().unwrap_or_else(|e| e.into_inner());
                let Some((dest, path)) = t.target(key) else { continue };
                if quit {
                    let mut b = Vec::new();
                    put_str(&mut b, &dest);
                    let nr = bus.ask("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetConnectionUnixProcessID", "s", &b);
                    t.ending.insert(nr);
                } else {
                    bus.ask(&dest, &path, tray::ITEM, "Activate", "ii", &[0; 8]);
                }
            }
        });
    }
    loop {
        let Some(m) = receive(&mut s)? else { continue };
        let mut t = tray.lock().unwrap_or_else(|e| e.into_inner());
        if m.kind != 1 {
            if m.kind == 4 && m.member == "NameOwnerChanged" && m.sender == "org.freedesktop.DBus" {
                if let [V::S(name), _, V::S(new)] = m.args.as_slice() {
                    if new.is_empty() {
                        t.gone(name);
                    }
                }
            } else {
                t.answer(&m);
            }
            continue;
        }
        if let Some(out) = t.handle(&m) {
            for o in out {
                match o {
                    Out::Reply(sig, body) => bus.reply(&m, sig, &body),
                    Out::Ask(key, member) => {
                        let Some((dest, path)) = t.target(&key) else { continue };
                        let mut b = Vec::new();
                        put_str(&mut b, tray::ITEM);
                        let n = bus.ask(&dest, &path, "org.freedesktop.DBus.Properties", &member, "s", &b);
                        t.asked.insert(n, key);
                    }
                }
            }
            continue;
        }
        drop(t);
        match (m.iface.as_str(), m.member.as_str()) {
            (CHOOSER, "OpenFile" | "SaveFile" | "SaveFiles") => {
                let bus = bus.clone();
                std::thread::spawn(move || choose(bus, m));
            }
            ("org.freedesktop.impl.portal.Request", "Close") => {
                if let Some(&pid) = bus.open.lock().unwrap_or_else(|e| e.into_inner()).get(&m.path) {
                    let _ = lsys::kill(pid as i32, lsys::SIGTERM);
                }
                bus.reply(&m, "", &[]);
            }
            (MANAGER, "ShowItems" | "ShowFolders") => {
                show(&m);
                bus.reply(&m, "", &[]);
            }
            ("org.freedesktop.DBus.Peer", "Ping") => bus.reply(&m, "", &[]),
            _ => bus.error(&m),
        }
    }
}

/// Auf den Sitzungsbus warten (er startet mit der ersten App) und bedienen, solange er läuft
pub fn run() -> ! {
    loop {
        let sock = wait_session();
        if sock.exists() {
            if let Err(e) = serve(&sock) {
                if e.kind() != std::io::ErrorKind::UnexpectedEof {
                    eprintln!("lucent-files: Sitzungsbus: {e}");
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(v: &[(&str, V)]) -> V {
        V::L(v.iter().map(|(k, v)| V::L(vec![V::S(k.to_string()), v.clone()])).collect())
    }

    #[test]
    fn nachricht_hin_und_zurueck() {
        let body = chosen(&["file:///a%20b".into(), "file:///c".into()]);
        let m = frame(2, 7, &[(6, "s", ":1.5")], 9, "ua{sv}", &body);
        let m = parse(&m[..16], &m[16..], body.len()).unwrap();
        assert_eq!((m.kind, m.serial), (2, 7));
        assert_eq!(m.args[0], V::N(0));
        assert_eq!(m.args[1].get("uris").unwrap().list(), [V::S("file:///a%20b".into()), V::S("file:///c".into())]);
        assert_eq!(m.args[1].get("writable"), Some(&V::N(1)));
        // Abgebrochen: leeres Wörterbuch
        let body = chosen(&[]);
        let m = frame(2, 1, &[], 3, "ua{sv}", &body);
        assert_eq!(parse(&m[..16], &m[16..], body.len()).unwrap().args, [V::N(1), V::L(Vec::new())]);
    }

    #[test]
    fn wuensche_der_app() {
        let filter = V::L(vec![V::S("Bilder".into()), V::L(vec![V::L(vec![V::N(1), V::S("image/png".into())]), V::L(vec![V::N(0), V::S("*.xcf".into())])])]);
        let bytes = |s: &str| V::L(s.bytes().chain([0]).map(|b| V::N(b as u64)).collect());
        let o = dict(&[("multiple", V::N(1)), ("filters", V::L(vec![filter.clone()])), ("current_filter", filter), ("current_folder", bytes("/home/lucent/Bilder"))]);
        assert_eq!(chooser_args("OpenFile", "Hochladen", &o), ["--waehlen", "oeffnen", "titel=Hochladen", "mehrere", "ordner=/home/lucent/Bilder", "filter!=Bilder\t*.png\t*.xcf"]);
        let o = dict(&[("current_name", V::S("a.zip".into())), ("accept_label", V::S("_Sichern".into()))]);
        assert_eq!(chooser_args("SaveFile", "", &o), ["--waehlen", "speichern", "titel=", "knopf=Sichern", "name=a.zip"]);
    }
}
