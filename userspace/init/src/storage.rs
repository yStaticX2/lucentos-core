//! Datenpartition: findet die Partition "lucent-data", vergrößert sie beim ersten Start
//! auf den freien Platz des Datenträgers und hängt sie unter /data ein.
//! /home liegt danach dauerhaft auf dieser Partition.

use crate::sys::{chmod, chown, log};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};

pub const DATA: &str = "/data";
const PARTNAME: &str = "lucent-data";
const BLKPG: usize = 0x1269;
const BLKPG_RESIZE_PARTITION: i32 = 3;
const EXT4_IOC_RESIZE_FS: usize = 0x4008_6610;
const MIB: u64 = 1 << 20;

struct Part {
    dev: String,  // z. B. nvme0n1p2
    disk: String, // z. B. nvme0n1
    number: u32,
}

fn read_trim(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// Gewünschte Datenpartition aus der Kernel-Befehlszeile (vom Installer im Starteintrag gesetzt)
fn wanted_guid() -> Option<String> {
    let cmd = std::fs::read_to_string("/proc/cmdline").ok()?;
    cmd.split_whitespace().find_map(|a| a.strip_prefix("lucent.data=")).map(|g| g.to_ascii_lowercase())
}

/// GUID einer Partition (aus der GPT der Platte gelesen), als Text
fn part_guid(disk: &str, number: u32) -> Option<String> {
    let f = File::open(format!("/dev/{disk}")).ok()?;
    let ss: u64 = read_trim(&format!("/sys/block/{disk}/queue/logical_block_size")).and_then(|s| s.parse().ok()).unwrap_or(512);
    let mut hdr = vec![0u8; ss as usize];
    f.read_exact_at(&mut hdr, ss).ok()?;
    if &hdr[0..8] != b"EFI PART" {
        return None;
    }
    let esize = u32_at(&hdr, 84) as u64;
    let mut e = [0u8; 32];
    f.read_exact_at(&mut e, u64_at(&hdr, 72) * ss + (number as u64 - 1) * esize).ok()?;
    let g = &e[16..32];
    Some(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    ))
}

/// Wartet bis zu `wait` auf die Partition (USB-Sticks melden sich erst nach einer Weile).
/// Steht eine bestimmte Partition in der Befehlszeile, wird nur diese genommen.
fn find(wait: Duration) -> Option<Part> {
    let wanted = wanted_guid();
    let until = Instant::now() + wait;
    loop {
        let mut found = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/sys/class/block") {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let ue = std::fs::read_to_string(format!("/sys/class/block/{name}/uevent")).unwrap_or_default();
                let get = |k: &str| ue.lines().find_map(|l| l.strip_prefix(k)).map(|s| s.to_string());
                if get("PARTNAME=").as_deref() != Some(PARTNAME) {
                    continue;
                }
                let Some(number) = get("PARTN=").and_then(|s| s.parse().ok()) else { continue };
                let Some(disk) = std::fs::canonicalize(e.path()).ok().and_then(|r| Some(r.parent()?.file_name()?.to_string_lossy().into_owned())) else { continue };
                found.push(Part { dev: name, disk, number });
            }
        }
        match &wanted {
            Some(g) => {
                if let Some(i) = found.iter().position(|p| part_guid(&p.disk, p.number).as_deref() == Some(g.as_str())) {
                    log("Datenpartition laut Starteintrag gewählt");
                    return Some(found.swap_remove(i));
                }
            }
            None => {
                if !found.is_empty() {
                    found.sort_by(|a, b| a.dev.cmp(&b.dev));
                    return Some(found.swap_remove(0));
                }
            }
        }
        if Instant::now() >= until {
            if wanted.is_some() && !found.is_empty() {
                log("gewünschte Datenpartition fehlt – nehme die erste gefundene");
                found.sort_by(|a, b| a.dev.cmp(&b.dev));
                return Some(found.swap_remove(0));
            }
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// CRC-32 (IEEE), wie GPT sie verlangt.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn put_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}

#[repr(C)]
struct BlkpgPartition {
    start: i64,
    length: i64,
    pno: i32,
    devname: [u8; 64],
    volname: [u8; 64],
}

#[repr(C)]
struct BlkpgIoctlArg {
    op: i32,
    flags: i32,
    datalen: i32,
    data: *mut BlkpgPartition,
}

/// Neues Ende der Partition (in Sektoren), wenn sie die letzte ist und mindestens 64 MiB
/// Platz dahinter frei sind. Schreibt die GPT neu (primär und Sicherung).
fn grow_gpt(disk: &File, ss: u64, disk_sectors: u64, number: u32) -> Result<Option<(u64, u64)>, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut hdr = vec![0u8; ss as usize];
    disk.read_exact_at(&mut hdr, ss).map_err(io)?;
    if &hdr[0..8] != b"EFI PART" {
        return Err("keine GPT".into());
    }
    let hsize = u32_at(&hdr, 12) as usize;
    let mut check = hdr[..hsize].to_vec();
    put_u32(&mut check, 16, 0);
    if crc32(&check) != u32_at(&hdr, 16) {
        return Err("GPT-Prüfsumme falsch".into());
    }
    let entries_lba = u64_at(&hdr, 72);
    let count = u32_at(&hdr, 80) as usize;
    let esize = u32_at(&hdr, 84) as usize;
    let mut entries = vec![0u8; count * esize];
    disk.read_exact_at(&mut entries, entries_lba * ss).map_err(io)?;
    if crc32(&entries) != u32_at(&hdr, 88) {
        return Err("Prüfsumme der Partitionstabelle falsch".into());
    }

    let idx = number as usize - 1;
    let e = idx * esize;
    let start = u64_at(&entries, e + 32);
    let end = u64_at(&entries, e + 40);
    // Keine Partition darf hinter unserer liegen.
    for i in 0..count {
        let o = i * esize;
        if i != idx && entries[o..o + 16].iter().any(|&b| b != 0) && u64_at(&entries, o + 40) > end {
            return Ok(None);
        }
    }
    let entry_sectors = ((count * esize) as u64).div_ceil(ss);
    let last_usable = disk_sectors - 2 - entry_sectors;
    let align = MIB / ss;
    let new_end = (last_usable + 1) / align * align - 1;
    if new_end <= end || (new_end - end) * ss < 64 * MIB {
        return Ok(None);
    }

    put_u64(&mut entries, e + 40, new_end);
    let ecrc = crc32(&entries);

    // Primärer Kopf
    put_u64(&mut hdr, 32, disk_sectors - 1); // Sicherungskopf am Ende
    put_u64(&mut hdr, 48, last_usable);
    put_u32(&mut hdr, 88, ecrc);
    put_u32(&mut hdr, 16, 0);
    let c = crc32(&hdr[..hsize]);
    put_u32(&mut hdr, 16, c);

    // Sicherungskopf: Positionen vertauscht, Einträge direkt davor
    let mut bak = hdr.clone();
    put_u64(&mut bak, 24, disk_sectors - 1);
    put_u64(&mut bak, 32, 1);
    put_u64(&mut bak, 72, disk_sectors - 1 - entry_sectors);
    put_u32(&mut bak, 16, 0);
    let c = crc32(&bak[..hsize]);
    put_u32(&mut bak, 16, c);

    // Zuerst die Sicherung, dann die primäre Tabelle schreiben.
    disk.write_all_at(&entries, (disk_sectors - 1 - entry_sectors) * ss).map_err(io)?;
    disk.write_all_at(&bak, (disk_sectors - 1) * ss).map_err(io)?;
    disk.write_all_at(&entries, entries_lba * ss).map_err(io)?;
    disk.write_all_at(&hdr, ss).map_err(io)?;

    // Schutz-MBR auf die neue Größe anpassen
    let mut mbr = [0u8; 512];
    if disk.read_exact_at(&mut mbr, 0).is_ok() && mbr[450] == 0xEE {
        let size = (disk_sectors - 1).min(u32::MAX as u64) as u32;
        put_u32(&mut mbr, 446 + 12, size);
        let _ = disk.write_all_at(&mbr, 0);
    }
    disk.sync_all().map_err(io)?;
    Ok(Some((start, new_end)))
}

fn grow(p: &Part) {
    let ss: u64 = read_trim(&format!("/sys/block/{}/queue/logical_block_size", p.disk)).and_then(|s| s.parse().ok()).unwrap_or(512);
    let Some(sectors512) = read_trim(&format!("/sys/block/{}/size", p.disk)).and_then(|s| s.parse::<u64>().ok()) else { return };
    let disk_sectors = sectors512 * 512 / ss;
    let disk = match std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/{}", p.disk)) {
        Ok(f) => f,
        Err(e) => return log(&format!("Datenpartition: /dev/{} {e}", p.disk)),
    };
    let (start, end) = match grow_gpt(&disk, ss, disk_sectors, p.number) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) => return log(&format!("Datenpartition nicht vergrößert: {e}")),
    };
    // Dem Kernel die neue Größe mitteilen …
    let mut part = BlkpgPartition { start: (start * ss) as i64, length: ((end - start + 1) * ss) as i64, pno: p.number as i32, devname: [0; 64], volname: [0; 64] };
    let arg = BlkpgIoctlArg { op: BLKPG_RESIZE_PARTITION, flags: 0, datalen: std::mem::size_of::<BlkpgPartition>() as i32, data: &mut part };
    if let Err(e) = unsafe { lsys::ioctl(disk.as_raw_fd(), BLKPG, &arg as *const _ as usize) } {
        return log(&format!("Datenpartition: Kernel übernimmt neue Größe nicht ({e})"));
    }
    // … und das eingehängte Dateisystem mitwachsen lassen.
    let blocks = (part.length as u64) / 4096;
    let Ok(dir) = File::open(DATA) else { return };
    match unsafe { lsys::ioctl(dir.as_raw_fd(), EXT4_IOC_RESIZE_FS, &blocks as *const u64 as usize) } {
        Ok(_) => log(&format!("Datenpartition auf {} MB vergrößert", part.length as u64 / MIB)),
        Err(e) => log(&format!("Dateisystem nicht vergrößert: {e}")),
    }
}

/// Datenpartition einhängen und /home darauf legen. Ohne Partition bleibt alles im RAM.
pub fn setup(uid: u32, gid: u32) -> bool {
    let Some(p) = find(Duration::from_secs(8)) else {
        log("keine Datenpartition gefunden – Daten bleiben nur bis zum Ausschalten erhalten");
        return false;
    };
    let _ = std::fs::create_dir_all(DATA);
    let dev = format!("/dev/{}", p.dev);
    if let Err(e) = lsys::mount(&dev, DATA, "ext4", lsys::MS_NOATIME | lsys::MS_NODEV | lsys::MS_NOSUID, "") {
        log(&format!("{dev} lässt sich nicht einhängen: {e}"));
        return false;
    }
    grow(&p);

    let system = format!("{DATA}/system");
    let _ = std::fs::create_dir_all(&system);
    chmod(&system, 0o700);
    let home = format!("{DATA}/home");
    let _ = std::fs::create_dir_all(format!("{home}/lucent"));
    chown(&format!("{home}/lucent"), uid, gid);
    chmod(&format!("{home}/lucent"), 0o700);
    let _ = std::fs::create_dir_all("/home");
    if let Err(e) = lsys::mount(&home, "/home", "", lsys::MS_BIND, "") {
        log(&format!("/home: {e}"));
    }

    // Startzähler – zeigt im Test, dass die Daten einen Neustart überleben.
    let counter = format!("{system}/starts");
    let n = std::fs::read_to_string(&counter).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
    let _ = std::fs::write(&counter, format!("{n}\n"));
    log(&format!("Datenpartition {dev} eingehängt (Start Nr. {n})"));
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc() {
        assert_eq!(super::crc32(b"123456789"), 0xCBF4_3926);
    }
}
