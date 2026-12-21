//! Updates: neuer Kernel (mit dem ganzen System darin) als zweite Datei auf die
//! EFI-Partition, Start einmalig über BootNext. Erst wenn das neue System läuft, bestätigt
//! lucent-init das Update (dann wird es zum Standard). Startet es nicht, nimmt die Firmware
//! beim nächsten Einschalten wieder das alte System.
//!
//! Ein Update besteht aus `lucentos-update.efi` und der Signatur `lucentos-update.efi.sig`
//! (ECDSA P-256 über SHA-256, DER). Der öffentliche Schlüssel steckt im System selbst
//! (/etc/lucent/update-key) – ohne passende Signatur wird nichts installiert.

use crate::{die, efi, grub, is_boot_esp, is_mounted, mount, partitions, read_trim, step, umount, BOOT_NAME, WORK};
use lucent_crypto::sha2::{Hash, Sha256};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

const KEY: &str = "/etc/lucent/update-key";
const UPDATE_DESC: &str = "LucentOS (Update)";
/// Update-Dateien je Architektur (die ARM64-Fassung für den Mac hat ihre eigenen)
pub const FILE: &str = if cfg!(target_arch = "aarch64") { "lucentos-update-arm64.efi" } else { "lucentos-update.efi" };
pub const INFO: &str = if cfg!(target_arch = "aarch64") { "lucentos-update-arm64.txt" } else { "lucentos-update.txt" };

fn cmdline() -> String {
    read_trim("/proc/cmdline")
}

/// Prüft die Signatur; Fehler als Text
pub fn verify(efi: &[u8], sig: &[u8]) -> Result<(), String> {
    let hex = read_trim(KEY);
    if hex.is_empty() {
        return Err("dieses System hat keinen Update-Schlüssel".into());
    }
    let key: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect();
    let (r, s) = lucent_crypto::der::ecdsa_sig(sig).ok_or("Signatur unlesbar")?;
    let hash = Sha256::digest(efi);
    if !lucent_crypto::ec::Curve::p256().verify(&key, &hash, &r, &s) {
        return Err("Signatur passt nicht – Update abgelehnt".into());
    }
    if efi.len() < 1 << 20 || &efi[0..2] != b"MZ" {
        return Err("kein gültiger Kernel".into());
    }
    Ok(())
}

/// Die EFI-Partition des laufenden Systems: (Gerät, Platte, Nummer)
fn boot_esp() -> Option<(String, String, u32)> {
    let rd = std::fs::read_dir("/sys/block").ok()?;
    for e in rd.flatten() {
        let d = e.file_name().to_string_lossy().into_owned();
        for (p, n, name) in partitions(&d) {
            if name == "LucentOS" && is_boot_esp(&p) {
                return Some((p, d, n));
            }
        }
    }
    None
}

/// Start, Größe und GUID einer Partition aus der GPT
fn gpt_entry(disk: &str, number: u32) -> Option<(u64, u64, [u8; 16])> {
    let f = File::open(format!("/dev/{disk}")).ok()?;
    let ss: u64 = read_trim(format!("/sys/block/{disk}/queue/logical_block_size")).parse().unwrap_or(512);
    let mut hdr = vec![0u8; ss as usize];
    f.read_exact_at(&mut hdr, ss).ok()?;
    if &hdr[0..8] != b"EFI PART" {
        return None;
    }
    let lba = u64::from_le_bytes(hdr[72..80].try_into().ok()?);
    let esize = u32::from_le_bytes(hdr[84..88].try_into().ok()?) as u64;
    let mut e = [0u8; 48];
    f.read_exact_at(&mut e, lba * ss + (number as u64 - 1) * esize).ok()?;
    let first = u64::from_le_bytes(e[32..40].try_into().ok()?);
    let last = u64::from_le_bytes(e[40..48].try_into().ok()?);
    let mut g = [0u8; 16];
    g.copy_from_slice(&e[16..32]);
    Some((first, last - first + 1, g))
}

/// GUID der eingehängten Datenpartition (für den Starteintrag)
fn data_guid() -> Option<String> {
    if let Some(g) = cmdline().split_whitespace().find_map(|a| a.strip_prefix("lucent.data=")) {
        return Some(g.to_string());
    }
    let src = read_trim("/proc/self/mounts").lines().find(|l| l.split(' ').nth(1) == Some("/data"))?.split(' ').next()?.trim_start_matches("/dev/").to_string();
    let real = std::fs::canonicalize(format!("/sys/class/block/{src}")).ok()?;
    let disk = real.parent()?.file_name()?.to_string_lossy().into_owned();
    let num: u32 = read_trim(format!("/sys/class/block/{src}/partition")).parse().ok()?;
    gpt_entry(&disk, num).map(|(_, _, g)| efi::guid_text(&g))
}

/// Update holen: Datei, http(s)-Adresse oder (ohne Angabe) von einem USB-Stick
fn fetch(source: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    match source {
        Some("online") => crate::online::download(),
        Some(u) if u.starts_with("http://") || u.starts_with("https://") => {
            step("Update herunterladen");
            let roots = lucent_crypto::x509::Roots::load(lucent_fetch::ROOTS);
            let dir = format!("{WORK}/laden");
            let _ = std::fs::create_dir_all(&dir);
            let (f, s) = (format!("{dir}/u.efi"), format!("{dir}/u.sig"));
            lucent_fetch::download(u, &f, &roots, crate::progress()).unwrap_or_else(|e| die(&format!("Download: {e}")));
            lucent_fetch::download(&format!("{u}.sig"), &s, &roots, |_, _| {}).unwrap_or_else(|e| die(&format!("Signatur: {e}")));
            let r = (std::fs::read(&f).unwrap_or_default(), std::fs::read(&s).unwrap_or_default());
            let _ = std::fs::remove_dir_all(&dir);
            r
        }
        Some(p) => (
            std::fs::read(p).unwrap_or_else(|e| die(&format!("{p}: {e}"))),
            std::fs::read(format!("{p}.sig")).unwrap_or_else(|e| die(&format!("{p}.sig: {e}"))),
        ),
        None => {
            step("Update auf USB-Sticks suchen");
            let src = format!("{WORK}/stick");
            let rd = std::fs::read_dir("/sys/class/block").unwrap_or_else(|_| die("keine Datenträger"));
            let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            for n in names {
                if !Path::new(&format!("/sys/class/block/{n}/partition")).exists() || is_mounted(&src) {
                    continue;
                }
                let _ = std::fs::create_dir_all(&src);
                if lsys::mount(&format!("/dev/{n}"), &src, "vfat", lsys::MS_RDONLY, "").is_err() {
                    continue;
                }
                let f = format!("{src}/{FILE}");
                let found = std::fs::read(&f).ok().zip(std::fs::read(format!("{f}.sig")).ok());
                umount(&src);
                if let Some(r) = found {
                    step(&format!("Update gefunden auf /dev/{n}"));
                    return r;
                }
            }
            die(&format!("kein Update gefunden – „{FILE}“ und „{FILE}.sig“ auf einen USB-Stick (FAT32) kopieren"))
        }
    }
}

pub fn apply(source: Option<&str>) {
    let (efi_data, sig) = fetch(source);
    step("Signatur prüfen");
    if let Err(e) = verify(&efi_data, &sig) {
        die(&e);
    }
    let Some((esp, disk, num)) = boot_esp() else { die("EFI-Partition des laufenden Systems nicht gefunden") };
    let Some((start, size, guid)) = gpt_entry(&disk, num) else { die("Partitionstabelle unlesbar") };
    step("Update auf die EFI-Partition schreiben");
    let dir = format!("{WORK}/efi");
    mount(&format!("/dev/{esp}"), &dir, "vfat", 0);
    let _ = std::fs::create_dir_all(format!("{dir}/EFI/LucentOS"));
    let target = format!("{dir}/EFI/LucentOS/lucent-neu.efi");
    let res = std::fs::write(&target, &efi_data);
    umount(&dir);
    if let Err(e) = res {
        die(&format!("Schreiben: {e} (genug Platz auf der EFI-Partition?)"));
    }
    step("Einmaligen Start des Updates einrichten");
    efi::ensure_mounted();
    let mut args = " lucent.update=1".to_string();
    if let Some(g) = data_guid() {
        args.push_str(&format!(" lucent.data={g}"));
    }
    let opt = efi::load_option(UPDATE_DESC, num, start, size, &guid, "\\EFI\\LucentOS\\lucent-neu.efi", &args);
    let n = efi::set_entry(&opt, UPDATE_DESC).unwrap_or_else(|e| die(&format!("Starteintrag: {e}")));
    efi::boot_next(n).unwrap_or_else(|e| die(&format!("BootNext: {e}")));
    crate::klog(&format!("Update bereit (Boot{n:04X})"));
    // Für die Einstellungen: Update liegt bereit (bis zum Neustart, /run ist flüchtig)
    let _ = std::fs::create_dir_all("/run/lucent");
    let _ = std::fs::write("/run/lucent/update-bereit", "1\n");
    println!("bereit");
}

/// Nach dem erfolgreichen Start des Updates (von lucent-init aufgerufen): neues System
/// wird Standard, das alte bleibt als Rückfall liegen.
pub fn confirm() {
    if !cmdline().split_whitespace().any(|a| a == "lucent.update=1") {
        die("kein Update gestartet");
    }
    let Some((esp, _, _)) = boot_esp() else { die("EFI-Partition nicht gefunden") };
    let dir = format!("{WORK}/efi");
    mount(&format!("/dev/{esp}"), &dir, "vfat", 0);
    let l = format!("{dir}/EFI/LucentOS");
    let ok = Path::new(&format!("{l}/lucent-neu.efi")).exists()
        && (!Path::new(&format!("{l}/lucent.efi")).exists() || std::fs::rename(format!("{l}/lucent.efi"), format!("{l}/lucent-alt.efi")).is_ok())
        && std::fs::rename(format!("{l}/lucent-neu.efi"), format!("{l}/lucent.efi")).is_ok();
    if ok {
        let _ = std::fs::copy(format!("{l}/lucent.efi"), format!("{dir}/EFI/BOOT/{BOOT_NAME}"));
    }
    efi::ensure_mounted();
    if ok && grub::wanted() && grub::installed() {
        menu(&dir);
    }
    umount(&dir);
    efi::remove_entry(UPDATE_DESC);
    if !ok {
        die("Update ließ sich nicht übernehmen");
    }
    crate::klog("Update übernommen");
    println!("übernommen");
}

/// Startmenü auf die eingehängte EFI-Partition; ein Fehler hier darf nie ein Update aufhalten
fn menu(dir: &str) {
    let done = boot_esp().and_then(|(_, disk, num)| gpt_entry(&disk, num).map(|(start, size, guid)| grub::Esp { num, start, size, guid }));
    let r = match done {
        Some(esp) => grub::files(dir, &data_guid().unwrap_or_default()).and_then(|_| grub::entry(&esp)),
        None => Err("EFI-Partition nicht gefunden".into()),
    };
    match r {
        Ok(n) => crate::klog(&format!("Startmenü eingerichtet (Boot{n:04X})")),
        Err(e) => crate::klog(&format!("Startmenü nicht eingerichtet: {e}")),
    }
}

/// `lucent-install startmenue an|aus`
pub fn boot_menu(on: bool) {
    efi::ensure_mounted();
    grub::remember(on).unwrap_or_else(|e| die(&e));
    if on {
        if !grub::wanted() || !grub::installed() {
            die("hier gibt es kein Startmenü (System nicht installiert?)");
        }
        let Some((esp, _, _)) = boot_esp() else { die("EFI-Partition nicht gefunden") };
        let dir = format!("{WORK}/efi");
        mount(&format!("/dev/{esp}"), &dir, "vfat", 0);
        menu(&dir);
        umount(&dir);
    }
    println!("{}", if on { "Startmenü an" } else { "Startmenü aus" });
}

/// Zurück zur vorherigen Fassung (lucent-alt.efi)
pub fn rollback() {
    let Some((esp, _, _)) = boot_esp() else { die("EFI-Partition nicht gefunden") };
    let dir = format!("{WORK}/efi");
    mount(&format!("/dev/{esp}"), &dir, "vfat", 0);
    let l = format!("{dir}/EFI/LucentOS");
    let ok = Path::new(&format!("{l}/lucent-alt.efi")).exists()
        && std::fs::rename(format!("{l}/lucent.efi"), format!("{l}/lucent-tausch.efi")).is_ok()
        && std::fs::rename(format!("{l}/lucent-alt.efi"), format!("{l}/lucent.efi")).is_ok()
        && std::fs::rename(format!("{l}/lucent-tausch.efi"), format!("{l}/lucent-alt.efi")).is_ok();
    if ok {
        let _ = std::fs::copy(format!("{l}/lucent.efi"), format!("{dir}/EFI/BOOT/{BOOT_NAME}"));
    }
    umount(&dir);
    if !ok {
        die("keine vorherige Fassung vorhanden");
    }
    println!("zurückgesetzt – nach dem Neustart läuft die vorherige Fassung");
}
