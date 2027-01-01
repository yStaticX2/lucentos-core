//! lucent-init – PID 1 von LucentOS Core.
//!
//! Aufgaben:
//!  * Kernel-Dateisysteme einhängen (/proc, /sys, /dev, /run …)
//!  * Gerätedateien für den Benutzer freigeben (Grafik, Eingabe, Ton) – ohne udev:
//!    wir hören auf Kernel-Uevents und passen nur Rechte an.
//!  * Dienste aus /etc/lucent/services starten und bei Absturz neu starten
//!  * Verwaiste Prozesse einsammeln
//!  * Sauber herunterfahren / neu starten (Signal oder Steuer-Socket)
//!
//! Ressourcen: Die Hauptschleife blockiert in poll() ohne Zeitlimit, solange kein Dienst
//! auf einen Neustart wartet. Im Leerlauf braucht init also keine CPU-Zeit.

mod medien;
mod hell;
mod ruhe;
mod auth;
mod services;
mod storage;
mod sys;
mod udev;

use services::Supervisor;
use std::time::{Duration, Instant};
use sys::*;

const RUNTIME_DIR: &str = "/run/lucent";
const CONTROL_SOCKET: &str = "/run/lucent/init.sock";
const SERVICES_FILE: &str = "/etc/lucent/services";
const USER_UID: u32 = 1000;
const USER_NAME: &str = "lucent";
const USER_GID: u32 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Halt {
    PowerOff,
    Reboot,
}

fn main() {
    if lsys::getpid() != 1 {
        eprintln!("lucent-init: muss als PID 1 laufen");
        std::process::exit(1);
    }

    mount_early();
    attach_console();
    log("LucentOS Core startet");
    if let Some(s) = ruhe::firmware_times() {
        log(&s);
    }

    let _ = lsys::sethostname("lucentos");
    // Vor den Rechten zuhören: was dazwischen auftaucht (Maus, Tastatur), käme sonst nie dran
    let uevent = lsys::uevent_socket().ok();
    let persistent = prepare_runtime();
    let mut auth = auth::Auth::new(if persistent { "/data/system/shadow" } else { "/run/lucent/shadow" });
    fix_device_permissions();
    tune_for_games();
    match zram() {
        Ok(mb) => log(&format!("Ausweichspeicher: {mb} MB komprimiert im Arbeitsspeicher")),
        Err(e) => log(&format!("Kein Ausweichspeicher: {e}")),
    }

    let sigfd = make_signal_fd();
    // Strg+Alt+Entf nicht sofort neu starten, sondern als SIGINT an uns schicken.
    let _ = lsys::reboot(lsys::RB_DISABLE_CAD);

    // Erst zuhören, dann suchen: dazwischen eingestecktes geht nicht verloren
    let (sound, input) = udev::scan();
    log(&format!("Gerätedatenbank: {sound} Ton, {input} Eingabe"));
    medien::refresh();
    let control = control_socket(CONTROL_SOCKET);

    let mut sup = Supervisor::load(SERVICES_FILE);
    sup.start_all();
    // Merken, ob „Neustart ins BIOS“ hier geht (für das Menü der Oberfläche)
    let _ = std::process::Command::new("/bin/lucent-install").args(["bios", "--geht"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn();

    // Läuft gerade ein Update zum ersten Mal? Dann nach einer Weile bestätigen, sofern der
    // Desktop läuft. Startet das neue System nicht bis hierher, bleibt das alte der Standard.
    let booted = Instant::now();
    let mut update_pending = std::fs::read_to_string("/proc/cmdline").unwrap_or_default().split_whitespace().any(|a| a == "lucent.update=1");
    if update_pending {
        log("Update wird erprobt");
    }
    // Online nach Updates sehen: 3 Minuten nach dem Start, danach alle 6 Stunden
    let mut next_check = booted + UPDATE_CHECK_FIRST;

    let halt = loop {
        let timeout = sup
            .next_deadline()
            .map(|t| t.saturating_duration_since(Instant::now()).as_millis().min(60_000) as i32)
            .unwrap_or(-1);
        let timeout = if update_pending { if timeout < 0 { 5000 } else { timeout.min(5000) } } else { timeout };
        let to_check = next_check.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as i32;
        let timeout = if timeout < 0 { to_check } else { timeout.min(to_check) };

        let mut fds = [
            lsys::PollFd::new(sigfd),
            lsys::PollFd::new(uevent.unwrap_or(-1)),
            lsys::PollFd::new(control.unwrap_or(-1)),
        ];
        if lsys::poll(&mut fds, timeout).is_err() {
            continue; // EINTR
        }

        if fds[0].readable() {
            if let Some(h) = handle_signals(sigfd, &mut sup) {
                break h;
            }
        }
        if fds[1].readable() {
            let events = drain_uevents(fds[1].fd);
            if !events.is_empty() {
                // Erst die Rechte, dann melden: Programme öffnen das Gerät sofort
                fix_device_permissions();
                events.iter().for_each(udev::handle);
                let disks: Vec<_> = events.iter().filter(|e| e.get("SUBSYSTEM") == "block").collect();
                for e in disks.iter().filter(|e| e.get("ACTION") == "remove") {
                    medien::removed(e.get("DEVNAME"));
                }
                if !disks.is_empty() {
                    medien::refresh();
                }
            }
        }
        if fds[2].readable() {
            if let Some(h) = handle_control(fds[2].fd, &mut sup, &mut auth) {
                break h;
            }
        }
        sup.tick(Instant::now());
        if Instant::now() >= next_check {
            next_check = Instant::now() + UPDATE_CHECK_EVERY;
            let _ = std::process::Command::new("/bin/lucent-install")
                .args(["pruefen", "--still"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        if update_pending && booted.elapsed() >= UPDATE_TRIAL {
            if process_running("lucent-shell") {
                log("Update läuft stabil – wird übernommen");
                let _ = std::process::Command::new("/bin/lucent-install").arg("bestaetigen").stdin(std::process::Stdio::null()).spawn();
            } else {
                log("Update: Desktop läuft nicht – altes System bleibt Standard");
            }
            update_pending = false;
        }
    };

    shutdown(&mut sup, halt);
}

/// So lange muss ein neues System laufen, bevor es Standard wird
const UPDATE_TRIAL: std::time::Duration = std::time::Duration::from_secs(40);
const UPDATE_CHECK_FIRST: std::time::Duration = std::time::Duration::from_secs(180);
const UPDATE_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

fn process_running(name: &str) -> bool {
    std::fs::read_dir("/proc").map(|rd| rd.flatten().any(|e| std::fs::read_to_string(e.path().join("comm")).map(|c| c.trim() == name).unwrap_or(false))).unwrap_or(false)
}

fn make_signal_fd() -> i32 {
    let set = lsys::sigset(&[
        lsys::SIGCHLD,
        lsys::SIGTERM, // ausschalten
        lsys::SIGINT,  // Strg+Alt+Entf -> neu starten
        lsys::SIGUSR1, // ausschalten
        lsys::SIGUSR2, // neu starten
        lsys::SIGHUP,  // Dienste neu einlesen
    ]);
    let _ = lsys::sigprocmask(lsys::SIG_BLOCK, set);
    lsys::signalfd(set).unwrap_or(-1)
}

fn handle_signals(sigfd: i32, sup: &mut Supervisor) -> Option<Halt> {
    let mut result = None;
    while let Some(sig) = lsys::read_signal(sigfd) {
        match sig {
            lsys::SIGCHLD => reap(sup),
            lsys::SIGTERM | lsys::SIGUSR1 => result = Some(Halt::PowerOff),
            lsys::SIGINT | lsys::SIGUSR2 => result = Some(Halt::Reboot),
            lsys::SIGHUP => sup.reload(SERVICES_FILE),
            _ => {}
        }
    }
    result
}

fn reap(sup: &mut Supervisor) {
    while let Ok((pid, status)) = lsys::wait_any(lsys::WNOHANG) {
        if pid <= 0 {
            break;
        }
        sup.exited(pid, status, Instant::now());
    }
}

/// Steuer-Socket: Datagramme mit einem Befehl. Erlaubt nur root und dem Desktop-Benutzer.
fn handle_control(fd: i32, sup: &mut Supervisor, auth: &mut auth::Auth) -> Option<Halt> {
    let mut result = None;
    let mut buf = [0u8; 1024];
    while let Ok(msg) = lsys::recvmsg(fd, &mut buf) {
        for f in &msg.fds {
            lsys::close(*f);
        }
        let uid = msg.uid.unwrap_or(u32::MAX);
        if uid != 0 && uid != USER_UID {
            continue;
        }
        let cmd = String::from_utf8_lossy(&buf[..msg.len]).into_owned();
        // Passwort-Anfragen (Zeilen: Befehl, Werte) bekommen eine Antwort.
        let mut lines = cmd.split('\n');
        let answer = match lines.next().unwrap_or("") {
            "auth" => Some(auth.check(USER_NAME, lines.next().unwrap_or(""))),
            "haspass" => Some(if auth.has_password(USER_NAME) { "yes" } else { "no" }),
            "passwd" => {
                let old = lines.next().unwrap_or("");
                let new = lines.next().unwrap_or("");
                let r = auth.change(USER_NAME, old, new);
                if r == "ok" {
                    log("Passwort geändert");
                }
                Some(r)
            }
            _ => None,
        };
        // Helligkeit: Monitore antworten langsam, init darf darauf nicht warten
        if let Some(v) = cmd.trim().strip_prefix("helligkeit") {
            let v = v.trim().parse::<u8>().ok().map(|v| v.clamp(1, 100));
            std::thread::spawn(move || {
                let a = hell::brightness(v).map(|v| v.to_string()).unwrap_or_else(|| "-".into());
                let _ = lsys::reply(fd, a.as_bytes(), &msg);
            });
            continue;
        }
        // Ruhemodus: kehrt erst nach dem Aufwachen zurück
        let answer = if cmd.trim() == "bios" {
            let ok = std::process::Command::new("/bin/lucent-install").arg("bios").stdin(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
            if ok {
                log("Neustart ins BIOS");
                result = Some(Halt::Reboot);
            }
            Some(if ok { "ok" } else { "fehler" }.to_string())
        } else if cmd.trim() == "ruhe" {
            let r = ruhe::sleep();
            // WLAN und Adresse frisch holen, Geräte können neu angemeldet sein
            fix_device_permissions();
            if !matches!(&r, Err(e) if e.starts_with("fehler")) {
                sup.restart("net");
            }
            Some(match r {
                Ok(None) => "ok".into(),
                Ok(Some(why)) => format!("ok nur-netzschalter {why}"),
                Err(e) => e,
            })
        } else {
            answer.map(String::from)
        };
        if let Some(a) = answer {
            let _ = lsys::reply(fd, a.as_bytes(), &msg);
            continue;
        }
        match cmd.trim() {
            "poweroff" => result = Some(Halt::PowerOff),
            "reboot" => result = Some(Halt::Reboot),
            "reload" => sup.reload(SERVICES_FILE),
            other => {
                if let Some(name) = other.strip_prefix("restart ") {
                    sup.restart(name.trim());
                } else if let Some(dev) = other.strip_prefix("einhaengen ") {
                    medien::command(dev.trim(), true, USER_UID, USER_GID);
                } else if let Some(dev) = other.strip_prefix("auswerfen ") {
                    medien::command(dev.trim(), false, USER_UID, USER_GID);
                }
            }
        }
    }
    result
}

fn mount_early() {
    let _ = std::fs::create_dir_all("/proc");
    let _ = std::fs::create_dir_all("/sys");
    let _ = std::fs::create_dir_all("/dev");
    let _ = std::fs::create_dir_all("/run");
    let _ = std::fs::create_dir_all("/tmp");
    mount("proc", "/proc", "proc", lsys::MS_NOSUID | lsys::MS_NODEV | lsys::MS_NOEXEC, "");
    mount("sysfs", "/sys", "sysfs", lsys::MS_NOSUID | lsys::MS_NODEV | lsys::MS_NOEXEC, "");
    mount("devtmpfs", "/dev", "devtmpfs", lsys::MS_NOSUID, "mode=0755");
    let _ = std::fs::create_dir_all("/dev/pts");
    let _ = std::fs::create_dir_all("/dev/shm");
    mount("devpts", "/dev/pts", "devpts", lsys::MS_NOSUID | lsys::MS_NOEXEC, "gid=5,mode=620,ptmxmode=666");
    mount("tmpfs", "/dev/shm", "tmpfs", lsys::MS_NOSUID | lsys::MS_NODEV, "mode=1777");
    mount("tmpfs", "/run", "tmpfs", lsys::MS_NOSUID | lsys::MS_NODEV, "mode=0755");
    mount("tmpfs", "/tmp", "tmpfs", lsys::MS_NOSUID | lsys::MS_NODEV, "mode=1777");
    // Eingesteckte Laufwerke: „geteilt“, damit laufende Apps im Container sie sofort sehen
    let _ = std::fs::create_dir_all(medien::ROOT);
    mount("tmpfs", medien::ROOT, "tmpfs", lsys::MS_NOSUID | lsys::MS_NODEV, "mode=0755");
    let _ = lsys::mount("none", medien::ROOT, "", lsys::MS_SHARED, "");
    let _ = std::os::unix::fs::symlink("/proc/self/fd", "/dev/fd");
}

fn prepare_runtime() -> bool {
    let _ = std::fs::create_dir_all(RUNTIME_DIR);
    let _ = std::fs::create_dir_all("/run/log");
    let user_rt = format!("/run/user/{USER_UID}");
    let _ = std::fs::create_dir_all(&user_rt);
    chown(&user_rt, USER_UID, USER_GID);
    chmod(&user_rt, 0o700);

    // /home liegt auf der Datenpartition; ohne sie im RAM.
    let persistent = storage::setup(USER_UID, USER_GID);
    let home = "/home/lucent";
    let _ = std::fs::create_dir_all(format!("{home}/.config/lucent"));
    if persistent {
        chown(home, USER_UID, USER_GID);
        chown(&format!("{home}/.config"), USER_UID, USER_GID);
        chown(&format!("{home}/.config/lucent"), USER_UID, USER_GID);
    } else {
        chown_recursive(home, USER_UID, USER_GID);
    }
    persistent
}

/// Grenzwerte, die Spiele (Proton/Wine) brauchen – dieselben Werte wie bei Arch und SteamOS
fn tune_for_games() {
    for (f, v) in [("vm/max_map_count", "1048576"), ("kernel/split_lock_mitigate", "0")] {
        let _ = std::fs::write(format!("/proc/sys/{f}"), v);
    }
    // Offene Dateien: Obergrenze hoch, Vorgabe bleibt 1024 (gilt für alle Dienste und Apps)
    let _ = lsys::set_nofile(1024, 524_288);
}

/// Kopf eines Swap-Bereichs, wie ihn `mkswap` schreibt (Seiten zu 4 KB)
fn swap_header(bytes: u64) -> [u8; 4096] {
    let mut h = [0u8; 4096];
    h[1024..1028].copy_from_slice(&1u32.to_ne_bytes()); // Version
    h[1028..1032].copy_from_slice(&((bytes / 4096 - 1) as u32).to_ne_bytes()); // letzte Seite
    h[4086..].copy_from_slice(b"SWAPSPACE2");
    h
}

/// Komprimierter Ausweichspeicher, halb so groß wie der Arbeitsspeicher: Wird es eng, packt der
/// Kernel selten Gebrauchtes zusammen, statt gleich Programme zu beenden. Gibt die Größe in MB zurück.
fn zram() -> Result<u64, String> {
    let mem = std::fs::read_to_string("/proc/meminfo").map_err(|e| e.to_string())?;
    let kb: u64 = mem.split_whitespace().nth(1).and_then(|n| n.parse().ok()).ok_or("Größe des Arbeitsspeichers unbekannt")?;
    let mb = kb / 2048;
    std::fs::write("/sys/block/zram0/disksize", format!("{mb}M")).map_err(|e| format!("zram: {e}"))?;
    std::fs::OpenOptions::new().write(true).open("/dev/zram0").and_then(|mut f| std::io::Write::write_all(&mut f, &swap_header(mb << 20))).map_err(|e| format!("zram: {e}"))?;
    lsys::swapon("/dev/zram0").map_err(|e| format!("swapon: {e:?}"))?;
    // Einzelne Seiten zurückholen: Vorauslesen lohnt nur bei Datenträgern
    let _ = std::fs::write("/proc/sys/vm/page-cluster", "0");
    Ok(mb)
}

/// hidraw nur für Spielecontroller freigeben: über Tastaturen ließe sich sonst mitlesen
fn is_gamepad_hid(uevent: &str) -> bool {
    const VENDORS: [&str; 5] = ["054C", "057E", "28DE", "045E", "2DC8"]; // Sony, Nintendo, Valve, Microsoft, 8BitDo
    let name = uevent.lines().find_map(|l| l.strip_prefix("HID_NAME=")).unwrap_or("").to_lowercase();
    uevent.lines().find_map(|l| l.strip_prefix("HID_ID=")).and_then(|id| id.split(':').nth(1)).is_some_and(|v| VENDORS.iter().any(|x| v.to_uppercase().ends_with(x)))
        && !name.contains("keyboard")
        && !name.contains("mouse")
        && !name.contains("nano transceiver")
}

/// Grafik-, Eingabe- und Tongeräte sowie tty1 gehören dem Desktop-Benutzer.
/// Entspricht dem, was sonst udev + logind erledigen – hier mit ein paar Zeilen.
fn fix_device_permissions() {
    for dir in ["/dev/dri", "/dev/input", "/dev/snd"] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    continue;
                }
                // Schon richtig: in Ruhe lassen (jede Änderung weckt die Oberfläche)
                use std::os::unix::fs::MetadataExt;
                if e.metadata().is_ok_and(|m| (m.uid(), m.gid(), m.mode() & 0o777) == (USER_UID, USER_GID, 0o660)) {
                    continue;
                }
                let s = p.to_string_lossy();
                // Erst der Modus: mit dem Besitzer kann die Oberfläche es sofort öffnen
                chmod(&s, 0o660);
                chown(&s, USER_UID, USER_GID);
            }
        }
    }
    for dev in ["/dev/tty1", "/dev/uinput", "/dev/rfkill"] {
        chown(dev, USER_UID, USER_GID);
        chmod(dev, 0o620);
    }
    for e in std::fs::read_dir("/sys/class/hidraw").into_iter().flatten().flatten() {
        if is_gamepad_hid(&std::fs::read_to_string(e.path().join("device/uevent")).unwrap_or_default()) {
            let dev = format!("/dev/{}", e.file_name().to_string_lossy());
            chown(&dev, USER_UID, USER_GID);
            chmod(&dev, 0o600);
        }
    }
    // Schnelle Windows-Synchronisation für Proton/Wine
    chmod("/dev/ntsync", 0o666);
    // Einhängen ohne root (iCloud, Dokumenten-Portal): fusermount öffnet es als Benutzer
    chmod("/dev/fuse", 0o666);
    // Hintergrundbeleuchtung (Laptops): Helligkeit für den Benutzer schreibbar machen.
    if let Ok(entries) = std::fs::read_dir("/sys/class/backlight") {
        for e in entries.flatten() {
            let p = e.path().join("brightness");
            chown(&p.to_string_lossy(), USER_UID, USER_GID);
        }
    }
}

fn shutdown(sup: &mut Supervisor, halt: Halt) -> ! {
    log(match halt {
        Halt::PowerOff => "fahre herunter",
        Halt::Reboot => "starte neu",
    });
    let cmd = match halt {
        Halt::PowerOff => lsys::RB_POWER_OFF,
        Halt::Reboot => lsys::RB_AUTOBOOT,
    };
    // Notbremse: hängt irgendetwas beim Herunterfahren, nach 10 s trotzdem ausschalten/neu starten
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        log_crit("Herunterfahren hängt – erzwinge es");
        let _ = lsys::reboot(cmd);
        log_crit("erzwungener Neustart fehlgeschlagen");
    });
    log_crit("Dienste beenden");
    sup.stop_all();

    // Allen übrigen Prozessen zuerst die Chance geben, sich sauber zu beenden.
    let _ = lsys::kill(-1, lsys::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match lsys::wait_any(lsys::WNOHANG) {
            Err(_) => break, // keine Kinder mehr
            Ok((0, _)) => std::thread::sleep(Duration::from_millis(50)),
            Ok(_) => {}
        }
    }
    let _ = lsys::kill(-1, lsys::SIGKILL);
    log_crit("Prozesse beendet");
    lsys::sync();
    log_crit("Daten geschrieben");
    // Die gemeinsame Umgebung der Apps hält die Datenpartition fest
    let _ = lsys::umount("/run/lucent-box/mnt", lsys::MNT_DETACH);
    // Datenpartition sauber aushängen; klappt das nicht, wenigstens schreibgeschützt.
    for t in ["/home", storage::DATA] {
        if lsys::umount(t, 0).is_err() {
            let _ = lsys::mount("", t, "", lsys::MS_REMOUNT | lsys::MS_RDONLY, "");
        }
    }
    unmount_all();
    lsys::sync();
    log_crit("Dateisysteme ausgehängt");
    let r = lsys::reboot(cmd);
    log_crit(&format!("reboot() fehlgeschlagen: {r:?}"));
    // Sollte nie erreicht werden – PID 1 darf aber nicht enden.
    loop {
        lsys::pause();
    }
}

fn unmount_all() {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else { return };
    let targets: Vec<String> = mounts
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1).map(|s| s.replace("\\040", " ")))
        .collect();
    for t in targets.iter().rev() {
        if t == "/" || t == "/proc" || t == "/sys" || t == "/dev" {
            continue;
        }
        let _ = lsys::umount(t, lsys::MNT_DETACH);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn swap_kopf() {
        let h = super::swap_header(1 << 20);
        assert_eq!(h[1024..1032], [1, 0, 0, 0, 255, 0, 0, 0]); // Version 1, letzte von 256 Seiten
        assert_eq!(&h[4086..], b"SWAPSPACE2");
    }
}
