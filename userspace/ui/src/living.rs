//! Lebendige Hintergründe: ein stehendes Bild, in dem sich einzelne Stellen bewegen.
//!
//! Damit das fast nichts kostet, wird nie das ganze Bild gerechnet, sondern nur das Stück mit der
//! Katze, der Uhr oder dem Feuer – und auch das nur, wenn sich dort sichtbar etwas ändert.
//! Was sich wo bewegt, steht bei eigenen Szenen im Programm und bei fertigen Bildern als Text
//! in der PNG-Datei (Abschnitt „viTr“). Alle Angaben zählen in Punkten des Originalbilds.

use crate::air::Air;
use crate::anim::{Anim, FLUID, SHAKE, SOFT};
use crate::canvas::{lerp_px, Color, Image, Rect};
use crate::path::{Path, Poly};
use crate::raster::Pt;

/// Was ein Stück der Katze tut
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Atmen: langsam auf und ab
    Breath,
    /// Schwanz: ab und zu ein ruhiger Schwenk
    Tail,
    /// Ohr: zuckt kurz
    Ear,
    /// Kopf: hebt sich ab und zu für ein paar Sekunden
    Head,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Weiche Verformung um einen Mittelpunkt; am Rand (rx, ry) ist sie null
    Move { kind: Kind, cx: f32, cy: f32, rx: f32, ry: f32, dx: f32, dy: f32 },
    /// Digitaluhr: Fläche, Anstieg nach rechts, Farbe der Ziffern, Farbe dahinter
    Digital { x: f32, y: f32, w: f32, h: f32, rise: f32, color: Color, back: Color },
    /// Zeiger einer runden Uhr
    Hands { cx: f32, cy: f32, r: f32, color: Color },
    /// Lampe zum Anklicken: Mitte und Reichweite des Lichts, Fläche für den Klick
    Lamp { cx: f32, cy: f32, r: f32, hit: [f32; 4] },
    /// Kaminfeuer
    Fire { x: f32, y: f32, w: f32, h: f32 },
}

/// Beschreibung aus einer Bilddatei lesen. Unbekannte Zeilen werden übergangen.
pub fn parse(text: &str) -> Vec<Part> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let Some(name) = w.next() else { continue };
        let rest: Vec<&str> = w.collect();
        let n: Vec<f32> = rest.iter().filter_map(|v| v.parse().ok()).filter(|v: &f32| v.is_finite() && v.abs() < 1e5).collect();
        let col = |i: usize| rest.iter().filter_map(|v| Color::hex(v).filter(|_| v.starts_with('#'))).nth(i);
        let kind = match name {
            "atem" => Some(Kind::Breath),
            "schwanz" => Some(Kind::Tail),
            "ohr" => Some(Kind::Ear),
            "kopf" => Some(Kind::Head),
            _ => None,
        };
        match (kind, name, &n[..]) {
            (Some(kind), _, &[cx, cy, rx, ry, dx, dy]) if rx >= 1.0 && ry >= 1.0 && rx < 2000.0 && ry < 2000.0 => out.push(Part::Move { kind, cx, cy, rx, ry, dx, dy }),
            (_, "uhr", &[x, y, w, h, rise]) if w >= 1.0 && h >= 1.0 => {
                if let (Some(color), Some(back)) = (col(0), col(1)) {
                    out.push(Part::Digital { x, y, w, h, rise, color, back });
                }
            }
            (_, "zeiger", &[cx, cy, r]) if r >= 1.0 => out.extend(col(0).map(|color| Part::Hands { cx, cy, r, color })),
            (_, "lampe", &[cx, cy, r, a, b, c, d]) if r >= 1.0 => out.push(Part::Lamp { cx, cy, r, hit: [a, b, c, d] }),
            _ => {}
        }
    }
    out.truncate(32);
    out
}

/// Lage des Originalbilds auf dem Bildschirm (füllend, mittig – wie `wallpaper::cover`)
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub k: f32,
    pub ox: f32,
    pub oy: f32,
}

impl Fit {
    pub fn cover(iw: i32, ih: i32, w: i32, h: i32) -> Fit {
        let k = (w as f32 / iw as f32).max(h as f32 / ih as f32);
        Fit { k, ox: (w as f32 - iw as f32 * k) / 2.0, oy: (h as f32 - ih as f32 * k) / 2.0 }
    }
    pub fn x(&self, v: f32) -> f32 {
        v * self.k + self.ox
    }
    pub fn y(&self, v: f32) -> f32 {
        v * self.k + self.oy
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, full: Rect) -> Rect {
        let (a, b) = (self.x(x0).floor() as i32, self.y(y0).floor() as i32);
        Rect::new(a, b, self.x(x1).ceil() as i32 - a, self.y(y1).ceil() as i32 - b).intersect(&full)
    }
}

struct Mover {
    kind: Kind,
    /// Mitte, Halbachsen und Weg in Bildschirmpunkten
    c: (f32, f32),
    r: (f32, f32),
    d: (f32, f32),
    a: Anim,
    /// Wann es das nächste Mal losgeht
    next: u64,
    phase: u8,
}

/// Fertig gemaltes Bild mit allem, was darin lebt
pub struct Painted {
    pub img: Image,
    pub parts: Vec<Part>,
    pub fit: Fit,
    /// Dasselbe Stück mit umgeschalteter Lampe
    pub other: Option<(Rect, Image)>,
    pub lamp_on: bool,
    /// Schnee, Regen und was sich sonst durch die Luft bewegt
    pub air: Vec<Air>,
}

pub struct Living {
    parts: Vec<Part>,
    fit: Fit,
    movers: Vec<Mover>,
    /// Stück mit der Katze, unbewegt
    cat: Option<(Rect, Image)>,
    /// Zuletzt gezeichnete Auslenkungen
    shown: Vec<f32>,
    fire: Option<(Rect, Image)>,
    fire_next: u64,
    lamp: Option<LampState>,
    clock: (u32, u32),
    /// Uhren unbewegt, zum Überschreiben
    clocks: Vec<(Rect, Image)>,
    seed: u32,
    air: Option<Sky>,
}

/// Bewegte Luft über dem sonst fertigen Bild
struct Sky {
    /// Bild ohne sie: hierauf arbeiten Katze, Uhr, Feuer und Lampe
    clean: Image,
    /// Stück, gezeigter Zeitpunkt, nächster Schritt
    list: Vec<(Air, u64, u64)>,
}

struct LampState {
    r: Rect,
    /// Bild ohne und mit Umschalten
    a: Image,
    b: Image,
    t: Anim,
    on_a: bool,
}

const BREATH_STEP: u64 = 90;
const MOVE_STEP: u64 = 33;
const FIRE_STEP: u64 = 100;

impl Living {
    /// Übernimmt das Bild als Ausgangslage. Die Uhrzeit fehlt noch: danach `set_time` aufrufen.
    pub fn new(p: &mut Painted, now: u64) -> Living {
        let full = Rect::new(0, 0, p.img.w, p.img.h);
        let fit = p.fit;
        let mut l = Living { parts: p.parts.clone(), fit, movers: Vec::new(), cat: None, shown: Vec::new(), fire: None, fire_next: now, lamp: None, clock: (99, 99), clocks: Vec::new(), seed: now as u32 | 1, air: None };
        let mut cat = Rect::default();
        for part in &p.parts {
            match *part {
                Part::Move { kind, cx, cy, rx, ry, dx, dy } => {
                    cat = cat.union(&fit.rect(cx - rx, cy - ry, cx + rx, cy + ry, full));
                    let k = fit.k;
                    let wait = 1500 + l.rand(6000) as u64;
                    let next = if kind == Kind::Breath { now + 300 } else { now + wait };
                    l.movers.push(Mover { kind, c: (fit.x(cx), fit.y(cy)), r: (rx * k, ry * k), d: (dx * k, dy * k), a: Anim::fixed(0.0), next, phase: 0 });
                }
                Part::Fire { x, y, w, h } => {
                    let r = fit.rect(x, y, x + w, y + h, full);
                    l.fire = (!r.is_empty()).then(|| (r, p.img.crop(r)));
                    if let Some((r, base)) = &l.fire {
                        // Auch ohne Bewegung brennt es
                        draw_fire(&mut p.img, *r, base, now);
                    }
                }
                Part::Digital { x, y, w, h, rise, .. } => {
                    let r = fit.rect(x - 1.0, y - rise.abs() - 1.0, x + w + 1.0, y + h + rise.abs() + 1.0, full);
                    l.clocks.push((r, p.img.crop(r)));
                }
                Part::Hands { cx, cy, r, .. } => {
                    let r = fit.rect(cx - r - 2.0, cy - r - 2.0, cx + r + 2.0, cy + r + 2.0, full);
                    l.clocks.push((r, p.img.crop(r)));
                }
                Part::Lamp { cx, cy, r, .. } => {
                    let other = p.other.take().or_else(|| dimmed(&p.img, fit, (cx, cy, r)));
                    l.lamp = other.map(|(r, b)| LampState { r, a: p.img.crop(r), b, t: Anim::fixed(0.0), on_a: p.lamp_on });
                }
            }
        }
        l.shown = vec![0.0; l.movers.len()];
        l.cat = (!cat.is_empty()).then(|| (cat, p.img.crop(cat)));
        if !p.air.is_empty() {
            let s = Sky { clean: p.img.clone(), list: std::mem::take(&mut p.air).into_iter().map(|a| (a, now, now)).collect() };
            s.list.iter().for_each(|a| a.0.draw(&mut p.img, now));
            l.air = Some(s);
        }
        l
    }

    /// Neues Bild derselben Szene (anderes Licht): Die Katze bewegt sich ohne Ruck weiter
    pub fn keep_moves(&mut self, old: Living) {
        if old.movers.len() == self.movers.len() {
            for (m, o) in self.movers.iter_mut().zip(old.movers) {
                (m.a, m.next, m.phase) = (o.a, o.next, o.phase);
            }
            self.shown.fill(f32::MAX);
        }
    }

    fn rand(&mut self, n: u32) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed % n.max(1)
    }

    pub fn lamp_on(&self) -> Option<bool> {
        self.lamp.as_ref().map(|l| l.on_a != (l.t.to > 0.5))
    }

    /// Liegt hier etwas zum Anklicken?
    pub fn hot(&self, x: f32, y: f32) -> bool {
        self.lamp_at(x, y) || self.cat_at(x, y)
    }

    fn lamp_at(&self, x: f32, y: f32) -> bool {
        self.parts.iter().any(|p| match *p {
            Part::Lamp { hit: [a, b, w, h], .. } => (self.fit.x(a)..self.fit.x(a + w)).contains(&x) && (self.fit.y(b)..self.fit.y(b + h)).contains(&y),
            _ => false,
        })
    }

    fn cat_at(&self, x: f32, y: f32) -> bool {
        self.movers.iter().any(|m| ((x - m.c.0) / m.r.0).hypot((y - m.c.1) / m.r.1) < 0.75)
    }

    /// Klick auf das Bild; true, wenn er etwas ausgelöst hat
    pub fn click(&mut self, x: f32, y: f32, now: u64) -> bool {
        if self.lamp_at(x, y) {
            if let Some(l) = &mut self.lamp {
                let to = 1.0 - l.t.to;
                l.t.go(to, now, 420, FLUID);
            }
            return true;
        }
        if self.cat_at(x, y) {
            // Gestreichelt: Ohren zucken, der Schwanz schwenkt, der Kopf kommt hoch
            for m in self.movers.iter_mut().filter(|m| m.kind != Kind::Breath && m.phase == 0) {
                m.next = now;
            }
            return true;
        }
        false
    }

    /// Ein Schritt. `visible` sagt, ob von einem Stück gerade etwas zu sehen ist.
    /// Gibt zurück, was sich im Bild geändert hat.
    pub fn step(&mut self, wall: &mut Image, now: u64, visible: &dyn Fn(Rect) -> bool) -> Rect {
        let Some(mut s) = self.air.take() else { return self.step_parts(wall, now, visible) };
        let dirty = self.step_parts(&mut s.clean, now, visible);
        for (a, shown, next) in &mut s.list {
            if now >= *next && visible(a.r) {
                (*shown, *next) = (now, now + a.step());
            }
        }
        let out = s.paint(wall, dirty, now);
        self.air = Some(s);
        out
    }

    fn step_parts(&mut self, wall: &mut Image, now: u64, visible: &dyn Fn(Rect) -> bool) -> Rect {
        let mut dirty = Rect::default();
        if let Some(l) = self.lamp.as_mut().filter(|l| l.t.running(now) || l.t.dur_ms > 0) {
            let t = (l.t.value(now).clamp(0.0, 1.0) * 256.0) as u32;
            for y in 0..l.r.h {
                let (at, to) = ((y * l.r.w) as usize, ((l.r.y + y) * wall.w + l.r.x) as usize);
                let n = l.r.w as usize;
                for ((d, a), b) in wall.px[to..to + n].iter_mut().zip(&l.a.px[at..at + n]).zip(&l.b.px[at..at + n]) {
                    *d = lerp_px(*a, *b, t);
                }
            }
            dirty = dirty.union(&l.r);
            if !l.t.running(now) {
                if l.t.to > 0.5 {
                    std::mem::swap(&mut l.a, &mut l.b);
                    l.on_a = !l.on_a;
                }
                l.t = Anim::fixed(0.0);
            }
            let r = l.r;
            self.recrop(wall, r);
            self.shown.fill(f32::MAX);
        }
        let cat_seen = self.cat.as_ref().is_some_and(|c| visible(c.0));
        if cat_seen {
            self.wake_movers(now);
            let vals: Vec<f32> = self.movers.iter().map(|m| m.a.value(now)).collect();
            // Erst neu rechnen, wenn sich etwas um einen Viertelpunkt bewegt hat
            let moved = self.movers.iter().zip(&vals).zip(&self.shown).any(|((m, v), s)| (v - s).abs() * m.d.0.hypot(m.d.1) >= 0.25 || (*v != *s && !m.a.running(now)));
            if moved || !dirty.is_empty() {
                if let Some((r, base)) = &self.cat {
                    warp(wall, *r, base, &self.movers, &vals);
                    dirty = dirty.union(r);
                }
                self.shown = vals;
            }
        }
        if let Some((r, base)) = &self.fire {
            if (now >= self.fire_next || dirty.overlaps(r)) && visible(*r) {
                draw_fire(wall, *r, base, now);
                self.fire_next = now + FIRE_STEP;
                dirty = dirty.union(r);
            }
        }
        if !dirty.is_empty() && self.clocks.iter().any(|c| c.0.overlaps(&dirty)) {
            self.draw_clocks(wall);
        }
        dirty
    }

    /// Nach dem Umschalten der Lampe: Vorlagen für Katze, Uhr und Feuer passen zum neuen Licht
    fn recrop(&mut self, wall: &Image, lit: Rect) {
        let parts = self.cat.iter_mut().chain(&mut self.clocks).chain(&mut self.fire);
        for (r, img) in parts.filter(|(r, _)| r.overlaps(&lit)) {
            // Nur wo gerade frisch gemischt wurde; daneben gilt die alte Vorlage weiter
            let x = r.intersect(&lit);
            for y in x.y..x.bottom() {
                let (from, to) = ((y * wall.w + x.x) as usize, ((y - r.y) * r.w + x.x - r.x) as usize);
                img.px[to..to + x.w as usize].copy_from_slice(&wall.px[from..from + x.w as usize]);
            }
        }
    }

    fn wake_movers(&mut self, now: u64) {
        for i in 0..self.movers.len() {
            if now < self.movers[i].next {
                continue;
            }
            let (short, long) = (self.rand(4000) as u64, self.rand(14_000) as u64);
            let m = &mut self.movers[i];
            match (m.kind, m.phase) {
                (Kind::Breath, 0) => {
                    m.a.go(1.0, now, 1700, FLUID);
                    (m.phase, m.next) = (1, now + 1650);
                }
                (Kind::Breath, _) => {
                    m.a.go(0.0, now, 2100, FLUID);
                    (m.phase, m.next) = (0, now + 2700);
                }
                (Kind::Tail, 0) => {
                    m.a.go(1.0, now, 1100, SOFT);
                    (m.phase, m.next) = (1, now + 1000);
                }
                (Kind::Tail, 1) => {
                    m.a.go(-0.5, now, 1300, SOFT);
                    (m.phase, m.next) = (2, now + 1200);
                }
                (Kind::Tail, _) => {
                    m.a.go(0.0, now, 1200, SOFT);
                    (m.phase, m.next) = (0, now + 5000 + long);
                }
                (Kind::Ear, _) => {
                    // Stoß: schwingt schnell aus
                    m.a = Anim::new(m.a.value(now), 0.0, 0.028, now, 260, SHAKE);
                    m.next = now + 6000 + long;
                }
                (Kind::Head, 0) => {
                    m.a.go(1.0, now, 900, SOFT);
                    (m.phase, m.next) = (1, now + 2500 + short);
                }
                (Kind::Head, _) => {
                    m.a.go(0.0, now, 1300, FLUID);
                    (m.phase, m.next) = (0, now + 16_000 + 2 * long);
                }
            }
        }
    }

    /// Wann lohnt sich der nächste Schritt? `None`: gerade nichts zu sehen
    pub fn next(&self, now: u64, visible: &dyn Fn(Rect) -> bool) -> Option<u64> {
        let mut t: Option<u64> = None;
        let mut at = |v: u64| t = Some(t.map_or(v, |o| o.min(v)));
        if self.lamp.as_ref().is_some_and(|l| l.t.dur_ms > 0) {
            at(now + 16);
        }
        if self.cat.as_ref().is_some_and(|c| visible(c.0)) {
            for m in &self.movers {
                at(m.next);
                if m.a.running(now) {
                    at(now + if m.kind == Kind::Breath { BREATH_STEP } else { MOVE_STEP });
                }
            }
        }
        if self.fire.as_ref().is_some_and(|f| visible(f.0)) {
            at(self.fire_next);
        }
        for (_, _, next) in self.air.iter().flat_map(|s| &s.list).filter(|a| visible(a.0.r)) {
            at(*next);
        }
        t
    }

    /// Uhren stellen; gibt zurück, was sich geändert hat
    pub fn set_time(&mut self, wall: &mut Image, hour: u32, minute: u32) -> Rect {
        if self.clock == (hour, minute) {
            return Rect::default();
        }
        self.clock = (hour, minute);
        let r = self.clocks.iter().fold(Rect::default(), |a, c| a.union(&c.0));
        match self.air.take() {
            Some(mut s) => {
                self.draw_clocks(&mut s.clean);
                let r = s.paint(wall, r, u64::MAX);
                self.air = Some(s);
                r
            }
            None => {
                self.draw_clocks(wall);
                r
            }
        }
    }

    fn draw_clocks(&self, wall: &mut Image) {
        let (h, m) = self.clock;
        let f = self.fit;
        let mut old = self.clocks.iter();
        for p in &self.parts {
            match *p {
                Part::Digital { x, y, w, h: ph, rise, color, back } => {
                    if let Some((r, img)) = old.next() {
                        wall.canvas().copy_image(img, r.x, r.y);
                    }
                    let q = |u: f32, v: f32| Pt::new(f.x(x + u * w), f.y(y + v * ph - u * rise));
                    fill(wall, &[vec![q(0.0, 0.0), q(1.0, 0.0), q(1.0, 1.0), q(0.0, 1.0)]], back);
                    let digits = [h / 10, h % 10, m / 10, m % 10];
                    for (i, d) in digits.into_iter().enumerate() {
                        // Vier Ziffern, in der Mitte Platz für den Doppelpunkt
                        let u0 = 0.05 + i as f32 * 0.225 + if i > 1 { 0.075 } else { 0.0 };
                        let segs = segments(d).into_iter().map(|s| s.map(|(a, b)| q(u0 + a * 0.155, 0.1 + b * 0.8)).to_vec()).collect::<Vec<_>>();
                        fill(wall, &segs, color);
                    }
                    let dot = |v: f32| vec![q(0.487, v), q(0.515, v), q(0.515, v + 0.11), q(0.487, v + 0.11)];
                    fill(wall, &[dot(0.3), dot(0.6)], color);
                }
                Part::Hands { cx, cy, r, color } => {
                    if let Some((rc, img)) = old.next() {
                        wall.canvas().copy_image(img, rc.x, rc.y);
                    }
                    let c = Pt::new(f.x(cx), f.y(cy));
                    let mut hand = |turn: f32, len: f32, width: f32| {
                        let (s, co) = (turn * std::f32::consts::TAU).sin_cos();
                        let (l, w, b) = (len * r * f.k, width * r * f.k, 0.05 * r * f.k);
                        let at = |along: f32, side: f32| Pt::new(c.x + s * along + co * side, c.y - co * along + s * side);
                        fill(wall, &[vec![at(-b, -w), at(l, -w * 0.45), at(l, w * 0.45), at(-b, w)]], color);
                    };
                    hand((h % 12) as f32 / 12.0 + m as f32 / 720.0, 0.52, 0.075);
                    hand(m as f32 / 60.0, 0.82, 0.05);
                    wall.canvas().fill_circle(c.x, c.y, r * f.k * 0.10, color);
                }
                _ => {}
            }
        }
    }
}

impl Sky {
    /// Geändertes und alles, was jetzt an der Reihe war, ins Bild bringen
    fn paint(&self, wall: &mut Image, dirty: Rect, now: u64) -> Rect {
        let copy = |wall: &mut Image, r: Rect| {
            for y in r.y..r.bottom() {
                let at = (y * wall.w + r.x) as usize;
                wall.px[at..at + r.w as usize].copy_from_slice(&self.clean.px[at..at + r.w as usize]);
            }
        };
        let mut out = dirty;
        if !dirty.is_empty() {
            copy(wall, dirty);
        }
        for (a, shown, _) in self.list.iter().filter(|a| a.1 == now || a.0.r.overlaps(&dirty)) {
            copy(wall, a.r);
            a.draw(wall, *shown);
            out = out.union(&a.r);
        }
        out
    }
}

/// Leuchtende Balken einer Ziffer (0..1 in beiden Richtungen)
fn segments(d: u32) -> Vec<[(f32, f32); 4]> {
    const ON: [u8; 10] = [0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111101, 0b0000111, 0b1111111, 0b1101111];
    let (tx, ty, g) = (0.24, 0.13, 0.03);
    let hor = |y: f32| [(g, y), (1.0 - g, y), (1.0 - tx, y + ty), (tx, y + ty)];
    let all = [
        hor(0.0),
        [(1.0, g), (1.0, 0.5 - g), (1.0 - tx, 0.5 - ty / 2.0), (1.0 - tx, ty)],
        [(1.0, 0.5 + g), (1.0, 1.0 - g), (1.0 - tx, 1.0 - ty), (1.0 - tx, 0.5 + ty / 2.0)],
        [(tx, 1.0 - ty), (1.0 - tx, 1.0 - ty), (1.0 - g, 1.0), (g, 1.0)],
        [(0.0, 0.5 + g), (tx, 0.5 + ty / 2.0), (tx, 1.0 - ty), (0.0, 1.0 - g)],
        [(0.0, g), (tx, ty), (tx, 0.5 - ty / 2.0), (0.0, 0.5 - g)],
        [(tx, 0.5 - ty / 2.0), (1.0 - tx, 0.5 - ty / 2.0), (1.0 - tx, 0.5 + ty / 2.0), (tx, 0.5 + ty / 2.0)],
    ];
    all.into_iter().enumerate().filter(|(i, _)| ON[(d % 10) as usize] >> i & 1 == 1).map(|s| s.1).collect()
}

/// Flächen in Bildschirmpunkten füllen
fn fill(img: &mut Image, polys: &[Vec<Pt>], c: Color) {
    let all = || polys.iter().flatten();
    let lo = all().fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.x), a.1.min(p.y)));
    let hi = all().fold((f32::MIN, f32::MIN), |a, p| (a.0.max(p.x), a.1.max(p.y)));
    let (x, y) = (lo.0.floor() - 1.0, lo.1.floor() - 1.0);
    let (w, h) = ((hi.0 - x).ceil() + 2.0, (hi.1 - y).ceil() + 2.0);
    if !(1.0..20_000.0).contains(&w) || !(1.0..20_000.0).contains(&h) {
        return;
    }
    let path = Path { polys: polys.iter().map(|p| Poly { pts: p.clone(), closed: true }).collect() };
    let mask = path.fill_mask(w as usize, h as usize, 1.0, -x, -y);
    img.canvas().draw_mask(&mask, w as i32, h as i32, x as i32, y as i32, c);
}

/// Stück mit weicher Verformung aus der unbewegten Vorlage zeichnen
fn warp(wall: &mut Image, r: Rect, base: &Image, movers: &[Mover], vals: &[f32]) {
    let live: Vec<(&Mover, f32, f32)> = movers.iter().zip(vals).filter(|(_, v)| **v != 0.0).map(|(m, v)| (m, m.d.0 * v, m.d.1 * v)).collect();
    let (w, h) = (r.w as usize, r.h as usize);
    for y in 0..h {
        let line = &mut wall.px[((r.y + y as i32) * wall.w + r.x) as usize..][..w];
        line.copy_from_slice(&base.px[y * w..(y + 1) * w]);
        let py = (r.y + y as i32) as f32 + 0.5;
        // Nur der Teil der Zeile, den eine Bewegung erreicht
        let (mut from, mut to) = (w as f32, 0.0f32);
        for (m, _, _) in &live {
            let q = (py - m.c.1) / m.r.1;
            if q.abs() < 1.0 {
                let half = m.r.0 * (1.0 - q * q).sqrt();
                from = from.min(m.c.0 - half - r.x as f32);
                to = to.max(m.c.0 + half - r.x as f32);
            }
        }
        for (x, d) in line.iter_mut().enumerate().take(to.ceil().clamp(0.0, w as f32) as usize).skip(from.max(0.0) as usize) {
            let px = (r.x + x as i32) as f32 + 0.5;
            let (mut dx, mut dy) = (0.0, 0.0);
            for (m, mx, my) in &live {
                let (a, b) = ((px - m.c.0) / m.r.0, (py - m.c.1) / m.r.1);
                let q = 1.0 - a * a - b * b;
                if q > 0.0 {
                    dx += mx * q * q;
                    dy += my * q * q;
                }
            }
            if dx != 0.0 || dy != 0.0 {
                *d = sample(base, x as f32 - dx, y as f32 - dy);
            }
        }
    }
}

/// Farbwert zwischen den Punkten
fn sample(img: &Image, x: f32, y: f32) -> u32 {
    let x = x.clamp(0.0, img.w as f32 - 1.0);
    let y = y.clamp(0.0, img.h as f32 - 1.0);
    let (x0, y0) = (x as i32, y as i32);
    let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
    let (fx, fy) = (((x - x0 as f32) * 256.0) as u32, ((y - y0 as f32) * 256.0) as u32);
    let p = |x: i32, y: i32| img.px[(y * img.w + x) as usize];
    lerp_px(lerp_px(p(x0, y0), p(x1, y0), fx), lerp_px(p(x0, y1), p(x1, y1), fx), fy)
}

/// Fertiges Bild ohne das Licht der Lampe: rund um sie dunkler und kühler
fn dimmed(img: &Image, fit: Fit, (cx, cy, r): (f32, f32, f32)) -> Option<(Rect, Image)> {
    let rc = fit.rect(cx - r, cy - r, cx + r, cy + r, Rect::new(0, 0, img.w, img.h));
    if rc.is_empty() {
        return None;
    }
    let mut out = img.crop(rc);
    let (cx, cy, r) = (fit.x(cx), fit.y(cy), r * fit.k);
    for (i, p) in out.px.iter_mut().enumerate() {
        let (x, y) = ((rc.x + i as i32 % rc.w) as f32, (rc.y + i as i32 / rc.w) as f32);
        let q = (1.0 - ((x - cx).powi(2) + (y - cy).powi(2)) / (r * r)).max(0.0);
        // Innen kräftig, außen unmerklich
        let t = (q * 1.5).min(1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let ch = |s: u32, f: f32| ((*p >> s & 255) as f32 * (1.0 + (f - 1.0) * t)) as u32;
        *p = 0xff00_0000 | ch(16, 0.36) << 16 | ch(8, 0.34) << 8 | ch(0, 0.5);
    }
    Some((rc, out))
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
    ((h ^ h >> 15) & 0xffff) as f32 / 65535.0
}

/// Weiches Rauschen 0..1
pub fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (s(x - xi), s(y - yi));
    let (xi, yi) = (xi as i32, yi as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(mix(hash(xi, yi), hash(xi + 1, yi), fx), mix(hash(xi, yi + 1), hash(xi + 1, yi + 1), fx), fy)
}

/// Gemalte Flammen in drei Farbstufen
fn draw_fire(wall: &mut Image, r: Rect, base: &Image, now: u64) {
    let t = (now % 3_600_000) as f32 / 1000.0;
    let steps = [(0.0, Color::rgb(214, 62, 24)), (0.2, Color::rgb(247, 134, 32)), (0.42, Color::rgb(255, 212, 92))];
    let soft = 4.0 / r.h as f32;
    let cols = steps.map(|s| s.1.premul());
    for y in 0..r.h {
        let v = 1.0 - (y as f32 + 0.5) / r.h as f32;
        for x in 0..r.w {
            let u = (x as f32 + 0.5) / r.w as f32 * 2.0 - 1.0;
            let sway = (noise(v * 2.0 - t * 1.4, 7.0) - 0.5) * 0.5 * v;
            // Drei Zungen, die mittlere ist die höchste
            let tongue = |c: f32, wide: f32, high: f32| 1.0 - ((u + sway - c) / wide).abs().powf(1.6) - v / high;
            let f = tongue(0.0, 0.5, 0.98).max(tongue(-0.42, 0.36, 0.62)).max(tongue(0.44, 0.36, 0.7));
            // Oben und an den Seiten läuft es aus, sonst wäre die Flamme am Rand abgeschnitten
            let edge = (v - 0.72).max(0.0) * 4.0 + (u.abs() - 0.8).max(0.0) * 6.0;
            let f = f + (noise(u * 3.4, v * 3.2 - t * 2.6) - 0.55) * (0.25 + v * 0.75) - edge;
            let at = (y * r.w + x) as usize;
            let mut p = base.px[at];
            for ((lo, _), c) in steps.iter().zip(cols) {
                let a = ((f - lo) / soft).clamp(0.0, 1.0);
                if a > 0.0 {
                    p = lerp_px(p, c, (a * 256.0) as u32);
                }
            }
            wall.px[((r.y + y) * wall.w + r.x + x) as usize] = p;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "vitreos 1\natem 60 40 30 20 0 -3\nschwanz 30 60 12 12 5 0\nuhr 100 20 40 16 1 #ff2020 #100404\nlampe 150 60 30 140 50 20 20\nquatsch 1 2\natem 1 2 0 0 1 1\n";

    fn painted() -> Painted {
        let img = crate::wallpaper::builtin("abendrot", 400, 200);
        Painted { img, parts: parse(TEXT), fit: Fit::cover(200, 100, 400, 200), other: None, lamp_on: true, air: Vec::new() }
    }

    #[test]
    fn nur_das_noetige_aendert_sich() {
        assert_eq!(parse(TEXT).len(), 4);
        let mut p = painted();
        let start = p.img.px.clone();
        let mut l = Living::new(&mut p, 0);
        let mut frames = 0;
        let mut now = 0;
        while now < 60_000 {
            let r = l.step(&mut p.img, now, &|_| true);
            if !r.is_empty() {
                frames += 1;
                assert!(r.w <= 200 && r.h <= 160, "{r:?}");
            }
            now = l.next(now, &|_| true).unwrap().max(now + 1);
        }
        // Es bewegt sich, bleibt aber weit unter der Bildrate
        assert!((60..900).contains(&frames), "{frames} Bilder in einer Minute");
        // Außerhalb der Katze ist kein Punkt anders
        for (i, (a, b)) in start.iter().zip(&p.img.px).enumerate() {
            let (x, y) = (i % 400, i / 400);
            assert!(a == b || (x < 190 && y < 150), "{x},{y}");
        }
        // Verdeckt: gar nichts zu tun
        assert_eq!(l.next(now, &|_| false), None);
        assert!(l.step(&mut p.img, now + 5000, &|_| false).is_empty());
    }

    #[test]
    fn uhr_und_lampe() {
        let mut p = painted();
        let mut l = Living::new(&mut p, 0);
        let r = l.set_time(&mut p.img, 9, 59);
        assert!(r.x >= 190 && r.right() <= 290 && !r.is_empty());
        let a = p.img.px.clone();
        assert!(l.set_time(&mut p.img, 9, 59).is_empty());
        assert!(!l.set_time(&mut p.img, 10, 0).is_empty());
        assert!(a != p.img.px);
        l.set_time(&mut p.img, 9, 59);
        assert_eq!(a, p.img.px);
        // Lampe aus und wieder an: dasselbe Bild wie vorher
        assert!(!l.click(10.0, 190.0, 0) && l.click(300.0, 120.0, 10) && l.lamp_on() == Some(false));
        for i in 1..60 {
            l.step(&mut p.img, 10 + i * 20, &|_| false);
        }
        let at = (120 * 400 + 300) as usize;
        assert!((p.img.px[at] >> 16 & 255) < (a[at] >> 16 & 255) / 2);
        assert!(l.click(300.0, 120.0, 2000));
        for i in 1..60 {
            l.step(&mut p.img, 2000 + i * 20, &|_| false);
        }
        assert_eq!(a, p.img.px);
        assert_eq!(l.next(9000, &|_| false), None);
    }

    /// Mit LUCENT_LEBEND=bild.png:ordner: Katze in Ruhe, eingeatmet, mit Schwenk; dazu Lampe aus
    #[test]
    fn bilder() {
        let Ok(v) = std::env::var("LUCENT_LEBEND") else { return };
        let (spec, dir) = v.split_once(':').unwrap();
        let mut p = crate::wallpaper::living(spec, 1920, 1080, 1_797_883_200, None).unwrap();
        let mut l = Living::new(&mut p, 0);
        l.set_time(&mut p.img, 17, 8);
        let cat = l.cat.as_ref().unwrap().0.inset(-30);
        for (i, v) in [0.0, 1.0, -1.0].into_iter().enumerate() {
            l.movers.iter_mut().for_each(|m| (m.a, m.next) = (Anim::fixed(v), 1 << 40));
            l.shown.fill(f32::MAX);
            l.step(&mut p.img, 10, &|_| true);
            std::fs::write(format!("{dir}/katze{i}.png"), crate::png::encode_small(&p.img.crop(cat))).unwrap();
        }
        l.lamp.as_mut().unwrap().t = Anim::new(0.0, 1.0, 0.0, 0, 10, FLUID);
        l.step(&mut p.img, 5000, &|_| true);
        std::fs::write(format!("{dir}/lampe.png"), crate::png::encode_small(&p.img)).unwrap();
    }
}
