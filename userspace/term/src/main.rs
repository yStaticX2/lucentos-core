//! lucent-term – das Terminal von LucentOS Core.
//!
//! Startet die Kommandozeile `lsh` in einem Pseudo-Terminal und zeigt sie in einem
//! Wayland-Fenster. Gezeichnet wird nur, wenn sich etwas geändert hat.

mod vt;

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

fn color(c: Col, default: Color) -> Color {
    match c {
        Col::Default => default,
        Col::Idx(i) if i < 16 => {
            let (r, g, b) = ANSI[i as usize];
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
    size: f32,
    cw: f32,
    ch: f32,
    pad: f32,
    mods: Mods,
    layout: Layout,
    focused: bool,
    view_offset: usize, // Zeilen nach oben gescrollt
    repeat: Option<(u16, Instant)>,
}

impl App {
    /// Schrift und Abstände für eine neue Bildschirmskalierung berechnen
    fn set_scale(&mut self, scale: f32) {
        self.size = 14.0 * scale;
        self.pad = 10.0 * scale;
        if let Some(f) = &self.font {
            self.cw = f.advance(f.glyph_index('M'), self.size).max(1.0);
            self.ch = (f.line_height(self.size) * 1.12).ceil();
        }
        self.term.dirty = true;
    }

    fn grid_for(&self, w: i32, h: i32) -> (usize, usize) {
        let cols = ((w as f32 - 2.0 * self.pad) / self.cw).floor().max(2.0) as usize;
        let rows = ((h as f32 - 2.0 * self.pad) / self.ch).floor().max(2.0) as usize;
        (cols, rows)
    }

    fn draw(&mut self, px: &mut [u32], w: i32, h: i32) {
        let mut cv = Canvas::new(px, w, h, w);
        // Leicht durchscheinend: der Compositor legt sein Glas darunter.
        cv.clear(BG.with_alpha(0.84));
        let Some(font) = &self.font else { return };
        let t = &self.term;
        let asc = font.ascent(self.size);
        let sb = t.scrollback.len();
        let off = self.view_offset.min(sb);
        for row in 0..t.rows {
            // Bei zurückgescrollter Ansicht stammen die oberen Zeilen aus dem Verlauf.
            let line: &[vt::Cell] = if row < off {
                let r = &t.scrollback[sb - off + row];
                &r[..r.len().min(t.cols)]
            } else {
                let y = row - off;
                &t.cells[y * t.cols..(y + 1) * t.cols]
            };
            let y = self.pad + row as f32 * self.ch;
            for (col, cell) in line.iter().enumerate() {
                let x = self.pad + col as f32 * self.cw;
                let (mut fg, mut bg) = (color(cell.fg, FG), color(cell.bg, BG));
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
        if t.cursor_visible && off == 0 {
            let x = (self.pad + t.cx as f32 * self.cw) as i32;
            let y = (self.pad + t.cy as f32 * self.ch) as i32;
            let r = Rect::new(x, y, self.cw.ceil() as i32, self.ch.ceil() as i32);
            if self.focused {
                cv.fill_rect(r, ACCENT.with_alpha(0.85));
                let c = t.cells[t.cy * t.cols + t.cx].ch;
                if c != ' ' {
                    let mut buf = [0u8; 4];
                    font.draw(&mut cv, x as f32, y as f32 + asc + (self.ch - (asc - font.descent(self.size))) / 2.0, c.encode_utf8(&mut buf), self.size, Color::WHITE);
                }
            } else {
                cv.stroke_rrect(r, 0.0, 1.0, &lucent_ui::Paint::Solid(ACCENT), false);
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
        // Umschalt+Bild↑/↓: im Verlauf blättern
        if self.mods.shift && (code == 104 || code == 109) {
            let page = self.term.rows / 2;
            self.view_offset = if code == 104 { (self.view_offset + page).min(self.term.scrollback.len()) } else { self.view_offset.saturating_sub(page) };
            self.term.dirty = true;
            return;
        }
        if let Some(b) = self.key_bytes(code) {
            self.view_offset = 0;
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
    let fonts = Fonts::load(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"));
    let font = fonts.mono.or(fonts.regular);
    let size = 14.0 * scale;
    let (cw, ch) = match &font {
        Some(f) => (f.advance(f.glyph_index('M'), size).max(1.0), (f.line_height(size) * 1.12).ceil()),
        None => (8.0, 16.0),
    };
    let pad = 10.0 * scale;
    let (cols, rows) = (84usize, 26usize);
    let w = (cols as f32 * cw + 2.0 * pad).ceil() as i32;
    let h = (rows as f32 * ch + 2.0 * pad).ceil() as i32;

    let mut win = Window::open_with("Terminal", "terminal", w, h, true)?;
    let pty = Pty::spawn(cols, rows)?;
    let mut app = App {
        term: Term::new(cols, rows),
        pty,
        font,
        size,
        cw,
        ch,
        pad,
        mods: Mods::default(),
        layout: Layout::parse(settings.get("input.keyboard")),
        focused: true,
        view_offset: 0,
        repeat: None,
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
                    Ok(n) => app.term.feed(&buf[..n]),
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
                Event::Frame => {}
                _ => {}
            }
        }

        if let Some((code, at)) = app.repeat {
            if Instant::now() >= at {
                app.press(code);
                app.repeat = Some((code, Instant::now() + repeat_every));
            }
        }

        if app.term.dirty && win.can_draw() {
            app.term.dirty = false;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}

/// Shell wählen: Einstellung „term.shell“ = lsh (eigene) oder fish (aus dem Arch-Container).
/// Fehlt fish, startet die eigene Shell.
fn pick_shell() -> (String, Vec<String>) {
    let want = Settings::load().get("term.shell").to_string();
    if want == "fish" && std::path::Path::new("/data/arch/.lucent-box").exists() && std::path::Path::new("/data/arch/usr/bin/fish").exists() {
        fish_config();
        return ("/bin/lucent-box".into(), vec!["run".into(), "fish".into()]);
    }
    (std::env::var("SHELL").unwrap_or_else(|_| "/bin/lsh".into()), Vec::new())
}

/// fish: gleicher schlichter Prompt wie lsh, ohne Begrüßung (nur anlegen, nie überschreiben)
fn fish_config() {
    let Ok(home) = std::env::var("HOME") else { return };
    let files = [
        (
            "functions/fish_prompt.fish",
            "function fish_prompt\n    set -l last $status\n    set_color --bold normal\n    echo -n 'LucentOS '\n    if test $last -eq 0\n        set_color 0A84FF\n    else\n        set_color red\n    end\n    echo -n '❯ '\n    set_color normal\nend\n",
        ),
        ("conf.d/lucent.fish", "set -g fish_greeting ''\n"),
    ];
    for (name, text) in files {
        let p = format!("{home}/.config/fish/{name}");
        if std::path::Path::new(&p).exists() {
            continue;
        }
        if let Some(dir) = std::path::Path::new(&p).parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&p, text);
    }
}
