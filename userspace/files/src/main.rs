//! lucent-files – der Dateimanager von LucentOS Core.
//!
//! Ordner ansehen, Dateien kopieren/verschieben/umbenennen, Papierkorb, neue Ordner und
//! Archive entpacken (zip, tar, tar.gz, tar.zst, gz – ohne fremde Programme). Dazu Rechtsklick-
//! Menü, Ziehen mit der Maus, eingesteckte Laufwerke sowie Adressleiste und Suche unten.
//!
//! `lucent-files --preview bild.png [ordner] [schriftordner]` zeichnet das Fenster als PNG.

mod cloud;
mod fsops;
mod portal;
mod search;
mod tray;

use lucent_pack as pack;

use fsops::{Entry, Job, Medium};
use lucent_ui::anim::{self, Springs};
use lucent_ui::time::ticks;
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_ui::textedit::{Caret, Out};
use lucent_ui::theme::Palette;
use lucent_wayland::client::{Event, Window};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

const W: i32 = 880;
const H: i32 = 580;
const SIDE_W: f32 = 190.0;
const BAR_H: f32 = 52.0;
const ROW_H: f32 = 34.0;
const HEAD_H: f32 = 30.0;
/// Statuszeile und darunter die Adressleiste
const FOOT_H: f32 = 72.0;
const ADDR_H: f32 = 44.0;
/// Zusätzliche Zeile im Auswahlfenster (Name, Dateityp, Knöpfe)
const PICK_H: f32 = 48.0;
const MENU_W: f32 = 270.0;

/// Zeichenfläche in logischen Pixeln (wie in den Einstellungen)
struct Sc<'a> {
    cv: Canvas<'a>,
    k: f32,
}

impl Sc<'_> {
    fn r(&self, r: Rect) -> Rect {
        let k = self.k;
        let (x0, y0) = ((r.x as f32 * k).round() as i32, (r.y as f32 * k).round() as i32);
        let (x1, y1) = (((r.x + r.w) as f32 * k).round() as i32, ((r.y + r.h) as f32 * k).round() as i32);
        Rect::new(x0, y0, (x1 - x0).max(if r.w > 0 { 1 } else { 0 }), (y1 - y0).max(if r.h > 0 { 1 } else { 0 }))
    }
    fn fill_rect(&mut self, r: Rect, c: Color) {
        let r = self.r(r);
        self.cv.fill_rect(r, c);
    }
    fn fill_rrect(&mut self, r: Rect, rad: f32, c: Color) {
        let k = self.k;
        self.cv.fill_rrect_f(r.x as f32 * k, r.y as f32 * k, r.w as f32 * k, r.h as f32 * k, rad * k, &Paint::Solid(c), true);
    }
    fn stroke_rrect(&mut self, r: Rect, rad: f32, c: Color) {
        let (r, k) = (self.r(r), self.k);
        self.cv.stroke_rrect(r, rad * k, k, &Paint::Solid(c), true);
    }
    fn set_clip(&mut self, r: Rect) {
        let r = self.r(r);
        self.cv.set_clip(r);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Place(usize),
    Back,
    Up,
    NewFolder,
    Paste,
    Extract,
    Rename,
    Trash,
    EmptyTrash,
    Restore,
    Row(usize),
    Empty,
    /// Teil des Pfads in der Adressleiste
    Crumb(usize),
    Address,
    Find,
    Scope,
    FindClose,
    Eject(usize),
    Menu(usize),
    /// Fläche eines Menüs oder Dialogs ohne Knopf
    Body,
    /// Alles neben einem offenen Menü oder Dialog
    Outside,
    DialogOk,
    DialogClose,
    /// Auswahlfenster für andere Programme
    Name,
    Filter,
    Accept,
    Cancel,
}

struct Place {
    name: String,
    path: PathBuf,
    icon: Icon,
    /// Eingestecktes Laufwerk: Gerät und ob es eingehängt ist
    dev: Option<(String, bool)>,
}

/// Was Menü und Tastenkürzel auslösen
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Open,
    Reveal,
    OpenPlace(usize),
    Eject(usize),
    Extract,
    Cut,
    Copy,
    Paste,
    Duplicate,
    CopyPath,
    Rename,
    Trash,
    Delete,
    Restore,
    EmptyTrash,
    NewFolder,
    SelectAll,
    Hidden,
    Props,
    PlaceProps(usize),
    Line,
}

#[derive(Clone)]
struct Menu {
    x: f32,
    y: f32,
    items: Vec<(&'static str, &'static str, Act, bool)>,
}

/// Linke Taste auf einer Zeile gedrückt; ab ein paar Pixeln wird daraus ein Ziehen
struct Drag {
    from: (f32, f32),
    items: Vec<PathBuf>,
    active: bool,
}

/// Rahmen, der alles auswählt, was er berührt
struct Band {
    /// Anfang; y zählt ab der ersten Zeile, so wandert er beim Blättern mit
    from: (f32, f32),
    /// Vorher Markiertes (Strg oder Umschalt behält es)
    base: Vec<usize>,
    active: bool,
}

/// Dateien, Ordner, Bytes
type Sum = (u64, u64, u64);

/// Eigenschaften oder Rückfrage vor dem endgültigen Löschen
struct Dialog {
    title: String,
    icon: Icon,
    rows: Vec<(&'static str, String)>,
    sum: Option<(Receiver<Sum>, Arc<AtomicBool>)>,
    delete: Option<Vec<PathBuf>>,
    /// Auswahlfenster: vorhandene Datei überschreiben?
    replace: Option<PathBuf>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Some((_, stop)) = &self.sum {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum PickKind {
    Open,
    Save,
    Folder,
}

/// Auswahlfenster: eine App möchte öffnen oder speichern
struct Pick {
    kind: PickKind,
    multiple: bool,
    title: String,
    button: String,
    name: String,
    caret: Caret,
    focus: bool,
    /// Dateitypen: Name und Muster
    filters: Vec<(String, Vec<String>)>,
    filter: usize,
    /// Some(leer) = abgebrochen
    result: Option<Vec<PathBuf>>,
}

impl Pick {
    /// Argumente von `--waehlen` (siehe portal.rs); dazu der Startordner
    fn parse(args: &[String]) -> (Pick, Option<PathBuf>) {
        let kind = match args.first().map(String::as_str) {
            Some("speichern") => PickKind::Save,
            Some("ordner") => PickKind::Folder,
            _ => PickKind::Open,
        };
        let (title, button) = match kind {
            PickKind::Open => ("Datei öffnen", "Öffnen"),
            PickKind::Save => ("Speichern unter", "Speichern"),
            PickKind::Folder => ("Ordner wählen", "Auswählen"),
        };
        let mut p = Pick { kind, multiple: false, title: title.into(), button: button.into(), name: String::new(), caret: Caret::default(), focus: kind == PickKind::Save, filters: Vec::new(), filter: 0, result: None };
        let mut dir = None;
        for a in args.iter().skip(1) {
            match a.split_once('=').unwrap_or((a, "")) {
                ("mehrere", _) => p.multiple = true,
                ("titel", v) if !v.is_empty() => p.title = v.into(),
                ("knopf", v) if !v.is_empty() => p.button = v.into(),
                ("ordner", v) => dir = Some(PathBuf::from(v)),
                ("name", v) => p.name = v.replace('/', "_"),
                (k @ ("filter" | "filter!"), v) => {
                    let mut f = v.split('\t').map(String::from);
                    if k == "filter!" {
                        p.filter = p.filters.len();
                    }
                    p.filters.push((f.next().unwrap_or_default(), f.collect()));
                }
                _ => {}
            }
        }
        // Name ohne Endung vormarkieren
        p.caret = Caret { pos: p.name.rfind('.').filter(|&i| i > 0).unwrap_or(p.name.len()), anchor: 0 };
        (p, dir)
    }

    fn shows(&self, e: &Entry) -> bool {
        e.dir || (self.kind != PickKind::Folder && self.filters.get(self.filter).is_none_or(|f| f.1.is_empty() || f.1.iter().any(|g| glob(g, &e.name))))
    }
}

/// Muster wie „*.txt“ oder „*.[jJ]pg“, Groß/klein ist egal
fn glob(pat: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some('[') if p.contains(&']') => {
                let end = p.iter().position(|&c| c == ']').unwrap();
                n.first().is_some_and(|c| p[1..end].contains(c)) && go(&p[end + 1..], &n[1..])
            }
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    let low = |s: &str| s.to_lowercase().chars().take(255).collect::<Vec<_>>();
    // Viele Sterne hintereinander kosten nur Zeit
    let mut p = low(pat);
    p.dedup_by(|a, b| *a == '*' && *b == '*');
    p.iter().filter(|&&c| c == '*').count() <= 4 && go(&p, &low(name))
}

/// Suchfeld in der Adressleiste
struct Find {
    text: String,
    caret: Caret,
    focus: bool,
    everywhere: bool,
    run: Option<search::Search>,
}

impl Clip {
    /// Gemeinsame Datei aller Dateifenster: kopieren hier, einfügen dort
    fn file() -> Option<PathBuf> {
        std::env::var("XDG_RUNTIME_DIR").ok().map(|d| Path::new(&d).join("lucent-files.clip"))
    }

    fn encode(&self) -> String {
        let (kind, v) = match self {
            Clip::Copy(v) => ("copy", v),
            Clip::Cut(v) => ("cut", v),
        };
        std::iter::once(kind.to_string()).chain(v.iter().map(|p| p.to_string_lossy().into_owned())).collect::<Vec<_>>().join("\0")
    }

    fn decode(t: &str) -> Option<Clip> {
        let mut f = t.split('\0');
        let kind = f.next()?;
        let v: Vec<PathBuf> = f.filter(|p| p.starts_with('/')).map(PathBuf::from).collect();
        match kind {
            _ if v.is_empty() => None,
            "copy" => Some(Clip::Copy(v)),
            "cut" => Some(Clip::Cut(v)),
            _ => None,
        }
    }
}

/// Eingabezeile für „Umbenennen“ und „Neuer Ordner“
struct Edit {
    /// None = neuer Ordner, sonst Index in `entries`
    target: Option<usize>,
    text: String,
    caret: Caret,
}

impl Edit {
    /// Name ohne Endung vormarkieren (wie üblich beim Umbenennen)
    fn new(target: Option<usize>, text: String) -> Edit {
        let end = match text.rfind('.') {
            Some(p) if p > 0 && target.is_some() => p,
            _ => text.len(),
        };
        Edit { target, caret: Caret { pos: end, anchor: 0 }, text }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Clip {
    Copy(Vec<PathBuf>),
    Cut(Vec<PathBuf>),
}

/// Was von einer Rückfrage zu sehen ist (auch noch, während sie verschwindet)
#[derive(Clone)]
struct DialogView {
    title: String,
    icon: Icon,
    rows: Vec<(&'static str, String)>,
    ask: bool,
    replace: bool,
}

struct App {
    k: f32,
    /// Alles, was sich bewegt: Ordnerwechsel, Menü, Rückfrage, Zeilen
    springs: Springs,
    /// Richtung des letzten Ordnerwechsels: 1 = hinein, -1 = zurück
    way: f32,
    last_menu: Option<Menu>,
    last_dialog: Option<DialogView>,
    settings: Settings,
    pal: Palette,
    layout: Layout,
    regular: Option<Font>,
    bold: Option<Font>,
    icons: IconCache,
    places: Vec<Place>,
    cwd: PathBuf,
    history: Vec<PathBuf>,
    entries: Vec<Entry>,
    selected: Vec<usize>,
    anchor: Option<usize>,
    show_hidden: bool,
    /// Gezeigte Scrollposition. Wer sie direkt setzt, springt; das Mausrad gleitet über `glide`
    scroll: f32,
    glide: lucent_ui::anim::Scroller,
    glide_at: f32,
    max_scroll: f32,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    pointer: (f32, f32),
    last_click: Option<(usize, Instant)>,
    mods: Mods,
    edit: Option<Edit>,
    clip: Option<Clip>,
    job: Option<Job>,
    /// Zwischenablage (Text) – die Hauptschleife reicht es ans Fenster weiter
    clip_out: Option<String>,
    want_paste: bool,
    status: Option<(String, bool)>,
    /// Nach dem Einhängen gleich in iCloud Drive wechseln
    icloud_pending: bool,
    /// Was iCloud Drive noch hochladen muss
    cloud: cloud::Cloud,
    dirty: bool,
    view_h: f32,
    menu: Option<Menu>,
    drag: Option<Drag>,
    band: Option<Band>,
    /// Bis hierhin (x) reicht in jeder Zeile der Name: dort beginnt ein Ziehen, dahinter ein Rahmen
    grips: Vec<(usize, f32)>,
    /// Gerade begonnenes Ziehen, auch für andere Apps (text/uri-list)
    drag_out: Option<String>,
    /// Mit Escape abgebrochen: auch der Oberfläche sagen
    drag_stop: bool,
    /// Gezogenes ist gerade außerhalb des Fensters
    outside: bool,
    /// Klick auf eine von mehreren markierten Zeilen: erst beim Loslassen nur diese markieren
    collapse: Option<usize>,
    dialog: Option<Dialog>,
    /// Adresse wird gerade eingetippt
    addr: Option<(String, Caret)>,
    find: Option<Find>,
    crumbs: Vec<PathBuf>,
    /// Laufwerk, auf das wir warten (true = einhängen)
    pending: Option<(String, bool)>,
    pick: Option<Pick>,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into()))
}

fn trash_dir() -> PathBuf {
    home().join(".local/share/Trash/files")
}

impl App {
    fn new(fontdir: &str, start: PathBuf) -> App {
        let settings = Settings::load();
        let Fonts { regular, semibold, .. } = Fonts::load(fontdir);
        let h = home();
        // Übliche Ordner anlegen, damit die Seitenleiste nicht leer wirkt
        for d in ["Dokumente", "Downloads", "Bilder"] {
            let _ = std::fs::create_dir_all(h.join(d));
        }
        let mut places = vec![Place { name: "Persönlich".into(), path: h.clone(), icon: Icon::Home, dev: None }];
        for (d, icon) in [("Schreibtisch", Icon::Desktop), ("Dokumente", Icon::Doc), ("Downloads", Icon::Download), ("Bilder", Icon::Image), ("Musik", Icon::Music), ("Videos", Icon::Video)] {
            if h.join(d).is_dir() {
                places.push(Place { name: d.into(), path: h.join(d), icon, dev: None });
            }
        }
        // iCloud Drive (rclone im Arch-Container, `lucent-box icloud`); immer da, damit man es findet
        places.push(Place { name: "iCloud Drive".into(), path: h.join("iCloud"), icon: Icon::Cloud, dev: None });
        places.push(Place { name: "Papierkorb".into(), path: trash_dir(), icon: Icon::Trash, dev: None });
        let mut a = App {
            k: 1.0,
            springs: Springs::default(),
            way: 1.0,
            last_menu: None,
            last_dialog: None,
            pal: Palette::from_settings(&settings),
            layout: Layout::parse(settings.get("input.keyboard")),
            settings,
            regular,
            bold: semibold,
            icons: IconCache::new(),
            places,
            cwd: start.clone(),
            history: Vec::new(),
            entries: Vec::new(),
            selected: Vec::new(),
            anchor: None,
            show_hidden: false,
            scroll: 0.0,
            glide: Default::default(),
            glide_at: 0.0,
            max_scroll: 0.0,
            hits: Vec::new(),
            hover: None,
            pointer: (0.0, 0.0),
            last_click: None,
            mods: Mods::default(),
            edit: None,
            clip: None,
            job: None,
            clip_out: None,
            want_paste: false,
            status: None,
            icloud_pending: false,
            cloud: Default::default(),
            dirty: true,
            view_h: H as f32,
            menu: None,
            drag: None,
            band: None,
            grips: Vec::new(),
            drag_out: None,
            drag_stop: false,
            outside: false,
            collapse: None,
            dialog: None,
            addr: None,
            find: None,
            crumbs: Vec::new(),
            pending: None,
            pick: None,
        };
        a.set_media(fsops::media(&std::fs::read_to_string(fsops::MEDIA).unwrap_or_default()));
        a.load_clip();
        a.go(start, false);
        a
    }

    fn in_trash(&self) -> bool {
        self.cwd.starts_with(trash_dir())
    }

    /// Seitenleiste an die eingesteckten Laufwerke anpassen
    fn set_media(&mut self, v: Vec<Medium>) {
        let gone: Vec<PathBuf> = self.places.iter().filter(|p| matches!(p.dev, Some((_, true)))).map(|p| p.path.clone()).filter(|p| !v.iter().any(|m| m.mount.as_ref() == Some(p))).collect();
        self.places.retain(|p| p.dev.is_none());
        for m in &v {
            self.places.push(Place { name: m.name.clone(), path: m.mount.clone().unwrap_or_default(), icon: Icon::Usb, dev: Some((m.dev.clone(), m.mount.is_some())) });
        }
        self.dirty = true;
        if gone.iter().any(|g| self.cwd.starts_with(g)) {
            self.history.retain(|h| !gone.iter().any(|g| h.starts_with(g)));
            self.go(home(), false);
        }
        let Some((dev, mount)) = self.pending.clone() else { return };
        match v.iter().find(|m| m.dev == dev) {
            Some(m) if !m.error.is_empty() => self.status = Some((m.error.clone(), false)),
            Some(Medium { mount: Some(p), .. }) if mount => self.go(p.clone(), true),
            Some(Medium { mount: None, name, .. }) if !mount => self.status = Some((format!("„{name}“ kann jetzt abgezogen werden"), true)),
            Some(_) => return,
            None => {}
        }
        self.pending = None;
    }

    fn ask_medium(&mut self, dev: String, mount: bool) {
        self.status = Some(match fsops::medium_command(&dev, mount) {
            Ok(()) => (if mount { "Laufwerk wird geöffnet …" } else { "Laufwerk wird ausgeworfen – bitte noch nicht abziehen …" }.into(), true),
            Err(e) => (format!("Laufwerk: {e}"), false),
        });
        self.pending = Some((dev, mount));
        self.dirty = true;
    }

    fn eject(&mut self, i: usize) {
        let Some(Place { dev: Some((dev, true)), path, .. }) = self.places.get(i) else { return };
        let (dev, path) = (dev.clone(), path.clone());
        // Selbst nichts offen halten, sonst gilt es als benutzt
        if self.cwd.starts_with(&path) {
            self.go(home(), false);
        }
        self.history.retain(|h| !h.starts_with(&path));
        self.ask_medium(dev, false);
    }

    /// Höhe unter der Liste
    fn foot(&self) -> f32 {
        FOOT_H + if self.pick.is_some() { PICK_H } else { 0.0 }
    }

    fn filter_entries(&mut self) {
        if let Some(p) = &self.pick {
            self.entries.retain(|e| p.shows(e));
        }
    }

    /// „Öffnen“, „Speichern“ oder „Auswählen“
    fn accept(&mut self) {
        let sel: Vec<(PathBuf, bool)> = self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| (e.path.clone(), e.dir)).collect();
        let Some(p) = &mut self.pick else { return };
        self.dirty = true;
        match p.kind {
            PickKind::Folder => {
                let v: Vec<PathBuf> = sel.into_iter().map(|s| s.0).collect();
                p.result = Some(if v.is_empty() { vec![self.cwd.clone()] } else { v });
            }
            PickKind::Open => {
                let files: Vec<PathBuf> = sel.iter().filter(|s| !s.1).map(|s| s.0.clone()).collect();
                if !files.is_empty() {
                    p.result = Some(files);
                } else if let Some((d, _)) = sel.into_iter().next() {
                    self.go(d, true);
                }
            }
            PickKind::Save => {
                let name = p.name.trim().to_string();
                if name.is_empty() || name.contains('/') || name == "." || name == ".." {
                    self.status = Some(("Bitte einen gültigen Namen eingeben".into(), false));
                    return;
                }
                let to = self.cwd.join(&name);
                if to.is_dir() {
                    self.go(to, true);
                } else if to.exists() {
                    self.dialog = Some(Dialog { title: "Datei ersetzen?".into(), icon: Icon::File, rows: vec![("", format!("„{name}“ gibt es hier schon."))], sum: None, delete: None, replace: Some(to) });
                } else {
                    p.result = Some(vec![to]);
                }
            }
        }
    }

    fn set_clip(&mut self, c: Option<Clip>) {
        if let Some(f) = Clip::file() {
            let _ = match &c {
                Some(c) => std::fs::write(f, c.encode()),
                None => std::fs::remove_file(f),
            };
        }
        self.clip = c;
        self.dirty = true;
    }

    fn load_clip(&mut self) {
        if let Some(f) = Clip::file() {
            let c = std::fs::read_to_string(f).ok().and_then(|t| Clip::decode(&t));
            self.dirty |= c != self.clip;
            self.clip = c;
        }
    }

    /// Wird gerade etwas gesucht (Trefferliste statt Ordnerinhalt)?
    fn searching(&self) -> bool {
        self.find.as_ref().is_some_and(|f| !f.text.trim().is_empty())
    }

    fn open_find(&mut self, everywhere: bool) {
        self.addr = None;
        match &mut self.find {
            Some(f) => {
                f.focus = true;
                f.caret.select_all(&f.text);
            }
            None => self.find = Some(Find { text: String::new(), caret: Caret::default(), focus: true, everywhere, run: None }),
        }
        self.dirty = true;
    }

    fn close_find(&mut self) {
        if self.find.take().is_some() {
            self.selected.clear();
            self.scroll = 0.0;
            self.reload();
        }
    }

    fn poll_search(&mut self) {
        let Some(run) = self.find.as_mut().and_then(|f| f.run.as_mut()) else { return };
        if run.running {
            let v = run.poll();
            self.dirty |= !v.is_empty() || !run.running;
            self.entries.extend(v);
            self.filter_entries();
        }
    }

    fn poll_dialog(&mut self) {
        let Some(d) = &mut self.dialog else { return };
        let Some((files, dirs, bytes)) = d.sum.as_ref().and_then(|s| s.0.try_recv().ok()) else { return };
        d.sum = None;
        for (k, v) in &mut d.rows {
            match *k {
                "Größe" => *v = exact(bytes),
                "Inhalt" => *v = format!("{files} Datei{}, {} Ordner", if files == 1 { "" } else { "en" }, dirs),
                _ => {}
            }
        }
        self.dirty = true;
    }

    /// Eigenschaften der Auswahl, ohne Auswahl des Ordners selbst
    fn properties(&mut self, paths: Vec<PathBuf>) {
        use std::os::unix::fs::MetadataExt;
        let mut rows = Vec::new();
        let (mut title, mut icon) = (count(paths.len()), Icon::File);
        let mut folder = paths.len() > 1;
        if let [p] = paths.as_slice() {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
            let Some(e) = fsops::entry(p.clone(), name) else { return };
            folder = e.dir;
            title = e.name.clone();
            icon = fsops::icon_for(&e);
            rows.push(("Art", fsops::kind(&e)));
            rows.push(("Ort", p.parent().unwrap_or(p).display().to_string()));
            if let Ok(t) = std::fs::read_link(p) {
                rows.push(("Verweist auf", t.display().to_string()));
            }
            rows.push(("Größe", if e.dir { "wird berechnet …".into() } else { exact(e.size) }));
            if e.dir {
                rows.push(("Inhalt", "…".into()));
            }
            rows.push(("Geändert", fsops::date(e.mtime)));
            if let Ok(md) = std::fs::metadata(p) {
                rows.push(("Rechte", format!("{} ({:o})", fsops::rights(md.mode()), md.mode() & 0o777)));
            }
        } else {
            rows.push(("Größe", "wird berechnet …".into()));
            rows.push(("Inhalt", "…".into()));
        }
        let sum = folder.then(|| {
            let stop = Arc::new(AtomicBool::new(false));
            let (tx, rx) = std::sync::mpsc::channel();
            let (halt, own) = (stop.clone(), paths.len() == 1);
            std::thread::spawn(move || {
                let mut t = fsops::measure(&paths, &halt);
                // Den Ordner selbst nicht mitzählen
                t.1 = t.1.saturating_sub(own as u64);
                let _ = tx.send(t);
            });
            (rx, stop)
        });
        self.dialog = Some(Dialog { title, icon, rows, sum, delete: None, replace: None });
    }

    fn ask_delete(&mut self, v: Vec<PathBuf>) {
        if v.is_empty() {
            return;
        }
        let what = match v.as_slice() {
            [p] => format!("„{}“", p.file_name().unwrap_or_default().to_string_lossy()),
            _ => count(v.len()),
        };
        self.dialog = Some(Dialog { title: "Endgültig löschen?".into(), icon: Icon::Trash, rows: vec![("", what), ("", "Das lässt sich nicht rückgängig machen.".into())], sum: None, delete: Some(v), replace: None });
    }

    fn start_edit(&mut self) {
        if let Some(&i) = self.selected.last() {
            if let (Some(e), false) = (self.entries.get(i), self.in_trash()) {
                self.edit = Some(Edit::new(Some(i), e.name.clone()));
            }
        }
    }

    fn act(&mut self, a: Act) {
        self.dirty = true;
        let sel = self.sel_paths();
        // Eine Arbeit nach der anderen
        if self.job.is_some() && matches!(a, Act::Extract | Act::Paste | Act::Duplicate | Act::Rename | Act::Trash | Act::Delete | Act::Restore | Act::EmptyTrash | Act::NewFolder) {
            return;
        }
        match a {
            Act::Open => {
                if let Some(&i) = self.selected.last() {
                    self.open(i);
                }
            }
            Act::Reveal => {
                if let Some(p) = sel.first() {
                    self.show(p.clone());
                }
            }
            Act::OpenPlace(i) => self.open_place(i),
            Act::Eject(i) => self.eject(i),
            Act::Extract => {
                if let Some(p) = sel.into_iter().find(|p| pack::archive::kind(&p.to_string_lossy()).is_some()) {
                    self.start(Job::extract(p));
                }
            }
            Act::Copy | Act::Cut if !sel.is_empty() => {
                let cut = a == Act::Cut;
                self.status = Some((format!("{} {} – mit Strg+V einfügen", count(sel.len()), if cut { "ausgeschnitten" } else { "kopiert" }), true));
                if !cut {
                    self.clip_out = Some(sel.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                }
                self.set_clip(Some(if cut { Clip::Cut(sel) } else { Clip::Copy(sel) }));
            }
            Act::CopyPath if !sel.is_empty() => {
                self.clip_out = Some(sel.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                self.status = Some(("Pfad kopiert".into(), true));
            }
            Act::Paste if !self.in_trash() => self.paste(),
            Act::Duplicate if !sel.is_empty() && !self.in_trash() => {
                let dir = sel[0].parent().map(Path::to_path_buf).unwrap_or_else(|| self.cwd.clone());
                self.start(Job::copy(sel, dir));
            }
            Act::Rename => self.start_edit(),
            Act::Trash => self.trash(),
            Act::Delete => self.ask_delete(sel),
            Act::Restore if !sel.is_empty() => {
                self.start(Job::restore(sel));
                self.selected.clear();
            }
            Act::EmptyTrash => self.ask_delete(self.entries.iter().map(|e| e.path.clone()).collect()),
            Act::NewFolder if !self.in_trash() => {
                self.close_find();
                self.selected.clear();
                self.edit = Some(Edit::new(None, pack::archive::free_name(&self.cwd, "Neuer Ordner").file_name().unwrap().to_string_lossy().into_owned()));
                self.scroll = 0.0;
            }
            Act::SelectAll => self.selected = (0..self.entries.len()).collect(),
            Act::Hidden => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            Act::Props => self.properties(if sel.is_empty() { vec![self.cwd.clone()] } else { sel }),
            Act::PlaceProps(i) => {
                if let Some(p) = self.places.get(i) {
                    self.properties(vec![p.path.clone()]);
                }
            }
            _ => {}
        }
    }

    fn open_menu(&mut self, h: Hit) {
        let (x, y) = self.pointer;
        let line = ("", "", Act::Line, false);
        let one = self.selected.len() == 1;
        let items = match h {
            Hit::Place(i) | Hit::Eject(i) => {
                let Some(p) = self.places.get(i) else { return };
                let mut v = vec![("Öffnen", "", Act::OpenPlace(i), true)];
                if let Some((_, m)) = p.dev {
                    v.push(("Auswerfen", "", Act::Eject(i), m));
                }
                if p.path == trash_dir() {
                    v.push(("Eigenschaften", "", Act::PlaceProps(i), true));
                } else {
                    v.push(line);
                    v.push(("Eigenschaften", "", Act::PlaceProps(i), p.path.is_dir()));
                }
                v
            }
            Hit::Row(_) if self.in_trash() => vec![
                ("Wiederherstellen", "", Act::Restore, true),
                ("Endgültig löschen …", "Entf", Act::Delete, true),
                line,
                ("Eigenschaften", "Alt+Enter", Act::Props, true),
            ],
            Hit::Row(_) => {
                let mut v = vec![("Öffnen", "Enter", Act::Open, one)];
                if self.searching() {
                    v.push(("Im Ordner zeigen", "", Act::Reveal, one));
                }
                if self.selected.iter().filter_map(|&i| self.entries.get(i)).any(|e| pack::archive::kind(&e.name).is_some()) {
                    v.push(("Entpacken", "", Act::Extract, true));
                }
                v.extend([
                    line,
                    ("Ausschneiden", "Strg+X", Act::Cut, true),
                    ("Kopieren", "Strg+C", Act::Copy, true),
                    ("Einfügen", "Strg+V", Act::Paste, self.clip.is_some()),
                    ("Duplizieren", "Strg+D", Act::Duplicate, true),
                    ("Pfad kopieren", "Strg+Umschalt+C", Act::CopyPath, true),
                    line,
                    ("Umbenennen", "F2", Act::Rename, one),
                    ("In den Papierkorb", "Entf", Act::Trash, true),
                    ("Endgültig löschen …", "Umschalt+Entf", Act::Delete, true),
                    line,
                    ("Eigenschaften", "Alt+Enter", Act::Props, true),
                ]);
                v
            }
            Hit::Empty if self.in_trash() => vec![("Papierkorb leeren …", "", Act::EmptyTrash, !self.entries.is_empty()), ("Alles auswählen", "Strg+A", Act::SelectAll, true)],
            Hit::Empty => vec![
                ("Neuer Ordner", "Strg+Umschalt+N", Act::NewFolder, true),
                ("Einfügen", "Strg+V", Act::Paste, self.clip.is_some()),
                line,
                ("Alles auswählen", "Strg+A", Act::SelectAll, true),
                (if self.show_hidden { "Versteckte ausblenden" } else { "Versteckte anzeigen" }, "Strg+H", Act::Hidden, true),
                line,
                ("Eigenschaften", "Alt+Enter", Act::Props, true),
            ],
            _ => return,
        };
        self.menu = Some(Menu { x, y, items });
        self.dirty = true;
    }

    fn open_place(&mut self, i: usize) {
        let Some(p) = self.places.get(i) else { return };
        let path = p.path.clone();
        if let Some((dev, false)) = p.dev.clone() {
            self.ask_medium(dev, true);
        } else if path == home().join("iCloud") && !path.is_dir() {
            self.open_icloud();
        } else {
            self.go(path, true);
        }
    }

    /// Ordner der Datei öffnen und sie markieren
    fn show(&mut self, p: PathBuf) {
        let Some(dir) = p.parent().map(Path::to_path_buf) else { return };
        if dir == self.cwd {
            self.close_find();
        } else {
            self.go(dir, true);
        }
        if let Some(i) = self.entries.iter().position(|e| e.path == p) {
            self.selected = vec![i];
            self.anchor = Some(i);
            self.keep_visible(i);
        }
        self.dirty = true;
    }

    /// Eingetippte Adresse öffnen
    fn commit_addr(&mut self) {
        let Some((t, _)) = self.addr.take() else { return };
        let p = resolve(&t, &self.cwd);
        if p.is_dir() {
            self.find = None;
            self.go(p, true);
        } else if p.exists() {
            self.show(p);
        } else {
            self.status = Some((format!("„{}“ gibt es nicht", t.trim()), false));
        }
        self.dirty = true;
    }

    /// Ziel beim Loslassen über `h`; None = hier geht es nicht
    fn drop_target(&self, h: Option<Hit>) -> Option<PathBuf> {
        let d = self.drag.as_ref().filter(|d| d.active)?;
        let p = match h? {
            Hit::Row(i) => self.entries.get(i).filter(|e| e.dir).map(|e| e.path.clone())?,
            Hit::Place(i) | Hit::Eject(i) => self.places.get(i).map(|p| p.path.clone())?,
            Hit::Crumb(i) => self.crumbs.get(i).cloned()?,
            Hit::Up => self.cwd.parent()?.to_path_buf(),
            _ => return None,
        };
        let trash = p == trash_dir();
        // Nicht in sich selbst und nicht dorthin, wo es schon liegt
        let ok = (trash || p.is_dir()) && !d.items.iter().any(|s| p.starts_with(s) || s.parent() == Some(p.as_path()));
        ok.then_some(p)
    }

    /// Strg kopiert, Umschalt verschiebt; sonst verschieben, auf andere Laufwerke kopieren
    fn drop_copies(&self, to: &Path) -> bool {
        self.mods.ctrl || (!self.mods.shift && self.drag.as_ref().and_then(|d| d.items.first()).is_some_and(|s| !fsops::same_disk(s, to)))
    }

    fn release(&mut self) {
        let collapse = self.collapse.take();
        if self.band.take().is_some() {
            self.dirty = true;
            return;
        }
        let target = self.drop_target(self.hover);
        let Some(d) = &self.drag else { return };
        if !d.active {
            if let Some(i) = collapse {
                self.selected = vec![i];
                self.anchor = Some(i);
                self.dirty = true;
            }
            self.drag = None;
            return;
        }
        let copy = target.as_ref().is_some_and(|t| self.drop_copies(t));
        let d = self.drag.take().unwrap();
        self.dirty = true;
        let Some(to) = target else { return };
        if self.job.is_some() {
            self.status = Some(("Bitte warten, bis die laufende Arbeit fertig ist".into(), false));
            return;
        }
        self.selected.clear();
        self.start(if to == trash_dir() {
            Job::trash(d.items)
        } else if copy {
            Job::copy(d.items, to)
        } else {
            Job::moves(d.items, to)
        });
    }

    fn reload(&mut self) {
        if self.searching() {
            self.entries.clear();
            self.selected.clear();
            self.anchor = None;
            self.edit = None;
            let hidden = self.show_hidden;
            let cwd = self.cwd.clone();
            if let Some(f) = &mut self.find {
                f.run = Some(search::Search::start(&f.text, if f.everywhere { search::everywhere() } else { vec![cwd] }, hidden));
            }
            self.dirty = true;
            return;
        }
        let keep: Vec<String> = self.selected.iter().filter_map(|&i| self.entries.get(i).map(|e| e.name.clone())).collect();
        match fsops::list(&self.cwd, self.show_hidden) {
            Ok(v) => {
                self.entries = v;
                self.filter_entries();
            }
            Err(e) => {
                self.entries.clear();
                self.status = Some((format!("„{}“ lässt sich nicht öffnen: {e}", self.cwd.display()), false));
            }
        }
        self.selected = self.entries.iter().enumerate().filter(|(_, e)| keep.contains(&e.name)).map(|(i, _)| i).collect();
        self.dirty = true;
    }

    fn go(&mut self, p: PathBuf, remember: bool) {
        if p.is_dir() || p == trash_dir() {
            let _ = std::fs::create_dir_all(&p);
            if remember && p != self.cwd {
                self.history.push(self.cwd.clone());
            }
            if p != self.cwd {
                // Tiefer hinein kommt der Inhalt von rechts, zurück von links
                self.way = if self.cwd.starts_with(&p) || !remember { -1.0 } else { 1.0 };
                self.springs.forget("z:");
                let ms = self.ms(320);
                self.springs.start("ordner", 0.0, 1.0, ticks(), ms, anim::FLUID);
            }
            self.cwd = p;
            self.selected.clear();
            self.anchor = None;
            self.scroll = 0.0;
            self.edit = None;
            self.status = None;
            self.find = None;
            self.addr = None;
            self.menu = None;
            self.reload();
        }
    }

    fn ms(&self, ms: u64) -> u64 {
        if self.settings.bool("anim.enabled") { ms } else { 0 }
    }

    /// Wert, der beim Ändern weich zum Ziel federt
    fn ease(&mut self, key: &str, goal: f32, ms: u64, spring: anim::Spring) -> f32 {
        let ms = self.ms(ms);
        self.springs.to(key, goal, ticks(), ms, spring)
    }

    fn sel_paths(&self) -> Vec<PathBuf> {
        self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()).collect()
    }

    fn open(&mut self, i: usize) {
        let Some(e) = self.entries.get(i) else { return };
        let p = e.path.clone();
        if e.dir {
            self.go(p, true);
        } else if self.pick.is_some() {
            self.selected = vec![i];
            self.take_name(i);
            self.accept();
        } else if pack::archive::kind(&e.name).is_some() {
            self.start(Job::extract(p));
        } else if pack::archive::unsupported(&e.name) {
            self.status = Some((format!("„{}“: dieses Archivformat kann VitreOS noch nicht entpacken", e.name), false));
        } else {
            match fsops::open_with_app(&p) {
                Ok(app) => self.status = Some((format!("Geöffnet mit {app}"), true)),
                Err(m) => self.status = Some((m, false)),
            }
        }
        self.dirty = true;
    }

    /// iCloud Drive: einhängen, wenn eingerichtet, sonst die Einrichtung im Terminal starten
    fn open_icloud(&mut self) {
        let conf = std::fs::read_to_string(home().join(".config/rclone/rclone.conf")).unwrap_or_default();
        if conf.lines().any(|l| l.trim() == "[icloud]") {
            self.icloud_pending = true;
            self.start(Job::icloud());
        } else {
            match std::process::Command::new("/bin/lucent-box").arg("icloud").stdin(std::process::Stdio::null()).spawn() {
                Ok(mut c) => {
                    // Aufräumen, sobald das Terminal zu ist
                    std::thread::spawn(move || c.wait());
                    self.status = Some(("iCloud wird im Terminal eingerichtet – danach hier nochmal auf „iCloud Drive“ klicken".into(), true));
                }
                Err(e) => self.status = Some((format!("lucent-box: {e}"), false)),
            }
            self.dirty = true;
        }
    }

    fn start(&mut self, j: Job) {
        if self.job.is_some() {
            return;
        }
        self.status = Some((j.label.clone(), true));
        self.job = Some(j);
        self.dirty = true;
    }

    /// Hintergrundarbeit fertig?
    fn poll_job(&mut self) {
        let Some(j) = &self.job else { return };
        if let Some(res) = j.done() {
            self.job = None;
            if std::mem::take(&mut self.icloud_pending) && res.is_ok() && home().join("iCloud").is_dir() {
                self.go(home().join("iCloud"), true);
            }
            self.status = Some(match res {
                Ok(m) => (m, true),
                Err(m) => (m, false),
            });
            self.reload();
        }
    }

    fn paste(&mut self) {
        self.load_clip();
        let Some(c) = self.clip.clone() else { return };
        self.close_find();
        match c {
            Clip::Copy(v) => self.start(Job::copy(v, self.cwd.clone())),
            Clip::Cut(v) => {
                self.set_clip(None);
                self.start(Job::moves(v, self.cwd.clone()));
            }
        }
    }

    fn trash(&mut self) {
        let v = self.sel_paths();
        if v.is_empty() {
            return;
        }
        if self.in_trash() {
            // Im Papierkorb: endgültig löschen
            self.ask_delete(v);
            return;
        } else {
            self.start(Job::trash(v));
        }
        self.selected.clear();
    }

    fn commit_edit(&mut self) {
        let Some(ed) = self.edit.take() else { return };
        let name = ed.text.trim().to_string();
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            self.status = Some(("Ungültiger Name".into(), false));
            self.dirty = true;
            return;
        }
        let res = match ed.target {
            None => std::fs::create_dir(self.cwd.join(&name)).map(|_| format!("Ordner „{name}“ angelegt")),
            Some(i) => match self.entries.get(i) {
                Some(e) if e.name != name => {
                    let to = e.path.with_file_name(&name);
                    if to.exists() {
                        Err(std::io::Error::other("Es gibt schon eine Datei mit diesem Namen"))
                    } else {
                        std::fs::rename(&e.path, to).map(|_| format!("Umbenannt in „{name}“"))
                    }
                }
                _ => Ok(String::new()),
            },
        };
        self.status = Some(match res {
            Ok(m) => (m, true),
            Err(e) => (e.to_string(), false),
        });
        self.reload();
        if let Some(i) = self.entries.iter().position(|e| e.name == name) {
            self.selected = vec![i];
        }
    }

    // ------------------------------------------------------------------ Zeichnen

    fn text(&self, cv: &mut Sc, x: f32, y: f32, s: &str, px: f32, c: Color, bold: bool) -> f32 {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        match f {
            Some(f) => f.draw(&mut cv.cv, x * cv.k, y * cv.k, s, px * cv.k, c) / cv.k,
            None => 0.0,
        }
    }

    fn measure(&self, s: &str, px: f32) -> f32 {
        self.regular.as_ref().map(|f| f.measure(s, px)).unwrap_or(s.len() as f32 * px * 0.55)
    }

    fn fit(&self, s: &str, px: f32, w: f32) -> String {
        match &self.regular {
            Some(f) => f.ellipsize(s, px, w),
            None => s.to_string(),
        }
    }

    fn icon(&mut self, cv: &mut Sc, icon: Icon, x: f32, y: f32, size: f32, c: Color) {
        let k = cv.k;
        self.icons.draw(&mut cv.cv, icon, (x * k).round() as i32, (y * k).round() as i32, (size * k).round() as i32, c);
    }

    /// Knopf mit Symbol (und optional Text) in der Werkzeugleiste. Gibt die Breite zurück.
    #[allow(clippy::too_many_arguments)]
    fn tool(&mut self, cv: &mut Sc, x: f32, y: f32, icon: Icon, label: &str, hit: Hit, enabled: bool) -> f32 {
        let tw = if label.is_empty() { 0.0 } else { self.measure(label, 12.5) + 8.0 };
        let w = 32.0 + tw;
        let r = Rect::new(x as i32, y as i32, w as i32, 30);
        let pal = self.pal.clone();
        if enabled && self.hover == Some(hit) {
            cv.fill_rrect(r, 8.0, pal.hover);
        }
        let c = if enabled { pal.text } else { pal.text_dim.mul_alpha(0.5) };
        self.icon(cv, icon, x + 8.0, y + 7.0, 16.0, c);
        if !label.is_empty() {
            self.text(cv, x + 30.0, y + 19.5, label, 12.5, c, false);
        }
        if enabled {
            self.hits.push((r, hit));
        }
        w
    }

    fn draw(&mut self, px: &mut [u32], pw: i32, ph: i32) {
        let k = self.k;
        let mut cv = Sc { cv: Canvas::new(px, pw, ph, pw), k };
        let (w, h) = ((pw as f32 / k).round() as i32, (ph as f32 / k).round() as i32);
        self.view_h = h as f32;
        let pal = self.pal.clone();
        // Durchsichtig: Der Compositor legt Glas und Tönung darunter (beides zusammen wäre fast deckend)
        cv.cv.clear(if self.settings.bool("glass.windows") { Color::TRANSPARENT } else { pal.window_solid });
        self.hits.clear();
        self.grips.clear();

        // Seitenleiste
        cv.fill_rect(Rect::new(SIDE_W as i32, 0, 1, h), pal.line);
        self.text(&mut cv, 18.0, 28.0, "Orte", 12.0, pal.text_dim, true);
        let mut y = 38.0;
        let target = self.drop_target(self.hover);
        // Offener Ort: der genaueste gewinnt, die Markierung gleitet dorthin
        let here = (0..self.places.len())
            .filter(|&i| {
                let p = &self.places[i].path;
                !p.as_os_str().is_empty() && (self.cwd == *p || *p != home() && self.cwd.starts_with(p))
            })
            .max_by_key(|&i| self.places[i].path.as_os_str().len());
        if let Some(i) = here {
            let gap = if self.places[i].dev.is_some() { 32.0 } else { 0.0 };
            let my = self.ease("ort", 38.0 + gap + 34.0 * i as f32, 380, anim::SOFT);
            cv.fill_rrect(Rect::new(8, my.round() as i32, SIDE_W as i32 - 16, 32), 8.0, pal.hover);
        }
        for i in 0..self.places.len() {
            let (name, icon, dev) = (self.places[i].name.clone(), self.places[i].icon, self.places[i].dev.clone());
            if dev.is_some() && (i == 0 || self.places[i - 1].dev.is_none()) {
                y += 22.0;
                self.text(&mut cv, 18.0, y, "Geräte", 12.0, pal.text_dim, true);
                y += 10.0;
            }
            let r = Rect::new(8, y as i32, SIDE_W as i32 - 16, 32);
            let on = here == Some(i);
            let hover = matches!(self.hover, Some(Hit::Place(j) | Hit::Eject(j)) if j == i);
            let glow = self.ease(&format!("ort:{i}"), (hover && !on) as u8 as f32, 180, anim::FLUID);
            if glow > 0.01 {
                cv.fill_rrect(r, 8.0, pal.hover.mul_alpha(0.6 * glow));
            }
            if hover && target.is_some() {
                cv.stroke_rrect(r, 8.0, pal.accent);
            }
            let ic = if icon == Icon::Cloud { Color::rgb(0x64, 0xD2, 0xFF) } else { pal.accent };
            let out = matches!(dev, Some((_, true)));
            // iCloud Drive: wie viel noch hochgeladen wird oder wartet
            let badge = if icon == Icon::Cloud { self.cloud_badge() } else { 0.0 };
            let dim = matches!(dev, Some((_, false)));
            self.icon(&mut cv, icon, 18.0, y + 8.0, 16.0, if dim { ic.mul_alpha(0.55) } else { ic });
            let t = self.fit(&name, 13.0, SIDE_W - 60.0 - if out { 24.0 } else if badge > 0.0 { 42.0 } else { 0.0 });
            self.text(&mut cv, 44.0, y + 21.0, &t, 13.0, pal.text, on);
            self.hits.push((r, Hit::Place(i)));
            if badge > 0.01 {
                let n = self.cloud.items.len().max(1).to_string();
                let (ic, c) = if self.cloud.sending() > 0 { (Icon::Up, pal.accent) } else { (Icon::Clock, pal.text_dim) };
                let nw = self.measure(&n, 12.0);
                let right = SIDE_W - 18.0 + (1.0 - badge) * 10.0;
                self.text(&mut cv, right - nw, y + 20.5, &n, 12.0, c.mul_alpha(badge), true);
                self.icon(&mut cv, ic, right - nw - 17.0, y + 9.0, 14.0, c.mul_alpha(badge));
            }
            if out {
                let er = Rect::new(SIDE_W as i32 - 38, y as i32 + 3, 26, 26);
                if self.hover == Some(Hit::Eject(i)) {
                    cv.fill_rrect(er, 6.0, pal.hover);
                }
                self.icon(&mut cv, Icon::Eject, SIDE_W - 33.0, y + 8.0, 16.0, pal.text_dim);
                self.hits.push((er, Hit::Eject(i)));
            }
            y += 34.0;
        }

        // Werkzeugleiste
        let x0 = SIDE_W + 10.0;
        let ty = 11.0;
        let mut x = x0;
        x += self.tool(&mut cv, x, ty, Icon::Back, "", Hit::Back, !self.history.is_empty()) + 2.0;
        x += self.tool(&mut cv, x, ty, Icon::Up, "", Hit::Up, self.cwd.parent().is_some()) + 8.0;
        let title = self.title();
        let right_tools = self.right_tools();
        let rw: f32 = right_tools.iter().map(|(_, l, _)| 32.0 + if l.is_empty() { 0.0 } else { self.measure(l, 12.5) + 8.0 } + 4.0).sum();
        let t = self.fit(&title, 15.0, w as f32 - x - rw - 16.0);
        self.text(&mut cv, x, ty + 20.0, &t, 15.0, pal.text, true);
        let mut rx = w as f32 - 10.0 - rw;
        for (icon, label, hit) in right_tools {
            rx += self.tool(&mut cv, rx, ty, icon, label, hit, true) + 4.0;
        }
        cv.fill_rect(Rect::new(SIDE_W as i32 + 1, BAR_H as i32, w - SIDE_W as i32 - 1, 1), pal.line);

        // Spaltenköpfe
        let lx = SIDE_W + 14.0;
        let lw = w as f32 - lx - 14.0;
        let (size_x, date_x) = (lx + lw - 250.0, lx + lw - 150.0);
        let hy = BAR_H + HEAD_H - 10.0;
        self.text(&mut cv, lx + 34.0, hy, "Name", 12.0, pal.text_dim, true);
        self.text(&mut cv, size_x, hy, "Größe", 12.0, pal.text_dim, true);
        self.text(&mut cv, date_x, hy, "Geändert", 12.0, pal.text_dim, true);

        // Liste
        let top = BAR_H + HEAD_H;
        let bottom = h as f32 - self.foot();
        let list = Rect::new(SIDE_W as i32 + 1, top as i32, w - SIDE_W as i32 - 1, (bottom - top) as i32);
        cv.set_clip(list);
        self.hits.push((list, Hit::Empty));
        let come = self.springs.get("ordner", ticks()).unwrap_or(1.0).clamp(0.0, 1.0);
        let area = cv.r(list);
        let before = (come < 1.0).then(|| cv.cv.snapshot(area));
        let home_x = lx;
        let (lx, size_x, date_x) = {
            let dx = (1.0 - come) * 34.0 * self.way;
            (lx + dx, size_x + dx, date_x + dx)
        };
        let max_scroll = (self.entries.len() as f32 * ROW_H + 8.0 - (bottom - top)).max(0.0);
        self.max_scroll = max_scroll;
        let now = lucent_ui::time::ticks();
        if self.scroll != self.glide_at {
            self.glide.set(self.scroll);
        }
        self.scroll = self.glide.pos(now);
        if self.glide.running(now) {
            // Am Ende darf die Liste kurz überstehen
            self.dirty = true;
        } else {
            self.scroll = self.scroll.clamp(0.0, max_scroll);
            self.glide.set(self.scroll);
        }
        self.glide_at = self.scroll;
        let mut ry = top - self.scroll;
        // „Neuer Ordner“ als erste Zeile mit Eingabefeld
        if matches!(self.edit, Some(Edit { target: None, .. })) {
            self.draw_row(&mut cv, None, lx, ry, lw, size_x, date_x);
            ry += ROW_H;
        }
        // Kommt eine Datei dazu oder fällt eine weg, rücken die anderen weich nach
        let glide = !self.searching();
        let start = ry + self.scroll;
        for i in 0..self.entries.len() {
            if ry + ROW_H >= top && ry <= bottom {
                let mut y = ry;
                if glide {
                    let key = format!("z:{}", self.entries[i].name);
                    y = start - self.scroll + self.ease(&key, i as f32 * ROW_H, 320, anim::SOFT);
                }
                self.draw_row(&mut cv, Some(i), lx, y, lw, size_x, date_x);
            }
            ry += ROW_H;
        }
        if self.entries.is_empty() && self.edit.is_none() {
            let m = if self.searching() {
                if self.find.as_ref().is_some_and(|f| f.run.as_ref().is_some_and(|r| r.running)) { "Suche läuft …" } else { "Nichts gefunden" }
            } else if self.in_trash() { "Der Papierkorb ist leer" } else { "Dieser Ordner ist leer" };
            let mw = self.measure(m, 14.0);
            self.text(&mut cv, lx + (lw - mw) / 2.0, top + 80.0, m, 14.0, pal.text_dim, false);
        }
        if let Some(b) = before {
            cv.cv.reveal(&b, area, come);
        }
        if let Some((x0, y0, x1, y1)) = self.band_rect() {
            let r = Rect::new(x0 as i32, y0 as i32, (x1 - x0).max(1.0) as i32, (y1 - y0).max(1.0) as i32);
            cv.fill_rrect(r, 4.0, pal.accent.with_alpha(0.16));
            // Textfarbe statt Akzent: bleibt auch auf markierten Zeilen sichtbar
            cv.stroke_rrect(r, 4.0, pal.text.with_alpha(0.55));
        }
        let lx = home_x;
        cv.cv.reset_clip();

        // Fußzeile: Status oder Anzahl
        cv.fill_rect(Rect::new(SIDE_W as i32 + 1, bottom as i32, w - SIDE_W as i32 - 1, 1), pal.line);
        let foot = match (&self.status, &self.job) {
            (Some((m, _)), Some(_)) => format!("{m} …"),
            (None | Some((_, true)), None) if self.selected.is_empty() && self.in_cloud() && !self.cloud.items.is_empty() => self.cloud.text().unwrap_or_default(),
            (Some((m, _)), None) => m.clone(),
            _ if self.searching() && self.selected.is_empty() => {
                let f = self.find.as_ref().unwrap();
                let n = self.entries.len();
                let wo = if f.everywhere { "überall" } else { "in diesem Ordner" };
                let more = if f.run.as_ref().is_some_and(|r| r.running) { " – suche weiter …" } else if n >= search::MAX { " – es gibt noch mehr, bitte genauer suchen" } else { "" };
                format!("{n} Treffer {wo}{more}")
            }
            _ => {
                let n = self.entries.len();
                let s = self.selected.len();
                let size: u64 = self.selected.iter().filter_map(|&i| self.entries.get(i)).filter(|e| !e.dir).map(|e| e.size).sum();
                match s {
                    0 => format!("{n} Objekt{}", if n == 1 { "" } else { "e" }),
                    _ if size > 0 => format!("{s} von {n} ausgewählt · {}", fsops::human(size)),
                    _ => format!("{s} von {n} ausgewählt"),
                }
            }
        };
        let fc = match &self.status {
            Some((_, false)) => Color::rgb(0xFF, 0x6B, 0x60),
            _ => pal.text_dim,
        };
        let foot = self.fit(&foot, 12.0, w as f32 - lx - 20.0);
        self.text(&mut cv, lx, bottom + FOOT_H - ADDR_H - 9.0, &foot, 12.0, fc, false);
        self.draw_address(&mut cv, w as f32, bottom + FOOT_H);
        if self.pick.is_some() {
            self.draw_pick(&mut cv, w as f32, h as f32);
        }
        if !self.outside && self.drag.as_ref().is_some_and(|d| d.active) {
            self.draw_drag(&mut cv, w as f32, h as f32, target);
        }
        // Menü und Rückfrage wachsen herein und blenden auch wieder aus
        if let Some(m) = &self.menu {
            self.last_menu = Some(m.clone());
        }
        let t = self.ease("menue", self.menu.is_some() as u8 as f32, if self.menu.is_some() { 260 } else { 160 }, anim::FLUID);
        if let Some(m) = self.last_menu.clone().filter(|_| self.menu.is_some() || t > 0.004) {
            self.draw_menu(&mut cv, w, h, &m, t);
        }
        if let Some(d) = &self.dialog {
            self.last_dialog = Some(DialogView { title: d.title.clone(), icon: d.icon, rows: d.rows.clone(), ask: d.delete.is_some() || d.replace.is_some(), replace: d.replace.is_some() });
        }
        let t = self.ease("frage", self.dialog.is_some() as u8 as f32, if self.dialog.is_some() { 340 } else { 180 }, anim::FLUID);
        if let Some(d) = self.last_dialog.clone().filter(|_| self.dialog.is_some() || t > 0.004) {
            self.draw_dialog(&mut cv, w, h, &d, t);
        }
        self.dirty |= self.springs.running(ticks());
    }

    /// Textfeld mit Markierung und Schreibmarke; verschiebt sich, damit die Marke sichtbar bleibt
    fn field(&self, cv: &mut Sc, r: Rect, text: &str, c: Caret) {
        let pal = &self.pal;
        let (x, w) = (r.x as f32, r.w as f32);
        let at = |p: usize| self.measure(&text[..p.min(text.len())], 13.0);
        let off = (at(c.pos) + 4.0 - w).max(0.0);
        cv.set_clip(r);
        if c.has_sel() {
            let (a, b) = c.range();
            cv.fill_rrect(Rect::new((x + at(a) - off) as i32, r.y + 5, (at(b) - at(a)).max(1.0) as i32, r.h - 10), 3.0, pal.accent.with_alpha(0.35));
        }
        self.text(cv, x - off, r.y as f32 + 19.5, text, 13.0, pal.text, false);
        cv.fill_rect(Rect::new((x + at(c.pos) - off) as i32, r.y + 7, 2, 15), pal.accent);
        cv.cv.reset_clip();
    }

    /// Unten: Pfad zum Anklicken oder Eintippen, rechts die Suche
    fn draw_address(&mut self, cv: &mut Sc, w: f32, h: f32) {
        let pal = self.pal.clone();
        let y = h - ADDR_H + 5.0;
        let x0 = SIDE_W + 10.0;
        let fw = if self.find.is_some() { ((w - x0) * 0.55).min(380.0) } else { 110.0 };
        let fx = w - 10.0 - fw;
        let bar = Rect::new(x0 as i32, y as i32, (fx - 8.0 - x0) as i32, 30);
        cv.fill_rrect(bar, 8.0, pal.hover.mul_alpha(0.7));
        self.hits.push((bar, Hit::Address));
        if let Some((t, c)) = self.addr.clone() {
            cv.stroke_rrect(bar, 8.0, pal.accent);
            self.field(cv, Rect::new(bar.x + 10, bar.y, bar.w - 20, bar.h), &t, c);
        } else {
            let h0 = home();
            let mut v: Vec<(String, PathBuf)> = Vec::new();
            for p in self.cwd.ancestors() {
                if p == h0 {
                    v.push(("Persönlich".into(), h0.clone()));
                    break;
                }
                v.push((p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "System".into()), p.to_path_buf()));
                if p == trash_dir() {
                    v.last_mut().unwrap().0 = "Papierkorb".into();
                    break;
                }
            }
            v.reverse();
            // Zu lang? Dann fällt der Anfang weg
            let room = bar.w as f32 - 16.0;
            let wide = |v: &[(String, PathBuf)]| v.iter().map(|c| self.measure(&c.0, 13.0).min(220.0) + 26.0).sum::<f32>();
            let mut skip = 0;
            while skip + 1 < v.len() && wide(&v[skip..]) > room {
                skip += 1;
            }
            self.crumbs = v.iter().map(|c| c.1.clone()).collect();
            let target = self.drop_target(self.hover);
            let mut x = bar.x as f32 + 5.0;
            cv.set_clip(bar);
            for (i, (name, _)) in v.iter().enumerate().skip(skip) {
                let t = self.fit(name, 13.0, 220.0);
                let tw = self.measure(&t, 13.0);
                let r = Rect::new(x as i32, bar.y + 3, (tw + 12.0) as i32, 24);
                if self.hover == Some(Hit::Crumb(i)) {
                    cv.fill_rrect(r, 6.0, pal.hover);
                    if target.is_some() {
                        cv.stroke_rrect(r, 6.0, pal.accent);
                    }
                }
                let last = i + 1 == v.len();
                self.text(cv, x + 6.0, y + 19.5, &t, 13.0, if last { pal.text } else { pal.text_dim }, false);
                self.hits.push((r, Hit::Crumb(i)));
                x += tw + 12.0;
                if !last {
                    self.icon(cv, Icon::Chevron, x + 1.0, y + 9.0, 12.0, pal.text_dim);
                    x += 14.0;
                }
            }
            cv.cv.reset_clip();
        }
        let fr = Rect::new(fx as i32, y as i32, fw as i32, 30);
        cv.fill_rrect(fr, 8.0, if self.hover == Some(Hit::Find) { pal.hover } else { pal.hover.mul_alpha(0.7) });
        self.icon(cv, Icon::Search, fx + 9.0, y + 8.0, 14.0, pal.text_dim);
        self.hits.push((fr, Hit::Find));
        let Some(f) = &self.find else {
            self.text(cv, fx + 30.0, y + 19.5, "Suchen", 13.0, pal.text_dim, false);
            return;
        };
        let (text, caret, focus, everywhere) = (f.text.clone(), f.caret, f.focus, f.everywhere);
        let label = if everywhere { "Überall" } else { "Dieser Ordner" };
        let lw = self.measure(label, 12.0) + 16.0;
        let sr = Rect::new((fx + fw - 30.0 - lw) as i32, y as i32 + 4, lw as i32, 22);
        let inner = Rect::new(fx as i32 + 30, y as i32, sr.x - fx as i32 - 36, 30);
        if focus {
            cv.stroke_rrect(fr, 8.0, pal.accent);
            self.field(cv, inner, &text, caret);
        } else {
            let t = self.fit(&text, 13.0, inner.w as f32);
            self.text(cv, inner.x as f32, y + 19.5, &t, 13.0, pal.text, false);
        }
        cv.fill_rrect(sr, 6.0, if everywhere { pal.accent.with_alpha(0.85) } else { pal.hover });
        self.text(cv, sr.x as f32 + 8.0, y + 19.0, label, 12.0, if everywhere { Color::WHITE } else { pal.text }, false);
        self.hits.push((sr, Hit::Scope));
        let cr = Rect::new((fx + fw) as i32 - 27, y as i32 + 3, 24, 24);
        self.icon(cv, Icon::Close, cr.x as f32 + 6.0, cr.y as f32 + 6.0, 12.0, pal.text_dim);
        self.hits.push((cr, Hit::FindClose));
    }

    /// Auswahlfenster: Dateiname, Dateityp und die Knöpfe
    fn draw_pick(&mut self, cv: &mut Sc, w: f32, h: f32) {
        let pal = self.pal.clone();
        let Some(p) = &self.pick else { return };
        let y = h - PICK_H + 8.0;
        cv.fill_rect(Rect::new(SIDE_W as i32 + 1, (h - PICK_H) as i32, w as i32 - SIDE_W as i32 - 1, 1), pal.line);
        let files = self.selected.iter().filter_map(|&i| self.entries.get(i)).filter(|e| !e.dir).count();
        let ready = match p.kind {
            PickKind::Open => !self.selected.is_empty(),
            PickKind::Save => !p.name.trim().is_empty(),
            PickKind::Folder => true,
        };
        let label = if p.kind == PickKind::Open && files == 0 { "Öffnen".to_string() } else { self.fit(&p.button, 13.0, 160.0) };
        let mut x = w - 10.0;
        for (t, hit) in [(label, Hit::Accept), ("Abbrechen".to_string(), Hit::Cancel)] {
            let bw = self.measure(&t, 13.0) + 30.0;
            x -= bw;
            let r = Rect::new(x as i32, y as i32, bw as i32, 32);
            let main = hit == Hit::Accept;
            let c = if main { pal.accent } else { pal.hover };
            let on = !main || ready;
            cv.fill_rrect(r, 8.0, if !on { c.mul_alpha(0.35) } else if self.hover == Some(hit) { c } else { c.mul_alpha(0.85) });
            self.text(cv, x + 15.0, y + 20.5, &t, 13.0, if main { Color::WHITE.with_alpha(if on { 1.0 } else { 0.6 }) } else { pal.text }, false);
            if on {
                self.hits.push((r, hit));
            }
            x -= 8.0;
        }
        let Some(p) = &self.pick else { return };
        if let Some((name, _)) = p.filters.get(p.filter) {
            let t = self.fit(name, 12.5, 150.0);
            let fw = self.measure(&t, 12.5) + 40.0;
            x -= fw;
            let r = Rect::new(x as i32, y as i32, fw as i32, 32);
            let many = p.filters.len() > 1;
            cv.fill_rrect(r, 8.0, if many && self.hover == Some(Hit::Filter) { pal.hover } else { pal.hover.mul_alpha(0.7) });
            self.text(cv, x + 12.0, y + 20.5, &t, 12.5, pal.text_dim, false);
            if many {
                self.icon(cv, Icon::ChevronDown, x + fw - 22.0, y + 10.0, 12.0, pal.text_dim);
                self.hits.push((r, Hit::Filter));
            }
            x -= 8.0;
        }
        let Some(p) = &self.pick else { return };
        let x0 = SIDE_W + 10.0;
        if p.kind == PickKind::Save {
            let r = Rect::new(x0 as i32, y as i32, (x - x0) as i32, 32);
            cv.fill_rrect(r, 8.0, pal.hover.mul_alpha(0.7));
            let inner = Rect::new(r.x + 10, r.y + 1, r.w - 20, 30);
            if p.focus {
                cv.stroke_rrect(r, 8.0, pal.accent);
                self.field(cv, inner, &p.name, p.caret);
            } else {
                let t = self.fit(&p.name, 13.0, inner.w as f32);
                self.text(cv, inner.x as f32, y + 20.5, &t, 13.0, pal.text, false);
            }
            self.hits.push((r, Hit::Name));
        } else {
            let t = self.fit(&p.title, 13.0, x - x0 - 8.0);
            self.text(cv, x0 + 4.0, y + 20.5, &t, 13.0, pal.text, true);
        }
    }

    fn panel(&self, cv: &mut Sc, r: Rect) {
        for i in 1..5 {
            cv.fill_rrect(Rect::new(r.x - i, r.y - i + 3, r.w + 2 * i, r.h + 2 * i), 12.0 + i as f32, Color::rgb(0, 0, 0).with_alpha(0.07));
        }
        cv.fill_rrect(r, 12.0, self.pal.window_solid);
        cv.fill_rrect(r, 12.0, self.pal.card);
        cv.stroke_rrect(r, 12.0, self.pal.line);
    }

    fn draw_drag(&mut self, cv: &mut Sc, w: f32, h: f32, target: Option<PathBuf>) {
        let pal = self.pal.clone();
        let n = self.drag.as_ref().map(|d| d.items.len()).unwrap_or(0);
        let label = match &target {
            Some(t) if *t == trash_dir() => format!("{} in den Papierkorb", count(n)),
            Some(t) => {
                let to = if *t == home() { "Persönlich".into() } else { t.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "System".into()) };
                format!("{} nach „{to}“ {}", count(n), if self.drop_copies(t) { "kopieren" } else { "verschieben" })
            }
            None => count(n),
        };
        let label = self.fit(&label, 12.5, 320.0);
        let tw = self.measure(&label, 12.5) + 24.0;
        let (x, y) = ((self.pointer.0 + 14.0).min(w - tw - 6.0), (self.pointer.1 + 14.0).min(h - 34.0));
        let r = Rect::new(x as i32, y as i32, tw as i32, 28);
        cv.fill_rrect(r, 8.0, if target.is_some() { pal.accent } else { pal.window_solid });
        cv.stroke_rrect(r, 8.0, pal.line);
        self.text(cv, x + 12.0, y + 18.5, &label, 12.5, if target.is_some() { Color::WHITE } else { pal.text }, false);
    }

    fn draw_menu(&mut self, cv: &mut Sc, w: i32, h: i32, m: &Menu, t: f32) {
        let pal = self.pal.clone();
        let live = self.menu.is_some();
        let items = m.items.clone();
        let height: f32 = 12.0 + items.iter().map(|i| if i.2 == Act::Line { 9.0 } else { 28.0 }).sum::<f32>();
        let x = m.x.min(w as f32 - MENU_W - 8.0).max(4.0);
        let mut y = m.y.min(h as f32 - height - 8.0).max(4.0) - 10.0 * (1.0 - t);
        let r = Rect::new(x as i32, y as i32, MENU_W as i32, height as i32);
        let area = cv.r(r.inset(-8)).intersect(&Rect::new(0, 0, cv.cv.w, cv.cv.h));
        let before = (t < 1.0).then(|| cv.cv.snapshot(area));
        self.panel(cv, r);
        if live {
            self.hits.push((Rect::new(0, 0, w, h), Hit::Outside));
            self.hits.push((r, Hit::Body));
        }
        y += 6.0;
        for (i, (label, key, act, enabled)) in items.into_iter().enumerate() {
            if act == Act::Line {
                cv.fill_rect(Rect::new(x as i32 + 12, y as i32 + 4, MENU_W as i32 - 24, 1), pal.line);
                y += 9.0;
                continue;
            }
            let ir = Rect::new(x as i32 + 6, y as i32, MENU_W as i32 - 12, 28);
            let on = enabled && self.hover == Some(Hit::Menu(i));
            if on {
                cv.fill_rrect(ir, 7.0, pal.accent.with_alpha(0.9));
            }
            let danger = matches!(act, Act::Delete | Act::EmptyTrash);
            let c = if on { Color::WHITE } else if !enabled { pal.text_dim.mul_alpha(0.5) } else if danger { Color::rgb(0xFF, 0x6B, 0x60) } else { pal.text };
            self.text(cv, x + 16.0, y + 18.5, label, 13.0, c, false);
            let kw = self.measure(key, 12.0);
            self.text(cv, x + MENU_W - 16.0 - kw, y + 18.5, key, 12.0, if on { Color::WHITE.with_alpha(0.8) } else { pal.text_dim.mul_alpha(if enabled { 1.0 } else { 0.5 }) }, false);
            if enabled && live {
                self.hits.push((ir, Hit::Menu(i)));
            }
            y += 28.0;
        }
        if let Some(b) = before {
            cv.cv.reveal(&b, area, t);
        }
    }

    fn draw_dialog(&mut self, cv: &mut Sc, w: i32, h: i32, d: &DialogView, t: f32) {
        let pal = self.pal.clone();
        let live = self.dialog.is_some();
        let (title, icon, rows) = (&d.title, d.icon, &d.rows);
        let (ask, replace) = (d.ask, d.replace);
        let dw = 440.min(w - 24);
        let dh = 112 + rows.len() as i32 * 24;
        let r = Rect::new((w - dw) / 2, ((h - dh) / 2).max(4) + (26.0 * (1.0 - t)) as i32, dw, dh);
        cv.fill_rect(Rect::new(0, 0, w, h), Color::rgb(0, 0, 0).with_alpha(0.35 * t));
        let area = cv.r(r.inset(-8)).intersect(&Rect::new(0, 0, cv.cv.w, cv.cv.h));
        let before = (t < 1.0).then(|| cv.cv.snapshot(area));
        self.panel(cv, r);
        if live {
            self.hits.push((Rect::new(0, 0, w, h), Hit::Outside));
            self.hits.push((r, Hit::Body));
        }
        let (x, mut y) = (r.x as f32 + 22.0, r.y as f32 + 36.0);
        self.icon(cv, icon, x, y - 16.0, 22.0, if ask { Color::rgb(0xFF, 0x6B, 0x60) } else { pal.accent });
        let head = self.fit(title, 16.0, dw as f32 - 86.0);
        self.text(cv, x + 34.0, y + 1.0, &head, 16.0, pal.text, true);
        y += 32.0;
        for (k, v) in rows {
            let vx = if k.is_empty() { x + 34.0 } else { x + 110.0 };
            self.text(cv, x, y, k, 13.0, pal.text_dim, false);
            let v = self.fit(v, 13.0, r.x as f32 + dw as f32 - 20.0 - vx);
            self.text(cv, vx, y, &v, 13.0, pal.text, false);
            y += 24.0;
        }
        let mut bx = (r.x + r.w) as f32 - 16.0;
        let buttons: &[(&str, Hit)] = if ask { &[(if replace { "Ersetzen" } else { "Löschen" }, Hit::DialogOk), ("Abbrechen", Hit::DialogClose)] } else { &[("Schließen", Hit::DialogClose)] };
        for (label, hit) in buttons {
            let bw = self.measure(label, 13.0) + 30.0;
            bx -= bw;
            let br = Rect::new(bx as i32, r.y + r.h - 44, bw as i32, 30);
            let red = *hit == Hit::DialogOk;
            let c = if red { Color::rgb(0xE5, 0x48, 0x3D) } else { pal.hover };
            cv.fill_rrect(br, 8.0, if self.hover == Some(*hit) { c } else { c.mul_alpha(0.8) });
            self.text(cv, bx + 15.0, br.y as f32 + 19.5, label, 13.0, if red { Color::WHITE } else { pal.text }, false);
            if live {
                self.hits.push((br, *hit));
            }
            bx -= 8.0;
        }
        if let Some(b) = before {
            cv.cv.reveal(&b, area, t);
        }
    }

    fn title(&self) -> String {
        let h = home();
        if self.cwd == trash_dir() {
            return "Papierkorb".into();
        }
        if self.cwd == h {
            return "Persönlich".into();
        }
        match self.cwd.strip_prefix(&h) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => self.cwd.display().to_string(),
        }
    }

    /// Fenstertitel. Das Dock erkennt daran offene Downloads und den Papierkorb (`open_folder`)
    fn window_title(&self) -> String {
        let p = |name: &str, rest: &Path| if rest.as_os_str().is_empty() { format!("Dateien – {name}") } else { format!("Dateien – {name}/{}", rest.display()) };
        if let Ok(r) = self.cwd.strip_prefix(trash_dir()) {
            return p("Papierkorb", r);
        }
        match self.cwd.strip_prefix(home()) {
            Ok(r) if r.as_os_str().is_empty() => "Dateien".into(),
            Ok(r) => format!("Dateien – {}", r.display()),
            Err(_) => p(&self.cwd.display().to_string(), Path::new("")),
        }
    }

    fn right_tools(&self) -> Vec<(Icon, &'static str, Hit)> {
        let mut v = Vec::new();
        let sel = !self.selected.is_empty();
        if self.in_trash() {
            if sel {
                v.push((Icon::Back, "Wiederherstellen", Hit::Restore));
                v.push((Icon::Trash, "Löschen", Hit::Trash));
            } else if !self.entries.is_empty() {
                v.push((Icon::Trash, "Leeren", Hit::EmptyTrash));
            }
            return v;
        }
        if sel && self.selected.iter().filter_map(|&i| self.entries.get(i)).any(|e| pack::archive::kind(&e.name).is_some()) {
            v.push((Icon::Archive, "Entpacken", Hit::Extract));
        }
        if self.selected.len() == 1 {
            v.push((Icon::Doc, "Umbenennen", Hit::Rename));
        }
        if sel {
            v.push((Icon::Trash, "", Hit::Trash));
        }
        if self.clip.is_some() {
            v.push((Icon::File, "Einfügen", Hit::Paste));
        }
        v.push((Icon::Plus, "Ordner", Hit::NewFolder));
        v
    }

    #[allow(clippy::too_many_arguments)]
    fn in_cloud(&self) -> bool {
        self.cwd.starts_with(home().join("iCloud"))
    }

    /// Deckkraft des Zählers in der Seitenleiste
    fn cloud_badge(&mut self) -> f32 {
        let on = !self.cloud.items.is_empty();
        self.ease("wolke", on as u8 as f32, 300, anim::FLUID).clamp(0.0, 1.0)
    }

    /// iCloud: Balken beim Hochladen, Uhr solange die Datei wartet. Liefert den Platzbedarf
    fn draw_mark(&mut self, cv: &mut Sc, name: &str, mark: Option<cloud::Mark>, right: f32, y: f32, selected: bool) -> f32 {
        let key = format!("wo:{name}");
        if mark.is_none() && self.springs.get(&key, ticks()).is_none() {
            return 0.0;
        }
        let a = self.ease(&key, mark.is_some() as u8 as f32, 260, anim::FLUID).clamp(0.0, 1.0);
        if a < 0.01 {
            return 0.0;
        }
        let (on, dim) = if selected { (Color::WHITE, Color::WHITE.with_alpha(0.8)) } else { (self.pal.accent, self.pal.text_dim) };
        match mark {
            Some(cloud::Mark::Sending(p)) => {
                let p = self.ease(&format!("wp:{name}"), p, 700, anim::SOFT).clamp(0.0, 1.0);
                let (bw, x) = (42, right as i32 - 42);
                cv.fill_rrect(Rect::new(x, y as i32 + 15, bw, 4), 2.0, on.mul_alpha(0.25 * a));
                cv.fill_rrect(Rect::new(x, y as i32 + 15, ((bw as f32 * p) as i32).max(4), 4), 2.0, on.mul_alpha(a));
                self.icon(cv, Icon::Up, x as f32 - 19.0, y + 10.0, 14.0, on.mul_alpha(a));
                66.0
            }
            Some(cloud::Mark::Waiting) => {
                self.icon(cv, Icon::Clock, right - 15.0, y + 9.5, 15.0, dim.mul_alpha(a));
                24.0
            }
            // Fertig: kurzer Haken, der ausblendet
            None => {
                self.icon(cv, Icon::Check, right - 15.0, y + 9.5, 15.0, Color::rgb(0x30, 0xD1, 0x58).mul_alpha(a));
                24.0
            }
        }
    }

    fn draw_row(&mut self, cv: &mut Sc, i: Option<usize>, x: f32, y: f32, w: f32, size_x: f32, date_x: f32) {
        let pal = self.pal.clone();
        let r = Rect::new(x as i32 - 6, y as i32 + 1, w as i32 + 12, ROW_H as i32 - 2);
        let selected = i.is_some_and(|i| self.selected.contains(&i));
        let cut = matches!((&self.clip, i), (Some(Clip::Cut(v)), Some(i)) if self.entries.get(i).is_some_and(|e| v.contains(&e.path)));
        if i.is_some() && self.hover == i.map(Hit::Row) && self.drop_target(self.hover).is_some() {
            cv.fill_rrect(r, 8.0, pal.hover);
            cv.stroke_rrect(r, 8.0, pal.accent);
        } else if let Some(i) = i {
            let hot = !selected && self.hover == Some(Hit::Row(i));
            let g = self.ease(&format!("h:{i}"), hot as u8 as f32, 160, anim::FLUID);
            if g > 0.01 {
                cv.fill_rrect(r, 8.0, pal.hover.mul_alpha(0.7 * g));
            }
            let s = self.ease(&format!("z:m:{i}"), selected as u8 as f32, 170, anim::FLUID);
            if s > 0.01 {
                cv.fill_rrect(r, 8.0, pal.accent.with_alpha(0.85 * s));
            }
        }
        let fg = if selected { Color::WHITE } else { pal.text };
        let dim = if selected { Color::WHITE.with_alpha(0.8) } else { pal.text_dim };
        let (name, icon, size, date) = match i.and_then(|i| self.entries.get(i)) {
            Some(e) => (e.name.clone(), fsops::icon_for(e), if e.dir { "–".into() } else { fsops::human(e.size) }, fsops::date(e.mtime)),
            None => (String::new(), Icon::Folder, String::new(), String::new()),
        };
        let ic = match icon {
            Icon::Folder => {
                if selected {
                    Color::WHITE
                } else {
                    Color::rgb(0x3A, 0x8D, 0xFF)
                }
            }
            Icon::Archive => {
                if selected {
                    Color::WHITE
                } else {
                    Color::rgb(0xFF, 0x9F, 0x0A)
                }
            }
            _ => dim,
        };
        self.icon(cv, icon, x, y + 8.0, 18.0, if cut { ic.mul_alpha(0.45) } else { ic });
        let editing = match &self.edit {
            Some(Edit { target, .. }) => *target == i,
            None => false,
        };
        if editing {
            let (text, c) = self.edit.as_ref().map(|e| (e.text.clone(), e.caret)).unwrap_or_default();
            let fr = Rect::new(x as i32 + 28, y as i32 + 4, (size_x - x - 40.0) as i32, ROW_H as i32 - 8);
            cv.fill_rrect(fr, 6.0, pal.window_solid);
            cv.stroke_rrect(fr, 6.0, pal.accent);
            let tx = x + 34.0;
            if c.has_sel() {
                let (a, b) = c.range();
                let (xa, xb) = (tx + self.measure(&text[..a.min(text.len())], 13.0), tx + self.measure(&text[..b.min(text.len())], 13.0));
                cv.fill_rrect(Rect::new(xa as i32, y as i32 + 8, (xb - xa).max(1.0) as i32, 19), 3.0, pal.accent.with_alpha(0.35));
            }
            self.text(cv, tx, y + 22.0, &text, 13.0, pal.text, false);
            let cx = tx + self.measure(&text[..c.pos.min(text.len())], 13.0);
            cv.fill_rect(Rect::new(cx as i32, y as i32 + 10, 2, 15), pal.accent);
        } else {
            let mark = i.and_then(|i| self.entries.get(i)).and_then(|e| self.cloud.mark(e.path.strip_prefix(home().join("iCloud")).ok()?));
            let room = self.draw_mark(cv, &name, mark, size_x - 14.0, y, selected);
            let t = self.fit(&name, 13.0, size_x - x - 50.0 - room);
            self.text(cv, x + 34.0, y + 22.0, &t, 13.0, if cut { fg.mul_alpha(0.5) } else { fg }, false);
            // Treffer: dahinter steht, wo die Datei liegt
            let used = self.measure(&t, 13.0);
            if let (true, Some(dir)) = (self.searching(), i.and_then(|i| self.entries.get(i)).and_then(|e| e.path.parent())) {
                let dir = match dir.strip_prefix(home()) {
                    Ok(r) if r.as_os_str().is_empty() => "Persönlich".into(),
                    Ok(r) => r.display().to_string(),
                    Err(_) => dir.display().to_string(),
                };
                let room = size_x - x - 64.0 - used;
                if room > 40.0 {
                    let dir = self.fit(&dir, 11.5, room);
                    self.text(cv, x + 44.0 + used, y + 21.5, &dir, 11.5, dim, false);
                }
            }
            self.text(cv, size_x, y + 22.0, &size, 12.5, dim, false);
            self.text(cv, date_x, y + 22.0, &date, 12.5, dim, false);
        }
        if let Some(i) = i {
            self.hits.push((r, Hit::Row(i)));
            let name = self.entries.get(i).map(|e| self.measure(&e.name, 13.0)).unwrap_or(0.0);
            self.grips.push((i, (x + 34.0 + name + 8.0).min(size_x - 14.0)));
        }
    }

    // ------------------------------------------------------------------ Rahmen

    /// Rahmen in Fensterkoordinaten: links, oben, rechts, unten
    fn band_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let b = self.band.as_ref().filter(|b| b.active)?;
        let y = b.from.1 + BAR_H + HEAD_H - self.scroll;
        let (px, py) = (self.pointer.0.max(SIDE_W + 2.0), self.pointer.1);
        Some((b.from.0.min(px), y.min(py), b.from.0.max(px), y.max(py)))
    }

    fn band_start(&mut self) {
        // Auswahlfenster für eine einzelne Datei: da gibt es nichts aufzuziehen
        if self.pick.as_ref().is_some_and(|p| !p.multiple) {
            return;
        }
        let keep = self.mods.ctrl || self.mods.shift;
        let (x, y) = self.pointer;
        self.band = Some(Band { from: (x, y - BAR_H - HEAD_H + self.scroll), base: if keep { self.selected.clone() } else { Vec::new() }, active: false });
    }

    fn band_motion(&mut self) {
        let Some(b) = &mut self.band else { return };
        let y = self.pointer.1 - BAR_H - HEAD_H + self.scroll;
        if !b.active && (self.pointer.0 - b.from.0).hypot(y - b.from.1) <= 6.0 {
            return;
        }
        b.active = true;
        let (a, z) = (b.from.1.min(y), b.from.1.max(y));
        let mut sel = b.base.clone();
        for i in 0..self.entries.len() {
            let top = i as f32 * ROW_H;
            if top < z && top + ROW_H > a && !sel.contains(&i) {
                sel.push(i);
            }
        }
        // Umschalt+Klick setzt danach dort an, wo der Rahmen begann
        self.anchor = Some(((b.from.1 / ROW_H).max(0.0) as usize).min(self.entries.len().saturating_sub(1)));
        self.last_click = None;
        self.selected = sel;
        self.dirty = true;
    }

    /// Mit Rahmen oder Gezogenem am Rand der Liste: weiterblättern
    fn edge_scroll(&mut self) -> bool {
        if self.outside || !(self.band.as_ref().is_some_and(|b| b.active) || self.drag.as_ref().is_some_and(|d| d.active)) {
            return false;
        }
        let (x, y) = self.pointer;
        let (top, bottom) = (BAR_H + HEAD_H, self.view_h - self.foot());
        let step = if x > SIDE_W && y < top + 20.0 && y > BAR_H {
            -10.0
        } else if x > SIDE_W && y > bottom - 20.0 {
            10.0
        } else {
            return false;
        };
        let to = (self.scroll + step).clamp(0.0, self.max_scroll);
        let moved = to != self.scroll;
        self.scroll = to;
        self.dirty |= moved;
        moved
    }

    // ------------------------------------------------------------------ Eingabe

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Zeilen zuerst (liegen über der Fläche „Empty“), sonst von hinten nach vorn
        let p = (x as i32, y as i32);
        self.hits.iter().rev().find(|(r, h)| r.contains(p.0, p.1) && !matches!(h, Hit::Empty)).or_else(|| self.hits.iter().find(|(r, _)| r.contains(p.0, p.1))).map(|(_, h)| *h)
    }

    fn motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if let Some(d) = &self.drag {
            if !d.active && (x - d.from.0).hypot(y - d.from.1) > 6.0 {
                let items = self.sel_paths();
                self.collapse = None;
                // Auch für andere Apps; aus dem Papierkorb und aus Auswahlfenstern nicht
                if !items.is_empty() && self.pick.is_none() && !self.in_trash() {
                    self.drag_out = Some(lucent_wayland::client::uri_list(items.iter().map(PathBuf::as_path)));
                }
                self.drag = (!items.is_empty()).then(|| Drag { from: (x, y), items, active: true });
            }
            self.dirty |= self.drag.as_ref().is_some_and(|d| d.active);
        }
        self.edge_scroll();
        self.band_motion();
        let h = self.hit_at(x, y);
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    fn click(&mut self, right: bool) {
        let Some(h) = self.hit_at(self.pointer.0, self.pointer.1) else { return };
        self.drag = None;
        self.band = None;
        self.outside = false;
        self.collapse = None;
        if self.dialog.is_some() {
            match h {
                Hit::DialogOk => self.confirm(),
                Hit::DialogClose | Hit::Outside => self.dialog = None,
                _ => {}
            }
            self.dirty = true;
            return;
        }
        if let Some(p) = &mut self.pick {
            p.focus = h == Hit::Name;
        }
        if let Some(m) = self.menu.take() {
            self.dirty = true;
            match h {
                Hit::Menu(i) => self.act(m.items[i].2),
                Hit::Body => self.menu = Some(m),
                _ => {}
            }
            return;
        }
        if h != Hit::Address {
            self.addr = None;
        }
        if !matches!(h, Hit::Find | Hit::Scope) {
            if let Some(f) = &mut self.find {
                f.focus = false;
            }
        }
        if right && matches!(h, Hit::Place(_) | Hit::Eject(_) | Hit::Empty) {
            if h == Hit::Empty {
                self.selected.clear();
            }
            self.commit_edit();
            return self.open_menu(h);
        }
        if self.edit.is_some() && !matches!(h, Hit::Row(_)) {
            self.commit_edit();
        }
        if self.job.is_some() && !matches!(h, Hit::Row(_) | Hit::Empty | Hit::Place(_)) {
            return;
        }
        match h {
            Hit::Place(i) => self.open_place(i),
            Hit::Eject(i) => self.eject(i),
            Hit::Crumb(i) => {
                if let Some(p) = self.crumbs.get(i).cloned() {
                    if p == self.cwd {
                        self.edit_addr();
                    } else {
                        self.go(p, true);
                    }
                }
            }
            Hit::Address => self.edit_addr(),
            Hit::Find => self.open_find(false),
            Hit::Scope => self.toggle_scope(),
            Hit::FindClose => self.close_find(),
            Hit::Name => {}
            Hit::Accept => self.accept(),
            Hit::Cancel => {
                if let Some(p) = &mut self.pick {
                    p.result = Some(Vec::new());
                }
            }
            Hit::Filter => {
                if let Some(p) = &mut self.pick {
                    p.filter = (p.filter + 1) % p.filters.len().max(1);
                }
                self.reload();
            }
            Hit::Menu(_) | Hit::Body | Hit::Outside | Hit::DialogOk | Hit::DialogClose => {}
            Hit::Back => {
                if let Some(p) = self.history.pop() {
                    self.go(p, false);
                }
            }
            Hit::Up => {
                if let Some(p) = self.cwd.parent().map(Path::to_path_buf) {
                    self.go(p, true);
                }
            }
            Hit::NewFolder => self.act(Act::NewFolder),
            Hit::Paste => self.act(Act::Paste),
            Hit::Extract => self.act(Act::Extract),
            Hit::Rename => self.act(Act::Rename),
            Hit::Trash => self.act(Act::Trash),
            Hit::EmptyTrash => self.act(Act::EmptyTrash),
            Hit::Restore => self.act(Act::Restore),
            Hit::Row(i) => {
                let now = Instant::now();
                let double = matches!(self.last_click, Some((j, t)) if j == i && now.duration_since(t).as_millis() < 450);
                let plain = !right && !self.mods.ctrl && !self.mods.shift;
                // Neben dem Namen einer nicht markierten Zeile: Von hier lässt sich ein Rahmen ziehen
                let beside = !self.selected.contains(&i) && self.grips.iter().any(|g| g.0 == i && self.pointer.0 > g.1);
                if beside && !right && self.edit.is_none() {
                    self.band_start();
                }
                self.last_click = (plain && !double).then_some((i, now));
                if double && plain {
                    self.selected = vec![i];
                    self.open(i);
                    return;
                }
                if self.mods.ctrl {
                    if let Some(p) = self.selected.iter().position(|&s| s == i) {
                        self.selected.remove(p);
                    } else {
                        self.selected.push(i);
                    }
                } else if self.mods.shift {
                    let a = self.anchor.unwrap_or(i);
                    self.selected = (a.min(i)..=a.max(i)).collect();
                } else if !self.selected.contains(&i) {
                    self.selected = vec![i];
                } else if !right {
                    // Mehrere markiert: könnten gleich gezogen werden
                    self.collapse = Some(i);
                }
                if !self.mods.shift {
                    self.anchor = Some(i);
                }
                if self.pick.as_ref().is_some_and(|p| !p.multiple) {
                    self.selected = vec![i];
                }
                self.take_name(i);
                self.status = None;
                if right {
                    self.open_menu(h);
                } else if self.edit.is_none() && self.band.is_none() {
                    self.drag = Some(Drag { from: self.pointer, items: Vec::new(), active: false });
                }
            }
            Hit::Empty => {
                if self.pointer.1 >= BAR_H + HEAD_H {
                    self.band_start();
                }
                if !self.mods.ctrl && !self.mods.shift {
                    self.selected.clear();
                }
                self.status = None;
            }
        }
        self.dirty = true;
    }

    fn confirm(&mut self) {
        if let (Some(to), Some(p)) = (self.dialog.as_mut().and_then(|d| d.replace.take()), &mut self.pick) {
            p.result = Some(vec![to]);
        }
        if let Some(v) = self.dialog.as_mut().and_then(|d| d.delete.take()) {
            self.selected.clear();
            self.start(Job::delete(v));
        }
        self.dialog = None;
    }

    fn edit_addr(&mut self) {
        let t = self.cwd.display().to_string();
        let mut c = Caret::at_end(&t);
        c.select_all(&t);
        if let Some(f) = &mut self.find {
            f.focus = false;
        }
        self.addr = Some((t, c));
        self.dirty = true;
    }

    fn toggle_scope(&mut self) {
        if let Some(f) = &mut self.find {
            f.everywhere = !f.everywhere;
            f.focus = true;
        }
        self.scroll = 0.0;
        self.reload();
    }

    /// Beim Speichern übernimmt ein Klick auf eine Datei deren Namen
    fn take_name(&mut self, i: usize) {
        if let (Some(p), Some(e)) = (self.pick.as_mut().filter(|p| p.kind == PickKind::Save), self.entries.get(i).filter(|e| !e.dir)) {
            p.name = e.name.clone();
            p.caret = Caret::at_end(&p.name);
        }
    }

    /// Zeile in den sichtbaren Bereich holen
    fn keep_visible(&mut self, i: usize) {
        let vis = self.view_h - self.foot() - BAR_H - HEAD_H;
        let y = i as f32 * ROW_H;
        if y < self.scroll {
            self.scroll = y;
        } else if y + ROW_H > self.scroll + vis {
            self.scroll = y + ROW_H - vis;
        }
    }

    /// Text aus der Zwischenablage ins aktive Eingabefeld
    fn insert_text(&mut self, t: &str) {
        self.dirty = true;
        if let Some(e) = &mut self.edit {
            e.caret.insert(&mut e.text, t, 250);
        } else if let Some((a, c)) = &mut self.addr {
            c.insert(a, t, 4000);
        } else if let Some(f) = &mut self.find {
            f.caret.insert(&mut f.text, t, 250);
            self.reload();
        } else if let Some(p) = &mut self.pick {
            p.caret.insert(&mut p.name, t, 250);
        }
    }

    fn key(&mut self, code: u16, pressed: bool) {
        if self.mods.update(code, pressed) || !pressed {
            return;
        }
        let key = keymap::translate(self.layout, code, &self.mods);
        self.dirty = true;
        if self.dialog.is_some() {
            match key {
                // Löschen nur mit der Maus oder ausdrücklich mit Enter bestätigen
                Key::Enter => self.confirm(),
                Key::Escape => self.dialog = None,
                _ => {}
            }
            return;
        }
        if self.menu.take().is_some() && key == Key::Escape {
            return;
        }
        if key == Key::Escape && self.band.as_ref().is_some_and(|b| b.active) {
            self.selected = self.band.take().map(|b| b.base).unwrap_or_default();
            self.dirty = true;
            return;
        }
        if key == Key::Escape && self.drag.take().is_some_and(|d| d.active) {
            self.drag_stop = true;
            self.outside = false;
            return;
        }
        if let Some(ed) = &mut self.edit {
            match key {
                Key::Enter => self.commit_edit(),
                Key::Escape => self.edit = None,
                _ => match ed.caret.key(&mut ed.text, key, &self.mods, 250, false) {
                    Out::Copy(t) | Out::Cut(t) => self.clip_out = Some(t),
                    Out::Paste => self.want_paste = true,
                    _ => {}
                },
            }
            return;
        }
        let shift = self.mods.shift;
        if let Key::Char(c) = key {
            if self.mods.ctrl && !self.mods.altgr && matches!(c.to_ascii_lowercase(), 'f' | 'l') {
                if c.eq_ignore_ascii_case(&'l') {
                    self.edit_addr();
                } else {
                    self.open_find(shift);
                }
                return;
            }
        }
        let cwd = self.cwd.clone();
        if let Some((text, caret)) = &mut self.addr {
            match key {
                Key::Enter => self.commit_addr(),
                Key::Escape => self.addr = None,
                Key::Tab => {
                    if let Some(t) = complete(text, &cwd) {
                        *caret = Caret::at_end(&t);
                        *text = t;
                    }
                }
                _ => match caret.key(text, key, &self.mods, 4000, false) {
                    Out::Copy(t) | Out::Cut(t) => self.clip_out = Some(t),
                    Out::Paste => self.want_paste = true,
                    _ => {}
                },
            }
            return;
        }
        if let Some(f) = self.find.as_mut().filter(|f| f.focus) {
            match key {
                Key::Escape => self.close_find(),
                Key::Tab => self.toggle_scope(),
                Key::Enter | Key::Down => {
                    f.focus = false;
                    if !self.entries.is_empty() {
                        self.selected = vec![0];
                        self.anchor = Some(0);
                    }
                }
                _ => match f.caret.key(&mut f.text, key, &self.mods, 250, false) {
                    Out::Copy(t) => self.clip_out = Some(t),
                    Out::Cut(t) => {
                        self.clip_out = Some(t);
                        self.reload();
                    }
                    Out::Changed => {
                        self.scroll = 0.0;
                        self.reload();
                    }
                    Out::Paste => self.want_paste = true,
                    _ => {}
                },
            }
            return;
        }
        if let Some(p) = self.pick.as_mut().filter(|p| p.focus) {
            match key {
                Key::Enter => self.accept(),
                Key::Escape => p.result = Some(Vec::new()),
                Key::Tab | Key::Down => p.focus = false,
                _ => match p.caret.key(&mut p.name, key, &self.mods, 250, false) {
                    Out::Copy(t) | Out::Cut(t) => self.clip_out = Some(t),
                    Out::Paste => self.want_paste = true,
                    _ => {}
                },
            }
            return;
        }
        if let Some(p) = &mut self.pick {
            match key {
                Key::Escape if self.find.is_none() => {
                    p.result = Some(Vec::new());
                    return;
                }
                Key::Enter if !self.mods.alt => {
                    // Ordner öffnen, sonst bestätigen
                    match self.selected.last() {
                        Some(&i) => self.open(i),
                        None => self.accept(),
                    }
                    return;
                }
                Key::Tab => {
                    p.focus = p.kind == PickKind::Save;
                    return;
                }
                _ => {}
            }
        }
        let n = self.entries.len();
        let cur = self.selected.last().copied();
        match key {
            Key::Char(c) if self.mods.ctrl => match (c.to_ascii_lowercase(), shift) {
                ('h', _) => self.act(Act::Hidden),
                ('a', _) => self.act(Act::SelectAll),
                ('c', true) => self.act(Act::CopyPath),
                ('c', false) => self.act(Act::Copy),
                ('x', _) => self.act(Act::Cut),
                ('v', _) => self.act(Act::Paste),
                ('d', _) => self.act(Act::Duplicate),
                ('i', _) => self.act(Act::Props),
                ('n', true) => self.act(Act::NewFolder),
                _ => {}
            },
            Key::F(2) => self.act(Act::Rename),
            Key::F(5) => self.reload(),
            Key::Delete => self.act(if shift || self.in_trash() { Act::Delete } else { Act::Trash }),
            Key::Enter => self.act(if self.mods.alt { Act::Props } else { Act::Open }),
            Key::Backspace | Key::Left if self.mods.alt || key == Key::Backspace => {
                if let Some(p) = self.history.pop() {
                    self.go(p, false);
                } else if let Some(p) = self.cwd.parent().map(Path::to_path_buf) {
                    self.go(p, true);
                }
            }
            Key::Up if self.mods.alt => {
                if let Some(p) = self.cwd.parent().map(Path::to_path_buf) {
                    self.go(p, true);
                }
            }
            Key::Down | Key::Up if n > 0 => {
                let i = match (cur, key) {
                    (None, _) => 0,
                    (Some(c), Key::Down) => (c + 1).min(n - 1),
                    (Some(c), _) => c.saturating_sub(1),
                };
                self.selected = vec![i];
                self.anchor = Some(i);
                self.keep_visible(i);
            }
            Key::Escape => {
                if self.find.is_some() {
                    self.close_find();
                }
                self.selected.clear();
                self.status = None;
                if self.clip.is_some() {
                    self.set_clip(None);
                }
            }
            _ => {}
        }
    }
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 Objekt".into()
    } else {
        format!("{n} Objekte")
    }
}

/// „1,2 GB (1.234.567.890 Byte)“
fn exact(n: u64) -> String {
    if n < 1000 {
        return fsops::human(n);
    }
    let d = n.to_string();
    let g: Vec<&str> = d.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("{} ({} Byte)", fsops::human(n), g.join("."))
}

/// Eingetippte Adresse: „~“, „file://“ und Angaben ab dem aktuellen Ordner verstehen
fn resolve(t: &str, cwd: &Path) -> PathBuf {
    let t = t.trim();
    let t = t.strip_prefix("file://").unwrap_or(t);
    match t.strip_prefix('~') {
        Some(r) if r.is_empty() || r.starts_with('/') => home().join(r.trim_start_matches('/')),
        _ => cwd.join(t),
    }
}

/// Tab in der Adressleiste: Ordnernamen so weit ergänzen, wie er eindeutig ist
fn complete(t: &str, cwd: &Path) -> Option<String> {
    let cut = t.rfind('/').map(|i| i + 1).unwrap_or(0);
    let (dir, start) = t.split_at(cut);
    let low = start.to_lowercase();
    let mut m = fsops::list(&resolve(dir, cwd), start.starts_with('.')).ok()?;
    m.retain(|e| e.dir && e.name.to_lowercase().starts_with(&low));
    let first = m.first()?.name.clone();
    if m.len() == 1 {
        return Some(format!("{dir}{first}/"));
    }
    let same = first.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&i| m.iter().all(|e| e.name.starts_with(&first[..i]))).last()?;
    (same > start.len()).then(|| format!("{dir}{}", &first[..same]))
}

/// Vorschau einzelner Ansichten für `--preview` (LUCENT_FILES_DEMO)
fn demo(app: &mut App, what: &str) {
    let stick = |m: bool| Medium { dev: "sdb1".into(), name: "MEIN STICK".into(), size: 32_000_000_000, mount: m.then(|| "/run/media/MEIN STICK".into()), error: String::new() };
    match what {
        "menu" => {
            app.pointer = (420.0, 180.0);
            app.open_menu(Hit::Row(1));
            app.hover = Some(Hit::Menu(4));
            app.set_media(vec![stick(true)]);
        }
        "props" => app.act(Act::Props),
        "delete" => app.act(Act::Delete),
        "addr" => app.edit_addr(),
        "search" => {
            app.open_find(false);
            app.insert_text("a");
            std::thread::sleep(std::time::Duration::from_millis(300));
            app.poll_search();
        }
        "save" | "open" => {
            let a = if what == "save" { vec!["speichern".into(), "name=Rechnung Dezember.pdf".into()] } else { vec!["oeffnen".into(), "filter=Bilder\t*.jpg\t*.png".into(), "filter=Alle Dateien\t*".into(), "titel=Bild hochladen".into()] };
            app.pick = Some(Pick::parse(&a).0);
            app.selected.clear();
            app.reload();
        }
        // HOME mit einem Ordner „iCloud“ darin
        "wolke" => {
            let item = |i: usize, p: Option<f32>| app.entries.get(i).map(|e| cloud::Item { path: e.name.clone(), size: 4_800_000 * (i as u64 + 1), sending: p, failed: 0 });
            app.cloud = cloud::Cloud { items: [item(0, None), item(2, Some(0.62)), item(3, None)].into_iter().flatten().collect(), live: true };
            app.selected.clear();
        }
        "drag" => {
            app.set_media(vec![stick(false)]);
            app.drag = Some(Drag { from: (0.0, 0.0), items: app.sel_paths(), active: true });
            app.pointer = (80.0, 90.0);
            app.hover = Some(Hit::Place(2));
        }
        _ => {}
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--preview" {
        let dir = args.get(3).map(PathBuf::from).unwrap_or_else(home);
        let mut app = App::new(args.get(4).map(|s| s.as_str()).unwrap_or("/usr/share/fonts/lucent"), dir);
        if app.entries.len() > 2 {
            app.selected = vec![1];
        }
        demo(&mut app, &std::env::var("LUCENT_FILES_DEMO").unwrap_or_default());
        let mut img = Image::new(W, H);
        lucent_ui::glass::preview_backdrop(&mut img, &app.pal);
        let mut layer = Image::new(W, H);
        app.draw(&mut layer.px, W, H);
        img.canvas().draw_image(&layer, 0, 0, 1.0);
        std::fs::write(&args[2], lucent_ui::png::encode(&img)).expect("PNG schreiben");
        return;
    }
    // `lucent-files --laufwerk sdb1 …`: einhängen und das letzte davon öffnen
    // `--dienst`: Auswahlfenster für andere Programme, siehe portal.rs
    let mode = args.get(1).map(String::as_str);
    if mode == Some("--dienst") {
        portal::run();
    }
    if mode == Some("--waehlen") {
        let (p, dir) = Pick::parse(&args[2..]);
        match run(dir.or_else(|| Some(home().join("Downloads"))), None, Some(p)) {
            Ok(v) => {
                print!("{}", v.iter().map(|p| lsys::dbus::uri(p)).collect::<Vec<_>>().join("\0"));
                return;
            }
            Err(e) => {
                eprintln!("lucent-files: {e}");
                std::process::exit(1);
            }
        }
    }
    let item = (mode == Some("--zeigen")).then(|| args.get(2).map(PathBuf::from)).flatten();
    let start = if item.is_some() { item.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)) } else if args.get(1).is_some_and(|a| a == "--laufwerk") { mount_all(&args[2..]) } else { args.get(1).map(PathBuf::from) };
    if let Err(e) = run(start, item, None) {
        eprintln!("lucent-files: {e}");
        std::process::exit(1);
    }
}

fn mount_all(devs: &[String]) -> Option<PathBuf> {
    let list = || fsops::media(&std::fs::read_to_string(fsops::MEDIA).unwrap_or_default());
    let mut last = None;
    for d in devs {
        if let Err(e) = fsops::medium_command(d, true) {
            eprintln!("lucent-files: {e}");
        }
        let t = Instant::now();
        while t.elapsed().as_secs() < 10 {
            match list().into_iter().find(|m| &m.dev == d) {
                Some(Medium { mount: Some(p), .. }) => {
                    last = Some(p);
                    break;
                }
                Some(m) if !m.error.is_empty() => {
                    eprintln!("lucent-files: {}", m.error);
                    break;
                }
                _ => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }
    }
    last
}

/// Fenster zeigen; `item` wird markiert. Ergebnis: im Auswahlfenster gewählte Dateien
fn run(start: Option<PathBuf>, item: Option<PathBuf>, pick: Option<Pick>) -> Result<Vec<PathBuf>, String> {
    let start = start.filter(|p| p.is_dir()).unwrap_or_else(home);
    let mut app = App::new(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"), start);
    let mut title = pick.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| app.window_title());
    if pick.is_some() {
        app.pick = pick;
        app.reload();
    }
    if let Some(p) = item {
        app.show(p);
    }
    let mut win = Window::open_with(&title, "files", W, H, true)?;
    // Ordner beobachten: Änderungen von außen sofort zeigen
    const IN_MOVED_FROM: u32 = 0x40;
    let mut notify = -1;
    let mut watched = PathBuf::new();
    // Laufwerke: lucent-init ersetzt die Liste, sobald sich etwas ändert
    let media = lsys::inotify_init().map_err(|e| e.to_string())?;
    let _ = lsys::inotify_add_watch(media, "/run/lucent", lsys::IN_MOVED_TO);
    let mut media_text = std::fs::read_to_string(fsops::MEDIA).unwrap_or_default();
    let mut uploads: Option<cloud::Watch> = None;
    loop {
        // Erst wenn iCloud eingerichtet ist (das kann auch bei offenem Fenster geschehen)
        if uploads.is_none() && home().join(".config/rclone/rclone.conf").exists() {
            uploads = cloud::Watch::start(home());
        }
        // Je Ordner eine frische inotify-Instanz (der alte Ordner interessiert nicht mehr)
        if watched != app.cwd {
            if notify >= 0 {
                lsys::close(notify);
            }
            notify = lsys::inotify_init().map_err(|e| e.to_string())?;
            let _ = lsys::inotify_add_watch(notify, &app.cwd.to_string_lossy(), lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO | IN_MOVED_FROM | lsys::IN_CREATE | lsys::IN_DELETE);
            watched = app.cwd.clone();
        }
        let mut extra = vec![lsys::PollFd::new(notify), lsys::PollFd::new(media)];
        if let Some(u) = &uploads {
            extra.push(lsys::PollFd::new(u.fd()));
        }
        let busy = app.job.is_some() || app.dialog.as_ref().is_some_and(|d| d.sum.is_some()) || app.find.as_ref().is_some_and(|f| f.run.as_ref().is_some_and(|r| r.running));
        // Am Rand der Liste blättert es weiter, auch wenn die Maus stillsteht
        let rolling = app.edge_scroll();
        if rolling {
            app.band_motion();
        }
        let timeout = if rolling { 16 } else if busy { 100 } else { -1 };
        let events = win.wait(timeout, &mut extra)?;
        app.poll_job();
        app.poll_search();
        app.poll_dialog();
        if let Some(c) = uploads.as_mut().filter(|_| extra.get(2).is_some_and(|p| p.readable())).and_then(|u| u.news()) {
            app.cloud = c;
            app.dirty = true;
        }
        if extra[1].readable() && lsys::inotify_drain(media).iter().any(|n| n == "medien") {
            let t = std::fs::read_to_string(fsops::MEDIA).unwrap_or_default();
            if t != media_text || app.pending.is_some() {
                app.set_media(fsops::media(&t));
                media_text = t;
            }
        }
        if extra[0].readable() {
            let _ = lsys::inotify_drain(notify);
            if app.job.is_none() && app.edit.is_none() && !app.searching() {
                app.reload();
            }
        }
        for ev in events {
            match ev {
                Event::Close => return Ok(Vec::new()),
                Event::Configure { .. } => app.dirty = true,
                Event::Motion(x, y) => app.motion(x / app.k, y / app.k),
                Event::Scale(k) => {
                    app.k = k;
                    app.dirty = true;
                }
                Event::Button(0x110, true) => app.click(false),
                Event::Button(0x111, true) => app.click(true),
                Event::Button(0x110, false) => app.release(),
                Event::DragMotion(x, y) => {
                    app.outside = false;
                    app.motion(x / app.k, y / app.k);
                }
                Event::DragLeave => {
                    app.outside = true;
                    app.hover = None;
                    app.dirty = true;
                }
                Event::DragDrop => app.release(),
                Event::DragEnd => {
                    app.drag = None;
                    app.outside = false;
                    app.dirty = true;
                }
                // Seitliche Maustaste: zurück
                Event::Button(0x113, true) if app.menu.is_none() && app.dialog.is_none() => {
                    if let Some(p) = app.history.pop() {
                        app.go(p, false);
                    }
                }
                Event::Scroll(_, dy) => {
                    let on = app.settings.bool("anim.enabled");
                    app.glide.scroll(dy * 40.0, app.max_scroll, lucent_ui::time::ticks(), on);
                    app.dirty = true;
                }
                Event::PointerLeave => {
                    if app.hover.take().is_some() {
                        app.dirty = true;
                    }
                }
                Event::Key(code, pressed) => app.key(code as u16, pressed),
                Event::Focus(false) => app.mods = Mods::default(),
                Event::Focus(true) => app.load_clip(),
                _ => {}
            }
        }
        if let Some(v) = app.pick.as_mut().and_then(|p| p.result.take()) {
            return Ok(v);
        }
        if let Some(t) = app.clip_out.take() {
            win.set_clipboard(&t);
        }
        if let Some(t) = app.drag_out.take() {
            win.start_drag(&t);
        }
        if std::mem::take(&mut app.drag_stop) {
            win.cancel_drag();
        }
        if std::mem::take(&mut app.want_paste) {
            if let Some(t) = win.clipboard() {
                app.insert_text(&t);
            }
        }
        if app.pick.is_none() && title != app.window_title() {
            title = app.window_title();
            win.set_title(&title);
        }
        if app.dirty && win.can_draw() {
            app.dirty = false;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucent-dateien-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Ziel")).unwrap();
        std::fs::write(d.join("a.txt"), "eins").unwrap();
        std::fs::write(d.join("b.txt"), "zwei").unwrap();
        std::fs::canonicalize(d).unwrap()
    }

    fn app(d: &Path) -> App {
        let mut a = App::new("/nirgends", d.to_path_buf());
        draw(&mut a);
        a
    }

    fn draw(a: &mut App) {
        let mut px = vec![0u32; (W * H) as usize];
        a.draw(&mut px, W, H);
    }

    fn at(a: &App, h: Hit) -> (f32, f32) {
        let r = a.hits.iter().rev().find(|x| x.1 == h).unwrap_or_else(|| panic!("{h:?} fehlt")).0;
        ((r.x + 20.min(r.w / 2)) as f32, (r.y + r.h / 2) as f32)
    }

    fn click(a: &mut App, h: Hit, right: bool) {
        let p = at(a, h);
        a.motion(p.0, p.1);
        a.click(right);
        if !right {
            a.release();
        }
        draw(a);
    }

    fn finish(a: &mut App) {
        while a.job.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            a.poll_job();
        }
        draw(a);
    }

    fn row(a: &App, name: &str) -> Hit {
        Hit::Row(a.entries.iter().position(|e| e.name == name).unwrap())
    }

    fn pick(a: &mut App, act: Act) {
        let i = a.menu.as_ref().expect("Menü offen").items.iter().position(|x| x.2 == act && x.3).unwrap_or_else(|| panic!("{act:?} nicht im Menü"));
        click(a, Hit::Menu(i), false);
    }

    /// Rahmen aufziehen: neben den Namen oder auf freier Fläche; am Namen wird gezogen
    #[test]
    fn rahmen_waehlt_mehrere() {
        let d = folder("rahmen");
        for i in 0..40 {
            std::fs::write(d.join(format!("m{i:02}.txt")), "x").unwrap();
        }
        let mut a = app(&d);
        let names = |a: &App| {
            let mut v: Vec<String> = a.selected.iter().map(|&i| a.entries[i].name.clone()).collect();
            v.sort();
            v
        };
        let y = |a: &App, n: &str| at(a, row(a, n)).1;
        let right = W as f32 - 40.0;
        let band = |a: &mut App, from: (f32, f32), to: (f32, f32)| {
            a.motion(from.0, from.1);
            a.click(false);
            a.motion(to.0, to.1);
            draw(a);
        };
        // Nach unten und wieder zurück: Es zählt nur, was der Rahmen gerade berührt
        let (p, q) = ((right, y(&a, "a.txt")), (300.0, y(&a, "m02.txt")));
        band(&mut a, p, q);
        assert!(a.band_rect().is_some() && a.drag.is_none() && a.drag_out.is_none());
        assert_eq!(names(&a), ["a.txt", "b.txt", "m00.txt", "m01.txt", "m02.txt"]);
        a.motion(300.0, y(&a, "b.txt"));
        a.release();
        assert_eq!(names(&a), ["a.txt", "b.txt"]);
        assert!(a.band.is_none());
        // Strg behält das Bisherige, Escape stellt es wieder her
        a.mods.ctrl = true;
        let (p, q) = ((right, y(&a, "m03.txt")), (300.0, y(&a, "m04.txt")));
        band(&mut a, p, q);
        assert_eq!(names(&a), ["a.txt", "b.txt", "m03.txt", "m04.txt"]);
        a.key(1, true);
        a.mods.ctrl = false;
        assert!(a.band.is_none());
        // Am unteren Rand blättert die Liste, der Anfang wandert mit
        let (p, q) = ((right, y(&a, "m05.txt")), (300.0, a.view_h - a.foot() - 5.0));
        band(&mut a, p, q);
        let mut n = 0;
        while a.edge_scroll() {
            a.band_motion();
            draw(&mut a);
            n += 1;
            assert!(n < 1000);
        }
        a.release();
        let v = names(&a);
        assert!(n > 0 && v[0] == "m05.txt" && v.last().unwrap() == "m39.txt" && v.len() == 35, "{v:?}");
        // Am Namen angefasst: ziehen, auch für andere Apps
        a.scroll = 0.0;
        a.selected.clear();
        draw(&mut a);
        let p = at(&a, row(&a, "a.txt"));
        let p = (p.0 + 20.0, p.1);
        band(&mut a, p, (p.0 + 30.0, p.1 + 40.0));
        assert!(a.band.is_none() && a.drag.as_ref().is_some_and(|d| d.active));
        assert_eq!(a.drag_out.take().unwrap(), format!("file://{}/a.txt\r\n", d.display()));
        a.key(1, true);
        assert!(a.drag.is_none() && a.drag_stop);
        assert_eq!(lucent_wayland::client::uri_list([Path::new("/x/Größe 1#.txt")]), "file:///x/Gr%C3%B6%C3%9Fe%201%23.txt\r\n");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn mit_der_maus_verschieben() {
        let d = folder("ziehen");
        let mut a = app(&d);
        let (h, to) = (row(&a, "a.txt"), row(&a, "Ziel"));
        click(&mut a, h, false);
        a.mods.ctrl = true;
        let h = row(&a, "b.txt");
        click(&mut a, h, false);
        a.mods.ctrl = false;
        assert_eq!(a.selected.len(), 2);
        // Beide markiert lassen, wenn eine davon angefasst wird
        let (p, q) = (at(&a, h), at(&a, to));
        a.motion(p.0, p.1);
        a.click(false);
        a.motion(q.0, q.1);
        draw(&mut a);
        a.release();
        finish(&mut a);
        assert!(d.join("Ziel/a.txt").is_file() && d.join("Ziel/b.txt").is_file() && !d.join("a.txt").exists());
        // Strg kopiert; über einer Datei loslassen ändert nichts
        std::fs::write(d.join("c.txt"), "drei").unwrap();
        a.reload();
        draw(&mut a);
        let (p, q) = (at(&a, row(&a, "c.txt")), at(&a, row(&a, "Ziel")));
        a.motion(p.0, p.1);
        a.click(false);
        a.motion(q.0, q.1);
        a.mods.ctrl = true;
        a.release();
        a.mods.ctrl = false;
        finish(&mut a);
        assert!(d.join("c.txt").is_file() && d.join("Ziel/c.txt").is_file());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn menue_kopieren_umbenennen_loeschen() {
        let d = folder("menue");
        let mut a = app(&d);
        let h = row(&a, "a.txt");
        click(&mut a, h, true);
        pick(&mut a, Act::Duplicate);
        finish(&mut a);
        assert!(d.join("a.txt 2").is_file());
        let h = row(&a, "a.txt");
        click(&mut a, h, true);
        pick(&mut a, Act::Rename);
        a.edit.as_mut().unwrap().text = "neu.txt".into();
        a.commit_edit();
        draw(&mut a);
        assert!(d.join("neu.txt").is_file());
        // Endgültig löschen fragt erst nach
        let h = row(&a, "neu.txt");
        click(&mut a, h, true);
        pick(&mut a, Act::Delete);
        assert!(d.join("neu.txt").is_file());
        click(&mut a, Hit::DialogClose, false);
        assert!(a.job.is_none() && d.join("neu.txt").is_file());
        click(&mut a, h, true);
        pick(&mut a, Act::Delete);
        click(&mut a, Hit::DialogOk, false);
        finish(&mut a);
        assert!(!d.join("neu.txt").exists() && d.join("b.txt").is_file());
        // Rechtsklick ins Leere: Menü des Ordners
        a.pointer = (500.0, H as f32 - FOOT_H - 10.0);
        a.click(true);
        draw(&mut a);
        pick(&mut a, Act::Props);
        while a.dialog.as_ref().unwrap().sum.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            a.poll_dialog();
        }
        assert!(a.dialog.as_ref().unwrap().rows.contains(&("Inhalt", "2 Dateien, 1 Ordner".into())));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn suche_und_adresse() {
        let d = folder("suche");
        std::fs::write(d.join("Ziel/tief.txt"), "").unwrap();
        let mut a = app(&d);
        click(&mut a, Hit::Find, false);
        a.insert_text("TIEF");
        while a.find.as_ref().unwrap().run.as_ref().unwrap().running {
            a.poll_search();
        }
        draw(&mut a);
        assert_eq!(a.entries.len(), 1);
        let h = row(&a, "tief.txt");
        click(&mut a, h, true);
        pick(&mut a, Act::Reveal);
        assert_eq!((a.cwd.clone(), a.selected.len()), (d.join("Ziel"), 1));
        // Adresse: ergänzen, öffnen, Unbekanntes melden
        assert_eq!(complete("Zi", &d).as_deref(), Some("Ziel/"));
        a.edit_addr();
        a.addr = Some((d.display().to_string(), Caret::default()));
        a.commit_addr();
        assert_eq!(a.cwd, d);
        a.addr = Some(("/gibt/es/nicht".into(), Caret::default()));
        a.commit_addr();
        assert!(a.cwd == d && matches!(a.status, Some((_, false))));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn auswahlfenster() {
        let d = folder("wahl");
        std::fs::write(d.join("bild.PNG"), "").unwrap();
        let mut a = app(&d);
        a.pick = Some(Pick::parse(&["speichern".into(), "name=../neu.txt".into()]).0);
        a.reload();
        draw(&mut a);
        assert_eq!(a.pick.as_ref().unwrap().name, ".._neu.txt");
        // Vorhandene Datei: erst fragen
        let h = row(&a, "a.txt");
        click(&mut a, h, false);
        click(&mut a, Hit::Accept, false);
        assert!(a.pick.as_ref().unwrap().result.is_none());
        click(&mut a, Hit::DialogOk, false);
        assert_eq!(a.pick.as_mut().unwrap().result.take(), Some(vec![d.join("a.txt")]));
        a.pick.as_mut().unwrap().name = "neu.txt".into();
        a.accept();
        assert_eq!(a.pick.as_mut().unwrap().result.take(), Some(vec![d.join("neu.txt")]));
        // Öffnen mit Dateityp: nur Passendes und Ordner, Doppelklick wählt
        a.selected.clear();
        a.pick = Some(Pick::parse(&["oeffnen".into(), "filter=Bilder\t*.png".into(), "filter=Alle\t*".into()]).0);
        a.reload();
        draw(&mut a);
        assert_eq!(a.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Ziel", "bild.PNG"]);
        click(&mut a, Hit::Filter, false);
        assert_eq!(a.entries.len(), 4);
        a.open(a.entries.iter().position(|e| e.name == "b.txt").unwrap());
        assert_eq!(a.pick.as_ref().unwrap().result, Some(vec![d.join("b.txt")]));
        click(&mut a, Hit::Cancel, false);
        assert_eq!(a.pick.as_ref().unwrap().result, Some(Vec::new()));
        assert!(glob("*.[jJ][pP]g", "x.jpg") && !glob("*.png", "png") && glob("a?c*", "ABCD"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn laufwerke_und_zwischenablage() {
        let d = folder("medien");
        let mut a = app(&d);
        let n = a.places.len();
        let line = format!("sdb1\tStick\tvfat\t32000000000\t{}\t\n", d.join("Ziel").display());
        a.pending = Some(("sdb1".into(), true));
        a.set_media(fsops::media(&line));
        assert_eq!((a.places.len(), a.cwd.clone()), (n + 1, d.join("Ziel")));
        draw(&mut a);
        at(&a, Hit::Eject(n));
        // Abgezogen: nicht im toten Ordner stehen bleiben
        a.set_media(Vec::new());
        assert_eq!((a.places.len(), a.cwd.clone()), (n, home()));
        let c = Clip::Cut(vec!["/a b".into(), "/c\nd".into()]);
        assert_eq!(Clip::decode(&c.encode()), Some(c));
        assert_eq!(exact(1_234_567), "1,2 MB (1.234.567 Byte)");
        let _ = std::fs::remove_dir_all(d);
    }
}
