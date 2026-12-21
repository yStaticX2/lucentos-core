//! lsh – die Kommandozeile von LucentOS Core.
//!
//! Klein und ohne fremde Programme nutzbar: Die wichtigsten Befehle sind eingebaut
//! (`help` zeigt sie). Andere Programme werden über PATH gestartet.
//! Zeilenbearbeitung (Rücktaste, Strg+U …) übernimmt der Kernel im Terminal.

use lucent_ui::time::{DateTime, Zone};
use std::io::{self, BufRead, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

const C_RESET: &str = "\x1b[0m";
const C_BOLD: &str = "\x1b[1m";
const C_DIM: &str = "\x1b[2m";
const C_BLUE: &str = "\x1b[1;34m";
const C_GREEN: &str = "\x1b[1;32m";
const C_CYAN: &str = "\x1b[36m";
const C_RED: &str = "\x1b[31m";
const C_ACCENT: &str = "\x1b[38;2;10;132;255m";

fn main() {
    // Strg+C soll laufende Programme beenden, nicht die Kommandozeile selbst.
    lsys::ignore_signal(lsys::SIGINT);
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "-c" {
        std::process::exit(run_line(&args[2..].join(" ")));
    }
    // Ein eingebauter Befehl mit fertig getrennten Wörtern (aus der bash, siehe lucent-box)
    if args.len() > 2 && args[1] == "--befehl" {
        std::process::exit(run(args[2..].to_vec()));
    }
    let interactive = args.len() < 2;
    if interactive {
        println!("{C_ACCENT}◆{C_RESET} {C_BOLD}VitreOS{C_RESET}  –  {C_DIM}„help“ zeigt alle Befehle{C_RESET}");
    }
    let stdin = io::stdin();
    let mut status = 0;
    loop {
        if interactive {
            print!("{}", prompt(status));
            let _ = io::stdout().flush();
        }
        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        status = run_line(line.trim());
    }
}

/// Schlicht: nur „VitreOS ❯“ (Pfeil rot, wenn der letzte Befehl fehlschlug)
fn prompt(status: i32) -> String {
    let mark = if status == 0 { format!("{C_ACCENT}❯{C_RESET}") } else { format!("{C_RED}❯{C_RESET}") };
    format!("\x1b[1mVitreOS{C_RESET} {mark} ")
}

/// Zeile ausführen: Befehle mit `;` oder `&&` getrennt.
fn run_line(line: &str) -> i32 {
    let mut status = 0;
    for part in line.split(';') {
        for (i, cmd) in part.split("&&").enumerate() {
            if i > 0 && status != 0 {
                break;
            }
            let words = split_words(cmd.trim());
            if words.is_empty() {
                continue;
            }
            status = run(words);
        }
    }
    status
}

/// Wörter trennen, Anführungszeichen, ~ und $VARIABLEN auflösen.
fn split_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '#') if !started => break,
            (None, c) if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, '"') | (None, '\'') => {
                quote = Some(c);
                started = true;
            }
            (Some(q), c) if c == q => quote = None,
            (q, '$') if q != Some('\'') => {
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_alphanumeric() || n == '_' {
                        name.push(n);
                        chars.next();
                    } else {
                        break;
                    }
                }
                cur.push_str(&std::env::var(&name).unwrap_or_default());
                started = true;
            }
            (None, '~') if !started => {
                cur.push_str(&std::env::var("HOME").unwrap_or_default());
                started = true;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
                started = true;
            }
            (_, c) => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

fn run(mut words: Vec<String>) -> i32 {
    // Umleitung: > datei, >> datei
    let mut redirect: Option<(String, bool)> = None;
    if let Some(i) = words.iter().position(|w| w == ">" || w == ">>") {
        if let Some(f) = words.get(i + 1) {
            redirect = Some((f.clone(), words[i] == ">>"));
        }
        words.truncate(i);
    }
    let mut out: Box<dyn Write> = match &redirect {
        Some((f, append)) => match std::fs::OpenOptions::new().create(true).write(true).append(*append).truncate(!*append).open(f) {
            Ok(file) => Box::new(file),
            Err(e) => {
                eprintln!("lsh: {f}: {e}");
                return 1;
            }
        },
        None => Box::new(io::stdout()),
    };
    let cmd = words[0].as_str();
    let args = &words[1..];
    let r = match cmd {
        "help" => help(&mut out),
        "cd" => cd(args),
        "pwd" => writeln!(out, "{}", std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default()).map_err(|e| e.to_string()),
        "echo" => writeln!(out, "{}", args.join(" ")).map_err(|e| e.to_string()),
        "ls" => ls(&mut out, args),
        "cat" => cat(&mut out, args),
        "mkdir" => each(args, |a| std::fs::create_dir_all(a)),
        "rmdir" => each(args, |a| std::fs::remove_dir(a)),
        "touch" => each(args, |a| std::fs::OpenOptions::new().create(true).append(true).open(a).map(|_| ())),
        "rm" => rm(args),
        "cp" => two(args, |a, b| std::fs::copy(a, target(a, b)).map(|_| ())),
        "mv" => two(args, |a, b| std::fs::rename(a, target(a, b))),
        "clear" => write!(out, "\x1b[H\x1b[2J\x1b[3J").map_err(|e| e.to_string()),
        "exit" => std::process::exit(args.first().and_then(|a| a.parse().ok()).unwrap_or(0)),
        "env" => {
            for (k, v) in std::env::vars() {
                let _ = writeln!(out, "{k}={v}");
            }
            Ok(())
        }
        "export" => {
            for a in args {
                if let Some((k, v)) = a.split_once('=') {
                    std::env::set_var(k, v);
                }
            }
            Ok(())
        }
        "uname" => writeln!(out, "VitreOS {} {}", read_trim("/proc/sys/kernel/osrelease"), std::env::consts::ARCH).map_err(|e| e.to_string()),
        "uptime" => writeln!(out, "läuft seit {}", uptime()).map_err(|e| e.to_string()),
        "free" => free(&mut out),
        "ps" => ps(&mut out),
        "kill" => each(args, |a| {
            let pid: i32 = a.parse().map_err(|_| io::Error::other("keine Prozessnummer"))?;
            lsys::kill(pid, lsys::SIGTERM).map(|_| ()).map_err(|e| io::Error::from_raw_os_error(e.0))
        }),
        "date" => {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            let z = Zone::load();
            let d = DateTime::from_unix(t + z.offset_at(t) as i64);
            writeln!(out, "{} {} {:02}:{:02}:{:02}", d.date_de(), d.year, d.hour, d.minute, d.second).map_err(|e| e.to_string())
        }
        "fetch" => fetch(&mut out),
        "reboot" if args.first().map(|a| a.as_ref()) == Some("bios") => init_command("bios"),
        "poweroff" | "reboot" => init_command(cmd),
        "passwd" => passwd(),
        "notify" => notify(args),
        _ => return external(cmd, args, redirect.is_some()),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{cmd}: {e}");
            1
        }
    }
}

fn help(out: &mut dyn Write) -> Result<(), String> {
    let cmds = [
        ("ls [-a] [-l] [ordner]", "Inhalt anzeigen"),
        ("cd [ordner]", "Ordner wechseln"),
        ("pwd", "aktuellen Ordner zeigen"),
        ("cat datei …", "Datei ausgeben"),
        ("echo text", "Text ausgeben (> datei leitet um)"),
        ("mkdir / rmdir / touch", "Ordner bzw. Datei anlegen, löschen"),
        ("cp / mv quelle ziel", "kopieren / verschieben"),
        ("rm [-r] pfad …", "löschen"),
        ("ps / kill pid", "Prozesse anzeigen / beenden"),
        ("free / uptime / date / uname", "Systeminfos"),
        ("fetch", "System-Übersicht"),
        ("env / export NAME=wert", "Umgebungsvariablen"),
        ("clear", "Bildschirm leeren"),
        ("passwd", "Passwort ändern"),
        ("notify titel [text]", "Mitteilung anzeigen"),
        ("reboot / poweroff", "neu starten / ausschalten"),
        ("exit", "beenden"),
    ];
    for (c, d) in cmds {
        writeln!(out, "  {C_BOLD}{c:<30}{C_RESET} {d}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn cd(args: &[String]) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let dir = args.first().cloned().unwrap_or(home);
    std::env::set_current_dir(&dir).map_err(|e| format!("{dir}: {e}"))?;
    std::env::set_var("PWD", std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default());
    Ok(())
}

fn ls(out: &mut dyn Write, args: &[String]) -> Result<(), String> {
    let all = args.iter().any(|a| a.starts_with('-') && a.contains('a'));
    let long = args.iter().any(|a| a.starts_with('-') && a.contains('l'));
    let paths: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let dir = paths.first().map(|s| s.as_str()).unwrap_or(".");
    let p = Path::new(dir);
    if p.is_file() {
        return writeln!(out, "{dir}").map_err(|e| e.to_string());
    }
    let mut entries: Vec<_> = std::fs::read_dir(p).map_err(|e| format!("{dir}: {e}"))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && !all {
            continue;
        }
        let meta = e.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let exec = meta.as_ref().map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false);
        let colored = if is_dir {
            format!("{C_BLUE}{name}/{C_RESET}")
        } else if exec {
            format!("{C_GREEN}{name}{C_RESET}")
        } else {
            name.clone()
        };
        if long {
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mode = meta.as_ref().map(|m| m.permissions().mode()).unwrap_or(0);
            writeln!(out, "{} {:>9}  {colored}", mode_string(mode, is_dir), human(size)).map_err(|e| e.to_string())?;
        } else {
            writeln!(out, "{colored}").map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn mode_string(m: u32, dir: bool) -> String {
    let mut s = String::from(if dir { "d" } else { "-" });
    for shift in [6, 3, 0] {
        let b = (m >> shift) & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

fn human(n: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{:.1} {}", v, units[u]).replace('.', ",")
    }
}

fn cat(out: &mut dyn Write, args: &[String]) -> Result<(), String> {
    for a in args {
        let data = std::fs::read(a).map_err(|e| format!("{a}: {e}"))?;
        out.write_all(&data).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn each(args: &[String], f: impl Fn(&str) -> io::Result<()>) -> Result<(), String> {
    if args.is_empty() {
        return Err("Pfad fehlt".into());
    }
    for a in args {
        f(a).map_err(|e| format!("{a}: {e}"))?;
    }
    Ok(())
}

fn two(args: &[String], f: impl Fn(&str, &str) -> io::Result<()>) -> Result<(), String> {
    match args {
        [a, b] => f(a, b).map_err(|e| format!("{a}: {e}")),
        _ => Err("Quelle und Ziel angeben".into()),
    }
}

/// Ist das Ziel ein Ordner, landet die Datei darin.
fn target(src: &str, dst: &str) -> PathBuf {
    let d = Path::new(dst);
    if d.is_dir() {
        d.join(Path::new(src).file_name().unwrap_or_default())
    } else {
        d.to_path_buf()
    }
}

fn rm(args: &[String]) -> Result<(), String> {
    let rec = args.iter().any(|a| a == "-r" || a == "-rf");
    let paths: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    if paths.is_empty() {
        return Err("Pfad fehlt".into());
    }
    for p in paths {
        let path = Path::new(p);
        let r = if path.is_dir() {
            if rec {
                std::fs::remove_dir_all(path)
            } else {
                Err(io::Error::other("ist ein Ordner (rm -r verwenden)"))
            }
        } else {
            std::fs::remove_file(path)
        };
        r.map_err(|e| format!("{p}: {e}"))?;
    }
    Ok(())
}

fn read_trim(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn uptime() -> String {
    let secs: f64 = read_trim("/proc/uptime").split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let s = secs as u64;
    let (h, m) = (s / 3600, s / 60 % 60);
    if h > 0 {
        format!("{h} Std. {m} Min.")
    } else {
        format!("{m} Min. {} Sek.", s % 60)
    }
}

/// (gesamt, belegt) in Bytes
fn memory() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| -> u64 {
        text.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = get("MemTotal:");
    (total, total.saturating_sub(get("MemAvailable:")))
}

fn free(out: &mut dyn Write) -> Result<(), String> {
    let (t, u) = memory();
    writeln!(out, "Arbeitsspeicher: {} von {} belegt ({} frei)", human(u), human(t), human(t - u)).map_err(|e| e.to_string())
}

fn ps(out: &mut dyn Write) -> Result<(), String> {
    writeln!(out, "{C_BOLD}{:>6}  {:>10}  NAME{C_RESET}", "PID", "SPEICHER").map_err(|e| e.to_string())?;
    let mut procs: Vec<(u32, String, u64)> = Vec::new();
    for e in std::fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let name = read_trim(&format!("/proc/{pid}/comm"));
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        let rss = status
            .lines()
            .find(|l| l.starts_with("VmRSS:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024;
        procs.push((pid, name, rss));
    }
    procs.sort();
    for (pid, name, rss) in procs {
        if rss == 0 {
            continue; // Kernel-Threads ausblenden
        }
        writeln!(out, "{pid:>6}  {:>10}  {name}", human(rss)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn fetch(out: &mut dyn Write) -> Result<(), String> {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_else(|| "unbekannt".into());
    let gpu = gpu_name();
    let (t, u) = memory();
    let procs = std::fs::read_dir("/proc").map(|r| r.flatten().filter(|e| e.file_name().to_string_lossy().parse::<u32>().is_ok()).count()).unwrap_or(0);
    let logo = [
        "      ◆      ",
        "     ◆◆◆     ",
        "    ◆◆◆◆◆    ",
        "   ◆◆◆◆◆◆◆   ",
        "    ◆◆◆◆◆    ",
        "     ◆◆◆     ",
        "      ◆      ",
    ];
    let user = std::env::var("USER").unwrap_or_else(|_| "lucent".into());
    let info = [
        format!("{C_BOLD}{user}{C_RESET}@{C_BOLD}lucentos{C_RESET}"),
        format!("{C_ACCENT}System{C_RESET}    VitreOS {}", std::env::consts::ARCH),
        format!("{C_ACCENT}Kernel{C_RESET}    Linux {}", read_trim("/proc/sys/kernel/osrelease")),
        format!("{C_ACCENT}Laufzeit{C_RESET}  {}", uptime()),
        format!("{C_ACCENT}Shell{C_RESET}     lsh · Terminal lucent-term"),
        format!("{C_ACCENT}CPU{C_RESET}       {cpu}"),
        format!("{C_ACCENT}GPU{C_RESET}       {gpu}"),
        format!("{C_ACCENT}Speicher{C_RESET}  {} / {} · {procs} Prozesse", human(u), human(t)),
    ];
    for i in 0..info.len().max(logo.len()) {
        let l = logo.get(i).copied().unwrap_or("             ");
        let r = info.get(i).cloned().unwrap_or_default();
        writeln!(out, "{C_ACCENT}{l}{C_RESET}  {r}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn gpu_name() -> String {
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else { return "unbekannt".into() };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with("card") || n.contains('-') {
            continue;
        }
        let dev = e.path().join("device");
        let vendor = read_trim(&dev.join("vendor").to_string_lossy());
        let device = read_trim(&dev.join("device").to_string_lossy());
        let driver = std::fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
        return match (vendor.as_str(), device.as_str()) {
            ("0x1002", "0x7550") => "AMD Radeon RX 9070 XT".into(),
            ("0x1002", "0x13c0") => "AMD Radeon (Ryzen-iGPU)".into(),
            ("0x1002", d) => format!("AMD Radeon ({d}, {driver})"),
            ("0x1234", _) => "QEMU-Grafik (bochs)".into(),
            ("0x1af4", _) => "virtio-gpu".into(),
            (v, d) => format!("{v}:{d} ({driver})"),
        };
    }
    "unbekannt".into()
}

/// Zeile ohne Bildschirmecho lesen (für Passwörter).
fn read_secret(prompt: &str) -> String {
    const TCGETS: usize = 0x5401;
    const TCSETS: usize = 0x5402;
    const ECHO: u32 = 0o10;
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut t = [0u32; 9]; // struct termios des Kernels (36 Byte)
    let have = unsafe { lsys::ioctl(0, TCGETS, t.as_mut_ptr() as usize) }.is_ok();
    if have {
        let mut quiet = t;
        quiet[3] &= !ECHO;
        let _ = unsafe { lsys::ioctl(0, TCSETS, quiet.as_ptr() as usize) };
    }
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    if have {
        let _ = unsafe { lsys::ioctl(0, TCSETS, t.as_ptr() as usize) };
    }
    println!();
    line.trim_end_matches(['\n', '\r']).to_string()
}

fn init_request(req: &str) -> Result<String, String> {
    lsys::request("/run/lucent/init.sock", req.as_bytes(), 5000).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string())
}

fn passwd() -> Result<(), String> {
    let has = init_request("haspass")? == "yes";
    let old = if has { read_secret("Aktuelles Passwort: ") } else { String::new() };
    let new = read_secret("Neues Passwort (leer = keins): ");
    if read_secret("Wiederholen: ") != new {
        return Err("die Passwörter stimmen nicht überein".into());
    }
    match init_request(&format!("passwd\n{old}\n{new}"))?.as_str() {
        "ok" if new.is_empty() => println!("Passwort entfernt."),
        "ok" => println!("Passwort gespeichert."),
        "fail" => return Err("das aktuelle Passwort ist falsch".into()),
        other => return Err(format!("Fehler ({other})")),
    }
    Ok(())
}

fn notify(args: &[String]) -> Result<(), String> {
    let Some(title) = args.first() else { return Err("Titel fehlt".into()) };
    let body = args[1..].join(" ");
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0).map_err(|e| e.to_string())?;
    let r = lsys::sendto_unix(fd, format!("terminal\n{title}\n{body}").as_bytes(), &format!("{dir}/lucent-notify"));
    lsys::close(fd);
    r.map(|_| ()).map_err(|e| format!("Mitteilung nicht zugestellt ({e})"))
}

fn init_command(cmd: &str) -> Result<(), String> {
    let fd = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0).map_err(|e| e.to_string())?;
    let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
    let r = lsys::sendto_unix(fd, cmd.as_bytes(), "/run/lucent/init.sock");
    lsys::close(fd);
    r.map(|_| ()).map_err(|e| e.to_string())
}

fn external(cmd: &str, args: &[String], _redirected: bool) -> i32 {
    let path = if cmd.contains('/') {
        Some(PathBuf::from(cmd))
    } else {
        std::env::var("PATH").unwrap_or_else(|_| "/bin".into()).split(':').map(|d| Path::new(d).join(cmd)).find(|p| p.is_file())
    };
    // Alles andere kommt aus dem Arch-Container, wenn er eingerichtet ist
    let arch = Path::new("/data/arch/.lucent-box").exists() && !cmd.contains('/') && ["usr/bin", "usr/local/bin"].iter().any(|d| std::fs::symlink_metadata(Path::new("/data/arch").join(d).join(cmd)).is_ok());
    if path.is_none() && arch {
        let full: Vec<String> = if cmd == "pacman" || cmd == "yay" { vec![cmd.to_string()] } else { vec!["run".into(), cmd.to_string()] };
        return external("/bin/lucent-box", &[full, args.to_vec()].concat(), _redirected);
    }
    let Some(path) = path else {
        eprintln!("{C_RED}lsh:{C_RESET} „{cmd}“ gibt es nicht – {C_CYAN}help{C_RESET} zeigt die eingebauten Befehle");
        return 127;
    };
    let mut c = std::process::Command::new(path);
    c.args(args);
    unsafe {
        c.pre_exec(|| {
            lsys::default_signal(lsys::SIGINT);
            Ok(())
        });
    }
    match c.status() {
        Ok(s) => s.code().unwrap_or(130),
        Err(e) => {
            eprintln!("lsh: {cmd}: {e}");
            126
        }
    }
}
