//! Mauszeiger: Formen (Pfeil, Text, Hand, Größenpfeile …) in drei Farbstilen.
//!
//! Die Formnummern entsprechen wp_cursor_shape_device_v1 (1 = Standard, 9 = Text …);
//! 0 steht hier für „ausgeblendet“ (Spiele, Videos im Vollbild).

use lucent_ui::path::Path;
use lucent_ui::Color;

pub const HIDDEN: u32 = 0;

enum Draw {
    /// Fläche mit Rand
    Fill(&'static str),
    /// Linien (Strichstärke) mit Rand
    Stroke(&'static str, f32),
}

/// (Form, Hotspot in 24er-Koordinaten)
fn shape(n: u32) -> (Vec<Draw>, (f32, f32)) {
    use Draw::*;
    match n {
        // Text
        9 | 10 => (vec![Stroke("M9 4.5h6M12 4.5v15M9 19.5h6", 1.6)], (12.0, 12.0)),
        // Hand
        4 => (
            vec![Fill("M8.5 4.5a1.5 1.5 0 0 1 3 0V10h.6V8.6a1.5 1.5 0 0 1 3 0V10h.6V9.6a1.5 1.5 0 0 1 3 0V15a6 6 0 0 1-6 6h-1.4a5.5 5.5 0 0 1-4.6-2.5L3.7 14a1.5 1.5 0 0 1 2.5-1.7l2.3 2.6z")],
            (10.0, 3.6),
        ),
        // Verschieben (vier Pfeile), auch „alles scrollen“, Greifen
        13 | 16 | 17 | 32 => (vec![Fill("M12 2l3.2 3.2h-2.2v5.8h5.8V8.8L22 12l-3.2 3.2V13h-5.8v5.8h2.2L12 22l-3.2-3.2h2.2V13H5.2v2.2L2 12l3.2-3.2V11h5.8V5.2H8.8z")], (12.0, 12.0)),
        // waagerecht
        18 | 25 | 26 | 30 => (vec![Fill("M2 12l4.5-4.5v3.2h11V7.5L22 12l-4.5 4.5v-3.2h-11v3.2z")], (12.0, 12.0)),
        // senkrecht
        19 | 22 | 27 | 31 => (vec![Fill("M12 2l4.5 4.5h-3.2v11h3.2L12 22l-4.5-4.5h3.2v-11H7.5z")], (12.0, 12.0)),
        // diagonal ↗↙
        20 | 24 | 28 => (vec![Fill("M20.5 3.5v6.4l-2.3-2.3-10.6 10.6 2.3 2.3H3.5v-6.4l2.3 2.3L16.4 5.8l-2.3-2.3z")], (12.0, 12.0)),
        // diagonal ↖↘
        21 | 23 | 29 => (vec![Fill("M3.5 3.5h6.4L7.6 5.8l10.6 10.6 2.3-2.3v6.4h-6.4l2.3-2.3L5.8 7.6 3.5 9.9z")], (12.0, 12.0)),
        // Fadenkreuz, Zelle
        7 | 8 => (vec![Stroke("M12 3v18M3 12h18", 1.6)], (12.0, 12.0)),
        // Verboten
        14 | 15 => (vec![Stroke("M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16zM6.4 6.4l11.2 11.2", 2.0)], (12.0, 12.0)),
        // Warten / beschäftigt: Pfeil mit kleinem Kreis
        5 | 6 => (
            vec![Fill("M1.5 1.5L1.5 17.5L5.6 13.6L8.4 20L11 18.9L8.3 12.6L14 12.6Z"), Stroke("M19 14.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 1 0 0-7z", 1.8)],
            (1.5, 1.5),
        ),
        // Standard (auch Kontextmenü, Hilfe, Kopieren …): Pfeil
        _ => (vec![Fill("M1.5 1.5L1.5 17.5L5.6 13.6L8.4 20L11 18.9L8.3 12.6L14 12.6Z")], (1.5, 1.5)),
    }
}

/// Farben (Füllung, Rand) des Stils „hell“, „dunkel“ oder „akzent“
fn colors(style: &str, accent: Color) -> (Color, Color) {
    match style {
        "dunkel" => (Color::rgb(0x10, 0x10, 0x12), Color::WHITE),
        "akzent" => (accent, Color::WHITE),
        _ => (Color::WHITE, Color::rgb(0x10, 0x10, 0x12)),
    }
}

/// Zeigerbild 64×64 (vormultipliert) und Hotspot in Pixeln
pub fn image(n: u32, style: &str, size: f32, accent: Color) -> (Vec<u32>, i32, i32) {
    let mut out = vec![0u32; 64 * 64];
    if n == HIDDEN {
        return (out, 0, 0);
    }
    let (parts, (hx, hy)) = shape(n);
    let scale = 1.15 * size.clamp(0.75, 2.2);
    // Formen mit Mitte als Hotspot etwas kleiner zeichnen, damit sie in 64 px passen
    let (fill_c, edge_c) = colors(style, accent);
    let mut fill = vec![0u8; 64 * 64];
    let mut edge = vec![0u8; 64 * 64];
    for p in parts {
        let (f, e) = match p {
            Draw::Fill(d) => {
                let path = Path::parse(d);
                (path.fill_mask(64, 64, scale, 0.0, 0.0), path.stroke_mask(64, 64, scale, 0.0, 0.0, 2.2))
            }
            Draw::Stroke(d, w) => {
                let path = Path::parse(d);
                (path.stroke_mask(64, 64, scale, 0.0, 0.0, w), path.stroke_mask(64, 64, scale, 0.0, 0.0, w + 2.4))
            }
        };
        for i in 0..64 * 64 {
            fill[i] = fill[i].max(f[i]);
            edge[i] = edge[i].max(e[i]);
        }
    }
    for i in 0..64 * 64 {
        let (f, e) = (fill[i] as f32 / 255.0, edge[i] as f32 / 255.0);
        // Rand unten, Füllung darüber
        let a = e.max(f);
        if a <= 0.0 {
            continue;
        }
        let mix = |fc: f32, ec: f32| (fc * f + ec * (a - f).max(0.0)).clamp(0.0, 1.0);
        let r = mix(fill_c.r, edge_c.r);
        let g = mix(fill_c.g, edge_c.g);
        let b = mix(fill_c.b, edge_c.b);
        out[i] = ((a * 255.0) as u32) << 24 | ((r * 255.0) as u32) << 16 | ((g * 255.0) as u32) << 8 | (b * 255.0) as u32;
    }
    (out, (hx * scale).round() as i32, (hy * scale).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alle_formen_passen() {
        for n in 0..=34 {
            let (img, hx, hy) = image(n, "hell", 2.2, Color::rgb(10, 132, 255));
            assert_eq!(img.len(), 64 * 64);
            assert!((0..64).contains(&hx) && (0..64).contains(&hy), "Form {n}");
            if n != HIDDEN {
                assert!(img.iter().any(|p| p >> 24 > 0), "Form {n} ist leer");
            }
        }
    }
}
