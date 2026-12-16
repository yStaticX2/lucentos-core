//! Tastaturbelegungen (evdev-Tastencodes → Zeichen). Eigene Tabellen statt xkbcommon.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Escape,
    Enter,
    Backspace,
    Tab,
    Delete,
    Insert,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    VolumeUp,
    VolumeDown,
    Mute,
    Power,
    Other(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub altgr: bool,
    pub logo: bool,
    pub caps: bool,
}

impl Mods {
    /// Aktualisiert die Modifikatoren; gibt true zurück, wenn `code` eine Modifikatortaste war.
    pub fn update(&mut self, code: u16, down: bool) -> bool {
        match code {
            42 | 54 => self.shift = down,
            29 | 97 => self.ctrl = down,
            56 => self.alt = down,
            100 => self.altgr = down,
            125 | 126 => self.logo = down,
            58 => {
                if down {
                    self.caps = !self.caps;
                }
            }
            _ => return false,
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    De,
    Us,
}

impl Layout {
    pub fn parse(s: &str) -> Layout {
        if s.starts_with("us") {
            Layout::Us
        } else {
            Layout::De
        }
    }
}

/// (normal, Umschalt, AltGr)
fn de(code: u16) -> Option<(char, char, Option<char>)> {
    Some(match code {
        41 => ('^', '°', None),
        2 => ('1', '!', None),
        3 => ('2', '"', Some('²')),
        4 => ('3', '§', Some('³')),
        5 => ('4', '$', None),
        6 => ('5', '%', None),
        7 => ('6', '&', None),
        8 => ('7', '/', Some('{')),
        9 => ('8', '(', Some('[')),
        10 => ('9', ')', Some(']')),
        11 => ('0', '=', Some('}')),
        12 => ('ß', '?', Some('\\')),
        13 => ('´', '`', None),
        16 => ('q', 'Q', Some('@')),
        17 => ('w', 'W', None),
        18 => ('e', 'E', Some('€')),
        19 => ('r', 'R', None),
        20 => ('t', 'T', None),
        21 => ('z', 'Z', None),
        22 => ('u', 'U', None),
        23 => ('i', 'I', None),
        24 => ('o', 'O', None),
        25 => ('p', 'P', None),
        26 => ('ü', 'Ü', None),
        27 => ('+', '*', Some('~')),
        30 => ('a', 'A', None),
        31 => ('s', 'S', None),
        32 => ('d', 'D', None),
        33 => ('f', 'F', None),
        34 => ('g', 'G', None),
        35 => ('h', 'H', None),
        36 => ('j', 'J', None),
        37 => ('k', 'K', None),
        38 => ('l', 'L', None),
        39 => ('ö', 'Ö', None),
        40 => ('ä', 'Ä', None),
        43 => ('#', '\'', None),
        86 => ('<', '>', Some('|')),
        44 => ('y', 'Y', None),
        45 => ('x', 'X', None),
        46 => ('c', 'C', None),
        47 => ('v', 'V', None),
        48 => ('b', 'B', None),
        49 => ('n', 'N', None),
        50 => ('m', 'M', Some('µ')),
        51 => (',', ';', None),
        52 => ('.', ':', None),
        53 => ('-', '_', None),
        57 => (' ', ' ', None),
        _ => return None,
    })
}

fn us(code: u16) -> Option<(char, char, Option<char>)> {
    Some(match code {
        41 => ('`', '~', None),
        2 => ('1', '!', None),
        3 => ('2', '@', None),
        4 => ('3', '#', None),
        5 => ('4', '$', None),
        6 => ('5', '%', None),
        7 => ('6', '^', None),
        8 => ('7', '&', None),
        9 => ('8', '*', None),
        10 => ('9', '(', None),
        11 => ('0', ')', None),
        12 => ('-', '_', None),
        13 => ('=', '+', None),
        16 => ('q', 'Q', None),
        17 => ('w', 'W', None),
        18 => ('e', 'E', None),
        19 => ('r', 'R', None),
        20 => ('t', 'T', None),
        21 => ('y', 'Y', None),
        22 => ('u', 'U', None),
        23 => ('i', 'I', None),
        24 => ('o', 'O', None),
        25 => ('p', 'P', None),
        26 => ('[', '{', None),
        27 => (']', '}', None),
        30 => ('a', 'A', None),
        31 => ('s', 'S', None),
        32 => ('d', 'D', None),
        33 => ('f', 'F', None),
        34 => ('g', 'G', None),
        35 => ('h', 'H', None),
        36 => ('j', 'J', None),
        37 => ('k', 'K', None),
        38 => ('l', 'L', None),
        39 => (';', ':', None),
        40 => ('\'', '"', None),
        43 => ('\\', '|', None),
        86 => ('\\', '|', None),
        44 => ('z', 'Z', None),
        45 => ('x', 'X', None),
        46 => ('c', 'C', None),
        47 => ('v', 'V', None),
        48 => ('b', 'B', None),
        49 => ('n', 'N', None),
        50 => ('m', 'M', None),
        51 => (',', '<', None),
        52 => ('.', '>', None),
        53 => ('/', '?', None),
        57 => (' ', ' ', None),
        _ => return None,
    })
}

/// Belegung einer Taste: (normal, Umschalt, AltGr) – für die xkb-Tabelle des Compositors.
pub fn layout_entry(layout: Layout, code: u16) -> Option<(char, char, Option<char>)> {
    match layout {
        Layout::De => de(code),
        Layout::Us => us(code),
    }
}

fn keypad(code: u16) -> Option<char> {
    Some(match code {
        71 => '7',
        72 => '8',
        73 => '9',
        74 => '-',
        75 => '4',
        76 => '5',
        77 => '6',
        78 => '+',
        79 => '1',
        80 => '2',
        81 => '3',
        82 => '0',
        83 => ',',
        55 => '*',
        98 => '/',
        _ => return None,
    })
}

/// evdev-Tastencode in eine Taste übersetzen.
pub fn translate(layout: Layout, code: u16, mods: &Mods) -> Key {
    let named = match code {
        1 => Some(Key::Escape),
        14 => Some(Key::Backspace),
        15 => Some(Key::Tab),
        28 | 96 => Some(Key::Enter),
        102 => Some(Key::Home),
        103 => Some(Key::Up),
        104 => Some(Key::PageUp),
        105 => Some(Key::Left),
        106 => Some(Key::Right),
        107 => Some(Key::End),
        108 => Some(Key::Down),
        109 => Some(Key::PageDown),
        110 => Some(Key::Insert),
        111 => Some(Key::Delete),
        113 => Some(Key::Mute),
        114 => Some(Key::VolumeDown),
        115 => Some(Key::VolumeUp),
        116 => Some(Key::Power),
        59..=68 => Some(Key::F((code - 58) as u8)),
        87 => Some(Key::F(11)),
        88 => Some(Key::F(12)),
        _ => None,
    };
    if let Some(k) = named {
        return k;
    }
    if let Some(c) = keypad(code) {
        return Key::Char(c);
    }
    let entry = match layout {
        Layout::De => de(code),
        Layout::Us => us(code),
    };
    match entry {
        Some((n, s, ag)) => {
            if mods.altgr || (mods.ctrl && mods.alt) {
                if let Some(c) = ag {
                    return Key::Char(c);
                }
            }
            let shifted = mods.shift ^ (mods.caps && n.is_alphabetic());
            Key::Char(if shifted { s } else { n })
        }
        None => Key::Other(code),
    }
}
