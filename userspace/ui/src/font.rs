//! Eigener TrueType-Leser mit Glyphen-Cache.
//!
//! Liest die Tabellen head, hhea, maxp, hmtx, cmap (Format 4 und 12), loca und glyf
//! (einfache und zusammengesetzte Glyphen). Glyphen werden einmal pro Größe gerastert und
//! danach aus dem Cache gezeichnet.

use crate::canvas::{Canvas, Color};
use crate::raster::{Pt, Rasterizer};
use std::cell::RefCell;
use std::collections::HashMap;

pub struct Font {
    data: Vec<u8>,
    units_per_em: f32,
    ascent: f32,
    descent: f32,
    line_gap: f32,
    num_hmetrics: usize,
    loca_long: bool,
    num_glyphs: u16,
    tbl_hmtx: usize,
    tbl_loca: usize,
    tbl_glyf: usize,
    cmap: Cmap,
    cache: RefCell<HashMap<(u16, u32, u8), std::rc::Rc<Glyph>>>,
    char_cache: RefCell<HashMap<char, u16>>,
}

enum Cmap {
    Fmt4 { off: usize },
    Fmt12 { off: usize },
    None,
}

/// Gerasterte Glyphe.
pub struct Glyph {
    pub w: i32,
    pub h: i32,
    pub left: i32,
    pub top: i32,
    pub mask: Vec<u8>,
}

fn u16_at(d: &[u8], o: usize) -> u16 {
    d.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).unwrap_or(0)
}
fn i16_at(d: &[u8], o: usize) -> i16 {
    u16_at(d, o) as i16
}
fn u32_at(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

/// Schriften ohne Dateisystem (Browser-Vorschau): Dateiname → Inhalt
static EMBEDDED: std::sync::Mutex<Vec<(String, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

/// Schrift unter ihrem Dateinamen bereitstellen; `Font::load` nimmt sie dann statt der Datei.
pub fn register(name: &str, data: Vec<u8>) {
    if let Ok(mut e) = EMBEDDED.lock() {
        e.push((name.to_string(), data));
    }
}

impl Font {
    pub fn load(path: &str) -> Option<Font> {
        let name = path.rsplit('/').next().unwrap_or(path);
        if let Some(d) = EMBEDDED.lock().ok().and_then(|e| e.iter().find(|(n, _)| n == name).map(|(_, d)| d.clone())) {
            return Font::from_bytes(d);
        }
        Font::from_bytes(std::fs::read(path).ok()?)
    }

    pub fn from_bytes(data: Vec<u8>) -> Option<Font> {
        let num_tables = u16_at(&data, 4) as usize;
        let mut tables = HashMap::new();
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = data.get(rec..rec + 4)?;
            tables.insert([tag[0], tag[1], tag[2], tag[3]], u32_at(&data, rec + 8) as usize);
        }
        let t = |n: &[u8; 4]| tables.get(n).copied();
        let head = t(b"head")?;
        let hhea = t(b"hhea")?;
        let maxp = t(b"maxp")?;
        let cmap_off = t(b"cmap")?;

        let mut cmap = Cmap::None;
        let n_sub = u16_at(&data, cmap_off + 2) as usize;
        let mut best = 0;
        for i in 0..n_sub {
            let rec = cmap_off + 4 + i * 8;
            let platform = u16_at(&data, rec);
            let encoding = u16_at(&data, rec + 2);
            let off = cmap_off + u32_at(&data, rec + 4) as usize;
            let fmt = u16_at(&data, off);
            let score = match (platform, encoding, fmt) {
                (3, 10, 12) | (0, 4, 12) | (0, 6, 12) => 3,
                (3, 1, 4) | (0, 3, 4) => 2,
                (0, _, 4) => 1,
                _ => 0,
            };
            if score > best {
                best = score;
                cmap = if fmt == 12 { Cmap::Fmt12 { off } } else { Cmap::Fmt4 { off } };
            }
        }

        Some(Font {
            units_per_em: u16_at(&data, head + 18) as f32,
            loca_long: i16_at(&data, head + 50) != 0,
            ascent: i16_at(&data, hhea + 4) as f32,
            descent: i16_at(&data, hhea + 6) as f32,
            line_gap: i16_at(&data, hhea + 8) as f32,
            num_hmetrics: u16_at(&data, hhea + 34) as usize,
            num_glyphs: u16_at(&data, maxp + 4),
            tbl_hmtx: t(b"hmtx")?,
            tbl_loca: t(b"loca")?,
            tbl_glyf: t(b"glyf")?,
            cmap,
            data,
            cache: RefCell::new(HashMap::new()),
            char_cache: RefCell::new(HashMap::new()),
        })
    }

    pub fn glyph_index(&self, c: char) -> u16 {
        if let Some(g) = self.char_cache.borrow().get(&c) {
            return *g;
        }
        let g = self.lookup(c as u32);
        self.char_cache.borrow_mut().insert(c, g);
        g
    }

    fn lookup(&self, cp: u32) -> u16 {
        let d = &self.data;
        match self.cmap {
            Cmap::Fmt4 { off } => {
                if cp > 0xffff {
                    return 0;
                }
                let segx2 = u16_at(d, off + 6) as usize;
                let ends = off + 14;
                let starts = ends + segx2 + 2;
                let deltas = starts + segx2;
                let ranges = deltas + segx2;
                // Binäre Suche über die Segmente.
                let (mut lo, mut hi) = (0usize, segx2 / 2);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let end = u16_at(d, ends + mid * 2) as u32;
                    if end < cp {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let i = lo;
                if i >= segx2 / 2 {
                    return 0;
                }
                let start = u16_at(d, starts + i * 2) as u32;
                if cp < start {
                    return 0;
                }
                let delta = u16_at(d, deltas + i * 2);
                let range = u16_at(d, ranges + i * 2) as usize;
                if range == 0 {
                    return (cp as u16).wrapping_add(delta);
                }
                let gi = u16_at(d, ranges + i * 2 + range + (cp - start) as usize * 2);
                if gi == 0 {
                    0
                } else {
                    gi.wrapping_add(delta)
                }
            }
            Cmap::Fmt12 { off } => {
                let n = u32_at(d, off + 12) as usize;
                let (mut lo, mut hi) = (0usize, n);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let g = off + 16 + mid * 12;
                    let s = u32_at(d, g);
                    let e = u32_at(d, g + 4);
                    if cp < s {
                        hi = mid;
                    } else if cp > e {
                        lo = mid + 1;
                    } else {
                        return (u32_at(d, g + 8) + (cp - s)) as u16;
                    }
                }
                0
            }
            Cmap::None => 0,
        }
    }

    pub fn scale(&self, px: f32) -> f32 {
        px / self.units_per_em
    }
    pub fn ascent(&self, px: f32) -> f32 {
        self.ascent * self.scale(px)
    }
    pub fn descent(&self, px: f32) -> f32 {
        self.descent * self.scale(px)
    }
    pub fn line_height(&self, px: f32) -> f32 {
        (self.ascent - self.descent + self.line_gap) * self.scale(px)
    }

    pub fn advance(&self, g: u16, px: f32) -> f32 {
        let i = (g as usize).min(self.num_hmetrics.saturating_sub(1));
        u16_at(&self.data, self.tbl_hmtx + i * 4) as f32 * self.scale(px)
    }

    fn glyph_range(&self, g: u16) -> Option<(usize, usize)> {
        if g >= self.num_glyphs {
            return None;
        }
        let (a, b) = if self.loca_long {
            (u32_at(&self.data, self.tbl_loca + g as usize * 4) as usize, u32_at(&self.data, self.tbl_loca + g as usize * 4 + 4) as usize)
        } else {
            (u16_at(&self.data, self.tbl_loca + g as usize * 2) as usize * 2, u16_at(&self.data, self.tbl_loca + g as usize * 2 + 2) as usize * 2)
        };
        if b <= a {
            None
        } else {
            Some((self.tbl_glyf + a, self.tbl_glyf + b))
        }
    }

    /// Umrisse einer Glyphe in Font-Einheiten (y nach oben), als Konturen aus Linien und Kurven.
    fn outline(&self, g: u16, xf: [f32; 6], out: &mut Vec<Vec<(Pt, bool)>>, depth: u32) {
        let Some((start, _end)) = self.glyph_range(g) else { return };
        let d = &self.data;
        let ncont = i16_at(d, start);
        if ncont >= 0 {
            let ncont = ncont as usize;
            let ends: Vec<usize> = (0..ncont).map(|i| u16_at(d, start + 10 + i * 2) as usize).collect();
            let npts = ends.last().map(|e| e + 1).unwrap_or(0);
            let ilen = u16_at(d, start + 10 + ncont * 2) as usize;
            let mut p = start + 12 + ncont * 2 + ilen;
            // Flags
            let mut flags = Vec::with_capacity(npts);
            while flags.len() < npts {
                let f = d.get(p).copied().unwrap_or(0);
                p += 1;
                flags.push(f);
                if f & 8 != 0 {
                    let r = d.get(p).copied().unwrap_or(0);
                    p += 1;
                    for _ in 0..r {
                        flags.push(f);
                    }
                }
            }
            flags.truncate(npts);
            // Koordinaten
            let mut xs = Vec::with_capacity(npts);
            let mut v = 0i32;
            for &f in &flags {
                if f & 2 != 0 {
                    let dx = d.get(p).copied().unwrap_or(0) as i32;
                    p += 1;
                    v += if f & 16 != 0 { dx } else { -dx };
                } else if f & 16 == 0 {
                    v += i16_at(d, p) as i32;
                    p += 2;
                }
                xs.push(v);
            }
            let mut ys = Vec::with_capacity(npts);
            v = 0;
            for &f in &flags {
                if f & 4 != 0 {
                    let dy = d.get(p).copied().unwrap_or(0) as i32;
                    p += 1;
                    v += if f & 32 != 0 { dy } else { -dy };
                } else if f & 32 == 0 {
                    v += i16_at(d, p) as i32;
                    p += 2;
                }
                ys.push(v);
            }
            let mut s = 0;
            for &e in &ends {
                let contour: Vec<(Pt, bool)> = (s..=e.min(npts.saturating_sub(1)))
                    .map(|i| {
                        let (x, y) = (xs[i] as f32, ys[i] as f32);
                        (Pt::new(xf[0] * x + xf[2] * y + xf[4], xf[1] * x + xf[3] * y + xf[5]), flags[i] & 1 != 0)
                    })
                    .collect();
                out.push(contour);
                s = e + 1;
            }
        } else if depth < 6 {
            // Zusammengesetzte Glyphe
            let mut p = start + 10;
            loop {
                let flags = u16_at(d, p);
                let gi = u16_at(d, p + 2);
                p += 4;
                let (dx, dy) = if flags & 1 != 0 {
                    let r = (i16_at(d, p) as f32, i16_at(d, p + 2) as f32);
                    p += 4;
                    r
                } else {
                    let r = (d.get(p).copied().unwrap_or(0) as i8 as f32, d.get(p + 1).copied().unwrap_or(0) as i8 as f32);
                    p += 2;
                    r
                };
                let f2 = |o: usize| i16_at(d, o) as f32 / 16384.0;
                let (mut a, mut b, mut c, mut dd) = (1.0, 0.0, 0.0, 1.0);
                if flags & 8 != 0 {
                    a = f2(p);
                    dd = a;
                    p += 2;
                } else if flags & 0x40 != 0 {
                    a = f2(p);
                    dd = f2(p + 2);
                    p += 4;
                } else if flags & 0x80 != 0 {
                    a = f2(p);
                    b = f2(p + 2);
                    c = f2(p + 4);
                    dd = f2(p + 6);
                    p += 8;
                }
                // Lokale Transformation mit der äußeren verketten.
                let m = [
                    xf[0] * a + xf[2] * b,
                    xf[1] * a + xf[3] * b,
                    xf[0] * c + xf[2] * dd,
                    xf[1] * c + xf[3] * dd,
                    xf[0] * dx + xf[2] * dy + xf[4],
                    xf[1] * dx + xf[3] * dy + xf[5],
                ];
                self.outline(gi, m, out, depth + 1);
                if flags & 0x20 == 0 {
                    break;
                }
            }
        }
    }

    /// Glyphe in Pixelgröße `px` rastern (mit Viertelpixel-Versatz `sub` für sauberere Abstände).
    pub fn glyph(&self, g: u16, px: f32, sub: u8) -> std::rc::Rc<Glyph> {
        let key = (g, (px * 4.0) as u32, sub);
        if let Some(gl) = self.cache.borrow().get(&key) {
            return gl.clone();
        }
        let s = self.scale(px);
        let mut contours = Vec::new();
        // Font-Einheiten → Pixel, y spiegeln.
        self.outline(g, [s, 0.0, 0.0, -s, sub as f32 * 0.25, 0.0], &mut contours, 0);
        let gl = std::rc::Rc::new(rasterize(&contours));
        self.cache.borrow_mut().insert(key, gl.clone());
        gl
    }

    /// Breite eines Textes in Pixeln.
    pub fn measure(&self, text: &str, px: f32) -> f32 {
        text.chars().map(|c| self.advance(self.glyph_index(c), px)).sum()
    }

    /// Text zeichnen; `y` ist die Grundlinie. Gibt die Endposition x zurück.
    pub fn draw(&self, cv: &mut Canvas, x: f32, y: f32, text: &str, px: f32, color: Color) -> f32 {
        let mut pen = x;
        for c in text.chars() {
            let g = self.glyph_index(c);
            let sub = ((pen.fract() * 4.0) as u8).min(3);
            let gl = self.glyph(g, px, sub);
            if gl.w > 0 {
                cv.draw_mask(&gl.mask, gl.w, gl.h, pen.floor() as i32 + gl.left, y.round() as i32 - gl.top, color);
            }
            pen += self.advance(g, px);
        }
        pen
    }

    /// Text auf eine Breite kürzen und bei Bedarf mit „…“ abschließen.
    pub fn ellipsize(&self, text: &str, px: f32, max_w: f32) -> String {
        if self.measure(text, px) <= max_w {
            return text.to_string();
        }
        let dots = self.measure("…", px);
        let mut out = String::new();
        let mut w = 0.0;
        for c in text.chars() {
            let a = self.advance(self.glyph_index(c), px);
            if w + a + dots > max_w {
                break;
            }
            w += a;
            out.push(c);
        }
        out.push('…');
        out
    }
}

fn rasterize(contours: &[Vec<(Pt, bool)>]) -> Glyph {
    let mut minx = f32::MAX;
    let mut miny = f32::MAX;
    let mut maxx = f32::MIN;
    let mut maxy = f32::MIN;
    for c in contours {
        for (p, _) in c {
            minx = minx.min(p.x);
            miny = miny.min(p.y);
            maxx = maxx.max(p.x);
            maxy = maxy.max(p.y);
        }
    }
    if minx > maxx {
        return Glyph { w: 0, h: 0, left: 0, top: 0, mask: Vec::new() };
    }
    let left = minx.floor() as i32;
    let top = miny.floor() as i32;
    let w = (maxx.ceil() as i32 - left + 2) as usize;
    let h = (maxy.ceil() as i32 - top + 1) as usize;
    let mut r = Rasterizer::new(w, h);
    let off = |p: Pt| Pt::new(p.x - left as f32, p.y - top as f32);

    for c in contours {
        if c.len() < 2 {
            continue;
        }
        // Startpunkt: erster Punkt auf der Kurve (oder Mitte zwischen zwei Kontrollpunkten).
        let n = c.len();
        let first_on = c.iter().position(|(_, on)| *on);
        let (start, mut i0) = match first_on {
            Some(i) => (c[i].0, i),
            None => (c[0].0.lerp(c[1].0, 0.5), 0),
        };
        let mut cur = start;
        let mut ctrl: Option<Pt> = None;
        for k in 1..=n {
            i0 += 1;
            let (p, on) = c[i0 % n];
            match (on, ctrl) {
                (true, None) => {
                    r.line(off(cur), off(p));
                    cur = p;
                }
                (true, Some(cp)) => {
                    r.quad(off(cur), off(cp), off(p));
                    cur = p;
                    ctrl = None;
                }
                (false, None) => ctrl = Some(p),
                (false, Some(cp)) => {
                    let mid = cp.lerp(p, 0.5);
                    r.quad(off(cur), off(cp), off(mid));
                    cur = mid;
                    ctrl = Some(p);
                }
            }
            let _ = k;
        }
        match ctrl {
            Some(cp) => r.quad(off(cur), off(cp), off(start)),
            None => r.line(off(cur), off(start)),
        }
    }
    Glyph { w: w as i32, h: h as i32, left, top: -top, mask: r.into_mask() }
}

/// Die Schriften des Systems.
pub struct Fonts {
    pub regular: Option<Font>,
    pub semibold: Option<Font>,
    pub mono: Option<Font>,
}

impl Fonts {
    /// Lädt die Schriften aus /usr/share/fonts/lucent (oder einem anderen Ordner).
    pub fn load(dir: &str) -> Fonts {
        let f = |n: &str| Font::load(&format!("{dir}/{n}"));
        let regular = f("Inter-Regular.ttf");
        let semibold = f("Inter-SemiBold.ttf");
        let mono = f("JetBrainsMono-Regular.ttf");
        Fonts { regular, semibold, mono }
    }
    pub fn ui(&self) -> Option<&Font> {
        self.regular.as_ref().or(self.semibold.as_ref())
    }
    pub fn bold(&self) -> Option<&Font> {
        self.semibold.as_ref().or(self.regular.as_ref())
    }
    pub fn mono(&self) -> Option<&Font> {
        self.mono.as_ref().or(self.regular.as_ref())
    }
}
