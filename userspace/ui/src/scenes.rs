//! Eigene gemalte Zimmer mit Katze: Licht und Himmel richten sich nach dem wirklichen Stand der
//! Sonne. Gemalt wird in 1920×1080 und in jeder Auflösung scharf.
//!
//! Aufbau: Draußen (Himmel, Landschaft) und drinnen (Farben ohne Licht) sind zwei Ebenen. Erst
//! beim Zusammensetzen kommt das Licht dazu – so lässt sich die Lampe schalten, ohne neu zu malen.

use crate::canvas::{Color, Image, Rect};
use crate::air::{Air, What};
use crate::living::{noise, Fit, Kind, Painted, Part};
use crate::path::{Path, Poly};
use crate::raster::Pt;

mod more;

/// (Kennung, Anzeigename)
pub const SCENES: &[(&str, &str)] = &[("sternenzimmer", "Sternenzimmer"), ("stadtblick", "Stadtblick"), ("winterhuette", "Winterhütte"), ("weihnachtsstube", "Weihnachtsstube"), ("regencafe", "Regencafé"), ("leseecke", "Leseecke"), ("strandhaus", "Strandhaus")];

pub fn is_scene(name: &str) -> bool {
    SCENES.iter().any(|s| s.0 == name)
}

const fn c(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Höhe der Sonne in Grad und ihr Stundenwinkel (−180..180, 0 = Mittag), gerechnet für die Mitte
/// Deutschlands (51° Nord, 10° Ost)
pub fn sun(unix: i64) -> (f32, f32) {
    let day = (unix.rem_euclid(31_556_952)) as f32 / 86400.0;
    let decl = (-23.44f32).to_radians() * ((day + 10.0) / 365.25 * std::f32::consts::TAU).cos();
    let b = (day - 81.0) / 365.0 * std::f32::consts::TAU;
    let eot = 9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin();
    let hours = unix.rem_euclid(86400) as f32 / 3600.0 + 10.0 / 15.0 + eot / 60.0;
    let ha = (hours - 12.0) * 15.0;
    let ha = if ha > 180.0 { ha - 360.0 } else { ha };
    let lat = 51f32.to_radians();
    let s = lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.to_radians().cos();
    (s.clamp(-1.0, 1.0).asin().to_degrees(), ha)
}

/// Stand, ab dem sich das Bild sichtbar ändert: nur dann lohnt sich neues Malen
pub fn light_key(unix: i64) -> i32 {
    let (e, ha) = sun(unix);
    // Rund um Auf- und Untergang alle anderthalb Grad (etwa 10 Minuten), sonst selten
    let fine = if e > -14.0 && e < 14.0 { (e / 1.5).floor() as i32 } else { (e.signum() * 100.0) as i32 };
    fine * 100 + (ha / 22.5).floor() as i32
}

/// Ist die Lampe um diese Zeit von selbst an?
pub fn lamp_auto(unix: i64) -> bool {
    sun(unix).0 < 4.0
}

/// Himmel und Licht zu einem Zeitpunkt
#[derive(Clone, Copy)]
struct Sky {
    top: Color,
    mid: Color,
    low: Color,
    cloud: [Color; 3],
    /// 0 = Nacht, 1 = heller Tag
    day: f32,
    /// Farbe des Lichts im Zimmer
    ambient: [f32; 3],
    /// Licht durchs Fenster
    window: [f32; 3],
    elev: f32,
    ha: f32,
}

fn sky(unix: i64) -> Sky {
    let (e, ha) = sun(unix);
    // Höhe der Sonne, Himmel oben/Mitte/unten, drei Wolkenfarben, Zimmerlicht, Fensterlicht
    type Key = (f32, [u32; 6], [f32; 3], [f32; 3]);
    let keys: [Key; 6] = [
        (-13.0, [0x1a1046, 0x2c2387, 0x3a4cc4, 0x2f6fd0, 0x7a62c8, 0xd58ab8], [0.29, 0.21, 0.53], [0.16, 0.16, 0.42]),
        (-5.0, [0x33256f, 0x7a4a9c, 0xe58a8e, 0x6a63bd, 0xb56fae, 0xf5a08e], [0.42, 0.31, 0.58], [0.36, 0.22, 0.36]),
        (0.0, [0x5a5aa8, 0xd98aa4, 0xffc08a, 0x9a86c4, 0xf09f9a, 0xffd0a0], [0.58, 0.46, 0.60], [0.62, 0.40, 0.32]),
        (6.0, [0x6fa3dc, 0xb9c6e6, 0xffe0b4, 0xc9cfe8, 0xffe2c8, 0xfff4e0], [0.72, 0.66, 0.70], [0.55, 0.44, 0.34]),
        (14.0, [0x4f9be6, 0x8cc4f2, 0xd6eefb, 0xe4eefa, 0xffffff, 0xffffff], [0.80, 0.77, 0.80], [0.42, 0.42, 0.40]),
        (90.0, [0x3f8fe2, 0x7fbdf2, 0xcfeafa, 0xe8f2fb, 0xffffff, 0xffffff], [0.84, 0.81, 0.82], [0.40, 0.41, 0.40]),
    ];
    let i = keys.iter().rposition(|k| k.0 <= e).unwrap_or(0).min(keys.len() - 2);
    let (a, b) = (&keys[i], &keys[i + 1]);
    let t = ((e - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    let col = |n: usize| c(a.1[n]).mix(c(b.1[n]), t);
    let num = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|n| x[n] + (y[n] - x[n]) * t);
    let day = ((e + 6.0) / 14.0).clamp(0.0, 1.0);
    Sky { top: col(0), mid: col(1), low: col(2), cloud: [col(3), col(4), col(5)], day: day * day * (3.0 - 2.0 * day), ambient: num(a.2, b.2), window: num(a.3, b.3), elev: e, ha }
}

struct Light {
    x: f32,
    y: f32,
    r: f32,
    col: [f32; 3],
    /// Gehört zur schaltbaren Lampe
    lamp: bool,
}

/// Leuchtender Schein über dem fertigen Bild
struct Glow {
    x: f32,
    y: f32,
    r: f32,
    col: Color,
    lamp: bool,
}

/// Malfläche in Bildkoordinaten
struct Brush {
    img: Image,
    f: Fit,
    ink: Color,
    seed: u32,
}

type P = (f32, f32);

impl Brush {
    fn new(w: i32, h: i32, f: Fit, ink: Color) -> Brush {
        Brush { img: Image::new(w, h), f, ink, seed: 77 }
    }

    fn rnd(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed & 0xffff) as f32 / 65535.0
    }

    fn mask(&mut self, path: &Path, stroke: Option<f32>, col: &dyn Fn(f32) -> Color) {
        let pts = || path.polys.iter().flat_map(|p| &p.pts);
        let lo = pts().fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.x), a.1.min(p.y)));
        let hi = pts().fold((f32::MIN, f32::MIN), |a, p| (a.0.max(p.x), a.1.max(p.y)));
        let pad = stroke.unwrap_or(0.0) + 2.0;
        let k = self.f.k;
        let (x, y) = ((self.f.x(lo.0 - pad)).floor(), (self.f.y(lo.1 - pad)).floor());
        let (w, h) = ((self.f.x(hi.0 + pad) - x).ceil().max(1.0) as usize, (self.f.y(hi.1 + pad) - y).ceil().max(1.0) as usize);
        let (dx, dy) = (self.f.ox - x, self.f.oy - y);
        let m = match stroke {
            Some(sw) => path.stroke_mask(w, h, k, dx, dy, sw.max(1.1 / k)),
            None => path.fill_mask(w, h, k, dx, dy),
        };
        // Zeile für Zeile, damit Verläufe von oben nach unten gehen
        let mut cv = self.img.canvas();
        for row in 0..h {
            let t = if h > 1 { row as f32 / (h - 1) as f32 } else { 0.0 };
            cv.draw_mask(&m[row * w..(row + 1) * w], w as i32, 1, x as i32, y as i32 + row as i32, col(t));
        }
    }

    /// Fläche mit Verlauf von oben nach unten, ohne Umriss
    fn wash(&mut self, pts: &[P], a: Color, b: Color) {
        self.mask(&poly(pts, true), None, &|t| a.mix(b, t));
    }
    fn flat(&mut self, pts: &[P], a: Color) {
        self.wash(pts, a, a);
    }
    /// Fläche mit Tuschelinie
    fn shape(&mut self, pts: &[P], a: Color, b: Color) {
        let pts = wobble(pts, true);
        self.wash(&pts, a, b);
        self.line_raw(&pts, true, 2.6, self.ink);
    }
    fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, a: Color) {
        self.shape(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], a, a.mix(Color::BLACK, 0.12));
    }
    fn line_raw(&mut self, pts: &[P], closed: bool, w: f32, col: Color) {
        self.mask(&poly(pts, closed), Some(w), &|_| col);
    }
    fn ink(&mut self, pts: &[P], w: f32) {
        let pts = wobble(pts, false);
        self.line_raw(&pts, false, w, self.ink);
    }
    fn dot(&mut self, x: f32, y: f32, r: f32, col: Color) {
        let (x, y, r) = (self.f.x(x), self.f.y(y), r * self.f.k);
        self.img.canvas().fill_circle(x, y, r, col);
    }
    /// Weicher Tupfer (hart = 0: sehr weich, 1: fast scharf)
    fn dab(&mut self, x: f32, y: f32, r: f32, col: Color, hard: f32) {
        dab(&mut self.img, Rect::new(0, 0, 0, 0), self.f.x(x), self.f.y(y), r * self.f.k, col, hard);
    }
    /// Blatt mit Mittelrippe
    fn leaf(&mut self, x: f32, y: f32, len: f32, ang: f32, wide: f32, col: Color) {
        let (s, co) = ang.sin_cos();
        let at = |a: f32, b: f32| (x + co * a * len - s * b * len, y + s * a * len + co * b * len);
        let pts = curve(&[at(0.0, 0.0), at(0.3, -wide), at(0.68, -wide * 0.8), at(1.0, 0.0), at(0.68, wide * 0.8), at(0.3, wide)], true);
        self.wash(&pts, col.mix(Color::WHITE, 0.10), col.mix(Color::BLACK, 0.12));
        self.line_raw(&pts, true, 1.9, self.ink);
        self.line_raw(&[at(0.05, 0.0), at(0.85, 0.0)], false, 1.2, self.ink.with_alpha(0.55));
    }
    /// Topfpflanze: Topf mit Rand, Blätter fächern sich auf
    fn plant(&mut self, x: f32, y: f32, s: f32, n: usize, pot: Color, green: Color) {
        for i in 0..n {
            let t = i as f32 / (n - 1).max(1) as f32;
            let a = -std::f32::consts::PI * (0.08 + 0.84 * t) + (self.rnd() - 0.5) * 0.25;
            let len = s * (0.75 + 0.5 * self.rnd());
            let up = s * 0.55 * (1.0 - (t - 0.5).abs());
            let (bx, by) = (x + (t - 0.5) * s * 0.3, y - s * 0.72);
            let (tx, ty) = (bx + a.cos() * len * 0.5, by - up + a.sin() * len * 0.2);
            let stem = curve(&[(bx, by), ((bx + tx) / 2.0, by - up * 0.7), (tx, ty)], false);
            self.line_raw(&stem, false, 3.0, green.mix(Color::BLACK, 0.35));
            let shade = green.mix(if i % 2 == 0 { Color::BLACK } else { c(0xb6e08a) }, 0.16);
            self.leaf(tx, ty, len * 0.8, a + 0.15, 0.23, shade);
        }
        self.shape(&[(x - s * 0.36, y - s * 0.62), (x + s * 0.36, y - s * 0.62), (x + s * 0.27, y), (x - s * 0.27, y)], pot, pot.mix(Color::BLACK, 0.25));
        self.shape(&[(x - s * 0.42, y - s * 0.78), (x + s * 0.42, y - s * 0.78), (x + s * 0.4, y - s * 0.6), (x - s * 0.4, y - s * 0.6)], pot.mix(Color::WHITE, 0.12), pot);
    }
    /// Hängende Ranke
    fn vine(&mut self, x: f32, y: f32, len: f32, bend: f32, green: Color) {
        let pts = curve(&[(x, y), (x + bend, y + len * 0.4), (x - bend * 0.4, y + len * 0.75), (x + bend * 0.3, y + len)], false);
        self.line_raw(&pts, false, 2.4, green.mix(Color::BLACK, 0.45));
        let n = (len / 21.0) as usize;
        for i in 1..=n {
            let p = pts[(i * (pts.len() - 1) / n).min(pts.len() - 1)];
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            let r = self.rnd();
            self.leaf(p.0, p.1, 21.0 + 8.0 * r, std::f32::consts::FRAC_PI_2 - side * (0.75 + 0.4 * r), 0.34, green.mix(c(0xa8d890), 0.25 * r));
        }
    }
    /// Kissen
    fn pillow(&mut self, x: f32, y: f32, w: f32, h: f32, tilt: f32, col: Color) {
        let at = |a: f32, b: f32| (x + a * w - b * h * tilt, y + b * h + a * w * tilt * 0.6);
        let pts = curve(&[at(-0.5, -0.46), at(0.0, -0.40), at(0.5, -0.5), at(0.46, 0.0), at(0.52, 0.46), at(0.0, 0.44), at(-0.52, 0.5), at(-0.45, 0.0)], true);
        self.wash(&pts, col.mix(Color::WHITE, 0.14), col.mix(c(0x5a4a90), 0.28));
        self.line_raw(&pts, true, 2.6, self.ink);
        self.ink(&curve(&[at(-0.42, -0.36), at(-0.3, -0.18), at(-0.27, -0.05)], false), 1.8);
        self.ink(&curve(&[at(0.42, 0.34), at(0.28, 0.2), at(0.2, 0.17)], false), 1.8);
    }
    /// Vorhang zwischen x0 und x1, unten zur Seite genommen
    fn curtain(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, pull: f32, col: Color) {
        let pts = {
            let mut p = curve(&[(x0, y0), (x0 + pull * 0.1, y0 + (y1 - y0) * 0.5), (x0, y1)], false);
            let mut q = curve(&[(x1, y1), (x1 + pull, y0 + (y1 - y0) * 0.62), (x1, y0)], false);
            p.append(&mut q);
            p
        };
        self.wash(&pts, col.mix(Color::WHITE, 0.08), col.mix(Color::BLACK, 0.12));
        for i in 1..6 {
            let t = i as f32 / 6.0;
            let x = x0 + (x1 - x0) * t;
            let l = curve(&[(x, y0), (x + pull * t * 0.9, y0 + (y1 - y0) * 0.6), (x + pull * t * 0.1, y1)], false);
            let shade = if i % 2 == 0 { Color::WHITE.with_alpha(0.10) } else { Color::BLACK.with_alpha(0.13) };
            self.line_raw(&l, false, (x1 - x0).abs() * 0.11, shade);
            self.line_raw(&l, false, 1.6, self.ink.with_alpha(0.7));
        }
        self.line_raw(&pts, true, 2.6, self.ink);
    }
    /// Wand mit Fensterloch
    fn wall(&mut self, hole: [f32; 4], a: Color, b: Color) {
        let [x, y, w, h] = hole;
        let mut p = poly(&[(-40.0, -40.0), (1960.0, -40.0), (1960.0, 1120.0), (-40.0, 1120.0)], true);
        p.extend(poly(&[(x, y), (x, y + h), (x + w, y + h), (x + w, y)], true));
        self.mask(&p, None, &|t| a.mix(b, t));
    }
    /// Lichterkette: gibt die Stellen der Lämpchen zurück
    fn garland(&mut self, pts: &[P], step: f32) -> Vec<P> {
        let l = curve(pts, false);
        self.line_raw(&l, false, 2.0, self.ink);
        let (mut out, mut run) = (Vec::new(), step * 0.5);
        for w in l.windows(2) {
            run += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            if run >= step {
                run = 0.0;
                out.push((w[1].0, w[1].1 + 6.0));
            }
        }
        out
    }
}

fn poly(pts: &[P], closed: bool) -> Path {
    Path { polys: vec![Poly { pts: pts.iter().map(|p| Pt::new(p.0, p.1)).collect(), closed }] }
}

/// Weiche Kurve durch alle Punkte
fn curve(pts: &[P], closed: bool) -> Vec<P> {
    let n = pts.len() as i32;
    let at = |i: i32| if closed { pts[i.rem_euclid(n) as usize] } else { pts[i.clamp(0, n - 1) as usize] };
    let mut out = Vec::new();
    for i in 0..if closed { n } else { n - 1 } {
        let (a, b, d, e) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let steps = (((d.0 - b.0).hypot(d.1 - b.1) / 9.0) as usize).clamp(4, 40);
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let f = |a: f32, b: f32, d: f32, e: f32| 0.5 * (2.0 * b + (d - a) * t + (2.0 * a - 5.0 * b + 4.0 * d - e) * t * t + (3.0 * b - a - 3.0 * d + e) * t * t * t);
            out.push((f(a.0, b.0, d.0, e.0), f(a.1, b.1, d.1, e.1)));
        }
    }
    if !closed {
        out.push(pts[pts.len() - 1]);
    }
    out
}

/// Gerade Linien leicht zittern lassen, wie von Hand gezogen
fn wobble(pts: &[P], closed: bool) -> Vec<P> {
    let n = pts.len();
    let mut out = Vec::new();
    for i in 0..if closed { n } else { n - 1 } {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (len / 26.0).ceil().max(1.0) as usize;
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let amp = if len > 40.0 { 2.6 } else { 0.8 };
            out.push((x + (noise(x * 0.021, y * 0.021) - 0.5) * amp, y + (noise(x * 0.021 + 40.0, y * 0.021) - 0.5) * amp));
        }
    }
    if !closed {
        out.push(pts[n - 1]);
    }
    out
}

/// Weicher runder Tupfer; `img` ist der Ausschnitt ab (at.x, at.y)
fn dab(img: &mut Image, at: Rect, x: f32, y: f32, r: f32, col: Color, hard: f32) {
    let (x, y) = (x - at.x as f32, y - at.y as f32);
    let (x0, x1) = ((x - r).floor().max(0.0) as i32, ((x + r).ceil() as i32).min(img.w));
    let (y0, y1) = ((y - r).floor().max(0.0) as i32, ((y + r).ceil() as i32).min(img.h));
    let rgb = [col.r, col.g, col.b].map(|v| v * 255.0);
    for py in y0..y1 {
        for px in x0..x1 {
            let q = 1.0 - ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)) / (r * r);
            if q <= 0.0 {
                continue;
            }
            let a = (col.a * (q / (1.0 - hard * 0.92)).min(1.0).powf(2.0 - hard)).min(1.0);
            let d = &mut img.px[(py * img.w + px) as usize];
            let ch = |s: u32, v: f32| ((*d >> s & 255) as f32 * (1.0 - a) + v * a + 0.5) as u32;
            *d = ch(24, 255.0) << 24 | ch(16, rgb[0]) << 16 | ch(8, rgb[1]) << 8 | ch(0, rgb[2]);
        }
    }
}

/// Himmel mit Sternen, Mond oder Sonne und Wolken im Fenster `[x, y, w, h]`
fn paint_sky(b: &mut Brush, s: &Sky, win: [f32; 4], clouds: usize) {
    let [x, y, w, h] = win;
    b.mask(&poly(&[(x - 6.0, y - 6.0), (x + w + 6.0, y - 6.0), (x + w + 6.0, y + h + 6.0), (x - 6.0, y + h + 6.0)], true), None, &|t| if t < 0.55 { s.top.mix(s.mid, t / 0.55) } else { s.mid.mix(s.low, (t - 0.55) / 0.45) });
    let night = 1.0 - s.day;
    for i in 0..130 {
        let (sx, sy, r) = (x + b.rnd() * w, y + b.rnd().powf(1.6) * h * 0.75, b.rnd());
        let col = if i % 5 == 0 { c(0xffd8f0) } else { c(0xe4e0ff) };
        b.dot(sx, sy, 0.8 + 2.1 * r * r, col.with_alpha(night * night * (0.35 + 0.6 * r)));
    }
    // Sonne und Mond ziehen von links nach rechts durchs Fenster
    if s.elev > -3.0 {
        let t = (s.ha / 110.0).clamp(-1.0, 1.0);
        let (sx, sy) = (x + w * (0.5 + 0.40 * t), y + h * (0.86 - (s.elev.max(0.0) / 42.0).min(1.0) * 0.62));
        let warm = c(0xffb070).mix(c(0xfff3c8), (s.elev / 14.0).clamp(0.0, 1.0));
        b.dab(sx, sy, 300.0, warm.with_alpha(0.5), 0.0);
        b.dab(sx, sy, 120.0, c(0xfff0c8).with_alpha(0.6), 0.0);
        b.dot(sx, sy, 46.0, c(0xfffae8).mix(warm, 0.25));
    }
    if s.elev < -4.0 {
        let ha = if s.ha > 0.0 { s.ha - 180.0 } else { s.ha + 180.0 };
        let t = (ha / 120.0).clamp(-1.0, 1.0);
        let (mx, my) = (x + w * (0.5 + 0.36 * t), y + h * (0.24 + 0.34 * t * t));
        let a = ((-s.elev - 4.0) / 4.0).clamp(0.0, 1.0);
        b.dab(mx, my, 250.0, c(0xd8a8f0).with_alpha(0.32 * a), 0.0);
        b.dot(mx, my, 84.0, c(0xf0d0e4).with_alpha(a));
        for (dx, dy, r, sh) in [(-34.0, -30.0, 22.0, 0.4), (18.0, -44.0, 14.0, 0.3), (-8.0, 26.0, 27.0, 0.38), (40.0, 6.0, 17.0, 0.34), (-50.0, 16.0, 11.0, 0.3), (30.0, 46.0, 12.0, 0.3), (2.0, -10.0, 9.0, 0.28)] {
            b.dab(mx + dx, my + dy, r, c(0xc08cc4).with_alpha(sh * a), 0.55);
        }
    }
    // Wolkenbänke aus vielen Tupfern
    for bank in 0..clouds {
        let (cx, cy) = (x + w * ((bank as f32 * 0.618 + 0.1) % 1.0), y + h * (0.34 + 0.56 * ((bank as f32 * 0.37 + 0.2) % 1.0)));
        let size = 0.6 + 0.7 * b.rnd();
        for i in 0..46 {
            let t = b.rnd() * 2.0 - 1.0;
            let up = b.rnd();
            let r = (22.0 + 46.0 * b.rnd()) * size * (1.15 - t.abs() * 0.7);
            let col = if i < 18 { s.cloud[0] } else if up > 0.45 { s.cloud[2] } else { s.cloud[1] };
            let al = if i < 18 { 0.42 } else { 0.30 };
            b.dab(cx + t * 215.0 * size, cy - up * 52.0 * size * (1.0 - t * t) + if i < 18 { 22.0 } else { 0.0 }, r, col.with_alpha(al), 0.66);
        }
    }
}

/// Schlafende Katze, liegt nach rechts; (x, y) ist die Mitte unten. `hang`: Der Schwanz hängt herab.
#[allow(clippy::too_many_arguments)]
fn cat_sleeping(b: &mut Brush, x: f32, y: f32, s: f32, hang: bool, fur: Color, light: Color, parts: &mut Vec<Part>) {
    let at = |a: f32, d: f32| (x + a * s, y + d * s);
    let tail = curve(&[at(-92.0, -44.0), at(-108.0, -14.0), at(-104.0, 26.0), at(-84.0, 62.0), at(-62.0, 84.0), at(-54.0, 78.0), at(-70.0, 48.0), at(-84.0, 16.0), at(-80.0, -10.0)], true);
    if hang {
        b.wash(&tail, light.mix(fur, 0.5), fur);
        b.line_raw(&tail, true, 2.8, b.ink);
    }
    let body = curve(&[at(-104.0, -22.0), at(-86.0, -56.0), at(-48.0, -72.0), at(0.0, -66.0), at(46.0, -50.0), at(78.0, -40.0), at(84.0, -8.0), at(60.0, 0.0), at(-60.0, 0.0), at(-96.0, -2.0)], true);
    b.wash(&body, light, fur);
    b.line_raw(&body, true, 2.8, b.ink);
    for (i, a) in [-60.0, -38.0, -14.0, 10.0].into_iter().enumerate() {
        let d = [-69.0, -71.0, -68.0, -62.0][i];
        b.line_raw(&curve(&[at(a, d), at(a + 5.0, d + 12.0), at(a + 3.0, d + 24.0)], false), false, 5.0, fur.mix(Color::BLACK, 0.35).with_alpha(0.6));
    }
    b.ink(&curve(&[at(-44.0, -46.0), at(-18.0, -34.0), at(-12.0, -12.0), at(-20.0, 0.0)], false), 2.2);
    let paw = curve(&[at(-22.0, -9.0), at(4.0, -13.0), at(26.0, -7.0), at(24.0, 2.0), at(-18.0, 2.0)], true);
    b.wash(&paw, light, fur);
    b.line_raw(&paw, true, 2.4, b.ink);
    let head = curve(&[at(62.0, -40.0), at(84.0, -49.0), at(108.0, -40.0), at(119.0, -20.0), at(106.0, -3.0), at(80.0, 0.0), at(62.0, -10.0)], true);
    for e in [[at(66.0, -39.0), at(69.0, -66.0), at(86.0, -47.0)], [at(94.0, -46.0), at(113.0, -60.0), at(112.0, -34.0)]] {
        b.shape(&e, light, fur);
        let m = ((e[0].0 + e[1].0 * 1.4 + e[2].0) / 3.4, (e[0].1 + e[1].1 * 1.4 + e[2].1) / 3.4);
        b.dab(m.0, m.1, 7.0 * s, c(0xd88a98).with_alpha(0.7), 0.3);
    }
    b.wash(&head, light, fur);
    b.line_raw(&head, true, 2.6, b.ink);
    b.ink(&curve(&[at(76.0, -22.0), at(82.0, -18.0), at(89.0, -21.0)], false), 2.4);
    b.ink(&curve(&[at(101.0, -20.0), at(107.0, -16.0), at(112.0, -19.0)], false), 2.4);
    b.dot(at(97.0, -11.0).0, at(97.0, -11.0).1, 2.6 * s, c(0xe08898));
    let front = curve(&[at(74.0, -4.0), at(98.0, -8.0), at(120.0, -4.0), at(118.0, 3.0), at(76.0, 3.0)], true);
    b.wash(&front, light, fur);
    b.line_raw(&front, true, 2.4, b.ink);
    let mut go = |kind, a: f32, d: f32, rx: f32, ry: f32, dx: f32, dy: f32| {
        let p = at(a, d);
        parts.push(Part::Move { kind, cx: p.0, cy: p.1, rx: rx * s, ry: ry * s, dx: dx * s, dy: dy * s });
    };
    go(Kind::Breath, -34.0, -62.0, 74.0, 58.0, 0.0, -3.6);
    if hang {
        go(Kind::Tail, -66.0, 78.0, 48.0, 58.0, 13.0, -2.0);
    }
    go(Kind::Ear, 69.0, -62.0, 17.0, 20.0, -5.0, 1.5);
    go(Kind::Ear, 112.0, -56.0, 16.0, 18.0, 4.5, 2.0);
}

/// Sitzende Katze von hinten, schaut aus dem Fenster; (x, y) ist die Mitte unten
fn cat_sitting(b: &mut Brush, x: f32, y: f32, s: f32, fur: Color, light: Color, parts: &mut Vec<Part>) {
    let at = |a: f32, d: f32| (x + a * s, y + d * s);
    let tail = curve(&[at(34.0, -14.0), at(66.0, -10.0), at(96.0, -16.0), at(114.0, -34.0), at(124.0, -30.0), at(116.0, -8.0), at(88.0, 6.0), at(50.0, 7.0), at(28.0, 4.0)], true);
    b.wash(&tail, light, fur);
    b.line_raw(&tail, true, 2.8, b.ink);
    let body = curve(&[at(-20.0, -104.0), at(20.0, -104.0), at(37.0, -70.0), at(48.0, -30.0), at(42.0, 2.0), at(0.0, 7.0), at(-42.0, 2.0), at(-48.0, -30.0), at(-37.0, -70.0)], true);
    b.wash(&body, light, fur);
    b.line_raw(&body, true, 2.8, b.ink);
    for d in [-84.0, -66.0, -48.0] {
        b.line_raw(&curve(&[at(-15.0, d), at(0.0, d + 5.0), at(15.0, d)], false), false, 5.5, fur.mix(Color::BLACK, 0.35).with_alpha(0.55));
    }
    b.ink(&curve(&[at(-33.0, -36.0), at(-22.0, -16.0), at(-24.0, 2.0)], false), 2.0);
    b.ink(&curve(&[at(33.0, -36.0), at(22.0, -16.0), at(24.0, 2.0)], false), 2.0);
    b.shape(&[at(-33.0, -122.0), at(-31.0, -158.0), at(-6.0, -140.0)], light, fur);
    b.shape(&[at(33.0, -122.0), at(31.0, -158.0), at(6.0, -140.0)], light, fur);
    let head = curve(&[at(0.0, -145.0), at(27.0, -137.0), at(36.0, -117.0), at(26.0, -98.0), at(0.0, -92.0), at(-26.0, -98.0), at(-36.0, -117.0), at(-27.0, -137.0)], true);
    b.wash(&head, light.mix(Color::WHITE, 0.08), light.mix(fur, 0.55));
    b.line_raw(&head, true, 2.6, b.ink);
    for a in [-10.0, 0.0, 10.0] {
        b.line_raw(&[at(a, -141.0), at(a * 0.8, -125.0)], false, 4.0, fur.mix(Color::BLACK, 0.35).with_alpha(0.55));
    }
    let mut go = |kind, a: f32, d: f32, rx: f32, ry: f32, dx: f32, dy: f32| {
        let p = at(a, d);
        parts.push(Part::Move { kind, cx: p.0, cy: p.1, rx: rx * s, ry: ry * s, dx: dx * s, dy: dy * s });
    };
    go(Kind::Breath, 0.0, -62.0, 74.0, 62.0, 0.0, -2.8);
    go(Kind::Tail, 116.0, -20.0, 44.0, 34.0, -5.0, -7.0);
    go(Kind::Ear, -31.0, -154.0, 18.0, 22.0, -5.0, 1.0);
    go(Kind::Ear, 31.0, -154.0, 18.0, 22.0, 5.0, 1.0);
    go(Kind::Head, 0.0, -122.0, 62.0, 56.0, 7.0, 1.5);
}

/// Runde Wanduhr ohne Zeiger
fn wall_clock(b: &mut Brush, x: f32, y: f32, r: f32, rim: Color, parts: &mut Vec<Part>) {
    b.dot(x, y, r + 11.0, b.ink);
    b.dot(x, y, r + 8.5, rim);
    b.dot(x, y, r + 1.5, b.ink);
    b.dot(x, y, r - 0.5, c(0xf4ead8));
    for i in 0..12 {
        let (s, co) = (i as f32 / 12.0 * std::f32::consts::TAU).sin_cos();
        let (a, w) = if i % 3 == 0 { (0.76, 3.4) } else { (0.85, 2.0) };
        b.line_raw(&[(x + s * r * a, y - co * r * a), (x + s * r * 0.93, y - co * r * 0.93)], false, w, c(0x4a3448));
    }
    parts.push(Part::Hands { cx: x, cy: y, r: r - 3.0, color: c(0x34222e) });
}

/// Was eine Szene ausmacht, bevor das Licht dazukommt
struct Draft {
    out: Brush,
    room: Brush,
    lights: Vec<Light>,
    glows: Vec<Glow>,
    /// Lämpchen: Stelle, Größe, Farbe
    bulbs: Vec<(f32, f32, f32, Color)>,
    parts: Vec<Part>,
    /// Bewegte Luft im Bereich [x, y, Breite, Höhe]; true = draußen, das Zimmer steht davor
    air: Vec<(What, [f32; 4], Color, bool)>,
}

/// Szene malen. `lamp`: Lampe an oder aus; `None` = abends von selbst an.
pub fn paint(name: &str, w: i32, h: i32, unix: i64, lamp: Option<bool>) -> Painted {
    let fit = Fit::cover(1920, 1080, w, h);
    let s = sky(unix);
    let lamp_on = lamp.unwrap_or_else(|| lamp_auto(unix));
    let d = match name {
        "stadtblick" => city(w, h, fit, &s),
        "winterhuette" => cabin(w, h, fit, &s),
        "weihnachtsstube" => more::christmas(w, h, fit, &s),
        "regencafe" => more::cafe(w, h, fit, &s),
        "leseecke" => more::library(w, h, fit, &s),
        "strandhaus" => more::beach(w, h, fit, &s),
        _ => stars(w, h, fit, &s),
    };
    let full = Rect::new(0, 0, w, h);
    let img = compose(&d, &s, full, lamp_on);
    let other = d.lights.iter().find(|l| l.lamp).and_then(|l| {
        let (x0, y0) = (fit.x(l.x - l.r).floor() as i32, fit.y(l.y - l.r).floor() as i32);
        let n = (2.0 * l.r * fit.k).ceil() as i32 + 1;
        let r = Rect::new(x0, y0, n, n).intersect(&full);
        (!r.is_empty()).then(|| (r, compose(&d, &s, r, !lamp_on)))
    });
    let air = d.air.iter().filter_map(|(what, [x, y, ww, hh], col, outside)| {
        let (x0, y0) = (fit.x(*x).floor() as i32, fit.y(*y).floor() as i32);
        let r = Rect::new(x0, y0, fit.x(x + ww).ceil() as i32 - x0, fit.y(y + hh).ceil() as i32 - y0).intersect(&full);
        let mask = if *outside { d.room.img.crop(r).px.iter().map(|p| 255 - (p >> 24) as u8).collect() } else { Vec::new() };
        let what = match what {
            What::Lights(l) => What::Lights(l.iter().map(|b| (fit.x(b.0), fit.y(b.1), b.2 * fit.k, b.3)).collect()),
            w => w.clone(),
        };
        (!r.is_empty()).then_some(Air { what, r, mask, k: fit.k, col: *col })
    });
    Painted { img, parts: d.parts, fit, other, lamp_on, air: air.collect() }
}

/// Ausschnitt `r` mit Licht zusammensetzen
fn compose(d: &Draft, s: &Sky, r: Rect, lamp: bool) -> Image {
    let f = d.room.f;
    let mut img = d.out.img.crop(r);
    let lights: Vec<&Light> = d.lights.iter().filter(|l| lamp || !l.lamp).collect();
    // Das Licht ändert sich langsam: im groben Raster rechnen, dazwischen mischen
    const G: i32 = 8;
    let (x0, y0) = (r.x / G, r.y / G);
    let (gw, gh) = (r.right() / G - x0 + 2, r.bottom() / G - y0 + 2);
    let mut grid = vec![[0f32; 3]; (gw * gh) as usize];
    for (i, g) in grid.iter_mut().enumerate() {
        let (px, py) = (((x0 + i as i32 % gw) * G) as f32, ((y0 + i as i32 / gw) * G) as f32);
        let (x, y) = ((px - f.ox) / f.k, (py - f.oy) / f.k);
        // Unruhe wie von Wasserfarbe
        let grain = 0.95 + 0.1 * noise(x * 0.011, y * 0.011) + 0.05 * noise(x * 0.05, y * 0.05);
        let mut l = s.ambient;
        for li in &lights {
            let q = 1.0 - ((x - li.x).powi(2) + (y - li.y).powi(2)) / (li.r * li.r);
            if q > 0.0 {
                (0..3).for_each(|n| l[n] += li.col[n] * q * q);
            }
        }
        *g = l.map(|v| v * grain * 256.0);
    }
    for y in 0..r.h {
        let gy = r.y + y;
        let (row, fy) = ((gy / G - y0) as usize * gw as usize, (gy % G) as f32 / G as f32);
        let from = ((gy * d.room.img.w) + r.x) as usize;
        for (x, (dst, p)) in img.px[(y * r.w) as usize..((y + 1) * r.w) as usize].iter_mut().zip(&d.room.img.px[from..from + r.w as usize]).enumerate() {
            let a = p >> 24;
            if a == 0 {
                *dst |= 0xff00_0000;
                continue;
            }
            let gx = r.x + x as i32;
            let (gi, fx) = (row + (gx / G - x0) as usize, (gx % G) as f32 / G as f32);
            let (g0, g1, g2, g3) = (&grid[gi], &grid[gi + 1], &grid[gi + gw as usize], &grid[gi + gw as usize + 1]);
            let lit = |n: usize, sh: u32| {
                let l = (g0[n] * (1.0 - fx) + g1[n] * fx) * (1.0 - fy) + (g2[n] * (1.0 - fx) + g3[n] * fx) * fy;
                let v = ((p >> sh & 255) as f32 * l) as u32 >> 8;
                // Helle Stellen sanft auslaufen lassen statt abschneiden
                let v = if v > 200 { 200 + (v - 200) * 55 / (v - 145) } else { v };
                (v + (*dst >> sh & 255) * (255 - a) / 255).min(255)
            };
            *dst = 0xff00_0000 | lit(0, 16) << 16 | lit(1, 8) << 8 | lit(2, 0);
        }
    }
    for g in d.glows.iter().filter(|g| lamp || !g.lamp) {
        dab(&mut img, r, f.x(g.x), f.y(g.y), g.r * f.k, g.col, 0.0);
    }
    for (x, y, size, col) in &d.bulbs {
        img.canvas().fill_circle(f.x(*x) - r.x as f32, f.y(*y) - r.y as f32, size * f.k, *col);
    }
    // Rundungsreste: das Bild ist überall deckend
    img.px.iter_mut().for_each(|p| *p |= 0xff00_0000);
    img
}

impl Draft {
    fn new(w: i32, h: i32, f: Fit, ink: Color) -> Draft {
        Draft { out: Brush::new(w, h, f, ink), room: Brush::new(w, h, f, ink), lights: Vec::new(), glows: Vec::new(), bulbs: Vec::new(), parts: Vec::new(), air: Vec::new() }
    }
    fn light(&mut self, x: f32, y: f32, r: f32, col: [f32; 3], lamp: bool) {
        self.lights.push(Light { x, y, r, col, lamp });
    }
    fn glow(&mut self, x: f32, y: f32, r: f32, col: Color, lamp: bool) {
        self.glows.push(Glow { x, y, r, col, lamp });
    }
    fn fairy(&mut self, at: Vec<P>, on: f32) {
        for (x, y) in at {
            self.glow(x, y, 46.0, c(0xffc890).with_alpha(0.26 * on), false);
            self.bulbs.push((x, y, 6.4, c(0x2a1430)));
            self.bulbs.push((x, y, 5.0, c(0xb8a088).mix(c(0xfff0b0), 0.25 + 0.75 * on)));
        }
    }
}

// ------------------------------------------------------------------ Sternenzimmer

fn stars(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x170a2c));
    let win = [560.0, 92.0, 800.0, 500.0];
    paint_sky(&mut d.out, s, win, 9);
    let on = 1.0 - s.day * 0.75;
    let b = &mut d.room;
    b.wall(win, c(0x9a78c8), c(0x8a68b8));
    // Dachschräge links und rechts
    b.shape(&[(-20.0, -20.0), (330.0, -20.0), (-20.0, 330.0)], c(0x7a58a8), c(0x6a4a98));
    b.shape(&[(1940.0, -20.0), (1600.0, -20.0), (1940.0, 320.0)], c(0x7a58a8), c(0x6a4a98));
    // Fußboden und Teppich
    b.shape(&[(-20.0, 856.0), (1940.0, 856.0), (1940.0, 1100.0), (-20.0, 1100.0)], c(0x7c5a94), c(0x5c4078));
    for x in [180.0, 460.0, 740.0, 1020.0, 1300.0, 1580.0] {
        b.ink(&[(x + (x - 960.0) * -0.06, 858.0), (x + (x - 960.0) * 0.22, 1090.0)], 1.8);
    }
    let rug = [(600.0, 902.0), (1320.0, 902.0), (1440.0, 1078.0), (480.0, 1078.0)];
    b.shape(&rug, c(0xa884c8), c(0x9070b8));
    b.ink(&[(632.0, 922.0), (1290.0, 922.0), (1392.0, 1060.0), (530.0, 1060.0), (632.0, 922.0)], 2.2);
    // Fensterrahmen
    let frame = c(0x4a3068);
    let [x, y, ww, hh] = win;
    for (fx, fy, fw, fh) in [(x - 22.0, y - 24.0, ww + 44.0, 26.0), (x - 22.0, y - 4.0, 24.0, hh + 10.0), (x + ww - 2.0, y - 4.0, 24.0, hh + 10.0), (x + ww / 2.0 - 9.0, y, 18.0, hh), (x, y + 218.0, ww, 16.0)] {
        b.boxed(fx, fy, fw, fh, frame);
    }
    b.curtain(478.0, 590.0, 62.0, 640.0, -34.0, c(0xc8a0e8));
    b.curtain(1442.0, 1330.0, 62.0, 640.0, 34.0, c(0xc8a0e8));
    b.boxed(456.0, 50.0, 1008.0, 13.0, c(0x5a3c78));
    // Fensterbank mit Fächern darunter
    b.boxed(520.0, 592.0, 880.0, 26.0, c(0xe8b8c8));
    b.boxed(540.0, 618.0, 840.0, 238.0, c(0x8a4a88));
    for i in 0..3 {
        let x = 560.0 + i as f32 * 270.0;
        b.boxed(x, 660.0, 256.0, 178.0, c(0x3c2456));
    }
    let books = [0xd86a78, 0x5a88c8, 0xe8b860, 0x68b098, 0xb878c8, 0xe89068, 0x7080d0, 0xc85a88];
    for (i, v) in books.into_iter().enumerate() {
        let tall = 92.0 + ((i * 37) % 40) as f32;
        b.boxed(582.0 + i as f32 * 21.0, 836.0 - tall, 19.0, tall, c(v));
    }
    b.plant(1012.0, 836.0, 62.0, 6, c(0xd88870), c(0x4a9a78));
    b.boxed(862.0, 800.0, 58.0, 36.0, c(0x88a8d8));
    b.boxed(1128.0, 772.0, 172.0, 64.0, c(0xc89878));
    b.ink(&[(1190.0, 800.0), (1238.0, 800.0)], 5.0);
    // Hocker mit Kissen
    b.pillow(1214.0, 752.0, 120.0, 40.0, 0.0, c(0xf0a8c0));
    cat_sleeping(b, 985.0, 594.0, 1.12, true, c(0x4a3a72), c(0x8a74b8), &mut d.parts);
    b.plant(1300.0, 594.0, 84.0, 7, c(0xd87898), c(0x58a888));
    // Schreibtisch links
    b.shape(&[(-20.0, 700.0), (492.0, 648.0), (560.0, 676.0), (-20.0, 790.0)], c(0xe0a8a8), c(0xd098a0));
    b.shape(&[(-20.0, 790.0), (560.0, 676.0), (560.0, 712.0), (-20.0, 836.0)], c(0xa06088), c(0x905880));
    b.shape(&[(-20.0, 836.0), (330.0, 762.0), (330.0, 1100.0), (-20.0, 1100.0)], c(0x84487c), c(0x643866));
    for i in 0..3 {
        let y = 842.0 + i as f32 * 84.0;
        b.shape(&[(24.0, y + 24.0), (306.0, y - 30.0), (306.0, y + 38.0), (24.0, y + 96.0)], c(0x9a5a8c), c(0x8a4e80));
        b.ink(&[(140.0, y + 34.0), (194.0, y + 24.0)], 6.0);
    }
    // Bildschirm mit Verlauf
    b.shape(&[(196.0, 690.0), (300.0, 670.0), (318.0, 686.0), (206.0, 710.0)], c(0x8890b8), c(0x7880a8));
    b.shape(&[(236.0, 620.0), (268.0, 614.0), (272.0, 684.0), (240.0, 690.0)], c(0x9098c0), c(0x7880a8));
    b.shape(&[(118.0, 452.0), (388.0, 424.0), (396.0, 612.0), (126.0, 652.0)], c(0x343050), c(0x2a2644));
    // Tastatur und Maus
    b.shape(&[(300.0, 704.0), (452.0, 676.0), (478.0, 690.0), (322.0, 722.0)], c(0xc8b8d8), c(0xb0a0c8));
    for i in 1..4 {
        let t = i as f32 / 4.0;
        b.ink(&[(300.0 + 22.0 * t, 704.0 + 18.0 * t), (452.0 + 26.0 * t, 676.0 + 14.0 * t)], 1.2);
    }
    b.plant(58.0, 742.0, 92.0, 7, c(0xc86a78), c(0x4e9a80));
    // Regal mit Ranken
    b.boxed(60.0, 318.0, 350.0, 20.0, c(0xb87898));
    for (i, v) in [0x68a0c8, 0xe8a868, 0xc86890, 0x78b890, 0x8878d0].into_iter().enumerate() {
        let tall = 74.0 + ((i * 29) % 34) as f32;
        b.boxed(86.0 + i as f32 * 23.0, 318.0 - tall, 21.0, tall, c(v));
    }
    b.plant(338.0, 318.0, 62.0, 6, c(0xe0a078), c(0x58a07c));
    b.vine(318.0, 300.0, 170.0, -16.0, c(0x4a9478));
    b.vine(362.0, 300.0, 118.0, 14.0, c(0x5aa486));
    // Rechts: Schränkchen mit Lampe und Wecker
    b.shape(&[(1420.0, 640.0), (1700.0, 640.0), (1760.0, 690.0), (1420.0, 690.0)], c(0xecb4c0), c(0xe0a4b4));
    b.boxed(1420.0, 690.0, 340.0, 196.0, c(0x9a4a78));
    b.boxed(1440.0, 712.0, 146.0, 152.0, c(0xa85684));
    b.boxed(1596.0, 712.0, 146.0, 152.0, c(0xa85684));
    b.dot(1572.0, 788.0, 6.0, c(0xf0c890));
    b.dot(1610.0, 788.0, 6.0, c(0xf0c890));
    // Lampe
    b.boxed(1500.0, 560.0, 9.0, 88.0, c(0xc070a8));
    b.shape(&curve(&[(1466.0, 652.0), (1504.0, 642.0), (1542.0, 652.0), (1504.0, 662.0)], true), c(0xd080b8), c(0xb868a0));
    b.shape(&[(1470.0, 462.0), (1540.0, 462.0), (1572.0, 566.0), (1438.0, 566.0)], c(0xffd8e8), c(0xf8b8d0));
    // Wecker
    b.shape(&curve(&[(1586.0, 612.0), (1640.0, 604.0), (1712.0, 612.0), (1718.0, 664.0), (1650.0, 672.0), (1582.0, 664.0)], true), c(0x6a5488), c(0x54406e));
    b.boxed(1598.0, 620.0, 106.0, 40.0, c(0x1a1020));
    d.parts.push(Part::Digital { x: 1602.0, y: 624.0, w: 98.0, h: 32.0, rise: 0.0, color: c(0xff4a50), back: c(0x140810) });
    // Bilder an der Wand
    b.shape(&[(1530.0, 214.0), (1664.0, 208.0), (1670.0, 392.0), (1536.0, 398.0)], c(0x4a4690), c(0x6a4a98));
    b.dot(1602.0, 296.0, 34.0, c(0xf0b070));
    b.line_raw(&curve(&[(1546.0, 318.0), (1602.0, 306.0), (1656.0, 272.0)], false), false, 6.0, c(0xf8d8a0));
    b.shape(&[(1720.0, 336.0), (1812.0, 342.0), (1808.0, 452.0), (1716.0, 446.0)], c(0xe890b0), c(0xd880a8));
    b.shape(&curve(&[(1764.0, 418.0), (1738.0, 388.0), (1750.0, 368.0), (1765.0, 380.0), (1780.0, 370.0), (1792.0, 390.0)], true), c(0xfff0f0), c(0xffd8e0));
    // Bett rechts unten
    b.shape(&curve(&[(1500.0, 884.0), (1620.0, 846.0), (1800.0, 836.0), (1960.0, 850.0), (1980.0, 1120.0), (1470.0, 1120.0), (1470.0, 960.0)], true), c(0xe08aa8), c(0xb06090));
    b.pillow(1800.0, 830.0, 270.0, 116.0, 0.05, c(0xf4c4d4));
    b.shape(&curve(&[(1490.0, 960.0), (1640.0, 916.0), (1800.0, 936.0), (1960.0, 906.0), (1990.0, 1130.0), (1460.0, 1130.0)], true), c(0x8a78d0), c(0x6a58b0));
    for (a, e) in [(1580.0, 1550.0), (1700.0, 1690.0), (1830.0, 1850.0)] {
        b.ink(&curve(&[(a, 944.0), (a - 12.0, 1000.0), (e, 1080.0)], false), 2.2);
    }
    let l1 = b.garland(&[(1400.0, 118.0), (1470.0, 176.0), (1590.0, 176.0), (1690.0, 96.0), (1770.0, 170.0), (1880.0, 210.0), (1940.0, 180.0)], 44.0);
    let l2 = b.garland(&[(-20.0, 420.0), (60.0, 440.0), (130.0, 396.0), (240.0, 410.0), (340.0, 380.0), (440.0, 400.0), (480.0, 380.0)], 44.0);
    d.fairy(l1, on);
    d.fairy(l2, on);
    d.light(960.0, 340.0, 900.0, s.window, false);
    d.light(1700.0, 170.0, 380.0, [0.30 * on, 0.18 * on, 0.10 * on], false);
    d.light(230.0, 420.0, 380.0, [0.26 * on, 0.16 * on, 0.10 * on], false);
    d.light(256.0, 560.0, 330.0, [0.05, 0.30 * on, 0.36 * on], false);
    d.light(1505.0, 540.0, 560.0, [0.95, 0.50, 0.52], true);
    d.glow(1505.0, 520.0, 250.0, c(0xffb8d8).with_alpha(0.42), true);
    d.parts.push(Part::Lamp { cx: 1505.0, cy: 540.0, r: 560.0, hit: [1436.0, 458.0, 138.0, 206.0] });
    screen(&mut d, &[(130.0, 462.0), (378.0, 436.0), (385.0, 603.0), (137.0, 640.0)], on);
    d
}

/// Leuchtender Bildschirm: als Lichtfläche nach draußen gestanzt, damit ihn nichts abdunkelt
fn screen(d: &mut Draft, q: &[P; 4], on: f32) {
    d.out.wash(q, c(0x58d8e0), c(0x3a90d8));
    let hills = [q[3], (q[3].0 + 1.0, q[3].1 - 46.0), (q[3].0 + 82.0, q[3].1 - 92.0), (q[3].0 + 160.0, q[3].1 - 62.0), (q[2].0, q[2].1 - 70.0), q[2]];
    d.out.flat(&hills, c(0x3a68c0));
    d.out.dot(q[1].0 - 66.0, q[1].1 + 52.0, 19.0, c(0xfff0d0));
    cut(&mut d.room, q);
    d.glow((q[0].0 + q[1].0) / 2.0, (q[0].1 + q[2].1) / 2.0, 260.0, c(0x60d8f0).with_alpha(0.13 * on), false);
}

/// Loch in die Zimmerebene schneiden
fn cut(b: &mut Brush, q: &[P]) {
    let path = poly(q, true);
    let (w, h) = (b.img.w as usize, b.img.h as usize);
    let m = path.fill_mask(w, h, b.f.k, b.f.ox, b.f.oy);
    for (p, a) in b.img.px.iter_mut().zip(m).filter(|(_, a)| *a > 0) {
        *p = crate::canvas::scale_px(*p, 256 - a as u32 - (a as u32 >> 7));
    }
}

// ------------------------------------------------------------------ Stadtblick

fn city(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x0c1436));
    let win = [430.0, 60.0, 1080.0, 560.0];
    paint_sky(&mut d.out, s, win, 5);
    let night = 1.0 - s.day;
    // Drei Reihen Hochhäuser, hinten blass
    let rows = [(0.62, 250.0, 34, 0.0), (0.36, 180.0, 26, 13.0), (0.12, 96.0, 18, 29.0)];
    for (haze, base, n, shift) in rows {
        let step = win[2] / n as f32 * 1.35;
        for i in 0..n {
            let x = win[0] - 40.0 + shift + i as f32 * step;
            if x > win[0] + win[2] {
                break;
            }
            let (r1, r2) = (d.out.rnd(), d.out.rnd());
            let (bw, bh) = (step * (0.62 + 0.42 * r1), base * (0.72 + 0.95 * r2 * r2));
            let top = win[1] + win[3] - bh;
            let dark = c(0x1c2c6c).mix(c(0x7a96c0), s.day);
            let col = dark.mix(s.low, haze * 0.8);
            d.out.wash(&[(x, top), (x + bw, top), (x + bw, win[1] + win[3] + 4.0), (x, win[1] + win[3] + 4.0)], col, col.mix(s.low, 0.22));
            if r1 > 0.72 {
                d.out.line_raw(&[(x + bw / 2.0, top - 34.0 * r2 - 8.0), (x + bw / 2.0, top)], false, 2.4, col);
                d.out.dot(x + bw / 2.0, top - 34.0 * r2 - 9.0, 2.6, c(0xff6a70).with_alpha(0.3 + 0.7 * night));
            }
            let (gx, gy) = (9.0 + haze * -3.0, 13.0 - haze * 4.0);
            let mut wy = top + 9.0;
            while wy < win[1] + win[3] - 6.0 {
                let mut wx = x + 6.0;
                while wx + gx * 0.6 < x + bw - 4.0 {
                    let r = d.out.rnd();
                    // Abends gehen nach und nach die Fenster an
                    let lit = r < 0.52 * night;
                    let col = if lit { [c(0xffdc90), c(0x9ae8ff), c(0xffb888)][(r * 97.0) as usize % 3].with_alpha(0.85 - haze * 0.5) } else { Color::WHITE.with_alpha(0.05 + 0.10 * s.day) };
                    d.out.flat(&[(wx, wy), (wx + gx * 0.56, wy), (wx + gx * 0.56, wy + gy * 0.5), (wx, wy + gy * 0.5)], col);
                    wx += gx;
                }
                wy += gy;
            }
        }
    }
    d.out.dab(970.0, 640.0, 560.0, s.low.with_alpha(0.28), 0.0);
    let b = &mut d.room;
    b.wall(win, c(0x7a90cc), c(0x6a80c0));
    b.shape(&[(-20.0, 890.0), (1940.0, 890.0), (1940.0, 1100.0), (-20.0, 1100.0)], c(0x5a6cae), c(0x465898));
    b.shape(&curve(&[(260.0, 1010.0), (700.0, 968.0), (1240.0, 968.0), (1660.0, 1010.0), (1560.0, 1080.0), (960.0, 1100.0), (360.0, 1080.0)], true), c(0xc8a8d8), c(0xb090c8));
    // Rahmen
    let fc = c(0x32427e);
    let [x, y, ww, hh] = win;
    for (fx, fy, fw, fh) in [(x - 18.0, y - 20.0, ww + 36.0, 22.0), (x - 18.0, y - 4.0, 20.0, hh + 8.0), (x + ww - 2.0, y - 4.0, 20.0, hh + 8.0), (x + 262.0, y, 15.0, hh), (x + 800.0, y, 15.0, hh)] {
        b.boxed(fx, fy, fw, fh, fc);
    }
    b.curtain(286.0, 452.0, 24.0, 900.0, -46.0, c(0x6f8ed8));
    b.curtain(1654.0, 1488.0, 24.0, 760.0, 46.0, c(0x6f8ed8));
    b.boxed(262.0, 12.0, 1416.0, 13.0, c(0x46589c));
    // Sims mit Vasen, Büchern und Pflanzen
    b.boxed(400.0, 620.0, 1140.0, 22.0, c(0xa8b8e8));
    b.boxed(420.0, 642.0, 1100.0, 112.0, c(0x5a74b8));
    for i in 0..3 {
        b.boxed(440.0 + i as f32 * 358.0, 656.0, 344.0, 84.0, c(0x6680c4));
        b.ink(&[(588.0 + i as f32 * 358.0, 676.0), (638.0 + i as f32 * 358.0, 676.0)], 6.0);
    }
    b.plant(486.0, 620.0, 86.0, 7, c(0x8898d8), c(0x4aa08c));
    b.boxed(566.0, 566.0, 112.0, 54.0, c(0xc8a8c8));
    b.boxed(560.0, 556.0, 124.0, 14.0, c(0xd8b8d4));
    for (i, (v, w)) in [(0xe88aa0u32, 92.0), (0x78a8e0, 78.0), (0xf0c088, 86.0)].into_iter().enumerate() {
        b.boxed(1050.0 - w / 2.0, 604.0 - i as f32 * 16.0, w, 16.0, c(v));
    }
    b.shape(&curve(&[(1158.0, 620.0), (1146.0, 586.0), (1160.0, 556.0), (1158.0, 528.0), (1182.0, 528.0), (1180.0, 556.0), (1194.0, 586.0), (1182.0, 620.0)], true), c(0x9ad0e8), c(0x70a8d8));
    for (dx, dy, len) in [(-34.0, -96.0, 0.0), (4.0, -124.0, 0.0), (38.0, -88.0, 0.0f32)] {
        b.line_raw(&curve(&[(1170.0, 530.0 + len), (1170.0 + dx * 0.3, 530.0 + dy * 0.45), (1170.0 + dx, 530.0 + dy)], false), false, 3.2, c(0x4a9880));
        for i in 0..6 {
            let a = i as f32 / 6.0 * std::f32::consts::TAU;
            b.leaf(1170.0 + dx, 530.0 + dy, 22.0, a, 0.38, c(0xf0a0c8));
        }
        b.dot(1170.0 + dx, 530.0 + dy, 6.0, c(0xffe0a0));
    }
    b.plant(1330.0, 620.0, 92.0, 8, c(0xd8d0e8), c(0x58b090));
    b.boxed(1410.0, 548.0, 74.0, 72.0, c(0xb890a8));
    b.boxed(1420.0, 558.0, 54.0, 52.0, c(0xf8e0c8));
    b.dot(1447.0, 582.0, 13.0, c(0xe89880));
    // Bett
    b.shape(&curve(&[(1500.0, 668.0), (1560.0, 636.0), (1830.0, 636.0), (1900.0, 668.0), (1906.0, 900.0), (1496.0, 900.0)], true), c(0x5068b0), c(0x40549a));
    b.boxed(420.0, 896.0, 1476.0, 66.0, c(0x5a6cb0));
    b.boxed(452.0, 960.0, 26.0, 52.0, c(0x46589c));
    b.boxed(1836.0, 960.0, 26.0, 52.0, c(0x46589c));
    b.pillow(1700.0, 742.0, 280.0, 156.0, -0.10, c(0xb8c0f0));
    b.pillow(1500.0, 762.0, 250.0, 140.0, 0.06, c(0xf6d0e4));
    let quilt = curve(&[(400.0, 868.0), (470.0, 812.0), (640.0, 792.0), (840.0, 806.0), (1040.0, 790.0), (1240.0, 806.0), (1420.0, 800.0), (1640.0, 822.0), (1870.0, 812.0), (1892.0, 866.0), (1880.0, 934.0), (1660.0, 922.0), (1420.0, 944.0), (1180.0, 926.0), (920.0, 948.0), (680.0, 930.0), (480.0, 952.0), (392.0, 934.0)], true);
    b.wash(&quilt, c(0xffdcec), c(0xb8a0dc));
    b.line_raw(&quilt, true, 2.8, b.ink);
    for (a, e, l) in [(560.0, 520.0, 1.0), (890.0, 925.0, 0.8), (980.0, 940.0, 1.0), (1160.0, 1210.0, 0.7), (1380.0, 1350.0, 1.0), (1600.0, 1640.0, 0.8)] {
        b.ink(&curve(&[(a, 820.0), ((a + e) / 2.0 - 10.0, 868.0), (e, 838.0 + 90.0 * l)], false), 2.0);
        b.dab(a + 34.0, 876.0, 60.0, c(0x9078c8).with_alpha(0.16), 0.0);
    }
    cat_sitting(b, 690.0, 862.0, 1.2, c(0xb07850), c(0xf0c088), &mut d.parts);
    // Links: große Pflanze, Bild, Uhr
    b.shape(&[(60.0, 300.0), (196.0, 300.0), (196.0, 480.0), (60.0, 480.0)], c(0xd8c0d8), c(0xc8b0d0));
    b.wash(&[(74.0, 314.0), (182.0, 314.0), (182.0, 466.0), (74.0, 466.0)], c(0xf4a890), c(0x7888d8));
    b.dot(138.0, 372.0, 21.0, c(0xfff0c8));
    b.flat(&[(74.0, 466.0), (74.0, 428.0), (112.0, 402.0), (144.0, 432.0), (182.0, 410.0), (182.0, 466.0)], c(0x5058a8));
    wall_clock(b, 128.0, 180.0, 54.0, c(0xd89aa8), &mut d.parts);
    b.plant(150.0, 946.0, 210.0, 11, c(0xd0a0b8), c(0x3e9a86));
    // Rechts: Hängelampe, Ranken
    b.vine(1700.0, -10.0, 190.0, 18.0, c(0x4a9e84));
    b.vine(1760.0, -10.0, 270.0, -20.0, c(0x58ac90));
    b.vine(1890.0, -10.0, 220.0, 14.0, c(0x4a9e84));
    b.ink(&[(1822.0, -10.0), (1822.0, 336.0)], 3.0);
    b.shape(&curve(&[(1800.0, 336.0), (1844.0, 336.0), (1862.0, 400.0), (1868.0, 448.0), (1776.0, 448.0), (1782.0, 400.0)], true), c(0xfff0d0), c(0xf8d0a0));
    d.light(970.0, 340.0, 1000.0, s.window, false);
    d.light(1822.0, 440.0, 620.0, [0.92, 0.58, 0.34], true);
    d.glow(1822.0, 420.0, 230.0, c(0xffd8a0).with_alpha(0.5), true);
    d.parts.push(Part::Lamp { cx: 1822.0, cy: 440.0, r: 620.0, hit: [1766.0, 326.0, 112.0, 130.0] });
    d
}

// ------------------------------------------------------------------ Winterhütte

fn cabin(w: i32, h: i32, f: Fit, s: &Sky) -> Draft {
    let mut d = Draft::new(w, h, f, c(0x241016));
    let win = [250.0, 150.0, 640.0, 420.0];
    paint_sky(&mut d.out, s, win, 4);
    let o = &mut d.out;
    let tone = |n: u32, t: u32| c(n).mix(c(t), s.day).mix(s.low, 0.16);
    let [x, y, ww, hh] = win;
    let ground = |b: &mut Brush, top: f32, amp: f32, fr: f32, ph: f32, col: Color| {
        let mut p: Vec<P> = (0..=40).map(|i| i as f32 / 40.0).map(|t| (x + t * ww, y + top + (t * fr + ph).sin() * amp + (t * fr * 2.7 + ph).sin() * amp * 0.3)).collect();
        p.extend([(x + ww, y + hh + 4.0), (x, y + hh + 4.0)]);
        b.wash(&p, col.mix(Color::WHITE, 0.10), col);
    };
    ground(o, 236.0, 34.0, 6.0, 1.0, tone(0x4a58a0, 0xb0c8e4));
    ground(o, 286.0, 22.0, 5.0, 3.0, tone(0x6474ba, 0xd0e0f0));
    let pine = |b: &mut Brush, x: f32, y: f32, s: f32, col: Color, snow: Color| {
        b.flat(&[(x - s * 0.06, y), (x + s * 0.06, y), (x + s * 0.06, y + s * 0.2), (x - s * 0.06, y + s * 0.2)], c(0x4a3038));
        for i in 0..4 {
            let (by, w) = (y - i as f32 * s * 0.38, s * (0.52 - i as f32 * 0.1));
            b.flat(&[(x - w, by), (x, by - s * 0.66), (x + w, by), (x + w * 0.4, by - s * 0.05), (x, by + s * 0.03), (x - w * 0.4, by - s * 0.05)], col);
            b.flat(&[(x - w * 0.86, by - s * 0.04), (x, by - s * 0.66), (x + w * 0.5, by - s * 0.34), (x, by - s * 0.3), (x - w * 0.36, by - s * 0.12)], snow);
        }
    };
    for i in 0..13 {
        let r = o.rnd();
        pine(o, x + 14.0 + i as f32 * 51.0, y + 318.0 + 16.0 * (i as f32 * 1.9).sin(), 40.0 + 34.0 * r, tone(0x203a5c, 0x4a8274), tone(0x8a9ad4, 0xf4f8fc));
    }
    ground(o, 344.0, 12.0, 4.0, 5.0, tone(0x8c9ad6, 0xeef4fa));
    // Hütte in der Ferne mit Licht und Rauch
    let (hx, hy) = (x + 338.0, y + 312.0);
    o.flat(&[(hx, hy), (hx + 96.0, hy), (hx + 96.0, hy + 46.0), (hx, hy + 46.0)], tone(0x4a2c3c, 0x94624a));
    o.flat(&[(hx - 14.0, hy + 4.0), (hx + 48.0, hy - 42.0), (hx + 110.0, hy + 4.0)], tone(0xa0acdf, 0xf8fbff));
    for i in 0..7 {
        let t = i as f32 / 7.0;
        o.dab(hx + 76.0 + t * 38.0 + (t * 6.0).sin() * 6.0, hy - 44.0 - t * 100.0, 8.0 + 20.0 * t, c(0xe4e0f4).with_alpha(0.34 * (1.0 - t)), 0.3);
    }
    for wx in [18.0, 58.0] {
        o.flat(&[(hx + wx, hy + 14.0), (hx + wx + 20.0, hy + 14.0), (hx + wx + 20.0, hy + 32.0), (hx + wx, hy + 32.0)], c(0xffd080).with_alpha(0.55 + 0.45 * (1.0 - s.day)));
    }
    o.dab(hx + 48.0, hy + 26.0, 90.0, c(0xffc070).with_alpha(0.35 * (1.0 - s.day)), 0.0);
    d.air.push((What::Snow, win, c(0xe4e8ff).mix(Color::WHITE, s.day), true));
    let b = &mut d.room;
    b.wall(win, c(0xc08a68), c(0xa87454));
    // Balkenwand
    for i in 0..12 {
        let y = i as f32 * 74.0 - 14.0;
        for (a, e) in [(-20.0, x - 26.0), (x + ww + 26.0, 1940.0)] {
            b.line_raw(&[(a, y + 14.0), (e, y + 14.0)], false, 16.0, Color::WHITE.with_alpha(0.06));
            b.ink(&[(a, y), (e, y)], 2.6);
            b.line_raw(&[(a, y - 8.0), (e, y - 8.0)], false, 12.0, Color::BLACK.with_alpha(0.12));
        }
        if !(1..8).contains(&i) {
            b.ink(&[(x - 30.0, y), (x + ww + 30.0, y)], 2.6);
        }
    }
    b.shape(&[(-20.0, 850.0), (1940.0, 850.0), (1940.0, 1100.0), (-20.0, 1100.0)], c(0x9a6248), c(0x7a4a3a));
    for y in [894.0, 950.0, 1020.0] {
        b.ink(&[(-20.0, y), (1940.0, y)], 1.8);
    }
    // Fenster
    let fc = c(0x7a4632);
    for (fx, fy, fw, fh) in [(x - 26.0, y - 26.0, ww + 52.0, 28.0), (x - 26.0, y - 2.0, 28.0, hh + 6.0), (x + ww - 2.0, y - 2.0, 28.0, hh + 6.0), (x + ww / 2.0 - 8.0, y, 16.0, hh), (x, y + 196.0, ww, 14.0)] {
        b.boxed(fx, fy, fw, fh, fc);
    }
    b.curtain(178.0, 292.0, 104.0, 640.0, -36.0, c(0xd0605c));
    b.curtain(962.0, 848.0, 104.0, 640.0, 36.0, c(0xd0605c));
    b.boxed(150.0, 92.0, 840.0, 13.0, c(0x6a3a2c));
    b.boxed(204.0, 570.0, 732.0, 28.0, c(0xd09a72));
    b.plant(330.0, 570.0, 84.0, 7, c(0xd87058), c(0x5a9a68));
    // Schnee auf dem Sims und Kerzen
    b.boxed(700.0, 516.0, 26.0, 54.0, c(0xfff0dc));
    b.boxed(740.0, 536.0, 24.0, 34.0, c(0xf8e0c8));
    b.shape(&curve(&[(470.0, 570.0), (462.0, 532.0), (520.0, 530.0), (514.0, 570.0)], true), c(0x7ab0b8), c(0x5a90a0));
    b.ink(&curve(&[(518.0, 540.0), (538.0, 544.0), (516.0, 560.0)], false), 6.0);
    // Kamin
    let stone = c(0xa89a98);
    b.boxed(1120.0, -20.0, 420.0, 330.0, stone.mix(Color::BLACK, 0.06));
    b.shape(&[(1070.0, 360.0), (1590.0, 360.0), (1590.0, 866.0), (1070.0, 866.0)], stone, stone.mix(Color::BLACK, 0.15));
    for row in 0..13 {
        let y = -14.0 + row as f32 * 68.0;
        let (l, r) = if y < 300.0 { (1120.0, 1540.0) } else { (1070.0, 1590.0) };
        let mut sx: f32 = l + if row % 2 == 0 { 0.0 } else { -40.0 };
        while sx < r {
            let sw = 74.0 + 34.0 * b.rnd();
            let (a, e) = (sx.max(l) + 3.0, (sx + sw).min(r) - 3.0);
            if e - a > 16.0 {
                let v = b.rnd();
                let col = stone.mix(if v > 0.5 { c(0xd0b8a8) } else { c(0x807078) }, 0.12 + 0.3 * (v - 0.5).abs());
                let m = |t: f32| a + (e - a) * t;
                b.shape(&curve(&[(m(0.06), y + 4.0), (m(0.94), y + 3.0), (m(1.0), y + 32.0), (m(0.95), y + 63.0), (m(0.05), y + 64.0), (m(0.0), y + 34.0)], true), col.mix(Color::WHITE, 0.08), col.mix(Color::BLACK, 0.1));
            }
            sx += sw;
        }
    }
    b.boxed(1036.0, 326.0, 588.0, 38.0, c(0x8a5038));
    // Feuerraum
    let arch = curve(&[(1186.0, 800.0), (1186.0, 580.0), (1230.0, 500.0), (1330.0, 474.0), (1430.0, 500.0), (1474.0, 580.0), (1474.0, 800.0), (1330.0, 806.0)], true);
    b.wash(&arch, c(0x2a1a1c), c(0x5a2c20));
    b.line_raw(&arch, true, 7.0, b.ink);
    b.boxed(1150.0, 800.0, 360.0, 66.0, stone.mix(Color::BLACK, 0.1));
    for (a, e, yy) in [((1232.0, 790.0), (1398.0, 762.0), 27.0), ((1262.0, 764.0), (1428.0, 792.0), 27.0)] {
        b.line_raw(&[a, e], false, yy + 5.0, b.ink);
        b.line_raw(&[a, e], false, yy, c(0x9a5a3a));
        b.dot(e.0, e.1, 11.0, c(0xe0a878));
        b.dot(a.0, a.1, 11.0, c(0xe0a878));
    }
    d.parts.push(Part::Fire { x: 1228.0, y: 570.0, w: 204.0, h: 204.0 });
    // Auf dem Kaminsims: Uhr, Kerze, Bücher, Pflanze
    wall_clock(b, 1330.0, 212.0, 62.0, c(0xb06a42), &mut d.parts);
    b.boxed(1080.0, 276.0, 24.0, 50.0, c(0xfff0dc));
    b.boxed(1112.0, 294.0, 22.0, 32.0, c(0xf8e0c8));
    b.plant(1494.0, 326.0, 62.0, 6, c(0x7aa0a8), c(0x5a9a68));
    // Socken am Sims
    for (i, v) in [0xd05858u32, 0x5a9078, 0xe0b060].into_iter().enumerate() {
        let sx = 1110.0 + i as f32 * 54.0 + if i == 2 { 290.0 } else { 0.0 };
        b.shape(&curve(&[(sx, 366.0), (sx + 32.0, 366.0), (sx + 32.0, 416.0), (sx + 52.0, 440.0), (sx + 40.0, 456.0), (sx + 8.0, 446.0), (sx, 420.0)], true), c(v), c(v).mix(Color::BLACK, 0.15));
        b.boxed(sx - 3.0, 362.0, 38.0, 16.0, c(0xfff4ec));
    }
    // Sessel rechts mit Decke
    let chair = c(0x5a8a84);
    b.shape(&curve(&[(1668.0, 890.0), (1660.0, 620.0), (1700.0, 540.0), (1810.0, 520.0), (1920.0, 540.0), (1960.0, 620.0), (1960.0, 900.0)], true), chair, chair.mix(Color::BLACK, 0.2));
    b.pillow(1810.0, 706.0, 170.0, 130.0, 0.08, c(0xf0c078));
    b.shape(&curve(&[(1650.0, 800.0), (1800.0, 772.0), (1960.0, 790.0), (1970.0, 912.0), (1650.0, 922.0)], true), chair.mix(Color::WHITE, 0.12), chair);
    b.shape(&curve(&[(1612.0, 720.0), (1660.0, 690.0), (1706.0, 724.0), (1704.0, 960.0), (1620.0, 966.0)], true), chair.mix(Color::WHITE, 0.10), chair.mix(Color::BLACK, 0.15));
    b.shape(&curve(&[(1722.0, 530.0), (1800.0, 512.0), (1850.0, 640.0), (1836.0, 740.0), (1760.0, 700.0)], true), c(0xe08870), c(0xc86a5c));
    for t in [0.2, 0.45, 0.7] {
        b.line_raw(&curve(&[(1728.0 + 40.0 * t, 540.0 + 180.0 * t), (1780.0 + 30.0 * t, 530.0 + 170.0 * t), (1814.0 + 34.0 * t, 536.0 + 190.0 * t)], false), false, 5.0, c(0xffe0c0));
    }
    // Stehlampe zwischen Kamin und Sessel
    b.boxed(1644.0, 330.0, 9.0, 380.0, c(0x6a4038));
    b.shape(&[(1616.0, 214.0), (1682.0, 214.0), (1716.0, 336.0), (1582.0, 336.0)], c(0xffe8c0), c(0xf4c898));
    // Teppich mit Katze
    let rug = curve(&[(560.0, 960.0), (760.0, 916.0), (1060.0, 910.0), (1290.0, 930.0), (1400.0, 976.0), (1240.0, 1030.0), (960.0, 1046.0), (680.0, 1026.0)], true);
    b.wash(&rug, c(0xe08c70), c(0xc06a58));
    b.line_raw(&rug, true, 2.8, b.ink);
    let inner: Vec<P> = rug.iter().map(|p| (980.0 + (p.0 - 980.0) * 0.86, 978.0 + (p.1 - 978.0) * 0.8)).collect();
    b.line_raw(&inner, true, 6.0, c(0xffe0b8));
    let back = curve(&[(794.0, 960.0), (812.0, 912.0), (960.0, 898.0), (1108.0, 912.0), (1126.0, 960.0), (960.0, 990.0)], true);
    b.wash(&back, c(0x9a6438), c(0x7a4a2c));
    b.line_raw(&back, true, 3.0, b.ink);
    cat_sleeping(b, 960.0, 960.0, 1.25, false, c(0x8a8490), c(0xe4dce0), &mut d.parts);
    let front: Vec<P> = curve(&[(796.0, 938.0), (870.0, 962.0), (960.0, 968.0), (1050.0, 962.0), (1124.0, 938.0), (1108.0, 1006.0), (960.0, 1036.0), (812.0, 1006.0)], true);
    b.wash(&front, c(0xd8a060), c(0xa87040));
    b.line_raw(&front, true, 3.0, b.ink);
    for i in 0..11 {
        let x = 822.0 + i as f32 * 27.0;
        b.ink(&curve(&[(x, 950.0 + 16.0 * (1.0 - ((x - 960.0) / 150.0).powi(2))), (x + 9.0, 984.0), (x + 4.0, 1010.0 + 14.0 * (1.0 - ((x - 960.0) / 150.0).powi(2)))], false), 1.8);
    }
    let lamp = (1649.0, 320.0);
    let on = 1.0 - s.day * 0.55;
    let l1 = d.room.garland(&[(150.0, 96.0), (300.0, 134.0), (450.0, 104.0), (600.0, 136.0), (750.0, 104.0), (880.0, 134.0), (990.0, 98.0)], 46.0);
    d.fairy(l1, on);
    d.light(570.0, 360.0, 760.0, s.window, false);
    d.light(1330.0, 720.0, 640.0, [0.92 * on, 0.44 * on, 0.16 * on], false);
    d.glow(1330.0, 700.0, 270.0, c(0xff9848).with_alpha(0.32 * on), false);
    for (cx, cy) in [(713.0, 508.0), (752.0, 528.0), (1092.0, 268.0), (1123.0, 286.0)] {
        d.light(cx, cy, 190.0, [0.34 * on, 0.19 * on, 0.07 * on], false);
        d.glow(cx, cy, 64.0, c(0xffc070).with_alpha(0.5 * on), false);
        for (dy, r, col) in [(2.0, 5.2, 0xff9838u32), (-3.0, 4.0, 0xffb850), (-8.0, 2.4, 0xffd070), (2.0, 2.8, 0xfff4c8)] {
            d.bulbs.push((cx, cy + dy, r, c(col)));
        }
    }
    d.light(lamp.0, lamp.1, 520.0, [0.74, 0.46, 0.24], true);
    d.glow(lamp.0, 290.0, 210.0, c(0xffdca0).with_alpha(0.5), true);
    d.parts.push(Part::Lamp { cx: lamp.0, cy: lamp.1, r: 520.0, hit: [1580.0, 210.0, 138.0, 170.0] });
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonnenstand() {
        // 21.12.2026: mittags etwa 15,5 Grad, um 17 Uhr (16 Uhr UTC) schon unter dem Horizont
        let day = 1_797_811_200;
        let noon = (0..288).map(|i| sun(day + i * 300).0).fold(-90.0, f32::max);
        assert!((14.5..16.5).contains(&noon), "{noon}");
        assert!(sun(day + 16 * 3600).0 < 0.0 && sun(day + 23 * 3600).0 < -40.0);
        // Sommer: um 21 Uhr Ortszeit (19 Uhr UTC) noch hell
        assert!(sun(day + 182 * 86400 + 19 * 3600).0 > 0.0);
        // Neu gemalt wird höchstens ein paar Dutzend Mal am Tag
        let keys: Vec<i32> = (0..1440).map(|i| light_key(day + i * 60)).collect();
        let n = keys.windows(2).filter(|k| k[0] != k[1]).count();
        assert!((20..90).contains(&n), "{n}");
    }

    #[test]
    fn szenen_malen() {
        let night = 1_797_811_200 + 21 * 3600;
        for (name, _) in SCENES {
            let p = paint(name, 480, 270, night, None);
            assert!(p.img.px.iter().all(|p| p >> 24 == 255), "{name} hat Löcher");
            assert!(p.lamp_on && p.parts.iter().any(|p| matches!(p, Part::Move { .. })));
            // Umgeschaltet: neben dem Lichtkreis dasselbe Bild
            let (r, dark) = p.other.unwrap();
            // (linker Rand: rechts und unten reicht das Licht über das Bild hinaus, in der Leseecke auch links)
            assert!(r.x == 0 || (0..r.h).all(|y| (dark.px[(y * r.w) as usize] & 255).abs_diff(p.img.px[((r.y + y) * 480 + r.x) as usize] & 255) < 6));
            let mid = paint(name, 480, 270, night - 9 * 3600, None);
            let sum = |i: &Image| i.px.iter().map(|p| (p >> 8 & 255) as u64).sum::<u64>();
            assert!(sum(&mid.img) > sum(&p.img) * 3 / 2, "{name}: Tag nicht heller");
        }
    }

    /// Mit LUCENT_SZENEN=ordner: alle Szenen zu vier Tageszeiten als Bilder
    #[test]
    fn bilder() {
        let Ok(dir) = std::env::var("LUCENT_SZENEN") else { return };
        let day = 1_797_811_200;
        for (name, _) in SCENES {
            for hour in [6, 11, 15, 21] {
                let t = std::time::Instant::now();
                let mut p = paint(name, 1920, 1080, day + hour * 3600 + 1800, None);
                let ms = t.elapsed().as_millis();
                let mut l = crate::living::Living::new(&mut p, 0);
                l.set_time(&mut p.img, hour as u32 + 1, 30);
                l.step(&mut p.img, 1000, &|_| true);
                eprintln!("{name} {hour}: {ms} ms");
                std::fs::write(format!("{dir}/{name}-{hour}.png"), crate::png::encode_small(&p.img)).unwrap();
            }
        }
    }
}
