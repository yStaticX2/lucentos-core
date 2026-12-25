//! Dienstverwaltung: startet die Programme aus /etc/lucent/services und überwacht sie.
//!
//! Dateiformat (eine Zeile pro Dienst, `#` leitet Kommentare ein):
//!
//! ```text
//! # name     benutzer  neustart  befehl …
//! shell      lucent    always    /bin/lucent-shell
//! ```
//!
//! `neustart`: `always` (bei Absturz neu starten) oder `once` (nur einmal starten).
//! Stürzt ein Dienst innerhalb einer Minute fünfmal ab, gibt init auf, statt ihn endlos
//! neu zu starten – das spart CPU und hält das Log lesbar.

use crate::sys::log;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_FAILS: usize = 5;
const FAIL_WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq)]
struct Spec {
    name: String,
    user: String,
    always: bool,
    argv: Vec<String>,
}

struct Service {
    spec: Spec,
    pid: Option<i32>,
    failures: Vec<Instant>,
    next_start: Option<Instant>,
    gave_up: bool,
    stopping: bool,
}

pub struct Supervisor {
    services: Vec<Service>,
}

struct User {
    uid: u32,
    gid: u32,
    home: String,
    groups: Vec<u32>,
}

impl Supervisor {
    pub fn load(path: &str) -> Self {
        let specs = parse(path);
        Supervisor { services: specs.into_iter().map(Service::new).collect() }
    }

    /// Datei neu einlesen: neue Dienste starten, entfernte beenden, geänderte neu starten.
    pub fn reload(&mut self, path: &str) {
        let specs = parse(path);
        for s in &mut self.services {
            if !specs.iter().any(|n| *n == s.spec) {
                s.stopping = true;
                if let Some(pid) = s.pid {
                    let _ = lsys::kill(pid, lsys::SIGTERM);
                }
            }
        }
        for spec in specs {
            if !self.services.iter().any(|s| s.spec == spec && !s.stopping) {
                let mut svc = Service::new(spec);
                svc.start();
                self.services.push(svc);
            }
        }
        self.services.retain(|s| !(s.stopping && s.pid.is_none()));
    }

    pub fn start_all(&mut self) {
        for s in &mut self.services {
            s.start();
        }
    }

    pub fn restart(&mut self, name: &str) {
        for s in &mut self.services {
            if s.spec.name == name {
                s.gave_up = false;
                s.failures.clear();
                match s.pid {
                    Some(pid) => {
                        // exited() startet ihn danach wieder.
                        let _ = lsys::kill(pid, lsys::SIGTERM);
                    }
                    None => s.start(),
                }
            }
        }
    }

    pub fn stop_all(&mut self) {
        for s in &mut self.services {
            s.stopping = true;
            if let Some(pid) = s.pid {
                    let _ = lsys::kill(pid, lsys::SIGTERM);
                }
        }
    }

    pub fn exited(&mut self, pid: i32, status: i32, now: Instant) {
        let Some(s) = self.services.iter_mut().find(|s| s.pid == Some(pid)) else {
            return; // verwaister Prozess, nur eingesammelt
        };
        s.pid = None;
        let clean = lsys::exited_cleanly(status);
        if s.stopping {
            return;
        }
        if !clean {
            log(&format!("Dienst {} beendet (Status {status})", s.spec.name));
            s.failures.retain(|t| now.duration_since(*t) < FAIL_WINDOW);
            s.failures.push(now);
        }
        if !s.spec.always {
            return;
        }
        if s.failures.len() >= MAX_FAILS {
            log(&format!("Dienst {} stürzt wiederholt ab – gebe auf", s.spec.name));
            s.gave_up = true;
            return;
        }
        // Exponentielles Warten: 0,5 s, 1 s, 2 s, 4 s …
        let delay = Duration::from_millis(500u64 << s.failures.len().min(6));
        s.next_start = Some(now + delay);
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.services.iter().filter_map(|s| s.next_start).min()
    }

    pub fn tick(&mut self, now: Instant) {
        for s in &mut self.services {
            if let Some(t) = s.next_start {
                if t <= now && s.pid.is_none() && !s.gave_up && !s.stopping {
                    s.next_start = None;
                    s.start();
                }
            }
        }
        self.services.retain(|s| !(s.stopping && s.pid.is_none()));
    }
}

impl Service {
    fn new(spec: Spec) -> Self {
        Service { spec, pid: None, failures: Vec::new(), next_start: None, gave_up: false, stopping: false }
    }

    fn start(&mut self) {
        if self.pid.is_some() || self.spec.argv.is_empty() {
            return;
        }
        let Some(user) = lookup_user(&self.spec.user) else {
            log(&format!("Dienst {}: Benutzer {} unbekannt", self.spec.name, self.spec.user));
            self.gave_up = true;
            return;
        };

        // Testläufe (Datei /etc/lucent/debug): Ausgaben direkt auf die serielle Konsole.
        let debug = std::path::Path::new("/etc/lucent/debug").exists();
        let logpath = if debug { (if cfg!(target_arch = "aarch64") { "/dev/ttyAMA0" } else { "/dev/ttyS0" }).to_string() } else { format!("/run/log/{}.log", self.spec.name) };
        let log_file = if debug { std::os::unix::fs::OpenOptionsExt::custom_flags(std::fs::OpenOptions::new().write(true), 0o400).open(&logpath).ok() } else { std::fs::File::create(&logpath).ok() };
        if log_file.is_some() && !debug {
            let _ = std::os::unix::fs::chown(&logpath, Some(user.uid), Some(user.gid));
        }
        let stdout = log_file.as_ref().and_then(|f| f.try_clone().ok()).map(Stdio::from).unwrap_or(Stdio::null());
        let stderr = log_file.map(Stdio::from).unwrap_or(Stdio::null());

        let mut cmd = Command::new(&self.spec.argv[0]);
        cmd.args(&self.spec.argv[1..])
            .env_clear()
            .env("PATH", "/bin")
            .env("HOME", &user.home)
            .env("USER", &self.spec.user)
            .env("LOGNAME", &self.spec.user)
            .env("XDG_RUNTIME_DIR", format!("/run/user/{}", user.uid))
            .env("XDG_CONFIG_HOME", format!("{}/.config", user.home))
            .env("LANG", "de_DE.UTF-8")
            .env("TERM", "linux")
            .current_dir(&user.home)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        let (uid, gid, groups) = (user.uid, user.gid, user.groups.clone());
        // Läuft im Kind nach fork(), vor exec(): eigene Sitzung und Benutzerrechte.
        // init blockiert Signale für sein signalfd, und Kinder erben das: Ohne Zurücksetzen käme
        // in keinem Programm SIGTERM, SIGCHLD oder Strg+C an.
        unsafe {
            cmd.pre_exec(move || {
                let _ = lsys::setsid();
                let _ = lsys::sigprocmask(lsys::SIG_SETMASK, 0);
                if uid != 0 {
                    let fail = |_| std::io::Error::from_raw_os_error(1);
                    lsys::setgroups(&groups).map_err(fail)?;
                    lsys::setgid(gid).map_err(fail)?;
                    lsys::setuid(uid).map_err(fail)?;
                }
                Ok(())
            });
        }
        match cmd.spawn() {
            Ok(child) => {
                self.pid = Some(child.id() as i32);
                // Die Oberfläche geht vor: Rechnet Steam Shader oder baut etwas auf allen Kernen,
                // sollen Maus und Bild nicht stocken. Das gilt nur für ihre eigene Sitzung; Apps
                // starten in neuen Sitzungen (setsid) und damit wieder ohne Vorrang.
                if self.spec.name == "shell" {
                    let _ = std::fs::write(format!("/proc/{}/autogroup", child.id()), "-10");
                }
            }
            Err(e) => {
                log(&format!("Dienst {}: Start fehlgeschlagen: {e}", self.spec.name));
                self.gave_up = true;
            }
        }
    }
}

fn parse(path: &str) -> Vec<Spec> {
    let Ok(text) = std::fs::read_to_string(path) else {
        log(&format!("{path} fehlt – keine Dienste"));
        return Vec::new();
    };
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let name = it.next()?.to_string();
            let user = it.next()?.to_string();
            let always = match it.next()? {
                "always" => true,
                "once" => false,
                _ => return None,
            };
            let argv: Vec<String> = it.map(String::from).collect();
            if argv.is_empty() {
                return None;
            }
            Some(Spec { name, user, always, argv })
        })
        .collect()
}

fn lookup_user(name: &str) -> Option<User> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    let (uid, gid, home) = passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() >= 6 && f[0] == name {
            Some((f[2].parse().ok()?, f[3].parse().ok()?, f[5].to_string()))
        } else {
            None
        }
    })?;
    let mut groups = vec![gid];
    if let Ok(group) = std::fs::read_to_string("/etc/group") {
        for l in group.lines() {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() >= 4 && f[3].split(',').any(|m| m == name) {
                if let Ok(g) = f[2].parse() {
                    groups.push(g);
                }
            }
        }
    }
    Some(User { uid, gid, home, groups })
}
