//! Der Weg in den Desktop: Nach dem ersten Anmelden leuchtet der Schriftzug auf, der Hintergrund
//! kommt aus der Nähe zurück und wird scharf, die Leiste gleitet herein und die Symbole ploppen
//! nacheinander auf. Beim Entsperren zwischendurch nur kurz Leiste und Symbole.

use super::*;

const NAME: &str = "VitreOS";
/// So nah kommt der Hintergrund heran
const NEAR: f32 = 0.18;

pub(super) struct Enter {
    /// Groß (nach dem Einschalten): dann gehört auch der Hintergrund dazu
    soft: Option<Rc<Image>>,
    near: Anim,
    back: Anim,
    sharp: Anim,
    letters: Vec<Anim>,
    away: Anim,
    bars: Anim,
    /// Ab wann die Symbole aufploppen, Abstand, Dauer
    pop: (u64, u64, u64),
}

impl Enter {
    /// `ms` rechnet Zeiten in das eingestellte Tempo um
    fn new(soft: Option<Rc<Image>>, word: bool, now: u64, ms: impl Fn(u64) -> u64) -> Enter {
        let big = soft.is_some();
        let run = |at: u64, dur: u64, sp| Anim::new(0.0, 1.0, 0.0, now + ms(at), ms(dur), sp);
        Enter {
            soft,
            near: run(0, 800, anim::FLUID),
            back: run(820, 1150, anim::FLUID),
            sharp: run(820, 950, anim::FLUID),
            letters: if word { (0..NAME.len() as u64).map(|i| run(160 + 50 * i, 640, anim::SPRING)).collect() } else { Vec::new() },
            away: run(1080, 460, anim::FLUID),
            bars: if big { run(1120, 760, anim::SOFT) } else { run(40, 560, anim::SOFT) },
            pop: if big { (now + ms(1240), ms(60), ms(560)) } else { (now + ms(90), ms(28), ms(460)) },
        }
    }

    fn running(&self, now: u64) -> bool {
        // Zwölf Symbole reichen als Grenze; weitere stehen dann gleich da
        self.bars.running(now) || self.soft.is_some() && (self.back.running(now) || self.sharp.running(now)) || now < self.pop.0 + 12 * self.pop.1 + self.pop.2
    }

    /// Hintergrund: erst weich und nah, dann scharf und in Ruhe
    fn draw_back(&self, cv: &mut Canvas, wall: &Image, now: u64) {
        let Some(soft) = &self.soft else { return };
        let zoom = 1.0 + NEAR * (self.near.value(now) - self.back.value(now)).max(0.0);
        let t = (self.sharp.value(now).clamp(0.0, 1.0) * 256.0) as u32;
        let (w, h) = (wall.w, wall.h);
        let from = |p: i32, size: i32| (((p as f32 + 0.5 - size as f32 / 2.0) / zoom + size as f32 / 2.0) as i32).clamp(0, size - 1) as usize;
        let clip = cv.clip().intersect(&Rect::new(0, 0, w, h));
        let cols: Vec<u32> = (clip.x..clip.right()).map(|x| from(x, w) as u32).collect();
        let (mut a, mut b) = (vec![0u32; cols.len()], vec![0u32; cols.len()]);
        let pick = |img: &Image, y: usize, out: &mut [u32]| {
            let src = &img.px[y * w as usize..(y + 1) * w as usize];
            for (d, &c) in out.iter_mut().zip(&cols) {
                *d = src[c as usize];
            }
        };
        let mut have = usize::MAX;
        for y in clip.y..clip.bottom() {
            let sy = from(y, h);
            let row = (y * cv.stride + clip.x) as usize;
            if sy != have {
                if t < 256 {
                    pick(soft, sy, &mut a);
                }
                if t > 0 {
                    pick(wall, sy, &mut b);
                }
                have = sy;
            }
            let dst = &mut cv.px[row..row + cols.len()];
            match t {
                0 => dst.copy_from_slice(&a),
                256 => dst.copy_from_slice(&b),
                _ => lucent_ui::rows::mix(dst, &a, &b, t),
            }
        }
    }

    /// Schriftzug in der Mitte; beim Gehen kommt er näher und löst sich auf
    fn draw_word(&self, cv: &mut Canvas, fonts: &Fonts, s: f32, now: u64) {
        let out = self.away.value(now).clamp(0.0, 1.0);
        let Some(f) = fonts.bold().filter(|_| !self.letters.is_empty() && out < 1.0) else { return };
        let all = cv.bounds();
        let px = 104.0 * s * (1.0 + 0.35 * out * out);
        let widths: Vec<f32> = NAME.chars().map(|c| f.measure(&c.to_string(), px)).collect();
        let (cx, base) = (all.w as f32 / 2.0, all.h as f32 / 2.0 + f.ascent(px) * 0.36);
        let mut x = cx - widths.iter().sum::<f32>() / 2.0;
        for ((c, w), a) in NAME.chars().zip(widths).zip(&self.letters) {
            let v = a.value(now);
            let spread = (x + w / 2.0 - cx) * (0.30 * (1.0 - v));
            f.draw(cv, x + spread, base + (1.0 - v) * 60.0 * s, &c.to_string(), px, Color::WHITE.with_alpha(v.clamp(0.0, 1.0) * (1.0 - out)));
            x += w;
        }
    }
}

impl Desktop {
    /// Anmelden geschafft: hinein in den Desktop. `word`: mit Schriftzug
    pub(super) fn start_enter(&mut self, word: bool, now: u64) {
        if !self.settings.bool("anim.enabled") {
            self.entered = true;
            return;
        }
        let soft = (!std::mem::replace(&mut self.entered, true)).then(|| match &self.lock {
            Some(l) => l.back(),
            None => lock::soft_back(&self.wallpaper),
        });
        // Passt das Bild nicht (Auflösung gewechselt), bleibt es bei der kurzen Fassung
        let soft = soft.filter(|s| (s.w, s.h) == (self.wallpaper.w, self.wallpaper.h));
        self.enter = Some(Enter::new(soft, word, now, |v| self.anim_ms(v)));
        self.damage_all();
    }

    pub fn entering(&self) -> bool {
        self.enter.is_some()
    }

    /// Läuft die große Fassung (mit Hintergrund)?
    pub(super) fn entering_big(&self) -> bool {
        self.enter.as_ref().is_some_and(|e| e.soft.is_some())
    }

    /// Wie weit Leiste oder Dock noch außerhalb sind
    pub(super) fn enter_rise(&self, bottom: bool) -> i32 {
        let Some(e) = &self.enter else { return 0 };
        let left = 1.0 - e.bars.value(self.frame_now);
        let way = if bottom { self.px(self.settings.num("bar.height", 38.0) * 1.7 + 50.0) } else { -self.bar_h() - self.px(24.0) };
        (way as f32 * left).round() as i32
    }

    /// Größe des n-ten Symbols im Dock (ploppt auf)
    pub(super) fn enter_pop(&self, n: usize) -> f32 {
        let Some(e) = &self.enter else { return 1.0 };
        let at = e.pop.0 + e.pop.1 * n.min(12) as u64;
        Anim::new(0.0, 1.0, 0.0, at, e.pop.2, anim::SPRING).value(self.frame_now).max(0.0)
    }

    pub(super) fn draw_enter_back(&self, cv: &mut Canvas, now: u64) {
        if let Some(e) = &self.enter {
            e.draw_back(cv, &self.wallpaper, now);
        }
    }

    pub(super) fn draw_enter_word(&self, cv: &mut Canvas, now: u64) {
        if let Some(e) = &self.enter {
            e.draw_word(cv, &self.fonts, self.s, now);
        }
    }

    /// Antwort: läuft noch
    pub(super) fn enter_tick(&mut self, now: u64) -> bool {
        // Ohne Anmeldung geht es gleich aus dem Startbild heraus los
        if !self.entered && self.lock.is_none() && self.splash.as_ref().is_some_and(|s| !s.covers(now)) {
            self.start_enter(false, now);
        }
        let Some(e) = &self.enter else { return false };
        if !e.running(now) {
            self.enter = None;
        }
        self.damage_all();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gross_nur_nach_dem_einschalten() {
        let mut d = Desktop::new(640, 400, "");
        d.settings = Settings::defaults();
        let mut f = Image::new(640, 400);
        let all = Rect::new(0, 0, 640, 400);
        d.lock(false, 0, false);
        d.unlock_result("ok", 1000);
        assert!(d.entering_big());
        // Ein Klick oder eine Taste überspringt nichts
        d.animating(1300);
        d.button(0x110, true, 1300);
        d.button(0x110, false, 1310);
        d.key(28, true, 1320);
        assert!(d.entering_big());
        let mut t = 1000;
        while d.entering() && t < 9000 {
            d.animating(t);
            d.render(&mut f.canvas(), all, t);
            t += 16;
        }
        assert!((2500..4500).contains(&t), "{t}");
        assert!(d.lock.is_none());
        let mut still = Image::new(640, 400);
        d.render(&mut still.canvas(), all, t);
        d.animating(t + 5000);
        d.render(&mut f.canvas(), all, t + 5000);
        assert!(still.px == f.px, "am Ende steht alles still");
        // Später gesperrt: kurze Fassung
        d.lock(false, 10_000, false);
        d.unlock_result("ok", 11_000);
        assert!(d.entering() && !d.entering_big());
    }
}
