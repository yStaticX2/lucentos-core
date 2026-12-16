//! Terminal-Emulation: Zeichenraster und Interpreter für Escape-Sequenzen (xterm-Teilmenge).

use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col {
    Default,
    Idx(u8),
    Rgb(u8, u8, u8),
}

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const REVERSE: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: char,
    pub fg: Col,
    pub bg: Col,
    pub attr: u8,
}

impl Cell {
    pub const BLANK: Cell = Cell { ch: ' ', fg: Col::Default, bg: Col::Default, attr: 0 };
}

enum State {
    Ground,
    Esc,
    Csi(String),
    Osc(String),
    Charset,
}

pub struct Term {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    main_saved: Option<(Vec<Cell>, usize, usize)>,
    pub cx: usize,
    pub cy: usize,
    saved: (usize, usize),
    pen: Cell,
    top: usize,
    bot: usize, // inklusive
    pub scrollback: VecDeque<Vec<Cell>>,
    pub cursor_visible: bool,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    wrap_pending: bool,
    pub title: Option<String>,
    state: State,
    utf8: Vec<u8>,
    /// Antworten an das Programm (z. B. Cursorposition)
    pub reply: Vec<u8>,
    pub dirty: bool,
}

const SCROLLBACK: usize = 2000;

impl Term {
    pub fn new(cols: usize, rows: usize) -> Term {
        Term {
            cols,
            rows,
            cells: vec![Cell::BLANK; cols * rows],
            main_saved: None,
            cx: 0,
            cy: 0,
            saved: (0, 0),
            pen: Cell::BLANK,
            top: 0,
            bot: rows - 1,
            scrollback: VecDeque::new(),
            cursor_visible: true,
            app_cursor: false,
            bracketed_paste: false,
            wrap_pending: false,
            title: None,
            state: State::Ground,
            utf8: Vec::new(),
            reply: Vec::new(),
            dirty: true,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        // Zeilen, die unten nicht mehr passen, wandern in den Verlauf (Cursor bleibt sichtbar).
        let shift = (self.cy + 1).saturating_sub(rows);
        for y in 0..shift {
            let row = self.cells[y * self.cols..(y + 1) * self.cols].to_vec();
            self.push_scrollback(row);
        }
        let mut n = vec![Cell::BLANK; cols * rows];
        for y in 0..rows {
            let sy = y + shift;
            if sy >= self.rows {
                break;
            }
            for x in 0..cols.min(self.cols) {
                n[y * cols + x] = self.cells[sy * self.cols + x];
            }
        }
        self.cells = n;
        self.cy -= shift;
        self.cols = cols;
        self.rows = rows;
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
        self.top = 0;
        self.bot = rows - 1;
        self.main_saved = None;
        self.dirty = true;
    }

    fn push_scrollback(&mut self, row: Vec<Cell>) {
        if self.main_saved.is_some() {
            return; // alternativer Bildschirm (Editoren …) hat keinen Verlauf
        }
        self.scrollback.push_back(row);
        if self.scrollback.len() > SCROLLBACK {
            self.scrollback.pop_front();
        }
    }

    fn at(&mut self, x: usize, y: usize) -> &mut Cell {
        let c = self.cols;
        &mut self.cells[y * c + x]
    }

    fn blank(&self) -> Cell {
        Cell { ch: ' ', fg: Col::Default, bg: self.pen.bg, attr: 0 }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            let c = self.cols;
            if self.top == 0 {
                let row = self.cells[0..c].to_vec();
                self.push_scrollback(row);
            }
            self.cells.copy_within((self.top + 1) * c..(self.bot + 1) * c, self.top * c);
            let b = self.blank();
            self.cells[self.bot * c..(self.bot + 1) * c].fill(b);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n {
            let c = self.cols;
            self.cells.copy_within(self.top * c..self.bot * c, (self.top + 1) * c);
            let b = self.blank();
            self.cells[self.top * c..(self.top + 1) * c].fill(b);
        }
    }

    fn newline(&mut self) {
        if self.cy == self.bot {
            self.scroll_up(1);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }

    fn put(&mut self, ch: char) {
        if self.wrap_pending {
            self.cx = 0;
            self.newline();
            self.wrap_pending = false;
        }
        let cell = Cell { ch, ..self.pen };
        let (x, y) = (self.cx, self.cy);
        *self.at(x, y) = cell;
        if self.cx + 1 >= self.cols {
            self.wrap_pending = true;
        } else {
            self.cx += 1;
        }
    }

    pub fn feed(&mut self, data: &[u8]) {
        self.dirty = true;
        for &b in data {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        match &mut self.state {
            State::Ground => {
                // UTF-8 zusammensetzen
                if !self.utf8.is_empty() || b >= 0x80 {
                    if b & 0xC0 == 0x80 && !self.utf8.is_empty() {
                        self.utf8.push(b);
                    } else {
                        self.utf8.clear();
                        self.utf8.push(b);
                    }
                    let need = match self.utf8[0] {
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF7 => 4,
                        _ => {
                            self.utf8.clear();
                            return;
                        }
                    };
                    if self.utf8.len() == need {
                        if let Ok(s) = std::str::from_utf8(&self.utf8) {
                            if let Some(c) = s.chars().next() {
                                self.put(c);
                            }
                        }
                        self.utf8.clear();
                    }
                    return;
                }
                match b {
                    0x1b => self.state = State::Esc,
                    b'\r' => {
                        self.cx = 0;
                        self.wrap_pending = false;
                    }
                    b'\n' | 0x0b | 0x0c => {
                        self.newline();
                        self.wrap_pending = false;
                    }
                    0x08 => {
                        self.cx = self.cx.saturating_sub(1);
                        self.wrap_pending = false;
                    }
                    b'\t' => {
                        self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1);
                    }
                    0x07 | 0x00 | 0x0e | 0x0f => {}
                    0x20..=0x7e => self.put(b as char),
                    _ => {}
                }
            }
            State::Esc => {
                self.state = State::Ground;
                match b {
                    b'[' => self.state = State::Csi(String::new()),
                    b']' => self.state = State::Osc(String::new()),
                    b'(' | b')' => self.state = State::Charset,
                    b'7' => self.saved = (self.cx, self.cy),
                    b'8' => (self.cx, self.cy) = self.saved,
                    b'D' => self.newline(),
                    b'E' => {
                        self.cx = 0;
                        self.newline();
                    }
                    b'M' => {
                        if self.cy == self.top {
                            self.scroll_down(1);
                        } else {
                            self.cy = self.cy.saturating_sub(1);
                        }
                    }
                    b'c' => {
                        let (c, r) = (self.cols, self.rows);
                        *self = Term::new(c, r);
                    }
                    _ => {}
                }
            }
            State::Charset => self.state = State::Ground,
            State::Osc(s) => {
                if b == 0x07 || b == 0x1b || s.len() > 512 {
                    let text = std::mem::take(s);
                    self.state = if b == 0x1b { State::Esc } else { State::Ground };
                    if let Some(t) = text.strip_prefix("0;").or_else(|| text.strip_prefix("2;")) {
                        self.title = Some(t.to_string());
                    }
                } else {
                    s.push(b as char);
                }
            }
            State::Csi(s) => {
                if (0x40..=0x7e).contains(&b) {
                    let params = std::mem::take(s);
                    self.state = State::Ground;
                    self.csi(&params, b);
                } else if s.len() < 64 {
                    s.push(b as char);
                } else {
                    self.state = State::Ground;
                }
            }
        }
    }

    fn csi(&mut self, p: &str, f: u8) {
        let private = p.starts_with('?');
        let p = p.trim_start_matches(['?', '>', '=']);
        let nums: Vec<usize> = p.split(';').map(|x| x.parse().unwrap_or(0)).collect();
        let n = |i: usize, d: usize| -> usize { nums.get(i).copied().filter(|&v| v > 0).unwrap_or(d) };
        self.wrap_pending = false;
        match f {
            b'A' => self.cy = self.cy.saturating_sub(n(0, 1)).max(if self.cy >= self.top { self.top } else { 0 }),
            b'B' | b'e' => self.cy = (self.cy + n(0, 1)).min(self.bot),
            b'C' | b'a' => self.cx = (self.cx + n(0, 1)).min(self.cols - 1),
            b'D' => self.cx = self.cx.saturating_sub(n(0, 1)),
            b'E' => {
                self.cy = (self.cy + n(0, 1)).min(self.bot);
                self.cx = 0;
            }
            b'F' => {
                self.cy = self.cy.saturating_sub(n(0, 1));
                self.cx = 0;
            }
            b'G' | b'`' => self.cx = (n(0, 1) - 1).min(self.cols - 1),
            b'd' => self.cy = (n(0, 1) - 1).min(self.rows - 1),
            b'H' | b'f' => {
                self.cy = (n(0, 1) - 1).min(self.rows - 1);
                self.cx = (n(1, 1) - 1).min(self.cols - 1);
            }
            b'J' => {
                let c = self.cols;
                let b = self.blank();
                let cur = (self.cy * c + self.cx).min(self.cells.len() - 1);
                match nums.first().copied().unwrap_or(0) {
                    0 => self.cells[cur..].fill(b),
                    1 => self.cells[..=cur].fill(b),
                    2 => self.cells.fill(b),
                    3 => {
                        self.cells.fill(b);
                        self.scrollback.clear();
                    }
                    _ => {}
                }
            }
            b'K' => {
                let c = self.cols;
                let b = self.blank();
                let row = self.cy * c;
                match nums.first().copied().unwrap_or(0) {
                    0 => self.cells[row + self.cx..row + c].fill(b),
                    1 => self.cells[row..=row + self.cx].fill(b),
                    2 => self.cells[row..row + c].fill(b),
                    _ => {}
                }
            }
            b'L' => {
                if self.cy >= self.top && self.cy <= self.bot {
                    let t = self.top;
                    self.top = self.cy;
                    self.scroll_down(n(0, 1));
                    self.top = t;
                }
            }
            b'M' => {
                if self.cy >= self.top && self.cy <= self.bot {
                    let t = self.top;
                    self.top = self.cy;
                    // Gelöschte Zeilen gehören nicht in den Verlauf.
                    let saved_sb = self.scrollback.len();
                    self.scroll_up(n(0, 1));
                    self.scrollback.truncate(saved_sb);
                    self.top = t;
                }
            }
            b'P' => {
                let c = self.cols;
                let k = n(0, 1).min(c - self.cx);
                let row = self.cy * c;
                self.cells.copy_within(row + self.cx + k..row + c, row + self.cx);
                let b = self.blank();
                self.cells[row + c - k..row + c].fill(b);
            }
            b'@' => {
                let c = self.cols;
                let k = n(0, 1).min(c - self.cx);
                let row = self.cy * c;
                self.cells.copy_within(row + self.cx..row + c - k, row + self.cx + k);
                let b = self.blank();
                self.cells[row + self.cx..row + self.cx + k].fill(b);
            }
            b'X' => {
                let c = self.cols;
                let k = n(0, 1).min(c - self.cx);
                let row = self.cy * c;
                let b = self.blank();
                self.cells[row + self.cx..row + self.cx + k].fill(b);
            }
            b'S' => self.scroll_up(n(0, 1)),
            b'T' => self.scroll_down(n(0, 1)),
            b'r' => {
                let t = n(0, 1) - 1;
                let b = n(1, self.rows) - 1;
                if t < b && b < self.rows {
                    self.top = t;
                    self.bot = b;
                }
                self.cx = 0;
                self.cy = 0;
            }
            b's' => self.saved = (self.cx, self.cy),
            b'u' => (self.cx, self.cy) = self.saved,
            b'm' => self.sgr(&nums),
            b'n' if nums.first() == Some(&6) => {
                self.reply.extend_from_slice(format!("\x1b[{};{}R", self.cy + 1, self.cx + 1).as_bytes());
            }
            b'c' => self.reply.extend_from_slice(b"\x1b[?62;22c"),
            b'h' | b'l' if private => {
                let on = f == b'h';
                for &m in &nums {
                    match m {
                        1 => self.app_cursor = on,
                        25 => self.cursor_visible = on,
                        2004 => self.bracketed_paste = on,
                        47 | 1047 | 1049 => self.alt_screen(on),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn alt_screen(&mut self, on: bool) {
        if on && self.main_saved.is_none() {
            let saved = std::mem::replace(&mut self.cells, vec![Cell::BLANK; self.cols * self.rows]);
            self.main_saved = Some((saved, self.cx, self.cy));
        } else if !on {
            if let Some((cells, x, y)) = self.main_saved.take() {
                if cells.len() == self.cols * self.rows {
                    self.cells = cells;
                    self.cx = x;
                    self.cy = y;
                }
            }
        }
    }

    fn sgr(&mut self, nums: &[usize]) {
        let nums = if nums.is_empty() { &[0][..] } else { nums };
        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => self.pen = Cell::BLANK,
                1 => self.pen.attr |= BOLD,
                2 => self.pen.attr |= DIM,
                3 => self.pen.attr |= ITALIC,
                4 => self.pen.attr |= UNDERLINE,
                7 => self.pen.attr |= REVERSE,
                22 => self.pen.attr &= !(BOLD | DIM),
                23 => self.pen.attr &= !ITALIC,
                24 => self.pen.attr &= !UNDERLINE,
                27 => self.pen.attr &= !REVERSE,
                30..=37 => self.pen.fg = Col::Idx((nums[i] - 30) as u8),
                39 => self.pen.fg = Col::Default,
                40..=47 => self.pen.bg = Col::Idx((nums[i] - 40) as u8),
                49 => self.pen.bg = Col::Default,
                90..=97 => self.pen.fg = Col::Idx((nums[i] - 90 + 8) as u8),
                100..=107 => self.pen.bg = Col::Idx((nums[i] - 100 + 8) as u8),
                38 | 48 => {
                    let is_fg = nums[i] == 38;
                    let col = match nums.get(i + 1) {
                        Some(5) => {
                            i += 2;
                            nums.get(i).map(|&v| Col::Idx(v as u8))
                        }
                        Some(2) => {
                            i += 4;
                            match (nums.get(i - 2), nums.get(i - 1), nums.get(i)) {
                                (Some(&r), Some(&g), Some(&b)) => Some(Col::Rgb(r as u8, g as u8, b as u8)),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(c) = col {
                        if is_fg {
                            self.pen.fg = c;
                        } else {
                            self.pen.bg = c;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &Term, y: usize) -> String {
        t.cells[y * t.cols..(y + 1) * t.cols].iter().map(|c| c.ch).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn schreibt_und_bricht_um() {
        let mut t = Term::new(10, 3);
        t.feed(b"hallo\r\nwelt");
        assert_eq!(text(&t, 0), "hallo");
        assert_eq!(text(&t, 1), "welt");
        t.feed("äöü€".as_bytes());
        assert_eq!(text(&t, 1), "weltäöü€");
    }

    #[test]
    fn rollt_in_den_verlauf() {
        let mut t = Term::new(10, 2);
        t.feed(b"a\r\nb\r\nc");
        assert_eq!(t.scrollback.len(), 1);
        assert_eq!(text(&t, 0), "b");
        assert_eq!(text(&t, 1), "c");
    }

    #[test]
    fn farben_und_cursor() {
        let mut t = Term::new(10, 3);
        t.feed(b"\x1b[1;31mX\x1b[38;2;1;2;3mY\x1b[0m\x1b[2;5HZ");
        assert_eq!(t.cells[0].fg, Col::Idx(1));
        assert_eq!(t.cells[0].attr & BOLD, BOLD);
        assert_eq!(t.cells[1].fg, Col::Rgb(1, 2, 3));
        assert_eq!(t.cells[10 + 4].ch, 'Z');
        t.feed(b"\x1b[2J");
        assert!(t.cells.iter().all(|c| c.ch == ' '));
    }
}
