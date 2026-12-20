//! Sperrbildschirm – gezeichnet vom Compositor selbst, damit keine App ihn umgehen kann.
//! Das Passwort prüft lucent-init (nur root kann die Passwortdatei lesen).

use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::Fonts;
use lucent_ui::glass;
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::time::DateTime;
use std::rc::Rc;

pub struct Lock {
    pub pw: String,
    pub has_pw: bool,
    pub msg: Option<&'static str>,
    pub fade: Anim,
    pub shake: Anim,
    pub leaving: bool,
    pub user: String,
    bg: Rc<Image>,
}

/// Weiches, abgedunkeltes Hintergrundbild hinter der Anmeldung
pub fn soft_back(wallpaper: &Image) -> Rc<Image> {
    // Hintergrund einmal weichzeichnen: viertel Auflösung, drei Durchgänge, abdunkeln.
    let (w, h) = (wallpaper.w, wallpaper.h);
    let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
    let mut small = Image::new(sw, sh);
    small.canvas().draw_image_scaled(wallpaper, Rect::new(0, 0, sw, sh), 1.0);
    for _ in 0..3 {
        glass::box_blur(&mut small, 6);
    }
    let mut bg = Image::new(w, h);
    {
        let mut cv = bg.canvas();
        cv.draw_image_scaled(&small, Rect::new(0, 0, w, h), 1.0);
        cv.fill_rect(Rect::new(0, 0, w, h), Color::BLACK.with_alpha(0.32));
    }
    Rc::new(bg)
}

impl Lock {
    pub fn back(&self) -> Rc<Image> {
        self.bg.clone()
    }

    pub fn new(wallpaper: &Image, has_pw: bool, now: u64, animate: bool) -> Lock {
        let bg = soft_back(wallpaper);
        let mut fade = Anim::fixed(if animate { 0.0 } else { 1.0 });
        if animate {
            fade.retarget(1.0, now, 380, anim::FLUID);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "lucent".into());
        Lock { pw: String::new(), has_pw, msg: None, fade, shake: Anim::fixed(0.0), leaving: false, user, bg }
    }

    pub fn opacity(&self, now: u64) -> f32 {
        self.fade.value(now).clamp(0.0, 1.0)
    }

    pub fn animating(&self, now: u64) -> bool {
        self.fade.running(now) || self.shake.running(now)
    }

    pub fn fail(&mut self, msg: &'static str, now: u64) {
        self.msg = Some(msg);
        clear(&mut self.pw);
        // Ein Stoß zur Seite, die Feder schwingt aus
        self.shake = Anim::new(self.shake.value(now), 0.0, 1.3, now, 110, anim::SHAKE);
    }

    pub fn leave(&mut self, now: u64) {
        self.leaving = true;
        clear(&mut self.pw);
        self.fade.retarget(0.0, now, 300, anim::EXIT);
    }

    pub fn finished(&self, now: u64) -> bool {
        self.leaving && !self.fade.running(now)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, cv: &mut Canvas, fonts: &Fonts, icons: &mut IconCache, accent: Color, s: f32, time: &DateTime, bare: bool, now: u64) {
        let op = self.opacity(now);
        if op <= 0.0 {
            return;
        }
        let (w, h) = (self.bg.w, self.bg.h);
        // `bare`: der Weg in den Desktop malt den Hintergrund selbst
        if !bare {
            cv.draw_image(&self.bg, 0, 0, op);
        }
        let white = Color::WHITE.mul_alpha(op);
        let dim = Color::WHITE.mul_alpha(0.7 * op);
        let cx = w as f32 / 2.0;
        // Beim Einblenden gleitet der Inhalt leicht nach unten.
        let lift = (1.0 - op) * -18.0 * s;

        // Uhrzeit und Datum
        if let Some(f) = fonts.bold() {
            let t = time.time_hm();
            let size = 96.0 * s;
            let y = h as f32 * 0.24 + lift;
            f.draw(cv, cx - f.measure(&t, size) / 2.0, y, &t, size, white);
            if let Some(r) = fonts.ui() {
                let d = time.date_long_de();
                let ds = 20.0 * s;
                r.draw(cv, cx - r.measure(&d, ds) / 2.0, y + 40.0 * s, &d, ds, dim);
            }
        }

        // Benutzerbild: Kreis in der Akzentfarbe mit Anfangsbuchstaben
        let ay = h as f32 * 0.58 + lift;
        let ar = 40.0 * s;
        cv.fill_circle(cx, ay, ar + 2.0 * s, Color::WHITE.with_alpha(0.35 * op));
        cv.fill_rrect_f(cx - ar, ay - ar, ar * 2.0, ar * 2.0, ar, &Paint::VGradient(vec![(0.0, accent.mix(Color::WHITE, 0.25).mul_alpha(op)), (1.0, accent.mix(Color::BLACK, 0.2).mul_alpha(op))]), false);
        let user = &self.user;
        if let Some(f) = fonts.bold() {
            let initial: String = user.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            let size = 36.0 * s;
            f.draw(cv, cx - f.measure(&initial, size) / 2.0, ay + size * 0.36, &initial, size, white);
            let ns = 17.0 * s;
            f.draw(cv, cx - f.measure(user, ns) / 2.0, ay + ar + 30.0 * s, user, ns, white);
        }

        // Passwortfeld (wackelt bei falscher Eingabe)
        let dx = self.shake.value(now) * s;
        let fh = 38.0 * s;
        // Beim Anmelden zieht sich das Feld zur Mitte zusammen
        let fw = if self.leaving { fh + (260.0 * s - fh) * op } else { 260.0 * s };
        let fx = cx - fw / 2.0 + dx;
        let fy = ay + ar + 50.0 * s;
        cv.fill_rrect_f(fx, fy, fw, fh, fh / 2.0, &Paint::Solid(Color::WHITE.with_alpha(0.16 * op)), true);
        cv.stroke_rrect(Rect::new(fx as i32, fy as i32, fw as i32, fh as i32), fh / 2.0, 1.0, &Paint::Solid(Color::WHITE.with_alpha(0.28 * op)), true);
        let midy = fy + fh / 2.0;
        if self.pw.is_empty() {
            if let Some(f) = fonts.ui() {
                let hint = if self.has_pw { "Passwort eingeben" } else { "Zum Anmelden klicken" };
                let hs = 14.0 * s;
                f.draw(cv, cx + dx - f.measure(hint, hs) / 2.0, midy + hs * 0.36, hint, hs, Color::WHITE.mul_alpha(0.55 * op));
            }
        } else {
            let n = self.pw.chars().count().min(22);
            let gap = 11.0 * s;
            let x0 = cx + dx - (n as f32 - 1.0) * gap / 2.0;
            for i in 0..n {
                cv.fill_circle(x0 + i as f32 * gap, midy, 3.6 * s, white);
            }
        }
        // Pfeil-Knopf rechts im Feld
        let br = fh / 2.0 - 5.0 * s;
        let bx = fx + fw - br - 5.0 * s;
        cv.fill_circle(bx, midy, br, Color::WHITE.with_alpha(0.22 * op));
        let isz = (br * 1.3) as i32;
        icons.draw(cv, Icon::Chevron, (bx - isz as f32 / 2.0) as i32, (midy - isz as f32 / 2.0) as i32, isz, white);

        if let (Some(m), Some(f)) = (self.msg, fonts.ui()) {
            let ms = 14.0 * s;
            f.draw(cv, cx - f.measure(m, ms) / 2.0, fy + fh + 28.0 * s, m, ms, Color::rgb(0xFF, 0x9F, 0x9A).mul_alpha(op));
        }
    }
}

/// Passwort im Speicher überschreiben, bevor es freigegeben wird.
pub fn clear(s: &mut String) {
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}
