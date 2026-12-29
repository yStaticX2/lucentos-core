//! Zeichenfläche: 32-Bit-Pixel im Format ARGB8888, vormultipliertes Alpha.
//!
//! Das ist dasselbe Format, das DRM (XRGB/ARGB8888) und Wayland-SHM-Puffer verwenden.
//! Dadurch kann ohne Umrechnung direkt in den Bildschirmspeicher gezeichnet werden.

use crate::{par, rows};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
    }
    /// `#RRGGBB` oder `#RRGGBBAA`.
    pub fn hex(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        let v = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
        match s.len() {
            6 => Some(Color::rgb(v(0)?, v(2)?, v(4)?)),
            8 => Some(Color::rgba(v(0)?, v(2)?, v(4)?, v(6)? as f32 / 255.0)),
            _ => None,
        }
    }
    pub fn to_hex(self) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}", c(self.r), c(self.g), c(self.b))
    }
    pub fn with_alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
    pub fn mul_alpha(self, f: f32) -> Color {
        Color { a: self.a * f, ..self }
    }
    /// Lineare Mischung (wie `mix()` in lucent-theme): t=0 → self, t=1 → other.
    pub fn mix(self, other: Color, t: f32) -> Color {
        Color {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }
    /// Vormultiplierter Pixelwert.
    #[inline]
    pub fn premul(self) -> u32 {
        let a = self.a.clamp(0.0, 1.0);
        let c = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
        ((a * 255.0 + 0.5) as u32) << 24 | c(self.r) << 16 | c(self.g) << 8 | c(self.b)
    }
    pub fn luminance(self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect { x, y, w: (r - x).max(0), h: (b - y).max(0) }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        let r = self.right().max(o.right());
        let b = self.bottom().max(o.bottom());
        Rect { x, y, w: r - x, h: b - y }
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect { x: self.x + d, y: self.y + d, w: self.w - 2 * d, h: self.h - 2 * d }
    }
    pub fn translate(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }
    pub fn overlaps(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }
}

/// Füllung für Flächen.
#[derive(Clone, Debug)]
pub enum Paint {
    Solid(Color),
    /// Senkrechter Verlauf, Stopps als (Position 0..1, Farbe).
    VGradient(Vec<(f32, Color)>),
}

impl Paint {
    fn at(&self, t: f32) -> Color {
        match self {
            Paint::Solid(c) => *c,
            Paint::VGradient(stops) => {
                if stops.is_empty() {
                    return Color::TRANSPARENT;
                }
                if t <= stops[0].0 {
                    return stops[0].1;
                }
                for w in stops.windows(2) {
                    if t <= w[1].0 {
                        let span = (w[1].0 - w[0].0).max(1e-6);
                        return w[0].1.mix(w[1].1, (t - w[0].0) / span);
                    }
                }
                stops[stops.len() - 1].1
            }
        }
    }
}

/// Eigenes Bild im Speicher.
#[derive(Clone)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Image {
    /// Ausschnitt kopieren
    pub fn crop(&self, r: Rect) -> Image {
        let r = r.intersect(&Rect::new(0, 0, self.w, self.h));
        let mut img = Image::new(r.w, r.h);
        for y in 0..r.h {
            let s = ((r.y + y) * self.w + r.x) as usize;
            img.px[(y * r.w) as usize..((y + 1) * r.w) as usize].copy_from_slice(&self.px[s..s + r.w as usize]);
        }
        img
    }

    pub fn new(w: i32, h: i32) -> Image {
        Image { w, h, px: vec![0; (w.max(0) * h.max(0)) as usize] }
    }
    pub fn canvas(&mut self) -> Canvas<'_> {
        Canvas::new(&mut self.px, self.w, self.h, self.w)
    }
}

/// Zeichenfläche über einem fremden oder eigenen Puffer.
pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: i32,
    pub h: i32,
    pub stride: i32,
    clip: Rect,
}

#[inline]
pub fn blend(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 255 {
        return src;
    }
    if sa == 0 {
        return dst;
    }
    let inv = 255 - sa;
    // Zwei Kanäle gleichzeitig: (R,B) und (A,G).
    let rb = ((dst & 0x00ff00ff) * inv + 0x00800080) >> 8 & 0x00ff00ff;
    let ag = ((dst >> 8 & 0x00ff00ff) * inv + 0x00800080) & 0xff00ff00;
    src.wrapping_add(rb | ag)
}

/// Pixel mit Faktor 0..=256 abschwächen (vormultipliert, also alle Kanäle).
#[inline]
pub fn scale_px(p: u32, f: u32) -> u32 {
    let rb = ((p & 0x00ff00ff) * f >> 8) & 0x00ff00ff;
    let ag = ((p >> 8 & 0x00ff00ff) * f) & 0xff00ff00;
    rb | ag
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], w: i32, h: i32, stride: i32) -> Canvas<'a> {
        Canvas { px, w, h, stride, clip: Rect::new(0, 0, w, h) }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
    pub fn clip(&self) -> Rect {
        self.clip
    }
    pub fn set_clip(&mut self, r: Rect) {
        self.clip = r.intersect(&self.bounds());
    }
    pub fn reset_clip(&mut self) {
        self.clip = self.bounds();
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> u32 {
        self.px[(y * self.stride + x) as usize]
    }

    #[inline]
    fn put_blend(&mut self, x: i32, y: i32, src: u32) {
        let i = (y * self.stride + x) as usize;
        self.px[i] = blend(self.px[i], src);
    }

    pub fn clear(&mut self, c: Color) {
        let v = c.premul();
        let r = self.clip;
        for y in r.y..r.bottom() {
            let row = (y * self.stride) as usize;
            self.px[row + r.x as usize..row + r.right() as usize].fill(v);
        }
    }

    /// Rechteck füllen (mit Alpha-Mischung).
    pub fn fill_rect(&mut self, r: Rect, c: Color) {
        let r = r.intersect(&self.clip);
        if r.is_empty() {
            return;
        }
        let v = c.premul();
        if v >> 24 == 255 {
            for y in r.y..r.bottom() {
                let row = (y * self.stride) as usize;
                self.px[row + r.x as usize..row + r.right() as usize].fill(v);
            }
        } else if v != 0 {
            for y in r.y..r.bottom() {
                let row = (y * self.stride) as usize;
                rows::fill(&mut self.px[row + r.x as usize..row + r.right().max(r.x) as usize], v);
            }
        }
    }

    /// Abgerundetes Rechteck füllen, kantengeglättet.
    /// `smooth` erzeugt kontinuierliche „Squircle“-Ecken wie bei macOS.
    pub fn fill_rrect(&mut self, r: Rect, radius: f32, paint: &Paint, smooth: bool) {
        self.fill_rrect_f(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, paint, smooth);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rrect_f(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, paint: &Paint, smooth: bool) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let rad = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let shape = RRect::new(x, y, w, h, rad, smooth);
        let bb = Rect::new(x.floor() as i32, y.floor() as i32, (x + w).ceil() as i32 - x.floor() as i32, (y + h).ceil() as i32 - y.floor() as i32)
            .intersect(&self.clip);
        if bb.is_empty() {
            return;
        }
        let zone = if smooth { (rad * 1.2).min(w / 2.0).min(h / 2.0) } else { rad };
        let corner = zone.ceil() as i32 + 1;
        // Große Flächen auf mehrere Kerne; jeder Streifen ist eine eigene kleine Leinwand
        let (cw, ch, stride) = (self.w, self.h, self.stride);
        par::bands(self.px, stride as usize, bb.y..bb.bottom(), bb.w as usize / 2, |ys, px| {
            let top = ys.start;
            let mut cv = Canvas::new(px, cw, ch, stride);
            cv.fill_rows(ys, top, bb, (x, y, w, h), (&shape, zone, corner), paint);
        });
    }

    /// Zeilen von `fill_rrect_f`; die Leinwand beginnt erst bei Zeile `top`
    fn fill_rows(&mut self, ys: std::ops::Range<i32>, top: i32, bb: Rect, (x, y, w, h): (f32, f32, f32, f32), (shape, zone, corner): (&RRect, f32, i32), paint: &Paint) {
        for py in ys {
            let t = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
            let src = paint.at(t).premul();
            if src == 0 {
                continue;
            }
            let fy = py as f32 + 0.5;
            let in_corner_rows = fy < y + zone + 1.0 || fy > y + h - zone - 1.0;
            let edge_row = fy < y + 1.0 || fy > y + h - 1.0;
            if !in_corner_rows && !edge_row {
                // Nur die äußersten Spalten brauchen Kantenglättung.
                let x0 = bb.x;
                let x1 = bb.right();
                let a = (x.floor() as i32 + 2).clamp(x0, x1);
                let b = ((x + w).floor() as i32 - 2).clamp(a, x1);
                let row = ((py - top) * self.stride) as usize;
                rows::fill(&mut self.px[row + a as usize..row + b as usize], src);
                for px in (x0..a).chain(b..x1) {
                    let fx = px as f32 + 0.5;
                    let cov = if fx < x + 1.0 || fx > x + w - 1.0 { shape.coverage(fx, fy) } else { 1.0 };
                    self.cover(px, py - top, src, cov);
                }
            } else {
                let left = (x as i32 + corner).min(bb.right());
                let right = ((x + w) as i32 - corner).max(left);
                for px in bb.x..bb.right() {
                    let fx = px as f32 + 0.5;
                    let cov = if px < left || px >= right || edge_row { shape.coverage(fx, fy) } else { 1.0 };
                    self.cover(px, py - top, src, cov);
                }
            }
        }
    }

    #[inline]
    fn cover(&mut self, x: i32, y: i32, src: u32, cov: f32) {
        if cov <= 0.0 {
            return;
        }
        if cov >= 1.0 {
            self.put_blend(x, y, src);
        } else {
            self.put_blend(x, y, scale_px(src, (cov * 256.0) as u32));
        }
    }

    /// Innenliegende Kontur eines abgerundeten Rechtecks (z. B. 1-px-Glasrand).
    pub fn stroke_rrect(&mut self, r: Rect, radius: f32, width: f32, paint: &Paint, smooth: bool) {
        let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let rad = radius.min(w / 2.0).min(h / 2.0);
        let outer = RRect::new(x, y, w, h, rad, smooth);
        let inner = RRect::new(x + width, y + width, w - 2.0 * width, h - 2.0 * width, (rad - width).max(0.0), smooth);
        let band = (rad * 1.2).max(width).ceil() as i32 + 1;
        let bb = r.intersect(&self.clip);
        for py in bb.y..bb.bottom() {
            let t = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
            let src = paint.at(t).premul();
            if src == 0 {
                continue;
            }
            let fy = py as f32 + 0.5;
            let full_row = py < r.y + band || py >= r.bottom() - band;
            // Gerades Stück oben/unten: Deckung hängt nur von der Zeile ab
            let mid = if full_row && r.w > 2 * band {
                let fx = (r.x + r.w / 2) as f32 + 0.5;
                Some(outer.coverage(fx, fy) - inner.coverage(fx, fy))
            } else {
                None
            };
            let mut px = bb.x;
            while px < bb.right() {
                if px >= r.x + band && px < r.right() - band {
                    match mid {
                        None => {
                            px = r.right() - band; // Innenbereich überspringen
                            continue;
                        }
                        Some(cov) => {
                            let end = (r.right() - band).min(bb.right());
                            if cov > 0.0 {
                                for x in px..end {
                                    self.cover(x, py, src, cov);
                                }
                            }
                            px = end;
                            continue;
                        }
                    }
                }
                let fx = px as f32 + 0.5;
                let cov = outer.coverage(fx, fy) - inner.coverage(fx, fy);
                self.cover(px, py, src, cov);
                px += 1;
            }
        }
    }

    /// Weicher Schatten um ein abgerundetes Rechteck. Das Innere wird nicht berührt
    /// (dort liegt ohnehin das Fenster), das spart Rechenzeit.
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32, dy: f32, color: Color) {
        let (x, y, w, h) = (r.x as f32, r.y as f32 + dy, r.w as f32, r.h as f32);
        let shape = RRect::new(x, y, w, h, radius, false);
        let ext = blur.ceil() as i32;
        let bb = Rect::new(r.x - ext, r.y + dy as i32 - ext, r.w + 2 * ext, r.h + 2 * ext).intersect(&self.clip);
        let base = color.premul();
        let skip = Rect::new(r.x + radius as i32, r.y + radius as i32, r.w - 2 * radius as i32, r.h - 2 * radius as i32);
        for py in bb.y..bb.bottom() {
            let mut px = bb.x;
            while px < bb.right() {
                if skip.contains(px, py) {
                    px = skip.right();
                    continue;
                }
                let d = shape.distance(px as f32 + 0.5, py as f32 + 0.5);
                if d < blur {
                    // Gauß-ähnlicher Abfall über `blur` Pixel.
                    let t = ((d + blur * 0.5) / (blur * 1.5)).clamp(0.0, 1.0);
                    let a = (1.0 - t) * (1.0 - t);
                    if a > 0.004 {
                        self.put_blend(px, py, scale_px(base, (a * 256.0) as u32));
                    }
                }
                px += 1;
            }
        }
    }

    /// Schatten als Alphamaske vorberechnen (für `draw_mask`): Größe (w+2e)×(h+2e), das
    /// Rechteck liegt bei (e, e). Innen bleibt die Maske leer.
    pub fn shadow_mask(w: i32, h: i32, radius: f32, blur: f32) -> (Vec<u8>, i32) {
        let e = blur.ceil() as i32;
        let (mw, mh) = (w + 2 * e, h + 2 * e);
        let shape = RRect::new(e as f32, e as f32, w as f32, h as f32, radius, false);
        let skip = Rect::new(e + radius as i32, e + radius as i32, w - 2 * radius as i32, h - 2 * radius as i32);
        let mut m = vec![0u8; (mw.max(0) * mh.max(0)) as usize];
        for py in 0..mh {
            let mut px = 0;
            while px < mw {
                if skip.contains(px, py) {
                    px = skip.right();
                    continue;
                }
                let d = shape.distance(px as f32 + 0.5, py as f32 + 0.5);
                if d < blur {
                    let t = ((d + blur * 0.5) / (blur * 1.5)).clamp(0.0, 1.0);
                    let a = (1.0 - t) * (1.0 - t);
                    if a > 0.004 {
                        m[(py * mw + px) as usize] = (a * 255.0).round() as u8;
                    }
                }
                px += 1;
            }
        }
        (m, e)
    }

    /// Kreis füllen.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, rad: f32, c: Color) {
        self.fill_rrect_f(cx - rad, cy - rad, rad * 2.0, rad * 2.0, rad, &Paint::Solid(c), false);
    }

    /// Bild an (x, y) einmischen.
    pub fn draw_image(&mut self, img: &Image, x: i32, y: i32, opacity: f32) {
        let dst = Rect::new(x, y, img.w, img.h).intersect(&self.clip);
        if dst.is_empty() {
            return;
        }
        let f = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
        if f == 0 {
            return;
        }
        let (stride, n) = (self.stride as usize, dst.w as usize);
        par::bands(self.px, stride, dst.y..dst.bottom(), n, |ys, px| {
            let mut line = Vec::new();
            for (py, row) in ys.zip(px.chunks_mut(stride)) {
                let a = ((py - y) * img.w + dst.x - x) as usize;
                let row = &mut row[dst.x as usize..dst.x as usize + n];
                if f == 256 {
                    rows::blend(row, &img.px[a..a + n]);
                    continue;
                }
                line.clear();
                line.extend(img.px[a..a + n].iter().map(|&p| scale_px(p, f)));
                rows::blend(row, &line);
            }
        });
    }

    /// Bild deckend kopieren (schnell, ohne Mischung).
    pub fn copy_image(&mut self, img: &Image, x: i32, y: i32) {
        let dst = Rect::new(x, y, img.w, img.h).intersect(&self.clip);
        if dst.is_empty() {
            return;
        }
        let (stride, n) = (self.stride as usize, dst.w as usize);
        par::bands(self.px, stride, dst.y..dst.bottom(), n / 2, |ys, px| {
            for (py, row) in ys.zip(px.chunks_mut(stride)) {
                let s = ((py - y) * img.w + (dst.x - x)) as usize;
                row[dst.x as usize..dst.x as usize + n].copy_from_slice(&img.px[s..s + n]);
            }
        });
    }

    /// Bild skaliert und mit Alpha in ein Zielrechteck zeichnen (bilinear).
    /// Wird für Öffnen/Schließen-Animationen (Skalierung) verwendet.
    /// Schnell strecken (nächster Bildpunkt, deckend) – für kurze Animationen
    pub fn draw_image_stretch_fast(&mut self, img: &Image, dst: Rect, opaque: bool) {
        if dst.is_empty() || img.w == 0 || img.h == 0 {
            return;
        }
        let clip = dst.intersect(&self.clip);
        if clip.is_empty() {
            return;
        }
        let cols: Vec<usize> = (clip.x..clip.right()).map(|px| ((((px - dst.x) as i64 * img.w as i64) / dst.w as i64) as i32).clamp(0, img.w - 1) as usize).collect();
        let (stride, left) = (self.stride as usize, clip.x as usize);
        if !opaque {
            // Durchscheinend: Zeile strecken, dann einmischen
            par::bands(self.px, stride, clip.y..clip.bottom(), 2 * cols.len(), |ys, px| {
                let (mut buf, mut have) = (vec![0u32; cols.len()], -1);
                for (py, row) in ys.zip(px.chunks_mut(stride)) {
                    let sy = ((((py - dst.y) as i64 * img.h as i64) / dst.h as i64) as i32).clamp(0, img.h - 1);
                    if sy != have {
                        let src = &img.px[(sy * img.w) as usize..((sy + 1) * img.w) as usize];
                        for (d, &c) in buf.iter_mut().zip(cols.iter()) {
                            *d = src[c];
                        }
                        have = sy;
                    }
                    rows::blend(&mut row[left..left + buf.len()], &buf);
                }
            });
            return;
        }
        par::bands(self.px, stride, clip.y..clip.bottom(), cols.len(), |ys, px| {
            let mut last: Option<(i32, usize)> = None;
            for (k, py) in ys.enumerate() {
                let sy = ((((py - dst.y) as i64 * img.h as i64) / dst.h as i64) as i32).clamp(0, img.h - 1);
                let row = k * stride + left;
                // Gleiche Quellzeile wie eben: Zeile einfach kopieren
                if let Some((ly, lrow)) = last {
                    if ly == sy {
                        px.copy_within(lrow..lrow + cols.len(), row);
                        continue;
                    }
                }
                let src = &img.px[(sy * img.w) as usize..((sy + 1) * img.w) as usize];
                for (d, &c) in px[row..row + cols.len()].iter_mut().zip(cols.iter()) {
                    *d = src[c] | 0xff00_0000;
                }
                last = Some((sy, row));
            }
        });
    }

    pub fn draw_image_scaled(&mut self, img: &Image, dst: Rect, opacity: f32) {
        if dst.is_empty() || img.w == 0 || img.h == 0 {
            return;
        }
        let clip = dst.intersect(&self.clip);
        if clip.is_empty() {
            return;
        }
        let fx = img.w as f32 / dst.w as f32;
        let fy = img.h as f32 / dst.h as f32;
        let op = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
        // Spalten einmal vorrechnen (Quellspalten und Gewicht)
        let cols: Vec<(u32, u32, u32)> = (clip.x..clip.right())
            .map(|px| {
                let sx = ((px - dst.x) as f32 + 0.5) * fx - 0.5;
                let x0 = (sx.floor() as i32).clamp(0, img.w - 1);
                let x1 = (x0 + 1).min(img.w - 1);
                let tx = ((sx - x0 as f32).clamp(0.0, 1.0) * 256.0) as u32;
                (x0 as u32, x1 as u32, tx)
            })
            .collect();
        // Quellzeilen waagerecht skaliert; beim Weiterrücken wird die untere zur oberen
        let n = cols.len();
        let across = |y: i32, out: &mut [u32]| {
            let r = &img.px[(y * img.w) as usize..((y + 1) * img.w) as usize];
            for (d, &(x0, x1, tx)) in out.iter_mut().zip(cols.iter()) {
                *d = lerp_px(r[x0 as usize], r[x1 as usize], tx);
            }
        };
        let (stride, left) = (self.stride as usize, clip.x as usize);
        par::bands(self.px, stride, clip.y..clip.bottom(), 4 * n, |ys, px| {
            let (mut upper, mut lower, mut out) = (vec![0u32; n], vec![0u32; n], vec![0u32; n]);
            let mut have = (-1, -1);
            for (py, row) in ys.zip(px.chunks_mut(stride)) {
                let sy = ((py - dst.y) as f32 + 0.5) * fy - 0.5;
                let y0 = (sy.floor() as i32).clamp(0, img.h - 1);
                let y1 = (y0 + 1).min(img.h - 1);
                let ty = ((sy - y0 as f32).clamp(0.0, 1.0) * 256.0) as u32;
                if have.0 != y0 {
                    if have.1 == y0 {
                        std::mem::swap(&mut upper, &mut lower);
                        have.1 = -1;
                    } else {
                        across(y0, &mut upper);
                    }
                    have.0 = y0;
                }
                if have.1 != y1 {
                    across(y1, &mut lower);
                    have.1 = y1;
                }
                rows::mix(&mut out, &upper, &lower, ty);
                if op < 256 {
                    for p in out.iter_mut() {
                        *p = scale_px(*p, op);
                    }
                }
                rows::blend(&mut row[left..left + n], &out);
            }
        });
    }

    /// Graustufen-Maske (Abdeckung 0..255) in einer Farbe einmischen – für Schrift und Symbole.
    pub fn draw_mask(&mut self, mask: &[u8], mw: i32, mh: i32, x: i32, y: i32, c: Color) {
        let src = c.premul();
        let dst = Rect::new(x, y, mw, mh).intersect(&self.clip);
        for py in dst.y..dst.bottom() {
            let row = ((py - y) * mw) as usize;
            for px in dst.x..dst.right() {
                let m = mask[row + (px - x) as usize] as u32;
                if m == 0 {
                    continue;
                }
                let s = if m == 255 { src } else { scale_px(src, m + (m >> 7)) };
                self.put_blend(px, py, s);
            }
        }
    }

    /// Wie `draw_mask`, überspringt aber den (leeren) Bereich `skip` (relativ zur Maske)
    pub fn draw_mask_ring(&mut self, mask: &[u8], mw: i32, mh: i32, x: i32, y: i32, c: Color, skip: Rect) {
        let src = c.premul();
        let dst = Rect::new(x, y, mw, mh).intersect(&self.clip);
        let skip = skip.translate(x, y);
        if dst.is_empty() {
            return;
        }
        for py in dst.y..dst.bottom() {
            let row = ((py - y) * mw) as usize;
            let (mut a, mut b) = (dst.right(), dst.right());
            if py >= skip.y && py < skip.bottom() && !skip.is_empty() {
                a = skip.x.clamp(dst.x, dst.right());
                b = skip.right().clamp(a, dst.right());
            }
            for (a, b) in [(dst.x, a), (b, dst.right())] {
                let (i, j) = ((py * self.stride + a) as usize, row + (a - x) as usize);
                let n = (b - a) as usize;
                if n > 0 {
                    rows::mask(&mut self.px[i..i + n], &mask[j..j + n], src);
                }
            }
        }
    }

    /// Bereich als eigenes Bild kopieren.
    /// Seit `snapshot(r)` Gezeichnetes einblenden: 0 = wie vorher, 1 = wie jetzt
    pub fn reveal(&mut self, before: &Image, r: Rect, t: f32) {
        let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
        let c = r.intersect(&self.bounds());
        if t >= 256 || before.w < c.w || before.h < c.h {
            return;
        }
        for y in 0..c.h {
            let (d, b) = (((c.y + y) * self.stride + c.x) as usize, (y * before.w) as usize);
            rows::fade(&mut self.px[d..d + c.w as usize], &before.px[b..b + c.w as usize], t);
        }
    }

    pub fn snapshot(&self, r: Rect) -> Image {
        let r = r.intersect(&self.bounds());
        let mut img = Image::new(r.w, r.h);
        for y in 0..r.h {
            let s = ((r.y + y) * self.stride + r.x) as usize;
            img.px[(y * r.w) as usize..((y + 1) * r.w) as usize].copy_from_slice(&self.px[s..s + r.w as usize]);
        }
        img
    }
}

#[inline]
pub fn lerp_px(a: u32, b: u32, t: u32) -> u32 {
    // t in 0..=256
    let inv = 256 - t;
    let rb = (((a & 0x00ff00ff) * inv + (b & 0x00ff00ff) * t) >> 8) & 0x00ff00ff;
    let ag = ((((a >> 8) & 0x00ff00ff) * inv + ((b >> 8) & 0x00ff00ff) * t)) & 0xff00ff00;
    rb | ag
}

/// Abgerundetes Rechteck als Abstandsfeld.
pub struct RRect {
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) hw: f32,
    pub(crate) hh: f32,
    pub(crate) r: f32,
    pub(crate) smooth: bool,
}

impl RRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32, r: f32, smooth: bool) -> RRect {
        let r = if smooth { r * 1.2 } else { r };
        RRect { cx: x + w / 2.0, cy: y + h / 2.0, hw: w / 2.0, hh: h / 2.0, r: r.min(w / 2.0).min(h / 2.0).max(0.0), smooth }
    }

    /// Vorzeichenbehafteter Abstand zum Rand (negativ = innen).
    #[inline]
    pub fn distance(&self, px: f32, py: f32) -> f32 {
        let qx = (px - self.cx).abs() - (self.hw - self.r);
        let qy = (py - self.cy).abs() - (self.hh - self.r);
        let outside = if qx > 0.0 && qy > 0.0 {
            if self.smooth && self.r > 2.0 {
                // Superellipse (Exponent 2,8) mit etwas größerem Radius (siehe new()): wirkt wie
                // Apples kontinuierliche Ecken und geht ohne Knick in die Geraden über.
                let n = 2.8f32;
                (qx.powf(n) + qy.powf(n)).powf(1.0 / n)
            } else {
                (qx * qx + qy * qy).sqrt()
            }
        } else {
            qx.max(qy).min(0.0) + qx.max(0.0) + qy.max(0.0)
        };
        outside - self.r
    }

    #[inline]
    pub fn coverage(&self, px: f32, py: f32) -> f32 {
        (0.5 - self.distance(px, py)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod rand_tests {
    use super::*;

    /// Beliebige Lagen und Ausschnitte, auch ganz außerhalb: nie abstürzen, nie außerhalb zeichnen
    #[test]
    fn zufaellige_ausschnitte() {
        let mut x = 7u32;
        let mut rnd = |n: i32| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % n as u32) as i32
        };
        let pal = crate::theme::Palette::from_settings(&crate::settings::Settings::default());
        let mut img = Image::new(64, 64);
        img.px.fill(0x8040_2010);
        let wall = Image::new(120, 90);
        for i in 0..6000 {
            let mut frame = Image::new(120, 90);
            frame.px.fill(0xff11_2233);
            let clip = Rect::new(rnd(160) - 20, rnd(130) - 20, rnd(90), rnd(90));
            let r = Rect::new(rnd(260) - 90, rnd(220) - 90, rnd(130), rnd(130));
            let mut cv = frame.canvas();
            cv.set_clip(clip);
            let c = Color::WHITE.with_alpha(if i % 2 == 0 { 0.5 } else { 1.0 });
            let rad = rnd(30) as f32;
            match i % 10 {
                0 | 1 => cv.draw_image(&img, r.x, r.y, 1.0),
                2 => cv.draw_image(&img, r.x, r.y, 0.4),
                3 => cv.fill_rect(r, c),
                4 => cv.fill_rrect(r, rad, &Paint::Solid(c), true),
                5 => cv.draw_image_scaled(&img, r, 1.0),
                6 => cv.draw_image_stretch_fast(&img, r, i % 4 == 0),
                7 => cv.copy_image(&img, r.x, r.y),
                8 => crate::glass::blur_behind(&mut cv, r, rad, &pal),
                _ => {
                    crate::glass::copy_rounded(&mut cv, r, rad, &wall);
                    crate::glass::panel(&mut cv, r, rad, &pal, true);
                    crate::glass::rim(&mut cv, r, rad, 1.0);
                }
            }
            let ok = clip.intersect(&Rect::new(0, 0, 120, 90));
            for (j, &p) in frame.px.iter().enumerate() {
                assert!(p == 0xff11_2233 || ok.contains(j as i32 % 120, j as i32 / 120), "Schritt {i}: {clip:?} {r:?}");
            }
        }
    }
}
