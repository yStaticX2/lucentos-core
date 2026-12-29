//! Symbole: dieselben Pfade wie im LucentOS-Vorbild (24er-Raster), einmal pro Größe gerastert.

use crate::canvas::{Canvas, Color, Image, Paint, Rect};
use crate::font::Font;
use crate::pack;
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
    /// Mondsichel (Ruhemodus)
    Moon,
    Restart,
    Lock,
    Close,
    /// Titelzeile: minimieren (Pfeil nach unten), maximieren / verkleinern (Pfeile)
    Minimize,
    Maximize,
    Restore,
    /// Dateimanager
    Folder,
    File,
    Archive,
    Image,
    Music,
    Video,
    Home,
    Download,
    Doc,
    Desktop,
    Trash,
    Cloud,
    Usb,
    Eject,
    Back,
    Up,
    Plus,
    Chevron,
    ChevronUp,
    ChevronDown,
    /// Raster aus vier Kacheln (laufende Apps)
    Apps,
    Check,
    Ethernet,
    /// Funkeln (Assistent)
    Sparkle,
    /// Pfeil nach oben in einem Kreis (Senden)
    Send,
    /// Kontrollzentrum (zwei Regler)
    Control,
    Clipboard,
    Sun,
    /// Halb gefüllter Kreis (hell/dunkel)
    Contrast,
    Play,
    Pause,
    Prev,
    Next,
    Clock,
    /// Leistenmodule: Menüs, Abstand, dehnbarer Abstand, Trennstrich
    Menus,
    Space,
    SpaceFlex,
    Separator,
    /// Festplatte, Auge (Vorschau, Verstecktes), Stern (Favoriten)
    Drive,
    Eye,
    Star,
    /// Bildschirmaufnahme
    Record,
    Mic,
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
        Icon::Clock => vec![Stroke("M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M12 7v5l3.5 2", 2.0)],
        Icon::Menus => vec![Stroke("M4 7h16M4 12h16M4 17h10", 2.0)],
        Icon::Space => vec![Stroke("M4 6v12M20 6v12M9 12h6", 2.0)],
        Icon::SpaceFlex => vec![Stroke("M3 6v12M21 6v12M6.5 12h11M9.5 9l-3 3 3 3M14.5 9l3 3-3 3", 2.0)],
        Icon::Separator => vec![Stroke("M12 4v16", 2.0)],
        Icon::Drive => vec![Stroke("M6 4.5h12l3 8.5v5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18v-5zM3 13h18", 1.7), Circle(17.2, 16.3, 1.1)],
        Icon::Eye => vec![Stroke("M2.5 12C5 7.5 8.3 5.5 12 5.5S19 7.5 21.5 12C19 16.5 15.7 18.5 12 18.5S5 16.5 2.5 12z", 1.8), Circle(12.0, 12.0, 2.8)],
        Icon::Star => vec![Fill("M12 3.2l2.7 5.6 6.1.8-4.5 4.2 1.1 6.1L12 16.9l-5.4 3 1.1-6.1L3.2 9.6l6.1-.8z", None)],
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
        Icon::Eject => vec![Stroke("M6 14L12 7L18 14zM6 18h12", 2.0)],
        Icon::Search => vec![Stroke("M17 10.5a6.5 6.5 0 1 1-13 0a6.5 6.5 0 1 1 13 0zM15.5 15.5L20 20", 2.0)],
        Icon::Moon => vec![Stroke("M20 14.2A8.2 8.2 0 1 1 9.8 4A6.6 6.6 0 0 0 20 14.2z", 2.0)],
        Icon::Power => vec![Stroke("M12 3v8M6.3 6.8a8 8 0 1 0 11.4 0", 2.0)],
        Icon::Restart => vec![Stroke("M4 12a8 8 0 1 0 2.5-5.8M4 4v4.5h4.5", 2.0)],
        Icon::Lock => vec![
            Fill("M7 11h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2z", None),
            Stroke("M8 11V8a4 4 0 0 1 8 0v3", 2.0),
        ],
        Icon::Close => vec![Stroke("M7 7l10 10M17 7L7 17", 2.0)],
        Icon::Folder => vec![Fill("M3 6.5A1.5 1.5 0 0 1 4.5 5h4.6l2 2.2h8.4A1.5 1.5 0 0 1 21 8.7v9.8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z", None)],
        Icon::File => vec![Stroke("M6 3h8l4 4v14H6zM14 3v4h4", 1.6)],
        Icon::Archive => vec![Stroke("M6 3h12v18H6z", 1.6), Fill("M11 4h2v2h-2zM11 7h2v2h-2zM11 10h2v2h-2zM10.5 13h3v4h-3z", None)],
        Icon::Image => vec![Stroke("M4 5h16v14H4z", 1.6), Fill("M6 17l4-5 3 3.5 2-2 3 3.5z", None), Circle(15.5, 9.0, 1.6)],
        Icon::Music => vec![Stroke("M9 17V5l10-2v12", 1.7), Circle(7.0, 17.0, 2.4), Circle(17.0, 15.0, 2.4)],
        Icon::Video => vec![Stroke("M3 6h13v12H3z", 1.6), Fill("M16 10l5-3v10l-5-3z", None)],
        Icon::Home => vec![Stroke("M4 11l8-7 8 7M6 9.5V20h4.5v-5.5h3V20H18V9.5", 1.7)],
        Icon::Download => vec![Stroke("M12 4v11M7 10.5l5 5 5-5M5 20h14", 1.8)],
        Icon::Doc => vec![Stroke("M6 3h8l4 4v14H6zM9 12h6M9 15.5h6M9 8.5h3", 1.6)],
        Icon::Desktop => vec![Stroke("M3 5h18v11H3zM9 20h6M12 16v4", 1.7)],
        Icon::Trash => vec![Stroke("M4 7h16M9 7V4.5h6V7M6.5 7l1 13h9l1-13M10 11v5.5M14 11v5.5", 1.6)],
        Icon::Cloud => vec![Fill("M7 19a4.5 4.5 0 0 1-.6-8.96A6 6 0 0 1 18 9.5a4.75 4.75 0 0 1-.5 9.5z", None)],
        Icon::Usb => vec![Stroke("M8 3h8v6H8zM6 9h12v9a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3z", 1.6)],
        Icon::Back => vec![Stroke("M15 5l-7 7 7 7", 2.0)],
        Icon::Up => vec![Stroke("M12 19V6M6 11l6-6 6 6", 2.0)],
        Icon::Plus => vec![Stroke("M12 5v14M5 12h14", 2.0)],
        Icon::Minimize => vec![Stroke("M12 5v13M6.5 12.5L12 18l5.5-5.5", 2.0)],
        Icon::Maximize => vec![Stroke("M14 5h5v5M19 5l-6 6M10 19H5v-5M5 19l6-6", 2.0)],
        Icon::Restore => vec![Stroke("M19 10h-5V5M14 10l6-6M5 14h5v5M10 14l-6 6", 2.0)],
        Icon::Chevron => vec![Stroke("M9 6l6 6-6 6", 2.0)],
        Icon::ChevronUp => vec![Stroke("M6 15l6-6 6 6", 2.2)],
        Icon::ChevronDown => vec![Stroke("M6 9l6 6 6-6", 2.2)],
        Icon::Apps => vec![Fill("M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z", None)],
        Icon::Check => vec![Stroke("M5 12.5l4.5 4.5L19 7.5", 2.2)],
        Icon::Ethernet => vec![Stroke("M9.5 3.5h5v4.5h-5zM3.5 16h5v4.5h-5zM15.5 16h5v4.5h-5zM12 8v4M6 16v-4h12v4", 1.8)],
        Icon::Sparkle => vec![Fill("M10 3l1.6 4.9L16.5 9.5l-4.9 1.6L10 16l-1.6-4.9L3.5 9.5l4.9-1.6zM17.5 13l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9z", None)],
        Icon::Send => vec![Stroke("M12 18.5V6M6.5 11.5L12 6l5.5 5.5", 2.2)],
        Icon::Control => vec![
            Stroke("M7.5 4.5h9a3.25 3.25 0 0 1 0 6.5h-9a3.25 3.25 0 0 1 0-6.5zM7.5 13.5h9a3.25 3.25 0 0 1 0 6.5h-9a3.25 3.25 0 0 1 0-6.5z", 1.7),
            Circle(7.75, 7.75, 1.9),
            Circle(16.25, 16.75, 1.9),
        ],
        Icon::Record => vec![Stroke("M12 3.5a8.5 8.5 0 0 1 0 17a8.5 8.5 0 0 1 0-17z", 1.8), Circle(12.0, 12.0, 4.4)],
        Icon::Mic => vec![Stroke("M12 3.5a3 3 0 0 1 3 3v4.5a3 3 0 0 1-6 0V6.5a3 3 0 0 1 3-3zM5.8 11a6.2 6.2 0 0 0 12.4 0M12 17.2v3.3M8.8 20.5h6.4", 1.8)],
        Icon::Clipboard => vec![Stroke("M9 5H6.5v16h11V5H15M9 3.5h6v3.5H9zM9.5 12h5M9.5 16h5", 1.7)],
        Icon::Sun => vec![Circle(12.0, 12.0, 4.2), Stroke("M12 2.5v2.5M12 19v2.5M2.5 12H5M19 12h2.5M5.3 5.3l1.8 1.8M16.9 16.9l1.8 1.8M5.3 18.7l1.8-1.8M16.9 7.1l1.8-1.8", 2.0)],
        Icon::Contrast => vec![Stroke("M12 3.5a8.5 8.5 0 0 1 0 17a8.5 8.5 0 0 1 0-17z", 1.8), Fill("M12 3.5a8.5 8.5 0 0 1 0 17z", None)],
        Icon::Play => vec![Fill("M7 4.5v15l12.5-7.5z", None)],
        Icon::Pause => vec![Fill("M6.5 5h4v14h-4zM13.5 5h4v14h-4z", None)],
        Icon::Prev => vec![Fill("M12 6v12L3.5 12zM20.5 6v12L12 12z", None)],
        Icon::Next => vec![Fill("M12 6v12l8.5-6zM3.5 6v12l8.5-6z", None)],
    }
}

/// Gerastertes Symbol: Abdeckungsmaske je Ebene plus Farbe (None = aktuelle Farbe).
struct Rendered {
    size: i32,
    layers: Vec<(Vec<u8>, Option<Color>)>,
    /// Buntes Bild aus dem gewählten Symbolpaket
    image: Option<Image>,
}

#[derive(Default)]
pub struct IconCache {
    map: HashMap<(Icon, i32), Rendered>,
    /// Stand des Symbolpakets, zu dem die Bilder gehören
    generation: u32,
}

impl IconCache {
    pub fn new() -> IconCache {
        IconCache::default()
    }

    fn get(&mut self, icon: Icon, size: i32) -> &Rendered {
        let now = pack::generation();
        if std::mem::replace(&mut self.generation, now) != now {
            self.map.clear();
        }
        self.map.entry((icon, size)).or_insert_with(|| {
            // Erst das gewählte Symbolpaket; was dort fehlt, zeichnen wir selbst
            if let Some(i) = pack::color(icon, size) {
                return Rendered { size, layers: Vec::new(), image: Some(i) };
            }
            if let Some(m) = pack::glyph(icon, size) {
                return Rendered { size, layers: vec![(m, None)], image: None };
            }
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
            Rendered { size, layers, image: None }
        })
    }

    /// Symbol mit Größe `size` (Pixel) an (x, y) in Farbe `color` zeichnen.
    pub fn draw(&mut self, cv: &mut Canvas, icon: Icon, x: i32, y: i32, size: i32, color: Color) {
        // Einfarbiges Paket: auch bunte Ordner und Dateien in seiner Farbe
        let color = match pack::ink() {
            Some(ink) if vivid(color) => ink.with_alpha(color.a),
            _ => color,
        };
        let r = self.get(icon, size);
        if let Some(i) = &r.image {
            return cv.draw_image(i, x, y, color.a);
        }
        for (mask, c) in &r.layers {
            cv.draw_mask(mask, r.size, r.size, x, y, c.unwrap_or(color));
        }
    }
}

/// Kräftige Farbe (nicht weiß, grau oder schwarz)?
fn vivid(c: Color) -> bool {
    c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b) > 0.15
}

/// Symbol als SVG-Datei (für Symbolthemen fremder Apps)
pub fn svg(icon: Icon, ink: Color) -> String {
    let hex = |c: Color| {
        let v = c.with_alpha(1.0).premul();
        format!("#{:06x}", v & 0xFF_FFFF)
    };
    let mut o = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"48\" height=\"48\">");
    for l in layers(icon) {
        o.push_str(&match l {
            Layer::Fill(d, c) => format!("<path d=\"{d}\" fill=\"{}\" fill-opacity=\"{}\"/>", hex(ink), c.map_or(1.0, |_| 0.45)),
            Layer::Stroke(d, w) => format!("<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{w}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", hex(ink)),
            Layer::Circle(x, y, r) => format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"{r}\" fill=\"{}\"/>", hex(ink)),
        });
    }
    o + "</svg>\n"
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
    Games,
    Notes,
    Text,
    Calendar,
    Mail,
    Pictures,
    Disks,
    Generic,
}

impl AppIcon {
    pub const ALL: [AppIcon; 14] = [
        AppIcon::Terminal,
        AppIcon::Settings,
        AppIcon::Files,
        AppIcon::Monitor,
        AppIcon::Store,
        AppIcon::Browser,
        AppIcon::Games,
        AppIcon::Notes,
        AppIcon::Text,
        AppIcon::Calendar,
        AppIcon::Mail,
        AppIcon::Pictures,
        AppIcon::Disks,
        AppIcon::Generic,
    ];

    pub fn for_app(id: &str) -> AppIcon {
        match id {
            "terminal" | "lucent-term" => AppIcon::Terminal,
            "settings" | "lucent-settings" | "network" | "system" => AppIcon::Settings,
            "files" | "lucent-files" => AppIcon::Files,
            "monitor" | "lucent-monitor" => AppIcon::Monitor,
            "steam" | "org.freedesktop.Xwayland" | "Xwayland" => AppIcon::Games,
            "store" | "lucent-store" => AppIcon::Store,
            "notizen" => AppIcon::Notes,
            "text" => AppIcon::Text,
            "kalender" => AppIcon::Calendar,
            "mail" => AppIcon::Mail,
            "bilder" => AppIcon::Pictures,
            "laufwerke" => AppIcon::Disks,
            "browser" | "firefox" | "chromium" | "google-chrome" | "brave-browser" | "librewolf" | "org.mozilla.firefox" => AppIcon::Browser,
            "org.gnome.Nautilus" | "system-file-manager" | "thunar" | "org.kde.dolphin" => AppIcon::Files,
            "utilities-terminal" | "foot" | "Alacritty" | "kitty" | "org.gnome.Console" => AppIcon::Terminal,
            _ => AppIcon::Generic,
        }
    }

    fn background(self) -> Paint {
        match self {
            AppIcon::Terminal => Paint::VGradient(vec![(0.0, Color::rgb(0x2B, 0x30, 0x40)), (1.0, Color::rgb(0x12, 0x15, 0x1E))]),
            AppIcon::Settings => Paint::VGradient(vec![(0.0, Color::rgb(0xA3, 0xA9, 0xB8)), (1.0, Color::rgb(0x66, 0x6C, 0x7C))]),
            AppIcon::Files => Paint::VGradient(vec![(0.0, Color::rgb(0x38, 0xA8, 0xFF)), (1.0, Color::rgb(0x1F, 0x62, 0xF0))]),
            AppIcon::Monitor => Paint::VGradient(vec![(0.0, Color::rgb(0x2F, 0xB5, 0x73)), (1.0, Color::rgb(0x14, 0x80, 0x5A))]),
            AppIcon::Store => Paint::VGradient(vec![(0.0, Color::rgb(0x0A, 0x84, 0xFF)), (1.0, Color::rgb(0x5E, 0x5C, 0xE6))]),
            AppIcon::Browser => Paint::VGradient(vec![(0.0, Color::rgb(0x8B, 0x6C, 0xFF)), (1.0, Color::rgb(0x6A, 0x2B, 0xE2))]),
            AppIcon::Games => Paint::VGradient(vec![(0.0, Color::rgb(0x2A, 0x47, 0x5E)), (1.0, Color::rgb(0x17, 0x1A, 0x21))]),
            AppIcon::Notes => Paint::VGradient(vec![(0.0, Color::rgb(0xFF, 0xD2, 0x4A)), (1.0, Color::rgb(0xF2, 0x9A, 0x0B))]),
            AppIcon::Text => Paint::VGradient(vec![(0.0, Color::rgb(0x6C, 0x8C, 0xFF)), (1.0, Color::rgb(0x3D, 0x4F, 0xD6))]),
            AppIcon::Calendar => Paint::VGradient(vec![(0.0, Color::rgb(0xFF, 0x6B, 0x5E)), (1.0, Color::rgb(0xD9, 0x2C, 0x3A))]),
            AppIcon::Mail => Paint::VGradient(vec![(0.0, Color::rgb(0x4F, 0xC3, 0xFF)), (1.0, Color::rgb(0x0A, 0x74, 0xF0))]),
            AppIcon::Pictures => Paint::VGradient(vec![(0.0, Color::rgb(0xFF, 0x8A, 0xC2)), (1.0, Color::rgb(0xB0, 0x4B, 0xF0))]),
            AppIcon::Disks => Paint::VGradient(vec![(0.0, Color::rgb(0x5A, 0xD1, 0xC4)), (1.0, Color::rgb(0x1B, 0x7F, 0x95))]),
            AppIcon::Generic => Paint::VGradient(vec![(0.0, Color::rgb(0x63, 0x63, 0x6A)), (1.0, Color::rgb(0x3A, 0x3A, 0x3F))]),
        }
    }

    /// Symbol im gewählten Paket zeichnen
    pub fn draw(self, cv: &mut Canvas, x: i32, y: i32, size: i32) {
        draw_app(cv, None, self.id(), "", None, x, y, size);
    }

    /// Name, unter dem `for_app` das Symbol findet
    fn id(self) -> &'static str {
        match self {
            AppIcon::Terminal => "terminal",
            AppIcon::Settings => "settings",
            AppIcon::Files => "files",
            AppIcon::Monitor => "monitor",
            AppIcon::Store => "store",
            AppIcon::Browser => "browser",
            AppIcon::Games => "steam",
            AppIcon::Notes => "notizen",
            AppIcon::Text => "text",
            AppIcon::Calendar => "kalender",
            AppIcon::Mail => "mail",
            AppIcon::Pictures => "bilder",
            AppIcon::Disks => "laufwerke",
            AppIcon::Generic => "",
        }
    }

    /// Das eigene Symbol selbst, unabhängig vom Paket
    pub fn paint(self, cv: &mut Canvas, x: i32, y: i32, size: i32) {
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
            AppIcon::Games => {
                // Spielesteuerung
                fill(cv, "M8 8.5h8a4 4 0 0 1 3.9 4.9l-.7 3a2 2 0 0 1-3.4.9L14 15.5h-4l-1.8 1.8a2 2 0 0 1-3.4-.9l-.7-3A4 4 0 0 1 8 8.5z", white);
                let bg = Color::rgb(0x22, 0x30, 0x40);
                let m = Path::parse("M8.5 10.5v3M7 12h3").stroke_mask(s, s, sc, 0.0, 0.0, 1.3);
                cv.draw_mask(&m, size, size, x, y, bg);
                for (cx, cy) in [(15.5, 11.2), (17.0, 12.7)] {
                    let m = Path::circle(cx, cy, 0.85).fill_mask(s, s, sc, 0.0, 0.0);
                    cv.draw_mask(&m, size, size, x, y, bg);
                }
            }
            AppIcon::Browser => {
                for r in [6.5, 3.4] {
                    let m = Path::circle(12.0, 12.0, r).stroke_mask(s, s, sc, 0.0, 0.0, 1.6);
                    cv.draw_mask(&m, size, size, x, y, white);
                }
                let m = Path::circle(12.0, 12.0, 1.0).fill_mask(s, s, sc, 0.0, 0.0);
                cv.draw_mask(&m, size, size, x, y, white);
            }
            AppIcon::Notes => {
                fill(cv, "M8 5.5h8a1.5 1.5 0 0 1 1.5 1.5v10a1.5 1.5 0 0 1-1.5 1.5H8A1.5 1.5 0 0 1 6.5 17V7A1.5 1.5 0 0 1 8 5.5z", white);
                let m = Path::parse("M9 9.2h6M9 12h6M9 14.8h3.5").stroke_mask(s, s, sc, 0.0, 0.0, 1.2);
                cv.draw_mask(&m, size, size, x, y, Color::rgb(0xF2, 0x9A, 0x0B));
            }
            AppIcon::Text => {
                let m = Path::parse("M7 8h10M7 11h10M7 14h6").stroke_mask(s, s, sc, 0.0, 0.0, 1.5);
                cv.draw_mask(&m, size, size, x, y, white);
                fill(cv, "M18.2 12.6l1.4 1.4-4.6 4.6-2 .6.6-2z", white);
            }
            AppIcon::Calendar => {
                fill(cv, "M7.5 6.5h9A1.5 1.5 0 0 1 18 8v9a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 17V8a1.5 1.5 0 0 1 1.5-1.5z", white);
                let m = Path::parse("M9 5v3M15 5v3").stroke_mask(s, s, sc, 0.0, 0.0, 1.5);
                cv.draw_mask(&m, size, size, x, y, white);
                for (cx, cy) in [(9.0, 12.0), (12.0, 12.0), (15.0, 12.0), (9.0, 15.2), (12.0, 15.2)] {
                    let m = Path::circle(cx, cy, 1.0).fill_mask(s, s, sc, 0.0, 0.0);
                    cv.draw_mask(&m, size, size, x, y, Color::rgb(0xD9, 0x2C, 0x3A));
                }
            }
            AppIcon::Mail => {
                fill(cv, "M6.5 7.5h11A1.5 1.5 0 0 1 19 9v6.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 5 15.5V9a1.5 1.5 0 0 1 1.5-1.5z", white);
                let m = Path::parse("M5.8 8.6l6.2 4.8 6.2-4.8").stroke_mask(s, s, sc, 0.0, 0.0, 1.3);
                cv.draw_mask(&m, size, size, x, y, Color::rgb(0x1C, 0x8A, 0xF5));
            }
            AppIcon::Pictures => {
                fill(cv, "M7 6.5h10A1.5 1.5 0 0 1 18.5 8v8a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 16V8A1.5 1.5 0 0 1 7 6.5z", white);
                fill(cv, "M6.8 16l3.7-5 2.6 3.2 1.5-1.7 2.7 3.5z", Color::rgb(0xB0, 0x4B, 0xF0));
                let m = Path::circle(15.2, 9.6, 1.2).fill_mask(s, s, sc, 0.0, 0.0);
                cv.draw_mask(&m, size, size, x, y, Color::rgb(0xFF, 0x9F, 0x0A));
            }
            AppIcon::Disks => {
                // Platte von vorn mit Leuchte, darüber zwei Partitionen
                fill(cv, "M7 13h10a1.5 1.5 0 0 1 1.5 1.5v2A1.5 1.5 0 0 1 17 18H7a1.5 1.5 0 0 1-1.5-1.5v-2A1.5 1.5 0 0 1 7 13z", white);
                fill(cv, "M7.5 6H11v5.5H6.2zM12.5 6h4l1.3 5.5h-5.3z", white.with_alpha(0.72));
                let m = Path::circle(15.9, 15.5, 0.95).fill_mask(s, s, sc, 0.0, 0.0);
                cv.draw_mask(&m, size, size, x, y, Color::rgb(0x1B, 0x7F, 0x95));
            }
            AppIcon::Generic => {
                let m = Path::rrect(7.0, 7.0, 10.0, 10.0, 2.5).stroke_mask(s, s, sc, 0.0, 0.0, 1.8);
                cv.draw_mask(&m, size, size, x, y, white);
            }
        }
    }
}
/// Große Symbole vorab halbieren (2×2-Mittel), damit sie klein sauber aussehen
pub fn shrink(mut img: Image, max: i32) -> Image {
    while img.w > max && img.w % 2 == 0 && img.h % 2 == 0 {
        let (w, h) = (img.w / 2, img.h / 2);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = |dx: i32, dy: i32| img.px[((2 * y + dy) * img.w + 2 * x + dx) as usize];
                let q = [p(0, 0), p(1, 0), p(0, 1), p(1, 1)];
                let ch = |s: u32| (q.iter().map(|v| (v >> s) & 255).sum::<u32>() + 2) / 4;
                px.push(ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0));
            }
        }
        img = Image { w, h, px };
    }
    img
}

/// Symbol einer App zeichnen: echtes Bild, eigenes Vektorsymbol oder – wenn es beides nicht
/// gibt – eine farbige Kachel mit dem Anfangsbuchstaben. Ganz ohne Symbol ist nie etwas.
#[allow(clippy::too_many_arguments)]
pub fn draw_app(cv: &mut Canvas, bold: Option<&Font>, icon: &str, name: &str, image: Option<&Image>, x: i32, y: i32, sz: i32) {
    let known = AppIcon::for_app(icon);
    // Eigene App: Symbol aus dem gewählten Paket
    let themed = if image.is_none() { pack::app(known) } else { None };
    let image = image.or(themed.as_deref());
    let key = || pack::key(&[icon.as_bytes(), name.as_bytes()], image, if image.is_some() { 0 } else { sz });
    // Einfarbiges Paket: alles umrechnen, auch Apps, für die es kein eigenes Symbol gibt
    if pack::restyles() {
        let made = pack::restyle(key(), || match image {
            Some(i) => i.clone(),
            None => {
                // Doppelt so fein: Das Motiv wird danach noch vergrößert
                let mut i = Image::new(sz * 2, sz * 2);
                paint_app(&mut i.canvas(), bold, known, name, 0, 0, sz * 2);
                i
            }
        });
        if let Some(i) = made {
            return draw_fit(cv, &i, x, y, sz);
        }
    }
    match image {
        Some(img) => draw_fit(cv, img, x, y, sz),
        None => paint_app(cv, bold, known, name, x, y, sz),
    }
}

/// Seitenverhältnis behalten (manche Symbole sind nicht quadratisch)
fn draw_fit(cv: &mut Canvas, img: &Image, x: i32, y: i32, sz: i32) {
    let k = sz as f32 / img.w.max(img.h).max(1) as f32;
    let (w, h) = ((img.w as f32 * k).round() as i32, (img.h as f32 * k).round() as i32);
    cv.draw_image_scaled(img, Rect::new(x + (sz - w) / 2, y + (sz - h) / 2, w, h), 1.0);
}

fn paint_app(cv: &mut Canvas, bold: Option<&Font>, known: AppIcon, name: &str, x: i32, y: i32, sz: i32) {
    let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string());
    let (Some(letter), Some(f)) = (letter.filter(|_| known == AppIcon::Generic), bold) else {
        return known.paint(cv, x, y, sz);
    };
    const TILES: [(u32, u32); 8] = [(0x5E9BFF, 0x2F6BEA), (0xB07CFF, 0x7A45E0), (0xFF7AA8, 0xE0407A), (0xFF8A65, 0xE2522F), (0xFFC04D, 0xE88F0C), (0x5DD68A, 0x2BA55B), (0x4CCBD8, 0x1C97A8), (0x8D93A6, 0x5B6176)];
    let pick = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) as usize % TILES.len();
    let rgb = |v: u32| Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let (a, b) = TILES[pick];
    cv.fill_rrect(Rect::new(x, y, sz, sz), sz as f32 * 0.233, &Paint::VGradient(vec![(0.0, rgb(a)), (1.0, rgb(b))]), true);
    let px = sz as f32 * 0.56;
    let w = f.measure(&letter, px);
    f.draw(cv, x as f32 + (sz as f32 - w) / 2.0, y as f32 + sz as f32 / 2.0 + f.ascent(px) * 0.37, &letter, px, Color::WHITE);
}

