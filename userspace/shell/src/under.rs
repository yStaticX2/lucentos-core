//! Vorrat für alles unter dem vordersten Fenster. Beim Ziehen, beim Ändern der Größe und bei
//! jedem neuen Bild dieses Fensters ändert sich darunter nichts: Statt aller Fenster samt Glas
//! wird dann nur eine Kopie geholt. Mit acht Fenstern sinkt ein Bild so von 18 auf rund 3 ms.

use super::*;

/// Kantenlänge der Kacheln, die einzeln veralten
const TILE: i32 = 64;

pub(super) struct Under {
    img: Image,
    /// Das Fenster, das im Bild fehlt
    top: u32,
    /// Je Kachel: Darunter hat sich etwas geändert
    old: Vec<bool>,
    cols: i32,
}

impl Under {
    fn new(wall: &Image, w: i32, h: i32) -> Under {
        let mut img = Image::new(w, h);
        // Irgendetwas Passendes: Glas schaut ein Stück über seine Kacheln hinaus
        img.canvas().copy_image(wall, 0, 0);
        let cols = (w + TILE - 1) / TILE;
        Under { img, top: 0, old: vec![true; (cols * ((h + TILE - 1) / TILE)) as usize], cols }
    }

    /// Kacheln, die `r` berührt: (Spalten, Zeilen)
    fn span(&self, r: Rect) -> (std::ops::Range<i32>, std::ops::Range<i32>) {
        let r = r.intersect(&Rect::new(0, 0, self.img.w, self.img.h));
        if r.is_empty() {
            return (0..0, 0..0);
        }
        (r.x / TILE..(r.right() - 1) / TILE + 1, r.y / TILE..(r.bottom() - 1) / TILE + 1)
    }

    pub fn stale(&mut self, r: Rect) {
        let (xs, ys) = self.span(r);
        for y in ys {
            for x in xs.clone() {
                self.old[(y * self.cols + x) as usize] = true;
            }
        }
    }

    /// Veraltete Kacheln in `r`, zu möglichst wenigen Rechtecken zusammengefasst. Danach gelten sie als neu.
    fn take_stale(&mut self, r: Rect) -> Vec<Rect> {
        let (xs, ys) = self.span(r);
        let mut out: Vec<Rect> = Vec::new();
        for y in ys {
            let mut x = xs.start;
            while x < xs.end {
                let from = x;
                while x < xs.end && std::mem::take(&mut self.old[(y * self.cols + x) as usize]) {
                    x += 1;
                }
                if x > from {
                    let run = Rect::new(from * TILE, y * TILE, (x - from) * TILE, TILE);
                    match out.iter_mut().find(|o| (o.x, o.w, o.bottom()) == (run.x, run.w, run.y)) {
                        Some(o) => o.h += TILE,
                        None => out.push(run),
                    }
                } else {
                    x += 1;
                }
            }
        }
        // Viele kleine Stücke kosten mit ihren Rändern mehr als ein großes
        let area = |r: &Rect| (r.w + 80) as i64 * (r.h + 80) as i64;
        let all = out.iter().fold(Rect::default(), |a, b| a.union(b));
        if out.iter().map(area).sum::<i64>() > area(&all) {
            out = vec![all];
        }
        out
    }
}

impl Desktop {
    /// Liegt dieses Fenster über dem Vorrat? Dann veraltet er nicht, wenn es sich ändert.
    pub(super) fn above_under(&self, id: u32) -> bool {
        self.under.as_ref().is_some_and(|u| u.top == id) || self.windows.iter().any(|w| w.id == id && w.popup.is_some())
    }

    /// Das vorderste Fenster, falls sich der Vorrat lohnt (es liegt noch eines darunter)
    fn over_others(&self, now: u64) -> Option<usize> {
        if self.ws_anim.running(now) || self.overview.is_some() {
            return None;
        }
        let mut seen = (0..self.windows.len()).rev().filter(|&i| {
            let w = &self.windows[i];
            w.ws == self.ws && w.popup.is_none() && w.drawn(now)
        });
        let top = seen.next()?;
        seen.next().map(|_| top)
    }

    /// Hintergrund und Fenster der jetzigen Arbeitsfläche zeichnen (Bereich = Clip)
    pub(super) fn draw_stack(&mut self, cv: &mut Canvas, now: u64) {
        match self.over_others(now) {
            Some(top) => {
                self.refresh_under(cv.clip(), top, now);
                if let Some(u) = &self.under {
                    cv.copy_image(&u.img, 0, 0);
                }
                self.draw_window(cv, top, now);
            }
            None => {
                self.under = None;
                self.draw_back(cv, now);
                self.draw_windows(cv, None, now);
            }
        }
    }

    fn refresh_under(&mut self, area: Rect, top: usize, now: u64) {
        let id = self.windows[top].id;
        if self.under.as_ref().is_none_or(|u| (u.img.w, u.img.h) != (self.w, self.h)) {
            self.under = Some(Under::new(&self.wallpaper, self.w, self.h));
        }
        let Some(u) = &mut self.under else { return };
        if u.top != id {
            u.top = id;
            u.old.fill(true);
        }
        let old = u.take_stale(area);
        if old.is_empty() {
            return;
        }
        let mut img = std::mem::replace(&mut u.img, Image::new(0, 0));
        for r in old {
            let r = r.intersect(&self.screen());
            self.ringed(&mut img.canvas(), r, Some(id), &mut |d, cv, r| {
                cv.set_clip(r);
                d.draw_back(cv, now);
                d.draw_windows(cv, Some(id), now);
            });
        }
        if let Some(u) = &mut self.under {
            u.img = img;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Größter Unterschied je Farbkanal und Anteil der Stellen, die sichtbar abweichen
    fn diff(a: &Image, b: &Image) -> (u32, f32) {
        let one = |p: u32, q: u32| (0..3).map(|c| (p >> (8 * c) & 255).abs_diff(q >> (8 * c) & 255)).max().unwrap();
        let d: Vec<u32> = a.px.iter().zip(&b.px).map(|(p, q)| one(*p, *q)).collect();
        (*d.iter().max().unwrap(), d.iter().filter(|x| **x > 3).count() as f32 / d.len() as f32)
    }

    fn paint(d: &mut Desktop, id: u32, c: Color) {
        let b = d.body_of(id).unwrap();
        let mut i = Image::new(b.w, b.h);
        for y in (0..b.h).step_by(24) {
            i.canvas().fill_rect(Rect::new(10, y, b.w - 20, 12), c);
        }
        d.set_content(id, i);
    }

    /// Mit Vorrat muss dasselbe herauskommen wie beim vollständigen Zeichnen
    #[test]
    fn vorrat_zeigt_dasselbe_bild() {
        let (w, h) = (1280, 800);
        let mut d = Desktop::new(w, h, "/gibt/es/nicht");
        d.settings.set("glass.windows", "true");
        d.settings.set("anim.enabled", "false");
        d.pal = Palette::from_settings(&d.settings);
        let ids: Vec<u32> = (0..4).map(|i| d.add_window("F", "files", 500 + i * 40, 400, true, 0)).collect();
        for (i, &id) in ids.iter().enumerate() {
            d.windows.iter_mut().find(|w| w.id == id).unwrap().frame = Rect::new(80 + i as i32 * 90, 90 + i as i32 * 50, 520, 420);
            paint(&mut d, id, Color::rgb(60 * i as u8, 200, 120));
        }
        d.finish_animations();
        d.damage_all();
        let mut frame = Image::new(w, h);
        let mut now = 10_000;
        let step = |d: &mut Desktop, frame: &mut Image, now: &mut u64, what: &str| {
            *now += 6;
            let _ = d.animating(*now);
            let dmg = d.take_damage();
            d.render(&mut frame.canvas(), dmg, *now);
            let kept = d.under.take();
            let mut fresh = Image::new(w, h);
            d.render(&mut fresh.canvas(), Rect::new(0, 0, w, h), *now);
            d.under = kept;
            let (max, share) = diff(frame, &fresh);
            assert!(share < 0.002, "{what}: größter Unterschied {max}, {:.2} % sichtbar anders", share * 100.0);
        };
        step(&mut d, &mut frame, &mut now, "Anfang");
        let top = ids[3];
        let f = d.windows.iter().find(|w| w.id == top).unwrap().frame;
        d.pointer_motion(f.x as f32 + 200.0, f.y as f32 + 10.0);
        d.button(0x110, true, now);
        for i in 1..12 {
            d.pointer_motion(f.x as f32 + 200.0 - 23.0 * i as f32, f.y as f32 + 10.0 + 9.0 * i as f32);
            step(&mut d, &mut frame, &mut now, "Ziehen");
        }
        // Unten ändert sich etwas, während oben gezogen wird
        paint(&mut d, ids[1], Color::rgb(250, 40, 40));
        step(&mut d, &mut frame, &mut now, "Neuer Inhalt darunter");
        d.button(0x110, false, now);
        let g = d.windows.iter().find(|w| w.id == top).unwrap().frame;
        d.set_frame(top, Rect::new(g.x, g.y, g.w + 60, g.h - 40));
        paint(&mut d, top, Color::rgb(200, 200, 40));
        step(&mut d, &mut frame, &mut now, "Größe geändert");
        // Ein anderes nach vorn, dann das vordere schließen
        d.focus(ids[0]);
        d.damage_all();
        step(&mut d, &mut frame, &mut now, "Anderes Fenster vorn");
        d.remove_window(ids[0], now);
        step(&mut d, &mut frame, &mut now, "Geschlossen");
    }
}
