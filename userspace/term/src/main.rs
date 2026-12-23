//! lucent-term – das Terminal von LucentOS Core.
//!
//! Startet die Kommandozeile `lsh` in einem Pseudo-Terminal und zeigt sie in einem
//! Wayland-Fenster. Gezeichnet wird nur, wenn sich etwas geändert hat.

mod vt;

use lucent_ui::anim::{self, Anim};
use lucent_ui::time::ticks;
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_wayland::client::{Event, Window};
use std::os::unix::io::FromRawFd;
use std::os::unix::process::CommandExt;
use std::time::{Duration, Instant};
use vt::{Col, Term};

const TIOCSWINSZ: usize = 0x5414;
const TIOCSCTTY: usize = 0x540E;
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;

// Farben wie im LucentOS-Vorbild (dunkel)
const BG: Color = Color::rgb(0x1C, 0x1C, 0x1E);
const FG: Color = Color::rgb(0xF5, 0xF5, 0xF7);
const ACCENT: Color = Color::rgb(0x0A, 0x84, 0xFF);
const ANSI: [(u8, u8, u8); 16] = [
    (0x3A, 0x3A, 0x3C), (0xFF, 0x45, 0x3A), (0x32, 0xD7, 0x4B), (0xFF, 0xD6, 0x0A),
    (0x0A, 0x84, 0xFF), (0xBF, 0x5A, 0xF2), (0x64, 0xD2, 0xFF), (0xE5, 0xE5, 0xEA),
    (0x63, 0x63, 0x66), (0xFF, 0x69, 0x61), (0x4C, 0xE3, 0x6A), (0xFF, 0xE1, 0x4D),
    (0x40, 0x9C, 0xFF), (0xDA, 0x8F, 0xFF), (0x8F, 0xE0, 0xFF), (0xFF, 0xFF, 0xFF),
];

/// Farben des Terminals. Die Grundfarben kommen aus der Einstellungsdatei (`term.*`),
/// die 16 ANSI-Farben bleiben vorerst fest.
struct Theme {
    bg: Color,
    fg: Color,
    accent: Color,
    ansi: [(u8, u8, u8); 16],
}

impl Theme {
    fn load(s: &Settings) -> Theme {
        Theme {
            bg: Color::hex(s.get("term.background")).unwrap_or(BG),
            fg: Color::hex(s.get("term.foreground")).unwrap_or(FG),
            accent: Color::hex(s.get("term.accent")).unwrap_or(ACCENT),
            ansi: ANSI,
        }
    }

    fn color(&self, c: Col, default: Color) -> Color {
        match c {
            Col::Default => default,
            Col::Idx(i) if i < 16 => {
                let (r, g, b) = self.ansi[i as usize];
                Color::rgb(r, g, b)
            }
            Col::Idx(i) if i < 232 => {
                let i = i - 16;
                let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
                Color::rgb(v(i / 36), v(i / 6 % 6), v(i % 6))
            }
            Col::Idx(i) => {
                let g = 8 + (i - 232) * 10;
                Color::rgb(g, g, g)
            }
            Col::Rgb(r, g, b) => Color::rgb(r, g, b),
        }
    }
}

struct Pty {
    master: i32,
}

impl Pty {
    fn spawn(cols: usize, rows: usize) -> Result<Pty, String> {
        let master = lsys::open("/dev/ptmx", lsys::O_RDWR | lsys::O_NOCTTY | lsys::O_CLOEXEC, 0).map_err(|e| format!("/dev/ptmx: {e}"))?;
        let mut n: u32 = 0;
        let unlock: i32 = 0;
        unsafe {
            lsys::ioctl(master, TIOCSPTLCK, &unlock as *const i32 as usize).map_err(|e| e.to_string())?;
            lsys::ioctl(master, TIOCGPTN, &mut n as *mut u32 as usize).map_err(|e| e.to_string())?;
        }
        let pty = Pty { master };
        pty.resize(cols, rows);
        let slave_path = format!("/dev/pts/{n}");
        let slave = lsys::open(&slave_path, lsys::O_RDWR | lsys::O_NOCTTY, 0).map_err(|e| format!("{slave_path}: {e}"))?;
        let mk = |fd: i32| unsafe { std::process::Stdio::from_raw_fd(lsys::dup(fd).unwrap_or(fd)) };
        let (shell, args) = pick_shell();
        let mut cmd = std::process::Command::new(&shell);
        cmd.args(&args);
        cmd.stdin(mk(slave))
            .stdout(mk(slave))
            .stderr(mk(slave))
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env_remove("WAYLAND_SOCKET");
        unsafe {
            cmd.pre_exec(|| {
                let _ = lsys::setsid();
                let _ = lsys::ioctl(0, TIOCSCTTY, 0);
                lsys::default_signal(lsys::SIGCHLD);
                lsys::default_signal(lsys::SIGINT);
                Ok(())
            });
        }
        cmd.spawn().map_err(|e| format!("{shell}: {e}"))?;
        lsys::close(slave);
        lsys::set_nonblocking(master);
        Ok(pty)
    }

    fn resize(&self, cols: usize, rows: usize) {
        let ws: [u16; 4] = [rows as u16, cols as u16, 0, 0];
        unsafe {
            let _ = lsys::ioctl(self.master, TIOCSWINSZ, ws.as_ptr() as usize);
        }
    }

    fn write(&self, data: &[u8]) {
        let mut off = 0;
        while off < data.len() {
            match lsys::write(self.master, &data[off..]) {
                Ok(n) => off += n,
                Err(e) if e == lsys::Errno::EAGAIN => std::thread::sleep(Duration::from_millis(1)),
                Err(_) => break,
            }
        }
    }
}

struct App {
    term: Term,
    pty: Pty,
    font: Option<Font>,
    theme: Theme,
    size: f32,
    /// Grundschriftgröße in Pixeln (ohne Bildschirmskalierung)
    font_size: f32,
    /// Grund-Innenabstand in Pixeln (ohne Bildschirmskalierung)
    padding: f32,
    /// Deckkraft des Terminal-Hintergrunds (0..1); das Glas legt der Compositor darunter
    opacity: f32,
    cw: f32,
    ch: f32,
    pad: f32,
    mods: Mods,
    layout: Layout,
    focused: bool,
    view_offset: usize, // Zeilen nach oben gescrollt
    /// Gezeigte Stelle im Verlauf, gleitet zu `view_offset` (in Zeilen)
    glide: Anim,
    animate: bool,
    repeat: Option<(u16, Instant)>,
    pointer: (f32, f32),
    /// Markierung: (Anker, Ende) als (absolute Zeile, Spalte); absolute Zeile zählt ab dem
    /// ältesten Verlaufseintrag
    sel: Option<((usize, usize), (usize, usize))>,
    selecting: bool,
    last_click: Option<(Instant, (usize, usize), u8)>,
    clip_out: Option<String>,
    want_paste: bool,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || "-_./~:@%+=?&#".contains(c)
}

impl App {
    /// Schrift und Abstände für eine neue Bildschirmskalierung berechnen
    fn set_scale(&mut self, scale: f32) {
        self.size = self.font_size * scale;
        self.pad = self.padding * scale;
        if let Some(f) = &self.font {
            self.cw = f.advance(f.glyph_index('M'), self.size).max(1.0);
            self.ch = (f.line_height(self.size) * 1.12).ceil();
        }
        self.term.dirty = true;
    }

    /// Zeile `abs` (Verlauf + Bildschirm)
    fn line(&self, abs: usize) -> &[vt::Cell] {
        let t = &self.term;
        let sb = t.scrollback.len();
        if abs < sb {
            &t.scrollback[abs]
        } else {
            let y = (abs - sb).min(t.rows - 1);
            &t.cells[y * t.cols..(y + 1) * t.cols]
        }
    }

    /// Zelle unter dem Zeiger als (absolute Zeile, Spalte)
    fn cell_at(&self, x: f32, y: f32) -> (usize, usize) {
        let t = &self.term;
        let sb = t.scrollback.len();
        let off = self.view_offset.min(sb);
        let row = ((y - self.pad) / self.ch).floor().clamp(0.0, (t.rows - 1) as f32) as usize;
        let col = ((x - self.pad) / self.cw + 0.5).floor().clamp(0.0, t.cols as f32) as usize;
        (sb - off + row, col)
    }

    fn sel_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.sel?;
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        (s != e).then_some((s, e))
    }

    fn selected_text(&self) -> String {
        let Some(((l0, c0), (l1, c1))) = self.sel_range() else { return String::new() };
        let mut out = String::new();
        for l in l0..=l1 {
            let line = self.line(l);
            let a = if l == l0 { c0 } else { 0 };
            let b = if l == l1 { c1.min(line.len()) } else { line.len() };
            let s: String = line[a.min(b)..b].iter().map(|c| c.ch).collect();
            out.push_str(s.trim_end());
            if l != l1 {
                out.push('\n');
            }
        }
        out
    }

    fn mouse_press(&mut self, button: u32) {
        let at = self.cell_at(self.pointer.0, self.pointer.1);
        if button == 0x111 {
            // Rechtsklick: Markierung kopieren, sonst einfügen
            if self.sel_range().is_some() {
                self.clip_out = Some(self.selected_text());
                self.sel = None;
            } else {
                self.want_paste = true;
            }
            self.term.dirty = true;
            return;
        }
        if button == 0x112 {
            self.want_paste = true;
            return;
        }
        let now = Instant::now();
        let clicks = match self.last_click {
            Some((t, p, n)) if now.duration_since(t).as_millis() < 450 && p.0 == at.0 && p.1.abs_diff(at.1) <= 1 => n % 3 + 1,
            _ => 1,
        };
        self.last_click = Some((now, at, clicks));
        let line: Vec<char> = self.line(at.0).iter().map(|c| c.ch).collect();
        match clicks {
            2 => {
                let mut a = at.1.min(line.len().saturating_sub(1));
                let mut b = a;
                if line.get(a).is_some_and(|&c| is_word(c)) {
                    while a > 0 && is_word(line[a - 1]) {
                        a -= 1;
                    }
                    while b < line.len() && is_word(line[b]) {
                        b += 1;
                    }
                } else {
                    b += 1;
                }
                self.sel = Some(((at.0, a), (at.0, b)));
            }
            3 => self.sel = Some(((at.0, 0), (at.0, line.len()))),
            _ => {
                self.sel = if self.mods.shift { self.sel.map(|(a, _)| (a, at)) } else { Some((at, at)) };
                self.selecting = true;
            }
        }
        self.term.dirty = true;
    }

    fn mouse_motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.selecting {
            let at = self.cell_at(x, y);
            if let Some((a, b)) = self.sel {
                if b != at {
                    self.sel = Some((a, at));
                    self.term.dirty = true;
                }
            }
        }
    }

    /// Text einfügen (mit „bracketed paste“, wenn das Programm es wünscht)
    fn paste(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let body = text.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
        self.view_offset = 0;
        self.sel = None;
        if self.term.bracketed_paste {
            self.pty.write(b"\x1b[200~");
            self.pty.write(body.as_bytes());
            self.pty.write(b"\x1b[201~");
        } else {
            self.pty.write(body.as_bytes());
        }
    }

    fn grid_for(&self, w: i32, h: i32) -> (usize, usize) {
        let cols = ((w as f32 - 2.0 * self.pad) / self.cw).floor().max(2.0) as usize;
        let rows = ((h as f32 - 2.0 * self.pad) / self.ch).floor().max(2.0) as usize;
        (cols, rows)
    }

    fn draw(&mut self, px: &mut [u32], w: i32, h: i32) {
        let mut cv = Canvas::new(px, w, h, w);
        // Nur leicht abdunkeln: Glas und Tönung legt der Compositor darunter
        cv.clear(self.theme.bg.with_alpha(self.opacity));
        let sel = self.sel_range();
        let Some(font) = &self.font else { return };
        let t = &self.term;
        let asc = font.ascent(self.size);
        let sb = t.scrollback.len();
        // Blättern gleitet: angebrochene Zeilen oben und unten
        let now = ticks();
        if self.glide.to != self.view_offset as f32 {
            self.glide.go(self.view_offset as f32, now, if self.animate { 170 } else { 0 }, anim::FLUID);
        }
        let pos = self.glide.value(now).clamp(0.0, sb as f32);
        let moving = self.glide.running(now);
        let off = (pos.ceil() as usize).min(sb);
        let part = ((off as f32 - pos) * self.ch).round();
        for row in 0..(t.rows + (part > 0.0) as usize).min(t.rows + off) {
            // Bei zurückgescrollter Ansicht stammen die oberen Zeilen aus dem Verlauf.
            let line: &[vt::Cell] = if row < off {
                let r = &t.scrollback[sb - off + row];
                &r[..r.len().min(t.cols)]
            } else {
                let y = row - off;
                &t.cells[y * t.cols..(y + 1) * t.cols]
            };
            let y = self.pad + row as f32 * self.ch - part;
            // Markierung dieser Zeile hinterlegen
            if let Some(((l0, c0), (l1, c1))) = sel {
                let abs = sb - off + row;
                if abs >= l0 && abs <= l1 {
                    let a = if abs == l0 { c0 } else { 0 };
                    let b = if abs == l1 { c1 } else { t.cols };
                    if b > a {
                        cv.fill_rect(Rect::new((self.pad + a as f32 * self.cw) as i32, y as i32, ((b - a) as f32 * self.cw).ceil() as i32, self.ch.ceil() as i32), self.theme.accent.with_alpha(0.4));
                    }
                }
            }
            for (col, cell) in line.iter().enumerate() {
                let x = self.pad + col as f32 * self.cw;
                let (mut fg, mut bg) = (self.theme.color(cell.fg, self.theme.fg), self.theme.color(cell.bg, self.theme.bg));
                if cell.attr & vt::REVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.attr & vt::DIM != 0 {
                    fg = fg.mul_alpha(0.6);
                }
                if cell.bg != Col::Default || cell.attr & vt::REVERSE != 0 {
                    cv.fill_rect(Rect::new(x as i32, y as i32, self.cw.ceil() as i32, self.ch.ceil() as i32), bg);
                }
                if cell.ch != ' ' {
                    let mut buf = [0u8; 4];
                    font.draw(&mut cv, x, y + asc + (self.ch - (asc - font.descent(self.size))) / 2.0, cell.ch.encode_utf8(&mut buf), self.size, fg);
                    if cell.attr & vt::BOLD != 0 {
                        // Fett ohne eigene Schrift: um einen halben Pixel versetzt nachzeichnen.
                        font.draw(&mut cv, x + 0.5, y + asc + (self.ch - (asc - font.descent(self.size))) / 2.0, cell.ch.encode_utf8(&mut buf), self.size, fg);
                    }
                }
                if cell.attr & vt::UNDERLINE != 0 {
                    cv.fill_rect(Rect::new(x as i32, (y + self.ch - 2.0) as i32, self.cw.ceil() as i32, 1), fg);
                }
            }
        }
        // Cursor
        self.term.dirty |= moving;
        let t = &self.term;
        if t.cursor_visible && off == 0 {
            let x = (self.pad + t.cx as f32 * self.cw) as i32;
            let y = (self.pad + t.cy as f32 * self.ch) as i32;
            let r = Rect::new(x, y, self.cw.ceil() as i32, self.ch.ceil() as i32);
            if self.focused {
                cv.fill_rect(r, self.theme.accent.with_alpha(0.85));
                let c = t.cells[t.cy * t.cols + t.cx].ch;
                if c != ' ' {
                    let mut buf = [0u8; 4];
                    font.draw(&mut cv, x as f32, y as f32 + asc + (self.ch - (asc - font.descent(self.size))) / 2.0, c.encode_utf8(&mut buf), self.size, Color::WHITE);
                }
            } else {
                cv.stroke_rrect(r, 0.0, 1.0, &lucent_ui::Paint::Solid(self.theme.accent), false);
            }
        }
    }

    /// Taste in Bytes für das Programm übersetzen.
    fn key_bytes(&mut self, code: u16) -> Option<Vec<u8>> {
        let key = keymap::translate(self.layout, code, &self.mods);
        let app = self.term.app_cursor;
        let csi = |s: &str| -> Vec<u8> { format!("\x1b{}{s}", if app { "O" } else { "[" }).into_bytes() };
        Some(match key {
            Key::Char(c) if self.mods.ctrl && !self.mods.altgr => {
                let l = c.to_ascii_lowercase();
                if l.is_ascii_lowercase() {
                    vec![l as u8 - b'a' + 1]
                } else if c == ' ' {
                    vec![0]
                } else {
                    return None;
                }
            }
            Key::Char(c) => {
                let mut s = String::new();
                if self.mods.alt && !self.mods.altgr {
                    s.push('\x1b');
                }
                s.push(c);
                s.into_bytes()
            }
            Key::Enter => b"\r".to_vec(),
            Key::Backspace => vec![0x7f],
            Key::Tab => b"\t".to_vec(),
            Key::Escape => b"\x1b".to_vec(),
            Key::Up => csi("A"),
            Key::Down => csi("B"),
            Key::Right => csi("C"),
            Key::Left => csi("D"),
            Key::Home => csi("H"),
            Key::End => csi("F"),
            Key::Delete => b"\x1b[3~".to_vec(),
            Key::Insert => b"\x1b[2~".to_vec(),
            Key::PageUp => b"\x1b[5~".to_vec(),
            Key::PageDown => b"\x1b[6~".to_vec(),
            Key::F(n @ 1..=4) => format!("\x1bO{}", (b'P' + n - 1) as char).into_bytes(),
            Key::F(n) => {
                let code = match n {
                    5 => 15,
                    6 => 17,
                    7 => 18,
                    8 => 19,
                    9 => 20,
                    10 => 21,
                    11 => 23,
                    _ => 24,
                };
                format!("\x1b[{code}~").into_bytes()
            }
            _ => return None,
        })
    }

    fn press(&mut self, code: u16) {
        let key = keymap::translate(self.layout, code, &self.mods);
        let ctrl = self.mods.ctrl && !self.mods.altgr;
        match key {
            // Strg+Umschalt+C, oder Strg+C bei Markierung: kopieren
            Key::Char(c) if ctrl && c.eq_ignore_ascii_case(&'c') && (self.mods.shift || self.sel_range().is_some()) => {
                if self.sel_range().is_some() {
                    self.clip_out = Some(self.selected_text());
                    self.sel = None;
                    self.term.dirty = true;
                }
                return;
            }
            // Strg+Umschalt+V und Umschalt+Einfg: einfügen
            Key::Char(c) if ctrl && self.mods.shift && c.eq_ignore_ascii_case(&'v') => {
                self.want_paste = true;
                return;
            }
            Key::Insert if self.mods.shift => {
                self.want_paste = true;
                return;
            }
            // Strg+Umschalt+A: alles markieren
            Key::Char(c) if ctrl && self.mods.shift && c.eq_ignore_ascii_case(&'a') => {
                let end = self.term.scrollback.len() + self.term.cy;
                self.sel = Some(((0, 0), (end, self.term.cols)));
                self.term.dirty = true;
                return;
            }
            _ => {}
        }
        // Umschalt+Bild↑/↓: im Verlauf blättern
        if self.mods.shift && (code == 104 || code == 109) {
            let page = self.term.rows / 2;
            self.view_offset = if code == 104 { (self.view_offset + page).min(self.term.scrollback.len()) } else { self.view_offset.saturating_sub(page) };
            self.term.dirty = true;
            return;
        }
        if let Some(b) = self.key_bytes(code) {
            self.view_offset = 0;
            if self.sel.is_some() {
                self.sel = None;
                self.term.dirty = true;
            }
            self.pty.write(&b);
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("lucent-term: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let scale = 1.0f32;
    let settings = Settings::load();
    let theme = Theme::load(&settings);
    let font_size = settings.num("term.font_size", 14.0).max(6.0);
    let padding = settings.num("term.padding", 10.0).max(0.0);
    let opacity = settings.num("term.opacity", 0.28).clamp(0.0, 1.0);
    let fonts = Fonts::load(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"));
    let font = fonts.mono.or(fonts.regular);
    let size = font_size * scale;
    let (cw, ch) = match &font {
        Some(f) => (f.advance(f.glyph_index('M'), size).max(1.0), (f.line_height(size) * 1.12).ceil()),
        None => (8.0, 16.0),
    };
    let pad = padding * scale;
    let (cols, rows) = (84usize, 26usize);
    let w = (cols as f32 * cw + 2.0 * pad).ceil() as i32;
    let h = (rows as f32 * ch + 2.0 * pad).ceil() as i32;

    let mut win = Window::open_with("Terminal", "terminal", w, h, true)?;
    let pty = Pty::spawn(cols, rows)?;
    let mut app = App {
        term: Term::new(cols, rows),
        pty,
        font,
        theme,
        size,
        font_size,
        padding,
        opacity,
        cw,
        ch,
        pad,
        mods: Mods::default(),
        layout: Layout::parse(settings.get("input.keyboard")),
        focused: true,
        view_offset: 0,
        glide: Anim::fixed(0.0),
        animate: settings.bool("anim.enabled"),
        repeat: None,
        pointer: (0.0, 0.0),
        sel: None,
        selecting: false,
        last_click: None,
        clip_out: None,
        want_paste: false,
    };
    let repeat_delay = Duration::from_millis(settings.num("input.repeat_delay", 300.0) as u64);
    let repeat_every = Duration::from_millis((1000.0 / settings.num("input.repeat_rate", 30.0).max(1.0)) as u64);

    loop {
        // Zeitlimit nur für die Tastenwiederholung
        let timeout = match app.repeat {
            Some((_, at)) => at.saturating_duration_since(Instant::now()).as_millis() as i32,
            None => -1,
        };
        let mut extra = [lsys::PollFd::new(app.pty.master)];
        let events = win.wait(timeout, &mut extra)?;

        if extra[0].readable() || extra[0].hangup() {
            let mut buf = [0u8; 16384];
            loop {
                match lsys::read(app.pty.master, &mut buf) {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        // Neue Zeilen im Verlauf verschieben die Markierung mit
                        let before = app.term.scrollback.len();
                        app.term.feed(&buf[..n]);
                        let after = app.term.scrollback.len();
                        if after == before && before >= 2000 && app.sel.is_some() {
                            // Verlauf voll: alte Zeilen fallen weg, Markierung stimmt nicht mehr
                            app.sel = None;
                        }
                    }
                    Err(e) if e == lsys::Errno::EAGAIN => break,
                    Err(_) => return Ok(()), // Shell beendet
                }
            }
            if !app.term.reply.is_empty() {
                let r = std::mem::take(&mut app.term.reply);
                app.pty.write(&r);
            }
            if let Some(t) = app.term.title.take() {
                win.set_title(&t);
            }
        }

        for ev in events {
            match ev {
                Event::Close => return Ok(()),
                Event::Configure { w, h, .. } => {
                    let (c, r) = app.grid_for(w, h);
                    app.term.resize(c, r);
                    app.pty.resize(c, r);
                    app.term.dirty = true;
                }
                Event::Focus(f) => {
                    app.focused = f;
                    app.term.dirty = true;
                    if !f {
                        app.mods = Mods::default();
                        app.repeat = None;
                    }
                }
                Event::Key(code, pressed) => {
                    let code = code as u16;
                    if app.mods.update(code, pressed) {
                        continue;
                    }
                    if pressed {
                        app.press(code);
                        app.repeat = Some((code, Instant::now() + repeat_delay));
                    } else if app.repeat.map(|r| r.0) == Some(code) {
                        app.repeat = None;
                    }
                }
                Event::Scroll(_, dy) => {
                    let lines = (dy * 3.0).round() as i64;
                    let sb = app.term.scrollback.len() as i64;
                    app.view_offset = (app.view_offset as i64 - lines).clamp(0, sb) as usize;
                    app.term.dirty = true;
                }
                Event::Scale(s) => app.set_scale(s),
                Event::Motion(x, y) => app.mouse_motion(x, y),
                Event::Button(b, true) => app.mouse_press(b),
                Event::Button(0x110, false) => app.selecting = false,
                Event::Frame => {}
                _ => {}
            }
        }

        if let Some(t) = app.clip_out.take() {
            if !t.is_empty() {
                win.set_clipboard(&t);
            }
        }
        if std::mem::take(&mut app.want_paste) {
            if let Some(t) = win.clipboard() {
                app.paste(&t);
            }
        }

        if let Some((code, at)) = app.repeat {
            if Instant::now() >= at {
                app.press(code);
                app.repeat = Some((code, Instant::now() + repeat_every));
            }
        }

        win.set_cursor_shape(9);
        if app.term.dirty && win.can_draw() {
            app.term.dirty = false;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}

/// Shell wählen: Einstellung „term.program“ = arch (bash aus dem Arch-Container), fish (auch von
/// dort) oder eigene (lsh). Ohne eingerichteten Container startet immer die eigene.
fn pick_shell() -> (String, Vec<String>) {
    // lucent-term -e PROGRAMM ARGS…: statt der Shell ein Programm ausführen
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "-e") {
        if let Some(prog) = args.get(i + 1) {
            return (prog.clone(), args[i + 2..].to_vec());
        }
    }
    let want = Settings::load().get("term.program").to_string();
    let ready = std::path::Path::new("/data/arch/.lucent-box").exists();
    if want == "arch" && ready {
        return ("/bin/lucent-box".into(), vec!["shell".into()]);
    }
    if want == "fish" && ready && std::path::Path::new("/data/arch/usr/bin/fish").exists() {
        fish_config();
        return ("/bin/lucent-box".into(), vec!["run".into(), "fish".into()]);
    }
    (std::env::var("SHELL").unwrap_or_else(|_| "/bin/lsh".into()), Vec::new())
}

/// fish: gleicher schlichter Prompt wie lsh, ohne Begrüßung (Geändertes nie überschreiben)
fn fish_config() {
    let Ok(home) = std::env::var("HOME") else { return };
    let files = [
        (
            "functions/fish_prompt.fish",
            "function fish_prompt\n    set -l last $status\n    set_color --bold normal\n    echo -n 'VitreOS '\n    if test $last -eq 0\n        set_color 0A84FF\n    else\n        set_color red\n    end\n    echo -n '❯ '\n    set_color normal\nend\n",
        ),
        ("conf.d/lucent.fish", "set -g fish_greeting ''\n"),
    ];
    for (name, text) in files {
        let p = format!("{home}/.config/fish/{name}");
        if let Ok(old) = std::fs::read_to_string(&p) {
            // Nur unsere eigene, unveränderte Datei bekommt den neuen Namen
            if old != text && old == text.replace("VitreOS", "LucentOS") {
                let _ = std::fs::write(&p, text);
            }
            continue;
        }
        if let Some(dir) = std::path::Path::new(&p).parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&p, text);
    }
}
