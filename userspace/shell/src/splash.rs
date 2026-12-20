//! Start-Animation: Der Schriftzug „VitreOS“ federt Buchstabe für Buchstabe herein, darunter
//! glimmt Licht auf. Danach löst sich alles in den Desktop (oder die Anmeldung) auf.

use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Color, Image};
use lucent_ui::font::Fonts;
use lucent_ui::glass;

const NAME: &str = "VitreOS";
/// Dann beginnt der Übergang in den Desktop (ms nach dem Start)
const HOLD: u64 = 1900;

pub struct Splash {
    back: Image,
    letters: Vec<Anim>,
    glow: Anim,
    leave: Anim,
}

impl Splash {
    pub fn new(w: i32, h: i32, accent: Color, now: u64) -> Splash {
        let deep = Color::rgb(4, 5, 10);
        Splash {
            back: glass::gradient_blobs(w, h, deep, deep, &[(0.5, 0.56, 0.42, 0.40, accent.with_alpha(0.42)), (0.36, 0.48, 0.26, 0.28, Color::rgba(94, 92, 230, 0.30)), (0.66, 0.50, 0.26, 0.28, Color::rgba(100, 210, 255, 0.20))]),
            letters: (0..NAME.len() as u64).map(|i| Anim::new(0.0, 1.0, 0.0, now + 120 + 65 * i, 760, anim::SPRING)).collect(),
            glow: Anim::new(0.0, 1.0, 0.0, now, 1300, anim::FLUID),
            leave: Anim::new(0.0, 1.0, 0.0, now + HOLD, 620, anim::FLUID),
        }
    }

    /// Verdeckt der Vorhang noch alles? Dann braucht darunter nichts gezeichnet zu werden.
    pub fn covers(&self, now: u64) -> bool {
        self.leave.value(now) <= 0.0
    }

    pub fn finished(&self, now: u64) -> bool {
        !self.leave.running(now)
    }

    pub fn draw(&self, cv: &mut Canvas, fonts: &Fonts, s: f32, now: u64) {
        let out = self.leave.value(now).clamp(0.0, 1.0);
        let all = cv.bounds();
        if out <= 0.0 {
            cv.fill_rect(all, Color::rgb(4, 5, 10));
        } else {
            cv.fill_rect(all, Color::rgb(4, 5, 10).with_alpha((1.0 - out) * (1.0 - self.glow.value(now))));
        }
        cv.draw_image(&self.back, 0, 0, self.glow.value(now).clamp(0.0, 1.0) * (1.0 - out));
        let Some(f) = fonts.bold() else { return };
        // Beim Gehen kommt der Schriftzug ein wenig näher
        let px = 92.0 * s * (1.0 + 0.10 * out);
        let widths: Vec<f32> = NAME.chars().map(|c| f.measure(&c.to_string(), px)).collect();
        let total: f32 = widths.iter().sum();
        let (cx, base) = (all.w as f32 / 2.0, all.h as f32 / 2.0 + f.ascent(px) * 0.36);
        let mut x = cx - total / 2.0;
        for ((c, w), a) in NAME.chars().zip(widths).zip(&self.letters) {
            let v = a.value(now);
            // Aus der Weite zusammen und von unten herauf
            let spread = (x + w / 2.0 - cx) * 0.22 * (1.0 - v);
            f.draw(cv, x + spread, base + (1.0 - v) * 46.0 * s, &c.to_string(), px, Color::WHITE.with_alpha(v.clamp(0.0, 1.0) * (1.0 - out)));
            x += w;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdeckt_und_geht() {
        let sp = Splash::new(320, 200, Color::rgb(10, 132, 255), 1000);
        assert!(sp.covers(1000) && sp.covers(1000 + HOLD) && !sp.covers(1300 + HOLD));
        assert!(!sp.finished(1300 + HOLD) && sp.finished(4900));
        // Am Anfang ist alles dunkel, egal was vorher im Bild stand
        let mut img = Image::new(320, 200);
        img.canvas().clear(Color::WHITE);
        let fonts = Fonts::load("/gibt-es-nicht");
        sp.draw(&mut img.canvas(), &fonts, 1.0, 1000);
        assert!(img.px.iter().all(|p| p & 255 < 40));
    }
}
