//! Mail: ein Konto, Ordner, Lesen, Antworten, Anhänge. Bilder aus dem Netz werden nie geladen.

use crate::editor::Editor;
use crate::kit::*;
use crate::mime::{self, Attachment, Draft};
use crate::post::{self, Account, Folder, Head, Kind};
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use lucent_ui::time::{ticks, DateTime, Zone};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

const READ: u32 = 1;
const WRITE: u32 = 2;
const NEW: u32 = 3;
const RELOAD: u32 = 4;
const REPLY: u32 = 5;
const FORWARD: u32 = 6;
const DELETE: u32 = 7;
const UNREAD: u32 = 8;
const SEARCH: u32 = 9;
const MORE: u32 = 10;
const SEND: u32 = 11;
const CANCEL: u32 = 12;
const ATTACH: u32 = 13;
const TO: u32 = 14;
const SUBJECT: u32 = 15;
const LOGIN: u32 = 16;
const SERVERS: u32 = 17;
const LOGOUT: u32 = 18;
const STAY: u32 = 19;
const FORM: u32 = 20; // 20..25
const OTHER: u32 = 26;
const OPEN: u32 = 27;
const SHOW: u32 = 28;
const PICK: u32 = 40; // 40..46
const LIST: u32 = 30;
const FOLDERS: u32 = 31;
const FOLDER: u32 = 100;
const FILE: u32 = 400;
const MARK: u32 = 900;
const SLIDE: u32 = 901;
const PAGE: u32 = 902;
const ROW: u32 = 1000;
const SIDE: f32 = 180.0;
const MID: f32 = 300.0;
const ROW_H: f32 = 68.0;
const CHECK: u64 = 120_000;

/// Anbieter zur Auswahl: Name, Farbe, Endung, Schritte bis zur Anmeldung, Knopf und Adresse dazu
struct Guide {
    name: &'static str,
    color: Color,
    domain: &'static str,
    steps: &'static [&'static str],
    link: (&'static str, &'static str),
    /// Beschriftung des Passwortfelds, Meldung bei abgelehntem Passwort
    pass: &'static str,
    wrong: &'static str,
}

const GUIDES: [Guide; 6] = [
    Guide {
        name: "Gmail",
        color: Color::rgb(0xEA, 0x43, 0x35),
        domain: "gmail.com",
        steps: &["Bei Google die Bestätigung in zwei Schritten einschalten", "Ein App-Passwort erstellen, Name z. B. „VitreOS“", "Die 16 Buchstaben unten eintragen"],
        link: ("App-Passwort erstellen", "https://myaccount.google.com/apppasswords"),
        pass: "App-Passwort (16 Buchstaben)",
        wrong: "Google hat das Passwort abgelehnt. Hier geht nur das App-Passwort mit 16 Buchstaben, nicht dein normales Google-Passwort.",
    },
    Guide {
        name: "WEB.DE",
        color: Color::rgb(0xF5, 0xB8, 0x00),
        domain: "web.de",
        steps: &["Bei WEB.DE im Browser E-Mail öffnen, unten links auf Einstellungen", "POP3/IMAP Abruf → „POP3 und IMAP Zugriff erlauben“ anhaken und speichern. Ein App-Passwort allein reicht nicht", "Unten dein WEB.DE-Passwort eintragen, mit Zwei-Faktor-Anmeldung ein App-Passwort"],
        link: ("WEB.DE öffnen", "https://web.de"),
        pass: "Passwort",
        wrong: "WEB.DE hat die Anmeldung abgelehnt. Meist fehlt der Haken aus Schritt 2 (POP3/IMAP), auch wenn das App-Passwort stimmt.",
    },
    Guide {
        name: "GMX",
        color: Color::rgb(0x1C, 0x44, 0x9B),
        domain: "gmx.de",
        steps: &["Bei GMX im Browser E-Mail öffnen, unten links auf Einstellungen", "POP3/IMAP Abruf → „POP3 und IMAP Zugriff erlauben“ anhaken und speichern. Ein App-Passwort allein reicht nicht", "Unten dein GMX-Passwort eintragen, mit Zwei-Faktor-Anmeldung ein App-Passwort"],
        link: ("GMX öffnen", "https://www.gmx.net"),
        pass: "Passwort",
        wrong: "GMX hat die Anmeldung abgelehnt. Meist fehlt der Haken aus Schritt 2 (POP3/IMAP), auch wenn das App-Passwort stimmt.",
    },
    Guide {
        name: "iCloud",
        color: Color::rgb(0x2F, 0x8D, 0xF5),
        domain: "icloud.com",
        steps: &["Bei Apple anmelden", "Anmeldung und Sicherheit → App-spezifische Passwörter", "Das neue Passwort unten eintragen"],
        link: ("App-Passwort erstellen", "https://account.apple.com/account/manage"),
        pass: "App-spezifisches Passwort",
        wrong: "Apple hat das Passwort abgelehnt. Hier geht nur ein App-spezifisches Passwort, nicht das deines Apple Accounts.",
    },
    Guide {
        name: "Yahoo",
        color: Color::rgb(0x6A, 0x1B, 0xD8),
        domain: "yahoo.com",
        steps: &["Bei Yahoo anmelden, Kontosicherheit öffnen", "Ein App-Passwort erstellen", "Das neue Passwort unten eintragen"],
        link: ("App-Passwort erstellen", "https://login.yahoo.com/account/security"),
        pass: "App-Passwort",
        wrong: "Yahoo hat das Passwort abgelehnt. Hier geht nur ein App-Passwort, nicht dein normales.",
    },
    Guide { name: "Andere", color: Color::rgb(0x6E, 0x74, 0x82), domain: "", steps: &[], link: ("", ""), pass: "Passwort", wrong: "" },
];

/// Adresse im Browser aus dem Arch-Container öffnen
fn browse(url: &str) -> bool {
    use std::process::{Command, Stdio};
    Path::new("/data/arch/usr/bin/xdg-open").exists() && Command::new("/bin/lucent-box").args(["run", "xdg-open", url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

enum Cmd {
    Login(Account),
    Heads(String, u32),
    Body(String, u32),
    Flag(String, u32, &'static str, bool),
    Move(String, u32, String),
    /// Konto, Empfänger, Nachricht, Ordner „Gesendet“ (falls der Server sie nicht selbst ablegt)
    Send(Box<(Account, Draft, Option<String>)>),
}

enum Note {
    Folders(Account, Vec<Folder>),
    Heads(String, Vec<Head>, u32),
    Body(u32, Box<mime::Mail>),
    Sent(Option<String>),
    Moved,
    LoginFailed(String),
    SendFailed(String),
    Failed(String),
    Done,
}

struct Compose {
    to: Field,
    subject: Field,
    ed: Editor,
    files: Vec<Attachment>,
    /// Message-IDs der beantworteten Nachricht; Ordner und Nummer für „beantwortet“
    reply: String,
    answers: Option<(String, u32)>,
    focus: u32,
    sending: bool,
}

pub struct Mail {
    path: PathBuf,
    acc: Option<Account>,
    form: [Field; 5],
    /// Gewählter Anbieter (GUIDES), None = Auswahl
    pub pick: Option<usize>,
    focus: u32,
    adjust: bool,
    folders: Vec<Folder>,
    folder: usize,
    heads: Vec<Head>,
    total: u32,
    want: u32,
    open: Option<u32>,
    body: Option<Box<mime::Mail>>,
    ed: Editor,
    write: Option<Compose>,
    /// Frage „Verwerfen?“ offen; true = danach Fenster zu
    ask: Option<bool>,
    search: Field,
    status: Option<(String, bool)>,
    busy: usize,
    checked: u64,
    tx: Sender<Cmd>,
    rx: Receiver<Note>,
    chooser: Option<Receiver<Vec<PathBuf>>>,
    zone: Zone,
}

pub fn file() -> PathBuf {
    home().join(".config/lucent/mail.conf")
}

/// Arbeitet die Aufträge der Reihe nach ab, damit das Fenster nie wartet
fn worker(rx: Receiver<Cmd>, tx: Sender<Note>) {
    let mut acc: Option<Account> = None;
    let mut con = None;
    for c in rx {
        let mut go = || -> Result<Note, String> {
            match &c {
                Cmd::Login(a) => {
                    con = None;
                    let (a, mut i) = post::sign_in(a).map_err(|e| format!("\0{e}"))?;
                    let f = i.folders().map_err(|e| format!("\0{e}"))?;
                    (acc, con) = (Some(a.clone()), Some(i));
                    Ok(Note::Folders(a, f))
                }
                Cmd::Send(b) => {
                    let (a, d, sent) = &**b;
                    let mut r = [0u8; 12];
                    lucent_crypto::random(&mut r);
                    let msg = mime::build(d, &date_header(now_unix(), &Zone::load()), &lucent_crypto::hex(&r));
                    // Nie von selbst wiederholen: sonst käme die Mail womöglich doppelt an
                    post::send(a, &d.to, &msg).map_err(|e| format!("\u{1}{e}"))?;
                    let Some(f) = sent else { return Ok(Note::Sent(None)) };
                    let mut keep = || {
                        if con.is_none() {
                            con = Some(post::connect(a)?);
                        }
                        con.as_mut().unwrap().append(f, &msg)
                    };
                    let kept = keep().or_else(|_: String| {
                        con = Some(post::connect(a)?);
                        con.as_mut().unwrap().append(f, &msg)
                    });
                    Ok(Note::Sent(kept.err()))
                }
                _ => {
                    let a = acc.as_ref().ok_or("Nicht angemeldet")?;
                    // Alte Verbindungen schläfern Server gern ein: einmal neu verbinden
                    let mut last = String::new();
                    for _ in 0..2 {
                        if con.is_none() {
                            con = Some(post::connect(a)?);
                        }
                        let i = con.as_mut().unwrap();
                        let r = match &c {
                            Cmd::Heads(f, n) => i.heads(f, *n).map(|(h, t)| Note::Heads(f.clone(), h, t)),
                            Cmd::Body(f, u) => i.body(f, *u).map(|d| Note::Body(*u, Box::new(mime::parse(&d)))),
                            Cmd::Flag(f, u, n, on) => i.flag(f, *u, n, *on).map(|_| Note::Done),
                            Cmd::Move(f, u, to) => i.move_to(f, *u, to).map(|_| Note::Moved),
                            _ => Ok(Note::Done),
                        };
                        match r {
                            Ok(n) => return Ok(n),
                            Err(e) => {
                                last = e;
                                con = None;
                                // Verschieben nicht blind wiederholen: der erste Versuch kann geklappt haben
                                if matches!(c, Cmd::Move(..)) && !last.starts_with("Verbindung") {
                                    break;
                                }
                            }
                        }
                    }
                    Err(last)
                }
            }
        };
        let n = go().unwrap_or_else(|e| match e.chars().next() {
            Some('\0') => Note::LoginFailed(e[1..].into()),
            Some('\u{1}') => Note::SendFailed(e[1..].into()),
            _ => Note::Failed(e),
        });
        if tx.send(n).is_err() {
            return;
        }
    }
}

fn date_header(t: i64, z: &Zone) -> String {
    let off = z.offset_at(t);
    let d = DateTime::from_unix(t + off as i64);
    let day = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][d.weekday as usize % 7];
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][d.month as usize - 1];
    let o = off.abs() / 60;
    format!("{day}, {} {mon} {} {:02}:{:02}:{:02} {}{:02}{:02}", d.day, d.year, d.hour, d.minute, d.second, if off < 0 { '-' } else { '+' }, o / 60, o % 60)
}

/// Datei, die nur die Person selbst lesen darf (darin steht das Passwort)
fn write_private(p: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = p.parent().ok_or("kein Ordner")?;
    let tmp = dir.join(format!(".mail.{}.neu", std::process::id()));
    let go = || {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)
    };
    go().map_err(|e: std::io::Error| format!("Konto lässt sich nicht sichern: {e}"))
}

fn load_account(p: &Path) -> Option<Account> {
    let t = std::fs::read_to_string(p).ok()?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
    let a = Account { name: get("name"), mail: get("mail"), password: get("passwort"), imap: get("imap"), smtp: get("smtp") };
    (!a.mail.is_empty() && !a.imap.is_empty()).then_some(a)
}

/// Freier Name in „Downloads“
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').filter(|x| !x.0.is_empty()).map(|(a, b)| (a, format!(".{b}"))).unwrap_or((name, String::new()));
    (1..).map(|i| dir.join(if i == 1 { name.to_string() } else { format!("{stem} ({i}){ext}") })).find(|p| std::fs::symlink_metadata(p).is_err()).unwrap()
}

impl Mail {
    pub fn new(path: PathBuf) -> Mail {
        let (tx, wrx) = channel();
        let (wtx, rx) = channel();
        std::thread::spawn(move || worker(wrx, wtx));
        let mut ed = Editor::new(READ);
        ed.size = 14.0;
        let acc = load_account(&path);
        let mut m = Mail {
            path,
            acc: None,
            form: Default::default(),
            pick: None,
            focus: FORM,
            adjust: false,
            folders: Vec::new(),
            folder: 0,
            heads: Vec::new(),
            total: 0,
            want: 50,
            open: None,
            body: None,
            ed,
            write: None,
            ask: None,
            search: Field::default(),
            status: None,
            busy: 0,
            checked: ticks(),
            tx,
            rx,
            chooser: None,
            zone: Zone::load(),
        };
        m.form[2].secret = true;
        if let Some(a) = acc {
            m.send(Cmd::Login(a.clone()));
            m.acc = Some(a);
            m.focus = 0;
        }
        m
    }

    pub fn demo(form: bool) -> Mail {
        let mut m = Mail::new(PathBuf::from("/nirgends/mail.conf"));
        if form {
            m.pick = Some(0);
            m.form[0].set("Alex");
            m.form[1].set("alex@gmail.com");
            m.form[2].set("geheim");
            return m;
        }
        m.acc = Some(Account { name: "Alex".into(), mail: "alex@example.org".into(), imap: "x".into(), ..Default::default() });
        m.folders = [("Eingang", Kind::Inbox), ("Entwürfe", Kind::Drafts), ("Gesendet", Kind::Sent), ("Archiv", Kind::Archive), ("Spam", Kind::Junk), ("Papierkorb", Kind::Trash), ("Uni", Kind::Other)].map(|(n, kind)| Folder { raw: n.into(), name: n.into(), kind }).into();
        let t = now_unix();
        m.heads = [("Kim Berger", "Spielabend am Freitag?", false, 900), ("Flathub", "Deine wöchentlichen Neuigkeiten", true, 9000), ("Mama", "Weihnachten: wann kommst du?", false, 20000), ("Stadtbibliothek", "Rückgabe in drei Tagen", true, 90000), ("Jonas", "Re: Fotos vom Urlaub", true, 200000)]
            .iter()
            .enumerate()
            .map(|(i, x)| Head { uid: i as u32 + 1, from: x.0.into(), address: "kim@example.org".into(), subject: x.1.into(), seen: x.2, time: t - x.3, answered: i == 4, to: "Alex".into() })
            .collect();
        (m.total, m.open, m.focus) = (5, Some(1), 0);
        let b = mime::Mail { text: "Hi Alex,\n\nhast du Freitag ab 20 Uhr Zeit? Jonas bringt den zweiten Controller mit,\nich kümmere mich um die Pizza.\n\nDie Karte vom neuen Laden hängt an.\n\nBis dann\nKim".into(), files: vec![Attachment { name: "Speisekarte.pdf".into(), data: vec![0; 412_000] }], ..Default::default() };
        m.ed.set(b.text.clone());
        m.body = Some(Box::new(b));
        m
    }

    fn send(&mut self, c: Cmd) {
        self.busy += 1;
        if self.tx.send(c).is_err() {
            self.busy -= 1;
        }
    }

    fn raw(&self) -> String {
        self.folders.get(self.folder).map(|f| f.raw.clone()).unwrap_or_default()
    }

    fn of_kind(&self, k: Kind) -> Option<String> {
        self.folders.iter().find(|f| f.kind == k).map(|f| f.raw.clone())
    }

    fn reload(&mut self) {
        if !self.folders.is_empty() {
            self.checked = ticks();
            let f = self.raw();
            self.send(Cmd::Heads(f, self.want));
        }
    }

    fn login(&mut self) {
        let t = |i: usize| self.form[i].text.trim().to_string();
        let guide = self.pick.map(|p| &GUIDES[p]).filter(|g| !g.domain.is_empty());
        // „alex“ genügt, wenn der Anbieter feststeht
        if let Some(g) = guide.filter(|_| !t(1).is_empty() && !t(1).contains('@')) {
            let full = format!("{}@{}", t(1), g.domain);
            self.form[1].set(&full);
        }
        let t = |i: usize| self.form[i].text.trim().to_string();
        let (mut imap, mut smtp, mut hint) = post::servers(&t(1));
        // Eigene Adresse bei Google & Co.: der gewählte Anbieter zählt
        if let Some(g) = guide.filter(|_| !post::known(&t(1))) {
            (imap, smtp, hint) = post::servers(&format!("x@{}", g.domain));
        }
        if mime::addresses(&t(1)).map(|a| a.len()) != Ok(1) {
            self.status = Some(("Bitte eine vollständige Mail-Adresse eingeben".into(), false));
            return;
        }
        let a = Account { name: t(0), mail: t(1), password: post::tidy(&self.form[2].text, if self.adjust { &self.form[3].text } else { &imap }), imap: if self.adjust { t(3) } else { imap }, smtp: if self.adjust { t(4) } else { smtp } };
        if a.imap.is_empty() || a.smtp.is_empty() {
            self.status = Some((if hint.is_empty() { "Bitte die Server eintragen" } else { hint }.into(), false));
            return;
        }
        if a.password.is_empty() {
            self.status = Some(("Bitte das Passwort eingeben".into(), false));
            return;
        }
        self.status = Some(("Anmelden …".into(), true));
        self.send(Cmd::Login(a));
    }

    /// Abmelden: Zugangsdaten von diesem Rechner löschen, die Mails bleiben beim Anbieter
    fn logout(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let (path, fresh) = (self.path.clone(), Mail::new(PathBuf::new()));
        *self = fresh;
        self.path = path;
    }

    fn show(&mut self, ui: &mut Ui, uid: u32) {
        if self.open == Some(uid) {
            return;
        }
        self.open = Some(uid);
        self.body = None;
        self.ed.set(String::new());
        let f = self.raw();
        self.send(Cmd::Body(f, uid));
        ui.kick(PAGE, 1.0);
    }

    fn current(&self) -> Option<&Head> {
        self.open.and_then(|u| self.heads.iter().find(|h| h.uid == u))
    }

    fn compose(&mut self, ui: &mut Ui, kind: u32) {
        let mut c = Compose { to: Field::default(), subject: Field::default(), ed: Editor::new(WRITE), files: Vec::new(), reply: String::new(), answers: None, focus: TO, sending: false };
        c.ed.size = 14.0;
        if let (true, Some(h), Some(b)) = (kind != NEW, self.current().cloned(), &self.body) {
            let d = self.local(h.time);
            let pre = if kind == REPLY { "Re: " } else { "Fwd: " };
            c.subject.set(&if h.subject.to_lowercase().starts_with(&pre.to_lowercase()) { h.subject.clone() } else { format!("{pre}{}", h.subject) });
            let quoted: String = b.text.lines().map(|l| format!("> {l}\n")).collect();
            if kind == REPLY {
                c.to.set(&h.address);
                c.reply = b.references.clone();
                c.answers = Some((self.raw(), h.uid));
                c.ed.set(format!("\n\nAm {} um {} schrieb {}:\n{quoted}", d.date_de(), d.time_hm(), h.from));
                c.focus = WRITE;
            } else {
                c.files = b.files.clone();
                c.ed.set(format!("\n\n---- Weitergeleitete Nachricht ----\nVon: {} <{}>\nDatum: {}\nBetreff: {}\n\n{}", h.from, h.address, d.date_de(), h.subject, b.text));
            }
        }
        self.write = Some(c);
        self.status = None;
        ui.kick(SLIDE, 1.0);
    }

    fn local(&self, t: i64) -> DateTime {
        DateTime::from_unix(t + self.zone.offset_at(t) as i64)
    }

    fn submit(&mut self) {
        let (Some(a), Some(c)) = (&self.acc, &mut self.write) else { return };
        if c.sending {
            return;
        }
        let to = match mime::addresses(&c.to.text) {
            Ok(t) if t.is_empty() => Err("Bitte einen Empfänger eintragen".to_string()),
            r => r,
        };
        match to {
            Err(e) => self.status = Some((e, false)),
            Ok(to) => {
                let d = Draft { name: a.name.clone(), from: a.mail.clone(), to, subject: c.subject.text.clone(), text: c.ed.text.clone(), reply: c.reply.clone(), files: c.files.clone() };
                c.sending = true;
                let a = a.clone();
                // Gmail legt Gesendetes selbst ab
                let sent = if a.smtp.starts_with("smtp.gmail.com") { None } else { self.of_kind(Kind::Sent) };
                self.status = Some(("Wird gesendet …".into(), true));
                self.send(Cmd::Send(Box::new((a, d, sent))));
            }
        }
    }

    fn drop_draft(&mut self, ui: &mut Ui, quit: bool) {
        let empty = self.write.as_ref().is_none_or(|c| c.ed.text.trim().is_empty() && c.to.text.is_empty() && c.files.is_empty());
        if empty {
            self.write = None;
            ui.quit |= quit;
        } else {
            self.ask = Some(quit);
        }
    }

    fn visible(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..self.heads.len()).filter(|&i| q.is_empty() || [&self.heads[i].from, &self.heads[i].subject, &self.heads[i].address].iter().any(|t| t.to_lowercase().contains(&q))).collect()
    }

    fn delete(&mut self, ui: &mut Ui) {
        let (Some(uid), Some(t)) = (self.open, self.of_kind(Kind::Trash)) else {
            self.status = Some(("Dieses Konto hat keinen Papierkorb".into(), false));
            return;
        };
        let f = self.raw();
        if f == t {
            self.status = Some(("Liegt schon im Papierkorb, dein Anbieter leert ihn von selbst".into(), false));
            return;
        }
        self.send(Cmd::Move(f, uid, t));
        let i = self.heads.iter().position(|h| h.uid == uid).unwrap_or(0);
        self.heads.retain(|h| h.uid != uid);
        self.total = self.total.saturating_sub(1);
        (self.open, self.body) = (None, None);
        if let Some(h) = self.heads.get(i.min(self.heads.len().saturating_sub(1))) {
            let u = h.uid;
            self.show(ui, u);
        }
    }

    fn on(&mut self, ui: &mut Ui, n: Note) {
        ui.dirty = true;
        self.busy = self.busy.saturating_sub(1);
        match n {
            Note::Folders(a, f) => {
                if self.acc.as_ref() != Some(&a) || !self.path.exists() {
                    let t = format!("name={}\nmail={}\npasswort={}\nimap={}\nsmtp={}\n", a.name, a.mail, a.password, a.imap, a.smtp);
                    if let Err(e) = write_private(&self.path, t.as_bytes()) {
                        self.status = Some((e, false));
                    } else {
                        self.status = None;
                    }
                }
                (self.acc, self.folders, self.folder, self.focus) = (Some(a), f, 0, 0);
                self.form = Default::default();
                self.form[2].secret = true;
                self.reload();
            }
            Note::Heads(f, h, n) if f == self.raw() => {
                (self.heads, self.total) = (h, n);
                if self.status.as_ref().is_some_and(|s| !s.1) {
                    self.status = None;
                }
            }
            Note::Body(u, b) if Some(u) == self.open => {
                self.ed.set(if b.text.is_empty() { "(kein Text)".into() } else { b.text.clone() });
                self.body = Some(b);
                let f = self.raw();
                if let Some(h) = self.heads.iter_mut().find(|h| h.uid == u && !h.seen) {
                    h.seen = true;
                    self.send(Cmd::Flag(f, u, "\\Seen", true));
                }
            }
            Note::Sent(e) => {
                if let Some((f, u)) = self.write.take().and_then(|c| c.answers) {
                    self.heads.iter_mut().filter(|h| h.uid == u).for_each(|h| h.answered = true);
                    self.send(Cmd::Flag(f, u, "\\Answered", true));
                }
                self.status = Some(match e {
                    None => ("Gesendet".into(), true),
                    Some(e) => (format!("Gesendet, aber nicht in „Gesendet“ abgelegt: {e}"), false),
                });
            }
            Note::SendFailed(e) => {
                if let Some(c) = &mut self.write {
                    c.sending = false;
                }
                self.status = Some((format!("Nicht gesendet: {e}"), false));
            }
            Note::LoginFailed(e) => {
                let own = if e.starts_with(post::REJECTED) { self.guide().map_or("", |g| g.wrong) } else { "" };
                // Die Antwort des Servers immer mit zeigen: nur sie nennt den wahren Grund
                let said = e.strip_prefix(post::REJECTED).map(|s| s.trim_start_matches([':', ' '])).filter(|s| !s.is_empty());
                self.status = Some((
                    match said {
                        Some(s) if !own.is_empty() => format!("{own} Antwort des Servers: „{s}“"),
                        _ => e,
                    },
                    false,
                ));
            }
            Note::Failed(e) => self.status = Some((e, false)),
            _ => {}
        }
    }

    /// Anleitung zur eingetippten Adresse, sonst zum gewählten Anbieter
    fn guide(&self) -> Option<&'static Guide> {
        let imap = post::servers(&self.form[1].text).0;
        let own = GUIDES.iter().find(|g| !g.domain.is_empty() && post::known(&self.form[1].text) && post::servers(&format!("x@{}", g.domain)).0 == imap);
        own.or(self.pick.filter(|_| !post::known(&self.form[1].text)).map(|p| &GUIDES[p]))
    }

    /// Erster Schritt: Wo ist dein Postfach?
    fn draw_pick(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let pal = ui.pal.clone();
        let (w, hh) = (460.0, 330.0);
        let (x, y) = ((ui.w - w) / 2.0, ((ui.h - hh) / 2.0).max(8.0));
        ui.round(cv, rect(x, y, w, hh), 18.0, pal.card);
        ui.label(cv, F::Bold, rect(x, y + 20.0, w, 30.0), "Wo ist dein Postfach?", 20.0, pal.text, 1);
        ui.label(cv, F::Ui, rect(x, y + 50.0, w, 20.0), "Deine Daten bleiben auf diesem Rechner", 12.5, pal.text_dim, 1);
        for (i, g) in GUIDES.iter().enumerate() {
            let (tw, th) = ((w - 48.0 - 24.0) / 3.0, 100.0);
            let r = rect(x + 24.0 + (i % 3) as f32 * (tw + 12.0), y + 88.0 + (i / 3) as f32 * (th + 12.0), tw, th);
            let id = PICK + i as u32;
            let glow = ui.glow(id);
            ui.round(cv, r, 14.0, pal.fg.with_alpha(0.06 + 0.07 * glow));
            let (cx, cy) = (x + 24.0 + (i % 3) as f32 * (tw + 12.0) + tw / 2.0, r.y as f32 + 38.0);
            ui.circle(cv, cx, cy, 20.0 + glow, g.color);
            if g.domain.is_empty() {
                ui.icon(cv, Icon::Plus, cx - 9.0, cy - 9.0, 18.0, Color::WHITE);
            } else {
                ui.label(cv, F::Bold, rect(cx - 20.0, cy - 20.0, 40.0, 40.0), &g.name[..1], 18.0, Color::WHITE, 1);
            }
            ui.label(cv, F::Bold, rect(r.x as f32, r.y as f32 + 66.0, tw, 20.0), g.name, 13.0, pal.text, 1);
            ui.hit(r, id);
        }
    }

    fn draw_form(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        if self.pick.is_none() {
            return self.draw_pick(ui, cv);
        }
        let pal = ui.pal.clone();
        let w = 440.0;
        let inner = w - 48.0;
        let guide = self.guide().unwrap_or(&GUIDES[5]);
        let steps: Vec<Vec<String>> = guide.steps.iter().map(|t| lines(ui, t, 12.5, inner - 30.0)).collect();
        let steps_h: f32 = steps.iter().map(|l| l.len() as f32 * 17.0 + 8.0).sum::<f32>() + if steps.is_empty() { 0.0 } else { 48.0 };
        let (t, c) = match &self.status {
            Some((t, ok)) => (t.clone(), if *ok { pal.text_dim } else { RED.mix(pal.text, 0.5) }),
            None if steps.is_empty() => (post::servers(&self.form[1].text).2.to_string(), pal.text_dim),
            None => Default::default(),
        };
        let note = lines(ui, &t, 12.0, inner);
        let fields = if self.adjust { 5.0 } else { 3.0 };
        let hh = ui.place("konto:hoehe", 86.0 + steps_h + fields * 42.0 + 6.0 * 17.0 + 8.0 + 92.0);
        let (x, y) = ((ui.w - w) / 2.0, ((ui.h - hh) / 2.0).max(8.0));
        ui.round(cv, rect(x, y, w, hh), 18.0, pal.card);
        ui.button(cv, rect(x + 16.0, y + 16.0, 72.0, 28.0), "Zurück", OTHER, false);
        let title = if guide.domain.is_empty() { "Mail-Konto".to_string() } else { format!("{} anmelden", guide.name) };
        ui.label(cv, F::Bold, rect(x, y + 20.0, w, 30.0), &title, 20.0, pal.text, 1);
        ui.label(cv, F::Ui, rect(x, y + 50.0, w, 20.0), "Deine Daten bleiben auf diesem Rechner", 12.5, pal.text_dim, 1);
        let mut fy = y + 86.0;
        for (i, l) in steps.iter().enumerate() {
            ui.circle(cv, x + 33.0, fy + 8.5, 9.0, pal.accent);
            ui.label(cv, F::Bold, rect(x + 24.0, fy, 18.0, 17.0), &(i + 1).to_string(), 11.0, Color::WHITE, 1);
            for t in l {
                ui.label(cv, F::Ui, rect(x + 54.0, fy, inner - 30.0, 17.0), t, 12.5, pal.text, 0);
                fy += 17.0;
            }
            fy += 8.0;
        }
        if !steps.is_empty() {
            ui.button(cv, rect(x + 24.0, fy, inner, 30.0), guide.link.0, OPEN, false);
            fy += 48.0;
        }
        let mail = if guide.domain.is_empty() { "Mail-Adresse".to_string() } else { format!("Mail-Adresse, z. B. name@{}", guide.domain) };
        let hints = ["Dein Name", &mail, guide.pass, "Eingang (IMAP), z. B. imap.firma.de:993", "Ausgang (SMTP), z. B. smtp.firma.de:465"];
        for (i, hint) in hints.iter().enumerate().take(fields as usize) {
            let on = self.focus == FORM + i as u32;
            // Neben dem Passwort: nachsehen, ob beim Tippen oder Einfügen alles ankam
            let show = if i == 2 { 92.0 } else { 0.0 };
            self.form[i].draw(ui, cv, rect(x + 24.0, fy, inner - show, 34.0), hint, None, FORM + i as u32, on);
            if i == 2 {
                ui.button(cv, rect(x + 24.0 + inner - 84.0, fy + 1.0, 84.0, 32.0), if self.form[2].secret { "Zeigen" } else { "Verbergen" }, SHOW, false);
            }
            fy += 42.0;
        }
        for l in note.iter().take(6) {
            ui.label(cv, F::Ui, rect(x + 24.0, fy, inner, 17.0), l, 12.0, c, 1);
            fy += 17.0;
        }
        let by = y + hh - 92.0;
        ui.button(cv, rect(x + 24.0, by, inner, 36.0), if self.busy > 0 { "Anmelden …" } else { "Anmelden" }, LOGIN, true);
        ui.button(cv, rect(x + 24.0, by + 46.0, inner, 30.0), if self.adjust { "Server automatisch wählen" } else { "Server selbst eintragen" }, SERVERS, false);
    }

    fn draw_folders(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let pal = ui.pal.clone();
        ui.button(cv, rect(12.0, 10.0, SIDE - 24.0, 32.0), "Neue Mail", NEW, true);
        let area = rect(0.0, 52.0, SIDE, ui.h - 52.0 - 44.0);
        let content = self.folders.len() as f32 * 34.0;
        let off = ui.scroller(FOLDERS, area, content);
        ui.clip(cv, area);
        if !self.folders.is_empty() {
            let y = ui.glide(MARK, self.folder as f32) * 34.0;
            ui.round(cv, rect(8.0, 52.0 - off + y, SIDE - 16.0, 32.0), 8.0, pal.fg.with_alpha(0.13));
        }
        for i in 0..self.folders.len() {
            let f = self.folders[i].clone();
            let y = 52.0 - off + i as f32 * 34.0;
            let r = rect(8.0, y, SIDE - 16.0, 32.0);
            let g = ui.glow(FOLDER + i as u32);
            ui.round(cv, r, 8.0, pal.fg.with_alpha(0.06 * g));
            let icon = match f.kind {
                Kind::Inbox => Icon::Download,
                Kind::Drafts => Icon::Doc,
                Kind::Sent => Icon::Send,
                Kind::Archive => Icon::Archive,
                Kind::Junk => Icon::Close,
                Kind::Trash => Icon::Trash,
                Kind::Other => Icon::Folder,
            };
            ui.icon(cv, icon, 17.0, y + 8.0, 16.0, pal.accent);
            ui.label(cv, if i == self.folder { F::Bold } else { F::Ui }, rect(42.0, y, SIDE - 80.0, 32.0), &f.name, 13.0, pal.text, 0);
            let new = if i == self.folder { self.heads.iter().filter(|h| !h.seen).count() } else { 0 };
            if new > 0 {
                ui.label(cv, F::Bold, rect(SIDE - 48.0, y, 32.0, 32.0), &new.to_string(), 12.0, pal.text_dim, 2);
            }
            ui.hit(r.intersect(&area), FOLDER + i as u32);
        }
        cv.reset_clip();
        let mail = self.acc.as_ref().map(|a| a.mail.clone()).unwrap_or_default();
        ui.label(cv, F::Ui, rect(14.0, ui.h - 40.0, SIDE - 58.0, 32.0), &mail, 11.5, pal.text_dim, 0);
        ui.tool(cv, SIDE - 40.0, ui.h - 39.0, Icon::Power, LOGOUT, false);
        ui.fill(cv, rect(SIDE, 0.0, 1.0, ui.h), pal.line);
    }

    fn draw_list(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let pal = ui.pal.clone();
        self.search.draw(ui, cv, rect(SIDE + 12.0, 11.0, MID - 60.0, 30.0), "Suchen", Some(Icon::Search), SEARCH, self.focus == SEARCH);
        ui.tool(cv, SIDE + MID - 40.0, 11.0, Icon::Restart, RELOAD, self.busy > 0);
        let area = rect(SIDE + 1.0, 52.0, MID - 1.0, ui.h - 52.0);
        let show = self.visible();
        let more = (self.heads.len() as u32) < self.total;
        let content = show.len() as f32 * ROW_H + if more { 50.0 } else { 8.0 };
        let off = ui.scroller(LIST, area, content);
        ui.clip(cv, area);
        let today = (now_unix() + self.zone.offset_at(now_unix()) as i64).div_euclid(86400);
        for (n, &i) in show.iter().enumerate() {
            let y = 52.0 - off + n as f32 * ROW_H;
            let r = rect(SIDE + 8.0, y, MID - 16.0, ROW_H - 4.0);
            if !r.overlaps(&area) {
                continue;
            }
            let h = self.heads[i].clone();
            let on = self.open == Some(h.uid) && self.write.is_none();
            let g = ui.glow(ROW + i as u32);
            ui.round(cv, r, 10.0, if on { pal.accent.with_alpha(0.85) } else { pal.fg.with_alpha(0.08 * g) });
            let (c, dim) = if on { (Color::WHITE, Color::WHITE.with_alpha(0.8)) } else { (pal.text, pal.text_dim) };
            let x = SIDE + 28.0;
            if !h.seen {
                ui.circle(cv, SIDE + 18.0, y + 19.0, 4.0, if on { Color::WHITE } else { pal.accent });
            }
            let d = self.local(h.time);
            let when = match today - (h.time + self.zone.offset_at(h.time) as i64).div_euclid(86400) {
                0 => d.time_hm(),
                1 => "Gestern".into(),
                _ => format!("{}.{}.{:02}", d.day, d.month, d.year % 100),
            };
            let sent = self.folders.get(self.folder).is_some_and(|f| matches!(f.kind, Kind::Sent | Kind::Drafts));
            let who = if sent && !h.to.is_empty() { format!("An {}", h.to) } else { h.from.clone() };
            let ww = ui.width(F::Ui, &when, 12.0) + 4.0;
            ui.label(cv, F::Ui, rect(SIDE + MID - 20.0 - ww, y + 9.0, ww, 20.0), &when, 12.0, dim, 2);
            ui.label(cv, if h.seen { F::Ui } else { F::Bold }, rect(x, y + 9.0, MID - 56.0 - ww, 20.0), &who, 13.5, c, 0);
            let s = if h.subject.is_empty() { "(kein Betreff)" } else { &h.subject };
            let s = if h.answered { format!("↩ {s}") } else { s.to_string() };
            ui.label(cv, F::Ui, rect(x, y + 32.0, MID - 48.0, 20.0), &s, 12.5, dim, 0);
            ui.hit(r.intersect(&area), ROW + i as u32);
        }
        if more {
            ui.button(cv, rect(SIDE + 60.0, 58.0 - off + show.len() as f32 * ROW_H, MID - 120.0, 30.0), "Ältere laden", MORE, false);
        }
        cv.reset_clip();
        ui.scrollbar(cv, area, off, content);
        if show.is_empty() {
            let t = if self.busy > 0 { "Lädt …" } else if self.search.text.is_empty() { "Keine Mails" } else { "Nichts gefunden" };
            ui.label(cv, F::Ui, rect(SIDE, 90.0, MID, 24.0), t, 13.0, pal.text_dim, 1);
        }
        ui.fill(cv, rect(SIDE + MID, 0.0, 1.0, ui.h), pal.line);
    }

    /// Anhänge als Reihe kleiner Schilder; gibt die Höhe zurück
    fn draw_files(ui: &mut Ui, cv: &mut Canvas, r: Rect, files: &[Attachment], icon: Icon) -> f32 {
        let (mut x, mut y) = (r.x as f32, r.y as f32);
        for (i, f) in files.iter().enumerate().take(40) {
            let kb = f.data.len() / 1024;
            let t = format!("{}  {}", f.name, if kb > 1024 { format!("{},{} MB", kb / 1024, kb % 1024 * 10 / 1024) } else { format!("{} KB", kb.max(1)) });
            let w = (ui.width(F::Ui, &t, 12.0) + 40.0).min(r.w as f32);
            if x + w > r.right() as f32 && x > r.x as f32 {
                x = r.x as f32;
                y += 34.0;
            }
            let g = ui.glow(FILE + i as u32);
            let c = rect(x, y, w, 28.0);
            ui.round(cv, c, 8.0, ui.pal.fg.with_alpha(0.09 + 0.08 * g));
            ui.icon(cv, icon, x + 8.0, y + 7.0, 14.0, ui.pal.accent);
            ui.label(cv, F::Ui, rect(x + 28.0, y, w - 36.0, 28.0), &t, 12.0, ui.pal.text, 0);
            ui.hit(c, FILE + i as u32);
            x += w + 8.0;
        }
        if files.is_empty() { 0.0 } else { y - r.y as f32 + 36.0 }
    }

    fn draw_status(&self, ui: &Ui, cv: &mut Canvas, r: Rect) {
        if let Some((t, ok)) = &self.status {
            ui.label(cv, F::Ui, r, t, 12.0, if *ok { ui.pal.text_dim } else { RED.mix(ui.pal.text, 0.5) }, 0);
        }
    }

    fn draw_write(&mut self, ui: &mut Ui, cv: &mut Canvas, x: f32, w: f32) {
        let pal = ui.pal.clone();
        let dy = 24.0 * ui.glide(SLIDE, 0.0);
        self.draw_status(ui, cv, rect(x + 16.0, 11.0, w - 330.0, 30.0));
        let c = self.write.as_mut().unwrap();
        ui.button(cv, rect(x + w - 306.0, 11.0, 90.0, 30.0), "Anhängen", ATTACH, false);
        ui.button(cv, rect(x + w - 208.0, 11.0, 96.0, 30.0), "Verwerfen", CANCEL, false);
        ui.button(cv, rect(x + w - 104.0, 11.0, 90.0, 30.0), if c.sending { "Sendet …" } else { "Senden" }, SEND, true);
        c.to.draw(ui, cv, rect(x + 16.0, 54.0 + dy, w - 32.0, 32.0), "An: name@beispiel.de", None, TO, c.focus == TO);
        c.subject.draw(ui, cv, rect(x + 16.0, 94.0 + dy, w - 32.0, 32.0), "Betreff", None, SUBJECT, c.focus == SUBJECT);
        let fh = Mail::draw_files(ui, cv, rect(x + 16.0, 136.0 + dy, w - 32.0, 30.0), &c.files, Icon::Close);
        ui.fill(cv, rect(x + 16.0, 136.0 + fh + dy, w - 32.0, 1.0), pal.line);
        let on = c.focus == WRITE && self.ask.is_none();
        c.ed.draw(ui, cv, rect(x, 140.0 + fh + dy, w, ui.h - 140.0 - fh - dy), on, "Schreib deine Nachricht …");
    }

    fn draw_read(&mut self, ui: &mut Ui, cv: &mut Canvas, x: f32, w: f32) {
        let pal = ui.pal.clone();
        let Some(h) = self.current().cloned() else {
            self.draw_status(ui, cv, rect(x + 16.0, 11.0, w - 32.0, 30.0));
            ui.label(cv, F::Ui, rect(x, ui.h / 2.0 - 20.0, w, 30.0), "Keine Mail ausgewählt", 15.0, pal.text_dim, 1);
            return;
        };
        self.draw_status(ui, cv, rect(x + 16.0, 11.0, w - 366.0, 30.0));
        let bx = x + w - 14.0;
        ui.button(cv, rect(bx - 92.0, 11.0, 92.0, 30.0), "Antworten", REPLY, true);
        ui.button(cv, rect(bx - 196.0, 11.0, 96.0, 30.0), "Weiterleiten", FORWARD, false);
        ui.tool(cv, bx - 236.0, 11.0, Icon::Trash, DELETE, false);
        ui.button(cv, rect(bx - 328.0, 11.0, 88.0, 30.0), "Ungelesen", UNREAD, false);
        let dy = 18.0 * ui.glide(PAGE, 0.0);
        let mut y = 56.0 + dy;
        for l in lines(ui, if h.subject.is_empty() { "(kein Betreff)" } else { &h.subject }, 19.0, w - 40.0).iter().take(2) {
            ui.label(cv, F::Bold, rect(x + 18.0, y, w - 36.0, 26.0), l, 18.0, pal.text, 0);
            y += 26.0;
        }
        let d = self.local(h.time);
        // Immer die echte Adresse zeigen: der Name allein lässt sich fälschen
        let from = if h.from == h.address { h.address.clone() } else { format!("{}  <{}>", h.from, h.address) };
        ui.label(cv, F::Ui, rect(x + 18.0, y + 2.0, w - 36.0, 20.0), &from, 13.0, pal.text, 0);
        let cc = self.body.as_ref().filter(|b| !b.cc.is_empty()).map(|b| format!("  ·  Kopie: {}", b.cc)).unwrap_or_default();
        ui.label(cv, F::Ui, rect(x + 18.0, y + 22.0, w - 36.0, 20.0), &format!("{} um {}  ·  An {}{cc}", d.date_long_de(), d.time_hm(), h.to), 12.0, pal.text_dim, 0);
        y += 52.0;
        if let Some(b) = &self.body {
            y += Mail::draw_files(ui, cv, rect(x + 18.0, y, w - 36.0, 30.0), &b.files, Icon::Download);
        }
        ui.fill(cv, rect(x + 18.0, y, w - 36.0, 1.0), pal.line);
        if self.body.is_some() {
            self.ed.draw(ui, cv, rect(x + 2.0, y + 6.0, w - 2.0, ui.h - y - 6.0), self.focus == READ, "");
        } else {
            ui.label(cv, F::Ui, rect(x, y + 40.0, w, 24.0), "Lädt …", 13.0, pal.text_dim, 1);
        }
    }
}

fn wipe_field(f: &mut Field) {
    *f = Field::default();
    f.secret = true;
}

fn lines(ui: &Ui, t: &str, px: f32, w: f32) -> Vec<String> {
    let mut out = vec![String::new()];
    for wd in t.split_whitespace() {
        let last = out.last_mut().unwrap();
        let cand = if last.is_empty() { wd.to_string() } else { format!("{last} {wd}") };
        if !last.is_empty() && ui.width(F::Ui, &cand, px) > w {
            out.push(wd.into());
        } else {
            *last = cand;
        }
    }
    out
}

impl App for Mail {
    fn title(&self) -> String {
        "Mail".into()
    }

    fn timeout(&self) -> i32 {
        if self.busy > 0 || self.chooser.is_some() { 60 } else if self.folders.is_empty() { -1 } else { CHECK as i32 }
    }

    fn close(&mut self, ui: &mut Ui) -> bool {
        if self.write.as_ref().is_some_and(|c| c.sending) {
            self.status = Some(("Die Mail wird noch gesendet".into(), false));
            ui.dirty = true;
            return false;
        }
        self.drop_draft(ui, true);
        ui.dirty = true;
        ui.quit
    }

    fn tick(&mut self, ui: &mut Ui) {
        while let Ok(n) = self.rx.try_recv() {
            self.on(ui, n);
        }
        if let Some(r) = &self.chooser {
            if let Ok(v) = r.try_recv() {
                self.chooser = None;
                ui.dirty = true;
                for p in v {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let used: usize = self.write.as_ref().map(|c| c.files.iter().map(|f| f.data.len()).sum()).unwrap_or(0);
                    let big = std::fs::metadata(&p).map(|m| m.len() as usize + used > 18 << 20).unwrap_or(true);
                    match std::fs::read(&p) {
                        _ if big => self.status = Some((format!("„{name}“ ist zu groß (zusammen höchstens 18 MB)"), false)),
                        Ok(data) => {
                            if let Some(c) = &mut self.write {
                                c.files.push(Attachment { name, data });
                            }
                        }
                        Err(e) => self.status = Some((format!("„{name}“: {e}"), false)),
                    }
                }
            }
        }
        if self.busy == 0 && ticks() > self.checked + CHECK {
            self.reload();
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        if self.acc.is_none() {
            return self.draw_form(ui, cv);
        }
        self.draw_folders(ui, cv);
        self.draw_list(ui, cv);
        let x = SIDE + MID + 1.0;
        let w = ui.w - x;
        if self.write.is_some() { self.draw_write(ui, cv, x, w) } else { self.draw_read(ui, cv, x, w) }
        if self.ask.is_some() {
            let pal = ui.pal.clone();
            let all = rect(0.0, 0.0, ui.w, ui.h);
            ui.fill(cv, all, Color::BLACK.with_alpha(0.35));
            ui.hit(all, 0);
            let (bx, by) = ((ui.w - 380.0) / 2.0, (ui.h - 140.0) / 2.0);
            ui.round(cv, rect(bx, by, 380.0, 140.0), 16.0, pal.window_solid);
            ui.ring(cv, rect(bx, by, 380.0, 140.0), 16.0, 1.0, pal.border);
            ui.label(cv, F::Bold, rect(bx + 20.0, by + 18.0, 340.0, 24.0), "Nachricht verwerfen?", 15.0, pal.text, 0);
            ui.label(cv, F::Ui, rect(bx + 20.0, by + 44.0, 340.0, 22.0), "Sie wurde noch nicht gesendet.", 13.0, pal.text_dim, 0);
            ui.button(cv, rect(bx + 120.0, by + 92.0, 110.0, 32.0), "Verwerfen", CANCEL, false);
            ui.button(cv, rect(bx + 240.0, by + 92.0, 120.0, 32.0), "Weiterschreiben", STAY, true);
        }
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        if let Some(quit) = self.ask {
            match id {
                CANCEL => {
                    (self.write, self.ask, self.status) = (None, None, None);
                    ui.quit |= quit;
                }
                STAY => self.ask = None,
                _ => {}
            }
            return;
        }
        match id {
            SHOW => self.form[2].secret = !self.form[2].secret,
            _ if (FORM..FORM + 5).contains(&id) => {
                self.focus = id;
                self.form[(id - FORM) as usize].press(ui);
            }
            _ if (PICK..PICK + GUIDES.len() as u32).contains(&id) => {
                (self.pick, self.status, self.focus) = (Some((id - PICK) as usize), None, FORM);
            }
            OTHER if self.busy == 0 => {
                (self.pick, self.status, self.adjust) = (None, None, false);
                wipe_field(&mut self.form[2]);
            }
            OPEN => {
                if let Some(g) = self.guide() {
                    let at = g.link.1.trim_start_matches("https://");
                    self.status = Some(if browse(g.link.1) { (format!("{at} öffnet sich im Browser"), true) } else { (format!("Kein Browser gefunden. Öffne diese Adresse z. B. am Handy: {at}"), true) });
                }
            }
            LOGIN if self.busy == 0 => self.login(),
            SERVERS => {
                self.adjust = !self.adjust;
                if self.adjust {
                    let s = post::servers(&self.form[1].text);
                    self.form[3].set(&s.0);
                    self.form[4].set(&s.1);
                }
            }
            LOGOUT => {
                const ASK: &str = "Noch einmal klicken: meldet ab und löscht das Passwort von diesem Rechner";
                if self.write.is_some() {
                    self.status = Some(("Erst die offene Nachricht senden oder verwerfen".into(), false));
                } else if self.status.as_ref().is_some_and(|s| s.0 == ASK) {
                    self.logout();
                } else {
                    self.status = Some((ASK.into(), false));
                }
            }
            NEW | REPLY | FORWARD if self.write.is_none() && (id == NEW || self.body.is_some()) => self.compose(ui, id),
            RELOAD => self.reload(),
            MORE => {
                self.want += 100;
                self.reload();
            }
            DELETE => self.delete(ui),
            UNREAD => {
                if let Some(u) = self.open {
                    self.heads.iter_mut().filter(|h| h.uid == u).for_each(|h| h.seen = false);
                    let f = self.raw();
                    self.send(Cmd::Flag(f, u, "\\Seen", false));
                }
            }
            SEARCH => {
                self.focus = SEARCH;
                self.search.press(ui);
            }
            READ => {
                self.focus = READ;
                self.ed.press(ui);
            }
            SEND => self.submit(),
            CANCEL if !self.write.as_ref().is_some_and(|c| c.sending) => self.drop_draft(ui, false),
            ATTACH if self.chooser.is_none() => {
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let out = std::process::Command::new("/bin/lucent-files").args(["--waehlen", "oeffnen", "mehrere"]).stdin(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
                    let _ = tx.send(out.split('\0').filter_map(crate::text::from_uri).collect());
                });
                self.chooser = Some(rx);
            }
            TO | SUBJECT | WRITE => {
                if let Some(c) = &mut self.write {
                    c.focus = id;
                    match id {
                        TO => c.to.press(ui),
                        SUBJECT => c.subject.press(ui),
                        _ => c.ed.press(ui),
                    }
                }
            }
            _ if (FOLDER..FILE).contains(&id) => {
                let i = (id - FOLDER) as usize;
                if i != self.folder && i < self.folders.len() {
                    (self.folder, self.heads, self.total, self.want, self.open, self.body) = (i, Vec::new(), 0, 50, None, None);
                    ui.scrolls.remove(&LIST);
                    self.reload();
                }
            }
            _ if (FILE..MARK).contains(&id) => {
                let i = (id - FILE) as usize;
                if let Some(c) = &mut self.write {
                    if i < c.files.len() && !c.sending {
                        c.files.remove(i);
                    }
                } else if let Some(f) = self.body.as_ref().and_then(|b| b.files.get(i)) {
                    let dir = home().join("Downloads");
                    let p = free_path(&dir, &f.name);
                    let r = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| write_file(&p, &f.data));
                    self.status = Some(match r {
                        Ok(()) => (format!("In Downloads gesichert: {}", p.file_name().unwrap_or_default().to_string_lossy()), true),
                        Err(e) => (e, false),
                    });
                }
            }
            _ if id >= ROW => {
                if self.write.is_some() {
                    self.status = Some(("Erst die offene Nachricht senden oder verwerfen".into(), false));
                } else if let Some(u) = self.heads.get((id - ROW) as usize).map(|h| h.uid) {
                    self.focus = 0;
                    self.status = None;
                    self.show(ui, u);
                }
            }
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        if let Some(c) = &mut self.write {
            match c.focus {
                TO => c.to.drag(ui),
                SUBJECT => c.subject.drag(ui),
                _ => c.ed.drag(ui),
            }
        } else if (FORM..FORM + 5).contains(&self.focus) {
            self.form[(self.focus - FORM) as usize].drag(ui);
        } else if self.focus == SEARCH {
            self.search.drag(ui);
        } else if self.focus == READ {
            self.ed.drag(ui);
        }
    }

    fn release(&mut self, _: &mut Ui) {
        self.ed.release();
        self.search.mouse.release();
        self.form.iter_mut().for_each(|f| f.mouse.release());
        if let Some(c) = &mut self.write {
            c.to.mouse.release();
            c.subject.mouse.release();
            c.ed.release();
        }
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        let ctrl = ui.mods.ctrl && !ui.mods.altgr;
        if self.ask.is_some() {
            if matches!(key, Key::Escape | Key::Enter) {
                self.ask = None;
            }
            return;
        }
        if self.acc.is_none() && self.pick.is_none() {
            return;
        }
        if self.acc.is_none() {
            let n = if self.adjust { 5 } else { 3 };
            let i = self.focus.saturating_sub(FORM).min(n - 1);
            match key {
                Key::Tab | Key::Down => self.focus = FORM + (i + 1) % n,
                Key::Up => self.focus = FORM + (i + n - 1) % n,
                Key::Enter if i + 1 < n && self.form[i as usize + 1].text.is_empty() => self.focus = FORM + i + 1,
                Key::Enter if self.busy == 0 => self.login(),
                _ => {
                    if self.form[i as usize].key(ui, key) && self.busy == 0 {
                        self.status = None;
                    }
                }
            }
            return;
        }
        if let Some(c) = &mut self.write {
            if c.sending {
                return;
            }
            match (c.focus, key) {
                (_, Key::Enter) if ctrl => self.submit(),
                (_, Key::Escape) => self.drop_draft(ui, false),
                (TO, Key::Tab | Key::Enter) => c.focus = SUBJECT,
                (SUBJECT, Key::Tab | Key::Enter) => c.focus = WRITE,
                (TO, _) => _ = c.to.key(ui, key),
                (SUBJECT, _) => _ = c.subject.key(ui, key),
                _ => _ = c.ed.key(ui, key),
            }
            return;
        }
        if ctrl {
            match key {
                Key::Char('n') => return self.press(ui, NEW),
                Key::Char('r') => return self.press(ui, REPLY),
                Key::Char('f') => {
                    self.focus = SEARCH;
                    return self.search.caret.select_all(&self.search.text);
                }
                _ => {}
            }
        }
        match (self.focus, key) {
            (SEARCH, Key::Escape | Key::Enter) => {
                if key == Key::Escape {
                    self.search.set("");
                }
                self.focus = 0;
            }
            (SEARCH, _) => _ = self.search.key(ui, key),
            // Gelesenes lässt sich markieren und kopieren, aber nicht ändern
            (READ, Key::Char('c' | 'a')) if ctrl => _ = self.ed.key(ui, key),
            (_, Key::Delete) => self.delete(ui),
            (_, Key::Up | Key::Down) => {
                let show = self.visible();
                let at = show.iter().position(|&i| Some(self.heads[i].uid) == self.open);
                let n = match (at, key) {
                    (None, _) => 0,
                    (Some(i), Key::Up) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(show.len().saturating_sub(1)),
                };
                if let Some(u) = show.get(n).map(|&i| self.heads[i].uid) {
                    self.show(ui, u);
                }
            }
            _ => {}
        }
    }

    fn paste(&mut self, _: &mut Ui, t: &str) {
        if let Some(c) = &mut self.write {
            match c.focus {
                TO => c.to.paste(t),
                SUBJECT => c.subject.paste(t),
                _ => c.ed.insert(t),
            }
        } else if (FORM..FORM + 5).contains(&self.focus) {
            self.form[(self.focus - FORM) as usize].paste(t);
        } else if self.focus == SEARCH {
            self.search.paste(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schreiben_und_antworten() {
        let mut ui = Ui::new("");
        let mut m = Mail::demo(false);
        m.press(&mut ui, REPLY);
        let c = m.write.as_ref().unwrap();
        assert_eq!((c.to.text.as_str(), c.subject.text.as_str()), ("kim@example.org", "Re: Spielabend am Freitag?"));
        assert!(c.ed.text.contains("\n> Hi Alex,\n"));
        assert!(!m.close(&mut ui) && m.ask == Some(true), "erst fragen");
        m.press(&mut ui, STAY);
        m.press(&mut ui, CANCEL);
        m.press(&mut ui, CANCEL);
        assert!(m.write.is_none() && !ui.quit);
        m.press(&mut ui, FORWARD);
        assert_eq!(m.write.as_ref().unwrap().files.len(), 1);
        m.submit();
        assert!(!m.write.as_ref().unwrap().sending && !m.status.as_ref().unwrap().1, "ohne Empfänger geht nichts raus");
        m.write = None;
        assert!(m.close(&mut ui));
        // Lesebereich bleibt unverändert
        m.focus = READ;
        let before = m.ed.text.clone();
        m.key(&mut ui, Key::Char('x'));
        m.paste(&mut ui, "weg");
        assert_eq!(m.ed.text, before);
    }

    #[test]
    fn konto_nur_fuer_mich_lesbar() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("lucent-mail-{}", std::process::id()));
        let mut ui = Ui::new("");
        let mut m = Mail::demo(true);
        m.path = d.join("k/mail.conf");
        let a = Account { name: "A".into(), mail: "a@b.de".into(), password: "x=y".into(), imap: "i.b.de:993".into(), smtp: "s.b.de:465".into() };
        m.on(&mut ui, Note::Folders(a.clone(), vec![]));
        assert_eq!(std::fs::metadata(&m.path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load_account(&m.path), Some(a));
        assert!(m.form[2].text.is_empty(), "Passwort nicht im Formular lassen");
        m.logout();
        assert!(!m.path.exists() && m.acc.is_none());
        std::fs::write(d.join("a.pdf"), "").unwrap();
        assert_eq!(free_path(&d, "a.pdf"), d.join("a (2).pdf"));
        let _ = std::fs::remove_dir_all(&d);
        let z = Zone::load();
        assert!(date_header(0, &z).contains("1970"));
        // Microsoft geht nicht: klare Ansage statt Versuch
        m.form[1].set("a@outlook.com");
        m.form[2].set("x");
        m.login();
        assert!(m.status.as_ref().unwrap().0.contains("Microsoft") && m.busy == 0);
    }

    #[test]
    fn anbieter_fuehrt_zur_anmeldung() {
        let mut ui = Ui::new("");
        let mut m = Mail::demo(true);
        m.press(&mut ui, OTHER);
        assert!(m.pick.is_none() && m.form[2].text.is_empty() && m.form[2].secret);
        m.press(&mut ui, PICK + 1);
        m.form[1].set("alex");
        m.login();
        assert_eq!((m.form[1].text.as_str(), m.busy), ("alex@web.de", 0), "ohne Passwort geht nichts raus");
        m.on(&mut ui, Note::LoginFailed(format!("{}: LOGIN failed", post::REJECTED)));
        assert!(m.status.as_ref().unwrap().0.contains("POP3/IMAP"));
        m.on(&mut ui, Note::LoginFailed("imap.web.de antwortet nicht".into()));
        assert!(m.status.as_ref().unwrap().0.contains("antwortet nicht"));
        // Die Adresse zählt mehr als die Auswahl, bei eigener Adresse die Auswahl
        m.form[1].set("a@gmail.com");
        assert_eq!(m.guide().unwrap().name, "Gmail");
        m.form[1].set("a@firma.de");
        assert_eq!(m.guide().unwrap().name, "WEB.DE");
    }
}
