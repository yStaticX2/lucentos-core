//! lucent-assist – Claude als Assistent in LucentOS Core.
//!
//! Chat mit Claude über die Anthropic-Schnittstelle. Der API-Schlüssel wird beim ersten Start
//! eingegeben und nur lokal gespeichert (~/.config/lucent/anthropic-key, nur für dich lesbar).
//! Claude kann über Werkzeuge Einstellungen ändern und Apps/Ordner öffnen.
//!
//! `lucent-assist [frage]` – startet und stellt die Frage gleich.
//! `lucent-assist --preview bild.png [schriftordner]` zeichnet das Fenster als PNG.

mod api;
mod tools;

use api::Ev;
use lucent_ui::json::Json;
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::icons::{Icon, IconCache};
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_ui::settings::Settings;
use lucent_ui::textedit::{Caret, MouseSel, Out};
use lucent_ui::theme::Palette;
use lucent_wayland::client::{Event, Window};
use std::sync::mpsc::Receiver;
use std::time::Instant;

const W: i32 = 640;
const H: i32 = 680;
const HEAD_H: f32 = 48.0;
const FOOT_H: f32 = 72.0;
const PAD: f32 = 20.0;
const MAX_INPUT: usize = 8000;

fn key_path() -> String {
    format!("{}/.config/lucent/anthropic-key", std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into()))
}

fn load_key() -> Option<String> {
    let k = std::fs::read_to_string(key_path()).ok()?.trim().to_string();
    (!k.is_empty()).then_some(k)
}

fn save_key(k: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let p = key_path();
    if let Some(d) = std::path::Path::new(&p).parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p)?;
    f.write_all(k.as_bytes())?;
    // Falls die Datei schon mit anderen Rechten existierte
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o600))
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    User,
    Claude,
    Note,
    Error,
}

struct Msg {
    who: Who,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    NewChat,
    ChangeKey,
    Send,
    Input,
    SaveKey,
    Msg(usize),
}

/// Zeichenfläche in logischen Pixeln
struct Sc<'a> {
    cv: Canvas<'a>,
    k: f32,
}

impl Sc<'_> {
    fn r(&self, r: Rect) -> Rect {
        let k = self.k;
        let (x0, y0) = ((r.x as f32 * k).round() as i32, (r.y as f32 * k).round() as i32);
        let (x1, y1) = (((r.x + r.w) as f32 * k).round() as i32, ((r.y + r.h) as f32 * k).round() as i32);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
    fn fill_rect(&mut self, r: Rect, c: Color) {
        let r = self.r(r);
        self.cv.fill_rect(r, c);
    }
    fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Color) {
        let k = self.k;
        self.cv.fill_rrect_f(x * k, y * k, w * k, h * k, rad * k, &Paint::Solid(c), true);
    }
    fn stroke_rrect(&mut self, r: Rect, rad: f32, c: Color) {
        let (r, k) = (self.r(r), self.k);
        self.cv.stroke_rrect(r, rad * k, k, &Paint::Solid(c), true);
    }
    fn set_clip(&mut self, r: Rect) {
        let r = self.r(r);
        self.cv.set_clip(r);
    }
    fn no_clip(&mut self) {
        self.cv.reset_clip();
    }
}

/// Eine gesetzte Zeile einer Nachricht
struct Line {
    text: String,
    x: f32,
    bold: bool,
    code: bool,
}

struct App {
    k: f32,
    settings: Settings,
    pal: Palette,
    layout: Layout,
    regular: Option<Font>,
    bold: Option<Font>,
    mono: Option<Font>,
    icons: IconCache,
    key: Option<String>,
    key_text: String,
    key_caret: Caret,
    key_error: Option<String>,
    msgs: Vec<Msg>,
    history: Vec<Json>,
    system: String,
    input: String,
    caret: Caret,
    msel: MouseSel,
    input_x0: f32,
    input_scroll: f32,
    mods: Mods,
    busy: Option<Receiver<Ev>>,
    phase: String,
    streaming: bool,
    rounds: u32,
    started: Instant,
    scroll: f32,
    content_h: f32,
    view_h: f32,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    pointer: (f32, f32),
    clip_out: Option<String>,
    want_paste: bool,
    toast: Option<(String, Instant)>,
    dirty: bool,
}

impl App {
    fn new(fontdir: &str) -> App {
        let settings = Settings::load();
        let Fonts { regular, semibold, mono } = Fonts::load(fontdir);
        App {
            k: 1.0,
            pal: Palette::from_settings(&settings),
            layout: Layout::parse(settings.get("input.keyboard")),
            settings,
            regular,
            bold: semibold,
            mono,
            icons: IconCache::default(),
            key: load_key(),
            key_text: String::new(),
            key_caret: Caret::default(),
            key_error: None,
            msgs: Vec::new(),
            history: Vec::new(),
            system: String::new(),
            input: String::new(),
            caret: Caret::default(),
            msel: MouseSel::default(),
            input_x0: 0.0,
            input_scroll: 0.0,
            mods: Mods::default(),
            busy: None,
            phase: String::new(),
            streaming: false,
            rounds: 0,
            started: Instant::now(),
            scroll: 0.0,
            content_h: 0.0,
            view_h: H as f32,
            hits: Vec::new(),
            hover: None,
            pointer: (0.0, 0.0),
            clip_out: None,
            want_paste: false,
            toast: None,
            dirty: true,
        }
    }

    // ------------------------------------------------------------------ Gespräch

    fn send(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() || self.busy.is_some() || self.key.is_none() {
            return;
        }
        if self.history.is_empty() {
            // Einmal je Gespräch: bleibt gleich, damit der Zwischenspeicher greift
            self.system = tools::system_prompt();
        }
        self.input.clear();
        self.caret = Caret::default();
        self.msgs.push(Msg { who: Who::User, text: text.clone() });
        self.history.push(Json::obj(vec![("role", Json::s("user")), ("content", Json::s(&text))]));
        self.rounds = 0;
        self.scroll = 0.0;
        self.request();
    }

    fn request(&mut self) {
        let Some(key) = self.key.clone() else { return };
        self.rounds += 1;
        self.phase = "Claude denkt nach".into();
        self.streaming = false;
        self.started = Instant::now();
        self.busy = Some(api::start(key, self.system.clone(), tools::definitions(), self.history.clone()));
        self.dirty = true;
    }

    /// Verlauf bis vor die letzte eigene Frage zurücksetzen (nach Fehler/Ablehnung ohne Antwort)
    fn rewind(&mut self) {
        if let Some(i) = self.history.iter().rposition(|m| m.str("role") == Some("user") && matches!(m.get("content"), Some(Json::Str(_)))) {
            self.history.truncate(i);
        }
    }

    fn poll(&mut self) {
        let Some(rx) = &self.busy else { return };
        let evs: Vec<Ev> = rx.try_iter().collect();
        let mut finished = None;
        for ev in evs {
            self.dirty = true;
            match ev {
                Ev::Text(t) => {
                    if !self.streaming || self.msgs.last().map(|m| m.who) != Some(Who::Claude) {
                        self.msgs.push(Msg { who: Who::Claude, text: String::new() });
                        self.streaming = true;
                    }
                    if let Some(m) = self.msgs.last_mut() {
                        m.text.push_str(&t);
                    }
                }
                Ev::Thinking => self.phase = "Claude denkt nach".into(),
                Ev::Tool(name) => {
                    self.streaming = false;
                    self.phase = match name.as_str() {
                        "einstellung_aendern" => "Ändert eine Einstellung".into(),
                        "systeminfo" => "Schaut ins System".into(),
                        _ => "Öffnet etwas".into(),
                    };
                }
                Ev::Done(turn) => finished = Some(Ok(turn)),
                Ev::Error(code, msg) => finished = Some(Err((code, msg))),
            }
        }
        let Some(result) = finished else { return };
        self.busy = None;
        self.streaming = false;
        match result {
            Err((code, msg)) => {
                self.rewind();
                if code == 401 {
                    self.key = None;
                    self.key_error = Some(msg.clone());
                }
                self.msgs.push(Msg { who: Who::Error, text: msg });
            }
            Ok(turn) => {
                let content = turn.history_content();
                if content.is_empty() {
                    self.rewind();
                } else {
                    self.history.push(Json::obj(vec![("role", Json::s("assistant")), ("content", Json::Arr(content))]));
                }
                match turn.stop.as_str() {
                    "tool_use" => {
                        let mut results = Vec::new();
                        for call in turn.tool_calls() {
                            let (name, id) = (call.str("name").unwrap_or(""), call.str("id").unwrap_or(""));
                            let (out, err, note) = tools::run(name, call.get("input").unwrap_or(&Json::Null));
                            if let Some(n) = note {
                                self.msgs.push(Msg { who: Who::Note, text: n });
                            }
                            if name == "einstellung_aendern" && !err {
                                self.settings = Settings::load();
                                self.pal = Palette::from_settings(&self.settings);
                            }
                            let mut r = Json::obj(vec![("type", Json::s("tool_result")), ("tool_use_id", Json::s(id)), ("content", Json::s(&out))]);
                            if err {
                                r.set("is_error", Json::Bool(true));
                            }
                            results.push(r);
                        }
                        if results.is_empty() || self.rounds >= 8 {
                            self.msgs.push(Msg { who: Who::Note, text: "Zu viele Schritte – bitte die Frage genauer stellen.".into() });
                            self.rewind();
                        } else {
                            self.history.push(Json::obj(vec![("role", Json::s("user")), ("content", Json::Arr(results))]));
                            self.request();
                        }
                    }
                    "refusal" => self.msgs.push(Msg { who: Who::Note, text: "Claude kann bei dieser Anfrage nicht helfen.".into() }),
                    "max_tokens" => self.msgs.push(Msg { who: Who::Note, text: "Die Antwort wurde abgeschnitten (zu lang).".into() }),
                    _ => {}
                }
            }
        }
    }

    fn new_chat(&mut self) {
        self.busy = None;
        self.msgs.clear();
        self.history.clear();
        self.scroll = 0.0;
        self.dirty = true;
    }

    // ------------------------------------------------------------------ Eingabe

    fn key(&mut self, code: u16, pressed: bool) {
        if self.mods.update(code, pressed) || !pressed {
            return;
        }
        let key = keymap::translate(self.layout, code, &self.mods);
        self.dirty = true;
        if self.key.is_none() {
            match key {
                Key::Enter => self.save_key(),
                _ => {
                    if let Out::Paste = self.key_caret.key(&mut self.key_text, key, &self.mods, 400, true) {
                        self.want_paste = true;
                    }
                }
            }
            return;
        }
        let ctrl = self.mods.ctrl;
        match key {
            Key::Enter if !self.mods.shift => self.send(),
            Key::Escape if self.busy.is_some() => {
                // Abbrechen: Antwort verwerfen
                self.busy = None;
                self.rewind();
                self.msgs.push(Msg { who: Who::Note, text: "Abgebrochen.".into() });
            }
            Key::Char('n') | Key::Char('N') if ctrl && self.mods.shift => self.new_chat(),
            Key::Char('c') | Key::Char('C') if ctrl && self.mods.shift => self.copy_last(),
            Key::PageUp => self.scroll += self.view_h * 0.8,
            Key::PageDown => self.scroll -= self.view_h * 0.8,
            _ => match self.caret.key(&mut self.input, key, &self.mods, MAX_INPUT, false) {
                Out::Copy(t) | Out::Cut(t) => self.clip_out = Some(t),
                Out::Paste => self.want_paste = true,
                _ => {}
            },
        }
    }

    fn copy_last(&mut self) {
        if let Some(m) = self.msgs.iter().rev().find(|m| m.who == Who::Claude) {
            self.clip_out = Some(m.text.clone());
            self.toast = Some(("Antwort kopiert".into(), Instant::now()));
        }
    }

    fn save_key(&mut self) {
        let k = self.key_text.trim().to_string();
        if k.len() < 20 || k.contains(char::is_whitespace) {
            self.key_error = Some("Das sieht nicht nach einem API-Schlüssel aus.".into());
            return;
        }
        match save_key(&k) {
            Ok(()) => {
                self.key = Some(k);
                self.key_text.clear();
                self.key_caret = Caret::default();
                self.key_error = None;
            }
            Err(e) => self.key_error = Some(format!("Speichern fehlgeschlagen: {e}")),
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x as i32, y as i32)).map(|(_, h)| *h)
    }

    fn input_index(&self, x: f32) -> usize {
        let rel = x - self.input_x0 + self.input_scroll;
        Caret::index_at(&self.input, rel, |s| self.measure(s, 14.0))
    }

    fn motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.msel.dragging() {
            let idx = self.input_index(x);
            if self.msel.drag(&mut self.caret, idx) {
                self.dirty = true;
            }
        }
        let h = self.hit_at(x, y).filter(|h| !matches!(h, Hit::Msg(_)));
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    fn click(&mut self, right: bool, pressed: bool) {
        if !pressed {
            self.msel.release();
            return;
        }
        let (x, y) = self.pointer;
        self.dirty = true;
        match self.hit_at(x, y) {
            Some(Hit::Msg(i)) if right => {
                if let Some(m) = self.msgs.get(i) {
                    self.clip_out = Some(m.text.clone());
                    self.toast = Some(("Nachricht kopiert".into(), Instant::now()));
                }
            }
            Some(Hit::Input) if right => self.want_paste = true,
            Some(Hit::Input) => {
                let idx = self.input_index(x);
                self.msel.press(&mut self.caret, &self.input, idx, self.mods.shift);
            }
            Some(Hit::Send) => self.send(),
            Some(Hit::NewChat) => self.new_chat(),
            Some(Hit::ChangeKey) => {
                self.key = None;
                self.key_error = None;
            }
            Some(Hit::SaveKey) => self.save_key(),
            _ => {}
        }
    }

    // ------------------------------------------------------------------ Zeichnen

    fn font(&self, bold: bool, code: bool) -> Option<&Font> {
        if code {
            self.mono.as_ref().or(self.regular.as_ref())
        } else if bold {
            self.bold.as_ref().or(self.regular.as_ref())
        } else {
            self.regular.as_ref()
        }
    }

    fn text(&self, cv: &mut Sc, x: f32, y: f32, s: &str, px: f32, c: Color, bold: bool) -> f32 {
        self.text_f(cv, x, y, s, px, c, bold, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_f(&self, cv: &mut Sc, x: f32, y: f32, s: &str, px: f32, c: Color, bold: bool, code: bool) -> f32 {
        match self.font(bold, code) {
            Some(f) => f.draw(&mut cv.cv, x * cv.k, y * cv.k, s, px * cv.k, c) / cv.k,
            None => x,
        }
    }

    fn measure_f(&self, s: &str, px: f32, bold: bool, code: bool) -> f32 {
        self.font(bold, code).map(|f| f.measure(s, px)).unwrap_or(s.chars().count() as f32 * px * 0.55)
    }

    fn measure(&self, s: &str, px: f32) -> f32 {
        self.measure_f(s, px, false, false)
    }

    fn icon(&mut self, cv: &mut Sc, icon: Icon, x: f32, y: f32, size: f32, c: Color) {
        let k = cv.k;
        self.icons.draw(&mut cv.cv, icon, (x * k).round() as i32, (y * k).round() as i32, (size * k).round() as i32, c);
    }

    /// Text auf Breite umbrechen (Wörter, zu lange Wörter zeichenweise)
    fn wrap(&self, s: &str, px: f32, width: f32, bold: bool, code: bool) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let fits = |t: &str| self.measure_f(t, px, bold, code) <= width;
        for word in s.split_inclusive(' ') {
            let cand = format!("{cur}{word}");
            if fits(cand.trim_end()) {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(cur.trim_end().to_string());
                cur.clear();
            }
            if fits(word.trim_end()) {
                cur = word.to_string();
            } else {
                for ch in word.chars() {
                    let cand = format!("{cur}{ch}");
                    if !fits(&cand) && !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.push(ch);
                }
            }
        }
        out.push(cur.trim_end().to_string());
        out
    }

    /// Schlichtes Markdown: Überschriften fett, Aufzählungen mit Punkt, Codeblöcke in fester Schrift
    fn layout_msg(&self, text: &str, width: f32) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut in_code = false;
        for raw in text.split('\n') {
            if raw.trim_start().starts_with("```") {
                in_code = !in_code;
                continue;
            }
            if in_code {
                for l in self.wrap(&raw.replace('\t', "    "), 13.0, width - 20.0, false, true) {
                    lines.push(Line { text: l, x: 10.0, bold: false, code: true });
                }
                continue;
            }
            let t = raw.trim_end();
            let (body, bold, indent, prefix) = if let Some(h) = t.strip_prefix("### ").or(t.strip_prefix("## ")).or(t.strip_prefix("# ")) {
                (h.to_string(), true, 0.0, "")
            } else if let Some(b) = t.trim_start().strip_prefix("- ").or(t.trim_start().strip_prefix("* ")) {
                let depth = (t.len() - t.trim_start().len()) as f32 / 2.0;
                (b.to_string(), false, 16.0 + depth * 14.0, "•")
            } else {
                (t.to_string(), false, 0.0, "")
            };
            let clean = body.replace("**", "").replace('`', "");
            let wrapped = self.wrap(&clean, 14.0, width - indent, bold, false);
            for (i, l) in wrapped.into_iter().enumerate() {
                // Aufzählungspunkt: „•\0Text“, der Punkt steht links vom Einzug
                let text = if i == 0 && !prefix.is_empty() { format!("{prefix}\u{0}{l}") } else { l };
                lines.push(Line { text, x: indent, bold, code: false });
            }
        }
        lines
    }

    fn draw(&mut self, px: &mut [u32], pw: i32, ph: i32) {
        let k = self.k;
        let mut cv = Sc { cv: Canvas::new(px, pw, ph, pw), k };
        let (w, h) = (pw as f32 / k, ph as f32 / k);
        let pal = self.pal.clone();
        cv.cv.clear(if self.settings.bool("glass.windows") { pal.window } else { pal.window_solid });
        self.hits.clear();

        // Kopfzeile
        self.icon(&mut cv, Icon::Sparkle, PAD, 15.0, 18.0, Color::rgb(0xBF, 0x5A, 0xF2));
        self.text(&mut cv, PAD + 26.0, 29.0, "Claude", 15.0, pal.text, true);
        let model = "Opus 5.5";
        let tx = PAD + 26.0 + self.measure_f("Claude", 15.0, true, false) + 8.0;
        self.text(&mut cv, tx, 29.0, model, 12.0, pal.text_dim, false);
        let mut bx = w - PAD;
        if self.key.is_some() {
            for (label, icon, hit) in [("Neuer Chat", Some(Icon::Plus), Hit::NewChat), ("Schlüssel", None, Hit::ChangeKey)] {
                let bw = self.measure(label, 12.5) + if icon.is_some() { 34.0 } else { 20.0 };
                bx -= bw;
                let r = Rect::new(bx as i32, 10, bw as i32, 28);
                if self.hover == Some(hit) {
                    cv.fill_rrect(bx, 10.0, bw, 28.0, 8.0, pal.hover);
                }
                let mut x = bx + 10.0;
                if let Some(ic) = icon {
                    self.icon(&mut cv, ic, x, 17.0, 14.0, pal.text);
                    x += 18.0;
                }
                self.text(&mut cv, x, 28.5, label, 12.5, pal.text, false);
                self.hits.push((r, hit));
                bx -= 6.0;
            }
        }
        cv.fill_rect(Rect::new(0, HEAD_H as i32, w as i32, 1), pal.line);

        if self.key.is_none() {
            self.draw_key_screen(&mut cv, w, h);
            return;
        }

        // Nachrichten (unten verankert)
        let top = HEAD_H + 1.0;
        let bottom = h - FOOT_H;
        self.view_h = bottom - top;
        let text_w = w - 2.0 * PAD;
        let mut blocks: Vec<(usize, Who, Vec<Line>, f32)> = Vec::new();
        let mut total = 16.0;
        for (i, m) in self.msgs.iter().enumerate() {
            let (lines, hgt) = match m.who {
                Who::User => {
                    let lines: Vec<Line> = self.wrap(&m.text, 14.0, text_w * 0.72 - 28.0, false, false).into_iter().map(|t| Line { text: t, x: 0.0, bold: false, code: false }).collect();
                    let n = lines.len() as f32;
                    (lines, n * 21.0 + 20.0)
                }
                Who::Claude => {
                    let lines = self.layout_msg(&m.text, text_w);
                    let hgt: f32 = (0..lines.len()).map(|n| line_h(&lines, n)).sum();
                    (lines, hgt.max(22.0))
                }
                Who::Note | Who::Error => {
                    let lines: Vec<Line> = self.wrap(&m.text, 12.5, text_w - 40.0, false, false).into_iter().map(|t| Line { text: t, x: 0.0, bold: false, code: false }).collect();
                    let n = lines.len() as f32;
                    (lines, n * 18.0 + 4.0)
                }
            };
            blocks.push((i, m.who, lines, hgt));
            total += hgt + 16.0;
        }
        let waiting = self.busy.is_some() && !self.streaming;
        if waiting {
            total += 30.0;
        }
        if self.msgs.is_empty() {
            self.draw_welcome(&mut cv, w, top, bottom);
        }
        self.content_h = total;
        self.scroll = self.scroll.clamp(0.0, (total - self.view_h).max(0.0));
        let mut y = bottom - total + self.scroll + 16.0;
        if total < self.view_h {
            y = top + 16.0;
        }
        cv.set_clip(Rect::new(0, top as i32, w as i32, (bottom - top) as i32));
        for (i, who, lines, hgt) in blocks {
            let visible = y + hgt > top && y < bottom;
            if visible {
                match who {
                    Who::User => {
                        let lw = lines.iter().map(|l| self.measure(&l.text, 14.0)).fold(0.0f32, f32::max);
                        let bw = lw + 28.0;
                        let bx = w - PAD - bw;
                        cv.fill_rrect(bx, y, bw, hgt, 16.0, pal.accent);
                        let mut ly = y + 10.0 + 15.0;
                        for l in &lines {
                            self.text(&mut cv, bx + 14.0, ly, &l.text, 14.0, Color::WHITE, false);
                            ly += 21.0;
                        }
                        self.hits.push((Rect::new(bx as i32, y as i32, bw as i32, hgt as i32), Hit::Msg(i)));
                    }
                    Who::Claude => {
                        let mut ly = y;
                        for (n, l) in lines.iter().enumerate() {
                            let lh = line_h(&lines, n);
                            if l.code && (n == 0 || !lines[n - 1].code) {
                                // Hintergrund für den ganzen Codeblock
                                let run: f32 = (n..lines.len()).take_while(|&j| lines[j].code).map(|j| line_h(&lines, j)).sum();
                                cv.fill_rrect(PAD, ly + 2.0, text_w, run - 6.0, 8.0, pal.hover);
                            }
                            if let Some((p, rest)) = l.text.split_once('\u{0}') {
                                self.text(&mut cv, PAD + l.x - 12.0, ly + 16.0, p, 14.0, pal.accent, true);
                                self.text(&mut cv, PAD + l.x, ly + 16.0, rest, 14.0, pal.text, false);
                            } else if l.code {
                                let top = if n == 0 || !lines[n - 1].code { 8.0 } else { 0.0 };
                                self.text_f(&mut cv, PAD + l.x, ly + top + 14.0, &l.text, 13.0, pal.text, false, true);
                            } else {
                                self.text_f(&mut cv, PAD + l.x, ly + 16.0, &l.text, 14.0, pal.text, l.bold, false);
                            }
                            ly += lh;
                        }
                        self.hits.push((Rect::new(PAD as i32, y as i32, text_w as i32, hgt as i32), Hit::Msg(i)));
                    }
                    Who::Note | Who::Error => {
                        let c = if who == Who::Error { Color::rgb(0xFF, 0x6B, 0x6B) } else { pal.text_dim };
                        let mut ly = y + 13.0;
                        for l in &lines {
                            let lw = self.measure(&l.text, 12.5);
                            self.text(&mut cv, (w - lw) / 2.0, ly, &l.text, 12.5, c, false);
                            ly += 18.0;
                        }
                    }
                }
            }
            y += hgt + 16.0;
        }
        if waiting {
            let dots = (self.started.elapsed().as_millis() / 400 % 4) as usize;
            let t = format!("{}{}", self.phase, ".".repeat(dots));
            self.icon(&mut cv, Icon::Sparkle, PAD, y + 2.0, 16.0, Color::rgb(0xBF, 0x5A, 0xF2));
            self.text(&mut cv, PAD + 24.0, y + 15.0, &t, 13.0, pal.text_dim, false);
        }
        cv.no_clip();

        self.draw_input(&mut cv, w, h);

        if let Some((t, at)) = &self.toast {
            if at.elapsed().as_millis() < 1600 {
                let tw = self.measure(t, 12.5) + 24.0;
                let (x, y) = ((w - tw) / 2.0, HEAD_H + 12.0);
                cv.fill_rrect(x, y, tw, 28.0, 14.0, pal.surface_strong);
                let t = t.clone();
                self.text(&mut cv, x + 12.0, y + 18.5, &t, 12.5, pal.text, false);
            }
        }
    }

    fn draw_welcome(&mut self, cv: &mut Sc, w: f32, top: f32, bottom: f32) {
        let pal = self.pal.clone();
        let cy = (top + bottom) / 2.0 - 40.0;
        self.icon(cv, Icon::Sparkle, w / 2.0 - 22.0, cy - 30.0, 44.0, Color::rgb(0xBF, 0x5A, 0xF2));
        let t = "Wie kann ich helfen?";
        let tw = self.measure_f(t, 20.0, true, false);
        self.text(cv, (w - tw) / 2.0, cy + 42.0, t, 20.0, pal.text, true);
        let tips = ["„Stell das helle Design ein“", "„Wie installiere ich Firefox?“", "„Wie viel Speicher ist noch frei?“"];
        let mut y = cy + 76.0;
        for tip in tips {
            let tw = self.measure(tip, 13.0);
            self.text(cv, (w - tw) / 2.0, y, tip, 13.0, pal.text_dim, false);
            y += 22.0;
        }
    }

    fn draw_input(&mut self, cv: &mut Sc, w: f32, h: f32) {
        let pal = self.pal.clone();
        let (fx, fy, fh) = (PAD, h - FOOT_H + 14.0, 44.0);
        let fw = w - 2.0 * PAD - 52.0;
        cv.fill_rrect(fx, fy, fw, fh, 22.0, pal.hover);
        cv.stroke_rrect(Rect::new(fx as i32, fy as i32, fw as i32, fh as i32), 22.0, pal.line);
        self.hits.push((Rect::new(fx as i32, fy as i32, fw as i32, fh as i32), Hit::Input));
        let (tx, tw) = (fx + 18.0, fw - 36.0);
        self.input_x0 = tx;
        // Waagerecht mitlaufen, damit die Schreibmarke sichtbar bleibt
        let cx = self.measure(&self.input[..self.caret.pos.min(self.input.len())], 14.0);
        if cx - self.input_scroll > tw {
            self.input_scroll = cx - tw;
        } else if cx < self.input_scroll {
            self.input_scroll = cx;
        }
        let base = fy + 27.0;
        cv.set_clip(Rect::new(tx as i32 - 2, fy as i32, tw as i32 + 4, fh as i32));
        if self.input.is_empty() {
            let hint = if self.busy.is_some() { "Esc bricht ab" } else { "Frag Claude etwas …" };
            self.text(cv, tx, base, hint, 14.0, pal.text_dim, false);
        } else {
            let x0 = tx - self.input_scroll;
            if self.caret.has_sel() {
                let (a, b) = self.caret.range();
                let (sx, ex) = (self.measure(&self.input[..a], 14.0), self.measure(&self.input[..b], 14.0));
                cv.fill_rect(Rect::new((x0 + sx) as i32, fy as i32 + 12, (ex - sx).max(1.0) as i32, 20), pal.accent.with_alpha(0.35));
            }
            let s = self.input.clone();
            self.text(cv, x0, base, &s, 14.0, pal.text, false);
        }
        let cxs = tx + cx - self.input_scroll;
        cv.fill_rect(Rect::new(cxs as i32, fy as i32 + 12, 2, 20), pal.accent);
        cv.no_clip();
        // Senden
        let (sx, sy) = (w - PAD - 44.0, fy);
        let can = !self.input.trim().is_empty() && self.busy.is_none();
        let c = if can { pal.accent } else { pal.hover };
        cv.fill_rrect(sx, sy, 44.0, 44.0, 22.0, c);
        self.icon(cv, Icon::Send, sx + 11.0, sy + 11.0, 22.0, if can { Color::WHITE } else { pal.text_dim });
        self.hits.push((Rect::new(sx as i32, sy as i32, 44, 44), Hit::Send));
    }

    fn draw_key_screen(&mut self, cv: &mut Sc, w: f32, h: f32) {
        let pal = self.pal.clone();
        let cw = (w - 2.0 * PAD).min(460.0);
        let x = (w - cw) / 2.0;
        let mut y = (h / 2.0 - 150.0).max(HEAD_H + 20.0);
        self.icon(cv, Icon::Sparkle, w / 2.0 - 20.0, y, 40.0, Color::rgb(0xBF, 0x5A, 0xF2));
        y += 70.0;
        let t = "Claude einrichten";
        let tw = self.measure_f(t, 20.0, true, false);
        self.text(cv, (w - tw) / 2.0, y, t, 20.0, pal.text, true);
        y += 30.0;
        let info = "Für den Assistenten brauchst du einen API-Schlüssel von Anthropic. Erstelle ihn auf console.anthropic.com unter „API Keys“ und füge ihn hier mit Strg+V ein. Der Schlüssel bleibt nur auf diesem Gerät und ist nur für dich lesbar. Die Nutzung wird über dein Anthropic-Konto abgerechnet.";
        for l in self.wrap(info, 13.0, cw, false, false) {
            let lw = self.measure(&l, 13.0);
            self.text(cv, (w - lw) / 2.0, y, &l, 13.0, pal.text_dim, false);
            y += 20.0;
        }
        y += 16.0;
        cv.fill_rrect(x, y, cw, 40.0, 10.0, pal.hover);
        cv.stroke_rrect(Rect::new(x as i32, y as i32, cw as i32, 40), 10.0, pal.line);
        let dots: String = "•".repeat(self.key_text.chars().count().min(48));
        if dots.is_empty() {
            self.text(cv, x + 14.0, y + 25.0, "sk-ant-…", 14.0, pal.text_dim, false);
            cv.fill_rect(Rect::new((x + 14.0) as i32, y as i32 + 10, 2, 20), pal.accent);
        } else {
            let end = self.text(cv, x + 14.0, y + 25.0, &dots, 14.0, pal.text, false);
            cv.fill_rect(Rect::new(end as i32 + 1, y as i32 + 10, 2, 20), pal.accent);
        }
        y += 56.0;
        let bw = 140.0;
        let bx = (w - bw) / 2.0;
        cv.fill_rrect(bx, y, bw, 36.0, 10.0, if self.hover == Some(Hit::SaveKey) { pal.accent.mul_alpha(0.85) } else { pal.accent });
        let lw = self.measure_f("Speichern", 13.5, true, false);
        self.text(cv, bx + (bw - lw) / 2.0, y + 23.0, "Speichern", 13.5, Color::WHITE, true);
        self.hits.push((Rect::new(bx as i32, y as i32, bw as i32, 36), Hit::SaveKey));
        y += 60.0;
        if let Some(e) = self.key_error.clone() {
            for l in self.wrap(&e, 13.0, cw, false, false) {
                let lw = self.measure(&l, 13.0);
                self.text(cv, (w - lw) / 2.0, y, &l, 13.0, Color::rgb(0xFF, 0x6B, 0x6B), false);
                y += 20.0;
            }
        }
    }
}

/// Zeilenhöhe; Codeblöcke bekommen oben und unten etwas Luft
fn line_h(lines: &[Line], n: usize) -> f32 {
    let l = &lines[n];
    if !l.code {
        return 22.0;
    }
    let first = n == 0 || !lines[n - 1].code;
    let last = n + 1 == lines.len() || !lines[n + 1].code;
    19.0 + if first { 8.0 } else { 0.0 } + if last { 14.0 } else { 0.0 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--preview" {
        let mut app = App::new(args.get(3).map(|s| s.as_str()).unwrap_or("/usr/share/fonts/lucent"));
        if args.get(4).map(|s| s.as_str()) == Some("schluessel") {
            app.key = None;
        } else {
            app.key = Some("vorschau".into());
            app.msgs = vec![
                Msg { who: Who::User, text: "Stell bitte das helle Design ein und sag mir, wie viel Speicher frei ist.".into() },
                Msg { who: Who::Note, text: "Einstellung geändert: appearance.scheme = light".into() },
                Msg {
                    who: Who::Claude,
                    text: "Erledigt – das **helle Design** ist jetzt aktiv.\n\nZum Speicher:\n- Arbeitsspeicher: 11,2 GB von 16 GB frei\n- Laufzeit: 2 h 14 min\n\nIm Terminal kannst du das auch selbst nachsehen:\n```\nlucent-box run free -h\n```\nSag Bescheid, wenn ich noch etwas umstellen soll.".into(),
                },
                Msg { who: Who::User, text: "Danke!".into() },
            ];
            app.busy = Some(std::sync::mpsc::channel().1);
            app.input = "Wie installiere ich".into();
            app.caret = Caret::at_end(&app.input);
        }
        let mut img = Image::new(W, H);
        img.canvas().clear(Color::rgb(0x18, 0x18, 0x1C));
        let mut layer = Image::new(W, H);
        app.draw(&mut layer.px, W, H);
        img.canvas().draw_image(&layer, 0, 0, 1.0);
        std::fs::write(&args[2], lucent_ui::png::encode(&img)).expect("PNG schreiben");
        return;
    }
    // Die Leiste übergibt die Frage wortweise
    let question = Some(args[1..].join(" ")).filter(|q| !q.trim().is_empty() && !q.starts_with("--"));
    if let Err(e) = run(question) {
        eprintln!("lucent-assist: {e}");
        std::process::exit(1);
    }
}

fn run(question: Option<String>) -> Result<(), String> {
    let mut app = App::new(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"));
    let mut win = Window::open_with("Claude", "assist", W, H, true)?;
    if let Some(q) = question {
        app.input = q;
        app.caret = Caret::at_end(&app.input);
        app.send();
    }
    let mut children_check = Instant::now();
    loop {
        let timeout = if app.busy.is_some() { 120 } else if app.toast.is_some() { 400 } else { -1 };
        let events = win.wait(timeout, &mut [])?;
        for ev in events {
            match ev {
                Event::Close => return Ok(()),
                Event::Configure { .. } => app.dirty = true,
                Event::Motion(x, y) => app.motion(x / app.k, y / app.k),
                Event::Scale(k) => {
                    app.k = k;
                    app.dirty = true;
                }
                Event::Button(0x110, p) => app.click(false, p),
                Event::Button(0x111, p) => app.click(true, p),
                Event::Scroll(_, dy) => {
                    app.scroll -= dy * 3.0;
                    app.dirty = true;
                }
                Event::PointerLeave => {
                    if app.hover.take().is_some() {
                        app.dirty = true;
                    }
                }
                Event::Key(code, pressed) => app.key(code as u16, pressed),
                Event::Focus(false) => app.mods = Mods::default(),
                _ => {}
            }
        }
        app.poll();
        if app.busy.is_some() && !app.streaming {
            app.dirty = true; // Punkte animieren
        }
        if let Some((_, at)) = &app.toast {
            if at.elapsed().as_millis() >= 1600 {
                app.toast = None;
                app.dirty = true;
            }
        }
        // Beendete Kindprozesse (geöffnete Apps) einsammeln
        if children_check.elapsed().as_secs() >= 5 {
            children_check = Instant::now();
            while lsys::wait_any(lsys::WNOHANG).map(|(p, _)| p > 0).unwrap_or(false) {}
        }
        // Textfeld: Zeiger als Textcursor über dem Eingabefeld
        win.set_cursor_shape(if matches!(app.hit_at(app.pointer.0, app.pointer.1), Some(Hit::Input)) || app.msel.dragging() { 9 } else { 1 });
        if let Some(t) = app.clip_out.take() {
            win.set_clipboard(&t);
        }
        if std::mem::take(&mut app.want_paste) {
            if let Some(t) = win.clipboard() {
                if app.key.is_none() {
                    app.key_caret.insert(&mut app.key_text, t.trim(), 400);
                } else {
                    app.caret.insert(&mut app.input, &t, MAX_INPUT);
                }
                app.dirty = true;
            }
        }
        if app.dirty && win.can_draw() {
            app.dirty = false;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}
