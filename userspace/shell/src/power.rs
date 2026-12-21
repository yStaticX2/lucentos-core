//! Ausschalten und Neustart mit kurzer Bedenkzeit: Der Desktop wird unscharf, ein Ring zählt
//! drei Sekunden herunter, „Abbrechen“ oder Escape halten alles an. Dazu der weiche Schleier
//! (`Fog`), den auch das App-Register benutzt.

use super::*;

/// Bedenkzeit vor dem Ausschalten
pub(super) const WAIT_MS: u64 = 3000;

/// Weichgezeichnetes Standbild des Desktops, das sanft über alles gelegt wird
#[derive(Default)]
pub(super) struct Fog {
    img: Option<Image>,
}

impl Fog {
    /// Noch kein Bild? Dann jetzt vom fertig gezeichneten Bildschirm nehmen (nur bei vollem Bild).
    pub(super) fn ensure(&mut self, cv: &mut Canvas) -> bool {
        if self.img.is_some() {
            return true;
        }
        let full = cv.bounds();
        if cv.clip() != full {
            return false;
        }
        let shot = cv.snapshot(full);
        let (w, h) = (full.w, full.h);
        let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
        let mut small = Image::new(sw, sh);
        small.canvas().draw_image_scaled(&shot, Rect::new(0, 0, sw, sh), 1.0);
        for _ in 0..3 {
            glass::box_blur(&mut small, 5);
        }
        let mut img = Image::new(w, h);
        {
            let mut c = img.canvas();
            c.draw_image_scaled(&small, Rect::new(0, 0, w, h), 1.0);
            c.fill_rect(Rect::new(0, 0, w, h), Color::rgba(10, 8, 26, 0.38));
        }
        self.img = Some(img);
        true
    }

    /// Schleier mit Deckkraft `t` (0 … 1) über den Bereich legen
    pub(super) fn draw(&self, cv: &mut Canvas, t: f32) {
        let Some(img) = &self.img else { return };
        if t >= 0.999 {
            cv.copy_image(img, 0, 0);
        } else if t > 0.001 {
            cv.draw_image(img, 0, 0, t);
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.img.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Off,
    Reboot,
    Bios,
}

pub(super) struct Countdown {
    pub(super) what: Power,
    start: u64,
    /// Auftauchen (0 → 1) und Verschwinden
    pop: Anim,
    closing: bool,
    /// Kurzes Hüpfen des Symbols bei jeder vollen Sekunde
    bump: Anim,
    sec: u64,
    fired: Option<u64>,
    fog: Fog,
}

impl Countdown {
    pub(super) fn new(what: Power, now: u64, ms: u64) -> Countdown {
        let mut pop = Anim::fixed(0.0);
        pop.go(1.0, now, ms, anim::SPRING);
        Countdown { what, start: now, pop, closing: false, bump: Anim::fixed(0.0), sec: 3, fired: None, fog: Fog::default() }
    }

    fn progress(&self, now: u64) -> f32 {
        (now.saturating_sub(self.start) as f32 / WAIT_MS as f32).clamp(0.0, 1.0)
    }

    /// Sichtbarkeit (Schleier und Ring)
    fn shown(&self, now: u64) -> f32 {
        self.pop.value(now).clamp(0.0, 1.0)
    }
}

/// Bogen als Maske: Ring mit Radius `rad` und Breite `w`, von oben im Uhrzeigersinn bis `part`
fn arc_mask(size: i32, rad: f32, w: f32, part: f32) -> Vec<u8> {
    let c = size as f32 / 2.0;
    let end = part.clamp(0.0, 1.0) * std::f32::consts::TAU;
    // Runde Enden: Mittelpunkte der Kappen
    let cap = |a: f32| (c + rad * a.sin(), c - rad * a.cos());
    let (c0, c1) = (cap(0.0), cap(end));
    let mut m = vec![0u8; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let ring = (w / 2.0 + 0.5 - (d - rad).abs()).clamp(0.0, 1.0);
            let mut a = dx.atan2(-dy);
            if a < 0.0 {
                a += std::f32::consts::TAU;
            }
            let mut cov = if a <= end { ring } else { 0.0 };
            if part > 0.0 {
                for (px, py) in [c0, c1] {
                    let e = (w / 2.0 + 0.5 - ((x as f32 + 0.5 - px).hypot(y as f32 + 0.5 - py))).clamp(0.0, 1.0);
                    cov = cov.max(e);
                }
            }
            m[(y * size + x) as usize] = (cov * 255.0) as u8;
        }
    }
    m
}

impl Desktop {
    /// Ausschalten, Neustart oder Neustart ins BIOS gewünscht: erst die Bedenkzeit zeigen
    pub fn ask_power(&mut self, what: Power, now: u64) {
        if self.countdown.as_ref().is_some_and(|c| !c.closing && c.what == what) {
            return;
        }
        self.close_overlay(now);
        self.close_register(now, false);
        self.countdown = Some(Countdown::new(what, now, self.anim_ms(420)));
        self.damage_all();
    }

    pub(super) fn countdown_open(&self) -> bool {
        self.countdown.as_ref().is_some_and(|c| !c.closing)
    }

    fn cancel_power(&mut self, now: u64) {
        let ms = self.anim_ms(260);
        if let Some(c) = &mut self.countdown {
            if c.fired.is_none() {
                c.closing = true;
                c.pop.go(0.0, now, ms, anim::EXIT);
                self.damage_all();
            }
        }
    }

    /// Je Bild: Sekunden zählen, nach drei Sekunden ausführen. true = weitere Bilder nötig.
    pub(super) fn countdown_tick(&mut self, now: u64) -> bool {
        let ms = self.anim_ms(320);
        let Some(c) = &mut self.countdown else { return false };
        if c.closing && !c.pop.running(now) {
            self.countdown = None;
            self.damage_all();
            return true;
        }
        if !c.closing && c.fired.is_none() {
            let left = (WAIT_MS.saturating_sub(now.saturating_sub(c.start))).div_ceil(1000);
            if left < c.sec && left > 0 {
                c.sec = left;
                c.bump = Anim::new(0.0, 0.0, 0.006, now, ms, anim::SPRING);
            }
            if now >= c.start + WAIT_MS {
                c.fired = Some(now);
                let what = c.what;
                self.actions.push(Action::PowerNow(what));
            }
        }
        // Hat es nicht geklappt (z. B. BIOS lehnt ab), verschwindet die Anzeige wieder
        if c.fired.is_some_and(|t| now > t + 8000) {
            c.fired = None;
            c.closing = true;
            c.pop.go(0.0, now, ms, anim::EXIT);
        }
        self.damage_all();
        true
    }

    /// Klick oder Taste während der Bedenkzeit. true = verbraucht.
    pub(super) fn countdown_input(&mut self, click: Option<(f32, f32)>, key: Option<Key>, now: u64) -> bool {
        if !self.countdown_open() {
            return false;
        }
        let hit = click.is_some_and(|(x, y)| self.countdown_geo().2.contains(x as i32, y as i32));
        if hit || key == Some(Key::Escape) {
            self.cancel_power(now);
        }
        true
    }

    /// Ring, Mitte des Rings, Knopf
    fn countdown_geo(&self) -> (Rect, (i32, i32), Rect) {
        let size = self.px(132.0);
        let cx = self.w / 2;
        let top = (self.h as f32 * 0.46) as i32 - self.px(120.0);
        let ring = Rect::new(cx - size / 2, top, size, size);
        let (bw, bh) = (self.px(150.0), self.px(42.0));
        let btn = Rect::new(cx - bw / 2, ring.bottom() + self.px(96.0), bw, bh);
        (ring, (cx, top + size / 2), btn)
    }

    /// Schleier unter der Anzeige; true = deckt alles ab (darunter muss nichts gezeichnet werden)
    pub(super) fn countdown_covers(&self, now: u64) -> bool {
        self.countdown.as_ref().is_some_and(|c| c.fog.ready() && !c.closing && c.shown(now) >= 0.999)
    }

    pub(super) fn draw_countdown(&mut self, cv: &mut Canvas, now: u64) {
        let Some(c) = &mut self.countdown else { return };
        if !c.fog.ensure(cv) {
            self.damage_all();
            return;
        }
        let t = c.shown(now);
        let (what, p, bump, fired) = (c.what, c.progress(now), c.bump.value(now), c.fired.is_some());
        c.fog.draw(cv, t);
        if t <= 0.01 {
            return;
        }
        let (ring, (cx, cy), btn) = self.countdown_geo();
        let s = self.s;
        let scale = 0.85 + 0.15 * self.countdown.as_ref().map_or(0.0, |c| c.pop.value(now));
        let k = |v: i32| (v as f32 * scale).round() as i32;
        let alpha = (t * 1.4).min(1.0);
        // Ring: Spur und Fortschritt
        let size = k(ring.w);
        let (rx, ry) = (cx - size / 2, cy - size / 2);
        let (rad, wid) = (58.0 * s * scale, 6.0 * s * scale);
        let track = arc_mask(size, rad, wid, 1.0);
        cv.draw_mask(&track, size, size, rx, ry, Color::WHITE.with_alpha(0.16 * alpha));
        let arc = arc_mask(size, rad, wid, p);
        cv.draw_mask(&arc, size, size, rx, ry, Color::WHITE.with_alpha(0.95 * alpha));
        // Symbol in der Mitte; beim Neustart dreht sich der Pfeil einmal herum
        let icon = match what {
            Power::Off => Icon::Power,
            Power::Reboot => Icon::Restart,
            Power::Bios => Icon::Cpu,
        };
        let isz = k((self.px(44.0) as f32 * (1.0 + 0.8 * bump)) as i32).max(2);
        let ic = Color::WHITE.with_alpha(alpha);
        if what == Power::Reboot {
            let mut img = Image::new(isz, isz);
            self.icons.draw(&mut img.canvas(), icon, 0, 0, isz, ic);
            draw_rotated(cv, &img, cx, cy, p * std::f32::consts::TAU);
        } else {
            self.icons.draw(cv, icon, cx - isz / 2, cy - isz / 2, isz, ic);
        }
        let Some(f) = self.fonts.ui() else { return };
        let b = self.fonts.bold().unwrap_or(f);
        let title = match what {
            Power::Off => "Ausschalten",
            Power::Reboot => "Neu starten",
            Power::Bios => "Neustart ins BIOS",
        };
        let left = (3.0 - p * 3.0).ceil() as i32;
        let sub = if fired { "Jetzt …".to_string() } else if left == 1 { "in 1 Sekunde".into() } else { format!("in {left} Sekunden") };
        let ty = cy + size / 2 + self.px(36.0);
        let (ts, ss) = (20.0 * s, 14.0 * s);
        b.draw(cv, cx as f32 - b.measure(title, ts) / 2.0, ty as f32, title, ts, Color::WHITE.with_alpha(alpha));
        f.draw(cv, cx as f32 - f.measure(&sub, ss) / 2.0, (ty + self.px(26.0)) as f32, &sub, ss, Color::rgba(222, 218, 245, alpha));
        if fired {
            return;
        }
        // Knopf „Abbrechen“: hell beim Darüberfahren
        let (px, py) = self.pointer;
        let hot = btn.contains(px as i32, py as i32);
        let r = btn.h as f32 / 2.0;
        cv.fill_rrect(btn, r, &Paint::Solid(Color::WHITE.with_alpha(if hot { 0.26 } else { 0.15 } * alpha)), true);
        cv.stroke_rrect(btn, r, 1.0, &Paint::Solid(Color::WHITE.with_alpha(0.28 * alpha)), true);
        let label = "Abbrechen";
        let ls = 15.0 * s;
        let base = btn.y as f32 + btn.h as f32 / 2.0 + (f.ascent(ls) + f.descent(ls)) / 2.0;
        f.draw(cv, btn.x as f32 + (btn.w as f32 - f.measure(label, ls)) / 2.0, base, label, ls, Color::WHITE.with_alpha(alpha));
    }
}

/// Bild um seine Mitte gedreht an (cx, cy) zeichnen (einfaches Abtasten, für kleine Symbole)
fn draw_rotated(cv: &mut Canvas, img: &Image, cx: i32, cy: i32, angle: f32) {
    let (sn, cs) = angle.sin_cos();
    let h = img.w.max(img.h);
    let clip = cv.clip();
    let (ox, oy) = (img.w as f32 / 2.0, img.h as f32 / 2.0);
    for y in -h..=h {
        for x in -h..=h {
            let (px, py) = (cx + x, cy + y);
            if !clip.contains(px, py) {
                continue;
            }
            // Rückwärts drehen: welcher Bildpunkt landet hier?
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (sx, sy) = (cs * fx + sn * fy + ox - 0.5, -sn * fx + cs * fy + oy - 0.5);
            // Bilinear zwischen vier Bildpunkten, damit Kanten weich bleiben
            let (x0, y0) = (sx.floor(), sy.floor());
            let (ax, ay) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            if x0 < -1 || y0 < -1 || x0 >= img.w || y0 >= img.h {
                continue;
            }
            let at = |x: i32, y: i32| -> [f32; 4] {
                if x < 0 || y < 0 || x >= img.w || y >= img.h {
                    return [0.0; 4];
                }
                let p = img.px[(y * img.w + x) as usize];
                [(p >> 24) as f32, (p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32]
            };
            let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
            let mut o = [0u32; 4];
            for k in 0..4 {
                let top = a[k] + (b[k] - a[k]) * ax;
                let bot = c[k] + (d[k] - c[k]) * ax;
                o[k] = (top + (bot - top) * ay).round().clamp(0.0, 255.0) as u32;
            }
            if o[0] == 0 {
                continue;
            }
            // vormultipliert: Farbe darf die Deckkraft nicht übersteigen
            let src = o[0] << 24 | o[1].min(o[0]) << 16 | o[2].min(o[0]) << 8 | o[3].min(o[0]);
            let i = (py * cv.stride + px) as usize;
            cv.px[i] = lucent_ui::canvas::blend(cv.px[i], src);
        }
    }
}
