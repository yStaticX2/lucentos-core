//! Gemeinsame Grundlage der eigenen Apps: Fenster, Zeichenhilfen, Klickflächen, weiches Scrollen.
//!
//! Alle Maße sind logische Pixel; `k` ist die Bildschirmskalierung.

use lucent_ui::anim::{self, Anim, Scroller, Springs};
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_ui::textedit::{Caret, MouseSel, Out};
use lucent_ui::theme::Palette;
use lucent_ui::time::ticks;
use lucent_wayland::client::{Event, Window};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const RED: Color = Color::rgb(0xFF, 0x45, 0x3A);
pub const GREEN: Color = Color::rgb(0x30, 0xD1, 0x58);
pub const ORANGE: Color = Color::rgb(0xFF, 0x9F, 0x0A);

/// Ab hier merkt sich der Baukasten selbst Werte zu Knöpfen und Feldern
const STATE: u32 = 1 << 30;

/// Was eine App können muss. `id` ist die Nummer, unter der sie eine Fläche angemeldet hat.
pub trait App {
    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas);
    fn press(&mut self, _ui: &mut Ui, _id: u32) {}
    fn drag(&mut self, _ui: &mut Ui) {}
    /// Zeiger bewegt sich (ohne gedrückte Taste)
    fn motion(&mut self, _ui: &mut Ui) {}
    fn release(&mut self, _ui: &mut Ui) {}
    /// Mausrad. true = die App hat es selbst verwendet
    fn scroll(&mut self, _ui: &mut Ui, _dy: f32) -> bool {
        false
    }
    /// Rechtsklick
    fn context(&mut self, _ui: &mut Ui, _id: u32) {}
    fn key(&mut self, _ui: &mut Ui, _key: Key) {}
    fn paste(&mut self, _ui: &mut Ui, _text: &str) {}
    /// Fenster bekommt oder verliert die Eingaben
    fn focus(&mut self, _ui: &mut Ui, _on: bool) {}
    /// Weitere Quellen, bei denen `tick` laufen soll
    fn fds(&self) -> Vec<i32> {
        Vec::new()
    }
    /// Regelmäßig und nach jedem Ereignis
    fn tick(&mut self, _ui: &mut Ui) {}
    /// Spätestens nach so vielen ms wieder `tick` (-1 = nie)
    fn timeout(&self) -> i32 {
        -1
    }
    /// Fenster soll zu. false = noch nicht (App fragt erst nach)
    fn close(&mut self, _ui: &mut Ui) -> bool {
        true
    }
    fn title(&self) -> String;
}

pub struct Ui {
    pub k: f32,
    pub w: f32,
    pub h: f32,
    pub pal: Palette,
    pub settings: Settings,
    layout: Layout,
    pub fonts: Fonts,
    icons: IconCache,
    pub mods: Mods,
    hits: Vec<(Rect, u32)>,
    pub hover: Option<u32>,
    glow: HashMap<u32, Anim>,
    pub pointer: (f32, f32),
    pub dirty: bool,
    pub copy: Option<String>,
    pub want_paste: bool,
    pub quit: bool,
    /// Wünsche an das Fenster: Vollbild, Bildschirm wach halten, Zeiger ausblenden
    pub full: bool,
    pub awake: bool,
    pub blind: bool,
    /// Bewegliche Markierungen und Schalter, nach Namen
    moves: HashMap<u32, Anim>,
    /// Plätze von Zeilen, nach Namen
    places: Springs,
    pub scrolls: HashMap<u32, Scroller>,
    /// Rollbereiche des letzten Bildes: Fläche, Nummer, größter Wert
    areas: Vec<(Rect, u32, f32)>,
}

/// Angefangene Überblendung, siehe `Ui::arrive`
pub struct Arrival {
    before: Option<Image>,
    area: Rect,
    t: f32,
}

impl Arrival {
    pub fn settle(self, cv: &mut Canvas) {
        if let Some(b) = &self.before {
            cv.reveal(b, self.area, self.t);
        }
    }
}

/// Schriftart
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum F {
    Ui,
    Bold,
    Mono,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32)
}

impl Ui {
    pub fn new(fontdir: &str) -> Ui {
        let settings = Settings::load();
        Ui {
            k: 1.0,
            w: 0.0,
            h: 0.0,
            pal: Palette::from_settings(&settings),
            layout: Layout::parse(settings.get("input.keyboard")),
            settings,
            fonts: Fonts::load(fontdir),
            icons: IconCache::new(),
            mods: Mods::default(),
            hits: Vec::new(),
            hover: None,
            glow: HashMap::new(),
            pointer: (-1.0, -1.0),
            dirty: true,
            copy: None,
            want_paste: false,
            quit: false,
            full: false,
            awake: false,
            blind: false,
            moves: HashMap::new(),
            places: Springs::default(),
            scrolls: HashMap::new(),
            areas: Vec::new(),
        }
    }

    pub fn font(&self, f: F) -> Option<&Font> {
        match f {
            F::Ui => self.fonts.ui(),
            F::Bold => self.fonts.bold(),
            F::Mono => self.fonts.mono(),
        }
    }

    /// Dauer einer Bewegung; 0, wenn Animationen aus sind
    pub fn ms(&self, ms: u64) -> u64 {
        if self.settings.bool("anim.enabled") { ms } else { 0 }
    }

    pub fn px(&self, r: Rect) -> Rect {
        let k = self.k;
        let f = |v: i32| (v as f32 * k).round() as i32;
        Rect::new(f(r.x), f(r.y), f(r.right()) - f(r.x), f(r.bottom()) - f(r.y))
    }

    pub fn clip(&self, cv: &mut Canvas, r: Rect) {
        cv.set_clip(self.px(r));
    }

    pub fn fill(&self, cv: &mut Canvas, r: Rect, c: Color) {
        cv.fill_rect(self.px(r), c);
    }

    pub fn round(&self, cv: &mut Canvas, r: Rect, rad: f32, c: Color) {
        let k = self.k;
        cv.fill_rrect_f(r.x as f32 * k, r.y as f32 * k, r.w as f32 * k, r.h as f32 * k, rad * k, &Paint::Solid(c), true);
    }

    pub fn ring(&self, cv: &mut Canvas, r: Rect, rad: f32, width: f32, c: Color) {
        cv.stroke_rrect(self.px(r), rad * self.k, width * self.k, &Paint::Solid(c), true);
    }

    pub fn circle(&self, cv: &mut Canvas, x: f32, y: f32, rad: f32, c: Color) {
        cv.fill_circle(x * self.k, y * self.k, rad * self.k, c);
    }

    pub fn width(&self, f: F, s: &str, px: f32) -> f32 {
        self.font(f).map(|t| t.measure(s, px * self.k) / self.k).unwrap_or(s.chars().count() as f32 * px * 0.55)
    }

    /// Text; `y` ist die Grundlinie
    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, cv: &mut Canvas, f: F, x: f32, y: f32, s: &str, px: f32, c: Color) {
        if let Some(t) = self.font(f) {
            t.draw(cv, x * self.k, y * self.k, s, px * self.k, c);
        }
    }

    /// Text senkrecht mittig in `r`, gekürzt; `side` 0 links, 1 Mitte, 2 rechts
    #[allow(clippy::too_many_arguments)]
    pub fn label(&self, cv: &mut Canvas, f: F, r: Rect, s: &str, px: f32, c: Color, side: u8) {
        let Some(t) = self.font(f) else { return };
        let (k, p) = (self.k, px * self.k);
        let s = t.ellipsize(s, p, r.w as f32 * k);
        let free = r.w as f32 * k - t.measure(&s, p);
        let y = (r.y as f32 + r.h as f32 / 2.0) * k + (t.ascent(p) + t.descent(p)) / 2.0;
        t.draw(cv, r.x as f32 * k + free * side as f32 / 2.0, y, &s, p, c);
    }

    pub fn icon(&mut self, cv: &mut Canvas, icon: Icon, x: f32, y: f32, size: f32, c: Color) {
        let k = self.k;
        self.icons.draw(cv, icon, (x * k).round() as i32, (y * k).round() as i32, (size * k).round() as i32, c);
    }

    pub fn hit(&mut self, r: Rect, id: u32) {
        self.hits.push((r, id));
    }

    /// Weiches Aufleuchten unter dem Zeiger: 0 bis 1
    pub fn glow(&mut self, id: u32) -> f32 {
        let (now, ms) = (ticks(), self.ms(180));
        let on = self.hover == Some(id);
        if !on && !self.glow.contains_key(&id) {
            return 0.0;
        }
        let a = self.glow.entry(id).or_insert(Anim::fixed(0.0));
        a.retarget(on as u8 as f32, now, ms, anim::FLUID);
        let (v, run) = (a.value(now), a.running(now));
        self.dirty |= run;
        if !run && !on {
            self.glow.remove(&id);
        }
        v.clamp(0.0, 1.0)
    }

    /// Wert, der sich federnd nach `to` bewegt (beim ersten Mal sofort dort)
    pub fn glide(&mut self, id: u32, to: f32) -> f32 {
        let (now, ms) = (ticks(), self.ms(380));
        let a = self.moves.entry(id).or_insert(Anim::fixed(to));
        a.retarget(to, now, ms, anim::SOFT);
        let (v, run) = (a.value(now), a.running(now));
        self.dirty |= run;
        v
    }

    /// Platz einer Zeile: Verschiebt sie sich, gleitet sie dorthin (neue stehen sofort da)
    pub fn place(&mut self, key: &str, to: f32) -> f32 {
        let (now, ms) = (ticks(), self.ms(340));
        let v = self.places.to(key, to, now, ms, anim::SOFT);
        self.dirty |= self.places.running(now);
        v
    }

    /// Alle Plätze vergessen, die mit `prefix` anfangen (andere Liste)
    pub fn forget(&mut self, prefix: &str) {
        self.places.forget(prefix);
    }

    /// Neuer Inhalt in `r`: kommt `id` gerade (siehe `kick`), blendet er über den jetzigen
    /// Stand ein. Antwort: Versatz in Pixeln und was `settle` danach braucht.
    pub fn arrive(&mut self, cv: &Canvas, id: u32, r: Rect, px: f32) -> (f32, Arrival) {
        let t = 1.0 - self.glide(id, 0.0).abs().clamp(0.0, 1.0);
        let area = self.px(r).intersect(&Rect::new(0, 0, cv.w, cv.h));
        (px * (1.0 - t), Arrival { before: (t < 1.0).then(|| cv.snapshot(area)), area, t })
    }

    /// Bewegung von 1 nach 0 anstoßen; `glide(id, 0)` liefert den Verlauf
    pub fn kick(&mut self, id: u32, from: f32) {
        self.moves.insert(id, Anim::fixed(from));
        self.dirty = true;
    }

    /// Rollbereich anmelden; liefert die Verschiebung
    pub fn scroller(&mut self, id: u32, r: Rect, content: f32) -> f32 {
        let now = ticks();
        let max = (content - r.h as f32).max(0.0);
        self.areas.push((r, id, max));
        let s = self.scrolls.entry(id).or_default();
        if s.running(now) {
            self.dirty = true;
        } else if s.pos(now) > max {
            s.set(max);
        }
        s.pos(now)
    }

    /// Schmaler Rollbalken am rechten Rand
    pub fn scrollbar(&self, cv: &mut Canvas, r: Rect, pos: f32, content: f32) {
        if content > r.h as f32 + 1.0 {
            let h = (r.h as f32 * r.h as f32 / content).max(28.0);
            let y = r.y as f32 + (r.h as f32 - h) * (pos / (content - r.h as f32)).clamp(0.0, 1.0);
            self.round(cv, rect(r.right() as f32 - 7.0, y + 2.0, 4.0, h - 4.0), 2.0, self.pal.fg.with_alpha(0.22));
        }
    }

    /// Knopf; `main` = in der Akzentfarbe
    pub fn button(&mut self, cv: &mut Canvas, r: Rect, label: &str, id: u32, main: bool) {
        let g = self.glow(id);
        let c = if main { self.pal.accent.mix(Color::WHITE, 0.14 * g) } else { self.pal.fg.with_alpha(0.10 + 0.08 * g) };
        self.round(cv, r, 8.0, c);
        self.label(cv, F::Bold, r, label, 12.5, if main { Color::WHITE } else { self.pal.text }, 1);
        self.hit(r, id);
    }

    /// Symbolknopf ohne Fläche, leuchtet unter dem Zeiger auf
    pub fn tool(&mut self, cv: &mut Canvas, x: f32, y: f32, icon: Icon, id: u32, on: bool) {
        let g = self.glow(id);
        let r = rect(x, y, 30.0, 30.0);
        let a = self.glide(STATE + id, on as u8 as f32).clamp(0.0, 1.0);
        self.round(cv, r, 8.0, self.pal.fg.with_alpha(0.12 * g).mix(self.pal.accent.with_alpha(0.30), a));
        let c = self.pal.text.mix(self.pal.accent, a);
        self.icon(cv, icon, x + 7.0, y + 7.0, 16.0, c);
        self.hit(r, id);
    }

    /// Auswahl aus mehreren Möglichkeiten; die Markierung gleitet. Klicks: `id` + Nummer
    pub fn segments(&mut self, cv: &mut Canvas, r: Rect, names: &[&str], sel: usize, id: u32) {
        self.round(cv, r, 8.0, self.pal.fg.with_alpha(0.08));
        let w = r.w as f32 / names.len() as f32;
        let x = self.glide(id, sel as f32) * w;
        self.round(cv, rect(r.x as f32 + x + 2.0, r.y as f32 + 2.0, w - 4.0, r.h as f32 - 4.0), 6.5, self.pal.accent);
        for (i, n) in names.iter().enumerate() {
            let c = rect(r.x as f32 + w * i as f32, r.y as f32, w, r.h as f32);
            self.label(cv, F::Ui, c, n, 12.5, if i == sel { Color::WHITE } else { self.pal.text }, 1);
            self.hit(c, id + i as u32);
        }
    }

    fn at(&self, x: f32, y: f32) -> Option<u32> {
        self.hits.iter().rev().find(|h| h.0.contains(x as i32, y as i32)).map(|h| h.1)
    }

    pub fn begin(&mut self, cv: &mut Canvas, w: f32, h: f32) {
        (self.w, self.h) = (w, h);
        self.hits.clear();
        self.areas.clear();
        // Durchsichtig: der Compositor legt Glas und Tönung darunter
        cv.clear(if self.settings.bool("glass.windows") { Color::TRANSPARENT } else { self.pal.window_solid });
    }
}

/// Einzeiliges Eingabefeld
#[derive(Default)]
pub struct Field {
    pub text: String,
    pub caret: Caret,
    pub mouse: MouseSel,
    at: (f32, f32),
    pub secret: bool,
}

impl Field {
    pub fn set(&mut self, t: &str) {
        self.text = t.into();
        self.caret = Caret::at_end(t);
    }

    fn shown(&self) -> String {
        if self.secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() }
    }

    /// Byte-Position im angezeigten Text
    fn shown_at(&self, p: usize) -> usize {
        if self.secret { self.text[..p].chars().count() * "•".len() } else { p }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas, r: Rect, hint: &str, icon: Option<Icon>, id: u32, focus: bool) {
        self.caret.fix(&self.text);
        let f = ui.glide(STATE + id, focus as u8 as f32).clamp(0.0, 1.0);
        ui.round(cv, r, 8.0, ui.pal.fg.with_alpha(0.08 + 0.04 * f));
        if f > 0.01 {
            ui.ring(cv, r, 8.0, 1.5, ui.pal.accent.mul_alpha(f));
        }
        let mut x = r.x as f32 + 10.0;
        if let Some(i) = icon {
            ui.icon(cv, i, x - 1.0, r.y as f32 + (r.h as f32 - 14.0) / 2.0, 14.0, ui.pal.text_dim);
            x += 20.0;
        }
        let inner = rect(x, r.y as f32, r.right() as f32 - x - 8.0, r.h as f32);
        let old = cv.clip();
        cv.set_clip(old.intersect(&ui.px(inner)));
        let t = self.shown();
        if t.is_empty() {
            ui.label(cv, F::Ui, inner, hint, 13.0, ui.pal.text_dim, 0);
        }
        let end = ui.width(F::Ui, &t[..self.shown_at(self.caret.pos)], 13.0);
        let off = (end + 3.0 - inner.w as f32).max(0.0);
        self.at = (x - off, r.y as f32);
        let w = |p: usize| ui.width(F::Ui, &t[..self.shown_at(p)], 13.0);
        let mid = r.y as f32 + r.h as f32 / 2.0;
        if focus && self.caret.has_sel() {
            let (a, b) = self.caret.range();
            ui.fill(cv, rect(x - off + w(a), mid - 9.0, w(b) - w(a), 18.0), ui.pal.accent.with_alpha(0.4));
        }
        ui.text(cv, F::Ui, x - off, mid + 4.5, &t, 13.0, ui.pal.text);
        if focus {
            ui.fill(cv, rect(x - off + w(self.caret.pos), mid - 8.0, 1.5, 16.0).max_w(1), ui.pal.accent);
        }
        cv.set_clip(old);
        ui.hit(r, id);
    }

    fn index(&self, ui: &Ui) -> usize {
        let t = self.shown();
        let i = Caret::index_at(&t, ui.pointer.0 - self.at.0, |s| ui.width(F::Ui, s, 13.0));
        if self.secret { self.text.char_indices().nth(i / "•".len()).map(|c| c.0).unwrap_or(self.text.len()) } else { i }
    }

    pub fn press(&mut self, ui: &Ui) {
        let i = self.index(ui);
        self.mouse.press(&mut self.caret, &self.text, i, ui.mods.shift);
    }

    pub fn drag(&mut self, ui: &mut Ui) {
        if self.mouse.dragging() {
            let i = self.index(ui);
            ui.dirty |= self.mouse.drag(&mut self.caret, i);
        }
    }

    /// true = Text geändert
    pub fn key(&mut self, ui: &mut Ui, key: Key) -> bool {
        ui.dirty = true;
        match self.caret.key(&mut self.text, key, &ui.mods, 4096, self.secret) {
            Out::Changed => true,
            Out::Copy(s) => {
                ui.copy = Some(s);
                false
            }
            Out::Cut(s) => {
                ui.copy = Some(s);
                true
            }
            Out::Paste => {
                ui.want_paste = true;
                false
            }
            _ => false,
        }
    }

    pub fn paste(&mut self, t: &str) {
        self.caret.insert(&mut self.text, t, 4096);
    }
}

trait MaxW {
    fn max_w(self, w: i32) -> Rect;
}

impl MaxW for Rect {
    fn max_w(mut self, w: i32) -> Rect {
        self.w = self.w.max(w);
        self
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into()))
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Datei in einem Zug ersetzen: bei Stromausfall bleibt die alte oder die neue, nie eine halbe
pub fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    // Verknüpfungen folgen, sonst würde der Link durch eine Datei ersetzt
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real.parent().ok_or("kein Ordner")?;
    let tmp = dir.join(format!(".{}.{}.neu", real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::process::id()));
    let err = |e: std::io::Error| format!("„{}“ lässt sich nicht sichern: {e}", real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let go = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        if let Ok(m) = std::fs::metadata(&real) {
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        std::fs::rename(&tmp, &real)
    };
    go().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        err(e)
    })
}

/// App als Fenster laufen lassen
pub fn run(mut app: impl App, app_id: &str, w: i32, h: i32) -> Result<(), String> {
    let mut ui = Ui::new(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"));
    let mut title = app.title();
    let mut win = Window::open_with(&title, app_id, w, h, true)?;
    let mut pressed = false;
    // Vollbild: zuletzt verlangt, zuletzt gemeldet. Zeiger: gerade ausgeblendet?
    let (mut asked, mut told, mut blind) = (false, false, false);
    loop {
        let wait = if ui.dirty && win.can_draw() { 0 } else { app.timeout() };
        let mut extra: Vec<_> = app.fds().into_iter().map(lsys::PollFd::new).collect();
        for ev in win.wait(wait, &mut extra)? {
            match ev {
                Event::Close => ui.quit |= app.close(&mut ui),
                Event::Configure { .. } => {
                    ui.dirty = true;
                    // Auch die Shell kann das Vollbild beenden (Super+F)
                    if win.fullscreen != told {
                        told = win.fullscreen;
                        (ui.full, asked) = (told, told);
                    }
                }
                Event::Focus(true) => {
                    ui.dirty = true;
                    app.focus(&mut ui, true);
                }
                Event::Focus(false) => {
                    ui.mods = Mods::default();
                    app.focus(&mut ui, false);
                }
                Event::Scale(k) => {
                    ui.k = k;
                    ui.dirty = true;
                }
                Event::Motion(x, y) => {
                    ui.pointer = (x / ui.k, y / ui.k);
                    let at = ui.at(ui.pointer.0, ui.pointer.1);
                    if pressed {
                        app.drag(&mut ui);
                    } else {
                        ui.dirty |= at != ui.hover;
                        ui.hover = at;
                        app.motion(&mut ui);
                    }
                }
                Event::PointerLeave => {
                    ui.dirty |= ui.hover.take().is_some();
                }
                Event::Button(b @ (0x110 | 0x111), true) => {
                    if let Some(id) = ui.at(ui.pointer.0, ui.pointer.1) {
                        ui.dirty = true;
                        if b == 0x110 {
                            pressed = true;
                            app.press(&mut ui, id);
                        } else {
                            app.context(&mut ui, id);
                        }
                    }
                }
                Event::Button(0x110, false) => {
                    pressed = false;
                    app.release(&mut ui);
                    ui.hover = ui.at(ui.pointer.0, ui.pointer.1);
                    ui.dirty = true;
                }
                Event::Scroll(_, dy) if app.scroll(&mut ui, dy) => {}
                Event::Scroll(_, dy) => {
                    let (x, y) = ui.pointer;
                    if let Some(&(_, id, max)) = ui.areas.iter().rev().find(|a| a.0.contains(x as i32, y as i32)) {
                        let smooth = ui.settings.bool("anim.enabled");
                        ui.scrolls.entry(id).or_default().scroll(dy * 40.0, max, ticks(), smooth);
                        ui.dirty = true;
                    }
                }
                Event::Key(code, down) => {
                    let code = code as u16;
                    if !ui.mods.update(code, down) && down {
                        let key = keymap::translate(ui.layout, code, &ui.mods);
                        app.key(&mut ui, key);
                        ui.dirty = true;
                    }
                }
                _ => {}
            }
        }
        app.tick(&mut ui);
        if let Some(t) = ui.copy.take() {
            win.set_clipboard(&t);
        }
        if std::mem::take(&mut ui.want_paste) {
            if let Some(t) = win.clipboard() {
                app.paste(&mut ui, &t);
                ui.dirty = true;
            }
        }
        if ui.quit {
            return Ok(());
        }
        if ui.full != asked {
            asked = ui.full;
            win.set_fullscreen(asked);
        }
        win.keep_awake(ui.awake);
        if ui.blind != blind {
            blind = ui.blind;
            win.hide_pointer(blind);
        }
        if title != app.title() {
            title = app.title();
            win.set_title(&title);
        }
        if ui.dirty && win.can_draw() {
            ui.dirty = false;
            win.draw(|px, w, h| frame(&mut app, &mut ui, px, w, h));
        }
    }
}

pub fn frame(app: &mut impl App, ui: &mut Ui, px: &mut [u32], w: i32, h: i32) {
    let mut cv = Canvas::new(px, w, h, w);
    ui.begin(&mut cv, w as f32 / ui.k, h as f32 / ui.k);
    app.draw(ui, &mut cv);
}

/// Fenster als PNG, für Tests und Vorschaubilder
pub fn preview(app: &mut impl App, out: &str, fonts: &str, w: i32, h: i32) {
    let mut ui = Ui::new(fonts);
    let mut img = Image::new(w, h);
    lucent_ui::glass::preview_backdrop(&mut img, &ui.pal);
    let mut layer = Image::new(w, h);
    frame(app, &mut ui, &mut layer.px, w, h);
    img.canvas().draw_image(&layer, 0, 0, 1.0);
    std::fs::write(out, lucent_ui::png::encode(&img)).expect("PNG schreiben");
}
