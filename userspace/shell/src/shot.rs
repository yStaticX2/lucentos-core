//! Bildschirmfoto: Das Bild friert ein, dann Bereich ziehen, ein Fenster anklicken oder mit
//! Eingabe alles aufnehmen.

use super::*;

pub(super) struct Shot {
    img: Image,
    /// Beginn des Ziehens
    from: Option<(f32, f32)>,
    fade: Anim,
}

impl Desktop {
    /// Home (Pos1) und Druck lösen aus. true = Taste verbraucht
    pub(super) fn shot_hotkey(&mut self, code: u16, pressed: bool) -> bool {
        const HOME: u16 = 102;
        const PRINT: u16 = 99;
        if !pressed {
            return self.shot_held.take_if(|c| *c == code).is_some();
        }
        if self.lock.is_some() {
            return false;
        }
        let m = &self.mods;
        let home = code == HOME && self.settings.bool("input.home_shot") && !(self.mac_cmd || self.mac_opt || m.ctrl || m.alt || m.shift || m.logo);
        // Druck geht auch mit gehaltener Umschalt- oder Strg-Taste, solange es das Kürzel ist
        let own = lucent_ui::shortcuts::of(&self.settings, "shot");
        let print = code == PRINT && !(self.mac_cmd || self.mac_opt) && own.iter().any(|c| c.text() == "print");
        if !print && !home && !own.contains(&self.combo(code)) {
            return false;
        }
        self.shot_held = Some(code);
        if self.shot.is_some() {
            // Noch einmal gedrückt: ganzer Bildschirm
            self.shot_take(self.screen());
        } else {
            self.actions.push(Action::Shot);
        }
        true
    }

    fn screen(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    /// Jetzigen Bildschirm einfrieren und auswählen lassen
    pub fn shot_begin(&mut self, now: u64) {
        if self.shot.is_some() || self.lock.is_some() {
            return;
        }
        // Das Bild liegt noch im Grafikspeicher: kommt gleich über shot_resume
        if self.windows.iter().any(|w| w.scan.is_some()) {
            self.shot_wait = true;
            return;
        }
        self.shot_wait = false;
        if self.ov_closing {
            self.overlay = Overlay::None;
        }
        let cursor = std::mem::take(&mut self.sw_cursor);
        let mut img = Image::new(self.w, self.h);
        self.render(&mut img.canvas(), self.screen(), now);
        self.sw_cursor = cursor;
        self.drag = None;
        self.shot = Some(Shot { img, from: None, fade: Anim::new(0.0, 1.0, 0.0, now, self.anim_ms(180), anim::FLUID) });
        self.damage_all();
    }

    /// Aufgeschobenes Foto machen, sobald das Bild da ist
    pub fn shot_resume(&mut self, now: u64) {
        if self.shot_wait && !self.windows.iter().any(|w| w.scan.is_some()) {
            self.shot_wait = false;
            self.shot_begin(now);
        }
    }

    pub(super) fn shot_animating(&self, now: u64) -> bool {
        self.shot.as_ref().is_some_and(|s| s.fade.running(now))
    }

    fn shot_cancel(&mut self) {
        self.shot = None;
        self.damage_all();
    }

    fn shot_take(&mut self, r: Rect) {
        let Some(s) = self.shot.take() else { return };
        self.damage_all();
        let img = s.img.crop(r);
        if img.w > 0 && img.h > 0 {
            self.shot_done = Some(img);
            self.actions.push(Action::ShotSave);
        }
    }

    /// Fertiges Foto und Dateiname
    pub fn shot_result(&mut self) -> Option<(Image, String)> {
        let t = now_unix();
        let d = DateTime::from_unix(t + self.zone.offset_at(t) as i64);
        let name = format!("Bildschirmfoto {}-{:02}-{:02} {:02}.{:02}.{:02}.png", d.year, d.month, d.day, d.hour, d.minute, d.second);
        Some((self.shot_done.take()?, name))
    }

    /// Was bei der jetzigen Zeigerstellung aufgenommen würde
    fn shot_area(&self) -> Option<Rect> {
        let (x, y) = self.pointer;
        if let Some((a, b)) = self.shot.as_ref()?.from {
            let (w, h) = ((x - a).abs() as i32, (y - b).abs() as i32);
            if w > 4 || h > 4 {
                return Some(Rect::new(a.min(x) as i32, b.min(y) as i32, w + 1, h + 1).intersect(&self.screen()));
            }
        }
        self.window_at(x, y).map(|i| self.windows[i].frame.intersect(&self.screen()))
    }

    pub(super) fn shot_button(&mut self, code: u16, pressed: bool) {
        let p = self.pointer;
        if code != 0x110 {
            if pressed {
                self.shot_cancel();
            }
        } else if pressed {
            if let Some(s) = &mut self.shot {
                s.from = Some(p);
            }
        } else if self.shot.as_ref().is_some_and(|s| s.from.is_some()) {
            let r = self.shot_area().unwrap_or(self.screen());
            self.shot_take(r);
        }
    }

    pub(super) fn shot_key(&mut self, key: Key) {
        match key {
            Key::Escape => self.shot_cancel(),
            Key::Enter => self.shot_take(self.screen()),
            _ => {}
        }
    }

    pub(super) fn draw_shot(&mut self, cv: &mut Canvas, now: u64) {
        let area = self.shot_area();
        let s = self.s;
        let Some(shot) = &self.shot else { return };
        let clip = cv.clip();
        let t = shot.fade.value(now).clamp(0.0, 1.0);
        cv.copy_image(&shot.img, 0, 0);
        cv.fill_rect(clip, Color::BLACK.with_alpha(0.45 * t));
        if let Some(r) = area {
            cv.set_clip(r.intersect(&clip));
            cv.copy_image(&shot.img, 0, 0);
            cv.set_clip(clip);
            let l = self.px(2.0).max(1);
            let c = self.pal.accent;
            for e in [Rect::new(r.x - l, r.y - l, r.w + 2 * l, l), Rect::new(r.x - l, r.bottom(), r.w + 2 * l, l), Rect::new(r.x - l, r.y, l, r.h), Rect::new(r.right(), r.y, l, r.h)] {
                cv.fill_rect(e, c);
            }
        }
        let dragging = shot.from.is_some();
        let label = match area {
            Some(r) if dragging => format!("{} × {}", r.w, r.h),
            _ => "Bereich ziehen   ·   Fenster anklicken   ·   Enter: ganzer Bildschirm   ·   Esc: abbrechen".to_string(),
        };
        let Some(f) = self.fonts.ui() else { return };
        let size = 14.0 * s;
        let w = f.measure(&label, size) as i32 + self.px(36.0);
        let h = self.px(38.0);
        let r = match area.filter(|_| dragging) {
            Some(a) => {
                let y = if a.bottom() + h + self.px(10.0) < self.h { a.bottom() + self.px(10.0) } else { (a.bottom() - h - self.px(10.0)).max(0) };
                Rect::new((a.x + (a.w - w) / 2).clamp(0, (self.w - w).max(0)), y, w, h)
            }
            None => Rect::new((self.w - w) / 2, self.h - h - self.px(36.0), w, h),
        };
        glass::panel(cv, r, h as f32 / 2.0, &self.pal, true);
        let base = r.y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
        f.draw(cv, r.x as f32 + self.px(18.0) as f32, base, &label, size, self.pal.text);
    }

    /// Für die Vorschau
    pub fn preview_shot(&mut self) {
        self.finish_animations();
        self.shot_begin(0);
        let (w, h) = (self.w as f32, self.h as f32);
        if let Some(s) = &mut self.shot {
            s.from = Some((w * 0.25, h * 0.2));
            s.fade = Anim::fixed(1.0);
        }
        self.pointer = (w * 0.6, h * 0.65);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(d: &mut Desktop) {
        d.actions.clear();
        assert!(d.key(102, true, 1));
        assert_eq!(d.actions, [Action::Shot]);
        d.shot_begin(1);
        d.key(102, false, 1);
        d.actions.clear();
    }

    fn size(d: &mut Desktop) -> (i32, i32) {
        assert_eq!(d.actions.last(), Some(&Action::ShotSave));
        let (i, name) = d.shot_result().unwrap();
        assert!(name.starts_with("Bildschirmfoto 20") && name.ends_with(".png"));
        (i.w, i.h)
    }

    #[test]
    fn bereich_fenster_alles() {
        for mac in ["false", "true"] {
            let mut d = Desktop::new(800, 600, "");
            d.settings.set("input.mac", mac);
            let id = d.add_window("T", "firefox", 300, 200, true, 0);
            d.finish_animations();
            d.actions.clear();
            // Bereich, rückwärts gezogen
            start(&mut d);
            d.pointer_motion(400.0, 300.0);
            d.button(0x110, true, 2);
            d.pointer_motion(301.0, 251.0);
            d.button(0x110, false, 2);
            assert_eq!(size(&mut d), (100, 50));
            // Klick auf ein Fenster
            let f = d.windows.iter().find(|w| w.id == id).unwrap().frame;
            start(&mut d);
            d.pointer_motion(f.x as f32 + 50.0, f.y as f32 + 50.0);
            d.button(0x110, true, 2);
            d.button(0x110, false, 2);
            assert_eq!(size(&mut d), (f.w, f.h));
            // Enter und zweimal Home: alles; Esc: nichts. Die App bekommt davon nichts mit
            start(&mut d);
            d.key(28, true, 2);
            assert_eq!(size(&mut d), (800, 600));
            start(&mut d);
            d.key(102, true, 2);
            assert_eq!(size(&mut d), (800, 600));
            d.key(102, false, 2);
            start(&mut d);
            d.key(1, true, 2);
            assert!(d.shot.is_none() && d.actions.is_empty());
        }
    }

    #[test]
    fn home_bleibt_mit_zusatztaste() {
        let mut d = Desktop::new(800, 600, "");
        d.settings.set("input.mac", "false");
        d.add_window("T", "firefox", 300, 200, true, 0);
        d.key(42, true, 1);
        d.key(102, true, 1);
        assert!(!d.actions.contains(&Action::Shot));
        d.key(102, false, 1);
        d.key(42, false, 1);
        d.settings.set("input.home_shot", "false");
        d.key(102, true, 1);
        assert!(!d.actions.contains(&Action::Shot));
        d.key(99, true, 1);
        assert!(d.actions.contains(&Action::Shot), "Druck geht immer");
    }
}
