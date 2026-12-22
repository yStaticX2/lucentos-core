//! Bilder: Fotos ansehen. Blättert durch den Ordner, vergrößert unter dem Zeiger, dreht.

use crate::kit::{home, rect, App, Ui, F};
use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Image, Rect};
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use lucent_ui::photo;
use lucent_ui::time::ticks;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

const PREV: u32 = 1;
const NEXT: u32 = 2;
const MINUS: u32 = 3;
const FULL: u32 = 4;
const PLUS: u32 = 5;
const FIT: u32 = 6;
const TURN: u32 = 7;
const SHOW: u32 = 8;
const STAGE: u32 = 9;
/// Bewegung beim Blättern
const SLIDE: u32 = 20;

const BAR: f32 = 46.0;
/// Größer als so viele Bildschirmpunkte je Bildpunkt wird nicht vergrößert
const MOST: f32 = 16.0;
/// Nachbarn nur vorab laden, wenn die Datei nicht riesig ist
const AHEAD: u64 = 12 << 20;

struct Pic {
    path: PathBuf,
    size: u64,
    /// Volle Größe zuerst, dann jeweils halbiert
    img: Result<Vec<Image>, String>,
}

pub struct Pictures {
    list: Vec<PathBuf>,
    at: usize,
    /// Das gezeigte Bild und seine Nachbarn
    cache: Vec<Pic>,
    loading: Vec<PathBuf>,
    tx: Sender<Pic>,
    rx: Receiver<Pic>,
    /// Zuletzt gezeichnetes Bild: wechselt es, gleitet das neue herein
    shown: Option<PathBuf>,
    way: f32,
    /// Ganzes Bild im Fenster
    fit: bool,
    /// Logische Pixel je Bildpunkt; Verschiebung der Bildmitte gegen die Fenstermitte
    z: Anim,
    x: Anim,
    y: Anim,
    stage: Rect,
    drag: Option<(f32, f32, f32, f32)>,
    clicked: u64,
    since: u64,
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn human(b: u64) -> String {
    let s = if b >= 1_000_000 { format!("{:.1} MB", b as f64 / 1e6) } else { format!("{} KB", b.div_ceil(1000)) };
    s.replace('.', ",")
}

fn pictures(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !name(p).starts_with('.') && photo::readable(p) && p.is_file()).collect();
    v.sort_by_key(|p| name(p).to_lowercase());
    v
}

impl Pictures {
    /// Ohne Datei: das neueste Bild aus „Bilder“
    pub fn new(file: Option<PathBuf>) -> Pictures {
        let file = file.map(|p| std::fs::canonicalize(&p).unwrap_or(p));
        let dir = file.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| home().join("Bilder"));
        let mut list = pictures(&dir);
        let at = match &file {
            Some(f) => list.iter().position(|p| p == f).unwrap_or_else(|| {
                list.insert(0, f.clone());
                0
            }),
            None => list.iter().enumerate().max_by_key(|(_, p)| std::fs::metadata(p).and_then(|m| m.modified()).ok()).map_or(0, |x| x.0),
        };
        let (tx, rx) = channel();
        let zero = Anim::fixed(0.0);
        let mut v = Pictures { list, at, cache: Vec::new(), loading: Vec::new(), tx, rx, shown: None, way: 0.0, fit: true, z: zero, x: zero, y: zero, stage: rect(0.0, 0.0, 0.0, 0.0), drag: None, clicked: 0, since: ticks() };
        v.load();
        v
    }

    fn pic(&self) -> Option<&Pic> {
        let p = self.list.get(self.at)?;
        self.cache.iter().find(|c| &c.path == p)
    }

    /// Größe des Bildes in Bildpunkten
    fn dim(&self) -> Option<(f32, f32)> {
        self.pic()?.img.as_ref().ok().map(|l| (l[0].w as f32, l[0].h as f32))
    }

    /// Das gezeigte Bild zuerst laden, dann die Nachbarn; alles andere vergessen
    fn load(&mut self) {
        let n = self.list.len();
        if n == 0 {
            return;
        }
        let near = [self.at, (self.at + 1) % n, (self.at + n - 1) % n].map(|i| self.list[i].clone());
        self.cache.retain(|c| near.contains(&c.path));
        for (i, p) in near.iter().enumerate() {
            if self.cache.iter().any(|c| &c.path == p) || self.loading.contains(p) {
                continue;
            }
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            // Nachbarn erst, wenn das gezeigte Bild da ist
            if i > 0 && (size > AHEAD || self.pic().is_none()) {
                continue;
            }
            self.loading.push(p.clone());
            let (tx, path) = (self.tx.clone(), p.clone());
            std::thread::spawn(move || {
                let img = photo::open(&path).map(photo::levels);
                let _ = tx.send(Pic { path, size, img });
            });
        }
    }

    fn step(&mut self, ui: &mut Ui, to: usize, way: f32) {
        if to >= self.list.len() || to == self.at {
            return;
        }
        self.at = to;
        self.way = way;
        self.fit = true;
        self.drag = None;
        self.since = ticks();
        ui.dirty = true;
        self.load();
    }

    fn turn_page(&mut self, ui: &mut Ui, way: i32) {
        let n = self.list.len() as i32;
        if n > 1 {
            self.step(ui, (self.at as i32 + way).rem_euclid(n) as usize, way as f32);
        }
    }

    /// Kleinster Maßstab: ganz zu sehen, kleine Bilder aber nicht aufgeblasen
    fn fitting(&self, k: f32) -> f32 {
        let Some((w, h)) = self.dim() else { return 1.0 };
        ((self.stage.w as f32 - 32.0) / w).min((self.stage.h as f32 - 32.0) / h).min(1.0 / k).max(0.001)
    }

    /// So weit darf die Mitte wandern, ohne dass am Rand Leere entsteht
    fn room(&self, z: f32) -> (f32, f32) {
        let (w, h) = self.dim().unwrap_or((0.0, 0.0));
        (((w * z - self.stage.w as f32) / 2.0).max(0.0), ((h * z - self.stage.h as f32) / 2.0).max(0.0))
    }

    /// Auf Maßstab `z`; der Punkt unter `at` bleibt stehen
    fn zoom(&mut self, ui: &mut Ui, z: f32, at: (f32, f32)) {
        let small = self.fitting(ui.k);
        let z1 = z.clamp(small, (MOST / ui.k).max(small));
        self.fit = z1 <= small * 1.001;
        let (cx, cy) = (at.0 - self.stage.x as f32 - self.stage.w as f32 / 2.0, at.1 - self.stage.y as f32 - self.stage.h as f32 / 2.0);
        let q = z1 / self.z.to.max(0.0001);
        let (rx, ry) = self.room(z1);
        let (x, y) = ((cx - (cx - self.x.to) * q).clamp(-rx, rx), (cy - (cy - self.y.to) * q).clamp(-ry, ry));
        let (now, ms) = (ticks(), ui.ms(300));
        self.z.go(z1, now, ms, anim::FLUID);
        self.x.go(x, now, ms, anim::FLUID);
        self.y.go(y, now, ms, anim::FLUID);
        ui.dirty = true;
    }

    fn middle(&self) -> (f32, f32) {
        (self.stage.x as f32 + self.stage.w as f32 / 2.0, self.stage.y as f32 + self.stage.h as f32 / 2.0)
    }

    fn rotate(&mut self, ui: &mut Ui) {
        let Some(p) = self.list.get(self.at).cloned() else { return };
        if let Some(Pic { img: Ok(l), .. }) = self.cache.iter_mut().find(|c| c.path == p) {
            *l = l.iter().map(photo::turn).collect();
            self.fit = true;
            let z = self.fitting(ui.k);
            // Kurz kleiner und zurück: die Drehung ist als Bewegung zu sehen
            let now = ticks();
            self.z = Anim::new(z * 0.86, z, 0.0, now, ui.ms(420), anim::SPRING);
            (self.x, self.y) = (Anim::fixed(0.0), Anim::fixed(0.0));
            ui.dirty = true;
        }
    }
}

impl App for Pictures {
    fn title(&self) -> String {
        self.list.get(self.at).map_or("Bilder".into(), |p| name(p))
    }

    fn timeout(&self) -> i32 {
        if self.loading.is_empty() { -1 } else { 30 }
    }

    fn tick(&mut self, ui: &mut Ui) {
        let mut any = false;
        while let Ok(p) = self.rx.try_recv() {
            self.loading.retain(|l| *l != p.path);
            self.cache.push(p);
            any = true;
        }
        if any {
            self.load();
            ui.dirty = true;
        } else if self.pic().is_none() && !self.loading.is_empty() && ticks() - self.since > 250 {
            ui.dirty = true;
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let now = ticks();
        let stage = rect(0.0, BAR, ui.w, ui.h - BAR);
        let resized = stage != self.stage;
        self.stage = stage;
        ui.hit(stage, STAGE);
        let mid = self.middle();
        let small = self.fitting(ui.k);
        let path = self.list.get(self.at).cloned();
        if self.dim().is_some() && self.shown != path {
            // Neues Bild: gleich passend, es gleitet als Ganzes herein
            (self.z, self.x, self.y) = (Anim::fixed(small), Anim::fixed(0.0), Anim::fixed(0.0));
            if self.shown.is_some() {
                ui.kick(SLIDE, if ui.ms(1) > 0 { 1.0 } else { 0.0 });
            }
            self.shown = path;
        } else if self.fit && (self.z.to - small).abs() > small * 0.001 {
            let ms = if resized { 0 } else { ui.ms(300) };
            self.z.go(small, now, ms, anim::FLUID);
            self.x.go(0.0, now, ms, anim::FLUID);
            self.y.go(0.0, now, ms, anim::FLUID);
        } else if resized {
            let (rx, ry) = self.room(self.z.to);
            (self.x, self.y) = (Anim::fixed(self.x.to.clamp(-rx, rx)), Anim::fixed(self.y.to.clamp(-ry, ry)));
        }
        let (z, x, y) = (self.z.value(now), self.x.value(now), self.y.value(now));
        ui.dirty |= self.z.running(now) || self.x.running(now) || self.y.running(now);
        let (dx, come) = ui.arrive(cv, SLIDE, stage, 60.0 * self.way);
        ui.clip(cv, stage);
        match self.pic().map(|p| &p.img) {
            Some(Ok(l)) => {
                let k = ui.k;
                let (w, h) = (l[0].w as f32 * z * k, l[0].h as f32 * z * k);
                let dst = Rect::new(((mid.0 + x + dx) * k - w / 2.0).round() as i32, ((mid.1 + y) * k - h / 2.0).round() as i32, w.round().max(1.0) as i32, h.round().max(1.0) as i32);
                // Die kleinste Fassung, die noch genug Bildpunkte hat
                let pick = l.iter().rev().find(|i| i.w >= dst.w && i.h >= dst.h).unwrap_or(&l[0]);
                cv.draw_image_scaled(pick, dst, 1.0);
            }
            Some(Err(e)) => {
                let r = rect(20.0, mid.1 - 14.0, ui.w - 40.0, 28.0);
                ui.label(cv, F::Ui, r, e, 14.0, ui.pal.text_dim, 1);
            }
            None if self.list.is_empty() => {
                ui.icon(cv, Icon::Image, mid.0 - 24.0, mid.1 - 58.0, 48.0, ui.pal.text_dim);
                ui.label(cv, F::Bold, rect(20.0, mid.1, ui.w - 40.0, 26.0), "Noch keine Bilder", 16.0, ui.pal.text, 1);
                ui.label(cv, F::Ui, rect(20.0, mid.1 + 26.0, ui.w - 40.0, 22.0), "Lege Bilder in den Ordner „Bilder“ oder öffne eines in „Dateien“", 13.0, ui.pal.text_dim, 1);
            }
            None if now - self.since > 250 => ui.label(cv, F::Ui, rect(20.0, mid.1 - 14.0, ui.w - 40.0, 28.0), "Lädt …", 14.0, ui.pal.text_dim, 1),
            None => {}
        }
        come.settle(cv);
        cv.reset_clip();

        // Leiste
        ui.fill(cv, rect(0.0, BAR - 1.0, ui.w, 1.0), ui.pal.line);
        if self.list.is_empty() {
            return;
        }
        ui.tool(cv, 10.0, 8.0, Icon::Back, PREV, false);
        ui.tool(cv, 42.0, 8.0, Icon::Chevron, NEXT, false);
        let right = ui.w - 10.0;
        ui.tool(cv, right - 30.0, 8.0, Icon::Folder, SHOW, false);
        ui.tool(cv, right - 62.0, 8.0, Icon::Restart, TURN, false);
        ui.tool(cv, right - 94.0, 8.0, Icon::Maximize, FIT, self.fit);
        let percent = format!("{:.0} %", self.z.to * ui.k * 100.0);
        ui.button(cv, rect(right - 132.0, 9.0, 28.0, 28.0), "+", PLUS, false);
        ui.button(cv, rect(right - 194.0, 9.0, 58.0, 28.0), if self.dim().is_some() { &percent } else { "–" }, FULL, false);
        ui.button(cv, rect(right - 226.0, 9.0, 28.0, 28.0), "−", MINUS, false);
        let mut t = format!("{} von {}", self.at + 1, self.list.len());
        if let (Some((w, h)), Some(p)) = (self.dim(), self.pic()) {
            t = format!("{t} · {w} × {h} · {}", human(p.size));
        }
        ui.label(cv, F::Ui, rect(84.0, 8.0, (right - 226.0 - 94.0).max(0.0), 30.0), &t, 12.5, ui.pal.text_dim, 0);
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        let mid = self.middle();
        match id {
            PREV => self.turn_page(ui, -1),
            NEXT => self.turn_page(ui, 1),
            MINUS => self.zoom(ui, self.z.to / 1.5, mid),
            PLUS => self.zoom(ui, self.z.to * 1.5, mid),
            FULL => self.zoom(ui, 1.0 / ui.k, mid),
            FIT => self.zoom(ui, 0.0, mid),
            TURN => self.rotate(ui),
            SHOW => {
                if let Some(p) = self.list.get(self.at) {
                    if let Ok(mut c) = std::process::Command::new("/bin/lucent-files").arg("--zeigen").arg(p).stdin(std::process::Stdio::null()).spawn() {
                        std::thread::spawn(move || c.wait());
                    }
                }
            }
            STAGE if self.dim().is_some() => {
                let now = ticks();
                if self.clicked > 0 && now - self.clicked < 350 {
                    // Doppelklick: volle Größe an dieser Stelle, noch einmal: wieder ganz
                    self.clicked = 0;
                    let full = 1.0 / ui.k;
                    let z = if !self.fit { 0.0 } else if self.z.to < full * 0.99 { full } else { full * 2.0 };
                    return self.zoom(ui, z, ui.pointer);
                }
                self.clicked = now;
                self.drag = Some((ui.pointer.0, ui.pointer.1, self.x.value(now), self.y.value(now)));
            }
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        let Some((px, py, x, y)) = self.drag else { return };
        let (rx, ry) = self.room(self.z.to);
        // Am Rand gibt es etwas nach und federt beim Loslassen zurück
        let soft = |v: f32, r: f32| if v.abs() > r { v.signum() * (r + anim::rubber(v.abs() - r, 90.0)) } else { v };
        self.x = Anim::fixed(soft(x + ui.pointer.0 - px, rx));
        self.y = Anim::fixed(soft(y + ui.pointer.1 - py, ry));
        ui.dirty = true;
    }

    fn release(&mut self, ui: &mut Ui) {
        if self.drag.take().is_none() {
            return;
        }
        let ((rx, ry), now, ms) = (self.room(self.z.to), ticks(), ui.ms(380));
        self.x.go(self.x.to.clamp(-rx, rx), now, ms, anim::SOFT);
        self.y.go(self.y.to.clamp(-ry, ry), now, ms, anim::SOFT);
    }

    fn scroll(&mut self, ui: &mut Ui, dy: f32) -> bool {
        if self.dim().is_some() && ui.pointer.1 > BAR {
            self.zoom(ui, self.z.to * 1.2f32.powf(-dy.clamp(-3.0, 3.0)), ui.pointer);
        }
        true
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        let mid = self.middle();
        match key {
            Key::Left | Key::PageUp => self.turn_page(ui, -1),
            Key::Right | Key::PageDown | Key::Char(' ') => self.turn_page(ui, 1),
            Key::Home => self.step(ui, 0, -1.0),
            Key::End => self.step(ui, self.list.len().saturating_sub(1), 1.0),
            Key::Char('+' | '=') => self.zoom(ui, self.z.to * 1.5, mid),
            Key::Char('-') => self.zoom(ui, self.z.to / 1.5, mid),
            Key::Char('0') => self.zoom(ui, 0.0, mid),
            Key::Char('1') => self.zoom(ui, 1.0 / ui.k, mid),
            Key::Char('r' | 'R') => self.rotate(ui),
            Key::Escape => ui.quit = true,
            _ => {}
        }
    }
}

impl Pictures {
    /// Warten, bis das Bild da ist (Vorschau und Tests)
    pub fn ready(mut self) -> Pictures {
        let t = std::time::Instant::now();
        while self.pic().is_none() && !self.list.is_empty() && t.elapsed().as_secs() < 20 {
            if let Ok(p) = self.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                self.loading.retain(|l| *l != p.path);
                self.cache.push(p);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::frame;

    fn draw(p: &mut Pictures, ui: &mut Ui) {
        let mut px = vec![0u32; 800 * 600];
        frame(p, ui, &mut px, 800, 600);
    }

    #[test]
    fn blaettern_und_zoomen() {
        let d = std::env::temp_dir().join(format!("lucent-bilder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for n in ["b.png", "A.png", "c.png"] {
            std::fs::write(d.join(n), lucent_ui::png::encode(&Image::new(1600, 1000))).unwrap();
        }
        std::fs::write(d.join("text.txt"), "x").unwrap();
        std::fs::write(d.join("kaputt.png"), "x").unwrap();
        let mut ui = Ui::new("/nirgends");
        let mut p = Pictures::new(Some(d.join("b.png"))).ready();
        assert_eq!((p.list.len(), p.title().as_str()), (4, "b.png"));
        draw(&mut p, &mut ui);
        assert!(p.fit && (p.z.to - 0.48).abs() < 0.001, "{}", p.z.to);
        // Volle Größe rechts unten: der Punkt unter dem Zeiger bleibt, der Rand auch
        ui.pointer = (700.0, 500.0);
        p.zoom(&mut ui, 1.0, (700.0, 500.0));
        assert!(!p.fit && p.x.to < 0.0 && p.y.to < 0.0);
        let before = (p.x.to, p.y.to);
        p.press(&mut ui, STAGE);
        ui.pointer = (5000.0, 5000.0);
        p.drag(&mut ui);
        p.release(&mut ui);
        assert_eq!((p.x.to, p.y.to), (400.0, 1000.0 / 2.0 - (600.0 - BAR) / 2.0), "vorher {before:?}");
        p.zoom(&mut ui, 0.0, (0.0, 0.0));
        assert!(p.fit && p.x.to == 0.0);
        // Weiter, im Kreis herum, und ein kaputtes Bild bricht nichts ab
        p.key(&mut ui, Key::Right);
        assert_eq!(p.title(), "c.png");
        p = p.ready();
        draw(&mut p, &mut ui);
        p.key(&mut ui, Key::Right);
        p = p.ready();
        draw(&mut p, &mut ui);
        assert!(p.title() == "kaputt.png" && p.pic().unwrap().img.is_err());
        p.key(&mut ui, Key::Right);
        assert_eq!(p.title(), "A.png");
        p = p.ready();
        p.rotate(&mut ui);
        assert_eq!(p.dim(), Some((1000.0, 1600.0)));
        draw(&mut Pictures::new(Some(d.join("fehlt.jpg"))).ready(), &mut ui);
        let _ = std::fs::remove_dir_all(d);
    }
}
