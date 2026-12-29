//! Glas-Effekt und Hintergrundbild.
//!
//! Sparsam umgesetzt: Die Unschärfe wird auf einer auf ein Viertel verkleinerten Kopie
//! berechnet (16-mal weniger Pixel) und beim Zurückschreiben weich hochskaliert. Bei
//! weichgezeichneten Inhalten sieht man den Unterschied nicht.

use crate::canvas::{lerp_px, Canvas, Color, Image, Paint, RRect, Rect};
use crate::{par, rows};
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
    let (sx, sy) = ((r.x - pad).max(0) / DOWN * DOWN, (r.y - pad).max(0) / DOWN * DOWN);
    let src = Rect::new(sx, sy, r.right() + pad - sx, r.bottom() + pad - sy).intersect(&cv.bounds());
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
    // Gleiche Farben am Rand wie in der Mitte, sonst sähe man dort eine Kante
    tone(&mut soft, pal);
    tone(&mut sharp, pal);

    let tint = if strong { pal.surface_strong } else { pal.surface };
    let (ta, tp) = (256 - (tint.a * 256.0) as u32, tint.premul());
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, smooth);
    let shine = pal.glow.a;
    // Nur eine Ecke ausrechnen: Die anderen sind gespiegelt, und ab Spalte/Zeile `c` ändert sich
    // entlang der Geraden nichts mehr
    let c = shape.r.ceil().max(band.ceil()) as i32 + 1;
    let (cw, ch) = (c.min((full.w - 1) / 2), c.min((full.h - 1) / 2));
    let cells: Vec<Bevel> = (0..=ch).flat_map(|j| (0..=cw).map(move |i| (i, j))).map(|(i, j)| Bevel::at(&shape, full, i, j, band, reach, shine)).collect();

    let w = soft.w as usize;
    let stride = cv.stride as usize;
    par::bands(cv.px, stride, r.y..r.bottom(), 4 * r.w as usize, |ys, px| {
        let mut line = vec![0u32; w];
        let mut wide = vec![0u32; (w + 1) * 4];
        let mut body = vec![0u32; r.w as usize];
        for (py, out) in ys.zip(px.chunks_mut(stride)) {
            // Weiche Mitte, getönt, mit ganz schwachem Lichtschein von oben
            let oy = (py - src.y + DOWN / 2) as usize;
            let (k, t) = (oy / DOWN as usize, [32, 96, 160, 224][oy % DOWN as usize]);
            let (a, b) = (k.saturating_sub(1).min(soft.h as usize - 1), k.min(soft.h as usize - 1));
            rows::mix(&mut line, &soft.px[a * w..(a + 1) * w], &soft.px[b * w..(b + 1) * w], t);
            rows::expand4(&mut wide, &line);
            let from = (r.x - src.x + DOWN / 2) as usize;
            let base = &wide[from..from + r.w as usize];
            let v = ((py - full.y) as f32 + 0.5) / full.h as f32;
            let sheen = Color::WHITE.with_alpha((0.5 - v).max(0.0) * 0.16 * shine).premul();
            let sk = 256 - (sheen >> 24);
            rows::tint(&mut body, base, tp, ta, sheen, sk);

            let (top, bottom) = (py - full.y, full.bottom() - 1 - py);
            let cells = &cells[(top.min(bottom).min(ch) * (cw + 1)) as usize..][..(cw + 1) as usize];
            let down = top > bottom;
            // Mitte der Zeile am Stück, wenn sie ganz im Inneren liegt
            let (mut a, mut b) = (r.right(), r.right());
            if cells[cw as usize].plain {
                let n = cells.iter().rposition(|c| !c.plain).map_or(0, |i| i as i32 + 1);
                a = (full.x + n).clamp(r.x, r.right());
                b = (full.right() - n).clamp(a, r.right());
                out[a as usize..b as usize].copy_from_slice(&body[(a - r.x) as usize..(b - r.x) as usize]);
            }
            let yy = (2 * (py - src.y) + 1) * 64 - 128;
            for px in (r.x..a).chain(b..r.right()) {
                let (left, right) = (px - full.x, full.right() - 1 - px);
                let e = &cells[left.min(right).min(cw) as usize];
                if e.cover == 0 {
                    continue;
                }
                let i = px as usize;
                let mut p = body[(px - r.x) as usize];
                if e.edge > 0 {
                    let mx = if left > right { e.mx } else { -e.mx };
                    let my = if down { e.my } else { -e.my };
                    let xx = (2 * (px - src.x) + 1) * 64 - 128;
                    let mut edge = pick(&sharp, xx - mx, yy - my);
                    if e.fringe {
                        // Farben brechen verschieden stark
                        let (fx, fy) = (mx / 20, my / 20);
                        edge = (edge & 0xff00_ff00) | (pick(&sharp, xx - mx + fx, yy - my + fy) & 0x00ff_0000) | (pick(&sharp, xx - mx - fx, yy - my - fy) & 0x0000_00ff);
                    }
                    let c = lerp_px(base[(px - r.x) as usize], edge, e.edge);
                    p = rows::solid(rows::solid(c, tp, ta), sheen, sk);
                }
                let light = e.light[(left > right) as usize | (down as usize) << 1];
                if light > 0 {
                    p = lerp_px(p, 0xffff_ffff, light);
                }
                out[i] = if e.cover == 256 { p } else { lerp_px(out[i], p, e.cover) };
            }
        }
    });
}

/// Eine Stelle am geschliffenen Rand, für die Ecke links oben gerechnet
struct Bevel {
    /// Wie viel des Pixels zur Scheibe gehört (0..=256)
    cover: u32,
    /// Versatz des gebrochenen Bildes nach außen, in 1/256 Pixel der halben Auflösung
    mx: i32,
    my: i32,
    /// Anteil des gebrochenen Bildes
    edge: u32,
    /// Mit Farbsäumen
    fringe: bool,
    /// Glanz links oben, rechts oben, links unten, rechts unten
    light: [u32; 4],
    /// Ganz im Inneren: nur die weiche Mitte
    plain: bool,
}

impl Bevel {
    fn at(shape: &RRect, full: Rect, i: i32, j: i32, band: f32, reach: f32, shine: f32) -> Bevel {
        let (x, y) = ((full.x + i) as f32 + 0.5, (full.y + j) as f32 + 0.5);
        let d = shape.distance(x, y);
        let mut b = Bevel { cover: if d <= -0.5 { 256 } else { ((0.5 - d).max(0.0) * 256.0) as u32 }, mx: 0, my: 0, edge: 0, fringe: false, light: [0; 4], plain: false };
        let depth = -d;
        if depth >= band {
            b.plain = true;
            return b;
        }
        let (nx, ny) = normal(shape, x, y);
        let (nx, ny) = (nx.abs(), ny.abs());
        let t = (1.0 - depth / band).clamp(0.0, 1.0);
        // Kreisförmig gerundete Kante: zur Mitte hin flach, außen steil
        let bend = 1.0 - (1.0 - t * t).sqrt();
        b.mx = (nx * bend * reach * 128.0) as i32;
        b.my = (ny * bend * reach * 128.0) as i32;
        b.fringe = bend > 0.12;
        let k = (t * 1.4).min(1.0);
        b.edge = (k * k * (3.0 - 2.0 * k) * 200.0) as u32;
        let rim = (1.0 - (depth - 0.7).abs() / 1.1).clamp(0.0, 1.0);
        for (q, l) in b.light.iter_mut().enumerate() {
            // Licht von links oben; gegenüber tritt es abgeschwächt wieder aus
            let (nx, ny) = (if q & 1 == 1 { nx } else { -nx }, if q & 2 == 2 { ny } else { -ny });
            let k = -(nx * 0.5 + ny * 0.866);
            let spec = if k > 0.0 { k.powi(3) } else { 0.62 * (-k).powi(3) };
            let light = rim * (0.22 + 1.15 * spec) * shine + (t * t * t) * 0.20 * spec * shine;
            *l = (light.min(0.95) * 256.0) as u32;
        }
        b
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

/// Bildpunkt zwischen vier Nachbarn, Stelle in 1/256 Pixel
#[inline(always)]
fn pick(img: &Image, x: i32, y: i32) -> u32 {
    let w = img.w as usize;
    let (x, y) = (x.clamp(0, ((img.w - 1) * 256 - 1).max(0)) as usize, y.clamp(0, ((img.h - 1) * 256 - 1).max(0)) as usize);
    let i = (y >> 8) * w + (x >> 8);
    let (dx, dy) = ((img.w > 1) as usize, if img.h > 1 { w } else { 0 });
    let q = &img.px[i..i + dy + dx + 1];
    let (tx, ty) = ((x & 255) as u64, (y & 255) as u64);
    // Alle vier Farbkanäle in einem Zug: je 16 Bit Platz
    let both = tx * ty >> 8;
    let wide = |p: u32| (p as u64 | (p as u64) << 24) & 0x00ff_00ff_00ff_00ff;
    let v = wide(q[0]) * (256 + both - tx - ty) + wide(q[dx]) * (tx - both) + wide(q[dy]) * (ty - both) + wide(q[dy + dx]) * both;
    let v = v >> 8 & 0x00ff_00ff_00ff_00ff;
    (v | v >> 24) as u32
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
    // Am Raster ausgerichtet: Beim Verschieben flimmert nichts, und Teilstücke passen nahtlos
    let (sx, sy) = ((r.x - pad).max(0) / DOWN * DOWN, (r.y - pad).max(0) / DOWN * DOWN);
    let src = Rect::new(sx, sy, r.right() + pad - sx, r.bottom() + pad - sy).intersect(&cv.bounds());
    let mut small = downscale(cv, src, DOWN);
    let rad = ((blur / DOWN as f32) / 2.0).max(1.0) as i32;
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    box_blur(&mut small, rad);
    if (pal.vibrancy - 1.0).abs() > 0.01 || (pal.brightness - 1.0).abs() > 0.01 {
        tone(&mut small, pal);
    }
    // Zurückschreiben, maskiert durch die Form.
    // Form immer vom ganzen Rechteck (nicht vom beschnittenen Teil)
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, smooth);
    let corner = (radius * 1.2).ceil() as i32 + 1;
    let w = small.w as usize;
    let stride = cv.stride as usize;
    par::bands(cv.px, stride, r.y..r.bottom(), 2 * r.w as usize, |ys, px| {
        let mut line = vec![0u32; w];
        let mut wide = vec![0u32; (w + 1) * 4];
        for (py, row) in ys.zip(px.chunks_mut(stride)) {
            // Zwischen zwei Zeilen des kleinen Bildes, versetzt um eine halbe Zelle
            let oy = (py - src.y + DOWN / 2) as usize;
            let (c, t) = (oy / DOWN as usize, [32, 96, 160, 224][oy % DOWN as usize]);
            let (a, b) = (c.saturating_sub(1).min(small.h as usize - 1), c.min(small.h as usize - 1));
            rows::mix(&mut line, &small.px[a * w..(a + 1) * w], &small.px[b * w..(b + 1) * w], t);
            rows::expand4(&mut wide, &line);
            let from = (r.x - src.x + DOWN / 2) as usize;
            copy_row(row, r, full, corner, &shape, py, &wide[from..from + r.w as usize]);
        }
    });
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
    let full = r;
    let r = r.intersect(&cv.clip()).intersect(&Rect::new(0, 0, src.w, src.h));
    if r.is_empty() {
        return;
    }
    let shape = RRect::new(full.x as f32, full.y as f32, full.w as f32, full.h as f32, radius, true);
    let corner = (radius * 1.2).ceil() as i32 + 1;
    let stride = cv.stride as usize;
    par::bands(cv.px, stride, r.y..r.bottom(), r.w as usize / 2, |ys, px| {
        for (py, row) in ys.zip(px.chunks_mut(stride)) {
            let a = (py * src.w + r.x) as usize;
            copy_row(row, r, full, corner, &shape, py, &src.px[a..a + r.w as usize]);
        }
    });
}

/// Eine Zeile deckend in die Form `full` kopieren; `src` beginnt bei r.x. Nur am Rand wird gerechnet.
fn copy_row(row: &mut [u32], r: Rect, full: Rect, corner: i32, shape: &RRect, py: i32, src: &[u32]) {
    let edge = if py <= full.y || py >= full.bottom() - 1 {
        full.w
    } else if py < full.y + corner || py >= full.bottom() - corner {
        corner
    } else {
        1
    };
    let a = (full.x + edge).clamp(r.x, r.right());
    let b = (full.right() - edge).clamp(a, r.right());
    row[a as usize..b as usize].copy_from_slice(&src[(a - r.x) as usize..(b - r.x) as usize]);
    for px in (r.x..a).chain(b..r.right()) {
        let cov = shape.coverage(px as f32 + 0.5, py as f32 + 0.5);
        if cov > 0.0 {
            let i = px as usize;
            let v = src[(px - r.x) as usize];
            row[i] = if cov >= 1.0 { v } else { lerp_px(row[i], v, (cov * 256.0) as u32) };
        }
    }
}

fn downscale(cv: &Canvas, r: Rect, down: i32) -> Image {
    let w = (r.w + down - 1) / down;
    let h = (r.h + down - 1) / down;
    let mut img = Image::new(w.max(1), h.max(1));
    if r.is_empty() {
        return img;
    }
    let (n, d) = (w as usize, down as usize);
    // Die letzte Spalte kann schmaler sein
    let whole = r.w as usize / d;
    let (from, stride) = (&*cv.px, cv.stride);
    par::bands(&mut img.px, n, 0..h, r.w as usize * d / 2, |ys, px| {
        let (mut rb, mut ag) = (vec![0u32; n], vec![0u32; n]);
        for (y, out) in ys.zip(px.chunks_mut(n)) {
            rb.fill(0);
            ag.fill(0);
            let rows = down.min(r.h - y * down);
            for dy in 0..rows {
                let a = ((r.y + y * down + dy) * stride + r.x) as usize;
                let row = &from[a..a + r.w as usize];
                if d == 4 {
                    rows::sum4(&mut rb[..whole], &mut ag[..whole], row);
                } else {
                    rows::sum2(&mut rb[..whole], &mut ag[..whole], row);
                }
                for &p in &row[whole * d..] {
                    rb[whole] += p & 0x00ff_00ff;
                    ag[whole] += p >> 8 & 0x00ff_00ff;
                }
            }
            let exact = if rows == down { whole } else { 0 };
            rows::average(&mut out[..exact], &rb, &ag, if d == 4 { 4 } else { 2 });
            for x in exact..n {
                let cnt = rows as u32 * if x < whole { down } else { r.w - whole as i32 * down } as u32;
                let f = |v: u32| (v >> 16) / cnt << 16 | (v & 0xffff) / cnt;
                out[x] = f(ag[x]) << 8 | f(rb[x]);
            }
        }
    });
    img
}

/// Kastenunschärfe (gleitender Mittelwert) – drei Durchläufe ergeben fast eine Gaußkurve.
pub fn box_blur(img: &mut Image, r: i32) {
    if r < 1 || img.px.is_empty() {
        return;
    }
    let (w, h, r) = (img.w as usize, img.h as usize, r as usize);
    let recip = (1u32 << 23).div_ceil(2 * r as u32 + 1);
    let mut tmp = vec![0u32; img.px.len()];
    par::bands(&mut tmp, w, 0..h as i32, 4 * w, |ys, px| {
        for (o, s) in px.chunks_exact_mut(w).zip(img.px[ys.start as usize * w..].chunks_exact(w)) {
            rows::box_row(o, s, r, recip);
        }
    });
    // Senkrecht zeilenweise: alle Spalten gleichzeitig
    let row = |y: usize| &tmp[y.min(h - 1) * w..(y.min(h - 1) + 1) * w];
    par::bands(&mut img.px, w, 0..h as i32, 2 * w, |ys, px| {
        // Jeder Streifen beginnt mit der Summe der Zeilen um seine erste
        let (mut rb, mut ag) = (vec![0u32; w], vec![0u32; w]);
        for i in 0..=2 * r {
            for ((b, a), &p) in rb.iter_mut().zip(ag.iter_mut()).zip(row((ys.start as usize + i).saturating_sub(r))) {
                *b += p & 0x00ff_00ff;
                *a += p >> 8 & 0x00ff_00ff;
            }
        }
        for (y, out) in ys.zip(px.chunks_exact_mut(w)) {
            let y = y as usize;
            rows::slide(out, &mut rb, &mut ag, row(y + r + 1), row(y.saturating_sub(r)), recip);
        }
    });
}

/// Sättigung und Helligkeit anpassen (macOS-„Vibrancy“). Damit Schrift auf klarem Glas überall
/// lesbar bleibt, werden dazu sehr helle Stellen hinter dunklem Glas abgedunkelt und sehr
/// dunkle hinter hellem aufgehellt. Farben bleiben erhalten.
fn tone(img: &mut Image, pal: &Palette) {
    let (s, b) = ((pal.vibrancy * 256.0) as i32, (pal.brightness * 256.0) as i32);
    // Faktor je Helligkeit vorab (spart eine Division pro Pixel)
    let mut dim = [1u32 << 16; 256];
    for (l, d) in dim.iter_mut().enumerate().skip(97) {
        *d = ((96 + (l as u32 - 96) * 2 / 5) << 16).div_ceil(l as u32);
    }
    let w = img.w as usize;
    par::bands(&mut img.px, w, 0..img.h, 4 * w, |_, px| {
        for p in px.iter_mut() {
            let q = adjust_px(*p, s, b);
            let (r, g, b) = (q >> 16 & 255, q >> 8 & 255, q & 255);
            let l = (r * 54 + g * 183 + b * 19) >> 8;
            *p = if pal.dark {
                let k = dim[l as usize & 255];
                let f = |c: u32| c * k >> 16;
                0xff00_0000 | f(r) << 16 | f(g) << 8 | f(b)
            } else {
                lerp_px(q | 0xff00_0000, 0xffff_ffff, 190u32.saturating_sub(l))
            };
        }
    });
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
