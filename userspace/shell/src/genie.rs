//! „Wunderlampe“: Fenster wachsen geschwungen aus ihrem Symbol im Dock heraus und werden beim
//! Schließen und Verkleinern wieder hineingesaugt. Das fertige Fenster wird einmal gezeichnet,
//! danach wird nur noch dieses Bild zeilenweise verzogen.

use super::*;
use lucent_ui::canvas::{blend, scale_px};

pub(super) struct Genie {
    img: Image,
    /// Wo das Bild in Ruhe liegt
    at: Rect,
    size: (i32, i32),
    content: *const Image,
    made: u64,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Verlauf der Bewegung bei `p` (0 = Fenster in Ruhe, 1 = im Symbol): (Biegung, Sog)
fn phases(p: f32) -> (f32, f32) {
    (smooth(p / 0.55), smooth((p - 0.18) / 0.82))
}

/// Zeilen zwischen zwei Pixeln mischen kostet zu viel; zwei Nachbarn mitteln reicht beim Schrumpfen
#[inline]
fn avg(a: u32, b: u32) -> u32 {
    (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)
}

/// Bild verzogen zeichnen. `to`: Mitte des Symbols (x, y), `tw`: Breite dort.
fn warp(cv: &mut Canvas, img: &Image, at: Rect, to: (f32, f32), tw: f32, p: f32) {
    let (bend, pull) = phases(p);
    let down = to.1 >= (at.y + at.h / 2) as f32;
    // Nach oben ist dasselbe gespiegelt: gerechnet wird immer mit dem Ziel unten
    let (y0, y1, t) = if down { (at.y as f32, at.bottom() as f32, to.1) } else { (-at.bottom() as f32, -at.y as f32, -to.1) };
    let t = t.max(y0 + 1.0);
    let (top, bottom) = (y0 + (t - y0) * pull, y1 + (t - y1) * bend);
    if bottom - top < 0.5 {
        return;
    }
    let (l0, r0) = (at.x as f32, at.right() as f32);
    let clip = cv.clip();
    let (a, b) = if down { (top, bottom) } else { (-bottom, -top) };
    for py in (a.round() as i32).max(clip.y)..(b.round() as i32).min(clip.bottom()) {
        let y = if down { py as f32 + 0.5 } else { -(py as f32 + 0.5) };
        let v = ((y - top) / (bottom - top)).clamp(0.0, 0.9999);
        let v = if down { v } else { 0.9999 - v };
        let k = bend * smooth((y - y0) / (t - y0));
        let (l, r) = (l0 + (to.0 - tw / 2.0 - l0) * k, r0 + (to.0 + tw / 2.0 - r0) * k);
        let (x0, x1) = (l.floor().max(clip.x as f32) as i32, (r.ceil() as i32).min(clip.right()));
        if x1 <= x0 || r - l < 0.5 {
            continue;
        }
        let sy = (v * img.h as f32) as usize;
        let src = &img.px[sy * img.w as usize..(sy + 1) * img.w as usize];
        let row = (py * cv.stride) as usize;
        let dst = &mut cv.px[row + x0 as usize..row + x1 as usize];
        let step = img.w as f32 / (r - l);
        let last = src.len() - 1;
        let fix = (step * 65536.0) as i64;
        let mut u = ((x0 as f32 + 0.5 - l) * step * 65536.0) as i64;
        let half = if step > 1.2 { fix / 2 } else { 0 };
        let n = dst.len();
        let edge = [dst[0], dst[n - 1]];
        for d in dst.iter_mut() {
            let i = (u.max(0) >> 16) as usize;
            let j = ((u + half).max(0) >> 16) as usize;
            let c = avg(src[i.min(last)], src[j.min(last)]);
            *d = if c >> 24 == 0xff { c } else { blend(*d, c) };
            u += fix;
        }
        // Weiche Kanten links und rechts: angeschnittene Pixel mit dem Untergrund mischen
        for (i, under, cover) in [(0, edge[0], x0 as f32 + 1.0 - l), (n - 1, edge[1], r - (x1 - 1) as f32)] {
            if cover < 1.0 {
                dst[i] = lucent_ui::canvas::lerp_px(under, dst[i], (cover.max(0.0) * 256.0) as u32);
            }
        }
    }
}

impl Desktop {
    /// Mitte des Symbols der App im Dock (oder in der Leiste)
    pub(super) fn icon_spot(&self, app_id: &str) -> (i32, i32) {
        let skip = if self.classic() { 0 } else { self.menu_items().len() };
        self.bar_items()
            .into_iter()
            .skip(skip)
            .find(|it| matches!(it.kind, BarKind::App(a) if self.apps[a].matches(app_id)))
            .map(|it| (it.rect.x + it.rect.w / 2, it.rect.y + it.rect.h / 2))
            .unwrap_or_else(|| {
                let b = if self.classic() { self.bar_rect() } else { self.dock_rect() };
                if b.is_empty() { (self.w / 2, self.h - 1) } else { (b.x + b.w / 2, b.y + b.h / 2) }
            })
    }

    /// Fenster auf dem Weg aus dem Symbol oder hinein
    pub(super) fn draw_genie(&mut self, cv: &mut Canvas, idx: usize, now: u64) {
        let (frame, open, size, content, full) = {
            let w = &self.windows[idx];
            (w.frame, w.open.value(now), (w.frame.w, w.frame.h), w.content.as_ref().map_or(std::ptr::null(), Rc::as_ptr), w.tile == Tile::Full)
        };
        let p = (1.0 - open).clamp(0.0, 1.0);
        let radius = if full { 0.0 } else { self.settings.num("windows.radius", 14.0) * self.s };
        // Neu malen, wenn die App etwas Neues zeigt – aber nicht bei jedem ihrer Bilder
        let stale = match &self.windows[idx].genie {
            None => true,
            Some(g) => g.size != size || g.content != content && (g.content.is_null() || now >= g.made + 60),
        };
        if stale {
            let g = self.paint_genie(cv, idx, frame, radius, now);
            self.windows[idx].genie = Some(Box::new(Genie { img: g.1, at: g.0, size, content, made: now }));
        }
        let Some(g) = self.windows[idx].genie.take() else { return };
        if !full && self.settings.bool("windows.shadows") {
            let left = 1.0 - p * 5.0;
            if left > 0.0 {
                let c = self.pal.shadow.mul_alpha(left);
                let f = frame.translate(self.draw_dx, 0);
                self.shadow(cv, f, radius, 28.0 * self.s, 10.0 * self.s, c);
            }
        }
        if !g.at.is_empty() {
            let at = g.at.translate(self.draw_dx, 0);
            let to = self.windows[idx].min_target;
            let tw = self.px(40.0) as f32;
            warp(cv, &g.img, at, ((to.0 + self.draw_dx) as f32, to.1 as f32), tw, p);
        }
        self.windows[idx].genie = Some(g);
    }

    /// Das Fenster in Ruhe malen und ausschneiden: (Lage, Bild)
    fn paint_genie(&mut self, cv: &mut Canvas, idx: usize, frame: Rect, radius: f32, now: u64) -> (Rect, Image) {
        let at = frame.intersect(&cv.bounds());
        if at.is_empty() {
            return (at, Image::new(1, 1));
        }
        let clip = cv.clip();
        cv.set_clip(at);
        let under = cv.snapshot(at);
        let dx = std::mem::take(&mut self.draw_dx);
        let w = &mut self.windows[idx];
        let keep = (w.open, w.off, w.fly, w.minimized, w.closing);
        (w.open, w.off, w.fly, w.minimized, w.closing) = (Anim::fixed(1.0), [Anim::fixed(0.0); 4], false, false, false);
        self.draw_window(cv, idx, now);
        let w = &mut self.windows[idx];
        (w.open, w.off, w.fly, w.minimized, w.closing) = keep;
        self.draw_dx = dx;
        let mut img = cv.snapshot(at);
        cv.copy_image(&under, at.x, at.y);
        cv.set_clip(clip);
        img.px.iter_mut().for_each(|p| *p |= 0xff00_0000);
        // Runde Ecken: außerhalb durchsichtig
        let shape = RRect::new(frame.x as f32, frame.y as f32, frame.w as f32, frame.h as f32, radius, true);
        let zone = (radius * 1.2).ceil() as i32 + 1;
        for y in (0..at.h).filter(|y| radius > 0.0 && (*y < zone || *y >= at.h - zone)) {
            for x in (0..zone.min(at.w)).chain((at.w - zone).max(zone.min(at.w))..at.w) {
                let c = shape.coverage((at.x + x) as f32 + 0.5, (at.y + y) as f32 + 0.5);
                if c < 1.0 {
                    let i = (y * at.w + x) as usize;
                    img.px[i] = scale_px(img.px[i], (c * 256.0) as u32);
                }
            }
        }
        (at, img)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verzerrt_und_kommt_an() {
        let mut img = Image::new(400, 300);
        img.canvas().clear(Color::WHITE);
        let at = Rect::new(100, 50, 400, 300);
        let seen = |p: f32, to: (f32, f32)| {
            let mut f = Image::new(800, 600);
            warp(&mut f.canvas(), &img, at, to, 40.0, p);
            let hit: Vec<(i32, i32)> = (0..800 * 600).filter(|&i| f.px[i as usize] != 0).map(|i| (i % 800, i / 800)).collect();
            let span = |v: Vec<i32>| (v.iter().copied().min().unwrap_or(0), v.iter().copied().max().unwrap_or(0));
            (hit.len(), span(hit.iter().map(|h| h.0).collect()), span(hit.iter().map(|h| h.1).collect()))
        };
        // In Ruhe genau das Fenster
        assert_eq!(seen(0.0, (600.0, 570.0)), (400 * 300, (100, 499), (50, 349)));
        // Unterwegs reicht es bis zum Symbol, oben ist es noch breit
        let (n, x, y) = seen(0.5, (600.0, 570.0));
        assert!(n > 10_000 && x.0 < 260 && x.1 > 590 && y.1 > 530, "{n} {x:?} {y:?}");
        // Am Ende ist nichts mehr da
        assert_eq!(seen(1.0, (600.0, 570.0)).0, 0);
        // Leiste oben: gespiegelt
        let (n, _, y) = seen(0.5, (300.0, 20.0));
        assert!(n > 5_000 && y.0 < 30, "{n} {y:?}");
    }

    #[test]
    fn oeffnen_und_schliessen() {
        let mut d = Desktop::new(1280, 800, "");
        d.settings = Settings::defaults();
        let id = d.add_window("Text", "terminal", 600, 400, true, 1000);
        let mut f = Image::new(1280, 800);
        let all = Rect::new(0, 0, 1280, 800);
        let spot = d.icon_spot("terminal");
        for t in [1000, 1100, 1250] {
            d.animating(t);
            d.render(&mut f.canvas(), all, t);
        }
        assert!(d.windows[0].fly && d.windows[0].genie.is_some());
        assert_eq!(d.windows[0].min_target, spot, "kommt aus seinem Symbol");
        d.animating(4000);
        d.render(&mut f.canvas(), all, 4000);
        d.animating(4010);
        assert!(!d.windows[0].fly && d.windows[0].genie.is_none(), "danach ein ganz normales Fenster");
        d.remove_window(id, 5000);
        d.animating(5100);
        d.render(&mut f.canvas(), all, 5100);
        assert!(d.windows[0].genie.is_some());
        d.render(&mut f.canvas(), all, 7000);
        assert!(d.windows.is_empty());
    }
}
