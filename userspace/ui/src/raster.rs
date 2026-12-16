//! Flächen-Rasterizer mit exakter Kantenglättung.
//!
//! Prinzip (Flächenakkumulation): Jede Kante trägt pro Pixel den Anteil der Fläche ein,
//! den sie „überstreicht“. Eine laufende Summe über jede Zeile ergibt danach die Abdeckung.
//! Schnell, ohne Supersampling, und exakt für Polygone. Kurven werden vorher in kurze
//! Geraden zerlegt.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Pt {
        Pt { x, y }
    }
    pub fn lerp(self, o: Pt, t: f32) -> Pt {
        Pt::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
}

pub struct Rasterizer {
    w: usize,
    h: usize,
    acc: Vec<f32>,
}

impl Rasterizer {
    pub fn new(w: usize, h: usize) -> Rasterizer {
        Rasterizer { w, h, acc: vec![0.0; w * h + 4] }
    }

    pub fn line(&mut self, p0: Pt, p1: Pt) {
        // Punkte in die Fläche klemmen (x), damit Indizes gültig bleiben.
        let maxx = self.w as f32 - 1.001;
        let p0 = Pt::new(p0.x.clamp(0.0, maxx), p0.y);
        let p1 = Pt::new(p1.x.clamp(0.0, maxx), p1.y);
        if (p0.y - p1.y).abs() <= f32::EPSILON {
            return;
        }
        let (dir, p0, p1) = if p0.y < p1.y { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.x - p0.x) / (p1.y - p0.y);
        let mut x = p0.x;
        let y0 = p0.y.max(0.0) as usize;
        if p0.y < 0.0 {
            x -= p0.y * dxdy;
        }
        let yend = (self.h).min(p1.y.ceil().max(0.0) as usize);
        for y in y0..yend {
            let line = y * self.w;
            let dy = ((y + 1) as f32).min(p1.y) - (y as f32).max(p0.y);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xnext { (x, xnext) } else { (xnext, x) };
            let x0f = x0.floor();
            let x0i = x0f as usize;
            let x1c = x1.ceil();
            let x1i = x1c as usize;
            let a = &mut self.acc;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + xnext) - x0f;
                a[line + x0i] += d - d * xmf;
                a[line + x0i + 1] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let x0frac = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - x0frac) * (1.0 - x0frac);
                let x1frac = x1 - x1c + 1.0;
                let am = 0.5 * s * x1frac * x1frac;
                a[line + x0i] += d * a0;
                if x1i == x0i + 2 {
                    a[line + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0frac);
                    a[line + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        a[line + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    a[line + x1i - 1] += d * (1.0 - a2 - am);
                }
                a[line + x1i] += d * am;
            }
            x = xnext;
        }
    }

    pub fn quad(&mut self, p0: Pt, p1: Pt, p2: Pt) {
        let dev = ((p0.x - 2.0 * p1.x + p2.x).powi(2) + (p0.y - 2.0 * p1.y + p2.y).powi(2)).sqrt();
        let n = 1 + (dev * 3.0).sqrt().min(30.0) as usize;
        let mut prev = p0;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let p = p0.lerp(p1, t).lerp(p1.lerp(p2, t), t);
            self.line(prev, p);
            prev = p;
        }
    }

    /// Abdeckung als 8-Bit-Maske (Nonzero-artig: Betrag der Wicklungssumme, begrenzt auf 1).
    pub fn into_mask(self) -> Vec<u8> {
        let mut out = vec![0u8; self.w * self.h];
        let mut acc = 0.0f32;
        for (i, o) in out.iter_mut().enumerate() {
            if i % self.w == 0 {
                acc = 0.0;
            }
            acc += self.acc[i];
            *o = (acc.abs().min(1.0) * 255.0 + 0.5) as u8;
        }
        out
    }
}
