//! Symbole: dieselben Pfade wie im LucentOS-Vorbild (24er-Raster), einmal pro Größe gerastert.

use crate::canvas::{Canvas, Color, Paint};
use crate::path::Path;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Logo,
    Wifi,
    WifiOff,
    Volume,
    Mute,
    Bluetooth,
    Battery,
    Cpu,
    Search,
    Power,
    Restart,
    Lock,
    Close,
    /// Titelzeile: minimieren (Pfeil nach unten), maximieren / verkleinern (Pfeile)
    Minimize,
    Maximize,
    Restore,
    Chevron,
    Check,
    Ethernet,
}

enum Layer {
    /// Pfad füllen; `None` = aktuelle Farbe
    Fill(&'static str, Option<Color>),
    /// Kontur (Breite im 24er-Raster)
    Stroke(&'static str, f32),
    Circle(f32, f32, f32),
}

fn layers(icon: Icon) -> Vec<Layer> {
    use Layer::*;
    match icon {
        // Das Logo wird in der Akzentfarbe eingefärbt (siehe draw()).
        Icon::Logo => vec![Fill("M12 2l8 10-8 10-8-10z", None), Fill("M12 2l8 10H4z", Some(Color::WHITE.with_alpha(0.45)))],
        Icon::Wifi => vec![
            Stroke("M2 8.5a15 15 0 0 1 20 0M5 12a10 10 0 0 1 14 0M8.5 15.5a5 5 0 0 1 7 0", 2.0),
            Circle(12.0, 19.0, 1.2),
        ],
        Icon::WifiOff => vec![
            Stroke("M8.5 15.5a5 5 0 0 1 7 0M3 3l18 18", 2.0),
            Circle(12.0, 19.0, 1.2),
        ],
        Icon::Volume => vec![Fill("M4 9h4l5-4v14l-5-4H4z", None), Stroke("M16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11", 2.0)],
        Icon::Mute => vec![Fill("M4 9h4l5-4v14l-5-4H4z", None), Stroke("M16 9l5 6M21 9l-5 6", 2.0)],
        Icon::Bluetooth => vec![Stroke("M7 7l10 10-5 4V3l5 4L7 17", 2.0)],
        Icon::Battery => vec![
            Stroke("M4.5 7h12a2.5 2.5 0 0 1 2.5 2.5v5a2.5 2.5 0 0 1-2.5 2.5h-12A2.5 2.5 0 0 1 2 14.5v-5A2.5 2.5 0 0 1 4.5 7zM22 10.5v3", 2.0),
            Fill("M5 9h9a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z", None),
        ],
        Icon::Cpu => vec![Stroke(
            "M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3",
            2.0,
        )],
        Icon::Search => vec![Stroke("M17 10.5a6.5 6.5 0 1 1-13 0a6.5 6.5 0 1 1 13 0zM15.5 15.5L20 20", 2.0)],
        Icon::Power => vec![Stroke("M12 3v8M6.3 6.8a8 8 0 1 0 11.4 0", 2.0)],
        Icon::Restart => vec![Stroke("M4 12a8 8 0 1 0 2.5-5.8M4 4v4.5h4.5", 2.0)],
        Icon::Lock => vec![
            Fill("M7 11h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2z", None),
            Stroke("M8 11V8a4 4 0 0 1 8 0v3", 2.0),
        ],
        Icon::Close => vec![Stroke("M7 7l10 10M17 7L7 17", 2.0)],
        Icon::Minimize => vec![Stroke("M12 5v13M6.5 12.5L12 18l5.5-5.5", 2.0)],
        Icon::Maximize => vec![Stroke("M14 5h5v5M19 5l-6 6M10 19H5v-5M5 19l6-6", 2.0)],
        Icon::Restore => vec![Stroke("M19 10h-5V5M14 10l6-6M5 14h5v5M10 14l-6 6", 2.0)],
        Icon::Chevron => vec![Stroke("M9 6l6 6-6 6", 2.0)],
        Icon::Check => vec![Stroke("M5 12.5l4.5 4.5L19 7.5", 2.2)],
        Icon::Ethernet => vec![Stroke("M9.5 3.5h5v4.5h-5zM3.5 16h5v4.5h-5zM15.5 16h5v4.5h-5zM12 8v4M6 16v-4h12v4", 1.8)],
    }
}

/// Gerastertes Symbol: Abdeckungsmaske je Ebene plus Farbe (None = aktuelle Farbe).
struct Rendered {
    size: i32,
    layers: Vec<(Vec<u8>, Option<Color>)>,
}

#[derive(Default)]
pub struct IconCache {
    map: HashMap<(Icon, i32), Rendered>,
}

impl IconCache {
    pub fn new() -> IconCache {
        IconCache::default()
    }

    fn get(&mut self, icon: Icon, size: i32) -> &Rendered {
        self.map.entry((icon, size)).or_insert_with(|| {
            let s = size as usize;
            let scale = size as f32 / 24.0;
            let layers = layers(icon)
                .into_iter()
                .map(|l| match l {
                    Layer::Fill(d, c) => (Path::parse(d).fill_mask(s, s, scale, 0.0, 0.0), c),
                    Layer::Stroke(d, w) => (Path::parse(d).stroke_mask(s, s, scale, 0.0, 0.0, w), None),
                    Layer::Circle(x, y, r) => (Path::circle(x, y, r).fill_mask(s, s, scale, 0.0, 0.0), None),
                })
                .collect();
            Rendered { size, layers }
        })
    }

    /// Symbol mit Größe `size` (Pixel) an (x, y) in Farbe `color` zeichnen.
    pub fn draw(&mut self, cv: &mut Canvas, icon: Icon, x: i32, y: i32, size: i32, color: Color) {
        let r = self.get(icon, size);
        for (mask, c) in &r.layers {
            cv.draw_mask(mask, r.size, r.size, x, y, c.unwrap_or(color));
        }
    }
}

/// App-Symbole: farbige „Squircle“-Kachel mit weißem Motiv, wie im Vorbild.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppIcon {
    Terminal,
    Settings,
    Files,
    Monitor,
    Store,
    Browser,
    Generic,
}

impl AppIcon {
    pub fn for_app(id: &str) -> AppIcon {
        match id {
            "terminal" | "lucent-term" => AppIcon::Terminal,
            "settings" | "lucent-settings" | "network" | "system" => AppIcon::Settings,
            "files" | "lucent-files" => AppIcon::Files,
            "monitor" | "lucent-monitor" => AppIcon::Monitor,
            "store" | "lucent-store" => AppIcon::Store,
            "browser" | "firefox" | "chromium" | "google-chrome" | "brave-browser" | "librewolf" | "org.mozilla.firefox" => AppIcon::Browser,
            "org.gnome.Nautilus" | "system-file-manager" | "thunar" | "org.kde.dolphin" => AppIcon::Files,
            "utilities-terminal" | "foot" | "Alacritty" | "kitty" | "org.gnome.Console" => AppIcon::Terminal,
            _ => AppIcon::Generic,
        }
    }

    fn background(self) -> Paint {
        match self {
            AppIcon::Terminal => Paint::Solid(Color::rgb(0x1C, 0x1C, 0x1E)),
            AppIcon::Settings => Paint::Solid(Color::rgb(0x8E, 0x8E, 0x93)),
            AppIcon::Files => Paint::Solid(Color::rgb(0x3A, 0x8D, 0xFF)),
            AppIcon::Monitor => Paint::Solid(Color::rgb(0x30, 0xB0, 0xC7)),
            AppIcon::Store => Paint::VGradient(vec![(0.0, Color::rgb(0x0A, 0x84, 0xFF)), (1.0, Color::rgb(0x5E, 0x5C, 0xE6))]),
            AppIcon::Browser => Paint::Solid(Color::rgb(0x11, 0x11, 0x14)),
            AppIcon::Generic => Paint::VGradient(vec![(0.0, Color::rgb(0x63, 0x63, 0x6A)), (1.0, Color::rgb(0x3A, 0x3A, 0x3F))]),
        }
    }

    pub fn draw(self, cv: &mut Canvas, x: i32, y: i32, size: i32) {
        let r = crate::canvas::Rect::new(x, y, size, size);
        cv.fill_rrect(r, size as f32 * 0.28 / 1.2, &self.background(), true);
        let s = size as usize;
        let sc = size as f32 / 24.0;
        let white = Color::WHITE;
        let fill = |cv: &mut Canvas, d: &str, c: Color| {
            let m = Path::parse(d).fill_mask(s, s, sc, 0.0, 0.0);
            cv.draw_mask(&m, size, size, x, y, c);
        };
        match self {
            AppIcon::Terminal => {
                let m = Path::parse("M7 9l3 3-3 3").stroke_mask(s, s, sc, 0.0, 0.0, 1.8);
                cv.draw_mask(&m, size, size, x, y, Color::rgb(0x32, 0xD7, 0x4B));
                let m = Path::parse("M12 15.5h5").stroke_mask(s, s, sc, 0.0, 0.0, 1.8);
                cv.draw_mask(&m, size, size, x, y, white);
            }
            AppIcon::Settings => {
                // Zahnrad: Ring mit Zähnen + Mittelpunkt
                let mut gear = Path::default();
                for i in 0..8 {
                    let a = i as f32 / 8.0 * std::f32::consts::TAU;
                    let (sn, cs) = a.sin_cos();
                    gear.extend(Path::circle(12.0 + cs * 5.6, 12.0 + sn * 5.6, 1.3));
                }
                let m = gear.fill_mask(s, s, sc, 0.0, 0.0);
                cv.draw_mask(&m, size, size, x, y, white);
                let m = Path::circle(12.0, 12.0, 5.0).stroke_mask(s, s, sc, 0.0, 0.0, 2.2);
                cv.draw_mask(&m, size, size, x, y, white);
                fill(cv, "M14.2 12a2.2 2.2 0 1 1-4.4 0a2.2 2.2 0 1 1 4.4 0z", white);
            }
            AppIcon::Files => fill(cv, "M5 8a2 2 0 0 1 2-2h4l2 2h4a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2z", white),
            AppIcon::Monitor => {
                let m = Path::parse("M5 13h3l2-5 3 9 2-6 1.5 2H19").stroke_mask(s, s, sc, 0.0, 0.0, 1.8);
                cv.draw_mask(&m, size, size, x, y, white);
            }
            AppIcon::Store => {
                fill(cv, "M7 9.5h10l-1 8.5H8z", white);
                let m = Path::parse("M9.5 9.5V8a2.5 2.5 0 0 1 5 0v1.5").stroke_mask(s, s, sc, 0.0, 0.0, 1.6);
                cv.draw_mask(&m, size, size, x, y, white);
            }
            AppIcon::Browser => {
                for r in [6.5, 3.4] {
                    let m = Path::circle(12.0, 12.0, r).stroke_mask(s, s, sc, 0.0, 0.0, 1.6);
                    cv.draw_mask(&m, size, size, x, y, white);
                }
                let m = Path::circle(12.0, 12.0, 1.0).fill_mask(s, s, sc, 0.0, 0.0);
                cv.draw_mask(&m, size, size, x, y, white);
            }
            AppIcon::Generic => {
                let m = Path::rrect(7.0, 7.0, 10.0, 10.0, 2.5).stroke_mask(s, s, sc, 0.0, 0.0, 1.8);
                cv.draw_mask(&m, size, size, x, y, white);
            }
        }
    }
}
