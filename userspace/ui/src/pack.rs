//! Symbolpakete für das ganze System.
//!
//! Alle eigenen Programme zeichnen Symbole über `icons.rs`; hier steht, welches Paket gilt:
//! - eigene Symbole (Standard),
//! - „VitreOS Mono“: alles einfarbig weiß (im hellen Design dunkel). Auch fremde App-Symbole
//!   werden umgerechnet (`mono`), deshalb fällt keine App heraus,
//! - ein fremdes Symbolthema: `lucent-box theme` legt die passenden Bilder als PNG in `dir()` ab.
//!   Was dem Thema fehlt, kommt aus den eigenen Symbolen.
//!
//! `Palette::from_settings` ruft `select` auf; damit folgt jedes Programm den Einstellungen sofort.

use crate::canvas::{Color, Image, Rect};
use crate::icons::{AppIcon, Icon};
use crate::settings::Settings;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Ordnernamen des eigenen Pakets: weiße Symbole, dunkle für helle Fenster
pub const MONO: &str = "VitreOS-Mono";
pub const MONO_DARK: &str = "VitreOS-Mono-Dunkel";

/// (Symbol, Dateiname, Namen in Symbolthemen): einfarbig, übernimmt die Farbe der Oberfläche
pub const GLYPHS: &[(Icon, &str, &[&str])] = &[
    (Icon::Wifi, "s-wifi", &["network-wireless-signal-excellent-symbolic", "network-wireless-symbolic"]),
    (Icon::WifiOff, "s-wifi-aus", &["network-wireless-offline-symbolic", "network-wireless-disabled-symbolic"]),
    (Icon::Volume, "s-ton", &["audio-volume-high-symbolic"]),
    (Icon::Mute, "s-stumm", &["audio-volume-muted-symbolic"]),
    (Icon::Bluetooth, "s-bluetooth", &["bluetooth-active-symbolic", "bluetooth-symbolic"]),
    (Icon::Ethernet, "s-kabel", &["network-wired-symbolic"]),
    (Icon::Search, "s-suche", &["system-search-symbolic", "edit-find-symbolic"]),
    (Icon::Power, "s-aus", &["system-shutdown-symbolic"]),
    (Icon::Restart, "s-neustart", &["system-reboot-symbolic"]),
    (Icon::Moon, "s-ruhe", &["weather-clear-night-symbolic"]),
    (Icon::Lock, "s-sperre", &["system-lock-screen-symbolic", "changes-prevent-symbolic"]),
    (Icon::Folder, "s-ordner", &["folder-symbolic"]),
    (Icon::File, "s-datei", &["text-x-generic-symbolic"]),
    (Icon::Doc, "s-dokument", &["x-office-document-symbolic", "folder-documents-symbolic"]),
    (Icon::Archive, "s-archiv", &["package-x-generic-symbolic"]),
    (Icon::Image, "s-bild", &["image-x-generic-symbolic", "folder-pictures-symbolic"]),
    (Icon::Music, "s-musik", &["folder-music-symbolic", "audio-x-generic-symbolic"]),
    (Icon::Video, "s-video", &["folder-videos-symbolic", "video-x-generic-symbolic"]),
    (Icon::Home, "s-heim", &["user-home-symbolic", "go-home-symbolic"]),
    (Icon::Download, "s-laden", &["folder-download-symbolic"]),
    (Icon::Desktop, "s-schreibtisch", &["user-desktop-symbolic", "video-display-symbolic"]),
    (Icon::Trash, "s-papierkorb", &["user-trash-symbolic"]),
    (Icon::Usb, "s-usb", &["drive-removable-media-symbolic", "media-removable-symbolic"]),
    (Icon::Drive, "s-platte", &["drive-harddisk-symbolic"]),
    (Icon::Eject, "s-auswerfen", &["media-eject-symbolic"]),
    (Icon::Clipboard, "s-ablage", &["edit-paste-symbolic"]),
    (Icon::Play, "s-start", &["media-playback-start-symbolic"]),
    (Icon::Pause, "s-pause", &["media-playback-pause-symbolic"]),
    (Icon::Prev, "s-zurueck", &["media-skip-backward-symbolic"]),
    (Icon::Next, "s-weiter", &["media-skip-forward-symbolic"]),
    (Icon::Star, "s-stern", &["starred-symbolic"]),
    (Icon::Eye, "s-auge", &["view-reveal-symbolic", "view-visible-symbolic"]),
];

/// Bunte Bilder für Dateien und Orte (Dateimanager, Dock). Zahl: kleinste Größe dafür in Pixeln,
/// darunter gilt das einfarbige Symbol.
pub const COLOR: &[(Icon, &str, i32, &[&str])] = &[
    (Icon::Folder, "c-ordner", 16, &["folder", "inode-directory"]),
    (Icon::File, "c-datei", 16, &["text-x-generic", "application-x-generic", "unknown"]),
    (Icon::Doc, "c-dokument", 16, &["x-office-document", "application-vnd.oasis.opendocument.text", "text-x-generic"]),
    (Icon::Archive, "c-archiv", 16, &["package-x-generic", "application-x-archive", "application-zip"]),
    (Icon::Image, "c-bild", 16, &["image-x-generic"]),
    (Icon::Music, "c-musik", 16, &["audio-x-generic"]),
    (Icon::Video, "c-video", 16, &["video-x-generic"]),
    (Icon::Usb, "c-usb", 24, &["drive-removable-media", "drive-removable-media-usb", "media-removable"]),
    (Icon::Drive, "c-platte", 24, &["drive-harddisk"]),
    (Icon::Trash, "c-papierkorb", 24, &["user-trash"]),
    (Icon::Home, "c-heim", 24, &["user-home", "folder-home"]),
    (Icon::Desktop, "c-schreibtisch", 24, &["user-desktop", "folder-desktop"]),
];

/// Eigene Apps und wie sie in Symbolthemen heißen
pub const APPS: &[(AppIcon, &str, &[&str])] = &[
    (AppIcon::Terminal, "a-terminal", &["utilities-terminal", "org.gnome.Terminal", "terminal"]),
    (AppIcon::Settings, "a-einstellungen", &["preferences-system", "systemsettings", "org.gnome.Settings", "gnome-control-center"]),
    (AppIcon::Files, "a-dateien", &["system-file-manager", "org.gnome.Nautilus", "file-manager", "nautilus"]),
    (AppIcon::Monitor, "a-monitor", &["utilities-system-monitor", "org.gnome.SystemMonitor", "gnome-system-monitor"]),
    (AppIcon::Store, "a-store", &["org.gnome.Software", "system-software-install", "gnome-software"]),
    (AppIcon::Browser, "a-browser", &["web-browser", "internet-web-browser"]),
    (AppIcon::Games, "a-spiele", &["applications-games", "steam"]),
    (AppIcon::Notes, "a-notizen", &["org.gnome.Notes", "accessories-notes", "gnome-notes", "notes", "bijiben"]),
    (AppIcon::Text, "a-text", &["accessories-text-editor", "org.gnome.TextEditor", "text-editor", "gedit"]),
    (AppIcon::Calendar, "a-kalender", &["org.gnome.Calendar", "office-calendar", "x-office-calendar", "calendar"]),
    (AppIcon::Mail, "a-mail", &["internet-mail", "org.gnome.Geary", "mail-client", "evolution"]),
    (AppIcon::Pictures, "a-bilder", &["org.gnome.Loupe", "eog", "image-viewer", "multimedia-photo-viewer", "gthumb"]),
    (AppIcon::Disks, "a-laufwerke", &["org.gnome.DiskUtility", "gnome-disks", "disk-utility", "partitionmanager", "gparted"]),
];

/// Fertig gerechnete Bilder des gewählten Themas (schreibt lucent-box im Container)
pub fn dir() -> String {
    std::env::var("LUCENT_PAKET").unwrap_or_else(|_| "/data/arch/var/cache/lucent-icons/paket".into())
}

/// Bei jeder Änderung an der Umrechnung erhöhen: Dann baut lucent-box fertige Bilder neu
pub const REV: u32 = 1;
/// Datei darin: erste Zeile = Name des Themas; ihr Alter zeigt, ob es neue Bilder gibt
pub const STAMP: &str = "fertig";

#[derive(Default)]
struct State {
    name: String,
    stamp: Option<std::time::SystemTime>,
    /// Zählt jede Änderung: Zwischenspeicher vergleichen damit
    generation: u32,
    mono: bool,
    /// Bilder des Themas liegen bereit
    ready: bool,
    /// Das Thema ist selbst einfarbig: Übriges ebenso umrechnen
    grey: bool,
    light: bool,
    /// Vorübergehend andere Farbe, siehe `use_ink`
    ground: Option<Color>,
    files: HashMap<&'static str, Option<Rc<Image>>>,
    apps: HashMap<u64, Rc<Image>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Paket laut Einstellungen übernehmen (billig, wenn sich nichts geändert hat)
pub fn select(s: &Settings) {
    let light = s.get("appearance.scheme") == "light";
    let l = s.get("appearance.icons.light");
    let name = if light && !l.is_empty() { l } else { s.get("appearance.icons") };
    let mono = name == MONO || name == MONO_DARK;
    let path = dir();
    let ready = !mono && !matches!(name, "" | "-" | "Adwaita") && std::fs::read_to_string(format!("{path}/{STAMP}")).is_ok_and(|t| t.lines().next() == Some(name));
    let stamp = ready.then(|| std::fs::metadata(format!("{path}/{STAMP}")).and_then(|m| m.modified()).ok()).flatten();
    STATE.with_borrow_mut(|st| {
        if (st.name.as_str(), st.light, st.ready, st.stamp) == (name, light, ready, stamp) {
            return;
        }
        *st = State { name: name.into(), stamp, generation: st.generation.wrapping_add(1), mono, ready, grey: false, light, ground: None, files: HashMap::new(), apps: HashMap::new() };
        if ready {
            // Einfarbig? Ordner, Datei und ein paar Apps ansehen
            let (mut sum, mut n) = (0.0, 0);
            for k in ["c-ordner", "c-bild", "c-archiv", "a-terminal", "a-einstellungen", "a-dateien", "a-browser"] {
                if let Some(i) = st.file(k) {
                    sum += colorful(&i);
                    n += 1;
                }
            }
            st.grey = n >= 3 && sum / (n as f32) < 0.07;
        }
    });
}

impl State {
    fn file(&mut self, key: &'static str) -> Option<Rc<Image>> {
        if !self.ready {
            return None;
        }
        self.files
            .entry(key)
            .or_insert_with(|| {
                let img = crate::png::decode(&std::fs::read(format!("{}/{key}.png", dir())).ok()?)?;
                // Leere oder kaputte Bilder zählen nicht: lieber das eigene Symbol als eine Lücke
                let seen = img.px.iter().filter(|p| *p >> 24 > 40).count();
                (img.w > 0 && img.h > 0 && seen * 100 > img.px.len()).then(|| Rc::new(img))
            })
            .clone()
    }

    fn ink(&self) -> Color {
        if let Some(c) = self.ground { c } else if self.light { Color::rgb(0x1C, 0x1C, 0x1E) } else { Color::WHITE }
    }
}

/// Solange der Rückgabewert lebt, gilt für einfarbige Symbole diese Farbe. Für Flächen, die sich
/// nicht nach Hell und Dunkel richten: Das App-Register ist immer dunkel.
pub fn use_ink(c: Color) -> Ink {
    Ink(STATE.with_borrow_mut(|s| s.ground.replace(c.with_alpha(1.0))))
}

#[must_use]
pub struct Ink(Option<Color>);

impl Drop for Ink {
    fn drop(&mut self) {
        STATE.with_borrow_mut(|s| s.ground = self.0);
    }
}

pub fn generation() -> u32 {
    STATE.with_borrow(|s| s.generation)
}

/// Farbe des einfarbigen Pakets, wenn es gewählt ist
pub fn ink() -> Option<Color> {
    STATE.with_borrow(|s| s.mono.then(|| s.ink()))
}

/// Einfarbiges Symbol des Themas als Maske in genau dieser Größe
pub fn glyph(icon: Icon, size: i32) -> Option<Vec<u8>> {
    let key = GLYPHS.iter().find(|g| g.0 == icon)?.1;
    let img = STATE.with_borrow_mut(|s| s.file(key))?;
    Some(resize(&img, size, size).px.iter().map(|p| (p >> 24) as u8).collect())
}

/// Buntes Bild des Themas für Dateien und Orte
pub fn color(icon: Icon, size: i32) -> Option<Image> {
    let c = COLOR.iter().find(|c| c.0 == icon && size >= c.2)?;
    let img = STATE.with_borrow_mut(|s| s.file(c.1))?;
    Some(resize(&img, size, size))
}

/// Symbol einer eigenen App aus dem Thema
pub fn app(a: AppIcon) -> Option<Rc<Image>> {
    let key = APPS.iter().find(|x| x.0 == a)?.1;
    STATE.with_borrow_mut(|s| s.file(key))
}

/// Werden App-Symbole umgerechnet?
pub fn restyles() -> bool {
    STATE.with_borrow(|s| s.mono || s.ready && s.grey)
}

/// App-Symbol passend zum Paket umrechnen. `key` beschreibt das Bild, `make` liefert es.
/// None: so zeichnen, wie es ist.
pub fn restyle(key: u64, make: impl FnOnce() -> Image) -> Option<Rc<Image>> {
    let (on, ink) = STATE.with_borrow(|s| (s.mono || s.ready && s.grey, s.ink()));
    if !on {
        return None;
    }
    let key = key ^ (ink.premul() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if let Some(i) = STATE.with_borrow(|s| s.apps.get(&key).cloned()) {
        return Some(i);
    }
    let img = make();
    let grey_already = STATE.with_borrow(|s| !s.mono) && colorful(&img) < 0.07;
    let out = Rc::new(if grey_already { img } else { mono(&img, ink) });
    STATE.with_borrow_mut(|s| {
        if s.apps.len() > 600 {
            s.apps.clear();
        }
        s.apps.insert(key, out.clone());
    });
    Some(out)
}

/// Prüfsumme (FNV) über Teile, die ein Symbol eindeutig machen
pub fn key(parts: &[&[u8]], img: Option<&Image>, size: i32) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
    for p in parts {
        p.iter().for_each(|b| add(*b as u64));
        add(256);
    }
    if let Some(i) = img {
        add((i.w as u64) << 32 | i.h as u64);
        i.px.iter().for_each(|p| add(*p as u64));
    }
    add(size as u64);
    h
}

fn parts(p: u32) -> (f32, [f32; 3]) {
    let a = (p >> 24) as f32 / 255.0;
    if a <= 0.0 {
        return (0.0, [0.0; 3]);
    }
    let c = |s: u32| ((p >> s & 255) as f32 / 255.0 / a).min(1.0);
    (a, [c(16), c(8), c(0)])
}

/// Mittlere Farbigkeit, 0 = grau
pub fn colorful(img: &Image) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0);
    for &p in &img.px {
        let (a, c) = parts(p);
        sum += a * (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]));
        n += a;
    }
    if n > 0.0 { sum / n } else { 0.0 }
}

/// Verkleinern mit Flächenmittel, vergrößern mit nächstem Punkt; Seitenverhältnis bleibt
pub fn resize(img: &Image, w: i32, h: i32) -> Image {
    let mut out = Image::new(w, h);
    if img.w <= 0 || img.h <= 0 || w <= 0 || h <= 0 {
        return out;
    }
    let k = (img.w as f32 / w as f32).max(img.h as f32 / h as f32);
    let (ox, oy) = ((w as f32 - img.w as f32 / k) / 2.0, (h as f32 - img.h as f32 / k) / 2.0);
    let span = |i: i32, o: f32, max: i32| (((i as f32 - o) * k).max(0.0), ((i as f32 + 1.0 - o) * k).min(max as f32));
    for y in 0..h {
        let (y0, y1) = span(y, oy, img.h);
        for x in 0..w {
            let (x0, x1) = span(x, ox, img.w);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let mut s = [0.0f32; 4];
            for sy in y0 as i32..(y1.ceil() as i32).min(img.h) {
                let wy = (y1.min(sy as f32 + 1.0) - y0.max(sy as f32)).max(0.0);
                for sx in x0 as i32..(x1.ceil() as i32).min(img.w) {
                    let f = wy * (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)).max(0.0);
                    let p = img.px[(sy * img.w + sx) as usize];
                    for (i, v) in s.iter_mut().enumerate() {
                        *v += f * (p >> (24 - 8 * i) & 255) as f32;
                    }
                }
            }
            // Durch die volle Fläche teilen: Teilweise gedeckte Ränder werden weich
            let v = |i: usize| ((s[i] / (k * k) + 0.5) as u32).min(255);
            out.px[(y * w + x) as usize] = v(0) << 24 | v(1) << 16 | v(2) << 8 | v(3);
        }
    }
    out
}

/// Beliebiges Symbol einfarbig machen: Die Kachel dahinter fällt weg, übrig bleibt das Motiv,
/// größer und mittig. Ohne Kachel zählt die Helligkeit, damit Einzelheiten erkennbar bleiben.
pub fn mono(img: &Image, ink: Color) -> Image {
    let Some((m, tile)) = tint(img, ink, true) else { return Image::new(img.w, img.h) };
    if !tile {
        return m;
    }
    // Fast nichts oder fast alles übrig: Dann war es keine Kachel mit Motiv
    let sum = |i: &Image| i.px.iter().map(|p| (p >> 24) as f32).sum::<f32>();
    let share = sum(&m) / sum(img).max(1.0);
    if !(0.03..0.8).contains(&share) {
        return tint(img, ink, false).map_or(m, |t| t.0);
    }
    center(&m)
}

/// Ist die Silhouette ein schlichtes Feld (Quadrat mit runden Ecken, Kreis)? Beide decken einen
/// Ring dicht am Rand fast lückenlos; Sechsecke, Schilde und Figuren nicht: Dort gehört die
/// Form selbst zum Motiv.
fn plate(w: usize, h: usize, solid: impl Fn(usize, usize) -> bool) -> bool {
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for i in (0..w * h).filter(|i| solid(i % w, i / w)) {
        (x0, y0, x1, y1) = (x0.min(i % w), y0.min(i / w), x1.max(i % w + 1), y1.max(i / w + 1));
    }
    let (bw, bh) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if bw < 4 || bh < 4 || bw.abs_diff(bh) * 8 > bw.max(bh) {
        return false;
    }
    // Ein Ring mit leerer Mitte ist selbst das Motiv; ein voller Kreis deckt 78 %
    if (0..w * h).filter(|i| solid(i % w, i / w)).count() * 100 < bw * bh * 68 {
        return false;
    }
    const N: usize = 48;
    let hit = (0..N)
        .filter(|k| {
            let (s, c) = (*k as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
            solid(x0 + ((0.5 + 0.468 * c) * bw as f32) as usize, y0 + ((0.5 + 0.468 * s) * bh as f32) as usize)
        })
        .count();
    hit * 100 >= N * 91
}

/// Motiv auf vier Fünftel der Fläche bringen und in die Mitte setzen
fn center(m: &Image) -> Image {
    let (mut x0, mut y0, mut x1, mut y1) = (m.w, m.h, 0, 0);
    for (i, _) in m.px.iter().enumerate().filter(|p| *p.1 >> 24 > 50) {
        let (x, y) = (i as i32 % m.w, i as i32 / m.w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
    }
    if x1 <= x0 || y1 <= y0 {
        return m.clone();
    }
    // Eine Reihe Luft, damit weiche Kanten nicht abgeschnitten werden
    let c = Rect::new(x0 - 1, y0 - 1, x1 - x0 + 2, y1 - y0 + 2).intersect(&Rect::new(0, 0, m.w, m.h));
    let k = (m.w.min(m.h) as f32 * 0.84 / c.w.max(c.h) as f32).min(1.8);
    let (w, h) = ((c.w as f32 * k).round() as i32, (c.h as f32 * k).round() as i32);
    let mut out = Image::new(m.w, m.h);
    out.canvas().draw_image_scaled(&m.crop(c), Rect::new((m.w - w) / 2, (m.h - h) / 2, w, h), 1.0);
    out
}

/// Umrechnen; dazu, ob eine Kachel entfernt wurde. None = leeres Bild
fn tint(img: &Image, ink: Color, tiles: bool) -> Option<(Image, bool)> {
    let (w, h) = (img.w as usize, img.h as usize);
    let px: Vec<(f32, [f32; 3])> = img.px.iter().map(|&p| parts(p)).collect();
    let mut out = Image::new(img.w, img.h);
    let area: f32 = px.iter().map(|p| p.0).sum();
    if area < 1.0 {
        return None;
    }
    // Rand je Zeile: Farbe der äußersten deckenden Punkte, damit auch Verläufe erkannt werden
    let edge = (w / 24).max(1);
    let mut rows: Vec<Option<[f32; 3]>> = vec![None; h];
    let mut ends: Vec<Option<([f32; 3], [f32; 3])>> = vec![None; h];
    let dist = |a: &[f32; 3], b: &[f32; 3]| ((0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>() / 3.0).sqrt();
    let mut before: Option<[f32; 3]> = None;
    let (mut left, mut right) = (w, 0);
    for (y, row) in rows.iter_mut().enumerate() {
        let line = &px[y * w..(y + 1) * w];
        let (Some(a), Some(b)) = (line.iter().position(|p| p.0 > 0.8), line.iter().rposition(|p| p.0 > 0.8)) else { continue };
        (left, right) = (left.min(a), right.max(b));
        // Links und rechts getrennt: Berührt das Motiv eine Seite, zählt die andere
        let side = |r: std::ops::Range<usize>| {
            let (mut c, mut n) = ([0.0; 3], 0.0);
            for p in r.filter_map(|x| line.get(x)).filter(|p| p.0 > 0.8) {
                (0..3).for_each(|i| c[i] += p.1[i]);
                n += 1.0;
            }
            (n > 0.0).then(|| c.map(|v| v / n))
        };
        let (l, r) = (side(a + edge..a + 2 * edge + 1), side((b + 1).saturating_sub(2 * edge)..(b + 1).saturating_sub(edge)));
        ends[y] = l.zip(r);
        *row = match (l, r) {
            (Some(l), Some(r)) if dist(&l, &r) > 0.1 => match &before {
                Some(p) if dist(&r, p) < dist(&l, p) => Some(r),
                _ => Some(l),
            },
            (Some(l), Some(r)) => Some([0, 1, 2].map(|i| (l[i] + r[i]) / 2.0)),
            (l, r) => l.or(r),
        };
        before = row.or(before);
    }
    // Kachel: rundes oder eckiges Feld mit ruhigem Rand
    let calm = |r: &[Option<[f32; 3]>]| {
        let jumps: Vec<f32> = r.windows(2).filter_map(|r| Some(dist(r[0].as_ref()?, r[1].as_ref()?))).collect();
        !jumps.is_empty() && jumps.iter().filter(|d| **d < 0.05).count() * 100 >= jumps.len() * 82
    };
    let shape = tiles && plate(w, h, |x, y| px[y * w + x].0 > 0.5);
    // Verlauf von links nach rechts: Beide Seiten sind fast überall verschieden, jede für sich ruhig
    let both: Vec<_> = ends.iter().flatten().collect();
    let slope = both.iter().filter(|e| dist(&e.0, &e.1) > 0.1).count() * 10 > both.len() * 7 && calm(&ends.iter().map(|e| e.map(|e| e.0)).collect::<Vec<_>>()) && calm(&ends.iter().map(|e| e.map(|e| e.1)).collect::<Vec<_>>());
    let mut tile = shape && (slope || calm(&rows));
    if shape && !tile {
        // Unruhiger Rand, aber eine Farbe überwiegt deutlich: Das ist der Hintergrund
        let mut bins: std::collections::HashMap<[u8; 3], (f32, [f32; 3])> = std::collections::HashMap::new();
        for (a, c) in px.iter().filter(|p| p.0 > 0.8) {
            let e = bins.entry(c.map(|v| (v * 7.0).round() as u8)).or_insert((0.0, [0.0; 3]));
            e.0 += a;
            (0..3).for_each(|i| e.1[i] += c[i] * a);
        }
        if let Some((n, c)) = bins.into_values().max_by(|a, b| a.0.total_cmp(&b.0)) {
            let c = c.map(|v| v / n);
            if px.iter().filter(|p| dist(&p.1, &c) < 0.12).map(|p| p.0).sum::<f32>() > area * 0.35 {
                rows = vec![Some(c); h];
                tile = true;
            }
        }
    }
    // Hintergrund an einer Stelle
    let ground = |i: usize| match ends[i / w] {
        Some((l, r)) if slope => {
            let f = ((i % w) as f32 - left as f32) / (right.saturating_sub(left)).max(1) as f32;
            Some([0, 1, 2].map(|c| l[c] + (r[c] - l[c]) * f.clamp(0.0, 1.0)))
        }
        _ => rows[i / w],
    };
    // Wie kräftig jeder Punkt ist
    let mut t: Vec<f32> = px
        .iter()
        .enumerate()
        .map(|(i, (_, c))| match (tile, &ground(i)) {
            (true, Some(bg)) => dist(c, bg),
            (true, None) => 0.0,
            _ => 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2],
        })
        .collect();
    let mut seen: Vec<f32> = t.iter().zip(&px).filter(|(_, p)| p.0 > 0.5).map(|(v, _)| *v).collect();
    seen.sort_by(f32::total_cmp);
    let at = |q: f32| seen.get(((seen.len().max(1) - 1) as f32 * q) as usize).copied().unwrap_or(0.0);
    let (lo, hi) = if tile { (0.12, at(0.985) * 0.72) } else { (at(0.04), at(0.96)) };
    let flat = hi - lo < if tile { 0.08 } else { 0.14 };
    for v in &mut t {
        *v = if flat { 1.0 } else { ((*v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(if tile { 0.5 } else { 0.8 }) };
    }
    let mut floor = 0.0;
    if !tile {
        // Überwiegend dunkle Symbole würden blass: aufhellen, die Einzelheiten bleiben
        let mean = |t: &[f32]| t.iter().zip(&px).map(|(t, p)| t * p.0).sum::<f32>() / area;
        for _ in 0..4 {
            if mean(&t) < 0.6 {
                t.iter_mut().for_each(|v| *v = v.powf(0.75));
            }
        }
        floor = 0.42 + 0.5 * (0.6 - mean(&t)).clamp(0.0, 0.6);
    }
    if tile && !flat {
        // Zierränder der Kachel gehören nicht zum Motiv
        let rim = (w / 18).max(1);
        let solid = |x: usize, y: usize| px[y * w + x].0 > 0.5;
        for y in 0..h {
            let (Some(a), Some(b)) = ((0..w).find(|&x| solid(x, y)), (0..w).rfind(|&x| solid(x, y))) else { continue };
            (0..w).filter(|&x| x < a + rim || x + rim > b).for_each(|x| t[y * w + x] = 0.0);
        }
        for x in 0..w {
            let (Some(a), Some(b)) = ((0..h).find(|&y| solid(x, y)), (0..h).rfind(|&y| solid(x, y))) else { continue };
            (0..h).filter(|&y| y < a + rim || y + rim > b).for_each(|y| t[y * w + x] = 0.0);
        }
    }
    for (i, o) in out.px.iter_mut().enumerate() {
        *o = ink.with_alpha(px[i].0 * (floor + (1.0 - floor) * t[i])).premul();
    }
    Some((out, tile && !flat))
}

/// Eigenes Paket als Symbolthema für fremde Apps (GTK, Qt, Flatpak): (Pfad, Inhalt) je Datei.
/// `ink` ist die Farbe, `apps` sind (Symbolname, Bild) der installierten Programme.
pub fn theme_files(name: &str, title: &str, ink: Color, apps: &[(String, Image)]) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    let index = format!(
        "[Icon Theme]\nName={title}\nComment=Einfarbige Symbole von VitreOS\nInherits=Adwaita,hicolor\nDirectories=scalable/places,scalable/mimetypes,scalable/devices,scalable/status,scalable/actions,128x128/apps\n\n{}[128x128/apps]\nSize=128\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        [("places", "Places"), ("mimetypes", "MimeTypes"), ("devices", "Devices"), ("status", "Status"), ("actions", "Actions")]
            .map(|(d, c)| format!("[scalable/{d}]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\nContext={c}\n\n"))
            .concat()
    );
    v.push((format!("{name}/index.theme"), index.into_bytes()));
    for (icon, dir, names) in FILES {
        let svg = crate::icons::svg(*icon, ink);
        for n in names.split_whitespace() {
            v.push((format!("{name}/scalable/{dir}/{n}.svg"), svg.clone().into_bytes()));
        }
    }
    let mut had = std::collections::HashSet::new();
    let mut put = |n: &str, img: &Image| {
        if had.insert(n.to_string()) {
            v.push((format!("{name}/128x128/apps/{n}.png"), crate::png::encode_small(img)));
        }
    };
    for (n, img) in apps {
        put(n, &mono(img, ink));
    }
    for (a, _, names) in APPS {
        let mut img = Image::new(128, 128);
        a.paint(&mut img.canvas(), 4, 4, 120);
        let img = mono(&img, ink);
        for n in *names {
            put(n, &img);
        }
    }
    v
}

/// Symbol, Bereich und alle Namen, unter denen Programme danach fragen
const FILES: &[(Icon, &str, &str)] = &[
    (Icon::Folder, "places", "folder inode-directory folder-open folder-new folder-remote folder-publicshare folder-templates folder-recent folder-saved-search network-workgroup folder-drag-accept folder-visiting"),
    (Icon::Home, "places", "user-home folder-home go-home"),
    (Icon::Desktop, "places", "user-desktop folder-desktop"),
    (Icon::Doc, "places", "folder-documents"),
    (Icon::Download, "places", "folder-download folder-downloads"),
    (Icon::Music, "places", "folder-music folder-sound"),
    (Icon::Image, "places", "folder-pictures folder-images"),
    (Icon::Video, "places", "folder-videos folder-video"),
    (Icon::Star, "places", "folder-favorites user-bookmarks starred"),
    (Icon::Cloud, "places", "folder-cloud network-server"),
    (Icon::Trash, "places", "user-trash user-trash-full"),
    (Icon::File, "mimetypes", "text-x-generic application-x-generic unknown application-octet-stream empty text-plain inode-symlink"),
    (Icon::Doc, "mimetypes", "x-office-document x-office-spreadsheet x-office-presentation x-office-drawing application-pdf application-msword text-html text-x-script application-x-executable text-markdown text-csv application-json application-xml text-x-python text-rust application-vnd.oasis.opendocument.text application-vnd.oasis.opendocument.spreadsheet application-vnd.oasis.opendocument.presentation"),
    (Icon::Archive, "mimetypes", "package-x-generic application-x-archive application-zip application-x-tar application-x-compressed-tar application-x-7z-compressed application-x-rar application-vnd.rar application-gzip application-x-cd-image application-x-xz-compressed-tar"),
    (Icon::Image, "mimetypes", "image-x-generic image-png image-jpeg image-svg+xml image-gif image-webp"),
    (Icon::Music, "mimetypes", "audio-x-generic audio-mpeg audio-flac audio-x-wav audio-ogg"),
    (Icon::Video, "mimetypes", "video-x-generic video-mp4 video-x-matroska video-webm"),
    (Icon::Clock, "mimetypes", "x-office-calendar text-calendar"),
    (Icon::Drive, "devices", "drive-harddisk drive-harddisk-solidstate drive-harddisk-system drive-multidisk drive-optical media-optical computer"),
    (Icon::Usb, "devices", "drive-removable-media drive-removable-media-usb media-removable media-flash drive-harddisk-usb"),
    (Icon::Ethernet, "devices", "network-wired"),
    (Icon::Wifi, "devices", "network-wireless"),
    (Icon::Volume, "devices", "audio-card audio-speakers audio-headphones audio-headset"),
    (Icon::Cpu, "devices", "cpu"),
    (Icon::Desktop, "devices", "video-display"),
    (Icon::Bluetooth, "devices", "bluetooth"),
    (Icon::Battery, "status", "battery battery-full battery-good battery-medium battery-low battery-full-charging"),
    (Icon::Volume, "status", "audio-volume-high audio-volume-medium audio-volume-low"),
    (Icon::Mute, "status", "audio-volume-muted"),
    (Icon::Wifi, "status", "network-wireless-signal-excellent network-wireless-signal-good network-wireless-signal-ok network-wireless-connected"),
    (Icon::WifiOff, "status", "network-wireless-offline network-wireless-disconnected network-offline"),
    (Icon::Bluetooth, "status", "bluetooth-active"),
    (Icon::Moon, "status", "weather-clear-night"),
    (Icon::Sun, "status", "weather-clear"),
    (Icon::Lock, "status", "changes-prevent security-high"),
    (Icon::Search, "actions", "edit-find system-search"),
    (Icon::Close, "actions", "window-close edit-clear dialog-close edit-delete-remove"),
    (Icon::Trash, "actions", "edit-delete trash-empty"),
    (Icon::Plus, "actions", "list-add document-new tab-new contact-new"),
    (Icon::Check, "actions", "dialog-ok dialog-ok-apply object-select"),
    (Icon::Back, "actions", "go-previous go-previous-view"),
    (Icon::Chevron, "actions", "go-next go-next-view"),
    (Icon::Up, "actions", "go-up go-top"),
    (Icon::ChevronDown, "actions", "go-down pan-down"),
    (Icon::Restart, "actions", "view-refresh system-reboot system-restart document-revert edit-undo"),
    (Icon::Power, "actions", "system-shutdown"),
    (Icon::Lock, "actions", "system-lock-screen"),
    (Icon::Download, "actions", "document-save document-save-as browser-download"),
    (Icon::Folder, "actions", "document-open document-open-recent"),
    (Icon::Clipboard, "actions", "edit-paste edit-copy"),
    (Icon::Play, "actions", "media-playback-start system-run"),
    (Icon::Pause, "actions", "media-playback-pause"),
    (Icon::Prev, "actions", "media-skip-backward"),
    (Icon::Next, "actions", "media-skip-forward"),
    (Icon::Eject, "actions", "media-eject"),
    (Icon::Apps, "actions", "view-grid view-app-grid"),
    (Icon::Menus, "actions", "open-menu application-menu view-list"),
    (Icon::Send, "actions", "mail-send document-send"),
    (Icon::Star, "actions", "bookmark-new"),
    (Icon::Eye, "actions", "view-reveal view-visible"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Paint;

    fn tile(bg: Color, fg: Color) -> Image {
        let mut i = Image::new(64, 64);
        i.canvas().fill_rrect(Rect::new(2, 2, 60, 60), 14.0, &Paint::Solid(bg), true);
        i.canvas().fill_rect(Rect::new(24, 24, 16, 16), fg);
        i
    }
    fn alpha(i: &Image, x: i32, y: i32) -> u32 {
        i.px[(y * i.w + x) as usize] >> 24
    }

    /// Dunkel auf hell und hell auf dunkel: Das Motiv ist immer kräftig, die Kachel verschwindet
    #[test]
    fn motiv_bleibt_erkennbar() {
        for (bg, fg) in [(Color::rgb(20, 30, 60), Color::WHITE), (Color::WHITE, Color::rgb(200, 30, 30)), (Color::rgb(30, 215, 96), Color::rgb(0, 0, 0))] {
            let m = mono(&tile(bg, fg), Color::WHITE);
            assert!(alpha(&m, 32, 32) > 240 && alpha(&m, 10, 32) == 0, "{} {}", alpha(&m, 32, 32), alpha(&m, 10, 32));
            assert_eq!(alpha(&m, 0, 0), 0);
            assert!(colorful(&m) < 0.01);
        }
        // Einfarbige Fläche: ganz kräftig statt unsichtbar
        let mut flat = Image::new(32, 32);
        flat.canvas().fill_rrect(Rect::new(4, 4, 24, 24), 12.0, &Paint::Solid(Color::rgb(10, 10, 10)), true);
        assert!(alpha(&mono(&flat, Color::WHITE), 16, 16) > 240);
    }

    #[test]
    fn paket_aus_ordner_und_luecken() {
        let d = std::env::temp_dir().join(format!("lucent-paket-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::env::set_var("LUCENT_PAKET", &d);
        let mut s = Settings::default();
        s.set("appearance.scheme", "dark");
        s.set("appearance.icons", "Bunt");
        select(&s);
        assert!(color(Icon::Folder, 32).is_none(), "noch nicht gerechnet");
        std::fs::write(d.join("c-ordner.png"), crate::png::encode(&tile(Color::rgb(255, 0, 0), Color::WHITE))).unwrap();
        std::fs::write(d.join("c-bild.png"), crate::png::encode(&Image::new(32, 32))).unwrap();
        std::fs::write(d.join("c-datei.png"), b"kaputt").unwrap();
        std::fs::write(d.join(STAMP), "Bunt\n").unwrap();
        let g = generation();
        select(&s);
        assert_ne!(g, generation());
        assert!(color(Icon::Folder, 32).is_some() && color(Icon::Folder, 12).is_none());
        // Leere, kaputte und fehlende Bilder: None, dann zeichnet icons.rs das eigene Symbol
        assert!(color(Icon::Image, 32).is_none() && color(Icon::File, 32).is_none() && app(AppIcon::Mail).is_none());
        assert!(restyle(1, || tile(Color::WHITE, Color::WHITE)).is_none());
        s.set("appearance.icons", MONO);
        select(&s);
        assert!(ink() == Some(Color::WHITE) && color(Icon::Folder, 32).is_none());
        assert!(colorful(&restyle(1, || tile(Color::rgb(255, 0, 0), Color::WHITE)).unwrap()) < 0.01);
        s.set("appearance.icons", "");
        select(&s);
        assert!(ink().is_none());
        std::env::remove_var("LUCENT_PAKET");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Jedes Symbol im Thema ist gültig, kein Name kommt doppelt vor
    #[test]
    fn thema_ist_vollstaendig() {
        let f = theme_files(MONO, "VitreOS Mono", Color::WHITE, &[("steam".into(), tile(Color::rgb(20, 30, 60), Color::WHITE))]);
        let mut seen = std::collections::HashSet::new();
        for (p, d) in &f {
            assert!(seen.insert(p.clone()), "doppelt: {p}");
            assert!(!d.is_empty());
        }
        for n in ["index.theme", "scalable/places/folder.svg", "scalable/mimetypes/text-x-generic.svg", "128x128/apps/steam.png", "128x128/apps/utilities-terminal.png"] {
            assert!(seen.contains(&format!("{MONO}/{n}")), "{n} fehlt");
        }
        assert_eq!(APPS.len(), AppIcon::ALL.len() - 1, "jede eigene App braucht Namen (außer Generic)");
    }
}
