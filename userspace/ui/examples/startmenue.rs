//! Bilder für das GRUB-Startmenü zeichnen: `cargo run -p lucent-ui --example startmenue -- ZIEL SCHRIFTORDNER`
//! Ergebnis liegt fertig in image/grub/ (danach mit image/grub/packen.py verkleinern).

use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::Fonts;
use lucent_ui::icons::{Icon, IconCache};

fn save(dir: &str, name: &str, img: &Image) {
    std::fs::write(format!("{dir}/{name}.png"), lucent_ui::png::encode(img)).unwrap();
}

/// Dreieck mit weichen Kanten
fn triangle(cv: &mut Canvas, w: i32, h: i32, p: [(f32, f32); 3], c: Color) {
    let d = format!("M{} {}L{} {}L{} {}z", p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1);
    let m = lucent_ui::path::Path::parse(&d).fill_mask(w as usize, h as usize, 1.0, 0.0, 0.0);
    cv.draw_mask(&m, w, h, 0, 0, c);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (dir, fonts) = (a[1].as_str(), Fonts::load(&a[2]));
    let hex = |s: &str| Color::hex(s).unwrap();
    std::fs::create_dir_all(format!("{dir}/icons")).unwrap();

    let (w, h) = (1920, 1080);
    let mut bg = Image::new(w, h);
    let mut cv = bg.canvas();
    cv.clear(hex("#070B16"));
    let (dark, mid, low) = (hex("#0B1A36"), hex("#10305F"), hex("#0A1529"));
    triangle(&mut cv, w, h, [(0.0, 1080.0), (0.0, 672.0), (504.0, 1080.0)], dark);
    triangle(&mut cv, w, h, [(0.0, 1080.0), (0.0, 840.0), (300.0, 1080.0)], mid);
    triangle(&mut cv, w, h, [(1920.0, 0.0), (1920.0, 504.0), (1320.0, 0.0)], dark);
    triangle(&mut cv, w, h, [(1920.0, 0.0), (1920.0, 288.0), (1572.0, 0.0)], mid);
    triangle(&mut cv, w, h, [(1920.0, 1080.0), (1920.0, 768.0), (1548.0, 1080.0)], low);
    save(dir, "hintergrund", &bg);

    let mut icons = IconCache::new();
    let mut logo = Image::new(320, 150);
    let mut cv = logo.canvas();
    icons.draw(&mut cv, Icon::Logo, 114, 0, 92, hex("#2378EE"));
    let f = fonts.bold().unwrap();
    f.draw(&mut cv, 160.0 - f.measure("VitreOS", 38.0) / 2.0, 134.0, "VitreOS", 38.0, Color::WHITE);
    save(dir, "logo", &logo);

    // Gewählter Eintrag: Ecken, Kanten und Mitte einzeln
    let mut sel = Image::new(36, 36);
    let mut cv = sel.canvas();
    cv.fill_rrect(Rect::new(0, 0, 36, 36), 12.0, &Paint::Solid(hex("#3D8BFF")), true);
    let mut inner = Image::new(36, 36);
    inner.canvas().fill_rrect_f(1.5, 1.5, 33.0, 33.0, 10.5, &Paint::Solid(hex("#15396B")), true);
    cv.draw_image(&inner, 0, 0, 1.0);
    for (y, v) in ["n", "", "s"].iter().enumerate() {
        for (x, u) in ["w", "", "e"].iter().enumerate() {
            let mut part = Image::new(12, 12);
            for j in 0..12 {
                for i in 0..12 {
                    part.px[j * 12 + i] = sel.px[(y * 12 + j) * 36 + x * 12 + i];
                }
            }
            let name = format!("{v}{u}");
            save(dir, &format!("auswahl_{}", if name.is_empty() { "c" } else { &name }), &part);
            // Gleicher Rand, aber leer: sonst sitzen gewählte und andere Einträge verschieden hoch
            save(dir, &format!("eintrag_{}", if name.is_empty() { "c" } else { &name }), &Image::new(12, 12));
        }
    }
    // Fortschritt: GRUB zeichnet Balken mindestens 28 Punkte hoch, daher oben und unten 12 leere
    for (name, c, h) in [("balken_n", None, 12), ("balken_c", Some("#1A2540"), 4), ("balken_s", None, 12), ("fortschritt_c", Some("#3D8BFF"), 4)] {
        let mut img = Image::new(8, h);
        if let Some(c) = c {
            img.canvas().clear(hex(c));
        }
        save(dir, name, &img);
    }
    for (name, icon, c) in [
        ("vitreos", Icon::Logo, "#2378EE"),
        ("vorher", Icon::Back, "#8FB9FF"),
        ("windows", Icon::Apps, "#8FB9FF"),
        ("bios", Icon::Cpu, "#8FB9FF"),
        ("neustart", Icon::Restart, "#8FB9FF"),
        ("aus", Icon::Power, "#8FB9FF"),
    ] {
        let mut img = Image::new(32, 32);
        icons.draw(&mut img.canvas(), icon, 2, 2, 28, hex(c));
        save(dir, &format!("icons/{name}"), &img);
    }
}
