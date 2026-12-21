//! Lebendiger Hintergrund auf dem Desktop: Katze, Uhr, Feuer, Lampe und das Licht der Tageszeit.
//!
//! Gerechnet wird nur, was gerade zu sehen ist. Hinter Fenstern, im Spiel, beim Sperren und bei
//! ausgeschaltetem Bildschirm ruht alles; der Prozess wird dafür dann nicht einmal geweckt.

use super::*;
use lucent_ui::living::{Living, Painted};
use lucent_ui::{scenes, wallpaper};
use std::sync::mpsc::{channel, Receiver};

#[derive(Default)]
pub(super) struct Live {
    pub on: Option<Living>,
    /// Wann der nächste Schritt fällig ist (None: neu ausrechnen)
    due: Option<u64>,
    /// Licht, für das eine Szene gemalt ist
    key: i32,
    /// Neues Bild entsteht gerade nebenher
    rx: Option<Receiver<Painted>>,
    /// Von Hand geschaltete Lampe: (an, was von selbst gegolten hätte)
    lamp: Option<(bool, bool)>,
}

impl Desktop {
    /// Hintergrund zur Einstellung laden
    pub fn load_wall(&mut self, spec: String) {
        let t = now_unix();
        self.live = Live { key: scenes::light_key(t), ..Live::default() };
        match wallpaper::living(&spec, self.w, self.h, t, None) {
            Some(p) => self.show_painted(p),
            None => self.wallpaper = wallpaper::render(&spec, self.w, self.h),
        }
        self.wall_spec = spec;
        self.wall_changed();
    }

    fn wall_changed(&mut self) {
        self.wall_blur = None;
        self.strip_wall = None;
        self.player_stale();
        self.damage_all();
    }

    fn show_painted(&mut self, mut p: Painted) {
        let mut l = Living::new(&mut p, self.clock);
        if let Some(old) = self.live.on.take() {
            l.keep_moves(old);
        }
        self.wallpaper = p.img;
        self.live.on = Some(l);
        self.live.due = None;
        self.live_time();
    }

    /// Uhren im Bild stellen
    fn live_time(&mut self) {
        let t = now_unix();
        let local = DateTime::from_unix(t + self.zone.offset_at(t) as i64);
        if let Some(l) = &mut self.live.on {
            let r = l.set_time(&mut self.wallpaper, local.hour, local.minute);
            if self.fullscreen().is_none() {
                self.add_damage(r);
            }
        }
    }

    /// Einmal je Minute: Uhren stellen, und wenn sich das Tageslicht geändert hat, neu malen
    pub(super) fn live_minute(&mut self) {
        if self.live.on.is_none() {
            return;
        }
        self.live_time();
        let t = now_unix();
        let key = scenes::light_key(t);
        // Im Spiel nicht: das holt der nächste Minutenschlag danach nach
        if key == self.live.key || self.live.rx.is_some() || self.fullscreen().is_some() || !scenes::is_scene(&self.wall_spec) {
            return;
        }
        self.live.key = key;
        let auto = scenes::lamp_auto(t);
        self.live.lamp = self.live.lamp.filter(|l| l.1 == auto);
        let (spec, w, h, lamp) = (self.wall_spec.clone(), self.w, self.h, self.live.lamp.map(|l| l.0));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = channel();
            self.live.rx = Some(rx);
            std::thread::spawn(move || {
                if let Some(p) = wallpaper::living(&spec, w, h, t, lamp) {
                    let _ = tx.send(p);
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(p) = wallpaper::living(&spec, w, h, t, lamp) {
            self.show_painted(p);
            self.wall_changed();
        }
    }

    /// Ruht gerade alles?
    fn live_paused(&self) -> bool {
        self.lock.is_some() || self.idle == 2 || self.shot.is_some() || self.splash.is_some() || self.enter.is_some() || self.overview.is_some() || self.fullscreen().is_some() || self.ws_anim.running(self.clock)
    }

    /// Schaut von diesem Stück etwas hinter den Fenstern hervor?
    fn live_visible(&self, r: Rect) -> bool {
        let moves = self.settings.bool("anim.enabled") && self.settings.bool("wallpaper.motion");
        moves && !self.windows.iter().any(|w| w.ws == self.ws && !w.minimized && !w.closing && w.frame.intersect(&r) == r)
    }

    pub(super) fn live_deadline(&self) -> Option<u64> {
        if self.live.rx.is_some() {
            return Some(self.clock + 40);
        }
        let l = self.live.on.as_ref().filter(|_| !self.live_paused())?;
        self.live.due.or_else(|| l.next(self.clock, &|r| self.live_visible(r)))
    }

    pub(super) fn live_tick(&mut self, now: u64) {
        if let Some(r) = self.live.rx.as_ref().map(|rx| rx.try_recv()) {
            match r {
                Ok(p) => {
                    self.live.rx = None;
                    self.show_painted(p);
                    self.wall_changed();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.live.rx = None,
                Err(_) => {}
            }
        }
        if self.live_deadline().is_none_or(|t| now < t) || self.live.rx.is_some() {
            return;
        }
        // Andere Bewegungen gehen vor: sonst müsste alles dazwischen mit neu gezeichnet werden
        if !self.damage.is_empty() {
            self.live.due = Some(now + 20);
            return;
        }
        let Some(mut l) = self.live.on.take() else { return };
        let mut wall = std::mem::replace(&mut self.wallpaper, Image::new(0, 0));
        // Ohne Animationen schaltet die Lampe sofort
        let at = if self.settings.bool("anim.enabled") { now } else { now + 5000 };
        let dirty = l.step(&mut wall, at, &|r| self.live_visible(r));
        self.live.due = l.next(now, &|r| self.live_visible(r));
        self.wallpaper = wall;
        self.live.on = Some(l);
        self.add_damage(dirty);
    }

    /// Klick auf den freien Desktop
    pub(super) fn live_click(&mut self, x: f32, y: f32, now: u64) {
        let auto = scenes::lamp_auto(now_unix());
        if let Some(l) = &mut self.live.on {
            let before = l.lamp_on();
            if l.click(x, y, now) {
                self.live.due = Some(now);
                if let Some(on) = l.lamp_on().filter(|_| l.lamp_on() != before) {
                    self.live.lamp = Some((on, auto));
                }
            }
        }
    }

    pub(super) fn live_hot(&self, x: f32, y: f32) -> bool {
        self.live.on.as_ref().is_some_and(|l| l.hot(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(spec: &str) -> Desktop {
        let mut d = Desktop::new(1920, 1080, "../work/fonts");
        d.lock = None;
        d.clock_text = "x".into();
        d.load_wall(spec.into());
        let mut frame = Image::new(1920, 1080);
        let r = d.take_damage();
        d.render(&mut frame.canvas(), r, 0);
        d
    }

    #[test]
    fn ruht_wenn_nichts_zu_sehen_ist() {
        let mut d = desk("sternenzimmer");
        assert!(d.live_deadline().is_some());
        // Ein großes Fenster davor: Katze verdeckt, nichts mehr zu tun
        let id = d.add_window("Dateien", "files", 900, 560, true, 0);
        d.set_tile(id, Tile::Max);
        d.live.due = None;
        assert_eq!(d.live_deadline(), None);
        d.windows.clear();
        assert!(d.live_deadline().is_some());
        d.lock(false, 10, false);
        assert_eq!(d.live_deadline(), None);
        // Gewöhnliche Hintergründe kosten nie etwas
        assert_eq!(desk("aurora").live_deadline(), None);
    }

    /// Aufwand einer Minute; mit --nocapture steht er auch da
    #[test]
    fn kostet_fast_nichts() {
        for (spec, _) in scenes::SCENES {
            let mut d = desk(spec);
            let mut frame = Image::new(1920, 1080);
            let (mut now, mut n, mut px) = (0u64, 0u32, 0i64);
            let t = std::time::Instant::now();
            while now < 60_000 {
                now = d.live_deadline().unwrap().max(now + 1);
                d.tick(now);
                if d.has_damage() {
                    let r = d.take_damage();
                    d.render(&mut frame.canvas(), r, now);
                    n += 1;
                    px += r.w as i64 * r.h as i64;
                }
            }
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            eprintln!("{spec}: {n} Bilder/min, {:.1} % der Fläche je Bild, {:.2} % eines Kerns", px as f32 / n as f32 / 20736.0, ms / 600.0);
            // Schnee und Regen laufen mit rund 30 Bildern je Sekunde, sonst regt sich nur wenig
            assert!((100..3200).contains(&n), "{spec}: {n}");
            assert!(px / (n as i64) < 1920 * 1080 / 3, "{spec}");
            #[cfg(not(debug_assertions))]
            assert!(ms / 600.0 < 6.0, "{spec}: {} % eines Kerns", ms / 600.0);
        }
    }
}
