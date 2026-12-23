//! Was in lebendigen Hintergründen durch die Luft geht: Schnee, Regen, Dampf, Glitzern auf dem
//! Wasser und Lichterketten. Alles hängt nur von der Zeit ab, es gibt nichts zu merken – so läuft
//! es nach einer Pause oder mit neuem Licht ohne Sprung weiter.

use crate::canvas::{lerp_px, Color, Image, Rect};

#[derive(Clone, Debug)]
pub enum What {
    Snow,
    Rain,
    Glitter,
    Steam,
    /// Lämpchen: Mitte, Größe, Farbe (Bildschirmpunkte)
    Lights(Vec<(f32, f32, f32, Color)>),
}

/// Ein Stück Luft im Bild
#[derive(Clone, Debug)]
pub struct Air {
    pub what: What,
    pub r: Rect,
    /// Wie viel davon zu sehen ist (Rahmen, Katze und Pflanzen stehen davor); leer = alles
    pub mask: Vec<u8>,
    /// Bildschirmpunkte je Bildpunkt der Szene
    pub k: f32,
    pub col: Color,
}

/// Zufallszahl 0..1, immer dieselbe für dieselben Werte
fn rnd(i: u32, n: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B1) ^ n.wrapping_mul(0x85EB_CA77);
    h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
    ((h ^ h >> 15) & 0xffff) as f32 / 65535.0
}

impl Air {
    /// Zeit zwischen zwei Bildern
    pub fn step(&self) -> u64 {
        match self.what {
            // Schnee ist teuer (viele Flocken, große Fläche): gemächlicher als Regen reicht.
            What::Snow => 100,
            What::Rain => 33,
            What::Steam => 66,
            What::Glitter | What::Lights(_) => 100,
        }
    }

    /// Punkt im Bild mischen; `a` = Deckkraft 0..1
    fn put(&self, wall: &mut Image, x: i32, y: i32, c: u32, a: f32) {
        if x < 0 || y < 0 || x >= self.r.w || y >= self.r.h || a <= 0.004 {
            return;
        }
        let m = self.mask.get((y * self.r.w + x) as usize).copied().unwrap_or(255);
        if m > 0 {
            let p = &mut wall.px[((self.r.y + y) * wall.w + self.r.x + x) as usize];
            *p = lerp_px(*p, c, (a.min(1.0) * m as f32 * (256.0 / 255.0)) as u32);
        }
    }

    /// Weicher Punkt, Lage in Bildschirmpunkten ab der linken oberen Ecke
    fn dab(&self, wall: &mut Image, x: f32, y: f32, r: f32, soft: f32, c: Color) {
        let px = c.with_alpha(1.0).premul();
        let e = r + soft;
        for py in (y - e).floor() as i32..=(y + e).ceil() as i32 {
            for qx in (x - e).floor() as i32..=(x + e).ceil() as i32 {
                let d = (qx as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y);
                let t = ((e - d) / (2.0 * soft)).clamp(0.0, 1.0);
                self.put(wall, qx, py, px, c.a * t * t * (3.0 - 2.0 * t));
            }
        }
    }

    /// Über das saubere Bild zeichnen
    pub fn draw(&self, wall: &mut Image, now: u64) {
        let t = (now % 86_400_000) as f64 / 1000.0;
        let (w, h, k) = (self.r.w as f32, self.r.h as f32, self.k);
        // Fläche in Szenenpunkten bestimmt, wie viele es sind
        let area = w * h / (k * k);
        match &self.what {
            What::Snow => self.snow(wall, t, area),
            What::Rain => self.rain(wall, t, area),
            What::Glitter => {
                for i in 0..(area / 900.0) as u32 {
                    let every = 2.2 + 3.0 * rnd(i, 1) as f64;
                    let at = t / every + rnd(i, 2) as f64;
                    let (n, f) = (at.floor() as u32, at.fract() as f32);
                    let a = (f * std::f32::consts::PI).sin().powi(4);
                    let v = rnd(i ^ n << 9, 4);
                    let (x, y) = (rnd(i ^ n << 9, 3) * w, v * h);
                    // Vorn größer als am Horizont
                    let half = (2.0 + 9.0 * v) * k;
                    let px = self.col.with_alpha(1.0).premul();
                    let rows = (1.0 + 1.6 * v * k).round() as i32;
                    for dx in -half.ceil() as i32..=half.ceil() as i32 {
                        let q = (1.0 - (dx as f32 / half).powi(2)).max(0.0);
                        for dy in 0..rows {
                            self.put(wall, x as i32 + dx, y as i32 + dy, px, self.col.a * a * q);
                        }
                    }
                }
            }
            What::Steam => {
                for i in 0..9 {
                    let at = t / 4.6 + i as f64 / 9.0;
                    let f = at.fract() as f32;
                    let sway = ((f * 5.0 + i as f32 * 1.7).sin() * 0.16 + (rnd(i, 1) - 0.5) * 0.12) * f;
                    let a = (f * 5.0).min(1.0) * (1.0 - f).powf(1.4);
                    let r = (0.07 + 0.16 * f) * w;
                    self.dab(wall, w * (0.5 + sway), h * (0.97 - 0.86 * f), r * 0.2, r, self.col.with_alpha(self.col.a * a));
                }
            }
            What::Lights(list) => {
                for (i, (x, y, r, c)) in list.iter().enumerate() {
                    let i = i as u32;
                    let s = (t * (0.9 + 0.8 * rnd(i, 1) as f64) + 6.3 * rnd(i, 2) as f64).sin() as f32;
                    let on = 0.35 + 0.65 * (0.5 + 0.5 * s);
                    let (x, y) = (x - self.r.x as f32, y - self.r.y as f32);
                    self.dab(wall, x, y, r * 0.6, r * 3.4, c.with_alpha(0.42 * on));
                    self.dab(wall, x, y, *r, 0.8, c.mix(Color::BLACK, 0.45 * (1.0 - on)));
                    self.dab(wall, x - r * 0.25, y - r * 0.3, r * 0.3, r * 0.35, Color::WHITE.with_alpha(0.75 * on));
                }
            }
        }
    }

    fn snow(&self, wall: &mut Image, t: f64, area: f32) {
        let (w, h, k) = (self.r.w as f32, self.r.h as f32, self.k);
        // Wind: langsames Hin und Her, das alle Flocken zugleich trägt
        let wind = ((t * 0.21).sin() * 26.0 + (t * 0.083).sin() * 40.0) as f32;
        for i in 0..(area / 760.0) as u32 {
            // Tiefe: viele kleine hinten, wenige große vorn
            let z = rnd(i, 1).powf(1.6);
            let r = (1.5 + 4.2 * z) * k;
            let (hh, ww) = (h + 4.0 * r, w + 60.0 * k);
            let run = t * ((30.0 + 78.0 * z) * k) as f64 / hh as f64 + rnd(i, 2) as f64;
            let n = run.floor() as i64 as u32;
            let y = run.fract() as f32 * hh - 2.0 * r;
            let own = ((t * (0.5 + 0.7 * rnd(i, 3) as f64) + 6.3 * rnd(i, 4) as f64).sin() as f32) * (7.0 + 12.0 * z);
            let x = (rnd(i ^ n << 10, 5) * ww + (own + wind * (0.4 + 0.6 * z)) * k).rem_euclid(ww) - 30.0 * k;
            self.dab(wall, x, y, r * 0.45, r * 0.65 + 0.4, self.col.with_alpha(self.col.a * (0.62 + 0.36 * z)));
        }
    }

    fn rain(&self, wall: &mut Image, t: f64, area: f32) {
        let (w, h, k) = (self.r.w as f32, self.r.h as f32, self.k);
        let px = self.col.with_alpha(1.0).premul();
        for i in 0..(area / 1700.0) as u32 {
            let z = rnd(i, 1).powf(1.5);
            let len = (20.0 + 46.0 * z) * k;
            let hh = h + len;
            let run = t * ((620.0 + 560.0 * z) * k) as f64 / hh as f64 + rnd(i, 2) as f64;
            let n = run.floor() as i64 as u32;
            let foot = run.fract() as f32 * hh;
            let slant = 0.13;
            let x0 = rnd(i ^ n << 10, 3) * (w + h * slant) - foot * slant;
            let wide = (0.8 + 0.9 * z) * k;
            let a = self.col.a * (0.20 + 0.36 * z);
            for s in 0..len as i32 {
                let (y, f) = (foot as i32 - s, s as f32 / len);
                let x = x0 + s as f32 * slant;
                // Unten am hellsten, nach oben auslaufend
                let a = a * (1.0 - f) * (f * 10.0 + 0.3).min(1.0);
                for c in (x - wide).floor() as i32..=(x + wide).ceil() as i32 {
                    let q = (wide * 0.5 + 0.5 - (c as f32 + 0.5 - x).abs()).clamp(0.0, 1.0);
                    self.put(wall, c, y, px, a * q);
                }
            }
        }
        // Tropfen an der Scheibe: sitzen eine Weile, laufen dann hinab
        for i in 0..(area / 9000.0) as u32 {
            let life = 9.0 + 12.0 * rnd(i, 11) as f64;
            let at = t / life + rnd(i, 12) as f64;
            let (n, f) = (at.floor() as i64 as u32, at.fract() as f32);
            let id = i ^ n << 10;
            let size = rnd(id, 13);
            let r = (1.5 + 2.6 * size * size) * k;
            let (x, y0) = (rnd(id, 14) * w, rnd(id, 15) * h);
            let fall = ((f - 0.72) / 0.28).max(0.0);
            let y = y0 + fall * fall * 260.0 * k * (0.4 + size);
            let a = (f * 12.0).min(1.0) * ((1.0 - f) * 9.0).min(1.0);
            if fall > 0.0 {
                // Spur
                for s in (y0 as i32..y as i32).filter(|s| *s < self.r.h) {
                    let q = (s as f32 - y0) / (y - y0).max(1.0);
                    self.put(wall, x as i32, s, px, 0.16 * a * q);
                }
            }
            self.dab(wall, x, y, r * 0.75, r * 0.4, Color::rgb(10, 16, 40).with_alpha(0.26 * a));
            self.dab(wall, x + r * 0.2, y + r * 0.35, r * 0.42, r * 0.4, self.col.with_alpha(0.42 * a));
            self.dab(wall, x - r * 0.3, y - r * 0.35, r * 0.18, r * 0.25, Color::WHITE.with_alpha(0.8 * a));
        }
    }
}
