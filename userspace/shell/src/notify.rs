//! Mitteilungen: Apps schicken ein Datagramm an $XDG_RUNTIME_DIR/lucent-notify
//! ("app\ntitel\ntext"); der Compositor zeigt es oben rechts als Glas-Karte.

use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Rect};
use lucent_ui::font::Fonts;
use lucent_ui::glass;
use lucent_ui::theme::Palette;

const SHOW_MS: u64 = 5000;
const MAX_VISIBLE: usize = 4;

pub struct Note {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Zeitpunkt, ab dem die Karte zu sehen ist (0 = wartet, z. B. hinter dem Sperrbildschirm)
    shown_at: u64,
    slide: Anim,
    slot: Anim,
    leaving: bool,
}

/// Mitteilung in der Zentrale
pub struct Old {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Unix-Zeit
    pub time: i64,
}

/// So viele bleiben in der Zentrale stehen
const KEEP: usize = 100;

#[derive(Default)]
pub struct Notes {
    pub list: Vec<Note>,
    /// Alle Mitteilungen, älteste zuerst
    pub history: Vec<Old>,
    pub unread: usize,
    next: u32,
}

pub struct Geo {
    pub w: i32,
    pub top: i32,
    pub s: f32,
}

impl Geo {
    fn card(&self) -> (i32, i32) {
        ((360.0 * self.s) as i32, (72.0 * self.s) as i32)
    }
    fn rect(&self, slot: f32, slide: f32) -> Rect {
        let (cw, ch) = self.card();
        let margin = (12.0 * self.s) as i32;
        let gap = 10.0 * self.s;
        let x = self.w - margin - cw + ((1.0 - slide) * (cw + margin) as f32) as i32;
        let y = self.top + margin + (slot * (ch as f32 + gap)) as i32;
        Rect::new(x, y, cw, ch)
    }
    /// Bereich, in dem Karten liegen können (für Damage)
    pub fn area(&self) -> Rect {
        let (cw, ch) = self.card();
        let margin = (12.0 * self.s) as i32;
        let n = MAX_VISIBLE as i32 + 1;
        Rect::new(self.w - cw - 2 * margin - (40.0 * self.s) as i32, self.top, cw + 2 * margin + (40.0 * self.s) as i32, n * (ch + (10.0 * self.s) as i32) + 2 * margin + (30.0 * self.s) as i32)
    }
}

/// Nachricht im Format "app\ntitel\ntext" zerlegen.
pub fn parse(msg: &[u8]) -> Option<(String, String, String)> {
    let text = String::from_utf8_lossy(msg);
    let mut l = text.splitn(3, '\n');
    let app = l.next()?.trim().to_string();
    let title = l.next()?.trim().to_string();
    let body = l.next().unwrap_or("").trim().to_string();
    if title.is_empty() {
        return None;
    }
    Some((app, title.chars().take(120).collect(), body.chars().take(400).collect()))
}

impl Notes {
    /// In die Zentrale aufnehmen; die Karte aus `push` bekommt dieselbe Nummer
    pub fn remember(&mut self, app: &str, title: &str, body: &str, time: i64) {
        self.next += 1;
        self.history.push(Old { id: self.next, app: app.into(), title: title.into(), body: body.into(), time });
        if self.history.len() > KEEP {
            self.history.remove(0);
        }
        self.unread = (self.unread + 1).min(KEEP);
    }

    /// Letzte Mitteilung dieser App mit diesem Titel erneuern. false = gibt es nicht
    pub fn replace(&mut self, app: &str, title: &str, body: &str, time: i64) -> bool {
        let Some(o) = self.history.iter_mut().rev().find(|o| o.app == app && o.title == title) else { return false };
        (o.body, o.time) = (body.into(), time);
        let id = o.id;
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.body = body.into();
        }
        true
    }

    pub fn push(&mut self, app: &str, title: &str, body: &str) {
        if self.history.last().is_none_or(|o| self.list.iter().any(|n| n.id == o.id)) {
            self.next += 1;
        }
        self.list.push(Note {
            id: self.next,
            app: app.into(),
            title: title.into(),
            body: body.into(),
            shown_at: 0,
            slide: Anim::fixed(0.0),
            slot: Anim::fixed(0.0),
            leaving: false,
        });
    }

    /// Wartende Karten einblenden und Plätze verteilen. `visible`: false hinter dem Sperrbildschirm.
    pub fn update(&mut self, now: u64, visible: bool, animate: bool) {
        let dur = |ms| if animate { ms } else { 0 };
        let mut slot = 0.0;
        for n in self.list.iter_mut() {
            if n.leaving {
                continue;
            }
            if n.shown_at == 0 {
                if !visible || slot >= MAX_VISIBLE as f32 {
                    slot += 1.0;
                    continue;
                }
                n.shown_at = now.max(1);
                n.slot = Anim::fixed(slot);
                n.slide.retarget(1.0, now, dur(520), anim::SPRING);
            } else if (n.slot.to - slot).abs() > 0.01 {
                n.slot.retarget(slot, now, dur(380), anim::FLUID);
            }
            if now >= n.shown_at + SHOW_MS {
                n.leaving = true;
                n.slide.retarget(0.0, now, dur(320), anim::EXIT);
                continue;
            }
            slot += 1.0;
        }
        self.list.retain(|n| !(n.leaving && !n.slide.running(now)));
    }

    pub fn animating(&self, now: u64) -> bool {
        self.list.iter().any(|n| n.slide.running(now) || n.slot.running(now))
    }

    /// Nächster Zeitpunkt, zu dem eine Karte ausgeblendet werden muss.
    pub fn next_deadline(&self) -> Option<u64> {
        self.list.iter().filter(|n| n.shown_at > 0 && !n.leaving).map(|n| n.shown_at + SHOW_MS).min()
    }

    pub fn hit(&self, geo: &Geo, x: i32, y: i32, now: u64) -> Option<u32> {
        self.list
            .iter()
            .filter(|n| n.shown_at > 0 && !n.leaving)
            .find(|n| geo.rect(n.slot.value(now), n.slide.value(now)).contains(x, y))
            .map(|n| n.id)
    }

    pub fn dismiss(&mut self, id: u32, now: u64) {
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.leaving = true;
            n.slide.retarget(0.0, now, 260, anim::EXIT);
        }
    }

    pub fn draw(&self, cv: &mut Canvas, geo: &Geo, fonts: &Fonts, pal: &Palette, now: u64, icon: &dyn Fn(&mut Canvas, &str, i32, i32, i32)) {
        let s = geo.s;
        for n in &self.list {
            if n.shown_at == 0 {
                continue;
            }
            let slide = n.slide.value(now);
            if slide <= 0.01 {
                continue;
            }
            let r = geo.rect(n.slot.value(now), slide);
            let radius = 16.0 * s;
            cv.shadow(r, radius, 18.0 * s, 6.0 * s, pal.shadow.mul_alpha(slide.min(1.0)));
            glass::panel(cv, r, radius, pal, true);
            let isz = (36.0 * s) as i32;
            let pad = (14.0 * s) as i32;
            icon(cv, &n.app, r.x + pad, r.y + (r.h - isz) / 2, isz);
            let tx = (r.x + pad + isz + (12.0 * s) as i32) as f32;
            let maxw = r.right() as f32 - tx - 14.0 * s;
            if let Some(f) = fonts.bold() {
                let t = f.ellipsize(&n.title, 14.0 * s, maxw);
                f.draw(cv, tx, r.y as f32 + 29.0 * s, &t, 14.0 * s, pal.text);
            }
            if let Some(f) = fonts.ui() {
                let b = f.ellipsize(&n.body, 13.0 * s, maxw);
                f.draw(cv, tx, r.y as f32 + 50.0 * s, &b, 13.0 * s, pal.text_dim);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nachrichten_und_ablauf() {
        assert_eq!(parse(b"terminal\nHallo\nWelt"), Some(("terminal".into(), "Hallo".into(), "Welt".into())));
        assert_eq!(parse(b"x\n\n"), None);
        let mut n = Notes::default();
        n.push("a", "eins", "");
        n.push("a", "zwei", "");
        n.update(100, false, true);
        assert!(n.next_deadline().is_none(), "hinter dem Sperrbildschirm wartet alles");
        n.update(100, true, true);
        assert_eq!(n.next_deadline(), Some(5100));
        n.update(6000, true, true);
        n.update(7000, true, true);
        assert!(n.list.is_empty());
    }
}
