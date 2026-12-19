//! Glas-Effekt und Hintergrundbild.
//!
//! Sparsam umgesetzt: Die Unschärfe wird auf einer auf ein Viertel verkleinerten Kopie
//! berechnet (16-mal weniger Pixel) und beim Zurückschreiben weich hochskaliert. Bei
//! weichgezeichneten Inhalten sieht man den Unterschied nicht.

use crate::canvas::{lerp_px, Canvas, Color, Image, Paint, RRect, Rect};
use crate::theme::{GlassMode, Palette};

const DOWN: i32 = 4;

/// Zeichnet eine Glasfläche: Hintergrund weichzeichnen, tönen, Glanz und Rand.
/// `strong` = dichtere Fläche (Suche, Menüs).
pub fn panel(cv: &mut Canvas, r: Rect, radius: f32, pal: &Palette, strong: bool) {
    if pal.mode == GlassMode::Liquid {
        return liquid(cv, r, radius, true, pal, strong);
    }
    if pal.blur > 0.5 {
        blur_behind(cv, r, radius, pal);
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
pub fn blur_behind(cv: &mut Canvas, r: Rect, radius: f32, pal: &Palette) {
    blur_shape(cv, r, radius, true, pal);
}

/// Glas in Kreisform (Mitte, Radius) – echter Kreis statt weicher Superellipse
pub fn circle(cv: &mut Canvas, cx: f32, cy: f32, rad: f32, pal: &Palette, strong: bool) {
    let r = Rect::new((cx - rad).round() as i32, (cy - rad).round() as i32, (2.0 * rad).round() as i32, (2.0 * rad).round() as i32);
    let rad = r.w as f32 / 2.0;
    if pal.mode == GlassMode::Liquid {
        return liquid(cv, r, rad, false, pal, strong);
    }
    if pal.blur > 0.5 {
        blur_shape(cv, r, rad, false, pal);
    }
    let surface = if strong { pal.surface_strong } else { pal.surface };
    cv.fill_rrect(r, rad, &Paint::Solid(surface), false);
    cv.fill_rrect(r, rad, &pal.sheen, false);
    let edge = Paint::VGradient(vec![(0.0, pal.glow), (0.12, pal.border), (1.0, pal.border.mul_alpha(0.7))]);
    cv.stroke_rrect(r, rad, 1.0, &edge, false);
}

/// „Liquid Glass“: eine dicke, klare Scheibe mit rund geschliffenem Rand. Zur Mitte hin ist der
/// Hintergrund weich, am Rand bricht die Scheibe das Licht: Man sieht ihn dort scharf,
/// gespiegelt und mit feinen Farbsäumen. Dazu Glanzkanten, wo das Licht von links oben
/// auftrifft und rechts unten wieder austritt.
fn liquid(cv: &mut Canvas, full: Rect, radius: f32, smooth: bool, pal: &Palette, strong: bool) {
    let r = full.intersect(&cv.clip()).intersect(&cv.bounds());
    if r.is_empty() {
        return;
    }
    // Breite des geschliffenen Randes und wie weit er das Bild höchstens versetzt
    let band = (full.w.min(full.h) as f32 * 0.36).clamp(4.0, 26.0);
    let reach = band * 1.5;
    let blur = pal.blur * 0.55;
    let pad = (blur as i32).max(reach as i32 + 2).min(48);
    let src = Rect::new(r.x - pad, r.y - pad, r.w + 2 * pad, r.h + 2 * pad).intersect(&cv.bounds());
    // Leicht weich, sonst zerfällt Schrift hinter dem Rand in bunte Streifen
    // (halbe Auflösung; die weiche Mitte entsteht daraus)
    let mut sharp = downscale(cv, src, 2);
    let half = Rect::new(0, 0, sharp.w, sharp.h);
    let mut soft = downscale(&sharp.canvas(), half, DOWN / 2);
    box_blur(&mut sharp, 1);
    let rad = ((blur / DOWN as f32) / 2.0).round() as i32;
    for _ in 0..3 {
        box_blur(&mut soft, rad);
    }
    adjust(&mut soft, pal.vibrancy, pal.brightness);
    for p in soft.px.iter_mut() {
        *p = calm_px(*p, pal.dark);
    }
    let (sat, bright) = ((pal.vibrancy * 256.0) as i32, (pal.brightness * 256.0) as i32);

    let tint = if strong { pal.surface_strong } else { pal.surface };
    let (ta, tp) = (256 - (tint.a * 256.0) as u32, tint.premul());
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, smooth);
    let (fx, fy) = (soft.w as f32 / src.w as f32, soft.h as f32 / src.h as f32);
    let inner = Rect::new(full.x, full.y, full.w, full.h).inset(band.ceil() as i32 + 1);
    let corner = shape.r.ceil() as i32;
    let quiet = full.inset(corner);
    let shine = pal.glow.a;
    // Spalten vorab: Stelle im weichen Bild
    let cols: Vec<(usize, usize, u32)> = (r.x..r.right())
        .map(|px| {
            let sx = ((px - src.x) as f32 + 0.5) * fx - 0.5;
            let x0 = (sx.floor() as i32).clamp(0, soft.w - 1);
            (x0 as usize, (x0 + 1).min(soft.w - 1) as usize, ((sx - x0 as f32).clamp(0.0, 1.0) * 256.0) as u32)
        })
        .collect();
    let mut line = vec![0u32; soft.w as usize];
    for py in r.y..r.bottom() {
        let sy = ((py - src.y) as f32 + 0.5) * fy - 0.5;
        let y0 = (sy.floor() as i32).clamp(0, soft.h - 1);
        let y1 = (y0 + 1).min(soft.h - 1);
        let ty = ((sy - y0 as f32).clamp(0.0, 1.0) * 256.0) as u32;
        for (x, l) in line.iter_mut().enumerate() {
            *l = lerp_px(soft.px[(y0 * soft.w) as usize + x], soft.px[(y1 * soft.w) as usize + x], ty);
        }
        // Ganz schwacher Lichtschein von oben
        let v = ((py - full.y) as f32 + 0.5) / full.h as f32;
        let sheen = Color::WHITE.with_alpha((0.5 - v).max(0.0) * 0.16 * shine).premul();
        let row = (py * cv.stride) as usize;
        let mid_row = py >= inner.y && py < inner.bottom();
        let safe_row = py >= quiet.y && py < quiet.bottom();
        for px in r.x..r.right() {
            let (x0, x1, tx) = cols[(px - r.x) as usize];
            let mut c = lerp_px(line[x0], line[x1], tx);
            let i = row + px as usize;
            let deep = px >= inner.x && px < inner.right() && mid_row && (safe_row || (px >= quiet.x && px < quiet.right()));
            if deep {
                cv.px[i] = over(over_k(c, tp, ta), sheen);
                continue;
            }
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            let d = shape.distance(x, y);
            if d >= 0.5 {
                continue;
            }
            let depth = -d;
            let mut light = 0.0;
            if depth < band {
                let (nx, ny) = normal(&shape, x, y);
                let t = (1.0 - depth / band).clamp(0.0, 1.0);
                // Kreisförmig gerundete Kante: zur Mitte hin flach, außen steil
                let bend = 1.0 - (1.0 - t * t).sqrt();
                let m = bend * reach;
                let at = |k: f32| pick(&sharp, (x - nx * m * k - src.x as f32) / 2.0, (y - ny * m * k - src.y as f32) / 2.0);
                let mut edge = at(1.0);
                if bend > 0.12 {
                    // Farben brechen verschieden stark
                    edge = (edge & 0xff00_ff00) | (at(0.95) & 0x00ff_0000) | (at(1.05) & 0x0000_00ff);
                }
                // Gleiche Farben wie in der Mitte, sonst sähe man dort eine Kante
                let edge = calm_px(adjust_px(edge, sat, bright), pal.dark);
                let k = (t * 1.4).min(1.0);
                c = lerp_px(c, edge, (k * k * (3.0 - 2.0 * k) * 200.0) as u32);
                // Licht von links oben; gegenüber tritt es abgeschwächt wieder aus
                let k = -(nx * 0.5 + ny * 0.866);
                let spec = if k > 0.0 { k.powi(3) } else { 0.62 * (-k).powi(3) };
                let rim = (1.0 - (depth - 0.7).abs() / 1.1).clamp(0.0, 1.0);
                light = rim * (0.22 + 1.15 * spec) * shine + (t * t * t) * 0.20 * spec * shine;
            }
            let mut p = over(over_k(c, tp, ta), sheen);
            if light > 0.0 {
                p = lerp_px(p, 0xffff_ffff, (light.min(0.95) * 256.0) as u32);
            }
            cv.px[i] = if d <= -0.5 { p } else { lerp_px(cv.px[i], p, ((0.5 - d) * 256.0) as u32) };
        }
    }
}

/// Nur die Glanzkante (für Fenster, deren Fläche schon gezeichnet ist)
pub fn rim(cv: &mut Canvas, full: Rect, radius: f32, strength: f32) {
    let r = full.intersect(&cv.clip()).intersect(&cv.bounds());
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, true);
    let corner = (shape.r.ceil() as i32 + 1).max(3);
    for py in r.y..r.bottom() {
        let edge_row = py < full.y + corner || py >= full.bottom() - corner;
        let flat_row = edge_row && (py < full.y + 3 || py >= full.bottom() - 3);
        let mut px = r.x;
        while px < r.right() {
            // Innen gibt es nichts zu tun: überspringen
            let skip = if flat_row { r.right() } else { full.right() - if edge_row { corner } else { 3 } };
            if !flat_row && px >= full.x + if edge_row { corner } else { 3 } && px < skip {
                px = skip;
                continue;
            }
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            let d = shape.distance(x, y);
            if d < 0.5 && d > -2.0 {
                let (nx, ny) = normal(&shape, x, y);
                let k = -(nx * 0.5 + ny * 0.866);
                let spec = if k > 0.0 { k.powi(3) } else { 0.62 * (-k).powi(3) };
                let a = (1.0 - (-d - 0.5).abs() / 1.1).clamp(0.0, 1.0) * (0.25 + 0.9 * spec) * strength;
                let i = (py * cv.stride + px) as usize;
                cv.px[i] = lerp_px(cv.px[i], 0xffff_ffff, (a.min(0.9) * 256.0) as u32);
            }
            px += 1;
        }
    }
}

/// Fensterhintergrund wie vom Compositor, für Vorschaubilder der Apps
pub fn preview_backdrop(img: &mut Image, pal: &Palette) {
    let (w, h) = (img.w, img.h);
    *img = blurred(&crate::wallpaper::builtin("nebel", w, h), pal);
    img.canvas().fill_rect(Rect::new(0, 0, w, h), pal.window);
}

/// Richtung nach außen am nächsten Punkt des Randes
fn normal(s: &RRect, x: f32, y: f32) -> (f32, f32) {
    let (dx, dy) = (x - s.cx, y - s.cy);
    let (qx, qy) = (dx.abs() - (s.hw - s.r), dy.abs() - (s.hh - s.r));
    let (nx, ny) = if qx > 0.0 && qy > 0.0 {
        // Steigung der Superellipse (Exponent 2,8), beim Kreis einfach der Radius
        let (a, b) = if s.smooth && s.r > 2.0 { (qx.powf(1.8), qy.powf(1.8)) } else { (qx, qy) };
        let l = (a * a + b * b).sqrt().max(1e-6);
        (a / l, b / l)
    } else if qx > qy {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    (nx.copysign(dx), ny.copysign(dy))
}

/// Bildpunkt zwischen vier Nachbarn
#[inline]
fn pick(img: &Image, x: f32, y: f32) -> u32 {
    let (x, y) = ((x - 0.5).clamp(0.0, (img.w - 1) as f32), (y - 0.5).clamp(0.0, (img.h - 1) as f32));
    let (x0, y0) = (x as i32, y as i32);
    let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
    let (tx, ty) = (((x - x0 as f32) * 256.0) as u32, ((y - y0 as f32) * 256.0) as u32);
    let p = |x: i32, y: i32| img.px[(y * img.w + x) as usize];
    lerp_px(lerp_px(p(x0, y0), p(x1, y0), tx), lerp_px(p(x0, y1), p(x1, y1), tx), ty)
}

/// Vormultiplizierte Farbe auf deckenden Untergrund (`k` = 256 − Deckkraft)
#[inline]
fn over_k(dst: u32, src: u32, k: u32) -> u32 {
    let rb = ((dst & 0xff_00ff) * k >> 8) & 0xff_00ff;
    let g = ((dst >> 8 & 0xff) * k) & 0xff00;
    0xff00_0000 | ((rb | g) + (src & 0xff_ffff))
}

#[inline]
fn over(dst: u32, src: u32) -> u32 {
    if src == 0 { dst } else { over_k(dst, src, 256 - (src >> 24)) }
}

/// Damit Schrift auf klarem Glas überall lesbar bleibt: sehr helle Stellen hinter dunklem
/// Glas abdunkeln, sehr dunkle hinter hellem aufhellen. Farben bleiben erhalten.
#[inline]
fn calm_px(p: u32, dark: bool) -> u32 {
    let (r, g, b) = (p >> 16 & 255, p >> 8 & 255, p & 255);
    let l = (r * 54 + g * 183 + b * 19) >> 8;
    if dark && l > 96 {
        let want = 96 + (l - 96) * 2 / 5;
        let f = |c: u32| c * want / l;
        0xff00_0000 | f(r) << 16 | f(g) << 8 | f(b)
    } else if !dark && l < 190 {
        lerp_px(p | 0xff00_0000, 0xffff_ffff, 190 - l)
    } else {
        p
    }
}

fn blur_shape(cv: &mut Canvas, r: Rect, radius: f32, smooth: bool, pal: &Palette) {
    let blur = pal.blur;
    let full = r;
    let r = r.intersect(&cv.clip());
    if r.is_empty() {
        return;
    }
    // Etwas Rand mitnehmen, damit die Kanten nicht ausbleichen.
    let pad = (blur as i32).min(48);
    let src = Rect::new(r.x - pad, r.y - pad, r.w + 2 * pad, r.h + 2 * pad).intersect(&cv.bounds());
    let mut small = downscale(cv, src, DOWN);
    let rad = ((blur / DOWN as f32) / 2.0).max(1.0) as i32;
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    if (pal.vibrancy - 1.0).abs() > 0.01 || (pal.brightness - 1.0).abs() > 0.01 {
        adjust(&mut small, pal.vibrancy, pal.brightness);
        for p in small.px.iter_mut() {
            *p = calm_px(*p, pal.dark);
        }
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
pub fn blurred(img: &Image, pal: &Palette) -> Image {
    let mut out = img.clone();
    let (w, h) = (out.w, out.h);
    let mut cv = out.canvas();
    blur_behind(&mut cv, Rect::new(0, 0, w, h), 0.0, pal);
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

fn downscale(cv: &Canvas, r: Rect, down: i32) -> Image {
    let w = (r.w + down - 1) / down;
    let h = (r.h + down - 1) / down;
    let mut img = Image::new(w.max(1), h.max(1));
    for y in 0..h {
        for x in 0..w {
            let (mut a, mut rr, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for dy in 0..down {
                let sy = r.y + y * down + dy;
                if sy >= r.bottom() {
                    break;
                }
                for dx in 0..down {
                    let sx = r.x + x * down + dx;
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
    let (s, b) = ((sat * 256.0) as i32, (bright * 256.0) as i32);
    for p in img.px.iter_mut() {
        *p = adjust_px(*p, s, b);
    }
}

#[inline]
fn adjust_px(p: u32, s: i32, b: i32) -> u32 {
    let a = (p >> 24) as i32;
    let (r, g, bl) = ((p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32);
    let l = (r * 54 + g * 183 + bl * 19) >> 8;
    let f = |c: i32| ((((l + ((c - l) * s >> 8)) * b) >> 8).clamp(0, a)) as u32;
    (a as u32) << 24 | f(r) << 16 | f(g) << 8 | f(bl)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// Wird nur ein Teil neu gezeichnet, darf man keinen Unterschied sehen
    #[test]
    fn teilweise_neu_zeichnen() {
        let mut set = Settings::default();
        set.set("glass.mode", "liquid");
        let pal = Palette::from_settings(&set);
        let wall = crate::wallpaper::builtin("abendrot", 500, 400);
        let r = Rect::new(60, 50, 340, 260);
        let mut full = wall.clone();
        panel(&mut full.canvas(), r, 22.0, &pal, true);
        let mut part = full.clone();
        let hole = Rect::new(131, 47, 173, 121);
        let mut cv = part.canvas();
        // Darunterliegendes großzügig erneuern wie der Desktop (Rand für die Unschärfe)
        cv.draw_image(&wall, 0, 0, 1.0);
        cv.set_clip(hole);
        panel(&mut cv, r, 22.0, &pal, true);
        let mut worst = 0;
        for y in hole.y..hole.bottom() {
            for x in hole.x..hole.right() {
                let i = (y * 500 + x) as usize;
                for s in [0, 8, 16] {
                    worst = worst.max((full.px[i] >> s & 255).abs_diff(part.px[i] >> s & 255));
                }
            }
        }
        assert!(worst <= 6, "Unterschied {worst}");
    }
}
