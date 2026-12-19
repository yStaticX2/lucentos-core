//! Ruhemodus: Der Kernel friert alles ein, nur der Arbeitsspeicher bleibt unter Strom.
//! Geweckt wird mit dem Netzschalter oder einer USB-Tastatur, sonst mit nichts: Viele Platinen
//! melden auch PCIe-Anschlüsse und USB-Controller als Wecker an, die sofort wieder auslösen.

use crate::sys::log;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

/// USB-Tastaturen samt allem, woran sie hängen (Hub, Controller). Geräte, die auch eine Maus
/// sind, nicht: Sonst weckt schon eine Erschütterung des Tisches.
fn keyboards(bus: &Path) -> (usize, HashSet<PathBuf>) {
    let ifaces: Vec<(PathBuf, String)> = std::fs::read_dir(bus)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::canonicalize(e.path()).ok())
        .filter(|p| read(p.join("bInterfaceClass")) == "03")
        .filter_map(|p| Some((p.parent()?.to_path_buf(), read(p.join("bInterfaceProtocol")))))
        .collect();
    let (mut n, mut chain) = (0, HashSet::new());
    for (dev, _) in ifaces.iter().filter(|(d, kind)| kind == "01" && !ifaces.iter().any(|(o, k)| o == d && k == "02")) {
        n += 1;
        chain.extend(dev.ancestors().filter(|p| p.join("power/wakeup").exists()).map(Path::to_path_buf));
    }
    (n, chain)
}

/// Netzschalter, Deckel und Schlaftaste
fn is_button(p: &Path) -> bool {
    let p = p.to_string_lossy();
    ["LNXPWRBN", "LNXSLPBN", "PNP0C0C", "PNP0C0D", "PNP0C0E"].iter().any(|b| p.contains(b))
}

/// Nur die Tasten am Gehäuse und `keep` dürfen wecken, alle anderen Wecker aus
fn restrict(wakeups: &Path, keep: &HashSet<PathBuf>) -> Vec<String> {
    let mut off = Vec::new();
    for e in std::fs::read_dir(wakeups).into_iter().flatten().flatten() {
        let Ok(dev) = std::fs::canonicalize(e.path().join("device")) else { continue };
        let w = dev.join("power/wakeup");
        if !keep.contains(&dev) && !is_button(&dev) && read(w.clone()) == "enabled" && std::fs::write(w, "disabled").is_ok() {
            off.push(dev.file_name().unwrap_or_default().to_string_lossy().into_owned());
        }
    }
    for dev in keep {
        let w = dev.join("power/wakeup");
        if read(w.clone()) == "disabled" {
            let _ = std::fs::write(w, "enabled");
        }
    }
    off
}

/// Zählerstände aller Wecker und ACPI-Ereignisse, um den Schuldigen zu finden
fn counts() -> HashMap<String, u64> {
    let mut m = HashMap::new();
    for e in std::fs::read_dir("/sys/class/wakeup").into_iter().flatten().flatten() {
        let dev = std::fs::canonicalize(e.path().join("device")).ok().and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned()));
        m.insert(dev.unwrap_or_else(|| read(e.path().join("name"))), read(e.path().join("event_count")).parse().unwrap_or(0));
    }
    for e in std::fs::read_dir("/sys/firmware/acpi/interrupts").into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("gpe") && n != "gpe_all" || n == "ff_pwr_btn" {
            m.insert(n, read(e.path()).split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0));
        }
    }
    m
}

fn woke(before: &HashMap<String, u64>) -> String {
    let mut v: Vec<String> = counts().into_iter().filter(|(k, n)| *n > before.get(k).copied().unwrap_or(0)).map(|(k, _)| k).collect();
    v.sort();
    let irq = read("/sys/power/pm_wakeup_irq".into());
    if !irq.is_empty() {
        v.push(format!("Interrupt {irq}"));
    }
    if v.is_empty() { "unbekannt".into() } else { v.join(", ") }
}

/// Wer so früh aufwacht, wurde nicht vom Benutzer geweckt
const TOO_SOON: u64 = 8;
/// So oft in Folge kam der PC mit Tastatur als Wecker sofort zurück
const MARK: &str = "/data/system/ruhe-nur-netzschalter";

/// Schlafen bis zum Aufwachen. `Err`: ging nicht, oder der PC kam sofort zurück (mit Grund).
pub fn sleep() -> Result<(), String> {
    let (n, chain) = keyboards(Path::new("/sys/bus/usb/devices"));
    let bounced: u32 = read(MARK.into()).parse().unwrap_or(0);
    // Nach zwei schlechten Erfahrungen gleich nur mit dem Netzschalter
    let first = if bounced >= 2 { 1 } else { 0 };
    let mut why = String::new();
    for round in first..2 {
        let keep = if round == 0 { chain.clone() } else { HashSet::new() };
        let off = restrict(Path::new("/sys/class/wakeup"), &keep);
        log(&format!("Ruhemodus ({}, {} Tastaturen wecken, abgeschaltete Wecker: {})", read("/sys/power/mem_sleep".into()), if round == 0 { n } else { 0 }, off.join(" ")));
        let before = counts();
        let secs = suspend()?;
        why = woke(&before);
        log(&format!("aufgewacht nach {secs} s durch: {why}"));
        if secs >= TOO_SOON {
            if round == 1 && first == 0 {
                let _ = std::fs::write(MARK, (bounced + 1).to_string());
            } else if round == 0 {
                let _ = std::fs::remove_file(MARK);
            }
            return Ok(());
        }
        if round == 0 {
            log("zu früh aufgewacht, noch einmal nur mit dem Netzschalter als Wecker");
            // Geräte melden sich gerade erst wieder an
            std::thread::sleep(Duration::from_millis(1500));
        }
    }
    Err(format!("geweckt {why}"))
}

/// Einschlafen; liefert die Dauer in Sekunden
fn suspend() -> Result<u64, String> {
    lsys::sync();
    let start = SystemTime::now();
    let mut err = String::new();
    // Der erste Versuch kann an einem Ereignis scheitern, das gerade noch eintrifft (Taste losgelassen)
    for i in 0..3 {
        match std::fs::write("/sys/power/state", "mem") {
            Ok(()) => return Ok(start.elapsed().unwrap_or_default().as_secs()),
            Err(e) => {
                err = format!("fehler {} ({})", e, read("/sys/power/suspend_stats/last_failed_dev".into()).lines().next().unwrap_or(""));
                log(&format!("Ruhemodus, Versuch {}: {err}", i + 1));
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
    Err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_tastaturen_wecken() {
        let d = std::env::temp_dir().join(format!("lucent-ruhe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (hub, bus) = (d.join("geraete/hub"), d.join("bus"));
        std::fs::create_dir_all(&bus).unwrap();
        let wake = |p: &Path| {
            std::fs::create_dir_all(p.join("power")).unwrap();
            std::fs::write(p.join("power/wakeup"), "disabled\n").unwrap();
        };
        wake(&hub);
        // 1-1 Tastatur, 1-2 Maus mit Zusatztasten
        for (dev, kinds) in [("1-1", &["01"][..]), ("1-2", &["02", "01"][..])] {
            wake(&hub.join(dev));
            for (i, k) in kinds.iter().enumerate() {
                let f = hub.join(dev).join(format!("{dev}:1.{i}"));
                std::fs::create_dir_all(&f).unwrap();
                std::fs::write(f.join("bInterfaceClass"), "03\n").unwrap();
                std::fs::write(f.join("bInterfaceProtocol"), format!("{k}\n")).unwrap();
                std::os::unix::fs::symlink(&f, bus.join(format!("{dev}:1.{i}"))).unwrap();
            }
        }
        // PCIe-Anschluss und Netzschalter sind ab Werk als Wecker angemeldet
        let wakeups = d.join("wecker");
        for (i, n) in ["GPP0", "LNXPWRBN:00"].iter().enumerate() {
            wake(&d.join(n));
            std::fs::write(d.join(n).join("power/wakeup"), "enabled\n").unwrap();
            std::fs::create_dir_all(wakeups.join(format!("wakeup{i}"))).unwrap();
            std::os::unix::fs::symlink(d.join(n), wakeups.join(format!("wakeup{i}/device"))).unwrap();
        }
        let (n, keep) = keyboards(&bus);
        assert_eq!(n, 1);
        assert_eq!(restrict(&wakeups, &keep), ["GPP0"]);
        assert_eq!(read(d.join("GPP0/power/wakeup")), "disabled");
        assert_eq!(read(d.join("LNXPWRBN:00/power/wakeup")), "enabled");
        assert_eq!(read(hub.join("power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-1/power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-2/power/wakeup")), "disabled");
        let _ = std::fs::remove_dir_all(d);
    }
}
