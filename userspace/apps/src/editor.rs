//! Mehrzeiliger Texteditor: Umbruch, Markieren, Rückgängig, Suchen. Grundlage für Notizen und
//! den Texteditor.

use crate::kit::{rect, Ui, F};
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::keymap::Key;
use lucent_ui::textedit::{Caret, MouseSel, Out};
use lucent_ui::time::ticks;

/// Größte Länge in Bytes
pub const MAX: usize = 16 << 20;
const UNDO: usize = 300;
const UNDO_BYTES: usize = 48 << 20;

/// Sichtbare Zeile: Bytes von..bis, und ob dort ein Absatz beginnt
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    from: usize,
    to: usize,
    first: bool,
    /// Absatz ist eine Überschrift (fett)
    head: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Type,
    Erase,
    Other,
}

pub struct Editor {
    pub text: String,
    pub caret: Caret,
    mouse: MouseSel,
    lines: Vec<Line>,
    /// Umbruch gilt für (Breite, Schriftgröße, Skalierung); None = neu rechnen
    laid: Option<(f32, f32, f32)>,
    goal: Option<f32>,
    undo: Vec<(String, Caret)>,
    redo: Vec<(String, Caret)>,
    last: Option<(Step, u64)>,
    pub size: f32,
    pub mono: bool,
    /// Markdown: Überschriften, Listen und Zitate hervorheben
    pub markdown: bool,
    pub numbers: bool,
    area: Rect,
    scroll: f32,
    reveal: bool,
    id: u32,
    /// Suchbegriff (klein geschrieben), Treffer werden hinterlegt
    pub find: String,
}

impl Editor {
    /// `id`: Nummer für Klicks und Rollbereich
    pub fn new(id: u32) -> Editor {
        Editor {
            text: String::new(),
            caret: Caret::default(),
            mouse: MouseSel::default(),
            lines: Vec::new(),
            laid: None,
            goal: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            size: 14.0,
            mono: false,
            markdown: false,
            numbers: false,
            area: Rect::default(),
            scroll: 0.0,
            reveal: false,
            id,
            find: String::new(),
        }
    }

    pub fn set(&mut self, text: String) {
        self.text = text;
        self.caret = Caret::default();
        (self.undo, self.redo, self.last) = (Vec::new(), Vec::new(), None);
        self.relayout();
        self.reveal = true;
    }

    pub fn relayout(&mut self) {
        self.laid = None;
    }

    fn line_h(&self) -> f32 {
        (self.size * 1.5).round()
    }

    fn font(&self, head: bool) -> F {
        if self.mono {
            F::Mono
        } else if head {
            F::Bold
        } else {
            F::Ui
        }
    }

    fn gutter(&self, ui: &Ui) -> f32 {
        if !self.numbers {
            return 0.0;
        }
        let n = self.lines.iter().filter(|l| l.first).count().max(99);
        ui.width(F::Mono, &n.to_string(), 11.0) + 18.0
    }

    /// Breite bis zu einer Stelle in einer Zeile; Tabulatoren sind vier Leerzeichen breit
    fn span(&self, ui: &Ui, s: &str, head: bool) -> f32 {
        s.split('\t').map(|p| ui.width(self.font(head), p, self.size)).sum::<f32>() + s.matches('\t').count() as f32 * self.tab(ui)
    }

    fn tab(&self, ui: &Ui) -> f32 {
        ui.width(self.font(false), "    ", self.size)
    }

    fn layout(&mut self, ui: &Ui, width: f32) {
        let key = (width, self.size, ui.k);
        if self.laid == Some(key) {
            return;
        }
        self.laid = Some(key);
        self.lines.clear();
        let tab = self.tab(ui);
        let mut start = 0;
        for para in self.text.split('\n') {
            let head = self.markdown && para.starts_with('#') && para.trim_start_matches('#').starts_with(' ');
            let font = ui.font(self.font(head));
            let wide = |c: char| match (c, font) {
                ('\t', _) => tab,
                (_, Some(f)) => f.advance(f.glyph_index(c), self.size * ui.k) / ui.k,
                _ => self.size * 0.55,
            };
            let (mut from, mut x, mut space) = (0, 0.0, None);
            let mut first = true;
            let mut since = 0.0; // Breite seit dem letzten Leerzeichen
            for (i, c) in para.char_indices() {
                let w = wide(c);
                if x + w > width && i > from && !c.is_whitespace() {
                    let (cut, rest) = match space {
                        Some(s) if s > from => (s, since),
                        _ => (i, 0.0),
                    };
                    self.lines.push(Line { from: start + from, to: start + cut, first, head });
                    first = false;
                    (from, x, space) = (cut, rest, None);
                }
                x += w;
                since += w;
                if c.is_whitespace() || c == '-' {
                    space = Some(i + c.len_utf8());
                    since = 0.0;
                }
            }
            self.lines.push(Line { from: start + from, to: start + para.len(), first, head });
            start += para.len() + 1;
        }
    }

    /// Zeile der Stelle `p`
    fn line_of(&self, p: usize) -> usize {
        self.lines.partition_point(|l| l.from <= p).saturating_sub(1)
    }

    fn x_of(&self, ui: &Ui, p: usize) -> f32 {
        let l = self.lines[self.line_of(p)];
        self.span(ui, &self.text[l.from..p.min(l.to)], l.head)
    }

    fn at_x(&self, ui: &Ui, line: usize, x: f32) -> usize {
        let Some(l) = self.lines.get(line) else { return self.text.len() };
        let s = &self.text[l.from..l.to];
        let i = Caret::index_at(s, x, |t| self.span(ui, t, l.head));
        // Ende einer umbrochenen Zeile gehört schon zur nächsten: davor bleiben
        let end = l.from + i == l.to && i > 0 && self.lines.get(line + 1).is_some_and(|n| !n.first);
        l.from + if end { s.char_indices().next_back().map(|c| c.0).unwrap_or(0) } else { i }
    }

    pub fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas, r: Rect, focus: bool, hint: &str) {
        self.caret.fix(&self.text);
        let pad = 16.0;
        let gut = self.gutter(ui);
        self.layout(ui, r.w as f32 - 2.0 * pad - gut);
        self.area = rect(r.x as f32 + pad + gut, r.y as f32, r.w as f32 - 2.0 * pad - gut, r.h as f32);
        let lh = self.line_h();
        let content = self.lines.len() as f32 * lh + 24.0;
        let mut pos = ui.scroller(self.id, r, content);
        if std::mem::take(&mut self.reveal) {
            let y = self.line_of(self.caret.pos) as f32 * lh + 10.0;
            let want = pos.clamp((y + lh + 10.0 - r.h as f32).max(0.0), (y - 10.0).max(0.0).max((y + lh + 10.0 - r.h as f32).max(0.0)));
            if want != pos {
                ui.scrolls.entry(self.id).or_default().set(want);
                pos = want;
            }
        }
        self.scroll = pos;
        let old = cv.clip();
        cv.set_clip(old.intersect(&ui.px(r)));
        let pal = ui.pal.clone();
        let (sa, sb) = self.caret.range();
        let x0 = self.area.x as f32;
        let top = r.y as f32 + 10.0 - pos;
        let first = (((r.y as f32 - top) / lh).floor().max(0.0)) as usize;
        let mut number = self.lines[..first.min(self.lines.len())].iter().filter(|l| l.first).count();
        for (i, l) in self.lines.iter().enumerate().skip(first) {
            let y = top + i as f32 * lh;
            if y > r.bottom() as f32 {
                break;
            }
            let s = &self.text[l.from..l.to];
            if l.first {
                number += 1;
                if self.numbers {
                    ui.label(cv, F::Mono, rect(r.x as f32 + 4.0, y, gut - 2.0, lh), &number.to_string(), 11.0, pal.text_dim.mul_alpha(0.7), 2);
                }
            }
            if sa < sb && sa <= l.to && sb > l.from {
                let a = self.span(ui, &s[..sa.max(l.from) - l.from], l.head);
                let mut b = self.span(ui, &s[..sb.min(l.to) - l.from], l.head);
                if sb > l.to {
                    b += 5.0; // Zeilenumbruch ist mit markiert
                }
                ui.fill(cv, rect(x0 + a, y, b - a, lh), pal.accent.with_alpha(if focus { 0.40 } else { 0.22 }));
            }
            if !self.find.is_empty() {
                for m in matches(s, &self.find) {
                    let (a, b) = (self.span(ui, &s[..m.0], l.head), self.span(ui, &s[..m.1], l.head));
                    ui.round(cv, rect(x0 + a - 1.0, y + 2.0, b - a + 2.0, lh - 4.0), 3.0, Color::rgb(0xFF, 0xD6, 0x0A).with_alpha(0.35));
                }
            }
            let base = y + lh / 2.0 + self.size * 0.36;
            let trimmed = s.trim_start();
            let mut col = pal.text;
            let mut mark = 0;
            if self.markdown && l.first {
                if l.head {
                    col = pal.accent.mix(pal.fg, 0.25);
                } else if trimmed.starts_with('>') {
                    col = pal.text_dim;
                } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
                    mark = s.len() - trimmed.len() + 1;
                }
            }
            let mut x = x0;
            for (n, part) in [&s[..mark], &s[mark..]].into_iter().enumerate() {
                for (j, p) in part.split('\t').enumerate() {
                    if j > 0 {
                        x += self.tab(ui);
                    }
                    ui.text(cv, self.font(l.head), x, base, p, self.size, if n == 0 { pal.accent } else { col });
                    x += ui.width(self.font(l.head), p, self.size);
                }
            }
        }
        if self.text.is_empty() {
            ui.text(cv, self.font(false), x0, top + lh / 2.0 + self.size * 0.36, hint, self.size, pal.text_dim);
        }
        if focus {
            let n = self.line_of(self.caret.pos);
            let x = x0 + self.x_of(ui, self.caret.pos);
            ui.round(cv, rect(x, top + n as f32 * lh + 2.0, 2.0, lh - 4.0), 1.0, pal.accent);
        }
        cv.set_clip(old);
        ui.scrollbar(cv, r, pos, content);
        ui.hit(r, self.id);
    }

    fn index(&self, ui: &Ui) -> usize {
        let y = ui.pointer.1 - self.area.y as f32 - 10.0 + self.scroll;
        let n = (y / self.line_h()).floor().max(0.0) as usize;
        if n >= self.lines.len() {
            return self.text.len();
        }
        self.at_x(ui, n, ui.pointer.0 - self.area.x as f32)
    }

    pub fn press(&mut self, ui: &Ui) {
        let i = self.index(ui);
        self.goal = None;
        self.last = None;
        self.mouse.press(&mut self.caret, &self.text, i, ui.mods.shift);
    }

    pub fn drag(&mut self, ui: &mut Ui) {
        if self.mouse.dragging() {
            let i = self.index(ui);
            if self.mouse.drag(&mut self.caret, i) {
                self.reveal = true;
                ui.dirty = true;
            }
        }
    }

    pub fn release(&mut self) {
        self.mouse.release();
    }

    /// Stand vor einer Änderung merken; schnelles Tippen gilt als eine Änderung
    fn remember(&mut self, step: Step) {
        let now = ticks();
        let same = step != Step::Other && self.last.is_some_and(|(s, t)| s == step && now < t + 900);
        self.last = Some((step, now));
        self.redo.clear();
        if same && !self.undo.is_empty() {
            return;
        }
        self.undo.push((self.text.clone(), self.caret));
        while self.undo.len() > UNDO || self.undo.len() > 2 && self.undo.iter().map(|u| u.0.len()).sum::<usize>() > UNDO_BYTES {
            self.undo.remove(0);
        }
    }

    pub fn insert(&mut self, s: &str) {
        self.caret.fix(&self.text);
        let (a, b) = self.caret.range();
        let s: String = s.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        if self.text.len() - (b - a) + s.len() > MAX {
            return;
        }
        self.remember(if s.chars().count() == 1 && !s.starts_with(char::is_whitespace) && a == b { Step::Type } else { Step::Other });
        self.text.replace_range(a..b, &s);
        self.caret = Caret { pos: a + s.len(), anchor: a + s.len() };
        self.touched();
    }

    fn touched(&mut self) {
        self.relayout();
        self.goal = None;
        self.reveal = true;
    }

    fn step_back(&mut self, forward: bool) -> bool {
        let (from, to) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some((t, c)) = from.pop() else { return false };
        to.push((std::mem::replace(&mut self.text, t), self.caret));
        self.caret = c;
        self.last = None;
        self.touched();
        true
    }

    /// Taste; true = Text geändert
    pub fn key(&mut self, ui: &mut Ui, key: Key) -> bool {
        ui.dirty = true;
        self.caret.fix(&self.text);
        if self.laid.is_none() {
            let w = self.area.w as f32;
            self.layout(ui, w.max(50.0));
        }
        let (ctrl, shift) = (ui.mods.ctrl && !ui.mods.altgr, ui.mods.shift);
        let go = |e: &mut Editor, p: usize| {
            e.caret.pos = p;
            if !shift {
                e.caret.anchor = p;
            }
            e.reveal = true;
            e.last = None;
        };
        match key {
            Key::Char('z' | 'Z') if ctrl => return self.step_back(shift),
            Key::Char('y' | 'Y') if ctrl => return self.step_back(true),
            Key::Enter => {
                // Einrückung und Aufzählung weiterführen
                let at = self.caret.range().0;
                let start = self.text[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
                let line = &self.text[start..at];
                let indent: String = line.chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
                let rest = &line[indent.len()..];
                let bullet = if self.markdown && (rest.starts_with("- ") || rest.starts_with("* ")) { &rest[..2] } else { "" };
                if !bullet.is_empty() && rest.len() == 2 {
                    // Leerer Punkt: Aufzählung beenden
                    self.caret = Caret { pos: at, anchor: start };
                    self.insert("");
                    return true;
                }
                let s = format!("\n{indent}{bullet}");
                self.insert(&s);
                return true;
            }
            Key::Tab if !ctrl => {
                self.insert(if self.markdown { "  " } else { "\t" });
                return true;
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let n = self.line_of(self.caret.pos) as i64;
                let page = ((self.area.h as f32 / self.line_h()) as i64 - 1).max(1);
                let d = match key {
                    Key::Up => -1,
                    Key::Down => 1,
                    Key::PageUp => -page,
                    _ => page,
                };
                let x = self.goal.unwrap_or_else(|| self.x_of(ui, self.caret.pos));
                let p = if n + d < 0 {
                    0
                } else if n + d >= self.lines.len() as i64 {
                    self.text.len()
                } else {
                    self.at_x(ui, (n + d) as usize, x)
                };
                go(self, p);
                self.goal = Some(x);
                return false;
            }
            Key::Home | Key::End => {
                let l = self.lines[self.line_of(self.caret.pos)];
                let p = match (key, ctrl) {
                    (Key::Home, true) => 0,
                    (_, true) => self.text.len(),
                    (Key::Home, _) => l.from,
                    _ => self.at_x(ui, self.line_of(self.caret.pos), f32::MAX),
                };
                go(self, p);
                self.goal = None;
                return false;
            }
            Key::Char(c) if !ctrl && !ui.mods.logo && !ui.mods.alt => {
                self.insert(c.encode_utf8(&mut [0; 4]));
                return true;
            }
            Key::Backspace | Key::Delete => self.remember(Step::Erase),
            Key::Char('x' | 'X') if ctrl && self.caret.has_sel() => self.remember(Step::Other),
            _ => {}
        }
        self.goal = None;
        let out = self.caret.key(&mut self.text, key, &ui.mods, MAX, false);
        self.reveal |= out != Out::Ignored;
        match out {
            Out::Changed => {
                self.touched();
                true
            }
            Out::Cut(s) => {
                ui.copy = Some(s);
                self.touched();
                true
            }
            Out::Copy(s) => {
                ui.copy = Some(s);
                false
            }
            Out::Paste => {
                ui.want_paste = true;
                false
            }
            _ => false,
        }
    }

    /// Nächsten (oder vorigen) Treffer markieren; liefert (Nummer, Anzahl)
    pub fn find_next(&mut self, back: bool) -> Option<(usize, usize)> {
        let all = matches(&self.text, &self.find);
        if all.is_empty() {
            return None;
        }
        let (a, b) = self.caret.range();
        let i = if back { all.iter().rposition(|m| m.1 <= a).unwrap_or(all.len() - 1) } else { all.iter().position(|m| m.0 >= if a == b { a } else { b }).unwrap_or(0) };
        self.caret = Caret { pos: all[i].1, anchor: all[i].0 };
        self.reveal = true;
        Some((i + 1, all.len()))
    }

    /// Alle Treffer ersetzen; liefert die Anzahl
    pub fn replace_all(&mut self, with: &str) -> usize {
        let all = matches(&self.text, &self.find);
        if all.is_empty() {
            return 0;
        }
        self.remember(Step::Other);
        let (mut out, mut last) = (String::new(), 0);
        for m in &all {
            out.push_str(&self.text[last..m.0]);
            out.push_str(with);
            last = m.1;
        }
        out.push_str(&self.text[last..]);
        self.text = out;
        self.caret.fix(&self.text);
        self.touched();
        all.len()
    }

    /// (Zeile, Spalte) der Schreibmarke, ab 1
    pub fn place(&self) -> (usize, usize) {
        let t = &self.text[..self.caret.pos.min(self.text.len())];
        (t.matches('\n').count() + 1, t.rsplit('\n').next().unwrap_or("").chars().count() + 1)
    }
}

/// Fundstellen ohne Rücksicht auf Groß- und Kleinschreibung. `low` ist klein geschrieben.
fn matches(text: &str, low: &str) -> Vec<(usize, usize)> {
    let want: Vec<char> = low.chars().collect();
    let mut out = Vec::new();
    if want.is_empty() {
        return out;
    }
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, lower(c))).collect();
    let mut i = 0;
    while i + want.len() <= chars.len() {
        if chars[i].1 == want[0] && chars[i..i + want.len()].iter().zip(&want).all(|(a, b)| a.1 == *b) {
            out.push((chars[i].0, chars.get(i + want.len()).map(|c| c.0).unwrap_or(text.len())));
            i += want.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(t: &str) -> (Editor, Ui) {
        let mut e = Editor::new(1);
        e.set(t.into());
        let mut ui = Ui::new("");
        ui.k = 1.0;
        let mut img = lucent_ui::Image::new(200, 100);
        e.draw(&mut ui, &mut img.canvas(), Rect::new(0, 0, 200, 100), true, "");
        (e, ui)
    }

    #[test]
    fn umbruch_verliert_nichts() {
        for t in ["", "kurz", "Ein langer Satz, der in diesem schmalen Feld mehrfach umbrechen muss.\n\nNeuer Absatz", "Donaudampfschifffahrtsgesellschaftskapitänsmütze", "a\tb  c\n", "   viele      Leerzeichen          hintereinander, äöü €"] {
            let (e, _) = ed(t);
            let mut p = 0;
            for (i, l) in e.lines.iter().enumerate() {
                assert_eq!(l.from, p, "{t:?} Zeile {i}");
                let next = e.lines.get(i + 1);
                p = l.to + next.is_some_and(|n| n.first) as usize;
            }
            assert_eq!(e.lines.last().unwrap().to, t.len());
        }
    }

    #[test]
    fn tippen_rueckgaengig_und_wiederholen() {
        let (mut e, mut ui) = ed("");
        for c in "Hallo".chars() {
            assert!(e.key(&mut ui, Key::Char(c)));
        }
        e.key(&mut ui, Key::Enter);
        e.insert("a\r\nb");
        assert_eq!(e.text, "Hallo\na\nb");
        assert_eq!(e.place(), (3, 2));
        ui.mods.ctrl = true;
        e.key(&mut ui, Key::Char('z'));
        e.key(&mut ui, Key::Char('z'));
        assert_eq!(e.text, "Hallo");
        e.key(&mut ui, Key::Char('z'));
        assert_eq!(e.text, "", "ein Wort ist ein Schritt");
        assert!(!e.key(&mut ui, Key::Char('z')));
        e.key(&mut ui, Key::Char('y'));
        e.key(&mut ui, Key::Char('y'));
        assert_eq!(e.text, "Hallo\n");
    }

    #[test]
    fn aufzaehlung_und_pfeile() {
        let (mut e, mut ui) = ed("");
        e.markdown = true;
        e.insert("  - Milch");
        e.key(&mut ui, Key::Enter);
        assert_eq!(e.text, "  - Milch\n  - ");
        e.key(&mut ui, Key::Enter);
        assert_eq!(e.text, "  - Milch\n", "leerer Punkt beendet die Liste");
        let (mut e, mut ui) = ed("eins\nzwei\ndrei");
        e.key(&mut ui, Key::End);
        assert_eq!(e.caret.pos, 4);
        e.key(&mut ui, Key::Down);
        e.key(&mut ui, Key::Down);
        e.key(&mut ui, Key::Down);
        assert_eq!(e.caret.pos, e.text.len());
        ui.mods.shift = true;
        e.key(&mut ui, Key::PageUp);
        assert_eq!(e.caret.selected(&e.text), "eins\nzwei\ndrei");
    }

    #[test]
    fn suchen_und_ersetzen() {
        let (mut e, _) = ed("Äpfel, äpfel und ÄPFEL");
        e.find = "äpfel".into();
        assert_eq!(e.find_next(false), Some((1, 3)));
        assert_eq!(e.find_next(false), Some((2, 3)));
        assert_eq!(e.find_next(true), Some((1, 3)));
        assert_eq!(e.replace_all("Birnen"), 3);
        assert_eq!(e.text, "Birnen, Birnen und Birnen");
        assert!(e.find_next(false).is_none());
    }
}
