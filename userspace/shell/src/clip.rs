//! Verlauf der Zwischenablage: die zuletzt kopierten Texte und Bilder, nur im Arbeitsspeicher.

use super::*;
use std::sync::Arc;

const KEEP: usize = 30;
const SHOWN: usize = 7;
/// Verlauf insgesamt höchstens so groß
const MAX_BYTES: usize = 64 << 20;

pub(super) struct Clip {
    data: Arc<Vec<u8>>,
    /// Vorschaubild; None = Text
    thumb: Option<Image>,
    line: String,
}

#[derive(Default)]
pub(super) struct Clips {
    pub list: Vec<Clip>,
    top: usize,
}

impl Desktop {
    /// Etwas wurde kopiert (`thumb`: es ist ein Bild)
    pub fn clip_add(&mut self, data: Arc<Vec<u8>>, thumb: Option<Image>) {
        let line = if thumb.is_some() {
            format!("Bild · {} KB", (data.len() / 1024).max(1))
        } else {
            let t = String::from_utf8_lossy(&data[..data.len().min(2000)]).into_owned();
            let l = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if l.is_empty() {
                return;
            }
            l.chars().take(200).collect()
        };
        self.clips.list.retain(|c| c.data != data);
        self.clips.list.insert(0, Clip { data, thumb, line });
        self.clips.list.truncate(KEEP);
        while self.clips.list.len() > 1 && self.clips.list.iter().map(|c| c.data.len()).sum::<usize>() > MAX_BYTES {
            self.clips.list.pop();
        }
        if self.quick_kind() == Some(QuickKind::Clipboard) {
            self.overlay_damage();
        }
    }

    fn clip_row_h(&self) -> i32 {
        self.px(46.0)
    }

    fn clip_head(&self) -> i32 {
        self.px(48.0)
    }

    pub(super) fn clip_size(&self) -> (i32, i32) {
        let n = self.clips.list.len().clamp(1, SHOWN) as i32;
        (self.px(380.0), self.clip_head() + n * self.clip_row_h() + self.px(8.0))
    }

    pub(super) fn clip_opened(&mut self) {
        self.clips.top = 0;
    }

    fn clip_row(&self, r: Rect, i: usize) -> Rect {
        Rect::new(r.x + self.px(8.0), r.y + self.clip_head() + i as i32 * self.clip_row_h(), r.w - self.px(16.0), self.clip_row_h())
    }

    fn clip_remove_button(&self, row: Rect) -> Rect {
        let d = self.px(24.0);
        Rect::new(row.right() - d - self.px(8.0), row.y + (row.h - d) / 2, d, d)
    }

    fn clip_clear_button(&self, r: Rect) -> Rect {
        Rect::new(r.right() - self.px(16.0) - self.px(72.0), r.y + self.px(12.0), self.px(72.0), self.px(26.0))
    }

    pub(super) fn clip_hit(&self, x: f32, y: f32) -> Option<usize> {
        let r = self.quick_rect();
        (0..SHOWN.min(self.clips.list.len())).find(|&i| self.clip_row(r, i).contains(x as i32, y as i32)).map(|i| i + self.clips.top)
    }

    pub(super) fn clip_click(&mut self, x: f32, y: f32, now: u64) {
        let r = self.quick_rect();
        let at = |b: Rect| b.contains(x as i32, y as i32);
        if !self.clips.list.is_empty() && at(self.clip_clear_button(r)) {
            self.overlay_damage();
            self.clips.list.clear();
            self.clips.top = 0;
            return;
        }
        let Some(i) = self.clip_hit(x, y) else { return };
        if at(self.clip_remove_button(self.clip_row(r, i - self.clips.top))) {
            self.clip_delete(i);
        } else {
            self.clip_paste(i, now);
        }
    }

    fn clip_delete(&mut self, i: usize) {
        self.overlay_damage(); // vorher: die Fläche wird kleiner
        if i < self.clips.list.len() {
            self.clips.list.remove(i);
        }
        self.clips.top = self.clips.top.min(self.clips.list.len().saturating_sub(SHOWN));
        let n = self.clips.list.len();
        if let Overlay::Quick { hover, .. } = &mut self.overlay {
            *hover = hover.filter(|_| n > 0).map(|h| h.min(n - 1));
        }
    }

    /// Eintrag zur aktuellen Zwischenablage machen und gleich einfügen
    fn clip_paste(&mut self, i: usize, now: u64) {
        if i >= self.clips.list.len() {
            return;
        }
        let c = self.clips.list.remove(i);
        self.actions.push(Action::Clip(c.data.clone(), c.thumb.is_some(), true));
        self.clips.list.insert(0, c);
        self.close_overlay(now);
        if let Some(id) = self.focused() {
            const CTRL: u16 = 29;
            const SHIFT: u16 = 42;
            const V: u16 = 47;
            let term = self.windows.iter().any(|w| w.id == id && (w.app_id == "terminal" || w.app_id == "foot"));
            let mods: &[u16] = if term { &[CTRL, SHIFT] } else { &[CTRL] };
            let mut seq: Vec<(u16, bool)> = mods.iter().map(|&m| (m, true)).collect();
            seq.extend([(V, true), (V, false)]);
            seq.extend(mods.iter().rev().map(|&m| (m, false)));
            for (k, p) in seq {
                self.actions.push(Action::KeyToClient(id, k, p));
            }
        }
    }

    pub(super) fn clip_key(&mut self, key: Key, now: u64) {
        let n = self.clips.list.len();
        let Overlay::Quick { hover, .. } = self.overlay else { return };
        let cur = hover.unwrap_or(self.clips.top);
        match key {
            Key::Enter => return self.clip_paste(cur, now),
            Key::Delete | Key::Backspace if n > 0 => return self.clip_delete(cur),
            Key::Up | Key::Down if n > 0 => {
                let i = if key == Key::Up { cur.saturating_sub(1) } else { (cur + 1).min(n - 1) };
                self.clip_show(i);
            }
            _ => {}
        }
    }

    /// Auswahl setzen und in Sicht rollen
    fn clip_show(&mut self, i: usize) {
        if let Overlay::Quick { hover, .. } = &mut self.overlay {
            *hover = Some(i);
        }
        self.clips.top = self.clips.top.clamp((i + 1).saturating_sub(SHOWN), i);
        self.overlay_damage();
    }

    pub(super) fn clip_wheel(&mut self, down: bool) {
        let max = self.clips.list.len().saturating_sub(SHOWN);
        self.clips.top = if down { (self.clips.top + 1).min(max) } else { self.clips.top.saturating_sub(1) };
        let (x, y) = self.pointer;
        let h = self.clip_hit(x, y);
        if let Overlay::Quick { hover, .. } = &mut self.overlay {
            *hover = h;
        }
        self.overlay_damage();
    }

    pub(super) fn draw_clips(&mut self, cv: &mut Canvas, r: Rect, hover: Option<usize>) {
        let s = self.s;
        if let Some(f) = self.fonts.bold() {
            f.draw(cv, r.x as f32 + 20.0 * s, r.y as f32 + 30.0 * s, "Zwischenablage", 14.0 * s, self.pal.text);
        }
        let (px, py) = self.pointer;
        let Some(f) = self.fonts.ui() else { return };
        let row_h = self.clip_row_h();
        let center = |y: i32, h: i32, size: f32| y as f32 + h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0;
        if self.clips.list.is_empty() {
            let row = self.clip_row(r, 0);
            f.draw(cv, r.x as f32 + 20.0 * s, center(row.y, row_h, 13.0 * s), "Noch nichts kopiert", 13.0 * s, self.pal.fg.with_alpha(0.68));
            return;
        }
        let b = self.clip_clear_button(r);
        let hot = b.contains(px as i32, py as i32);
        cv.fill_rrect(b, b.h as f32 / 2.0, &Paint::Solid(self.pal.fg.with_alpha(if hot { 0.22 } else { 0.12 })), false);
        let w = f.measure("Leeren", 12.5 * s);
        f.draw(cv, b.x as f32 + (b.w as f32 - w) / 2.0, center(b.y, b.h, 12.5 * s), "Leeren", 12.5 * s, self.pal.text);

        let sel = hover.unwrap_or(self.clips.top);
        for i in 0..SHOWN.min(self.clips.list.len()) {
            let idx = self.clips.top + i;
            let Some(c) = self.clips.list.get(idx) else { break };
            let row = self.clip_row(r, i);
            if idx == sel {
                cv.fill_rrect(row.inset(self.px(1.0)), 12.0 * s, &Paint::Solid(self.pal.fg.with_alpha(0.12)), true);
            }
            let mut tx = row.x + self.px(12.0);
            match &c.thumb {
                Some(t) => {
                    let (tw, th) = (self.px(54.0), self.px(34.0));
                    let a = Rect::new(tx, row.y + (row.h - th) / 2, tw, th);
                    let shape = RRect::new(a.x as f32, a.y as f32, tw as f32, th as f32, 6.0 * s, true);
                    blit_rounded(cv, &lucent_ui::wallpaper::cover(t, tw, th), a, &shape, 6.0 * s, true, false);
                    tx += tw + self.px(10.0);
                }
                None => {
                    let isz = self.px(16.0);
                    self.icons.draw(cv, Icon::Doc, tx, row.y + (row.h - isz) / 2, isz, self.pal.fg.with_alpha(0.6));
                    tx += isz + self.px(10.0);
                }
            }
            let x = self.clip_remove_button(row);
            let t = f.ellipsize(&c.line, 13.5 * s, (x.x - self.px(8.0) - tx) as f32);
            f.draw(cv, tx as f32, center(row.y, row.h, 13.5 * s), &t, 13.5 * s, self.pal.text);
            if idx == sel {
                let hot = x.contains(px as i32, py as i32);
                if hot {
                    cv.fill_circle(x.x as f32 + x.w as f32 / 2.0, x.y as f32 + x.h as f32 / 2.0, x.w as f32 / 2.0, self.pal.fg.with_alpha(0.16));
                }
                let isz = self.px(13.0);
                self.icons.draw(cv, Icon::Close, x.x + (x.w - isz) / 2, x.y + (x.h - isz) / 2, isz, self.pal.fg.with_alpha(if hot { 1.0 } else { 0.6 }));
            }
        }
    }

    /// Für die Vorschau
    pub fn preview_clips(&mut self) {
        for t in ["sudo pacman -Syu", "Besprechung am Montag um 14 Uhr,\nbitte Unterlagen mitbringen und vorher kurz Bescheid geben", "https://github.com"] {
            self.clip_add(Arc::new(t.as_bytes().to_vec()), None);
        }
        self.clip_add(Arc::new(vec![0; 240_000]), Some(lucent_ui::wallpaper::builtin("lagune", 160, 100)));
        self.clip_add(Arc::new(b"Hallo Welt".to_vec()), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(d: &mut Desktop, t: &str) {
        d.clip_add(Arc::new(t.as_bytes().to_vec()), None);
    }

    #[test]
    fn verlauf() {
        let mut d = Desktop::new(1280, 800, "");
        add(&mut d, "  \n ");
        assert!(d.clips.list.is_empty(), "Leerzeichen zählen nicht");
        for i in 0..40 {
            add(&mut d, &format!("Text {i}"));
        }
        assert_eq!(d.clips.list.len(), KEEP);
        add(&mut d, "Text 20");
        assert_eq!((d.clips.list.len(), d.clips.list[0].line.as_str()), (KEEP, "Text 20"));
        // Sehr große Bilder verdrängen alte Einträge statt den Speicher zu füllen
        d.clip_add(Arc::new(vec![1; MAX_BYTES]), None);
        assert_eq!(d.clips.list.len(), 1);
    }

    #[test]
    fn auswahl_fuegt_ein() {
        let mut d = Desktop::new(1280, 800, "");
        d.settings.set("input.mac", "false");
        let id = d.add_window("T", "terminal", 600, 400, true, 0);
        for i in 0..10 {
            add(&mut d, &format!("{i}"));
        }
        // Super+V öffnet; Pfeiltasten wählen, Eingabe fügt ein
        d.key(125, true, 1);
        d.key(47, true, 1);
        d.key(47, false, 1);
        d.key(125, false, 1);
        assert_eq!(d.quick_kind(), Some(QuickKind::Clipboard));
        for _ in 0..8 {
            d.key(108, true, 2);
        }
        assert_eq!(d.clips.top, 2);
        d.actions.clear();
        d.key(28, true, 3);
        assert_eq!(d.actions[0], Action::Clip(Arc::new(b"1".to_vec()), false, true));
        // Im Terminal: Strg+Umschalt+V, alles wieder losgelassen
        let keys: Vec<_> = d.actions[1..].iter().filter_map(|a| if let Action::KeyToClient(w, k, p) = a { Some((*w, *k, *p)) } else { None }).collect();
        assert_eq!(keys, [(id, 29, true), (id, 42, true), (id, 47, true), (id, 47, false), (id, 42, false), (id, 29, false)]);
        assert_eq!(d.clips.list[0].line, "1");
    }

    #[test]
    fn mac_belegung() {
        // ⌘V bleibt Einfügen, ⌘⇧V öffnet den Verlauf
        let mut d = Desktop::new(1280, 800, "");
        d.settings.set("input.mac", "true");
        d.add_window("T", "firefox", 600, 400, true, 0);
        d.key(125, true, 1);
        d.key(47, true, 1);
        d.key(47, false, 1);
        assert_eq!(d.quick_kind(), None);
        d.key(42, true, 1);
        d.key(47, true, 1);
        assert_eq!(d.quick_kind(), Some(QuickKind::Clipboard));
    }
}
