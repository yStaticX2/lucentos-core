//! Neuer Aufbau der Oberfläche: oben eine durchsichtige Menüleiste mit den Menüs der aktiven
//! App, unten ein Dock mit angehefteten und geöffneten Apps, Downloads und Papierkorb.
//! Die bisherige Leiste gibt es weiter: Einstellungen → Leiste → Aufbau „Klassisch“.

use super::*;

/// Nummer des Rechtsklick-Menüs einer Hintergrund-App (`Overlay::Menu`)
pub(super) const CTX: u8 = 200;

/// Worauf sich das Rechtsklick-Menü bezieht
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Ctx {
    /// App mit Symbol im Infobereich (Schlüssel)
    Tray(String),
    /// App mit Fenstern (app_id)
    App(String),
    /// App im Register (ID)
    Register(String),
}

/// Was ein Menüeintrag tut
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Do {
    Act(Action),
    /// Tastenkürzel an die aktive App: Strg + Zeichen, mit Umschalt
    Keys(char, bool),
    Tile(Tile),
    Full,
    Minimize,
    Close,
    Quit,
    Overview,
    /// Alle Fenster zur Seite oder zurück
    Desktop,
    Center,
    /// Hintergrund-App öffnen oder beenden
    CtxOpen(Ctx),
    CtxQuit(Ctx),
    /// Befehl aus dem Kontextmenü des App-Registers: starten und Register schließen
    Reg(String),
}

pub(super) struct MenuEntry {
    pub label: String,
    /// Kürzel am rechten Rand
    pub hint: String,
    pub icon: Option<Icon>,
    /// None = Trennlinie
    pub act: Option<Do>,
}

fn e(label: impl Into<String>, hint: impl Into<String>, act: Do) -> MenuEntry {
    MenuEntry { label: label.into(), hint: hint.into(), icon: None, act: Some(act) }
}

/// lucent-init hat geprüft, dass die Firmware das kann
pub(super) fn bios_ready() -> bool {
    std::path::Path::new("/run/lucent/bios").exists() || std::env::var("LUCENT_BIOS").is_ok()
}

fn sep() -> MenuEntry {
    MenuEntry { label: String::new(), hint: String::new(), icon: None, act: None }
}

fn launch(cmd: &str) -> Do {
    Do::Act(Action::Launch(cmd.into()))
}

impl Desktop {
    /// Bisheriger Aufbau: eine Leiste für alles
    pub(super) fn classic(&self) -> bool {
        self.settings.get("bar.design") == "classic"
    }

    /// Liegt die Leiste (nicht das Dock) unten?
    pub(super) fn bar_bottom(&self) -> bool {
        self.classic() && self.settings.get("bar.position") == "bottom"
    }

    pub(super) fn bar_h(&self) -> i32 {
        self.px(if self.classic() { self.settings.num("bar.height", 38.0) } else { 30.0 })
    }

    pub(super) fn dock_hides(&self) -> bool {
        !self.classic() && self.settings.bool("bar.autohide")
    }

    // ------------------------------------------------------------------ Dock

    fn dock_kinds(&self) -> Vec<BarKind> {
        // Ganz links das App-Register, abgetrennt von den Apps
        let mut v = vec![BarKind::Register, BarKind::Sep];
        let apps = self.bar_apps();
        if !apps.is_empty() {
            v.extend(apps.into_iter().map(BarKind::App));
            v.push(BarKind::Sep);
        }
        v.extend([BarKind::Downloads, BarKind::Trash]);
        v
    }

    /// Maßstab des Docks; viele Apps machen es kleiner, nie breiter als den Bildschirm
    fn dock_scale(&self, n: usize) -> f32 {
        let k = (self.settings.num("bar.height", 38.0) / 38.0).clamp(0.6, 2.0);
        let room = (self.w - 2 * self.px(16.0)) as f32 / self.s;
        k.min(room / (n as f32 * 54.0 + 10.0))
    }

    pub(super) fn dock_items(&self) -> Vec<BarItem> {
        let kinds = self.dock_kinds();
        let k = self.dock_scale(kinds.len());
        let width = |b: &BarKind| self.bpx(if *b == BarKind::Sep { 15.0 } else { 54.0 }, k);
        let (h, pad) = (self.bpx(62.0, k), self.bpx(5.0, k));
        let total: i32 = kinds.iter().map(width).sum();
        let mut y = self.h - self.px(self.settings.num("bar.margin", 8.0)) - h;
        if self.dock_hides() {
            let t = self.bar_vis.value(self.frame_now.max(self.last_input)).clamp(0.0, 1.0);
            y += ((self.h - y + self.px(24.0)) as f32 * (1.0 - t)).round() as i32;
        }
        let mut x = (self.w - total) / 2;
        kinds
            .into_iter()
            .map(|kind| {
                let w = width(&kind);
                let rect = Rect::new(x, y + pad, w, h - 2 * pad);
                x += w;
                BarItem { kind, rect }
            })
            .collect()
    }

    /// Glasfläche des Docks (leer im klassischen Aufbau und im Vollbild)
    pub(super) fn dock_rect(&self) -> Rect {
        if self.classic() || self.fullscreen().is_some() {
            return Rect::default();
        }
        let items = self.dock_items();
        let (a, b) = (items[0].rect, items[items.len() - 1].rect);
        let pad = self.bpx(5.0, self.dock_scale(items.len()));
        Rect::new(a.x - pad, a.y - pad, b.right() - a.x + 2 * pad, a.h + 2 * pad)
    }

    /// Schlüssel, an dem ein Symbol nach einer Änderung wiedererkannt wird
    pub(super) fn bar_key(&self, kind: BarKind, i: usize) -> String {
        match kind {
            BarKind::App(a) => format!("app:{}", self.apps[a].id),
            BarKind::TrayApp(t) => self.tray.get(t).map(|t| format!("tray:{}", t.key)).unwrap_or_default(),
            BarKind::Menu(m) => format!("menu:{m}:{}", self.menu_titles().get(m as usize).map_or("", String::as_str)),
            BarKind::Sep | BarKind::Space => format!("{kind:?}:{i}"),
            k => format!("{k:?}"),
        }
    }

    /// Hat sich die Anordnung geändert? Dann gleitet alles an den neuen Platz.
    pub(super) fn sync_bars(&mut self, now: u64) {
        let ms = self.anim_ms(440);
        if self.fullscreen().is_some() {
            return;
        }
        let scale = (self.w, self.px(self.settings.num("bar.height", 38.0) * 4.0));
        let ghost = |k: BarKind| match k {
            BarKind::App(a) => Ghost::App(self.apps[a].clone()),
            BarKind::Menu(m) => Ghost::Text(self.menu_titles().get(m as usize).cloned().unwrap_or_default(), m == 1, 13.5),
            _ => Ghost::None,
        };
        // Trennstriche am Dockende zählen von hinten, sonst hielte jede neue App sie für neue
        let with_edges = |items: Vec<BarItem>| {
            let (a, b) = (items.first().map_or(0, |i| i.rect.x), items.last().map_or(0, |i| i.rect.right()));
            let n = items.len();
            let mut v: Vec<slide::Item> = items.into_iter().enumerate().map(|(i, it)| slide::Item { key: self.bar_key(it.kind, if self.classic() { i } else { n - i }), rect: it.rect, ghost: ghost(it.kind) }).collect();
            v.push(slide::Item { key: "<".into(), rect: Rect::new(a, 0, 1, 1), ghost: Ghost::None });
            v.push(slide::Item { key: ">".into(), rect: Rect::new(b, 0, 1, 1), ghost: Ghost::None });
            v
        };
        if self.classic() {
            let v = with_edges(self.bar_items());
            self.slide_bar.sync(v, scale, now, ms);
            self.slide_dock = Slide::default();
        } else {
            let (m, d) = (with_edges(self.menu_items()), with_edges(self.dock_items()));
            self.slide_bar.sync(m, (self.w, self.px(100.0)), now, ms);
            self.slide_dock.sync(d, scale, now, ms);
        }
    }

    /// Was gerade verschwindet: schrumpfendes Symbol oder verblassender Text
    pub(super) fn draw_ghost(&self, cv: &mut Canvas, r: Rect, t: f32, g: &Ghost, size: i32, ink: Color) {
        match g {
            Ghost::App(a) => {
                let sz = (size as f32 * t) as i32;
                if sz > 1 {
                    apps::draw_icon(cv, self.fonts.bold(), &a.icon, &a.name, a.image.as_deref(), r.x + (r.w - sz) / 2, r.y + (r.h - sz) / 2, sz);
                }
            }
            Ghost::Text(text, bold, size) => {
                if let Some(f) = if *bold { self.fonts.bold() } else { self.fonts.ui() } {
                    let size = size * self.s;
                    f.draw(cv, (r.x + self.px(9.0)) as f32, (r.y + r.h / 2) as f32 + (f.ascent(size) + f.descent(size)) / 2.0, text, size, ink.mul_alpha(t * t));
                }
            }
            Ghost::None => {}
        }
    }

    pub(super) fn dock_damage(&mut self) {
        let d = self.dock_rect();
        if !d.is_empty() {
            let now = self.now();
            let (a, b) = (self.slide_dock.get("<", now).0, self.slide_dock.get(">", now).0);
            let d = Rect::new(d.x + a.min(0), d.y, d.w - a.min(0) + b.max(0), d.h);
            let m = self.px(40.0);
            self.damage_over(Rect::new(d.x - m, d.y - m, d.w + 2 * m, self.h - d.y + m));
        }
    }

    pub(super) fn draw_dock(&mut self, cv: &mut Canvas) {
        let now = self.frame_now;
        self.sync_bars(now);
        let rise = self.enter_rise(true);
        let dock = self.dock_rect();
        if dock.is_empty() {
            return;
        }
        // Die Glasfläche wird weich breiter und schmaler
        let (l, r) = (self.slide_dock.get("<", now).0, self.slide_dock.get(">", now).0);
        let dock = Rect::new(dock.x + l, dock.y + rise, (dock.w + r - l).max(dock.h), dock.h);
        if !dock.inset(-self.px(30.0)).overlaps(&cv.clip()) {
            return;
        }
        let items = self.dock_items();
        let k = self.dock_scale(items.len());
        let s = self.s * k;
        let radius = 20.0 * s;
        let c = self.pal.shadow.mul_alpha(0.5);
        self.shadow(cv, dock, radius, 18.0 * self.s, 6.0 * self.s, c);
        glass::panel(cv, dock, radius, &self.pal, false);
        for (r, t, g) in self.slide_dock.ghosts(now) {
            self.draw_ghost(cv, r.translate(0, rise), t, &g, self.bpx(44.0, k), self.pal.fg);
        }
        let first = self.menu_items().len();
        for (n, it) in items.iter().enumerate() {
            let (dx, grow) = self.slide_dock.get(&self.bar_key(it.kind, items.len() - n), now);
            let grow = grow * self.enter_pop(n);
            let (i, r) = (first + n, it.rect.translate(dx, rise));
            if it.kind == BarKind::Sep {
                let h = self.bpx(34.0, k);
                cv.fill_rect(Rect::new(r.x + r.w / 2, r.y + (r.h - h) / 2, self.px(1.0).max(1), h), self.pal.fg.with_alpha(0.18));
                continue;
            }
            // Symbol unter dem Zeiger wächst federnd nach oben aus dem Dock heraus
            let lift = [&self.bar_lift, &self.bar_drop].iter().filter(|l| l.0 == Some(i)).map(|l| l.1.value(self.frame_now)).fold(0.0, f32::max);
            let full = self.bpx(44.0 + 9.0 * lift, k);
            let sz = (full as f32 * grow).round() as i32;
            if sz < 2 {
                continue;
            }
            // Wächst aus der Mitte seines Platzes
            let bottom = r.y + self.bpx(47.0, k) - (full - sz) / 2;
            let (x, y) = (r.x + (r.w - sz) / 2, bottom - sz);
            match it.kind {
                BarKind::App(a) => {
                    let app = &self.apps[a];
                    apps::draw_icon(cv, self.fonts.bold(), &app.icon, &app.name, app.image.as_deref(), x, y, sz);
                    if self.windows.iter().any(|w| w.popup.is_none() && !w.closing && app.matches(&w.app_id)) {
                        cv.fill_circle((r.x + r.w / 2) as f32, (r.bottom() - self.bpx(1.5, k)) as f32, 2.0 * s, self.pal.fg.with_alpha(0.85));
                    }
                }
                BarKind::Register => self.draw_register_button(cv, x, y, sz),
                BarKind::Downloads | BarKind::Trash => {
                    // Ordner am Ende: ruhige dunkle Glaskachel mit Liniensymbol. Einfarbige Pakete
                    // haben nirgends Kacheln, dort steht das Symbol frei und so groß wie die anderen
                    let ink = lucent_ui::pack::ink();
                    if ink.is_none() {
                        let t = Rect::new(x, y, sz, sz);
                        cv.fill_rrect(t, sz as f32 * 0.233, &Paint::Solid(Color::rgba(22, 26, 40, 0.62)), true);
                        cv.stroke_rrect(t, sz as f32 * 0.233, 1.0, &Paint::Solid(Color::WHITE.with_alpha(0.14)), true);
                    }
                    let isz = if ink.is_some() { sz * 7 / 9 } else { sz * 6 / 11 };
                    let icon = if it.kind == BarKind::Trash { Icon::Trash } else { Icon::Download };
                    let col = ink.unwrap_or(if it.kind == BarKind::Trash { Color::WHITE.with_alpha(0.92) } else { Color::rgb(0x5A, 0xC8, 0xFA) });
                    self.icons.draw(cv, icon, x + (sz - isz) / 2, y + (sz - isz) / 2, isz, col);
                    if it.kind == BarKind::Trash && self.trash_full {
                        cv.fill_circle((x + sz - sz / 5) as f32, (y + sz / 5) as f32, 3.5 * s, self.pal.accent);
                    }
                }
                _ => {}
            }
        }
    }

    /// Apps kamen dazu oder gingen: Leiste und Startmenü neu lesen
    pub fn apps_changed(&mut self) {
        // Ein offenes Menü merkt sich Plätze in der Liste; beim nächsten Öffnen liest es selbst neu
        if matches!(self.overlay, Overlay::None) {
            self.apps = apps::load();
            self.bar_changed();
        }
    }

    /// Im Terminal mit `flatpak` oder in einem Launcher installiert? Dann Einträge und Symbole
    /// erzeugen lassen
    pub(super) fn check_new_apps(&mut self) {
        let home = std::env::var("HOME").unwrap_or_default();
        let flatpak = vec![format!("{home}/.local/share/flatpak/.changed"), "/data/arch/var/lib/flatpak/.changed".into()];
        let todo = [(flatpak, "/bin/lucent-box apps"), (apps::game_marks(&home), "/bin/lucent-box apps --spiele")];
        for ((marks, cmd), seen) in todo.iter().zip(&mut self.apps_seen) {
            let news = apps::app_news(marks, &format!("{}/.fertig", apps::BOX_DIR));
            // Jede Änderung nur einmal, auch wenn das Einlesen scheitert
            if news.is_some() && news != *seen {
                *seen = news;
                apps::launch(cmd);
                // Zwei Läufe zugleich kämen sich in die Quere; der Rest in einer Minute
                return;
            }
        }
    }

    /// Minütlich: Papierkorb gefüllt? Akkustand? Neue Apps und Spiele?
    pub(super) fn refresh_dock(&mut self) {
        self.check_new_apps();
        self.prepare_strip();
        let home = std::env::var("HOME").unwrap_or_default();
        let full = std::fs::read_dir(format!("{home}/.local/share/Trash/files")).is_ok_and(|mut d| d.next().is_some());
        let bat = battery("/sys/class/power_supply");
        if (full, bat) != (self.trash_full, self.battery) {
            (self.trash_full, self.battery) = (full, bat);
            self.bar_changed();
        }
    }

    // ------------------------------------------------------------------ Menüleiste

    /// App, deren Menüs oben stehen: (app_id, Name)
    fn menu_app(&self) -> Option<(String, String)> {
        let id = self.focused()?;
        let w = self.windows.iter().find(|w| w.id == id)?;
        let name = self.apps.iter().find(|a| a.matches(&w.app_id)).map(|a| a.name.clone());
        let name = name.unwrap_or_else(|| if w.title.is_empty() { w.app_id.clone() } else { w.title.clone() });
        Some((w.app_id.clone(), name.chars().take(28).collect()))
    }

    /// Überschriften: 0 ist das Logo, 1 der Name der App
    fn menu_titles(&self) -> Vec<String> {
        let mut v = vec![String::new()];
        match self.menu_app() {
            Some((id, name)) => {
                v.push(name);
                let game = apps::is_game(&id);
                v.extend(["Datei", "Bearbeiten", "Ansicht", "Fenster", "Hilfe"].iter().filter(|t| !game || matches!(**t, "Fenster" | "Hilfe")).map(|t| t.to_string()));
            }
            None => v.extend(["VitreOS", "Fenster", "Hilfe"].map(String::from)),
        }
        v
    }

    pub(super) fn menu_items(&self) -> Vec<BarItem> {
        let h = self.bar_h();
        let wide = |t: &str, bold: bool, size: f32| if bold { self.fonts.bold() } else { self.fonts.ui() }.map(|f| f.measure(t, size * self.s)).unwrap_or(t.len() as f32 * 7.0 * self.s).ceil() as i32;
        // Teile in der eingestellten Reihenfolge; None = Abstandhalter, der den freien Platz füllt
        let mut parts: Vec<(Option<BarKind>, i32)> = Vec::new();
        for m in lucent_ui::settings::menu_modules(&self.settings) {
            match m.as_str() {
                "logo" => parts.push((Some(BarKind::Logo), self.px(34.0))),
                "menus" => parts.extend(self.menu_titles().iter().enumerate().skip(1).map(|(i, t)| (Some(BarKind::Menu(i as u8)), wide(t, i == 1, 13.5) + self.px(18.0)))),
                "workspaces" => parts.push((Some(BarKind::Workspaces), self.px(78.0))),
                "search" => parts.push((Some(BarKind::Search), self.px(30.0))),
                "media" => parts.extend(self.media_width(1.0).map(|w| (Some(BarKind::Media), w))),
                "tray" => parts.extend((0..self.tray.len()).map(|i| (Some(BarKind::TrayApp(i)), self.px(28.0)))),
                "clipboard" => parts.push((Some(BarKind::Clipboard), self.px(30.0))),
                "control" => parts.push((Some(BarKind::Control), self.px(32.0))),
                "battery" => parts.extend(self.battery.map(|(p, _)| (Some(BarKind::Battery), wide(&format!("{p} %"), false, 12.5) + self.px(34.0)))),
                "clock" => parts.push((Some(BarKind::Clock), wide(&self.clock_text, true, 13.5) + self.px(20.0))),
                "power" => parts.push((Some(BarKind::Power), self.px(30.0))),
                "sep" => parts.push((Some(BarKind::Sep), self.px(13.0))),
                "flex" => parts.push((None, 0)),
                m => parts.extend(lucent_ui::settings::spacer(m).map(|w| (Some(BarKind::Space), self.px(w as f32)))),
            }
        }
        // Eine laufende Aufnahme steht immer da, am liebsten vor der Uhr
        if let Some(w) = self.record_width(1.0) {
            let i = parts.iter().position(|p| p.0 == Some(BarKind::Clock)).unwrap_or(parts.len());
            parts.insert(i, (Some(BarKind::Record), w));
        }
        let (start, end) = (self.px(8.0), self.w - self.px(6.0));
        let free = (end - start - parts.iter().map(|p| p.1).sum::<i32>()).max(0);
        let flex: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].0.is_none()).collect();
        for (n, &i) in flex.iter().enumerate() {
            parts[i].1 = free / flex.len() as i32 + i32::from((n as i32) < free % flex.len() as i32);
        }
        if let [a, b] = flex[..] {
            // Zwei davon: was dazwischen steht, kommt genau in die Mitte des Bildschirms
            let sum = |r: std::ops::Range<usize>| parts[r].iter().map(|p| p.1).sum::<i32>();
            let (left, mid) = (start + sum(0..a), sum(a + 1..b));
            let gap = ((self.w - mid) / 2 - left).clamp(0, free);
            (parts[a].1, parts[b].1) = (gap, free - gap);
        }
        let mut x = start;
        let mut out = Vec::new();
        for (kind, w) in parts {
            if let Some(kind) = kind {
                out.push(BarItem { kind, rect: Rect::new(x, 0, w, h) });
            }
            x += w;
        }
        out
    }

    /// Schrift hell oder dunkel, je nachdem was dort vom Hintergrundbild dahinter liegt
    pub(super) fn wall_ink(&self, r: Rect) -> Color {
        let w = self.wallpaper.w;
        let (mut sum, mut n) = (0.0, 0.0f32);
        for y in (r.y.max(0)..r.bottom().min(self.wallpaper.h)).step_by(6) {
            for x in (r.x.max(0)..r.right().min(w)).step_by(24) {
                let p = self.wallpaper.px[(y * w + x) as usize];
                sum += Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8).luminance();
                n += 1.0;
            }
        }
        if sum / n.max(1.0) > 0.45 { Color::rgb(0x14, 0x14, 0x18) } else { Color::WHITE }
    }

    /// Ganz durchsichtig: nur Schrift und Symbole auf dem Hintergrundbild
    pub(super) fn draw_menubar(&mut self, cv: &mut Canvas) {
        let h = self.bar_h();
        if !Rect::new(0, 0, self.w, h).overlaps(&cv.clip()) {
            return;
        }
        let now = self.frame_now;
        self.sync_bars(now);
        let rise = self.enter_rise(false);
        let base_ink = self.wall_ink(Rect::new(0, 0, self.w, h));
        let titles = self.menu_titles();
        let open = match self.overlay {
            Overlay::Menu { which, .. } if !self.ov_closing => Some(which),
            _ => None,
        };
        let cy = h / 2 + rise;
        for (r, t, g) in self.slide_bar.ghosts(now) {
            self.draw_ghost(cv, r.translate(0, rise), t, &g, self.px(18.0), base_ink);
        }
        let items = self.menu_items();
        // Die Schrift richtet sich nach dem Hintergrundbild, einfarbige Symbole ebenso
        let _ink = lucent_ui::pack::use_ink(base_ink);
        for (i, it) in items.iter().enumerate() {
            let (dx, grow) = self.slide_bar.get(&self.bar_key(it.kind, items.len() - i), now);
            let r = it.rect.translate(dx, rise);
            let ink = base_ink.mul_alpha(grow.min(1.0));
            let pressed = match it.kind {
                BarKind::Menu(m) => open == Some(m),
                BarKind::Logo => open == Some(0),
                BarKind::TrayApp(t) => open == Some(CTX) && matches!(&self.ctx, Some((Ctx::Tray(k), _, _)) if *k == self.tray[t].key),
                _ => false,
            };
            if pressed || self.bar_hover == Some(i) {
                let a = if pressed { 0.22 } else { 0.12 };
                cv.fill_rrect(Rect::new(r.x, r.y + self.px(3.0), r.w, r.h - self.px(6.0)), 7.0 * self.s, &Paint::Solid(ink.with_alpha(a)), true);
            }
            let text = |cv: &mut Canvas, t: &str, x: i32, bold: bool, size: f32| {
                if let Some(f) = if bold { self.fonts.bold() } else { self.fonts.ui() } {
                    let size = size * self.s;
                    f.draw(cv, x as f32, cy as f32 + (f.ascent(size) + f.descent(size)) / 2.0, t, size, ink);
                }
            };
            let mid = |sz: i32| (r.x + (r.w - sz) / 2, cy - sz / 2);
            match it.kind {
                BarKind::Logo => {
                    let sz = self.px(17.0);
                    self.icons.draw(cv, Icon::Logo, mid(sz).0, mid(sz).1, sz, self.pal.accent);
                }
                BarKind::Menu(m) => text(cv, &titles[m as usize], r.x + self.px(9.0), m == 1, 13.5),
                BarKind::TrayApp(t) => {
                    let sz = self.px(18.0 * grow).max(1);
                    self.draw_tray_icon(cv, &self.tray[t], mid(sz).0, mid(sz).1, sz);
                }
                BarKind::Search | BarKind::Power => {
                    let sz = self.px(15.0);
                    self.icons.draw(cv, if it.kind == BarKind::Search { Icon::Search } else { Icon::Power }, mid(sz).0, mid(sz).1, sz, ink);
                }
                BarKind::Media => self.draw_media_module(cv, r, ink, 1.0),
                BarKind::Record => self.draw_record(cv, r, ink, 1.0),
                BarKind::Sep => cv.fill_rect(Rect::new(r.x + r.w / 2, cy - self.px(7.0), self.px(1.0).max(1), self.px(14.0)), ink.mul_alpha(0.3)),
                BarKind::Workspaces => {
                    for n in 0..WORKSPACES {
                        let x = self.ws_dot_x(r, n) as f32;
                        if n == self.ws {
                            // Die Markierung gleitet von der vorherigen Arbeitsfläche herüber
                            let t = self.ws_anim.value(now).clamp(0.0, 1.05);
                            let from = self.ws_dot_x(r, self.ws_from) as f32;
                            let pw = 14.0 * self.s;
                            cv.fill_rrect_f(from + (x - from) * t - pw / 2.0, cy as f32 - 3.0 * self.s, pw, 6.0 * self.s, 3.0 * self.s, &Paint::Solid(ink), false);
                        } else {
                            let used = self.windows.iter().any(|w| w.ws == n && !w.closing);
                            cv.fill_circle(x, cy as f32, 2.7 * self.s, ink.mul_alpha(if used { 0.7 } else { 0.35 }));
                        }
                    }
                }
                BarKind::Clipboard | BarKind::Control => {
                    let sz = self.px(if it.kind == BarKind::Control { 17.0 } else { 15.0 });
                    self.icons.draw(cv, if it.kind == BarKind::Control { Icon::Control } else { Icon::Clipboard }, mid(sz).0, mid(sz).1, sz, ink);
                }
                BarKind::Battery => {
                    let Some((p, charging)) = self.battery else { continue };
                    text(cv, &format!("{p} %"), r.x + self.px(5.0), false, 12.5);
                    let b = Rect::new(r.right() - self.px(28.0), cy - self.px(5.5), self.px(21.0), self.px(11.0));
                    cv.stroke_rrect(b, 3.0 * self.s, 1.2 * self.s, &Paint::Solid(ink.with_alpha(0.7)), false);
                    cv.fill_rect(Rect::new(b.right() + 1, cy - self.px(2.0), self.px(1.5), self.px(4.0)), ink.with_alpha(0.7));
                    let inner = b.inset(self.px(2.0));
                    let col = if charging { Color::rgb(0x30, 0xD1, 0x58) } else if p <= 15 { Color::rgb(0xFF, 0x45, 0x3A) } else { ink };
                    cv.fill_rrect(Rect::new(inner.x, inner.y, (inner.w * p as i32 / 100).max(1), inner.h), 1.5 * self.s, &Paint::Solid(col), false);
                }
                BarKind::Clock => {
                    text(cv, &self.clock_text, r.x + self.px(10.0), true, 13.5);
                    if self.notes.unread > 0 {
                        cv.fill_circle((r.x + self.px(4.0)) as f32, cy as f32, 3.0 * self.s, self.pal.accent);
                    }
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------ Menüs

    pub(super) fn menu_entries(&self, which: u8) -> Vec<MenuEntry> {
        let key = |id: &str| lucent_ui::shortcuts::hint(&self.settings, id);
        let icon = |label: &str, icon, act| MenuEntry { label: label.into(), hint: String::new(), icon: Some(icon), act: Some(Do::Act(act)) };
        if which == CTX {
            let Some((c, _, _)) = &self.ctx else { return Vec::new() };
            // App im Register: Deinstallieren (nur Container-Apps) und Dateispeicherort öffnen
            if let Ctx::Register(id) = c {
                let Some(app) = self.apps.iter().find(|a| &a.id == id) else { return Vec::new() };
                let mut v = Vec::new();
                if let Some(cmd) = app.uninstall_cmd() {
                    v.push(MenuEntry { label: "Deinstallieren".into(), hint: String::new(), icon: Some(Icon::Trash), act: Some(Do::Reg(cmd)) });
                }
                if let Some(cmd) = app.open_dir_cmd() {
                    v.push(MenuEntry { label: "Dateispeicherort öffnen".into(), hint: String::new(), icon: Some(Icon::Folder), act: Some(Do::Reg(cmd)) });
                }
                return v;
            }
            let name = self.ctx_name(c);
            let quit = if name.is_empty() { "Beenden".to_string() } else { format!("{name} beenden") };
            return vec![
                MenuEntry { label: "Öffnen".into(), hint: String::new(), icon: Some(Icon::Maximize), act: Some(Do::CtxOpen(c.clone())) },
                sep(),
                MenuEntry { label: quit, hint: String::new(), icon: Some(Icon::Power), act: Some(Do::CtxQuit(c.clone())) },
            ];
        }
        if which == 0 {
            let mut v = vec![
                e("Einstellungen …", "", launch("/bin/lucent-settings")),
                e("Terminal", key("terminal"), launch("/bin/lucent-term")),
                e("Alle Fenster zeigen", key("overview"), Do::Overview),
                e("Desktop zeigen", key("desktop"), Do::Desktop),
                sep(),
                icon("Sperren", Icon::Lock, Action::Lock),
                icon("Ruhemodus", Icon::Moon, Action::Sleep),
                icon("Neu starten …", Icon::Restart, Action::Reboot),
                icon("Ausschalten …", Icon::Power, Action::PowerOff),
            ];
            if bios_ready() {
                v.insert(v.len() - 1, icon("Neustart ins BIOS …", Icon::Cpu, Action::Bios));
            }
            return v;
        }
        let app = self.menu_app();
        let title = self.menu_titles().get(which as usize).cloned().unwrap_or_default();
        let id = app.as_ref().map(|a| a.0.as_str()).unwrap_or("");
        let exec = self.apps.iter().find(|a| a.matches(id)).map(|a| a.exec.clone());
        let term = is_term(id);
        let window = app.is_some();
        match title.as_str() {
            _ if which == 1 && !window => vec![
                e("Über VitreOS", "", launch("/bin/lucent-settings about")),
                e("Einstellungen …", key("settings"), launch("/bin/lucent-settings")),
                sep(),
                e("Dateien", "", launch("/bin/lucent-files")),
                e("Apps laden …", "", launch("/bin/lucent-settings store")),
            ],
            _ if which == 1 => vec![
                e("In die Leiste verkleinern", key("down"), Do::Minimize),
                e("Alle Fenster zeigen", key("overview"), Do::Overview),
                sep(),
                e(format!("{title} beenden"), "", Do::Quit),
            ],
            "Datei" => {
                let mut v = Vec::new();
                if let Some(x) = exec {
                    v.push(e("Neues Fenster", "", Do::Act(Action::Launch(x))));
                }
                if !term && !matches!(id, "settings" | "lucent-settings" | "monitor" | "files" | "lucent-files" | "notizen" | "kalender" | "mail" | "bilder" | "store") {
                    v.extend([e("Öffnen …", "Strg+O", Do::Keys('o', false)), e("Speichern", "Strg+S", Do::Keys('s', false)), e("Drucken …", "Strg+P", Do::Keys('p', false))]);
                }
                if !v.is_empty() {
                    v.push(sep());
                }
                v.push(e("Fenster schließen", key("close"), Do::Close));
                v
            }
            "Bearbeiten" if term => vec![e("Kopieren", "Strg+Umschalt+C", Do::Keys('c', true)), e("Einfügen", "Strg+Umschalt+V", Do::Keys('v', true))],
            "Bearbeiten" => vec![
                e("Rückgängig", "Strg+Z", Do::Keys('z', false)),
                e("Wiederholen", "Strg+Umschalt+Z", Do::Keys('z', true)),
                sep(),
                e("Ausschneiden", "Strg+X", Do::Keys('x', false)),
                e("Kopieren", "Strg+C", Do::Keys('c', false)),
                e("Einfügen", "Strg+V", Do::Keys('v', false)),
                e("Alles auswählen", "Strg+A", Do::Keys('a', false)),
            ],
            "Ansicht" => vec![
                e("Größer darstellen", "Strg++", Do::Keys('+', false)),
                e("Kleiner darstellen", "Strg+-", Do::Keys('-', false)),
                e("Originalgröße", "Strg+0", Do::Keys('0', false)),
                sep(),
                e("Vollbild", key("full"), Do::Full),
            ],
            "Fenster" => {
                let mut v = Vec::new();
                if window {
                    v.extend([
                        e("Verkleinern", key("down"), Do::Minimize),
                        e("Maximieren", key("max"), Do::Tile(Tile::Max)),
                        e("Linke Hälfte", key("left"), Do::Tile(Tile::Left)),
                        e("Rechte Hälfte", key("right"), Do::Tile(Tile::Right)),
                        sep(),
                    ]);
                }
                v.push(e("Alle Fenster zeigen", key("overview"), Do::Overview));
                v
            }
            "Hilfe" => vec![e("Einstellungen durchsuchen …", "", launch("/bin/lucent-settings")), e("Mitteilungen zeigen", key("center"), Do::Center)],
            _ => Vec::new(),
        }
    }

    pub(super) fn menu_do(&mut self, act: Do, now: u64) {
        let win = self.focused();
        match act {
            Do::Act(a) => self.actions.push(a),
            Do::Reg(cmd) => {
                // Wie beim Starten aus dem Register: Symbole blenden aus, der Befehl startet
                self.close_register(now, true);
                self.actions.push(Action::Launch(cmd));
            }
            Do::Desktop => self.show_desktop(now),
            Do::Overview => self.open_overview(now),
            Do::Center => self.open_quick(QuickKind::Center, now),
            Do::CtxOpen(Ctx::Tray(key)) => {
                if let Some(i) = self.tray.iter().position(|t| t.key == key) {
                    self.tray_click(i, now);
                }
            }
            Do::CtxOpen(Ctx::App(id)) => self.show_app(&id, now),
            Do::CtxQuit(Ctx::Tray(key)) => self.actions.push(Action::TrayQuit(key)),
            Do::CtxQuit(Ctx::App(id)) => self.quit_app(&id),
            // Im Register gibt es kein Öffnen/Beenden – dort gilt nur `Do::Reg`
            Do::CtxOpen(Ctx::Register(_)) | Do::CtxQuit(Ctx::Register(_)) => {}
            Do::Full => self.toggle_full(),
            Do::Tile(t) => self.toggle_tile(t),
            Do::Minimize => {
                if let Some(id) = win {
                    self.minimize(id, now);
                }
            }
            Do::Close => self.actions.extend(win.map(Action::Close)),
            Do::Quit => {
                if let Some((id, _)) = self.menu_app() {
                    self.quit_app(&id);
                }
            }
            Do::Keys(c, shift) => {
                let (Some(id), Some(code)) = (win, (2..60).find(|&k| keymap::layout_entry(self.layout, k).is_some_and(|e| e.0 == c))) else { return };
                let mut seq = vec![(29, true)];
                if shift {
                    seq.push((42, true));
                }
                seq.extend([(code, true), (code, false)]);
                if shift {
                    seq.push((42, false));
                }
                seq.push((29, false));
                self.actions.extend(seq.into_iter().map(|(k, p)| Action::KeyToClient(id, k, p)));
            }
        }
    }

    // ------------------------------------------------------------------ Hintergrund-Apps

    pub(super) fn tray_app(&self, t: &TrayApp) -> Option<usize> {
        self.apps.iter().position(|a| a.matches(&t.id) || a.matches(&t.name) || a.name.eq_ignore_ascii_case(&t.name) || a.name.eq_ignore_ascii_case(&t.id))
    }

    /// Eigenes Bild der App, sonst ihr Symbol aus dem Startmenü
    pub(super) fn draw_tray_icon(&self, cv: &mut Canvas, t: &TrayApp, x: i32, y: i32, sz: i32) {
        let (name, icon, img) = match self.tray_app(t).map(|a| &self.apps[a]) {
            Some(a) if t.image.is_none() => (a.name.as_str(), a.icon.as_str(), a.image.as_deref()),
            _ => (t.name.as_str(), "", t.image.as_ref()),
        };
        apps::draw_icon(cv, self.fonts.bold(), icon, name, img, x, y, sz);
    }

    fn ctx_name(&self, c: &Ctx) -> String {
        match c {
            Ctx::Tray(k) => self.tray.iter().find(|t| t.key == *k).map(|t| self.tray_name(t)),
            Ctx::App(id) => self.running_apps().into_iter().find(|a| a.0 == *id).map(|a| a.1),
            Ctx::Register(id) => self.apps.iter().find(|a| &a.id == id).map(|a| a.name.clone()),
        }
        .unwrap_or_default()
    }

    /// Name wie im Startmenü, sonst so, wie die App sich selbst nennt
    pub(super) fn tray_name(&self, t: &TrayApp) -> String {
        self.tray_app(t).map(|a| self.apps[a].name.clone()).unwrap_or_else(|| t.name.clone())
    }

    /// Für die Vorschau: Menü der zweiten Hintergrund-App, Zeiger auf „Beenden“
    pub fn preview_context(&mut self, classic: bool) {
        if classic {
            self.settings.set("bar.design", "classic");
            self.open_quick(QuickKind::Apps, 0);
            let r = self.row_rect(2);
            self.quick_context((r.x + 90) as f32, (r.y + r.h / 2) as f32, 0);
        } else if let Some(i) = self.menu_items().into_iter().find(|i| i.kind == BarKind::TrayApp(1)) {
            self.open_context(Ctx::Tray(self.tray[1].key.clone()), i.rect.x, i.rect.bottom() + self.px(4.0), 0);
        }
        self.overlay = Overlay::Menu { which: CTX, hover: Some(2) };
    }

    /// Rechtsklick-Menü an dieser Stelle öffnen
    pub(super) fn open_context(&mut self, c: Ctx, x: i32, y: i32, now: u64) {
        // Das bisherige Menü liegt vielleicht woanders
        self.overlay_damage();
        self.ctx = Some((c, x, y));
        self.overlay = Overlay::Menu { which: CTX, hover: None };
        // Neues Menü, also von vorn – auch wenn gerade noch ein anderes zugeht
        self.ov_closing = false;
        self.start_overlay(now);
        self.bar_changed();
    }

    /// Liste vom Dateidienst (`lucent-files --dienst`), der die Symbole der Apps einsammelt
    pub fn set_tray(&mut self, tray: Vec<TrayApp>) {
        self.bar_changed();
        self.tray = tray;
        self.bar_hover = None;
        self.bar_changed();
    }

    /// Fenster der App zeigen; hat sie keins mehr, die App bitten bzw. erneut starten
    pub(super) fn tray_click(&mut self, i: usize, now: u64) {
        let Some(t) = self.tray.get(i) else { return };
        let app = self.tray_app(t).map(|a| self.apps[a].clone());
        let key = t.key.clone();
        if let Some(a) = app {
            if !self.raise_app(&a, now) {
                self.actions.push(Action::Launch(a.exec));
            }
        } else {
            self.actions.push(Action::Tray(key));
        }
    }

    /// Vorderstes Fenster der App hervorholen. false = sie hat keins
    pub(super) fn raise_app(&mut self, app: &App, now: u64) -> bool {
        let found = self.windows.iter().rev().filter(|w| w.popup.is_none() && !w.closing && app.matches(&w.app_id)).max_by_key(|w| w.ws == self.ws).map(|w| (w.id, w.ws));
        if let Some((id, ws)) = found {
            self.switch_ws(ws);
            self.restore(id, now);
        }
        found.is_some()
    }
}

/// App mit Symbol im Infobereich, oft ohne Fenster (Steam, Discord)
pub struct TrayApp {
    pub key: String,
    pub id: String,
    pub name: String,
    pub image: Option<Image>,
}

pub(super) fn is_term(app_id: &str) -> bool {
    matches!(app_id, "terminal" | "lucent-term" | "foot" | "Alacritty" | "kitty" | "org.gnome.Console" | "org.kde.konsole")
}

/// Akku des Rechners: (Prozent, lädt). Akkus von Maus oder Controller zählen nicht.
fn battery(dir: &str) -> Option<(u8, bool)> {
    for d in std::fs::read_dir(dir).ok()?.flatten() {
        let read = |f: &str| std::fs::read_to_string(d.path().join(f)).unwrap_or_default().trim().to_string();
        if read("type") == "Battery" && read("scope") != "Device" {
            if let Ok(p) = read("capacity").parse::<u8>() {
                return Some((p.min(100), read("status") == "Charging"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> Desktop {
        let mut d = Desktop::new(1920, 1080, "");
        d.settings = Settings::defaults();
        d
    }

    fn click(d: &mut Desktop, r: Rect, t: u64) {
        d.pointer_motion((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        d.button(0x110, true, t);
        d.button(0x110, false, t);
    }

    #[test]
    fn aufbau_und_platz() {
        let mut d = desk();
        let (bar, dock) = (d.bar_rect(), d.dock_rect());
        assert_eq!((bar.x, bar.y, bar.w), (0, 0, 1920));
        assert!(dock.x > 0 && dock.right() < 1920 && dock.bottom() <= 1080);
        let wa = d.work_area();
        assert!(wa.y >= bar.bottom() && wa.bottom() < dock.y);
        // Rechts außen die Uhr; am Ende des Docks Downloads und Papierkorb
        let kinds: Vec<_> = d.bar_items().iter().map(|i| i.kind).collect();
        assert_eq!(kinds[kinds.len() - 2..], [BarKind::Downloads, BarKind::Trash]);
        assert!(!kinds.contains(&BarKind::Battery), "ohne Akku keine Anzeige");
        // Ausgeblendet gehört der Platz den Fenstern
        d.settings.set("bar.autohide", "true");
        assert!(d.work_area().bottom() > dock.y);
        // Klassisch: alles wie früher in einer Leiste
        d.settings.set("bar.design", "classic");
        d.settings.set("bar.autohide", "false");
        assert!(d.dock_rect().is_empty() && !d.bar_items().iter().any(|i| i.kind == BarKind::Trash));
        // Viele Apps: nie breiter als der Bildschirm
        let mut d = Desktop::new(800, 600, "");
        d.settings = Settings::defaults();
        let a = d.apps[0].clone();
        d.apps = (0..40).map(|i| App { id: format!("a{i}"), pinned: true, ..a.clone() }).collect();
        let r = d.dock_rect();
        assert!(r.x >= 0 && r.right() <= 800, "{r:?}");
    }

    #[test]
    fn menues_der_app() {
        let mut d = desk();
        d.settings.set("anim.enabled", "false");
        let id = d.add_window("Text", "gedit", 500, 400, true, 0);
        let titles = d.menu_titles();
        assert_eq!(titles[2..], ["Datei", "Bearbeiten", "Ansicht", "Fenster", "Hilfe"]);
        let item = |d: &Desktop, k| d.bar_items().into_iter().find(|i| i.kind == k).unwrap().rect;
        let r = item(&d, BarKind::Menu(3));
        click(&mut d, r, 1);
        assert!(matches!(d.overlay, Overlay::Menu { which: 3, .. }));
        // Offenes Menü: der Zeiger wechselt zum Nachbarn
        let r = item(&d, BarKind::Menu(2));
        d.pointer_motion((r.x + 5) as f32, 10.0);
        assert!(matches!(d.overlay, Overlay::Menu { which: 2, .. }));
        // „Rückgängig“ schickt Strg+Z, in deutscher Belegung also Taste 21
        d.actions.clear();
        d.menu_do(Do::Keys('z', false), 2);
        let keys: Vec<_> = d.actions.iter().filter_map(|a| if let Action::KeyToClient(w, k, p) = a { Some((*w, *k, *p)) } else { None }).collect();
        assert_eq!(keys, [(id, 29, true), (id, 21, true), (id, 21, false), (id, 29, false)]);
    }

    #[test]
    fn rechtsklick_auf_hintergrund_apps() {
        let mut d = desk();
        d.settings.set("anim.enabled", "false");
        let app = |k: &str, n: &str| TrayApp { key: k.into(), id: n.into(), name: n.into(), image: None };
        d.set_tray(vec![app("k1", "Spielclient"), app("k2", "Plauderei")]);
        let right = |d: &mut Desktop, r: Rect, t: u64| {
            d.pointer_motion((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
            d.button(0x111, true, t);
            d.button(0x111, false, t);
        };
        // Eintrag `n` des offenen Menüs (Öffnen, Strich, Beenden)
        let entry = |d: &Desktop, n: i32| {
            let m = d.menu_rect();
            Rect::new(m.x, m.y + d.px(6.0) + [0, 0, d.px(43.0)][n as usize], m.w, d.px(34.0))
        };
        let icon = d.bar_items().into_iter().find(|i| i.kind == BarKind::TrayApp(1)).unwrap().rect;
        right(&mut d, icon, 1);
        assert!(matches!(d.overlay, Overlay::Menu { which: CTX, .. }));
        let m = d.menu_rect();
        assert!(m.y >= icon.bottom() && m.right() <= 1920 && (m.x - icon.x).abs() < 240, "{m:?}");
        assert_eq!(d.menu_entries(CTX)[2].label, "Plauderei beenden");
        assert!(!d.actions.iter().any(|a| matches!(a, Action::Tray(_))), "Rechtsklick öffnet die App nicht");
        // Der Schlüssel zählt, nicht der Platz: die andere App ist inzwischen weg
        d.set_tray(vec![app("k2", "Plauderei")]);
        let r = entry(&d, 2);
        click(&mut d, r, 2);
        assert_eq!(d.actions.iter().filter(|a| **a == Action::TrayQuit("k2".into())).count(), 1);
        // „Öffnen“ tut dasselbe wie ein Linksklick; daneben klicken schließt nur
        let icon = d.bar_items().into_iter().find(|i| i.kind == BarKind::TrayApp(0)).unwrap().rect;
        d.render(&mut Image::new(1920, 1080).canvas(), Rect::new(0, 0, 1920, 1080), 10);
        right(&mut d, icon, 11);
        let r = entry(&d, 0);
        click(&mut d, r, 12);
        assert!(d.actions.contains(&Action::Tray("k2".into())));
        // Klassische Leiste: dieselben Apps stehen in der Liste hinter dem Pfeil
        d.settings.set("bar.design", "classic");
        d.overlay = Overlay::None;
        d.actions.clear();
        d.open_quick(QuickKind::Apps, 20);
        let i = d.quick_rows(QuickKind::Apps).iter().position(|r| r.label == "Plauderei").unwrap();
        let r = d.row_rect(i);
        right(&mut d, Rect::new(r.x, r.y, 60, r.h), 21);
        assert!(matches!(d.overlay, Overlay::Menu { which: CTX, .. }));
        let r = entry(&d, 2);
        click(&mut d, r, 22);
        assert!(d.actions.contains(&Action::TrayQuit("k2".into())));
    }

    #[test]
    fn nur_der_akku_des_rechners() {
        let dir = std::env::temp_dir().join(format!("lucent-akku-{}", std::process::id()));
        let put = |n: &str, f: &[(&str, &str)]| {
            std::fs::create_dir_all(dir.join(n)).unwrap();
            f.iter().for_each(|(k, v)| std::fs::write(dir.join(n).join(k), v).unwrap());
        };
        put("ps-controller", &[("type", "Battery\n"), ("scope", "Device\n"), ("capacity", "40\n")]);
        assert_eq!(battery(dir.to_str().unwrap()), None);
        put("BAT0", &[("type", "Battery\n"), ("capacity", "92\n"), ("status", "Charging\n")]);
        assert_eq!(battery(dir.to_str().unwrap()), Some((92, true)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
