//! Einstellungen: einfache Textdatei `~/.config/lucent/settings.conf`.
//!
//! ```text
//! glass.mode = liquid
//! appearance.accent = #0A84FF
//! ```
//!
//! Bewusst kein JSON: Das Format ist mit wenigen Zeilen zu lesen und zu schreiben,
//! und man kann es von Hand bearbeiten.

use std::collections::BTreeMap;

pub const DEFAULTS: &[(&str, &str)] = &[
    ("appearance.scheme", "dark"),
    ("appearance.accent", "#0A84FF"),
    ("appearance.wallpaper", "aurora"),
    // Lebendige Hintergründe: Katze und Kaminfeuer bewegen sich
    ("wallpaper.motion", "true"),
    ("display.scale", "auto"),
    ("display.mode", "auto"),
    ("display.mode_prev", ""),
    ("display.confirm", "0"),
    ("cursor.size", "1"),
    ("cursor.style", "hell"),
    ("glass.mode", "liquid"),
    ("glass.tint", "#5E5CE6"),
    ("glass.intensity", "60"),
    ("glass.blur", "30"),
    ("glass.windows", "true"),
    // menu = Menüleiste oben und Dock unten, classic = eine Leiste für alles
    ("bar.design", "menu"),
    ("bar.position", "top"),
    ("bar.height", "38"),
    ("bar.margin", "8"),
    ("bar.autohide", "false"),
    ("bar.clock_date", "true"),
    ("bar.seconds", "false"),
    // Module der Leiste von links nach rechts (sep = Trennstrich)
    ("bar.layout", "logo,workspaces,sep,apps,sep,media,tray,clipboard,control,sep,clock"),
    // Dasselbe für die Menüleiste oben. „space:24“ = Abstandhalter in Pixeln, „flex“ = füllt den freien Platz
    ("bar.menu_layout", "logo,menus,flex,media,tray,clipboard,control,battery,clock"),
    // Das Modul „Wiedergabe“ ist in älteren Anordnungen einmal ergänzt worden
    ("bar.media", "1"),
    ("bar.style", "island"),
    // Player mit Equalizer unten links, wenn etwas läuft
    ("media.desktop", "true"),
    ("register.view", "kacheln"),
    // Spiele zeigen ihre Bilder direkt aus dem Grafikspeicher (dmabuf); wirkt nach einem Neustart
    ("graphics.dmabuf", "true"),
    ("windows.tiling", "false"),
    ("session.login", "true"),
    // Angeheftete Apps (IDs, Reihenfolge); leer = Vorgaben der Apps, „-“ = keine
    ("bar.pinned", ""),
    ("bar.running", "true"),
    ("windows.layout", "float"),
    ("windows.radius", "14"),
    ("windows.gaps_in", "6"),
    ("windows.gaps_out", "12"),
    ("windows.shadows", "true"),
    ("anim.enabled", "true"),
    ("anim.speed", "1.0"),
    // Mac-Fassung (ARM64): Mac-Belegung und ⌘-Kürzel von Anfang an
    ("input.keyboard", if cfg!(target_arch = "aarch64") { "de-mac" } else { "de" }),
    ("input.mac", if cfg!(target_arch = "aarch64") { "true" } else { "false" }),
    ("input.home_shot", "true"),
    ("input.pointer_speed", "0"),
    ("input.natural_scroll", "false"),
    ("input.left_handed", "false"),
    ("input.accel", "true"),
    ("input.scroll_speed", "1"),
    ("input.repeat_delay", "300"),
    ("input.repeat_rate", "30"),
    ("power.dim_after", "5"),
    ("power.screen_off_after", "10"),
    // 0 = nie von selbst
    ("power.sleep_after", "0"),
    ("notifications.dnd", "false"),
    // Bildschirmaufnahme mit Mikrofon
    ("record.mic", "false"),
    // arch = bash aus dem Arch-Container (alle Arch-Befehle), fish = fish von dort, eigene = lsh
    ("term.program", "arch"),
    // Terminal: Schriftgröße (px), Innenabstand (px), Farben und Deckkraft des Hintergrunds
    ("term.font_size", "14"),
    ("term.padding", "10"),
    ("term.background", "#1C1C1E"),
    ("term.foreground", "#F5F5F7"),
    ("term.accent", "#0A84FF"),
    ("term.opacity", "0.28"),
    // Apps, die nach dem Anmelden starten (IDs, mit Komma getrennt)
    ("session.autostart", ""),
    ("games.fullscreen", "true"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    values: BTreeMap<String, String>,
}

impl Settings {
    pub fn path() -> String {
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}/.config", std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into())));
        format!("{base}/lucent/settings.conf")
    }

    pub fn defaults() -> Settings {
        Settings { values: DEFAULTS.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    pub fn load() -> Settings {
        Settings::load_from(&Settings::path())
    }

    pub fn load_from(path: &str) -> Settings {
        let mut s = Settings::defaults();
        if let Ok(text) = std::fs::read_to_string(path) {
            s.merge_text(&text);
            if !text.contains("bar.media") {
                s.add_media_module();
            }
        }
        s
    }

    /// Eigene Anordnung von früher: das neue Modul einmal vor die Statussymbole setzen
    fn add_media_module(&mut self) {
        for key in ["bar.layout", "bar.menu_layout"] {
            let mut v: Vec<String> = self.get(key).split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect();
            if v.is_empty() || v.iter().any(|m| m == "media") {
                continue;
            }
            let at = v.iter().position(|m| matches!(m.as_str(), "tray" | "clipboard" | "control" | "wifi" | "battery" | "clock")).unwrap_or(v.len());
            v.insert(at, "media".into());
            self.set(key, &v.join(","));
        }
    }

    pub fn merge_text(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                self.values.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Settings::path();
        if let Some(dir) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = String::from("# VitreOS Einstellungen – wird von „Einstellungen“ geschrieben, darf aber von Hand bearbeitet werden.\n");
        for (k, v) in &self.values {
            out.push_str(&format!("{k} = {v}\n"));
        }
        // Erst in eine Hilfsdatei schreiben und dann umbenennen: Die Shell liest nie eine halbe Datei.
        let tmp = format!("{path}.tmp");
        std::fs::write(&tmp, out)?;
        std::fs::rename(tmp, path)
    }

    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn set(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_string(), value.to_string());
    }
    pub fn bool(&self, key: &str) -> bool {
        matches!(self.get(key), "true" | "1" | "yes" | "an")
    }
    pub fn num(&self, key: &str, default: f32) -> f32 {
        self.get(key).parse().unwrap_or(default)
    }
}
/// Teile der Menüleiste oben in der eingestellten Reihenfolge
pub fn menu_modules(s: &Settings) -> Vec<String> {
    s.get("bar.menu_layout").split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty() && m != "-").collect()
}

/// „space:24“ → 24 (nur vernünftige Breiten)
pub fn spacer(m: &str) -> Option<i32> {
    let (name, w) = m.split_once(':').unwrap_or((m, "16"));
    (name == "space").then(|| w.parse().unwrap_or(16).clamp(4, 600))
}

/// Module der Leiste in der eingestellten Reihenfolge. Frühere Symbole für WLAN und Lautstärke
/// werden einmal zum Kontrollzentrum.
pub fn bar_modules(s: &Settings) -> Vec<String> {
    let all: Vec<&str> = s.get("bar.layout").split(',').map(|m| m.trim()).filter(|m| !m.is_empty()).collect();
    let mut out: Vec<String> = Vec::new();
    for m in &all {
        if matches!(*m, "wifi" | "volume") {
            for new in ["clipboard", "control"] {
                if !all.contains(&new) && !out.iter().any(|o| o == new) {
                    out.push(new.into());
                }
            }
        } else {
            out.push(m.to_string());
        }
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altes_layout_bekommt_wiedergabe_einmal() {
        let p = std::env::temp_dir().join(format!("lucent-einst-{}", std::process::id()));
        let load = |t: &str| {
            std::fs::write(&p, t).unwrap();
            Settings::load_from(&p.to_string_lossy())
        };
        let s = load("bar.menu_layout = logo,menus,flex,space:24,control,clock\n");
        assert_eq!(s.get("bar.menu_layout"), "logo,menus,flex,space:24,media,control,clock");
        // Danach entscheidet der Benutzer
        let s = load("bar.media = 1\nbar.menu_layout = logo,flex,clock\n");
        assert_eq!(s.get("bar.menu_layout"), "logo,flex,clock");
        let _ = std::fs::remove_file(p);
    }
}
