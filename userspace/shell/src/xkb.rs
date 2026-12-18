//! Tastaturbelegung im xkb-Textformat für fremde Wayland-Apps (GTK, Qt, foot …).
//!
//! Die Apps übersetzen Tastencodes selbst mit libxkbcommon; der Compositor schickt ihnen
//! dazu eine vollständige Belegung, erzeugt aus denselben Tabellen wie lucent-ui.

use lucent_ui::keymap::{layout_entry, level4, Layout};
use std::fmt::Write;

/// Modifikator-Masken (Reihenfolge der echten xkb-Modifikatoren)
pub const SHIFT: u32 = 1;
pub const LOCK: u32 = 2;
pub const CONTROL: u32 = 4;
pub const MOD1: u32 = 8; // Alt
pub const MOD4: u32 = 64; // Super
pub const MOD5: u32 = 128; // AltGr (LevelThree)

fn keysym(c: char) -> String {
    let named = match c {
        ' ' => "space",
        '!' => "exclam",
        '"' => "quotedbl",
        '#' => "numbersign",
        '$' => "dollar",
        '%' => "percent",
        '&' => "ampersand",
        '\'' => "apostrophe",
        '(' => "parenleft",
        ')' => "parenright",
        '*' => "asterisk",
        '+' => "plus",
        ',' => "comma",
        '-' => "minus",
        '.' => "period",
        '/' => "slash",
        ':' => "colon",
        ';' => "semicolon",
        '<' => "less",
        '=' => "equal",
        '>' => "greater",
        '?' => "question",
        '@' => "at",
        '[' => "bracketleft",
        '\\' => "backslash",
        ']' => "bracketright",
        '^' => "asciicircum",
        '_' => "underscore",
        '`' => "grave",
        '{' => "braceleft",
        '|' => "bar",
        '}' => "braceright",
        '~' => "asciitilde",
        '°' => "degree",
        '§' => "section",
        '²' => "twosuperior",
        '³' => "threesuperior",
        'ß' => "ssharp",
        '´' => "acute",
        'µ' => "mu",
        'ä' => "adiaeresis",
        'Ä' => "Adiaeresis",
        'ö' => "odiaeresis",
        'Ö' => "Odiaeresis",
        'ü' => "udiaeresis",
        'Ü' => "Udiaeresis",
        '€' => "EuroSign",
        _ => "",
    };
    if !named.is_empty() {
        named.to_string()
    } else if c.is_ascii_alphanumeric() {
        c.to_string()
    } else {
        format!("U{:04X}", c as u32)
    }
}

/// Feste Tasten: (evdev-Code, Typ, Symbole)
fn fixed(layout: Layout) -> Vec<(u16, &'static str, String)> {
    let mut v: Vec<(u16, &'static str, String)> = vec![
        (1, "ONE_LEVEL", "Escape".into()),
        (14, "ONE_LEVEL", "BackSpace".into()),
        (15, "TWO_LEVEL", "Tab, ISO_Left_Tab".into()),
        (28, "ONE_LEVEL", "Return".into()),
        (29, "ONE_LEVEL", "Control_L".into()),
        (42, "ONE_LEVEL", "Shift_L".into()),
        (54, "ONE_LEVEL", "Shift_R".into()),
        (56, "ONE_LEVEL", "Alt_L".into()),
        (58, "ONE_LEVEL", "Caps_Lock".into()),
        (69, "ONE_LEVEL", "Num_Lock".into()),
        (70, "ONE_LEVEL", "Scroll_Lock".into()),
        (87, "ONE_LEVEL", "F11".into()),
        (88, "ONE_LEVEL", "F12".into()),
        (96, "ONE_LEVEL", "KP_Enter".into()),
        (97, "ONE_LEVEL", "Control_R".into()),
        (98, "ONE_LEVEL", "KP_Divide".into()),
        (99, "ONE_LEVEL", "Print".into()),
        (102, "ONE_LEVEL", "Home".into()),
        (103, "ONE_LEVEL", "Up".into()),
        (104, "ONE_LEVEL", "Prior".into()),
        (105, "ONE_LEVEL", "Left".into()),
        (106, "ONE_LEVEL", "Right".into()),
        (107, "ONE_LEVEL", "End".into()),
        (108, "ONE_LEVEL", "Down".into()),
        (109, "ONE_LEVEL", "Next".into()),
        (110, "ONE_LEVEL", "Insert".into()),
        (111, "ONE_LEVEL", "Delete".into()),
        (113, "ONE_LEVEL", "XF86AudioMute".into()),
        (114, "ONE_LEVEL", "XF86AudioLowerVolume".into()),
        (115, "ONE_LEVEL", "XF86AudioRaiseVolume".into()),
        (116, "ONE_LEVEL", "XF86PowerOff".into()),
        (119, "ONE_LEVEL", "Pause".into()),
        (125, "ONE_LEVEL", "Super_L".into()),
        (126, "ONE_LEVEL", "Super_R".into()),
        (127, "ONE_LEVEL", "Menu".into()),
        (55, "ONE_LEVEL", "KP_Multiply".into()),
        (74, "ONE_LEVEL", "KP_Subtract".into()),
        (78, "ONE_LEVEL", "KP_Add".into()),
        (71, "ONE_LEVEL", "KP_7".into()),
        (72, "ONE_LEVEL", "KP_8".into()),
        (73, "ONE_LEVEL", "KP_9".into()),
        (75, "ONE_LEVEL", "KP_4".into()),
        (76, "ONE_LEVEL", "KP_5".into()),
        (77, "ONE_LEVEL", "KP_6".into()),
        (79, "ONE_LEVEL", "KP_1".into()),
        (80, "ONE_LEVEL", "KP_2".into()),
        (81, "ONE_LEVEL", "KP_3".into()),
        (82, "ONE_LEVEL", "KP_0".into()),
        (83, "ONE_LEVEL", if layout.has_level3() { "KP_Separator".into() } else { "KP_Decimal".into() }),
    ];
    v.push((100, "ONE_LEVEL", if layout.has_level3() { "ISO_Level3_Shift".into() } else { "Alt_R".into() }));
    for i in 0..10u16 {
        v.push((59 + i, "ONE_LEVEL", format!("F{}", i + 1)));
    }
    v
}

/// Vollständige Belegung als Text (ohne abschließendes Nullbyte).
pub fn keymap(layout: Layout) -> String {
    let mut codes: Vec<u16> = (1..=127).collect();
    codes.retain(|&c| layout_entry(layout, c).is_some() || fixed(layout).iter().any(|f| f.0 == c));

    let mut s = String::from("xkb_keymap {\nxkb_keycodes \"lucent\" {\n  minimum = 8;\n  maximum = 255;\n");
    for c in &codes {
        let _ = writeln!(s, "  <K{c}> = {};", c + 8);
    }
    s.push_str("  indicator 1 = \"Caps Lock\";\n  indicator 2 = \"Num Lock\";\n};\n");

    s.push_str(
        r#"xkb_types "lucent" {
  virtual_modifiers NumLock,Alt,LevelThree,Super;
  type "ONE_LEVEL" { modifiers = none; level_name[Level1] = "Any"; };
  type "TWO_LEVEL" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
  type "ALPHABETIC" { modifiers = Shift+Lock; map[Shift] = Level2; map[Lock] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Caps"; };
  type "FOUR_LEVEL" {
    modifiers = Shift+LevelThree;
    map[Shift] = Level2; map[LevelThree] = Level3; map[Shift+LevelThree] = Level4;
    level_name[Level1] = "Base"; level_name[Level2] = "Shift"; level_name[Level3] = "Alt Base"; level_name[Level4] = "Shift Alt";
  };
  type "FOUR_LEVEL_ALPHABETIC" {
    modifiers = Shift+Lock+LevelThree;
    map[Shift] = Level2; map[Lock] = Level2; map[LevelThree] = Level3;
    map[Shift+LevelThree] = Level4; map[Lock+LevelThree] = Level4;
    level_name[Level1] = "Base"; level_name[Level2] = "Shift"; level_name[Level3] = "Alt Base"; level_name[Level4] = "Shift Alt";
  };
};
xkb_compatibility "lucent" {
  virtual_modifiers NumLock,Alt,LevelThree,Super;
  interpret Shift_L { action = SetMods(modifiers=Shift); };
  interpret Shift_R { action = SetMods(modifiers=Shift); };
  interpret Control_L { action = SetMods(modifiers=Control); };
  interpret Control_R { action = SetMods(modifiers=Control); };
  interpret Caps_Lock { action = LockMods(modifiers=Lock); };
  interpret Alt_L { useModMapMods = level1; virtualModifier = Alt; action = SetMods(modifiers=modMapMods); };
  interpret Alt_R { useModMapMods = level1; virtualModifier = Alt; action = SetMods(modifiers=modMapMods); };
  interpret Super_L { useModMapMods = level1; virtualModifier = Super; action = SetMods(modifiers=modMapMods); };
  interpret Super_R { useModMapMods = level1; virtualModifier = Super; action = SetMods(modifiers=modMapMods); };
  interpret ISO_Level3_Shift { useModMapMods = level1; virtualModifier = LevelThree; action = SetMods(modifiers=modMapMods); };
  interpret Num_Lock { virtualModifier = NumLock; action = LockMods(modifiers=NumLock); };
  indicator "Caps Lock" { whichModState = locked; modifiers = Lock; };
  indicator "Num Lock" { whichModState = locked; modifiers = NumLock; };
};
"#,
    );

    let name = match layout {
        Layout::De => "German",
        Layout::DeMac => "German (Macintosh)",
        Layout::Us => "English (US)",
    };
    let _ = writeln!(s, "xkb_symbols \"lucent\" {{\n  name[Group1] = \"{name}\";");
    for &c in &codes {
        if let Some((n, sh, ag)) = layout_entry(layout, c) {
            let alpha = n.is_alphabetic() && n.to_uppercase().next() == Some(sh) && n != sh;
            let (ty, syms) = match ag {
                Some(a) => (if alpha { "FOUR_LEVEL_ALPHABETIC" } else { "FOUR_LEVEL" }, format!("{}, {}, {}, {}", keysym(n), keysym(sh), keysym(a), level4(layout, c).map(keysym).unwrap_or_else(|| "NoSymbol".into()))),
                None if alpha => ("ALPHABETIC", format!("{}, {}", keysym(n), keysym(sh))),
                None => ("TWO_LEVEL", format!("{}, {}", keysym(n), keysym(sh))),
            };
            let _ = writeln!(s, "  key <K{c}> {{ type = \"{ty}\", symbols[Group1] = [ {syms} ] }};");
        } else if let Some((_, ty, syms)) = fixed(layout).into_iter().find(|f| f.0 == c) {
            let _ = writeln!(s, "  key <K{c}> {{ type = \"{ty}\", symbols[Group1] = [ {syms} ] }};");
        }
    }
    let altgr = if layout.has_level3() { "  modifier_map Mod5 { <K100> };\n  modifier_map Mod1 { <K56> };\n" } else { "  modifier_map Mod1 { <K56>, <K100> };\n" };
    s.push_str("  modifier_map Shift { <K42>, <K54> };\n  modifier_map Lock { <K58> };\n  modifier_map Control { <K29>, <K97> };\n  modifier_map Mod2 { <K69> };\n  modifier_map Mod4 { <K125>, <K126> };\n");
    s.push_str(altgr);
    s.push_str("};\n};\n");
    s
}

/// Belegung in eine versiegelbare Speicherdatei schreiben (für wl_keyboard.keymap).
/// Gibt (fd, Größe inklusive Nullbyte) zurück.
pub fn keymap_fd(layout: Layout) -> Option<(i32, u32)> {
    let mut text = keymap(layout).into_bytes();
    text.push(0);
    let fd = lsys::memfd_create("lucent-keymap", lsys::MFD_CLOEXEC).ok()?;
    let mut off = 0;
    while off < text.len() {
        match lsys::write(fd, &text[off..]) {
            Ok(n) if n > 0 => off += n,
            _ => {
                lsys::close(fd);
                return None;
            }
        }
    }
    Some((fd, text.len() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn belegung() {
        let k = keymap(Layout::De);
        assert!(k.contains("key <K16> { type = \"FOUR_LEVEL_ALPHABETIC\", symbols[Group1] = [ q, Q, at, NoSymbol ] };"));
        assert!(k.contains("key <K40> { type = \"ALPHABETIC\", symbols[Group1] = [ adiaeresis, Adiaeresis ] };"));
        assert!(k.contains("key <K12> { type = \"FOUR_LEVEL\", symbols[Group1] = [ ssharp, question, backslash, NoSymbol ] };"));
        assert!(k.contains("<K28> = 36;"));
        assert_eq!(k.matches('{').count(), k.matches('}').count());
        let u = keymap(Layout::Us);
        assert!(u.contains("[ z, Z ]") && u.contains("Alt_R"));
        let m = keymap(Layout::DeMac);
        assert!(m.contains("key <K38> { type = \"FOUR_LEVEL_ALPHABETIC\", symbols[Group1] = [ l, L, at, U FB02 ] };".replace("U FB02", "UFB02").as_str()));
        assert!(m.contains("[ 7, slash, bar, backslash ]"));
    }
}
