//! Player auf dem Desktop: Karte unten links mit Bild, Titel, Tasten und Equalizer, dazu das
//! Modul in der Leiste. Beides gibt es nur, solange etwas abgespielt wird.

use super::*;
use lucent_ui::spectrum::BANDS;
use std::sync::{Arc, Mutex};

/// Gemessene Tonhöhen; `n` zählt jede neue Messung
pub struct Levels {
    pub v: [f32; BANDS],
    pub n: u64,
}

impl Default for Levels {
    fn default() -> Self {
        Levels { v: [0.0; BANDS], n: 0 }
    }
}

/// So lange bleibt die Karte bei Pause stehen
const PAUSED: u64 = 120_000;
const MINI: usize = 5;

pub(super) struct Player {
    pub levels: Arc<Mutex<Levels>>,
    seen: (u64, u64),
    /// Was die Karte zeigt (auch noch, während sie hinausgleitet)
    show: Option<Media>,
    slide: Anim,
    /// Vorbereitete Karte ohne Tasten und Säulen; beim Titelwechsel blendet die alte aus
    base: Option<Image>,
    old: Option<Image>,
    fade: Anim,
    colors: (Color, Color),
    /// Säulen: Höhe, Schwung, Spitze, Schwung der Spitze
    bars: [[f32; 4]; BANDS],
    next: u64,
    next_bar: u64,
    second: u64,
    stopped: u64,
    hover: Option<usize>,
    glow: [Anim; 3],
    pop: Anim,
}

impl Default for Player {
    fn default() -> Self {
        Player {
            levels: Arc::default(),
            seen: (0, 0),
            show: None,
            slide: Anim::fixed(0.0),
            base: None,
            old: None,
            fade: Anim::fixed(1.0),
            colors: (Color::WHITE, Color::WHITE),
            bars: [[0.0; 4]; BANDS],
            next: 0,
            next_bar: 0,
            second: 0,
            stopped: 0,
            hover: None,
            glow: [Anim::fixed(0.0); 3],
            pop: Anim::fixed(1.0),
        }
    }
}

const WHAT: [&str; 3] = ["Previous", "PlayPause", "Next"];

/// Zwei kräftige Farben aus dem Plattencover
fn cover_colors(art: Option<&Image>, accent: Color) -> (Color, Color) {
    let Some(img) = art else { return (accent, accent.mix(Color::rgb(0xff, 0x5f, 0xa2), 0.7)) };
    let half = |from: i32, to: i32| {
        let (mut sum, mut all) = ([0.0f32; 3], 0.0f32);
        for y in (from..to).step_by(3) {
            for x in (0..img.w).step_by(3) {
                let p = img.px[(y * img.w + x) as usize];
                let c = [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
                let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                let w = ((hi - lo) / 255.0).powi(2) * hi / 255.0 + 1e-5;
                (0..3).for_each(|i| sum[i] += c[i] * w);
                all += w;
            }
        }
        // Auf dunklem wie hellem Glas gut zu sehen
        let hi = sum.iter().fold(1.0f32, |a, b| a.max(*b / all));
        let k = (225.0 / hi).max(1.0) / all;
        Color::rgb((sum[0] * k) as u8, (sum[1] * k) as u8, (sum[2] * k) as u8)
    };
    (half(0, img.h / 2), half(img.h / 2, img.h))
}

fn minutes(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Desktop {
    /// Hierhin schreibt der Mithörer
    pub fn levels(&self) -> Arc<Mutex<Levels>> {
        self.player.levels.clone()
    }

    /// Neuer Stand der Wiedergabe
    pub(super) fn player_changed(&mut self) {
        let now = self.now();
        let m = self.control.media.clone();
        let playing = m.as_ref().is_some_and(|m| m.playing);
        let was = self.player.show.as_ref().is_some_and(|m| m.playing);
        if was != playing {
            self.player.stopped = now;
            self.player.pop = Anim::new(0.72, 1.0, 0.0, now, self.anim_ms(380), anim::SOFT);
        }
        if let Some(m) = m {
            let same = |a: &Media| a.title == m.title && a.artist == m.artist && a.len.min(1) == m.len.min(1) && a.art.as_ref().map(Arc::as_ptr) == m.art.as_ref().map(Arc::as_ptr);
            if !self.player.show.as_ref().is_some_and(same) {
                self.player.old = self.player.base.take();
                self.player.fade = Anim::new(0.0, 1.0, 0.0, now, self.anim_ms(420), anim::FLUID);
                self.player.colors = cover_colors(m.art.as_deref(), self.pal.accent);
            }
            self.player.show = Some(m);
        } else if let Some(m) = &mut self.player.show {
            m.playing = false;
            self.player.stopped = 0;
        }
        self.player.next = 0;
        self.player_slide(now);
        self.add_damage(self.player_area());
        self.bar_changed();
    }

    /// Hereinholen oder hinausschieben
    fn player_slide(&mut self, now: u64) {
        let on = self.settings.bool("media.desktop");
        let want = on && self.control.media.as_ref().is_some_and(|m| m.playing || now < self.player.stopped + PAUSED && self.player.slide.to > 0.5);
        let to = if want { 1.0 } else { 0.0 };
        if (self.player.slide.to - to).abs() > 0.01 {
            let ms = self.anim_ms(560);
            self.player.slide.go(to, now, ms, if want { anim::SOFT } else { anim::EXIT });
            self.add_damage(self.player_area());
        }
    }

    /// Hintergrund oder Aussehen geändert: Karte neu vorbereiten
    pub(super) fn player_stale(&mut self) {
        (self.player.base, self.player.old) = (None, None);
        self.player.colors = cover_colors(self.player.show.as_ref().and_then(|m| m.art.as_deref()), self.pal.accent);
        self.player.next = 0;
    }

    /// Platz der Karte in Ruhe: in der Fläche für Fenster, damit ein großes sie ganz verdeckt
    /// und nicht unten ein Streifen hervorschaut
    fn player_rect(&self) -> Rect {
        let wa = self.work_area();
        let (w, h, m) = (self.px(400.0).min(self.w - self.px(32.0)), self.px(182.0), self.px(20.0));
        Rect::new(m, wa.bottom() - m - h, w, h)
    }

    fn player_area(&self) -> Rect {
        let r = self.player_rect();
        let m = self.px(36.0);
        Rect::new(0, r.y - m, r.right() + m, r.h + 2 * m)
    }

    fn player_eq(&self, r: Rect) -> Rect {
        let timed = self.player.show.as_ref().is_some_and(|m| m.len > 0);
        let bottom = r.y + self.px(if timed { 142.0 } else { 160.0 });
        let top = r.y + self.px(90.0);
        Rect::new(r.x + self.px(16.0), top, r.w - self.px(32.0), bottom - top)
    }

    fn player_buttons(&self, r: Rect) -> [Rect; 3] {
        let (sz, big) = (self.px(32.0), self.px(38.0));
        let (x, cy) = (r.right() - self.px(14.0) - 2 * sz - big, r.y + self.px(48.0));
        [Rect::new(x, cy - sz / 2, sz, sz), Rect::new(x + sz, cy - big / 2, big, big), Rect::new(x + sz + big, cy - sz / 2, sz, sz)]
    }

    fn player_covered(&self) -> bool {
        let r = self.player_rect();
        self.player_resting() || self.windows.iter().any(|w| w.ws == self.ws && !w.minimized && !w.closing && w.frame.intersect(&r) == r)
    }

    /// Nichts vom Desktop zu sehen
    fn player_resting(&self) -> bool {
        self.lock.is_some() || self.idle == 2 || self.shot.is_some() || self.splash.is_some() || self.enter.is_some() || self.overview.is_some() || self.fullscreen().is_some() || self.ws_anim.running(self.clock)
    }

    fn has_media_module(&self) -> bool {
        let list = if self.classic() { lucent_ui::settings::bar_modules(&self.settings) } else { lucent_ui::settings::menu_modules(&self.settings) };
        list.iter().any(|m| m == "media")
    }

    fn player_plays(&self) -> bool {
        self.control.media.as_ref().is_some_and(|m| m.playing)
    }

    /// Soll jemand mithören? Nur wenn der Equalizer gerade zu sehen ist
    pub fn listening(&self) -> bool {
        self.player_plays() && !self.player_resting() && self.settings.bool("anim.enabled") && (self.has_media_module() || self.player.slide.to > 0.5 && !self.player_covered())
    }

    fn player_moves(&self, now: u64) -> bool {
        let p = &self.player;
        p.slide.running(now) || p.slide.value(now) > 0.01 && (p.fade.running(now) || p.pop.running(now) || p.glow.iter().any(|g| g.running(now)))
    }

    /// Laufen die Säulen (noch)?
    fn bars_run(&self) -> bool {
        self.settings.bool("anim.enabled") && (self.player_plays() || self.player.bars.iter().any(|b| b[0] > 0.004 || b[2] > 0.004))
    }

    pub(super) fn player_deadline(&self) -> Option<u64> {
        if self.player.show.is_none() || self.player_resting() {
            return None;
        }
        let card = self.player.slide.to > 0.5 && !self.player_covered();
        let bar = self.has_media_module() && self.control.media.is_some();
        let run = self.bars_run();
        [
            (card && (run || self.player_plays())).then_some(if run { self.player.next } else { self.player.second + 1000 }),
            (bar && run).then_some(self.player.next_bar),
            (self.player.slide.to > 0.5 && !self.player_plays()).then_some(self.player.stopped + PAUSED),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Einmal je Durchlauf. Gibt zurück, ob gerade eine Bewegung läuft.
    pub(super) fn player_tick(&mut self, now: u64) -> bool {
        if self.player.show.is_none() || self.player_resting() {
            return false;
        }
        self.player_slide(now);
        let moves = self.player_moves(now);
        if moves {
            self.add_damage(self.player_area());
        } else if self.player.slide.to < 0.5 && self.player.slide.value(now) <= 0.01 && self.control.media.is_none() && !self.bars_run() {
            self.player = Player { levels: self.player.levels.clone(), ..Player::default() };
            return false;
        }
        let run = self.bars_run();
        let card = self.player.slide.value(now) > 0.01 && !self.player_covered();
        // Immer nur eins von beidem je Bild: sonst müsste alles dazwischen mit neu gezeichnet werden
        let free = self.damage.is_empty();
        if run && now >= self.player.next && (card || self.has_media_module()) {
            if free || moves {
                self.player_bars(now);
                self.player.next = now + 33;
                if card {
                    let second = now >= self.player.second + 1000;
                    let r = self.player_rect();
                    let e = self.player_eq(r);
                    self.add_damage(if second { r } else { e.inset(-self.px(4.0)) });
                    if second {
                        self.player.second = now;
                    }
                    return moves;
                }
            } else {
                self.player.next = now + 6;
            }
        } else if card && !run && self.player_plays() && now >= self.player.second + 1000 {
            // Ohne Animationen: nur die Zeit
            self.player.second = now;
            self.add_damage(self.player_rect());
        }
        if run && self.has_media_module() && self.control.media.is_some() && now >= self.player.next_bar {
            if self.damage.is_empty() {
                self.player.next_bar = now + 80;
                let r = self.bar_items().iter().find(|i| i.kind == BarKind::Media).map(|i| i.rect);
                self.add_damage(r.unwrap_or_default());
            } else {
                self.player.next_bar = now + 6;
            }
        }
        moves
    }

    /// Jede Säule hängt an einer Feder und fällt weich zurück; die Spitze bleibt kurz oben
    fn player_bars(&mut self, now: u64) {
        let (v, n) = self.player.levels.lock().map(|l| (l.v, l.n)).unwrap_or(([0.0; BANDS], 0));
        if n != self.player.seen.0 {
            self.player.seen = (n, now);
        }
        let heard = n > 0 && now < self.player.seen.1 + 700;
        let playing = self.player_plays();
        let t = (now % 3_600_000) as f32 / 1000.0;
        for (i, b) in self.player.bars.iter_mut().enumerate() {
            let x = i as f32;
            let goal = match (playing, heard) {
                (false, _) => 0.0,
                (_, true) => v[i],
                // Es lässt sich nicht mithören: ruhige Welle statt erfundener Ausschläge
                _ => 0.16 + 0.08 * (t * 1.7 + x * 0.35).sin() + 0.05 * (t * 1.1 - x * 0.21).sin(),
            };
            for _ in 0..4 {
                let dt = 0.00825;
                let (k, d) = if goal > b[0] { (900.0, 46.0) } else { (170.0, 25.0) };
                b[1] += ((goal - b[0]) * k - b[1] * d) * dt;
                b[0] = (b[0] + b[1] * dt).clamp(0.0, 1.0);
                b[3] -= 1.5 * dt;
                b[2] += b[3] * dt;
            }
            if b[2] <= b[0] {
                (b[2], b[3]) = (b[0], 0.12);
            }
            if goal == 0.0 && b[0] < 0.004 {
                *b = if b[2] < 0.02 { [0.0; 4] } else { [0.0, 0.0, b[2], b[3].min(0.0)] };
            }
        }
    }

    // ------------------------------------------------------------ Zeiger

    pub(super) fn player_hot(&self, x: f32, y: f32) -> bool {
        self.player_button_at(x, y).is_some()
    }

    fn player_button_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.player.slide.to < 0.5 || self.player.show.is_none() {
            return None;
        }
        self.player_buttons(self.player_rect()).iter().position(|b| b.contains(x as i32, y as i32)).filter(|&i| self.player_can(i))
    }

    fn player_can(&self, i: usize) -> bool {
        self.control.media.as_ref().is_some_and(|m| [m.prev, true, m.next][i])
    }

    pub(super) fn player_motion(&mut self, x: f32, y: f32) {
        let free = self.player.show.is_some() && matches!(self.overlay, Overlay::None) && !self.player_resting() && self.window_at(x, y).is_none();
        let hover = if free { self.player_button_at(x, y) } else { None };
        if hover != self.player.hover {
            let (now, ms) = (self.now(), self.anim_ms(220));
            for i in 0..3 {
                self.player.glow[i].go(if hover == Some(i) { 1.0 } else { 0.0 }, now, ms, anim::FLUID);
            }
            self.player.hover = hover;
            self.add_damage(self.player_rect());
        }
    }

    /// Klick auf den freien Desktop. `true`: er galt der Karte
    pub(super) fn player_click(&mut self, x: f32, y: f32) -> bool {
        if self.player.slide.to < 0.5 || self.player.show.is_none() || !self.player_rect().contains(x as i32, y as i32) {
            return false;
        }
        if let Some(i) = self.player_button_at(x, y) {
            self.player_send(i);
        }
        true
    }

    fn player_send(&mut self, i: usize) {
        if !self.player_can(i) {
            return;
        }
        if i == 1 {
            // Gleich zeigen; die Antwort der App bestätigt es
            let now = self.now();
            if let Some(m) = &mut self.control.media {
                let pos = m.position(now);
                (m.pos, m.at, m.playing) = (pos, now, !m.playing);
            }
            self.player_changed();
        }
        self.actions.push(Action::Media(WHAT[i]));
    }

    // ------------------------------------------------------------ Karte zeichnen

    /// Karte ohne Bewegliches, ringsum durchsichtig (Rand für den Schatten)
    fn player_base(&mut self, r: Rect, m: &Media, edge: i32) -> Image {
        let s = self.s;
        let rad = 22.0 * s;
        // Glas über dem Hintergrundbild
        let mut wall = Image::new(self.w, self.h);
        let near = r.inset(-self.px(60.0)).intersect(&Rect::new(0, 0, self.w, self.h));
        for y in near.y..near.bottom() {
            let at = (y * self.w + near.x) as usize;
            if let Some(src) = self.wallpaper.px.get(at..at + near.w as usize) {
                wall.px[at..at + near.w as usize].copy_from_slice(src);
            }
        }
        let mut cv = wall.canvas();
        glass::panel(&mut cv, r, rad, &self.pal, true);
        // Hauch der Farben des Covers
        let (a, b) = self.player.colors;
        cv.fill_rrect(r, rad, &Paint::VGradient(vec![(0.0, a.with_alpha(0.10)), (1.0, b.with_alpha(0.16))]), true);
        let sz = self.px(64.0);
        let c = Rect::new(r.x + self.px(16.0), r.y + self.px(16.0), sz, sz);
        let shape = RRect::new(c.x as f32, c.y as f32, sz as f32, sz as f32, 13.0 * s, true);
        match m.art.as_ref() {
            Some(img) => {
                cv.shadow(c, 13.0 * s, 14.0 * s, 4.0 * s, Color::BLACK.with_alpha(0.35));
                blit_rounded(&mut cv, &lucent_ui::wallpaper::cover(img, sz, sz), c, &shape, 13.0 * s, true, false);
            }
            None => {
                cv.fill_rrect(c, 13.0 * s, &Paint::VGradient(vec![(0.0, a), (1.0, b)]), true);
                let isz = self.px(30.0);
                self.icons.draw(&mut cv, Icon::Music, c.x + (sz - isz) / 2, c.y + (sz - isz) / 2, isz, Color::WHITE);
            }
        }
        let title = if m.title.is_empty() { &m.app } else { &m.title };
        let sub = if m.artist.is_empty() { &m.app } else { &m.artist };
        let tx = (c.right() + self.px(14.0)) as f32;
        let maxw = self.player_buttons(r)[0].x as f32 - 8.0 * s - tx;
        if let Some(f) = self.fonts.bold() {
            f.draw(&mut cv, tx, c.y as f32 + 27.0 * s, &f.ellipsize(title, 15.5 * s, maxw), 15.5 * s, self.pal.text);
        }
        if let Some(f) = self.fonts.ui() {
            f.draw(&mut cv, tx, c.y as f32 + 47.0 * s, &f.ellipsize(sub, 13.0 * s, maxw), 13.0 * s, self.pal.fg.with_alpha(0.68));
        }
        // Ausschneiden und auf einen Schatten setzen
        let mut out = Image::new(r.w + 2 * edge, r.h + 2 * edge);
        let inner = Rect::new(edge, edge, r.w, r.h);
        out.canvas().shadow(inner, rad, 26.0 * s, 8.0 * s, Color::BLACK.with_alpha(0.34));
        let card = wall.crop(r);
        let shape = RRect::new(edge as f32, edge as f32, r.w as f32, r.h as f32, rad, true);
        blit_rounded(&mut out.canvas(), &card, inner, &shape, rad, true, false);
        out
    }

    /// Unter den Fenstern, gleich über dem Hintergrundbild
    pub(super) fn draw_player(&mut self, cv: &mut Canvas, now: u64) {
        let t = self.player.slide.value(now);
        let Some(m) = self.player.show.clone().filter(|_| t > 0.005) else { return };
        let area = self.player_area();
        if !area.overlaps(&cv.clip()) {
            return;
        }
        let (s, home, edge) = (self.s, self.player_rect(), self.px(34.0));
        let base = match self.player.base.take() {
            Some(b) => b,
            None => self.player_base(home, &m, edge),
        };
        let r = home.translate((-(home.right() + edge) as f32 * (1.0 - t)).round() as i32, 0);
        let show = t.clamp(0.0, 1.0);
        let fade = self.player.fade.value(now).clamp(0.0, 1.0);
        match self.player.old.as_ref().filter(|_| fade < 0.995) {
            Some(old) => {
                cv.draw_image(old, r.x - edge, r.y - edge, show);
                cv.draw_image(&base, r.x - edge, r.y - edge, show * fade);
            }
            None => {
                cv.draw_image(&base, r.x - edge, r.y - edge, show);
                self.player.old = None;
            }
        }
        self.player.base = Some(base);
        // Tasten
        let b = self.player_buttons(r);
        let pop = self.player.pop.value(now);
        for (i, icon) in [Icon::Prev, if m.playing { Icon::Pause } else { Icon::Play }, Icon::Next].into_iter().enumerate() {
            let g = self.player.glow[i].value(now).clamp(0.0, 1.2);
            let (cx, cy) = (b[i].x as f32 + b[i].w as f32 / 2.0, b[i].y as f32 + b[i].h as f32 / 2.0);
            let ink = self.pal.fg.with_alpha(show * if self.player_can(i) { 1.0 } else { 0.28 });
            if i == 1 {
                cv.fill_circle(cx, cy, b[i].w as f32 / 2.0 * (1.0 + 0.07 * g), self.pal.fg.with_alpha(show * (0.13 + 0.10 * g)));
            } else if g > 0.01 {
                cv.fill_circle(cx, cy, b[i].w as f32 / 2.0 * (0.8 + 0.2 * g), self.pal.fg.with_alpha(show * 0.14 * g));
            }
            let isz = self.px(if i == 1 { 20.0 * pop } else { 18.0 } * (1.0 + 0.06 * g)).max(2);
            self.icons.draw(cv, icon, (cx - isz as f32 / 2.0).round() as i32, (cy - isz as f32 / 2.0).round() as i32, isz, ink);
        }
        self.draw_eq(cv, self.player_eq(r), show);
        if m.len > 0 {
            let pos = m.position(now).min(m.len);
            let y = r.y + self.px(152.0);
            let bar = Rect::new(r.x + self.px(16.0), y, r.w - self.px(32.0), self.px(4.0).max(2));
            let rad = bar.h as f32 / 2.0;
            cv.fill_rrect(bar, rad, &Paint::Solid(self.pal.fg.with_alpha(0.16 * show)), false);
            let w = bar.w as f64 * pos as f64 / m.len as f64;
            if w >= 1.0 {
                cv.fill_rrect(Rect::new(bar.x, bar.y, (w as i32).max(bar.h), bar.h), rad, &Paint::Solid(self.player.colors.0.mix(self.pal.fg, 0.35).with_alpha(show)), false);
            }
            if let Some(f) = self.fonts.ui() {
                let (size, ink) = (11.0 * s, self.pal.fg.with_alpha(0.6 * show));
                let (a, e) = (minutes(pos), minutes(m.len));
                let base = (y + self.px(18.0)) as f32;
                f.draw(cv, bar.x as f32, base, &a, size, ink);
                f.draw(cv, bar.right() as f32 - f.measure(&e, size), base, &e, size, ink);
            }
        }
    }

    /// Säulen mit Farbverlauf, Schein, fallenden Spitzen und Spiegelung
    fn draw_eq(&self, cv: &mut Canvas, e: Rect, show: f32) {
        if !e.overlaps(&cv.clip()) {
            return;
        }
        let (a, b) = self.player.colors;
        let step = e.w as f32 / BANDS as f32;
        let w = (step * 0.64).max(1.5);
        let mirror = e.h as f32 * 0.17;
        let floor = e.bottom() as f32 - mirror;
        let room = e.h as f32 - mirror - 4.0 * self.s;
        for (i, v) in self.player.bars.iter().enumerate() {
            let x = e.x as f32 + i as f32 * step + (step - w) / 2.0;
            let col = a.mix(b, i as f32 / (BANDS - 1) as f32);
            let h = (v[0] * room).max(w * 0.6);
            let light = col.mix(Color::WHITE, 0.45);
            if v[0] > 0.25 {
                cv.fill_rrect_f(x - w * 0.45, floor - h - w * 0.4, w * 1.9, h + w * 0.4, w * 0.9, &Paint::Solid(col.with_alpha(0.16 * v[0] * show)), false);
            }
            cv.fill_rrect_f(x, floor - h, w, h, w / 2.0, &Paint::VGradient(vec![(0.0, light.with_alpha(show)), (1.0, col.with_alpha(0.72 * show))]), false);
            let r = (h * 0.32).min(mirror - 1.0);
            cv.fill_rrect_f(x, floor + 2.0 * self.s, w, r, (w / 2.0).min(r / 2.0), &Paint::VGradient(vec![(0.0, col.with_alpha(0.26 * show)), (1.0, col.with_alpha(0.03 * show))]), false);
            if v[2] > v[0] + 0.03 {
                cv.fill_rrect_f(x, floor - v[2] * room - 2.0 * self.s, w, 2.0 * self.s, self.s, &Paint::Solid(light.with_alpha(0.9 * show)), false);
            }
        }
    }

    // ------------------------------------------------------------ Modul in der Leiste

    fn media_label(&self) -> Option<String> {
        let m = self.control.media.as_ref()?;
        Some(match (m.title.is_empty(), m.artist.is_empty()) {
            (true, _) => m.app.clone(),
            (_, true) => m.title.clone(),
            _ => format!("{} – {}", m.title, m.artist),
        })
    }

    /// Breite des Moduls; None: es läuft nichts
    pub(super) fn media_width(&self, k: f32) -> Option<i32> {
        let t = self.media_label()?;
        let w = self.fonts.ui().map_or(80.0, |f| f.measure(&t, 12.5 * self.s * k)).min(170.0 * self.s * k);
        Some(w.ceil() as i32 + self.bpx(9.0 + 20.0 + 7.0 + 6.0 + 3.0 * 24.0 + 4.0, k))
    }

    /// Tasten im Modul
    fn media_spots(&self, r: Rect, k: f32) -> [Rect; 3] {
        let w = self.bpx(24.0, k);
        [3, 2, 1].map(|n| Rect::new(r.right() - self.bpx(4.0, k) - n * w, r.y, w, r.h))
    }

    /// Klick ins Modul. `false`: neben den Tasten, dann öffnet sich das Kontrollzentrum
    pub(super) fn media_press(&mut self, r: Rect, x: f32, k: f32) -> bool {
        match self.media_spots(r, k).iter().position(|b| (b.x..b.right()).contains(&(x as i32))) {
            Some(i) => {
                self.player_send(i);
                true
            }
            None => false,
        }
    }

    pub(super) fn draw_media_module(&mut self, cv: &mut Canvas, r: Rect, ink: Color, k: f32) {
        let (Some(t), Some(m)) = (self.media_label(), self.control.media.clone()) else { return };
        let s = self.s * k;
        let cy = r.y as f32 + r.h as f32 / 2.0;
        // Kleiner Equalizer: je Säule ein Stück des Spektrums
        let (w, gap, high) = (2.6 * s, 1.5 * s, 14.0 * s);
        let x0 = r.x as f32 + 9.0 * s;
        let (a, b) = self.player.colors;
        for i in 0..MINI {
            let part = &self.player.bars[i * 7..(i * 7 + 7).min(BANDS)];
            let v = part.iter().map(|b| b[0]).sum::<f32>() / part.len() as f32;
            let h = (v * 1.25).min(1.0) * (high - w) + w;
            let col = if m.playing { a.mix(b, i as f32 / 4.0).mix(ink, 0.25) } else { ink.mul_alpha(0.6) };
            cv.fill_rrect_f(x0 + i as f32 * (w + gap), cy - h / 2.0, w, h, w / 2.0, &Paint::Solid(col.mul_alpha(ink.a)), false);
        }
        let spots = self.media_spots(r, k);
        if let Some(f) = self.fonts.ui() {
            let size = 12.5 * s;
            let x = r.x as f32 + 36.0 * s;
            let maxw = spots[0].x as f32 - 5.0 * s - x;
            f.draw(cv, x, cy + (f.ascent(size) + f.descent(size)) / 2.0, &f.ellipsize(&t, size, maxw), size, ink);
        }
        for (i, icon) in [Icon::Prev, if m.playing { Icon::Pause } else { Icon::Play }, Icon::Next].into_iter().enumerate() {
            let sz = self.bpx(14.0, k);
            let on = self.player_can(i);
            self.icons.draw(cv, icon, spots[i].x + (spots[i].w - sz) / 2, cy as i32 - sz / 2, sz, ink.mul_alpha(if on { 0.95 } else { 0.3 }));
        }
    }

    /// Vorschau: Lied mit Ausschlägen wie bei echter Musik
    pub fn preview_player(&mut self, playing: bool) {
        let art = lucent_ui::wallpaper::render("abendrot", 160, 160);
        let m = Media { app: "Spotify".into(), title: "Nachtfahrt".into(), artist: "Lichtermeer".into(), playing, next: true, prev: true, len: 214_000, pos: 83_000, at: self.now(), art: Some(Arc::new(art)) };
        self.control_media(Some(m));
        (self.player.slide, self.player.fade, self.player.pop) = (Anim::fixed(1.0), Anim::fixed(1.0), Anim::fixed(1.0));
        for (i, b) in self.player.bars.iter_mut().enumerate() {
            let x = i as f32;
            let v = (0.86 - 0.013 * x) * (0.62 + 0.38 * (x * 0.9).sin() * (x * 0.37 + 1.0).cos()).abs();
            *b = if playing { [v, 0.0, (v + 0.10).min(1.0), 0.0] } else { [0.0; 4] };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> Desktop {
        let mut d = Desktop::new(1920, 1080, "../work/fonts");
        d.lock = None;
        d.clock_text = "x".into();
        let mut f = Image::new(1920, 1080);
        let r = d.take_damage();
        d.render(&mut f.canvas(), r, 0);
        d
    }

    fn song(playing: bool) -> Media {
        Media { app: "Firefox".into(), title: "Nachtfahrt".into(), artist: "Lichtermeer".into(), playing, next: true, prev: false, len: 200_000, pos: 5_000, at: 0, art: None }
    }

    fn run(d: &mut Desktop, from: u64, to: u64) -> (u32, i64) {
        let mut f = Image::new(1920, 1080);
        let (mut now, mut n, mut px) = (from, 0, 0i64);
        while now < to {
            now += 8;
            d.animating(now);
            if d.has_damage() {
                let r = d.take_damage();
                d.render(&mut f.canvas(), r, now);
                n += 1;
                px += r.w as i64 * r.h as i64;
            }
        }
        (n, px / n.max(1) as i64)
    }

    #[test]
    fn karte_kommt_und_geht() {
        let mut d = desk();
        assert!(d.player_deadline().is_none() && !d.listening());
        assert!(!d.bar_items().iter().any(|i| i.kind == BarKind::Media), "ohne Musik kein Modul");
        d.control_media(Some(song(true)));
        assert!(d.bar_items().iter().any(|i| i.kind == BarKind::Media) && d.listening());
        run(&mut d, 0, 1500);
        assert!(d.player.slide.value(1500) > 0.99);
        // Tasten: Zurück geht bei diesem Lied nicht
        let b = d.player_buttons(d.player_rect());
        let mid = |r: Rect| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        assert!(d.player_click(mid(b[0]).0, mid(b[0]).1) && d.actions.iter().all(|a| !matches!(a, Action::Media(_))));
        assert!(d.player_click(mid(b[1]).0, mid(b[1]).1) && d.actions.contains(&Action::Media("PlayPause")));
        assert!(!d.control.media.as_ref().unwrap().playing && !d.listening());
        // Pause: bleibt zwei Minuten stehen, die Säulen kommen zur Ruhe und dann kostet es nichts
        run(&mut d, 1500, 9000);
        assert_eq!(d.player_deadline(), Some(d.player.stopped + PAUSED));
        assert!(d.player.slide.to > 0.5);
        let end = d.player.stopped + PAUSED;
        run(&mut d, end, end + 1500);
        assert!(d.player.slide.value(d.clock) < 0.01);
        // Programm beendet: alles weg
        d.control_media(None);
        run(&mut d, 140_000, 145_000);
        assert!(d.player.show.is_none() && d.player_deadline().is_none());
    }

    #[test]
    fn aufwand_und_ruhe() {
        let mut d = desk();
        d.control_media(Some(song(true)));
        run(&mut d, 0, 2000);
        let t = std::time::Instant::now();
        let (n, area) = run(&mut d, 2000, 12_000);
        eprintln!("Player: {} Bilder/s, {:.1} % der Fläche je Bild, {:.2} % eines Kerns", n / 10, area as f32 / 20736.0, t.elapsed().as_secs_f32() * 10.0);
        assert!(n < 500 && area < 1920 * 1080 / 20, "{n} {area}");
        // Großes Fenster davor: nur noch das Modul oben
        let id = d.add_window("Dateien", "files", 900, 560, true, 0);
        d.set_tile(id, Tile::Max);
        run(&mut d, 12_000, 14_000);
        let (n, _) = run(&mut d, 14_000, 16_000);
        assert!(n < 40, "{n}");
        // Sperrbildschirm und Spiel: gar nichts, auch kein Mithören
        d.lock(false, 16_000, false);
        assert!(d.player_deadline().is_none() && !d.listening());
    }

    #[test]
    fn ausgeschaltet() {
        let mut d = desk();
        d.settings.set("media.desktop", "false");
        d.settings.set("bar.menu_layout", "logo,flex,clock");
        d.control_media(Some(song(true)));
        run(&mut d, 0, 1000);
        assert!(!d.listening() && d.player.slide.value(1000) < 0.01 && !d.player_click(100.0, 1000.0));
    }
}
