//! Kleiner D-Bus-Teil für den Sitzungsbus: Nachrichten lesen und schreiben, ohne fremde Bibliothek.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Wert aus einer Nachricht; alle Zahlenarten fallen zusammen
#[derive(Debug, PartialEq, Clone)]
pub enum V {
    S(String),
    N(u64),
    /// Liste, Struktur oder Wörterbuch-Eintrag
    L(Vec<V>),
}

impl V {
    pub fn str(&self) -> Option<&str> {
        if let V::S(s) = self { Some(s) } else { None }
    }
    pub fn list(&self) -> &[V] {
        if let V::L(v) = self { v } else { &[] }
    }
    /// Wert aus einem Wörterbuch a{sv}
    pub fn get(&self, key: &str) -> Option<&V> {
        self.list().iter().find_map(|e| match e.list() {
            [k, v] if k.str() == Some(key) => Some(v),
            _ => None,
        })
    }
    /// Pfad als Bytefolge (ay, mit Nullbyte am Ende)
    pub fn path(&self) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let b: Vec<u8> = self.list().iter().filter_map(|v| if let V::N(n) = v { Some(*n as u8) } else { None }).take_while(|&b| b != 0).collect();
        (!b.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(b)))
    }
}

pub struct Rd<'a> {
    pub b: &'a [u8],
    pub p: usize,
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
    pub fn value(&mut self, sig: &[u8], i: &mut usize, depth: u8) -> Option<V> {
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
pub struct Msg {
    pub kind: u8,
    pub flags: u8,
    pub serial: u32,
    /// Nummer der Nachricht, auf die dies die Antwort ist
    pub reply: u32,
    pub path: String,
    pub iface: String,
    pub member: String,
    pub sender: String,
    pub args: Vec<V>,
}

pub fn pad(b: &mut Vec<u8>, n: usize) {
    b.resize(b.len().div_ceil(n) * n, 0);
}

pub fn put_str(b: &mut Vec<u8>, s: &str) {
    pad(b, 4);
    b.extend((s.len() as u32).to_le_bytes());
    b.extend(s.as_bytes());
    b.push(0);
}

pub fn put_sig(b: &mut Vec<u8>, s: &str) {
    b.push(s.len() as u8);
    b.extend(s.as_bytes());
    b.push(0);
}

/// Liste von Zeichenketten samt vorangestellter Länge
pub fn put_strs(b: &mut Vec<u8>, v: &[String]) {
    pad(b, 4);
    let at = b.len();
    b.extend([0; 4]);
    for s in v {
        put_str(b, s);
    }
    let n = (b.len() - at - 4) as u32;
    b[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

pub fn frame(kind: u8, serial: u32, fields: &[(u8, &str, &str)], reply: u32, sig: &str, body: &[u8]) -> Vec<u8> {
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

pub fn parse(head: &[u8], rest: &[u8], body_len: usize) -> Option<Msg> {
    let mut all = head.to_vec();
    all.extend(rest);
    let mut r = Rd { b: &all, p: 12 };
    let mut m = Msg { kind: all[1], flags: all[2], serial: u32::from_le_bytes(all[8..12].try_into().ok()?), ..Msg::default() };
    let mut sig = String::new();
    for f in r.value(b"a(yv)", &mut 0, 0)?.list() {
        if let [V::N(5), V::N(n)] = f.list() {
            m.reply = *n as u32;
        }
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

/// Am Bus anmelden (danach muss „Hello“ folgen)
pub fn connect(sock: &Path) -> std::io::Result<UnixStream> {
    let mut s = UnixStream::connect(sock)?;
    let uid: String = crate::getuid().to_string().bytes().map(|b| format!("{b:02x}")).collect();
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
    Ok(s)
}

/// Nächste Nachricht; `None` = nicht lesbar, überspringen
pub fn receive(s: &mut UnixStream) -> std::io::Result<Option<Msg>> {
    let mut h = [0u8; 16];
    s.read_exact(&mut h)?;
    let n = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap()) as usize;
    let (body, fields) = (n(4), n(12));
    if h[0] != b'l' || body > 1 << 26 || fields > 1 << 20 {
        return Err(std::io::Error::other("unlesbare Nachricht"));
    }
    let mut rest = vec![0u8; fields.div_ceil(8) * 8 + body];
    s.read_exact(&mut rest)?;
    Ok(parse(&h, &rest, body))
}

/// Warten, bis es den Sitzungsbus gibt (er startet mit der ersten App)
pub fn wait_session() -> PathBuf {
    let dir = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", crate::getuid())));
    let sock = dir.join("bus");
    while !sock.exists() {
        let Ok(fd) = crate::inotify_init() else {
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        };
        let _ = crate::inotify_add_watch(fd, &dir.to_string_lossy(), crate::IN_CREATE | crate::IN_MOVED_TO);
        if !sock.exists() {
            let _ = crate::poll(&mut [crate::PollFd::new(fd)], -1);
        }
        crate::close(fd);
    }
    sock
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn adressen() {
        let p = Path::new("/home/lucent/Größe 100%.txt");
        assert_eq!(uri(p), "file:///home/lucent/Gr%C3%B6%C3%9Fe%20100%25.txt");
        assert_eq!(from_uri(&uri(p)).as_deref(), Some(p));
        assert_eq!(from_uri("file://rechner/x"), Some("/x".into()));
        assert_eq!(from_uri("https://x/y"), None);
    }
}
