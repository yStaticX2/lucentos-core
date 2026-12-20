//! Kalender: Monatsansicht mit eigenen Terminen, gespeichert als iCalendar-Datei.

use crate::kit::*;
use lucent_ui::canvas::{Canvas, Color, Rect};
use lucent_ui::icons::Icon;
use lucent_ui::keymap::Key;
use lucent_ui::time::{DateTime, Zone};
use std::path::PathBuf;

const PREV: u32 = 1;
const NEXT: u32 = 2;
const TODAY: u32 = 3;
const TITLE: u32 = 4;
const TIME: u32 = 5;
const SAVE: u32 = 6;
const DELETE: u32 = 7;
const CANCEL: u32 = 8;
const REPEAT: u32 = 10; // 10..15
const LIST: u32 = 20;
const SLIDE: u32 = 900;
const TURN: u32 = 901;
const CHOSEN: u32 = 910; // 910..911
const DAY: u32 = 1000;
const EVENT: u32 = 5000;
const PANEL: f32 = 300.0;
const MONTHS: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const FREQ: [&str; 5] = ["", "DAILY", "WEEKLY", "MONTHLY", "YEARLY"];

/// Tage seit 1970 zu einem Datum
fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m as i64 + 9) % 12) + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn date(day: i64) -> DateTime {
    DateTime::from_unix(day * 86400)
}

#[derive(Clone, Debug, PartialEq)]
struct Event {
    uid: String,
    day: i64,
    /// Minuten seit Mitternacht; None = ganztägig
    time: Option<u32>,
    title: String,
    /// 0 nie, sonst Stelle in `FREQ`
    repeat: usize,
}

impl Event {
    fn on(&self, day: i64) -> bool {
        if day <= self.day || self.repeat == 0 {
            return day == self.day;
        }
        let (a, b) = (date(self.day), date(day));
        match self.repeat {
            1 => true,
            2 => (day - self.day) % 7 == 0,
            3 => a.day == b.day,
            _ => a.day == b.day && a.month == b.month,
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (c, c == '\\') {
            (_, true) => match it.next() {
                Some('n' | 'N') => out.push(' '),
                Some(x) => out.push(x),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

fn write_ics(v: &[Event]) -> String {
    let mut s = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//VitreOS//Kalender//DE\r\n");
    for e in v {
        let d = date(e.day);
        let start = match e.time {
            None => format!("DTSTART;VALUE=DATE:{:04}{:02}{:02}", d.year, d.month, d.day),
            Some(t) => format!("DTSTART:{:04}{:02}{:02}T{:02}{:02}00", d.year, d.month, d.day, t / 60, t % 60),
        };
        s += &format!("BEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:19700101T000000Z\r\n{start}\r\nSUMMARY:{}\r\n", e.uid, escape(&e.title));
        if e.repeat > 0 {
            s += &format!("RRULE:FREQ={}\r\n", FREQ[e.repeat]);
        }
        s += "END:VEVENT\r\n";
    }
    s + "END:VCALENDAR\r\n"
}

fn read_ics(t: &str) -> Vec<Event> {
    let t = t.replace("\r\n", "\n").replace("\n ", "");
    let mut out = Vec::new();
    let mut cur: Option<(Event, bool)> = None;
    for l in t.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        match (k.split(';').next().unwrap_or(""), &mut cur) {
            ("BEGIN", _) if v == "VEVENT" => cur = Some((Event { uid: String::new(), day: 0, time: None, title: String::new(), repeat: 0 }, false)),
            ("END", _) if v == "VEVENT" => out.extend(cur.take().filter(|c| c.1).map(|c| c.0)),
            ("UID", Some((e, _))) => e.uid = v.into(),
            ("SUMMARY", Some((e, _))) => e.title = unescape(v),
            ("RRULE", Some((e, _))) => e.repeat = FREQ.iter().skip(1).position(|f| v.split(';').any(|p| p.strip_prefix("FREQ=") == Some(f))).map(|i| i + 1).unwrap_or(0),
            ("DTSTART", Some((e, ok))) => {
                let n = |a: usize, b: usize| v.get(a..b).and_then(|s| s.parse::<u32>().ok());
                if let (Some(y), Some(m @ 1..=12), Some(d @ 1..=31)) = (n(0, 4), n(4, 6), n(6, 8)) {
                    e.day = days(y as i32, m, d);
                    e.time = n(9, 11).zip(n(11, 13)).filter(|t| t.0 < 24 && t.1 < 60).map(|t| t.0 * 60 + t.1);
                    *ok = true;
                }
            }
            _ => {}
        }
    }
    out
}

/// „18:30“, „18.30“, „1830“ oder „18“
fn parse_time(s: &str) -> Option<u32> {
    let s = s.trim().trim_end_matches("Uhr").trim();
    let (h, m) = match s.split_once([':', '.']) {
        Some(p) => p,
        None if s.len() > 2 && s.is_ascii() => s.split_at(s.len() - 2),
        None => (s, "0"),
    };
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn file() -> PathBuf {
    home().join(".local/share/lucent/kalender.ics")
}

pub struct Calendar {
    path: PathBuf,
    events: Vec<Event>,
    /// Datei war da, aber nicht lesbar: nicht überschreiben
    broken: bool,
    today: i64,
    day: i64,
    /// Gezeigter Monat als Jahr * 12 + Monat (0..11)
    month: i32,
    title: Field,
    time: Field,
    repeat: usize,
    focus: u32,
    editing: Option<String>,
    error: Option<String>,
    zone: Zone,
}

impl Calendar {
    pub fn new(path: PathBuf) -> Calendar {
        let (events, error) = match std::fs::read_to_string(&path) {
            Ok(t) => (read_ics(&t), None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
            Err(e) => (Vec::new(), Some(format!("Termine lassen sich nicht lesen: {e}"))),
        };
        let mut c = Calendar { path, events, broken: error.is_some(), today: 0, day: 0, month: 0, title: Field::default(), time: Field::default(), repeat: 0, focus: 0, editing: None, error, zone: Zone::load() };
        c.today = c.local_day();
        c.day = c.today;
        let d = date(c.day);
        c.month = d.year * 12 + d.month as i32 - 1;
        c
    }

    pub fn demo(path: PathBuf) -> Calendar {
        let mut c = Calendar::new(path);
        let t = c.today;
        let d = date(t);
        let first = days(d.year, d.month, 1);
        for (day, time, title, repeat) in [(t, Some(1200), "Spielabend mit Kim", 2), (t, None, "Wäsche", 0), (first + 23, None, "Heiligabend", 4), (first + 4, Some(540), "Zahnarzt", 0), (first + 10, Some(1080), "Training", 2), (t, Some(615), "Beta v0.5 testen", 0)] {
            c.events.push(Event { uid: title.into(), day, time, title: title.into(), repeat });
        }
        c
    }

    fn local_day(&self) -> i64 {
        let t = now_unix();
        (t + self.zone.offset_at(t) as i64).div_euclid(86400)
    }

    fn on(&self, day: i64) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.events.len()).filter(|&i| self.events[i].on(day)).collect();
        v.sort_by_key(|&i| (self.events[i].time.map(|t| t as i32).unwrap_or(-1), self.events[i].title.clone()));
        v
    }

    fn store(&mut self) {
        if self.broken {
            return;
        }
        let r = self.path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).map_err(|e| e.to_string()).and_then(|_| write_file(&self.path, write_ics(&self.events).as_bytes()));
        self.error = r.err();
    }

    fn turn(&mut self, ui: &mut Ui, months: i32) {
        self.month += months;
        ui.kick(SLIDE, months.signum() as f32);
    }

    fn pick(&mut self, ui: &mut Ui, day: i64) {
        if day != self.day {
            ui.kick(TURN, 1.0);
            ui.forget("t:");
        }
        self.day = day;
        self.reset();
        let d = date(day);
        let m = d.year * 12 + d.month as i32 - 1;
        if m != self.month {
            self.turn(ui, m - self.month);
        }
    }

    fn reset(&mut self) {
        (self.editing, self.repeat) = (None, 0);
        self.title.set("");
        self.time.set("");
    }

    fn save_form(&mut self) {
        let title = self.title.text.trim().to_string();
        if title.is_empty() {
            self.error = Some("Der Termin braucht einen Titel".into());
            return;
        }
        let time = match self.time.text.trim() {
            "" => None,
            t => match parse_time(t) {
                Some(t) => Some(t),
                None => {
                    self.error = Some("Uhrzeit bitte wie 18:30".into());
                    return;
                }
            },
        };
        let old = self.editing.take().and_then(|u| self.events.iter_mut().find(|e| e.uid == u));
        match old {
            Some(e) => (e.title, e.time, e.repeat) = (title, time, self.repeat),
            None => {
                let mut r = [0u8; 8];
                let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut r));
                let uid = format!("{:x}-{:x}@vitreos", now_unix(), u64::from_le_bytes(r));
                self.events.push(Event { uid, day: self.day, time, title, repeat: self.repeat });
            }
        }
        self.store();
        self.reset();
    }

    fn grid(&self, ui: &mut Ui, cv: &mut Canvas, area: Rect, month: i32, live: bool) {
        let (y, m) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        let first = days(y, m, 1);
        let start = first - date(first).weekday as i64;
        let pal = ui.pal.clone();
        let (cw, ch) = (area.w as f32 / 7.0, area.h as f32 / 6.0);
        // Die Markierung gleitet von Tag zu Tag; beim Monatswechsel sitzt sie gleich richtig
        let mut moving = false;
        if let Some(i) = Some(self.day - start).filter(|i| live && (0..42).contains(i)) {
            let (c, r) = ((i % 7) as f32, (i / 7) as f32);
            let (x, y) = (ui.glide(CHOSEN, c), ui.glide(CHOSEN + 1, r));
            if (x - c).abs() > 0.01 || (y - r).abs() > 0.01 {
                moving = true;
                let m = rect(area.x as f32 + cw * x + 2.0, area.y as f32 + ch * y + 2.0, cw - 4.0, ch - 4.0);
                ui.round(cv, m, 10.0, pal.accent.with_alpha(0.28));
                ui.ring(cv, m, 10.0, 1.5, pal.accent);
            }
        }
        for i in 0..42 {
            let day = start + i;
            let d = date(day);
            let r = rect(area.x as f32 + cw * (i % 7) as f32 + 2.0, area.y as f32 + ch * (i / 7) as f32 + 2.0, cw - 4.0, ch - 4.0);
            let inside = d.month == m;
            let sel = day == self.day && live && !moving;
            let g = if live { ui.glow(DAY + i as u32) } else { 0.0 };
            ui.round(cv, r, 10.0, if sel { pal.accent.with_alpha(0.28) } else { pal.fg.with_alpha(if inside { 0.05 } else { 0.015 } + 0.07 * g) });
            if sel {
                ui.ring(cv, r, 10.0, 1.5, pal.accent);
            }
            let (nx, ny) = (r.x as f32 + 16.0, r.y as f32 + 15.0);
            let mut c = if inside { pal.text } else { pal.text_dim.mul_alpha(0.6) };
            if day == self.today {
                ui.circle(cv, nx, ny, 11.5, RED);
                c = Color::WHITE;
            } else if d.weekday == 6 && inside {
                c = RED.mix(pal.fg, 0.25);
            }
            ui.label(cv, F::Bold, rect(nx - 12.0, ny - 10.0, 24.0, 20.0), &d.day.to_string(), 12.5, c, 1);
            let on = self.on(day);
            let room = (((r.h as f32 - 30.0) / 19.0).max(0.0)) as usize;
            for (n, &e) in on.iter().enumerate().take(room) {
                let er = rect(r.x as f32 + 5.0, r.y as f32 + 29.0 + n as f32 * 19.0, r.w as f32 - 10.0, 17.0);
                if n + 1 == room && on.len() > room {
                    ui.label(cv, F::Ui, er, &format!("+{} weitere", on.len() - n), 11.0, pal.text_dim, 0);
                    break;
                }
                let a = if inside { 1.0 } else { 0.4 };
                ui.round(cv, er, 5.0, pal.accent.with_alpha(0.30 * a));
                ui.label(cv, F::Ui, rect(er.x as f32 + 6.0, er.y as f32, er.w as f32 - 8.0, er.h as f32), &self.events[e].title, 11.0, pal.text.mul_alpha(a), 0);
            }
            if live {
                ui.hit(r, DAY + i as u32);
            }
        }
    }

    fn grid_day(&self, i: u32) -> i64 {
        let first = days(self.month.div_euclid(12), self.month.rem_euclid(12) as u32 + 1, 1);
        first - date(first).weekday as i64 + i as i64
    }
}

impl App for Calendar {
    fn title(&self) -> String {
        "Kalender".into()
    }

    fn timeout(&self) -> i32 {
        60_000 // Mitternacht nicht verpassen
    }

    fn tick(&mut self, ui: &mut Ui) {
        let t = self.local_day();
        if t != self.today {
            self.today = t;
            ui.dirty = true;
        }
    }

    fn draw(&mut self, ui: &mut Ui, cv: &mut Canvas) {
        let (w, h) = (ui.w, ui.h);
        let pal = ui.pal.clone();
        let gw = w - PANEL;
        ui.label(cv, F::Bold, rect(20.0, 12.0, gw - 220.0, 34.0), &format!("{} {}", MONTHS[self.month.rem_euclid(12) as usize], self.month.div_euclid(12)), 22.0, pal.text, 0);
        ui.tool(cv, gw - 168.0, 14.0, Icon::Back, PREV, false);
        ui.button(cv, rect(gw - 134.0, 14.0, 76.0, 30.0), "Heute", TODAY, false);
        ui.tool(cv, gw - 54.0, 14.0, Icon::Chevron, NEXT, false);
        let area = rect(12.0, 78.0, gw - 24.0, h - 90.0);
        for (i, d) in ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"].iter().enumerate() {
            let cw = area.w as f32 / 7.0;
            ui.label(cv, F::Ui, rect(area.x as f32 + cw * i as f32, 54.0, cw, 20.0), d, 12.0, pal.text_dim, 1);
        }
        // Monate gleiten aneinander vorbei
        let off = ui.glide(SLIDE, 0.0);
        ui.clip(cv, area);
        let step = area.w as f32 + 10.0;
        let dx = (off * step) as i32;
        self.grid(ui, cv, area.translate(dx, 0), self.month, dx.abs() < 12);
        if dx != 0 {
            let side = if dx > 0 { -1 } else { 1 };
            self.grid(ui, cv, area.translate(dx + side * step as i32, 0), self.month + side, false);
        }
        cv.reset_clip();

        // Rechts: der gewählte Tag
        ui.fill(cv, rect(gw, 0.0, 1.0, h), pal.line);
        let (x, iw) = (gw + 18.0, PANEL - 36.0);
        let d = date(self.day);
        let head = match self.day - self.today {
            0 => "Heute".to_string(),
            1 => "Morgen".into(),
            -1 => "Gestern".into(),
            _ => d.date_long_de().split(',').next().unwrap_or("").to_string(),
        };
        let form = h - 232.0;
        let (dx, arrival) = ui.arrive(cv, TURN, rect(gw + 1.0, 0.0, PANEL - 1.0, form), 18.0);
        let x = x + dx;
        ui.label(cv, F::Bold, rect(x, 12.0, iw, 26.0), &head, 18.0, pal.text, 0);
        ui.label(cv, F::Ui, rect(x, 38.0, iw, 20.0), &format!("{} {}", d.date_long_de(), d.year), 12.5, pal.text_dim, 0);
        let list = rect(gw + 1.0, 68.0, PANEL - 1.0, form - 76.0);
        let on = self.on(self.day);
        let content = on.len() as f32 * 54.0;
        let pos = ui.scroller(LIST, list, content);
        ui.clip(cv, list);
        for (n, &i) in on.iter().enumerate() {
            let y = ui.place(&format!("t:{}", self.events[i].uid), n as f32 * 54.0);
            let r = rect(x - 6.0, 68.0 - pos + y, iw + 12.0, 48.0);
            let g = ui.glow(EVENT + i as u32);
            let e = &self.events[i];
            let sel = self.editing.as_ref() == Some(&e.uid);
            ui.round(cv, r, 10.0, if sel { pal.accent.with_alpha(0.30) } else { pal.fg.with_alpha(0.07 + 0.06 * g) });
            ui.round(cv, rect(r.x as f32 + 7.0, r.y as f32 + 9.0, 3.5, 30.0), 1.7, pal.accent);
            let t = e.time.map(|t| format!("{:02}:{:02} Uhr", t / 60, t % 60)).unwrap_or("Ganztägig".into());
            let rep = ["", " · täglich", " · wöchentlich", " · monatlich", " · jährlich"][e.repeat];
            ui.label(cv, F::Bold, rect(r.x as f32 + 19.0, r.y as f32 + 5.0, r.w as f32 - 28.0, 20.0), &e.title, 13.5, pal.text, 0);
            ui.label(cv, F::Ui, rect(r.x as f32 + 19.0, r.y as f32 + 24.0, r.w as f32 - 28.0, 18.0), &format!("{t}{rep}"), 12.0, pal.text_dim, 0);
            ui.hit(r.intersect(&list), EVENT + i as u32);
        }
        cv.reset_clip();
        ui.scrollbar(cv, list, pos, content);
        if on.is_empty() {
            ui.label(cv, F::Ui, rect(x, 100.0, iw, 24.0), "Keine Termine", 13.0, pal.text_dim, 1);
        }
        arrival.settle(cv);
        let x = x - dx;

        ui.fill(cv, rect(gw, form, PANEL, 1.0), pal.line);
        ui.label(cv, F::Bold, rect(x, form + 10.0, iw, 22.0), if self.editing.is_some() { "Termin ändern" } else { "Neuer Termin" }, 13.5, pal.text, 0);
        self.title.draw(ui, cv, rect(x, form + 38.0, iw, 32.0), "Titel", None, TITLE, self.focus == TITLE);
        self.time.draw(ui, cv, rect(x, form + 76.0, iw, 32.0), "Uhrzeit, leer = ganztägig", None, TIME, self.focus == TIME);
        ui.segments(cv, rect(x, form + 116.0, iw, 30.0), &["Nie", "Tag", "Woche", "Monat", "Jahr"], self.repeat, REPEAT);
        if let Some(e) = &self.error {
            ui.label(cv, F::Ui, rect(x, form + 148.0, iw, 20.0), e, 12.0, RED, 0);
        } else {
            ui.label(cv, F::Ui, rect(x, form + 148.0, iw, 20.0), "Wiederholen", 11.5, pal.text_dim, 1);
        }
        if self.editing.is_some() {
            let bw = (iw - 16.0) / 3.0;
            ui.button(cv, rect(x, form + 176.0, bw, 34.0), "Löschen", DELETE, false);
            ui.button(cv, rect(x + bw + 8.0, form + 176.0, bw, 34.0), "Zurück", CANCEL, false);
            ui.button(cv, rect(x + 2.0 * bw + 16.0, form + 176.0, bw, 34.0), "Sichern", SAVE, true);
        } else {
            ui.button(cv, rect(x, form + 176.0, iw, 34.0), "Hinzufügen", SAVE, true);
        }
    }

    fn press(&mut self, ui: &mut Ui, id: u32) {
        self.focus = 0;
        match id {
            PREV => self.turn(ui, -1),
            NEXT => self.turn(ui, 1),
            TODAY => self.pick(ui, self.today),
            TITLE | TIME => {
                self.focus = id;
                if id == TITLE { self.title.press(ui) } else { self.time.press(ui) }
            }
            SAVE => self.save_form(),
            CANCEL => self.reset(),
            DELETE => {
                if let Some(u) = self.editing.take() {
                    self.events.retain(|e| e.uid != u);
                    self.store();
                    self.reset();
                }
            }
            _ if (REPEAT..REPEAT + 5).contains(&id) => self.repeat = (id - REPEAT) as usize,
            _ if id >= EVENT => {
                if let Some(e) = self.events.get((id - EVENT) as usize).cloned() {
                    self.title.set(&e.title);
                    self.time.set(&e.time.map(|t| format!("{:02}:{:02}", t / 60, t % 60)).unwrap_or_default());
                    (self.repeat, self.editing, self.error) = (e.repeat, Some(e.uid), None);
                }
            }
            _ if id >= DAY => self.pick(ui, self.grid_day(id - DAY)),
            _ => {}
        }
    }

    fn drag(&mut self, ui: &mut Ui) {
        match self.focus {
            TITLE => self.title.drag(ui),
            TIME => self.time.drag(ui),
            _ => {}
        }
    }

    fn release(&mut self, _: &mut Ui) {
        self.title.mouse.release();
        self.time.mouse.release();
    }

    fn key(&mut self, ui: &mut Ui, key: Key) {
        match (self.focus, key) {
            (_, Key::PageUp) => self.turn(ui, -1),
            (_, Key::PageDown) => self.turn(ui, 1),
            (TITLE | TIME, Key::Enter) => self.save_form(),
            (TITLE | TIME, Key::Tab) => self.focus = TITLE + TIME - self.focus,
            (TITLE | TIME, Key::Escape) => self.focus = 0,
            (TITLE | TIME, _) => {
                self.error = None;
                _ = if self.focus == TITLE { self.title.key(ui, key) } else { self.time.key(ui, key) };
            }
            (_, Key::Left) => self.pick(ui, self.day - 1),
            (_, Key::Right) => self.pick(ui, self.day + 1),
            (_, Key::Up) => self.pick(ui, self.day - 7),
            (_, Key::Down) => self.pick(ui, self.day + 7),
            (_, Key::Enter | Key::Tab) => self.focus = TITLE,
            (_, Key::Delete) => self.press(ui, DELETE),
            _ => {}
        }
    }

    fn paste(&mut self, _: &mut Ui, t: &str) {
        match self.focus {
            TITLE => self.title.paste(t),
            TIME => self.time.paste(t),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datum_und_wiederholung() {
        for d in [-800, 0, 59, 11016, 20807] {
            let t = date(d);
            assert_eq!(days(t.year, t.month, t.day), d);
        }
        let e = |repeat, y, m, d| Event { uid: "u".into(), day: days(y, m, d), time: None, title: "T".into(), repeat };
        let m = e(3, 2026, 1, 31);
        assert!(m.on(days(2026, 3, 31)) && !m.on(days(2026, 2, 28)) && !m.on(days(2025, 12, 31)));
        let y = e(4, 2024, 2, 29);
        assert!(y.on(days(2028, 2, 29)) && !y.on(days(2026, 2, 28)));
        assert!(e(2, 2026, 12, 20).on(days(2027, 1, 3)));
        assert!(!e(0, 2026, 12, 20).on(days(2026, 12, 21)));
        assert_eq!(["18:30", "1830", "18.30 Uhr", "7", "25", "ab", ""].map(parse_time), [Some(1110), Some(1110), Some(1110), Some(420), None, None, None]);
    }

    #[test]
    fn eintragen_aendern_loeschen() {
        let p = std::env::temp_dir().join(format!("lucent-kal-{}", std::process::id())).join("k.ics");
        let mut ui = Ui::new("");
        let mut c = Calendar::new(p.clone());
        c.save_form();
        assert!(c.error.is_some() && c.events.is_empty());
        c.title.set("Essen; mit Kim, Alex");
        c.time.set("25:00");
        c.save_form();
        assert!(c.events.is_empty(), "falsche Uhrzeit");
        c.time.set("19:15");
        c.repeat = 2;
        c.save_form();
        let d = Calendar::new(p.clone());
        assert_eq!(d.events, c.events);
        assert_eq!((d.events[0].title.as_str(), d.events[0].time, d.events[0].repeat), ("Essen; mit Kim, Alex", Some(1155), 2));
        c.press(&mut ui, EVENT);
        c.title.set("Neu");
        c.press(&mut ui, SAVE);
        assert_eq!(Calendar::new(p.clone()).events[0].title, "Neu");
        c.press(&mut ui, EVENT);
        c.press(&mut ui, DELETE);
        assert!(Calendar::new(p.clone()).events.is_empty());
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
