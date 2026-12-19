//! Gerätedatenbank im Format von udev (/run/udev/data) – ohne udev.
//!
//! Viele Programme suchen Geräte über libudev und übergehen alles, was dort nicht beschrieben
//! ist: PipeWire verlangt `SOUND_INITIALIZED` an jeder Soundkarte, Steam und Wine erkennen
//! Controller an `ID_INPUT_JOYSTICK`. Wir schreiben genau diese Angaben selbst und melden
//! Änderungen so weiter, wie udev es täte (Netlink-Gruppe 2).

use std::path::{Path, PathBuf};

const DATA: &str = "/run/udev/data";
const GROUP_UDEV: u32 = 2;

type Props = Vec<(String, String)>;

/// Ein Uevent des Kernels
pub struct Event {
    pub props: Props,
}

impl Event {
    pub fn parse(msg: &[u8]) -> Option<Event> {
        let mut props = Props::new();
        for part in msg.split(|&b| b == 0) {
            if let Some((k, v)) = std::str::from_utf8(part).ok().and_then(|s| s.split_once('=')) {
                props.push((k.into(), v.into()));
            }
        }
        let e = Event { props };
        (!e.get("SUBSYSTEM").is_empty() && !e.get("DEVPATH").is_empty()).then_some(e)
    }

    pub fn get(&self, key: &str) -> &str {
        self.props.iter().find(|p| p.0 == key).map(|p| p.1.as_str()).unwrap_or("")
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

/// Namen stammen vom Gerät selbst: nur harmlose Zeichen, begrenzte Länge
fn clean(s: &str) -> String {
    s.trim().chars().take(96).map(|c| if c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c) { c } else { '_' }).collect()
}

/// Bitfeld aus sysfs („ffff 0 1“, höchstes 64-Bit-Wort zuerst)
fn bit(words: &str, n: usize) -> bool {
    words.split_whitespace().rev().nth(n / 64).and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| w >> (n % 64) & 1 == 1)
}

/// Art eines Eingabegeräts (dieselben Regeln wie udevs input_id, auf das Nötige gekürzt)
fn input_kind(abs: &str, rel: &str, key: &str, prop: &str) -> Vec<&'static str> {
    let mut v = vec!["ID_INPUT"];
    let xy = bit(abs, 0) && bit(abs, 1);
    if bit(prop, 6) {
        v.push("ID_INPUT_ACCELEROMETER");
        return v;
    }
    let mouse = bit(rel, 0) && bit(rel, 1) && bit(key, 0x110);
    // Joystick- (0x120…) und Gamepad-Knöpfe (0x130…); manche Mäuse melden sie ebenfalls
    let pad = !mouse && (xy || bit(abs, 16)) && (0x120..0x140).any(|b| bit(key, b));
    if pad {
        v.push("ID_INPUT_JOYSTICK");
    } else if xy && bit(key, 0x145) && !bit(prop, 1) {
        v.push("ID_INPUT_TOUCHPAD");
    } else if mouse || (xy && bit(key, 0x110)) {
        v.push("ID_INPUT_MOUSE");
    }
    if (1..0x100).any(|b| bit(key, b)) {
        v.push("ID_INPUT_KEY");
    }
    // Esc, 1–0, Q–D: eine richtige Tastatur
    if (1..32).all(|b| bit(key, b)) {
        v.push("ID_INPUT_KEYBOARD");
    }
    v
}

/// Angaben zu Bus, Hersteller und Anschluss, von den übergeordneten Geräten gelesen
fn bus_props(dev: &Path) -> Props {
    let mut v = Props::new();
    let mut usb = String::new();
    let add = |v: &mut Props, k: &str, val: String| {
        if !val.is_empty() {
            v.push((k.into(), val));
        }
    };
    for d in dev.ancestors() {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let pci = name.len() == 12 && name.as_bytes()[4] == b':' && name.as_bytes()[10] == b'.';
        if usb.is_empty() && name.contains('-') && name.contains(':') && d.join("bInterfaceNumber").exists() {
            usb = format!("-usb-0:{}", name.split_once('-').map(|x| x.1).unwrap_or(""));
        }
        if v.is_empty() && d.join("idVendor").exists() {
            let (vendor, model) = (clean(&read(&d.join("manufacturer"))), clean(&read(&d.join("product"))));
            v.push(("ID_BUS".into(), "usb".into()));
            add(&mut v, "ID_VENDOR_ID", clean(&read(&d.join("idVendor"))));
            add(&mut v, "ID_MODEL_ID", clean(&read(&d.join("idProduct"))));
            add(&mut v, "ID_SERIAL", [vendor.as_str(), model.as_str(), &clean(&read(&d.join("serial")))].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("_"));
            add(&mut v, "ID_VENDOR", vendor);
            add(&mut v, "ID_MODEL", model);
        }
        // Bluetooth-Eingabegeräte: HID-Gerät „0005:054C:0CE6.0001“ (Bus 5)
        if v.is_empty() && name.starts_with("0005:") && name.len() >= 19 {
            v.push(("ID_BUS".into(), "bluetooth".into()));
            add(&mut v, "ID_VENDOR_ID", name[5..9].to_lowercase());
            add(&mut v, "ID_MODEL_ID", name[10..14].to_lowercase());
        }
        if pci {
            if v.is_empty() {
                let id = |f: &str| clean(read(&d.join(f)).trim_start_matches("0x"));
                v.push(("ID_BUS".into(), "pci".into()));
                add(&mut v, "ID_VENDOR_ID", id("vendor"));
                add(&mut v, "ID_MODEL_ID", id("device"));
            }
            v.push(("ID_PATH".into(), format!("pci-{name}{usb}")));
            break;
        }
    }
    v
}

/// Name des Eintrags: „c13:64“ für Gerätedateien, sonst „+input:input5“
fn db_name(subsystem: &str, sysname: &str, devnum: &str) -> String {
    if devnum.is_empty() {
        format!("+{subsystem}:{sysname}")
    } else {
        format!("c{devnum}")
    }
}

fn describe(dev: &Path, subsystem: &str) -> Props {
    let name = dev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut v = bus_props(dev);
    match subsystem {
        "sound" => v.push(("SOUND_INITIALIZED".into(), "1".into())),
        "input" => {
            let input = if name.starts_with("input") { dev.to_path_buf() } else { dev.join("device") };
            let cap = |f: &str| read(&input.join("capabilities").join(f));
            for k in input_kind(&cap("abs"), &cap("rel"), &cap("key"), &read(&input.join("properties"))) {
                v.push((k.into(), "1".into()));
            }
        }
        _ => {}
    }
    v
}

/// Ein Gerät eintragen; `dev` ist der echte Pfad unter /sys/devices
fn write(dev: &Path, subsystem: &str) -> Props {
    let name = dev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let props = describe(dev, subsystem);
    let mut text = String::from("I:1\n");
    for (k, v) in &props {
        text.push_str(&format!("E:{k}={v}\n"));
    }
    text.push_str("V:1\n");
    // Erst daneben schreiben, dann umbenennen: Leser sehen nie einen halben Eintrag
    let file = format!("{DATA}/{}", db_name(subsystem, &name, &read(&dev.join("dev"))));
    let tmp = format!("{DATA}/.neu");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
    props
}

/// Alle vorhandenen Geräte eintragen (beim Start)
pub fn scan() -> (usize, usize) {
    let _ = std::fs::create_dir_all(DATA);
    let mut n = [0, 0];
    for (i, sub) in ["sound", "input"].into_iter().enumerate() {
        for e in std::fs::read_dir(format!("/sys/class/{sub}")).into_iter().flatten().flatten() {
            if let Ok(dev) = std::fs::canonicalize(e.path()) {
                write(&dev, sub);
                n[i] += 1;
            }
        }
    }
    (n[0], n[1])
}

/// Kernel-Ereignis eintragen und an die Programme weitermelden
pub fn handle(e: &Event) {
    let (sub, action, path) = (e.get("SUBSYSTEM"), e.get("ACTION"), e.get("DEVPATH"));
    // hidraw: nur weitermelden (Steam und Wine warten darauf), keine Angaben nötig
    if sub == "hidraw" {
        send(&e.props);
        return;
    }
    if !matches!(sub, "sound" | "input") || path.contains("..") {
        return;
    }
    let dev = PathBuf::from(format!("/sys{path}"));
    let name = dev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut props = e.props.clone();
    if action == "remove" {
        let num = if e.get("MAJOR").is_empty() { String::new() } else { format!("{}:{}", e.get("MAJOR"), e.get("MINOR")) };
        let _ = std::fs::remove_file(format!("{DATA}/{}", db_name(sub, &name, &num)));
    } else if sub == "sound" && name.starts_with("card") && action == "add" {
        // Noch ohne Gerätedateien: erst melden, wenn controlC… da ist (siehe unten)
        return;
    } else {
        props.extend(write(&dev, sub));
    }
    send(&props);
    // Die Steuerdatei kommt als letzte: jetzt ist die Karte vollständig
    if sub == "sound" && action == "add" && name.starts_with("controlC") {
        if let Some(card) = dev.parent() {
            let mut p: Props = vec![
                ("ACTION".into(), "change".into()),
                ("DEVPATH".into(), card.to_string_lossy().trim_start_matches("/sys").to_string()),
                ("SUBSYSTEM".into(), "sound".into()),
                ("SEQNUM".into(), e.get("SEQNUM").into()),
            ];
            p.extend(write(card, "sound"));
            send(&p);
        }
    }
}

/// MurmurHash2, wie libudev ihn zum Vorfiltern benutzt
fn hash(s: &str) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let b = s.as_bytes();
    let mut h = b.len() as u32;
    let mut it = b.chunks_exact(4);
    for c in &mut it {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]).wrapping_mul(M);
        k = (k ^ (k >> 24)).wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let r = it.remainder();
    if !r.is_empty() {
        for (i, &x) in r.iter().enumerate() {
            h ^= (x as u32) << (8 * i);
        }
        h = h.wrapping_mul(M);
    }
    h = (h ^ (h >> 13)).wrapping_mul(M);
    h ^ (h >> 15)
}

fn message(props: &Props) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, v) in props {
        body.extend_from_slice(format!("{k}={v}\0").as_bytes());
    }
    let get = |key: &str| props.iter().find(|p| p.0 == key).map(|p| hash(&p.1)).unwrap_or(0);
    let mut m = Vec::with_capacity(40 + body.len());
    m.extend_from_slice(b"libudev\0");
    m.extend_from_slice(&0xfeed_cafe_u32.to_be_bytes());
    for v in [40u32, 40, body.len() as u32] {
        m.extend_from_slice(&v.to_ne_bytes());
    }
    m.extend_from_slice(&get("SUBSYSTEM").to_be_bytes());
    m.extend_from_slice(&get("DEVTYPE").to_be_bytes());
    m.extend_from_slice(&[0; 8]); // Filter nach Markierungen: keine
    m.extend_from_slice(&body);
    m
}

fn send(props: &Props) {
    #[repr(C)]
    struct Addr {
        family: u16,
        pad: u16,
        pid: u32,
        groups: u32,
    }
    let Ok(fd) = lsys::socket(lsys::AF_NETLINK, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, lsys::NETLINK_KOBJECT_UEVENT) else { return };
    // Fehler „niemand hört zu“ ist normal
    let _ = lsys::sendto_raw(fd, &message(props), &Addr { family: lsys::AF_NETLINK as u16, pad: 0, pid: 0, groups: GROUP_UDEV });
    lsys::close(fd);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bits → sysfs-Schreibweise
    fn field(bits: &[usize]) -> String {
        let mut w = [0u64; 12];
        for b in bits {
            w[b / 64] |= 1 << (b % 64);
        }
        w.iter().rev().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn geraete_erkennen() {
        let xy = field(&[0, 1]);
        assert!(input_kind(&xy, "0", &field(&[0x130, 0x131]), "0").contains(&"ID_INPUT_JOYSTICK"));
        assert_eq!(input_kind("0", &xy, &field(&[0x110, 0x120]), "0"), ["ID_INPUT", "ID_INPUT_MOUSE"]);
        let kb = input_kind("0", "0", &field(&(1..100).collect::<Vec<_>>()), "0");
        assert!(kb.contains(&"ID_INPUT_KEYBOARD") && !kb.contains(&"ID_INPUT_JOYSTICK"));
        assert_eq!(input_kind(&xy, "0", &field(&[0x110, 0x145]), "0"), ["ID_INPUT", "ID_INPUT_TOUCHPAD"]);
        // Bewegungssensor eines Controllers ist kein zweiter Controller
        assert_eq!(input_kind(&xy, "0", "0", &field(&[6])), ["ID_INPUT", "ID_INPUT_ACCELEROMETER"]);
    }

    #[test]
    fn meldung_wie_udev() {
        let e = Event::parse(b"add@/devices/x/event5\0ACTION=add\0DEVPATH=/devices/x/event5\0SUBSYSTEM=input\0SEQNUM=7\0").unwrap();
        let m = message(&e.props);
        assert_eq!(&m[..12], b"libudev\0\xfe\xed\xca\xfe");
        assert_eq!(m[24..28], hash("input").to_be_bytes());
        assert!(m[40..].starts_with(b"ACTION=add\0DEVPATH="));
        assert_eq!((hash("sound"), hash("input")), (HASH_SOUND, HASH_INPUT));
        assert!(Event::parse(b"libudev\0").is_none());
    }
    // Unabhängig mit Python nachgerechnet
    const HASH_SOUND: u32 = 3516312430;
    const HASH_INPUT: u32 = 3248653424;

    /// Gegenprobe mit dem echten libudev – braucht Linux und root, läuft im Build
    #[test]
    #[ignore]
    fn udevadm_versteht_uns() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        // Eintrag für /dev/null schreiben und von udevadm lesen lassen
        std::fs::create_dir_all(DATA).unwrap();
        write(Path::new("/sys/devices/virtual/mem/null"), "sound");
        let o = Command::new("udevadm").args(["info", "-q", "property", "/dev/null"]).output().unwrap();
        let t = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(t.contains("SOUND_INITIALIZED=1"), "{t}");
        // Meldung: nur Zuhörer für „sound“ bekommen sie (prüft auch den Filter)
        let mut m = Command::new("udevadm").args(["monitor", "--udev", "--property", "--subsystem-match=sound"]).stdout(Stdio::piped()).spawn().unwrap();
        let out = m.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
        let p = |k: &str, v: &str| (k.to_string(), v.to_string());
        let ev = vec![p("ACTION", "change"), p("DEVPATH", "/devices/virtual/mem/null"), p("SUBSYSTEM", "sound"), p("SEQNUM", "1"), p("LUCENT", "ja")];
        let ok = (0..50).any(|_| {
            send(&ev);
            rx.recv_timeout(std::time::Duration::from_millis(200)).is_ok_and(|l| l == "LUCENT=ja") || rx.try_iter().any(|l| l == "LUCENT=ja")
        });
        let _ = m.kill();
        let _ = m.wait();
        assert!(ok, "udevadm monitor hat nichts empfangen");
    }

    #[test]
    fn namen_sind_harmlos() {
        assert_eq!(clean("Pad\nE:ID_X=1 \u{7}"), "Pad_E:ID_X=1__");
        assert_eq!(db_name("sound", "card0", ""), "+sound:card0");
        assert_eq!(db_name("input", "event0", "13:64"), "c13:64");
    }
}
