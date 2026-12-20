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

/// USB-Tastaturen samt allem, woran sie hängen (Hub, Controller).
///
/// Viele Tastaturen melden zusätzlich eine Maus an (Makros, Lautstärkerad) und viele Mäuse eine
/// Tastatur. Es zählt, was ein Gerät zuerst nennt. Nur wenn so gar keine Tastatur zu finden ist,
/// darf jedes Gerät wecken, das tippen kann – lieber ein Wecker zu viel als keiner.
fn keyboards(bus: &Path) -> (usize, HashSet<PathBuf>) {
    let mut devs: std::collections::BTreeMap<PathBuf, Vec<(String, String)>> = Default::default();
    for e in std::fs::read_dir(bus).into_iter().flatten().flatten() {
        let Ok(p) = std::fs::canonicalize(e.path()) else { continue };
        if read(p.join("bInterfaceClass")) != "03" {
            continue;
        }
        let Some(dev) = p.parent() else { continue };
        devs.entry(dev.to_path_buf()).or_default().push((read(p.join("bInterfaceNumber")), read(p.join("bInterfaceProtocol"))));
    }
    let first = |v: &Vec<(String, String)>| v.iter().filter(|(_, k)| k == "01" || k == "02").min().is_some_and(|(_, k)| k == "01");
    let any = |v: &Vec<(String, String)>| v.iter().any(|(_, k)| k == "01");
    let mut found: Vec<&PathBuf> = devs.iter().filter(|(_, v)| first(v)).map(|(d, _)| d).collect();
    if found.is_empty() {
        found = devs.iter().filter(|(_, v)| any(v)).map(|(d, _)| d).collect();
    }
    let chain = found.iter().flat_map(|d| d.ancestors()).filter(|p| p.join("power/wakeup").exists()).map(Path::to_path_buf).collect();
    (found.len(), chain)
}

/// Netzschalter, Deckel, Schlaftaste und eine Tastatur am alten PS/2-Anschluss
fn is_button(p: &Path) -> bool {
    let p = p.to_string_lossy();
    ["LNXPWRBN", "LNXSLPBN", "PNP0C0C", "PNP0C0D", "PNP0C0E", "i8042/serio0"].iter().any(|b| p.contains(b))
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
/// Schlafen bis zum Aufwachen. `Ok(Some(…))`: Die Tastatur musste als Wecker abgeschaltet werden
/// (mit Grund). `Err`: ging nicht, oder der PC kam sofort zurück.
pub fn sleep() -> Result<Option<String>, String> {
    let (n, chain) = keyboards(Path::new("/sys/bus/usb/devices"));
    let mut why = String::new();
    // Zweimal mit der Tastatur als Wecker: Beim ersten Mal stört oft nur das Loslassen der Taste
    // oder ein Gerät, das sich gerade abmeldet. Erst dann bleibt allein der Netzschalter.
    let rounds: &[bool] = if n > 0 { &[true, true, false] } else { &[false, false] };
    for (i, &typing) in rounds.iter().enumerate() {
        let off = restrict(Path::new("/sys/class/wakeup"), &if typing { chain.clone() } else { HashSet::new() });
        log(&format!("Ruhemodus ({}, {} Tastaturen wecken, abgeschaltete Wecker: {})", read("/sys/power/mem_sleep".into()), if typing { n } else { 0 }, off.join(" ")));
        let before = counts();
        let secs = suspend()?;
        let who = woke(&before);
        log(&format!("aufgewacht nach {secs} s durch: {who}"));
        if secs >= TOO_SOON {
            return Ok((n == 0 || !typing).then(|| if n == 0 { "keine USB-Tastatur gefunden".into() } else { why }));
        }
        why = who;
        if i + 1 < rounds.len() {
            log("zu früh aufgewacht, neuer Versuch");
            // Geräte melden sich gerade erst wieder an
            std::thread::sleep(Duration::from_millis(2000));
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
        // 1-1 Tastatur, 1-2 Maus mit Zusatztasten, 1-3 Gaming-Tastatur, die auch eine Maus meldet
        for (dev, kinds) in [("1-1", &["01"][..]), ("1-2", &["02", "01"][..]), ("1-3", &["01", "00", "02"][..])] {
            wake(&hub.join(dev));
            for (i, k) in kinds.iter().enumerate() {
                let f = hub.join(dev).join(format!("{dev}:1.{i}"));
                std::fs::create_dir_all(&f).unwrap();
                std::fs::write(f.join("bInterfaceClass"), "03\n").unwrap();
                std::fs::write(f.join("bInterfaceNumber"), format!("{i:02}\n")).unwrap();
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
        assert_eq!(n, 2);
        assert_eq!(restrict(&wakeups, &keep), ["GPP0"]);
        assert_eq!(read(d.join("GPP0/power/wakeup")), "disabled");
        assert_eq!(read(d.join("LNXPWRBN:00/power/wakeup")), "enabled");
        assert_eq!(read(hub.join("power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-1/power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-2/power/wakeup")), "disabled");
        assert_eq!(read(hub.join("1-3/power/wakeup")), "enabled");
        let _ = std::fs::remove_dir_all(d);
    }
}
