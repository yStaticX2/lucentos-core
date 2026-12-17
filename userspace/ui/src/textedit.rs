//! Einzeiliges Textfeld: Schreibmarke, Markierung, Kopieren/Ausschneiden/Einfügen.
//!
//! Der Text selbst bleibt beim Aufrufer (`String`); hier liegen nur Schreibmarke und
//! Markierungsanker (Byte-Positionen) und die Regeln für Tasten und Maus.

use crate::keymap::{Key, Mods};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub pos: usize,
    pub anchor: usize,
}

/// Was der Aufrufer nach einer Taste tun soll
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    /// Taste nicht verwendet
    Ignored,
    /// Nur Schreibmarke bewegt
    Moved,
    /// Text geändert
    Changed,
    /// In die Zwischenablage legen
    Copy(String),
    /// In die Zwischenablage legen (Text wurde schon entfernt)
    Cut(String),
    /// Zwischenablage holen und mit `insert` einfügen
    Paste,
}

impl Caret {
    pub fn at_end(text: &str) -> Caret {
        Caret { pos: text.len(), anchor: text.len() }
    }

    pub fn has_sel(&self) -> bool {
        self.pos != self.anchor
    }

    pub fn range(&self) -> (usize, usize) {
        (self.pos.min(self.anchor), self.pos.max(self.anchor))
    }

    /// Positionen auf gültige Zeichengrenzen bringen (Text kann sich geändert haben)
    pub fn fix(&mut self, text: &str) {
        let f = |mut p: usize| {
            p = p.min(text.len());
            while !text.is_char_boundary(p) {
                p -= 1;
            }
            p
        };
        self.pos = f(self.pos);
        self.anchor = f(self.anchor);
    }

    pub fn selected<'a>(&self, text: &'a str) -> &'a str {
        let (a, b) = self.range();
        &text[a.min(text.len())..b.min(text.len())]
    }

    pub fn select_all(&mut self, text: &str) {
        self.anchor = 0;
        self.pos = text.len();
    }

    fn delete_sel(&mut self, text: &mut String) -> bool {
        if !self.has_sel() {
            return false;
        }
        let (a, b) = self.range();
        text.replace_range(a..b, "");
        self.pos = a;
        self.anchor = a;
        true
    }

    /// Text an der Schreibmarke einfügen (ersetzt die Markierung). Zeilenumbrüche werden
    /// zu Leerzeichen, `max` begrenzt die Länge in Bytes.
    pub fn insert(&mut self, text: &mut String, s: &str, max: usize) {
        self.fix(text);
        self.delete_sel(text);
        let clean: String = s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
        let room = max.saturating_sub(text.len());
        let mut cut = clean.len().min(room);
        while !clean.is_char_boundary(cut) {
            cut -= 1;
        }
        text.insert_str(self.pos, &clean[..cut]);
        self.pos += cut;
        self.anchor = self.pos;
    }

    fn prev(text: &str, p: usize) -> usize {
        text[..p].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    }

    fn next(text: &str, p: usize) -> usize {
        text[p..].chars().next().map(|c| p + c.len_utf8()).unwrap_or(p)
    }

    fn word_left(text: &str, mut p: usize) -> usize {
        while p > 0 && Self::char_before(text, p).is_some_and(|c| c.is_whitespace()) {
            p = Self::prev(text, p);
        }
        while p > 0 && Self::char_before(text, p).is_some_and(|c| !c.is_whitespace()) {
            p = Self::prev(text, p);
        }
        p
    }

    fn word_right(text: &str, mut p: usize) -> usize {
        while p < text.len() && text[p..].chars().next().is_some_and(|c| c.is_whitespace()) {
            p = Self::next(text, p);
        }
        while p < text.len() && text[p..].chars().next().is_some_and(|c| !c.is_whitespace()) {
            p = Self::next(text, p);
        }
        p
    }

    fn char_before(text: &str, p: usize) -> Option<char> {
        text[..p].chars().next_back()
    }

    /// Wort unter der Position markieren (Doppelklick)
    pub fn select_word(&mut self, text: &str, at: usize) {
        let mut a = at.min(text.len());
        while !text.is_char_boundary(a) {
            a -= 1;
        }
        let mut b = a;
        while a > 0 && Self::char_before(text, a).is_some_and(|c| !c.is_whitespace()) {
            a = Self::prev(text, a);
        }
        while b < text.len() && text[b..].chars().next().is_some_and(|c| !c.is_whitespace()) {
            b = Self::next(text, b);
        }
        self.anchor = a;
        self.pos = b;
    }

    /// Taste verarbeiten. `secret`: Passwortfeld (nicht kopierbar).
    pub fn key(&mut self, text: &mut String, key: Key, mods: &Mods, max: usize, secret: bool) -> Out {
        self.fix(text);
        let shift = mods.shift;
        let ctrl = mods.ctrl && !mods.altgr;
        let mv = |c: &mut Caret, p: usize| {
            c.pos = p;
            if !shift {
                c.anchor = p;
            }
            Out::Moved
        };
        match key {
            Key::Char(ch) if ctrl => match ch.to_ascii_lowercase() {
                'a' => {
                    self.select_all(text);
                    Out::Moved
                }
                'c' if self.has_sel() && !secret => Out::Copy(self.selected(text).to_string()),
                'x' if self.has_sel() && !secret => {
                    let s = self.selected(text).to_string();
                    self.delete_sel(text);
                    Out::Cut(s)
                }
                'v' => Out::Paste,
                _ => Out::Ignored,
            },
            Key::Char(ch) if !mods.ctrl || mods.altgr => {
                let mut b = [0u8; 4];
                self.insert(text, ch.encode_utf8(&mut b), max);
                Out::Changed
            }
            Key::Insert if shift => Out::Paste,
            Key::Insert if ctrl && self.has_sel() && !secret => Out::Copy(self.selected(text).to_string()),
            Key::Backspace => {
                if !self.delete_sel(text) && self.pos > 0 {
                    let from = if ctrl { Self::word_left(text, self.pos) } else { Self::prev(text, self.pos) };
                    text.replace_range(from..self.pos, "");
                    self.pos = from;
                    self.anchor = from;
                }
                Out::Changed
            }
            Key::Delete => {
                if !self.delete_sel(text) && self.pos < text.len() {
                    let to = if ctrl { Self::word_right(text, self.pos) } else { Self::next(text, self.pos) };
                    text.replace_range(self.pos..to, "");
                }
                Out::Changed
            }
            Key::Left => {
                let p = if self.has_sel() && !shift {
                    self.range().0
                } else if ctrl {
                    Self::word_left(text, self.pos)
                } else {
                    Self::prev(text, self.pos)
                };
                mv(self, p)
            }
            Key::Right => {
                let p = if self.has_sel() && !shift {
                    self.range().1
                } else if ctrl {
                    Self::word_right(text, self.pos)
                } else {
                    Self::next(text, self.pos)
                };
                mv(self, p)
            }
            Key::Home => mv(self, 0),
            Key::End => mv(self, text.len()),
            _ => Out::Ignored,
        }
    }

    /// Byte-Position zur x-Koordinate (relativ zum Textanfang). `width(prefix)` misst.
    pub fn index_at(text: &str, x: f32, width: impl Fn(&str) -> f32) -> usize {
        let mut last = 0.0;
        for (i, c) in text.char_indices() {
            let w = width(&text[..i + c.len_utf8()]);
            if x < (last + w) / 2.0 {
                return i;
            }
            last = w;
        }
        text.len()
    }
}

/// Mausbedienung eines Textfelds: Klick setzt, Ziehen markiert, Doppelklick markiert ein
/// Wort, Dreifachklick alles.
#[derive(Default)]
pub struct MouseSel {
    dragging: bool,
    last: Option<(std::time::Instant, usize, u8)>,
}

impl MouseSel {
    pub fn press(&mut self, c: &mut Caret, text: &str, idx: usize, shift: bool) {
        let now = std::time::Instant::now();
        let clicks = match self.last {
            Some((t, i, n)) if now.duration_since(t).as_millis() < 450 && i.abs_diff(idx) <= 2 => n % 3 + 1,
            _ => 1,
        };
        self.last = Some((now, idx, clicks));
        match clicks {
            2 => c.select_word(text, idx),
            3 => c.select_all(text),
            _ => {
                c.pos = idx;
                if !shift {
                    c.anchor = idx;
                }
                self.dragging = true;
            }
        }
    }

    pub fn drag(&mut self, c: &mut Caret, idx: usize) -> bool {
        if self.dragging && c.pos != idx {
            c.pos = idx;
            return true;
        }
        false
    }

    pub fn release(&mut self) {
        self.dragging = false;
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(ctrl: bool, shift: bool) -> Mods {
        Mods { ctrl, shift, ..Default::default() }
    }

    #[test]
    fn tippen_markieren_ausschneiden() {
        let mut t = String::new();
        let mut c = Caret::default();
        for ch in "Hallo Welt".chars() {
            c.key(&mut t, Key::Char(ch), &m(false, false), 100, false);
        }
        assert_eq!(t, "Hallo Welt");
        c.key(&mut t, Key::Left, &m(true, true), 100, false);
        assert_eq!(c.selected(&t), "Welt");
        assert_eq!(c.key(&mut t, Key::Char('x'), &m(true, false), 100, false), Out::Cut("Welt".into()));
        assert_eq!(t, "Hallo ");
        c.insert(&mut t, "Ölwelt\n", 100);
        assert_eq!(t, "Hallo Ölwelt ");
        c.key(&mut t, Key::Backspace, &m(true, false), 100, false);
        assert_eq!(t, "Hallo ");
        c.key(&mut t, Key::Char('a'), &m(true, false), 100, false);
        assert_eq!(c.key(&mut t, Key::Char('c'), &m(true, false), 100, true), Out::Ignored);
        c.key(&mut t, Key::Char('z'), &m(false, false), 100, false);
        assert_eq!(t, "z");
    }

    #[test]
    fn klickposition() {
        let w = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(Caret::index_at("abcd", 0.0, w), 0);
        assert_eq!(Caret::index_at("abcd", 16.0, w), 2);
        assert_eq!(Caret::index_at("abcd", 99.0, w), 4);
    }
}
