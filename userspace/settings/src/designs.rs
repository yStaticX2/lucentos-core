//! Designs: globales Design und Symbole wählen (Seite „Designs“ der Einstellungen), neue im Store
//! laden (Seiten „Symbole“ und „Designs“). Die Einstellungen schreiben nur `appearance.*`; die Shell
//! gibt das an `lucent-box theme` weiter, das GTK 3/4, libadwaita, Qt/KDE und Flatpak einstellt.
//! Katalog: `box/src/designs.txt` (lucent-box lädt dieselben Einträge).

use super::*;
use lucent_ui::pack;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone)]
pub struct Entry {
    pub art: String,
    pub id: String,
    pub name: String,
    pub by: String,
    pub dirs: Vec<String>,
    pub preview: String,
    pub text: String,
    extra: Vec<(String, String)>,
}

impl Entry {
    pub fn get(&self, k: &str) -> &str {
        self.extra.iter().find(|(a, _)| a == k).map(|(_, b)| b.as_str()).unwrap_or("")
    }

    pub fn is_design(&self) -> bool {
        self.art == "design"
    }

    /// Fenster, Karte, Akzent für die kleine Vorschau
    fn colors(&self) -> [Color; 3] {
        let mut c = [Color::hex("#1C1C21").unwrap_or(Color::BLACK), Color::hex("#2A2A31").unwrap_or(Color::BLACK), Color::hex("#0A84FF").unwrap_or(Color::WHITE)];
        for (i, h) in self.get("farben").split(',').take(3).enumerate() {
            if let Some(x) = Color::hex(h.trim()) {
                c[i] = x;
            }
        }
        c
    }

    /// Symbolthema für dunkel und hell: (dunkel, hell)
    pub fn icon_pair(&self) -> (String, String) {
        if self.is_design() {
            let d = self.get("symbole").to_string();
            let l = self.get("symbole-hell");
            return (d.clone(), if l.is_empty() { d } else { l.to_string() });
        }
        let base = self.dirs.first().cloned().unwrap_or_default();
        if !self.get("symbole-hell").is_empty() {
            return (base, self.get("symbole-hell").to_string());
        }
        let dark = self.dirs.iter().find(|d| d.to_lowercase().contains("dark")).cloned().unwrap_or_else(|| base.clone());
        (dark, base)
    }
}

pub fn catalog() -> Vec<Entry> {
    include_str!("../../box/src/designs.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f.len() >= 9).then(|| Entry {
                art: f[0].into(),
                id: f[1].into(),
                name: f[2].into(),
                by: f[3].into(),
                dirs: f[5].split(',').filter(|x| !x.is_empty()).map(String::from).collect(),
                preview: f[6].into(),
                text: f[7].into(),
                extra: f[8].split(';').filter_map(|kv| kv.split_once('=')).map(|(a, b)| (a.into(), b.into())).collect(),
            })
        })
        .collect()
}

/// Eigenes Paket: Die Oberfläche zeichnet es selbst, es ist immer da
fn built_in(dir: &str) -> bool {
    dir == pack::MONO || dir == pack::MONO_DARK
}

/// Beispielsymbole von „VitreOS Mono“, in derselben Reihenfolge wie `vorschau` in design.sh
fn mono_samples(dir: &str) -> Vec<Image> {
    use lucent_ui::icons::{AppIcon, Icon, IconCache};
    let ink = if dir == pack::MONO { Color::WHITE } else { Color::rgb(0x1C, 0x1C, 0x1E) };
    let glyph = |i: Icon| {
        let mut img = Image::new(96, 96);
        IconCache::new().draw(&mut img.canvas(), i, 6, 6, 84, ink);
        img
    };
    let app = |a: AppIcon| {
        let mut img = Image::new(96, 96);
        a.paint(&mut img.canvas(), 3, 3, 90);
        pack::mono(&img, ink)
    };
    vec![glyph(Icon::Folder), app(AppIcon::Browser), app(AppIcon::Terminal), app(AppIcon::Games), app(AppIcon::Settings), glyph(Icon::Music), app(AppIcon::Text), glyph(Icon::Trash)]
}

fn files_bin() -> String {
    std::env::var("LUCENT_FILES").unwrap_or_else(|_| "/bin/lucent-files".into())
}

/// Paket auswählen lassen und übernehmen: (Art, Ordner) je Thema; leer = abgebrochen
fn import(folder: bool) -> Result<Vec<(String, String)>, String> {
    let mut c = Command::new(files_bin());
    c.arg("--waehlen");
    if folder {
        c.args(["ordner", "titel=Ordner mit Symbolen oder Design wählen", "knopf=Hinzufügen"]);
    } else {
        c.args(["oeffnen", "titel=Symbolpaket oder Design wählen", "knopf=Hinzufügen", "filter!=Archive\t*.zip\t*.tar.gz\t*.tgz\t*.tar.xz\t*.txz\t*.tar.zst\t*.tar.bz2\t*.7z\t*.tar"]);
    }
    let o = c.stdin(Stdio::null()).output().map_err(|e| format!("Auswahlfenster: {e}"))?;
    let uri = String::from_utf8_lossy(&o.stdout).split('\0').next().unwrap_or("").trim().to_string();
    if uri.is_empty() {
        return Ok(Vec::new());
    }
    let path = lsys::dbus::from_uri(&uri).ok_or("Das ist keine Datei auf diesem PC")?;
    let o = Command::new(box_bin()).args(["design", "importieren"]).arg(&path).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let got = parse_import(&String::from_utf8_lossy(&o.stdout));
    if !o.status.success() || got.is_empty() {
        let e = String::from_utf8_lossy(&o.stderr);
        return Err(e.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("Das Paket ließ sich nicht übernehmen").trim_start_matches("lucent-box: ").to_string());
    }
    Ok(got)
}

fn parse_import(t: &str) -> Vec<(String, String)> {
    t.lines().filter_map(|l| l.split_once('\t')).filter(|(a, n)| matches!(*a, "symbole" | "gtk") && !n.is_empty()).map(|(a, n)| (a.into(), n.into())).collect()
}

/// Aus mehreren Fassungen eines Pakets die für dunkel und hell heraussuchen
fn best_pair(names: &[&str]) -> (String, String) {
    let has = |n: &str, w: &[&str]| w.iter().any(|x| n.to_lowercase().contains(x));
    let (dark, light) = (["dark", "dunkel", "black", "night"], ["light", "hell", "white", "day"]);
    let first = names.first().copied().unwrap_or("");
    let d = names.iter().find(|n| has(n, &dark)).or_else(|| names.iter().find(|n| !has(n, &light))).copied().unwrap_or(first);
    let l = names.iter().find(|n| has(n, &light)).or_else(|| names.iter().find(|n| !has(n, &dark))).copied().unwrap_or(first);
    (d.into(), if l == d { String::new() } else { l.into() })
}

/// Was installiert ist: Symbolthemen (Ordner, Name, Ort) und GTK-Themen (Ordner, Ort).
/// Ort: system (Arch-Paket), eigen (von Hand), store (hier geladen), import (hier hinzugefügt)
#[derive(Clone, Default)]
pub struct Installed {
    pub icons: Vec<(String, String, String)>,
    pub gtk: Vec<(String, String)>,
    /// Gerade eingestellt, auch von Hand: (GTK, Symbole)
    active: (String, String),
}

/// Standard ausdrücklich gewählt. Ein leerer Schlüssel heißt: hier noch nie etwas gewählt, dann
/// lässt lucent-box von Hand eingestellte Themen in Ruhe.
const STANDARD: &str = "Adwaita";

fn or_standard(s: &str) -> &str {
    if s.is_empty() { STANDARD } else { s }
}

fn parse_list(t: &str) -> Installed {
    let mut v = Installed::default();
    for l in t.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        match f.as_slice() {
            ["symbole", dir, name, wo] => v.icons.push((dir.to_string(), name.to_string(), wo.to_string())),
            ["gtk", dir, _, wo] => v.gtk.push((dir.to_string(), wo.to_string())),
            ["aktiv", "gtk", n] => v.active.0 = n.to_string(),
            ["aktiv", "icon", n] => v.active.1 = n.to_string(),
            _ => {}
        }
    }
    v.icons.sort_by_key(|x| x.1.to_lowercase());
    v.gtk.sort_by_key(|x| x.0.to_lowercase());
    v
}

enum Msg {
    List(Result<Installed, String>),
    Icons(String, Vec<Image>),
    Picture(String, Image),
    Imported(Result<Vec<(String, String)>, String>),
    Dropped(String, Result<(), String>),
    Done,
}

pub struct Designs {
    pub cat: Vec<Entry>,
    /// None = wird gelesen
    pub have: Option<Result<Installed, String>>,
    icons: HashMap<String, Vec<Rc<Image>>>,
    pics: HashMap<String, Rc<Image>>,
    asked: HashSet<String>,
    pending: usize,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

/// Seitenverhältnis der Vorschaubilder im Store
const PIC_W: i32 = 760;
const PIC_H: i32 = 340;

fn cache_dir(dir: &str) -> String {
    format!("{}/.cache/lucent/designs/{dir}", std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into()))
}

/// Beispielsymbole aus dem Zwischenspeicher (1..8.png, fehlende auslassen)
fn read_icons(dir: &str) -> Vec<Image> {
    (1..=8).filter_map(|k| std::fs::read(format!("{}/{k}.png", cache_dir(dir))).ok().and_then(|d| lucent_ui::png::decode(&d))).collect()
}

/// Bild auf das Vorschaumaß bringen: füllend zuschneiden, sehr andere Formen (Logos) ganz zeigen
fn fit(img: &Image) -> Image {
    let want = PIC_W as f32 / PIC_H as f32;
    let have = img.w as f32 / img.h.max(1) as f32;
    let mut out = Image::new(PIC_W, PIC_H);
    if (have / want - 1.0).abs() > 0.6 {
        let s = (PIC_W as f32 / img.w as f32).min(PIC_H as f32 / img.h as f32) * 0.86;
        let (w, h) = ((img.w as f32 * s) as i32, (img.h as f32 * s) as i32);
        out.canvas().draw_image_scaled(img, Rect::new((PIC_W - w) / 2, (PIC_H - h) / 2, w, h), 1.0);
        return out;
    }
    // Bildschirmfotos: oben ausrichten, dort sind Titelleiste und Kopf
    let r = if have > want {
        let w = (img.h as f32 * want) as i32;
        Rect::new((img.w - w) / 2, 0, w, img.h)
    } else {
        Rect::new(0, 0, img.w, (img.w as f32 / want) as i32)
    };
    out.canvas().draw_image_scaled(&img.crop(r), Rect::new(0, 0, PIC_W, PIC_H), 1.0);
    out
}

impl Designs {
    pub fn new() -> Designs {
        let (tx, rx) = channel();
        Designs { cat: catalog(), have: None, icons: HashMap::new(), pics: HashMap::new(), asked: HashSet::new(), pending: 0, tx, rx }
    }

    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    fn spawn(&mut self, f: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        let tx = self.tx.clone();
        self.pending += 1;
        std::thread::spawn(move || {
            f(&tx);
            let _ = tx.send(Msg::Done);
        });
    }

    /// Installierte Themen neu lesen
    pub fn refresh(&mut self) {
        self.spawn(|tx| {
            let o = Command::new(box_bin()).args(["design", "liste"]).stdin(Stdio::null()).output();
            let r = match o {
                Ok(o) if o.status.success() => Ok(parse_list(&String::from_utf8_lossy(&o.stdout))),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().rfind(|l| !l.trim().is_empty()).unwrap_or("geht gerade nicht").trim_start_matches("lucent-box: ").to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(Msg::List(r));
        });
    }

    /// Beispielsymbole eines Themas; beim ersten Mal rechnet lucent-box sie aus dem Thema
    fn want_icons(&mut self, dir: &str) {
        if dir.is_empty() || !self.asked.insert(format!("i:{dir}")) {
            return;
        }
        if built_in(dir) {
            self.icons.insert(dir.into(), mono_samples(dir).into_iter().map(Rc::new).collect());
            return;
        }
        let dir = dir.to_string();
        self.spawn(move |tx| {
            if !std::path::Path::new(&format!("{}/.fertig", cache_dir(&dir))).exists() {
                let _ = Command::new(box_bin()).args(["design", "vorschau", &dir]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
            let _ = tx.send(Msg::Icons(dir.clone(), read_icons(&dir)));
        });
    }

    fn want_picture(&mut self, url: &str) {
        if url.is_empty() || !self.asked.insert(format!("p:{url}")) {
            return;
        }
        let url = url.to_string();
        self.spawn(move |tx| {
            if let Ok(img) = crate::store::fetch(&url).and_then(|d| lucent_ui::photo::read(&d)) {
                let _ = tx.send(Msg::Picture(url, fit(&img)));
            }
        });
    }

    /// Thema neu geladen oder entfernt: Vorschau neu holen
    pub fn forget(&mut self, e: &Entry) {
        for d in &e.dirs {
            self.icons.remove(d);
            self.asked.remove(&format!("i:{d}"));
        }
    }

    fn list(&self) -> Option<&Installed> {
        match &self.have {
            Some(Ok(h)) => Some(h),
            _ => None,
        }
    }

    pub fn has_icons(&self, dir: &str) -> bool {
        built_in(dir) || self.list().is_some_and(|h| h.icons.iter().any(|x| x.0 == dir))
    }

    pub fn has_gtk(&self, dir: &str) -> bool {
        self.list().is_some_and(|h| h.gtk.iter().any(|x| x.0 == dir))
    }

    /// Eintrag samt allem, was er braucht, ist da
    pub fn installed(&self, e: &Entry) -> bool {
        self.installed_depth(e, 0)
    }

    fn installed_depth(&self, e: &Entry, depth: u8) -> bool {
        if self.list().is_none() || depth > 3 {
            return false;
        }
        let own = e.dirs.iter().all(|d| if e.is_design() { self.has_gtk(d) } else { self.has_icons(d) });
        own && e.get("braucht").split(',').filter(|x| !x.is_empty()).all(|id| self.cat.iter().find(|x| x.id == id).is_some_and(|x| self.installed_depth(x, depth + 1)))
    }

    /// Über den Store geladen (nur das lässt sich hier wieder entfernen)
    pub fn removable(&self, e: &Entry) -> bool {
        let Some(h) = self.list() else { return false };
        !e.dirs.is_empty()
            && e.dirs.iter().all(|d| if e.is_design() { h.gtk.iter().any(|x| x.0 == *d && x.1 == "store") } else { h.icons.iter().any(|x| x.0 == *d && x.2 == "store") })
    }

    pub fn entry(&self, id: &str) -> Option<Entry> {
        self.cat.iter().find(|e| e.id == id).cloned()
    }
}

impl App {
    pub fn designs_open(&mut self) {
        self.designs.refresh();
    }

    pub fn poll_designs(&mut self) {
        while let Ok(m) = self.designs.rx.try_recv() {
            self.dirty = true;
            match m {
                Msg::List(r) => self.designs.have = Some(r),
                Msg::Icons(dir, v) => {
                    self.designs.icons.insert(dir, v.into_iter().map(Rc::new).collect());
                }
                Msg::Picture(url, img) => {
                    self.designs.pics.insert(url, Rc::new(img));
                }
                Msg::Imported(Ok(v)) if v.is_empty() => {}
                Msg::Imported(Ok(v)) => {
                    // Gleich anwenden: Dafür hat man es ausgesucht
                    let of = |art: &str| v.iter().filter(|x| x.0 == art).map(|x| x.1.as_str()).collect::<Vec<_>>();
                    let (icons, gtk) = (of("symbole"), of("gtk"));
                    for (_, n) in &v {
                        self.designs.icons.remove(n);
                        self.designs.asked.remove(&format!("i:{n}"));
                    }
                    let ((id, il), (gd, gl)) = (best_pair(&icons), best_pair(&gtk));
                    let mut kv = vec![("appearance.design", "")];
                    if !icons.is_empty() {
                        kv.extend([("appearance.icons", id.as_str()), ("appearance.icons.light", il.as_str())]);
                    }
                    if !gtk.is_empty() {
                        kv.extend([("appearance.gtk", gd.as_str()), ("appearance.gtk.light", gl.as_str())]);
                    }
                    self.set_all(&kv);
                    let what = v.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", ");
                    self.msg = Some((format!("{what} hinzugefügt und aktiv"), true));
                    self.designs.refresh();
                }
                Msg::Imported(Err(e)) => self.msg = Some((e, false)),
                Msg::Dropped(name, Ok(())) => {
                    let mut kv = Vec::new();
                    for k in ["appearance.gtk", "appearance.gtk.light", "appearance.icons", "appearance.icons.light"] {
                        if self.settings.get(k) == name {
                            kv.push((k, if k.ends_with(".light") { "" } else { STANDARD }));
                        }
                    }
                    if !kv.is_empty() {
                        self.set_all(&kv);
                    }
                    self.msg = Some((format!("{name} liegt jetzt im Papierkorb"), true));
                    self.designs.refresh();
                }
                Msg::Dropped(_, Err(e)) => self.msg = Some((e, false)),
                Msg::Done => self.designs.pending = self.designs.pending.saturating_sub(1),
            }
        }
    }

    /// Mehrere Einstellungen auf einmal: Die Shell soll nur einmal umschalten
    fn set_all(&mut self, kv: &[(&str, &str)]) {
        for (k, v) in kv {
            self.settings.set(k, v);
        }
        if let Err(e) = self.settings.save() {
            eprintln!("lucent-settings: speichern fehlgeschlagen: {e}");
        }
        self.pal = Palette::from_settings(&self.settings);
        self.dirty = true;
    }

    fn light(&self) -> bool {
        self.settings.get("appearance.scheme") == "light"
    }

    /// Gerade wirksames Thema (Symbole oder GTK) nach hell/dunkel; "" = Standard
    fn current(&self, key: &str) -> String {
        let l = self.settings.get(&format!("{key}.light")).to_string();
        let mut v = if self.light() && !l.is_empty() { l } else { self.settings.get(key).to_string() };
        if v.is_empty() {
            // Hier nie gewählt: zeigen, was im System eingestellt ist
            if let Some(h) = self.designs.list() {
                v = if key == "appearance.gtk" { h.active.0.clone() } else { h.active.1.clone() };
            }
        }
        if v == STANDARD { String::new() } else { v }
    }

    fn design_active(&self, e: &Entry) -> bool {
        let d = self.settings.get("appearance.design");
        if e.id == "standard" {
            return d.is_empty() && self.current("appearance.gtk").is_empty() && self.current("appearance.icons").is_empty();
        }
        d == e.id
    }

    pub fn design_action(&mut self, a: Action) {
        match a {
            Action::DesignUse(id) => {
                let Some(e) = self.designs.entry(&id) else { return };
                if !e.is_design() {
                    let (d, l) = e.icon_pair();
                    self.set_all(&[("appearance.icons", &d), ("appearance.icons.light", &l), ("appearance.design", "")]);
                    return;
                }
                let (dark, light) = (e.get("dunkel"), e.get("hell"));
                // Gibt es das Design nur dunkel oder nur hell, wechselt das Erscheinungsbild mit
                let scheme = match (dark.is_empty(), light.is_empty()) {
                    (false, true) => "dark",
                    (true, false) => "light",
                    _ if self.light() => "light",
                    _ => "dark",
                };
                let (id_v, accent) = (if id == "standard" { "" } else { id.as_str() }, e.get("akzent"));
                let (icons, icons_l) = e.icon_pair();
                let gtk = if dark.is_empty() { light } else { dark };
                let gtk_l = if dark.is_empty() || light.is_empty() { "" } else { light };
                let mut kv = vec![
                    ("appearance.design", id_v),
                    ("appearance.gtk", or_standard(gtk)),
                    ("appearance.gtk.light", gtk_l),
                    ("appearance.icons", or_standard(&icons)),
                    ("appearance.icons.light", if icons_l == icons { "" } else { icons_l.as_str() }),
                    ("appearance.scheme", scheme),
                ];
                if !accent.is_empty() {
                    kv.push(("appearance.accent", accent));
                }
                self.set_all(&kv);
            }
            Action::PackAdd(folder) => self.designs.spawn(move |tx| {
                let _ = tx.send(Msg::Imported(import(folder)));
            }),
            Action::PackDrop(art, name) => self.designs.spawn(move |tx| {
                let o = Command::new(box_bin()).args(["design", "weglegen", &art, &name]).stdin(Stdio::null()).output();
                let r = match o {
                    Ok(o) if o.status.success() => Ok(()),
                    Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("lucent-box: ").to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(Msg::Dropped(name, r));
            }),
            Action::IconsUse(dir) if built_in(&dir) => self.set_all(&[("appearance.icons", pack::MONO), ("appearance.icons.light", pack::MONO_DARK), ("appearance.design", "")]),
            Action::IconsUse(dir) => self.set_all(&[("appearance.icons", or_standard(&dir)), ("appearance.icons.light", ""), ("appearance.design", "")]),
            Action::GtkUse(dir) => self.set_all(&[("appearance.gtk", or_standard(&dir)), ("appearance.gtk.light", ""), ("appearance.design", "")]),
            Action::DesignStore(icons) => {
                let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "/bin/lucent-settings".into());
                let _ = Command::new(me).args(["store", if icons { "symbole" } else { "designs" }]).stdin(Stdio::null()).spawn();
            }
            _ => {}
        }
    }

    /// Entfernt: lag das Thema gerade an, zurück zum Standard
    pub fn design_removed(&mut self, id: &str) {
        let Some(e) = self.designs.entry(id) else { return };
        self.designs.forget(&e);
        let mut kv: Vec<(&str, &str)> = Vec::new();
        for k in ["appearance.gtk", "appearance.gtk.light", "appearance.icons", "appearance.icons.light"] {
            if e.dirs.iter().any(|d| d == self.settings.get(k)) {
                kv.push((k, if k.ends_with(".light") { "" } else { STANDARD }));
            }
        }
        if self.settings.get("appearance.design") == id {
            kv.push(("appearance.design", ""));
        }
        if !kv.is_empty() {
            self.set_all(&kv);
        }
        self.designs.refresh();
    }

    // ------------------------------------------------------------ Zeichnen

    /// Bis zu `n` Beispielsymbole eines Themas in einer Reihe; gibt false, wenn noch keine da sind
    fn sample_icons(&mut self, cv: &mut Sc, dir: &str, x: f32, y: f32, s: f32, gap: f32, per_row: usize, n: usize) -> bool {
        self.designs.want_icons(dir);
        let Some(v) = self.designs.icons.get(dir).cloned() else { return false };
        for (i, img) in v.iter().take(n).enumerate() {
            let (cx, cy) = (x + (i % per_row) as f32 * (s + gap), y + (i / per_row) as f32 * (s + gap));
            cv.draw_image_scaled(img, Rect::new(cx.round() as i32, cy.round() as i32, s as i32, s as i32), 1.0);
        }
        !v.is_empty()
    }

    /// Kleines Fenster in den Farben eines Designs, mit seinen Symbolen
    fn design_mini(&mut self, cv: &mut Sc, e: &Entry, x: f32, y: f32, w: f32, h: f32) {
        let [bg, card, accent] = e.colors();
        cv.fill_rrect_f(x, y, w, h, 12.0, &Paint::VGradient(vec![(0.0, bg.mix(Color::WHITE, 0.06)), (1.0, bg)]), true);
        let (wx, wy, ww, wh) = (x + 10.0, y + 10.0, w - 20.0, h - 20.0);
        cv.fill_rrect_f(wx, wy, ww, wh, 8.0, &Paint::Solid(card), true);
        for i in 0..3 {
            cv.fill_rrect_f(wx + 8.0 + i as f32 * 9.0, wy + 7.0, 5.0, 5.0, 2.5, &Paint::Solid(Color::WHITE.with_alpha(0.25)), true);
        }
        cv.fill_rrect_f(wx + 8.0, wy + wh - 16.0, (ww * 0.3).min(46.0), 9.0, 4.5, &Paint::Solid(accent), true);
        let icons = if self.light() { e.icon_pair().1 } else { e.icon_pair().0 };
        let s = ((wh - 44.0).min((ww - 16.0) / 3.0 - 6.0)).clamp(12.0, 30.0);
        let shown = !icons.is_empty() && self.designs.has_icons(&icons) && self.sample_icons(cv, &icons, wx + (ww - 3.0 * s - 12.0) / 2.0, wy + 18.0 + (wh - 44.0 - s) / 2.0, s, 6.0, 3, 3);
        if !shown {
            cv.fill_rrect_f(wx + 8.0, wy + 20.0, ww * 0.45, 5.0, 2.5, &Paint::Solid(Color::WHITE.with_alpha(0.22)), true);
            cv.fill_rrect_f(wx + 8.0, wy + 29.0, ww * 0.3, 5.0, 2.5, &Paint::Solid(Color::WHITE.with_alpha(0.14)), true);
        }
    }

    /// Rahmen und Haken für das Gewählte, Hover-Rand sonst
    fn pick_frame(&mut self, cv: &mut Sc, r: Rect, on: bool, i: usize, pal: &Palette) {
        let g = self.glow(&format!("d{i}"), self.hover == Some(Hit::Act(i)));
        if on {
            cv.stroke_rrect(r, 14.0, 2.0, &Paint::Solid(pal.accent), true);
            let (cx, cy) = (r.x as f32 + r.w as f32 - 16.0, r.y as f32 + 16.0);
            cv.fill_rrect_f(cx - 10.0, cy - 10.0, 20.0, 20.0, 10.0, &Paint::Solid(pal.accent), true);
            self.store_icon(cv, lucent_ui::icons::Icon::Check, cx - 7.0, cy - 7.0, 14.0, Color::WHITE);
        } else if g > 0.0 {
            cv.stroke_rrect(r, 14.0, 1.5, &Paint::Solid(pal.accent.with_alpha(0.55 * g)), true);
        }
    }

    /// Seite „Designs“ der Einstellungen
    pub fn draw_designs(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, pal: &Palette) -> f32 {
        let section = |app: &Self, cv: &mut Sc, y: f32, t: &str| app.text(cv, x0 + 4.0, y + 24.0, t, 13.0, pal.text_dim, true);
        let hint = "Gilt für Leiste, Dateien und alle Apps: Arch, AUR und Flatpak. Offene fremde Apps übernehmen es nach dem nächsten Start.";
        for l in self.wrap(hint, 12.0, cw - 8.0) {
            self.text(cv, x0 + 4.0, y + 12.0, &l, 12.0, pal.text_dim, false);
            y += 17.0;
        }
        y += 4.0;
        let failed = match &self.designs.have {
            None => {
                self.text(cv, x0 + 4.0, y + 24.0, "Wird gelesen …", 13.0, pal.text_dim, false);
                return y + 40.0;
            }
            Some(Err(e)) => Some(e.clone()),
            Some(Ok(_)) => None,
        };
        if let Some(e) = failed {
            cv.fill_rrect_f(x0, y + 6.0, cw, 56.0, 12.0, &Paint::Solid(pal.card), true);
            self.text(cv, x0 + 16.0, y + 29.0, "Designs sind gerade nicht verfügbar", 13.5, pal.text, true);
            let e = self.cut(&e, 11.5, cw - 32.0, false);
            self.text(cv, x0 + 16.0, y + 47.0, &e, 11.5, pal.text_dim, false);
            return y + 72.0;
        }
        let gap = 12.0;
        let cols = ((cw + gap) / (150.0 + gap)).floor().max(1.0);
        let w = (cw - gap * (cols - 1.0)) / cols;

        // Globale Designs: nur, was installiert ist
        section(self, cv, y, "Globales Design");
        y += 36.0;
        let list: Vec<Entry> = self.designs.cat.iter().filter(|e| e.is_design() && (e.id == "standard" || self.designs.installed(e))).cloned().collect();
        let h = 128.0;
        for (n, e) in list.iter().enumerate() {
            let (cx, cy) = (x0 + (n % cols as usize) as f32 * (w + gap), y + (n / cols as usize) as f32 * (h + gap));
            let r = Rect::new(cx.round() as i32, cy.round() as i32, w as i32, h as i32);
            cv.fill_rrect(r, 14.0, &Paint::Solid(pal.card), true);
            self.design_mini(cv, e, cx + 8.0, cy + 8.0, w - 16.0, 84.0);
            let name = self.cut(&e.name, 13.0, w - 20.0, true);
            self.text(cv, cx + 10.0, cy + 113.0, &name, 13.0, pal.text, true);
            let i = self.add_action(Action::DesignUse(e.id.clone()));
            let on = self.design_active(e);
            self.pick_frame(cv, r, on, i, pal);
            self.hits.push((r, Hit::Act(i)));
        }
        y += list.len().div_ceil(cols as usize) as f32 * (h + gap) + 6.0;

        // Symbole: Standard (Adwaita) und alle installierten
        section(self, cv, y, "Symbole");
        y += 36.0;
        let mono = if self.light() { pack::MONO_DARK } else { pack::MONO };
        let mut themes: Vec<(String, String)> = vec![(String::new(), "Standard".into()), (mono.into(), "VitreOS Mono".into())];
        if let Some(h) = self.designs.list() {
            themes.extend(h.icons.iter().filter(|x| x.0 != "Adwaita" && !built_in(&x.0)).map(|x| (x.0.clone(), x.1.clone())));
        }
        let cur = self.current("appearance.icons");
        let h = 112.0;
        for (n, (dir, name)) in themes.iter().enumerate() {
            let (cx, cy) = (x0 + (n % cols as usize) as f32 * (w + gap), y + (n / cols as usize) as f32 * (h + gap));
            let r = Rect::new(cx.round() as i32, cy.round() as i32, w as i32, h as i32);
            cv.fill_rrect(r, 14.0, &Paint::Solid(pal.card), true);
            let s = ((w - 20.0 - 3.0 * 6.0) / 4.0).min(28.0);
            let sx = cx + (w - (4.0 * s + 3.0 * 6.0)) / 2.0;
            let shown = self.sample_icons(cv, if dir.is_empty() { "Adwaita" } else { dir }, sx, cy + 14.0, s, 6.0, 4, 8);
            if !shown {
                // Rechnet noch: sanft atmende Plätze
                let a = 0.5 + 0.25 * (lucent_ui::time::ticks() as f32 / 420.0).sin();
                for k in 0..8 {
                    cv.fill_rrect_f(sx + (k % 4) as f32 * (s + 6.0), cy + 14.0 + (k / 4) as f32 * (s + 6.0), s, s, s * 0.25, &Paint::Solid(pal.hover.mul_alpha(a)), true);
                }
                self.dirty |= self.designs.busy();
            }
            let label = self.cut(name, 13.0, w - 20.0, true);
            self.text(cv, cx + 10.0, cy + h - 14.0, &label, 13.0, pal.text, true);
            let i = self.add_action(Action::IconsUse(dir.clone()));
            self.pick_frame(cv, r, cur == *dir, i, pal);
            self.hits.push((r, Hit::Act(i)));
        }
        y += themes.len().div_ceil(cols as usize) as f32 * (h + gap) + 6.0;

        // GTK-Thema einzeln (ältere Apps, Flatpak); das globale Design setzt es mit
        section(self, cv, y, "Fensterstil für Apps");
        y += 36.0;
        let mut rows: Vec<String> = vec![String::new()];
        if let Some(h) = self.designs.list() {
            rows.extend(h.gtk.iter().map(|x| x.0.clone()));
        }
        let cur = self.current("appearance.gtk");
        cv.fill_rrect_f(x0, y, cw, rows.len() as f32 * 44.0, 12.0, &Paint::Solid(pal.card), true);
        for (n, dir) in rows.iter().enumerate() {
            let ry = y + n as f32 * 44.0;
            if n > 0 {
                cv.fill_rect(Rect::new((x0 + 14.0) as i32, ry as i32, (cw - 28.0) as i32, 1), pal.line);
            }
            let label = if dir.is_empty() { "Standard (Adwaita)".to_string() } else { dir.clone() };
            let label = self.cut(&label, 13.5, cw - 140.0, false);
            self.text(cv, x0 + 16.0, ry + 27.0, &label, 13.5, pal.text, false);
            if cur == *dir {
                self.text(cv, x0 + cw - 16.0 - self.measure("✓ aktiv", 13.0, false), ry + 27.0, "✓ aktiv", 13.0, pal.text_dim, false);
            } else {
                self.pill(cv, x0 + cw - 12.0, ry + 22.0, "Wählen", Some(Action::GtkUse(dir.clone())), false, pal);
            }
        }
        y += rows.len() as f32 * 44.0 + 18.0;

        // Eigene Pakete: Archiv, Themenordner oder einfach ein Ordner mit Bildern
        section(self, cv, y, "Eigene Pakete");
        y += 36.0;
        let mut own: Vec<(&'static str, String)> = Vec::new();
        if let Some(h) = self.designs.list() {
            own.extend(h.icons.iter().filter(|x| x.2 == "import").map(|x| ("symbole", x.0.clone())));
            own.extend(h.gtk.iter().filter(|x| x.1 == "import").map(|x| ("gtk", x.0.clone())));
        }
        cv.fill_rrect_f(x0, y, cw, 62.0 + own.len() as f32 * 44.0, 12.0, &Paint::Solid(pal.card), true);
        self.text(cv, x0 + 16.0, y + 26.0, "Symbole oder Design hinzufügen", 13.5, pal.text, true);
        let free = self.pill(cv, x0 + cw - 12.0, y + 31.0, "Archiv …", (!self.designs.busy()).then_some(Action::PackAdd(false)), true, pal);
        let free = free + 8.0 + self.pill(cv, x0 + cw - 20.0 - free, y + 31.0, "Ordner …", (!self.designs.busy()).then_some(Action::PackAdd(true)), false, pal);
        let sub = self.cut("Fertiges Thema oder ein Ordner mit Bildern wie steam.png und folder.svg", 11.5, cw - 48.0 - free, false);
        self.text(cv, x0 + 16.0, y + 44.0, &sub, 11.5, pal.text_dim, false);
        y += 62.0;
        for (art, name) in own {
            cv.fill_rect(Rect::new((x0 + 14.0) as i32, y as i32, (cw - 28.0) as i32, 1), pal.line);
            let label = self.cut(&name, 13.5, cw - 220.0, false);
            let lw = self.text(cv, x0 + 16.0, y + 27.0, &label, 13.5, pal.text, false);
            self.text(cv, x0 + 24.0 + lw, y + 27.0, if art == "gtk" { "Fensterstil" } else { "Symbole" }, 11.5, pal.text_dim, false);
            self.pill(cv, x0 + cw - 12.0, y + 22.0, "Entfernen", Some(Action::PackDrop(art.into(), name)), false, pal);
            y += 44.0;
        }
        y += 18.0;

        // Mehr laden
        cv.fill_rrect_f(x0, y, cw, 58.0, 12.0, &Paint::Solid(pal.card), true);
        self.text(cv, x0 + 16.0, y + 24.0, "Mehr Designs und Symbole", 13.5, pal.text, true);
        self.text(cv, x0 + 16.0, y + 42.0, "Papirus, Suru++, Nordic, Dracula …", 11.5, pal.text_dim, false);
        self.pill(cv, x0 + cw - 12.0, y + 29.0, "Im Store", Some(Action::DesignStore(false)), true, pal);
        y + 76.0
    }

    /// Store-Seiten „Symbole“ (icons) und „Designs“
    pub fn draw_design_store(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, icons: bool, pal: &Palette) -> f32 {
        self.text(cv, x0 + 2.0, y + 32.0, if icons { "Symbole" } else { "Designs" }, 25.0, pal.text, true);
        y += 44.0;
        let sub = if icons { "Symbolthemen für alle Apps – Arch, AUR und Flatpak. Wählen kannst du sie auch in den Einstellungen unter „Designs“." } else { "Fensterstil, Symbole und Akzentfarbe in einem – für alle Apps, auch Flatpak." };
        for l in self.wrap(sub, 13.0, cw - 8.0) {
            self.text(cv, x0 + 2.0, y + 14.0, &l, 13.0, pal.text_dim, false);
            y += 19.0;
        }
        y += 10.0;
        y = self.store_notes(cv, x0, cw, y, pal);
        let list: Vec<Entry> = self.designs.cat.iter().filter(|e| (e.art == "symbole") == icons && e.id != "standard").cloned().collect();
        let gap = 14.0;
        let cols = ((cw + gap) / (320.0 + gap)).floor().max(1.0);
        let w = (cw - gap * (cols - 1.0)) / cols;
        let ph = (w - 16.0) * PIC_H as f32 / PIC_W as f32;
        let h = ph + 128.0;
        let ready = matches!(self.store.state, Some((true, _))) && matches!(self.designs.have, Some(Ok(_)));
        for (n, e) in list.iter().enumerate() {
            let (cx, cy) = (x0 + (n % cols as usize) as f32 * (w + gap), y + (n / cols as usize) as f32 * (h + gap));
            if cy + h < -200.0 || cy > self.store_h(cv) + 200.0 {
                continue;
            }
            let r = Rect::new(cx.round() as i32, cy.round() as i32, w as i32, h as i32);
            cv.fill_rrect(r, 16.0, &Paint::Solid(pal.card), true);
            // Vorschau: eigene Symbole, sobald installiert; sonst das Bild der Macher
            let (px, py, pw) = (cx + 8.0, cy + 8.0, w - 16.0);
            let (dark, _) = e.icon_pair();
            let installed = self.designs.installed(e);
            if icons && installed {
                cv.fill_rrect_f(px, py, pw, ph, 11.0, &Paint::Solid(pal.hover), true);
                let s = ((ph - 36.0) / 2.0).min(48.0);
                let sx = px + (pw - (4.0 * s + 3.0 * 14.0)) / 2.0;
                self.sample_icons(cv, &dark, sx, py + (ph - 2.0 * s - 14.0) / 2.0, s, 14.0, 4, 8);
            } else if let Some(img) = (!e.preview.is_empty()).then(|| self.designs.pics.get(&e.preview).cloned()).flatten() {
                cv.fill_rrect_f(px, py, pw, ph, 11.0, &Paint::Solid(Color::hex("#101014").unwrap_or(Color::BLACK)), true);
                cv.draw_image_scaled(&img, Rect::new(px.round() as i32, py.round() as i32, pw as i32, ph as i32), 1.0);
            } else {
                self.designs.want_picture(&e.preview);
                if e.is_design() {
                    self.design_mini(cv, e, px, py, pw, ph);
                } else {
                    cv.fill_rrect_f(px, py, pw, ph, 11.0, &Paint::Solid(pal.hover), true);
                }
            }
            let ty = py + ph;
            let name = self.cut(&e.name, 15.0, w - 24.0, true);
            self.text(cv, cx + 12.0, ty + 26.0, &name, 15.0, pal.text, true);
            let by = self.cut(&format!("von {}", e.by), 11.5, w - 24.0, false);
            self.text(cv, cx + 12.0, ty + 43.0, &by, 11.5, pal.text_dim, false);
            for (k, l) in self.wrap(&e.text, 12.0, w - 24.0).iter().take(2).enumerate() {
                self.text(cv, cx + 12.0, ty + 64.0 + k as f32 * 17.0, l, 12.0, pal.text_dim, false);
            }
            // Knöpfe
            let mine = matches!(self.job.as_ref().map(|j| &j.action), Some(Action::DesignInstall(i) | Action::DesignRemove(i)) if *i == e.id);
            let active = if e.is_design() { self.design_active(e) } else { e.dirs.contains(&self.current("appearance.icons")) };
            let by = ty + 106.0;
            let (label, act, strong) = if mine {
                ("Läuft …", None, false)
            } else if installed && active {
                ("Aktiv", None, false)
            } else if installed {
                ("Verwenden", Some(Action::DesignUse(e.id.clone())), true)
            } else {
                ("Laden", (ready && self.job.is_none()).then(|| Action::DesignInstall(e.id.clone())), false)
            };
            let bw = self.pill(cv, cx + w - 12.0, by, label, act, strong, pal);
            if installed && !mine && self.designs.removable(e) {
                let act = self.job.is_none().then(|| Action::DesignRemove(e.id.clone()));
                self.pill(cv, cx + w - 20.0 - bw, by, "Entfernen", act, false, pal);
            }
        }
        y + list.len().div_ceil(cols as usize) as f32 * (h + gap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn katalog_lesen() {
        let c = catalog();
        let p = c.iter().find(|e| e.id == "papirus").unwrap();
        assert_eq!(p.icon_pair(), ("Papirus-Dark".to_string(), "Papirus".to_string()));
        let s = c.iter().find(|e| e.id == "suru-aspromauros").unwrap();
        assert_eq!(s.icon_pair().0, "Suru++-Asprómauros");
        let o = c.iter().find(|e| e.id == "orchis").unwrap();
        assert_eq!((o.get("dunkel"), o.get("hell")), ("Orchis-Dark", "Orchis-Light"));
    }

    #[test]
    fn liste_und_installiert() {
        let mut d = Designs::new();
        d.have = Some(Ok(parse_list("symbole\tPapirus\tPapirus\tsystem\nsymbole\tPapirus-Dark\tPapirus-Dark\tsystem\nsymbole\tPapirus-Light\tPapirus-Light\tsystem\ngtk\tNordic\tNordic\tstore\nmüll\n")));
        let get = |id: &str| d.entry(id).unwrap();
        assert!(d.installed(&get("papirus")) && !d.removable(&get("papirus")));
        assert!(d.installed(&get("nordic")) && d.removable(&get("nordic")));
        // Schwarzweiß braucht adw-gtk3 und Suru++
        assert!(!d.installed(&get("schwarzweiss")) && !d.installed(&get("dracula")));
    }

    #[test]
    fn eigenes_paket() {
        assert_eq!(parse_import("symbole\tMein-Paket\ngtk\tStil\nmüll\tx\n").len(), 2);
        assert_eq!(best_pair(&["Tela", "Tela-dark", "Tela-light"]), ("Tela-dark".into(), "Tela-light".into()));
        assert_eq!(best_pair(&["Steine"]), ("Steine".into(), String::new()));
        // Das eigene Paket gibt es immer, auch ohne Arch-Container
        let mut d = Designs::new();
        assert!(d.has_icons(pack::MONO));
        d.want_icons(pack::MONO);
        assert_eq!(d.icons[pack::MONO].len(), 8);
        let e = d.entry("vitreos-mono").unwrap();
        assert_eq!(e.icon_pair(), (pack::MONO.to_string(), pack::MONO_DARK.to_string()));
    }

    /// Schreibt settings.conf: nur mit leerem HOME laufen lassen (wie alle Tests hier)
    #[test]
    fn design_verwenden() {
        let mut a = App::new("");
        a.set_all(&[("appearance.scheme", "dark")]);
        a.design_action(Action::DesignUse("orchis".into()));
        let g = |a: &App, k: &str| a.settings.get(k).to_string();
        assert_eq!((g(&a, "appearance.gtk"), g(&a, "appearance.gtk.light")), ("Orchis-Dark".into(), "Orchis-Light".into()));
        assert_eq!((g(&a, "appearance.icons"), g(&a, "appearance.icons.light")), ("Papirus-Dark".into(), "Papirus".into()));
        assert_eq!(g(&a, "appearance.design"), "orchis");
        // Nur dunkel: schaltet auf dunkel, Akzent kommt mit
        a.set_all(&[("appearance.scheme", "light")]);
        a.design_action(Action::DesignUse("dracula".into()));
        assert_eq!((g(&a, "appearance.scheme"), g(&a, "appearance.accent"), g(&a, "appearance.gtk.light")), ("dark".into(), "#BF5AF2".into(), String::new()));
        let d = a.designs.entry("dracula").unwrap();
        assert!(a.design_active(&d));
        // Eigene Symbole: Mischung, kein Design mehr aktiv
        a.design_action(Action::IconsUse("Suru++-Asprómauros".into()));
        assert!(!a.design_active(&d) && g(&a, "appearance.design").is_empty());
        assert_eq!(a.current("appearance.icons"), "Suru++-Asprómauros");
        // Zurück zum Grunddesign
        a.design_action(Action::DesignUse("standard".into()));
        assert_eq!((g(&a, "appearance.gtk"), g(&a, "appearance.icons")), ("Adwaita".into(), "Adwaita".into()));
        let std = a.designs.entry("standard").unwrap();
        assert!(a.design_active(&std));
        // Nie etwas gewählt, aber Papirus von Hand eingestellt: so auch anzeigen
        a.set_all(&[("appearance.gtk", ""), ("appearance.icons", "")]);
        a.designs.have = Some(Ok(parse_list("aktiv\tgtk\tAdwaita\naktiv\ticon\tPapirus-Dark\n")));
        assert!(!a.design_active(&std) && a.current("appearance.icons") == "Papirus-Dark");
    }
}
