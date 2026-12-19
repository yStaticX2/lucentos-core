//! Ruhemodus: Der Kernel friert alles ein, nur der Arbeitsspeicher bleibt unter Strom.
//! Geweckt wird mit dem Netzschalter oder einer USB-Tastatur.

use crate::sys::log;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

/// USB-Tastaturen dürfen wecken, samt allem, woran sie hängen (Hub, Controller). Geräte, die
/// auch eine Maus sind, nicht: Sonst weckt schon eine Erschütterung des Tisches.
fn allow_keyboards(bus: &Path) -> usize {
    let ifaces: Vec<(PathBuf, String)> = std::fs::read_dir(bus)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::canonicalize(e.path()).ok())
        .filter(|p| read(p.join("bInterfaceClass")) == "03")
        .filter_map(|p| Some((p.parent()?.to_path_buf(), read(p.join("bInterfaceProtocol")))))
        .collect();
    let mut n = 0;
    for (dev, _) in ifaces.iter().filter(|(d, kind)| kind == "01" && !ifaces.iter().any(|(o, k)| o == d && k == "02")) {
        n += 1;
        for p in dev.ancestors().take_while(|p| p.parent().is_some()) {
            let w = p.join("power/wakeup");
            if read(w.clone()) == "disabled" {
                let _ = std::fs::write(w, "enabled");
            }
        }
    }
    n
}

/// Schlafen bis zum Aufwachen. `false`, wenn der Kernel nicht einschlafen konnte.
pub fn sleep() -> bool {
    let n = allow_keyboards(Path::new("/sys/bus/usb/devices"));
    log(&format!("Ruhemodus ({}, {n} Tastaturen wecken)", read("/sys/power/mem_sleep".into())));
    lsys::sync();
    let start = SystemTime::now();
    // Der erste Versuch kann an einem Ereignis scheitern, das gerade noch eintrifft (Taste losgelassen)
    for i in 0..3 {
        match std::fs::write("/sys/power/state", "mem") {
            Ok(()) => {
                log(&format!("aufgewacht nach {} s", start.elapsed().unwrap_or_default().as_secs()));
                return true;
            }
            Err(e) => {
                log(&format!("Ruhemodus, Versuch {}: {e}", i + 1));
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
    false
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
        assert_eq!(allow_keyboards(&bus), 1);
        assert_eq!(read(hub.join("power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-1/power/wakeup")), "enabled");
        assert_eq!(read(hub.join("1-2/power/wakeup")), "disabled");
        let _ = std::fs::remove_dir_all(d);
    }
}
