//! Glas-Effekt und Hintergrundbild.
//!
//! Sparsam umgesetzt: Die Unschärfe wird auf einer auf ein Viertel verkleinerten Kopie
//! berechnet (16-mal weniger Pixel) und beim Zurückschreiben weich hochskaliert. Bei
//! weichgezeichneten Inhalten sieht man den Unterschied nicht.

use crate::canvas::{lerp_px, Canvas, Color, Image, Paint, RRect, Rect};
use crate::theme::Palette;

const DOWN: i32 = 4;

/// Zeichnet eine Glasfläche: Hintergrund weichzeichnen, tönen, Glanz und Rand.
/// `strong` = dichtere Fläche (Suche, Menüs).
pub fn panel(cv: &mut Canvas, r: Rect, radius: f32, pal: &Palette, strong: bool) {
    if pal.blur > 0.5 {
        blur_behind(cv, r, radius, pal.blur, pal.vibrancy, pal.brightness);
    }
    let surface = if strong { pal.surface_strong } else { pal.surface };
    cv.fill_rrect(r, radius, &Paint::Solid(surface), true);
    if pal.noise > 0.0 {
        grain(cv, r, radius, pal.noise);
    }
    cv.fill_rrect(r, radius, &pal.sheen, true);
    // Rand mit hellerer Oberkante („spiegelnde Kante“).
    let edge = Paint::VGradient(vec![(0.0, pal.glow), (0.12, pal.border), (1.0, pal.border.mul_alpha(0.7))]);
    cv.stroke_rrect(r, radius, 1.0, &edge, true);
}

/// Inhalt unter `r` (in Form eines abgerundeten Rechtecks) weichzeichnen.
pub fn blur_behind(cv: &mut Canvas, r: Rect, radius: f32, blur: f32, vibrancy: f32, brightness: f32) {
    blur_shape(cv, r, radius, true, blur, vibrancy, brightness);
}

/// Glas in Kreisform (Mitte, Radius) – echter Kreis statt weicher Superellipse
pub fn circle(cv: &mut Canvas, cx: f32, cy: f32, rad: f32, pal: &Palette, strong: bool) {
    let r = Rect::new((cx - rad).round() as i32, (cy - rad).round() as i32, (2.0 * rad).round() as i32, (2.0 * rad).round() as i32);
    let rad = r.w as f32 / 2.0;
    if pal.blur > 0.5 {
        blur_shape(cv, r, rad, false, pal.blur, pal.vibrancy, pal.brightness);
    }
    let surface = if strong { pal.surface_strong } else { pal.surface };
    cv.fill_rrect(r, rad, &Paint::Solid(surface), false);
    cv.fill_rrect(r, rad, &pal.sheen, false);
    let edge = Paint::VGradient(vec![(0.0, pal.glow), (0.12, pal.border), (1.0, pal.border.mul_alpha(0.7))]);
    cv.stroke_rrect(r, rad, 1.0, &edge, false);
}

fn blur_shape(cv: &mut Canvas, r: Rect, radius: f32, smooth: bool, blur: f32, vibrancy: f32, brightness: f32) {
    let full = r;
    let r = r.intersect(&cv.clip());
    if r.is_empty() {
        return;
    }
    // Etwas Rand mitnehmen, damit die Kanten nicht ausbleichen.
    let pad = (blur as i32).min(48);
    let src = Rect::new(r.x - pad, r.y - pad, r.w + 2 * pad, r.h + 2 * pad).intersect(&cv.bounds());
    let mut small = downscale(cv, src);
    let rad = ((blur / DOWN as f32) / 2.0).max(1.0) as i32;
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    if (vibrancy - 1.0).abs() > 0.01 || (brightness - 1.0).abs() > 0.01 {
        adjust(&mut small, vibrancy, brightness);
    }
    // Zurückschreiben, maskiert durch die Form.
    // Form immer vom ganzen Rechteck (nicht vom beschnittenen Teil)
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, smooth);
    let fx = small.w as f32 / src.w as f32;
    let fy = small.h as f32 / src.h as f32;
    let corner = (radius * 1.2).ceil() as i32 + 1;
    for py in r.y..r.bottom() {
        let sy = ((py - src.y) as f32 + 0.5) * fy - 0.5;
        let y0 = (sy.floor() as i32).clamp(0, small.h - 1);
        let y1 = (y0 + 1).min(small.h - 1);
        let ty = ((sy - y0 as f32).clamp(0.0, 1.0) * 256.0) as u32;
        let corner_row = py < full.y + corner || py >= full.bottom() - corner;
        for px in r.x..r.right() {
            let cov = if corner_row || px < full.x + 1 || px >= full.right() - 1 {
                shape.coverage(px as f32 + 0.5, py as f32 + 0.5)
            } else {
                1.0
            };
            if cov <= 0.0 {
                continue;
            }
            let sx = ((px - src.x) as f32 + 0.5) * fx - 0.5;
            let x0 = (sx.floor() as i32).clamp(0, small.w - 1);
            let x1 = (x0 + 1).min(small.w - 1);
            let tx = ((sx - x0 as f32).clamp(0.0, 1.0) * 256.0) as u32;
            let a = lerp_px(small.px[(y0 * small.w + x0) as usize], small.px[(y0 * small.w + x1) as usize], tx);
            let b = lerp_px(small.px[(y1 * small.w + x0) as usize], small.px[(y1 * small.w + x1) as usize], tx);
            let v = lerp_px(a, b, ty);
            let i = (py * cv.stride + px) as usize;
            cv.px[i] = if cov >= 1.0 { v } else { lerp_px(cv.px[i], v, (cov * 256.0) as u32) };
        }
    }
}

/// Ganzes Bild einmal weichzeichnen (Vorrat für Glas über dem Hintergrundbild)
pub fn blurred(img: &Image, blur: f32, vibrancy: f32, brightness: f32) -> Image {
    let mut out = img.clone();
    let (w, h) = (out.w, out.h);
    let mut cv = out.canvas();
    blur_behind(&mut cv, Rect::new(0, 0, w, h), 0.0, blur, vibrancy, brightness);
    out
}

/// Glas aus einem vorberechneten, bildschirmgroßen Unschärfe-Bild: nur kopieren, an den
/// abgerundeten Ecken kantengeglättet
pub fn copy_rounded(cv: &mut Canvas, r: Rect, radius: f32, src: &Image) {
    let r0 = r;
    let r = r.intersect(&cv.clip()).intersect(&Rect::new(0, 0, src.w, src.h));
    if r.is_empty() {
        return;
    }
    let shape = RRect::new(r0.x as f32, r0.y as f32, r0.w as f32, r0.h as f32, radius, true);
    let corner = (radius * 1.2).ceil() as i32 + 1;
    for py in r.y..r.bottom() {
        let row = (py * cv.stride) as usize;
        let srow = (py * src.w) as usize;
        let corner_row = py < r0.y + corner || py >= r0.bottom() - corner;
        if !corner_row {
            // Innen: ganze Zeile am Stück kopieren (bis auf die Kantenpixel)
            let (a, b) = ((r.x).max(r0.x + 1), (r.right()).min(r0.right() - 1));
            if b > a {
                cv.px[row + a as usize..row + b as usize].copy_from_slice(&src.px[srow + a as usize..srow + b as usize]);
            }
            for px in [r0.x, r0.right() - 1] {
                if px >= r.x && px < r.right() {
                    let cov = shape.coverage(px as f32 + 0.5, py as f32 + 0.5);
                    let i = row + px as usize;
                    cv.px[i] = lerp_px(cv.px[i], src.px[srow + px as usize], (cov * 256.0) as u32);
                }
            }
            continue;
        }
        for px in r.x..r.right() {
            let cov = shape.coverage(px as f32 + 0.5, py as f32 + 0.5);
            if cov <= 0.0 {
                continue;
            }
            let i = row + px as usize;
            let v = src.px[srow + px as usize];
            cv.px[i] = if cov >= 1.0 { v } else { lerp_px(cv.px[i], v, (cov * 256.0) as u32) };
        }
    }
}

fn downscale(cv: &Canvas, r: Rect) -> Image {
    let w = (r.w + DOWN - 1) / DOWN;
    let h = (r.h + DOWN - 1) / DOWN;
    let mut img = Image::new(w.max(1), h.max(1));
    for y in 0..h {
        for x in 0..w {
            let (mut a, mut rr, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for dy in 0..DOWN {
                let sy = r.y + y * DOWN + dy;
                if sy >= r.bottom() {
                    break;
                }
                for dx in 0..DOWN {
                    let sx = r.x + x * DOWN + dx;
                    if sx >= r.right() {
                        break;
                    }
                    let p = cv.get(sx, sy);
                    a += p >> 24;
                    rr += p >> 16 & 255;
                    g += p >> 8 & 255;
                    b += p & 255;
                    n += 1;
                }
            }
            let n = n.max(1);
            img.px[(y * w + x) as usize] = (a / n) << 24 | (rr / n) << 16 | (g / n) << 8 | b / n;
        }
    }
    img
}

/// Kastenunschärfe (gleitender Mittelwert) – drei Durchläufe ergeben fast eine Gaußkurve.
pub fn box_blur(img: &mut Image, r: i32) {
    if r < 1 {
        return;
    }
    let (w, h) = (img.w, img.h);
    let mut tmp = vec![0u32; img.px.len()];
    let pass = |src: &[u32], dst: &mut [u32], len: i32, count: i32, step: i32, line: i32| {
        let div = (2 * r + 1) as u32;
        for l in 0..count {
            let base = l * line;
            let at = |i: i32| src[(base + i.clamp(0, len - 1) * step) as usize];
            let (mut sa, mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32, 0u32);
            for i in -r..=r {
                let p = at(i);
                sa += p >> 24;
                sr += p >> 16 & 255;
                sg += p >> 8 & 255;
                sb += p & 255;
            }
            for i in 0..len {
                dst[(base + i * step) as usize] = (sa / div) << 24 | (sr / div) << 16 | (sg / div) << 8 | sb / div;
                let add = at(i + r + 1);
                let sub = at(i - r);
                sa = sa + (add >> 24) - (sub >> 24);
                sr = sr + (add >> 16 & 255) - (sub >> 16 & 255);
                sg = sg + (add >> 8 & 255) - (sub >> 8 & 255);
                sb = sb + (add & 255) - (sub & 255);
            }
        }
    };
    pass(&img.px, &mut tmp, w, h, 1, w); // waagerecht
    pass(&tmp, &mut img.px, h, w, w, 1); // senkrecht
}

/// Sättigung und Helligkeit anpassen (macOS-„Vibrancy“).
fn adjust(img: &mut Image, sat: f32, bright: f32) {
    let s = (sat * 256.0) as i32;
    let b = (bright * 256.0) as i32;
    for p in img.px.iter_mut() {
        let a = (*p >> 24) as i32;
        let (r, g, bl) = ((*p >> 16 & 255) as i32, (*p >> 8 & 255) as i32, (*p & 255) as i32);
        let l = (r * 54 + g * 183 + bl * 19) >> 8;
        let f = |c: i32| ((((l + ((c - l) * s >> 8)) * b) >> 8).clamp(0, a)) as u32;
        *p = (a as u32) << 24 | f(r) << 16 | f(g) << 8 | f(bl);
    }
}

/// Feines Korn für Milchglas (deterministisch, damit nichts flackert).
fn grain(cv: &mut Canvas, r: Rect, radius: f32, amount: f32) {
    let r = r.intersect(&cv.clip());
    let shape = RRect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, true);
    let amp = (amount * 255.0) as i32;
    for py in r.y..r.bottom() {
        for px in r.x..r.right() {
            if shape.distance(px as f32 + 0.5, py as f32 + 0.5) > 0.0 {
                continue;
            }
            let mut h = (px as u32).wrapping_mul(374761393) ^ (py as u32).wrapping_mul(668265263);
            h = (h ^ (h >> 13)).wrapping_mul(1274126177);
            let n = ((h >> 24) as i32 - 128) * amp / 128;
            let i = (py * cv.stride + px) as usize;
            let p = cv.px[i];
            let a = (p >> 24) as i32;
            let f = |c: u32| ((c as i32 + n).clamp(0, a)) as u32;
            cv.px[i] = (a as u32) << 24 | f(p >> 16 & 255) << 16 | f(p >> 8 & 255) << 8 | f(p & 255);
        }
    }
}

/// Der „Aurora“-Hintergrund des Vorbilds, berechnet statt als Bilddatei geladen:
/// spart Speicherplatz und passt sich jeder Auflösung an.
pub fn aurora(w: i32, h: i32) -> Image {
    // (Mitte x, Mitte y, Radius x, Radius y, Farbe) – wie die CSS-Verläufe der Vorschau.
    let blobs = [
        (0.22, 0.30, 0.45, 0.60, Color::rgba(10, 132, 255, 0.95)),
        (0.62, 0.22, 0.40, 0.50, Color::rgba(120, 80, 235, 0.90)),
        (0.85, 0.78, 0.40, 0.50, Color::rgba(255, 55, 110, 0.75)),
        (0.38, 0.92, 0.45, 0.38, Color::rgba(70, 210, 255, 0.55)),
        (0.95, 0.05, 0.22, 0.26, Color::rgba(255, 159, 10, 0.45)),
        (0.05, 0.95, 0.26, 0.30, Color::rgba(191, 90, 242, 0.45)),
    ];
    gradient_blobs(w, h, Color::rgb(11, 11, 26), Color::rgb(18, 10, 36), &blobs)
}

/// Weiche Farbflecken auf einem Verlauf (Grundlage aller eingebauten Hintergründe)
pub fn gradient_blobs(w: i32, h: i32, c0: Color, c1: Color, blobs: &[(f32, f32, f32, f32, Color)]) -> Image {
    // Auf einem Achtel der Auflösung rechnen, dann weich hochskalieren.
    let (sw, sh) = ((w / 8).max(2), (h / 8).max(2));
    let mut small = vec![[0f32; 3]; (sw * sh) as usize];
    for y in 0..sh {
        for x in 0..sw {
            let u = (x as f32 + 0.5) / sw as f32;
            let v = (y as f32 + 0.5) / sh as f32;
            let base = c0.mix(c1, ((u + v) / 2.0).clamp(0.0, 1.0));
            let mut c = [base.r, base.g, base.b];
            // CSS zeichnet den ersten Verlauf zuoberst → von hinten nach vorn mischen.
            for &(bx, by, rx, ry, col) in blobs.iter().rev() {
                let dx = (u - bx) / rx;
                let dy = (v - by) / ry;
                let d = (dx * dx + dy * dy).sqrt();
                // „transparent 70%“: deckend in der Mitte, bei 70 % des Radius ausgeblendet.
                let t = (d / 0.70).clamp(0.0, 1.0);
                let a = col.a * (1.0 - t) * (1.0 - t) * (1.0 + t); // weiches Ausblenden
                let a = a.clamp(0.0, 1.0);
                c[0] += (col.r - c[0]) * a;
                c[1] += (col.g - c[1]) * a;
                c[2] += (col.b - c[2]) * a;
            }
            small[(y * sw + x) as usize] = c;
        }
    }
    let mut img = Image::new(w, h);
    let fx = sw as f32 / w as f32;
    let fy = sh as f32 / h as f32;
    for y in 0..h {
        let sy = (y as f32 + 0.5) * fy - 0.5;
        let y0 = (sy.floor() as i32).clamp(0, sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (sy - y0 as f32).clamp(0.0, 1.0);
        for x in 0..w {
            let sx = (x as f32 + 0.5) * fx - 0.5;
            let x0 = (sx.floor() as i32).clamp(0, sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (sx - x0 as f32).clamp(0.0, 1.0);
            let p = |xx: i32, yy: i32| small[(yy * sw + xx) as usize];
            let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
            // Geordnetes Dithering gegen Farbstufen in den weichen Verläufen.
            let dither = (BAYER[((y & 3) * 4 + (x & 3)) as usize] as f32 / 16.0 - 0.5) / 255.0;
            let ch = |i: usize| {
                let top = a[i] + (b[i] - a[i]) * tx;
                let bot = c[i] + (d[i] - c[i]) * tx;
                (((top + (bot - top) * ty) + dither).clamp(0.0, 1.0) * 255.0 + 0.5) as u32
            };
            img.px[(y * w + x) as usize] = 0xff00_0000 | ch(0) << 16 | ch(1) << 8 | ch(2);
        }
    }
    img
}

const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
