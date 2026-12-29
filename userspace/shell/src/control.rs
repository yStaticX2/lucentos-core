//! Kontrollzentrum: WLAN, Bluetooth, Wiedergabe, Helligkeit und Lautstärke auf einzelnen
//! Glasscheiben, die über dem Bild schweben.

use super::*;

/// Was gerade abgespielt wird
#[derive(Clone, Default)]
pub struct Media {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub next: bool,
    pub prev: bool,
    /// Länge und Stelle in Millisekunden (Länge 0 = unbekannt), gemessen zur Zeit `at`
    pub len: u64,
    pub pos: u64,
    pub at: u64,
    pub art: Option<std::sync::Arc<Image>>,
}

impl PartialEq for Media {
    fn eq(&self, o: &Media) -> bool {
        (&self.app, &self.title, &self.artist, self.playing, self.next, self.prev, self.len, self.pos) == (&o.app, &o.title, &o.artist, o.playing, o.next, o.prev, o.len, o.pos)
    }
}

pub(super) struct BtDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

/// Stand der Geräte, wie ihn das System zuletzt gemeldet hat
#[derive(Default)]
pub(super) struct Control {
    /// Bluetooth-Chip vorhanden und eingerichtet
    pub bt_adapter: bool,
    pub bt_ready: bool,
    pub bt_on: bool,
    pub bt_devices: Vec<BtDevice>,
    pub bt_busy: Option<String>,
    pub bt_error: Option<String>,
    pub bright: Option<u8>,
    bright_drag: bool,
    /// Genaue Stelle beim Ziehen in Prozent (der Wert selbst springt in ganzen Schritten)
    drag_at: Option<f32>,
    /// So weit (in Pixeln) zieht der Zeiger die Schiene über ihr Ende hinaus
    drag_over: f32,
    pub media: Option<Media>,
    /// Ausgabegeräte: ID, gewählt, Name
    pub outputs: Vec<(u32, bool, String)>,
    /// Letztes Nachzeichnen des Fortschritts
    tick: u64,
    /// Seitenwechsel: vorherige Seite und Fortschritt
    page: Option<(QuickKind, Anim)>,
    /// Die Scheiben hängen jede an einer eigenen Feder (leer = in Ruhe)
    tiles: Vec<Anim>,
    /// Weich nachgeführte Werte (Schalterfarben, Regler, Hervorhebung)
    eased: std::collections::HashMap<(u8, u8), Anim>,
}

/// Bedienbare Stellen
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cc {
    WifiSwitch,
    WifiList,
    BtSwitch,
    BtList,
    Prev,
    Play,
    Next,
    Bright,
    Mute,
    Volume,
    Outputs,
    Dnd,
    Dark,
    Record,
    Mic,
}

struct Geo {
    wifi: Rect,
    bt: Rect,
    media: Rect,
    bright: Rect,
    volume: Rect,
    dnd: Rect,
    dark: Rect,
    record: Rect,
    mic: Rect,
}

/// Schlüssel für die Höhe einer Unterseite in `ease`
const SUB_H: (u8, u8) = (30, 0);

impl Control {
    pub(super) fn reset_motion(&mut self) {
        self.page = None;
        self.eased.clear();
        self.tiles.clear();
    }

    pub(super) fn in_motion(&self, now: u64) -> bool {
        self.page.is_some() || self.tiles.iter().any(|a| a.running(now)) || self.eased.values().any(|a| a.running(now))
    }
}

impl Desktop {
    pub(super) fn control_size(&self) -> (i32, i32) {
        // zwei Kacheln, zwei Regler, zwei Reihen Schalter und die Lücken
        (self.px(352.0), self.px(58.0) * 4 + self.px(68.0) * 2 + self.px(10.0) * 5)
    }

    fn control_geo(&self, r: Rect) -> Geo {
        let (g, h, sh) = (self.px(10.0), self.px(58.0), self.px(68.0));
        let half = (r.w - g) / 2;
        let x2 = r.x + half + g;
        let y3 = r.y + 2 * (h + g);
        let y5 = y3 + 2 * (sh + g);
        let y6 = y5 + h + g;
        Geo {
            wifi: Rect::new(r.x, r.y, half, h),
            bt: Rect::new(r.x, r.y + h + g, half, h),
            media: Rect::new(x2, r.y, r.right() - x2, 2 * h + g),
            bright: Rect::new(r.x, y3, r.w, sh),
            volume: Rect::new(r.x, y3 + sh + g, r.w, sh),
            dnd: Rect::new(r.x, y5, half, h),
            dark: Rect::new(x2, y5, r.right() - x2, h),
            record: Rect::new(r.x, y6, half, h),
            mic: Rect::new(x2, y6, r.right() - x2, h),
        }
    }

    /// Runder Schalter links in einer Kachel
    fn tile_knob(&self, t: Rect) -> Rect {
        let d = self.px(36.0);
        Rect::new(t.x + self.px(11.0), t.y + (t.h - d) / 2, d, d)
    }

    /// Schiene eines Reglers
    fn tile_track(&self, t: Rect) -> Rect {
        Rect::new(t.x + self.px(14.0), t.bottom() - self.px(36.0), t.w - self.px(28.0), self.px(24.0))
    }

    fn media_buttons(&self, t: Rect) -> [Rect; 3] {
        let d = self.px(32.0);
        let y = t.bottom() - self.px(13.0) - d;
        let c = t.x + t.w / 2 - d / 2;
        let step = self.px(42.0);
        [Rect::new(c - step, y, d, d), Rect::new(c, y, d, d), Rect::new(c + step, y, d, d)]
    }

    /// Alle bedienbaren Stellen; die vordere gewinnt
    fn control_spots(&self) -> Vec<(Rect, Cc)> {
        let g = self.control_geo(self.quick_rect());
        let mut v = Vec::new();
        if std::path::Path::new(&run_file("wifi")).exists() {
            v.push((self.tile_knob(g.wifi), Cc::WifiSwitch));
        }
        v.push((g.wifi, Cc::WifiList));
        if self.control.bt_adapter && self.control.bt_ready {
            v.push((self.tile_knob(g.bt), Cc::BtSwitch));
        }
        v.push((g.bt, Cc::BtList));
        if let Some(m) = &self.control.media {
            let b = self.media_buttons(g.media);
            if m.prev {
                v.push((b[0], Cc::Prev));
            }
            v.push((b[1], Cc::Play));
            if m.next {
                v.push((b[2], Cc::Next));
            }
        }
        if self.control.bright.is_some() {
            v.push((self.tile_track(g.bright), Cc::Bright));
        }
        if self.vol_card.is_some() {
            let t = self.tile_track(g.volume);
            v.push((Rect::new(t.x, t.y, t.h + self.px(4.0), t.h), Cc::Mute));
            v.push((t, Cc::Volume));
            v.push((Rect::new(g.volume.x + g.volume.w / 3, g.volume.y, g.volume.w * 2 / 3, self.px(30.0)), Cc::Outputs));
        }
        v.push((g.dnd, Cc::Dnd));
        v.push((g.dark, Cc::Dark));
        v.push((g.record, Cc::Record));
        // Das Mikrofon zählt ab dem Start der nächsten Aufnahme
        if self.recording.is_none() {
            v.push((g.mic, Cc::Mic));
        }
        v
    }

    pub(super) fn control_hit(&self, x: f32, y: f32) -> Option<usize> {
        self.control_spots().iter().position(|(r, _)| r.contains(x as i32, y as i32))
    }

    pub(super) fn control_click(&mut self, x: f32, y: f32, now: u64) {
        let Some((_, what)) = self.control_hit(x, y).map(|i| self.control_spots().swap_remove(i)) else { return };
        match what {
            Cc::WifiSwitch if self.net.up && !self.net.wired => self.actions.push(Action::NetCommand("disconnect".into())),
            Cc::WifiSwitch | Cc::WifiList => self.open_quick(QuickKind::Wifi, now),
            Cc::BtSwitch => self.bt_switch(),
            Cc::BtList => self.open_quick(QuickKind::Bluetooth, now),
            Cc::Prev => self.actions.push(Action::Media("Previous")),
            Cc::Next => self.actions.push(Action::Media("Next")),
            Cc::Play => {
                self.actions.push(Action::Media("PlayPause"));
                // Sofort umschalten, die Bestätigung des Players folgt
                if let Some(m) = &mut self.control.media {
                    m.pos = m.position(now);
                    m.at = now;
                    m.playing = !m.playing;
                }
            }
            Cc::Bright => {
                self.control.bright_drag = true;
                self.slide_to(x);
            }
            Cc::Volume => {
                self.vol_drag = true;
                self.slide_to(x);
            }
            Cc::Mute => self.toggle_mute(),
            Cc::Outputs => self.open_quick(QuickKind::Sound, now),
            Cc::Dnd => self.flip_setting("notifications.dnd", "true", "false"),
            Cc::Dark => self.flip_setting("appearance.scheme", "light", "dark"),
            Cc::Mic => self.flip_setting("record.mic", "true", "false"),
            Cc::Record => {
                self.actions.push(Action::Record);
                if self.recording.is_none() {
                    // Sonst wäre zuerst das Kontrollzentrum zu sehen
                    self.close_overlay(now);
                }
            }
        }
        self.overlay_damage();
    }

    fn flip_setting(&mut self, key: &str, a: &str, b: &str) {
        let v = if self.settings.get(key) == a { b } else { a };
        self.settings.set(key, v);
        self.save_settings();
        self.pal = Palette::from_settings(&self.settings);
        self.damage_all();
    }

    pub(super) fn bt_switch(&mut self) {
        let on = !self.control.bt_on;
        self.control.bt_busy = Some(if on { "Einschalten …" } else { "Ausschalten …" }.into());
        self.control.bt_error = None;
        self.actions.push(Action::Bt(if on { "an" } else { "aus" }.into()));
        self.overlay_damage();
    }

    /// Wird gerade an einem Regler gezogen?
    pub(super) fn sliding(&self) -> bool {
        self.vol_drag || self.control.bright_drag
    }

    pub(super) fn slide_end(&mut self) {
        self.vol_drag = false;
        self.control.drag_at = None;
        self.control.drag_over = 0.0;
        self.overlay_damage();
        if std::mem::take(&mut self.control.bright_drag) {
            if let Some(v) = self.control.bright {
                self.actions.push(Action::Brightness(v, true));
            }
        }
    }

    /// Regler an Zeigerposition setzen
    pub(super) fn slide_to(&mut self, x: f32) {
        if self.quick_kind() != Some(QuickKind::Control) {
            return;
        }
        let g = self.control_geo(self.quick_rect());
        let t = self.tile_track(if self.vol_drag { g.volume } else { g.bright });
        // Hinter dem Ende gibt die Schiene noch etwas nach
        let (lo, hi) = (t.x as f32 + t.h as f32 / 2.0, t.right() as f32 - t.h as f32 / 2.0);
        self.control.drag_over = anim::rubber(x - x.clamp(lo, hi), 10.0 * self.s);
        // Die Füllung beginnt als runder Punkt (so breit wie hoch)
        let at = ((x - t.x as f32 - t.h as f32 / 2.0) / (t.w - t.h) as f32 * 100.0).clamp(0.0, 100.0);
        self.control.drag_at = Some(if self.vol_drag { at } else { at.max(10.0) });
        self.overlay_damage();
        let pct = at.round() as i32;
        if self.vol_drag {
            if pct != self.vol.0 as i32 || self.vol.1 {
                self.set_volume(pct);
            }
        } else {
            self.set_brightness(pct, false);
        }
    }

    pub(super) fn set_brightness(&mut self, pct: i32, done: bool) {
        if self.control.bright.is_none() {
            return;
        }
        // Ganz dunkel fände man den Regler nicht wieder
        let v = pct.clamp(10, 100) as u8;
        if self.control.bright != Some(v) || done {
            self.control.bright = Some(v);
            self.actions.push(Action::Brightness(v, done));
            self.overlay_damage();
        }
    }

    /// Mausrad über einem Regler. true = verbraucht
    pub(super) fn control_wheel(&mut self, x: f32, y: f32, up: bool) -> bool {
        if self.quick_kind() != Some(QuickKind::Control) || !self.quick_rect().contains(x as i32, y as i32) {
            return false;
        }
        let g = self.control_geo(self.quick_rect());
        let step = if up { 5 } else { -5 };
        if g.bright.contains(x as i32, y as i32) {
            if let Some(b) = self.control.bright {
                self.set_brightness(b as i32 + step, true);
            }
        } else if g.volume.contains(x as i32, y as i32) {
            self.refresh_volume();
            self.set_volume(self.vol.0 as i32 + step);
        }
        true
    }

    // ------------------------------------------------------------ Meldungen des Systems

    pub(super) fn control_changed(&mut self) {
        if self.quick_kind().is_some_and(|k| k != QuickKind::Apps) {
            self.overlay_damage();
        }
    }

    /// Ausgabe von `lucent-box bt status`
    pub fn control_bt(&mut self, adapter: bool, ready: bool, status: &str) {
        let c = &mut self.control;
        (c.bt_adapter, c.bt_ready, c.bt_busy) = (adapter, ready, None);
        c.bt_on = status.lines().any(|l| l == "strom=1");
        c.bt_devices = status
            .lines()
            .filter_map(|l| l.strip_prefix("geraet="))
            .filter_map(|l| {
                // MAC, gekoppelt, verbunden, Schlüssel gespeichert, liefert Eingaben, Art, Name
                let f: Vec<&str> = l.splitn(7, '\t').collect();
                (f.len() == 7 && f[1] == "1").then(|| BtDevice { mac: f[0].into(), connected: f[2] == "1", name: f[6].into() })
            })
            .collect();
        c.bt_devices.sort_by_key(|d| !d.connected);
        self.control_changed();
    }

    pub fn control_bt_error(&mut self, e: String) {
        self.control.bt_busy = None;
        self.control.bt_error = Some(e);
        self.control_changed();
    }

    /// Ausgabe von `lucent-box ton liste`
    pub fn control_outputs(&mut self, t: &str) {
        self.control.outputs = t
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(4, '\t').collect();
                (f.len() == 4 && f[0] == "aus").then(|| Some((f[1].parse().ok()?, f[2] == "*", f[3].to_string())))?
            })
            .collect();
        self.control_changed();
    }

    pub fn control_media(&mut self, m: Option<Media>) {
        self.control.media = m.filter(|m| !m.title.is_empty() || m.playing);
        self.player_changed();
        self.control_changed();
    }

    /// Weder Bildschirm noch Grafikkarte lassen sich regeln
    pub fn control_brightness_off(&mut self) {
        self.control.bright = None;
        self.control_changed();
    }

    pub fn control_brightness(&mut self, v: u8) {
        if !self.control.bright_drag {
            self.control.bright = Some(v.clamp(1, 100));
            self.control_changed();
        }
    }

    /// Fortschritt der Wiedergabe jede Sekunde nachführen. Gibt die nächste Zeit dafür zurück.
    fn media_tick_at(&self) -> Option<u64> {
        let runs = self.control.media.as_ref().is_some_and(|m| m.playing && m.len > 0);
        (runs && self.quick_kind() == Some(QuickKind::Control) && !self.ov_closing).then_some(self.control.tick + 1000)
    }

    pub(super) fn control_deadline(&self) -> Option<u64> {
        self.media_tick_at()
    }

    pub(super) fn control_tick(&mut self, now: u64) {
        if self.media_tick_at().is_some_and(|t| now >= t) {
            self.control.tick = now;
            self.overlay_damage();
        }
    }

    // ------------------------------------------------------------ Zeichnen

    /// Beschriftung und Bedienelemente ohne die Glasscheiben
    fn draw_control_content(&mut self, cv: &mut Canvas, r: Rect, hover: Option<usize>) {
        let g = self.control_geo(r);
        let hot = hover.and_then(|i| self.control_spots().get(i).map(|h| h.1));
        let pal = self.pal.clone();

        // Kacheln mit Schalter
        let wifi = std::fs::read_to_string(run_file("wifi")).unwrap_or_default();
        let wifi_title = match wifi_band(&wifi) {
            Some(b) => format!("WLAN {b}"),
            None => "WLAN".into(),
        };
        let (on, icon, title, sub) = match (self.net.wired, self.net.up) {
            (true, _) => (true, Icon::Ethernet, "Netzwerk", "Kabel".to_string()),
            (_, true) => (true, Icon::Wifi, wifi_title.as_str(), wifi_name().unwrap_or_else(|| "Verbunden".into())),
            _ => (false, Icon::WifiOff, "WLAN", "Nicht verbunden".to_string()),
        };
        self.tile(cv, 0, g.wifi, icon, title, &sub, on, (hot == Some(Cc::WifiList), hot == Some(Cc::WifiSwitch)));
        let c = &self.control;
        let on = c.bt_on && c.bt_ready;
        let sub = match (&c.bt_busy, c.bt_devices.iter().find(|d| d.connected)) {
            (Some(b), _) => b.clone(),
            _ if !c.bt_adapter => "Nicht vorhanden".into(),
            _ if !c.bt_ready => "Nicht eingerichtet".into(),
            (_, Some(d)) if on => d.name.clone(),
            _ if on => "Ein".into(),
            _ => "Aus".into(),
        };
        self.tile(cv, 1, g.bt, Icon::Bluetooth, "Bluetooth", &sub, on, (hot == Some(Cc::BtList), hot == Some(Cc::BtSwitch)));
        let dnd = self.settings.bool("notifications.dnd");
        self.tile(cv, 2, g.dnd, Icon::Moon, "Nicht stören", if dnd { "Ein" } else { "Aus" }, dnd, (hot == Some(Cc::Dnd), false));
        let dark = pal.dark;
        self.tile(cv, 3, g.dark, Icon::Contrast, "Dunkel", if dark { "Ein" } else { "Aus" }, dark, (hot == Some(Cc::Dark), false));

        let live = self.record_label();
        self.tile(cv, 6, g.record, Icon::Record, "Aufnahme", live.as_deref().unwrap_or("Bildschirm"), live.is_some(), (hot == Some(Cc::Record), false));
        let mic = self.settings.bool("record.mic");
        self.tile(cv, 7, g.mic, Icon::Mic, "Mit Mikrofon", if mic { "Ein" } else { "Aus" }, mic, (hot == Some(Cc::Mic), false));

        // Regler
        let b = self.control.bright;
        self.slider(cv, 4, g.bright, "Helligkeit", if b.is_some() { "" } else { "Nicht regelbar" }, Icon::Sun, b, false);
        let (vol, muted) = self.vol;
        let has = self.vol_card.is_some();
        let dev = self.control.outputs.iter().find(|o| o.1).map(|o| o.2.clone()).or_else(|| self.vol_card.clone()).unwrap_or_else(|| "Keine Soundkarte".into());
        let icon = if muted || vol == 0 { Icon::Mute } else { Icon::Volume };
        self.slider(cv, 5, g.volume, "Lautstärke", &format!("{dev}{}", if has { "  ›" } else { "" }), icon, has.then_some(if muted { 0 } else { vol }), hot == Some(Cc::Outputs));

        self.draw_media(cv, g.media, hot);
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, cv: &mut Canvas, key: u8, t: Rect, icon: Icon, title: &str, sub: &str, on: bool, hot: (bool, bool)) {
        let s = self.s;
        let over = self.ease((key, 0), hot.0 as u8 as f32, 140);
        if over > 0.0 {
            cv.fill_rrect(t, 22.0 * s, &Paint::Solid(self.pal.fg.with_alpha(0.06 * over)), true);
        }
        let knob = self.ease((key, 1), hot.1 as u8 as f32, 140);
        let lit = self.ease((key, 2), on as u8 as f32, 240);
        let k = self.tile_knob(t);
        let rad = k.w as f32 / 2.0 * (1.0 + 0.05 * knob);
        let (cx, cy) = (k.x as f32 + k.w as f32 / 2.0, k.y as f32 + k.h as f32 / 2.0);
        cv.fill_circle(cx, cy, rad, self.pal.fg.with_alpha(0.16 + 0.08 * knob).mix(self.pal.accent, lit));
        let isz = self.px(19.0);
        self.icons.draw(cv, icon, k.x + (k.w - isz) / 2, k.y + (k.h - isz) / 2, isz, self.pal.text.mix(Color::WHITE, lit));
        let tx = (k.right() + self.px(9.0)) as f32;
        let maxw = (t.right() - self.px(10.0)) as f32 - tx;
        let mid = t.y as f32 + t.h as f32 / 2.0;
        if let Some(f) = self.fonts.bold() {
            f.draw(cv, tx, mid - 3.0 * s, &f.ellipsize(title, 13.5 * s, maxw), 13.5 * s, self.pal.text);
        }
        if let Some(f) = self.fonts.ui() {
            f.draw(cv, tx, mid + 13.0 * s, &f.ellipsize(sub, 12.0 * s, maxw), 12.0 * s, self.pal.fg.with_alpha(0.68));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn slider(&mut self, cv: &mut Canvas, key: u8, t: Rect, title: &str, right: &str, icon: Icon, value: Option<u8>, hot: bool) {
        let s = self.s;
        let base = t.y as f32 + 22.0 * s;
        let mut tw = 0.0;
        if let Some(f) = self.fonts.bold() {
            tw = f.measure(title, 13.0 * s);
            f.draw(cv, t.x as f32 + 16.0 * s, base, title, 13.0 * s, self.pal.text);
        }
        if let Some(f) = self.fonts.ui() {
            let r = f.ellipsize(right, 12.0 * s, t.w as f32 - tw - 50.0 * s);
            let w = f.measure(&r, 12.0 * s);
            f.draw(cv, t.right() as f32 - 16.0 * s - w, base, &r, 12.0 * s, if hot { self.pal.text } else { self.pal.fg.with_alpha(0.68) });
        }
        let tr = self.tile_track(t);
        let rad = tr.h as f32 / 2.0;
        // Eingelassene Rille: dunkel mit feiner heller Unterkante
        // Beim Ziehen wird der Regler etwas dicker
        let held = self.sliding() && (key == 5) == self.vol_drag;
        let grow = self.ease((key, 1), held as u8 as f32, 180) * 2.0 * s;
        let rad = rad + grow;
        // Über das Ende gezogen: die Schiene dehnt sich und wird dabei schmaler
        let over = self.ease_with((key, 3), if held { self.control.drag_over } else { 0.0 }, if held { 60 } else { 380 }, if held { anim::FLUID } else { anim::SPRING });
        let thin = over.abs() * 0.12;
        let rad = rad - thin;
        let tf = (tr.x as f32 - grow + over.min(0.0), tr.y as f32 - grow + thin, tr.w as f32 + 2.0 * grow + over.abs(), tr.h as f32 + 2.0 * grow - 2.0 * thin);
        cv.fill_rrect_f(tf.0, tf.1, tf.2, tf.3, rad, &Paint::Solid(Color::BLACK.with_alpha(if self.pal.dark { 0.30 } else { 0.12 })), false);
        let line = Rect::new(tf.0.round() as i32, tf.1.round() as i32, tf.2.round() as i32, tf.3.round() as i32);
        cv.stroke_rrect(line, rad, 1.0, &Paint::VGradient(vec![(0.0, Color::BLACK.with_alpha(0.20)), (1.0, Color::WHITE.with_alpha(0.22))]), false);
        let mut ink = self.pal.fg.with_alpha(0.45);
        if let Some(v) = value {
            // Auf Bruchteile von Pixeln genau: beim Ziehen dicht am Zeiger, sonst gleitend
            let (to, ms) = if held { (self.control.drag_at.unwrap_or(v as f32), 70) } else { (v as f32, 240) };
            let v = self.ease((key, 0), to, ms);
            let w = tr.h as f32 + (tr.w - tr.h) as f32 * v / 100.0;
            let more = if over > 0.0 { over * v / 100.0 } else { -over };
            cv.fill_rrect_f(tf.0, tf.1, w + 2.0 * grow + more, tf.3, rad, &Paint::VGradient(vec![(0.0, Color::WHITE), (1.0, Color::rgb(226, 228, 234))]), false);
            ink = Color::rgb(70, 72, 80);
        }
        let isz = self.px(15.0);
        self.icons.draw(cv, icon, tr.x + (tr.h - isz) / 2 + self.px(1.0), tr.y + (tr.h - isz) / 2, isz, ink);
    }

    fn draw_media(&mut self, cv: &mut Canvas, t: Rect, hot: Option<Cc>) {
        let s = self.s;
        let sz = self.px(44.0);
        let a = Rect::new(t.x + self.px(12.0), t.y + self.px(12.0), sz, sz);
        let m = self.control.media.clone();
        let shape = RRect::new(a.x as f32, a.y as f32, sz as f32, sz as f32, 9.0 * s, true);
        match m.as_ref().and_then(|m| m.art.as_ref()) {
            Some(img) => blit_rounded(cv, &lucent_ui::wallpaper::cover(img, sz, sz), a, &shape, 9.0 * s, true, false),
            None => {
                cv.fill_rrect(a, 9.0 * s, &Paint::Solid(self.pal.fg.with_alpha(0.14)), true);
                let isz = self.px(22.0);
                self.icons.draw(cv, Icon::Music, a.x + (sz - isz) / 2, a.y + (sz - isz) / 2, isz, self.pal.fg.with_alpha(0.7));
            }
        }
        let (title, artist) = match &m {
            Some(m) => (if m.title.is_empty() { m.app.clone() } else { m.title.clone() }, if m.artist.is_empty() { m.app.clone() } else { m.artist.clone() }),
            None => ("Wiedergabe".into(), "Es läuft nichts".into()),
        };
        let tx = (a.right() + self.px(10.0)) as f32;
        let maxw = (t.right() - self.px(10.0)) as f32 - tx;
        if let Some(f) = self.fonts.bold() {
            f.draw(cv, tx, a.y as f32 + 18.0 * s, &f.ellipsize(&title, 13.0 * s, maxw), 13.0 * s, self.pal.text);
        }
        if let Some(f) = self.fonts.ui() {
            f.draw(cv, tx, a.y as f32 + 35.0 * s, &f.ellipsize(&artist, 12.0 * s, maxw), 12.0 * s, self.pal.fg.with_alpha(0.68));
        }
        let b = self.media_buttons(t);
        let (playing, prev, next) = m.as_ref().map(|m| (m.playing, m.prev, m.next)).unwrap_or_default();
        for (r, what, icon, on) in [(b[0], Cc::Prev, Icon::Prev, prev), (b[1], Cc::Play, if playing { Icon::Pause } else { Icon::Play }, m.is_some()), (b[2], Cc::Next, Icon::Next, next)] {
            if hot == Some(what) {
                cv.fill_circle(r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0, r.w as f32 / 2.0, self.pal.fg.with_alpha(0.14));
            }
            let isz = self.px(if what == Cc::Play { 22.0 } else { 19.0 });
            self.icons.draw(cv, icon, r.x + (r.w - isz) / 2, r.y + (r.h - isz) / 2, isz, self.pal.fg.with_alpha(if on { 1.0 } else { 0.3 }));
        }
        if let Some(m) = m.filter(|m| m.len > 0) {
            let bar = Rect::new(t.x + self.px(14.0), a.bottom() + self.px(9.0), t.w - self.px(28.0), self.px(3.0).max(2));
            cv.fill_rrect(bar, bar.h as f32 / 2.0, &Paint::Solid(self.pal.fg.with_alpha(0.20)), false);
            let w = (bar.w as f64 * m.position(self.frame_now) as f64 / m.len as f64) as i32;
            if w > 0 {
                cv.fill_rrect(Rect::new(bar.x, bar.y, w.max(bar.h), bar.h), bar.h as f32 / 2.0, &Paint::Solid(self.pal.fg.with_alpha(0.85)), false);
            }
        }
    }

    // ------------------------------------------------------------ Bewegung

    /// Wert weich nachführen; beim ersten Mal sofort am Ziel
    pub(super) fn ease(&mut self, key: (u8, u8), to: f32, ms: u64) -> f32 {
        self.ease_with(key, to, ms, anim::FLUID)
    }

    fn ease_with(&mut self, key: (u8, u8), to: f32, ms: u64, spring: anim::Spring) -> f32 {
        let (now, ms) = (self.frame_now, self.anim_ms(ms));
        let a = self.control.eased.entry(key).or_insert(Anim::fixed(to));
        if (a.to - to).abs() > 1e-4 {
            a.retarget(to, now, ms, spring);
        }
        a.value(now)
    }

    /// Wechsel zwischen Kontrollzentrum und Unterseite beginnen
    pub(super) fn page_turn(&mut self, from: QuickKind, now: u64) {
        let (at, v) = match self.control.page {
            // Mitten im Wechsel zurück: von derselben Stelle aus, der Schwung läuft noch kurz weiter
            Some((f, a)) if a.running(now) && Some(f) == self.quick_kind() => (1.0 - a.value(now), -a.velocity(now)),
            _ => (0.0, 0.0),
        };
        self.control.eased.clear();
        self.control.page = Some((from, Anim::new(at, 1.0, v, now, self.anim_ms(380), anim::SOFT)));
        self.overlay_damage();
    }

    /// Scheiben tauchen nacheinander auf; `again` = aus dem Verschwinden heraus zurück
    pub(super) fn control_appear(&mut self, again: bool, now: u64) {
        let tiles = std::mem::take(&mut self.control.tiles);
        self.control.reset_motion();
        if !self.quick_kind().is_some_and(|k| k.in_control()) {
            return;
        }
        let (ms, gap) = (self.anim_ms(400), self.anim_ms(24));
        self.control.tiles = if again && !tiles.is_empty() {
            let mut t = tiles;
            t.iter_mut().for_each(|a| a.go(1.0, now, ms, anim::SPRING));
            t
        } else {
            (0..6).map(|i| Anim::new(0.0, 1.0, 0.0, now + i * gap, ms, anim::SPRING)).collect()
        };
    }

    /// Alle Scheiben gemeinsam verschwinden lassen, jede von da, wo sie gerade ist
    pub(super) fn control_vanish(&mut self, now: u64) {
        let ms = self.anim_ms(220);
        if self.control.tiles.is_empty() {
            self.control.tiles = vec![Anim::fixed(1.0); 6];
        }
        self.control.tiles.iter_mut().for_each(|a| a.go(0.0, now, ms, anim::EXIT));
    }

    /// Bildschirmfläche, die das Menü gerade einnimmt (auch das, was gerade verschwindet)
    pub(super) fn pane_area(&self) -> Rect {
        let mut r = self.quick_rect();
        if let Some((from, _)) = self.control.page {
            r = r.union(&self.quick_rect_of(from));
        }
        if let Some(a) = self.control.eased.get(&SUB_H) {
            r = r.union(&self.with_height(r, a.from.max(a.to) as i32 + self.px(8.0)));
        }
        r
    }

    /// Andere Höhe, die Seite an der Leiste bleibt fest
    fn with_height(&self, r: Rect, h: i32) -> Rect {
        let y = if self.bar_bottom() { r.bottom() - h } else { r.y };
        Rect::new(r.x, y, r.w, h)
    }

    /// Verkleinert zum Symbol in der Leiste hin
    pub(super) fn from_icon(&self, t: Rect, k: f32) -> Rect {
        let Some(kind) = self.quick_kind() else { return t };
        let full = self.quick_rect();
        let ax = self.quick_anchor(kind) as f32;
        let ay = if self.bar_bottom() { full.bottom() } else { full.y } as f32;
        let f = |v: i32, a: f32| (a + (v as f32 - a) * k).round() as i32;
        let (x, y) = (f(t.x, ax), f(t.y, ay));
        Rect::new(x, y, f(t.right(), ax) - x, f(t.bottom(), ay) - y)
    }

    /// Eine Glasscheibe samt Inhalt, `opacity` durchsichtig; `still` = in Ruhe (Schatten aus dem Vorrat)
    fn card(&mut self, cv: &mut Canvas, r: Rect, radius: f32, opacity: f32, still: bool, content: &mut dyn FnMut(&mut Self, &mut Canvas)) {
        if opacity <= 0.004 || r.w < 4 || r.h < 4 {
            return;
        }
        let s = self.s;
        let area = r.inset(-self.px(24.0)).intersect(&cv.bounds());
        let before = (opacity < 0.996).then(|| cv.snapshot(area));
        let c = self.pal.shadow.mul_alpha(0.55);
        if still {
            self.shadow(cv, r, radius, 16.0 * s, 5.0 * s, c);
        } else {
            self.shadow_once(cv, r, radius, 16.0 * s, 5.0 * s, c);
        }
        glass::panel(cv, r, radius, &self.pal, true);
        let clip = cv.clip();
        cv.set_clip(clip.intersect(&r));
        content(self, cv);
        cv.set_clip(clip);
        if let Some(b) = before {
            fade_over(cv, &b, area, opacity);
        }
    }

    /// Kontrollzentrum oder Unterseite zeichnen, samt Auftauchen, Verschwinden und Seitenwechsel
    pub(super) fn draw_pane(&mut self, cv: &mut Canvas, kind: QuickKind, hover: Option<usize>, now: u64) {
        let s = self.s;
        let (a, closing) = (self.ov_anim, self.ov_closing);
        let t = a.value(now);
        if let Some((from, page)) = self.control.page.filter(|p| p.1.running(now)) {
            let v = page.value(now);
            return self.draw_page_turn(cv, kind, from, v, if closing { (t * 1.6).clamp(0.0, 1.0) } else { 1.0 });
        }
        self.control.page = None;
        let tiles = self.control.tiles.clone();
        let moving = closing || tiles.iter().any(|a| a.running(now));
        let full = self.quick_rect();
        // Zustand der i-ten Scheibe: (Größe, Deckkraft)
        let state = |i: i32| -> (f32, f32) {
            let v = tiles.get(i as usize).map_or(1.0, |a| a.value(now));
            (0.84 + 0.16 * v, (v * 1.6).clamp(0.0, 1.0))
        };
        if kind != QuickKind::Control {
            // Höhe gleitet mit, wenn Netze oder Geräte dazukommen
            let h = self.ease(SUB_H, full.h as f32, 280).round() as i32;
            let (k, o) = state(0);
            let r = self.from_icon(self.with_height(full, h), k);
            if !moving {
                let still = h == full.h;
                return self.card(cv, r, 18.0 * s, 1.0, still, &mut |d, cv| d.draw_quick_content(cv, full));
            }
            let img = self.page_image(kind, hover);
            return self.card(cv, r, 18.0 * s * k, o, false, &mut |_, cv| cv.draw_image_scaled(&img, r, 1.0));
        }
        let tiles = self.control_tiles(full);
        if !moving {
            for (t, _) in tiles {
                self.card(cv, t, 22.0 * s, 1.0, true, &mut |_, _| {});
            }
            return self.draw_control_content(cv, full, hover);
        }
        let img = self.page_image(kind, hover);
        for (t, i) in tiles {
            let (k, o) = state(i);
            let r = self.from_icon(t, k);
            let part = img.crop(t.translate(-full.x, -full.y));
            self.card(cv, r, 22.0 * s * k, o, false, &mut |_, cv| cv.draw_image_scaled(&part, r, 1.0));
        }
    }

    /// Scheiben und ihre Reihenfolge beim Auftauchen
    fn control_tiles(&self, r: Rect) -> [(Rect, i32); 9] {
        let g = self.control_geo(r);
        [(g.wifi, 0), (g.media, 0), (g.bt, 1), (g.bright, 2), (g.volume, 3), (g.dnd, 4), (g.dark, 4), (g.record, 5), (g.mic, 5)]
    }

    /// Inhalt einer Seite auf durchsichtigem Grund
    fn page_image(&mut self, kind: QuickKind, hover: Option<usize>) -> Image {
        let r = self.quick_rect_of(kind);
        let mut img = Image::new(r.w, r.h);
        let local = Rect::new(0, 0, r.w, r.h);
        if kind == QuickKind::Control {
            self.draw_control_content(&mut img.canvas(), local, hover);
        } else {
            let o = std::mem::replace(&mut self.overlay, Overlay::Quick { kind, hover });
            self.draw_quick_content(&mut img.canvas(), local);
            self.overlay = o;
        }
        img
    }

    /// Die angeklickte Kachel wächst zur Unterseite, die anderen treten zurück (und umgekehrt)
    fn draw_page_turn(&mut self, cv: &mut Canvas, kind: QuickKind, from: QuickKind, v: f32, fade: f32) {
        let s = self.s;
        let (sub, p) = if kind == QuickKind::Control { (from, 1.0 - v) } else { (kind, v) };
        let q = p.clamp(0.0, 1.0);
        let main = self.quick_rect_of(QuickKind::Control);
        let page = self.quick_rect_of(sub);
        let g = self.control_geo(main);
        let origin = match sub {
            QuickKind::Wifi => g.wifi,
            QuickKind::Bluetooth => g.bt,
            _ => g.volume,
        };
        let front = self.page_image(QuickKind::Control, None);
        let back = self.page_image(sub, None);
        let out = (1.0 - q * 1.8).clamp(0.0, 1.0);
        for (t, _) in self.control_tiles(main) {
            if t != origin && out > 0.0 {
                let k = 1.0 - 0.08 * q;
                let r = self.from_icon(t, k);
                let part = front.crop(t.translate(-main.x, -main.y));
                self.card(cv, r, 22.0 * s * k, out * fade, false, &mut |_, cv| cv.draw_image_scaled(&part, r, 1.0));
            }
        }
        let mix = |a: i32, b: i32| a as f32 + (b - a) as f32 * p;
        let (x, y) = (mix(origin.x, page.x).round() as i32, mix(origin.y, page.y).round() as i32);
        let r = Rect::new(x, y, mix(origin.right(), page.right()).round() as i32 - x, mix(origin.bottom(), page.bottom()).round() as i32 - y);
        let tile = front.crop(origin.translate(-main.x, -main.y));
        self.card(cv, r, (22.0 - 4.0 * q) * s, fade, false, &mut |_, cv| {
            // Erst die alte Beschriftung aus, dann die neue ein: nie zwei übereinander
            if q < 0.3 {
                cv.draw_image(&tile, r.x, r.y, 1.0 - q / 0.3);
            } else {
                cv.draw_image(&back, r.x, r.y, (q - 0.3) / 0.7);
            }
        });
    }

    /// Für Vorschau und Messung: eine Bewegung bei `now` beginnen
    pub fn preview_motion(&mut self, what: &str, now: u64) {
        self.preview_quick(if what == "zurueck" { QuickKind::Wifi } else { QuickKind::Control });
        self.control.reset_motion();
        match what {
            "auf" => self.start_overlay(now),
            "wlan" => self.open_quick(QuickKind::Wifi, now),
            _ => self.open_quick(QuickKind::Control, now),
        }
    }

    /// Für die Vorschau
    pub fn preview_control(&mut self) {
        self.net = NetInfo { up: true, ..NetInfo::default() };
        self.vol = (62, false);
        self.vol_card = Some("Kopfhörer".into());
        self.control_bt(true, true, "strom=1\ngeraet=AA:BB:CC:DD:EE:FF\t1\t1\t1\t1\tinput-gaming\tDualSense\ngeraet=AA:BB:CC:DD:EE:01\t1\t0\t1\t0\taudio-headset\tWH-1000XM5\n");
        self.control.bright = Some(80);
        let art = lucent_ui::wallpaper::builtin("abendrot", 160, 160);
        self.control.media = Some(Media { app: "Firefox".into(), title: "Nachtfahrt".into(), artist: "Lichtermeer".into(), playing: true, next: true, prev: true, len: 200_000, pos: 70_000, at: 10_000, art: Some(std::sync::Arc::new(art)) });
    }
}

impl Media {
    pub(super) fn position(&self, now: u64) -> u64 {
        let p = self.pos + if self.playing { now.saturating_sub(self.at) } else { 0 };
        p.min(self.len)
    }
}

pub(super) fn run_file(name: &str) -> String {
    format!("{}/{name}", std::env::var("LUCENT_RUN").unwrap_or_else(|_| "/run/lucent".into()))
}

/// Band der stehenden Verbindung, aus dem Zustand von lucent-net
pub(super) fn wifi_band(t: &str) -> Option<&'static str> {
    if !t.lines().any(|l| l == "state=connected") {
        return None;
    }
    match t.lines().find_map(|l| l.strip_prefix("freq="))?.parse::<u32>().ok()? {
        0 => None,
        1..=4000 => Some("2,4 GHz"),
        4001..=5924 => Some("5 GHz"),
        _ => Some("6 GHz"),
    }
}

fn wifi_name() -> Option<String> {
    let t = std::fs::read_to_string(run_file("net")).ok()?;
    t.lines().find_map(|l| l.strip_prefix("ssid=")).filter(|s| !s.is_empty()).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wlan_band() {
        assert_eq!(wifi_band("state=connected\nfreq=5180\n"), Some("5 GHz"));
        assert_eq!(wifi_band("state=connected\nfreq=2437\n"), Some("2,4 GHz"));
        assert_eq!(wifi_band("state=connected\nfreq=5955\n"), Some("6 GHz"));
        // Beim Verbinden steht noch nicht fest, was es wird
        assert_eq!(wifi_band("state=connecting\nfreq=5180\n"), None);
        assert_eq!(wifi_band("state=connected\n"), None);
    }

    #[test]
    fn regler_und_schalter() {
        let mut d = Desktop::new(1920, 1080, "");
        d.preview_control();
        d.open_quick(QuickKind::Control, 0);
        d.finish_animations();
        d.actions.clear();
        // Kacheln liegen ohne Überschneidung im Kontrollzentrum und auf dem Bildschirm
        let r = d.quick_rect();
        let g = d.control_geo(r);
        let all = [g.wifi, g.bt, g.media, g.bright, g.volume, g.dnd, g.dark];
        for (i, a) in all.iter().enumerate() {
            assert_eq!(a.intersect(&r), *a);
            assert!(all[i + 1..].iter().all(|b| !a.overlaps(b)));
        }
        assert!(r.x >= 0 && r.right() <= 1920);
        // Helligkeit ziehen: ganz links bleibt etwas Licht, ganz rechts ist es voll
        let t = d.tile_track(g.bright);
        d.control_click((t.x + t.w / 2) as f32, t.y as f32 + 2.0, 1);
        assert!((48..=52).contains(&d.control.bright.unwrap()));
        assert!(d.sliding());
        d.slide_to(0.0);
        assert_eq!(d.control.bright, Some(10));
        d.slide_to(5000.0);
        d.slide_end();
        assert_eq!(d.actions.last(), Some(&Action::Brightness(100, true)));
        assert!(!d.sliding());
        // Schalter und Liste in derselben Kachel
        let k = d.tile_knob(g.bt);
        d.control_click(k.x as f32 + 5.0, k.y as f32 + 18.0, 1);
        assert_eq!(d.actions.last(), Some(&Action::Bt("aus".into())));
        d.control_click(g.bt.right() as f32 - 5.0, k.y as f32, 1);
        assert_eq!(d.quick_kind(), Some(QuickKind::Bluetooth));
    }

    #[test]
    fn weiche_uebergaenge() {
        let mut d = Desktop::new(1280, 800, "");
        let mut f = Image::new(1280, 800);
        d.preview_control();
        let mut now = 1000;
        // Zeichnet, bis alles steht; liefert die Zahl der Bilder
        let mut run = |d: &mut Desktop, now: &mut u64| {
            for n in 0..300 {
                *now += 8;
                d.animating(*now);
                let dmg = d.take_damage();
                if dmg.is_empty() {
                    return n;
                }
                d.render(&mut f.canvas(), dmg, *now);
            }
            panic!("Bewegung endet nie");
        };
        d.damage_all();
        d.open_quick(QuickKind::Control, now);
        assert!(run(&mut d, &mut now) > 40);
        // Seitenwechsel startet nicht von vorn, sondern geht über
        d.open_quick(QuickKind::Bluetooth, now);
        assert!(!d.ov_anim.running(now) && d.control.page.is_some());
        assert!(run(&mut d, &mut now) > 30);
        assert!(d.control.page.is_none());
        d.open_quick(QuickKind::Control, now);
        run(&mut d, &mut now);
        // Regler gleitet zum neuen Wert, beim Ziehen zählt die genaue Stelle
        let t = d.tile_track(d.control_geo(d.quick_rect()).bright);
        d.control_click(t.x as f32 + 100.4, t.y as f32 + 2.0, now);
        let a = d.control.drag_at.unwrap();
        d.slide_to(t.x as f32 + 100.9);
        assert!(d.control.drag_at.unwrap() > a);
        assert!(run(&mut d, &mut now) > 5);
        d.slide_end();
        run(&mut d, &mut now);
        // Schließen läuft bis zum Ende
        d.close_overlay(now);
        run(&mut d, &mut now);
        assert!(matches!(d.overlay, Overlay::None));
    }

    #[test]
    fn wiedergabe() {
        let m = Media { playing: true, len: 1000, pos: 400, at: 100, ..Media::default() };
        assert_eq!((m.position(50), m.position(300), m.position(9000)), (400, 600, 1000));
        let mut d = Desktop::new(800, 600, "");
        d.control_media(Some(Media::default()));
        assert!(d.control.media.is_none(), "leerer Player zählt nicht");
    }
}
