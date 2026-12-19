//! USB-Sticks, Speicherkarten und externe Festplatten.
//!
//! Wir führen eine Liste der eingesteckten Laufwerke in /run/lucent/medien (Tab-getrennt:
//! Gerät, Name, Dateisystem, Größe, Einhängepunkt, Fehler). Der Dateimanager liest sie und
//! bittet über den Steuer-Socket um „einhaengen sdb1“ oder „auswerfen sdb1“. Eingehängt wird
//! nur auf Wunsch, immer ohne setuid-Programme und ohne Gerätedateien.

use crate::sys::log;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

const LIST: &str = "/run/lucent/medien";
pub const ROOT: &str = "/run/media";

struct Medium {
    dev: String,
    name: String,
    fs: &'static str,
    size: u64,
}

/// Fehlermeldungen je Gerät; die Sperre ordnet zugleich gleichzeitige Arbeiten
static ERRORS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn read(p: String) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

fn mounted(dev: &str) -> Option<String> {
    let m = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let want = format!("/dev/{dev}");
    m.lines().find_map(|l| {
        let mut f = l.split_whitespace();
        (f.next() == Some(want.as_str())).then(|| f.next().unwrap_or("").replace("\\040", " "))
    })
}

/// Name aus dem Dateisystem: nur druckbare Zeichen ohne Pfadbestandteile
fn clean(b: &[u8]) -> String {
    let s: String = String::from_utf8_lossy(b).chars().take_while(|&c| c != '\0').filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | '\u{FFFD}')).take(40).collect();
    let s = s.trim().trim_start_matches('.').to_string();
    if s == "NO NAME" { String::new() } else { s }
}

/// Dateisystem und Name an festen Stellen erkennen
fn probe(f: &mut (impl Read + Seek)) -> Option<(&'static str, String)> {
    let mut at = |pos: u64, len: usize| {
        let mut b = vec![0u8; len];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let boot = at(0, 512)?;
    if &boot[3..11] == b"EXFAT   " {
        // Name steht als Eintrag 0x83 im Wurzelverzeichnis
        let le = |o: usize| u32::from_le_bytes(boot[o..o + 4].try_into().unwrap()) as u64;
        let (heap, root) = (le(88), le(96));
        let (ss, sc) = (boot[108] as u32, boot[109] as u32);
        let mut name = String::new();
        if ss <= 12 && sc <= 25 && root >= 2 {
            for e in at((heap + ((root - 2) << sc)) << ss, 1024).unwrap_or_default().chunks_exact(32) {
                if e[0] == 0x83 {
                    let u: Vec<u16> = e[2..24].chunks_exact(2).take(e[1].min(11) as usize).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    name = clean(String::from_utf16_lossy(&u).as_bytes());
                }
            }
        }
        return Some(("exfat", name));
    }
    if &boot[3..11] == b"NTFS    " {
        return Some(("ntfs3", String::new()));
    }
    if boot[510..] == [0x55, 0xAA] {
        if &boot[0x52..0x57] == b"FAT32" {
            return Some(("vfat", clean(&boot[0x47..0x52])));
        }
        if &boot[0x36..0x39] == b"FAT" {
            return Some(("vfat", clean(&boot[0x2B..0x36])));
        }
    }
    if let Some(sb) = at(1024, 256) {
        if sb[0x38..0x3A] == [0x53, 0xEF] {
            return Some(("ext4", clean(&sb[0x78..0x88])));
        }
    }
    let cd = at(32768, 80)?;
    (&cd[1..6] == b"CD001").then(|| ("iso9660", clean(&cd[40..72])))
}

/// Eingesteckte Laufwerke mit lesbarem Dateisystem, ohne die Platte, auf der LucentOS läuft
fn find() -> Vec<Medium> {
    let disk_of = |dev: &str| {
        let p = std::fs::canonicalize(format!("/sys/class/block/{dev}")).ok()?;
        let own = p.file_name()?.to_string_lossy().into_owned();
        Some(if p.join("partition").exists() { p.parent()?.file_name()?.to_string_lossy().into_owned() } else { own })
    };
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let system: Vec<String> = mounts.lines().filter(|l| l.split_whitespace().nth(1) == Some("/data")).filter_map(|l| disk_of(l.split_whitespace().next()?.strip_prefix("/dev/")?)).collect();
    let mut v = Vec::new();
    for e in std::fs::read_dir("/sys/class/block").into_iter().flatten().flatten() {
        let dev = e.file_name().to_string_lossy().into_owned();
        let Ok(path) = std::fs::canonicalize(e.path()) else { continue };
        let Some(disk) = disk_of(&dev) else { continue };
        let usb = path.to_string_lossy().contains("/usb");
        let plug = usb || read(format!("/sys/block/{disk}/removable")) == "1";
        if !plug || system.contains(&disk) || ["loop", "ram", "zram", "sr"].iter().any(|p| dev.starts_with(p)) {
            continue;
        }
        let size = read(format!("/sys/class/block/{dev}/size")).parse::<u64>().unwrap_or(0) * 512;
        if size == 0 {
            continue;
        }
        let Some((fs, name)) = std::fs::File::open(format!("/dev/{dev}")).ok().and_then(|mut f| probe(&mut f)) else { continue };
        // EFI-Startpartitionen sind für niemanden zum Ansehen gedacht
        if name == "EFI" || name == "VTOYEFI" {
            continue;
        }
        let name = if name.is_empty() { if size < 1_000_000_000 { format!("USB-Laufwerk {} MB", size / 1_000_000) } else { format!("USB-Laufwerk {} GB", (size + 500_000_000) / 1_000_000_000) } } else { name };
        v.push(Medium { dev, name, fs, size });
    }
    // Ganze Platte und ihre Partition zugleich (Hybrid-ISO): die Platte genügt
    let disks: Vec<String> = v.iter().map(|m| m.dev.clone()).collect();
    v.retain(|m| !disk_of(&m.dev).is_some_and(|d| d != m.dev && disks.contains(&d)));
    v.sort_by(|a, b| a.dev.cmp(&b.dev));
    v
}

fn write_list(errors: &mut Vec<(String, String)>) {
    let v = find();
    errors.retain(|(d, _)| v.iter().any(|m| &m.dev == d));
    let mut t = String::new();
    for m in &v {
        let err = errors.iter().find(|(d, _)| *d == m.dev).map(|e| e.1.as_str()).unwrap_or("");
        t.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{err}\n", m.dev, m.name, m.fs, m.size, mounted(&m.dev).unwrap_or_default()));
    }
    let tmp = format!("{LIST}.neu");
    if std::fs::write(&tmp, t).is_ok() {
        let _ = std::fs::rename(&tmp, LIST);
    }
}

/// Liste neu schreiben – im Hintergrund, denn Laufwerke antworten manchmal langsam
pub fn refresh() {
    std::thread::spawn(|| write_list(&mut ERRORS.lock().unwrap_or_else(|e| e.into_inner())));
}

/// Abgezogen: den toten Einhängepunkt sofort lösen
pub fn removed(dev: &str) {
    if let Some(p) = mounted(dev).filter(|p| p.starts_with(ROOT)) {
        let _ = lsys::umount(&p, lsys::MNT_DETACH);
        let _ = std::fs::remove_dir(&p);
        log(&format!("{dev} wurde ohne Auswerfen abgezogen"));
    }
}

/// „einhaengen“ bzw. „auswerfen“ für ein Gerät aus der Liste
pub fn command(dev: &str, mount: bool, uid: u32, gid: u32) {
    let dev = dev.to_string();
    std::thread::spawn(move || {
        let mut errors = ERRORS.lock().unwrap_or_else(|e| e.into_inner());
        // Nur was die Liste hergibt: so lässt sich kein anderes Gerät ansprechen
        if let Some(m) = find().into_iter().find(|m| m.dev == dev) {
            errors.retain(|(d, _)| *d != dev);
            let r = if mount { do_mount(&m, uid, gid) } else { do_eject(&m) };
            if let Err(e) = r {
                log(&format!("{dev}: {e}"));
                errors.push((dev, e));
            }
        }
        write_list(&mut errors);
    });
}

fn do_mount(m: &Medium, uid: u32, gid: u32) -> Result<(), String> {
    if mounted(&m.dev).is_some() {
        return Ok(());
    }
    let mut dir = format!("{ROOT}/{}", m.name);
    if Path::new(&dir).exists() && std::fs::remove_dir(&dir).is_err() {
        dir = format!("{ROOT}/{} ({})", m.name, m.dev);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let opts = match m.fs {
        "vfat" => format!("uid={uid},gid={gid},umask=022,utf8"),
        "exfat" | "ntfs3" => format!("uid={uid},gid={gid},umask=022,iocharset=utf8"),
        _ => String::new(),
    };
    let flags = lsys::MS_NOSUID | lsys::MS_NODEV | lsys::MS_NOATIME;
    let src = format!("/dev/{}", m.dev);
    let ro = m.fs == "iso9660" || read(format!("/sys/class/block/{}/ro", m.dev)) == "1";
    let first = if ro { flags | lsys::MS_RDONLY } else { flags };
    // Nicht sauber getrennt (etwa Windows-Schnellstart)? Dann wenigstens lesen können.
    if let Err(e) = lsys::mount(&src, &dir, m.fs, first, &opts) {
        if ro || lsys::mount(&src, &dir, m.fs, flags | lsys::MS_RDONLY, &opts).is_err() {
            let _ = std::fs::remove_dir(&dir);
            return Err(format!("„{}“ lässt sich nicht öffnen ({e})", m.name));
        }
    }
    log(&format!("{src} ({}) unter {dir} eingehängt", m.fs));
    Ok(())
}

fn do_eject(m: &Medium) -> Result<(), String> {
    let Some(dir) = mounted(&m.dev) else { return Ok(()) };
    lsys::sync();
    lsys::umount(&dir, 0).map_err(|_| format!("„{}“ wird noch benutzt – bitte erst Programme schließen", m.name))?;
    let _ = std::fs::remove_dir(&dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn dateisysteme_erkennen() {
        let mut d = vec![0u8; 40000];
        d[510..512].copy_from_slice(&[0x55, 0xAA]);
        d[0x52..0x57].copy_from_slice(b"FAT32");
        d[0x47..0x52].copy_from_slice(b"MEIN STICK ");
        assert_eq!(probe(&mut Cursor::new(&d)), Some(("vfat", "MEIN STICK".into())));
        // Pfadzeichen im Namen dürfen nicht aus /run/media hinausführen
        d[0x47..0x52].copy_from_slice(b"../../etc  ");
        assert_eq!(probe(&mut Cursor::new(&d)), Some(("vfat", "etc".into())));

        let mut d = vec![0u8; 40000];
        d[3..11].copy_from_slice(b"EXFAT   ");
        d[88..92].copy_from_slice(&16u32.to_le_bytes());
        d[96..100].copy_from_slice(&3u32.to_le_bytes());
        d[108] = 9;
        d[109] = 1;
        let at = (16 + 2) * 512;
        d[at] = 0x83;
        d[at + 1] = 4;
        for (i, c) in "Foto".encode_utf16().enumerate() {
            d[at + 2 + i * 2..at + 4 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        assert_eq!(probe(&mut Cursor::new(&d)), Some(("exfat", "Foto".into())));

        let mut d = vec![0u8; 40000];
        d[1024 + 0x38..1024 + 0x3A].copy_from_slice(&[0x53, 0xEF]);
        d[1024 + 0x78..1024 + 0x7C].copy_from_slice(b"Daten"[..4].as_ref());
        assert_eq!(probe(&mut Cursor::new(&d)), Some(("ext4", "Date".into())));
        assert_eq!(probe(&mut Cursor::new(vec![0u8; 40000])), None);
    }
}
