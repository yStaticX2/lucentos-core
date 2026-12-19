//! Bildschirmhelligkeit: Hintergrundbeleuchtung (Laptops) oder der Monitor selbst über sein
//! Kabel (DDC/CI). Läuft in einem eigenen Faden, denn Monitore antworten langsam.

use std::fs;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

const I2C_RDWR: usize = 0x0707;
const DDC: u16 = 0x37;
const BRIGHTNESS: u8 = 0x10;

#[repr(C)]
struct I2cMsg {
    addr: u16,
    flags: u16,
    len: u16,
    buf: *mut u8,
}

#[repr(C)]
struct I2cData {
    msgs: *mut I2cMsg,
    n: u32,
}

#[derive(Clone)]
enum Way {
    Backlight(PathBuf, u32),
    /// Gerätedatei und größter Wert je Monitor
    Monitors(Vec<(String, u16)>),
    None,
}

static WAY: Mutex<Way> = Mutex::new(Way::None);

/// `None` fragt ab, sonst stellen. Antwort: Prozent, oder None = nicht regelbar
pub fn brightness(set: Option<u8>) -> Option<u8> {
    let mut way = WAY.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*way, Way::None) || set.is_none() {
        *way = find();
    }
    match (&*way, set) {
        (Way::Backlight(p, max), Some(v)) => fs::write(p.join("brightness"), (max * v as u32 / 100).max(1).to_string()).ok().map(|_| v),
        (Way::Backlight(p, max), None) => fs::read_to_string(p.join("brightness")).ok()?.trim().parse::<u32>().ok().map(|b| (b * 100).div_ceil(*max).min(100) as u8),
        (Way::Monitors(m), Some(v)) => {
            let ok = m.iter().filter(|(dev, max)| write_value(dev, (*max as u32 * v as u32 / 100) as u16).is_some()).count();
            (ok > 0).then_some(v)
        }
        (Way::Monitors(m), None) => {
            let (max, cur) = read_value(&m.first()?.0)?;
            Some((cur as u32 * 100 / max as u32).min(100) as u8)
        }
        (Way::None, _) => None,
    }
}

fn find() -> Way {
    for e in fs::read_dir("/sys/class/backlight").into_iter().flatten().flatten() {
        let max = fs::read_to_string(e.path().join("max_brightness")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
        if max > 0 {
            return Way::Backlight(e.path(), max);
        }
    }
    let m: Vec<_> = buses().into_iter().filter_map(|d| read_value(&d).map(|(max, _)| (d, max))).collect();
    if m.is_empty() { Way::None } else { Way::Monitors(m) }
}

/// Nur die Leitungen angeschlossener Bildschirme, keine anderen I²C-Geräte des Rechners
fn buses() -> Vec<String> {
    let mut v = Vec::new();
    for e in fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let p = e.path();
        if !fs::read_to_string(p.join("status")).is_ok_and(|s| s.trim() == "connected") {
            continue;
        }
        // HDMI/DVI: Verweis „ddc“; DisplayPort: Unterordner „i2c-N“
        let mut names: Vec<String> = fs::read_dir(&p).into_iter().flatten().flatten().map(|x| x.file_name().to_string_lossy().into_owned()).collect();
        if let Ok(t) = fs::canonicalize(p.join("ddc")) {
            names.extend(t.file_name().map(|n| n.to_string_lossy().into_owned()));
        }
        names.retain(|n| n.strip_prefix("i2c-").is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit())));
        v.extend(names.into_iter().map(|n| format!("/dev/{n}")));
    }
    v.sort();
    v.dedup();
    v
}

fn transfer(dev: &str, read: bool, buf: &mut [u8]) -> Option<()> {
    let f = fs::OpenOptions::new().read(true).write(true).open(dev).ok()?;
    let mut m = I2cMsg { addr: DDC, flags: read as u16, len: buf.len() as u16, buf: buf.as_mut_ptr() };
    let mut d = I2cData { msgs: &mut m, n: 1 };
    unsafe { lsys::ioctl(f.as_raw_fd(), I2C_RDWR, &mut d as *mut I2cData as usize) }.ok().map(|_| ())
}

/// Nachricht an den Monitor mit Länge und Prüfsumme
fn packet(body: &[u8]) -> Vec<u8> {
    let mut v = vec![0x51, 0x80 | body.len() as u8];
    v.extend_from_slice(body);
    v.push(v.iter().fold(0x6E, |a, b| a ^ b));
    v
}

/// Antwort auf die Abfrage → (größter Wert, jetziger Wert)
fn parse_reply(r: &[u8; 11]) -> Option<(u16, u16)> {
    let sum = r[..10].iter().fold(0x50, |a, b| a ^ b);
    if r[1] != 0x88 || r[2] != 0x02 || r[3] != 0 || r[4] != BRIGHTNESS || sum != r[10] {
        return None;
    }
    let max = u16::from_be_bytes([r[6], r[7]]);
    (max > 0).then(|| (max, u16::from_be_bytes([r[8], r[9]])))
}

fn read_value(dev: &str) -> Option<(u16, u16)> {
    for _ in 0..3 {
        if transfer(dev, false, &mut packet(&[0x01, BRIGHTNESS])).is_some() {
            std::thread::sleep(Duration::from_millis(50));
            let mut r = [0u8; 11];
            if transfer(dev, true, &mut r).is_some() {
                if let Some(v) = parse_reply(&r) {
                    return Some(v);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn write_value(dev: &str, v: u16) -> Option<()> {
    let [h, l] = v.to_be_bytes();
    let r = transfer(dev, false, &mut packet(&[0x03, BRIGHTNESS, h, l]));
    std::thread::sleep(Duration::from_millis(50));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nachrichten() {
        // Bekannte Beispiele aus der DDC/CI-Praxis
        assert_eq!(packet(&[0x01, 0x10]), [0x51, 0x82, 0x01, 0x10, 0xAC]);
        assert_eq!(packet(&[0x03, 0x10, 0x00, 0x32]), [0x51, 0x84, 0x03, 0x10, 0x00, 0x32, 0x9A]);
        let mut r = [0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x32, 0];
        assert_eq!(parse_reply(&r), None);
        r[10] = r[..10].iter().fold(0x50, |a, b| a ^ b);
        assert_eq!(parse_reply(&r), Some((100, 50)));
        assert_eq!(parse_reply(&[0xFF; 11]), None);
    }
}
