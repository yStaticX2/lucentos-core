//! Laufwerke einrichten: Partitionen anlegen, löschen, formatieren, vergrößern und Abbilder auf
//! USB-Sticks schreiben. Die Oberfläche dazu ist `lucent-apps laufwerke`.
//!
//! Läuft als root im Arch-Container, denn dort liegen die Werkzeuge. Bevor etwas geändert wird:
//! 1. Das Passwort stimmt (`authorize`).
//! 2. Das Laufwerk ist noch dasselbe wie in der Anzeige (`stamp`) – ein umgesteckter Stick
//!    kann sonst den Namen eines anderen bekommen.
//! 3. Es ist nicht das Laufwerk, auf dem VitreOS läuft (`system`), und nichts darauf ist in
//!    Benutzung. Das prüft am Ende der Kernel selbst (`O_EXCL`), nicht nur unsere Liste.

use lucent_ui::json::Json;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Res<T = ()> = Result<T, String>;

const MIB: u64 = 1 << 20;
const MEDIA: &str = "/run/media/";

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Part {
    pub name: String,
    /// 0 = das ganze Laufwerk trägt ein Dateisystem, ohne Partitionen
    pub num: u32,
    pub start: u64,
    pub size: u64,
    pub fs: String,
    pub label: String,
    pub mount: String,
    /// Kleinste mögliche Größe (nur ext4), 0 = unbekannt
    pub least: u64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disk {
    pub name: String,
    pub size: u64,
    pub model: String,
    pub bus: String,
    pub removable: bool,
    pub readonly: bool,
    /// gpt, dos oder leer
    pub table: String,
    pub sector: u64,
    pub system: bool,
    pub parts: Vec<Part>,
    pub stamp: String,
}

// ---------------------------------------------------------------------- Lesen

fn num(j: &Json, k: &str) -> u64 {
    match j.get(k) {
        Some(Json::Num(n)) => *n as u64,
        Some(Json::Str(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn flag(j: &Json, k: &str) -> bool {
    matches!(j.get(k), Some(Json::Bool(true))) || j.str(k) == Some("1")
}

/// Text ohne Zeichen, die unsere Zeilen zerlegen würden
fn text(j: &Json, k: &str) -> String {
    j.str(k).unwrap_or("").chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// Einhängepunkte: (Gerätenummer, Ort). `\040` und Verwandte zurückwandeln
fn mounts(info: &str) -> Vec<(String, String)> {
    let plain = |s: &str| s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\");
    info.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            Some((f.get(2)?.to_string(), plain(f.get(4)?)))
        })
        .collect()
}

/// Ausgabe von lsblk auswerten. `mounts` aus dem Grundsystem, `busy` = Auslagerung und Verbünde
fn parse(json: &str, mounts: &[(String, String)], busy: &[String]) -> Vec<Disk> {
    let Ok(j) = Json::parse(json) else { return Vec::new() };
    let mut v = Vec::new();
    for d in j.get("blockdevices").map(|x| x.arr()).unwrap_or(&[]) {
        let name = text(d, "name");
        let size = num(d, "size");
        if d.str("type") != Some("disk") || size == 0 || ["loop", "ram", "zram", "sr", "fd", "md", "dm-"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let at = |j: &Json| -> Vec<String> { mounts.iter().filter(|m| Some(m.0.as_str()) == j.str("maj:min")).map(|m| m.1.clone()).collect() };
        // Alles, was außerhalb von /run/media hängt, gehört zum laufenden System
        let mut system = false;
        let mut look = |j: &Json| {
            let m = at(j);
            system |= m.iter().any(|p| !p.starts_with(MEDIA)) || busy.contains(&text(j, "name"));
            // Darüber liegt noch etwas (LVM, Verschlüsselung, Verbund)
            system |= j.str("type") == Some("part") && !j.get("children").map(|c| c.arr()).unwrap_or(&[]).is_empty();
            m.into_iter().next().unwrap_or_default()
        };
        let whole = look(d);
        let part = |j: &Json, num_: u32, mount: String| Part { name: text(j, "name"), num: num_, start: num(j, "start") * 512, size: num(j, "size"), fs: if text(j, "fstype").is_empty() && text(j, "parttype").eq_ignore_ascii_case(MSR) { "msr".into() } else { text(j, "fstype") }, label: text(j, "label"), mount, least: 0 };
        let mut parts: Vec<Part> = Vec::new();
        let mut stacked = false;
        for (i, c) in d.get("children").map(|c| c.arr()).unwrap_or(&[]).iter().enumerate() {
            let m = look(c);
            if c.str("type") == Some("part") {
                let n = number(&name, &text(c, "name")).unwrap_or(i as u32 + 1);
                parts.push(part(c, n, m));
            } else {
                stacked = true;
            }
        }
        system |= stacked;
        let table = text(d, "pttype");
        if parts.is_empty() && !text(d, "fstype").is_empty() {
            parts.push(part(d, 0, whole));
        }
        parts.sort_by_key(|p| p.start);
        let maker = [text(d, "vendor"), text(d, "model")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let mut disk = Disk { name, size, model: maker, bus: text(d, "tran"), removable: flag(d, "rm") || flag(d, "hotplug"), readonly: flag(d, "ro"), table, sector: num(d, "log-sec").max(512), system, parts, stamp: String::new() };
        disk.stamp = stamp(&disk, &text(d, "serial"));
        v.push(disk);
    }
    v
}

/// Nummer aus „sdb3“ oder „nvme0n1p3“
fn number(disk: &str, part: &str) -> Option<u32> {
    part.strip_prefix(disk)?.trim_start_matches('p').parse().ok()
}

/// Fingerabdruck von Gerät und Aufteilung. Ob etwas eingehängt ist, zählt nicht dazu
fn stamp(d: &Disk, serial: &str) -> String {
    let mut t = format!("{}|{}|{}|{serial}|{}", d.name, d.size, d.model, d.table);
    for p in &d.parts {
        t.push_str(&format!("|{},{},{},{},{}", p.num, p.start, p.size, p.fs, p.label));
    }
    let h = t.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

fn read_disks() -> Res<Vec<Disk>> {
    let j = go("lsblk", &["-J", "-b", "-o", "NAME,TYPE,SIZE,FSTYPE,LABEL,PTTYPE,START,LOG-SEC,RM,RO,TRAN,MODEL,SERIAL,VENDOR,HOTPLUG,MAJ:MIN,PARTTYPE"], None)?;
    // Was das Grundsystem eingehängt hat, steht bei PID 1; hier im Container ist weniger zu sehen
    let host = std::fs::read_to_string("/proc/1/mountinfo").map_err(|e| format!("Einhängepunkte nicht lesbar: {e}"))?;
    let mut all = mounts(&host);
    all.extend(mounts(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()));
    let swaps = std::fs::read_to_string("/proc/swaps").unwrap_or_default();
    let mut busy: Vec<String> = swaps.lines().filter_map(|l| l.split_whitespace().next()?.strip_prefix("/dev/").map(String::from)).collect();
    for e in std::fs::read_dir("/sys/class/block").into_iter().flatten().flatten() {
        if std::fs::read_dir(e.path().join("holders")).is_ok_and(|mut h| h.next().is_some()) {
            busy.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    let mut v = parse(&j, &all, &busy);
    if !v.iter().any(|d| d.system) {
        // Ohne erkanntes Systemlaufwerk wäre der wichtigste Schutz blind
        v.iter_mut().filter(|d| !d.removable).for_each(|d| d.system = true);
    }
    Ok(v)
}

/// Belegter Platz eines ext4 aus seinem Kopf, dazu etwas Luft
fn least(dump: &str) -> u64 {
    let get = |k: &str| dump.lines().find_map(|l| l.strip_prefix(k)?.trim().parse::<u64>().ok());
    match (get("Block count:"), get("Free blocks:"), get("Block size:")) {
        (Some(all), Some(free), Some(size)) => {
            let used = all.saturating_sub(free) * size;
            (used + used / 8 + 64 * MIB).div_ceil(MIB) * MIB
        }
        _ => 0,
    }
}

/// Eine Zeile je Laufwerk und Partition, Felder mit Tabulator getrennt
fn print(v: &[Disk]) -> String {
    let mut t = String::new();
    for d in v {
        let b = |x: bool| x as u8;
        t.push_str(&format!("disk\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", d.name, d.size, d.model, d.bus, b(d.removable), b(d.readonly), d.table, d.sector, b(d.system), d.stamp));
        for p in &d.parts {
            t.push_str(&format!("part\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", p.name, p.num, p.start, p.size, p.fs, p.label, p.mount, p.least));
        }
    }
    t
}

// ---------------------------------------------------------------------- Werkzeuge

/// Programm ausführen; bei Fehlern die letzte Zeile seiner Meldung
fn go(prog: &str, args: &[&str], input: Option<&str>) -> Res<String> {
    let mut c = Command::new(prog);
    c.args(args).env_clear().env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin:/usr/sbin").env("LANG", "C.UTF-8").env("LC_ALL", "C.UTF-8");
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("{prog}: {e}"))?;
    if let (Some(t), Some(mut i)) = (input, child.stdin.take()) {
        i.write_all(t.as_bytes()).map_err(|e| format!("{prog}: {e}"))?;
    }
    let o = child.wait_with_output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
    }
    let e = String::from_utf8_lossy(&o.stderr);
    let l = e.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("unbekannter Fehler").trim();
    Err(if l.starts_with(prog) { l.into() } else { format!("{prog}: {l}") })
}

fn step(s: &str) {
    // Die Oberfläche kann schon zu sein: dann einfach weiterarbeiten
    let _ = writeln!(std::io::stdout(), "schritt\t{s}");
}

fn percent(n: u64) {
    let _ = writeln!(std::io::stdout(), "prozent\t{n}");
}

/// Dateisystem: Kennung, Werkzeug, Paket, Art in GPT und MBR
struct Fs {
    id: &'static str,
    make: &'static str,
    rename: &'static str,
    package: &'static str,
    gpt: &'static str,
    mbr: &'static str,
    /// Längster Name
    name: usize,
    least: u64,
}

const DATA: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const EFI: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
/// Kleine Partition ohne Dateisystem, die Windows auf GPT-Laufwerken verlangt
const MSR: &str = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE";
const LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const SYSTEMS: [Fs; 4] = [
    Fs { id: "exfat", make: "mkfs.exfat", rename: "exfatlabel", package: "exfatprogs", gpt: DATA, mbr: "7", name: 11, least: 8 * MIB },
    Fs { id: "vfat", make: "mkfs.fat", rename: "fatlabel", package: "dosfstools", gpt: DATA, mbr: "c", name: 11, least: 40 * MIB },
    Fs { id: "ntfs", make: "mkfs.ntfs", rename: "ntfslabel", package: "ntfsprogs", gpt: DATA, mbr: "7", name: 32, least: 8 * MIB },
    Fs { id: "ext4", make: "mkfs.ext4", rename: "e2label", package: "e2fsprogs", gpt: LINUX, mbr: "83", name: 16, least: 16 * MIB },
];

fn system(id: &str) -> Res<&'static Fs> {
    SYSTEMS.iter().find(|f| f.id == id).ok_or(format!("„{id}“ kann hier nicht angelegt werden"))
}

/// Name des Dateisystems prüfen; FAT kennt nur Großbuchstaben ohne Umlaute
fn label(f: &Fs, name: &str) -> Res<String> {
    let n = name.trim();
    let n = if f.id == "vfat" { n.to_ascii_uppercase() } else { n.to_string() };
    if n.starts_with('-') || !n.chars().all(|c| c.is_alphanumeric() || " _-.".contains(c)) {
        return Err("Im Namen gehen nur Buchstaben, Ziffern, Leerzeichen, Punkt, _ und -".into());
    }
    if f.id == "vfat" && !n.is_ascii() {
        return Err("FAT32 erlaubt im Namen keine Umlaute".into());
    }
    let long = if f.id == "ext4" { n.len() } else { n.chars().count() };
    if long > f.name {
        return Err(format!("Der Name ist zu lang, höchstens {} Zeichen", f.name));
    }
    Ok(n)
}

/// Fehlt ein Werkzeug, kommt es aus den Paketquellen von Arch
fn need(prog: &str, package: &str) -> Res {
    if Path::new("/usr/bin").join(prog).exists() {
        return Ok(());
    }
    step(&format!("Installiere {package}"));
    let _ = go("pacman", &["-S", "--needed", "--noconfirm", package], None).map_err(|e| eprintln!("{e}"));
    if Path::new("/usr/bin").join(prog).exists() { Ok(()) } else { Err(format!("„{package}“ lässt sich nicht installieren – einmal „lucent-box aktualisieren“ ausführen und noch einmal versuchen")) }
}

/// Partition frisch formatieren
fn format(dev: &str, f: &Fs, name: &str, owner: (u32, u32)) -> Res {
    step("Formatiere");
    // Reste eines früheren Dateisystems verwirren sonst die Erkennung
    go("wipefs", &["-a", dev], None)?;
    let own = format!("root_owner={}:{}", owner.0, owner.1);
    let mut a: Vec<&str> = match f.id {
        "exfat" => vec![],
        "vfat" => vec!["-F", "32"],
        "ntfs" => vec!["-Q", "-F"],
        // Ohne den Besitzer dürfte nur root darauf schreiben
        _ => vec!["-q", "-F", "-E", &own],
    };
    if !name.is_empty() {
        a.extend([if f.id == "vfat" { "-n" } else { "-L" }, name]);
    }
    a.push(dev);
    go(f.make, &a, None).map(|_| ())
}

/// Neue, leere Aufteilung
fn new_table(disk: &str, kind: &str) -> Res {
    if !matches!(kind, "gpt" | "dos") {
        return Err("unbekannte Partitionstabelle".into());
    }
    step("Lege Partitionstabelle an");
    go("sfdisk", &["--wipe", "always", "--wipe-partitions", "always", disk], Some(&format!("label: {kind}\n"))).map(|_| ())
}

/// Aufteilung laut sfdisk: Gerät, Anfang, Größe in Bytes
fn table(disk: &str, sector: u64) -> Res<Vec<(String, u64, u64)>> {
    let j = Json::parse(&go("sfdisk", &["-J", disk], None)?)?;
    let t = j.get("partitiontable").ok_or("keine Partitionstabelle")?;
    Ok(t.get("partitions").map(|p| p.arr()).unwrap_or(&[]).iter().map(|p| (text(p, "node"), num(p, "start") * sector, num(p, "size") * sector)).collect())
}

/// Partition in freien Platz setzen, an 1 MiB ausgerichtet. Antwort: ihr Gerät
fn add(d: &Disk, disk: &str, start: u64, size: u64, f: &Fs) -> Res<String> {
    let from = start.max(MIB).div_ceil(MIB) * MIB;
    // Am Ende von GPT liegt eine Kopie der Tabelle
    let end = (start + size).min(d.size - if d.table == "gpt" { MIB } else { 0 }) / MIB * MIB;
    if end <= from || end - from < f.least {
        return Err("Der Platz reicht für dieses Dateisystem nicht".into());
    }
    if d.parts.iter().any(|p| p.num == 0 || from < p.start + p.size && end > p.start) {
        return Err("Dort liegt schon eine Partition".into());
    }
    step("Lege Partition an");
    let kind = if d.table == "gpt" { f.gpt } else { f.mbr };
    let line = format!("start={}, size={}, type={kind}\n", from / d.sector, (end - from) / d.sector);
    go("sfdisk", &["--append", "--wipe-partitions", "always", disk], Some(&line))?;
    table(disk, d.sector)?.into_iter().find(|p| p.1 == from).map(|p| p.0).ok_or("Die neue Partition fehlt in der Tabelle".into())
}

/// Alles, was der Windows-Installer erwartet, in einem Zug: EFI zum Starten, die reservierte
/// Partition und den Platz für Windows. Was auf dem Laufwerk schon da ist, bleibt und zählt mit.
/// Antwort: Geräte der EFI-Partition (falls neu) und der Windows-Partition mit ihren Größen
#[allow(clippy::type_complexity)]
fn add_windows(d: &Disk, disk: &str, start: u64, size: u64) -> Res<(Option<(String, u64)>, (String, u64))> {
    if d.table != "gpt" {
        return Err("Windows braucht ein Laufwerk mit GPT – zuerst „Neu einrichten“".into());
    }
    let j = Json::parse(&go("sfdisk", &["-J", disk], None)?)?;
    let kinds: Vec<String> = j.get("partitiontable").and_then(|t| t.get("partitions")).map(|p| p.arr()).unwrap_or(&[]).iter().map(|p| text(p, "type").to_uppercase()).collect();
    let has = |k: &str| kinds.iter().any(|x| x == k);
    let mut at = start.max(MIB).div_ceil(MIB) * MIB;
    let end = (start + size).min(d.size - MIB) / MIB * MIB;
    let extra = if has(EFI) { 0 } else { 300 * MIB } + if has(MSR) { 0 } else { 16 * MIB };
    if end < at + extra + SYSTEMS[2].least {
        return Err("Der Platz reicht für Windows nicht".into());
    }
    if d.parts.iter().any(|p| p.num == 0 || at < p.start + p.size && end > p.start) {
        return Err("Dort liegt schon eine Partition".into());
    }
    step("Lege Partitionen für Windows an");
    let mut lines = String::new();
    let mut efi = None;
    for (kind, len) in [(EFI, 300 * MIB), (MSR, 16 * MIB)] {
        if !has(kind) {
            lines.push_str(&format!("start={}, size={}, type={kind}\n", at / d.sector, len / d.sector));
            if kind == EFI {
                efi = Some(at);
            }
            at += len;
        }
    }
    lines.push_str(&format!("start={}, size={}, type={DATA}\n", at / d.sector, (end - at) / d.sector));
    go("sfdisk", &["--append", "--wipe-partitions", "always", disk], Some(&lines))?;
    let t = table(disk, d.sector)?;
    let find = |from: u64| t.iter().find(|p| p.1 == from).map(|p| (p.0.clone(), p.2)).ok_or("Die neue Partition fehlt in der Tabelle".to_string());
    Ok((efi.map(find).transpose()?, find(at)?))
}

/// ext4 und seine Partition auf eine neue Größe bringen
fn resize(d: &Disk, disk: &str, p: &Part, dev: &str, to: u64, settle: impl Fn(u64) -> Res) -> Res {
    if p.fs != "ext4" {
        return Err("Die Größe lässt sich nur bei ext4 ändern".into());
    }
    let to = to / MIB * MIB;
    let limit = d.parts.iter().filter(|o| o.start > p.start).map(|o| o.start).min().unwrap_or(d.size - if d.table == "gpt" { MIB } else { 0 });
    if to < SYSTEMS[3].least || p.start + to > limit {
        return Err("Diese Größe geht nicht".into());
    }
    step("Prüfe Dateisystem");
    // 1 = Kleinigkeiten behoben, das ist in Ordnung
    let st = Command::new("e2fsck").args(["-f", "-p", dev]).env("LANG", "C.UTF-8").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| e.to_string())?;
    if !matches!(st.code(), Some(0 | 1)) {
        return Err("Das Dateisystem hat Fehler – so lässt es sich nicht sicher ändern".into());
    }
    let cut = || {
        go("sfdisk", &["-N", &p.num.to_string(), disk], Some(&format!("start={}, size={}\n", p.start / d.sector, to / d.sector)))?;
        settle(to)
    };
    if to < p.size {
        // Erst das Dateisystem, dann die Grenze: Umgekehrt wären Daten abgeschnitten
        step("Verkleinere Dateisystem");
        go("resize2fs", &[dev, &format!("{}K", to / 1024)], None).map_err(|e| format!("Verkleinern geht nicht: {e}"))?;
        step("Verkleinere Partition");
        cut()
    } else {
        step("Vergrößere Partition");
        cut()?;
        step("Vergrößere Dateisystem");
        go("resize2fs", &[dev], None).map(|_| ())
    }
}

/// Startet das Abbild, wenn man es Byte für Byte auf einen Stick kopiert?
fn bootable(image: &Path) -> Res<bool> {
    let mut head = [0u8; 512];
    std::fs::File::open(image).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| format!("Das Abbild lässt sich nicht lesen: {e}"))?;
    Ok(head[510..] == [0x55, 0xAA])
}

/// Inhalt einer Windows-ISO: Datei mit dem System, ihre Größe und die Größe von allem
#[derive(Debug, PartialEq)]
struct Windows {
    system: String,
    size: u64,
    total: u64,
}

/// Liste von `7z l -slt` auswerten. None = keine Windows-ISO
fn windows(list: &str) -> Option<Windows> {
    let (mut path, mut total, mut boots, mut system) = (String::new(), 0, false, None);
    for l in list.lines() {
        if let Some(p) = l.strip_prefix("Path = ") {
            path = p.into();
            boots |= path.eq_ignore_ascii_case("efi/boot/bootx64.efi");
        } else if let Some(n) = l.strip_prefix("Size = ").and_then(|n| n.parse::<u64>().ok()) {
            total += n;
            if ["sources/install.wim", "sources/install.esd"].iter().any(|s| path.eq_ignore_ascii_case(s)) {
                system = Some((path.clone(), n));
            }
        }
    }
    let (system, size) = system.filter(|_| boots)?;
    Some(Windows { system, size, total })
}

/// FAT32 kann keine größeren Dateien
const FAT_MOST: u64 = (4 << 30) - 1;

/// Dateien der Windows-ISO in den eingehängten Stick legen. Den Starter von UEFI gibt es nur für
/// FAT32; deshalb wird ein zu großes `install.wim` zerlegt – das Windows-Setup kennt das (`.swm`).
fn copy_windows(image: &Path, w: &Windows, to: &Path, spare: &Path, most: u64, split: &str) -> Res {
    let iso = image.to_str().ok_or("Der Name des Abbilds hat ungültige Zeichen")?;
    let big = w.size > most;
    if big && !w.system.to_lowercase().ends_with(".wim") {
        return Err("Die Systemdatei dieser ISO (install.esd) ist zu groß für FAT32 und lässt sich nicht zerlegen – bitte die ISO direkt von Microsoft laden".into());
    }
    step("Kopiere Windows auf den Stick");
    let (out, skip) = (format!("-o{}", to.display()), format!("-x!{}", w.system));
    let mut a = vec!["x", "-y", "-bd", &out];
    if big {
        a.push(&skip);
    }
    a.extend(["--", iso]);
    go("7z", &a, None)?;
    if !big {
        return Ok(());
    }
    if lsys::disk_space(&spare.to_string_lossy()).is_none_or(|s| s.0 < w.size + 512 * MIB) {
        return Err(format!("Zum Zerlegen braucht es auf dem Systemlaufwerk {} GB freien Platz", w.size.div_ceil(1_000_000_000) + 1));
    }
    step("Entpacke Windows");
    go("7z", &["e", "-y", "-bd", &format!("-o{}", spare.display()), "--", iso, &w.system], None)?;
    let name = w.system.rsplit('/').next().unwrap_or("install.wim");
    let parts = to.join(&w.system).with_extension("swm");
    step("Zerlege Windows für FAT32");
    let r = go(split, &["split", &spare.join(name).to_string_lossy(), &parts.to_string_lossy(), &(most / 1_050_000).max(1).to_string()], None);
    let _ = std::fs::remove_file(spare.join(name));
    r.map(|_| ())
}

/// Startfähiger Installationsstick aus einer Windows-ISO
fn windows_stick(d: &Disk, disk: &str, image: &Path, owner: (u32, u32)) -> Res {
    need("7z", "7zip")?;
    need("mkfs.fat", "dosfstools")?;
    need("wimlib-imagex", "wimlib")?;
    let list = go("7z", &["l", "-slt", "--", image.to_str().ok_or("Der Name des Abbilds hat ungültige Zeichen")?], None)?;
    let w = windows(&list).ok_or("Von diesem Abbild kann kein PC starten, und eine Windows-ISO (64 Bit) ist es auch nicht")?;
    if w.total + w.total / 50 + 64 * MIB > d.size {
        return Err("Der Stick ist für dieses Windows zu klein".into());
    }
    let node = {
        new_table(disk, "dos")?;
        settle(disk, None)?;
        let empty = Disk { table: "dos".into(), parts: Vec::new(), ..d.clone() };
        // 32 GB reichen, und manche Mainboards starten nicht von größeren FAT32-Partitionen
        let node = add(&empty, disk, 0, d.size.min(32_000_000_000), &SYSTEMS[1])?;
        let len = table(disk, d.sector)?.into_iter().find(|p| p.0 == node).map(|p| p.2).unwrap_or(0);
        settle(disk, Some((&node, len)))?;
        exclusive(&node)?;
        format(&node, &SYSTEMS[1], "WINDOWS", owner)?;
        node
    };
    // /var/tmp liegt auf der Platte, /tmp im Arbeitsspeicher
    let work = PathBuf::from(format!("/var/tmp/lucent-windows-{}", std::process::id()));
    let (to, spare) = (work.join("stick"), work.join("platz"));
    std::fs::DirBuilder::new().create(&work).and_then(|_| std::fs::create_dir(&to)).and_then(|_| std::fs::create_dir(&spare)).map_err(|e| format!("Arbeitsordner: {e}"))?;
    let r = (|| {
        lsys::mount(&node, &to.to_string_lossy(), "vfat", lsys::MS_NOSUID | lsys::MS_NODEV | lsys::MS_NOEXEC, "utf8").map_err(|e| format!("Der Stick lässt sich nicht einhängen: {e}"))?;
        // Fortschritt aus dem Zähler des Kernels: was wirklich auf dem Stick angekommen ist
        let stat = format!("/sys/class/block/{}/stat", d.name);
        let written = move || std::fs::read_to_string(&stat).ok().and_then(|t| t.split_whitespace().nth(6)?.parse::<u64>().ok()).unwrap_or(0) * 512;
        let (from, total) = (written(), w.total.max(1));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ended = stop.clone();
        let shown = std::thread::spawn(move || {
            while !ended.load(std::sync::atomic::Ordering::Relaxed) {
                percent((written().saturating_sub(from) * 100 / total).min(99));
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let r = copy_windows(image, &w, &to, &spare, FAT_MOST, "wimlib-imagex");
        if r.is_ok() {
            step("Schreibe alles auf den Stick");
        }
        // Aushängen wartet, bis alles geschrieben ist
        lsys::sync();
        let u = lsys::umount(&to.to_string_lossy(), 0).map_err(|e| format!("Der Stick lässt sich nicht aushängen: {e}"));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = shown.join();
        r.and(u.map(|_| ()))
    })();
    // Nur Leeres und die eigene Zwischendatei entfernen – nie in einen eingehängten Stick hinein
    let _ = std::fs::remove_file(spare.join(w.system.rsplit('/').next().unwrap_or("install.wim")));
    for p in [&spare, &to, &work] {
        let _ = std::fs::remove_dir(p);
    }
    r
}

/// Startfähiges Abbild (.iso, .img) auf das ganze Laufwerk schreiben und nachlesen
fn write_image(disk: &str, size: u64, image: &Path) -> Res {
    let mut src = std::fs::File::open(image).map_err(|e| format!("Das Abbild lässt sich nicht öffnen: {e}"))?;
    let md = src.metadata().map_err(|e| e.to_string())?;
    let total = md.len();
    if !md.is_file() || total < 512 {
        return Err("Das ist kein Abbild".into());
    }
    if total > size {
        return Err("Das Abbild ist größer als das Laufwerk".into());
    }
    if !bootable(image)? {
        return Err("Von diesem Abbild kann kein PC starten".into());
    }
    step("Schreibe Abbild");
    go("wipefs", &["-a", disk], None)?;
    let fail = |e: std::io::Error| format!("Schreiben fehlgeschlagen: {e}");
    let mut out = std::fs::OpenOptions::new().write(true).open(disk).map_err(fail)?;
    let mut buf = vec![0u8; 4 << 20];
    let mut done = 0u64;
    let mut last = u64::MAX;
    let mut show = |n: u64| {
        if n != last {
            percent(n);
            last = n;
        }
    };
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("Abbild nicht lesbar: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(fail)?;
        done += n as u64;
        // Regelmäßig wirklich auf den Stick: sonst steht die Anzeige sofort auf 100 %
        if done % (32 << 20) == 0 {
            out.sync_data().map_err(fail)?;
        }
        show(done * 60 / total);
    }
    if done != total {
        return Err("Das Abbild hat sich währenddessen verändert".into());
    }
    out.sync_all().map_err(fail)?;
    drop(out);
    step("Prüfe Geschriebenes");
    src.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    // Am Zwischenspeicher vorbei lesen, damit wirklich der Stick antwortet
    let mut dd = Command::new("dd").arg(format!("if={disk}")).args(["bs=4M", "iflag=direct"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("dd: {e}"))?;
    let mut back = dd.stdout.take().ok_or("dd ohne Ausgabe")?;
    let mut other = vec![0u8; buf.len()];
    let mut seen = 0;
    let same = loop {
        let n = ((total - seen) as usize).min(buf.len());
        if n == 0 {
            break true;
        }
        if src.read_exact(&mut buf[..n]).is_err() || back.read_exact(&mut other[..n]).is_err() || buf[..n] != other[..n] {
            break false;
        }
        seen += n as u64;
        show(60 + seen * 40 / total);
    };
    drop(back);
    let _ = dd.kill();
    let _ = dd.wait();
    if same { Ok(()) } else { Err("Das Laufwerk gibt andere Daten zurück, als geschrieben wurden – es ist wahrscheinlich defekt".into()) }
}

// ---------------------------------------------------------------------- Ablauf

/// Alles Eingehängte des Laufwerks auswerfen lassen und warten, bis es frei ist
fn release(d: &Disk) -> Res {
    let used: Vec<&Part> = d.parts.iter().filter(|p| !p.mount.is_empty()).collect();
    if used.is_empty() {
        return Ok(());
    }
    step("Werfe Laufwerk aus");
    for p in &used {
        tell(&p.name);
    }
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(150));
        let now = read_disks()?;
        if now.iter().find(|x| x.name == d.name).is_some_and(|x| x.parts.iter().all(|p| p.mount.is_empty())) {
            return Ok(());
        }
    }
    Err("Das Laufwerk wird noch benutzt – bitte erst Programme und Dateifenster schließen".into())
}

/// lucent-init wirft aus und schreibt danach seine Liste neu (auch, wenn nichts eingehängt war)
fn tell(dev: &str) {
    if let Ok(s) = std::os::unix::net::UnixDatagram::unbound() {
        let _ = s.send_to(format!("auswerfen {dev}").as_bytes(), "/run/lucent/init.sock");
    }
}

/// Der Kernel gibt ein Gerät nur dann allein heraus, wenn es nirgends eingehängt ist
fn exclusive(dev: &str) -> Res {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    const O_EXCL: i32 = 0o200;
    // Die Oberfläche liest neue Geräte kurz an: mehrmals versuchen
    let mut last = String::new();
    for _ in 0..20 {
        match std::fs::OpenOptions::new().read(true).write(true).custom_flags(O_EXCL).open(dev) {
            Ok(f) if f.metadata().is_ok_and(|m| m.file_type().is_block_device()) => return Ok(()),
            Ok(_) => return Err(format!("{dev} ist kein Laufwerk")),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("Das Laufwerk ist in Benutzung ({last})"))
}

/// Warten, bis der Kernel die neue Aufteilung kennt
fn settle(disk: &str, part: Option<(&str, u64)>) -> Res {
    let since = Instant::now();
    loop {
        let ready = match part {
            None => true,
            Some((dev, size)) => {
                let n = dev.trim_start_matches("/dev/");
                let has = std::fs::read_to_string(format!("/sys/class/block/{n}/size")).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0) * 512;
                Path::new(dev).exists() && has == size
            }
        };
        if ready && part.is_some() {
            return Ok(());
        }
        let read = go("blockdev", &["--rereadpt", disk], None);
        if part.is_none() && read.is_ok() {
            return Ok(());
        }
        if since.elapsed() > Duration::from_secs(8) {
            return Err("Der Kernel übernimmt die neue Aufteilung nicht – Laufwerk abziehen und neu einstecken".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Darunter bricht der Installer ab (Windows 10: 32 GB, Windows 11: 64 GB)
fn enough(size: u64) -> Res {
    if size < 32_000_000_000 { Err("Windows braucht mindestens 32 GB, Windows 11 sogar 64 GB".into()) } else { Ok(()) }
}

fn change(d: &Disk, cmd: &str, rest: &[String], owner: (u32, u32)) -> Res<String> {
    let dev = format!("/dev/{}", d.name);
    let arg = |i: usize| rest.get(i).map(String::as_str).unwrap_or("");
    let bytes = |i: usize| arg(i).parse::<u64>().map_err(|_| "Zahl fehlt".to_string());
    let part = |i: usize| d.parts.iter().find(|p| p.num > 0 && p.name == arg(i)).ok_or(format!("Die Partition „{}“ gibt es nicht", arg(i)));
    // Neue Partition anlegen und gleich formatieren
    let make = |d: &Disk, start: u64, size: u64, f: &Fs, name: &str| -> Res {
        let node = add(d, &dev, start, size, f)?;
        let len = table(&dev, d.sector)?.into_iter().find(|p| p.0 == node).map(|p| p.2).unwrap_or(0);
        settle(&dev, Some((&node, len)))?;
        exclusive(&node)?;
        format(&node, f, name, owner)
    };
    // Partitionen für Windows anlegen, danach EFI und Windows formatieren
    let windows = |d: &Disk, start: u64, size: u64, name: &str| -> Res {
        let (efi, main) = add_windows(d, &dev, start, size)?;
        for (node, f, name) in efi.iter().map(|e| (e, &SYSTEMS[1], "SYSTEM")).chain([(&main, &SYSTEMS[2], name)]) {
            settle(&dev, Some((&node.0, node.1)))?;
            exclusive(&node.0)?;
            format(&node.0, f, name, owner)?;
        }
        Ok(())
    };
    match cmd {
        "einrichten" if arg(1) == "windows" => {
            let name = label(&SYSTEMS[2], arg(2))?;
            enough(d.size)?;
            need("mkfs.fat", "dosfstools")?;
            need("mkfs.ntfs", "ntfsprogs")?;
            new_table(&dev, "gpt")?;
            settle(&dev, None)?;
            windows(&Disk { table: "gpt".into(), parts: Vec::new(), ..d.clone() }, 0, d.size, &name)?;
            Ok("Bereit für Windows – im Installer die große Partition auswählen".into())
        }
        "anlegen" if arg(2) == "windows" => {
            let name = label(&SYSTEMS[2], arg(3))?;
            enough(bytes(1)?)?;
            need("mkfs.fat", "dosfstools")?;
            need("mkfs.ntfs", "ntfsprogs")?;
            windows(d, bytes(0)?, bytes(1)?, &name)?;
            Ok("Bereit für Windows – im Installer die neue Partition auswählen".into())
        }
        "einrichten" | "anlegen" => {
            let fresh = cmd == "einrichten";
            let (f, name) = if fresh { (system(arg(1))?, arg(2)) } else { (system(arg(2))?, arg(3)) };
            let name = label(f, name)?;
            need(f.make, f.package)?;
            if fresh {
                new_table(&dev, arg(0))?;
                settle(&dev, None)?;
                let empty = Disk { table: arg(0).into(), parts: Vec::new(), ..d.clone() };
                // MBR zählt nur bis 2 TiB
                let size = if arg(0) == "dos" { d.size.min(2 << 40) } else { d.size };
                make(&empty, 0, size, f, &name)?;
                Ok("Laufwerk ist eingerichtet".into())
            } else {
                if d.table.is_empty() {
                    return Err("Das Laufwerk hat noch keine Partitionstabelle – zuerst neu einrichten".into());
                }
                make(d, bytes(0)?, bytes(1)?, f, &name)?;
                Ok("Partition angelegt".into())
            }
        }
        "leeren" => {
            new_table(&dev, arg(0))?;
            settle(&dev, None)?;
            Ok("Laufwerk ist leer".into())
        }
        "loeschen" => {
            let p = part(0)?;
            step("Lösche Partition");
            go("sfdisk", &["--delete", &dev, &p.num.to_string()], None)?;
            settle(&dev, None)?;
            Ok("Partition gelöscht".into())
        }
        "formatieren" => {
            let (p, f) = (part(0)?, system(arg(1))?);
            let name = label(f, arg(2))?;
            if p.size < f.least {
                return Err("Die Partition ist für dieses Dateisystem zu klein".into());
            }
            need(f.make, f.package)?;
            let node = format!("/dev/{}", p.name);
            format(&node, f, &name, owner)?;
            // Art der Partition mitziehen, sonst zeigt Windows sie nicht an
            if matches!(d.table.as_str(), "gpt" | "dos") {
                go("sfdisk", &["--part-type", &dev, &p.num.to_string(), if d.table == "gpt" { f.gpt } else { f.mbr }], None)?;
                settle(&dev, Some((&node, p.size)))?;
            }
            Ok("Partition formatiert".into())
        }
        "name" => {
            let p = part(0)?;
            let f = system(&p.fs)?;
            let name = label(f, arg(1))?;
            need(f.rename, f.package)?;
            step("Ändere Namen");
            go(f.rename, &[&format!("/dev/{}", p.name), &name], None)?;
            Ok("Name geändert".into())
        }
        "groesse" => {
            let p = part(0)?;
            let node = format!("/dev/{}", p.name);
            resize(d, &dev, p, &node, bytes(1)?, |size| settle(&dev, Some((&node, size))))?;
            Ok("Größe geändert".into())
        }
        "abbild" => {
            let image = std::fs::canonicalize(PathBuf::from(arg(0))).map_err(|e| format!("Das Abbild lässt sich nicht öffnen: {e}"))?;
            if !image.starts_with("/home") && !image.starts_with(MEDIA) {
                return Err("Das Abbild muss im eigenen Ordner oder auf einem Laufwerk liegen".into());
            }
            if d.parts.iter().any(|p| !p.mount.is_empty() && image.starts_with(&p.mount)) {
                return Err("Das Abbild liegt auf genau diesem Laufwerk".into());
            }
            if !bootable(&image)? {
                windows_stick(d, &dev, &image, owner)?;
                return Ok("Windows-Stick ist fertig – davon starten und installieren".into());
            }
            write_image(&dev, d.size, &image)?;
            let _ = settle(&dev, None);
            Ok("Abbild ist geschrieben und geprüft".into())
        }
        _ => Err(format!("laufwerk: unbekannter Befehl „{cmd}“")),
    }
}

/// `lucent-box laufwerk liste` oder `… BEFEHL LAUFWERK STAND …` (Passwort ist schon geprüft)
pub fn command(rest: &[String], owner: (u32, u32)) -> Res {
    let cmd = rest.first().map(String::as_str).unwrap_or("");
    if cmd == "liste" {
        let mut v = read_disks()?;
        for d in v.iter_mut().filter(|d| !d.system) {
            for p in d.parts.iter_mut().filter(|p| p.fs == "ext4") {
                p.least = least(&go("dumpe2fs", &["-h", &format!("/dev/{}", p.name)], None).unwrap_or_default());
            }
        }
        let _ = std::io::stdout().write_all(print(&v).as_bytes());
        return Ok(());
    }
    let (Some(name), Some(seen)) = (rest.get(1), rest.get(2)) else { return Err("laufwerk: Angaben fehlen".into()) };
    let d = read_disks()?.into_iter().find(|d| d.name == *name).ok_or("Das Laufwerk ist nicht mehr da")?;
    allowed(&d, seen)?;
    let r = (|| {
        release(&d)?;
        exclusive(&format!("/dev/{}", d.name))?;
        change(&d, cmd, &rest[3..], owner)
    })();
    // Auch nach einem Abbruch soll „Dateien“ den wahren Stand zeigen
    lsys::sync();
    tell(&d.name);
    let _ = writeln!(std::io::stdout(), "fertig\t{}", r?);
    Ok(())
}

fn allowed(d: &Disk, seen: &str) -> Res {
    if d.system {
        return Err("Auf diesem Laufwerk läuft VitreOS – es ist geschützt".into());
    }
    if d.readonly {
        return Err("Das Laufwerk ist schreibgeschützt".into());
    }
    if d.stamp != seen {
        return Err("Das Laufwerk hat sich geändert – bitte noch einmal ansehen und neu anfangen".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LSBLK: &str = r#"{"blockdevices":[
      {"name":"nvme1n1","type":"disk","size":512110190592,"fstype":null,"label":null,"pttype":"gpt","start":null,"log-sec":512,"rm":false,"ro":false,"tran":"nvme","model":"MTFD  ","serial":"A1","vendor":null,"hotplug":false,"maj:min":"259:3","children":[
        {"name":"nvme1n1p1","type":"part","size":536870912,"fstype":"vfat","label":"EFI","pttype":"gpt","start":2048,"maj:min":"259:4"},
        {"name":"nvme1n1p2","type":"part","size":511571918848,"fstype":"ext4","label":"data","pttype":"gpt","start":1050624,"maj:min":"259:5"}]},
      {"name":"sdb","type":"disk","size":32000000000,"fstype":null,"label":null,"pttype":"dos","start":null,"log-sec":512,"rm":true,"ro":false,"tran":"usb","model":"Ultra","serial":"B2","vendor":"SanDisk ","hotplug":true,"maj:min":"8:16","children":[
        {"name":"sdb1","type":"part","size":16000000000,"fstype":"exfat","label":"Mein\tStick","start":2048,"maj:min":"8:17"}]},
      {"name":"sdc","type":"disk","size":8000000000,"fstype":"vfat","label":"ALT","pttype":null,"start":null,"log-sec":512,"rm":true,"ro":false,"tran":"usb","model":"X","serial":"C3","vendor":null,"hotplug":true,"maj:min":"8:32"},
      {"name":"sdd","type":"disk","size":8000000000,"fstype":null,"label":null,"pttype":"gpt","start":null,"log-sec":512,"rm":false,"ro":false,"tran":"sata","model":"Y","serial":"D4","vendor":null,"hotplug":false,"maj:min":"8:48","children":[
        {"name":"sdd1","type":"part","size":7000000000,"fstype":"crypto_LUKS","label":null,"start":2048,"maj:min":"8:49","children":[{"name":"geheim","type":"crypt","size":1,"maj:min":"254:0"}]}]},
      {"name":"zram0","type":"disk","size":8000000000,"maj:min":"253:0"}]}"#;

    #[test]
    fn laufwerke_lesen() {
        let info = "30 1 259:5 /arch / rw - ext4 /dev/nvme1n1p2 rw\n31 29 0:28 / /run/media rw shared:1 - tmpfs tmpfs rw\n40 31 8:17 / /run/media/Mein\\040Stick rw - exfat /dev/sdb1 rw\n";
        let v = parse(LSBLK, &mounts(info), &[]);
        assert_eq!(v.iter().map(|d| (d.name.as_str(), d.system)).collect::<Vec<_>>(), [("nvme1n1", true), ("sdb", false), ("sdc", false), ("sdd", true)]);
        assert_eq!((v[1].model.as_str(), v[1].parts[0].mount.as_str(), v[1].parts[0].label.as_str(), v[1].parts[0].start), ("SanDisk Ultra", "/run/media/Mein Stick", "MeinStick", 1 << 20));
        assert_eq!((v[2].parts[0].num, v[2].parts[0].fs.as_str()), (0, "vfat"));
        assert_eq!(print(&v).lines().count(), 4 + 5);
        // Auslagerung zählt ebenfalls als System
        assert!(parse(LSBLK, &[], &["sdb1".into()])[1].system);
        // Schutz: System, geänderter Stand; Einhängen allein ändert den Stand nicht
        assert!(allowed(&v[0], &v[0].stamp).is_err() && allowed(&v[1], &v[1].stamp).is_ok() && allowed(&v[1], &v[2].stamp).is_err());
        assert_eq!(parse(LSBLK, &[], &[])[1].stamp, v[1].stamp);
        assert_ne!(parse(&LSBLK.replace("\"B2\"", "\"B9\""), &[], &[])[1].stamp, v[1].stamp);
    }

    #[test]
    fn namen_pruefen() {
        assert_eq!(label(&SYSTEMS[1], " mein stick ").unwrap(), "MEIN STICK");
        for (f, n) in [(1, "GRÖSSE"), (0, "zwölf Zeichen"), (3, "-rf"), (2, "a/b"), (0, "a\nb"), (1, "x'; y")] {
            assert!(label(&SYSTEMS[f], n).is_err(), "{n}");
        }
        assert!(system("btrfs").is_err());
        assert_eq!(least("Block count:              1000\nFree blocks:              500\nBlock size:               4096\n"), 67 * MIB);
    }

    /// Alles an einer Abbilddatei, nie an echten Laufwerken
    #[test]
    fn aufteilen_an_einer_datei() {
        if go("sfdisk", &["-v"], None).is_err() || !Path::new("/usr/bin/resize2fs").exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lucent-laufwerk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("platte.img");
        let size = 600 * MIB;
        std::fs::File::create(&img).unwrap().set_len(size).unwrap();
        let disk = img.to_str().unwrap();
        for kind in ["gpt", "dos"] {
            new_table(disk, kind).unwrap();
            let mut d = Disk { name: "x".into(), size, sector: 512, table: kind.into(), ..Disk::default() };
            let a = add(&d, disk, 0, 200 * MIB, &SYSTEMS[3]).unwrap();
            assert!(a.ends_with('1'), "{a}");
            let read = |d: &mut Disk| {
                d.parts = table(disk, 512).unwrap().into_iter().map(|t| Part { num: t.0.trim_start_matches(disk).trim_start_matches('p').parse().unwrap(), name: t.0, start: t.1, size: t.2, fs: "ext4".into(), ..Part::default() }).collect();
            };
            read(&mut d);
            assert_eq!((d.parts[0].start, d.parts[0].size), (MIB, 199 * MIB));
            // Überschneidungen und zu wenig Platz ablehnen
            assert!(add(&d, disk, 100 * MIB, 200 * MIB, &SYSTEMS[0]).is_err() && add(&d, disk, 200 * MIB, MIB, &SYSTEMS[0]).is_err());
            add(&d, disk, 300 * MIB, 600 * MIB, &SYSTEMS[0]).unwrap();
            read(&mut d);
            assert_eq!(d.parts[1].start + d.parts[1].size, size - if kind == "gpt" { MIB } else { 0 });
            // Größe ändern: Das Dateisystem liegt hier in einer eigenen Datei
            let fs = dir.join("teil.img");
            std::fs::File::create(&fs).unwrap().set_len(199 * MIB).unwrap();
            let f = fs.to_str().unwrap();
            format(f, &SYSTEMS[3], "Daten", (1000, 1000)).unwrap();
            let set = |n: u64| std::fs::OpenOptions::new().write(true).open(&fs).unwrap().set_len(n).map_err(|e| e.to_string());
            let blocks = || {
                let t = go("dumpe2fs", &["-h", f], None).unwrap();
                let n = |k: &str| t.lines().find_map(|l| l.strip_prefix(k).map(|n| n.trim().parse::<u64>().unwrap())).unwrap();
                n("Block count:") * n("Block size:")
            };
            let p = d.parts[0].clone();
            resize(&d, disk, &p, f, 100 * MIB, set).unwrap();
            read(&mut d);
            assert_eq!((d.parts[0].start, d.parts[0].size, blocks()), (MIB, 100 * MIB, 100 * MIB));
            let p = d.parts[0].clone();
            assert!(resize(&d, disk, &p, f, 400 * MIB, set).is_err(), "dort liegt die nächste");
            resize(&d, disk, &p, f, 250 * MIB, set).unwrap();
            assert_eq!(blocks(), 250 * MIB);
            assert_eq!(go("e2fsck", &["-f", "-n", f], None).map(|_| ()), Ok(()));
            assert!(least(&go("dumpe2fs", &["-h", f], None).unwrap()) < 120 * MIB);
            // Die zweite Partition blieb, wo sie war
            let was = d.parts[1].clone();
            read(&mut d);
            assert_eq!((d.parts[1].start, d.parts[1].size), (was.start, was.size));
            go("sfdisk", &["--delete", disk, "1"], None).unwrap();
            read(&mut d);
            assert_eq!((d.parts.len(), d.parts[0].num), (1, 2));
        }
        // Eine Datei ist kein Laufwerk
        assert!(exclusive(disk).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows_partitionen() {
        if go("sfdisk", &["-v"], None).is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lucent-windows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("platte.img");
        // Dünn belegt: 100 GB nur auf dem Papier
        let size = 100_000 * MIB;
        std::fs::File::create(&img).unwrap().set_len(size).unwrap();
        let disk = img.to_str().unwrap();
        new_table(disk, "gpt").unwrap();
        let mut d = Disk { name: "x".into(), size, sector: 512, table: "gpt".into(), ..Disk::default() };
        // Erst eine Linux-Partition: Daneben soll Windows Platz finden
        add(&d, disk, 0, 20_000 * MIB, &SYSTEMS[3]).unwrap();
        let read = |d: &mut Disk| d.parts = table(disk, 512).unwrap().into_iter().map(|t| Part { num: 1, name: t.0, start: t.1, size: t.2, ..Part::default() }).collect();
        read(&mut d);
        let linux = d.parts[0].clone();
        assert!(add_windows(&d, disk, 0, 50_000 * MIB).is_err(), "überschneidet sich");
        let (efi, main) = add_windows(&d, disk, 20_000 * MIB, 40_000 * MIB).unwrap();
        assert_eq!((efi.unwrap().1, main.1), (300 * MIB, 39_684 * MIB));
        read(&mut d);
        assert_eq!((d.parts.len(), d.parts[0].start, d.parts[0].size), (4, linux.start, linux.size));
        // Beim zweiten Mal sind EFI und MSR schon da
        let (efi, main) = add_windows(&d, disk, 60_000 * MIB, 90_000 * MIB).unwrap();
        assert_eq!((efi, main.1), (None, 39_999 * MIB));
        let j = Json::parse(&go("sfdisk", &["-J", disk], None).unwrap()).unwrap();
        let kinds: Vec<String> = j.get("partitiontable").unwrap().get("partitions").unwrap().arr().iter().map(|p| text(p, "type")).collect();
        assert_eq!(kinds, [LINUX, EFI, MSR, DATA, DATA]);
        assert!(go("sfdisk", &["--verify", disk], None).unwrap().contains("No errors"));
        d.table = "dos".into();
        assert!(add_windows(&d, disk, 0, size).unwrap_err().contains("GPT"));
        assert!(enough(20_000_000_000).is_err() && enough(64_000_000_000).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows_iso() {
        let list = "Path = /home/x/win.iso\nType = Udf\nPhysical Size = 9\n\n----------\nPath = efi/boot/bootx64.efi\nSize = 5\n\nPath = sources\nFolder = +\nSize = \n\nPath = sources/install.wim\nSize = 7000000000\n";
        assert_eq!(windows(list), Some(Windows { system: "sources/install.wim".into(), size: 7_000_000_000, total: 7_000_000_005 }));
        assert_eq!(windows(&list.replace("bootx64", "grub")), None);
        assert_eq!(windows("Path = efi/boot/bootx64.efi\nSize = 5\n"), None);
        // Mit echtem 7z und wimlib, wo vorhanden (LUCENT_WIMLIB = Pfad zu wimlib-imagex)
        let Ok(wimlib) = std::env::var("LUCENT_WIMLIB") else { return };
        let dir = std::env::temp_dir().join(format!("lucent-winiso-{}", std::process::id()));
        for d in ["inhalt/efi/boot", "inhalt/sources", "daten", "stick", "stick2", "platz"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let p = |s: &str| dir.join(s).to_string_lossy().into_owned();
        let mut x = 7u32;
        for i in 0..6 {
            let d: Vec<u8> = (0..1_000_000).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect();
            std::fs::write(p(&format!("daten/{i}.bin")), d).unwrap();
        }
        std::fs::write(p("inhalt/efi/boot/bootx64.efi"), b"MZ").unwrap();
        std::fs::write(p("inhalt/setup.exe"), b"MZ").unwrap();
        go(&wimlib, &["capture", &p("daten"), &p("inhalt/sources/install.wim"), "Windows"], None).unwrap();
        go("bsdtar", &["--format", "iso9660", "--options", "iso-level=3", "-cf", &p("w.iso"), "-C", &p("inhalt"), "."], None).unwrap();
        let iso = dir.join("w.iso");
        assert!(!bootable(&iso).unwrap());
        let w = windows(&go("7z", &["l", "-slt", "--", &p("w.iso")], None).unwrap()).unwrap();
        // Passt so: unverändert kopieren
        copy_windows(&iso, &w, &dir.join("stick"), &dir.join("platz"), FAT_MOST, &wimlib).unwrap();
        assert_eq!(std::fs::read(p("stick/sources/install.wim")).unwrap(), std::fs::read(p("inhalt/sources/install.wim")).unwrap());
        // Zu groß: zerlegen, und zusammen ergeben die Teile wieder alles
        copy_windows(&iso, &w, &dir.join("stick2"), &dir.join("platz"), 3 * MIB, &wimlib).unwrap();
        assert!(!dir.join("stick2/sources/install.wim").exists() && dir.join("stick2/setup.exe").exists());
        assert!(dir.join("stick2/sources/install2.swm").exists());
        for f in std::fs::read_dir(p("stick2/sources")).unwrap().flatten() {
            assert!(f.metadata().unwrap().len() <= 3 * MIB, "{f:?}");
        }
        go(&wimlib, &["verify", &p("stick2/sources/install.swm"), &format!("--ref={}", p("stick2/sources/install*.swm"))], None).unwrap();
        assert_eq!(std::fs::read_dir(p("platz")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn abbild_schreiben() {
        // Nicht nach /tmp: tmpfs kann je nach Kernel nicht am Zwischenspeicher vorbei lesen
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("abbild-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (iso, to) = (dir.join("a.iso"), dir.join("stick.img"));
        let mut d: Vec<u8> = (0..9_000_448u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        d[510..512].copy_from_slice(&[0, 0]);
        std::fs::write(&iso, &d).unwrap();
        std::fs::File::create(&to).unwrap().set_len(20 * MIB).unwrap();
        let t = to.to_str().unwrap();
        assert!(write_image(t, 20 * MIB, &iso).is_err());
        d[510..512].copy_from_slice(&[0x55, 0xAA]);
        std::fs::write(&iso, &d).unwrap();
        assert!(write_image(t, MIB, &iso).is_err());
        write_image(t, 20 * MIB, &iso).unwrap();
        assert!(std::fs::read(&to).unwrap()[..d.len()] == d[..]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
