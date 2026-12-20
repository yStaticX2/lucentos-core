//! Animationen als echte Federn, wie bei Apples „Fluid Interfaces“.
//!
//! Jeder Wert hängt an einer gedämpften Feder und kennt seine Geschwindigkeit. Wird eine
//! Bewegung unterbrochen, bleibt der Schwung erhalten: kein Ruck, kein Neustart. Gerechnet wird
//! mit der exakten Lösung, nicht schrittweise – das Ergebnis hängt also nie von der Bildrate ab.

/// Art einer Feder
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    /// 1 = kommt ohne Überschwingen an, darunter federt sie nach
    damping: f32,
    /// Ab dieser Abweichung gilt sie als angekommen
    eps: f32,
}

/// Federnd beim Erscheinen (leichtes Überschwingen).
pub const SPRING: Spring = Spring { damping: 0.74, eps: 5e-4 };
/// Weichere Feder (Leiste, Seitenwechsel).
pub const SOFT: Spring = Spring { damping: 0.86, eps: 5e-4 };
/// Schneller Start, weiches Auslaufen, kein Überschwingen.
pub const FLUID: Spring = Spring { damping: 1.0, eps: 5e-4 };
/// Verschwinden: endet, sobald nichts mehr zu sehen ist.
pub const EXIT: Spring = Spring { damping: 1.0, eps: 4e-3 };
/// Strecken in Pixeln (Fenster verschieben, Größe ändern, Scrollen)
pub const PIXEL: Spring = Spring { damping: 0.9, eps: 0.4 };
/// Pixel ohne Überschwingen
pub const GLIDE: Spring = Spring { damping: 1.0, eps: 0.4 };
/// Kopfschütteln bei falscher Eingabe
pub const SHAKE: Spring = Spring { damping: 0.16, eps: 0.4 };

/// Bewegung eines Zahlenwerts an einer Feder. Geschwindigkeiten in Einheiten pro Millisekunde.
#[derive(Clone, Copy, Debug, Default)]
pub struct Anim {
    pub from: f32,
    pub to: f32,
    pub start_ms: u64,
    /// Danach steht der Wert still
    pub dur_ms: u64,
    vel: f32,
    /// Kreisfrequenz der ungedämpften Feder (pro ms)
    omega: f32,
    damping: f32,
}

/// Kreisfrequenz, mit der eine Bewegung nach etwa `ms` fertig aussieht
fn omega(ms: u64) -> f32 {
    std::f32::consts::TAU / (ms.max(1) as f32 * 0.8)
}

impl Anim {
    pub fn fixed(v: f32) -> Anim {
        Anim { from: v, to: v, ..Anim::default() }
    }

    /// Von `from` nach `to` mit Anfangsgeschwindigkeit `vel`; `ms` = 0 springt sofort ans Ziel
    pub fn new(from: f32, to: f32, vel: f32, now_ms: u64, ms: u64, spring: Spring) -> Anim {
        let mut a = Anim { from, to, start_ms: now_ms, dur_ms: 0, vel, omega: omega(ms), damping: spring.damping };
        if ms == 0 || (from == to && vel == 0.0) {
            return a;
        }
        // Wann bleibt die Abweichung für immer unter `eps`?
        let (d, b) = (a.from - a.to, a.swing());
        let w = a.omega;
        let t = if a.damping < 1.0 {
            (d.hypot(b) / spring.eps).max(1.0).ln() / (a.damping * w)
        } else {
            let mut t = 1.0 / w;
            while (d.abs() + b.abs() * t) * (-w * t).exp() > spring.eps && t < 60.0 / w {
                t += 0.2 / w;
            }
            t
        };
        a.dur_ms = t.ceil().max(1.0) as u64;
        a
    }

    /// Zweite Konstante der Schwingungsgleichung
    fn swing(&self) -> f32 {
        let b = self.vel + self.damping * self.omega * (self.from - self.to);
        if self.damping < 1.0 { b / self.ringing() } else { b }
    }

    /// Frequenz, mit der die gedämpfte Feder schwingt
    fn ringing(&self) -> f32 {
        self.omega * (1.0 - self.damping * self.damping).sqrt()
    }

    pub fn value(&self, now_ms: u64) -> f32 {
        if now_ms >= self.start_ms + self.dur_ms {
            return self.to;
        }
        let t = now_ms.saturating_sub(self.start_ms) as f32;
        let (a, b) = (self.from - self.to, self.swing());
        let fall = (-self.damping * self.omega * t).exp();
        self.to + if self.damping < 1.0 {
            let (sin, cos) = (self.ringing() * t).sin_cos();
            fall * (a * cos + b * sin)
        } else {
            fall * (a + b * t)
        }
    }

    /// Geschwindigkeit in diesem Moment (pro ms)
    pub fn velocity(&self, now_ms: u64) -> f32 {
        if now_ms >= self.start_ms + self.dur_ms || now_ms < self.start_ms {
            return 0.0;
        }
        let t = (now_ms - self.start_ms) as f32;
        let (a, b, k) = (self.from - self.to, self.swing(), self.damping * self.omega);
        let fall = (-k * t).exp();
        if self.damping < 1.0 {
            let r = self.ringing();
            let (sin, cos) = (r * t).sin_cos();
            fall * ((b * r - k * a) * cos - (a * r + k * b) * sin)
        } else {
            fall * (b - k * (a + b * t))
        }
    }

    pub fn running(&self, now_ms: u64) -> bool {
        now_ms < self.start_ms + self.dur_ms
    }

    /// Neues Ziel: weiter von der jetzigen Stelle, mit dem jetzigen Schwung
    pub fn go(&mut self, to: f32, now_ms: u64, ms: u64, spring: Spring) {
        *self = Anim::new(self.value(now_ms), to, self.velocity(now_ms), now_ms, ms, spring);
    }

    /// Wie `go`, lässt eine Bewegung zum selben Ziel aber in Ruhe
    pub fn retarget(&mut self, to: f32, now_ms: u64, ms: u64, spring: Spring) {
        if (to - self.to).abs() < f32::EPSILON && self.running(now_ms) {
            return;
        }
        self.go(to, now_ms, ms, spring);
    }
}

/// Viele benannte Werte, die zu ihrem Ziel federn (Regler, Markierungen, Zeilen einer Liste)
#[derive(Default)]
pub struct Springs(std::collections::HashMap<String, Anim>);

impl Springs {
    /// Wert zu `key`: beim ersten Mal gleich `goal`, danach federnd dorthin
    pub fn to(&mut self, key: &str, goal: f32, now: u64, ms: u64, spring: Spring) -> f32 {
        if let Some(a) = self.0.get_mut(key) {
            if a.to != goal {
                a.go(goal, now, ms, spring);
            }
            return a.value(now);
        }
        self.0.insert(key.to_string(), Anim::fixed(goal));
        goal
    }

    /// Von `from` aus neu beginnen
    pub fn start(&mut self, key: &str, from: f32, to: f32, now: u64, ms: u64, spring: Spring) {
        self.0.insert(key.to_string(), Anim::new(from, to, 0.0, now, ms, spring));
    }

    /// Wert, ohne ihn anzulegen
    pub fn get(&self, key: &str, now: u64) -> Option<f32> {
        self.0.get(key).map(|a| a.value(now))
    }

    /// Alles vergessen, was mit `prefix` anfängt (andere Seite, anderer Ordner)
    pub fn forget(&mut self, prefix: &str) {
        self.0.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn running(&self, now: u64) -> bool {
        self.0.values().any(|a| a.running(now))
    }
}

/// Gummiband: gibt immer weniger nach, höchstens um `max`
pub fn rubber(over: f32, max: f32) -> f32 {
    max * (1.0 - 1.0 / (over.abs() * 0.55 / max + 1.0)).copysign(over)
}

/// Gleitende Scrollposition, die an den Enden nachgibt und zurückfedert
#[derive(Clone, Copy, Debug, Default)]
pub struct Scroller {
    a: Anim,
}

impl Scroller {
    pub fn pos(&self, now: u64) -> f32 {
        self.a.value(now)
    }

    pub fn running(&self, now: u64) -> bool {
        self.a.running(now)
    }

    /// Sofort an diese Stelle
    pub fn set(&mut self, v: f32) {
        self.a = Anim::fixed(v);
    }

    /// Um `d` Pixel weiter; erlaubt ist 0 bis `max`. `smooth` aus = ohne Bewegung
    pub fn scroll(&mut self, d: f32, max: f32, now: u64, smooth: bool) {
        if max <= 0.0 && self.a.to == 0.0 {
            return;
        }
        let want = self.a.to + d;
        let to = want.clamp(0.0, max.max(0.0));
        // Touchpads melden viele kleine Schritte: dicht am Finger bleiben
        let ms = match (smooth, d.abs() < 24.0) {
            (false, _) => 0,
            (true, true) => 90,
            (true, false) => 240,
        };
        let mut vel = self.a.velocity(now);
        let rest = want - to;
        if rest != 0.0 {
            // Am Ende: ein Stoß, der die Feder höchstens 36 Pixel auslenkt
            let ms = 320;
            let per_px = std::f32::consts::E * omega(ms);
            let x = self.a.value(now);
            // Je weiter sie schon gedehnt ist, desto weniger gibt sie noch nach
            let room = (36.0 - ((x - to) * rest.signum()).max(0.0)).max(0.0);
            let most = room * per_px;
            vel = if vel * rest > 0.0 { vel } else { 0.0 } + rubber(rest, 36.0) * per_px;
            self.a = Anim::new(x, to, vel.clamp(-most, most), now, if smooth { ms } else { 0 }, GLIDE);
            return;
        }
        self.a = Anim::new(self.a.value(now), to, vel, now, ms, GLIDE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kommt_an_und_bleibt_stehen() {
        for s in [SPRING, SOFT, FLUID, EXIT] {
            let a = Anim::new(0.0, 1.0, 0.0, 100, 300, s);
            assert_eq!((a.value(0), a.value(100)), (0.0, 0.0));
            assert!(a.running(100) && !a.running(100 + a.dur_ms));
            // Kein sichtbarer Sprung im letzten Bild, und nicht viel länger als verlangt
            assert!((a.value(99 + a.dur_ms) - 1.0).abs() < 0.006, "{s:?}");
            assert!((200..650).contains(&a.dur_ms), "{s:?}: {}", a.dur_ms);
            assert_eq!(a.value(100 + a.dur_ms), 1.0);
        }
        let most = |s| (0..600).map(|t| Anim::new(0.0, 1.0, 0.0, 0, 300, s).value(t)).fold(0.0, f32::max);
        assert!((1.02..1.06).contains(&most(SPRING)) && most(FLUID) <= 1.0);
        let off = Anim::new(0.0, 1.0, 0.0, 0, 0, SPRING);
        assert!(!off.running(0) && off.value(0) == 1.0);
    }

    #[test]
    fn schwung_bleibt_erhalten() {
        for s in [SPRING, FLUID] {
            let mut a = Anim::new(0.0, 100.0, 0.0, 0, 400, s);
            let (v, speed) = (a.value(90), a.velocity(90));
            // Geschwindigkeit stimmt mit der wirklichen Bewegung überein
            assert!((speed - (a.value(91) - a.value(89)) / 2.0).abs() < 0.01);
            a.go(0.0, 90, 400, s);
            assert!((a.value(90) - v).abs() < 1e-3 && (a.velocity(90) - speed).abs() < 1e-4);
            // läuft erst noch ein Stück weiter und kehrt dann um
            assert!(a.value(100) > v && a.value(90 + a.dur_ms) == 0.0);
        }
    }

    #[test]
    fn scrollen_mit_gummiband() {
        let mut s = Scroller::default();
        s.scroll(40.0, 100.0, 0, true);
        assert!(s.pos(30) > 0.0 && s.pos(30) < 40.0 && s.pos(2000) == 40.0);
        // Über das Ende hinaus: gibt nach, bleibt aber begrenzt und kommt zurück
        for i in 0..20 {
            s.scroll(40.0, 100.0, 2000 + i * 10, true);
        }
        let most = (2000..4000).map(|t| s.pos(t)).fold(0.0, f32::max);
        assert!(most > 105.0 && most < 145.0, "{most}");
        assert_eq!(s.pos(6000), 100.0);
        // Ohne Animationen sofort und nie darüber hinaus; kurze Seiten bewegen sich nicht
        s.scroll(500.0, 100.0, 7000, false);
        assert_eq!(s.pos(7000), 100.0);
        let mut k = Scroller::default();
        k.scroll(40.0, 0.0, 0, true);
        assert!(!k.running(0));
        assert!(rubber(1e6, 10.0) <= 10.0 && rubber(-5.0, 10.0) < 0.0);
    }
}
