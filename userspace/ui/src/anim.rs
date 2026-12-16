//! Animationskurven nach Apples „Fluid Interfaces“ – dieselben wie im LucentOS-Vorbild.

#[derive(Clone, Copy, Debug)]
pub struct Bezier {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

/// Federnd beim Erscheinen (leichtes Überschwingen).
pub const SPRING: Bezier = Bezier::new(0.3, 1.3, 0.45, 1.0);
/// Weichere Feder (Fenster verschieben, Größe ändern).
pub const SOFT: Bezier = Bezier::new(0.2, 1.12, 0.4, 1.0);
/// Schneller Start, weiches Auslaufen.
pub const FLUID: Bezier = Bezier::new(0.25, 1.0, 0.5, 1.0);
/// Verschwinden.
pub const EXIT: Bezier = Bezier::new(0.4, 0.0, 0.75, 0.25);

impl Bezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Bezier {
        Bezier { x1, y1, x2, y2 }
    }

    fn sample(a1: f32, a2: f32, t: f32) -> f32 {
        // B(t) mit P0 = 0 und P3 = 1
        let u = 1.0 - t;
        3.0 * u * u * t * a1 + 3.0 * u * t * t * a2 + t * t * t
    }

    fn slope(a1: f32, a2: f32, t: f32) -> f32 {
        let u = 1.0 - t;
        3.0 * u * u * a1 + 6.0 * u * t * (a2 - a1) + 3.0 * t * t * (1.0 - a2)
    }

    /// Fortschritt x (0..1) → Wert y.
    pub fn eval(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.0 || x >= 1.0 {
            return x;
        }
        // Newton-Verfahren, Rückfall auf Bisektion.
        let mut t = x;
        for _ in 0..6 {
            let e = Bezier::sample(self.x1, self.x2, t) - x;
            if e.abs() < 1e-4 {
                return Bezier::sample(self.y1, self.y2, t);
            }
            let d = Bezier::slope(self.x1, self.x2, t);
            if d.abs() < 1e-6 {
                break;
            }
            t -= e / d;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = x;
        for _ in 0..24 {
            let v = Bezier::sample(self.x1, self.x2, t);
            if (v - x).abs() < 1e-4 {
                break;
            }
            if v < x {
                lo = t;
            } else {
                hi = t;
            }
            t = (lo + hi) / 2.0;
        }
        Bezier::sample(self.y1, self.y2, t)
    }
}

/// Eine laufende Animation eines Zahlenwerts.
#[derive(Clone, Copy, Debug)]
pub struct Anim {
    pub from: f32,
    pub to: f32,
    pub start_ms: u64,
    pub dur_ms: u64,
    pub curve: Bezier,
}

impl Anim {
    pub fn fixed(v: f32) -> Anim {
        Anim { from: v, to: v, start_ms: 0, dur_ms: 0, curve: FLUID }
    }

    pub fn value(&self, now_ms: u64) -> f32 {
        if self.dur_ms == 0 || now_ms >= self.start_ms + self.dur_ms {
            return self.to;
        }
        let t = now_ms.saturating_sub(self.start_ms) as f32 / self.dur_ms as f32;
        self.from + (self.to - self.from) * self.curve.eval(t)
    }

    pub fn running(&self, now_ms: u64) -> bool {
        self.dur_ms > 0 && now_ms < self.start_ms + self.dur_ms
    }

    /// Neues Ziel setzen; startet vom aktuellen Wert aus.
    pub fn retarget(&mut self, to: f32, now_ms: u64, dur_ms: u64, curve: Bezier) {
        if (to - self.to).abs() < f32::EPSILON && self.running(now_ms) {
            return;
        }
        self.from = self.value(now_ms);
        self.to = to;
        self.start_ms = now_ms;
        self.dur_ms = dur_ms;
        self.curve = curve;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kurven() {
        assert!(FLUID.eval(0.0).abs() < 1e-3 && (FLUID.eval(1.0) - 1.0).abs() < 1e-3);
        // Die Feder schwingt über 1 hinaus
        assert!((0..100).map(|i| SPRING.eval(i as f32 / 100.0)).fold(0.0, f32::max) > 1.0);
    }
}
