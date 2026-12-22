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

/// Wer nach so kurzem Schlaf aufwacht, wurde nicht vom Benutzer geweckt. Gezählt wird nur die
/// Zeit im Schlaf selbst: Einschlafen und Aufwachen dauern mit zwei Grafikkarten oft mehrere
/// Sekunden, und ein PC, der sofort zurückkommt, sah sonst wie richtig geschlafen aus.
const TOO_SOON: u64 = 5;

/// Ein Versuch: ob die Tastatur wecken darf, und ob der PC ganz abschaltet („deep“)
#[derive(Clone, Copy, PartialEq, Debug)]
struct Round {
    typing: bool,
    deep: bool,
}

/// Zweimal mit der Tastatur als Wecker: Beim ersten Mal stört oft nur das Loslassen der Taste
/// oder ein Gerät, das sich gerade abmeldet. Dann bleibt allein der Netzschalter. Manche Platinen
/// kommen aus dem tiefen Schlaf trotzdem sofort zurück, ganz ohne Wecker: Dort hilft nur der
/// leichte Schlaf, den der Kernel ohne die Firmware macht (Lüfter können dabei weiterlaufen).
fn rounds(keyboards: usize, modes: &str) -> Vec<Round> {
    let r = |typing, deep| Round { typing, deep };
    let mut v = if keyboards > 0 { vec![r(true, true), r(true, true), r(false, true)] } else { vec![r(false, true); 2] };
    if modes.contains("[deep]") && modes.contains("s2idle") {
        v.push(r(false, false));
    }
    v
}

/// Schlafen bis zum Aufwachen. `Ok(Some(…))`: Die Tastatur musste als Wecker abgeschaltet werden
/// (mit Grund). `Err`: ging nicht, oder der PC kam sofort zurück.
pub fn sleep() -> Result<Option<String>, String> {
    let (n, chain) = keyboards(Path::new("/sys/bus/usb/devices"));
    let mut why = String::new();
    const MODE: &str = "/sys/power/mem_sleep";
    let rounds = rounds(n, &read(MODE.into()));
    for (i, &Round { typing, deep }) in rounds.iter().enumerate() {
        if !deep {
            if let Err(e) = std::fs::write(MODE, "s2idle") {
                log(&format!("leichter Schlaf geht nicht: {e}"));
                break;
            }
        }
        let off = restrict(Path::new("/sys/class/wakeup"), &if typing { chain.clone() } else { HashSet::new() });
        log(&format!("Ruhemodus ({}, {} Tastaturen wecken, abgeschaltete Wecker: {})", read("/sys/power/mem_sleep".into()), if typing { n } else { 0 }, off.join(" ")));
        let before = counts();
        let slept = suspend();
        if !deep {
            // Beim nächsten Mal wieder zuerst den tiefen Schlaf versuchen
            let _ = std::fs::write(MODE, "deep");
        }
        let (secs, total) = slept?;
        let who = woke(&before);
        log(&format!("aufgewacht nach {secs} s Schlaf ({total} s mit Ein- und Aufwachen) durch: {who}"));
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

/// Sekunden seit dem Start: (mit Ruhezeit, ohne Ruhezeit)
fn clocks() -> (f64, f64) {
    let s = |t: lsys::Timespec| t.sec as f64 + t.nsec as f64 / 1e9;
    (s(lsys::clock_gettime(lsys::CLOCK_BOOTTIME)), s(lsys::clock_gettime(lsys::CLOCK_MONOTONIC)))
}

/// Wie lange wirklich geschlafen wurde: Die eine Uhr läuft im Schlaf weiter, die andere steht
fn slept(before: (f64, f64), after: (f64, f64)) -> u64 {
    ((after.0 - before.0) - (after.1 - before.1)).max(0.0) as u64
}

/// Einschlafen; liefert (Sekunden im Schlaf, Sekunden insgesamt)
fn suspend() -> Result<(u64, u64), String> {
    lsys::sync();
    let start = SystemTime::now();
    let c0 = clocks();
    let mut err = String::new();
    // Der erste Versuch kann an einem Ereignis scheitern, das gerade noch eintrifft (Taste losgelassen)
    for i in 0..3 {
        match std::fs::write("/sys/power/state", "mem") {
            Ok(()) => return Ok((slept(c0, clocks()), start.elapsed().unwrap_or_default().as_secs())),
            Err(e) => {
                err = format!("fehler {} ({})", e, read("/sys/power/suspend_stats/last_failed_dev".into()).lines().next().unwrap_or(""));
                log(&format!("Ruhemodus, Versuch {}: {err}", i + 1));
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
    Err(err)
}

/// Wie lange BIOS und Startmenü gebraucht haben (ACPI-Tabelle FPDT, Zeiten ab dem Einschalten)
pub fn firmware_times() -> Option<String> {
    let ns = |n: &str| read(Path::new("/sys/firmware/acpi/fpdt/boot").join(n)).parse::<u64>().ok();
    let (load, launch, exit) = (ns("bootloader_load_ns")?, ns("bootloader_launch_ns")?, ns("exitbootservice_start_ns")?);
    Some(format_times(load, launch, exit))
}

fn format_times(load: u64, launch: u64, exit: u64) -> String {
    let s = |v: u64| format!("{:.1}", v as f64 / 1e9).replace('.', ",");
    format!("Startzeit: BIOS {} s, Startmenü und Kernel laden {} s", s(load), s(exit.saturating_sub(launch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startzeit() {
        assert_eq!(format_times(31_400_000_000, 31_500_000_000, 37_250_000_000), "Startzeit: BIOS 31,4 s, Startmenü und Kernel laden 5,8 s");
    }

    #[test]
    fn leichter_schlaf_zuletzt() {
        let v = rounds(2, "s2idle [deep]");
        assert_eq!(v.iter().map(|r| (r.typing, r.deep)).collect::<Vec<_>>(), [(true, true), (true, true), (false, true), (false, false)]);
        // Ohne tiefen Schlaf gibt es nichts umzuschalten
        assert!(rounds(0, "[s2idle]").iter().all(|r| r.deep));
    }

    #[test]
    fn schlafzeit() {
        // 9 s vergangen, davon 2 s wach (Einschlafen, Aufwachen): 7 s geschlafen
        assert_eq!(slept((100.0, 100.0), (109.0, 102.0)), 7);
        // Sofort wieder wach, aber Grafikkarten brauchten 9 s: kein Schlaf
        assert_eq!(slept((100.0, 100.0), (109.0, 109.0)), 0);
    }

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
