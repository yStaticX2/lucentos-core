//! Post abholen (IMAP) und verschicken (SMTP), immer verschlüsselt mit unserem eigenen TLS 1.3.

use crate::mime::{self, b64};
use lucent_crypto::tls::Tls;
use lucent_crypto::x509::Roots;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const MAX: usize = 40 << 20;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Account {
    pub name: String,
    pub mail: String,
    pub password: String,
    /// host:port
    pub imap: String,
    pub smtp: String,
}

/// Server bekannter Anbieter: (Endungen, IMAP, SMTP, Hinweis)
type Provider = (&'static [&'static str], &'static str, &'static str, &'static str);
const KNOWN: [Provider; 10] = [
    (&["gmail.com", "googlemail.com"], "imap.gmail.com:993", "smtp.gmail.com:465", "Google verlangt ein App-Passwort: myaccount.google.com → Sicherheit → App-Passwörter"),
    (&["gmx.de", "gmx.net", "gmx.at", "gmx.ch"], "imap.gmx.net:993", "mail.gmx.net:465", "Bei GMX zuerst in den Einstellungen „POP3/IMAP“ einschalten"),
    (&["web.de"], "imap.web.de:993", "smtp.web.de:465", "Bei Web.de zuerst in den Einstellungen „POP3/IMAP“ einschalten"),
    (&["icloud.com", "me.com", "mac.com"], "imap.mail.me.com:993", "smtp.mail.me.com:587", "Apple verlangt ein App-Passwort: account.apple.com → Anmeldung → App-spezifische Passwörter"),
    (&["yahoo.com", "yahoo.de", "ymail.com"], "imap.mail.yahoo.com:993", "smtp.mail.yahoo.com:465", "Yahoo verlangt ein App-Passwort aus den Kontoeinstellungen"),
    (&["posteo.de", "posteo.net"], "posteo.de:993", "posteo.de:465", ""),
    (&["mailbox.org"], "imap.mailbox.org:993", "smtp.mailbox.org:465", ""),
    (&["freenet.de"], "mx.freenet.de:993", "mx.freenet.de:465", ""),
    (&["outlook.com", "outlook.de", "hotmail.com", "hotmail.de", "live.com", "live.de", "msn.com"], "", "", "Microsoft erlaubt nur die eigene Anmeldung im Browser. Outlook geht hier deshalb nicht."),
    (&["t-online.de", "magenta.de"], "", "", "T-Online kann noch kein TLS 1.3 und geht hier deshalb nicht."),
];

/// (IMAP, SMTP, Hinweis); leerer Server = geht nicht
pub fn servers(mail: &str) -> (String, String, &'static str) {
    let d = mail.rsplit_once('@').map(|x| x.1.trim().to_lowercase()).unwrap_or_default();
    match KNOWN.iter().find(|k| k.0.contains(&d.as_str())) {
        Some(k) => (k.1.into(), k.2.into(), k.3),
        None if d.contains('.') => (format!("imap.{d}:993"), format!("smtp.{d}:465"), ""),
        None => Default::default(),
    }
}

pub fn known(mail: &str) -> bool {
    let d = mail.rsplit_once('@').map(|x| x.1.trim().to_lowercase()).unwrap_or_default();
    KNOWN.iter().any(|k| k.0.contains(&d.as_str()))
}

/// Beim Kopieren kommen gern unsichtbare Zeichen, Leerzeichen und Zeilenumbrüche mit. Google zeigt
/// App-Passwörter außerdem in Vierergruppen; sie bestehen nur aus kleinen Buchstaben.
pub fn tidy(pass: &str, imap: &str) -> String {
    let bare = bare(pass);
    if imap.contains("gmail.com") && bare.len() == 16 && bare.chars().all(|c| c.is_ascii_alphabetic()) {
        return bare.to_lowercase();
    }
    pass.trim_matches(|c: char| c.is_whitespace() || unseen(c)).to_string()
}

fn unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{ad}')
}

fn bare(pass: &str) -> String {
    pass.chars().filter(|c| !c.is_whitespace() && !unseen(*c)).collect()
}

/// Anmelden; lehnt der Server ein Passwort mit Leerzeichen darin ab, noch einmal ohne sie
/// (App-Passwörter werden oft in Gruppen angezeigt). Gibt das Konto zurück, das gilt.
pub fn sign_in(a: &Account) -> Result<(Account, Imap<Tls<TcpStream>>), String> {
    match connect(a) {
        Ok(i) => Ok((a.clone(), i)),
        Err(e) if e.starts_with(REJECTED) && bare(&a.password) != a.password => {
            let b = Account { password: bare(&a.password), ..a.clone() };
            connect(&b).map(|i| (b, i)).map_err(|_| e)
        }
        Err(e) => Err(e),
    }
}

/// So beginnt die Meldung, wenn der Server Name oder Passwort ablehnt
pub const REJECTED: &str = "Anmeldung abgelehnt";

fn host_port(s: &str, port: u16) -> Result<(String, u16), String> {
    let (h, p) = match s.trim().rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| format!("„{s}“: Port ist keine Zahl"))?),
        None => (s.trim(), port),
    };
    if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        return Err(format!("„{s}“ ist kein Server"));
    }
    Ok((h.into(), p))
}

fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let mut addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|_| format!("{host} nicht gefunden. Besteht eine Internetverbindung?"))?.collect();
    addrs.sort_by_key(|a| !a.is_ipv4());
    for a in addrs {
        if let Ok(s) = TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(40)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(40)));
            let _ = s.set_nodelay(true);
            return Ok(s);
        }
    }
    Err(format!("{host} antwortet nicht"))
}

fn tls(s: TcpStream, host: &str) -> Result<Tls<TcpStream>, String> {
    let roots = Roots::load(&std::env::var("SSL_CERT_FILE").unwrap_or_else(|_| "/etc/ssl/certs.pem".into()));
    Tls::connect_plain(s, host, &roots, crate::kit::now_unix()).map_err(|e| format!("{host}: keine sichere Verbindung ({e})"))
}

/// Zeilenweise lesen, dazu Blöcke fester Länge
struct Wire<S> {
    s: S,
    buf: Vec<u8>,
    at: usize,
}

impl<S: Read + Write> Wire<S> {
    fn new(s: S) -> Wire<S> {
        Wire { s, buf: Vec::new(), at: 0 }
    }

    fn fill(&mut self) -> Result<(), String> {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
        if self.buf.len() > MAX {
            return Err("Antwort des Servers ist zu groß".into());
        }
        let mut b = [0u8; 16384];
        match self.s.read(&mut b) {
            Ok(0) => Err("Verbindung wurde getrennt".into()),
            Ok(n) => {
                self.buf.extend_from_slice(&b[..n]);
                Ok(())
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Err("Server antwortet nicht mehr".into()),
            Err(e) => Err(format!("Verbindung gestört: {e}")),
        }
    }

    fn line(&mut self) -> Result<Vec<u8>, String> {
        let mut seen = self.at;
        loop {
            if let Some(n) = self.buf[seen..].iter().position(|b| *b == b'\n') {
                let end = seen + n;
                let l = self.buf[self.at..end].strip_suffix(b"\r").unwrap_or(&self.buf[self.at..end]).to_vec();
                self.at = end + 1;
                return Ok(l);
            }
            let had = self.buf.len() - self.at;
            self.fill()?;
            seen = had;
        }
    }

    fn exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        if n > MAX {
            return Err("Nachricht ist zu groß".into());
        }
        while self.buf.len() - self.at < n {
            self.fill()?;
        }
        let d = self.buf[self.at..self.at + n].to_vec();
        self.at += n;
        Ok(d)
    }

    fn send(&mut self, d: &[u8]) -> Result<(), String> {
        self.s.write_all(d).and_then(|_| self.s.flush()).map_err(|e| format!("Verbindung gestört: {e}"))
    }
}

// ---------------------------------------------------------------- IMAP

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Atom(String),
    Str(Vec<u8>),
    List(Vec<Val>),
}

impl Val {
    fn list(&self) -> &[Val] {
        if let Val::List(v) = self { v } else { &[] }
    }
    fn text(&self) -> String {
        match self {
            Val::Str(s) => mime::charset(s, ""),
            Val::Atom(a) if a != "NIL" => a.clone(),
            _ => String::new(),
        }
    }
}

/// Antwort des Servers in Werte zerlegen; `lits` sind die mitgeschickten Blöcke
fn values(line: &[u8], lits: &mut std::vec::IntoIter<Vec<u8>>) -> Vec<Val> {
    let mut stack: Vec<Vec<Val>> = vec![Vec::new()];
    let mut i = 0;
    while i < line.len() {
        match line[i] {
            b' ' => i += 1,
            b'(' => {
                if stack.len() > 60 {
                    break;
                }
                stack.push(Vec::new());
                i += 1;
            }
            b')' => {
                if stack.len() > 1 {
                    let v = stack.pop().unwrap();
                    stack.last_mut().unwrap().push(Val::List(v));
                }
                i += 1;
            }
            b'"' => {
                let mut s = Vec::new();
                i += 1;
                while i < line.len() && line[i] != b'"' {
                    if line[i] == b'\\' && i + 1 < line.len() {
                        i += 1;
                    }
                    s.push(line[i]);
                    i += 1;
                }
                i += 1;
                stack.last_mut().unwrap().push(Val::Str(s));
            }
            0 => {
                // Platzhalter für einen Block
                stack.last_mut().unwrap().push(Val::Str(lits.next().unwrap_or_default()));
                i += 1;
            }
            _ => {
                let start = i;
                let mut deep = 0;
                while i < line.len() {
                    match line[i] {
                        b'[' => deep += 1,
                        b']' => deep -= 1,
                        b' ' | b'(' | b')' | 0 if deep <= 0 => break,
                        _ => {}
                    }
                    i += 1;
                }
                stack.last_mut().unwrap().push(Val::Atom(String::from_utf8_lossy(&line[start..i]).into_owned()));
            }
        }
    }
    while stack.len() > 1 {
        let v = stack.pop().unwrap();
        stack.last_mut().unwrap().push(Val::List(v));
    }
    stack.pop().unwrap()
}

/// Ordnernamen kommen in „modified UTF-7“
fn utf7(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('&') {
        out.push_str(&rest[..a]);
        rest = &rest[a + 1..];
        let Some(e) = rest.find('-') else {
            out.push('&');
            break;
        };
        if e == 0 {
            out.push('&');
        } else {
            let d = mime::unb64(rest[..e].replace(',', "/").as_bytes());
            let u: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            out.push_str(&String::from_utf16_lossy(&u));
        }
        rest = &rest[e + 1..];
    }
    out + rest
}

fn quote(s: &str) -> Result<String, String> {
    if s.chars().any(|c| c.is_control()) {
        return Err("Unerlaubte Zeichen".into());
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Inbox,
    Drafts,
    Sent,
    Archive,
    Junk,
    Trash,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Folder {
    /// Name beim Server
    pub raw: String,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub uid: u32,
    pub from: String,
    pub address: String,
    pub to: String,
    pub subject: String,
    pub time: i64,
    pub seen: bool,
    pub answered: bool,
}

pub struct Imap<S: Read + Write> {
    w: Wire<S>,
    tag: u32,
    caps: String,
    folder: String,
    count: u32,
}

pub fn connect(a: &Account) -> Result<Imap<Tls<TcpStream>>, String> {
    let (h, p) = host_port(&a.imap, 993)?;
    let mut i = Imap::start(tls(tcp(&h, p)?, &h)?)?;
    i.login(&a.mail, &a.password)?;
    Ok(i)
}

/// „17-Jul-1996 02:44:25 -0700“ → Unix-Zeit
fn internal_date(s: &str) -> i64 {
    let go = || {
        let mut p = s.trim().split([' ', '-', ':', '+']).filter(|x| !x.is_empty());
        let d: i64 = p.next()?.parse().ok()?;
        let mon = p.next()?.to_lowercase();
        let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|x| *x == mon)? as i64 + 1;
        let y: i64 = p.next()?.parse().ok().filter(|y| (1970..3000).contains(y))?;
        let mut n = || p.next()?.parse::<i64>().ok();
        let (h, mi, sec, z) = (n()?, n()?, n()?, n().unwrap_or(0));
        let off = (z / 100 * 60 + z % 100) * 60 * if s.trim().get(20..).is_some_and(|r| r.contains('-')) { -1 } else { 1 };
        Some(lucent_crypto::x509::days_from_civil(y, m, d) * 86400 + h * 3600 + mi * 60 + sec - off)
    };
    go().unwrap_or(0)
}

/// Adressliste aus ENVELOPE: (Anzeigename, Adresse)
fn people(v: &Val) -> Vec<(String, String)> {
    v.list()
        .iter()
        .filter_map(|a| {
            let l = a.list();
            let adr = format!("{}@{}", l.get(2)?.text(), l.get(3)?.text());
            let name = mime::words(&l.first()?.text());
            Some((if name.trim().is_empty() { adr.clone() } else { name }, adr))
        })
        .collect()
}

fn head(v: &[Val]) -> Option<Head> {
    let get = |k: &str| v.iter().position(|x| matches!(x, Val::Atom(a) if a.eq_ignore_ascii_case(k))).and_then(|i| v.get(i + 1));
    let e = get("ENVELOPE")?.list();
    let flags: Vec<String> = get("FLAGS").map(|f| f.list().iter().map(|x| x.text().to_lowercase()).collect()).unwrap_or_default();
    let from = e.get(2).map(people).unwrap_or_default();
    // Antworten gehen an Reply-To, wenn es gesetzt ist
    let reply = e.get(4).map(people).unwrap_or_default();
    let to = e.get(5).map(people).unwrap_or_default();
    Some(Head {
        uid: get("UID")?.text().parse().ok()?,
        from: from.first().map(|f| f.0.clone()).unwrap_or("Unbekannt".into()),
        address: reply.first().or(from.first()).map(|f| f.1.clone()).unwrap_or_default(),
        to: to.iter().map(|t| t.0.clone()).collect::<Vec<_>>().join(", "),
        subject: e.get(1).map(|s| mime::words(&s.text())).unwrap_or_default(),
        time: get("INTERNALDATE").map(|d| internal_date(&d.text())).unwrap_or(0),
        seen: flags.iter().any(|f| f == "\\seen"),
        answered: flags.iter().any(|f| f == "\\answered"),
    })
}

impl<S: Read + Write> Imap<S> {
    fn start(s: S) -> Result<Imap<S>, String> {
        let mut w = Wire::new(s);
        let hi = w.line()?;
        if !hi.starts_with(b"* OK") && !hi.starts_with(b"* PREAUTH") {
            return Err("Das ist kein IMAP-Server".into());
        }
        let mut i = Imap { w, tag: 0, caps: String::new(), folder: String::new(), count: 0 };
        i.capability()?;
        Ok(i)
    }

    fn capability(&mut self) -> Result<(), String> {
        let r = self.cmd("CAPABILITY")?;
        self.caps = r.iter().filter(|v| matches!(v.first(), Some(Val::Atom(a)) if a == "CAPABILITY")).flat_map(|v| v.iter().map(|x| x.text().to_uppercase())).collect::<Vec<_>>().join(" ");
        Ok(())
    }

    fn has(&self, c: &str) -> bool {
        self.caps.split(' ').any(|x| x == c)
    }

    fn cmd(&mut self, c: &str) -> Result<Vec<Vec<Val>>, String> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        self.w.send(format!("{tag} {c}\r\n").as_bytes())?;
        self.finish(&tag, None)
    }

    /// Antworten bis zur eigenen Kennung sammeln; `more` wird nach „+“ geschickt
    fn finish(&mut self, tag: &str, mut more: Option<&[u8]>) -> Result<Vec<Vec<Val>>, String> {
        let (mut out, mut total) = (Vec::new(), 0);
        loop {
            let mut line = self.w.line()?;
            let mut lits = Vec::new();
            // „{123}“ am Ende: so viele Bytes folgen, danach geht die Zeile weiter
            while let Some(n) = line.strip_suffix(b"}").and_then(|l| l.iter().rposition(|b| *b == b'{').and_then(|i| std::str::from_utf8(&l[i + 1..]).ok()?.trim_end_matches('+').parse::<usize>().ok().map(|n| (i, n)))) {
                line.truncate(n.0);
                line.retain(|b| *b != 0);
                line.push(0);
                total += n.1;
                if total > MAX {
                    return Err("Nachricht ist zu groß".into());
                }
                lits.push(self.w.exact(n.1)?);
                let rest = self.w.line()?;
                line.extend(rest);
            }
            if line.starts_with(b"+") {
                match more.take() {
                    Some(m) => self.w.send(m)?,
                    None => self.w.send(b"\r\n")?,
                }
                continue;
            }
            if let Some(r) = line.strip_prefix(tag.as_bytes()).and_then(|r| r.strip_prefix(b" ")) {
                let r = String::from_utf8_lossy(r).into_owned();
                return if r.to_uppercase().starts_with("OK") { Ok(out) } else { Err(r.split_once(' ').map(|x| x.1).unwrap_or(&r).trim().to_string()) };
            }
            if let Some(r) = line.strip_prefix(b"* ") {
                let v = values(r, &mut lits.into_iter());
                if let [Val::Atom(n), Val::Atom(k), ..] = &v[..] {
                    if k.eq_ignore_ascii_case("EXISTS") {
                        self.count = n.parse().unwrap_or(0);
                    }
                }
                out.push(v);
            }
        }
    }

    pub fn login(&mut self, user: &str, pass: &str) -> Result<(), String> {
        let r = if self.has("AUTH=PLAIN") {
            self.tag += 1;
            let tag = format!("a{}", self.tag);
            self.w.send(format!("{tag} AUTHENTICATE PLAIN\r\n").as_bytes())?;
            let m = format!("{}\r\n", b64(format!("\0{user}\0{pass}").as_bytes()));
            self.finish(&tag, Some(m.as_bytes()))
        } else {
            let c = format!("LOGIN {} {}", quote(user)?, quote(pass)?);
            self.cmd(&c)
        };
        r.map_err(|e| format!("{REJECTED}: {e}"))?;
        // Nach der Anmeldung kann der Server mehr
        self.capability()
    }

    pub fn folders(&mut self) -> Result<Vec<Folder>, String> {
        let mut out: Vec<Folder> = Vec::new();
        for v in self.cmd("LIST \"\" \"*\"")? {
            if !matches!(v.first(), Some(Val::Atom(a)) if a.eq_ignore_ascii_case("LIST")) || v.len() < 4 {
                continue;
            }
            let flags: Vec<String> = v[1].list().iter().map(|f| f.text().to_lowercase()).collect();
            let has = |f: &str| flags.iter().any(|x| x == f);
            let raw = match &v[3] {
                Val::Atom(a) => a.clone(),
                x => x.text(),
            };
            if has("\\noselect") || has("\\nonexistent") || has("\\all") || raw.chars().any(|c| c.is_control()) {
                continue;
            }
            let sep = v[2].text();
            let full = utf7(&raw);
            let leaf = if sep.is_empty() { full.clone() } else { full.rsplit(&sep).next().unwrap_or(&full).to_string() };
            let low = leaf.to_lowercase();
            let named = |n: &[&str]| n.contains(&low.as_str());
            let kind = if raw.eq_ignore_ascii_case("INBOX") {
                Kind::Inbox
            } else if has("\\sent") || named(&["sent", "gesendet", "sent messages", "sent items", "gesendete objekte"]) {
                Kind::Sent
            } else if has("\\drafts") || named(&["drafts", "entwürfe", "entwurf"]) {
                Kind::Drafts
            } else if has("\\trash") || named(&["trash", "papierkorb", "gelöscht", "deleted messages", "deleted items"]) {
                Kind::Trash
            } else if has("\\junk") || named(&["junk", "spam", "spamverdacht"]) {
                Kind::Junk
            } else if has("\\archive") || named(&["archive", "archiv"]) {
                Kind::Archive
            } else {
                Kind::Other
            };
            // Jede besondere Rolle nur einmal
            let kind = if kind != Kind::Other && out.iter().any(|f| f.kind == kind) { Kind::Other } else { kind };
            let name = match kind {
                Kind::Inbox => "Eingang".into(),
                Kind::Sent => "Gesendet".into(),
                Kind::Drafts => "Entwürfe".into(),
                Kind::Trash => "Papierkorb".into(),
                Kind::Junk => "Spam".into(),
                Kind::Archive => "Archiv".into(),
                Kind::Other => leaf,
            };
            out.push(Folder { raw, name, kind });
        }
        out.sort_by_key(|f| (f.kind as u8, f.name.to_lowercase()));
        Ok(out)
    }

    fn select(&mut self, folder: &str) -> Result<(), String> {
        if self.folder != folder {
            self.folder.clear();
            self.count = 0;
            self.cmd(&format!("SELECT {}", quote(folder)?))?;
            self.folder = folder.into();
        }
        Ok(())
    }

    /// Die neuesten `n` Nachrichten, neueste zuerst; dazu, wie viele es insgesamt gibt
    pub fn heads(&mut self, folder: &str, n: u32) -> Result<(Vec<Head>, u32), String> {
        self.select(folder)?;
        self.cmd("NOOP")?;
        if self.count == 0 {
            return Ok((Vec::new(), 0));
        }
        let from = self.count.saturating_sub(n) + 1;
        let r = self.cmd(&format!("FETCH {from}:* (UID FLAGS INTERNALDATE ENVELOPE)"))?;
        let mut v: Vec<Head> = r.iter().filter(|v| matches!(v.get(1), Some(Val::Atom(a)) if a.eq_ignore_ascii_case("FETCH"))).filter_map(|v| head(v.get(2)?.list())).collect();
        v.sort_by_key(|h| std::cmp::Reverse((h.time, h.uid)));
        Ok((v, self.count))
    }

    pub fn body(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, String> {
        self.select(folder)?;
        for v in self.cmd(&format!("UID FETCH {uid} (UID BODY.PEEK[])"))? {
            let Some(l) = v.get(2).map(|x| x.list()) else { continue };
            if let Some(i) = l.iter().position(|x| matches!(x, Val::Atom(a) if a.to_uppercase().starts_with("BODY[]"))) {
                if let Some(Val::Str(d)) = l.get(i + 1) {
                    return Ok(d.clone());
                }
            }
        }
        Err("Die Nachricht gibt es nicht mehr".into())
    }

    pub fn flag(&mut self, folder: &str, uid: u32, flag: &str, on: bool) -> Result<(), String> {
        self.select(folder)?;
        self.cmd(&format!("UID STORE {uid} {}FLAGS.SILENT ({flag})", if on { "+" } else { "-" })).map(|_| ())
    }

    pub fn move_to(&mut self, folder: &str, uid: u32, to: &str) -> Result<(), String> {
        self.select(folder)?;
        if self.has("MOVE") {
            return self.cmd(&format!("UID MOVE {uid} {}", quote(to)?)).map(|_| ());
        }
        self.cmd(&format!("UID COPY {uid} {}", quote(to)?))?;
        self.flag(folder, uid, "\\Deleted", true)?;
        // Ohne UIDPLUS würde EXPUNGE auch fremd markierte Mails löschen: dann bleibt es bei der Markierung
        if self.has("UIDPLUS") {
            self.cmd(&format!("UID EXPUNGE {uid}"))?;
        }
        Ok(())
    }

    pub fn append(&mut self, folder: &str, msg: &[u8]) -> Result<(), String> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        self.w.send(format!("{tag} APPEND {} (\\Seen) {{{}}}\r\n", quote(folder)?, msg.len()).as_bytes())?;
        let m = [msg, b"\r\n"].concat();
        self.finish(&tag, Some(&m)).map(|_| ())
    }
}

// ---------------------------------------------------------------- SMTP

fn reply<S: Read + Write>(w: &mut Wire<S>) -> Result<(u16, String), String> {
    let mut text = String::new();
    loop {
        let l = String::from_utf8_lossy(&w.line()?).into_owned();
        let code = l.get(..3).and_then(|c| c.parse::<u16>().ok()).ok_or("Das ist kein SMTP-Server")?;
        text.push_str(l.get(4..).unwrap_or(""));
        text.push('\n');
        if text.len() > 100_000 {
            return Err("Antwort des Servers ist zu groß".into());
        }
        if l.as_bytes().get(3) != Some(&b'-') {
            return Ok((code, text));
        }
    }
}

fn say<S: Read + Write>(w: &mut Wire<S>, c: &str, want: u16) -> Result<String, String> {
    w.send(format!("{c}\r\n").as_bytes())?;
    expect(w, want)
}

fn expect<S: Read + Write>(w: &mut Wire<S>, want: u16) -> Result<String, String> {
    let (code, t) = reply(w)?;
    if code / 100 == want / 100 { Ok(t) } else { Err(t.lines().next().unwrap_or("abgelehnt").to_string()) }
}

/// Nachricht übergeben, auf schon verschlüsselter Verbindung nach der Begrüßung
fn submit<S: Read + Write>(w: &mut Wire<S>, a: &Account, to: &[String], msg: &[u8]) -> Result<(), String> {
    let caps = say(w, "EHLO [127.0.0.1]", 250)?.to_uppercase();
    let auth = caps.lines().find(|l| l.starts_with("AUTH")).unwrap_or("").to_string();
    let r = if auth.contains("PLAIN") || !auth.contains("LOGIN") {
        say(w, &format!("AUTH PLAIN {}", b64(format!("\0{}\0{}", a.mail, a.password).as_bytes())), 235)
    } else {
        say(w, "AUTH LOGIN", 334).and_then(|_| say(w, &b64(a.mail.as_bytes()), 334)).and_then(|_| say(w, &b64(a.password.as_bytes()), 235))
    };
    r.map_err(|e| format!("Anmeldung zum Senden abgelehnt: {e}"))?;
    say(w, &format!("MAIL FROM:<{}>", a.mail), 250)?;
    for t in to {
        say(w, &format!("RCPT TO:<{t}>"), 250).map_err(|e| format!("{t}: {e}"))?;
    }
    say(w, "DATA", 354)?;
    // Punkt am Zeilenanfang verdoppeln, sonst endet die Nachricht dort
    let mut d = Vec::with_capacity(msg.len() + 100);
    for l in msg.split_inclusive(|b| *b == b'\n') {
        if l.starts_with(b".") {
            d.push(b'.');
        }
        d.extend_from_slice(l);
    }
    if !d.ends_with(b"\r\n") {
        d.extend_from_slice(b"\r\n");
    }
    d.extend_from_slice(b".\r\n");
    w.send(&d)?;
    expect(w, 250)?;
    let _ = w.send(b"QUIT\r\n");
    Ok(())
}

pub fn send(a: &Account, to: &[String], msg: &[u8]) -> Result<(), String> {
    let (h, p) = host_port(&a.smtp, 465)?;
    let s = tcp(&h, p)?;
    if p == 465 {
        let mut w = Wire::new(tls(s, &h)?);
        expect(&mut w, 220)?;
        return submit(&mut w, a, to, msg);
    }
    // 587: unverschlüsselt beginnen, aber vor allem Wichtigen umschalten
    let mut w = Wire::new(s);
    expect(&mut w, 220)?;
    say(&mut w, "EHLO [127.0.0.1]", 250)?;
    say(&mut w, "STARTTLS", 220).map_err(|e| format!("{h} verschlüsselt nicht: {e}"))?;
    if w.at < w.buf.len() {
        return Err(format!("{h}: unerwartete Daten vor der Verschlüsselung"));
    }
    let mut w = Wire::new(tls(w.s, &h)?);
    submit(&mut w, a, to, msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Server aus der Konserve: gibt vorbereitete Antworten in kleinen Häppchen
    struct Fake {
        reply: Vec<u8>,
        at: usize,
        sent: Vec<u8>,
    }
    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = b.len().min(7).min(self.reply.len() - self.at);
            b[..n].copy_from_slice(&self.reply[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.sent.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn fake(r: &str) -> Fake {
        Fake { reply: r.as_bytes().to_vec(), at: 0, sent: Vec::new() }
    }

    #[test]
    fn imap_gespraech() {
        let r = "* OK bereit\r\n* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\na1 OK\r\n+ \r\na2 OK\r\n* CAPABILITY IMAP4rev1 MOVE\r\na3 OK\r\n\
* LIST (\\HasNoChildren) \"/\" INBOX\r\n* LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Papierkorb\"\r\n* LIST (\\Noselect) \"/\" \"[Gmail]\"\r\n* LIST () \"/\" \"Entw&APw-rfe\"\r\n* LIST () \"/\" Uni\r\na4 OK\r\n\
* 3 EXISTS\r\na5 OK [READ-WRITE]\r\na6 OK\r\n\
* 2 FETCH (UID 41 FLAGS (\\Seen \\Answered) INTERNALDATE \"20-Dec-2026 12:00:00 +0100\" ENVELOPE (\"x\" {9}\r\nHallo (1) ((\"=?utf-8?Q?J=C3=B6rg?=\" NIL \"j\" \"x.de\")) NIL NIL ((NIL NIL \"ich\" \"y.de\")) NIL NIL NIL \"<1@x>\"))\r\n\
* 3 FETCH (UID 42 FLAGS () INTERNALDATE \"20-Dec-2026 13:00:00 +0100\" ENVELOPE (NIL \"a \\\"b\\\"\" ((NIL NIL \"k\" \"z.de\")) NIL ((NIL NIL \"antwort\" \"z.de\")) NIL NIL NIL NIL NIL))\r\na7 OK\r\n\
* 3 FETCH (UID 42 BODY[] {12}\r\nA: b\r\n\r\nhi)\r\r\n)\r\na8 OK\r\na9 OK\r\n+ los\r\na10 OK\r\na11 NO gibt es nicht\r\n";
        let mut i = Imap::start(fake(r)).unwrap();
        i.login("ich@y.de", "gehüm").unwrap();
        let f = i.folders().unwrap();
        assert_eq!(f.iter().map(|f| (f.name.as_str(), f.kind)).collect::<Vec<_>>(), [("Eingang", Kind::Inbox), ("Entwürfe", Kind::Drafts), ("Papierkorb", Kind::Trash), ("Uni", Kind::Other)]);
        let (h, n) = i.heads("INBOX", 50).unwrap();
        assert_eq!((n, h.len(), h[0].uid, h[0].seen, h[1].seen, h[1].answered), (3, 2, 42, false, true, true));
        assert_eq!((h[0].subject.as_str(), h[0].address.as_str(), h[1].from.as_str(), h[1].subject.as_str()), ("a \"b\"", "antwort@z.de", "Jörg", "Hallo (1)"));
        assert_eq!(h[0].time - h[1].time, 3600);
        assert_eq!(i.body("INBOX", 42).unwrap(), b"A: b\r\n\r\nhi)\r");
        i.move_to("INBOX", 42, "[Gmail]/Papierkorb").unwrap();
        i.append("Gesendet", b"M: x\r\n\r\ny").unwrap();
        assert_eq!(i.flag("INBOX", 1, "\\Seen", true).unwrap_err(), "gibt es nicht");
        let s = String::from_utf8_lossy(&i.w.s.sent).into_owned();
        assert!(s.contains("UID MOVE 42 \"[Gmail]/Papierkorb\"") && s.contains("(\\Seen) {9}\r\nM: x\r\n\r\ny\r\n"));
        assert!(!s.contains("gehüm"));
        assert_eq!(internal_date("17-Jul-1996 02:44:25 -0700"), 837596665);
        assert_eq!(internal_date(" 1-Jan-1970 01:00:00 +0100"), 0);
        assert!(quote("a\r\nb").is_err());
    }

    #[test]
    fn smtp_gespraech() {
        let a = Account { mail: "ich@y.de".into(), password: "x".into(), ..Default::default() };
        let mut w = Wire::new(fake("250-hallo\r\n250-AUTH LOGIN PLAIN\r\n250 SIZE 1\r\n235 ok\r\n250 ok\r\n250 ok\r\n354 los\r\n250 fertig\r\n"));
        submit(&mut w, &a, &["k@z.de".into()], b"S: x\r\n\r\n.Punkt\r\nEnde").unwrap();
        let s = String::from_utf8_lossy(&w.s.sent).into_owned();
        assert!(s.ends_with("DATA\r\nS: x\r\n\r\n..Punkt\r\nEnde\r\n.\r\nQUIT\r\n"), "{s}");
        let mut w = Wire::new(fake("250 hallo\r\n535 falsch\r\n"));
        assert!(submit(&mut w, &a, &[], b"").unwrap_err().contains("falsch"));
        // Abbruch mitten in der Zeile ist ein Fehler, kein Hänger
        assert!(Imap::start(fake("* OK\r\n* CAPA")).is_err());
        assert!(Imap::start(fake("* OK\r\n* 1 X {99999999999}\r\n")).is_err());
        assert_eq!(servers("a@GMX.de").0, "imap.gmx.net:993");
        assert_eq!(servers("a@firma.de").1, "smtp.firma.de:465");
        assert!(servers("a@outlook.com").0.is_empty());
        assert_eq!(tidy("abcd efgh ijkl mnop ", "imap.gmail.com:993"), "abcdefghijklmnop");
        assert_eq!(tidy("Abcd\u{a0}efgh ijkl mnop\n", "imap.gmail.com:993"), "abcdefghijklmnop");
        assert_eq!(tidy(" mein Satz\u{200b}\r\n", "imap.web.de:993"), "mein Satz");
        assert_eq!(bare("ABCD EFGH\tIJ"), "ABCDEFGHIJ");
        assert!(host_port("a b:1", 1).is_err() && host_port("x.de", 993) == Ok(("x.de".into(), 993)));
    }

    /// Braucht Netz: Verschlüsselung und Begrüßung bei den bekannten Anbietern, ohne Anmeldung.
    /// `cargo test -p lucent-apps -- --ignored`
    #[test]
    #[ignore]
    fn echte_server() {
        let jobs: Vec<_> = KNOWN
            .iter()
            .filter(|k| !k.1.is_empty())
            .map(|k| {
                std::thread::spawn(move || {
                    let (h, p) = host_port(k.1, 993)?;
                    let i = Imap::start(tls(tcp(&h, p)?, &h)?).map_err(|e| format!("{h}: {e}"))?;
                    let (h, p) = host_port(k.2, 465)?;
                    let mut w = Wire::new(tcp(&h, p)?);
                    if p != 465 {
                        expect(&mut w, 220)?;
                        say(&mut w, "EHLO [127.0.0.1]", 250)?;
                        say(&mut w, "STARTTLS", 220)?;
                    }
                    let mut w = Wire::new(tls(w.s, &h)?);
                    if p == 465 {
                        expect(&mut w, 220)?;
                    }
                    let e = say(&mut w, "EHLO [127.0.0.1]", 250)?;
                    let auth = e.lines().find(|l| l.to_uppercase().starts_with("AUTH")).unwrap_or("kein AUTH").to_string();
                    Ok::<_, String>(format!("{}: PLAIN {} MOVE {} | {auth}", k.0[0], i.has("AUTH=PLAIN"), i.has("MOVE")))
                })
            })
            .collect();
        let r: Vec<_> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
        r.iter().for_each(|x| println!("{x:?}"));
        assert!(r.iter().all(|x| x.is_ok()));
    }
}
