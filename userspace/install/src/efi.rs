//! UEFI-Starteintrag (Boot####, BootOrder) über efivarfs schreiben.

pub const VARS: &str = "/sys/firmware/efi/efivars";
const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
const ATTR: u32 = 0x7; // nicht flüchtig, für Firmware und Betriebssystem sichtbar
const FS_IOC_GETFLAGS: usize = 0x8008_6601;
const FS_IOC_SETFLAGS: usize = 0x4008_6602;
const FS_IMMUTABLE_FL: u32 = 0x10;

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

/// GUID aus der GPT als Text (erste drei Felder little-endian)
pub fn guid_text(g: &[u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
}

/// EFI_LOAD_OPTION: Festplatten-Gerätepfad (GPT-Partition) + Dateipfad, dazu Kernel-Parameter
pub fn load_option(desc: &str, part: u32, start: u64, size: u64, part_guid: &[u8; 16], file: &str, args: &str) -> Vec<u8> {
    let mut dp = vec![0x04, 0x01, 42, 0];
    dp.extend_from_slice(&part.to_le_bytes());
    dp.extend_from_slice(&start.to_le_bytes());
    dp.extend_from_slice(&size.to_le_bytes());
    dp.extend_from_slice(part_guid);
    dp.extend_from_slice(&[0x02, 0x02]); // GPT, GUID-Signatur
    let f = utf16z(file);
    dp.extend_from_slice(&[0x04, 0x04]);
    dp.extend_from_slice(&((4 + f.len()) as u16).to_le_bytes());
    dp.extend_from_slice(&f);
    dp.extend_from_slice(&[0x7f, 0xff, 0x04, 0x00]);
    let mut o = Vec::new();
    o.extend_from_slice(&1u32.to_le_bytes()); // LOAD_OPTION_ACTIVE
    o.extend_from_slice(&(dp.len() as u16).to_le_bytes());
    o.extend_from_slice(&utf16z(desc));
    o.extend_from_slice(&dp);
    // Der EFI-Stub des Kernels liest die Zusatzdaten als UCS-2-Befehlszeile.
    o.extend(args.encode_utf16().flat_map(|u| u.to_le_bytes()));
    o
}

fn path(name: &str) -> String {
    format!("{VARS}/{name}-{GLOBAL}")
}

fn read(name: &str) -> Option<Vec<u8>> {
    std::fs::read(path(name)).ok().filter(|d| d.len() >= 4).map(|d| d[4..].to_vec())
}

/// efivarfs schützt vorhandene Variablen mit dem Immutable-Flag.
fn unlock(p: &str) {
    use std::os::unix::io::AsRawFd;
    let Ok(f) = std::fs::File::open(p) else { return };
    let mut flags: u32 = 0;
    unsafe {
        if lsys::ioctl(f.as_raw_fd(), FS_IOC_GETFLAGS, &mut flags as *mut u32 as usize).is_ok() && flags & FS_IMMUTABLE_FL != 0 {
            flags &= !FS_IMMUTABLE_FL;
            let _ = lsys::ioctl(f.as_raw_fd(), FS_IOC_SETFLAGS, &flags as *const u32 as usize);
        }
    }
}

fn write(name: &str, data: &[u8]) -> Result<(), String> {
    let p = path(name);
    unlock(&p);
    let mut buf = ATTR.to_le_bytes().to_vec();
    buf.extend_from_slice(data);
    // efivarfs verlangt die ganze Variable in einem einzigen write().
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&p).map_err(|e| format!("{name}: {e}"))?;
    let n = f.write(&buf).map_err(|e| format!("{name}: {e}"))?;
    if n != buf.len() {
        return Err(format!("{name}: unvollständig geschrieben"));
    }
    Ok(())
}

/// Beschreibung eines Eintrags (UTF-16 nach Attributen und Pfadlänge)
fn description(opt: &[u8]) -> String {
    let u: Vec<u16> = opt.get(6..).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&u)
}

/// Nummer eines Eintrags mit dieser Beschreibung
fn find_entry(desc: &str) -> (Option<u16>, Vec<u16>) {
    let mut used = Vec::new();
    let mut ours = None;
    if let Ok(rd) = std::fs::read_dir(VARS) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some(num) = n.strip_prefix("Boot").and_then(|r| r.strip_suffix(&format!("-{GLOBAL}"))) else { continue };
            if num.len() != 4 {
                continue;
            }
            let Ok(num) = u16::from_str_radix(num, 16) else { continue };
            used.push(num);
            if read(&format!("Boot{num:04X}")).is_some_and(|d| description(&d) == desc) {
                ours = Some(num);
            }
        }
    }
    (ours, used)
}

/// Eintrag anlegen oder einen gleichnamigen ersetzen, ohne die Reihenfolge zu ändern
pub fn set_entry(opt: &[u8], desc: &str) -> Result<u16, String> {
    let (ours, used) = find_entry(desc);
    let num = ours.or_else(|| (0..0xffffu16).find(|n| !used.contains(n))).ok_or("kein freier Starteintrag")?;
    write(&format!("Boot{num:04X}"), opt)?;
    Ok(num)
}

/// Eintrag anlegen (oder einen alten gleichnamigen ersetzen) und an die erste Stelle setzen.
pub fn install_entry(opt: &[u8], desc: &str) -> Result<u16, String> {
    let num = set_entry(opt, desc)?;
    let mut order: Vec<u16> = read("BootOrder").unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).filter(|&n| n != num).collect();
    order.insert(0, num);
    let bytes: Vec<u8> = order.iter().flat_map(|n| n.to_le_bytes()).collect();
    write("BootOrder", &bytes)?;
    Ok(num)
}

/// Eintrag ersetzen; ein neuer kommt in der Reihenfolge direkt vor `other` (sonst an den Anfang)
pub fn entry_before(opt: &[u8], desc: &str, other: &str) -> Result<u16, String> {
    let num = set_entry(opt, desc)?;
    let order: Vec<u16> = read("BootOrder").unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let new = insert_before(order.clone(), num, find_entry(other).0);
    if new != order {
        let bytes: Vec<u8> = new.iter().flat_map(|n| n.to_le_bytes()).collect();
        write("BootOrder", &bytes)?;
    }
    Ok(num)
}

fn insert_before(mut order: Vec<u16>, num: u16, other: Option<u16>) -> Vec<u16> {
    if !order.contains(&num) {
        let at = other.and_then(|o| order.iter().position(|n| *n == o)).unwrap_or(0);
        order.insert(at, num);
    }
    order
}

pub fn has_entry(desc: &str) -> bool {
    find_entry(desc).0.is_some()
}

const TO_SETUP: u64 = 1; // EFI_OS_INDICATIONS_BOOT_TO_FW_UI

fn bits(name: &str) -> u64 {
    read(name).and_then(|d| d.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0)
}

/// Kann die Firmware nach einem Neustart von selbst ihre Einstellungen öffnen?
pub fn setup_supported() -> bool {
    bits("OsIndicationsSupported") & TO_SETUP != 0
}

/// Beim nächsten Start ins BIOS (einmalig, die Firmware löscht das Bit wieder)
pub fn boot_to_setup() -> Result<(), String> {
    if !setup_supported() {
        return Err("dieses BIOS lässt sich nicht aus dem System heraus öffnen".into());
    }
    write("OsIndications", &(bits("OsIndications") | TO_SETUP).to_le_bytes())
}

/// Nur beim nächsten Start diesen Eintrag nehmen (danach gilt wieder BootOrder)
pub fn boot_next(num: u16) -> Result<(), String> {
    write("BootNext", &num.to_le_bytes())
}

/// Eintrag mit dieser Beschreibung löschen
pub fn remove_entry(desc: &str) {
    if let (Some(num), _) = find_entry(desc) {
        let p = path(&format!("Boot{num:04X}"));
        unlock(&p);
        let _ = std::fs::remove_file(p);
    }
}

/// Ist efivarfs eingehängt? Sonst einhängen.
pub fn ensure_mounted() {
    let mounted = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default().lines().any(|l| l.split(' ').nth(1) == Some(VARS));
    if !mounted && std::path::Path::new(VARS).exists() {
        let _ = lsys::mount("efivarfs", VARS, "efivarfs", 0, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reihenfolge() {
        assert_eq!(insert_before(vec![3, 1, 2], 9, Some(1)), [3, 9, 1, 2]);
        assert_eq!(insert_before(vec![3, 9, 1], 9, Some(3)), [3, 9, 1], "vorhandener bleibt, wo er ist");
        assert_eq!(insert_before(vec![3, 1], 9, None), [9, 3, 1]);
        assert_eq!(insert_before(vec![], 9, Some(4)), [9]);
    }

    #[test]
    fn eintrag() {
        let g = crate::gpt::guid("12345678-9ABC-DEF0-1122-334455667788");
        assert_eq!(guid_text(&g), "12345678-9abc-def0-1122-334455667788");
        let o = load_option("LucentOS", 1, 2048, 1048576, &g, "\\EFI\\LucentOS\\lucent.efi", "x=1");
        assert_eq!(description(&o), "LucentOS");
        let dplen = u16::from_le_bytes([o[4], o[5]]) as usize;
        let dp = &o[6 + 18..6 + 18 + dplen];
        assert_eq!(&dp[dp.len() - 4..], &[0x7f, 0xff, 0x04, 0x00]);
        assert_eq!(&o[6 + 18 + dplen..], &[b'x', 0, b'=', 0, b'1', 0]);
    }
}
