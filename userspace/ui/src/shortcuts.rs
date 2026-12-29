//! Tastenkürzel des Systems: eine Liste für Oberfläche und Einstellungen.
//!
//! Gespeichert wird nur, was geändert wurde: `keys.close = alt+q`. Mehrere Kombinationen trennt
//! ein Leerzeichen, `-` heißt abgeschaltet, leer heißt Standard.

use crate::keymap::Key;
use crate::settings::Settings;

pub struct Shortcut {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    /// Standard mit normaler Belegung und mit „Tastenkürzel wie am Mac“
    pc: &'static str,
    mac: &'static str,
}

const fn s(group: &'static str, id: &'static str, title: &'static str, pc: &'static str, mac: &'static str) -> Shortcut {
    Shortcut { id, group, title, pc, mac }
}

pub const GROUPS: [&str; 3] = ["Fenster", "System", "Arbeitsflächen"];

pub const LIST: [Shortcut; 36] = [
    s("Fenster", "close", "Fenster schließen", "alt+q", "super+q alt+q"),
    s("Fenster", "desktop", "Desktop zeigen, Fenster zur Seite", "alt+d", "alt+d"),
    s("Fenster", "switch", "Fenster wechseln", "alt+tab", "super+tab alt+tab"),
    s("Fenster", "overview", "Alle Fenster zeigen", "super+tab", "ctrl+up"),
    s("Fenster", "full", "Vollbild", "super+f", "super+ctrl+f"),
    s("Fenster", "max", "Maximieren", "super+up", "-"),
    s("Fenster", "left", "Linke Hälfte", "super+left", "-"),
    s("Fenster", "right", "Rechte Hälfte", "super+right", "-"),
    s("Fenster", "down", "Loslassen oder in die Leiste", "super+down", "super+m"),
    s("Fenster", "tiling", "Automatisch anordnen an und aus", "super+t", "super+ctrl+t"),
    s("System", "search", "Suche", "alt+r", "super+space"),
    s("System", "monitor", "Aufgabenmanager", "super+escape", "super+escape"),
    s("System", "menu", "Systemmenü", "super+shift+escape", "super+shift+escape"),
    s("System", "control", "Kontrollzentrum", "super+a", "-"),
    s("System", "center", "Mitteilungen", "super+n", "-"),
    s("System", "clipboard", "Verlauf der Zwischenablage", "super+v", "super+shift+v"),
    s("System", "terminal", "Terminal", "super+enter", "-"),
    s("System", "settings", "Einstellungen", "super+,", "super+,"),
    s("System", "lock", "Sperren", "super+l", "super+ctrl+q"),
    s("System", "shot", "Bildschirmfoto", "print", "print"),
    s("System", "record", "Bildschirmaufnahme starten und beenden", "super+shift+r", "super+shift+5"),
    s("Arbeitsflächen", "ws1", "Arbeitsfläche 1", "alt+1 super+1", "ctrl+1"),
    s("Arbeitsflächen", "ws2", "Arbeitsfläche 2", "alt+2 super+2", "ctrl+2"),
    s("Arbeitsflächen", "ws3", "Arbeitsfläche 3", "alt+3 super+3", "ctrl+3"),
    s("Arbeitsflächen", "ws4", "Arbeitsfläche 4", "alt+4 super+4", "ctrl+4"),
    s("Arbeitsflächen", "ws5", "Arbeitsfläche 5", "alt+5 super+5", "ctrl+5"),
    s("Arbeitsflächen", "ws-", "Vorherige Arbeitsfläche", "-", "ctrl+left"),
    s("Arbeitsflächen", "ws+", "Nächste Arbeitsfläche", "-", "ctrl+right"),
    s("Arbeitsflächen", "to1", "Fenster auf Fläche 1 schieben", "alt+shift+1 super+shift+1", "-"),
    s("Arbeitsflächen", "to2", "Fenster auf Fläche 2 schieben", "alt+shift+2 super+shift+2", "-"),
    s("Arbeitsflächen", "to3", "Fenster auf Fläche 3 schieben", "alt+shift+3 super+shift+3", "-"),
    s("Arbeitsflächen", "to4", "Fenster auf Fläche 4 schieben", "alt+shift+4 super+shift+4", "-"),
    s("Arbeitsflächen", "to5", "Fenster auf Fläche 5 schieben", "alt+shift+5 super+shift+5", "-"),
    s("Arbeitsflächen", "to-", "Fenster eine Fläche zurück", "-", "-"),
    s("Arbeitsflächen", "to+", "Fenster eine Fläche weiter", "-", "-"),
    s("System", "files", "Dateien", "-", "-"),
];

/// Eine Kombination; `key` ist die Taste ohne Umschalt
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combo {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

const PRINT: Key = Key::Other(99);

/// Tasten mit Namen: (Datei, Anzeige)
const NAMES: [(Key, &str, &str); 17] = [
    (Key::Escape, "escape", "Escape"),
    (Key::Enter, "enter", "Eingabe"),
    (Key::Backspace, "backspace", "Rücktaste"),
    (Key::Tab, "tab", "Tab"),
    (Key::Delete, "delete", "Entf"),
    (Key::Insert, "insert", "Einfg"),
    (Key::Left, "left", "←"),
    (Key::Right, "right", "→"),
    (Key::Up, "up", "↑"),
    (Key::Down, "down", "↓"),
    (Key::Home, "home", "Pos1"),
    (Key::End, "end", "Ende"),
    (Key::PageUp, "pageup", "Bild ↑"),
    (Key::PageDown, "pagedown", "Bild ↓"),
    (PRINT, "print", "Druck"),
    (Key::Char(' '), "space", "Leertaste"),
    (Key::Char('+'), "plus", "Plus"),
];

impl Combo {
    pub fn parse(t: &str) -> Option<Combo> {
        let mut c = Combo { logo: false, ctrl: false, alt: false, shift: false, key: Key::Other(0) };
        let (mods, key) = t.rsplit_once('+').unwrap_or(("", t));
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            *match m {
                "super" => &mut c.logo,
                "ctrl" => &mut c.ctrl,
                "alt" => &mut c.alt,
                "shift" => &mut c.shift,
                _ => return None,
            } = true;
        }
        let mut one = key.chars();
        c.key = match NAMES.iter().find(|n| n.1 == key) {
            Some(n) => n.0,
            None => match (one.next()?, one.as_str()) {
                (x, "") => Key::Char(x),
                ('f', n) => Key::F(n.parse().ok().filter(|n| (1..=12).contains(n))?),
                ('#', n) => Key::Other(n.parse().ok()?),
                _ => return None,
            },
        };
        Some(c)
    }

    pub fn text(&self) -> String {
        let mut t = String::new();
        for (on, n) in [(self.logo, "super+"), (self.ctrl, "ctrl+"), (self.alt, "alt+"), (self.shift, "shift+")] {
            t.push_str(if on { n } else { "" });
        }
        t + &match (NAMES.iter().find(|n| n.0 == self.key), self.key) {
            (Some(n), _) => n.1.to_string(),
            (_, Key::Char(c)) => c.to_string(),
            (_, Key::F(n)) => format!("f{n}"),
            (_, Key::Other(n)) => format!("#{n}"),
            _ => return "-".into(),
        }
    }

    pub fn label(&self, mac: bool) -> String {
        let key = match (NAMES.iter().find(|n| n.0 == self.key), self.key) {
            (Some(n), _) => n.2.to_string(),
            (_, Key::Char(c)) => c.to_uppercase().collect(),
            (_, Key::F(n)) => format!("F{n}"),
            (_, Key::Other(n)) => format!("Taste {n}"),
            _ => String::new(),
        };
        let mods = if mac { [(self.ctrl, "⌃"), (self.alt, "⌥"), (self.shift, "⇧"), (self.logo, "⌘")] } else { [(self.logo, "Super+"), (self.ctrl, "Strg+"), (self.alt, "Alt+"), (self.shift, "Umschalt+")] };
        mods.iter().filter(|m| m.0).map(|m| m.1).collect::<String>() + &key
    }

    /// Taugt als Kürzel? Einzelne Buchstaben würden das Tippen verhindern
    pub fn usable(&self) -> bool {
        match self.key {
            PRINT | Key::F(_) => true,
            // Lautstärke und Ein/Aus haben feste Aufgaben, Taste 0 gibt es nicht
            Key::VolumeUp | Key::VolumeDown | Key::Mute | Key::Power | Key::Other(0) => false,
            _ => self.logo || self.alt || self.ctrl,
        }
    }
}

fn mac(set: &Settings) -> bool {
    set.bool("input.mac")
}

fn read(t: &str) -> Vec<Combo> {
    t.split_whitespace().filter_map(Combo::parse).filter(Combo::usable).collect()
}

fn standard(id: &str, mac: bool) -> &'static str {
    LIST.iter().find(|s| s.id == id).map_or("-", |s| if mac { s.mac } else { s.pc })
}

/// Gültige Kombinationen für ein Kürzel
pub fn of(set: &Settings, id: &str) -> Vec<Combo> {
    match set.get(&format!("keys.{id}")) {
        "" => read(standard(id, mac(set))),
        t => read(t),
    }
}

pub fn find(set: &Settings, c: &Combo) -> Option<&'static str> {
    LIST.iter().find(|s| of(set, s.id).contains(c)).map(|s| s.id)
}

/// „Alt+Q“, „Alt+1 oder Super+1“, leer = nicht belegt
pub fn label(set: &Settings, id: &str) -> String {
    of(set, id).iter().map(|c| c.label(mac(set))).collect::<Vec<_>>().join(" oder ")
}

/// Kürzel für Menüs: nur die erste Kombination
pub fn hint(set: &Settings, id: &str) -> String {
    of(set, id).first().map(|c| c.label(mac(set))).unwrap_or_default()
}

fn put(set: &mut Settings, id: &str, combos: &[Combo]) {
    let t = combos.iter().map(Combo::text).collect::<Vec<_>>().join(" ");
    let v = if combos == read(standard(id, mac(set))) { "" } else if t.is_empty() { "-" } else { &t };
    set.set(&format!("keys.{id}"), v);
}

/// Kombination vergeben; wer sie bisher hatte, verliert sie. None = Kürzel abschalten
pub fn assign(set: &mut Settings, id: &str, c: Option<Combo>) {
    let Some(c) = c else { return put(set, id, &[]) };
    for s in LIST.iter().filter(|s| s.id != id) {
        let mut v = of(set, s.id);
        if v.contains(&c) {
            v.retain(|x| *x != c);
            put(set, s.id, &v);
        }
    }
    put(set, id, &[c]);
}

/// Zurück zum Standard (`None` = alle). Was inzwischen anderswo liegt, wird dort gelöst
pub fn reset(set: &mut Settings, id: Option<&str>) {
    let Some(id) = id else {
        return LIST.iter().for_each(|s| set.set(&format!("keys.{}", s.id), ""));
    };
    let own = read(standard(id, mac(set)));
    for s in LIST.iter().filter(|s| s.id != id) {
        let mut v = of(set, s.id);
        if v.iter().any(|c| own.contains(c)) {
            v.retain(|c| !own.contains(c));
            put(set, s.id, &v);
        }
    }
    put(set, id, &own);
}

/// Ergebnis einer Taste, während ein neues Kürzel aufgenommen wird
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taken {
    /// Escape: doch nicht
    Cancel,
    /// Allein nicht brauchbar, weiter warten
    Wait,
    Done,
}

/// Rücktaste schaltet das Kürzel ab, Entf stellt den Standard her, sonst gilt die Kombination
pub fn record(set: &mut Settings, id: &str, c: Combo) -> Taken {
    let bare = !(c.logo || c.ctrl || c.alt || c.shift);
    match c.key {
        Key::Escape if bare => return Taken::Cancel,
        Key::Backspace if bare => assign(set, id, None),
        Key::Delete if bare => reset(set, Some(id)),
        _ if c.usable() => assign(set, id, Some(c)),
        _ => return Taken::Wait,
    }
    Taken::Done
}

/// Ist dieses Kürzel anders als im Standard?
pub fn is_changed(set: &Settings, id: &str) -> bool {
    !set.get(&format!("keys.{id}")).is_empty()
}

/// Ist etwas anders als im Standard?
pub fn changed(set: &Settings) -> bool {
    LIST.iter().any(|s| is_changed(set, s.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_ist_eindeutig_und_lesbar() {
        for m in ["false", "true"] {
            let mut set = Settings::defaults();
            set.set("input.mac", m);
            let mut seen: Vec<Combo> = Vec::new();
            for s in &LIST {
                let raw = standard(s.id, m == "true");
                let v = of(&set, s.id);
                assert_eq!(v.len(), if raw == "-" { 0 } else { raw.split(' ').count() }, "{}", s.id);
                for c in v {
                    assert!(!seen.contains(&c), "{} doppelt: {}", s.id, c.text());
                    assert_eq!(Combo::parse(&c.text()), Some(c));
                    assert!(!c.label(false).is_empty());
                    seen.push(c);
                }
                assert!(GROUPS.contains(&s.group));
            }
        }
    }

    #[test]
    fn belegen_und_zuruecksetzen() {
        let mut set = Settings::defaults();
        set.set("input.mac", "false");
        assert_eq!(label(&set, "close"), "Alt+Q");
        assert_eq!(label(&set, "ws1"), "Alt+1 oder Super+1");
        // Schließen auf Alt+D: „Desktop zeigen“ gibt es ab
        let c = Combo::parse("alt+d").unwrap();
        assign(&mut set, "close", Some(c));
        assert_eq!((find(&set, &c), label(&set, "desktop").as_str(), set.get("keys.desktop")), (Some("close"), "", "-"));
        // Standard zurück holt es wieder
        reset(&mut set, Some("desktop"));
        assert_eq!((find(&set, &c), set.get("keys.close")), (Some("desktop"), "-"));
        reset(&mut set, None);
        assert!(!changed(&set) && label(&set, "close") == "Alt+Q");
        assign(&mut set, "close", None);
        assert!(of(&set, "close").is_empty() && changed(&set));
        // Nur die zweite Kombination von „Arbeitsfläche 1“ geht verloren
        assign(&mut set, "files", Combo::parse("super+1"));
        assert_eq!(label(&set, "ws1"), "Alt+1");
        for t in ["a", "shift+a", "foo+a", "", "f13", "super+"] {
            assert!(Combo::parse(t).is_none_or(|c| !c.usable()), "{t}");
        }
        assert_eq!(Combo::parse("super+plus").unwrap().label(false), "Super+Plus");
    }
}
