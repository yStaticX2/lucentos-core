//! Mitteilungen und Infobereich für fremde Programme, Teil von `lucent-files --dienst`:
//!  - org.freedesktop.Notifications: Discord, Browser & Co. melden hier ihre Mitteilungen;
//!    sie gehen als „app\ntitel\ntext“ an die Oberfläche.
//!  - org.kde.StatusNotifierWatcher: Programme ohne Fenster (Steam, Discord) melden ihr Symbol.
//!    Die Liste samt Bildern liegt in $XDG_RUNTIME_DIR/lucent-tray.

use lsys::dbus::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const NOTES: &str = "org.freedesktop.Notifications";
pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub const ITEM: &str = "org.kde.StatusNotifierItem";
const PROPS: &str = "org.freedesktop.DBus.Properties";

/// Was der Bus nach einer Nachricht tun soll
pub enum Out {
    /// Antwort: Signatur und Inhalt
    Reply(&'static str, Vec<u8>),
    /// Aufruf: Ziel, Pfad, Schnittstelle, Name, Signatur, Inhalt. Die Nummer der Nachricht
    /// gehört mit dem Schlüssel des Symbols in `Tray::asked`.
    Ask(String, String),
}

struct Item {
    dest: String,
    path: String,
    id: String,
    name: String,
}

#[derive(Default)]
pub struct Tray {
    items: Vec<(String, Item)>,
    /// Laufende Fragen nach den Eigenschaften: Nummer der Nachricht → Schlüssel
    pub asked: HashMap<u32, String>,
    /// Laufende Fragen nach der Prozessnummer eines Programms, das beendet werden soll
    pub ending: HashSet<u32>,
    note: u32,
}

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into())).join("lucent-tray")
}

pub fn tell(msg: &[u8]) {
    let sock = dir().with_file_name("lucent-notify");
    if let Ok(s) = std::os::unix::net::UnixDatagram::unbound() {
        let _ = s.send_to(msg, sock);
    }
}

/// Auszeichnungen (<b>, <a …>) und &amp; entfernen
fn plain(s: &str) -> String {
    let (mut out, mut tag) = (String::new(), false);
    let mut rest = s.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            // Nur echte Auszeichnungen: „3 < 5“ bleibt stehen
            '<' if rest.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') => tag = true,
            '>' if tag => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&amp;", "&")].iter().fold(out, |s, (a, b)| s.replace(a, b))
}

/// Argumente von Notify → Nachricht an die Oberfläche
fn note(args: &[V]) -> Option<String> {
    let text = |i: usize| args.get(i).and_then(V::str).unwrap_or("");
    let hint = args.get(6).and_then(|h| h.get("desktop-entry")).and_then(V::str).filter(|s| !s.is_empty());
    let app = hint.unwrap_or(text(0)).replace('\n', " ");
    let title = plain(text(3)).replace('\n', " ");
    let body = plain(text(4));
    let (title, body) = if title.trim().is_empty() { (body, String::new()) } else { (title, body) };
    if title.trim().is_empty() {
        return None;
    }
    // „~“: ersetzt eine frühere Mitteilung (Fortschritt beim Herunterladen)
    let again = if matches!(args.get(1), Some(V::N(n)) if *n != 0) { "~" } else { "" };
    Some(format!("{again}{}\n{title}\n{body}", if app.is_empty() { "App" } else { &app }))
}

/// Größtes Bild bis 64 Pixel aus IconPixmap: a(iiay), Punkte als ARGB (höchstes Byte zuerst)
fn pixmap(v: &V) -> Option<lucent_ui::Image> {
    let best = v.list().iter().filter_map(|p| match p.list() {
        [V::N(w), V::N(h), V::L(b)] if (1..=512).contains(w) && (1..=512).contains(h) && b.len() as u64 == w * h * 4 => Some((*w, *h, b)),
        _ => None,
    });
    let (w, h, b) = best.max_by_key(|p| if p.0 <= 64 { p.0 + 1000 } else { 600 - p.0 })?;
    let byte = |i: usize| if let V::N(n) = b[i] { n as u32 } else { 0 };
    let px = (0..(w * h) as usize)
        .map(|i| {
            let a = byte(i * 4);
            let m = |k: usize| (byte(i * 4 + k) * a + 127) / 255;
            a << 24 | m(1) << 16 | m(2) << 8 | m(3)
        })
        .collect();
    Some(lucent_ui::Image { w: w as i32, h: h as i32, px })
}

impl Tray {
    /// None = nicht für uns
    pub fn handle(&mut self, m: &Msg) -> Option<Vec<Out>> {
        let mut b = Vec::new();
        Some(match (m.iface.as_str(), m.member.as_str()) {
            (NOTES, "GetCapabilities") => {
                put_strs(&mut b, &["body".to_string(), "persistence".into()]);
                vec![Out::Reply("as", b)]
            }
            (NOTES, "GetServerInformation") => {
                for s in ["VitreOS", "VitreOS", "1", "1.2"] {
                    put_str(&mut b, s);
                }
                vec![Out::Reply("ssss", b)]
            }
            (NOTES, "Notify") => {
                if let Some(t) = note(&m.args) {
                    tell(t.as_bytes());
                }
                let id = match m.args.get(1) {
                    Some(V::N(n)) if *n != 0 => *n as u32,
                    _ => {
                        self.note += 1;
                        self.note
                    }
                };
                vec![Out::Reply("u", id.to_le_bytes().to_vec())]
            }
            (NOTES, "CloseNotification") | (WATCHER, "RegisterStatusNotifierHost") => vec![Out::Reply("", b)],
            (WATCHER, "RegisterStatusNotifierItem") => {
                let arg = m.args.first().and_then(V::str).unwrap_or("");
                // Entweder ein Name auf dem Bus oder (Ubuntu-Art) nur der Pfad
                let path = if arg.starts_with('/') { arg } else { "/StatusNotifierItem" };
                let key: String = format!("{}{path}", m.sender).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                self.items.retain(|i| i.0 != key);
                if self.items.len() >= 24 {
                    return Some(vec![Out::Reply("", b)]);
                }
                self.items.push((key.clone(), Item { dest: m.sender.clone(), path: path.into(), id: String::new(), name: String::new() }));
                vec![Out::Reply("", b), Out::Ask(key, "GetAll".into())]
            }
            (PROPS, "Get") if m.args.first().and_then(V::str) == Some(WATCHER) => {
                match m.args.get(1).and_then(V::str) {
                    Some("IsStatusNotifierHostRegistered") => {
                        put_sig(&mut b, "b");
                        pad(&mut b, 4);
                        b.extend(1u32.to_le_bytes());
                    }
                    Some("RegisteredStatusNotifierItems") => {
                        put_sig(&mut b, "as");
                        put_strs(&mut b, &self.names());
                    }
                    _ => {
                        put_sig(&mut b, "i");
                        pad(&mut b, 4);
                        b.extend(0u32.to_le_bytes());
                    }
                }
                vec![Out::Reply("v", b)]
            }
            (PROPS, "GetAll") if m.args.first().and_then(V::str) == Some(WATCHER) => {
                b.extend([0; 8]);
                put_str(&mut b, "IsStatusNotifierHostRegistered");
                put_sig(&mut b, "b");
                pad(&mut b, 4);
                b.extend(1u32.to_le_bytes());
                pad(&mut b, 8);
                put_str(&mut b, "RegisteredStatusNotifierItems");
                put_sig(&mut b, "as");
                put_strs(&mut b, &self.names());
                let n = b.len() as u32 - 8;
                b[..4].copy_from_slice(&n.to_le_bytes());
                vec![Out::Reply("a{sv}", b)]
            }
            _ => return None,
        })
    }

    fn names(&self) -> Vec<String> {
        self.items.iter().map(|(_, i)| format!("{}{}", i.dest, i.path)).collect()
    }

    /// Ziel und Pfad eines Symbols
    pub fn target(&self, key: &str) -> Option<(String, String)> {
        self.items.iter().find(|i| i.0 == key).map(|(_, i)| (i.dest.clone(), i.path.clone()))
    }

    /// Antwort auf GetAll: Name und Bild merken
    pub fn answer(&mut self, m: &Msg) {
        if self.ending.remove(&m.reply) {
            if let (2, Some(V::N(pid))) = (m.kind, m.args.first()) {
                end(*pid as i32);
            }
            return;
        }
        let Some(key) = self.asked.remove(&m.reply) else { return };
        if m.kind != 2 {
            return;
        }
        let Some(p) = m.args.first() else { return };
        let s = |k: &str| p.get(k).and_then(V::str).unwrap_or("").replace(['\n', '\t'], " ");
        let Some((_, it)) = self.items.iter_mut().find(|i| i.0 == key) else { return };
        it.id = s("Id");
        it.name = if s("Title").is_empty() { it.id.clone() } else { s("Title") };
        let _ = std::fs::create_dir_all(dir());
        let file = dir().join(format!("{key}.png"));
        match p.get("IconPixmap").and_then(pixmap) {
            Some(img) => _ = std::fs::write(file, lucent_ui::png::encode(&img)),
            None => _ = std::fs::remove_file(file),
        }
        self.publish();
    }

    /// Programm hat den Bus verlassen
    pub fn gone(&mut self, name: &str) {
        let n = self.items.len();
        self.items.retain(|(_, i)| i.dest != name);
        if self.items.len() != n {
            self.publish();
        }
    }

    pub fn publish(&self) {
        let _ = std::fs::create_dir_all(dir());
        let text: String = self.items.iter().filter(|(_, i)| !i.name.is_empty()).map(|(k, i)| format!("{k}\t{}\t{}\n", i.id, i.name)).collect();
        let tmp = dir().join("liste.neu");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(tmp, dir().join("liste")).is_ok() {
            tell(b"!tray");
        }
    }
}

/// Programm hinter einem Symbol beenden (SIGTERM, es darf noch aufräumen)
fn end(pid: i32) {
    let me = std::process::id() as i32;
    if pid <= 1 || pid == me {
        return;
    }
    // Flatpak: Am Bus hängt nur ein Vermittler; die App selbst steht unter ihrer Instanz
    let info = std::fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).unwrap_or_default();
    let app = instance(&info).and_then(|i| std::fs::read_to_string(dir().with_file_name(".flatpak").join(i).join("pid")).ok()).and_then(|p| p.trim().parse().ok());
    let list = match app {
        Some(root) => below(root, &parents()),
        None => vec![pid],
    };
    for p in list.into_iter().filter(|p| *p > 1 && *p != me) {
        let _ = lsys::kill(p, lsys::SIGTERM);
    }
}

/// Nummer der Instanz aus .flatpak-info
fn instance(info: &str) -> Option<&str> {
    info.lines().find_map(|l| l.strip_prefix("instance-id=")).map(str::trim).filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
}

/// (Prozess, Elternprozess) für alles, was läuft
fn parents() -> Vec<(i32, i32)> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            // Der Name in Klammern darf selbst Klammern und Leerzeichen enthalten
            Some((pid, stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?))
        })
        .collect()
}

/// Alle Nachkommen von `root`; ohne Nachkommen es selbst
fn below(root: i32, all: &[(i32, i32)]) -> Vec<i32> {
    let mut v = vec![root];
    let mut i = 0;
    while i < v.len() {
        let next: Vec<i32> = all.iter().filter(|(p, up)| *up == v[i] && !v.contains(p)).map(|p| p.0).collect();
        v.extend(next);
        i += 1;
    }
    if v.len() > 1 {
        v.remove(0);
    }
    v
}

/// Klicks der Oberfläche auf ein Symbol: je Datagramm ein Schlüssel, „!ende SCHLÜSSEL“ beendet
pub fn clicks() -> std::io::Result<std::os::unix::net::UnixDatagram> {
    std::fs::create_dir_all(dir())?;
    let sock = dir().join("klick");
    let _ = std::fs::remove_file(&sock);
    std::os::unix::net::UnixDatagram::bind(sock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mitteilung_lesbar() {
        let hints = V::L(vec![V::L(vec![V::S("desktop-entry".into()), V::S("com.discordapp.Discord".into())])]);
        let mk = |id, title: &str, body: &str, h: V| vec![V::S("discord".into()), V::N(id), V::S(String::new()), V::S(title.into()), V::S(body.into()), V::L(vec![]), h, V::N(0)];
        assert_eq!(note(&mk(0, "Kim", "<b>Hallo</b> &amp; 3 < 5\nZeile", hints)).unwrap(), "com.discordapp.Discord\nKim\nHallo & 3 < 5\nZeile");
        assert_eq!(note(&mk(7, "Lädt", "40 %", V::L(vec![]))).unwrap(), "~discord\nLädt\n40 %");
        assert_eq!(note(&mk(0, "", "nur Text", V::L(vec![]))).unwrap(), "discord\nnur Text\n");
        assert!(note(&mk(0, "", " ", V::L(vec![]))).is_none() && note(&[]).is_none());
    }

    #[test]
    fn beenden_trifft_die_richtigen() {
        assert_eq!(instance("[Application]\nname=com.discordapp.Discord\n\n[Instance]\ninstance-id=284019\n"), Some("284019"));
        assert_eq!((instance(""), instance("instance-id=../x")), (None, None));
        let all = [(1, 0), (10, 1), (11, 10), (12, 11), (13, 11), (20, 1)];
        assert_eq!(below(10, &all), [11, 12, 13]);
        assert_eq!(below(20, &all), [20]);
        // Antworten auf andere Fragen beenden nichts, und jede Frage gilt nur einmal
        let mut t = Tray::default();
        t.ending.insert(5);
        t.answer(&Msg { kind: 3, reply: 5, ..Msg::default() });
        assert!(t.ending.is_empty());
    }

    #[test]
    fn symbol_anmelden_und_abmelden() {
        let mut t = Tray::default();
        let m = Msg { kind: 1, iface: WATCHER.into(), member: "RegisterStatusNotifierItem".into(), sender: ":1.9".into(), args: vec![V::S("/org/ayatana/NotificationItem/steam".into())], ..Msg::default() };
        let out = t.handle(&m).unwrap();
        let Out::Ask(key, _) = &out[1] else { panic!() };
        assert_eq!(t.target(key), Some((":1.9".into(), "/org/ayatana/NotificationItem/steam".into())));
        // Antwort der Eigenschaften lässt sich wieder lesen
        let g = Msg { iface: PROPS.into(), member: "GetAll".into(), args: vec![V::S(WATCHER.into())], ..Msg::default() };
        let Some(Out::Reply(sig, body)) = t.handle(&g).unwrap().pop() else { panic!() };
        let f = frame(2, 1, &[], 2, sig, &body);
        let r = parse(&f[..16], &f[16..], body.len()).unwrap();
        assert_eq!(r.args[0].get("IsStatusNotifierHostRegistered"), Some(&V::N(1)));
        assert_eq!(r.args[0].get("RegisteredStatusNotifierItems").unwrap().list().len(), 1);
        t.items.retain(|(_, i)| i.dest != ":1.9");
        assert!(t.names().is_empty());
        // Bild: passende Größe, Farben mit Deckkraft verrechnet
        let img = |n: u64| V::L(vec![V::N(n), V::N(n), V::L([128u64, 255, 0, 0].repeat((n * n) as usize).into_iter().map(V::N).collect())]);
        let i = pixmap(&V::L(vec![img(16), img(48), img(128)])).unwrap();
        assert_eq!((i.w, i.px[0]), (48, 0x8080_0000));
        assert!(pixmap(&V::L(vec![V::L(vec![V::N(9), V::N(9), V::L(vec![])])])).is_none());
    }
}
