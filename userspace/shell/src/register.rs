//! App-Register: alle Apps auf einen Blick, ohne Kasten direkt über dem unscharfen Desktop.
//! Vier Ansichten (Kacheln, Liste mit Buchstabenleiste, Themen, Waben). Die Symbole fliegen
//! beim Öffnen aus dem Knopf im Dock heraus und beim Wechsel der Ansicht federnd an ihren
//! neuen Platz; Tippen sucht sofort.

use super::*;
use lucent_ui::anim::{Scroller, Springs};
use power::Fog;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum View {
    Tiles,
    List,
    Topics,
    Hive,
}

const VIEWS: [View; 4] = [View::Tiles, View::List, View::Topics, View::Hive];

impl View {
    fn key(self) -> &'static str {
        match self {
            View::Tiles => "kacheln",
            View::List => "liste",
            View::Topics => "themen",
            View::Hive => "waben",
        }
    }

    fn parse(s: &str) -> View {
        VIEWS.into_iter().find(|v| v.key() == s).unwrap_or(View::Tiles)
    }

    fn index(self) -> usize {
        VIEWS.iter().position(|v| *v == self).unwrap_or(0)
    }

    /// Größe eines Symbols in dieser Ansicht (logische Pixel)
    fn icon(self) -> f32 {
        match self {
            View::Tiles => 64.0,
            View::List => 36.0,
            View::Topics => 52.0,
            View::Hive => 58.0,
        }
    }
}

pub(super) const TOPICS: [&str; 6] = ["Spiele", "Internet", "Medien", "Büro", "System", "Werkzeuge"];

/// Thema einer App aus Kategorie (falls bekannt), Name und Stichworten
pub(super) fn topic(app: &App) -> usize {
    // Kategorien laut .desktop zuerst (genaue Namen nach freedesktop.org)
    let cats: Vec<&str> = app.category.split_whitespace().collect();
    let cat = |w: &[&str]| cats.iter().any(|c| w.contains(c));
    if cat(&["game"]) {
        return 0;
    }
    if cat(&["network", "webbrowser", "email", "chat", "instantmessaging"]) {
        return 1;
    }
    if cat(&["audiovideo", "audio", "video", "graphics", "photography"]) {
        return 2;
    }
    if cat(&["office", "education"]) {
        return 3;
    }
    if cat(&["system", "settings", "packagemanager", "monitor"]) {
        return 4;
    }
    if cat(&["utility", "development"]) {
        return 5;
    }
    let t = format!("{} {} {}", app.id, app.name, app.keywords).to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| t.contains(w));
    if has(&["game", "spiel", "steam", "heroic", "lutris", "proton", "minecraft", "prism", "bottles", "emulat"]) {
        0
    } else if has(&["browser", "network", "web", "mail", "chat", "messag", "discord", "telegram", "firefox", "chrom", "signal", "whatsapp"]) {
        1
    } else if has(&["audio", "video", "music", "musik", "spotify", "player", "graphics", "photo", "foto", "bild", "image", "paint", "gimp", "blender", "obs"]) {
        2
    } else if has(&["system", "settings", "einstellung", "monitor", "aufgaben", "store", "files", "dateien", "package", "terminal"]) {
        4
    } else if has(&["office", "text", "dokument", "document", "notiz", "note", "kalender", "calendar", "tabelle", "spreadsheet", "education", "writer"]) {
        3
    } else {
        5
    }
}

pub(super) struct Register {
    view: View,
    query: String,
    /// Öffnen (0 → 1) und Schließen
    shown: Anim,
    closing: bool,
    /// Beim Schließen durch Start einer App: Symbole blenden aus, statt ins Dock zu fliegen
    launching: bool,
    born: u64,
    /// Lage der Symbole (Inhaltskoordinaten) und ihre Größe, je App
    springs: Springs,
    scroll: Scroller,
    pan: (Anim, Anim),
    /// Wabenansicht eingeblendet (für die Lupe)
    hive: Anim,
    /// Markierung im Umschalter
    mark: Anim,
    /// Beschriftungen der neuen Ansicht blenden ein
    labels: Anim,
    sel: usize,
    keyed: bool,
    /// Ziehen: letzte Position und Weg insgesamt
    drag: Option<(f32, f32, f32)>,
    rail: bool,
    bubble: Option<char>,
    bubble_a: Anim,
    icons: HashMap<String, Image>,
    fog: Fog,
    /// Aus dem letzten Bild: Lage jedes Symbols auf dem Schirm (App, Rechteck)
    hits: Vec<(usize, Rect)>,
    /// Zeilen der Buchstaben in der Liste (Inhaltskoordinaten)
    letters: Vec<(char, f32)>,
    max_scroll: f32,
    hover: Option<usize>,
}

/// Ergebnis der Anordnung: je App Mitte und Größe (Inhaltskoordinaten), dazu Überschriften
struct Lay {
    cells: Vec<(usize, f32, f32, f32)>,
    heads: Vec<(String, f32, f32)>,
    height: f32,
}

fn hex_spiral(n: usize) -> Vec<(i32, i32)> {
    let mut p = vec![(0, 0)];
    let dirs = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];
    let mut r = 1;
    while p.len() < n {
        let (mut q, mut s) = (0, -r);
        for d in dirs {
            for _ in 0..r {
                p.push((q, s));
                q += d.0;
                s += d.1;
            }
        }
        r += 1;
    }
    p.truncate(n);
    p
}

impl Register {
    pub(super) fn preview_query(&mut self, q: &str) {
        self.query = q.into();
        self.keyed = !q.is_empty();
    }
}

impl Desktop {
    pub(super) fn register_open(&self) -> bool {
        self.register.as_ref().is_some_and(|r| !r.closing)
    }

    pub fn toggle_register(&mut self, now: u64) {
        if self.register_open() {
            self.close_register(now, false);
        } else {
            self.open_register(now);
        }
    }

    pub fn open_register(&mut self, now: u64) {
        if self.register_open() {
            return;
        }
        self.close_overlay(now);
        let view = View::parse(self.settings.get("register.view"));
        let mut shown = Anim::fixed(0.0);
        shown.go(1.0, now, self.anim_ms(560), anim::SPRING);
        let mut mark = Anim::fixed(view.index() as f32);
        mark.go(view.index() as f32, now, 0, anim::SPRING);
        self.register = Some(Box::new(Register {
            view,
            query: String::new(),
            shown,
            closing: false,
            launching: false,
            born: now,
            springs: Springs::default(),
            scroll: Scroller::default(),
            pan: (Anim::fixed(0.0), Anim::fixed(0.0)),
            hive: Anim::fixed(if view == View::Hive { 1.0 } else { 0.0 }),
            mark,
            labels: Anim::fixed(1.0),
            sel: 0,
            keyed: false,
            drag: None,
            rail: false,
            bubble: None,
            bubble_a: Anim::fixed(0.0),
            icons: HashMap::new(),
            fog: Fog::default(),
            hits: Vec::new(),
            letters: Vec::new(),
            max_scroll: 0.0,
            hover: None,
        }));
        self.damage_all();
    }

    pub fn close_register(&mut self, now: u64, launching: bool) {
        let ms = self.anim_ms(if launching { 260 } else { 420 });
        let Some(r) = &mut self.register else { return };
        if r.closing {
            return;
        }
        r.closing = true;
        r.launching = launching;
        r.born = now;
        r.shown.go(0.0, now, ms, anim::EXIT);
        self.damage_all();
    }

    /// Je Bild: true, solange sich etwas bewegt
    pub(super) fn register_tick(&mut self, now: u64) -> bool {
        let Some(r) = &self.register else { return false };
        if r.closing && !r.shown.running(now) {
            self.register = None;
            self.damage_all();
            return true;
        }
        let n = self.apps.len() as u64;
        let run = r.shown.running(now)
            || now < r.born + 12 * n + 600
            || r.springs.running(now)
            || r.scroll.running(now)
            || r.pan.0.running(now)
            || r.pan.1.running(now)
            || r.hive.running(now)
            || r.mark.running(now)
            || r.labels.running(now)
            || r.bubble_a.running(now);
        if run {
            self.damage_all();
        }
        run
    }

    /// Der Schleier deckt alles ab: darunter muss nichts gezeichnet werden
    pub(super) fn register_covers(&self, now: u64) -> bool {
        self.register.as_ref().is_some_and(|r| r.fog.ready() && !r.closing && r.shown.value(now) >= 0.999 && !r.shown.running(now))
    }

    // ------------------------------------------------------------------ Maße

    /// Bereich der Symbole: unter Suchfeld und Umschalter, über dem Dock
    fn reg_area(&self) -> Rect {
        let top = self.bar_h() + self.px(84.0);
        let dock = self.dock_rect();
        let bottom = if dock.is_empty() { self.h - self.px(24.0) } else { dock.y - self.px(18.0) };
        let side = self.px(48.0).max(self.w / 14);
        Rect::new(side, top, (self.w - 2 * side).max(1), (bottom - top).max(1))
    }

    fn reg_search_rect(&self) -> Rect {
        let a = self.reg_area();
        Rect::new(a.x, self.bar_h() + self.px(26.0), self.px(280.0), self.px(38.0))
    }

    fn reg_switch_rect(&self) -> Rect {
        let a = self.reg_area();
        let (w, h) = (self.px(4.0 * 44.0 + 6.0), self.px(38.0));
        Rect::new(a.right() - w, self.bar_h() + self.px(26.0), w, h)
    }

    fn reg_rail(&self) -> Rect {
        let a = self.reg_area();
        Rect::new(a.right() - self.px(26.0), a.y, self.px(26.0), a.h)
    }

    /// Mitte des Register-Knopfs im Dock (Start- und Zielpunkt der Symbole)
    fn reg_origin(&self) -> (f32, f32) {
        let r = self.dock_items().into_iter().find(|i| i.kind == BarKind::Register).map(|i| i.rect);
        let r = r.unwrap_or(Rect::new(self.w / 2, self.h, 0, 0));
        ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32)
    }

    fn reg_visible(&self, r: &Register) -> Vec<usize> {
        let q = r.query.trim().to_lowercase();
        let mut v: Vec<usize> = (0..self.apps.len())
            .filter(|&i| {
                let a = &self.apps[i];
                q.is_empty() || a.name.to_lowercase().contains(&q) || a.keywords.to_lowercase().contains(&q) || a.id.to_lowercase().contains(&q)
            })
            .collect();
        if !q.is_empty() {
            // Treffer am Wortanfang zuerst
            v.sort_by_key(|&i| (!self.apps[i].name.to_lowercase().starts_with(&q), self.apps[i].name.to_lowercase().find(&q).unwrap_or(99)));
        }
        v
    }

    fn reg_layout(&self, r: &Register, view: View) -> Lay {
        let a = self.reg_area();
        let s = self.s;
        let vis = self.reg_visible(r);
        let size = view.icon() * s;
        let mut cells = Vec::new();
        let mut heads = Vec::new();
        let mut height = 0.0;
        match view {
            View::Tiles => {
                let (cw, ch) = (128.0 * s, 118.0 * s);
                let cols = ((a.w as f32 / cw).floor() as usize).max(1);
                let x0 = a.x as f32 + (a.w as f32 - cols as f32 * cw) / 2.0;
                for (n, &i) in vis.iter().enumerate() {
                    let (c, row) = (n % cols, n / cols);
                    cells.push((i, x0 + (c as f32 + 0.5) * cw, a.y as f32 + 8.0 * s + row as f32 * ch + size / 2.0, size));
                }
                height = 8.0 * s + vis.len().div_ceil(cols) as f32 * ch;
            }
            View::List => {
                let w = (a.w as f32 - 80.0 * s).min(720.0 * s);
                let x0 = a.x as f32 + (a.w as f32 - w) / 2.0;
                let mut y = a.y as f32;
                let mut last = None;
                let mut by_name = vis.clone();
                if r.query.trim().is_empty() {
                    by_name.sort_by_key(|&i| self.apps[i].name.to_lowercase());
                }
                for i in by_name {
                    let c = self.apps[i].name.chars().next().map(|c| c.to_uppercase().next().unwrap_or(c)).unwrap_or('#');
                    let c = if c.is_alphabetic() { c } else { '#' };
                    if last != Some(c) && r.query.trim().is_empty() {
                        last = Some(c);
                        heads.push((c.to_string(), x0 + 6.0 * s, y));
                        y += 34.0 * s;
                    }
                    cells.push((i, x0 + 8.0 * s + size / 2.0, y + 26.0 * s, size));
                    y += 52.0 * s;
                }
                height = y - a.y as f32;
            }
            View::Topics => {
                let cols = if a.w as f32 > 900.0 * s { 3 } else { 2 };
                let gap = 28.0 * s;
                let sw = (a.w as f32 - gap * (cols - 1) as f32) / cols as f32;
                let per = ((sw / (96.0 * s)).floor() as usize).max(1);
                let cell = sw / per as f32;
                let mut colh = vec![0.0f32; cols];
                for (t, name) in TOPICS.iter().enumerate() {
                    let mine: Vec<usize> = vis.iter().copied().filter(|&i| topic(&self.apps[i]) == t).collect();
                    if mine.is_empty() {
                        continue;
                    }
                    let c = (0..cols).min_by(|&x, &y| colh[x].total_cmp(&colh[y])).unwrap_or(0);
                    let x = a.x as f32 + c as f32 * (sw + gap);
                    let y = a.y as f32 + colh[c];
                    heads.push((name.to_string(), x + 6.0 * s, y));
                    for (n, &i) in mine.iter().enumerate() {
                        let (col, row) = (n % per, n / per);
                        cells.push((i, x + (col as f32 + 0.5) * cell, y + 40.0 * s + row as f32 * 96.0 * s + size / 2.0, size));
                    }
                    colh[c] += 40.0 * s + mine.len().div_ceil(per) as f32 * 96.0 * s + 22.0 * s;
                }
                height = colh.into_iter().fold(0.0, f32::max);
            }
            View::Hive => {
                let (cx, cy) = (a.x as f32 + a.w as f32 / 2.0, a.y as f32 + a.h as f32 / 2.0);
                let d = 96.0 * s;
                for (&i, (q, rr)) in vis.iter().zip(hex_spiral(vis.len())) {
                    let x = cx + (q as f32 + rr as f32 / 2.0) * d;
                    let y = cy + rr as f32 * d * 0.866;
                    cells.push((i, x, y, size));
                }
            }
        }
        Lay { cells, heads, height }
    }

    /// Verschiebung von Inhalts- zu Bildschirmkoordinaten
    fn reg_offset(&self, r: &Register, now: u64) -> (f32, f32) {
        if r.view == View::Hive {
            (r.pan.0.value(now), r.pan.1.value(now))
        } else {
            (0.0, -r.scroll.pos(now))
        }
    }

    /// Lupe der Wabenansicht: groß in der Mitte, klein am Rand
    fn hive_zoom(&self, x: f32, y: f32) -> f32 {
        let a = self.reg_area();
        let (cx, cy) = (a.x as f32 + a.w as f32 / 2.0, a.y as f32 + a.h as f32 / 2.0);
        let rad = (a.w.min(a.h) as f32 * 0.55).max(1.0);
        let d = ((x - cx) / 1.35).hypot(y - cy) / rad;
        (1.2 - d * d * 0.75).clamp(0.32, 1.2)
    }

    fn reg_icon<'a>(&self, cache: &'a mut HashMap<String, Image>, i: usize) -> &'a Image {
        let app = &self.apps[i];
        cache.entry(app.id.clone()).or_insert_with(|| {
            let sz = self.px(96.0);
            let mut img = Image::new(sz, sz);
            apps::draw_icon(&mut img.canvas(), self.fonts.bold(), &app.icon, &app.name, app.image.as_deref(), 0, 0, sz);
            img
        })
    }

    // ------------------------------------------------------------------ Ansicht wechseln

    fn reg_set_view(&mut self, v: View, now: u64) {
        let ms = self.anim_ms(520);
        let Some(mut r) = self.register.take() else { return };
        if r.view != v {
            // Symbole bleiben, wo sie sind, und federn von dort an den neuen Platz
            let (ox, oy) = self.reg_offset(&r, now);
            for i in 0..self.apps.len() {
                let id = &self.apps[i].id;
                for (k, o) in [("x", ox), ("y", oy)] {
                    let key = format!("{k}{id}");
                    if let Some(val) = r.springs.get(&key, now) {
                        r.springs.start(&key, val + o, val + o, now, ms, anim::SPRING);
                    }
                }
            }
            r.view = v;
            r.scroll.set(0.0);
            r.pan = (Anim::fixed(0.0), Anim::fixed(0.0));
            r.hive.go(if v == View::Hive { 1.0 } else { 0.0 }, now, ms, anim::FLUID);
            r.mark.go(v.index() as f32, now, self.anim_ms(440), anim::SPRING);
            r.labels = Anim::fixed(0.0);
            r.labels.go(1.0, now + ms / 3, ms, anim::FLUID);
            r.sel = 0;
            self.settings.set("register.view", v.key());
            self.save_settings();
        }
        self.register = Some(r);
        self.damage_all();
    }

    fn reg_launch(&mut self, i: usize, now: u64) {
        let exec = self.apps[i].exec.clone();
        self.actions.push(Action::Launch(exec));
        self.close_register(now, true);
    }

    // ------------------------------------------------------------------ Eingabe

    /// Taste bei offenem Register. true = verbraucht.
    pub(super) fn register_key(&mut self, key: Key, now: u64) -> bool {
        if !self.register_open() {
            return false;
        }
        let Some(mut r) = self.register.take() else { return false };
        let vis = self.reg_layout(&r, r.view).cells.iter().map(|c| c.0).collect::<Vec<_>>();
        let cols = match r.view {
            View::Tiles => ((self.reg_area().w as f32 / (128.0 * self.s)).floor() as usize).max(1),
            _ => 1,
        };
        let mut view = None;
        let mut launch = None;
        let mut close = false;
        match key {
            Key::Escape if !r.query.is_empty() => r.query.clear(),
            Key::Escape => close = true,
            Key::Enter => launch = vis.get(r.sel).copied(),
            Key::Tab => view = Some(VIEWS[(r.view.index() + 1) % VIEWS.len()]),
            Key::Backspace => {
                r.query.pop();
                r.sel = 0;
            }
            Key::Left => {
                r.sel = r.sel.saturating_sub(1);
                r.keyed = true;
            }
            Key::Right => {
                r.sel = (r.sel + 1).min(vis.len().saturating_sub(1));
                r.keyed = true;
            }
            Key::Up => {
                r.sel = r.sel.saturating_sub(cols);
                r.keyed = true;
            }
            Key::Down => {
                r.sel = (r.sel + cols).min(vis.len().saturating_sub(1));
                r.keyed = true;
            }
            Key::Char(c) if !self.mods.ctrl && !self.mods.logo && !c.is_control() => {
                if r.query.chars().count() < 40 {
                    r.query.push(c);
                }
                r.sel = 0;
                r.keyed = true;
                r.scroll.set(0.0);
            }
            _ => {}
        }
        self.register = Some(r);
        if let Some(v) = view {
            self.reg_set_view(v, now);
        }
        if let Some(i) = launch {
            self.reg_launch(i, now);
        } else if close {
            self.close_register(now, false);
        }
        self.damage_all();
        true
    }

    pub(super) fn register_wheel(&mut self, dx: f32, dy: f32) -> bool {
        if !self.register_open() {
            return false;
        }
        let (now, smooth) = (self.now(), self.settings.bool("anim.enabled"));
        let lim = self.hive_limit();
        if let Some(r) = &mut self.register {
            if r.view == View::Hive {
                let (x, y) = (r.pan.0.to - dx * 40.0, r.pan.1.to - dy * 40.0);
                let ms = if smooth { 260 } else { 0 };
                r.pan.0.go(x.clamp(-lim.0, lim.0), now, ms, anim::GLIDE);
                r.pan.1.go(y.clamp(-lim.1, lim.1), now, ms, anim::GLIDE);
            } else {
                let max = r.max_scroll;
                r.scroll.scroll(dy * 48.0 * self.s, max, now, smooth);
            }
        }
        self.damage_all();
        true
    }

    fn hive_limit(&self) -> (f32, f32) {
        let n = self.apps.len() as f32;
        let rings = ((n / 3.0).sqrt()).ceil().max(1.0);
        (rings * 96.0 * self.s, rings * 96.0 * self.s * 0.866)
    }

    pub(super) fn register_motion(&mut self, x: f32, y: f32) -> bool {
        if self.register.is_none() {
            return false;
        }
        let now = self.now();
        let lim = self.hive_limit();
        let rail_hit = self.register.as_ref().is_some_and(|r| r.rail);
        if rail_hit {
            self.reg_jump(y, now);
            return true;
        }
        let Some(r) = &mut self.register else { return false };
        if let Some((lx, ly, moved)) = r.drag {
            let (dx, dy) = (x - lx, y - ly);
            let moved = moved + dx.abs() + dy.abs();
            r.drag = Some((x, y, moved));
            if moved > 6.0 {
                if r.view == View::Hive {
                    let (px, py) = (r.pan.0.value(now) + dx, r.pan.1.value(now) + dy);
                    r.pan = (Anim::fixed(px.clamp(-lim.0 * 1.2, lim.0 * 1.2)), Anim::fixed(py.clamp(-lim.1 * 1.2, lim.1 * 1.2)));
                } else {
                    let p = (r.scroll.pos(now) - dy).clamp(0.0, r.max_scroll.max(0.0));
                    r.scroll.set(p);
                }
            }
            self.damage_all();
            return true;
        }
        let hover = r.hits.iter().rev().find(|(_, h)| h.contains(x as i32, y as i32)).map(|h| h.0);
        if hover != r.hover {
            r.hover = hover;
            self.damage_all();
        }
        true
    }

    /// Buchstabenleiste: zum ersten Eintrag ab diesem Buchstaben springen
    fn reg_jump(&mut self, y: f32, now: u64) {
        let rail = self.reg_rail();
        let smooth = self.settings.bool("anim.enabled");
        let Some(r) = &mut self.register else { return };
        let abc: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
        let step = rail.h as f32 / abc.len() as f32;
        let i = (((y - rail.y as f32) / step).floor() as i32).clamp(0, abc.len() as i32 - 1) as usize;
        let c = abc[i];
        if r.bubble != Some(c) {
            r.bubble = Some(c);
            let to = r.letters.iter().find(|(l, _)| *l >= c).or(r.letters.last()).map(|l| l.1);
            if let Some(to) = to {
                let d = to.min(r.max_scroll.max(0.0)) - r.scroll.pos(now);
                r.scroll.scroll(d, r.max_scroll, now, smooth);
            }
        }
        r.bubble_a.go(1.0, now, 160, anim::FLUID);
        self.damage_all();
    }

    /// Klick bei offenem Register. true = verbraucht.
    pub(super) fn register_button(&mut self, code: u16, pressed: bool, now: u64) -> bool {
        if !self.register_open() {
            return false;
        }
        // Kontextmenü einer App im Register offen: die Klicks gehören dem Menü, nicht dem Register
        if matches!(self.overlay, Overlay::Menu { which: dock::CTX, .. }) && matches!(&self.ctx, Some((dock::Ctx::Register(_), _, _))) {
            return false;
        }
        let (x, y) = self.pointer;
        let (xi, yi) = (x as i32, y as i32);
        // Ins Dock geklickt: Register schließen, der Klick wirkt dort ganz normal
        let dock = self.dock_rect();
        if pressed && dock.contains(xi, yi) {
            let on_button = self.dock_items().into_iter().any(|i| i.kind == BarKind::Register && i.rect.contains(xi, yi));
            if on_button && code != 0x110 {
                return true;
            }
            self.close_register(now, false);
            return on_button;
        }
        // Rechtsklick auf eine App: Kontextmenü (Deinstallieren, Dateispeicherort öffnen)
        if code == 0x111 {
            if pressed {
                let hit = self.register.as_ref().and_then(|r| r.hits.iter().rev().find(|(_, h)| h.contains(xi, yi)).map(|h| h.0));
                if let Some(i) = hit {
                    let id = self.apps[i].id.clone();
                    self.open_context(dock::Ctx::Register(id), xi, yi, now);
                }
            }
            return true;
        }
        if code != 0x110 {
            return true;
        }
        if pressed {
            let sw = self.reg_switch_rect();
            if sw.contains(xi, yi) {
                let k = ((x - sw.x as f32 - self.px(3.0) as f32) / self.px(44.0) as f32).floor().clamp(0.0, 3.0) as usize;
                self.reg_set_view(VIEWS[k], now);
                return true;
            }
            if self.reg_search_rect().contains(xi, yi) {
                return true;
            }
            let list = self.register.as_ref().is_some_and(|r| r.view == View::List && r.query.trim().is_empty());
            if list && self.reg_rail().contains(xi, yi) {
                if let Some(r) = &mut self.register {
                    r.rail = true;
                }
                self.reg_jump(y, now);
                return true;
            }
            if let Some(r) = &mut self.register {
                r.drag = Some((x, y, 0.0));
            }
            return true;
        }
        // Loslassen
        let lim = self.hive_limit();
        let ms = self.anim_ms(420);
        let Some(r) = &mut self.register else { return true };
        if std::mem::take(&mut r.rail) {
            r.bubble_a.go(0.0, now, 260, anim::EXIT);
            self.damage_all();
            return true;
        }
        // Gedrückt wurde woanders: auf dem Knopf im Dock (der es gerade geöffnet hat), im Suchfeld
        // oder am Umschalter. Dieses Loslassen ist kein Klick ins Leere.
        let Some((_, _, moved)) = r.drag.take() else { return true };
        if r.view == View::Hive {
            // Zurück in den erlaubten Bereich federn
            let (px, py) = (r.pan.0.value(now), r.pan.1.value(now));
            r.pan.0.go(px.clamp(-lim.0, lim.0), now, ms, anim::SPRING);
            r.pan.1.go(py.clamp(-lim.1, lim.1), now, ms, anim::SPRING);
        }
        if moved > 6.0 {
            self.damage_all();
            return true;
        }
        let hit = r.hits.iter().rev().find(|(_, h)| h.contains(xi, yi)).map(|h| h.0);
        match hit {
            Some(i) => self.reg_launch(i, now),
            None => self.close_register(now, false),
        }
        true
    }

    // ------------------------------------------------------------------ Zeichnen

    /// Schleier unter Leiste und Dock
    pub(super) fn draw_register_back(&mut self, cv: &mut Canvas, now: u64) {
        let Some(r) = &mut self.register else { return };
        if !r.fog.ensure(cv) {
            self.damage_all();
            return;
        }
        let t = r.shown.value(now).clamp(0.0, 1.0);
        r.fog.draw(cv, t);
    }

    pub(super) fn draw_register(&mut self, cv: &mut Canvas, now: u64) {
        let Some(mut r) = self.register.take() else { return };
        // Der Schleier ist auch im hellen Modus dunkel
        let _ink = lucent_ui::pack::use_ink(Color::WHITE);
        if !r.fog.ready() {
            self.register = Some(r);
            return;
        }
        let s = self.s;
        let area = self.reg_area();
        let lay = self.reg_layout(&r, r.view);
        r.max_scroll = (lay.height - area.h as f32 + 24.0 * s).max(0.0);
        r.letters = lay.heads.iter().filter_map(|h| h.0.chars().next().map(|c| (c, h.2 - area.y as f32))).collect();
        let (ox, oy) = self.reg_offset(&r, now);
        let origin = self.reg_origin();
        let ms = self.anim_ms(520);
        let chrome = r.shown.value(now).clamp(0.0, 1.0);
        let hive = r.hive.value(now).clamp(0.0, 1.0);
        let labels = r.labels.value(now).clamp(0.0, 1.0);
        let flying = r.shown.running(now) || r.closing || now < r.born + 12 * self.apps.len() as u64 + 600;
        let clip = cv.clip();
        if !flying && r.view != View::Hive {
            cv.set_clip(clip.intersect(&Rect::new(0, area.y - self.px(6.0), self.w, area.h + self.px(12.0))));
        }
        // Überschriften (Buchstaben, Themen)
        if let (Some(b), true) = (self.fonts.bold(), r.view != View::Tiles && r.view != View::Hive) {
            let size = if r.view == View::List { 15.0 * s } else { 16.0 * s };
            let col = if r.view == View::List { Color::rgb(0xC9, 0xC3, 0xFF) } else { Color::WHITE };
            for (t, x, y) in &lay.heads {
                b.draw(cv, *x, *y + oy + 20.0 * s, t, size, col.with_alpha(chrome * labels));
            }
        }
        // Symbole: aus dem Dock heraus, federnd an ihren Platz
        let mut hits = Vec::new();
        let visible: std::collections::HashSet<usize> = lay.cells.iter().map(|c| c.0).collect();
        let order: Vec<(usize, f32, f32, f32)> = lay.cells.clone();
        for (n, (i, tx, ty, tz)) in order.into_iter().enumerate() {
            let id = self.apps[i].id.clone();
            let x = r.springs.to(&format!("x{id}"), tx, now, ms, anim::SPRING);
            let y = r.springs.to(&format!("y{id}"), ty, now, ms, anim::SPRING);
            let hot = r.hover == Some(i) && !r.closing;
            let z = r.springs.to(&format!("z{id}"), tz * if hot { 1.1 } else { 1.0 }, now, self.anim_ms(300), anim::SPRING);
            // Gestaffelt: jedes Symbol startet etwas nach dem vorigen
            let delay = (n as u64 * 12).min(360);
            let f = if r.closing { r.shown.value(now) } else { r.shown.value(now.saturating_sub(delay)) };
            let f = f.max(0.0);
            let (mut sx, mut sy) = (x + ox, y + oy);
            let mut size = z;
            if hive > 0.0 {
                size *= 1.0 + (self.hive_zoom(sx, sy) - 1.0) * hive;
            }
            if r.launching {
                size *= 1.0 + (1.0 - f) * 0.25;
            } else {
                sx = origin.0 + (sx - origin.0) * f;
                sy = origin.1 + (sy - origin.1) * f;
                size *= f;
            }
            let alpha = if r.launching { f } else { (f * 3.0).min(1.0) };
            if size < 2.0 || alpha <= 0.01 {
                continue;
            }
            let rect = Rect::new((sx - size / 2.0).round() as i32, (sy - size / 2.0).round() as i32, size.round() as i32, size.round() as i32);
            if !rect.inset(-self.px(60.0)).overlaps(&cv.clip()) {
                hits.push((i, rect));
                continue;
            }
            // Auswahl per Tastatur
            if r.keyed && lay.cells.get(r.sel).is_some_and(|c| c.0 == i) {
                let m = self.px(8.0);
                let sel = Rect::new(rect.x - m, rect.y - m, rect.w + 2 * m, rect.h + 2 * m);
                cv.fill_rrect(sel, 16.0 * s, &Paint::Solid(Color::WHITE.with_alpha(0.16 * alpha)), true);
                cv.stroke_rrect(sel, 16.0 * s, 1.5, &Paint::Solid(Color::WHITE.with_alpha(0.45 * alpha)), true);
            }
            let img = self.reg_icon(&mut r.icons, i);
            cv.draw_image_scaled(img, rect, alpha);
            hits.push((i, rect));
            // Beschriftung
            let Some(font) = self.fonts.ui() else { continue };
            let name = &self.apps[i].name;
            let la = alpha * labels * chrome;
            match r.view {
                View::Tiles | View::Topics if !r.launching => {
                    let ls = if r.view == View::Tiles { 13.0 * s } else { 12.0 * s };
                    let max = if r.view == View::Tiles { 118.0 * s } else { 90.0 * s };
                    let t = font.ellipsize(name, ls, max);
                    let w = font.measure(&t, ls);
                    font.draw(cv, sx - w / 2.0, sy + size / 2.0 + 18.0 * s, &t, ls, Color::WHITE.with_alpha(la));
                }
                View::List if !r.launching => {
                    let ls = 17.0 * s;
                    font.draw(cv, sx + size / 2.0 + 16.0 * s, sy + font.ascent(ls) * 0.36, name, ls, Color::WHITE.with_alpha(la));
                }
                View::Hive if hot => {
                    let ls = 14.0 * s;
                    let w = font.measure(name, ls);
                    font.draw(cv, sx - w / 2.0, sy + size / 2.0 + 20.0 * s, name, ls, Color::WHITE.with_alpha(la));
                }
                _ => {}
            }
        }
        // Ausgeblendete Apps schrumpfen weg (Suche)
        for i in 0..self.apps.len() {
            if visible.contains(&i) {
                continue;
            }
            let id = self.apps[i].id.clone();
            let Some(z) = r.springs.get(&format!("z{id}"), now) else { continue };
            let z = if r.springs.get(&format!("z{id}"), now).is_some() { r.springs.to(&format!("z{id}"), 0.0, now, self.anim_ms(240), anim::EXIT) } else { z };
            if z < 2.0 {
                continue;
            }
            let (x, y) = (r.springs.get(&format!("x{id}"), now).unwrap_or(0.0) + ox, r.springs.get(&format!("y{id}"), now).unwrap_or(0.0) + oy);
            let rect = Rect::new((x - z / 2.0) as i32, (y - z / 2.0) as i32, z as i32, z as i32);
            let img = self.reg_icon(&mut r.icons, i);
            cv.draw_image_scaled(img, rect, (z / (r.view.icon() * s)).clamp(0.0, 1.0) * chrome);
        }
        cv.set_clip(clip);
        if visible.is_empty() && !r.query.is_empty() {
            if let Some(f) = self.fonts.ui() {
                let (t, ls) = ("Keine App gefunden", 16.0 * s);
                f.draw(cv, area.x as f32 + (area.w as f32 - f.measure(t, ls)) / 2.0, area.y as f32 + area.h as f32 * 0.35, t, ls, Color::rgba(222, 218, 245, chrome));
            }
        }
        r.hits = hits;
        self.draw_register_chrome(cv, &mut r, chrome, now);
        self.register = Some(r);
    }

    /// Suchfeld, Umschalter und Buchstabenleiste
    fn draw_register_chrome(&mut self, cv: &mut Canvas, r: &mut Register, t: f32, now: u64) {
        if t <= 0.01 {
            return;
        }
        let s = self.s;
        let a = t.min(1.0);
        let slide = ((1.0 - t) * self.px(-14.0) as f32) as i32;
        // Suchfeld
        let sr = self.reg_search_rect().translate(0, slide);
        let rad = sr.h as f32 / 2.0;
        cv.fill_rrect(sr, rad, &Paint::Solid(Color::WHITE.with_alpha(if r.query.is_empty() { 0.12 } else { 0.17 } * a)), true);
        let edge = if r.query.is_empty() { Color::WHITE.with_alpha(0.14 * a) } else { self.pal.accent.with_alpha(0.8 * a) };
        cv.stroke_rrect(sr, rad, 1.0, &Paint::Solid(edge), true);
        let isz = self.px(17.0);
        self.icons.draw(cv, Icon::Search, sr.x + self.px(13.0), sr.y + (sr.h - isz) / 2, isz, Color::WHITE.with_alpha(0.85 * a));
        if let Some(f) = self.fonts.ui() {
            let ls = 15.0 * s;
            let base = sr.y as f32 + sr.h as f32 / 2.0 + (f.ascent(ls) + f.descent(ls)) / 2.0;
            let tx = (sr.x + self.px(40.0)) as f32;
            let end = if r.query.is_empty() {
                f.draw(cv, tx, base, "Apps suchen", ls, Color::rgba(214, 210, 240, 0.8 * a));
                tx
            } else {
                let q = f.ellipsize(&r.query, ls, (sr.w - self.px(56.0)) as f32);
                f.draw(cv, tx, base, &q, ls, Color::WHITE.with_alpha(a))
            };
            // Einfügemarke atmet sanft
            let blink = 0.55 + 0.45 * ((now as f32 / 170.0).cos());
            if !r.query.is_empty() {
                cv.fill_rect(Rect::new(end as i32 + 1, (base - f.ascent(ls)) as i32 + 1, self.px(2.0).max(1), (f.ascent(ls) - f.descent(ls)) as i32 - 2), self.pal.accent.with_alpha(blink * a));
            }
        }
        // Umschalter mit gleitender Markierung
        let sw = self.reg_switch_rect().translate(0, slide);
        cv.fill_rrect(sw, 12.0 * s, &Paint::Solid(Color::WHITE.with_alpha(0.12 * a)), true);
        let m = r.mark.value(now);
        let bw = self.px(44.0);
        let mk = Rect::new(sw.x + self.px(3.0) + (m * bw as f32).round() as i32, sw.y + self.px(3.0), bw, sw.h - self.px(6.0));
        cv.fill_rrect(mk, 9.0 * s, &Paint::Solid(Color::WHITE.with_alpha(0.26 * a)), true);
        for (k, v) in VIEWS.iter().enumerate() {
            let b = Rect::new(sw.x + self.px(3.0) + k as i32 * bw, sw.y + self.px(3.0), bw, sw.h - self.px(6.0));
            self.draw_view_icon(cv, *v, b, Color::WHITE.with_alpha(a));
        }
        // Buchstabenleiste der Liste
        if r.view == View::List && r.query.trim().is_empty() {
            let rail = self.reg_rail();
            let abc: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
            let step = rail.h as f32 / abc.len() as f32;
            let have: Vec<char> = r.letters.iter().map(|l| l.0).collect();
            let near = r.bubble.filter(|_| r.rail).and_then(|b| abc.iter().position(|c| *c == b));
            let la = r.labels.value(now).clamp(0.0, 1.0) * a;
            if let Some(f) = self.fonts.ui() {
                for (k, c) in abc.iter().enumerate() {
                    // Buchstaben nahe am Finger wachsen und rücken zur Seite (wie ein Dock)
                    let d = near.map_or(9, |n| (n as i32 - k as i32).abs());
                    let lift = if d < 4 { (4 - d) as f32 } else { 0.0 };
                    let ls = 11.0 * s * (1.0 + lift * 0.14);
                    let txt = c.to_string();
                    let w = f.measure(&txt, ls);
                    let x = rail.x as f32 + (rail.w as f32 - w) / 2.0 - lift * 5.0 * s;
                    let y = rail.y as f32 + (k as f32 + 0.5) * step + f.ascent(ls) * 0.36;
                    let col = if have.contains(c) { Color::rgb(0xC9, 0xC3, 0xFF) } else { Color::WHITE.with_alpha(0.3) };
                    f.draw(cv, x, y, &txt, ls, col.mul_alpha(la));
                }
            }
            let ba = r.bubble_a.value(now).clamp(0.0, 1.0);
            if let (Some(c), Some(b), true) = (r.bubble, self.fonts.bold(), ba > 0.01) {
                let (px, py) = self.pointer;
                let ls = 42.0 * s;
                let txt = c.to_string();
                let w = b.measure(&txt, ls);
                let y = py.clamp(rail.y as f32 + ls, rail.bottom() as f32);
                b.draw(cv, rail.x as f32 - 46.0 * s - w / 2.0, y + ls * 0.36, &txt, ls, Color::WHITE.with_alpha(ba * a));
                let _ = px;
            }
        }
    }

    /// Kleine Symbole des Umschalters
    fn draw_view_icon(&mut self, cv: &mut Canvas, v: View, b: Rect, c: Color) {
        let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
        let u = self.px(1.0).max(1);
        match v {
            View::Tiles => {
                let q = self.px(6.0);
                for (dx, dy) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
                    let r = Rect::new(cx + dx * (q + u) + if dx == 0 { u } else { 0 }, cy + dy * (q + u) + if dy == 0 { u } else { 0 }, q, q);
                    cv.fill_rrect(r, 2.0 * self.s, &Paint::Solid(c), true);
                }
            }
            View::List => {
                let w = self.px(14.0);
                for k in -1..=1 {
                    let y = cy + k * self.px(5.0);
                    cv.fill_circle((cx - w / 2 - self.px(2.0)) as f32, y as f32, 1.3 * self.s, c);
                    cv.fill_rrect(Rect::new(cx - w / 2 + self.px(2.0), y - u, w, 2 * u), u as f32, &Paint::Solid(c), true);
                }
            }
            View::Topics => {
                let sz = self.px(17.0);
                self.icons.draw(cv, Icon::Folder, cx - sz / 2, cy - sz / 2, sz, c);
            }
            View::Hive => {
                let d = 5.5 * self.s;
                cv.fill_circle(cx as f32, cy as f32, 2.4 * self.s, c);
                for k in 0..6 {
                    let a = k as f32 * std::f32::consts::TAU / 6.0;
                    cv.fill_circle(cx as f32 + d * a.cos(), cy as f32 + d * a.sin(), 2.0 * self.s, c);
                }
            }
        }
    }

    /// Symbol im Dock: durchsichtig, nur das Raster; leuchtet, solange das Register offen ist
    pub(super) fn draw_register_button(&mut self, cv: &mut Canvas, x: i32, y: i32, sz: i32) {
        let dot = sz as f32 * 0.07;
        let gap = sz as f32 * 0.2;
        let (cx, cy) = (x as f32 + sz as f32 / 2.0, y as f32 + sz as f32 / 2.0);
        for j in -1..=1 {
            for i in -1..=1 {
                cv.fill_circle(cx + i as f32 * gap, cy + j as f32 * gap, dot, Color::WHITE.with_alpha(0.95));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waben_spirale() {
        let p = hex_spiral(19);
        assert_eq!(p.len(), 19);
        assert_eq!(p[0], (0, 0));
        // Erster Ring: sechs Nachbarn im Abstand 1, alle verschieden
        let ring: std::collections::HashSet<_> = p[1..7].iter().collect();
        assert_eq!(ring.len(), 6);
        for (q, r) in &p[1..7] {
            assert_eq!((q.abs() + r.abs() + (q + r).abs()) / 2, 1);
        }
        let all: std::collections::HashSet<_> = p.iter().collect();
        assert_eq!(all.len(), 19, "keine Wabe doppelt");
    }

    #[test]
    fn themen() {
        let a = |id: &str, name: &str, kw: &str, cat: &str| App { id: id.into(), name: name.into(), exec: "x".into(), icon: id.into(), keywords: kw.into(), pinned: false, wmclass: String::new(), image: None, category: cat.into(), source: None, package: None, flatpak: None };
        assert_eq!(TOPICS[topic(&a("box-steam", "Steam", "", ""))], "Spiele");
        assert_eq!(TOPICS[topic(&a("box-x", "Zen", "", "network webbrowser"))], "Internet");
        assert_eq!(TOPICS[topic(&a("box-com.spotify.Client", "Spotify", "music", ""))], "Medien");
        assert_eq!(TOPICS[topic(&a("notizen", "Notizen", "", ""))], "Büro");
        assert_eq!(TOPICS[topic(&a("settings", "Einstellungen", "", ""))], "System");
        assert_eq!(TOPICS[topic(&a("rechner", "Rechner", "", ""))], "Werkzeuge");
    }

    #[test]
    fn auf_und_zu() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.open_register(0);
        assert!(d.register_open());
        assert!(d.register_key(Key::Char('t'), 10));
        assert_eq!(d.register.as_ref().unwrap().query, "t");
        d.register_key(Key::Escape, 20);
        assert!(d.register.as_ref().unwrap().query.is_empty(), "Escape leert erst die Suche");
        d.register_key(Key::Escape, 30);
        assert!(!d.register_open(), "dann schließt es");
        let mut t = 30;
        while d.register.is_some() && t < 5000 {
            t += 16;
            d.register_tick(t);
        }
        assert!(d.register.is_none());
    }

    #[test]
    fn klicks() {
        const LEFT: u16 = 0x110;
        const RIGHT: u16 = 0x111;
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        let mid = |r: Rect| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        let knob = mid(d.dock_items().into_iter().find(|i| i.kind == BarKind::Register).unwrap().rect);
        let mut now = 1000;
        let mut click = |d: &mut Desktop, at: (f32, f32), code: u16| {
            d.pointer = (at.0 as _, at.1 as _);
            d.button(code, true, now);
            d.button(code, false, now + 80);
            now += 1000;
            d.register_tick(now);
        };
        click(&mut d, knob, RIGHT);
        assert!(!d.register_open(), "Rechtsklick öffnet nicht");
        click(&mut d, knob, LEFT);
        assert!(d.register_open(), "bleibt nach dem Loslassen offen");
        click(&mut d, knob, RIGHT);
        assert!(d.register_open(), "Rechtsklick schließt auch nicht");
        let at = mid(d.reg_search_rect());
        click(&mut d, at, LEFT);
        assert!(d.register_open(), "Klick ins Suchfeld");
        let sw = d.reg_switch_rect();
        click(&mut d, ((sw.x + sw.w - 8) as f32, (sw.y + sw.h / 2) as f32), LEFT);
        assert!(d.register_open(), "Klick auf den Umschalter");
        assert_eq!(d.register.as_ref().unwrap().view, View::Hive);
        click(&mut d, knob, LEFT);
        assert!(!d.register_open(), "zweiter Klick schließt");
        click(&mut d, knob, LEFT);
        assert!(d.register_open());
        click(&mut d, (6.0, 400.0), LEFT);
        assert!(!d.register_open(), "Klick ins Leere schließt");
    }

    #[test]
    fn ansicht_wird_gemerkt() {
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.open_register(0);
        d.register_key(Key::Tab, 10);
        assert_eq!(d.register.as_ref().unwrap().view, View::List);
        assert_eq!(d.settings.get("register.view"), "liste");
    }

    #[test]
    fn rechtsklick_oeffnet_kontextmenue() {
        const RIGHT: u16 = 0x111;
        let app = |id: &str, pkg: Option<&str>| App {
            id: id.into(), name: id.into(), exec: "x".into(), icon: id.into(), keywords: String::new(),
            pinned: false, wmclass: String::new(), image: None, category: String::new(),
            source: Some(format!("/data/box/apps/{id}.app")), package: pkg.map(String::from), flatpak: None,
        };
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.settings.set("anim.enabled", "false");
        d.apps = vec![app("box-firefox", Some("firefox")), app("box-steam", None)];
        d.open_register(0);
        // Ein Bild zeichnen, damit die Symbolflächen (hits) feststehen
        d.render(&mut Image::new(1280, 800).canvas(), Rect::new(0, 0, 1280, 800), 10);
        let r = d.register.as_ref().and_then(|r| r.hits.iter().find(|(i, _)| *i == 0).map(|h| h.1)).unwrap();
        d.pointer = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        d.button(RIGHT, true, 20);
        d.button(RIGHT, false, 30);
        assert!(matches!(&d.ctx, Some((dock::Ctx::Register(id), _, _)) if id == "box-firefox"), "Rechtsklick merkt die App im Kontext");
        assert!(matches!(d.overlay, Overlay::Menu { which: dock::CTX, .. }), "Kontextmenü ist offen");
    }

    #[test]
    fn kontextmenue_eintraege() {
        let app = |id: &str, pkg: Option<&str>, flat: Option<&str>, src: Option<&str>| App {
            id: id.into(), name: id.into(), exec: "x".into(), icon: id.into(), keywords: String::new(),
            pinned: false, wmclass: String::new(), image: None, category: String::new(),
            source: src.map(String::from), package: pkg.map(String::from), flatpak: flat.map(String::from),
        };
        let mut d = Desktop::new(1280, 800, "/nicht/da");
        d.apps = vec![
            app("box-firefox", Some("firefox"), None, Some("/data/box/apps/box-firefox.app")),
            app("box-spotify", None, Some("com.spotify.Client"), Some("/data/box/apps/box-spotify.app")),
            app("box-steam", None, None, Some("/data/box/apps/box-steam.app")),
            app("terminal", None, None, Some("/usr/share/lucent/apps/terminal.app")),
            app("settings", None, None, None),
        ];
        let labels = |d: &Desktop| d.menu_entries(dock::CTX).into_iter().map(|e| e.label).collect::<Vec<_>>();
        // Arch-Paket und Flatpak: deinstallierbar, daneben immer der Dateispeicherort
        for id in ["box-firefox", "box-spotify"] {
            d.ctx = Some((dock::Ctx::Register(id.into()), 10, 10));
            assert_eq!(labels(&d), ["Deinstallieren", "Dateispeicherort öffnen"], "{id}");
        }
        // Steam (kein Paket) und eigene App: nur der Dateispeicherort
        for id in ["box-steam", "terminal"] {
            d.ctx = Some((dock::Ctx::Register(id.into()), 10, 10));
            assert_eq!(labels(&d), ["Dateispeicherort öffnen"], "{id}");
        }
        // Eingebaute Ersatz-App ohne .app-Datei: gar kein Eintrag
        d.ctx = Some((dock::Ctx::Register("settings".into()), 10, 10));
        assert!(d.menu_entries(dock::CTX).is_empty());
    }

    /// Bei offenem Register blieb das Symbol im Dock groß, auch wenn die Maus längst weg war
    #[test]
    fn dock_symbol_wird_wieder_klein() {
        let mut d = Desktop::new(1920, 1080, "/gibt/es/nicht");
        d.settings.set("bar.style", "mac");
        let r = d.bar_items().iter().find(|i| i.kind == BarKind::Register).expect("Knopf im Dock").rect;
        d.pointer_motion((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        assert!(d.bar_hover.is_some());
        d.open_register(1);
        d.pointer_motion(900.0, 400.0);
        assert!(d.register_open() && d.bar_hover.is_none());
    }
}
