//! Hintergrundbilder: eingebaute Motive (berechnet, in jeder Auflösung scharf) und eigene
//! Bilder (PNG oder JPEG). Einstellung `appearance.wallpaper`: Name eines Motivs oder Pfad.

use crate::canvas::{Color, Image};
use crate::glass;
use crate::living::{self, Fit, Painted};
use crate::par;
use crate::scenes;

/// (Kennung, Anzeigename)
pub const BUILTIN: &[(&str, &str)] = &[
    ("aurora", "Aurora"),
    ("ozean", "Ozean"),
    ("abendrot", "Abendrot"),
    ("wald", "Wald"),
    ("nebel", "Nebel"),
    ("graphit", "Graphit"),
    ("lagune", "Lagune"),
    ("glut", "Glut"),
];

fn c(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::rgba(r, g, b, a)
}

/// Eingebautes Motiv berechnen (unbekannter Name → Aurora)
pub fn builtin(name: &str, w: i32, h: i32) -> Image {
    let rgb = Color::rgb;
    match name {
        "ozean" => glass::gradient_blobs(w, h, rgb(4, 14, 32), rgb(6, 24, 48), &[
            (0.20, 0.25, 0.55, 0.60, c(0, 122, 255, 0.85)),
            (0.75, 0.30, 0.45, 0.55, c(48, 176, 199, 0.75)),
            (0.55, 0.85, 0.55, 0.45, c(10, 60, 160, 0.80)),
            (0.95, 0.90, 0.30, 0.35, c(100, 210, 255, 0.45)),
        ]),
        "abendrot" => glass::gradient_blobs(w, h, rgb(30, 10, 30), rgb(60, 16, 24), &[
            (0.25, 0.20, 0.50, 0.50, c(255, 120, 60, 0.85)),
            (0.70, 0.35, 0.45, 0.55, c(255, 55, 95, 0.80)),
            (0.40, 0.90, 0.55, 0.45, c(120, 40, 160, 0.80)),
            (0.95, 0.05, 0.30, 0.30, c(255, 204, 0, 0.55)),
        ]),
        "wald" => glass::gradient_blobs(w, h, rgb(6, 20, 14), rgb(10, 28, 22), &[
            (0.25, 0.30, 0.50, 0.55, c(48, 209, 88, 0.70)),
            (0.75, 0.25, 0.45, 0.50, c(0, 140, 110, 0.75)),
            (0.55, 0.90, 0.55, 0.45, c(20, 90, 60, 0.85)),
            (0.05, 0.95, 0.30, 0.30, c(200, 230, 120, 0.35)),
        ]),
        "nebel" => glass::gradient_blobs(w, h, rgb(214, 220, 232), rgb(236, 230, 240), &[
            (0.20, 0.30, 0.55, 0.60, c(150, 190, 255, 0.70)),
            (0.75, 0.25, 0.45, 0.55, c(220, 180, 255, 0.65)),
            (0.60, 0.90, 0.55, 0.45, c(255, 200, 210, 0.60)),
        ]),
        "graphit" => glass::gradient_blobs(w, h, rgb(14, 14, 16), rgb(26, 26, 30), &[
            (0.25, 0.25, 0.55, 0.60, c(90, 90, 100, 0.55)),
            (0.80, 0.80, 0.50, 0.50, c(60, 60, 72, 0.60)),
            (0.90, 0.10, 0.25, 0.30, c(10, 132, 255, 0.25)),
        ]),
        "lagune" => glass::gradient_blobs(w, h, rgb(6, 26, 34), rgb(10, 34, 40), &[
            (0.20, 0.25, 0.50, 0.55, c(100, 210, 255, 0.80)),
            (0.70, 0.30, 0.45, 0.55, c(48, 209, 160, 0.75)),
            (0.45, 0.90, 0.55, 0.45, c(0, 122, 255, 0.65)),
            (0.95, 0.85, 0.30, 0.35, c(255, 214, 10, 0.35)),
        ]),
        "glut" => glass::gradient_blobs(w, h, rgb(20, 6, 6), rgb(36, 8, 10), &[
            (0.25, 0.30, 0.50, 0.55, c(255, 69, 58, 0.80)),
            (0.75, 0.25, 0.45, 0.50, c(255, 159, 10, 0.70)),
            (0.55, 0.90, 0.55, 0.45, c(160, 20, 60, 0.80)),
        ]),
        _ => glass::aurora(w, h),
    }
}

/// Bilddatei lesen (PNG oder JPEG)
pub fn load_file(path: &str) -> Result<Image, String> {
    let d = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    crate::photo::read(&d)
}

/// Bild füllend (Seitenverhältnis bleibt, Überstand wird abgeschnitten) auf w×h bringen.
/// Gerechnet wird mit Lanczos: Kanten bleiben scharf, beim Verkleinern flimmert nichts.
pub fn cover(img: &Image, w: i32, h: i32) -> Image {
    if w <= 0 || h <= 0 || img.w <= 0 || img.h <= 0 {
        return Image::new(w.max(0), h.max(0));
    }
    let k = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
    // Sehr stark verkleinern (Vorschaubilder): erst grob halbieren, das spart viel Rechnen
    let mut src = std::borrow::Cow::Borrowed(img);
    let (nw, nh) = (img.w as f32 * k, img.h as f32 * k);
    while src.w as f32 / 4.0 >= nw && src.h as f32 / 4.0 >= nh {
        src = std::borrow::Cow::Owned(halve(&src));
    }
    let k = (w as f32 / src.w as f32).max(h as f32 / src.h as f32);
    let cols = taps(src.w, w, k);
    let rows = taps(src.h, h, k);
    let (first, last) = (rows.iter().map(|r| r.0).min().unwrap_or(0), rows.iter().map(|r| r.0 + r.1.len()).max().unwrap_or(0));
    // Waagerecht: nur die Zeilen, die gleich gebraucht werden
    let wide = w as usize;
    let mut mid = vec![[0f32; 4]; wide * (last - first)];
    let src = &*src;
    par::bands(&mut mid, wide, 0..(last - first) as i32, 16 * wide, |ys, px| {
        for (y, out) in ys.zip(px.chunks_exact_mut(wide)) {
            let y = first + y as usize;
            let line = &src.px[y * src.w as usize..(y + 1) * src.w as usize];
            for (o, (from, weights)) in out.iter_mut().zip(&cols) {
                for (p, f) in line[*from..].iter().zip(weights) {
                    for (c, v) in o.iter_mut().enumerate() {
                        *v += ((p >> (8 * c)) & 255) as f32 * f;
                    }
                }
            }
        }
    });
    let mut out = Image::new(w, h);
    par::bands(&mut out.px, wide, 0..h, 16 * wide, |ys, px| {
        let mut acc = vec![[0f32; 4]; wide];
        for (line, (from, weights)) in px.chunks_exact_mut(wide).zip(&rows[ys.start as usize..]) {
            acc.fill([0.0; 4]);
            for (i, f) in weights.iter().enumerate() {
                let at = (from + i - first) * wide;
                for (a, m) in acc.iter_mut().zip(&mid[at..at + wide]) {
                    for c in 0..4 {
                        a[c] += m[c] * f;
                    }
                }
            }
            for (d, a) in line.iter_mut().zip(&acc) {
                let al = (a[3] + 0.5).clamp(0.0, 255.0) as u32;
                let ch = |v: f32| ((v + 0.5).clamp(0.0, 255.0) as u32).min(al);
                *d = al << 24 | ch(a[2]) << 16 | ch(a[1]) << 8 | ch(a[0]);
            }
        }
    });
    out
}

/// Für jede Zielstelle: erste Quellstelle und Gewichte (Lanczos mit drei Bögen, Summe 1).
/// `k` ist der Maßstab, die Mitte des Bildes bleibt in der Mitte.
fn taps(from: i32, to: i32, k: f32) -> Vec<(usize, Vec<f32>)> {
    let wide = (1.0 / k).max(1.0);
    let reach = 3.0 * wide;
    let sinc = |x: f32| if x.abs() < 1e-4 { 1.0 } else { (std::f32::consts::PI * x).sin() / (std::f32::consts::PI * x) };
    (0..to)
        .map(|d| {
            let mid = (d as f32 + 0.5 - to as f32 / 2.0) / k + from as f32 / 2.0 - 0.5;
            let a = ((mid - reach).ceil() as i32).clamp(0, from - 1);
            let b = ((mid + reach).floor() as i32).clamp(a, from - 1);
            let mut v: Vec<f32> = (a..=b)
                .map(|s| {
                    let x = (s as f32 - mid) / wide;
                    if x.abs() < 3.0 { sinc(x) * sinc(x / 3.0) } else { 0.0 }
                })
                .collect();
            let sum: f32 = v.iter().sum();
            v.iter_mut().for_each(|f| *f /= sum);
            (a as usize, v)
        })
        .collect()
}

fn halve(img: &Image) -> Image {
    let (w, h) = (img.w / 2, img.h / 2);
    let mut out = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = |dx: i32, dy: i32| img.px[((2 * y + dy) * img.w + 2 * x + dx) as usize];
            let (a, b, c, d) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
            let ch = |s: u32| (((a >> s) & 255) + ((b >> s) & 255) + ((c >> s) & 255) + ((d >> s) & 255) + 2) / 4;
            out.px[(y * w + x) as usize] = ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0);
        }
    }
    out
}

/// Vorschaubild in `w`×`h`: Szenen im Licht von jetzt
pub fn preview(name: &str, w: i32, h: i32) -> Image {
    let Some(mut p) = scenes::is_scene(name).then(|| scenes::paint(name, w, h, crate::time::now_unix(), None)) else {
        return builtin(name, w, h);
    };
    let t = crate::time::now_unix();
    let local = crate::time::DateTime::from_unix(t + crate::time::Zone::load().offset_at(t) as i64);
    living::Living::new(&mut p, 0).set_time(&mut p.img, local.hour, local.minute);
    p.img
}

/// Lebendiger Hintergrund (eigene Szene oder Bild mit Beschreibung); `None` = steht still
pub fn living(spec: &str, w: i32, h: i32, unix: i64, lamp: Option<bool>) -> Option<Painted> {
    if scenes::is_scene(spec) {
        return Some(scenes::paint(spec, w, h, unix, lamp));
    }
    let d = std::fs::read(Some(spec).filter(|s| s.starts_with('/'))?).ok()?;
    let parts = living::parse(std::str::from_utf8(crate::png::section(&d, b"viTr")?).ok()?);
    let img = crate::png::decode(&d).filter(|_| !parts.is_empty())?;
    let fit = Fit::cover(img.w, img.h, w, h);
    Some(Painted { img: cover(&img, w, h), parts, fit, other: None, lamp_on: true, air: Vec::new() })
}

/// Hintergrund für die Einstellung (Motiv oder Datei; bei Fehlern Aurora)
pub fn render(spec: &str, w: i32, h: i32) -> Image {
    if scenes::is_scene(spec) {
        return preview(spec, w, h);
    }
    if spec.starts_with('/') {
        match load_file(spec) {
            Ok(img) => return cover(&img, w, h),
            Err(e) => eprintln!("Hintergrund {spec}: {e}"),
        }
    }
    builtin(spec, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_bleibt_scharf() {
        // Gleiche Größe: Punkt für Punkt dasselbe Bild
        let img = builtin("abendrot", 64, 40);
        assert_eq!(cover(&img, 64, 40).px, img.px);
        // Eine harte Kante bleibt beim Verkleinern höchstens wenige Punkte breit
        let mut edge = Image::new(300, 200);
        for (i, p) in edge.px.iter_mut().enumerate() {
            *p = if i % 300 < 150 { 0xff00_0000 } else { 0xffff_ffff };
        }
        let small = cover(&edge, 200, 100);
        let grey = small.px[..200].iter().filter(|p| !matches!(*p & 255, 0..=12 | 243..=255)).count();
        assert!(grey <= 2, "{grey} graue Punkte an der Kante");
        assert!(small.px.iter().all(|p| p >> 24 == 255));
        // Ein breites Panorama füllt den Bildschirm in voller Höhe
        assert_eq!((cover(&edge, 90, 160).w, cover(&edge, 90, 160).h), (90, 160));
    }

    /// Mit LUCENT_MACICON=datei.png: Symbol der Mac-App zeichnen (1024 px, macOS-Raster)
    #[test]
    fn mac_symbol() {
        let Ok(out) = std::env::var("LUCENT_MACICON") else { return };
        let n = 1024;
        let mut img = Image::new(n, n);
        // macOS: 824 px Fläche mit 185 px Rundung, mittig, leichter Schatten
        let (m, s) = (100.0, 824.0);
        let mut mask_img = Image::new(n, n);
        {
            let mut cv = mask_img.canvas();
            cv.fill_rrect_f(m, m, s, s, 185.0, &crate::canvas::Paint::Solid(Color::WHITE), true);
        }
        let wall = builtin("aurora", n, n);
        {
            let mut cv = img.canvas();
            cv.fill_rrect_f(m, m + 10.0, s, s, 185.0, &crate::canvas::Paint::Solid(Color::BLACK.with_alpha(0.25)), true);
        }
        for i in 0..(n * n) as usize {
            let a = mask_img.px[i] >> 24;
            if a > 0 {
                let w = wall.px[i];
                let ch = |sh: u32| ((w >> sh) & 255) * a / 255;
                img.px[i] = a << 24 | ch(16) << 16 | ch(8) << 8 | ch(0);
            }
        }
        let mut ic = crate::icons::IconCache::new();
        let mut cv = img.canvas();
        ic.draw(&mut cv, crate::icons::Icon::Logo, 262, 262, 500, Color::WHITE);
        std::fs::write(out, crate::png::encode(&img)).unwrap();
    }
}
