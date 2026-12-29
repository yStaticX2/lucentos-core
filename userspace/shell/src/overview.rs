//! Mission Control (alle Fenster auf einen Blick) und die Live-Vorschau über den Symbolen
//! in Dock und Leiste.

use super::*;
use std::collections::HashMap;
use std::sync::mpsc;

/// Vorschaubilder höchstens so oft erneuern (ms)
const REFRESH: u64 = 90;

pub(super) struct Thumb {
    /// Dieses Bild wurde verkleinert (hält es fest, damit der Vergleich sicher ist)
    src: Rc<Image>,
    img: Image,
    at: u64,
}

/// Verkleinert Fensterbilder nebenher. Ein scharfes Vorschaubild kostet bis zu 20 ms; so lange
/// stünden sonst Bild und Maus.
pub(super) struct Shrinker {
    ask: mpsc::Sender<(u32, Image, i32, i32)>,
    done: mpsc::Receiver<(u32, Image)>,
    /// Was gerade gerechnet wird
    busy: HashMap<u32, Rc<Image>>,
}

impl Shrinker {
    fn new() -> Shrinker {
        let (ask, jobs) = mpsc::channel::<(u32, Image, i32, i32)>();
        let (out, done) = mpsc::channel();
        std::thread::spawn(move || {
            lucent_ui::par::stay_alone();
            for (id, src, w, h) in jobs {
                if out.send((id, lucent_ui::wallpaper::cover(&src, w, h))).is_err() {
                    return;
                }
            }
        });
        Shrinker { ask, done, busy: HashMap::new() }
    }
}

/// `area` ohne die Rechtecke `covers`: wo noch etwas zu sehen ist
fn uncovered(area: Rect, covers: &[Rect]) -> Vec<Rect> {
    let mut left = vec![area];
    for c in covers {
        let mut next = Vec::new();
        for r in &left {
            let i = r.intersect(c);
            if i.is_empty() {
                next.push(*r);
                continue;
            }
            next.extend(
                [
                    Rect::new(r.x, r.y, r.w, i.y - r.y),
                    Rect::new(r.x, i.bottom(), r.w, r.bottom() - i.bottom()),
                    Rect::new(r.x, i.y, i.x - r.x, i.h),
                    Rect::new(i.right(), i.y, r.right() - i.right(), i.h),
                ]
                .into_iter()
                .filter(|r| !r.is_empty()),
            );
        }
        // Zu viele Schnipsel kosten mehr, als sie sparen
        if next.len() <= 8 {
            left = next;
        }
    }
    left
}

pub(super) struct Overview {
    anim: Anim,
    pub closing: bool,
    /// Fenster unter dem Zeiger oder per Pfeiltaste gewählt
    sel: Option<u32>,
    /// Zielplätze der Fensterinhalte
    cells: Vec<(u32, Rect)>,
}

pub(super) struct Peek {
    app: usize,
    anchor: Rect,
    anim: Anim,
    closing: bool,
}

/// Vorschau zeigen oder schließen, sobald der Zeiger lange genug ruht
pub(super) struct PeekWish {
    at: u64,
    show: Option<(usize, Rect)>,
}

fn mix(a: Rect, b: Rect, t: f32) -> Rect {
    let f = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
    let (x, y) = (f(a.x, b.x), f(a.y, b.y));
    Rect::new(x, y, (f(a.right(), b.right()) - x).max(1), (f(a.bottom(), b.bottom()) - y).max(1))
}

/// Größen in Reihen aufteilen, sodass alle möglichst groß in `area` passen
fn arrange(sizes: &[(i32, i32)], area: Rect, gap: i32, label: i32) -> Vec<Rect> {
    let n = sizes.len();
    let mut best: (f32, Vec<Rect>) = (-1.0, Vec::new());
    for rows in 1..=n {
        let per = n.div_ceil(rows);
        if rows > 1 && n.div_ceil(rows - 1) == per {
            continue;
        }
        let rows = n.div_ceil(per) as i32;
        let hr = (area.h - (rows - 1) * gap) / rows - label;
        if hr < 24 {
            break;
        }
        let (mut out, mut score) = (Vec::new(), 0.0);
        for (ri, row) in sizes.chunks(per).enumerate() {
            let k: Vec<f32> = row.iter().map(|s| (hr as f32 / s.1.max(1) as f32).min(1.0)).collect();
            let wide: f32 = row.iter().zip(&k).map(|(s, k)| s.0 as f32 * k).sum();
            let fit = ((area.w - (row.len() as i32 - 1) * gap) as f32 / wide.max(1.0)).min(1.0);
            let total = (wide * fit) as i32 + (row.len() as i32 - 1) * gap;
            let mut x = area.x + (area.w - total) / 2;
            let cy = area.y + ri as i32 * (hr + label + gap) + hr / 2;
            for (s, k) in row.iter().zip(&k) {
                let (w, h) = ((s.0 as f32 * k * fit) as i32, (s.1 as f32 * k * fit) as i32);
                score += (k * fit).sqrt();
                out.push(Rect::new(x, cy - h / 2, w.max(1), h.max(1)));
                x += w + gap;
            }
        }
        if score > best.0 {
            best = (score, out);
        }
    }
    best.1
}

/// Bild mit runden Ecken an beliebiger Stelle und Größe
fn draw_rounded(cv: &mut Canvas, img: &Image, dst: Rect, radius: f32, opacity: f32) {
    let n = (radius.ceil() as i32).min(dst.w / 2).min(dst.h / 2);
    let corners = [(dst.x, dst.y), (dst.right() - n, dst.y), (dst.x, dst.bottom() - n), (dst.right() - n, dst.bottom() - n)].map(|(x, y)| Rect::new(x, y, n, n));
    let old: Vec<(Rect, Image)> = corners.into_iter().map(|c| c.intersect(&cv.clip())).filter(|c| !c.is_empty()).map(|c| (c, cv.snapshot(c))).collect();
    if (img.w, img.h) == (dst.w, dst.h) {
        cv.draw_image(img, dst.x, dst.y, opacity);
    } else {
        cv.draw_image_scaled(img, dst, opacity);
    }
    let shape = RRect::new(dst.x as f32, dst.y as f32, dst.w as f32, dst.h as f32, radius, true);
    for (c, before) in old {
        for y in c.y..c.bottom() {
            for x in c.x..c.right() {
                let cov = shape.coverage(x as f32 + 0.5, y as f32 + 0.5);
                if cov < 1.0 {
                    let i = (y * cv.stride + x) as usize;
                    let b = before.px[((y - c.y) * before.w + x - c.x) as usize];
                    cv.px[i] = lucent_ui::canvas::lerp_px(b, cv.px[i], (cov * 256.0) as u32);
                }
            }
        }
    }
}

impl Desktop {
    fn thumb_stale(&self, id: u32, w: i32, h: i32) -> bool {
        let Some(src) = self.windows.iter().find(|x| x.id == id).and_then(|w| w.content.as_ref()) else { return false };
        !self.thumbs.get(&id).is_some_and(|t| (t.img.w, t.img.h) == (w, h) && (Rc::ptr_eq(&t.src, src) || self.frame_now < t.at + REFRESH))
    }

    /// Scharf verkleinertes Bild des Fensters in dieser Größe, falls schon fertig. Ein neues
    /// wird höchstens alle `REFRESH` ms bestellt und kommt über `thumbs_done`.
    fn thumb(&mut self, id: u32, w: i32, h: i32) -> Option<&Image> {
        if self.thumb_stale(id, w, h) {
            let src = self.windows.iter().find(|x| x.id == id)?.content.clone()?;
            let lab = self.shrinker.get_or_insert_with(Shrinker::new);
            if !lab.busy.contains_key(&id) && lab.ask.send((id, (*src).clone(), w, h)).is_ok() {
                lab.busy.insert(id, src);
            }
        }
        self.thumbs.get(&id).map(|t| &t.img).filter(|i| (i.w, i.h) == (w, h))
    }

    /// Fertige Vorschaubilder abholen. true = es kam etwas Neues
    fn thumbs_done(&mut self, now: u64) -> bool {
        let Some(lab) = &mut self.shrinker else { return false };
        let mut any = false;
        while let Ok((id, img)) = lab.done.try_recv() {
            if let Some(src) = lab.busy.remove(&id) {
                self.thumbs.insert(id, Thumb { src, img, at: now });
                any = true;
            }
        }
        any
    }

    /// Frühester Zeitpunkt, zu dem ein gezeigtes Vorschaubild veraltet ist
    fn thumbs_due(&self) -> Option<u64> {
        let busy = |id: &u32| self.shrinker.as_ref().is_some_and(|l| l.busy.contains_key(id));
        self.thumbs.iter().filter(|(id, t)| !busy(id) && self.windows.iter().any(|w| w.id == **id && w.content.as_ref().is_some_and(|c| !Rc::ptr_eq(c, &t.src)))).map(|(_, t)| t.at + REFRESH).min()
    }

    pub(super) fn overview_deadline(&self) -> Option<u64> {
        // Bestellte Vorschaubilder bald abholen
        let soon = self.shrinker.as_ref().filter(|l| !l.busy.is_empty()).map(|_| self.now() + 4);
        [self.thumbs_due(), soon, self.peek_wish.as_ref().map(|w| w.at)].into_iter().flatten().min()
    }

    // ------------------------------------------------------------------ Mission Control

    pub(super) fn overview_open(&self) -> bool {
        self.overview.as_ref().is_some_and(|o| !o.closing)
    }

    /// Oberer Streifen mit den Arbeitsflächen
    fn strip_cells(&self) -> Vec<Rect> {
        let (w, gap) = (self.px(150.0), self.px(16.0));
        let h = w * self.h / self.w.max(1);
        let n = WORKSPACES as i32;
        let x = (self.w - n * w - (n - 1) * gap) / 2;
        (0..n).map(|i| Rect::new(x + i * (w + gap), self.px(44.0), w, h)).collect()
    }

    /// Kleines Hintergrundbild der Arbeitsflächen vorab rechnen, damit das Öffnen nicht ruckt
    pub(super) fn prepare_strip(&mut self) {
        let r = self.strip_cells()[0];
        if self.strip_wall.as_ref().is_none_or(|i| (i.w, i.h) != (r.w, r.h)) {
            self.strip_wall = Some(lucent_ui::wallpaper::cover(&self.wallpaper, r.w, r.h));
        }
    }

    fn overview_ids(&self) -> Vec<u32> {
        let mut v: Vec<&Window> = self.windows.iter().filter(|w| w.ws == self.ws && w.popup.is_none() && !w.closing && w.content.is_some()).collect();
        // Nach Lage auf dem Bildschirm, damit sich die Wege kaum kreuzen
        v.sort_by_key(|w| (w.frame.y * 2 / self.h.max(1), w.frame.x, w.id));
        v.iter().map(|w| w.id).collect()
    }

    fn overview_layout(&mut self) {
        let ids = self.overview_ids();
        let sizes: Vec<(i32, i32)> = ids.iter().filter_map(|id| self.windows.iter().find(|w| w.id == *id)).map(|w| { let b = self.body_rect(w); (b.w, b.h) }).collect();
        let m = self.px(48.0);
        let top = self.strip_cells()[0].bottom() + self.px(54.0);
        let area = Rect::new(m, top, self.w - 2 * m, self.h - top - self.px(96.0));
        let cells = arrange(&sizes, area, self.px(34.0), self.px(34.0));
        if let Some(o) = &mut self.overview {
            o.cells = ids.into_iter().zip(cells).collect();
        }
    }

    pub(super) fn open_overview(&mut self, now: u64) {
        if self.overview_open() {
            return self.close_overview(None, now);
        }
        if self.lock.is_some() || self.shot.is_some() || self.drag.is_some() {
            return;
        }
        self.overlay = Overlay::None;
        self.peek = None;
        self.peek_wish = None;
        self.actions.push(Action::DismissPopups);
        let ms = self.anim_ms(460);
        let mut a = self.overview.take().map(|o| o.anim).unwrap_or(Anim::fixed(0.0));
        a.go(1.0, now, ms, anim::SOFT);
        self.overview = Some(Overview { anim: a, closing: false, sel: None, cells: Vec::new() });
        self.overview_layout();
        self.damage_all();
    }

    /// Zurück zum Desktop; `pick` kommt nach vorn
    pub(super) fn close_overview(&mut self, pick: Option<u32>, now: u64) {
        if let Some(id) = pick {
            self.restore(id, now);
            self.actions.push(Action::Focus(Some(id)));
        }
        let ms = self.anim_ms(360);
        if let Some(o) = &mut self.overview {
            o.closing = true;
            o.sel = pick;
            o.anim.go(0.0, now, ms, anim::FLUID);
        }
        self.damage_all();
    }

    fn overview_hit(&self, x: f32, y: f32) -> Option<u32> {
        self.overview.as_ref()?.cells.iter().find(|c| c.1.inset(-self.px(6.0)).contains(x as i32, y as i32)).map(|c| c.0)
    }

    pub(super) fn overview_motion(&mut self, x: f32, y: f32) {
        let hit = self.overview_hit(x, y);
        if let Some(o) = self.overview.as_mut().filter(|o| o.sel != hit) {
            o.sel = hit;
            self.damage_all();
        }
    }

    pub(super) fn overview_click(&mut self, x: f32, y: f32, now: u64) {
        if let Some(i) = self.strip_cells().iter().position(|r| r.contains(x as i32, y as i32)) {
            // Andere Arbeitsfläche: ihre Fenster gleich auch ausgebreitet zeigen
            if i as u8 == self.ws {
                return self.close_overview(None, now);
            }
            self.switch_ws(i as u8);
            self.ws_anim = Anim::fixed(1.0);
            let ms = self.anim_ms(420);
            if let Some(o) = &mut self.overview {
                o.sel = None;
                o.anim = Anim::new(0.55, 1.0, 0.0, now, ms, anim::SOFT);
            }
            self.overview_layout();
            return self.damage_all();
        }
        self.close_overview(self.overview_hit(x, y), now);
    }

    pub(super) fn overview_key(&mut self, key: Key, now: u64) {
        let Some(o) = &self.overview else { return };
        let ids: Vec<u32> = o.cells.iter().map(|c| c.0).collect();
        let at = o.sel.and_then(|s| ids.iter().position(|i| *i == s));
        match key {
            Key::Escape => self.close_overview(None, now),
            Key::Enter => self.close_overview(o.sel, now),
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Tab if !ids.is_empty() => {
                let n = ids.len();
                let back = matches!(key, Key::Left | Key::Up);
                let i = match at {
                    None => 0,
                    Some(i) if back => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                };
                if let Some(o) = &mut self.overview {
                    o.sel = Some(ids[i]);
                }
                self.damage_all();
            }
            _ => {}
        }
    }

    pub(super) fn draw_overview(&mut self, cv: &mut Canvas, now: u64) {
        let Some(o) = &self.overview else { return };
        let (t, sel, moving, closing) = (o.anim.value(now), o.sel, o.anim.running(now), o.closing);
        let op = t.clamp(0.0, 1.0);
        let cells = o.cells.clone();
        let s = self.s;
        cv.fill_rect(cv.clip(), Color::BLACK.with_alpha(0.34 * op));
        // Das gewählte Fenster fliegt beim Schließen über den anderen
        let mut order: Vec<u32> = self.windows.iter().map(|w| w.id).filter(|id| cells.iter().any(|c| c.0 == *id)).collect();
        if let Some(i) = sel.filter(|_| closing).and_then(|id| order.iter().position(|x| *x == id)) {
            let id = order.remove(i);
            order.push(id);
        }
        let clip = cv.clip();
        // Wo jedes Fenster gerade liegt; deckend ist es bis auf die runden Ecken
        let place = |d: &Desktop, id: u32| -> Option<Rect> {
            let to = cells.iter().find(|c| c.0 == id)?.1;
            let w = d.windows.iter().find(|w| w.id == id)?;
            Some(mix(if w.minimized { to.inset(to.w / 5) } else { d.body_rect(w) }, to, t))
        };
        let edge = (self.settings.num("windows.radius", 14.0) * 1.3 * s).ceil() as i32 + 1;
        let solid: Vec<Rect> = order
            .iter()
            .map(|&id| match place(self, id) {
                Some(r) if op >= 1.0 || !self.windows.iter().any(|w| w.id == id && w.minimized) => Rect::new(r.x + 1, r.y + edge, r.w - 2, r.h - 2 * edge),
                _ => Rect::default(),
            })
            .collect();
        let mut fresh = false;
        for (n, id) in order.into_iter().enumerate() {
            let Some(&(_, to)) = cells.iter().find(|c| c.0 == id) else { continue };
            let Some(w) = self.windows.iter().find(|w| w.id == id) else { continue };
            let hidden = w.minimized;
            let from = if hidden { to.inset(to.w / 5) } else { self.body_rect(w) };
            let (framed, title, app) = (w.framed(), w.title.clone(), self.apps.iter().position(|a| a.matches(&w.app_id)));
            let r = mix(from, to, t);
            let alpha = if hidden { op } else { 1.0 };
            let k = r.w as f32 / from.w.max(1) as f32;
            let radius = (self.settings.num("windows.radius", 14.0) * s * k).max(7.0 * s);
            // Je Bild nur ein Vorschaubild bestellen, die anderen folgen gleich danach
            let due = !moving && self.thumb_stale(id, to.w, to.h);
            let later = due && fresh;
            fresh |= due;
            if later {
                self.overview_moving = true;
            }
            if !moving && !later {
                self.thumb(id, to.w, to.h);
            }
            // Nur zeichnen, was kein Fenster davor verdeckt
            for part in uncovered(clip.intersect(&r.inset(-self.px(70.0))), &solid[n + 1..]) {
            cv.set_clip(part);
            let c = self.pal.shadow.mul_alpha(0.75 * alpha);
            self.shadow(cv, r, radius, 20.0 * s, 8.0 * s, c);
            if framed && op < 0.98 && !hidden {
                // Titelzeile schiebt sich beim Ausbreiten hinter den Inhalt
                let th = (self.title_h() as f32 * (1.0 - op)) as i32;
                cv.fill_rrect(Rect::new(r.x, r.y - th, r.w, th + radius as i32 * 2), radius, &Paint::Solid(self.pal.window.with_alpha(0.96)), true);
            }
            cv.fill_rrect(r, radius, &Paint::Solid(self.pal.window.with_alpha(alpha)), true);
            // Bis das scharfe Vorschaubild da ist, das schnell verkleinerte
            let sharp = self.thumbs.get(&id).map(|t| &t.img).filter(|i| !moving && (r.w, r.h) == (to.w, to.h) && (i.w, i.h) == (to.w, to.h));
            match (sharp, self.windows.iter().find(|w| w.id == id).and_then(|w| w.content.as_ref())) {
                (Some(img), _) => draw_rounded(cv, img, r, radius, 1.0),
                (None, Some(img)) => draw_rounded(cv, img, r, radius, alpha),
                _ => {}
            }
            if sel == Some(id) && !closing {
                let m = self.px(4.0);
                cv.stroke_rrect(r.inset(-m), radius + m as f32, 3.0 * s, &Paint::Solid(self.pal.accent.mul_alpha(op)), true);
            }
            // Name darunter
            let isz = self.px(20.0);
            if let Some(f) = self.fonts.ui() {
                let size = 13.0 * s;
                let text = f.ellipsize(&title, size, (to.w - isz).max(self.px(60.0)) as f32);
                let tw = f.measure(&text, size) as i32;
                let x = r.x + (r.w - tw - isz - self.px(7.0)) / 2;
                let y = r.bottom() + self.px(18.0);
                if op > 0.5 {
                    f.draw(cv, (x + isz + self.px(7.0)) as f32, y as f32 + f.ascent(size) * 0.36, &text, size, Color::WHITE.with_alpha(((op - 0.5) * 2.0).min(1.0)));
                    self.draw_window_icon(cv, id, app, x, y - isz / 2, isz);
                }
            }
            }
            cv.set_clip(clip);
        }
        if cells.is_empty() && op > 0.0 {
            if let Some(f) = self.fonts.bold() {
                let (t, size) = ("Keine Fenster auf dieser Arbeitsfläche", 17.0 * s);
                f.draw(cv, (self.w as f32 - f.measure(t, size)) / 2.0, self.h as f32 / 2.0, t, size, Color::WHITE.with_alpha(0.8 * op));
            }
        }
        // Arbeitsflächen gleiten von oben herein
        let strip = self.strip_cells();
        let up = ((1.0 - t) * (strip[0].bottom() + self.px(30.0)) as f32) as i32;
        self.prepare_strip();
        for (i, r) in strip.iter().enumerate() {
            let r = r.translate(0, -up);
            let here = i as u8 == self.ws;
            if let Some(img) = &self.strip_wall {
                draw_rounded(cv, img, r, 9.0 * s, 1.0);
            }
            let k = r.w as f32 / self.w as f32;
            for w in self.windows.iter().filter(|w| w.ws == i as u8 && w.popup.is_none() && !w.minimized && !w.closing) {
                let f = w.frame;
                let m = Rect::new(r.x + (f.x as f32 * k) as i32, r.y + (f.y as f32 * k) as i32, (f.w as f32 * k) as i32, (f.h as f32 * k) as i32).intersect(&r);
                cv.fill_rrect(m, 3.0 * s, &Paint::Solid(self.pal.window.with_alpha(0.9)), false);
                cv.stroke_rrect(m, 3.0 * s, 1.0, &Paint::Solid(Color::WHITE.with_alpha(0.28)), false);
            }
            let (wd, col) = if here { (2.5, self.pal.accent) } else { (1.0, Color::WHITE.with_alpha(0.3)) };
            cv.stroke_rrect(r, 9.0 * s, wd * s, &Paint::Solid(col), true);
            if let Some(f) = self.fonts.ui() {
                let (t, size) = (format!("Fläche {}", i + 1), 11.5 * s);
                f.draw(cv, r.x as f32 + (r.w as f32 - f.measure(&t, size)) / 2.0, (r.bottom() + self.px(16.0)) as f32, &t, size, Color::WHITE.with_alpha(if here { 0.95 } else { 0.65 }));
            }
        }
    }

    // ------------------------------------------------------------------ Live-Vorschau

    fn peek_windows(&self, app: usize) -> Vec<u32> {
        let Some(a) = self.apps.get(app) else { return Vec::new() };
        self.windows.iter().filter(|w| w.popup.is_none() && !w.closing && w.content.is_some() && a.matches(&w.app_id)).map(|w| w.id).take(6).collect()
    }

    /// Fläche der Vorschau und ihre Bilder; ohne Fenster nur der Name der App
    fn peek_geo(&self, app: usize, anchor: Rect) -> (Rect, Vec<(u32, Rect)>) {
        let ids = self.peek_windows(app);
        let (pad, gap) = (self.px(12.0), self.px(8.0));
        let place = |w: i32, h: i32| {
            let x = (anchor.x + anchor.w / 2 - w / 2).clamp(self.px(8.0), (self.w - w - self.px(8.0)).max(self.px(8.0)));
            let y = if self.classic() && !self.bar_bottom() { self.bar_rect().bottom() + gap } else { (if self.classic() { self.bar_rect().y } else { anchor.y }) - h - self.px(16.0) };
            Rect::new(x, y, w, h)
        };
        if ids.is_empty() {
            let tw = self.fonts.ui().zip(self.apps.get(app)).map(|(f, a)| f.measure(&a.name, 13.0 * self.s)).unwrap_or(60.0) as i32;
            return (place(tw + 2 * pad, self.px(30.0)), Vec::new());
        }
        let n = ids.len() as i32;
        let tw = self.px(220.0).min((self.w - self.px(16.0) - 2 * pad - (n - 1) * gap) / n);
        let th = tw * 10 / 16;
        let head = self.px(28.0);
        let r = place(n * tw + (n - 1) * gap + 2 * pad, th + head + 2 * pad - self.px(4.0));
        let cells = ids.into_iter().enumerate().map(|(i, id)| (id, Rect::new(r.x + pad + i as i32 * (tw + gap), r.y + pad - self.px(4.0) + head, tw, th))).collect();
        (r, cells)
    }

    fn peek_close_button(&self, cell: Rect) -> Rect {
        let d = self.px(20.0);
        Rect::new(cell.right() - d, cell.y - self.px(4.0) - d, d, d)
    }

    pub(super) fn peek_damage(&mut self) {
        if let Some(p) = &self.peek {
            let r = self.peek_geo(p.app, p.anchor).0.inset(-self.px(40.0));
            let last = std::mem::replace(&mut self.peek_last, r);
            self.add_damage(r.union(&last));
        }
    }

    /// Zeiger bewegt: Wunsch merken; gezeigt wird erst, wenn er kurz stehen bleibt
    pub(super) fn peek_motion(&mut self, x: f32, y: f32, now: u64) {
        let over = self.bar_items().into_iter().find_map(|it| match it.kind {
            BarKind::App(a) if it.rect.contains(x as i32, y as i32) => Some((a, it.rect)),
            _ => None,
        });
        let open = self.peek.as_ref().filter(|p| !p.closing).map(|p| (p.app, p.anchor));
        // In der Vorschau selbst und auf dem Weg dorthin bleibt sie offen
        let inside = open.is_some_and(|(a, r)| self.peek_geo(a, r).0.inset(-self.px(8.0)).contains(x as i32, y as i32));
        if inside {
            self.peek_wish = None;
            return self.peek_damage();
        }
        let want = over.filter(|_| matches!(self.overlay, Overlay::None));
        if want.map(|w| w.0) == open.map(|o| o.0) {
            self.peek_wish = None;
        } else if self.peek_wish.as_ref().is_none_or(|w| w.show.map(|s| s.0) != want.map(|s| s.0)) {
            let wait = match (want, open) {
                (Some(_), None) => 380,
                (Some(_), Some(_)) => 60,
                _ => 240,
            };
            self.peek_wish = Some(PeekWish { at: now + wait, show: want });
        }
    }

    pub(super) fn close_peek(&mut self, now: u64) {
        self.peek_wish = None;
        let ms = self.anim_ms(200);
        if let Some(p) = self.peek.as_mut().filter(|p| !p.closing) {
            p.closing = true;
            p.anim.go(0.0, now, ms, anim::EXIT);
            self.peek_damage();
        }
    }

    /// Klick in die Vorschau: Fenster hervorholen oder schließen. true = verbraucht
    pub(super) fn peek_click(&mut self, x: f32, y: f32, now: u64) -> bool {
        let Some((app, anchor)) = self.peek.as_ref().filter(|p| !p.closing).map(|p| (p.app, p.anchor)) else { return false };
        let (r, cells) = self.peek_geo(app, anchor);
        let at = |r: Rect| r.contains(x as i32, y as i32);
        if cells.is_empty() || !at(r) {
            self.close_peek(now);
            return false;
        }
        if let Some(c) = cells.iter().find(|c| at(self.peek_close_button(c.1))) {
            self.actions.push(Action::Close(c.0));
        } else if let Some(c) = cells.iter().find(|c| at(c.1.inset(-self.px(4.0)))) {
            if let Some(ws) = self.windows.iter().find(|w| w.id == c.0).map(|w| w.ws) {
                self.switch_ws(ws);
                self.restore(c.0, now);
            }
            self.close_peek(now);
        }
        true
    }

    /// Je Bild: Wünsche umsetzen, Bewegungen melden. true = weitere Bilder nötig
    pub(super) fn overview_tick(&mut self, now: u64) -> bool {
        let mut any = false;
        if self.peek_wish.as_ref().is_some_and(|w| w.at <= now) {
            let show = self.peek_wish.take().and_then(|w| w.show);
            match show.filter(|_| self.lock.is_none() && self.fullscreen().is_none() && matches!(self.overlay, Overlay::None)) {
                Some((app, anchor)) => {
                    self.peek_damage();
                    // Von App zu App: gleich da, ohne neu aufzutauchen
                    let mut anim = self.peek.take().map(|p| p.anim).unwrap_or(Anim::fixed(0.0));
                    anim.go(1.0, now, self.anim_ms(320), anim::SPRING);
                    self.peek = Some(Peek { app, anchor, anim, closing: false });
                    self.peek_damage();
                }
                None => self.close_peek(now),
            }
        }
        if let Some(p) = &self.peek {
            let run = p.anim.running(now);
            if run || p.closing {
                self.peek_damage();
                any = true;
            }
            if !run && self.peek.as_ref().is_some_and(|p| p.closing) {
                self.peek = None;
            }
        }
        if let Some(o) = &self.overview {
            let (run, closing) = (o.anim.running(now), o.closing);
            if run || closing || !o.anim.running(now) && self.overview_moving {
                self.damage_all();
                any = true;
            }
            self.overview_moving = run;
            if !run && closing {
                self.overview = None;
            } else if self.overview.as_ref().is_some_and(|o| !o.closing && o.cells.len() != self.overview_ids().len()) {
                // Fenster kam dazu oder ist weg
                self.overview_layout();
                self.damage_all();
            }
        }
        let fresh = self.thumbs_done(now);
        if self.peek.is_none() && self.overview.is_none() {
            self.thumbs.clear();
        } else if fresh || self.thumbs_due().is_some_and(|t| t <= now) {
            if self.overview.is_some() {
                self.damage_all();
            } else {
                self.peek_damage();
            }
        }
        any
    }

    pub(super) fn draw_peek(&mut self, cv: &mut Canvas, now: u64) {
        let Some(p) = &self.peek else { return };
        let (app, anchor, t) = (p.app, p.anchor, p.anim.value(now));
        let (full, cells) = self.peek_geo(app, anchor);
        let op = t.clamp(0.0, 1.0);
        if op <= 0.01 || !full.inset(-self.px(40.0)).overlaps(&cv.clip()) {
            return;
        }
        let s = self.s;
        // Wächst aus dem Symbol heraus
        let above = full.y < anchor.y;
        let dy = ((1.0 - t) * 14.0 * s) as i32 * if above { 1 } else { -1 };
        let r = full.translate(0, dy);
        let area = r.inset(-self.px(24.0)).intersect(&cv.bounds());
        let before = (op < 0.996).then(|| cv.snapshot(area));
        let radius = if cells.is_empty() { r.h as f32 / 2.0 } else { 16.0 * s };
        let c = self.pal.shadow.mul_alpha(0.6);
        self.shadow(cv, r, radius, 16.0 * s, 5.0 * s, c);
        glass::panel(cv, r, radius, &self.pal, true);
        let (px, py) = self.pointer;
        if cells.is_empty() {
            if let (Some(f), Some(a)) = (self.fonts.ui(), self.apps.get(app)) {
                let size = 13.0 * s;
                f.draw(cv, r.x as f32 + 12.0 * s, r.y as f32 + r.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0, &a.name, size, self.pal.text);
            }
        }
        for (id, cell) in cells {
            let cell = cell.translate(0, dy);
            let hot = cell.inset(-self.px(4.0)).contains(px as i32, py as i32);
            let Some((title, size)) = self.windows.iter().find(|w| w.id == id).map(|w| (w.title.clone(), w.content.as_ref().map(|c| (c.w, c.h)).unwrap_or((16, 10)))) else { continue };
            cv.fill_rrect(cell, 8.0 * s, &Paint::Solid(Color::BLACK.with_alpha(0.28)), true);
            // Ganzes Fenster zeigen, Seitenverhältnis bleibt
            let k = (cell.w as f32 / size.0.max(1) as f32).min(cell.h as f32 / size.1.max(1) as f32);
            let (w, h) = (((size.0 as f32 * k) as i32).max(1), ((size.1 as f32 * k) as i32).max(1));
            if let Some(img) = self.thumb(id, w, h) {
                draw_rounded(cv, img, Rect::new(cell.x + (cell.w - w) / 2, cell.y + (cell.h - h) / 2, w, h), 7.0 * s, 1.0);
            }
            if hot {
                cv.stroke_rrect(cell.inset(-self.px(2.0)), 10.0 * s, 2.0 * s, &Paint::Solid(self.pal.accent), true);
            }
            let b = self.peek_close_button(cell);
            if let Some(f) = self.fonts.ui() {
                let size = 12.5 * s;
                let t = f.ellipsize(&title, size, (cell.w - b.w - self.px(8.0)) as f32);
                f.draw(cv, (cell.x + self.px(2.0)) as f32, b.y as f32 + b.h as f32 / 2.0 + (f.ascent(size) + f.descent(size)) / 2.0, &t, size, self.pal.text);
            }
            let over = b.contains(px as i32, py as i32);
            cv.fill_circle(b.x as f32 + b.w as f32 / 2.0, b.y as f32 + b.h as f32 / 2.0, b.w as f32 / 2.0, if over { Color::rgb(0xFF, 0x45, 0x3A) } else { self.pal.fg.with_alpha(0.12) });
            let isz = self.px(11.0);
            self.icons.draw(cv, Icon::Close, b.x + (b.w - isz) / 2, b.y + (b.h - isz) / 2, isz, if over { Color::WHITE } else { self.pal.text });
        }
        if let Some(b) = before {
            fade_over(cv, &b, area, op);
        }
    }

    /// Für die Vorschaubilder der Tests
    pub fn preview_overview(&mut self, start: u64) {
        self.open_overview(start);
    }

    pub fn preview_peek(&mut self, app_id: &str) {
        let hit = self.bar_items().into_iter().find_map(|it| match it.kind {
            BarKind::App(a) if self.apps[a].matches(app_id) => Some((a, it.rect)),
            _ => None,
        });
        if let Some((app, anchor)) = hit {
            self.pointer = ((anchor.x + 10) as f32, (anchor.y + 10) as f32);
            self.peek = Some(Peek { app, anchor, anim: Anim::fixed(1.0), closing: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> (Desktop, Vec<u32>) {
        let mut d = Desktop::new(1280, 800, "");
        d.settings = Settings::defaults();
        d.settings.set("anim.enabled", "false");
        d.settings.set("input.mac", "false");
        let ids = (0..3)
            .map(|i| {
                let id = d.add_window(&format!("W{i}"), "terminal", 700, 400 + i * 50, true, 0);
                d.set_content(id, Image::new(700, 400 + i * 50));
                id
            })
            .collect();
        (d, ids)
    }

    #[test]
    fn reihen_passen_ohne_ueberlappung() {
        let area = Rect::new(40, 200, 1200, 500);
        for n in 1..14usize {
            let sizes: Vec<(i32, i32)> = (0..n).map(|i| (300 + 170 * (i as i32 % 5), 200 + 130 * (i as i32 % 4))).collect();
            let v = arrange(&sizes, area, 20, 30);
            assert_eq!(v.len(), n);
            for (i, a) in v.iter().enumerate() {
                assert_eq!(a.intersect(&area), *a, "{n} Fenster: {a:?}");
                assert!(v[i + 1..].iter().all(|b| !a.overlaps(b)), "{n} Fenster überlappen");
            }
        }
    }

    #[test]
    fn mission_control_waehlt_ein_fenster() {
        let (mut d, ids) = desk();
        d.key(125, true, 1);
        d.key(15, true, 1);
        d.key(15, false, 1);
        d.key(125, false, 1);
        assert!(d.overview_open(), "Super+Tab öffnet");
        assert!(matches!(d.overlay, Overlay::None), "und danach keine Suche");
        let mut f = Image::new(1280, 800);
        d.animating(5);
        d.render(&mut f.canvas(), Rect::new(0, 0, 1280, 800), 5);
        let c = d.overview.as_ref().unwrap().cells.iter().find(|c| c.0 == ids[0]).unwrap().1;
        d.pointer_motion((c.x + c.w / 2) as f32, (c.y + c.h / 2) as f32);
        d.button(0x110, true, 10);
        d.animating(20);
        d.animating(21);
        assert!(d.overview.is_none());
        assert_eq!(d.focused(), Some(ids[0]));
    }

    #[test]
    fn vorschau_folgt_dem_zeiger() {
        let (mut d, ids) = desk();
        let item = |d: &Desktop| d.bar_items().into_iter().find(|i| matches!(i.kind, BarKind::App(a) if d.apps[a].matches("terminal"))).unwrap().rect;
        let r = item(&d);
        d.tick(1000);
        d.pointer_motion((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
        d.animating(1100);
        assert!(d.peek.is_none(), "nicht beim bloßen Darüberfahren");
        d.animating(1400);
        let (app, anchor) = d.peek.as_ref().map(|p| (p.app, p.anchor)).unwrap();
        let (_, cells) = d.peek_geo(app, anchor);
        assert_eq!(cells.len(), 3);
        // Hinein: bleibt offen; Klick holt das Fenster
        let c = cells.iter().find(|c| c.0 == ids[1]).unwrap().1;
        d.tick(1500);
        d.pointer_motion((c.x + 20) as f32, (c.y + 20) as f32);
        d.animating(3000);
        assert!(d.peek.is_some());
        d.button(0x110, true, 3001);
        assert_eq!(d.focused(), Some(ids[1]));
        // Weg vom Dock: verschwindet
        d.pointer_motion(5.0, 400.0);
        d.animating(4000);
        d.animating(4001);
        assert!(d.peek.is_none() && d.thumbs.is_empty());
    }
}
