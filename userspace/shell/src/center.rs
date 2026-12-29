//! Mitteilungszentrale: alle Mitteilungen seit dem Anmelden, nach App gruppiert.

use super::*;

/// Was unter dem Zeiger liegt
#[derive(Clone, Copy, PartialEq)]
enum Spot {
    ClearAll,
    Quiet,
    /// Alle Mitteilungen dieser App (Nummer ihrer neuesten)
    Group(u32),
    Card(u32),
    Remove(u32),
}

/// Gezeichnetes Element: Höhe zählt ab dem Anfang der Liste
enum Row {
    Head(String, u32),
    Card(u32),
}

impl Desktop {
    /// App zu einer Mitteilung („discord“, „com.discordapp.Discord“ oder „Discord“)
    pub(super) fn note_app(&self, app: &str) -> Option<usize> {
        self.apps.iter().position(|a| a.matches(app) || a.name.eq_ignore_ascii_case(app))
    }

    fn note_name(&self, app: &str) -> String {
        match (self.note_app(app), app) {
            (Some(a), _) => self.apps[a].name.clone(),
            (_, "system" | "network" | "update") => "System".into(),
            _ => app.to_string(),
        }
    }

    fn center_head(&self) -> i32 {
        self.px(52.0)
    }

    fn center_rows(&self) -> Vec<(Row, i32, i32)> {
        let mut groups: Vec<(String, Vec<u32>)> = Vec::new();
        for n in self.notes.history.iter().rev() {
            let name = self.note_name(&n.app);
            match groups.iter_mut().find(|g| g.0 == name) {
                Some(g) => g.1.push(n.id),
                None => groups.push((name, vec![n.id])),
            }
        }
        let (mut v, mut y) = (Vec::new(), 0);
        for (name, ids) in groups {
            v.push((Row::Head(name, ids[0]), y, self.px(34.0)));
            y += self.px(34.0);
            for id in ids {
                v.push((Row::Card(id), y, self.px(66.0)));
                y += self.px(74.0);
            }
            y += self.px(6.0);
        }
        v
    }

    fn center_content_h(&self) -> i32 {
        self.center_rows().last().map(|r| r.1 + r.2 + self.px(12.0)).unwrap_or(self.px(90.0))
    }

    pub(super) fn center_size(&self) -> (i32, i32) {
        let max = (self.h - self.px(170.0)).max(self.px(200.0));
        (self.px(380.0), (self.center_head() + self.center_content_h()).min(max))
    }

    fn center_max(&self) -> f32 {
        (self.center_content_h() - (self.center_size().1 - self.center_head())).max(0) as f32
    }

    fn center_buttons(&self, r: Rect) -> (Rect, Rect) {
        let (y, h) = (r.y + self.px(13.0), self.px(26.0));
        let clear = Rect::new(r.right() - self.px(16.0) - self.px(72.0), y, self.px(72.0), h);
        (Rect::new(clear.x - self.px(8.0) - h, y, h, h), clear)
    }

    fn center_card(&self, r: Rect, y: i32, h: i32) -> Rect {
        Rect::new(r.x + self.px(12.0), y, r.w - self.px(24.0), h)
    }

    fn center_remove(&self, c: Rect) -> Rect {
        let d = self.px(22.0);
        Rect::new(c.right() - d - self.px(8.0), c.y + self.px(8.0), d, d)
    }

    fn center_spot(&self, x: f32, y: f32) -> Option<Spot> {
        let r = self.quick_rect();
        let at = |b: Rect| b.contains(x as i32, y as i32);
        let (quiet, clear) = self.center_buttons(r);
        if at(quiet) {
            return Some(Spot::Quiet);
        }
        if at(clear) && !self.notes.history.is_empty() {
            return Some(Spot::ClearAll);
        }
        if !at(r) || y as i32 - r.y < self.center_head() {
            return None;
        }
        let off = r.y + self.center_head() - self.center_scroll.pos(self.now()) as i32;
        self.center_rows().into_iter().find_map(|(row, ry, h)| {
            let c = self.center_card(r, off + ry, h);
            match row {
                Row::Head(_, id) if at(self.center_remove(c)) => Some(Spot::Group(id)),
                Row::Card(id) if at(self.center_remove(c)) => Some(Spot::Remove(id)),
                Row::Card(id) if at(c) => Some(Spot::Card(id)),
                _ => None,
            }
        })
    }

    pub(super) fn center_opened(&mut self) {
        self.center_scroll.set(0.0);
        self.notes.unread = 0;
        self.bar_changed();
    }

    /// Nummer der Karte für das Hervorheben
    pub(super) fn center_hit(&self, x: f32, y: f32) -> Option<usize> {
        Some(match self.center_spot(x, y)? {
            Spot::ClearAll => 0,
            Spot::Quiet => 1,
            Spot::Group(i) => 2 + i as usize * 3,
            Spot::Remove(i) => 3 + i as usize * 3,
            Spot::Card(i) => 4 + i as usize * 3,
        })
    }

    pub(super) fn center_wheel(&mut self, dy: f32) {
        let (now, smooth, max) = (self.now(), self.settings.bool("anim.enabled"), self.center_max());
        self.center_scroll.scroll(dy.signum() * self.px(70.0) as f32, max, now, smooth);
        self.overlay_damage();
    }

    pub(super) fn center_click(&mut self, x: f32, y: f32, now: u64) {
        let Some(spot) = self.center_spot(x, y) else { return };
        self.overlay_damage(); // vorher: die Fläche kann kleiner werden
        match spot {
            Spot::ClearAll => self.notes.history.clear(),
            Spot::Quiet => {
                let on = !self.settings.bool("notifications.dnd");
                self.settings.set("notifications.dnd", if on { "true" } else { "false" });
                self.save_settings();
            }
            Spot::Remove(id) => self.notes.history.retain(|n| n.id != id),
            Spot::Group(id) => {
                if let Some(app) = self.notes.history.iter().find(|n| n.id == id).map(|n| self.note_name(&n.app)) {
                    let gone: Vec<u32> = self.notes.history.iter().filter(|n| self.note_name(&n.app) == app).map(|n| n.id).collect();
                    self.notes.history.retain(|n| !gone.contains(&n.id));
                }
            }
            Spot::Card(id) => {
                let note = self.notes.history.iter().find(|n| n.id == id).map(|n| (n.app.clone(), n.body.clone())).unwrap_or_default();
                self.notes.history.retain(|n| n.id != id);
                self.close_overlay(now);
                self.note_open(&note.0, &note.1, now);
            }
        }
        let max = self.center_max();
        if self.center_scroll.pos(now) > max {
            self.center_scroll.set(max);
        }
        self.overlay_damage();
    }

    /// Mitteilung angeklickt: die App dazu zeigen
    pub(super) fn note_open(&mut self, app: &str, body: &str, now: u64) {
        let film = record::folder().join(body);
        match app {
            // Fertige Aufnahme: gleich ansehen
            "bilder" if !body.contains('/') && film.is_file() => self.actions.push(Action::Launch(lucent_ui::argv::join(&["/bin/lucent-apps", "bilder", &film.to_string_lossy()]))),
            "update" => self.actions.push(Action::Launch("/bin/lucent-settings about".into())),
            _ => {
                if let Some(a) = self.note_app(app).map(|a| self.apps[a].clone()) {
                    if !self.raise_app(&a, now) && a.id.starts_with("box-") {
                        self.actions.push(Action::Launch(a.exec));
                    }
                }
            }
        }
    }

    pub(super) fn draw_center(&mut self, cv: &mut Canvas, r: Rect, hover: Option<usize>) {
        let s = self.s;
        let (Some(f), Some(bold)) = (self.fonts.ui(), self.fonts.bold()) else { return };
        let mid = |y: i32, h: i32, size: f32| y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
        let dim = self.pal.fg.with_alpha(0.62);
        bold.draw(cv, r.x as f32 + 18.0 * s, r.y as f32 + 32.0 * s, "Mitteilungen", 15.0 * s, self.pal.text);
        let (quiet, clear) = self.center_buttons(r);
        let on = self.settings.bool("notifications.dnd");
        cv.fill_circle(quiet.x as f32 + quiet.w as f32 / 2.0, quiet.y as f32 + quiet.h as f32 / 2.0, quiet.w as f32 / 2.0, if on { self.pal.accent } else { self.pal.fg.with_alpha(if hover == Some(1) { 0.22 } else { 0.12 }) });
        let isz = self.px(14.0);
        self.icons.draw(cv, Icon::Moon, quiet.x + (quiet.w - isz) / 2, quiet.y + (quiet.h - isz) / 2, isz, if on { Color::WHITE } else { self.pal.text });
        if self.notes.history.is_empty() {
            let (t, size) = (if on { "Nicht stören ist an" } else { "Keine Mitteilungen" }, 13.5 * s);
            f.draw(cv, r.x as f32 + (r.w as f32 - f.measure(t, size)) / 2.0, mid(r.y + self.center_head(), self.px(64.0), size), t, size, dim);
            return;
        }
        cv.fill_rrect(clear, clear.h as f32 / 2.0, &Paint::Solid(self.pal.fg.with_alpha(if hover == Some(0) { 0.22 } else { 0.12 })), false);
        let w = f.measure("Leeren", 12.5 * s);
        f.draw(cv, clear.x as f32 + (clear.w as f32 - w) / 2.0, mid(clear.y, clear.h, 12.5 * s), "Leeren", 12.5 * s, self.pal.text);

        let head = self.center_head();
        let view = Rect::new(r.x, r.y + head, r.w, r.h - head);
        let clip = cv.clip();
        cv.set_clip(clip.intersect(&Rect::new(view.x, view.y, view.w, view.h - self.px(4.0))));
        let off = view.y - self.center_scroll.pos(self.frame_now) as i32;
        let today = now_unix();
        for (row, ry, h) in self.center_rows() {
            let c = self.center_card(r, off + ry, h);
            if !c.overlaps(&view) {
                continue;
            }
            let x = self.center_remove(c);
            let (isz, bg, text) = (self.px(11.0), self.pal.fg.with_alpha(0.18), self.pal.text);
            let cross = move |icons: &mut IconCache, cv: &mut Canvas, hot: bool| {
                if hot {
                    cv.fill_circle(x.x as f32 + x.w as f32 / 2.0, x.y as f32 + x.h as f32 / 2.0, x.w as f32 / 2.0, bg);
                }
                icons.draw(cv, Icon::Close, x.x + (x.w - isz) / 2, x.y + (x.h - isz) / 2, isz, if hot { text } else { dim });
            };
            match row {
                Row::Head(name, id) => {
                    let isz = self.px(20.0);
                    let app = self.notes.history.iter().find(|n| n.id == id).map(|n| n.app.clone()).unwrap_or_default();
                    self.draw_note_icon(cv, &app, c.x + self.px(4.0), c.y + (h - isz) / 2, isz);
                    bold.draw(cv, (c.x + self.px(32.0)) as f32, mid(c.y, h, 13.0 * s), &bold.ellipsize(&name, 13.0 * s, (c.w - self.px(70.0)) as f32), 13.0 * s, self.pal.text);
                    cross(&mut self.icons, cv, hover == Some(2 + id as usize * 3));
                }
                Row::Card(id) => {
                    let Some(n) = self.notes.history.iter().find(|n| n.id == id) else { continue };
                    let hot = hover == Some(4 + id as usize * 3) || hover == Some(3 + id as usize * 3);
                    cv.fill_rrect(c, 12.0 * s, &Paint::Solid(self.pal.fg.with_alpha(if hot { 0.14 } else { 0.08 })), true);
                    let local = DateTime::from_unix(n.time + self.zone.offset_at(n.time) as i64);
                    let when = match today - n.time {
                        ..60 => "jetzt".to_string(),
                        60..3600 => format!("vor {} Min.", (today - n.time) / 60),
                        _ => local.time_hm(),
                    };
                    let ww = f.measure(&when, 11.5 * s);
                    let tx = (c.x + self.px(12.0)) as f32;
                    f.draw(cv, (x.x - self.px(4.0)) as f32 - ww, c.y as f32 + 23.0 * s, &when, 11.5 * s, dim);
                    bold.draw(cv, tx, c.y as f32 + 24.0 * s, &bold.ellipsize(&n.title, 13.5 * s, (x.x - self.px(12.0)) as f32 - ww - tx), 13.5 * s, self.pal.text);
                    f.draw(cv, tx, c.y as f32 + 47.0 * s, &f.ellipsize(&n.body.replace('\n', " "), 12.5 * s, c.right() as f32 - tx - 12.0 * s), 12.5 * s, dim);
                    cross(&mut self.icons, cv, hover == Some(3 + id as usize * 3));
                }
            }
        }
        cv.set_clip(clip);
    }

    /// Symbol der App, zu der eine Mitteilung gehört
    pub(super) fn draw_note_icon(&self, cv: &mut Canvas, app: &str, x: i32, y: i32, sz: i32) {
        match self.note_app(app).map(|a| &self.apps[a]) {
            Some(a) => apps::draw_icon(cv, self.fonts.bold(), &a.icon, &a.name, a.image.as_deref(), x, y, sz),
            None => apps::draw_icon(cv, self.fonts.bold(), if matches!(app, "update" | "network") { "system" } else { app }, app, None, x, y, sz),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sammeln_und_aufraeumen() {
        let mut d = Desktop::new(1280, 800, "");
        d.settings = Settings::defaults();
        d.settings.set("anim.enabled", "false");
        d.notify("terminal", "A", "eins", 1);
        d.notify("Discord", "B", "zwei", 1);
        d.notify("terminal", "C", "drei", 1);
        // „Nicht stören“: erscheint nicht, wird aber gesammelt
        d.settings.set("notifications.dnd", "true");
        let shown = d.notes.list.len();
        d.notify("Discord", "D", "vier", 1);
        assert_eq!((d.notes.list.len(), d.notes.history.len(), d.notes.unread), (shown, 4, 4));
        d.open_quick(QuickKind::Center, 2);
        assert_eq!(d.notes.unread, 0);
        let heads = d.center_rows().iter().filter(|r| matches!(r.0, Row::Head(..))).count();
        assert_eq!(heads, 2, "eine Gruppe je App");
        // Ganze Gruppe „Discord“ (oben, weil neueste) mit × entfernen
        let r = d.quick_rect();
        let x = d.center_remove(d.center_card(r, r.y + d.center_head(), d.px(34.0)));
        d.center_click((x.x + 5) as f32, (x.y + 5) as f32, 3);
        assert!(d.notes.history.iter().all(|n| n.app == "terminal"));
        assert_eq!(d.notes.history.len(), 2);
        let (_, clear) = d.center_buttons(d.quick_rect());
        d.center_click((clear.x + 5) as f32, (clear.y + 5) as f32, 4);
        assert!(d.notes.history.is_empty());
    }
}
