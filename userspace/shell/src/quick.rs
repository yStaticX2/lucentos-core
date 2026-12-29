//! Schnellmenüs aus der Leiste und die Unterseiten des Kontrollzentrums (Netze, Geräte, Ausgaben).

use super::*;
use lsys::mixer::Mixer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickKind {
    Control,
    /// Unterseiten des Kontrollzentrums
    Wifi,
    Bluetooth,
    Sound,
    /// Verlauf der Zwischenablage
    Clipboard,
    /// Laufende Apps (Pfeil in der Leiste)
    Apps,
    /// Mitteilungszentrale (Klick auf die Uhr)
    Center,
}

impl QuickKind {
    pub(super) fn in_control(self) -> bool {
        !matches!(self, QuickKind::Clipboard | QuickKind::Apps | QuickKind::Center)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum QAct {
    /// Nur Text (Überschrift)
    Info,
    Sep,
    /// Zurück zum Kontrollzentrum
    Back,
    BtSwitch,
    /// Gekoppeltes Gerät: Adresse, gerade verbunden
    Bt(String, bool),
    Output(u32),
    /// Netz wählen: SSID, braucht ein Passwort (dann in den Einstellungen eingeben)
    Net(String, bool),
    Disconnect,
    Launch(&'static str),
    /// Laufende App (app_id): Klick holt sie hervor, „Beenden“ rechts beendet sie
    App(String),
    /// App, die nur mit einem Symbol läuft (Schlüssel)
    Tray(String),
}

impl QAct {
    /// Eintrag einer Auswahlliste: Haken links, Angaben rechts
    fn in_list(&self) -> bool {
        matches!(self, QAct::Net(..) | QAct::Disconnect | QAct::Bt(..) | QAct::Output(_))
    }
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

fn back(title: &str) -> QRow {
    row(title, "", Some(Icon::Back), QAct::Back)
}

fn kv(t: &str, k: &str) -> String {
    t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string()
}

impl Desktop {
    fn row_h(&self, a: &QAct) -> i32 {
        match a {
            QAct::Sep => self.px(9.0),
            _ => self.px(40.0),
        }
    }

    pub(super) fn quick_rows(&self, kind: QuickKind) -> Vec<QRow> {
        let mut v = Vec::new();
        match kind {
            QuickKind::Wifi => {
                v.push(back("WLAN"));
                let w = std::fs::read_to_string(control::run_file("wifi")).ok();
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
                        control::wifi_band(&w).map_or("verbunden".to_string(), |b| format!("{b} · verbunden"))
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
            QuickKind::Apps => {
                let apps = self.running_apps();
                // Dazu Apps ohne Fenster, die sich mit einem Symbol melden (Steam, Discord)
                let hidden: Vec<(String, String)> = self.tray.iter().map(|t| (t.key.clone(), self.tray_name(t))).filter(|t| !apps.iter().any(|a| a.1 == t.1)).collect();
                let n = apps.len() + hidden.len();
                let head = match n {
                    0 => "Keine Apps geöffnet".to_string(),
                    1 => "1 App läuft".to_string(),
                    _ => format!("{n} Apps laufen"),
                };
                v.push(row("Laufende Apps", head, Some(Icon::Apps), QAct::Info));
                let room = 9usize.saturating_sub(hidden.len());
                for (key, name) in hidden.into_iter().take(9) {
                    let mut r = row(name, "im Hintergrund", None, QAct::Tray(key));
                    r.on = true;
                    v.push(r);
                }
                for (id, name, wins, background) in apps.into_iter().take(room) {
                    let sub = if background {
                        "im Hintergrund".to_string()
                    } else if wins > 1 {
                        format!("{wins} Fenster")
                    } else {
                        "geöffnet".to_string()
                    };
                    let mut r = row(name, sub, None, QAct::App(id));
                    r.on = background;
                    v.push(r);
                }
            }
            QuickKind::Bluetooth => {
                let c = &self.control;
                v.push(back("Bluetooth"));
                if !c.bt_adapter || !c.bt_ready {
                    let t = if c.bt_adapter { "Noch nicht eingerichtet" } else { "Kein Bluetooth-Gerät gefunden" };
                    v.push(row("Bluetooth", t, Some(Icon::Bluetooth), QAct::Info));
                } else {
                    let state = c.bt_busy.clone().or_else(|| c.bt_error.clone()).unwrap_or_else(|| if c.bt_on { "Eingeschaltet" } else { "Ausgeschaltet" }.into());
                    let mut r = row("Bluetooth", state, Some(Icon::Bluetooth), QAct::BtSwitch);
                    r.on = c.bt_on;
                    v.push(r);
                    for d in c.bt_devices.iter().filter(|_| c.bt_on).take(7) {
                        let mut r = row(d.name.clone(), if d.connected { "verbunden" } else { "verbinden" }, None, QAct::Bt(d.mac.clone(), d.connected));
                        r.on = d.connected;
                        v.push(r);
                    }
                }
                v.push(row("", "", None, QAct::Sep));
                v.push(row("Geräte koppeln …", "", None, QAct::Launch("/bin/lucent-settings bluetooth")));
            }
            QuickKind::Sound => {
                v.push(back("Tonausgabe"));
                if self.control.outputs.is_empty() {
                    let card = self.vol_card.clone().unwrap_or_else(|| "Keine Soundkarte gefunden".into());
                    v.push(row("Ausgabe", card, Some(Icon::Volume), QAct::Info));
                }
                for (id, on, name) in self.control.outputs.iter().take(8) {
                    let mut r = row(name.clone(), if *on { "aktiv" } else { "" }, None, QAct::Output(*id));
                    r.on = *on;
                    v.push(r);
                }
                v.push(row("", "", None, QAct::Sep));
                v.push(row("Toneinstellungen …", "", None, QAct::Launch("/bin/lucent-settings ton")));
            }
            // Eigene Darstellung
            QuickKind::Control | QuickKind::Clipboard | QuickKind::Center => {}
        }
        v
    }

    pub(super) fn quick_kind(&self) -> Option<QuickKind> {
        match self.overlay {
            Overlay::Quick { kind, .. } => Some(kind),
            _ => None,
        }
    }

    pub(super) fn quick_rect(&self) -> Rect {
        self.quick_kind().map(|k| self.quick_rect_of(k)).unwrap_or_default()
    }

    pub(super) fn quick_rect_of(&self, kind: QuickKind) -> Rect {
        let (w, h) = match kind {
            QuickKind::Control => self.control_size(),
            QuickKind::Clipboard => self.clip_size(),
            QuickKind::Center => self.center_size(),
            _ => (self.px(320.0), self.quick_rows(kind).iter().map(|r| self.row_h(&r.act)).sum::<i32>() + self.px(8.0) * 2),
        };
        let bar = self.bar_rect();
        let anchor = self.quick_anchor(kind);
        let x = (anchor - w / 2).clamp(self.px(8.0), self.w - w - self.px(8.0));
        let y = if self.bar_bottom() { bar.y - self.px(8.0) - h } else { bar.bottom() + self.px(8.0) };
        Rect::new(x, y, w, h)
    }

    /// Mitte des Symbols in der Leiste, zu dem das Menü gehört
    pub(super) fn quick_anchor(&self, kind: QuickKind) -> i32 {
        let bar = self.bar_rect();
        self.bar_items()
            .into_iter()
            .find(|it| match it.kind {
                BarKind::Control => kind.in_control(),
                BarKind::Clipboard => kind == QuickKind::Clipboard,
                BarKind::Tray => kind == QuickKind::Apps,
                BarKind::Clock => kind == QuickKind::Center,
                _ => false,
            })
            .map(|it| it.rect.x + it.rect.w / 2)
            .unwrap_or(bar.x + bar.w / 2)
    }

    pub(super) fn open_quick(&mut self, kind: QuickKind, now: u64) {
        if matches!(self.overlay, Overlay::Quick { kind: k, .. } if k == kind) && !self.ov_closing {
            self.close_overlay(now);
            return;
        }
        match kind {
            QuickKind::Wifi => self.actions.push(Action::NetCommand("scan".into())),
            QuickKind::Control => {
                self.refresh_volume();
                self.actions.push(Action::ControlOpened);
            }
            QuickKind::Clipboard => self.clip_opened(),
            QuickKind::Center => self.center_opened(),
            QuickKind::Bluetooth | QuickKind::Sound | QuickKind::Apps => {}
        }
        // Das bisherige Menü kann größer sein als das neue
        if !matches!(self.overlay, Overlay::None) {
            self.overlay_damage();
        }
        let old = self.quick_kind().filter(|k| k.in_control() && kind.in_control() && !self.ov_closing);
        self.overlay = Overlay::Quick { kind, hover: None };
        if let Some(old) = old {
            // Innerhalb des Kontrollzentrums: Kachel und Unterseite gehen ineinander über
            self.page_turn(old, now);
            return;
        }
        self.start_overlay(now);
    }

    /// lucent-net hat /run/lucent/wifi neu geschrieben
    pub fn wifi_changed(&mut self) {
        if matches!(self.quick_kind(), Some(QuickKind::Wifi | QuickKind::Control)) {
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
        self.preview_control();
        self.preview_clips();
        self.overlay = Overlay::Quick { kind, hover: Some(1) };
        self.ov_anim = Anim::fixed(1.0);
    }

    /// Lautstärke ändern (Mausrad oder Regler).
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
        if self.quick_kind() == Some(QuickKind::Control) {
            self.overlay_damage();
        }
    }

    pub(super) fn toggle_mute(&mut self) {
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
        match kind {
            QuickKind::Control => return self.control_hit(x, y),
            QuickKind::Clipboard => return self.clip_hit(x, y),
            QuickKind::Center => return self.center_hit(x, y),
            _ => {}
        }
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

    pub(super) fn row_rect(&self, idx: usize) -> Rect {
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

    /// Klick ins Schnellmenü. true = Menü bleibt offen.
    pub(super) fn quick_click(&mut self, x: f32, y: f32, now: u64) {
        let Some(kind) = self.quick_kind() else { return };
        if !self.quick_rect().contains(x as i32, y as i32) {
            self.close_overlay(now);
            return;
        }
        match kind {
            QuickKind::Control => return self.control_click(x, y, now),
            QuickKind::Clipboard => return self.clip_click(x, y, now),
            QuickKind::Center => return self.center_click(x, y, now),
            _ => {}
        }
        let Some(i) = self.quick_hit(x, y) else { return };
        let act = self.quick_rows(kind).swap_remove(i).act;
        match act {
            QAct::Back => self.open_quick(QuickKind::Control, now),
            QAct::BtSwitch => self.bt_switch(),
            QAct::Bt(mac, connected) => {
                self.control.bt_busy = Some(if connected { "Trenne …" } else { "Verbinde …" }.into());
                self.control.bt_error = None;
                self.actions.push(Action::Bt(format!("{} {mac}", if connected { "trennen" } else { "verbinden" })));
                self.overlay_damage();
            }
            QAct::Output(id) => {
                for o in &mut self.control.outputs {
                    o.1 = o.0 == id;
                }
                self.actions.push(Action::Output(id));
                self.overlay_damage();
            }
            QAct::Net(ssid, true) => {
                // Passwort eingeben geht in den Einstellungen
                self.actions.push(Action::Launch(lucent_ui::argv::join(&["/bin/lucent-settings", "netzwerk", &ssid])));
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
            QAct::App(id) => {
                let row = self.row_rect(i);
                if self.quit_button(row).contains(x as i32, y as i32) {
                    self.quit_app(&id);
                    self.overlay_damage();
                } else {
                    self.show_app(&id, now);
                    self.close_overlay(now);
                }
            }
            QAct::Tray(key) => {
                if self.quit_button(self.row_rect(i)).contains(x as i32, y as i32) {
                    self.actions.push(Action::TrayQuit(key));
                } else if let Some(i) = self.tray.iter().position(|t| t.key == key) {
                    self.tray_click(i, now);
                }
                self.close_overlay(now);
            }
            QAct::Info | QAct::Sep => {}
        }
    }

    /// Fenster der App hervorholen, auch von einer anderen Arbeitsfläche
    pub(super) fn show_app(&mut self, id: &str, now: u64) {
        let w = self.windows.iter().rev().find(|w| w.app_id == id && w.popup.is_none() && !w.closing).map(|w| (w.id, w.ws));
        if let Some((w, ws)) = w {
            self.switch_ws(ws);
            self.restore(w, now);
        }
    }

    /// Rechtsklick auf eine laufende App. false = dort steht keine
    pub(super) fn quick_context(&mut self, x: f32, y: f32, now: u64) -> bool {
        let Some(i) = self.quick_hit(x, y) else { return false };
        let c = match self.quick_rows(QuickKind::Apps).swap_remove(i).act {
            QAct::App(id) => dock::Ctx::App(id),
            QAct::Tray(key) => dock::Ctx::Tray(key),
            _ => return false,
        };
        self.open_context(c, x as i32, y as i32, now);
        true
    }

    pub(super) fn draw_quick_content(&mut self, cv: &mut Canvas, r: Rect) {
        let Overlay::Quick { kind, hover } = self.overlay else { return };
        if kind == QuickKind::Clipboard {
            return self.draw_clips(cv, r, hover);
        }
        if kind == QuickKind::Center {
            return self.draw_center(cv, r, hover);
        }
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
            let hot = hover == Some(i) && q.act != QAct::Info;
            let k = self.ease((20, i as u8), hot as u8 as f32, 140);
            if k > 0.0 {
                cv.fill_rrect(row, 9.0 * s, &Paint::Solid(self.pal.hover.mul_alpha(k)), true);
            }
            let mut tx = row.x + self.px(12.0);
            if let Some(ic) = q.icon {
                // runder Knopf wie im Kontrollzentrum: aktiv in der Akzentfarbe
                let d = self.px(28.0);
                let (cx, cy) = (tx, row.y + (h - d) / 2);
                let on = q.on || q.act == QAct::Info;
                let k = self.ease((21, i as u8), on as u8 as f32, 220);
                let bg = self.pal.fg.with_alpha(0.12).mix(self.pal.accent, k);
                cv.fill_circle(cx as f32 + d as f32 / 2.0, cy as f32 + d as f32 / 2.0, d as f32 / 2.0, bg);
                let isz = self.px(15.0);
                self.icons.draw(cv, ic, cx + (d - isz) / 2, cy + (d - isz) / 2, isz, if on { Color::WHITE } else { self.pal.text });
                tx += d + self.px(10.0);
            } else if matches!(q.act, QAct::App(_) | QAct::Tray(_)) {
                // App-Symbol
                let isz = self.px(26.0);
                let (ix, iy) = (tx, row.y + (h - isz) / 2);
                if let QAct::App(id) = &q.act {
                    let app = self.apps.iter().position(|a| a.matches(id));
                    let win = self.windows.iter().find(|w| w.app_id == *id && w.popup.is_none()).map(|w| w.id);
                    self.draw_window_icon(cv, win.unwrap_or(0), app, ix, iy, isz);
                } else if let Some(t) = self.tray.iter().find(|t| q.act == QAct::Tray(t.key.clone())) {
                    self.draw_tray_icon(cv, t, ix, iy, isz);
                }
                tx += isz + self.px(10.0);
                // „Beenden“ rechts
                let b = self.quit_button(row);
                let over = self.pointer;
                let hot_b = b.contains(over.0 as i32, over.1 as i32);
                cv.fill_rrect(b, b.h as f32 / 2.0, &Paint::Solid(if hot_b { Color::rgb(0xFF, 0x45, 0x3A) } else { self.pal.fg.with_alpha(0.12) }), true);
                if let Some(f) = self.fonts.ui() {
                    let ss = 12.0 * s;
                    let label = "Beenden";
                    let lw = f.measure(label, ss);
                    let base = b.y as f32 + b.h as f32 / 2.0 + (f.ascent(ss) + f.descent(ss)) / 2.0;
                    f.draw(cv, b.x as f32 + (b.w as f32 - lw) / 2.0, base, label, ss, if hot_b { Color::WHITE } else { self.pal.text });
                }
            } else if q.act.in_list() {
                if q.on {
                    let isz = self.px(14.0);
                    self.icons.draw(cv, Icon::Check, tx, row.y + (h - isz) / 2, isz, self.pal.accent);
                }
                tx += self.px(22.0);
            }
            let Some(f) = self.fonts.ui() else { continue };
            let size = 14.0 * s;
            let bold = matches!(q.act, QAct::Info | QAct::Back | QAct::BtSwitch);
            let font = if bold { self.fonts.bold().unwrap_or(f) } else { f };
            let maxw = (row.right() - tx - self.px(10.0) - if matches!(q.act, QAct::App(_) | QAct::Tray(_)) { self.px(84.0) } else { 0 }) as f32;
            if q.sub.is_empty() {
                let base = row.y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
                font.draw(cv, tx as f32, base, &font.ellipsize(&q.label, size, maxw), size, self.pal.text);
            } else if q.act.in_list() {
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

    /// Eine App will den Bildschirm übertragen: nachfragen. Antwort kommt als Action::Share.
    pub fn ask_share(&mut self) {
        self.share_ask = true;
        self.damage_all();
    }

    pub fn cancel_share(&mut self) {
        if std::mem::take(&mut self.share_ask) {
            self.damage_all();
        }
    }

    /// Ist eine Rückfrage offen (Bildschirmmodus oder Übertragung)?
    pub(super) fn asking(&self) -> bool {
        self.mode_confirm.is_some() || self.share_ask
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
        if !self.asking() {
            return false;
        }
        let (_, revert, keep) = self.confirm_geo();
        let choice = match (click, key) {
            (Some((x, y)), _) if keep.contains(x as i32, y as i32) => Some(true),
            (Some((x, y)), _) if revert.contains(x as i32, y as i32) => Some(false),
            // Die Übertragung nur mit der Maus erlauben: Wer gerade tippt, soll nicht versehentlich zustimmen
            (_, Some(Key::Enter)) if self.mode_confirm.is_some() => Some(true),
            (_, Some(Key::Escape)) => Some(false),
            _ => None,
        };
        if let Some(yes) = choice.filter(|_| self.mode_confirm.is_none()) {
            self.share_ask = false;
            self.actions.push(Action::Share(yes));
            self.damage_all();
        } else if let Some(keep_it) = choice {
            self.mode_confirm = None;
            self.actions.push(if keep_it { Action::ModeKeep } else { Action::ModeRevert });
            self.damage_all();
        }
        true
    }

    pub(super) fn draw_mode_confirm(&mut self, cv: &mut Canvas) {
        let (title, lines, labels) = if let Some((mode, deadline)) = self.mode_confirm.clone() {
            let left = (deadline as i64 - now_unix()).max(0);
            ("Bildschirmeinstellung behalten?", [mode.replace('@', " · ") + " Hz", format!("Sonst wird sie in {left} s zurückgestellt.")], ["Zurückstellen", "Behalten"])
        } else if self.share_ask {
            ("Bildschirm übertragen?", ["Eine App möchte deinen ganzen Bildschirm zeigen.".into(), "Auch Mitteilungen und andere Fenster sind zu sehen.".into()], ["Nein", "Übertragen"])
        } else {
            return;
        };
        let (r, revert, keep) = self.confirm_geo();
        if !r.inset(-self.px(30.0)).overlaps(&cv.clip()) {
            return;
        }
        let s = self.s;
        cv.shadow(r, 18.0 * s, 30.0 * s, 10.0 * s, self.pal.shadow);
        glass::panel(cv, r, 18.0 * s, &self.pal, true);
        let Some(f) = self.fonts.ui() else { return };
        let b = self.fonts.bold().unwrap_or(f);
        let x = (r.x + self.px(20.0)) as f32;
        let y = (r.y + self.px(36.0)) as f32;
        b.draw(cv, x, y, title, 16.0 * s, self.pal.text);
        f.draw(cv, x, y + self.px(26.0) as f32, &lines[0], 13.0 * s, self.pal.text_dim);
        f.draw(cv, x, y + self.px(46.0) as f32, &lines[1], 13.0 * s, self.pal.text_dim);
        for (rect, label, primary) in [(revert, labels[0], false), (keep, labels[1], true)] {
            let bg = if primary { self.pal.accent } else { self.pal.hover };
            cv.fill_rrect(rect, 10.0 * s, &Paint::Solid(bg), true);
            let size = 14.0 * s;
            let tw = f.measure(label, size);
            let base = rect.y as f32 + rect.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
            f.draw(cv, rect.x as f32 + (rect.w as f32 - tw) / 2.0, base, label, size, if primary { Color::WHITE } else { self.pal.text });
        }
    }
}

// ---------------------------------------------------------------------- Neuigkeiten nach Updates

/// Inhalt des Fensters „Neu in VitreOS“
#[derive(Clone)]
pub struct News {
    pub build: String,
    pub version: String,
    pub title: String,
    pub items: Vec<String>,
    /// Aus den Einstellungen noch einmal geöffnet
    pub again: bool,
}

impl News {
    /// Aus /usr/share/lucent/neuigkeiten.txt (erste Zeile Überschrift, dann „- Punkt“-Zeilen)
    pub fn parse(build: &str, version: &str, text: &str) -> Option<News> {
        let mut title = String::new();
        let mut items: Vec<String> = Vec::new();
        for l in text.lines() {
            let t = l.trim();
            if let Some(h) = t.strip_prefix("## ") {
                if !title.is_empty() {
                    break;
                }
                title = h.trim().to_string();
            } else if let Some(p) = t.strip_prefix("- ") {
                items.push(p.trim().to_string());
            } else if !t.is_empty() && !t.starts_with('#') {
                // Fortsetzungszeile eines Punkts
                if let Some(last) = items.last_mut() {
                    last.push(' ');
                    last.push_str(t);
                }
            }
        }
        (!items.is_empty()).then(|| News { build: build.into(), version: version.into(), title, items, again: false })
    }

    /// Alle Abschnitte: (Überschrift, Punkte)
    pub fn sections(text: &str) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for l in text.lines() {
            let t = l.trim();
            if let Some(h) = t.strip_prefix("## ") {
                out.push((h.trim().to_string(), Vec::new()));
            } else if let Some(p) = t.strip_prefix("- ") {
                if out.is_empty() {
                    out.push((String::new(), Vec::new()));
                }
                out.last_mut().unwrap().1.push(p.trim().to_string());
            } else if !t.is_empty() && !t.starts_with('#') {
                if let Some(last) = out.last_mut().and_then(|s| s.1.last_mut()) {
                    last.push(' ');
                    last.push_str(t);
                }
            }
        }
        out
    }

    /// Nur Punkte, die noch nicht gezeigt wurden (aus allen Abschnitten)
    pub fn parse_unseen(build: &str, version: &str, text: &str, seen: &[String]) -> Option<News> {
        let mut title = String::new();
        let mut items = Vec::new();
        for (t, its) in Self::sections(text) {
            for i in its {
                if !seen.contains(&i) {
                    if title.is_empty() {
                        title = t.clone();
                    }
                    items.push(i);
                }
            }
        }
        (!items.is_empty()).then(|| News { build: build.into(), version: version.into(), title, items, again: false })
    }
}

impl Desktop {
    pub fn show_news(&mut self, n: News) {
        let now = self.now();
        // Schließt es sich gerade noch, geht es von dort aus wieder auf
        let from = if self.news.is_some() { self.news_anim.value(now) } else { 0.0 };
        self.news_anim = Anim::new(from, 1.0, 0.0, now, self.anim_ms(420), anim::SPRING);
        self.news_leaving = false;
        self.news = Some(n);
        self.news_scroll.set(0.0);
        self.damage_all();
    }

    /// Offen und bedienbar (nicht gerade beim Verschwinden)
    pub(super) fn news_open(&self) -> bool {
        self.news.is_some() && !self.news_leaving
    }

    /// Zeilenumbruch nach Breite
    fn wrap(&self, text: &str, px: f32, max_w: f32) -> Vec<String> {
        let Some(f) = self.fonts.ui() else { return vec![text.into()] };
        let mut out = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && f.measure(&cand, px) > max_w {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = cand;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
        out
    }

    /// Zeilen des Fensters (bei Skalierung s) und Höhe
    fn news_layout(&self) -> (Vec<(String, bool)>, i32) {
        let Some(n) = &self.news else { return (Vec::new(), 0) };
        let s = self.s;
        let w = self.news_w();
        let mut lines = Vec::new();
        for it in &n.items {
            for (j, l) in self.wrap(it, 13.5 * s, (w - self.px(72.0)) as f32).into_iter().enumerate() {
                lines.push((l, j == 0));
            }
        }
        let h = self.px(128.0) + lines.len() as i32 * self.px(21.0) + self.px(70.0);
        (lines, h.min(self.h - self.px(120.0)).min(self.px(640.0)))
    }

    fn news_w(&self) -> i32 {
        self.px(500.0).min(self.w - self.px(40.0))
    }

    fn news_geo(&self) -> (Rect, Rect) {
        let (_, h) = self.news_layout();
        let w = self.news_w();
        let r = Rect::new((self.w - w) / 2, (self.h - h) / 2, w, h);
        let (bw, bh) = (self.px(140.0), self.px(38.0));
        let ok = Rect::new(r.right() - self.px(20.0) - bw, r.bottom() - self.px(20.0) - bh, bw, bh);
        (r, ok)
    }

    /// Sichtbarer Teil der Liste und wie weit sie sich schieben lässt
    fn news_view(&self) -> (Rect, f32) {
        let (r, ok) = self.news_geo();
        let top = r.y + self.px(118.0);
        let view = Rect::new(r.x, top, r.w, ok.y - self.px(12.0) - top);
        let all = self.news_layout().0.len() as i32 * self.px(21.0) + self.px(6.0);
        (view, (all - view.h).max(0) as f32)
    }

    pub(super) fn news_wheel(&mut self, dy: f32) {
        let (_, max) = self.news_view();
        let (now, smooth) = (self.now(), self.settings.bool("anim.enabled"));
        self.news_scroll.scroll(dy.signum() * self.px(50.0) as f32, max, now, smooth);
        self.damage_all();
    }

    /// Klick/Taste bei offenem Fenster. true = verbraucht. Zu geht es nur mit „Alles klar“
    /// (auch per Eingabetaste) – nicht aus Versehen durch einen Klick daneben.
    pub(super) fn news_input(&mut self, click: Option<(f32, f32)>, key: Option<Key>) -> bool {
        if !self.news_open() {
            return false;
        }
        let (_, ok) = self.news_geo();
        let close = match (click, key) {
            (Some((x, y)), _) => ok.contains(x as i32, y as i32),
            (_, Some(Key::Enter)) => true,
            (_, Some(Key::Down | Key::PageDown)) => {
                self.news_wheel(1.0);
                false
            }
            (_, Some(Key::Up | Key::PageUp)) => {
                self.news_wheel(-1.0);
                false
            }
            _ => false,
        };
        if close {
            if let Some(n) = &self.news {
                self.actions.push(Action::NewsSeen(n.build.clone()));
            }
            let (now, ms) = (self.now(), self.anim_ms(240));
            self.news_leaving = true;
            self.news_anim.go(0.0, now, ms, anim::EXIT);
            if ms == 0 {
                (self.news, self.news_leaving) = (None, false);
            }
            self.damage_all();
        }
        true
    }

    pub(super) fn draw_news(&mut self, cv: &mut Canvas) {
        let Some(n) = self.news.clone() else { return };
        let t = self.news_anim.value(self.frame_now);
        let (r, ok) = self.news_geo();
        let (view, max) = self.news_view();
        // Kommt von unten herein und blendet dabei ein
        let rise = ((1.0 - t) * self.px(46.0) as f32).round() as i32;
        let (r, ok, view) = (r.translate(0, rise), ok.translate(0, rise), view.translate(0, rise));
        let (lines, _) = self.news_layout();
        let s = self.s;
        // Hintergrund leicht abdunkeln
        cv.fill_rect(Rect::new(0, 0, self.w, self.h), Color::rgba(0, 0, 0, 0.28 * t.clamp(0.0, 1.0)));
        let around = r.inset(-self.px(56.0)).intersect(&Rect::new(0, 0, self.w, self.h));
        let before = (t < 1.0).then(|| cv.snapshot(around));
        cv.shadow(r, 20.0 * s, 40.0 * s, 14.0 * s, self.pal.shadow);
        glass::panel(cv, r, 20.0 * s, &self.pal, true);
        let Some(f) = self.fonts.ui() else { return };
        let b = self.fonts.bold().unwrap_or(f);
        let x = (r.x + self.px(28.0)) as f32;
        // Symbol: Kreis in Akzentfarbe mit Pfeil nach oben
        let ic = self.px(40.0);
        cv.fill_rrect(Rect::new(r.x + self.px(28.0), r.y + self.px(26.0), ic, ic), 12.0 * s, &Paint::Solid(self.pal.accent), true);
        let isz = self.px(22.0);
        self.icons.draw(cv, Icon::Up, r.x + self.px(28.0) + (ic - isz) / 2, r.y + self.px(26.0) + (ic - isz) / 2, isz, Color::WHITE);
        let tx = x + self.px(54.0) as f32;
        b.draw(cv, tx, (r.y + self.px(44.0)) as f32, if n.again { "Was ist neu in VitreOS?" } else { "VitreOS wurde aktualisiert" }, 18.0 * s, self.pal.text);
        // „Beta v0.5 (2026-12-17, abc1234)“ → „Beta v0.5 · Stand …“
        let ver = n.version.split(" (").next().unwrap_or(&n.version);
        let sub = if n.title.is_empty() { format!("{ver} · Build {}", n.build) } else { format!("{ver} · Stand {}", n.title) };
        let sub = f.ellipsize(&sub, 13.0 * s, (r.right() - self.px(28.0)) as f32 - tx);
        f.draw(cv, tx, (r.y + self.px(64.0)) as f32, &sub, 13.0 * s, self.pal.text_dim);
        b.draw(cv, x, (r.y + self.px(108.0)) as f32, "Was ist neu?", 14.0 * s, self.pal.text);
        let pos = self.news_scroll.pos(self.frame_now);
        let mut y = r.y + self.px(134.0) - pos.round() as i32;
        let clip = cv.clip();
        cv.set_clip(clip.intersect(&view));
        for (l, first) in lines {
            if y < view.y - self.px(21.0) || y > view.bottom() + self.px(21.0) {
                y += self.px(21.0);
                continue;
            }
            if first {
                cv.fill_circle(x + self.px(6.0) as f32, y as f32 - 4.5 * s, 3.0 * s, self.pal.accent);
            }
            f.draw(cv, x + self.px(20.0) as f32, y as f32, &l, 13.5 * s, self.pal.text);
            y += self.px(21.0);
        }
        if max > 0.0 {
            // Balken rechts: Hier geht es noch weiter
            let h = (view.h as f32 * view.h as f32 / (view.h as f32 + max)).max(24.0 * s);
            let at = view.y as f32 + (view.h as f32 - h) * (pos / max).clamp(0.0, 1.0);
            cv.fill_rrect_f((r.right() - self.px(12.0)) as f32, at, 4.0 * s, h, 2.0 * s, &Paint::Solid(self.pal.fg.with_alpha(0.28)), false);
        }
        cv.set_clip(clip);
        let hover = ok.contains(self.pointer.0 as i32, self.pointer.1 as i32);
        let bg = if hover { self.pal.accent.mix(Color::WHITE, 0.12) } else { self.pal.accent };
        cv.fill_rrect(ok, 10.0 * s, &Paint::Solid(bg), true);
        let size = 14.0 * s;
        let label = "Alles klar";
        let tw = f.measure(label, size);
        let base = ok.y as f32 + ok.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
        f.draw(cv, ok.x as f32 + (ok.w as f32 - tw) / 2.0, base, label, size, Color::WHITE);
        if let Some(b) = before {
            cv.reveal(&b, around, t * 1.5);
        }
    }
}

// ---------------------------------------------------------------------- Laufende Apps

impl Desktop {
    /// (app_id, Name, Fensterzahl, nur im Hintergrund?) – nach Name sortiert
    pub(super) fn running_apps(&self) -> Vec<(String, String, usize, bool)> {
        let mut v: Vec<(String, String, usize, bool)> = Vec::new();
        for w in self.windows.iter().filter(|w| w.popup.is_none() && !w.closing) {
            let visible = !w.minimized && w.ws == self.ws;
            match v.iter_mut().find(|e| e.0 == w.app_id) {
                Some(e) => {
                    e.2 += 1;
                    e.3 &= !visible;
                }
                None => {
                    let name = self
                        .apps
                        .iter()
                        .find(|a| a.matches(&w.app_id))
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| if w.title.is_empty() { w.app_id.clone() } else { w.title.clone() });
                    v.push((w.app_id.clone(), name, 1, !visible));
                }
            }
        }
        v.sort_by(|a, b| b.3.cmp(&a.3).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        v
    }

    fn quit_button(&self, row: Rect) -> Rect {
        let (w, h) = (self.px(76.0), self.px(26.0));
        Rect::new(row.right() - self.px(8.0) - w, row.y + (row.h - h) / 2, w, h)
    }

    /// Alle Fenster der App schließen; main.rs beendet den Prozess, falls sie bleibt
    pub(super) fn quit_app(&mut self, app_id: &str) {
        let ids: Vec<u32> = self.windows.iter().filter(|w| w.app_id == app_id && w.popup.is_none() && !w.closing).map(|w| w.id).collect();
        for &id in &ids {
            self.actions.push(Action::Close(id));
        }
        if !ids.is_empty() {
            self.actions.push(Action::QuitApp(ids));
        }
    }
}
