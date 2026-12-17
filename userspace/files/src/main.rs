//! lucent-files – der Dateimanager von LucentOS Core.
//!
//! Ordner ansehen, Dateien kopieren/verschieben/umbenennen, Papierkorb, neue Ordner und
//! Archive entpacken (zip, tar, tar.gz, tar.zst, gz – ohne fremde Programme).
//!
//! `lucent-files --preview bild.png [ordner] [schriftordner]` zeichnet das Fenster als PNG.

mod fsops;

use lucent_pack as pack;

use fsops::{Entry, Job};
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_ui::textedit::{Caret, Out};
use lucent_ui::theme::Palette;
use lucent_wayland::client::{Event, Window};
use std::path::{Path, PathBuf};
use std::time::Instant;

const W: i32 = 880;
const H: i32 = 580;
const SIDE_W: f32 = 190.0;
const BAR_H: f32 = 52.0;
const ROW_H: f32 = 34.0;
const HEAD_H: f32 = 30.0;
const FOOT_H: f32 = 30.0;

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
}

struct Place {
    name: String,
    path: PathBuf,
    icon: Icon,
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

#[derive(Clone)]
enum Clip {
    Copy(Vec<PathBuf>),
    Cut(Vec<PathBuf>),
}

struct App {
    k: f32,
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
    scroll: f32,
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
    dirty: bool,
    view_h: f32,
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
        let mut places = vec![Place { name: "Persönlich".into(), path: h.clone(), icon: Icon::Home }];
        for (d, icon) in [("Schreibtisch", Icon::Desktop), ("Dokumente", Icon::Doc), ("Downloads", Icon::Download), ("Bilder", Icon::Image), ("Musik", Icon::Music), ("Videos", Icon::Video)] {
            if h.join(d).is_dir() {
                places.push(Place { name: d.into(), path: h.join(d), icon });
            }
        }
        // iCloud Drive (rclone im Arch-Container, `lucent-box icloud`); immer da, damit man es findet
        places.push(Place { name: "iCloud Drive".into(), path: h.join("iCloud"), icon: Icon::Cloud });
        places.push(Place { name: "Papierkorb".into(), path: trash_dir(), icon: Icon::Trash });
        let mut a = App {
            k: 1.0,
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
            dirty: true,
            view_h: H as f32,
        };
        a.go(start, false);
        a
    }

    fn in_trash(&self) -> bool {
        self.cwd.starts_with(trash_dir())
    }

    fn reload(&mut self) {
        let keep: Vec<String> = self.selected.iter().filter_map(|&i| self.entries.get(i).map(|e| e.name.clone())).collect();
        match fsops::list(&self.cwd, self.show_hidden) {
            Ok(v) => self.entries = v,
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
            self.cwd = p;
            self.selected.clear();
            self.anchor = None;
            self.scroll = 0.0;
            self.edit = None;
            self.status = None;
            self.reload();
        }
    }

    fn sel_paths(&self) -> Vec<PathBuf> {
        self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| self.cwd.join(&e.name)).collect()
    }

    fn open(&mut self, i: usize) {
        let Some(e) = self.entries.get(i) else { return };
        let p = self.cwd.join(&e.name);
        if e.dir {
            self.go(p, true);
        } else if pack::archive::kind(&e.name).is_some() {
            self.start(Job::extract(p));
        } else if pack::archive::unsupported(&e.name) {
            self.status = Some((format!("„{}“: dieses Archivformat kann LucentOS noch nicht entpacken", e.name), false));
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
        let Some(c) = self.clip.clone() else { return };
        match c {
            Clip::Copy(v) => self.start(Job::copy(v, self.cwd.clone())),
            Clip::Cut(v) => {
                self.clip = None;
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
            self.start(Job::delete(v));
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
                    let to = self.cwd.join(&name);
                    if to.exists() {
                        Err(std::io::Error::other("Es gibt schon eine Datei mit diesem Namen"))
                    } else {
                        std::fs::rename(self.cwd.join(&e.name), to).map(|_| format!("Umbenannt in „{name}“"))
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
        cv.cv.clear(if self.settings.bool("glass.windows") { pal.window } else { pal.window_solid });
        self.hits.clear();

        // Seitenleiste
        cv.fill_rect(Rect::new(SIDE_W as i32, 0, 1, h), pal.line);
        self.text(&mut cv, 18.0, 28.0, "Orte", 12.0, pal.text_dim, true);
        let mut y = 38.0;
        for i in 0..self.places.len() {
            let (name, path, icon) = (self.places[i].name.clone(), self.places[i].path.clone(), self.places[i].icon);
            let r = Rect::new(8, y as i32, SIDE_W as i32 - 16, 32);
            let on = self.cwd == path || (path != home() && self.cwd.starts_with(&path));
            if on || self.hover == Some(Hit::Place(i)) {
                cv.fill_rrect(r, 8.0, if on { pal.hover } else { pal.hover.mul_alpha(0.6) });
            }
            let ic = if icon == Icon::Cloud { Color::rgb(0x64, 0xD2, 0xFF) } else { pal.accent };
            self.icon(&mut cv, icon, 18.0, y + 8.0, 16.0, ic);
            self.text(&mut cv, 44.0, y + 21.0, &name, 13.0, pal.text, on);
            self.hits.push((r, Hit::Place(i)));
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
        let bottom = h as f32 - FOOT_H;
        let list = Rect::new(SIDE_W as i32 + 1, top as i32, w - SIDE_W as i32 - 1, (bottom - top) as i32);
        cv.set_clip(list);
        self.hits.push((list, Hit::Empty));
        let max_scroll = (self.entries.len() as f32 * ROW_H + 8.0 - (bottom - top)).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        let mut ry = top - self.scroll;
        // „Neuer Ordner“ als erste Zeile mit Eingabefeld
        if matches!(self.edit, Some(Edit { target: None, .. })) {
            self.draw_row(&mut cv, None, lx, ry, lw, size_x, date_x);
            ry += ROW_H;
        }
        for i in 0..self.entries.len() {
            if ry + ROW_H >= top && ry <= bottom {
                self.draw_row(&mut cv, Some(i), lx, ry, lw, size_x, date_x);
            }
            ry += ROW_H;
        }
        if self.entries.is_empty() && self.edit.is_none() {
            let m = if self.in_trash() { "Der Papierkorb ist leer" } else { "Dieser Ordner ist leer" };
            let mw = self.measure(m, 14.0);
            self.text(&mut cv, lx + (lw - mw) / 2.0, top + 80.0, m, 14.0, pal.text_dim, false);
        }
        cv.cv.reset_clip();

        // Fußzeile: Status oder Anzahl
        cv.fill_rect(Rect::new(SIDE_W as i32 + 1, bottom as i32, w - SIDE_W as i32 - 1, 1), pal.line);
        let foot = match (&self.status, &self.job) {
            (Some((m, _)), Some(_)) => format!("{m} …"),
            (Some((m, _)), None) => m.clone(),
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
        self.text(&mut cv, lx, h as f32 - 10.0, &foot, 12.0, fc, false);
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
    fn draw_row(&mut self, cv: &mut Sc, i: Option<usize>, x: f32, y: f32, w: f32, size_x: f32, date_x: f32) {
        let pal = self.pal.clone();
        let r = Rect::new(x as i32 - 6, y as i32 + 1, w as i32 + 12, ROW_H as i32 - 2);
        let selected = i.is_some_and(|i| self.selected.contains(&i));
        let cut = matches!((&self.clip, i), (Some(Clip::Cut(v)), Some(i)) if self.entries.get(i).is_some_and(|e| v.contains(&self.cwd.join(&e.name))));
        if selected {
            cv.fill_rrect(r, 8.0, pal.accent.with_alpha(0.85));
        } else if i.is_some() && self.hover == i.map(Hit::Row) {
            cv.fill_rrect(r, 8.0, pal.hover.mul_alpha(0.7));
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
            let t = self.fit(&name, 13.0, size_x - x - 50.0);
            self.text(cv, x + 34.0, y + 22.0, &t, 13.0, if cut { fg.mul_alpha(0.5) } else { fg }, false);
            self.text(cv, size_x, y + 22.0, &size, 12.5, dim, false);
            self.text(cv, date_x, y + 22.0, &date, 12.5, dim, false);
        }
        if let Some(i) = i {
            self.hits.push((r, Hit::Row(i)));
        }
    }

    // ------------------------------------------------------------------ Eingabe

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Zeilen zuerst (liegen über der Fläche „Empty“), sonst von hinten nach vorn
        let p = (x as i32, y as i32);
        self.hits.iter().rev().find(|(r, h)| r.contains(p.0, p.1) && !matches!(h, Hit::Empty)).or_else(|| self.hits.iter().find(|(r, _)| r.contains(p.0, p.1))).map(|(_, h)| *h)
    }

    fn motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        let h = self.hit_at(x, y);
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    fn click(&mut self, right: bool) {
        let Some(h) = self.hit_at(self.pointer.0, self.pointer.1) else { return };
        if self.edit.is_some() && !matches!(h, Hit::Row(_)) {
            self.commit_edit();
        }
        if self.job.is_some() && !matches!(h, Hit::Row(_) | Hit::Empty | Hit::Place(_)) {
            return;
        }
        match h {
            Hit::Place(i) => {
                let p = self.places[i].path.clone();
                if p == home().join("iCloud") && !p.is_dir() {
                    self.open_icloud();
                } else {
                    self.go(p, true);
                }
            }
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
            Hit::NewFolder => {
                self.selected.clear();
                self.edit = Some(Edit::new(None, pack::archive::free_name(&self.cwd, "Neuer Ordner").file_name().unwrap().to_string_lossy().into_owned()));
                self.scroll = 0.0;
            }
            Hit::Paste => self.paste(),
            Hit::Extract => {
                let v: Vec<PathBuf> = self.selected.iter().filter_map(|&i| self.entries.get(i)).filter(|e| pack::archive::kind(&e.name).is_some()).map(|e| self.cwd.join(&e.name)).collect();
                if let Some(p) = v.into_iter().next() {
                    self.start(Job::extract(p));
                }
            }
            Hit::Rename => {
                if let Some(&i) = self.selected.first() {
                    self.edit = Some(Edit::new(Some(i), self.entries[i].name.clone()));
                }
            }
            Hit::Trash => self.trash(),
            Hit::EmptyTrash => {
                let v: Vec<PathBuf> = self.entries.iter().map(|e| self.cwd.join(&e.name)).collect();
                self.start(Job::delete(v));
            }
            Hit::Restore => {
                let v = self.sel_paths();
                self.start(Job::restore(v));
                self.selected.clear();
            }
            Hit::Row(i) => {
                let now = Instant::now();
                let double = matches!(self.last_click, Some((j, t)) if j == i && now.duration_since(t).as_millis() < 450);
                self.last_click = Some((i, now));
                if double && !right {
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
                } else if !(right && self.selected.contains(&i)) {
                    self.selected = vec![i];
                }
                if !self.mods.shift {
                    self.anchor = Some(i);
                }
                self.status = None;
            }
            Hit::Empty => {
                self.selected.clear();
                self.status = None;
            }
        }
        self.dirty = true;
    }

    fn key(&mut self, code: u16, pressed: bool) {
        if self.mods.update(code, pressed) || !pressed {
            return;
        }
        let key = keymap::translate(self.layout, code, &self.mods);
        self.dirty = true;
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
        let n = self.entries.len();
        let cur = self.selected.last().copied();
        match key {
            Key::Char('h') | Key::Char('H') if self.mods.ctrl => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            Key::Char('a') | Key::Char('A') if self.mods.ctrl => self.selected = (0..n).collect(),
            Key::Char('c') | Key::Char('C') if self.mods.ctrl => {
                let v = self.sel_paths();
                if !v.is_empty() {
                    self.status = Some((format!("{} kopiert – mit Strg+V einfügen", count(v.len())), true));
                    self.clip_out = Some(v.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                    self.clip = Some(Clip::Copy(v));
                }
            }
            Key::Char('x') | Key::Char('X') if self.mods.ctrl => {
                let v = self.sel_paths();
                if !v.is_empty() {
                    self.status = Some((format!("{} ausgeschnitten – mit Strg+V einfügen", count(v.len())), true));
                    self.clip = Some(Clip::Cut(v));
                }
            }
            Key::Char('v') | Key::Char('V') if self.mods.ctrl => self.paste(),
            Key::Char('n') | Key::Char('N') if self.mods.ctrl && self.mods.shift => {
                self.selected.clear();
                self.edit = Some(Edit::new(None, "Neuer Ordner".into()));
            }
            Key::F(2) => {
                if let Some(i) = cur {
                    self.edit = Some(Edit::new(Some(i), self.entries[i].name.clone()));
                }
            }
            Key::Delete => self.trash(),
            Key::Enter => {
                if let Some(i) = cur {
                    self.open(i);
                }
            }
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
                // sichtbar halten
                let top = BAR_H + HEAD_H;
                let vis = self.view_h - FOOT_H - top;
                let y = i as f32 * ROW_H;
                if y < self.scroll {
                    self.scroll = y;
                } else if y + ROW_H > self.scroll + vis {
                    self.scroll = y + ROW_H - vis;
                }
            }
            Key::Escape => {
                self.selected.clear();
                self.clip = None;
                self.status = None;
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--preview" {
        let dir = args.get(3).map(PathBuf::from).unwrap_or_else(home);
        let mut app = App::new(args.get(4).map(|s| s.as_str()).unwrap_or("/usr/share/fonts/lucent"), dir);
        if app.entries.len() > 2 {
            app.selected = vec![1];
        }
        let mut img = Image::new(W, H);
        img.canvas().clear(Color::rgb(0x18, 0x18, 0x1C));
        let mut layer = Image::new(W, H);
        app.draw(&mut layer.px, W, H);
        img.canvas().draw_image(&layer, 0, 0, 1.0);
        std::fs::write(&args[2], lucent_ui::png::encode(&img)).expect("PNG schreiben");
        return;
    }
    if let Err(e) = run(args.get(1).map(PathBuf::from)) {
        eprintln!("lucent-files: {e}");
        std::process::exit(1);
    }
}

fn run(start: Option<PathBuf>) -> Result<(), String> {
    let start = start.filter(|p| p.is_dir()).unwrap_or_else(home);
    let mut app = App::new(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"), start);
    let mut win = Window::open_with("Dateien", "files", W, H, true)?;
    // Ordner beobachten: Änderungen von außen sofort zeigen
    const IN_MOVED_FROM: u32 = 0x40;
    let mut notify = -1;
    let mut watched = PathBuf::new();
    loop {
        // Je Ordner eine frische inotify-Instanz (der alte Ordner interessiert nicht mehr)
        if watched != app.cwd {
            if notify >= 0 {
                lsys::close(notify);
            }
            notify = lsys::inotify_init().map_err(|e| e.to_string())?;
            let _ = lsys::inotify_add_watch(notify, &app.cwd.to_string_lossy(), lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO | IN_MOVED_FROM | lsys::IN_CREATE | lsys::IN_DELETE);
            watched = app.cwd.clone();
        }
        let mut extra = vec![lsys::PollFd::new(notify)];
        let timeout = if app.job.is_some() { 100 } else { -1 };
        let events = win.wait(timeout, &mut extra)?;
        app.poll_job();
        if extra[0].readable() {
            let _ = lsys::inotify_drain(notify);
            if app.job.is_none() && app.edit.is_none() {
                app.reload();
            }
        }
        for ev in events {
            match ev {
                Event::Close => return Ok(()),
                Event::Configure { .. } => app.dirty = true,
                Event::Motion(x, y) => app.motion(x / app.k, y / app.k),
                Event::Scale(k) => {
                    app.k = k;
                    app.dirty = true;
                }
                Event::Button(0x110, true) => app.click(false),
                Event::Button(0x111, true) => app.click(true),
                Event::Scroll(_, dy) => {
                    app.scroll += dy * 3.0;
                    app.dirty = true;
                }
                Event::PointerLeave => {
                    if app.hover.take().is_some() {
                        app.dirty = true;
                    }
                }
                Event::Key(code, pressed) => app.key(code as u16, pressed),
                Event::Focus(false) => app.mods = Mods::default(),
                _ => {}
            }
        }
        if let Some(t) = app.clip_out.take() {
            win.set_clipboard(&t);
        }
        if std::mem::take(&mut app.want_paste) {
            if let (Some(t), Some(ed)) = (win.clipboard(), app.edit.as_mut()) {
                ed.caret.insert(&mut ed.text, &t, 250);
                app.dirty = true;
            }
        }
        if app.dirty && win.can_draw() {
            app.dirty = false;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}
