//! Medienvorschau: Fotos und Videos eines Ordners ansehen. Fotos lassen sich vergrößern und
//! drehen, Videos laufen mit Ton im Fenster oder als Vollbild (`video.rs`).

use crate::kit::{home, rect, App, Ui, F};
use lucent_ui::anim::{self, Anim};
use crate::video::{self, Player};
use lucent_ui::canvas::{Canvas, Color, Image, Rect};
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
const PLAY: u32 = 10;
const SEEK: u32 = 11;
const MUTE: u32 = 12;
const LOUD: u32 = 13;
const WHOLE: u32 = 14;
const GET: u32 = 15;
/// Bewegungen: Blättern, Leiste, großer Knopf
const SLIDE: u32 = 20;
const PANEL: u32 = 21;
const BIG: u32 = 22;

const BAR: f32 = 46.0;
/// Größer als so viele Bildschirmpunkte je Bildpunkt wird nicht vergrößert
const MOST: f32 = 16.0;
/// Leiste des Videos und so lange bleibt sie nach der letzten Bewegung stehen (ms)
const PANEL_H: f32 = 52.0;
const REST: u64 = 2500;
/// Nachbarn nur vorab laden, wenn die Datei nicht riesig ist
const AHEAD: u64 = 12 << 20;

struct Pic {
    path: PathBuf,
    size: u64,
    /// Volle Größe zuerst, dann jeweils halbiert
    img: Result<Vec<Image>, String>,
}

/// Das gezeigte Video: Es öffnet sich in einem eigenen Faden
struct Film {
    path: PathBuf,
    player: Result<Player, String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    /// Regler gehalten; lief das Video vorher?
    Seek(bool),
    Loud,
}

pub struct Media {
    list: Vec<PathBuf>,
    at: usize,
    /// Das gezeigte Bild und seine Nachbarn
    cache: Vec<Pic>,
    loading: Vec<PathBuf>,
    tx: Sender<Pic>,
    rx: Receiver<Pic>,
    film: Option<Film>,
    opening: Option<PathBuf>,
    films: (Sender<Film>, Receiver<Film>),
    /// Dieses Video läuft gleich los: Es wurde geöffnet, nicht nur durchgeblättert
    start: Option<PathBuf>,
    volume: f32,
    mute: bool,
    /// Letzte Bewegung über einem Video
    moved: u64,
    grab: Option<Grab>,
    /// Dorthin zeigt der gehaltene Regler (Sekunden)
    aim: Option<f64>,
    /// Neue Bildgröße; erst übernehmen, wenn das Fenster zur Ruhe kommt
    size: ((i32, i32), u64),
    /// Regler auf dem Bildschirm
    tracks: [Rect; 2],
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

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !name(p).starts_with('.') && (photo::readable(p) || photo::is_video(p)) && p.is_file()).collect();
    v.sort_by_key(|p| name(p).to_lowercase());
    v
}

impl Media {
    /// Ohne Datei: das neueste Bild aus „Bilder“
    pub fn new(file: Option<PathBuf>) -> Media {
        let file = file.map(|p| std::fs::canonicalize(&p).unwrap_or(p));
        let dir = file.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| home().join("Bilder"));
        let mut list = list(&dir);
        let at = match &file {
            Some(f) => list.iter().position(|p| p == f).unwrap_or_else(|| {
                list.insert(0, f.clone());
                0
            }),
            None => list.iter().enumerate().max_by_key(|(_, p)| std::fs::metadata(p).and_then(|m| m.modified()).ok()).map_or(0, |x| x.0),
        };
        let (tx, rx) = channel();
        let zero = Anim::fixed(0.0);
        let start = file.filter(|p| photo::is_video(p));
        let mut v = Media { list, at, cache: Vec::new(), loading: Vec::new(), tx, rx, film: None, opening: None, films: channel(), start, volume: 1.0, mute: false, moved: ticks(), grab: None, aim: None, size: ((0, 0), 0), tracks: [rect(0.0, 0.0, 0.0, 0.0); 2], shown: None, way: 0.0, fit: true, z: zero, x: zero, y: zero, stage: rect(0.0, 0.0, 0.0, 0.0), drag: None, clicked: 0, since: ticks() };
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

    /// Das gezeigte Video, sobald es offen ist
    fn player(&mut self) -> Option<&mut Player> {
        self.film.as_mut()?.player.as_mut().ok()
    }

    fn is_film(&self) -> bool {
        self.list.get(self.at).is_some_and(|p| photo::is_video(p))
    }

    /// Video öffnen, falls eines gezeigt wird; ein anderes schließen
    fn load_film(&mut self) {
        let path = self.list.get(self.at).filter(|p| photo::is_video(p)).cloned();
        if self.film.as_ref().map(|f| &f.path) != path.as_ref() {
            self.film = None;
        }
        let Some(path) = path.filter(|p| self.film.is_none() && self.opening.as_ref() != Some(p)) else { return };
        self.opening = Some(path.clone());
        let tx = self.films.0.clone();
        std::thread::spawn(move || {
            let player = Player::open(&path);
            let _ = tx.send(Film { path, player });
        });
    }

    /// Das gezeigte Bild zuerst laden, dann die Nachbarn; alles andere vergessen
    fn load(&mut self) {
        let n = self.list.len();
        if n == 0 {
            return;
        }
        self.load_film();
        let near = [self.at, (self.at + 1) % n, (self.at + n - 1) % n].map(|i| self.list[i].clone());
        self.cache.retain(|c| near.contains(&c.path));
        for (i, p) in near.iter().enumerate() {
            if photo::is_video(p) || self.cache.iter().any(|c| &c.path == p) || self.loading.contains(p) {
                continue;
            }
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            // Nachbarn erst, wenn das gezeigte Bild da ist
            if i > 0 && (size > AHEAD || self.pic().is_none() && !self.is_film()) {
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
        (self.grab, self.aim, self.start) = (None, None, None);
        (self.since, self.moved) = (ticks(), ticks());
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

impl Media {
    fn draw_bar(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        if ui.full {
            return;
        }
        ui.fill(cv, rect(0.0, BAR - 1.0, ui.w, 1.0), ui.pal.line);
        if self.list.is_empty() {
            return;
        }
        ui.tool(cv, 10.0, 8.0, Icon::Back, PREV, false);
        ui.tool(cv, 42.0, 8.0, Icon::Chevron, NEXT, false);
        let right = ui.w - 10.0;
        ui.tool(cv, right - 30.0, 8.0, Icon::Folder, SHOW, false);
        let mut t = format!("{} von {}", self.at + 1, self.list.len());
        if self.is_film() {
            if let Some(Film { path, player: Ok(p) }) = &self.film {
                let size = std::fs::metadata(path).map_or(0, |m| m.len());
                t = format!("{t} · {:.0} × {:.0} · {}", p.info.w, p.info.h, human(size));
            }
            return ui.label(cv, F::Ui, rect(84.0, 8.0, (right - 30.0 - 94.0).max(0.0), 30.0), &t, 12.5, ui.pal.text_dim, 0);
        }
        ui.tool(cv, right - 62.0, 8.0, Icon::Restart, TURN, false);
        ui.tool(cv, right - 94.0, 8.0, Icon::Maximize, FIT, self.fit);
        let percent = format!("{:.0} %", self.z.to * ui.k * 100.0);
        ui.button(cv, rect(right - 132.0, 9.0, 28.0, 28.0), "+", PLUS, false);
        ui.button(cv, rect(right - 194.0, 9.0, 58.0, 28.0), if self.dim().is_some() { &percent } else { "–" }, FULL, false);
        ui.button(cv, rect(right - 226.0, 9.0, 28.0, 28.0), "−", MINUS, false);
        if let (Some((w, h)), Some(p)) = (self.dim(), self.pic()) {
            t = format!("{t} · {w} × {h} · {}", human(p.size));
        }
        ui.label(cv, F::Ui, rect(84.0, 8.0, (right - 226.0 - 94.0).max(0.0), 30.0), &t, 12.5, ui.pal.text_dim, 0);
    }
}

/// So lange muss eine neue Fenstergröße stehen, bis das Video neu gerechnet wird (ms)
const SETTLE: u64 = 180;

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Media {
    fn film_tick(&mut self, ui: &mut Ui) {
        while let Ok(f) = self.films.1.try_recv() {
            if self.opening.as_ref() == Some(&f.path) {
                self.opening = None;
            }
            if self.list.get(self.at) == Some(&f.path) {
                self.film = Some(f);
                self.moved = ticks();
            }
            ui.dirty = true;
        }
        if self.film.as_ref().is_some_and(|f| f.player.as_ref().err().is_some_and(|e| e == video::MISSING)) && video::ready() {
            self.film = None;
            self.load_film();
        }
        let (now, volume, size, start) = (ticks(), if self.mute { 0.0 } else { self.volume }, self.size, self.start.clone());
        let aim = self.aim;
        let Some(Film { path, player: Ok(p) }) = &mut self.film else {
            (ui.awake, ui.blind) = (false, false);
            return;
        };
        p.set_volume(volume);
        if size.0 .0 > 0 && (p.size().0 < 1 || size.0 != p.size() && now - size.1 >= SETTLE) {
            p.resize(size.0);
        }
        if start.as_ref() == Some(path) && p.size().0 > 0 {
            p.play(true);
            self.start = None;
        }
        // Während der Regler gehalten wird, folgt das Bild so schnell, wie es fertig wird
        if let Some(to) = aim.filter(|_| p.settled()) {
            if (to - p.pos()).abs() > 0.05 {
                p.seek(to);
            }
        }
        ui.dirty |= p.tick();
        let broken = p.broken;
        (ui.awake, ui.blind) = (p.playing, p.playing && ui.full && now >= self.moved + REST && self.grab.is_none());
        ui.dirty |= p.playing && (now >= self.moved + REST) != (self.moved == 0);
        if p.playing && now >= self.moved + REST {
            self.moved = 0;
        }
        if broken {
            if let Some(f) = &mut self.film {
                f.player = Err("Dieses Video lässt sich nicht abspielen".into());
            }
        }
    }

    /// Leiste wieder zeigen
    fn stir(&mut self, ui: &mut Ui) {
        ui.dirty |= self.moved == 0;
        self.moved = ticks();
    }

    fn draw_film(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (stage, mid, k) = (self.stage, self.middle(), ui.k);
        let path = self.list.get(self.at).cloned();
        let area = ui.px(stage);
        let Some(Film { player: Ok(p), .. }) = &mut self.film else {
            let err = self.film.as_ref().and_then(|f| f.player.as_ref().err().cloned());
            let r = rect(20.0, mid.1 - 14.0, ui.w - 40.0, 28.0);
            match err {
                Some(e) if e == video::MISSING => {
                    ui.label(cv, F::Bold, r, &e, 15.0, ui.pal.text, 1);
                    ui.button(cv, rect(mid.0 - 70.0, mid.1 + 24.0, 140.0, 32.0), "Installieren …", GET, true);
                }
                Some(e) => ui.label(cv, F::Ui, r, &e, 14.0, ui.pal.text_dim, 1),
                None if ticks() - self.since > 400 => ui.label(cv, F::Ui, r, "Lädt …", 14.0, ui.pal.text_dim, 1),
                None => {}
            }
            return;
        };
        let want = video::fitting(&p.info, area.w as f64, area.h as f64);
        if want != self.size.0 {
            self.size = (want, ticks());
        }
        // Einmal in dieser Größe zu sehen, auch wenn das Bild noch die alte hat
        let q = (area.w as f64 / p.info.w).min(area.h as f64 / p.info.h);
        let (w, h) = if (want.0 - (p.info.w * q) as i32).abs() <= 2 { want } else { ((p.info.w * q) as i32, (p.info.h * q) as i32) };
        if p.shown.is_some() && self.shown != path {
            if self.shown.is_some() {
                ui.kick(SLIDE, if ui.ms(1) > 0 { 1.0 } else { 0.0 });
            }
            self.shown = path;
        }
        let (dx, come) = ui.arrive(cv, SLIDE, stage, 60.0 * self.way);
        ui.clip(cv, stage);
        if let Some(f) = &p.shown {
            let dst = Rect::new(area.x + (area.w - w) / 2 + (dx * k) as i32, area.y + (area.h - h) / 2, w, h);
            if (f.img.w, f.img.h) == (w, h) {
                cv.copy_image(&f.img, dst.x, dst.y);
            } else {
                cv.draw_image_scaled(&f.img, dst, 1.0);
            }
        }
        let (playing, pos, len) = (p.playing, self.aim.unwrap_or(p.pos()), p.info.len);
        let begun = p.shown.is_some();
        come.settle(cv);

        // Steht das Video, sagt ein großer Knopf, wie es weitergeht
        let big = ui.glide(BIG, (begun && !playing && self.grab.is_none()) as u8 as f32).clamp(0.0, 1.2);
        if big > 0.01 {
            let r = 34.0 * (0.8 + 0.2 * big);
            ui.circle(cv, mid.0, mid.1, r, Color::BLACK.with_alpha(0.45 * big.min(1.0)));
            ui.icon(cv, Icon::Play, mid.0 - r * 0.42, mid.1 - r * 0.42, r * 0.84, Color::WHITE.with_alpha(big.min(1.0)));
        }

        // Leiste: federt herein, gleitet ohne Schwung hinaus
        let on = begun && (!playing || self.moved > 0 || self.grab.is_some());
        let t = ui.glide(PANEL, on as u8 as f32).clamp(0.0, 1.1);
        self.tracks = [rect(0.0, 0.0, 0.0, 0.0); 2];
        if t > 0.01 {
            let a = t.min(1.0);
            let w = (ui.w - 32.0).min(720.0);
            let r = rect(mid.0 - w / 2.0, ui.h - 16.0 - PANEL_H * t, w, PANEL_H);
            let (x, y, right) = (r.x as f32, r.y as f32, r.right() as f32);
            ui.round(cv, r, 16.0, Color::rgb(0x18, 0x18, 0x1C).with_alpha(0.78 * a));
            ui.hit(r, 0);
            let ink = Color::WHITE.with_alpha(a);
            for (i, bx, id) in [(if playing { Icon::Pause } else { Icon::Play }, x + 10.0, PLAY), (if ui.full { Icon::Restore } else { Icon::Maximize }, right - 42.0, WHOLE)] {
                let g = ui.glow(id);
                ui.circle(cv, bx + 16.0, y + 26.0, 16.0, Color::WHITE.with_alpha(0.14 * g * a));
                ui.icon(cv, i, bx + 7.0, y + 17.0, 18.0, ink);
                ui.hit(rect(bx, y + 10.0, 32.0, 32.0), id);
            }
            let wide = w > 480.0;
            let loud = right - 42.0 - if wide { 116.0 } else { 34.0 };
            ui.icon(cv, if self.mute || self.volume == 0.0 { Icon::Mute } else { Icon::Volume }, loud + 7.0, y + 17.0, 18.0, ink);
            ui.hit(rect(loud, y + 10.0, 32.0, 32.0), MUTE);
            // Zeit links und rechts vom Regler, in fester Breite
            let tw = if len >= 3600.0 { 54.0 } else { 40.0 };
            ui.label(cv, F::Ui, rect(x + 48.0, y, tw, PANEL_H), &clock(pos), 12.5, ink, 2);
            ui.label(cv, F::Ui, rect(loud - tw - 6.0, y, tw, PANEL_H), &clock(len), 12.5, ink.mul_alpha(0.7), 0);
            let seek = rect(x + 48.0 + tw + 12.0, y + 16.0, loud - x - 48.0 - 2.0 * tw - 30.0, 20.0);
            let share = if len > 0.0 { (pos / len).clamp(0.0, 1.0) as f32 } else { 0.0 };
            self.tracks[0] = seek;
            slider(ui, cv, seek, share, a, SEEK);
            if wide {
                let r = rect(loud + 36.0, y + 16.0, 70.0, 20.0);
                self.tracks[1] = r;
                slider(ui, cv, r, if self.mute { 0.0 } else { self.volume }, a, LOUD);
            }
        }
        cv.reset_clip();
    }

    /// Stelle auf dem gehaltenen Regler: 0 bis 1
    fn share(&self, i: usize, ui: &Ui) -> f32 {
        let r = self.tracks[i];
        ((ui.pointer.0 - r.x as f32) / (r.w as f32).max(1.0)).clamp(0.0, 1.0)
    }

    fn toggle(&mut self, ui: &mut Ui) {
        self.stir(ui);
        if let Some(p) = self.player() {
            p.play(!p.playing);
        }
    }

    fn louder(&mut self, ui: &mut Ui, by: f32) {
        self.stir(ui);
        self.volume = (self.volume + by).clamp(0.0, 1.0);
        self.mute = false;
    }

    fn jump(&mut self, ui: &mut Ui, by: f64) {
        self.stir(ui);
        if let Some(p) = self.player() {
            p.seek(p.pos() + by);
        }
    }

    /// Klicks und Tasten, die nur für Videos gelten. true = erledigt
    fn film_press(&mut self, ui: &mut Ui, id: u32) -> bool {
        self.stir(ui);
        let now = ticks();
        match id {
            PLAY => self.toggle(ui),
            WHOLE => ui.full = !ui.full,
            MUTE => self.mute = !self.mute,
            GET => {
                if let Ok(mut c) = std::process::Command::new("/bin/lucent-settings").args(["apps", "ffmpeg"]).stdin(std::process::Stdio::null()).spawn() {
                    std::thread::spawn(move || c.wait());
                }
            }
            SEEK => {
                if let Some(p) = self.player() {
                    let was = p.playing;
                    p.play(false);
                    self.grab = Some(Grab::Seek(was));
                    self.drag(ui);
                }
            }
            LOUD => {
                self.grab = Some(Grab::Loud);
                self.drag(ui);
            }
            STAGE => {
                self.toggle(ui);
                // Doppelklick: Vollbild; der zweite Klick macht das Anhalten rückgängig
                if self.clicked > 0 && now - self.clicked < 350 {
                    ui.full = !ui.full;
                    self.clicked = 0;
                } else {
                    self.clicked = now;
                }
            }
            _ => return false,
        }
        true
    }

    fn film_key(&mut self, ui: &mut Ui, key: Key) -> bool {
        match key {
            Key::Char(' ') => self.toggle(ui),
            Key::Left => self.jump(ui, -5.0),
            Key::Right => self.jump(ui, 5.0),
            Key::Up => self.louder(ui, 0.05),
            Key::Down => self.louder(ui, -0.05),
            Key::Char('m' | 'M') => {
                self.stir(ui);
                self.mute = !self.mute;
            }
            _ => return false,
        }
        true
    }
}

fn slider(ui: &mut Ui, cv: &mut Canvas, r: Rect, v: f32, a: f32, id: u32) {
    let g = ui.glow(id);
    let (x, w, y) = (r.x as f32, r.w as f32, r.y as f32 + r.h as f32 / 2.0);
    ui.round(cv, rect(x, y - 2.0, w, 4.0), 2.0, Color::WHITE.with_alpha(0.25 * a));
    ui.round(cv, rect(x, y - 2.0, w * v, 4.0), 2.0, Color::WHITE.with_alpha(0.9 * a));
    ui.circle(cv, x + w * v, y, 5.0 + 2.0 * g, Color::WHITE.with_alpha(a));
    ui.hit(r, id);
}

impl App for Media {
    fn title(&self) -> String {
        self.list.get(self.at).map_or("Medienvorschau".into(), |p| name(p))
    }

    fn timeout(&self) -> i32 {
        let film = match self.film.as_ref().map(|f| &f.player) {
            _ if self.opening.is_some() => 15,
            Some(Ok(p)) => {
                let soon = |at: u64| at.saturating_sub(ticks()).max(1) as i32;
                let rest = if p.playing && self.moved > 0 { soon(self.moved + REST) } else { i32::MAX };
                let size = if self.size.0 == p.size() { i32::MAX } else { soon(self.size.1 + SETTLE) };
                match p.timeout() {
                    -1 => i32::MAX,
                    t => t,
                }
                .min(rest)
                .min(size)
            }
            // Inzwischen installiert?
            Some(Err(e)) if e == video::MISSING => 2000,
            _ => i32::MAX,
        };
        match film.min(if self.loading.is_empty() { i32::MAX } else { 30 }) {
            i32::MAX => -1,
            t => t,
        }
    }

    fn tick(&mut self, ui: &mut Ui) {
        let mut any = false;
        while let Ok(p) = self.rx.try_recv() {
            self.loading.retain(|l| *l != p.path);
            self.cache.push(p);
            any = true;
        }
        self.film_tick(ui);
        if any {
            self.load();
            ui.dirty = true;
        } else if self.pic().is_none() && !self.loading.is_empty() && ticks() - self.since > 250 {
            ui.dirty = true;
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let now = ticks();
        let bar = if ui.full { 0.0 } else { BAR };
        let stage = rect(0.0, bar, ui.w, ui.h - bar);
        let resized = stage != self.stage;
        self.stage = stage;
        ui.hit(stage, STAGE);
        if ui.full {
            ui.fill(cv, stage, Color::BLACK);
        }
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
        if self.is_film() {
            self.draw_film(ui, cv);
            return self.draw_bar(ui, cv);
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
                ui.label(cv, F::Bold, rect(20.0, mid.1, ui.w - 40.0, 26.0), "Noch keine Fotos und Videos", 16.0, ui.pal.text, 1);
                ui.label(cv, F::Ui, rect(20.0, mid.1 + 26.0, ui.w - 40.0, 22.0), "Lege sie in den Ordner „Bilder“ oder öffne eine Datei in „Dateien“", 13.0, ui.pal.text_dim, 1);
            }
            None if now - self.since > 250 => ui.label(cv, F::Ui, rect(20.0, mid.1 - 14.0, ui.w - 40.0, 28.0), "Lädt …", 14.0, ui.pal.text_dim, 1),
            None => {}
        }
        come.settle(cv);
        cv.reset_clip();
        self.draw_bar(ui, cv);
    }

    fn motion(&mut self, ui: &mut Ui) {
        if self.is_film() {
            self.stir(ui);
        }
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        if self.is_film() && self.film_press(ui, id) {
            return;
        }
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
        match self.grab {
            Some(Grab::Seek(_)) => {
                let v = self.share(0, ui) as f64;
                self.aim = self.player().map(|p| v * p.info.len);
                ui.dirty = true;
            }
            Some(Grab::Loud) => {
                (self.volume, self.mute) = (self.share(1, ui), false);
                ui.dirty = true;
            }
            None => {}
        }
        let Some((px, py, x, y)) = self.drag else { return };
        let (rx, ry) = self.room(self.z.to);
        // Am Rand gibt es etwas nach und federt beim Loslassen zurück
        let soft = |v: f32, r: f32| if v.abs() > r { v.signum() * (r + anim::rubber(v.abs() - r, 90.0)) } else { v };
        self.x = Anim::fixed(soft(x + ui.pointer.0 - px, rx));
        self.y = Anim::fixed(soft(y + ui.pointer.1 - py, ry));
        ui.dirty = true;
    }

    fn release(&mut self, ui: &mut Ui) {
        if let Some(Grab::Seek(was)) = self.grab.take() {
            let aim = self.aim.take();
            if let (Some(p), Some(to)) = (self.player(), aim) {
                p.seek(to);
                p.play(was);
            }
            self.stir(ui);
        }
        if self.drag.take().is_none() {
            return;
        }
        let ((rx, ry), now, ms) = (self.room(self.z.to), ticks(), ui.ms(380));
        self.x.go(self.x.to.clamp(-rx, rx), now, ms, anim::SOFT);
        self.y.go(self.y.to.clamp(-ry, ry), now, ms, anim::SOFT);
    }

    fn scroll(&mut self, ui: &mut Ui, dy: f32) -> bool {
        if self.is_film() {
            self.louder(ui, -dy * 0.05);
        } else if self.dim().is_some() && self.stage.contains(ui.pointer.0 as i32, ui.pointer.1 as i32) {
            self.zoom(ui, self.z.to * 1.2f32.powf(-dy.clamp(-3.0, 3.0)), ui.pointer);
        }
        true
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        if self.is_film() && self.film_key(ui, key) {
            return;
        }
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
            Key::Char('f' | 'F') => ui.full = !ui.full,
            Key::Escape if ui.full => ui.full = false,
            Key::Escape => ui.quit = true,
            _ => {}
        }
    }
}

impl Media {
    /// Warten, bis das Bild da ist (Vorschau und Tests)
    pub fn ready(mut self) -> Media {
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

    fn draw(p: &mut Media, ui: &mut Ui) {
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
        let mut p = Media::new(Some(d.join("b.png"))).ready();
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
        draw(&mut Media::new(Some(d.join("fehlt.jpg"))).ready(), &mut ui);
        let _ = std::fs::remove_dir_all(d);
    }
}
