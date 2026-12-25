//! Laufwerke: USB-Sticks, SSDs und Partitionen ansehen und einrichten.
//!
//! Die App selbst darf nichts ändern. Das macht `lucent-box laufwerk …` (box/src/disks.rs) mit
//! dem Passwort; dort liegen auch alle Schutzprüfungen. Hier wird nur gezeigt und gefragt.

use crate::kit::{rect, App, Field, Ui, F, GREEN, ORANGE, RED};
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

const SIDE: f32 = 250.0;
const MIB: u64 = 1 << 20;
const GB: f64 = 1e9;

// Klickflächen
const SETUP: u32 = 1;
const IMAGE: u32 = 2;
const RELOAD: u32 = 3;
const CREATE: u32 = 4;
const FORMAT: u32 = 5;
const RENAME: u32 = 6;
const RESIZE: u32 = 7;
const DELETE: u32 = 8;
const OPEN: u32 = 9;
const EJECT: u32 = 10;
const DISK: u32 = 100;
const SLICE: u32 = 200;
const SHADE: u32 = 400;
const SHEET: u32 = 401;
const OK: u32 = 402;
const CANCEL: u32 = 403;
const NAME: u32 = 404;
const PASS: u32 = 405;
const SIZE: u32 = 406;
const SLIDER: u32 = 407;
const SURE: u32 = 408;
const PICK: u32 = 409;
const FS: u32 = 420;
const TABLE: u32 = 430;
// Bewegungen
const RISE: u32 = 500;
const PROGRESS: u32 = 501;
const SWITCH: u32 = 502;

#[derive(Clone, Default, PartialEq, Debug)]
struct Part {
    name: String,
    num: u32,
    start: u64,
    size: u64,
    fs: String,
    label: String,
    mount: String,
    least: u64,
    /// Freier Platz, wenn eingehängt
    free: Option<u64>,
}

#[derive(Clone, Default, PartialEq, Debug)]
struct Disk {
    name: String,
    size: u64,
    model: String,
    bus: String,
    removable: bool,
    readonly: bool,
    table: String,
    system: bool,
    stamp: String,
    parts: Vec<Part>,
}

/// Stück eines Laufwerks: Partition oder freier Platz
#[derive(Clone, PartialEq, Debug)]
struct Slice {
    part: Option<Part>,
    start: u64,
    size: u64,
}

fn parse(t: &str) -> Vec<Disk> {
    let mut v: Vec<Disk> = Vec::new();
    for l in t.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        match f[0] {
            "disk" if f.len() >= 11 => v.push(Disk { name: f[1].into(), size: n(2), model: f[3].into(), bus: f[4].into(), removable: f[5] == "1", readonly: f[6] == "1", table: f[7].into(), system: f[9] == "1", stamp: f[10].into(), parts: Vec::new() }),
            "part" if f.len() >= 9 => {
                if let Some(d) = v.last_mut() {
                    let free = (!f[7].is_empty()).then(|| lsys::disk_space(f[7]).map(|s| s.0)).flatten();
                    d.parts.push(Part { name: f[1].into(), num: n(2) as u32, start: n(3), size: n(4), fs: f[5].into(), label: f[6].into(), mount: f[7].into(), least: n(8), free });
                }
            }
            _ => {}
        }
    }
    // Sticks zuerst: Um die geht es fast immer
    v.sort_by_key(|d| (d.system, !d.removable, d.name.clone()));
    v
}

impl Disk {
    fn title(&self) -> String {
        if self.model.is_empty() { self.name.clone() } else { self.model.clone() }
    }

    /// Ende des nutzbaren Platzes: GPT hält am Schluss eine Kopie seiner Tabelle
    fn end(&self) -> u64 {
        match self.table.as_str() {
            "gpt" => self.size.saturating_sub(MIB),
            // MBR kann nicht weiter zählen
            _ => self.size.min(2 << 40),
        }
    }

    fn slices(&self) -> Vec<Slice> {
        let mut v = Vec::new();
        let mut at = MIB;
        let gap = |from: u64, to: u64| (to > from && to - from >= 8 * MIB).then(|| Slice { part: None, start: from, size: to - from });
        // Der Behälter einer erweiterten MBR-Partition zählt nicht, nur was darin liegt
        let real = |p: &&Part| !self.parts.iter().any(|o| o.num != p.num && o.start > p.start && o.start + o.size <= p.start + p.size);
        for p in self.parts.iter().filter(real) {
            v.extend(gap(at, p.start));
            v.push(Slice { part: Some(p.clone()), start: p.start, size: p.size });
            at = at.max(p.start + p.size);
        }
        if !self.table.is_empty() {
            v.extend(gap(at, self.end()));
        }
        v
    }

    /// So weit könnte diese Partition wachsen
    fn room(&self, p: &Part) -> u64 {
        self.parts.iter().filter(|o| o.start > p.start).map(|o| o.start).min().unwrap_or(self.end()).saturating_sub(p.start) / MIB * MIB
    }
}

/// Dateisysteme zur Auswahl: Kennung, Name, längster Name, Erklärung
const SYSTEMS: [(&str, &str, usize, &str); 5] = [
    ("exfat", "exFAT", 11, "Für Sticks: läuft unter VitreOS, Windows und macOS, auch mit großen Dateien"),
    ("vfat", "FAT32", 11, "Für ältere Geräte, Autoradios und Konsolen. Dateien höchstens 4 GB"),
    ("ntfs", "NTFS", 32, "Für Platten, die auch Windows benutzt. macOS kann nur lesen"),
    ("ext4", "ext4", 16, "Für Linux und VitreOS, zum Beispiel für Spiele. Windows kann es nicht lesen"),
    ("windows", "Windows", 32, "Alles für die Installation: EFI, MSR und NTFS. Windows 11 braucht 64 GB"),
];
const WINDOWS: usize = 4;

fn system_name(id: &str) -> &str {
    match SYSTEMS.iter().find(|s| s.0 == id) {
        Some(s) => s.1,
        None if id == "msr" => "Von Windows reserviert",
        None if id.is_empty() => "Nicht formatiert",
        None => id,
    }
}

fn tone(id: &str) -> Color {
    match id {
        "exfat" => Color::rgb(0x0A, 0x84, 0xFF),
        "vfat" => Color::rgb(0x64, 0xD2, 0xFF),
        "ntfs" => Color::rgb(0xBF, 0x5A, 0xF2),
        "ext4" => GREEN,
        "" | "msr" => Color::rgb(0x8E, 0x8E, 0x93),
        _ => ORANGE,
    }
}

fn human(n: u64) -> String {
    const U: [&str; 5] = ["Byte", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 999.95 && i < 4 {
        v /= 1000.0;
        i += 1;
    }
    let t = if i < 3 || v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {}", t.trim_end_matches(".0").replace('.', ","), U[i])
}

/// „12,5“ in GB als Bytes
fn gigabytes(t: &str) -> Option<u64> {
    let v: f64 = t.trim().trim_end_matches("GB").trim().replace(',', ".").parse().ok()?;
    (v.is_finite() && v > 0.0 && v < 1e6).then_some((v * GB) as u64)
}

fn in_gigabytes(n: u64) -> String {
    let t = format!("{:.2}", (n as f64 / GB * 100.0).floor() / 100.0);
    t.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Setup,
    Image,
    Create,
    Format,
    Rename,
    Resize,
    Delete,
}

/// Rückfrage vor einer Änderung
struct Sheet {
    kind: Kind,
    disk: Disk,
    slice: Option<Slice>,
    fs: usize,
    table: usize,
    name: Field,
    size: Field,
    pass: Field,
    focus: u32,
    sure: bool,
    image: Option<PathBuf>,
    error: String,
    /// Kleinste und größte Größe
    span: (u64, u64),
}

impl Sheet {
    /// Dateisystem wählen. Ein Name, den niemand geändert hat, zieht mit
    fn system(&mut self, i: usize) {
        self.fs = i;
        self.error.clear();
        if i == WINDOWS && matches!(self.name.text.as_str(), "" | "USB-Stick" | "Daten") {
            self.name.set("Windows");
        }
    }

    /// Zeile für GPT oder MBR; Windows startet nur von GPT
    fn tables(&self) -> bool {
        self.kind == Kind::Setup && self.fs != WINDOWS
    }

    /// Gehen Daten verloren?
    fn erases(&self) -> bool {
        matches!(self.kind, Kind::Setup | Kind::Image | Kind::Format | Kind::Delete)
    }

    fn part(&self) -> Part {
        self.slice.as_ref().and_then(|s| s.part.clone()).unwrap_or_default()
    }

    fn bytes(&self) -> Option<u64> {
        // Volle Länge genau treffen, obwohl das Feld nur zwei Stellen zeigt
        if self.size.text == in_gigabytes(self.span.1) {
            return Some(self.span.1);
        }
        gigabytes(&self.size.text)
    }

    /// Angaben prüfen und den Befehl bauen
    fn command(&self) -> Result<Vec<String>, String> {
        let p = self.part();
        let (fs, _, most, _) = SYSTEMS[self.fs];
        let name = self.name.text.trim().to_string();
        let named = matches!(self.kind, Kind::Setup | Kind::Create | Kind::Format | Kind::Rename);
        let (id, most) = if self.kind == Kind::Rename { SYSTEMS.iter().find(|s| s.0 == p.fs).map_or(("", 0), |s| (s.0, s.2)) } else { (fs, most) };
        if named {
            if name.starts_with('-') || !name.chars().all(|c| c.is_alphanumeric() || " _-.".contains(c)) {
                return Err("Im Namen gehen nur Buchstaben, Ziffern, Leerzeichen, Punkt, _ und -".into());
            }
            if id == "vfat" && !name.is_ascii() {
                return Err("FAT32 erlaubt im Namen keine Umlaute".into());
            }
            if name.chars().count() > most {
                return Err(format!("Der Name ist zu lang, höchstens {most} Zeichen"));
            }
        }
        if self.erases() && !self.sure {
            return Err("Bitte erst bestätigen, dass die Daten gelöscht werden dürfen".into());
        }
        if fs == "windows" && matches!(self.kind, Kind::Setup | Kind::Create) {
            if self.kind == Kind::Create && self.disk.table != "gpt" {
                return Err("Windows braucht GPT – das Laufwerk zuerst neu einrichten".into());
            }
            let room = if self.kind == Kind::Setup { Some(self.disk.size) } else { self.bytes() };
            if room.is_some_and(|b| b < 32_000_000_000) {
                return Err("Windows braucht mindestens 32 GB, Windows 11 sogar 64 GB".into());
            }
        }
        let mut v: Vec<String> = Vec::new();
        let size = || self.bytes().filter(|b| *b >= self.span.0 && *b <= self.span.1).ok_or(format!("Die Größe muss zwischen {} und {} GB liegen", in_gigabytes(self.span.0 + 10_000_000), in_gigabytes(self.span.1)));
        let cmd = match self.kind {
            Kind::Setup => {
                v.extend([["gpt", "dos"][if self.fs == WINDOWS { 0 } else { self.table }].into(), fs.into(), name]);
                "einrichten"
            }
            Kind::Image => {
                v.push(self.image.as_ref().ok_or("Bitte erst ein Abbild wählen")?.to_string_lossy().into_owned());
                "abbild"
            }
            Kind::Create => {
                v.extend([self.slice.as_ref().map_or(0, |s| s.start).to_string(), size()?.to_string(), fs.into(), name]);
                "anlegen"
            }
            Kind::Format => {
                v.extend([p.name, fs.into(), name]);
                "formatieren"
            }
            Kind::Rename => {
                v.extend([p.name, name]);
                "name"
            }
            Kind::Resize => {
                v.extend([p.name, size()?.to_string()]);
                "groesse"
            }
            Kind::Delete => {
                v.push(p.name);
                "loeschen"
            }
        };
        Ok(["laufwerk", cmd, &self.disk.name, &self.disk.stamp].into_iter().map(String::from).chain(v).collect())
    }
}

enum News {
    List(Result<Vec<Disk>, String>),
    Step(String),
    Percent(f32),
    Done(Result<String, String>),
    Image(Option<PathBuf>),
}

struct Work {
    step: String,
    percent: Option<f32>,
}

pub struct Disks {
    list: Vec<Disk>,
    at: String,
    /// Gewähltes Stück, erkannt am Anfang
    picked: Option<u64>,
    sheet: Option<Sheet>,
    work: Option<Work>,
    note: Option<(String, bool)>,
    failed: String,
    loading: bool,
    again: bool,
    seen: String,
    tx: Sender<News>,
    rx: Receiver<News>,
}

fn boxed() -> Command {
    Command::new(std::env::var("LUCENT_BOX").unwrap_or_else(|_| "/bin/lucent-box".into()))
}

fn last_line(t: &str) -> String {
    t.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("Das hat nicht geklappt").trim_start_matches("lucent-box: ").to_string()
}

/// Ändert sich das, wurde etwas eingesteckt, abgezogen oder ausgeworfen
fn watch() -> String {
    let r = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    r("/proc/partitions") + &r("/run/lucent/medien")
}

/// Befehl ausführen und Fortschritt melden; das Passwort geht nur über die Standardeingabe
fn execute(args: Vec<String>, pass: String, tx: &Sender<News>) -> Result<String, String> {
    let mut c = boxed().args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("lucent-box: {e}"))?;
    if let Some(mut i) = c.stdin.take() {
        let _ = i.write_all(format!("{pass}\n").as_bytes());
    }
    let mut err = c.stderr.take();
    // Nebenher lesen, sonst bleibt das Programm bei langen Meldungen stehen
    let errors = std::thread::spawn(move || {
        let mut t = Vec::new();
        if let Some(e) = &mut err {
            let _ = e.read_to_end(&mut t);
        }
        String::from_utf8_lossy(&t).into_owned()
    });
    let mut done = String::new();
    for l in c.stdout.take().into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
        match l.split_once('\t') {
            Some(("schritt", s)) => drop(tx.send(News::Step(s.into()))),
            Some(("prozent", n)) => drop(tx.send(News::Percent(n.parse().unwrap_or(0.0)))),
            Some(("fertig", s)) => done = s.into(),
            _ => {}
        }
    }
    let ok = c.wait().is_ok_and(|s| s.success());
    let e = errors.join().unwrap_or_default();
    if ok { Ok(done) } else { Err(last_line(&e)) }
}

impl Disks {
    pub fn new() -> Disks {
        let mut d = Disks::empty();
        d.reload();
        d
    }

    fn empty() -> Disks {
        let (tx, rx) = channel();
        Disks { list: Vec::new(), at: String::new(), picked: None, sheet: None, work: None, note: None, failed: String::new(), loading: false, again: false, seen: watch(), tx, rx }
    }

    /// Beispiel für Vorschaubilder: `blatt` zeigt eine Rückfrage
    pub fn demo(what: &str) -> Disks {
        let mut d = Disks::empty();
        d.take(parse(DEMO));
        match what {
            "laufwerke-neu" => d.ask(Kind::Setup),
            "laufwerke-windows" => {
                d.at = "sdb".into();
                d.picked = d.disk().and_then(|x| x.slices().last().map(|s| s.start));
                d.ask(Kind::Create);
                if let Some(s) = &mut d.sheet {
                    s.system(WINDOWS);
                }
            }
            "laufwerke-groesse" => {
                d.picked = d.disk().and_then(|x| x.parts.get(1)).map(|p| p.start);
                d.ask(Kind::Resize);
            }
            "laufwerke-system" => d.at = "nvme0n1".into(),
            "laufwerke-arbeit" => d.work = Some(Work { step: "Schreibe Abbild".into(), percent: Some(42.0) }),
            _ => {}
        }
        d
    }

    fn reload(&mut self) {
        if self.loading {
            self.again = true;
            return;
        }
        self.loading = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let r = boxed().args(["laufwerk", "liste"]).stdin(Stdio::null()).output().map_err(|e| format!("lucent-box: {e}"));
            let _ = tx.send(News::List(r.and_then(|o| if o.status.success() { Ok(parse(&String::from_utf8_lossy(&o.stdout))) } else { Err(last_line(&String::from_utf8_lossy(&o.stderr))) })));
        });
    }

    fn take(&mut self, v: Vec<Disk>) {
        self.list = v;
        if !self.list.iter().any(|d| d.name == self.at) {
            self.at = self.list.first().map(|d| d.name.clone()).unwrap_or_default();
            self.picked = None;
        }
        let parts = self.disk().map(|d| d.slices()).unwrap_or_default();
        if !parts.iter().any(|s| Some(s.start) == self.picked) {
            self.picked = parts.first().map(|s| s.start);
        }
    }

    fn disk(&self) -> Option<&Disk> {
        self.list.iter().find(|d| d.name == self.at)
    }

    fn slice(&self) -> Option<Slice> {
        self.disk()?.slices().into_iter().find(|s| Some(s.start) == self.picked)
    }

    fn ask(&mut self, kind: Kind) {
        let Some(disk) = self.disk().filter(|d| !d.system && !d.readonly).cloned() else { return };
        let slice = self.slice();
        let part = slice.as_ref().and_then(|s| s.part.clone()).unwrap_or_default();
        let span = match kind {
            Kind::Resize => (part.least.max(16 * MIB), disk.room(&part)),
            _ => (16 * MIB, slice.as_ref().map_or(0, |s| s.size / MIB * MIB)),
        };
        let mut s = Sheet { kind, slice, fs: 0, table: 0, name: Field::default(), size: Field::default(), pass: Field::default(), focus: NAME, sure: false, image: None, error: String::new(), span, disk };
        s.pass.secret = true;
        match kind {
            Kind::Setup => {
                // Große interne Platten sind meist für Linux oder Spiele gedacht
                s.fs = if s.disk.removable { 0 } else { 3 };
                s.name.set("USB-Stick");
                if !s.disk.removable {
                    s.name.set("Daten");
                }
            }
            Kind::Create => {
                s.fs = if s.disk.removable { 0 } else { 3 };
                s.size.set(&in_gigabytes(span.1));
            }
            Kind::Format => {
                s.fs = SYSTEMS.iter().position(|x| x.0 == part.fs).unwrap_or(0);
                s.name.set(&part.label);
            }
            Kind::Rename => s.name.set(&part.label),
            Kind::Resize => {
                s.size.set(&in_gigabytes(part.size));
                s.focus = SIZE;
            }
            Kind::Image | Kind::Delete => s.focus = PASS,
        }
        let t = s.name.text.clone();
        s.name.caret.select_all(&t);
        self.note = None;
        self.sheet = Some(s);
    }

    fn confirm(&mut self) {
        let Some(s) = &mut self.sheet else { return };
        match s.command() {
            Err(e) => s.error = e,
            Ok(args) => {
                let pass = std::mem::take(&mut s.pass.text);
                self.sheet = None;
                self.note = None;
                self.work = Some(Work { step: "Bereite vor".into(), percent: None });
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let r = execute(args, pass, &tx);
                    let _ = tx.send(News::Done(r));
                });
            }
        }
    }

    fn choose_image(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let bin = std::env::var("LUCENT_FILES").unwrap_or_else(|_| "/bin/lucent-files".into());
            let o = Command::new(bin).args(["--waehlen", "oeffnen", "titel=Abbild wählen", "knopf=Auswählen", "filter!=Abbilder\t*.iso\t*.img", "filter=Alle Dateien\t*"]).stdin(Stdio::null()).output();
            let p = o.ok().and_then(|o| lsys::dbus::from_uri(String::from_utf8_lossy(&o.stdout).split('\0').next()?.trim()));
            let _ = tx.send(News::Image(p));
        });
    }

    /// Regler für die Größe auf den Zeiger setzen
    fn slide(&mut self, ui: &mut Ui) {
        let r = sheet_rect(ui, self.sheet.as_ref());
        let Some(s) = &mut self.sheet else { return };
        let (x, w) = (r.x as f32 + 24.0, r.w as f32 - 48.0);
        let t = ((ui.pointer.0 - x) / w).clamp(0.0, 1.0) as f64;
        let n = s.span.0 + ((s.span.1.saturating_sub(s.span.0)) as f64 * t) as u64;
        s.size.set(&if t > 0.995 { in_gigabytes(s.span.1) } else { in_gigabytes(n.max(s.span.0 + 10_000_000)) });
        s.error.clear();
        ui.dirty = true;
    }

    fn draw_side(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        ui.label(cv, F::Bold, rect(18.0, 14.0, 150.0, 24.0), "Laufwerke", 15.0, ui.pal.text, 0);
        ui.tool(cv, SIDE - 42.0, 11.0, Icon::Restart, RELOAD, false);
        let area = rect(0.0, 50.0, SIDE, ui.h - 50.0);
        let up = ui.scroller(DISK, area, self.list.len() as f32 * 64.0 + 12.0);
        ui.clip(cv, area);
        if let Some(i) = self.list.iter().position(|d| d.name == self.at) {
            let y = ui.glide(SWITCH, i as f32 * 64.0);
            ui.round(cv, rect(8.0, 50.0 + y - up, SIDE - 16.0, 60.0), 10.0, ui.pal.fg.with_alpha(0.12));
        }
        for (i, d) in self.list.iter().enumerate() {
            let id = DISK + i as u32;
            let r = rect(8.0, 50.0 + i as f32 * 64.0 - up, SIDE - 16.0, 60.0);
            let g = ui.glow(id);
            ui.round(cv, r, 10.0, ui.pal.fg.with_alpha(0.05 * g));
            let c = if d.system { ui.pal.text_dim } else { ui.pal.accent };
            ui.icon(cv, if d.removable { Icon::Usb } else { Icon::Drive }, r.x as f32 + 12.0, r.y as f32 + 18.0, 24.0, c);
            ui.label(cv, F::Bold, rect(r.x as f32 + 48.0, r.y as f32 + 10.0, r.w as f32 - 58.0, 20.0), &d.title(), 13.0, ui.pal.text, 0);
            let t = format!("{}{}", human(d.size), if d.system { " · System" } else if d.removable { " · Wechsellaufwerk" } else { "" });
            ui.label(cv, F::Ui, rect(r.x as f32 + 48.0, r.y as f32 + 30.0, r.w as f32 - 58.0, 18.0), &t, 12.0, ui.pal.text_dim, 0);
            ui.hit(r.intersect(&area), id);
        }
        cv.reset_clip();
        ui.fill(cv, rect(SIDE, 0.0, 1.0, ui.h), ui.pal.line);
    }

    fn draw_main(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (x, w) = (SIDE + 24.0, ui.w - SIDE - 48.0);
        let Some(d) = self.disk().cloned() else {
            let t = if !self.failed.is_empty() { self.failed.as_str() } else if self.loading { "Lädt …" } else { "Kein Laufwerk gefunden" };
            ui.label(cv, F::Ui, rect(x, ui.h / 2.0 - 20.0, w, 40.0), t, 14.0, ui.pal.text_dim, 1);
            return;
        };
        let locked = d.system || d.readonly;
        ui.label(cv, F::Bold, rect(x, 18.0, w - 300.0, 28.0), &d.title(), 19.0, ui.pal.text, 0);
        let bus = match d.bus.as_str() {
            "usb" => "USB",
            "nvme" => "NVMe-SSD",
            "sata" => "SATA",
            "mmc" => "Speicherkarte",
            _ => "Laufwerk",
        };
        let table = match d.table.as_str() {
            "gpt" => "GPT",
            "dos" => "MBR",
            _ => "ohne Partitionstabelle",
        };
        ui.label(cv, F::Ui, rect(x, 44.0, w - 300.0, 20.0), &format!("{bus} · {} · {table} · {}", human(d.size), d.name), 12.5, ui.pal.text_dim, 0);
        if !locked && self.work.is_none() {
            ui.button(cv, rect(x + w - 134.0, 22.0, 134.0, 32.0), "Neu einrichten …", SETUP, false);
            if d.removable {
                ui.button(cv, rect(x + w - 286.0, 22.0, 144.0, 32.0), "Abbild schreiben …", IMAGE, false);
            }
        }
        let slices = d.slices();
        // Balken: maßstäblich, aber jedes Stück bleibt anklickbar
        let bar = rect(x, 82.0, w, 62.0);
        ui.round(cv, bar, 12.0, ui.pal.fg.with_alpha(0.06));
        let least = 30.0f32;
        let total: f64 = slices.iter().map(|s| s.size as f64).sum::<f64>().max(1.0);
        let gaps = 3.0 * slices.len().saturating_sub(1) as f32;
        let room = (w - 8.0 - gaps - least * slices.len() as f32).max(0.0);
        let mut bx = x + 4.0;
        for (i, s) in slices.iter().enumerate() {
            let id = SLICE + i as u32;
            let sw = least + room * (s.size as f64 / total) as f32;
            let r = rect(bx, 86.0, sw, 54.0);
            let g = ui.glow(id);
            let on = Some(s.start) == self.picked;
            match &s.part {
                Some(p) => {
                    let c = tone(&p.fs);
                    ui.round(cv, r, 9.0, c.with_alpha(0.30 + 0.08 * g));
                    // Belegter Teil kräftiger
                    if let Some(f) = p.free {
                        let used = (1.0 - f as f32 / p.size.max(1) as f32).clamp(0.0, 1.0);
                        let old = cv.clip();
                        ui.clip(cv, rect(bx, 86.0, sw * used, 54.0));
                        ui.round(cv, r, 9.0, c.with_alpha(0.55));
                        cv.set_clip(old);
                    }
                }
                None => ui.round(cv, r, 9.0, ui.pal.fg.with_alpha(0.05 + 0.06 * g)),
            }
            if on {
                ui.ring(cv, r, 9.0, 2.0, ui.pal.text.with_alpha(0.85));
            }
            if sw > 70.0 {
                let t = s.part.as_ref().map_or("Frei".to_string(), part_title);
                ui.label(cv, F::Bold, rect(bx + 10.0, 93.0, sw - 18.0, 20.0), &t, 12.5, ui.pal.text, 0);
                ui.label(cv, F::Ui, rect(bx + 10.0, 113.0, sw - 18.0, 18.0), &human(s.size), 11.5, ui.pal.text_dim, 0);
            }
            ui.hit(r, id);
            bx += sw + 3.0;
        }
        if slices.is_empty() {
            ui.label(cv, F::Ui, bar, "Noch nicht eingerichtet – „Neu einrichten …“ macht es benutzbar", 13.0, ui.pal.text_dim, 1);
        }

        // Liste darunter
        let foot = 128.0;
        let area = rect(x, 158.0, w, ui.h - 158.0 - foot);
        let up = ui.scroller(SLICE, area, slices.len() as f32 * 48.0);
        ui.clip(cv, area);
        for (i, s) in slices.iter().enumerate() {
            let id = SLICE + i as u32;
            let r = rect(x, 158.0 + i as f32 * 48.0 - up, w, 46.0);
            let on = Some(s.start) == self.picked;
            let g = ui.glow(id);
            ui.round(cv, r, 10.0, ui.pal.fg.with_alpha(if on { 0.13 } else { 0.05 * g }));
            let (y, c) = (r.y as f32, s.part.as_ref().map_or(ui.pal.text_dim.mul_alpha(0.5), |p| tone(&p.fs)));
            ui.circle(cv, x + 17.0, y + 23.0, 5.0, c);
            let (t, sub) = match &s.part {
                Some(p) => {
                    let state = match (p.mount.as_str(), p.free) {
                        ("", _) => String::new(),
                        (m, _) if !m.starts_with("/run/media/") => " · vom System benutzt".into(),
                        (_, Some(f)) => format!(" · geöffnet, {} frei", human(f)),
                        _ => " · geöffnet".into(),
                    };
                    (part_title(p), format!("{} · {}{state}", system_name(&p.fs), p.name))
                }
                None => ("Freier Platz".into(), "Hier passt eine neue Partition hin".into()),
            };
            ui.label(cv, F::Bold, rect(x + 34.0, y + 5.0, w - 150.0, 20.0), &t, 13.0, ui.pal.text, 0);
            ui.label(cv, F::Ui, rect(x + 34.0, y + 23.0, w - 150.0, 18.0), &sub, 12.0, ui.pal.text_dim, 0);
            ui.label(cv, F::Ui, rect(x + w - 114.0, y, 100.0, 46.0), &human(s.size), 13.0, ui.pal.text, 2);
            ui.hit(r.intersect(&area), id);
        }
        cv.reset_clip();
        ui.scrollbar(cv, area, up, slices.len() as f32 * 48.0);

        // Fuß: was sich mit dem Gewählten machen lässt, darunter Meldungen
        let fy = ui.h - foot + 8.0;
        ui.fill(cv, rect(SIDE + 1.0, fy - 6.0, ui.w - SIDE - 1.0, 1.0), ui.pal.line);
        if let Some(k) = &self.work {
            let (step, percent) = (k.step.clone(), k.percent);
            ui.label(cv, F::Bold, rect(x, fy + 8.0, w, 22.0), &match percent {
                Some(p) => format!("{step} … {p:.0} %"),
                None => format!("{step} …"),
            }, 13.5, ui.pal.text, 0);
            let r = rect(x, fy + 38.0, w, 8.0);
            ui.round(cv, r, 4.0, ui.pal.fg.with_alpha(0.12));
            let p = ui.glide(PROGRESS, percent.unwrap_or(4.0) / 100.0).clamp(0.02, 1.0);
            ui.round(cv, rect(x, fy + 38.0, w * p, 8.0), 4.0, ui.pal.accent);
            ui.label(cv, F::Ui, rect(x, fy + 54.0, w, 20.0), "Bitte das Laufwerk nicht abziehen und den PC nicht ausschalten", 12.5, ui.pal.text_dim, 0);
            return;
        }
        if locked {
            ui.icon(cv, Icon::Lock, x, fy + 14.0, 18.0, ui.pal.text_dim);
            let t = if d.system { "Dieses Laufwerk gehört zum laufenden System und ist deshalb vor Änderungen geschützt" } else { "Dieses Laufwerk ist schreibgeschützt" };
            ui.label(cv, F::Ui, rect(x + 28.0, fy + 10.0, w - 28.0, 26.0), t, 13.0, ui.pal.text, 0);
        } else if let Some(s) = self.slice() {
            let mut acts: Vec<(&str, u32)> = Vec::new();
            match &s.part {
                None => acts.push(("Partition anlegen …", CREATE)),
                Some(p) => {
                    if d.removable && matches!(p.fs.as_str(), "exfat" | "vfat" | "ntfs" | "ext4" | "iso9660") {
                        acts.push(("Öffnen", OPEN));
                    }
                    if !p.mount.is_empty() {
                        acts.push(("Auswerfen", EJECT));
                    }
                    if p.num > 0 {
                        acts.push(("Formatieren …", FORMAT));
                        if SYSTEMS.iter().any(|f| f.0 == p.fs) {
                            acts.push(("Umbenennen …", RENAME));
                        }
                        if p.fs == "ext4" {
                            acts.push(("Größe …", RESIZE));
                        }
                        acts.push(("Löschen …", DELETE));
                    }
                }
            }
            let mut ax = x;
            for (t, id) in acts {
                let bw = ui.width(F::Bold, t, 12.5) + 28.0;
                ui.button(cv, rect(ax, fy + 8.0, bw, 32.0), t, id, id == CREATE);
                ax += bw + 8.0;
            }
        }
        if let Some((t, ok)) = &self.note {
            ui.icon(cv, if *ok { Icon::Check } else { Icon::Close }, x, fy + 56.0, 14.0, if *ok { GREEN } else { RED });
            // Lange Fehlermeldungen bekommen eine zweite Zeile
            let c = if *ok { ui.pal.text } else { RED };
            for (i, l) in wrap(ui, t, 12.5, w - 24.0).iter().take(2).enumerate() {
                ui.label(cv, F::Ui, rect(x + 22.0, fy + 52.0 + 18.0 * i as f32, w - 22.0, 22.0), l, 12.5, c, 0);
            }
        }
    }

    fn draw_sheet(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let r = sheet_rect(ui, self.sheet.as_ref());
        let Some(s) = &mut self.sheet else { return };
        ui.fill(cv, rect(0.0, 0.0, ui.w, ui.h), Color::rgb(0, 0, 0).with_alpha(0.4));
        ui.hit(rect(0.0, 0.0, ui.w, ui.h), SHADE);
        let (dy, come) = ui.arrive(cv, RISE, r, 26.0);
        let r = r.translate(0, dy as i32);
        ui.round(cv, r, 14.0, ui.pal.window_solid);
        ui.round(cv, r, 14.0, ui.pal.card);
        ui.ring(cv, r, 14.0, 1.0, ui.pal.line);
        ui.hit(r, SHEET);
        let p = s.part();
        let what = if matches!(s.kind, Kind::Setup | Kind::Image) { s.disk.title() } else { part_title(&p) };
        let (title, text, button) = match s.kind {
            Kind::Setup if s.fs == WINDOWS => ("Laufwerk neu einrichten", format!("„{what}“ wird für die Windows-Installation vorbereitet"), "Einrichten"),
            Kind::Setup => ("Laufwerk neu einrichten", format!("„{what}“ bekommt eine einzige, frische Partition"), "Einrichten"),
            Kind::Image => ("Abbild schreiben", format!("Macht aus „{what}“ einen startfähigen Installationsstick"), "Schreiben"),
            Kind::Create => ("Partition anlegen", format!("Im freien Platz von „{}“", s.disk.title()), "Anlegen"),
            Kind::Format => ("Partition formatieren", format!("„{what}“ auf „{}“", s.disk.title()), "Formatieren"),
            Kind::Rename => ("Partition umbenennen", format!("„{what}“ auf „{}“", s.disk.title()), "Umbenennen"),
            Kind::Resize => ("Größe ändern", format!("„{what}“ · jetzt {} · die Daten bleiben erhalten", human(p.size)), "Ändern"),
            Kind::Delete => ("Partition löschen", format!("„{what}“ auf „{}“ wird zu freiem Platz", s.disk.title()), "Löschen"),
        };
        let (x, w) = (r.x as f32 + 24.0, r.w as f32 - 48.0);
        let mut y = r.y as f32 + 20.0;
        ui.label(cv, F::Bold, rect(x, y, w, 24.0), title, 17.0, ui.pal.text, 0);
        ui.label(cv, F::Ui, rect(x, y + 25.0, w, 20.0), &text, 12.5, ui.pal.text_dim, 0);
        y += 58.0;
        if matches!(s.kind, Kind::Setup | Kind::Create | Kind::Format) {
            // Formatieren betrifft nur eine Partition, Windows braucht mehrere
            let names = SYSTEMS.map(|f| f.1);
            ui.segments(cv, rect(x, y, w, 32.0), if s.kind == Kind::Format { &names[..WINDOWS] } else { &names }, s.fs, FS);
            ui.label(cv, F::Ui, rect(x, y + 36.0, w, 20.0), SYSTEMS[s.fs].3, 12.0, ui.pal.text_dim, 0);
            y += 66.0;
        }
        if s.tables() {
            ui.segments(cv, rect(x, y, w, 32.0), &["GPT (üblich)", "MBR (für sehr alte Geräte)"], s.table, TABLE);
            y += 44.0;
        }
        if s.kind == Kind::Image {
            let t = s.image.as_ref().map_or("Linux- oder Windows-Abbild wählen (.iso, .img) …".to_string(), |p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            ui.button(cv, rect(x, y, w, 34.0), &t, PICK, false);
            y += 46.0;
        }
        if matches!(s.kind, Kind::Create | Kind::Resize) {
            let span = s.span.1.saturating_sub(s.span.0).max(1) as f64;
            let at = ((s.bytes().unwrap_or(0).saturating_sub(s.span.0)) as f64 / span).clamp(0.0, 1.0) as f32;
            ui.round(cv, rect(x, y + 9.0, w, 6.0), 3.0, ui.pal.fg.with_alpha(0.14));
            ui.round(cv, rect(x, y + 9.0, (w * at).max(6.0), 6.0), 3.0, ui.pal.accent);
            ui.circle(cv, x + 9.0 + (w - 18.0) * at, y + 12.0, 9.0, Color::WHITE);
            ui.hit(rect(x - 6.0, y - 2.0, w + 12.0, 28.0), SLIDER);
            y += 34.0;
            s.size.draw(ui, cv, rect(x, y, 130.0, 32.0), "Größe", None, SIZE, s.focus == SIZE);
            ui.label(cv, F::Ui, rect(x + 140.0, y, w - 140.0, 32.0), &format!("GB von {} bis {}", in_gigabytes(s.span.0 + 10_000_000), in_gigabytes(s.span.1)), 12.5, ui.pal.text_dim, 0);
            y += 44.0;
        }
        if matches!(s.kind, Kind::Setup | Kind::Create | Kind::Format | Kind::Rename) {
            s.name.draw(ui, cv, rect(x, y, w, 32.0), "Name", None, NAME, s.focus == NAME);
            y += 44.0;
        }
        s.pass.draw(ui, cv, rect(x, y, w, 32.0), "Dein Passwort", Some(Icon::Lock), PASS, s.focus == PASS);
        y += 44.0;
        if s.erases() {
            let bx = rect(x, y + 2.0, 20.0, 20.0);
            ui.round(cv, bx, 6.0, if s.sure { RED } else { ui.pal.fg.with_alpha(0.14) });
            if s.sure {
                ui.icon(cv, Icon::Check, x + 3.0, y + 5.0, 14.0, Color::WHITE);
            }
            let n = if matches!(s.kind, Kind::Setup | Kind::Image) { s.disk.size } else { p.size };
            ui.label(cv, F::Bold, rect(x + 30.0, y, w - 30.0, 24.0), &format!("Ja, alle Daten auf „{what}“ ({}) löschen", human(n)), 13.0, ui.pal.text, 0);
            ui.hit(rect(x, y - 2.0, w, 28.0), SURE);
        }
        let by = r.bottom() as f32 - 50.0;
        let lines = wrap(ui, &s.error, 12.0, w - 250.0);
        for (i, l) in lines.iter().take(2).enumerate() {
            ui.label(cv, F::Ui, rect(x, by - 1.0 + 16.0 * i as f32, w - 246.0, 18.0), l, 12.0, RED, 0);
        }
        ui.button(cv, rect(x + w - 118.0, by, 118.0, 32.0), button, OK, true);
        if s.erases() {
            // Löschen ist rot, nicht in der Akzentfarbe
            let g = ui.glow(OK);
            ui.round(cv, rect(x + w - 118.0, by, 118.0, 32.0), 8.0, RED.mix(Color::WHITE, 0.12 * g).with_alpha(if s.sure { 1.0 } else { 0.55 }));
            ui.label(cv, F::Bold, rect(x + w - 118.0, by, 118.0, 32.0), button, 12.5, Color::WHITE, 1);
        }
        ui.button(cv, rect(x + w - 236.0, by, 110.0, 32.0), "Abbrechen", CANCEL, false);
        come.settle(cv);
    }
}

fn part_title(p: &Part) -> String {
    if p.fs == "msr" {
        return "MSR".into();
    }
    if p.label.is_empty() { if p.num == 0 { "Ganzes Laufwerk".into() } else { format!("Partition {}", p.num) } } else { p.label.clone() }
}

fn sheet_rect(ui: &Ui, s: Option<&Sheet>) -> Rect {
    let Some(s) = s else { return rect(0.0, 0.0, 0.0, 0.0) };
    let mut h = 58.0 + 20.0 + 44.0 + 66.0;
    h += if matches!(s.kind, Kind::Setup | Kind::Create | Kind::Format) { 66.0 } else { 0.0 };
    h += if matches!(s.kind, Kind::Setup | Kind::Create | Kind::Format | Kind::Rename) { 44.0 } else { 0.0 };
    h += if s.tables() { 44.0 } else { 0.0 };
    h += if s.kind == Kind::Image { 46.0 } else { 0.0 };
    h += if matches!(s.kind, Kind::Create | Kind::Resize) { 78.0 } else { 0.0 };
    h += if s.erases() { 34.0 } else { 0.0 };
    let w = 540.0f32.min(ui.w - 24.0);
    rect((ui.w - w) / 2.0, ((ui.h - h) / 2.0).max(6.0), w, h)
}

fn wrap(ui: &Ui, t: &str, px: f32, w: f32) -> Vec<String> {
    let mut v = vec![String::new()];
    for word in t.split_whitespace() {
        let l = v.last_mut().unwrap();
        let next = if l.is_empty() { word.to_string() } else { format!("{l} {word}") };
        if ui.width(F::Ui, &next, px) <= w || l.is_empty() { *l = next } else { v.push(word.into()) }
    }
    v
}

impl App for Disks {
    fn title(&self) -> String {
        "Laufwerke".into()
    }

    fn timeout(&self) -> i32 {
        if self.work.is_some() || self.loading { 60 } else { 1200 }
    }

    /// Mitten im Schreiben nicht zumachen: Der Stick wäre halb fertig
    fn close(&mut self, ui: &mut Ui) -> bool {
        ui.dirty = true;
        self.work.is_none()
    }

    fn tick(&mut self, ui: &mut Ui) {
        while let Ok(n) = self.rx.try_recv() {
            ui.dirty = true;
            match n {
                News::List(r) => {
                    self.loading = false;
                    self.failed.clear();
                    match r {
                        Ok(v) => self.take(v),
                        Err(e) => {
                            self.failed = e;
                            self.list.clear();
                        }
                    }
                    if std::mem::take(&mut self.again) {
                        self.reload();
                    }
                }
                News::Step(s) => self.work = Some(Work { step: s, percent: None }),
                News::Percent(p) => {
                    if let Some(w) = &mut self.work {
                        w.percent = Some(p);
                    }
                }
                News::Done(r) => {
                    self.work = None;
                    self.note = Some(match r {
                        Ok(m) => (m, true),
                        Err(e) => (e, false),
                    });
                    self.reload();
                }
                News::Image(p) => {
                    if let (Some(s), Some(p)) = (&mut self.sheet, p) {
                        s.image = Some(p);
                        s.error.clear();
                    }
                }
            }
        }
        if self.work.is_none() && !self.loading {
            let now = watch();
            if now != self.seen {
                self.seen = now;
                self.reload();
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        self.draw_side(ui, cv);
        self.draw_main(ui, cv);
        self.draw_sheet(ui, cv);
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        ui.dirty = true;
        if let Some(s) = &mut self.sheet {
            match id {
                OK => self.confirm(),
                CANCEL | SHADE => self.sheet = None,
                SURE => {
                    s.sure = !s.sure;
                    s.error.clear();
                }
                PICK => self.choose_image(),
                SLIDER => {
                    s.focus = SLIDER;
                    self.slide(ui);
                }
                NAME | PASS | SIZE => {
                    s.focus = id;
                    match id {
                        NAME => s.name.press(ui),
                        PASS => s.pass.press(ui),
                        _ => s.size.press(ui),
                    }
                }
                _ if (FS..FS + SYSTEMS.len() as u32).contains(&id) => s.system((id - FS) as usize),
                _ if (TABLE..TABLE + 2).contains(&id) => s.table = (id - TABLE) as usize,
                _ => {}
            }
            return;
        }
        if (DISK..SLICE).contains(&id) {
            if let Some(d) = self.list.get((id - DISK) as usize) {
                self.at = d.name.clone();
                self.picked = d.slices().first().map(|s| s.start);
                self.note = None;
            }
            return;
        }
        if (SLICE..SHADE).contains(&id) {
            self.picked = self.disk().and_then(|d| d.slices().get((id - SLICE) as usize).map(|s| s.start));
            return;
        }
        if self.work.is_some() {
            return;
        }
        let part = self.slice().and_then(|s| s.part).unwrap_or_default();
        let kind = match id {
            RELOAD => return self.reload(),
            OPEN => {
                if let Ok(mut c) = Command::new("/bin/lucent-files").args(["--laufwerk", &part.name]).stdin(Stdio::null()).spawn() {
                    std::thread::spawn(move || c.wait());
                }
                return;
            }
            EJECT => {
                let r = std::os::unix::net::UnixDatagram::unbound().and_then(|s| s.send_to(format!("auswerfen {}", part.name).as_bytes(), "/run/lucent/init.sock"));
                self.note = r.err().map(|e| (format!("Auswerfen: {e}"), false));
                return;
            }
            SETUP => Kind::Setup,
            IMAGE => Kind::Image,
            CREATE => Kind::Create,
            FORMAT => Kind::Format,
            RENAME => Kind::Rename,
            RESIZE => Kind::Resize,
            DELETE => Kind::Delete,
            _ => return,
        };
        self.ask(kind);
        ui.kick(RISE, if ui.ms(1) > 0 { 1.0 } else { 0.0 });
    }

    fn drag(&mut self, ui: &mut Ui) {
        let Some(s) = &mut self.sheet else { return };
        match s.focus {
            SLIDER => self.slide(ui),
            NAME => s.name.drag(ui),
            PASS => s.pass.drag(ui),
            _ => s.size.drag(ui),
        }
    }

    fn release(&mut self, _ui: &mut Ui) {
        if let Some(s) = &mut self.sheet {
            if s.focus == SLIDER {
                s.focus = SIZE;
            }
            for f in [&mut s.name, &mut s.pass, &mut s.size] {
                f.mouse = Default::default();
            }
        }
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        let Some(s) = &mut self.sheet else {
            if key == Key::F(5) {
                self.reload();
            }
            return;
        };
        let named = matches!(s.kind, Kind::Setup | Kind::Create | Kind::Format | Kind::Rename);
        let sized = matches!(s.kind, Kind::Create | Kind::Resize);
        match key {
            Key::Escape => self.sheet = None,
            Key::Enter => self.confirm(),
            Key::Tab => {
                let all: Vec<u32> = [(SIZE, sized), (NAME, named), (PASS, true)].into_iter().filter(|f| f.1).map(|f| f.0).collect();
                let i = all.iter().position(|f| *f == s.focus).unwrap_or(0);
                s.focus = all[(i + if ui.mods.shift { all.len() - 1 } else { 1 }) % all.len()];
            }
            _ => {
                let f = match s.focus {
                    NAME => &mut s.name,
                    PASS => &mut s.pass,
                    _ => &mut s.size,
                };
                if f.key(ui, key) {
                    s.error.clear();
                }
            }
        }
    }

    fn paste(&mut self, _ui: &mut Ui, text: &str) {
        if let Some(s) = &mut self.sheet {
            match s.focus {
                NAME => s.name.paste(text),
                PASS => s.pass.paste(text),
                _ => s.size.paste(text),
            }
        }
    }
}

const DEMO: &str = "disk\tnvme0n1\t2000398934016\tSamsung SSD 990 PRO 2TB\tnvme\t0\t0\tgpt\t512\t1\tx\n\
part\tnvme0n1p1\t1\t1048576\t536870912\tvfat\tEFI\t\t0\n\
part\tnvme0n1p2\t2\t537919488\t1999860000000\text4\tVitreOS\t/data\t0\n\
disk\tsdb\t256000000000\tSanDisk Extreme\tusb\t1\t0\tgpt\t512\t0\tabc\n\
part\tsdb1\t1\t1048576\t96000000000\texfat\tFotos\t\t0\n\
part\tsdb2\t2\t96001048576\t80000000000\text4\tSpiele\t\t31000000000\n\
disk\tsdc\t32000000000\tKingston DataTraveler\tusb\t1\t0\t\t512\t0\tdef\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(a: &mut Disks, ui: &mut Ui) {
        let mut px = vec![0u32; 980 * 660];
        crate::kit::frame(a, ui, &mut px, 980, 660);
    }

    #[test]
    fn aufteilung_und_schutz() {
        let mut a = Disks::demo("");
        assert_eq!(a.list.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["sdb", "sdc", "nvme0n1"]);
        let s = a.disk().unwrap().slices();
        assert_eq!(s.len(), 3);
        assert!(s[2].part.is_none() && s[2].start + s[2].size == 256_000_000_000 - MIB);
        assert!(a.list[1].slices().is_empty(), "ohne Tabelle kein freier Platz");
        // Systemlaufwerk: keine einzige Rückfrage geht auf
        a.at = "nvme0n1".into();
        for k in [Kind::Setup, Kind::Image, Kind::Create, Kind::Format, Kind::Rename, Kind::Resize, Kind::Delete] {
            a.ask(k);
            assert!(a.sheet.is_none());
        }
        // Erweiterte MBR-Partition: der Behälter zählt nicht
        let d = parse("disk\tsdd\t100000000000\tX\tusb\t1\t0\tdos\t512\t0\ty\npart\tsdd1\t1\t1048576\t50000000000\t\t\t\t0\npart\tsdd5\t5\t2097152\t40000000000\text4\tA\t\t0\n");
        assert_eq!(d[0].slices().iter().filter_map(|s| s.part.as_ref()).map(|p| p.num).collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn befehle() {
        let mut a = Disks::demo("");
        let mut ui = Ui::new("/nirgends");
        draw(&mut a, &mut ui);
        a.press(&mut ui, SETUP);
        draw(&mut a, &mut ui);
        a.press(&mut ui, OK);
        assert!(a.work.is_none() && a.sheet.as_ref().unwrap().error.contains("bestätigen"), "ohne Haken passiert nichts");
        let s = a.sheet.as_mut().unwrap();
        s.sure = true;
        assert_eq!(s.command().unwrap(), ["laufwerk", "einrichten", "sdb", "abc", "gpt", "exfat", "USB-Stick"]);
        s.fs = 1;
        s.name.set("Übung");
        assert!(s.command().is_err());
        s.fs = 0;
        s.name.set("viel zu langer Name");
        assert!(s.command().is_err());
        // Größe: 10 GB, dann zu klein; volle Länge genau
        a.sheet = None;
        a.picked = Some(96_001_048_576);
        a.ask(Kind::Resize);
        let s = a.sheet.as_mut().unwrap();
        assert_eq!(s.span, (31_000_000_000, (256_000_000_000 - MIB - 96_001_048_576) / MIB * MIB));
        s.size.set("40,5");
        assert_eq!(s.command().unwrap()[4..], ["sdb2", "40500000000"]);
        s.size.set("10");
        assert!(s.command().is_err());
        s.size.set(&in_gigabytes(s.span.1));
        assert_eq!(s.command().unwrap()[5], s.span.1.to_string());
        a.sheet = None;
        a.picked = a.disk().unwrap().slices().last().map(|s| s.start);
        a.ask(Kind::Create);
        let s = a.sheet.as_ref().unwrap();
        assert_eq!(s.command().unwrap()[1..5], ["anlegen", "sdb", "abc", &s.slice.as_ref().unwrap().start.to_string()]);
        // Windows: eigener Name zieht mit, zu kleiner Platz und MBR werden abgelehnt
        let s = a.sheet.as_mut().unwrap();
        s.system(WINDOWS);
        assert_eq!(s.command().unwrap()[6..], ["windows", "Windows"]);
        s.size.set("20");
        assert!(s.command().unwrap_err().contains("32 GB"));
        s.size.set("50");
        s.disk.table = "dos".into();
        assert!(s.command().unwrap_err().contains("GPT"));
        a.sheet = None;
        a.ask(Kind::Setup);
        let s = a.sheet.as_mut().unwrap();
        (s.sure, s.table) = (true, 1);
        s.system(WINDOWS);
        assert_eq!(s.command().unwrap()[4..], ["gpt", "windows", "Windows"]);
        assert_eq!((gigabytes("1,5 GB"), gigabytes("-1"), gigabytes("x")), (Some(1_500_000_000), None, None));
        assert_eq!((human(32_000_000_000), human(2_000_398_934_016), human(536_870_912)), ("32 GB".into(), "2 TB".into(), "537 MB".into()));
    }

    /// Mit einem Testskript statt lucent-box: Passwort, Fortschritt und Fehler
    #[test]
    fn ablauf() {
        let p = std::env::temp_dir().join(format!("lucent-laufwerke-{}", std::process::id()));
        std::fs::write(&p, "#!/bin/sh\n[ \"$2\" = liste ] && exit 0\nread pw\n[ \"$pw\" = geheim ] || { echo 'lucent-box: Passwort falsch' >&2; exit 1; }\nprintf 'schritt\\tTeste\\nprozent\\t50\\nfertig\\tAlles gut\\n'\n").unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::env::set_var("LUCENT_BOX", &p);
        let mut ui = Ui::new("/nirgends");
        for (pass, want) in [("geheim", ("Alles gut".to_string(), true)), ("x", ("Passwort falsch".to_string(), false))] {
            let mut a = Disks::demo("");
            a.ask(Kind::Rename);
            a.sheet.as_mut().unwrap().pass.set(pass);
            a.confirm();
            assert!(!a.close(&mut ui), "während der Arbeit bleibt das Fenster offen");
            while a.work.is_some() {
                a.tick(&mut ui);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(a.note, Some(want));
            assert!(a.close(&mut ui));
        }
        let _ = std::fs::remove_file(p);
    }
}
