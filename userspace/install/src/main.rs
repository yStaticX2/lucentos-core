//! lucent-install: LucentOS Core auf eine Festplatte installieren.
//!
//!   lucent-install liste                      Datenträger (Name, Bytes, Modell, Wechseldatenträger, Zustand)
//!   lucent-install auf DISK --ja [--ohne-daten] [--kernel DATEI]
//!
//! Aufbau der Platte: GPT, EFI-Systempartition (FAT32, 512 MiB) mit dem Kernel und
//! Datenpartition „lucent-data“ (ext4, Rest). Das System selbst steckt im Kernel (initramfs),
//! daher gibt es keine Systempartition. Einstellungen, Passwort, WLAN, Dateien und Apps des
//! laufenden Systems werden übernommen, wenn nicht anders gewünscht.
//! Rechte: setuid root. Für Benutzer 1000 gilt das Systempasswort (stdin, geprüft von lucent-init).

mod efi;
mod fat;
mod gpt;
mod grub;
mod update;
mod online;

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

const MIB: u64 = 1 << 20;
/// Standardpfad, den jede UEFI-Firmware ohne Starteintrag lädt
pub(crate) const BOOT_NAME: &str = if cfg!(target_arch = "aarch64") { "BOOTAA64.EFI" } else { "BOOTX64.EFI" };
const ESP_MIB: u64 = 512;
const TEMPLATE: &str = "/usr/share/lucent/data.ext4.zst";
pub(crate) const WORK: &str = "/run/lucent/install";
const BLKRRPART: usize = 0x125F;
const BLKSSZGET: usize = 0x1268;
const BLKGETSIZE64: usize = 0x8008_1272;
const EXT4_IOC_RESIZE_FS: usize = 0x4008_6610;
const SHADOW: [&str; 2] = ["/data/system/shadow", "/run/lucent/shadow"];

/// Zusätzlich ins Kernel-Log (und im Testabbild auf die serielle Konsole)
pub(crate) fn klog(msg: &str) {
    if lsys::geteuid() != 0 {
        return;
    }
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(f, "lucent-install: {msg}");
    }
    if Path::new("/etc/lucent/debug").exists() {
        if let Ok(mut f) = OpenOptions::new().write(true).custom_flags(0o400).open(if cfg!(target_arch = "aarch64") { "/dev/ttyAMA0" } else { "/dev/ttyS0" }) {
            let _ = writeln!(f, "lucent-install: {msg}\r");
        }
    }
}

pub(crate) fn die(msg: &str) -> ! {
    eprintln!("lucent-install: {msg}");
    println!("fehler={msg}");
    klog(&format!("Fehler: {msg}"));
    std::process::exit(1);
}

pub(crate) fn step(msg: &str) {
    println!("schritt={msg}");
    let _ = std::io::stdout().flush();
    klog(msg);
}

/// Fortschritt beim Herunterladen für die Einstellungen: „laden=BYTES/GESAMT;“, höchstens zehnmal je Sekunde
pub(crate) fn progress() -> impl FnMut(u64, Option<u64>) {
    let mut last: Option<std::time::Instant> = None;
    move |done, total| {
        let Some(total) = total.filter(|t| *t > 1 << 20) else { return };
        if done < total && last.is_some_and(|l| l.elapsed().as_millis() < 100) {
            return;
        }
        last = Some(std::time::Instant::now());
        println!("laden={done}/{total};");
        let _ = std::io::stdout().flush();
    }
}

pub(crate) fn read_trim(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

struct Disk {
    name: String,
    bytes: u64,
    model: String,
    removable: bool,
    /// enthält das laufende System oder eingehängte Partitionen
    busy: bool,
}

/// Partitionen einer Platte: (Gerätename, Nummer, Partitionsname)
pub(crate) fn partitions(disk: &str) -> Vec<(String, u32, String)> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(format!("/sys/block/{disk}")) else { return v };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with(disk) {
            continue;
        }
        let ue = read_trim(e.path().join("uevent"));
        let get = |k: &str| ue.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").to_string();
        if let Ok(num) = get("PARTN=").parse() {
            v.push((n, num, get("PARTNAME=")));
        }
    }
    v.sort_by_key(|p| p.1);
    v
}

fn mounted_sources() -> Vec<String> {
    read_trim("/proc/self/mounts").lines().filter_map(|l| l.split(' ').next().map(String::from)).collect()
}

pub(crate) fn is_mounted(target: &str) -> bool {
    read_trim("/proc/self/mounts").lines().any(|l| l.split(' ').nth(1) == Some(target))
}

/// Startmedium als ISO (CD, oder ISO auf einen USB-Stick geschrieben): ISO9660 mit Kennung LUCENTOS
pub(crate) fn is_live_iso(dev: &str) -> bool {
    let Ok(f) = File::open(format!("/dev/{dev}")) else { return false };
    let mut b = [0u8; 72];
    f.read_exact_at(&mut b, 32768).is_ok() && &b[1..6] == b"CD001" && b[40..72].starts_with(b"LUCENTOS")
}

fn disks() -> Vec<Disk> {
    let mounted = mounted_sources();
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/block") else { return v };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if ["loop", "ram", "zram", "sr", "fd", "dm-", "md"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let sectors: u64 = read_trim(e.path().join("size")).parse().unwrap_or(0);
        if sectors == 0 {
            continue;
        }
        let parts = partitions(&name);
        let busy = parts.iter().any(|(p, _, n)| mounted.iter().any(|m| m == &format!("/dev/{p}")) || n == "LucentOS" && is_boot_esp(p))
            || mounted.iter().any(|m| m == &format!("/dev/{name}"))
            || is_live_iso(&name);
        let model = [read_trim(e.path().join("device/model")), read_trim(e.path().join("device/vendor"))].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
        v.push(Disk { name, bytes: sectors * 512, model, removable: read_trim(e.path().join("removable")) == "1", busy });
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// Die EFI-Partition, von der gestartet wurde: auf derselben Platte wie die eingehängte Datenpartition
pub(crate) fn is_boot_esp(part: &str) -> bool {
    let mounted = mounted_sources();
    let Ok(real) = std::fs::canonicalize(format!("/sys/class/block/{part}")) else { return false };
    let Some(disk) = real.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()) else { return false };
    partitions(&disk).iter().any(|(p, _, n)| n == "lucent-data" && mounted.iter().any(|m| m == &format!("/dev/{p}")))
}

fn host_hash() -> Option<String> {
    let hash = SHADOW.iter().find_map(|p| {
        let t = std::fs::read_to_string(p).ok()?;
        t.lines().find_map(|l| l.strip_prefix("lucent:").map(|h| h.trim().to_string()))
    });
    hash.filter(|h| h.starts_with('$'))
}

/// Passwort als erste Zeile auf stdin, geprüft von lucent-init
fn authorize() {
    if host_hash().is_none() {
        return;
    }
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let pw = line.trim_end_matches(['\n', '\r']);
    let req = format!("auth\n{pw}");
    let answer = lsys::request("/run/lucent/init.sock", req.as_bytes(), 5000);
    let mut line = line.into_bytes();
    line.iter_mut().for_each(|b| *b = 0);
    match answer.as_deref() {
        Ok(b"ok") => {}
        Ok(b"wait") => die("zu viele Fehlversuche – bitte kurz warten"),
        Ok(_) => die("Passwort falsch"),
        Err(_) => die("Passwort lässt sich nicht prüfen (lucent-init antwortet nicht)"),
    }
}

pub(crate) fn mount(src: &str, target: &str, fstype: &str, flags: usize) {
    let _ = std::fs::create_dir_all(target);
    if let Err(e) = lsys::mount(src, target, fstype, flags, "") {
        die(&format!("{src} lässt sich nicht einhängen: {e}"));
    }
}

pub(crate) fn umount(target: &str) {
    lsys::sync();
    if lsys::umount(target, 0).is_err() {
        let _ = lsys::umount(target, 2); // MNT_DETACH
    }
}

fn write_all(f: &File, writes: &[(u64, Vec<u8>)], base: u64) {
    for (at, data) in writes {
        if let Err(e) = f.write_all_at(data, base + at) {
            die(&format!("Schreiben fehlgeschlagen: {e}"));
        }
    }
}

/// Wartet, bis der Kernel die neuen Partitionen meldet
fn wait_parts(disk: &str, n: usize) -> Vec<(String, u32, String)> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let p = partitions(disk);
        if p.len() >= n && p.iter().all(|(d, _, _)| Path::new(&format!("/dev/{d}")).exists()) {
            return p;
        }
        if Instant::now() > until {
            die("neue Partitionen erscheinen nicht");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Verzeichnisbaum kopieren (Rechte, Besitzer, Verknüpfungen); bleibt im selben Dateisystem
fn copy_tree(src: &Path, dst: &Path, dev: u64, n: &mut u64) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name();
        if name == "lost+found" {
            continue;
        }
        let from = e.path();
        let to = dst.join(&name);
        let m = std::fs::symlink_metadata(&from)?;
        let ft = m.file_type();
        if ft.is_dir() {
            if m.dev() != dev {
                continue; // eingehängtes Fremdes (z. B. im Container) auslassen
            }
            std::fs::create_dir_all(&to)?;
            copy_tree(&from, &to, dev, n)?;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(&from)?;
            let _ = std::fs::remove_file(&to);
            std::os::unix::fs::symlink(target, &to)?;
        } else if ft.is_file() {
            std::fs::copy(&from, &to)?;
        } else {
            continue;
        }
        let _ = std::os::unix::fs::lchown(&to, Some(m.uid()), Some(m.gid()));
        if !ft.is_symlink() {
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(m.mode() & 0o7777))?;
        }
        *n += 1;
        if *n % 2000 == 0 {
            step(&format!("Daten übernehmen ({n} Dateien)"));
        }
    }
    Ok(())
}

/// Kernel des laufenden Systems: von der EFI-Partition, von der gestartet wurde
fn find_kernel(target: &str) -> String {
    let Ok(rd) = std::fs::read_dir("/sys/block") else { die("keine Datenträger") };
    let mut esps = Vec::new();
    for e in rd.flatten() {
        let d = e.file_name().to_string_lossy().into_owned();
        if d == target {
            continue;
        }
        for (p, _, n) in partitions(&d) {
            if n == "LucentOS" {
                esps.push(p);
            }
        }
    }
    esps.sort_by_key(|p| !is_boot_esp(p));
    let src = format!("{WORK}/quelle");
    for p in esps {
        let _ = std::fs::create_dir_all(&src);
        if lsys::mount(&format!("/dev/{p}"), &src, "vfat", lsys::MS_RDONLY, "").is_ok() {
            let k = format!("{src}/EFI/BOOT/{BOOT_NAME}");
            if Path::new(&k).exists() {
                return k;
            }
            umount(&src);
        }
    }
    // Gestartet von einer ISO: Kernel liegt im ISO9660-Dateisystem
    for e in std::fs::read_dir("/sys/block").into_iter().flatten().flatten() {
        let d = e.file_name().to_string_lossy().into_owned();
        if d == target || !is_live_iso(&d) {
            continue;
        }
        let _ = std::fs::create_dir_all(&src);
        if lsys::mount(&format!("/dev/{d}"), &src, "iso9660", lsys::MS_RDONLY, "").is_ok() {
            let k = format!("{src}/EFI/BOOT/{BOOT_NAME}");
            if Path::new(&k).exists() {
                return k;
            }
            umount(&src);
        }
    }
    die("Kernel des laufenden Systems nicht gefunden (EFI-Partition „LucentOS“ oder ISO)");
}

fn install(disk: &str, keep_data: bool, kernel: Option<String>) {
    let d = disks().into_iter().find(|d| d.name == disk).unwrap_or_else(|| die(&format!("Datenträger {disk} nicht gefunden")));
    if d.busy {
        die(&format!("{disk} wird gerade benutzt (laufendes System oder eingehängt)"));
    }
    if d.bytes < 4 << 30 {
        die("Datenträger zu klein (mindestens 4 GB)");
    }
    let dev = format!("/dev/{disk}");
    let f = OpenOptions::new().read(true).write(true).open(&dev).unwrap_or_else(|e| die(&format!("{dev}: {e}")));
    let fd = f.as_raw_fd();
    let mut ss: u32 = 512;
    let mut bytes: u64 = 0;
    unsafe {
        let _ = lsys::ioctl(fd, BLKSSZGET, &mut ss as *mut u32 as usize);
        let _ = lsys::ioctl(fd, BLKGETSIZE64, &mut bytes as *mut u64 as usize);
    }
    let ss64 = ss as u64;
    let sectors = bytes / ss64;
    let kernel = kernel.unwrap_or_else(|| find_kernel(disk));
    if keep_data && !Path::new(TEMPLATE).exists() {
        die("Vorlage der Datenpartition fehlt");
    }

    step("Partitionstabelle anlegen");
    // Alte Kennungen am Anfang und Ende löschen (GPT-Sicherung, Dateisysteme)
    let zero = vec![0u8; MIB as usize];
    let _ = f.write_all_at(&zero, 0);
    let _ = f.write_all_at(&zero, bytes - MIB);
    let align = MIB / ss64;
    let (_, last_usable) = gpt::usable(ss64, sectors);
    let esp_first = align;
    let esp_last = esp_first + ESP_MIB * align - 1;
    let data_first = esp_last + 1;
    let data_last = (last_usable + 1) / align * align - 1;
    let esp_guid = gpt::random_guid();
    let data_guid = gpt::random_guid();
    let table = gpt::build(
        ss64,
        sectors,
        gpt::random_guid(),
        &[
            gpt::Part { type_guid: gpt::guid(gpt::TYPE_ESP), guid: esp_guid, first: esp_first, last: esp_last, name: "LucentOS".into() },
            gpt::Part { type_guid: gpt::guid(gpt::TYPE_LINUX), guid: data_guid, first: data_first, last: data_last, name: "lucent-data".into() },
        ],
    );
    write_all(&f, &table.writes, 0);
    let _ = f.sync_all();
    // Partitionsanfänge leeren, damit keine alten Dateisysteme erkannt werden
    let _ = f.write_all_at(&zero, esp_first * ss64);
    let _ = f.write_all_at(&zero, data_first * ss64);
    let _ = f.sync_all();
    if let Err(e) = unsafe { lsys::ioctl(fd, BLKRRPART, 0) } {
        die(&format!("Kernel übernimmt die neue Partitionstabelle nicht ({e})"));
    }
    let parts = wait_parts(disk, 2);
    let esp_dev = format!("/dev/{}", parts.iter().find(|p| p.1 == 1).unwrap().0);
    let data_dev = format!("/dev/{}", parts.iter().find(|p| p.1 == 2).unwrap().0);

    step("EFI-Partition formatieren");
    let mut vid = [0u8; 4];
    lucent_crypto::random(&mut vid);
    let w = fat::format(ss, esp_last - esp_first + 1, esp_first, "LUCENTOS", u32::from_le_bytes(vid)).unwrap_or_else(|e| die(&e));
    let ef = OpenOptions::new().write(true).open(&esp_dev).unwrap_or_else(|e| die(&format!("{esp_dev}: {e}")));
    write_all(&ef, &w, 0);
    let _ = ef.sync_all();
    drop(ef);

    step("System kopieren");
    let esp = format!("{WORK}/efi");
    mount(&esp_dev, &esp, "vfat", 0);
    for (dir, name) in [("EFI/BOOT", BOOT_NAME), ("EFI/LucentOS", "lucent.efi")] {
        let _ = std::fs::create_dir_all(format!("{esp}/{dir}"));
        if let Err(e) = std::fs::copy(&kernel, format!("{esp}/{dir}/{name}")) {
            die(&format!("Kernel kopieren: {e}"));
        }
    }
    let menu = grub::wanted() && grub::files(&esp, &efi::guid_text(&data_guid)).map_err(|e| klog(&e)).is_ok();
    umount(&esp);
    let src = format!("{WORK}/quelle");
    if is_mounted(&src) {
        umount(&src);
    }

    step("Datenpartition anlegen");
    {
        let t = File::open(TEMPLATE).unwrap_or_else(|e| die(&format!("{TEMPLATE}: {e}")));
        let mut z = lucent_pack::zstd::Decoder::new(std::io::BufReader::new(t));
        let df = OpenOptions::new().write(true).open(&data_dev).unwrap_or_else(|e| die(&format!("{data_dev}: {e}")));
        let mut buf = vec![0u8; MIB as usize];
        let mut at = 0u64;
        loop {
            let n = z.read(&mut buf).unwrap_or_else(|e| die(&format!("Vorlage: {e}")));
            if n == 0 {
                break;
            }
            // Alles schreiben, auch Nullen: Bitmaps und Journal müssen leer sein, nicht alt.
            df.write_all_at(&buf[..n], at).unwrap_or_else(|e| die(&format!("{data_dev}: {e}")));
            at += n as u64;
        }
        let _ = df.sync_all();
    }
    let data = format!("{WORK}/daten");
    mount(&data_dev, &data, "ext4", lsys::MS_NOATIME);
    let blocks = (data_last - data_first + 1) * ss64 / 4096;
    if let Ok(dir) = File::open(&data) {
        if let Err(e) = unsafe { lsys::ioctl(dir.as_raw_fd(), EXT4_IOC_RESIZE_FS, &blocks as *const u64 as usize) } {
            eprintln!("lucent-install: Dateisystem nicht vergrößert ({e}) – das übernimmt der erste Start");
        }
    }
    if keep_data && is_mounted("/data") {
        step("Daten übernehmen");
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata("/data").map(|m| m.dev()).unwrap_or(0);
        let mut n = 0;
        if let Err(e) = copy_tree(Path::new("/data"), Path::new(&data), dev, &mut n) {
            umount(&data);
            die(&format!("Daten übernehmen: {e}"));
        }
        // Startzähler neu beginnen
        let _ = std::fs::remove_file(format!("{data}/system/starts"));
    }
    umount(&data);

    step("Starteintrag anlegen");
    if !Path::new(efi::VARS).join("BootOrder-8be4df61-93ca-11d2-aa0d-00e098032b8c").exists() && Path::new(efi::VARS).exists() && !is_mounted(efi::VARS) {
        let _ = lsys::mount("efivarfs", efi::VARS, "efivarfs", 0, "");
    }
    let args = format!(" lucent.data={}", efi::guid_text(&data_guid));
    let opt = efi::load_option("LucentOS", 1, esp_first, esp_last - esp_first + 1, &esp_guid, "\\EFI\\LucentOS\\lucent.efi", &args);
    match efi::install_entry(&opt, "LucentOS") {
        Ok(n) => {
            println!("starteintrag=Boot{n:04X}");
            klog(&format!("Starteintrag Boot{n:04X}"));
            if menu {
                match grub::entry(&grub::Esp { num: 1, start: esp_first, size: esp_last - esp_first + 1, guid: esp_guid }) {
                    Ok(n) => klog(&format!("Startmenü eingerichtet (Boot{n:04X})")),
                    Err(e) => klog(&format!("Startmenü nicht eingerichtet: {e}")),
                }
            }
        }
        // Ohne Eintrag startet die Firmware trotzdem über dem Standardpfad \EFI\BOOT
        Err(e) => println!("hinweis=Starteintrag nicht gesetzt ({e}); die Platte startet trotzdem über den Standardpfad"),
    }
    lsys::sync();
    println!("fertig");
    klog("fertig");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("liste") => {
            for d in disks() {
                println!("{}\t{}\t{}\t{}\t{}", d.name, d.bytes, d.model, d.removable as u8, if d.busy { "system" } else { "frei" });
            }
        }
        Some("auf") => {
            let Some(disk) = args.get(1).filter(|d| !d.starts_with('-') && !d.contains('/')) else { die("welcher Datenträger? (lucent-install liste)") };
            if !args.iter().any(|a| a == "--ja") {
                die(&format!("löscht ALLE Daten auf {disk} – zum Bestätigen --ja anhängen"));
            }
            let keep = !args.iter().any(|a| a == "--ohne-daten");
            let kernel = args.iter().position(|a| a == "--kernel").and_then(|i| args.get(i + 1).cloned());
            if lsys::getuid() != 0 {
                if kernel.is_some() {
                    die("--kernel nur für root");
                }
                authorize();
            }
            if lsys::geteuid() != 0 {
                die("braucht Root-Rechte (Datei muss setuid root sein)");
            }
            if lsys::setgid(0).is_err() || lsys::setuid(0).is_err() {
                die("Rechte lassen sich nicht übernehmen");
            }
            let _ = std::fs::create_dir_all(WORK);
            install(disk, keep, kernel);
        }
        Some("pruefen") => {
            if lsys::geteuid() != 0 || lsys::setgid(0).is_err() || lsys::setuid(0).is_err() {
                die("braucht Root-Rechte (Datei muss setuid root sein)");
            }
            online::check(args.iter().any(|a| a == "--still"));
        }
        Some(cmd @ ("zugang" | "quelle")) => {
            if lsys::getuid() != 0 {
                authorize();
            }
            if lsys::geteuid() != 0 || lsys::setgid(0).is_err() || lsys::setuid(0).is_err() {
                die("braucht Root-Rechte (Datei muss setuid root sein)");
            }
            if cmd == "zugang" && args.iter().any(|a| a == "--stick") {
                let _ = std::fs::create_dir_all(WORK);
                online::set_token(&online::token_from_stick());
            } else if cmd == "zugang" {
                // Token als nächste Zeile auf stdin (nicht als Argument: das sähe jeder in /proc)
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
                online::set_token(&line);
            } else {
                online::set_source(args.get(1).map(String::as_str).unwrap_or(""));
            }
            println!("ok");
        }
        // Nur für lucent-init: Neustart ins BIOS vorbereiten; `--geht` prüft nur und merkt es sich
        Some("bios") => {
            if lsys::getuid() != 0 {
                die("nur für lucent-init");
            }
            efi::ensure_mounted();
            if args.iter().any(|a| a == "--geht") {
                if efi::setup_supported() {
                    let _ = std::fs::write("/run/lucent/bios", "1\n");
                }
                return;
            }
            efi::boot_to_setup().unwrap_or_else(|e| die(&e));
        }
        Some(cmd @ ("aktualisieren" | "bestaetigen" | "zurueck" | "startmenue")) => {
            if lsys::getuid() != 0 {
                if cmd == "bestaetigen" {
                    die("nur für lucent-init");
                }
                authorize();
            }
            if lsys::geteuid() != 0 || lsys::setgid(0).is_err() || lsys::setuid(0).is_err() {
                die("braucht Root-Rechte (Datei muss setuid root sein)");
            }
            let _ = std::fs::create_dir_all(WORK);
            match cmd {
                "aktualisieren" => update::apply(args.get(1).map(String::as_str)),
                "bestaetigen" => update::confirm(),
                "startmenue" => match args.get(1).map(String::as_str) {
                    Some("an") => update::boot_menu(true),
                    Some("aus") => update::boot_menu(false),
                    _ => die("startmenue an oder startmenue aus"),
                },
                _ => update::rollback(),
            }
        }
        _ => {
            eprintln!("lucent-install liste | auf DISK --ja [--ohne-daten] | pruefen | aktualisieren [online|DATEI|URL] | zurueck | startmenue an|aus | zugang (Token auf stdin) | quelle [URL]");
            std::process::exit(2);
        }
    }
}
