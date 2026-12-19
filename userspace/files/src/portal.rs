//! Dateidienst für andere Programme (`lucent-files --dienst`).
//!
//! Browser, Flatpak-Apps und Steam fragen über den D-Bus-Sitzungsbus nach Dateien:
//!  - org.freedesktop.impl.portal.FileChooser: „Öffnen“ und „Speichern unter“ – xdg-desktop-portal
//!    reicht die Wünsche der Apps hierher weiter, wir zeigen dafür unser Auswahlfenster.
//!  - org.freedesktop.FileManager1: „Im Ordner anzeigen“, „Lokale Dateien durchsuchen“.
//! D-Bus sprechen wir selbst, ohne fremde Bibliothek; nötig ist nur ein kleiner Teil davon.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const MANAGER: &str = "org.freedesktop.FileManager1";
const NAMES: [&str; 2] = ["org.freedesktop.impl.portal.desktop.lucent", MANAGER];

/// Wert aus einer Nachricht; alle Zahlenarten fallen zusammen
#[derive(Debug, PartialEq, Clone)]
pub enum V {
    S(String),
    N(u64),
    /// Liste, Struktur oder Wörterbuch-Eintrag
    L(Vec<V>),
}

impl V {
    fn str(&self) -> Option<&str> {
        if let V::S(s) = self { Some(s) } else { None }
    }
    fn list(&self) -> &[V] {
        if let V::L(v) = self { v } else { &[] }
    }
    /// Wert aus einem Wörterbuch a{sv}
    fn get(&self, key: &str) -> Option<&V> {
        self.list().iter().find_map(|e| match e.list() {
            [k, v] if k.str() == Some(key) => Some(v),
            _ => None,
        })
    }
    /// Pfad als Bytefolge (ay, mit Nullbyte am Ende)
    fn path(&self) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let b: Vec<u8> = self.list().iter().filter_map(|v| if let V::N(n) = v { Some(*n as u8) } else { None }).take_while(|&b| b != 0).collect();
        (!b.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(b)))
    }
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl Rd<'_> {
    fn align(&mut self, n: usize) {
        self.p = self.p.div_ceil(n) * n;
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn num(&mut self, n: usize) -> Option<u64> {
        self.align(n);
        Some(self.take(n)?.iter().rev().fold(0, |a, &x| a << 8 | x as u64))
    }
    fn value(&mut self, sig: &[u8], i: &mut usize, depth: u8) -> Option<V> {
        if depth > 24 {
            return None;
        }
        let c = *sig.get(*i)?;
        *i += 1;
        Some(match c {
            b'y' => V::N(self.num(1)?),
            b'n' | b'q' => V::N(self.num(2)?),
            b'b' | b'i' | b'u' | b'h' => V::N(self.num(4)?),
            b'x' | b't' | b'd' => V::N(self.num(8)?),
            b's' | b'o' | b'g' => {
                let n = self.num(if c == b'g' { 1 } else { 4 })? as usize;
                let s = String::from_utf8_lossy(self.take(n)?).into_owned();
                self.take(1)?;
                V::S(s)
            }
            b'v' => {
                let n = self.num(1)? as usize;
                let s = self.take(n)?.to_vec();
                self.take(1)?;
                self.value(&s, &mut 0, depth + 1)?
            }
            b'(' | b'{' => {
                self.align(8);
                let mut v = Vec::new();
                while !matches!(sig.get(*i)?, b')' | b'}') {
                    v.push(self.value(sig, i, depth + 1)?);
                }
                *i += 1;
                V::L(v)
            }
            b'a' => {
                let n = self.num(4)? as usize;
                self.align(match *sig.get(*i)? {
                    b'x' | b't' | b'd' | b'(' | b'{' => 8,
                    b'y' | b'g' | b'v' => 1,
                    b'n' | b'q' => 2,
                    _ => 4,
                });
                let end = self.p.checked_add(n).filter(|&e| e <= self.b.len())?;
                let (start, mut v) = (*i, Vec::new());
                while self.p < end {
                    *i = start;
                    v.push(self.value(sig, i, depth + 1)?);
                }
                if v.is_empty() {
                    skip(sig, i)?;
                }
                V::L(v)
            }
            _ => return None,
        })
    }
}

/// Einen vollständigen Typ in der Signatur überspringen
fn skip(sig: &[u8], i: &mut usize) -> Option<()> {
    while *sig.get(*i)? == b'a' {
        *i += 1;
    }
    let mut open = 0;
    loop {
        match *sig.get(*i)? {
            b'(' | b'{' => open += 1,
            b')' | b'}' => open -= 1,
            _ => {}
        }
        *i += 1;
        if open == 0 {
            return Some(());
        }
    }
}

#[derive(Default, Debug)]
struct Msg {
    kind: u8,
    flags: u8,
    serial: u32,
    path: String,
    iface: String,
    member: String,
    sender: String,
    args: Vec<V>,
}

fn pad(b: &mut Vec<u8>, n: usize) {
    b.resize(b.len().div_ceil(n) * n, 0);
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    pad(b, 4);
    b.extend((s.len() as u32).to_le_bytes());
    b.extend(s.as_bytes());
    b.push(0);
}

fn put_sig(b: &mut Vec<u8>, s: &str) {
    b.push(s.len() as u8);
    b.extend(s.as_bytes());
    b.push(0);
}

/// Liste von Zeichenketten samt vorangestellter Länge
fn put_strs(b: &mut Vec<u8>, v: &[String]) {
    pad(b, 4);
    let at = b.len();
    b.extend([0; 4]);
    for s in v {
        put_str(b, s);
    }
    let n = (b.len() - at - 4) as u32;
    b[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn frame(kind: u8, serial: u32, fields: &[(u8, &str, &str)], reply: u32, sig: &str, body: &[u8]) -> Vec<u8> {
    let mut b = vec![b'l', kind, 0, 1];
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(serial.to_le_bytes());
    b.extend([0; 4]);
    for (code, t, v) in fields {
        pad(&mut b, 8);
        b.push(*code);
        put_sig(&mut b, t);
        put_str(&mut b, v);
    }
    if reply != 0 {
        pad(&mut b, 8);
        b.push(5);
        put_sig(&mut b, "u");
        pad(&mut b, 4);
        b.extend(reply.to_le_bytes());
    }
    if !sig.is_empty() {
        pad(&mut b, 8);
        b.push(8);
        put_sig(&mut b, "g");
        put_sig(&mut b, sig);
    }
    let n = (b.len() - 16) as u32;
    b[12..16].copy_from_slice(&n.to_le_bytes());
    pad(&mut b, 8);
    b.extend(body);
    b
}

fn parse(head: &[u8], rest: &[u8], body_len: usize) -> Option<Msg> {
    let mut all = head.to_vec();
    all.extend(rest);
    let mut r = Rd { b: &all, p: 12 };
    let mut m = Msg { kind: all[1], flags: all[2], serial: u32::from_le_bytes(all[8..12].try_into().ok()?), ..Msg::default() };
    let mut sig = String::new();
    for f in r.value(b"a(yv)", &mut 0, 0)?.list() {
        if let [V::N(code), V::S(s)] = f.list() {
            match code {
                1 => m.path = s.clone(),
                2 => m.iface = s.clone(),
                3 => m.member = s.clone(),
                7 => m.sender = s.clone(),
                8 => sig = s.clone(),
                _ => {}
            }
        }
    }
    // Ausrichtung zählt ab dem Beginn des Inhalts
    let mut r = Rd { b: &all[all.len() - body_len..], p: 0 };
    let mut i = 0;
    while i < sig.len() {
        m.args.push(r.value(sig.as_bytes(), &mut i, 0)?);
    }
    Some(m)
}

struct Bus {
    out: Mutex<(UnixStream, u32)>,
    /// Offene Auswahlfenster nach Anfrage, damit die App sie schließen kann
    open: Mutex<HashMap<String, u32>>,
}

impl Bus {
    fn send(&self, kind: u8, fields: &[(u8, &str, &str)], reply: u32, sig: &str, body: &[u8]) {
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        o.1 += 1;
        let m = frame(kind, o.1, fields, reply, sig, body);
        let _ = o.0.write_all(&m);
    }

    fn call(&self, member: &str, sig: &str, body: &[u8]) {
        self.send(1, &[(1, "o", "/org/freedesktop/DBus"), (6, "s", "org.freedesktop.DBus"), (2, "s", "org.freedesktop.DBus"), (3, "s", member)], 0, sig, body);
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

pub fn uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &c in p.as_os_str().as_bytes() {
        if c.is_ascii_alphanumeric() || b"/-._~".contains(&c) {
            s.push(c as char);
        } else {
            s.push_str(&format!("%{c:02X}"));
        }
    }
    s
}

pub fn from_uri(u: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let p = u.strip_prefix("file://").map(|r| &r[r.find('/').unwrap_or(0)..]).unwrap_or(u);
    if !p.starts_with('/') {
        return None;
    }
    let b = p.as_bytes();
    let (mut v, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        v.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(v)))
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
    let mut s = UnixStream::connect(sock)?;
    let uid: String = lsys::getuid().to_string().bytes().map(|b| format!("{b:02x}")).collect();
    s.write_all(format!("\0AUTH EXTERNAL {uid}\r\n").as_bytes())?;
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    while !line.ends_with(b"\r\n") && line.len() < 512 {
        s.read_exact(&mut b)?;
        line.push(b[0]);
    }
    if !line.starts_with(b"OK ") {
        return Err(std::io::Error::other("Anmeldung am Sitzungsbus abgelehnt"));
    }
    s.write_all(b"BEGIN\r\n")?;
    let bus = Arc::new(Bus { out: Mutex::new((s.try_clone()?, 0)), open: Mutex::default() });
    bus.call("Hello", "", &[]);
    for n in NAMES {
        let mut b = Vec::new();
        put_str(&mut b, n);
        pad(&mut b, 4);
        b.extend(0u32.to_le_bytes());
        bus.call("RequestName", "su", &b);
    }
    loop {
        let mut h = [0u8; 16];
        s.read_exact(&mut h)?;
        let n = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap()) as usize;
        let (body, fields) = (n(4), n(12));
        if h[0] != b'l' || body > 1 << 26 || fields > 1 << 20 {
            return Err(std::io::Error::other("unlesbare Nachricht"));
        }
        let mut rest = vec![0u8; fields.div_ceil(8) * 8 + body];
        s.read_exact(&mut rest)?;
        let Some(m) = parse(&h, &rest, body) else { continue };
        if m.kind != 1 {
            continue;
        }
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
    let dir = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", lsys::getuid())));
    let sock = dir.join("bus");
    loop {
        if let Ok(fd) = lsys::inotify_init() {
            let _ = lsys::inotify_add_watch(fd, &dir.to_string_lossy(), lsys::IN_CREATE | lsys::IN_MOVED_TO);
            if !sock.exists() {
                let _ = lsys::poll(&mut [lsys::PollFd::new(fd)], -1);
            }
            lsys::close(fd);
        }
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
    fn kaputte_nachrichten() {
        // Länge größer als der Inhalt, endlose Verschachtelung, unvollständige Signatur
        assert!(Rd { b: &[255, 255, 255, 255], p: 0 }.value(b"as", &mut 0, 0).is_none());
        assert!(Rd { b: &[255; 64], p: 0 }.value(b"s", &mut 0, 0).is_none());
        assert!(Rd { b: &[0; 8], p: 0 }.value(b"a(s", &mut 0, 0).is_none());
        let deep: Vec<u8> = std::iter::repeat_n(*b"\x01v\0", 60).flatten().collect();
        assert!(Rd { b: &deep, p: 0 }.value(b"v", &mut 0, 0).is_none());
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

    #[test]
    fn adressen() {
        let p = Path::new("/home/lucent/Größe 100%.txt");
        assert_eq!(uri(p), "file:///home/lucent/Gr%C3%B6%C3%9Fe%20100%25.txt");
        assert_eq!(from_uri(&uri(p)).as_deref(), Some(p));
        assert_eq!(from_uri("file://rechner/x"), Some("/x".into()));
        assert_eq!(from_uri("https://x/y"), None);
    }
}
