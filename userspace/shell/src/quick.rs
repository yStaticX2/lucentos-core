//! Schnellmenüs aus der Leiste: WLAN (Netze, verbinden, trennen) und Ton (Lautstärke, stumm).

use super::*;
use lsys::mixer::Mixer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickKind {
    Wifi,
    Volume,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum QAct {
    /// Nur Text (Überschrift)
    Info,
    Sep,
    Slider,
    Mute,
    /// Netz wählen: SSID, braucht ein Passwort (dann in den Einstellungen eingeben)
    Net(String, bool),
    Disconnect,
    Launch(&'static str),
}

pub(super) struct QRow {
    pub label: String,
    pub sub: String,
    pub icon: Option<Icon>,
    pub act: QAct,
    pub on: bool,
}

fn row(label: impl Into<String>, sub: impl Into<String>, icon: Option<Icon>, act: QAct) -> QRow {
    QRow { label: label.into(), sub: sub.into(), icon, act, on: false }
}

fn kv(t: &str, k: &str) -> String {
    t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string()
}

impl Desktop {
    fn row_h(&self, a: &QAct) -> i32 {
        match a {
            QAct::Sep => self.px(9.0),
            QAct::Slider => self.px(48.0),
            _ => self.px(40.0),
        }
    }

    pub(super) fn quick_rows(&self, kind: QuickKind) -> Vec<QRow> {
        let mut v = Vec::new();
        match kind {
            QuickKind::Wifi => {
                let run = std::env::var("LUCENT_RUN").unwrap_or_else(|_| "/run/lucent".into());
                let w = std::fs::read_to_string(format!("{run}/wifi")).ok();
                let Some(w) = w else {
                    v.push(row("WLAN", "Keine WLAN-Karte gefunden", Some(Icon::WifiOff), QAct::Info));
                    v.push(row("", "", None, QAct::Sep));
                    v.push(row("Netzwerkeinstellungen …", "", None, QAct::Launch("/bin/lucent-settings netzwerk")));
                    return v;
                };
                let cur = kv(&w, "ssid");
                let state = kv(&w, "state");
                let head = match state.as_str() {
                    "connected" => format!("Verbunden mit „{cur}“"),
                    "connecting" => format!("Verbinde mit „{cur}“ …"),
                    _ if kv(&w, "scanning") == "1" => "Suche Netze …".into(),
                    _ => "Nicht verbunden".into(),
                };
                let err = kv(&w, "error");
                v.push(row("WLAN", if err.is_empty() { head } else { err }, Some(Icon::Wifi), QAct::Info));
                let mut nets: Vec<(i32, String, String, bool)> = w
                    .lines()
                    .filter_map(|l| l.strip_prefix("net="))
                    .filter_map(|l| {
                        let mut p = l.splitn(4, '\t');
                        let (sig, sec, sv, ssid) = (p.next()?, p.next()?, p.next()?, p.next()?);
                        (!ssid.is_empty()).then(|| (sig.parse().unwrap_or(-90), sec.to_string(), ssid.to_string(), sv == "1"))
                    })
                    .collect();
                nets.sort_by(|a, b| (b.2 == cur).cmp(&(a.2 == cur)).then(b.0.cmp(&a.0)));
                nets.dedup_by(|a, b| a.2 == b.2);
                for (sig, sec, ssid, saved) in nets.into_iter().take(7) {
                    let bars = match sig {
                        s if s >= -55 => "●●●●",
                        s if s >= -67 => "●●●○",
                        s if s >= -78 => "●●○○",
                        _ => "●○○○",
                    };
                    let connected = ssid == cur && state == "connected";
                    let what = if connected {
                        "verbunden".to_string()
                    } else if saved {
                        "gespeichert".to_string()
                    } else {
                        match sec.as_str() {
                            "offen" => "offen".into(),
                            "wpa3" => "WPA3".into(),
                            _ => "WPA2".into(),
                        }
                    };
                    let needs_pw = !saved && sec != "offen";
                    let mut r = row(ssid.clone(), format!("{bars}  {what}"), None, if connected { QAct::Disconnect } else { QAct::Net(ssid, needs_pw) });
                    r.on = connected;
                    v.push(r);
                }
                v.push(row("", "", None, QAct::Sep));
                v.push(row("Netzwerkeinstellungen …", "", None, QAct::Launch("/bin/lucent-settings netzwerk")));
            }
            QuickKind::Volume => {
                let (vol, muted) = self.vol;
                match &self.vol_card {
                    Some(card) => {
                        let mut r = row("Lautstärke", format!("{vol} %"), Some(if muted { Icon::Mute } else { Icon::Volume }), QAct::Slider);
                        r.on = !muted;
                        v.push(r);
                        let mut r = row(if muted { "Ton einschalten" } else { "Stumm schalten" }, card.clone(), Some(if muted { Icon::Volume } else { Icon::Mute }), QAct::Mute);
                        r.on = muted;
                        v.push(r);
                    }
                    None => v.push(row("Ton", "Keine Soundkarte gefunden", Some(Icon::Mute), QAct::Info)),
                }
                v.push(row("", "", None, QAct::Sep));
                v.push(row("Toneinstellungen …", "", None, QAct::Launch("/bin/lucent-settings ton")));
            }
        }
        v
    }

    fn quick_kind(&self) -> Option<QuickKind> {
        match self.overlay {
            Overlay::Quick { kind, .. } => Some(kind),
            _ => None,
        }
    }

    pub(super) fn quick_rect(&self) -> Rect {
        let Some(kind) = self.quick_kind() else { return Rect::default() };
        let rows = self.quick_rows(kind);
        let h: i32 = rows.iter().map(|r| self.row_h(&r.act)).sum::<i32>() + self.px(8.0) * 2;
        let w = self.px(320.0);
        let bar = self.bar_rect();
        let anchor = self
            .bar_items()
            .into_iter()
            .find(|it| matches!((it.kind, kind), (BarKind::Wifi, QuickKind::Wifi) | (BarKind::Volume, QuickKind::Volume)))
            .map(|it| it.rect.x + it.rect.w / 2)
            .unwrap_or(bar.x + bar.w / 2);
        let x = (anchor - w / 2).clamp(self.px(8.0), self.w - w - self.px(8.0));
        let y = if self.settings.get("bar.position") == "bottom" { bar.y - self.px(8.0) - h } else { bar.bottom() + self.px(8.0) };
        Rect::new(x, y, w, h)
    }

    pub(super) fn open_quick(&mut self, kind: QuickKind, now: u64) {
        if matches!(self.overlay, Overlay::Quick { kind: k, .. } if k == kind) && !self.ov_closing {
            self.close_overlay(now);
            return;
        }
        match kind {
            QuickKind::Wifi => self.actions.push(Action::NetCommand("scan".into())),
            QuickKind::Volume => self.refresh_volume(),
        }
        self.overlay = Overlay::Quick { kind, hover: None };
        self.start_overlay(now);
    }

    /// lucent-net hat /run/lucent/wifi neu geschrieben
    pub fn wifi_changed(&mut self) {
        if self.quick_kind() == Some(QuickKind::Wifi) {
            self.overlay_damage();
        }
    }

    pub(super) fn refresh_volume(&mut self) {
        if self.mixer.is_none() {
            self.mixer = Mixer::open();
        }
        if let Some(m) = &self.mixer {
            self.vol = (m.volume(), m.muted());
            self.vol_card = Some(if m.card.is_empty() { "Soundkarte".into() } else { m.card.clone() });
        }
    }

    /// Für die Vorschau
    pub fn preview_quick(&mut self, kind: QuickKind) {
        if kind == QuickKind::Volume {
            self.vol = (62, false);
            self.vol_card = Some("PCH (Realtek ALC897)".into());
        }
        self.overlay = Overlay::Quick { kind, hover: Some(1) };
        self.ov_anim = Anim::fixed(1.0);
    }

    /// Lautstärke ändern (Leiste: Mausrad; Menü: Regler).
    pub(super) fn set_volume(&mut self, pct: i32) {
        self.refresh_volume();
        let Some(m) = &self.mixer else { return };
        let p = pct.clamp(0, 100) as u8;
        m.set_volume(p);
        if self.vol.1 && p > 0 {
            m.set_muted(false);
        }
        self.vol = (m.volume(), m.muted());
        self.bar_changed();
        if self.quick_kind() == Some(QuickKind::Volume) {
            self.overlay_damage();
        }
    }

    fn toggle_mute(&mut self) {
        self.refresh_volume();
        if let Some(m) = &self.mixer {
            m.set_muted(!self.vol.1);
            self.vol = (m.volume(), m.muted());
        }
        self.bar_changed();
        self.overlay_damage();
    }

    /// Zeile unter dem Zeiger (nur anklickbare).
    pub(super) fn quick_hit(&self, x: f32, y: f32) -> Option<usize> {
        let r = self.quick_rect();
        if !r.contains(x as i32, y as i32) {
            return None;
        }
        let kind = self.quick_kind()?;
        let mut yy = r.y + self.px(8.0);
        for (i, q) in self.quick_rows(kind).iter().enumerate() {
            let h = self.row_h(&q.act);
            if (y as i32) >= yy && (y as i32) < yy + h {
                return (!matches!(q.act, QAct::Info | QAct::Sep)).then_some(i);
            }
            yy += h;
        }
        None
    }

    fn slider_track(&self, row: Rect) -> Rect {
        let l = row.x + self.px(48.0);
        let r = row.right() - self.px(58.0);
        Rect::new(l, row.y + row.h / 2 - self.px(3.0), (r - l).max(1), self.px(6.0))
    }

    fn row_rect(&self, idx: usize) -> Rect {
        let r = self.quick_rect();
        let Some(kind) = self.quick_kind() else { return Rect::default() };
        let mut y = r.y + self.px(8.0);
        for (i, q) in self.quick_rows(kind).iter().enumerate() {
            let h = self.row_h(&q.act);
            if i == idx {
                return Rect::new(r.x + self.px(8.0), y, r.w - self.px(16.0), h);
            }
            y += h;
        }
        Rect::default()
    }

    /// Regler an Zeigerposition setzen.
    pub(super) fn slide_to(&mut self, x: f32) {
        let Some(kind) = self.quick_kind() else { return };
        let Some(i) = self.quick_rows(kind).iter().position(|q| q.act == QAct::Slider) else { return };
        let t = self.slider_track(self.row_rect(i));
        let pct = ((x - t.x as f32) / t.w as f32 * 100.0).round() as i32;
        self.set_volume(pct);
    }

    /// Klick ins Schnellmenü. true = Menü bleibt offen.
    pub(super) fn quick_click(&mut self, x: f32, y: f32, now: u64) {
        let Some(kind) = self.quick_kind() else { return };
        if !self.quick_rect().contains(x as i32, y as i32) {
            self.close_overlay(now);
            return;
        }
        let Some(i) = self.quick_hit(x, y) else { return };
        let act = self.quick_rows(kind).swap_remove(i).act;
        match act {
            QAct::Slider => {
                self.vol_drag = true;
                self.slide_to(x);
            }
            QAct::Mute => self.toggle_mute(),
            QAct::Net(ssid, true) => {
                // Passwort eingeben geht in den Einstellungen
                self.actions.push(Action::Launch(format!("/bin/lucent-settings netzwerk {ssid}")));
                self.close_overlay(now);
            }
            QAct::Net(ssid, false) => {
                self.actions.push(Action::NetCommand(format!("connect\n{ssid}\n")));
                self.overlay_damage();
            }
            QAct::Disconnect => {
                self.actions.push(Action::NetCommand("disconnect".into()));
                self.overlay_damage();
            }
            QAct::Launch(cmd) => {
                self.actions.push(Action::Launch(cmd.into()));
                self.close_overlay(now);
            }
            QAct::Info | QAct::Sep => {}
        }
    }

    pub(super) fn draw_quick_content(&mut self, cv: &mut Canvas, r: Rect) {
        let Overlay::Quick { kind, hover } = self.overlay else { return };
        let s = self.s;
        let mut y = r.y + self.px(8.0);
        for (i, q) in self.quick_rows(kind).iter().enumerate() {
            let h = self.row_h(&q.act);
            let row = Rect::new(r.x + self.px(8.0), y, r.w - self.px(16.0), h);
            y += h;
            if q.act == QAct::Sep {
                cv.fill_rect(Rect::new(row.x + self.px(6.0), row.y + h / 2, row.w - self.px(12.0), 1), self.pal.line.mul_alpha(1.5));
                continue;
            }
            let hot = hover == Some(i) && !matches!(q.act, QAct::Info | QAct::Slider);
            if hot {
                cv.fill_rrect(row, 9.0 * s, &Paint::Solid(self.pal.hover), true);
            }
            let mut tx = row.x + self.px(12.0);
            if let Some(ic) = q.icon {
                // runder Knopf wie im Kontrollzentrum: aktiv in der Akzentfarbe
                let d = self.px(28.0);
                let (cx, cy) = (tx, row.y + (h - d) / 2);
                let on = q.on || q.act == QAct::Info;
                let bg = if on { self.pal.accent } else { self.pal.fg.with_alpha(0.12) };
                cv.fill_circle(cx as f32 + d as f32 / 2.0, cy as f32 + d as f32 / 2.0, d as f32 / 2.0, bg);
                let isz = self.px(15.0);
                self.icons.draw(cv, ic, cx + (d - isz) / 2, cy + (d - isz) / 2, isz, if on { Color::WHITE } else { self.pal.text });
                tx += d + self.px(10.0);
            } else if matches!(q.act, QAct::Net(..) | QAct::Disconnect) {
                if q.on {
                    let isz = self.px(14.0);
                    self.icons.draw(cv, Icon::Check, tx, row.y + (h - isz) / 2, isz, self.pal.accent);
                }
                tx += self.px(22.0);
            }
            let Some(f) = self.fonts.ui() else { continue };
            let size = 14.0 * s;
            if q.act == QAct::Slider {
                let t = self.slider_track(row);
                let frac = if self.vol.1 { 0.0 } else { self.vol.0 as f32 / 100.0 };
                cv.fill_rrect(t, t.h as f32 / 2.0, &Paint::Solid(self.pal.fg.with_alpha(0.16)), true);
                let fw = (t.w as f32 * frac) as i32;
                if fw > 0 {
                    cv.fill_rrect(Rect::new(t.x, t.y, fw.max(t.h), t.h), t.h as f32 / 2.0, &Paint::Solid(self.pal.accent), true);
                }
                let k = self.px(9.0) as f32;
                cv.fill_circle(t.x as f32 + fw as f32, t.y as f32 + t.h as f32 / 2.0, k, Color::WHITE);
                let txt = &q.sub;
                let ss = 13.0 * s;
                let w = f.measure(txt, ss);
                let base = row.y as f32 + h as f32 / 2.0 + (f.ascent(ss) + f.descent(ss)) / 2.0;
                f.draw(cv, row.right() as f32 - self.px(8.0) as f32 - w, base, txt, ss, self.pal.text_dim);
                continue;
            }
            let bold = q.act == QAct::Info;
            let font = if bold { self.fonts.bold().unwrap_or(f) } else { f };
            let maxw = (row.right() - tx - self.px(10.0)) as f32;
            if q.sub.is_empty() {
                let base = row.y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
                font.draw(cv, tx as f32, base, &font.ellipsize(&q.label, size, maxw), size, self.pal.text);
            } else if matches!(q.act, QAct::Net(..) | QAct::Disconnect) {
                // Netzname links, Signal und Art rechts
                let ss = 12.0 * s;
                let sw = f.measure(&q.sub, ss);
                let base = row.y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
                font.draw(cv, tx as f32, base, &font.ellipsize(&q.label, size, maxw - sw - self.px(10.0) as f32), size, self.pal.text);
                f.draw(cv, row.right() as f32 - self.px(10.0) as f32 - sw, base, &q.sub, ss, self.pal.text_dim);
            } else {
                let ss = 12.0 * s;
                let top = row.y as f32 + h as f32 / 2.0 - self.px(2.0) as f32;
                font.draw(cv, tx as f32, top, &font.ellipsize(&q.label, size, maxw), size, self.pal.text);
                f.draw(cv, tx as f32, top + f.ascent(ss) + self.px(3.0) as f32, &f.ellipsize(&q.sub, ss, maxw), ss, self.pal.text_dim);
            }
        }
    }
}

// ---------------------------------------------------------------------- Rückfrage Bildschirmmodus

impl Desktop {
    /// Nach einem Moduswechsel: „Behalten?“ – ohne Antwort nach 15 s zurück.
    pub fn ask_mode_confirm(&mut self, mode: &str, _now: u64) {
        self.mode_confirm = Some((mode.to_string(), (now_unix() + 15) as u64));
        self.damage_all();
    }

    fn confirm_geo(&self) -> (Rect, Rect, Rect) {
        let (w, h) = (self.px(420.0), self.px(170.0));
        let r = Rect::new((self.w - w) / 2, (self.h - h) / 2, w, h);
        let bw = (w - self.px(16.0) * 3) / 2;
        let bh = self.px(38.0);
        let by = r.bottom() - self.px(16.0) - bh;
        let revert = Rect::new(r.x + self.px(16.0), by, bw, bh);
        let keep = Rect::new(revert.right() + self.px(16.0), by, bw, bh);
        (r, revert, keep)
    }

    /// Sekundentakt: Frist abgelaufen → zurückstellen. Gibt true zurück, solange die Frage offen ist.
    pub(super) fn mode_confirm_tick(&mut self) -> bool {
        let Some((_, deadline)) = &self.mode_confirm else { return false };
        if now_unix() as u64 >= *deadline {
            self.mode_confirm = None;
            self.actions.push(Action::ModeRevert);
            return false;
        }
        let r = self.confirm_geo().0;
        self.add_damage(r.inset(-self.px(30.0)));
        true
    }

    /// Klick oder Taste während der Rückfrage. true = verbraucht.
    pub(super) fn mode_confirm_input(&mut self, click: Option<(f32, f32)>, key: Option<Key>) -> bool {
        if self.mode_confirm.is_none() {
            return false;
        }
        let (_, revert, keep) = self.confirm_geo();
        let choice = match (click, key) {
            (Some((x, y)), _) if keep.contains(x as i32, y as i32) => Some(true),
            (Some((x, y)), _) if revert.contains(x as i32, y as i32) => Some(false),
            (_, Some(Key::Enter)) => Some(true),
            (_, Some(Key::Escape)) => Some(false),
            _ => None,
        };
        if let Some(keep_it) = choice {
            self.mode_confirm = None;
            self.actions.push(if keep_it { Action::ModeKeep } else { Action::ModeRevert });
            self.damage_all();
        }
        true
    }

    pub(super) fn draw_mode_confirm(&mut self, cv: &mut Canvas) {
        let Some((mode, deadline)) = self.mode_confirm.clone() else { return };
        let (r, revert, keep) = self.confirm_geo();
        if !r.inset(-self.px(30.0)).overlaps(&cv.clip()) {
            return;
        }
        let s = self.s;
        cv.shadow(r, 18.0 * s, 30.0 * s, 10.0 * s, self.pal.shadow);
        glass::panel(cv, r, 18.0 * s, &self.pal, true);
        let left = (deadline as i64 - now_unix()).max(0);
        let Some(f) = self.fonts.ui() else { return };
        let b = self.fonts.bold().unwrap_or(f);
        let x = (r.x + self.px(20.0)) as f32;
        let y = (r.y + self.px(36.0)) as f32;
        b.draw(cv, x, y, "Bildschirmeinstellung behalten?", 16.0 * s, self.pal.text);
        let (mw, rest) = (mode.replace('@', " · ") + " Hz", format!("Sonst wird sie in {left} s zurückgestellt."));
        f.draw(cv, x, y + self.px(26.0) as f32, &mw, 13.0 * s, self.pal.text_dim);
        f.draw(cv, x, y + self.px(46.0) as f32, &rest, 13.0 * s, self.pal.text_dim);
        for (rect, label, primary) in [(revert, "Zurückstellen", false), (keep, "Behalten", true)] {
            let bg = if primary { self.pal.accent } else { self.pal.hover };
            cv.fill_rrect(rect, 10.0 * s, &Paint::Solid(bg), true);
            let size = 14.0 * s;
            let tw = f.measure(label, size);
            let base = rect.y as f32 + rect.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
            f.draw(cv, rect.x as f32 + (rect.w as f32 - tw) / 2.0, base, label, size, if primary { Color::WHITE } else { self.pal.text });
        }
    }
}
