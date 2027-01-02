//! lucent-box – Apps aus Arch Linux (pacman und AUR über yay) auf LucentOS Core.
//!
//! Das Grundsystem bleibt eigen; Programme von außen leben in einem Arch-Wurzelordner
//! auf der Datenpartition (/data/arch). lucent-box betritt ihn mit einem eigenen
//! Mount-Namespace und chroot, teilt /home, /dev, /run (Wayland, Sound), /tmp und das
//! Netz – ohne Sandbox, Apps sehen also die eigenen Dateien wie gewohnt.
//!
//! Rechte: lucent-box ist setuid root, braucht das aber nur zum Einhängen. Alles läuft
//! danach als der aufrufende Benutzer. Root-Rechte im Container gibt es nur über sudo,
//! und sudo fragt nach demselben Passwort wie der Sperrbildschirm (der Hash wird bei
//! jedem Start in den Container übernommen).

mod disks;
mod games;

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitStatus};

const ROOT: &str = "/data/arch";
const APPS: &str = "/data/box/apps";
const MIRROR: &str = "https://geo.mirror.pkgbuild.com";
const BOOTSTRAP: &str = "iso/latest/archlinux-bootstrap-x86_64.tar.zst";
const SUMS: &str = "https://archlinux.org/iso/latest/sha256sums.txt";
const SHADOW: [&str; 2] = ["/data/system/shadow", "/run/lucent/shadow"];
const DONE: &str = ".lucent-box";
/// Dort sieht der Container das Startmenü-Verzeichnis des Grundsystems
const INSIDE_APPS: &str = "/.lucent-box-apps";
/// Zeichen für die Shell, dass die Einträge vollständig sind (`shell/src/main.rs`)
const DONE_APPS: &str = ".fertig";
/// Spiele beim letzten Einlesen: `apps --spiele` tut nichts, solange sich daran nichts ändert
const SEEN_GAMES: &str = ".spiele";
/// Gruppen des Desktop-Benutzers im Grundsystem (tty, video, input, audio) – für /dev
const DEV_GROUPS: [u32; 4] = [5, 44, 97, 92];

fn say(s: &str) {
    eprintln!("\x1b[1;34m==>\x1b[0m \x1b[1m{s}\x1b[0m");
}

fn die(s: &str) -> ! {
    eprintln!("lucent-box: {s}");
    std::process::exit(1);
}

#[derive(Clone)]
struct User {
    name: String,
    uid: u32,
    gid: u32,
    home: String,
}

/// Der Mensch hinter dem Aufruf (bei sudo der ursprüngliche Benutzer)
fn caller() -> User {
    let ruid = lsys::getuid();
    let uid = if ruid != 0 {
        ruid
    } else {
        std::env::var("SUDO_UID").ok().and_then(|v| v.parse().ok()).unwrap_or(1000)
    };
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    for l in passwd.lines() {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() >= 6 && f[2].parse() == Ok(uid) {
            return User { name: f[0].into(), uid, gid: f[3].parse().unwrap_or(uid), home: f[5].into() };
        }
    }
    User { name: "lucent".into(), uid, gid: uid, home: "/home/lucent".into() }
}

fn ready(root: &str) -> bool {
    Path::new(root).join(DONE).exists()
}

/// Umgebung der Apps, solange das System läuft (nur root kommt an den Ordner)
const SHARED: &str = "/run/lucent-box";

/// Aus dem Container gerufen (Terminal mit der bash von Arch)? Dann zuerst zurück ins Grundsystem,
/// sonst gäbe es /data/arch und die übrigen Programme von VitreOS nicht.
fn back_to_host() {
    use std::os::fd::AsRawFd;
    let ns = |p: &str| std::fs::read_link(format!("/proc/{p}/ns/mnt")).ok();
    let (Some(own), Some(host)) = (ns("self"), ns("1")) else { return };
    if own == host {
        return;
    }
    match std::fs::File::open("/proc/1/ns/mnt").map(|f| lsys::setns(f.as_raw_fd(), lsys::CLONE_NEWNS).is_ok()) {
        Ok(true) => {}
        _ => die("der Wechsel ins Grundsystem geht von hier aus nicht"),
    }
}

/// Programme des Grundsystems und Befehle der eigenen Kommandozeile (lsh), die auch im Terminal
/// mit der bash von Arch gehen sollen. Dort liegt je ein kleines Skript, das `aussen` ruft.
const HOST_PROGRAMS: [&str; 8] = ["lucent-install", "lucent-settings", "lucent-files", "lucent-apps", "lucent-term", "lucent-net", "lucent-fetch", "lsh"];
const HOST_COMMANDS: [&str; 5] = ["reboot", "poweroff", "passwd", "notify", "fetch"];

/// Programm im Grundsystem mit den Rechten des Aufrufers starten
fn outside(u: &User, here: Option<std::path::PathBuf>, rest: &[String]) -> ! {
    let Some(name) = rest.first().map(String::as_str) else { die("welcher Befehl?") };
    let mut c = if HOST_PROGRAMS.contains(&name) {
        Command::new(format!("/bin/{name}"))
    } else if HOST_COMMANDS.contains(&name) {
        let mut c = Command::new("/bin/lsh");
        c.args(["--befehl", name]);
        c
    } else {
        die(&format!("„{name}“ ist kein Befehl von VitreOS"))
    };
    if lsys::setgid(u.gid).is_err() || lsys::setuid(u.uid).is_err() {
        die("Rechte lassen sich nicht abgeben");
    }
    c.args(&rest[1..]).env("PATH", "/bin").env("SHELL", "/bin/lsh").env_remove("LD_LIBRARY_PATH").env_remove("LD_PRELOAD");
    c.current_dir(here.filter(|d| d.is_dir()).unwrap_or_else(|| u.home.clone().into()));
    let e = c.exec();
    die(&format!("{name}: {e}"))
}

/// Danach ist `/` der Arch-Ordner. Alle Apps teilen sich einen Mount-Namespace: Was eine
/// einhängt (das Dokumenten-Portal von Flatpak, iCloud), sehen auch die anderen. Der erste
/// Aufruf legt ihn an und hält ihn unter /run/lucent-box/mnt fest, alle weiteren treten bei.
fn enter(root: &str, apps: &str) {
    use std::os::fd::AsRawFd;
    let resolv = std::fs::read("/etc/resolv.conf").unwrap_or_default();
    let _ = std::fs::create_dir_all(SHARED);
    let _ = std::fs::set_permissions(SHARED, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let ns = format!("{SHARED}/mnt");
    // Zwei Apps gleichzeitig: die zweite wartet, bis die erste fertig ist
    let lock = std::fs::File::create(format!("{SHARED}/lock")).ok();
    if let Some(l) = &lock {
        let _ = l.lock();
    }
    let join = |f: &std::fs::File| lsys::setns(f.as_raw_fd(), lsys::CLONE_NEWNS).is_ok();
    if !std::fs::File::open(&ns).is_ok_and(|f| join(&f)) {
        let host = std::fs::File::open("/proc/self/ns/mnt");
        build(root, apps);
        let own = std::fs::File::open("/proc/self/ns/mnt");
        // Kurz zurück ins Grundsystem, um ihn dort festzuhalten
        if let (Ok(host), Ok(own)) = (host, own) {
            if join(&host) {
                if !std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default().contains(&format!(" {SHARED} ")) {
                    let _ = lsys::mount(SHARED, SHARED, "", lsys::MS_BIND, "");
                    let _ = lsys::mount("none", SHARED, "", lsys::MS_PRIVATE, "");
                }
                let _ = std::fs::File::create(&ns);
                if let Err(e) = lsys::mount(&format!("/proc/self/fd/{}", own.as_raw_fd()), &ns, "", lsys::MS_BIND, "") {
                    eprintln!("lucent-box: gemeinsame Umgebung geht nicht ({e}) – jede App bekommt ihre eigene");
                }
                if !join(&own) {
                    die("Rückkehr in den Container fehlgeschlagen");
                }
            }
        }
    }
    drop(lock);
    let _ = std::env::set_current_dir("/");
    link_resolv(&resolv);
    desktop_files();
    free_pacman();
}

/// Namensauflösung vom Grundsystem: ein Verweis auf die Datei von lucent-net. So stimmt sie auch
/// in Programmen, die schon liefen, bevor das WLAN verbunden war oder gewechselt hat.
fn link_resolv(resolv: &[u8]) {
    const LIVE: &str = "/run/lucent/resolv.conf";
    const ETC: &str = "/etc/resolv.conf";
    if !Path::new("/run/lucent/net").exists() && !Path::new(LIVE).exists() {
        // Ohne lucent-net (Testrechner): Kopie
        return put_file(ETC, resolv, 0o644);
    }
    if std::fs::read_link(ETC).is_ok_and(|t| t == Path::new(LIVE)) {
        return;
    }
    let tmp = "/etc/.resolv.conf.neu";
    let _ = std::fs::remove_file(tmp);
    if std::os::unix::fs::symlink(LIVE, tmp).and_then(|_| std::fs::rename(tmp, ETC)).is_err() {
        put_file(ETC, resolv, 0o644);
    }
}

/// Wurde pacman mittendrin beendet (PC ausgeschaltet, Terminal geschlossen), bleibt seine
/// Sperrdatei liegen und jede weitere Installation scheitert. Weg damit, aber nur, wenn
/// wirklich kein Programm mehr mit der Paketdatenbank arbeitet.
fn free_pacman() {
    const LOCK: &str = "/var/lib/pacman/db.lck";
    let Ok(meta) = std::fs::symlink_metadata(LOCK) else { return };
    // Ganz frisch: da fängt gerade jemand an (Zeit in der Zukunft: Uhr wurde gestellt, also alt)
    if meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < 10) {
        return;
    }
    let Ok(procs) = std::fs::read_dir("/proc") else { return };
    let busy = procs.flatten().filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())).any(|e| {
        let is = |f: &str, t: &str| std::fs::read(e.path().join(f)).is_ok_and(|d| String::from_utf8_lossy(&d).contains(t));
        is("comm", "pacman") || is("maps", "libalpm.so")
    });
    if !busy && std::fs::remove_file(LOCK).is_ok() {
        eprintln!("lucent-box: alte Sperre von pacman entfernt");
    }
}

/// Datei im Container anlegen, falls ihr Inhalt abweicht
fn put_file(path: &str, data: &[u8], mode: u32) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) && std::fs::read(path).is_ok_and(|d| d == data) {
        return;
    }
    if let Some(d) = Path::new(path).parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::remove_file(path);
    if std::fs::write(path, data).is_ok() {
        let _ = std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode));
    }
}

/// Auch wer im Terminal direkt `pacman` oder `yay` ruft, bekommt neue Apps sofort ins Startmenü
/// und ihre Symbole ins gewählte Symbolpaket
const PACMAN_HOOK: &str = "# Von lucent-box
[Trigger]
Operation = Install
Operation = Upgrade
Operation = Remove
Type = Path
Target = usr/share/applications/*.desktop
Target = usr/share/icons/hicolor/*/apps/*
Target = usr/share/pixmaps/*

[Action]
Description = Startmenü und Symbole von VitreOS auffrischen...
When = PostTransaction
Exec = /usr/local/bin/lucent-box apps
";

const FIREFOX_ASK: &str = r#"{"policies":{"PromptForDownloadLocation":true}}"#;

/// Dateifenster und „Ordner öffnen“ der Apps zum Dateimanager von LucentOS leiten
/// (`lucent-files --dienst` nimmt sie am Sitzungsbus entgegen)
fn desktop_files() {
    put_file("/usr/share/xdg-desktop-portal/portals/lucent.portal", b"[portal]\nDBusName=org.freedesktop.impl.portal.desktop.lucent\nInterfaces=org.freedesktop.impl.portal.FileChooser;\nUseIn=LucentOS\n", 0o644);
    put_file("/etc/xdg/xdg-desktop-portal/lucentos-portals.conf", b"[preferred]\ndefault=*\norg.freedesktop.impl.portal.FileChooser=lucent\norg.freedesktop.impl.portal.ScreenCast=wlr\norg.freedesktop.impl.portal.Screenshot=none\n", 0o644);
    // Bildschirmübertragung: xdg-desktop-portal-wlr reicht das Bild weiter, gefragt wird in der Shell
    put_file("/etc/xdg/xdg-desktop-portal-wlr/LucentOS", b"[screencast]\nmax_fps=60\nchooser_type=none\n", 0o644);
    put_file("/usr/local/bin/xdg-open", XDG_OPEN.as_bytes(), 0o755);
    put_file("/etc/pacman.d/hooks/zz-vitreos-apps.hook", PACMAN_HOOK.as_bytes(), 0o644);
    put_file("/etc/vitreos.bashrc", BASHRC.as_bytes(), 0o644);
    for n in HOST_PROGRAMS.iter().chain(&HOST_COMMANDS) {
        put_file(&format!("/usr/local/bin/{n}"), format!("#!/bin/sh\n# Von lucent-box: Befehl von VitreOS\nexec /usr/local/bin/lucent-box aussen {n} \"$@\"\n").as_bytes(), 0o755);
    }
    // Firefox fragt beim Herunterladen, wohin (eigene Vorgaben bleiben unangetastet)
    if !Path::new("/etc/firefox/policies/policies.json").exists() {
        put_file("/etc/firefox/policies/policies.json", FIREFOX_ASK.as_bytes(), 0o644);
    }
}

const XDG_OPEN: &str = r#"#!/bin/bash
# Von lucent-box: Ordner öffnet der Dateimanager von LucentOS, alles andere das normale xdg-open
p="${1#file://}"
if [ -d "$p" ]; then
  unset LD_LIBRARY_PATH LD_PRELOAD
  case "$1" in
    file://*) u="${1//,/%2C}" ;;
    *) u="file://$(realpath "$p" | sed 's/%/%25/g; s/,/%2C/g')" ;;
  esac
  exec /usr/bin/dbus-send --session --print-reply=literal --dest=org.freedesktop.FileManager1 /org/freedesktop/FileManager1 org.freedesktop.FileManager1.ShowFolders "array:string:$u" string:
fi
[ -x /usr/bin/xdg-open ] && exec /usr/bin/xdg-open "$@"
echo "xdg-open: dafür ist kein Programm installiert (Paket xdg-utils)" >&2
exit 3
"#;

/// Neuer Mount-Namespace mit dem Arch-Ordner als Wurzel
fn build(root: &str, apps: &str) {
    let m = |src: &str, dst: &str, fs: &str, flags: usize, data: &str| {
        if let Err(e) = lsys::mount(src, dst, fs, flags, data) {
            die(&format!("Einhängen von {dst} fehlgeschlagen: {e}"));
        }
    };
    if let Err(e) = lsys::unshare(lsys::CLONE_NEWNS) {
        die(&format!("eigener Mount-Namespace geht nicht: {e}"));
    }
    m("none", "/", "", lsys::MS_REC | lsys::MS_SLAVE, "");
    // Eigener Einhängepunkt ohne nosuid (die Datenpartition hat es, sudo braucht es nicht)
    m(root, root, "", lsys::MS_BIND | lsys::MS_REC, "");
    m("none", root, "", lsys::MS_REMOUNT | lsys::MS_BIND | lsys::MS_NOATIME, "");
    for d in ["dev", "sys", "run", "home", "tmp"] {
        let dst = format!("{root}/{d}");
        let _ = std::fs::create_dir_all(&dst);
        m(&format!("/{d}"), &dst, "", lsys::MS_BIND | lsys::MS_REC, "");
    }
    let _ = std::fs::create_dir_all(apps);
    let ia = format!("{root}{INSIDE_APPS}");
    let _ = std::fs::create_dir_all(&ia);
    m(apps, &ia, "", lsys::MS_BIND, "");
    // lucent-box selbst auch im Container (siehe back_to_host), dazu das Hilfsprogramm der
    // Oberfläche für GPU-Puffer: Es braucht die Grafiktreiber von hier.
    let _ = std::fs::create_dir_all(format!("{root}/usr/local/bin"));
    let own = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    for (src, name) in [(own.as_str(), "lucent-box"), ("/bin/lucent-gpu", "lucent-gpu"), ("/bin/lucent-browser", "lucent-browser")] {
        if !Path::new(src).exists() {
            continue;
        }
        let dst = format!("{root}/usr/local/bin/{name}");
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&dst);
        if let Err(e) = lsys::mount(src, &dst, "", lsys::MS_BIND, "") {
            eprintln!("lucent-box: {name} im Container nicht verfügbar ({e})");
        }
    }
    m("proc", &format!("{root}/proc"), "proc", lsys::MS_NOSUID | lsys::MS_NODEV | lsys::MS_NOEXEC, "");
    // pivot_root statt chroot: aus einem chroot heraus verbietet Linux neue User-Namespaces,
    // die Steam (bwrap, Chromium-Sandbox) und Browser-Sandboxes brauchen.
    if let Err(e) = std::env::set_current_dir(root) {
        die(&format!("{root}: {e}"));
    }
    if let Err(e) = lsys::pivot_root(".", ".") {
        die(&format!("pivot_root nach {root} geht nicht: {e}"));
    }
    // Das alte Wurzelverzeichnis liegt jetzt darüber – aushängen
    if let Err(e) = lsys::umount(".", lsys::MNT_DETACH) {
        die(&format!("altes Wurzelverzeichnis lässt sich nicht lösen: {e}"));
    }
    let _ = std::env::set_current_dir("/");
}

/// Passwort des Grundsystems in den Container übernehmen (für sudo)
/// Passwort-Hash des Grundsystems (None = kein Passwort gesetzt)
fn host_hash() -> Option<String> {
    let hash = SHADOW.iter().find_map(|p| {
        let t = std::fs::read_to_string(p).ok()?;
        t.lines().find_map(|l| l.strip_prefix("lucent:").map(|h| h.trim().to_string()))
    });
    hash.filter(|h| h.starts_with('$'))
}

/// Für Änderungen ohne Terminal (Einstellungen): Passwort als erste Zeile auf stdin,
/// geprüft von lucent-init (gleiche Sperre nach Fehlversuchen wie der Sperrbildschirm).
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

/// Paketnamen sind harmlos zu übergeben (keine Optionen einschleusen)
fn check_pkgs(p: &[String]) {
    if p.is_empty() {
        die("welches Paket?");
    }
    for n in p {
        if n.starts_with('-') || !n.chars().all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c)) {
            die(&format!("ungültiger Paketname: {n}"));
        }
    }
}

/// `pacman -Ss` als Benutzer, Ausgabe als Zeilen: Name, Version, installiert (0/1), Beschreibung
fn search(u: &User, terms: &[String]) {
    for t in terms {
        if t.starts_with('-') {
            die("ungültiger Suchbegriff");
        }
    }
    let mut c = Command::new("pacman");
    c.args(["-Ss", "--color", "never"]).args(terms);
    as_user(&mut c, u);
    let out = c.output().unwrap_or_else(|e| die(&format!("pacman: {e}")));
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        if l.starts_with(' ') {
            continue;
        }
        let mut parts = l.split_whitespace();
        let (Some(repo_name), Some(ver)) = (parts.next(), parts.next()) else { continue };
        let name = repo_name.split_once('/').map(|x| x.1).unwrap_or(repo_name);
        let inst = l.contains("[installiert") || l.contains("[installed");
        let desc = match lines.peek() {
            Some(d) if d.starts_with(' ') => d.trim(),
            _ => "",
        };
        println!("{name}\t{ver}\t{}\t{desc}", inst as u8);
    }
}

/// Treffer aus dem AUR im selben Format (Version mit vorangestelltem „aur/“), beliebte zuerst
fn search_aur(terms: &[String]) {
    use lucent_ui::json::Json;
    let term = terms.join(" ");
    if term.chars().count() < 2 {
        return;
    }
    let esc: String = term.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let mut c = Command::new("curl");
    c.args(["-sfL", "--max-time", "12", &format!("https://aur.archlinux.org/rpc/v5/search/{esc}?by=name-desc")]).env_clear().env("PATH", "/usr/bin").uid(65534).gid(65534);
    let Ok(o) = c.output() else { return };
    let Ok(j) = Json::parse(&String::from_utf8_lossy(&o.stdout)) else { return };
    let have: std::collections::HashSet<String> = Command::new("pacman").arg("-Qq").output().map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect()).unwrap_or_default();
    let mut hits: Vec<(bool, i64, &Json)> = j
        .get("results")
        .map(|r| r.arr())
        .unwrap_or(&[])
        .iter()
        .map(|p| {
            let votes = match p.get("NumVotes") {
                Some(Json::Num(n)) => *n as i64,
                _ => 0,
            };
            (p.str("Name") == Some(term.as_str()), votes, p)
        })
        .collect();
    hits.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    for (_, _, p) in hits.into_iter().take(30) {
        let Some(name) = p.str("Name") else { continue };
        let desc = p.str("Description").unwrap_or("").replace(['\t', '\n'], " ");
        println!("{name}\taur/{}\t{}\t{desc}", p.str("Version").unwrap_or(""), have.contains(name) as u8);
    }
}

/// Programme, die zum Betrieb des Desktops gehören: SVG-Symbole, Befehle vervollständigen,
/// die üblichen Werkzeuge einer Arch-Installation
const TOOLS: [&str; 15] = ["ffmpeg", "librsvg", "bash-completion", "man-db", "man-pages", "nano", "vim", "less", "which", "wget", "openssh", "unzip", "rsync", "htop", "fastfetch"];

/// Die Kommandozeile im Terminal: bash wie in Arch, mit dem Prompt von VitreOS
const BASHRC: &str = r#"# Von lucent-box (eigene Einstellungen gehören in ~/.bashrc, die zuletzt gelesen wird)
. /etc/profile
PS1='\[\e[1m\]VitreOS\[\e[0m\] \[\e[36m\]\w\[\e[0m\] \[\e[$(($?==0?34:31))m\]❯\[\e[0m\] '
HISTSIZE=10000; HISTFILESIZE=20000; HISTCONTROL=ignoreboth
shopt -s histappend checkwinsize
alias ls='ls --color=auto' ll='ls -lh --color=auto' grep='grep --color=auto' ip='ip -color=auto'
[ -r /usr/share/bash-completion/bash_completion ] && . /usr/share/bash-completion/bash_completion
[ -r ~/.bashrc ] && . ~/.bashrc
true
"#;

/// Java 25 für Minecraft: Prism findet es von selbst unter /usr/lib/jvm
fn java_for_prism() {
    if Path::new("/usr/bin/prismlauncher").exists() && !Path::new("/usr/lib/jvm/java-25-openjdk").exists() {
        say("Java 25 für Prism Launcher");
        root_cmd(&["pacman", "-S", "--noconfirm", "--needed", "--noprogressbar", "jre25-openjdk"]);
    }
}

const PRISM: &str = "org.prismlauncher.PrismLauncher";
/// Flathub-Fassung: Sie sieht nur ihren eigenen Ordner. Dorthin kommt ein eigenständiges Java 25
/// (Eclipse Temurin, Prüfsumme vom Anbieter) und Prism erfährt den Ort über eine Variable.
const PRISM_JAVA: &str = r#"
set -e; d="$HOME/.var/app/org.prismlauncher.PrismLauncher/data/java-25"
[ -x "$d/bin/java" ] && exit 0
t="$(mktemp -d)"; trap 'rm -rf "$t"' EXIT
curl -sfL --retry 3 "https://api.adoptium.net/v3/assets/latest/25/hotspot?architecture=x64&image_type=jre&os=linux&vendor=eclipse" -o "$t/j"
u="$(grep -o '"link": *"[^"]*\.tar\.gz"' "$t/j" | head -1 | cut -d'"' -f4)"; s="$(grep -o '"checksum": *"[0-9a-f]\{64\}"' "$t/j" | head -1 | cut -d'"' -f4)"
[ -n "$u" ] && [ -n "$s" ]
curl -sfL --retry 3 "$u" -o "$t/java.tar.gz"; echo "$s  $t/java.tar.gz" | sha256sum -c --quiet
mkdir -p "$d.neu"; tar -xzf "$t/java.tar.gz" -C "$d.neu" --strip-components=1; mv -T "$d.neu" "$d"
"#;

fn java_for_flatpak_prism(u: &User) -> bool {
    let mut c = Command::new("bash");
    c.args(["-c", PRISM_JAVA]);
    as_user(&mut c, u);
    run(&mut c).success()
}

/// Zuordnung .desktop-Datei → Paket aus der lokalen pacman-Datenbank
fn desktop_owners(root: &str) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    let db = Path::new(root).join("var/lib/pacman/local");
    let Ok(rd) = std::fs::read_dir(db) else { return m };
    for e in rd.flatten() {
        let Ok(files) = std::fs::read_to_string(e.path().join("files")) else { continue };
        let desc = std::fs::read_to_string(e.path().join("desc")).unwrap_or_default();
        let name = desc.split("%NAME%\n").nth(1).and_then(|x| x.lines().next()).unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        for f in files.lines().filter(|f| f.starts_with("usr/share/applications/") && f.ends_with(".desktop")) {
            if let Some(stem) = Path::new(f).file_stem() {
                m.insert(stem.to_string_lossy().into_owned(), name.clone());
            }
        }
    }
    m
}

/// yay ohne Rückfragen. Der Benutzer hat sich schon ausgewiesen (authorize): Für die Dauer des
/// Baus darf er im Container pacman ohne Passwort aufrufen, denn hier gibt es kein Terminal.
fn yay_quiet(u: &User, args: &[String]) -> ExitStatus {
    let rule = "/etc/sudoers.d/lucent-box-aur";
    put_file(rule, format!("{} ALL=(root) NOPASSWD: /usr/bin/pacman\n", u.name).as_bytes(), 0o440);
    let mut c = Command::new("yay");
    c.args(["--noconfirm", "--answerdiff=None", "--answerclean=None", "--answeredit=None", "--removemake", "--color", "never"]).args(args);
    c.stdin(std::process::Stdio::null());
    as_user(&mut c, u);
    let st = run(&mut c);
    let _ = std::fs::remove_file(rule);
    st
}

fn install_aur(u: &User, pkgs: &[String]) -> i32 {
    say(&format!("Aus dem AUR: {}", pkgs.join(" ")));
    let mut args = vec!["-S".to_string(), "--needed".into(), "--".into()];
    args.extend(pkgs.iter().cloned());
    yay_quiet(u, &args).code().unwrap_or(1)
}

fn aur_update(u: &User) -> ExitStatus {
    yay_quiet(u, &["-Sua".to_string()])
}

fn sync_password(u: &User) {
    // Übrig geblieben, weil ein Bau abgebrochen wurde? Dann gilt die Ausnahme nicht weiter
    if !proc_running("yay") {
        let _ = std::fs::remove_file("/etc/sudoers.d/lucent-box-aur");
    }
    let hash = host_hash();
    if let Ok(t) = std::fs::read_to_string("/etc/shadow") {
        let line = format!("{}:{}:20000:0:99999:7:::", u.name, hash.as_deref().unwrap_or("!"));
        let mut out: Vec<String> = t.lines().filter(|l| !l.starts_with(&format!("{}:", u.name))).map(String::from).collect();
        out.push(line);
        let _ = std::fs::write("/etc/shadow", out.join("\n") + "\n");
    }
    let rule = if hash.is_some() { "ALL" } else { "NOPASSWD: ALL" };
    let _ = std::fs::create_dir_all("/etc/sudoers.d");
    let _ = std::fs::write("/etc/sudoers.d/lucent-box", format!("Defaults lecture=never\n{} ALL=(ALL:ALL) {rule}\n", u.name));
    let _ = std::fs::set_permissions("/etc/sudoers.d/lucent-box", std::os::unix::fs::PermissionsExt::from_mode(0o440));
}

/// Umgebung für Programme im Container – bewusst neu aufgebaut (setuid!)
fn env(cmd: &mut Command, u: &User) {
    cmd.env_clear();
    cmd.env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin");
    cmd.env("HOME", &u.home).env("USER", &u.name).env("LOGNAME", &u.name).env("SHELL", "/bin/bash");
    cmd.env("LANG", "de_DE.UTF-8");
    let runtime = format!("/run/user/{}", u.uid);
    let pass = ["WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "TERM", "COLORTERM"];
    for k in pass {
        if let Ok(v) = std::env::var(k) {
            cmd.env(k, v);
        }
    }
    // X11 (rootless Xwayland der Shell) und die Startverbindung für Xwayland selbst:
    // nur in der erwarteten Form durchlassen (setuid)
    if let Ok(v) = std::env::var("DISPLAY") {
        if v.strip_prefix(':').is_some_and(|n| !n.is_empty() && n.len() < 4 && n.chars().all(|c| c.is_ascii_digit())) {
            cmd.env("DISPLAY", v);
        }
    }
    if let Ok(v) = std::env::var("WAYLAND_SOCKET") {
        if !v.is_empty() && v.len() < 5 && v.chars().all(|c| c.is_ascii_digit()) {
            cmd.env("WAYLAND_SOCKET", v);
        }
    }
    if std::env::var("XDG_RUNTIME_DIR").is_err() && Path::new(&runtime).exists() {
        cmd.env("XDG_RUNTIME_DIR", runtime);
    }
    if std::env::var("WAYLAND_DISPLAY").is_err() {
        cmd.env("WAYLAND_DISPLAY", "wayland-0");
    }
    // Alle gängigen Werkzeugsätze auf Wayland schicken
    cmd.env("XDG_SESSION_TYPE", "wayland").env("MOZ_ENABLE_WAYLAND", "1").env("GDK_BACKEND", "wayland,x11");
    // SDL wählt selbst: ein fest vorgegebenes „wayland“ lässt viele Spiele nicht starten
    cmd.env("QT_QPA_PLATFORM", "wayland;xcb").env("ELECTRON_OZONE_PLATFORM_HINT", "wayland");
    // Nimmt die Oberfläche keine GPU-Puffer an, rechnet Vulkan auf der Grafikkarte und
    // übergibt fertige Bilder im Arbeitsspeicher. Ohne das öffnen Spiele dann kein Fenster,
    // und umgekehrt auch nicht: Mit GPU-Puffern darf „sw“ nicht gesetzt sein.
    if cmd.get_program() != "lucent-gpu" && !gpu_buffers(&runtime_dir(u)) {
        cmd.env("MESA_VK_WSI_DEBUG", "sw");
    }
    cmd.env("XDG_CURRENT_DESKTOP", "LucentOS");
    // Eigenes Design gewählt (design.sh legt die Marke an): Qt-Apps übernehmen Thema und Symbole von GTK
    if Path::new(&u.home).join(".config/lucent/qt-gtk").exists() {
        cmd.env("QT_QPA_PLATFORMTHEME", "gtk3");
    }
    // GTK-Programme (Firefox) nehmen das Dateifenster von LucentOS statt ihres eigenen
    if Path::new("/usr/lib/xdg-desktop-portal").exists() {
        cmd.env("GTK_USE_PORTAL", "1");
    }
    cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}/bus", runtime_dir(u)));
}

/// Nimmt die Oberfläche GPU-Puffer an? Sie schreibt es in eine Marke (gpu_marker in
/// shell/src/wl.rs). Direkt nach dem Einschalten kurz warten, bis das feststeht.
fn gpu_buffers(runtime: &str) -> bool {
    let f = Path::new(runtime).join("lucent-gpu");
    for _ in 0..440 {
        match std::fs::read_to_string(&f).as_deref() {
            Ok("start") => std::thread::sleep(std::time::Duration::from_millis(50)),
            Ok("an") => return true,
            _ => return false,
        }
    }
    false
}

/// Als Benutzer ausführen
fn as_user(cmd: &mut Command, u: &User) {
    env(cmd, u);
    let (uid, gid) = (u.uid, u.gid);
    unsafe {
        cmd.pre_exec(move || {
            let mut groups = vec![gid];
            groups.extend(DEV_GROUPS);
            lsys::setgroups(&groups).map_err(|e| std::io::Error::other(e.to_string()))?;
            lsys::setgid(gid).map_err(|e| std::io::Error::other(e.to_string()))?;
            lsys::setuid(uid).map_err(|e| std::io::Error::other(e.to_string()))?;
            Ok(())
        });
    }
    cmd.current_dir(if Path::new(&u.home).is_dir() { u.home.as_str() } else { "/" });
}

fn runtime_dir(u: &User) -> String {
    std::env::var("XDG_RUNTIME_DIR").unwrap_or(format!("/run/user/{}", u.uid))
}

/// Hintergrunddienst als Benutzer starten (eigene Sitzung, keine Ein-/Ausgabe)
fn daemon(u: &User, prog: &str, args: &[&str]) {
    if !Path::new(prog).exists() {
        return;
    }
    let mut c = Command::new(prog);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    as_user(&mut c, u);
    // Ton über Bluetooth: nur die Tondienste kennen den Bus von BlueZ
    if prog.contains("pipewire") || prog.contains("wireplumber") {
        c.env("DBUS_SYSTEM_BUS_ADDRESS", BT_BUS);
    }
    unsafe {
        c.pre_exec(|| {
            let _ = lsys::setsid();
            Ok(())
        });
    }
    let _ = c.spawn();
}

/// Hell/dunkel, GTK-Thema und Symbole für fremde Apps; Laden und Auflisten der Designs.
/// Läuft als Benutzer im Container (siehe Kopf von design.sh).
const DESIGN: &str = include_str!("design.sh");

/// Store-Katalog der Symbolthemen und Designs (auch von lucent-settings gelesen)
const DESIGNS: &str = include_str!("designs.txt");

use lucent_ui::pack;

struct Design {
    art: String,
    id: String,
    url: String,
    dirs: String,
    extra: Vec<(String, String)>,
}

impl Design {
    fn get(&self, k: &str) -> &str {
        self.extra.iter().find(|(a, _)| a == k).map(|(_, b)| b.as_str()).unwrap_or("")
    }
    /// Art für design.sh: Symbole oder GTK-Thema
    fn kind(&self) -> &'static str {
        if self.art == "symbole" { "symbole" } else { "gtk" }
    }
}

fn designs() -> Vec<Design> {
    DESIGNS
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f.len() >= 9).then(|| Design {
                art: f[0].into(),
                id: f[1].into(),
                url: f[4].into(),
                dirs: f[5].into(),
                extra: f[8].split(';').filter_map(|kv| kv.split_once('=')).map(|(a, b)| (a.into(), b.into())).collect(),
            })
        })
        .collect()
}

/// Einfacher Ordnername eines Themas (wie ok_name in design.sh)
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 120 && !s.starts_with('.') && !s.starts_with('-') && !s.contains(['/', '\\']) && !s.chars().any(char::is_whitespace)
}

/// design.sh als Benutzer ausführen
fn design_script(u: &User, args: &[&str]) -> i32 {
    let mut c = Command::new("sh");
    c.args(["-c", DESIGN, "design"]).args(args);
    as_user(&mut c, u);
    run(&mut c).code().unwrap_or(1)
}

/// `lucent-box design liste | vorschau ORDNER | installieren ID | entfernen ID`, für eigene
/// Pakete des Benutzers `importieren PFAD` und `weglegen ART ORDNER`
fn design_command(root: &str, apps: &str, u: &User, rest: &[String]) -> i32 {
    let sub = rest.first().map(String::as_str).unwrap_or("");
    let arg = rest.get(1).map(String::as_str).unwrap_or("");
    if !ready(root) {
        die("Designs brauchen den Arch-Container (Einstellungen → Apps → Einrichten)");
    }
    let all = designs();
    let find = |id: &str| all.iter().find(|d| d.id == id).unwrap_or_else(|| die(&format!("unbekanntes Design: {id}")));
    match sub {
        "liste" => {}
        "vorschau" if plain_name(arg) => {}
        "importieren" if arg.starts_with('/') => {}
        "weglegen" if matches!(arg, "symbole" | "gtk") && rest.get(2).is_some_and(|d| plain_name(d)) => {}
        "installieren" | "entfernen" => {
            find(arg);
        }
        _ => die("design: liste | vorschau ORDNER | installieren ID | entfernen ID | importieren PFAD | weglegen ART ORDNER"),
    }
    enter(root, apps);
    match sub {
        "liste" => design_script(u, &["liste"]),
        "vorschau" => design_script(u, &["vorschau", arg]),
        "importieren" => design_script(u, &["importieren", arg]),
        "weglegen" => design_script(u, &["weglegen", arg, &rest[2]]),
        "entfernen" => {
            let d = find(arg);
            design_script(u, &["weg", d.kind(), &d.dirs])
        }
        _ => {
            let d = find(arg);
            // Zuerst, was das Design braucht (schon vorhanden: überspringen), dann es selbst
            for dep in d.get("braucht").split(',').filter(|x| !x.is_empty()) {
                let dep = find(dep);
                if dep.url.is_empty() || design_script(u, &["hat", dep.kind(), &dep.dirs]) == 0 {
                    continue;
                }
                let code = design_script(u, &["laden", dep.kind(), &dep.url, &dep.dirs]);
                if code != 0 {
                    return code;
                }
            }
            if d.url.is_empty() {
                println!("Fertig");
                return 0;
            }
            design_script(u, &["laden", d.kind(), &d.url, &d.dirs])
        }
    }
}

/// Gewähltes Symbolthema auch für Startmenü und Dock: Ordner des Themas samt geerbter.
/// Steht in `.symbole` im App-Ordner (Name, Heimordner), gesetzt von `lucent-box theme`.
struct IconTheme {
    name: String,
    /// Ordner des Themas und der geerbten, je mit Unterordnern (die besten zuerst)
    dirs: Vec<(std::path::PathBuf, Vec<ThemeDir>)>,
    home: String,
    owner: u32,
}

struct ThemeDir {
    path: String,
    size: i32,
    scalable: bool,
    apps: bool,
    symbolic: bool,
}

impl IconTheme {
    fn load(out: &str) -> Option<IconTheme> {
        use std::os::unix::fs::MetadataExt;
        let t = std::fs::read_to_string(Path::new(out).join(".symbole")).ok()?;
        let (name, home) = t.split_once('\n')?;
        let home = home.trim();
        if !plain_name(name) || !home.starts_with("/home/") || home.contains("..") {
            return None;
        }
        // Das eigene einfarbige Paket rechnet die Shell selbst: Sie braucht die echten Symbole
        if name == pack::MONO || name == pack::MONO_DARK {
            return None;
        }
        let owner = std::fs::metadata(home).ok()?.uid();
        let mut me = IconTheme { name: name.into(), dirs: Vec::new(), home: home.into(), owner };
        let mut queue = vec![name.to_string()];
        while let Some(n) = queue.pop() {
            if n == "hicolor" || me.dirs.len() >= 4 {
                continue;
            }
            let Some(d) = [format!("{home}/.local/share/icons/{n}"), format!("{home}/.icons/{n}"), format!("/usr/share/icons/{n}")].into_iter().map(std::path::PathBuf::from).find(|d| d.join("index.theme").is_file()) else { continue };
            // Erbt ein Thema im Kreis: nur einmal
            if me.dirs.iter().any(|x| x.0 == d) {
                continue;
            }
            let text = std::fs::read_to_string(d.join("index.theme")).unwrap_or_default();
            if let Some(i) = text.lines().find_map(|l| l.strip_prefix("Inherits=")) {
                queue.extend(i.split(',').rev().map(|x| x.trim().to_string()).filter(|x| plain_name(x)));
            }
            me.dirs.push((d, Self::sections(&text)));
        }
        (!me.dirs.is_empty()).then_some(me)
    }

    /// Unterordner laut index.theme, die besten zuerst (Vektor, dann groß)
    fn sections(text: &str) -> Vec<ThemeDir> {
        let mut v: Vec<ThemeDir> = Vec::new();
        let mut on = false;
        for l in text.lines() {
            let l = l.trim();
            if let Some(n) = l.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                on = n != "Icon Theme" && !n.contains("..") && !n.starts_with('/');
                if on {
                    v.push(ThemeDir { path: n.to_string(), size: 0, scalable: false, apps: n.contains("apps"), symbolic: n.contains("symbolic") });
                }
            } else if let (true, Some(c), Some((k, val))) = (on, v.last_mut(), l.split_once('=')) {
                match k.trim() {
                    "Size" => c.size = val.trim().parse().unwrap_or(0),
                    "Type" => c.scalable = val.trim() == "Scalable",
                    "Context" => c.apps |= val.trim() == "Applications",
                    _ => {}
                }
            }
        }
        // 48 bis 256 Pixel sind gut, kleinere nur zur Not
        v.sort_by_key(|d| match if d.scalable { 1000 } else { d.size } {
            s if s >= 48 => -s.min(256) - 1000,
            s => -s,
        });
        v
    }

    /// Erster Treffer: zuerst alle Namen im Thema selbst, dann in den geerbten. Im Heimordner
    /// nur, was wirklich dem Benutzer gehört und in einem Themenordner liegt.
    fn find(&self, names: &[&str], want: impl Fn(&ThemeDir) -> bool) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        for (d, subs) in &self.dirs {
            for name in names.iter().filter(|n| !n.is_empty() && !n.contains('/')) {
                for sub in subs.iter().filter(|s| want(s)) {
                    for ext in ["svg", "png"] {
                        let p = d.join(&sub.path).join(format!("{name}.{ext}"));
                        let Ok(real) = std::fs::canonicalize(&p) else { continue };
                        let r = real.to_string_lossy().into_owned();
                        let mine = [format!("{}/.local/share/icons/", self.home), format!("{}/.icons/", self.home)].iter().any(|b| r.starts_with(b.as_str()));
                        let ok = r.starts_with("/usr/share/icons/") || mine && std::fs::metadata(&real).is_ok_and(|m| m.uid() == self.owner && m.is_file());
                        if ok && r.ends_with(&format!(".{ext}")) {
                            return Some(r);
                        }
                    }
                }
            }
        }
        None
    }

    fn app(&self, names: &[&str]) -> Option<String> {
        self.find(names, |d| d.apps && !d.symbolic)
    }
}

/// Namen, unter denen ein Symbolthema die App führen könnte: das Symbol selbst, der Eintrag,
/// die Fensterklasse und der sprechende Teil von „com.spotify.Client“-Namen
fn icon_names(icon: &str, id: &str, class: &str, exec: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        let s = s.trim();
        if s.len() > 1 && !s.contains(['/', ' ']) && !v.iter().any(|x| x == s) {
            v.push(s.to_string());
        }
    };
    let vague = |s: &str| matches!(s, "icon" | "logo" | "app" | "client" | "desktop" | "main" | "launcher" | "application");
    // Symbol als Pfad: „/opt/app/icon.png“ sagt nichts, „…/obsidian.png“ schon
    let base = Path::new(icon).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let base = base.strip_suffix(".png").or_else(|| base.strip_suffix(".svg")).unwrap_or(&base);
    for n in [base, id, class] {
        if !vague(&n.to_lowercase()) {
            add(n);
            add(&n.to_lowercase());
        }
    }
    for n in [base, id].into_iter().filter(|n| n.matches('.').count() >= 2) {
        let parts: Vec<&str> = n.split('.').collect();
        let (last, prev) = (parts[parts.len() - 1].to_lowercase(), parts[parts.len() - 2].to_lowercase());
        if vague(&last) {
            add(&prev);
            add(&format!("{prev}-{last}"));
        } else {
            add(&last);
            add(&last.replace('_', "-"));
        }
        add(&prev.replace('_', "-"));
    }
    let prog = exec.split_whitespace().next().and_then(|p| p.rsplit('/').next()).unwrap_or("");
    if !matches!(prog, "sh" | "bash" | "env" | "python" | "python3" | "java" | "flatpak" | "electron") {
        add(prog);
    }
    v
}

/// Bilder des gewählten Themas für die eigenen Programme (Leiste, Dateien, Einstellungen …)
/// nach `ICONS/paket` legen; gelesen von `ui/src/pack.rs`. Der Stempel kommt ganz zum Schluss.
fn export_pack(t: Option<&IconTheme>) {
    use std::os::unix::fs::MetadataExt;
    let dir = format!("{ICONS}/paket");
    let stamp = format!("{dir}/{}", pack::STAMP);
    let Some(t) = t else {
        let _ = std::fs::remove_file(&stamp);
        return;
    };
    // Unverändertes Thema nicht noch einmal rechnen
    let age = t.dirs.iter().map(|d| std::fs::metadata(d.0.join("index.theme")).map(|m| m.mtime()).unwrap_or(0)).max().unwrap_or(0);
    let mark = format!("{}\n{age} {}\n", t.name, pack::REV);
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == mark) {
        return;
    }
    let _ = std::fs::remove_file(&stamp);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut jobs: Vec<(&str, Option<String>)> = Vec::new();
    jobs.extend(pack::GLYPHS.iter().map(|(_, k, n)| (*k, t.find(n, |d| !d.apps))));
    jobs.extend(pack::COLOR.iter().map(|(_, k, _, n)| (*k, t.find(n, |d| !d.symbolic && !d.apps))));
    jobs.extend(pack::APPS.iter().map(|(_, k, n)| (*k, t.app(n))));
    // Einige Dutzend kleine Bilder: auf vier Kerne verteilt
    std::thread::scope(|s| {
        for part in jobs.chunks(jobs.len().div_ceil(4).max(1)) {
            let dir = &dir;
            s.spawn(move || {
                for (key, f) in part {
                    let out = format!("{dir}/{key}.png");
                    let data = f.as_ref().and_then(|f| match f.ends_with(".svg") {
                        true => svg_png(f),
                        false => simple_png(Path::new(f)).then(|| std::fs::read(f).ok()).flatten(),
                    });
                    // Fehlt es diesem Thema, darf das Bild des vorigen nicht stehen bleiben
                    let _ = match data {
                        Some(d) => std::fs::write(out, d),
                        None => std::fs::remove_file(out),
                    };
                }
            });
        }
    });
    let _ = std::fs::write(&stamp, mark);
}

/// Das eigene Paket „VitreOS Mono“ als Symbolthema für GTK, Qt und Flatpak. Neu gebaut, wenn
/// Programme dazukommen oder gehen: Für jedes gibt es darin ein einfarbiges Symbol.
fn export_mono(base: &str, apps: &[(String, String)]) {
    use lucent_ui::Color;
    let mut list: Vec<&(String, String)> = apps.iter().filter(|a| plain_name(&a.0)).collect();
    list.sort();
    list.dedup_by(|a, b| a.0 == b.0);
    // Größe und Alter gehören dazu: Ein Update kann nur das Symbol austauschen
    let real = |p: &str| p.strip_prefix(ROOT).unwrap_or(p).to_string();
    let state = |p: &str| std::fs::metadata(real(p)).map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()))).unwrap_or_default();
    let mark = format!("{} {}\n{}", pack::REV, pack::MONO, list.iter().map(|a| format!("{}={} {:?}\n", a.0, a.1, state(&a.1))).collect::<String>());
    let stamp = format!("{base}/{}/.stand", pack::MONO);
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == mark) {
        return;
    }
    let images: Vec<(String, lucent_ui::Image)> = list
        .iter()
        .filter_map(|(n, p)| {
            let img = lucent_ui::png::decode(&std::fs::read(real(p)).ok()?)?;
            Some((n.clone(), lucent_ui::icons::shrink(img, 128)))
        })
        .collect();
    for (name, title, ink) in [(pack::MONO, "VitreOS Mono", Color::WHITE), (pack::MONO_DARK, "VitreOS Mono (dunkel)", Color::rgb(0x1C, 0x1C, 0x1E))] {
        for (f, data) in pack::theme_files(name, title, ink, &images) {
            let p = format!("{base}/{f}");
            if let Some(d) = Path::new(&p).parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, data);
        }
    }
    let _ = std::fs::write(stamp, mark);
}

/// Sitzungsdienste der Apps: D-Bus-Sitzungsbus und Sound (PipeWire), einmal je Sitzung.
/// Sie laufen im Container und leben, solange die Sitzung läuft.
fn session_services(u: &User) {
    let rt = runtime_dir(u);
    if !Path::new(&rt).is_dir() {
        return;
    }
    // Beim Einschalten kommen mehrere Aufrufe zugleich: Einer startet die Dienste, die anderen
    // warten. Zwei WirePlumber blockieren PipeWire, dann hängt jede App, die Ton will.
    let lock = std::fs::File::create(format!("{SHARED}/dienste")).ok();
    if let Some(l) = &lock {
        let _ = l.lock();
    }
    let bus = format!("{rt}/bus");
    // Liegengebliebenes Socket (Dienst abgestürzt): weg damit, sonst hängen Apps beim Start
    let alive = |p: &str| std::os::unix::net::UnixStream::connect(p).is_ok();
    if Path::new(&bus).exists() && !alive(&bus) {
        let _ = std::fs::remove_file(&bus);
    }
    if !Path::new(&bus).exists() {
        let addr = format!("--address=unix:path={bus}");
        daemon(u, "/usr/bin/dbus-daemon", &["--session", "--nofork", "--nopidfile", &addr]);
        for _ in 0..50 {
            if Path::new(&bus).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let pw = format!("{rt}/pipewire-0");
    if Path::new(&pw).exists() && !alive(&pw) {
        let _ = std::fs::remove_file(&pw);
        let _ = std::fs::remove_file(format!("{pw}.lock"));
    }
    if Path::new("/usr/bin/pipewire").exists() && !Path::new(&pw).exists() {
        for d in ["pipewire", "wireplumber", "pipewire-pulse"] {
            daemon(u, &format!("/usr/bin/{d}"), &[]);
        }
        // Erst weitergeben, wenn der nächste Aufruf sieht, dass PipeWire läuft
        for _ in 0..500 {
            if alive(&pw) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// 32-Bit-Pakete (multilib: Steam, Wine) gehören zu einer üblichen Arch-Installation
fn enable_multilib() {
    let conf = "/etc/pacman.conf";
    let Ok(c) = std::fs::read_to_string(conf) else { return };
    if c.lines().any(|l| l.trim() == "[multilib]") {
        return;
    }
    let c = c.replace("#[multilib]\n#Include = /etc/pacman.d/mirrorlist", "[multilib]\nInclude = /etc/pacman.d/mirrorlist");
    let c = if c.lines().any(|l| l.trim() == "[multilib]") { c } else { format!("{c}\n[multilib]\nInclude = /etc/pacman.d/mirrorlist\n") };
    if std::fs::write(conf, c).is_err() {
        die("pacman.conf lässt sich nicht ändern");
    }
}

fn run(cmd: &mut Command) -> ExitStatus {
    cmd.status().unwrap_or_else(|e| die(&format!("{:?} lässt sich nicht starten: {e}", cmd.get_program())))
}

fn root_cmd(args: &[&str]) -> bool {
    let mut c = Command::new(args[0]);
    c.args(&args[1..]).env_clear().env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin").env("LANG", "C.UTF-8");
    run(&mut c).success()
}

fn sha256_file(p: &str) -> String {
    use lucent_crypto::sha2::{Hash, Sha256};
    let mut f = std::fs::File::open(p).unwrap_or_else(|e| die(&format!("{p}: {e}")));
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    lucent_crypto::hex(&h.finish())
}

fn setup(root: &str, apps: &str, u: &User) {
    if ready(root) {
        die(&format!("schon eingerichtet ({root}). Apps installieren: lucent-box pacman -S NAME oder lucent-box yay -S NAME"));
    }
    let roots = lucent_crypto::x509::Roots::load(&std::env::var("LUCENT_ROOTS").ok().filter(|_| lsys::getuid() == 0).unwrap_or(lucent_fetch::ROOTS.into()));
    if roots.certs.is_empty() {
        die("keine Wurzelzertifikate gefunden – HTTPS geht nicht");
    }
    if !Path::new(root).join("usr/bin/pacman").exists() {
        say("Prüfsumme von archlinux.org holen");
        let (_, mut body) = lucent_fetch::get(SUMS, &roots).unwrap_or_else(|e| die(&e));
        let mut sums = String::new();
        body.read_to_string(&mut sums).unwrap_or_else(|e| die(&e.to_string()));
        let want = sums
            .lines()
            .find(|l| l.ends_with(" archlinux-bootstrap-x86_64.tar.zst"))
            .and_then(|l| l.split_whitespace().next())
            .unwrap_or_else(|| die("Prüfsumme für das Grundsystem nicht gefunden"))
            .to_string();
        say("Arch-Grundsystem herunterladen");
        let file = format!("{root}-bootstrap.tar.zst");
        if let Some(parent) = Path::new(&file).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut last = 0;
        lucent_fetch::download(&format!("{MIRROR}/{BOOTSTRAP}"), &file, &roots, |got, total| {
            if let Some(t) = total {
                let pct = got * 100 / t.max(1);
                if pct != last {
                    last = pct;
                    eprint!("\r    {pct} %  ({} von {} MB)", got >> 20, t >> 20);
                }
            }
        })
        .unwrap_or_else(|e| die(&e));
        eprintln!();
        let got = sha256_file(&file);
        if got != want {
            let _ = std::fs::remove_file(&file);
            die(&format!("Prüfsumme stimmt nicht (erwartet {want}, bekommen {got}) – Download verworfen"));
        }
        say("Entpacken");
        let f = std::io::BufReader::new(std::fs::File::open(&file).unwrap_or_else(|e| die(&e.to_string())));
        let st = lucent_pack::tar::extract(lucent_pack::zstd::Decoder::new(f), Path::new(root), 1, true, |_, _| {}).unwrap_or_else(|e| die(&format!("Entpacken: {e}")));
        eprintln!("    {} Dateien, {} MB", st.files, st.bytes >> 20);
        let _ = std::fs::remove_file(&file);
    }
    // Paketquellen, Sprache
    let _ = std::fs::write(format!("{root}/etc/pacman.d/mirrorlist"), format!("Server = {MIRROR}/$repo/os/$arch\n"));
    let conf = format!("{root}/etc/pacman.conf");
    if let Ok(c) = std::fs::read_to_string(&conf) {
        let c = c.replace("#Color", "Color").replace("#ParallelDownloads", "ParallelDownloads");
        let _ = std::fs::write(&conf, c);
    }
    let lg = format!("{root}/etc/locale.gen");
    let _ = std::fs::write(&lg, "de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n");
    let _ = std::fs::write(format!("{root}/etc/locale.conf"), "LANG=de_DE.UTF-8\n");

    enter(root, apps);
    say("Paketschlüssel einrichten");
    if !root_cmd(&["pacman-key", "--init"]) || !root_cmd(&["pacman-key", "--populate", "archlinux"]) {
        die("pacman-key fehlgeschlagen");
    }
    enable_multilib();
    say("Werkzeuge installieren (base-devel, git, sudo, PipeWire)");
    if !root_cmd(&["pacman", "-Syu", "--noconfirm", "--needed", "base-devel", "git", "sudo", "pipewire", "wireplumber", "pipewire-pulse", "pipewire-alsa"]) {
        die("pacman fehlgeschlagen");
    }
    root_cmd(&[&["pacman", "-S", "--noconfirm", "--needed"], &TOOLS[..]].concat());
    root_cmd(&["locale-gen"]);
    // Benutzer wie im Grundsystem
    let has_user = std::fs::read_to_string("/etc/passwd").unwrap_or_default().lines().any(|l| l.starts_with(&format!("{}:", u.name)));
    if !has_user {
        root_cmd(&["groupadd", "-g", &u.gid.to_string(), &u.name]);
        if !root_cmd(&["useradd", "-u", &u.uid.to_string(), "-g", &u.gid.to_string(), "-M", "-d", &u.home, "-s", "/bin/bash", &u.name]) {
            die("Benutzer anlegen fehlgeschlagen");
        }
    }
    sync_password(u);

    say("yay aus dem AUR bauen");
    let dir = "/tmp/lucent-box-yay";
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::create_dir_all(dir);
    let _ = std::os::unix::fs::chown(dir, Some(u.uid), Some(u.gid));
    let mut c = Command::new("git");
    c.args(["clone", "--depth", "1", "https://aur.archlinux.org/yay-bin.git", &format!("{dir}/yay-bin")]);
    as_user(&mut c, u);
    if !run(&mut c).success() {
        die("yay-bin ließ sich nicht aus dem AUR holen");
    }
    let mut c = Command::new("makepkg");
    c.args(["--noconfirm", "--nodeps"]).current_dir(format!("{dir}/yay-bin"));
    as_user(&mut c, u);
    c.current_dir(format!("{dir}/yay-bin"));
    if !run(&mut c).success() {
        die("yay ließ sich nicht bauen");
    }
    let pkg = std::fs::read_dir(format!("{dir}/yay-bin"))
        .ok()
        .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.to_string_lossy().contains(".pkg.tar") && !p.to_string_lossy().contains("-debug-")))
        .unwrap_or_else(|| die("yay-Paket nicht gefunden"));
    if !root_cmd(&["pacman", "-U", "--noconfirm", &pkg.to_string_lossy()]) {
        die("yay ließ sich nicht installieren");
    }
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::write(format!("/{DONE}"), "1\n");
    export_apps("/", INSIDE_APPS);
    say("Fertig. Apps installieren mit: lucent-box pacman -S NAME  oder  lucent-box yay -S NAME");
}

/// .desktop-Einträge des Containers als LucentOS-Apps (Startmenü) bereitstellen
fn export_apps(root: &str, out: &str) {
    // Vor dem Aufräumen: Beim ersten Mal werden hier Titelbilder gerechnet
    let games = games_with_icons(root);
    let src = Path::new(root).join("usr/share/applications");
    let _ = std::fs::create_dir_all(out);
    if let Ok(rd) = std::fs::read_dir(out) {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "app") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let owners = desktop_owners(root);
    // Nur im Container (root "/") kommt man an die Themen
    let theme = if root == "/" { IconTheme::load(out) } else { None };
    let mut n = 0;
    let mut plain: Vec<(String, String)> = Vec::new();
    // Pakete aus Arch, dazu Flathub-Apps (Flatpak legt ihre Einträge unter exports/ ab)
    let mut files: Vec<(std::path::PathBuf, bool)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&src) {
        files.extend(rd.flatten().map(|e| (e.path(), false)));
    }
    for dir in flatpak_export_dirs(root) {
        if let Ok(rd) = std::fs::read_dir(dir.join("share/applications")) {
            files.extend(rd.flatten().map(|e| (e.path(), true)));
        }
    }
    for (p, flat) in files {
        if p.extension().is_none_or(|x| x != "desktop") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Some(app) = desktop_entry(&text) else { continue };
        let id = p.file_stem().unwrap().to_string_lossy().into_owned();
        let own = icon_file(root, &app.2).or_else(|| flat.then(|| flatpak_store_icon(root, &id)).flatten());
        if let Some(p) = &own {
            let stem = Path::new(&app.2).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            plain.push((if app.2.starts_with('/') { stem } else { app.2.clone() }, p.clone()));
        }
        let icon = theme.as_ref().and_then(|t| themed_icon(t, &icon_names(&app.2, &id, &app.4, &app.1))).or(own).unwrap_or(app.2.clone());
        let exec = if flat {
            format!("/bin/lucent-box flathub starten {id}")
        } else if id == "steam" {
            "/bin/lucent-box steam".to_string()
        } else {
            format!("/bin/lucent-box run {}", app.1)
        };
        let mut body = format!("name = {}\nexec = {exec}\nicon = {}\nkeywords = {}\n", app.0, icon, app.3);
        if !app.4.is_empty() {
            body.push_str(&format!("wmclass = {}\n", app.4));
        }
        if let Some(c) = desktop_categories(&text) {
            body.push_str(&format!("category = {c}\n"));
        }
        if flat {
            body.push_str(&format!("flatpak = {id}\n"));
        } else if let Some(pkg) = owners.get(&id) {
            body.push_str(&format!("package = {pkg}\n"));
        }
        if std::fs::write(Path::new(out).join(format!("box-{id}.app")), body).is_ok() {
            n += 1;
        }
    }
    for (g, own) in &games {
        if let Some(p) = own {
            plain.push((Path::new(&g.icon).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), p.clone()));
        }
        let themed = |names: &[String]| theme.as_ref().and_then(|t| themed_icon(t, names));
        let icon = themed(&icon_names(&g.icon, &g.id, &g.class, "")).or_else(|| own.clone()).or_else(|| themed(&[g.launcher.to_string()])).or_else(|| icon_file(root, g.launcher)).unwrap_or_default();
        let body = format!("name = {}\nexec = {}\nicon = {icon}\nkeywords = {}\nwmclass = {}\ncategory = {}\n", g.name, lucent_ui::argv::join(&g.exec), g.keywords, g.class, g.category);
        if std::fs::write(Path::new(out).join(format!("box-{}.app", g.id)), body).is_ok() {
            n += 1;
        }
    }
    let _ = std::fs::write(Path::new(out).join(SEEN_GAMES), format!("{games:?}"));
    if root == "/" {
        export_mono("/usr/share/icons", &plain);
        export_pack(theme.as_ref());
    }
    // Ganz zum Schluss: Darauf wartet die Shell und lädt Startmenü und Leiste neu
    let _ = std::fs::write(Path::new(out).join(DONE_APPS), "");
    eprintln!("    {n} Apps im Startmenü");
}

/// Installierte Spiele aller Benutzer, dazu ihr eigenes Symbol (fertiges PNG oder Titelbild)
fn games_with_icons(root: &str) -> Vec<(games::Game, Option<String>)> {
    let all = homes().into_iter().flat_map(|h| games::find(Path::new(root), &h));
    all.map(|g| {
        let own = icon_file(root, &g.icon).or_else(|| g.art.iter().find_map(|a| cover_icon(&g.id, a)));
        (g, own)
    })
    .collect()
}

fn cover_icon(id: &str, art: &Path) -> Option<String> {
    let file = format!("{ICONS}/{id}.png");
    let at = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if at(Path::new(&file)) < at(art) {
        std::fs::create_dir_all(ICONS).ok()?;
        std::fs::write(&file, games::cover(art)?).ok()?;
    }
    Some(format!("{ROOT}{file}"))
}

/// Benutzerordner. /home teilen Container und Grundsystem: immer den echten Pfad nehmen
fn homes() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/home").into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// Export-Ordner von Flatpak (systemweit und pro Benutzer)
fn flatpak_export_dirs(root: &str) -> Vec<std::path::PathBuf> {
    let mut v = vec![Path::new(root).join("var/lib/flatpak/exports")];
    v.extend(homes().iter().map(|h| h.join(".local/share/flatpak/exports")));
    v.into_iter().filter(|d| d.is_dir()).collect()
}

fn valid_app_id(id: &str) -> bool {
    id.split('.').count() >= 2 && id.len() < 256 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Liegt in diesem Programmordner eine Electron-App?
fn is_electron(dir: &Path, depth: u32) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        if e.file_name() == "chrome_100_percent.pak" {
            return true;
        }
        if depth > 0 && e.file_type().is_ok_and(|t| t.is_dir()) {
            dirs.push(e.path());
        }
    }
    dirs.iter().any(|d| is_electron(d, depth - 1))
}

/// Tongeräte über PipeWire (wpctl) im Container:
/// `ton liste` → Zeilen „aus|ein<TAB>ID<TAB>*|-<TAB>Name“, `ton standard ID`,
/// `ton hoeren` → was gerade aus den Lautsprechern kommt (s16le, mono, 22050 Hz) für den Equalizer
fn sound_command(root: &str, apps: &str, u: &User, rest: &[String]) -> i32 {
    let sub = rest.first().map(String::as_str).unwrap_or("");
    if !ready(root) || !Path::new(root).join("usr/bin/wpctl").exists() {
        println!("dienst=nein");
        return 0;
    }
    enter(root, apps);
    session_services(u);
    // PipeWire braucht beim ersten Start einen Moment
    let sock = format!("{}/pipewire-0", runtime_dir(u));
    for _ in 0..40 {
        if Path::new(&sock).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let wpctl = |args: &[&str]| {
        // Antwortet PipeWire nicht, soll nicht jeder Aufruf für immer liegen bleiben
        let mut c = Command::new("timeout");
        c.args(["5", "wpctl"]).args(args).stdin(std::process::Stdio::null());
        as_user(&mut c, u);
        c
    };
    match sub {
        "liste" => {
            // WirePlumber meldet neue Geräte kurz nach dem Start: notfalls kurz warten
            for i in 0..10 {
                let out = wpctl(&["status"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
                let mut devs = parse_wpctl(&out);
                // Platzhalter von PipeWire, solange noch keine Soundkarte da ist
                devs.retain(|d| !is_dummy(&d.3));
                if !devs.is_empty() || i == 9 {
                    for (out_dev, id, def, name) in devs {
                        println!("{}\t{id}\t{}\t{name}", if out_dev { "aus" } else { "ein" }, if def { "*" } else { "-" });
                    }
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            0
        }
        "standard" => {
            let Some(id) = rest.get(1).filter(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_digit())) else { die("welches Gerät?") };
            run(&mut wpctl(&["set-default", id])).code().unwrap_or(1)
        }
        "hoeren" => {
            use std::os::unix::process::CommandExt;
            let mut c = Command::new("parec");
            // stream.monitor: Bluetooth-Kopfhörer sollen das nicht für ein Telefonat halten
            c.args(["--device=@DEFAULT_MONITOR@", "--format=s16le", "--rate=22050", "--channels=1", "--latency-msec=30", "--client-name=VitreOS", "--stream-name=Equalizer", "--property=stream.monitor=true"]);
            c.stdin(std::process::Stdio::null());
            as_user(&mut c, u);
            die(&format!("parec: {}", c.exec()))
        }
        _ => die("ton: liste | standard ID | hoeren"),
    }
}

/// „Schein-Ausgabe“: gibt keinen Ton aus und gehört nicht in die Auswahl
fn is_dummy(name: &str) -> bool {
    matches!(name.trim(), "Schein-Ausgabe" | "Dummy Output")
}

/// Ausgabe von `wpctl status` lesen: (Ausgabe?, ID, Standard?, Name) für Audio-Sinks/-Sources
fn parse_wpctl(text: &str) -> Vec<(bool, u32, bool, String)> {
    let mut out = Vec::new();
    let mut audio = false;
    let mut sect: Option<bool> = None;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            audio = line.trim() == "Audio";
            sect = None;
            continue;
        }
        if !audio {
            continue;
        }
        if line.contains('├') || line.contains('└') {
            sect = if line.contains("Sinks:") { Some(true) } else if line.contains("Sources:") { Some(false) } else { None };
            continue;
        }
        let Some(is_out) = sect else { continue };
        let t: String = line.chars().filter(|c| !matches!(c, '│' | '├' | '└' | '─')).collect();
        let t = t.trim();
        let (def, t) = match t.strip_prefix('*') {
            Some(r) => (true, r.trim()),
            None => (false, t),
        };
        let Some((id, rest)) = t.split_once(". ") else { continue };
        let Ok(id) = id.trim().parse::<u32>() else { continue };
        let name = rest.split(" [").next().unwrap_or(rest).trim().to_string();
        if !name.is_empty() {
            out.push((is_out, id, def, name));
        }
    }
    out
}

#[cfg(test)]
mod ton_tests {
    #[test]
    fn bericht_zeigt_den_grund() {
        assert!(super::harmless("hint=5 GHz ist da, der Wechsel klappte aber nicht: Passwort falsch"));
        assert!(!super::harmless("password=geheim") && !super::harmless("Authorization: x"));
    }

    #[test]
    fn wpctl_status_lesen() {
        assert!(super::is_dummy("Schein-Ausgabe") && super::is_dummy("Dummy Output") && !super::is_dummy("USB_Audio Speakers"));
        let t = "PipeWire 'pipewire-0' [1.2.7, lucent@pc, cookie:1]\n └─ Clients:\n        33. WirePlumber\n\nAudio\n ├─ Devices:\n │      42. Built-in Audio                      [alsa]\n │\n ├─ Sinks:\n │  *   48. Built-in Audio Analog Stereo        [vol: 0.40]\n │      51. HDMI / DisplayPort 1                [vol: 1.00]\n │\n ├─ Sources:\n │  *   49. Built-in Audio Analog Stereo        [vol: 1.00]\n │\n ├─ Filters:\n │\n └─ Streams:\n\nVideo\n ├─ Sinks:\n │  *   70. Fake                         \n";
        let d = super::parse_wpctl(t);
        assert_eq!(d.len(), 3);
        assert_eq!(d[0], (true, 48, true, "Built-in Audio Analog Stereo".to_string()));
        assert_eq!(d[1], (true, 51, false, "HDMI / DisplayPort 1".to_string()));
        assert_eq!(d[2], (false, 49, true, "Built-in Audio Analog Stereo".to_string()));
    }
}

/// Protokoll einer App (~/.cache/lucent/apps/ID.log), bei jedem Start neu. Wird als Benutzer
/// angelegt: root darf im Benutzerordner keinen untergeschobenen Verweisen folgen.
fn app_log(u: &User, id: &str) -> Option<(std::process::Stdio, std::process::Stdio)> {
    let dir = format!("{}/.cache/lucent/apps", u.home);
    let mut c = Command::new("sh");
    c.args(["-c", "mkdir -p \"$1\" && f=\"$1/$2.log\" && : > \"$f\" && exec cat >> \"$f\"", "sh", &dir, id]).stdin(std::process::Stdio::piped());
    c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    as_user(&mut c, u);
    let pipe = c.spawn().ok()?.stdin.take()?;
    let second = std::os::fd::AsFd::as_fd(&pipe).try_clone_to_owned().ok()?;
    Some((pipe.into(), second.into()))
}

/// Zeilen mit Anmeldedaten gehören in keinen Bericht
fn harmless(l: &str) -> bool {
    // Eigene Meldungen nennen nie ein Passwort, nur dass eines nicht passte. Genau das muss man
    // sehen: Der Grund für 2,4 GHz fehlte sonst im Bericht
    if ["hint=", "error=", "lucent-net: "].iter().any(|p| l.starts_with(p)) {
        return true;
    }
    let l = l.to_lowercase();
    !["auth", "token", "password", "passwort", "secret", "epicuserid", "epicusername", "cookie", "@"].iter().any(|x| l.contains(x))
}

/// Alles, was man wissen muss, wenn ein Spiel nicht startet (läuft als Benutzer im Container).
/// Jeder Schritt hat eine Zeitgrenze und zeigt seine Dauer: Was hängt, ist meist die Ursache.
/// Ausgaben gehen über eine Datei – ein hängendes Kind hielte sonst die Leitung offen.
const REPORT: &str = r#"
F="$(mktemp)"; trap 'rm -f "$F"' EXIT
t() { # Titel, Zeitgrenze, Befehl
  printf '\n== %s ' "$1"; local s=$(date +%s%N)
  timeout -k 2 "$2" bash -c "$3" > "$F" 2>&1 < /dev/null; local r=$?
  local ms=$(( ($(date +%s%N) - s) / 1000000 ))
  if [ $r = 124 ] || [ $r = 137 ]; then echo "– HÄNGT (nach $2 s abgebrochen)"; elif [ $ms -gt 1500 ]; then echo "– LANGSAM ($ms ms)"; else echo "($ms ms)"; fi
  head -c 12000 "$F"
}
t System 5 'uname -r; uptime; free -m | head -3; df -h /home | tail -1; . /etc/os-release'
t Prozessor 15 'grep -m1 "model name" /proc/cpuinfo; cd /sys/devices/system/cpu/cpu0/cpufreq && grep -H . scaling_driver scaling_governor scaling_min_freq scaling_max_freq cpuinfo_max_freq; s=$(date +%s%N); i=0; while [ $i -lt 400000 ]; do i=$((i+1)); done; echo "Rechentest: $(( ($(date +%s%N)-s)/1000000 )) ms"; cat scaling_cur_freq'
t Last 5 'cat /proc/loadavg; grep -H . /proc/pressure/cpu /proc/pressure/io /proc/pressure/memory; ps -eo pcpu,etimes,stat,comm --sort=-pcpu | head -8'
t Datenträger 30 'd=$(findmnt -no SOURCE -T "$HOME" | sed "s/\\[.*//"); n=$(basename "$d"); p=$(readlink -f /sys/class/block/$n); [ -e "$p/partition" ] && p=$(dirname "$p"); echo "$d auf $p"; grep -H . "$p/queue/rotational" "$p/queue/scheduler" "$p/device/model" "$p/device/transport"; f=$(find "$HOME/.local/share/flatpak" -type f -size +40M | head -1); [ -n "$f" ] && dd if="$f" of=/dev/null bs=1M count=300 iflag=direct'
t Grafik 5 'ls -l /dev/dri; for c in /sys/class/drm/card?/device; do cat $c/vendor $c/device; done'
t Startzeit 5 'dmesg | grep -E "lucent-init: (LucentOS Core startet|Startzeit)"; grep -hE "bereit" /run/log/shell.log 2>/dev/null | head -3; uptime -s'
t Ruhemodus 5 'cat /sys/power/mem_sleep; dmesg | grep -E "lucent-init: (Ruhemodus|aufgewacht|zu früh|leichter)|PM: (suspend|resume)|ACPI: PM: (Waking|Low-level)" | tail -30; grep -E "enabled" /proc/acpi/wakeup; grep -H . /sys/power/suspend_stats/{success,fail,last_failed_dev} 2>/dev/null'
t Kernelmeldungen 5 'dmesg | grep -iE "amdgpu|drm|segfault|oom|hung|timeout|error|fail" | grep -viE "register" | tail -30'
t Anzeige 5 'echo "DISPLAY=$DISPLAY WAYLAND=$WAYLAND_DISPLAY"; ls -l /usr/bin/Xwayland /tmp/.X11-unix'
t Eingabe 5 'grep -E "^(N|U|H):" /proc/bus/input/devices; ls -l /dev/hidraw* /dev/uhid /dev/ntsync'
t Eingabe-beim-Start 5 'dmesg | grep -iE "lucent-init: LucentOS|usb [0-9.-]+: (new|device|can|string)|input:|usbhid|logitech|xhci.*(error|timeout|died)" | head -45; grep -hE "bereit|hing" /run/log/shell.log 2>/dev/null | head -20'
t Einhängungen 5 'grep -E "fuse|nfs|doc" /proc/mounts'
t Prozesse 5 'ps -eo pid,etimes,stat,wchan:20,comm | grep -iE "heroic|umu|python|wine|proton|pv-|pressure|bwrap|portal|flatpak|xwayland|rocket|reaper|steam|dbus|fuse|rclone|blue|pipewire| D" | head -60'
t Sitzungsbus 10 'dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames'
t "Bluetooth-Bus" 10 'ls -l /run/dbus /run/lucent-bt; DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/lucent-bt/bus dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames'
t Portal 30 'dbus-send --session --print-reply --reply-timeout=28000 --dest=org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.DBus.Peer.Ping'
t "Flatpak-Liste" 40 'flatpak --user list --columns=ref,version'
t Netz 60 'cat /run/lucent/net; grep -v ^net= /run/lucent/wifi; lucent-net wlan info; tail -n 60 /run/log/net.log; g=$(ip route | sed -n "s/^default via \([^ ]*\).*/\1/p" | head -1); ping -c 10 -i 0.2 -W 1 "$g" | tail -3; for u in https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz "https://onlineservices.epicgames.com/api/cosmos/sdk/download?archive_id=793&archive_type=sdk"; do curl -sfL -r 0-5000000 -o /dev/null --max-time 20 -w "%{speed_download} Byte/s, Name %{time_namelookup} s, Antwort %{time_starttransfer} s\n" "$u"; done'
t "Flatpak leer starten" 60 'flatpak -vv --user run --no-a11y-bus --command=true com.heroicgameslauncher.hgl 2>&1 | { a=$EPOCHREALTIME; while read -r l; do n=$EPOCHREALTIME; d=$(( (${n/[,.]/} - ${a/[,.]/}) / 1000 )); [ $d -gt 300 ] && printf "%s ms Pause nach: %s\n   weiter mit: %s\n" $d "${v:0:200}" "${l:0:200}"; a=$n; v="$l"; done; }; true'
t "Flatpak ohne Protokoll" 60 'flatpak --user run --no-a11y-bus --command=true com.heroicgameslauncher.hgl'
t Vulkan 40 'flatpak --user run --no-a11y-bus --command=vulkaninfo com.heroicgameslauncher.hgl --summary | grep -iE "deviceName|driver|apiVersion|error|fail" | head -20'
t "App-Protokolle" 5 'for f in "$HOME"/.cache/lucent/apps/*.log; do [ -f "$f" ] && { echo "-- $f"; tail -n 50 "$f" | cut -c1-300; }; done'
t "Letzter Spielstart (Heroic)" 5 'L="$HOME/.var/app/com.heroicgameslauncher.hgl/.local/state/Heroic/logs/games"; ls -t "$L"/*/launch.log | head -1 | while read -r f; do echo "-- $f"; tail -n 90 "$f" | cut -c1-300; done'
echo; echo "== Ende"
"#;

/// Flathub: Flatpak im Container, Apps pro Benutzer (ohne Passwort, außer beim Einrichten)
fn flathub_command(root: &str, apps: &str, u: &User, rest: &[String]) -> i32 {
    let sub = rest.first().map(String::as_str).unwrap_or("");
    let ids: Vec<String> = rest.iter().skip(1).cloned().collect();
    // Nach „starten ID“ folgen Wörter für die App selbst (ein Spiel in Heroic oder Prism)
    if ids.iter().take(if sub == "starten" { 1 } else { usize::MAX }).any(|i| !valid_app_id(i)) {
        die("ungültige App-ID");
    }
    let has_flatpak = Path::new(root).join("usr/bin/flatpak").exists();
    match sub {
        "status" => {
            println!("container={}", if ready(root) { "ja" } else { "nein" });
            println!("flatpak={}", if has_flatpak { "ja" } else { "nein" });
            if !has_flatpak {
                return 0;
            }
        }
        "einrichten" => {
            if !ready(root) {
                die("zuerst den Arch-Container einrichten (Einstellungen → Apps)");
            }
            authorize();
        }
        "installieren" | "entfernen" | "starten" | "aktualisieren" | "liste" => {
            if !has_flatpak {
                die("Flathub ist noch nicht eingerichtet");
            }
        }
        _ => die("flathub: einrichten | installieren ID | entfernen ID | aktualisieren | liste | starten ID"),
    }
    enter(root, apps);
    let flat = |args: &[&str]| {
        let mut c = Command::new("flatpak");
        c.arg("--user").args(args);
        as_user(&mut c, u);
        c
    };
    match sub {
        "einrichten" => {
            sync_password(u);
            let mut c = Command::new("pacman");
            c.args(["-S", "--noconfirm", "--needed", "--noprogressbar", "--color", "never", "flatpak", "xorg-xwayland", "xdg-desktop-portal-wlr"]).env_clear().env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin");
            if !run(&mut c).success() {
                return 1;
            }
            let st = run(&mut flat(&["remote-add", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"]));
            st.code().unwrap_or(1)
        }
        "status" | "liste" => {
            let out = flat(&["list", "--app", "--columns=application"]).output();
            if let Ok(o) = out {
                for l in String::from_utf8_lossy(&o.stdout).lines().filter(|l| valid_app_id(l.trim())) {
                    println!("app={}", l.trim());
                }
            }
            0
        }
        "starten" => {
            let Some(id) = ids.first() else { die("welche App?") };
            session_services(u);
            if id == "org.mozilla.firefox" {
                // Auch hier beim Herunterladen fragen; als Benutzer, denn es liegt in seinem Ordner
                let mut c = Command::new("sh");
                c.args(["-c", r#"d="$HOME/.local/share/flatpak/extension/org.mozilla.firefox.systemconfig/x86_64/stable/policies"; [ -e "$d/policies.json" ] || { mkdir -p "$d" && printf %s "$1" > "$d/policies.json"; }"#, "sh", FIREFOX_ASK]);
                as_user(&mut c, u);
                let _ = c.status();
            }
            // Den Bedienungshilfen-Bus gibt es hier nicht
            let java = format!("--env=PRISMLAUNCHER_JAVA_PATHS={}/.var/app/{PRISM}/data/java-25/bin/java", u.home);
            let mut args = vec!["run", "--no-a11y-bus"];
            if id == PRISM && java_for_flatpak_prism(u) {
                args.push(&java);
            }
            args.push(id.as_str());
            // Electron zeichnet sein Fenster über gemeinsamen Speicher, ohne die Grafikkarte zu
            // probieren. Nicht „--disable-gpu“: Heroic fragt vor jedem Spielstart die Grafikkarte
            // ab (app.getGPUInfo); damit schlägt das fehl und der Start bleibt für immer hängen.
            if is_electron(&Path::new(&u.home).join(".local/share/flatpak/app").join(id).join("current/active/files"), 5) {
                args.extend(["--disable-gpu-compositing", "--use-gl=angle", "--use-angle=swiftshader"]);
            }
            args.extend(ids[1..].iter().map(String::as_str));
            let mut c = flat(&args);
            // Ausgaben mitschreiben: daran sieht `lucent-box bericht`, warum etwas nicht startet
            if !std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                if let Some((o, e)) = app_log(u, id) {
                    c.stdout(o).stderr(e);
                }
            }
            let e = c.exec();
            die(&format!("flatpak: {e}"));
        }
        _ => {
            let mut args: Vec<&str> = match sub {
                "installieren" => vec!["install", "-y", "--noninteractive", "flathub"],
                "entfernen" => vec!["uninstall", "-y", "--noninteractive"],
                _ => vec!["update", "-y", "--noninteractive"],
            };
            args.extend(ids.iter().map(String::as_str));
            let st = run(&mut flat(&args));
            if sub == "installieren" && st.success() && ids.iter().any(|i| i == PRISM) {
                say("Java 25 für Prism Launcher");
                java_for_flatpak_prism(u);
            }
            export_apps("/", INSIDE_APPS);
            st.code().unwrap_or(1)
        }
    }
}

/// Symbol als PNG-Datei: fertiges PNG oder aus dem SVG der App gerechnet (rsvg-convert)
fn icon_file(root: &str, name: &str) -> Option<String> {
    let name = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).filter(|n| !n.contains('/')).unwrap_or(name);
    if let Some(p) = find_icon(root, name) {
        return Some(p);
    }
    let svg = find_svg(root, name)?;
    let stem: String = Path::new(&svg).file_stem()?.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let file = format!("{ICONS}/{stem}.png");
    let newer = |a: &str, b: &str| Some(std::fs::metadata(a).ok()?.modified().ok()? >= std::fs::metadata(b).ok()?.modified().ok()?);
    if newer(&file, &svg) != Some(true) {
        let data = svg_png(&svg)?;
        std::fs::create_dir_all(ICONS).ok()?;
        std::fs::write(&file, data).ok()?;
    }
    Some(format!("{ROOT}{file}"))
}

/// Symbol aus dem gewählten Thema als PNG-Pfad für die Shell
fn themed_icon(t: &IconTheme, names: &[String]) -> Option<String> {
    let f = t.app(&names.iter().map(String::as_str).collect::<Vec<_>>())?;
    if f.ends_with(".png") {
        if !simple_png(Path::new(&f)) {
            return None;
        }
        return Some(if f.starts_with("/home/") { f } else { format!("{ROOT}{f}") });
    }
    let stem = Path::new(&f).file_stem()?.to_string_lossy().into_owned();
    let stem: String = format!("{}-{stem}", t.name).chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let file = format!("{ICONS}/thema-{stem}.png");
    let newer = |a: &str, b: &str| Some(std::fs::metadata(a).ok()?.modified().ok()? >= std::fs::metadata(b).ok()?.modified().ok()?);
    if newer(&file, &f) != Some(true) {
        let data = svg_png(&f)?;
        std::fs::create_dir_all(ICONS).ok()?;
        std::fs::write(&file, data).ok()?;
    }
    Some(format!("{ROOT}{file}"))
}

fn svg_png(f: &str) -> Option<Vec<u8>> {
    rsvg(std::fs::read(f).ok()?)
}

/// Fremdes SVG zu PNG: ohne Rechte rechnen und über die Eingabe (den Benutzerordner dürfte es
/// nicht lesen)
fn rsvg(svg: Vec<u8>) -> Option<Vec<u8>> {
    use std::process::Stdio;
    let mut c = Command::new("/usr/bin/rsvg-convert");
    c.args(["-w", "128", "-h", "128", "-a"]).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    if lsys::geteuid() == 0 {
        c.uid(65534).gid(65534);
    }
    let mut child = c.spawn().ok()?;
    // Schreibt erst, wenn alles gelesen ist; ein Abbruch zeigt sich am Ergebnis
    let _ = std::io::Write::write_all(&mut child.stdin.take()?, &svg);
    child.wait_with_output().ok().filter(|o| o.status.success() && o.stdout.starts_with(b"\x89PNG")).map(|o| o.stdout)
}

/// Gerechnete Symbole (im Container; die Shell liest sie unter /data/arch/…)
const ICONS: &str = "/var/cache/lucent-icons";

/// SVG-Symbol im Container; nur dort, wo `/` schon der Container ist
fn find_svg(root: &str, name: &str) -> Option<String> {
    if name.is_empty() || root != "/" {
        return None;
    }
    if name.starts_with('/') {
        return (name.ends_with(".svg") && Path::new(name).is_file()).then(|| name.to_string());
    }
    let mut cands: Vec<String> = flatpak_export_dirs(root).iter().map(|d| d.join(format!("share/icons/hicolor/scalable/apps/{name}.svg")).to_string_lossy().into_owned()).collect();
    cands.push(format!("/usr/share/icons/hicolor/scalable/apps/{name}.svg"));
    cands.push(format!("/usr/share/pixmaps/{name}.svg"));
    for theme in ["Adwaita", "AdwaitaLegacy", "breeze", "Papirus"] {
        for dir in ["scalable/apps", "apps/64", "apps/48", "64x64/apps", "48x48/apps"] {
            cands.push(format!("/usr/share/icons/{theme}/{dir}/{name}.svg"));
        }
    }
    cands.into_iter().find(|c| Path::new(c).is_file())
}

/// PNG-Symbol im Container suchen; Ergebnis als Pfad im Grundsystem (für die Shell)
fn find_icon(root: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let mut cands = Vec::new();
    if name.starts_with('/') {
        cands.push(name.to_string());
    } else {
        for size in ["128x128", "96x96", "64x64", "256x256", "512x512", "48x48", "1024x1024", "32x32"] {
            cands.push(format!("/usr/share/icons/hicolor/{size}/apps/{name}.png"));
        }
        // Flathub-Apps: Symbole aus den Export-Ordnern (Pfad im Grundsystem)
        for d in flatpak_export_dirs(root).iter().map(|d| d.join("share")).chain(homes().iter().map(|h| h.join(".local/share"))) {
            for size in ["128x128", "96x96", "64x64", "256x256", "512x512", "48x48"] {
                let p = d.join(format!("icons/hicolor/{size}/apps/{name}.png"));
                if simple_png(&p) {
                    let p = p.to_string_lossy().into_owned();
                    // Im Container (root "/") liegt das Systemverzeichnis im Grundsystem unter ROOT
                    return Some(if p.starts_with("/home/") || root != "/" { p } else { format!("{ROOT}{p}") });
                }
            }
        }
        cands.push(format!("/usr/share/pixmaps/{name}.png"));
    }
    cands.into_iter().filter(|c| c.ends_with(".png")).find(|c| Path::new(root).join(c.trim_start_matches('/')).is_file()).map(|c| if c.starts_with("/home/") { c } else { format!("{ROOT}{c}") })
}

/// Kann die Shell dieses PNG lesen (mindestens 8 Bit je Farbe, ohne Zeilensprung)?
fn simple_png(p: &Path) -> bool {
    use std::io::Read;
    let mut h = [0u8; 29];
    std::fs::File::open(p).is_ok_and(|mut f| f.read_exact(&mut h).is_ok()) && h.starts_with(b"\x89PNG") && (h[24] >= 8 || h[25] == 3) && h[28] == 0
}

/// Flatpak bringt zu jeder App noch ein Symbol für den Store mit: der letzte Ausweg
fn flatpak_store_icon(root: &str, name: &str) -> Option<String> {
    if !valid_app_id(name) {
        return None;
    }
    for d in flatpak_export_dirs(root) {
        let base = d.parent()?;
        for size in ["128x128", "64x64"] {
            for p in [
                base.join(format!("app/{name}/current/active/files/share/app-info/icons/flatpak/{size}/{name}.png")),
                base.join(format!("app/{name}/current/active/files/share/icons/hicolor/{size}/apps/{name}.png")),
                base.join(format!("appstream/flathub/x86_64/active/icons/{size}/{name}.png")),
            ] {
                if simple_png(&p) {
                    let p = p.to_string_lossy().into_owned();
                    return Some(if p.starts_with("/home/") || root != "/" { p } else { format!("{ROOT}{p}") });
                }
            }
        }
    }
    None
}

/// (Name, Befehl, Symbol, Stichwörter, Fensterklasse) aus einer .desktop-Datei
/// Kategorien eines .desktop-Eintrags („Game;Network;“ → „game network“)
fn desktop_categories(text: &str) -> Option<String> {
    let mut sect = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            sect = l == "[Desktop Entry]";
        } else if let (true, Some(v)) = (sect, l.strip_prefix("Categories=")) {
            let v: Vec<String> = v.split(';').map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty()).collect();
            return (!v.is_empty()).then(|| v.join(" "));
        }
    }
    None
}

fn desktop_entry(text: &str) -> Option<(String, String, String, String, String)> {
    let mut sect = false;
    let mut kv = std::collections::HashMap::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            sect = l == "[Desktop Entry]";
            continue;
        }
        if sect {
            if let Some((k, v)) = l.split_once('=') {
                kv.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    let get = |k: &str| kv.get(&format!("{k}[de]")).or_else(|| kv.get(k)).cloned();
    if kv.get("Type").map(String::as_str) != Some("Application")
        || kv.get("NoDisplay").is_some_and(|v| v == "true")
        || kv.get("Hidden").is_some_and(|v| v == "true")
        || kv.get("Terminal").is_some_and(|v| v == "true")
        || kv.contains_key("OnlyShowIn")
    {
        return None;
    }
    let name = get("Name")?;
    let exec: Vec<String> = lucent_ui::argv::split(kv.get("Exec")?).into_iter().filter(|w| !(w.len() == 2 && w.starts_with('%'))).map(|w| w.replace("%%", "%")).collect();
    if exec.is_empty() {
        return None;
    }
    let mut kw = get("Keywords").unwrap_or_default().replace(';', " ");
    if let Some(g) = get("GenericName") {
        kw = format!("{kw} {g}");
    }
    Some((name, lucent_ui::argv::join(&exec), kv.get("Icon").cloned().unwrap_or_default(), kw.trim().to_lowercase(), kv.get("StartupWMClass").cloned().unwrap_or_default()))
}

// ---------------------------------------------------------------------- Steam
//
// Steam ist ein X11-Programm (32 Bit). Es läuft im Container in einem eigenen Xwayland-
// Fenster („rootful“): Xwayland ist ein normaler Wayland-Client der Shell und Steam samt
// Spielen (auch Proton) zeichnet hinein. Spiele rendern auf der Grafikkarte.

fn steam_installed(root: &str) -> bool {
    Path::new(root).join("usr/bin/steam").exists() && Path::new(root).join("usr/bin/Xwayland").exists()
}

const BROWSER_PKGS: [&str; 4] = ["webkitgtk-6.0", "gst-plugins-good", "gst-plugins-bad", "gst-libav"];

fn browser_installed(root: &str) -> bool {
    Path::new(root).join("usr/lib/libwebkitgtk-6.0.so.4").exists()
}

fn browser_setup(u: &User) {
    say(&format!("Browser einrichten: {}", BROWSER_PKGS.join(" ")));
    eprintln!("    (sudo fragt nach deinem Passwort – dasselbe wie beim Sperrbildschirm)");
    let mut c = Command::new("sudo");
    c.args(["pacman", "-Syu", "--needed", "--noconfirm"]).args(BROWSER_PKGS);
    as_user(&mut c, u);
    if !run(&mut c).success() {
        die("Installation fehlgeschlagen");
    }
    export_apps("/", INSIDE_APPS);
}

/// Vulkan-/Mesa-Treiber passend zur Grafikkarte (64 und 32 Bit)
fn gpu_packages() -> Vec<&'static str> {
    let mut vendors = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        for e in rd.flatten() {
            if let Ok(v) = std::fs::read_to_string(e.path().join("device/vendor")) {
                vendors.push(v.trim().to_string());
            }
        }
    }
    let mut p = vec!["mesa", "lib32-mesa"];
    if vendors.iter().any(|v| v == "0x1002") {
        p.extend(["vulkan-radeon", "lib32-vulkan-radeon"]);
    } else if vendors.iter().any(|v| v == "0x8086") {
        p.extend(["vulkan-intel", "lib32-vulkan-intel"]);
    } else {
        // Ohne passende Grafikkarte (z. B. in QEMU): Vulkan auf dem Prozessor
        p.extend(["vulkan-swrast", "lib32-vulkan-swrast"]);
    }
    p
}

/// Bildschirmgröße des angeschlossenen Monitors (bevorzugter Modus)
fn screen_size() -> (u32, u32) {
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        for e in rd.flatten() {
            let p = e.path();
            if std::fs::read_to_string(p.join("status")).map(|s| s.trim() == "connected").unwrap_or(false) {
                if let Some((w, h)) = std::fs::read_to_string(p.join("modes")).ok().and_then(|m| m.lines().next().and_then(|l| l.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?)))) {
                    return (w, h);
                }
            }
        }
    }
    (1920, 1080)
}

/// Einrichten (braucht ein Terminal: sudo fragt nach dem Passwort)
fn steam_setup(u: &User) {
    say("Steam einrichten: 32-Bit-Paketquelle (multilib) einschalten");
    enable_multilib();
    let mut pkgs = vec!["steam", "xorg-xwayland", "ttf-liberation", "lib32-pipewire", "lib32-libpulse"];
    pkgs.extend(gpu_packages());
    say(&format!("Pakete installieren: {}", pkgs.join(" ")));
    eprintln!("    (sudo fragt nach deinem Passwort – dasselbe wie beim Sperrbildschirm)");
    let mut c = Command::new("sudo");
    c.args(["pacman", "-Syu", "--needed", "--noconfirm"]).args(&pkgs);
    as_user(&mut c, u);
    if !run(&mut c).success() {
        die("Installation fehlgeschlagen");
    }
    export_apps("/", INSIDE_APPS);
}

// ---------------------------------------------------------------- iCloud Drive
//
// rclone (Backend „iclouddrive“) läuft im Container und hängt iCloud Drive per FUSE in
// ~/.cache/lucent/icloud ein. Der Container hat einen eigenen Mount-Namespace; das System
// erreicht den Ordner über /proc/<rclone>/root/…, dorthin zeigt der Link ~/iCloud.

const ICLOUD_MNT: &str = ".cache/lucent/icloud";

fn icloud_configured(u: &User) -> bool {
    std::fs::read_to_string(format!("{}/.config/rclone/rclone.conf", u.home)).map(|c| c.lines().any(|l| l.trim() == "[icloud]")).unwrap_or(false)
}

/// Läuft das Einhängen schon? (Link ~/iCloud zeigt auf einen lebenden rclone-Prozess)
fn icloud_mounted(u: &User) -> bool {
    let Ok(t) = std::fs::read_link(format!("{}/iCloud", u.home)) else { return false };
    let t = t.to_string_lossy().into_owned();
    let Some(pid) = t.strip_prefix("/proc/").and_then(|r| r.split('/').next()) else { return false };
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    let mi = std::fs::read_to_string(format!("/proc/{pid}/mountinfo")).unwrap_or_default();
    comm.trim() == "rclone" && mi.lines().any(|l| l.contains(ICLOUD_MNT) && l.contains("fuse"))
}

/// rclone im Container starten und ~/iCloud darauf zeigen lassen (läuft im Container)
fn icloud_mount(u: &User) -> Result<(), String> {
    if icloud_mounted(u) {
        return Ok(());
    }
    if !Path::new("/dev/fuse").exists() {
        return Err("Dem System fehlt FUSE (/dev/fuse) – nach dem nächsten Update vorhanden".into());
    }
    let mnt = format!("{}/{ICLOUD_MNT}", u.home);
    let _ = std::fs::create_dir_all(&mnt);
    for d in [".cache", ".cache/lucent"] {
        let _ = std::os::unix::fs::chown(format!("{}/{d}", u.home), Some(u.uid), Some(u.gid));
    }
    let _ = std::os::unix::fs::chown(&mnt, Some(u.uid), Some(u.gid));
    let log = std::fs::File::create(format!("{}/.cache/lucent/icloud.log", u.home)).map_err(|e| e.to_string())?;
    let _ = std::os::unix::fs::chown(&format!("{}/.cache/lucent/icloud.log", u.home), Some(u.uid), Some(u.gid));
    let mut c = Command::new("/usr/bin/rclone");
    c.args(["mount", "icloud:", &mnt, "--vfs-cache-mode", "full", "--dir-cache-time", "30s", "--poll-interval", "0", "--volname", "iCloud Drive"]);
    // „Dateien“ fragt hier nach, was noch hochgeladen wird. Kein Netzwerkanschluss: nur dieser
    // Benutzer kommt an die Datei heran.
    c.args(["--rc", "--rc-no-auth", "--rc-addr", &format!("unix://{}/.cache/lucent/icloud.sock", u.home)]);
    c.stdin(std::process::Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
    as_user(&mut c, u);
    unsafe {
        c.pre_exec(|| {
            let _ = lsys::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(|e| format!("rclone: {e}"))?;
    let pid = child.id();
    for _ in 0..300 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Ok(Some(_)) = child.try_wait() {
            let l = std::fs::read_to_string(format!("{}/.cache/lucent/icloud.log", u.home)).unwrap_or_default();
            let last: Vec<&str> = l.lines().rev().take(3).collect();
            return Err(format!("rclone hat sich beendet: {}", last.into_iter().rev().collect::<Vec<_>>().join(" / ")));
        }
        let mi = std::fs::read_to_string(format!("/proc/{pid}/mountinfo")).unwrap_or_default();
        if mi.lines().any(|l| l.contains(ICLOUD_MNT) && l.contains("fuse")) {
            let link = format!("{}/iCloud", u.home);
            // Ein alter leerer Ordner oder Link macht Platz
            match std::fs::symlink_metadata(&link) {
                Ok(m) if m.file_type().is_symlink() => {
                    let _ = std::fs::remove_file(&link);
                }
                Ok(m) if m.is_dir() => {
                    if std::fs::remove_dir(&link).is_err() {
                        return Err("~/iCloud ist ein Ordner mit Inhalt – bitte umbenennen".into());
                    }
                }
                _ => {}
            }
            std::os::unix::fs::symlink(format!("/proc/{pid}/root{mnt}"), &link).map_err(|e| e.to_string())?;
            let _ = std::os::unix::fs::lchown(&link, Some(u.uid), Some(u.gid));
            return Ok(());
        }
    }
    Err("iCloud antwortet nicht (Zeitüberschreitung)".into())
}

/// iCloud Drive einrichten (im Terminal: Apple-ID, Passwort, Bestätigungscode)
fn icloud_setup(u: &User) {
    if !Path::new("/usr/bin/rclone").exists() || !Path::new("/usr/bin/fusermount3").exists() {
        say("rclone und FUSE installieren");
        eprintln!("    (sudo fragt nach deinem Passwort – dasselbe wie beim Sperrbildschirm)");
        let mut c = Command::new("sudo");
        c.args(["pacman", "-Syu", "--needed", "--noconfirm", "rclone", "fuse3"]);
        as_user(&mut c, u);
        if !run(&mut c).success() {
            die("Installation fehlgeschlagen");
        }
    }
    if !icloud_configured(u) {
        say("Bei iCloud anmelden");
        eprintln!(
            "    Vorher am iPhone/Mac prüfen (Einstellungen → [dein Name] → iCloud):
                   • „Erweiterter Datenschutz“ muss AUS sein
                   • „Auf iCloud-Daten im Web zugreifen“ muss AN sein
                 rclone fragt gleich nach Apple-ID und Passwort, danach nach dem
                 sechsstelligen Code, der auf deinen Apple-Geräten erscheint.
                 Bei allen anderen Fragen einfach Enter drücken.
"
        );
        let mut c = Command::new("/usr/bin/rclone");
        c.args(["config", "create", "icloud", "iclouddrive", "--all"]);
        as_user(&mut c, u);
        if !run(&mut c).success() || !icloud_configured(u) {
            die("Anmeldung nicht abgeschlossen – später nochmal: lucent-box icloud");
        }
    }
    say("iCloud Drive einhängen");
    match icloud_mount(u) {
        Ok(()) => say("Fertig – iCloud Drive steht jetzt in „Dateien“ links in der Seitenleiste."),
        Err(e) => die(&e),
    }
}

// ---------------------------------------------------------------- Bluetooth
//
// BlueZ (bluetoothd am System-D-Bus) läuft im Container als root; die Kernel-Treiber
// liefern Eingabegeräte über uhid/hidp nach /dev/input, Ton geht über PipeWire.
// `lucent-box bt …` ist die Schnittstelle für die Einstellungen.

/// Eigener Systembus nur für Bluetooth, nicht am üblichen Platz /run/dbus: Dort fragen ihn
/// Flatpak (Kindersicherung, bei jedem Start), Steam und Electron nach Diensten, die es hier
/// nicht gibt, und warten jedes Mal 25 Sekunden auf eine Antwort.
const BT_DIR: &str = "/run/lucent-bt";
const BT_BUS: &str = "unix:path=/run/lucent-bt/bus";

fn bt_adapter() -> bool {
    std::fs::read_dir("/sys/class/bluetooth").map(|mut d| d.next().is_some()).unwrap_or(false)
}

fn proc_running(name: &str) -> bool {
    std::fs::read_dir("/proc").map(|rd| rd.flatten().any(|e| std::fs::read_to_string(e.path().join("comm")).map(|c| c.trim() == name).unwrap_or(false))).unwrap_or(false)
}

fn spawn_root_daemon(prog: &str, args: &[&str]) -> bool {
    let mut c = Command::new(prog);
    c.args(args).env_clear().env("PATH", "/usr/bin").env("DBUS_SYSTEM_BUS_ADDRESS", BT_BUS).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    unsafe {
        c.pre_exec(|| {
            let _ = lsys::setsid();
            Ok(())
        });
    }
    c.spawn().is_ok()
}

/// BlueZ installieren (einmalig) und die Dienste starten (läuft im Container)
fn bt_services() -> Result<(), String> {
    if !Path::new("/usr/bin/bluetoothctl").exists() {
        say("Bluetooth einrichten: bluez installieren");
        let pk = ["bluez", "bluez-utils", "pipewire-audio"];
        let ok = root_cmd(&[&["pacman", "-S", "--noconfirm", "--needed"][..], &pk].concat()) || root_cmd(&[&["pacman", "-Syu", "--noconfirm", "--needed"][..], &pk].concat());
        if !ok {
            return Err("bluez ließ sich nicht installieren (Internet?)".into());
        }
    }
    let sock = BT_BUS.trim_start_matches("unix:path=");
    if std::os::unix::net::UnixStream::connect(sock).is_err() {
        let _ = std::fs::create_dir_all(BT_DIR);
        let _ = std::fs::remove_file(sock);
        if !Path::new("/etc/machine-id").exists() {
            root_cmd(&["dbus-uuidgen", "--ensure=/etc/machine-id"]);
        }
        spawn_root_daemon("/usr/bin/dbus-daemon", &["--system", "--nofork", "--nopidfile", &format!("--address={BT_BUS}")]);
        for _ in 0..50 {
            if std::os::unix::net::UnixStream::connect(sock).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if !proc_running("bluetoothd") {
        spawn_root_daemon("/usr/lib/bluetooth/bluetoothd", &["-n"]);
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if bt_ctl(&["show"]).0 {
                break;
            }
        }
    }
    Ok(())
}

/// bluetoothctl ausführen: (Erfolg, Ausgabe ohne Farbcodes)
fn bt_ctl(args: &[&str]) -> (bool, String) {
    let out = Command::new("/usr/bin/bluetoothctl").args(args).env_clear().env("PATH", "/usr/bin").env("DBUS_SYSTEM_BUS_ADDRESS", BT_BUS).stdin(std::process::Stdio::null()).output();
    let Ok(o) = out else { return (false, String::new()) };
    let mut t = String::from_utf8_lossy(&o.stdout).into_owned();
    t.push_str(&String::from_utf8_lossy(&o.stderr));
    // ANSI-Farben und Prompt-Reste entfernen
    let mut clean = String::new();
    let mut esc = false;
    for ch in t.chars() {
        match ch {
            '\x1b' => esc = true,
            c if esc => {
                if c.is_ascii_alphabetic() {
                    esc = false;
                }
            }
            '\x01' | '\x02' | '\r' => {}
            c => clean.push(c),
        }
    }
    let ok = o.status.success() && !clean.contains("not available") && !clean.contains("Failed") && !clean.contains("No default controller");
    (ok, clean)
}

/// Bluetooth-Funk freigeben, falls per rfkill gesperrt (nur die Software-Sperre)
fn bt_unblock() {
    let Ok(rd) = std::fs::read_dir("/sys/class/rfkill") else { return };
    for e in rd.flatten() {
        if std::fs::read_to_string(e.path().join("type")).map(|t| t.trim() == "bluetooth").unwrap_or(false) {
            let _ = std::fs::write(e.path().join("soft"), "0");
        }
    }
}

fn bt_macs(filter: &str) -> Vec<(String, String)> {
    let args: Vec<&str> = if filter.is_empty() { vec!["devices"] } else { vec!["devices", filter] };
    bt_ctl(&args)
        .1
        .lines()
        .filter_map(|l| {
            let r = l.trim().strip_prefix("Device ")?;
            let (mac, name) = r.split_once(' ').unwrap_or((r, ""));
            (mac.len() == 17).then(|| (mac.to_string(), name.trim().to_string()))
        })
        .collect()
}

fn valid_mac(m: &str) -> bool {
    m.len() == 17 && m.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_hexdigit() })
}

/// Merker: Bluetooth wurde in den Einstellungen ausgeschaltet (gilt auch nach dem Neustart)
const BT_OFF: &str = "/var/lib/bluetooth/lucent-aus";

/// Ja/Nein-Angabe und Geräteart aus `bluetoothctl info`
fn bt_info(mac: &str) -> (bool, bool, String) {
    parse_bt_info(&bt_ctl(&["info", mac]).1)
}

fn parse_bt_info(t: &str) -> (bool, bool, String) {
    let get = |k: &str| t.lines().find_map(|l| l.trim().strip_prefix(k)).map(|v| v.trim().to_string()).unwrap_or_default();
    (get("Paired:") == "yes", get("Bonded:") == "yes", get("Icon:"))
}

/// Adressen der Bluetooth-Geräte, von denen der Kernel Eingaben bekommt (Kleinbuchstaben)
fn bt_inputs(devices: &str) -> Vec<String> {
    devices.lines().filter_map(|l| l.strip_prefix("U: Uniq=")).map(|u| u.trim().to_lowercase()).filter(|u| u.len() == 17).collect()
}

/// Zustand für die Einstellungen ausgeben:
/// geraet=MAC, gekoppelt, verbunden, Schlüssel gespeichert, liefert Eingaben, Art, Name
fn bt_status() {
    let (_, show) = bt_ctl(&["show"]);
    println!("strom={}", if show.lines().any(|l| l.trim() == "Powered: yes") { 1 } else { 0 });
    let connected = bt_macs("Connected");
    let inputs = bt_inputs(&std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default());
    for (mac, name) in bt_macs("") {
        let c = connected.iter().any(|d| d.0 == mac);
        let (p, b, icon) = bt_info(&mac);
        // Namenlose Geräte (nur Adresse) sind beim Suchen nur Rauschen
        if !p && (name.is_empty() || name.replace('-', ":") == mac) {
            continue;
        }
        let i = inputs.contains(&mac.to_lowercase());
        println!("geraet={mac}\t{}\t{}\t{}\t{}\t{icon}\t{name}", p as u8, c as u8, b as u8, i as u8);
    }
}

#[cfg(test)]
mod bt_tests {
    #[test]
    fn info_und_eingaben_lesen() {
        let t = "Device AA:BB:CC:DD:EE:FF (public)\n\tName: DualSense\n\tIcon: input-gaming\n\tPaired: yes\n\tBonded: no\n";
        assert_eq!(super::parse_bt_info(t), (true, false, "input-gaming".to_string()));
        assert_eq!(super::bt_inputs("U: Uniq=\nU: Uniq=AA:bb:CC:DD:EE:FF\n"), vec!["aa:bb:cc:dd:ee:ff".to_string()]);
    }

    #[test]
    fn gespeicherte_kopplung() {
        let d = std::env::temp_dir().join(format!("lucent-bt-{}", std::process::id()));
        let dev = d.join("11:22:33:44:55:66/AA:BB:CC:DD:EE:FF");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("info"), "[General]\nName=x\n").unwrap();
        assert!(!super::bt_has_bonds(&d));
        std::fs::write(dev.join("info"), "[General]\nName=x\n\n[LinkKey]\nKey=00\n").unwrap();
        assert!(super::bt_has_bonds(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Sind Geräte dauerhaft gekoppelt (Schlüssel auf der Platte)?
fn bt_has_bonds(dir: &Path) -> bool {
    let sub = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    sub(dir).iter().flat_map(|a| sub(a)).any(|d| std::fs::read_to_string(d.join("info")).map(|t| t.contains("[LinkKey]") || t.contains("LongTermKey]")).unwrap_or(false))
}

/// Angemeldeter Koppel-Helfer („Agent“). BlueZ speichert Schlüssel nur dauerhaft, solange
/// einer da ist – ohne gespeicherten Schlüssel gilt ein Controller als verbunden, seine
/// Eingaben werden aber abgelehnt. Er muss also vor dem Koppeln stehen und bis danach bleiben.
struct BtAgent(std::process::Child);

impl BtAgent {
    fn start() -> Option<BtAgent> {
        use std::io::Write;
        let mut c = Command::new("/usr/bin/bluetoothctl");
        c.args(["--agent", "NoInputNoOutput"]).env_clear().env("PATH", "/usr/bin").env("DBUS_SYSTEM_BUS_ADDRESS", BT_BUS);
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let mut a = BtAgent(c.spawn().ok()?);
        for i in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if bt_ctl(&["show"]).1.lines().any(|l| l.trim() == "Pairable: yes") {
                return Some(a);
            }
            if i % 8 == 3 {
                if let Some(w) = a.0.stdin.as_mut() {
                    let _ = w.write_all(b"default-agent\npairable on\n");
                    let _ = w.flush();
                }
            }
        }
        None
    }
}

impl Drop for BtAgent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Dauerhaft koppeln, merken und verbinden
fn bt_pair(mac: &str) -> Result<(), String> {
    let last = |out: &str| out.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    let _agent = BtAgent::start().ok_or("Koppeln geht nicht: Bluetooth-Dienst nimmt keine Kopplung an")?;
    let (paired, bonded, _) = bt_info(mac);
    if paired && !bonded {
        // Nur halb gekoppelt (Schlüssel nicht gespeichert): ganz von vorn
        bt_ctl(&["remove", mac]);
    }
    if !(paired && bonded) {
        // BlueZ vergisst gefundene Geräte nach kurzer Zeit: nötigenfalls erneut suchen
        let known = || bt_macs("").iter().any(|d| d.0.eq_ignore_ascii_case(mac));
        if !known() {
            let mut scan = Command::new("/usr/bin/bluetoothctl");
            scan.args(["--timeout", "25", "scan", "on"]).env_clear().env("PATH", "/usr/bin").env("DBUS_SYSTEM_BUS_ADDRESS", BT_BUS);
            scan.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            let mut scan = scan.spawn().map_err(|e| e.to_string())?;
            for _ in 0..48 {
                if known() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            let _ = scan.kill();
            let _ = scan.wait();
            if !known() {
                return Err("Gerät nicht gefunden – Kopplungsmodus einschalten (PS5-Controller: Create + PS halten, bis das Licht schnell blinkt)".into());
            }
        }
        let (ok, out) = bt_ctl(&["--agent", "NoInputNoOutput", "--timeout", "30", "pair", mac]);
        let (paired, bonded, _) = bt_info(mac);
        if !paired {
            return Err(format!("Koppeln fehlgeschlagen – ist das Gerät im Kopplungsmodus? ({})", if ok { "keine Antwort".into() } else { last(&out) }));
        }
        if !bonded {
            bt_ctl(&["remove", mac]);
            return Err("Kopplung wurde nicht dauerhaft gespeichert – bitte noch einmal koppeln".into());
        }
    }
    // Vertrauen: danach darf sich das Gerät von selbst verbinden (Taste am Controller)
    bt_ctl(&["trust", mac]);
    bt_connect(mac)
}

fn bt_connect(mac: &str) -> Result<(), String> {
    let up = || bt_macs("Connected").iter().any(|d| d.0.eq_ignore_ascii_case(mac));
    if !up() {
        let (ok, _) = bt_ctl(&["--timeout", "20", "connect", mac]);
        if !ok && !up() {
            return Err("Verbinden fehlgeschlagen – Gerät einschalten (Controller: PS- bzw. Home-Taste drücken) und erneut versuchen".into());
        }
    }
    Ok(())
}

fn bt_command(rest: &[String]) {
    let sub = rest.first().map(String::as_str).unwrap_or("status");
    // Beim Anmelden: nur wenn schon Geräte gekoppelt sind, dann verbinden sie sich von selbst
    if sub == "bereit" {
        if Path::new("/usr/bin/bluetoothctl").exists() && !Path::new(BT_OFF).exists() && bt_has_bonds(Path::new("/var/lib/bluetooth")) {
            for _ in 0..40 {
                if bt_adapter() {
                    bt_unblock();
                    let _ = bt_services();
                    bt_ctl(&["power", "on"]);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
        return;
    }
    // Für den Systemtest (dort gibt es keinen Funkchip)
    if sub == "dienste" {
        if let Err(e) = bt_services() {
            die(&e);
        }
        return;
    }
    if !bt_adapter() {
        println!("adapter=0");
        return;
    }
    let fresh = !proc_running("bluetoothd");
    if let Err(e) = bt_services() {
        die(&e);
    }
    if fresh && Path::new(BT_OFF).exists() {
        bt_ctl(&["power", "off"]);
    }
    let mac = rest.get(1).map(String::as_str).unwrap_or("");
    if !matches!(sub, "status" | "an" | "aus" | "suchen") && !valid_mac(mac) {
        die("ungültige Geräteadresse");
    }
    let power_on = || {
        let _ = std::fs::remove_file(BT_OFF);
        bt_unblock();
        bt_ctl(&["power", "on"])
    };
    match sub {
        "status" => {}
        "an" | "aus" => {
            let (ok, out) = if sub == "an" {
                power_on()
            } else {
                let _ = std::fs::write(BT_OFF, "");
                bt_ctl(&["power", "off"])
            };
            if !ok {
                die(&format!("Schalten fehlgeschlagen: {}", out.lines().last().unwrap_or("").trim()));
            }
        }
        "suchen" => {
            power_on();
            bt_ctl(&["--timeout", "10", "scan", "on"]);
        }
        "koppeln" | "verbinden" => {
            power_on();
            // Alte, nur halb gespeicherte Kopplungen beim Verbinden gleich reparieren
            let (_, bonded, _) = bt_info(mac);
            if let Err(e) = if sub == "koppeln" || !bonded { bt_pair(mac) } else { bt_connect(mac) } {
                die(&e);
            }
            // Das Eingabegerät erscheint erst einen Moment nach der Verbindung
            if bt_info(mac).2.starts_with("input-") {
                for _ in 0..20 {
                    if bt_inputs(&std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default()).contains(&mac.to_lowercase()) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
        "trennen" => {
            bt_ctl(&["disconnect", mac]);
        }
        "entfernen" => {
            bt_ctl(&["remove", mac]);
        }
        _ => die("bt: status | an | aus | suchen | koppeln MAC | verbinden MAC | trennen MAC | entfernen MAC"),
    }
    println!("adapter=1");
    bt_status();
}

/// Steam in einem Xwayland-Fenster starten und warten, bis es beendet ist
fn steam_run(u: &User, args: &[String]) -> i32 {
    // Neue Shell: X11 ohne Kasten (rootless) – jedes Steam-Fenster ein eigenes Fenster
    if let Some(disp) = std::env::var("DISPLAY").ok().filter(|d| d.strip_prefix(':').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))) {
        if Path::new(&format!("/tmp/.X11-unix/X{}", &disp[1..])).exists() {
            session_services(u);
            let mut c = Command::new("/usr/bin/steam");
            c.args(args);
            as_user(&mut c, u);
            c.env("DISPLAY", &disp).env_remove("WAYLAND_DISPLAY");
            c.env("SDL_VIDEODRIVER", "x11").env("GDK_BACKEND", "x11").env("QT_QPA_PLATFORM", "xcb").env("XDG_SESSION_TYPE", "x11").env_remove("ELECTRON_OZONE_PLATFORM_HINT");
            return run(&mut c).code().unwrap_or(1);
        }
    }
    // Ältere Shell: eigenes Xwayland-Fenster („rootful“)
    let n = (1..32).find(|n| !Path::new(&format!("/tmp/.X11-unix/X{n}")).exists() && !Path::new(&format!("/tmp/.X{n}-lock")).exists()).unwrap_or(9);
    let (sw, sh) = screen_size();
    let geo = format!("{}x{}", sw * 9 / 10, sh * 85 / 100);
    let disp = format!(":{n}");
    session_services(u);
    let mut x = Command::new("/usr/bin/Xwayland");
    x.args([disp.as_str(), "-geometry", &geo, "-shm", "-noreset", "-nolisten", "tcp"]);
    x.stdin(std::process::Stdio::null());
    as_user(&mut x, u);
    let mut xw = x.spawn().unwrap_or_else(|e| die(&format!("Xwayland: {e}")));
    let sock = format!("/tmp/.X11-unix/X{n}");
    for _ in 0..100 {
        if Path::new(&sock).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut c = Command::new("/usr/bin/steam");
    c.args(args);
    as_user(&mut c, u);
    // Alles in Steam (auch Spiele) soll X11 im Steam-Fenster nutzen
    c.env("DISPLAY", &disp).env_remove("WAYLAND_DISPLAY");
    c.env("SDL_VIDEODRIVER", "x11").env("GDK_BACKEND", "x11").env("QT_QPA_PLATFORM", "xcb").env("XDG_SESSION_TYPE", "x11").env_remove("ELECTRON_OZONE_PLATFORM_HINT");
    let code = run(&mut c).code().unwrap_or(1);
    // Steam beendet sich (der Hauptprozess kehrt sofort zurück, wenn Steam schon lief)
    let _ = xw.wait();
    code
}

fn help() {
    println!(
        "lucent-box – Apps aus Arch Linux\n\n\
         \x20 lucent-box einrichten        Arch-Container anlegen (einmalig, ~1 GB)\n\
         \x20 lucent-box pacman ARGS…      Pakete verwalten, z. B. pacman -S firefox\n\
         \x20 lucent-box yay ARGS…         dasselbe mit dem AUR, z. B. yay -S spotify\n\
         \x20 lucent-box run PROGRAMM…     Programm aus dem Container starten\n\
         \x20 lucent-box shell             Kommandozeile im Container\n\
         \x20 lucent-box apps              Startmenü-Einträge neu erzeugen\n\
         \x20 lucent-box steam            Steam einrichten (einmalig) und starten\n\
         \x20 lucent-box browser [ADRESSE]  Browser einrichten (einmalig) und starten\n\
         \x20 lucent-box icloud           iCloud Drive einrichten (Anmeldung im Terminal)\n\
         \x20 lucent-box bericht          Bericht für die Fehlersuche (Bericht.txt im eigenen Ordner)\n\
         \x20 lucent-box bt status        Bluetooth (an, aus, suchen, koppeln/verbinden/trennen/entfernen MAC)\n\
         \x20 lucent-box laufwerk liste    Laufwerke und Partitionen (ändern: App „Laufwerke“)\n\n\
         Für die Einstellungen (Passwort als erste Zeile auf stdin):\n\
         \x20 lucent-box suche BEGRIFF…   Pakete suchen (Name, Version, installiert, Text)\n\
         \x20 lucent-box installieren PAKET…\n\
         \x20 lucent-box aktualisieren        (alle Apps, wie pacman -Syu)\n\
         \x20 lucent-box entfernen PAKET…"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if cfg!(target_arch = "aarch64") {
        die("Apps aus dem Arch-Container gibt es nur auf PCs mit Intel/AMD-Prozessor (x86_64)");
    }
    let Some(cmd) = args.first().cloned() else {
        help();
        return;
    };
    if matches!(cmd.as_str(), "hilfe" | "help" | "-h" | "--help") {
        help();
        return;
    }
    if lsys::geteuid() != 0 {
        die("braucht Root-Rechte zum Einhängen (Datei muss setuid root sein)");
    }
    let root = ROOT;
    let apps = APPS;
    let here = std::env::current_dir().ok();
    back_to_host();
    let u = caller();
    if cmd == "aussen" {
        outside(&u, here, &args[1..]);
    }
    // Ganz root werden (auch die reale ID): Shells wie bash geben sonst die Rechte ab.
    // Programme für den Benutzer wechseln vor dem Start ausdrücklich zu ihm (as_user).
    if lsys::setgid(0).is_err() || lsys::setuid(0).is_err() {
        die("Root-Rechte lassen sich nicht übernehmen");
    }
    let rest: Vec<String> = args[1..].to_vec();
    // Steam aus dem Startmenü, aber noch nicht eingerichtet: im Terminal einrichten
    // (sudo braucht dort das Passwort). Das Terminal läuft als Benutzer, nicht als root.
    if cmd == "steam" && !steam_installed(root) && !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let mut t = Command::new("/bin/lucent-term");
        t.args(["-e", "/bin/lucent-box", "steam"]).uid(u.uid).gid(u.gid);
        let e = t.exec();
        die(&format!("Terminal: {e}"));
    }
    if cmd == "browser" && !browser_installed(root) && !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let mut t = Command::new("/bin/lucent-term");
        t.args(["-e", "/bin/lucent-box", "browser"]).args(&rest).uid(u.uid).gid(u.gid);
        let e = t.exec();
        die(&format!("Terminal: {e}"));
    }
    // iCloud einrichten aus „Dateien“: auch das braucht ein Terminal
    if cmd == "icloud" && !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let mut t = Command::new("/bin/lucent-term");
        t.args(["-e", "/bin/lucent-box", "icloud"]).uid(u.uid).gid(u.gid);
        let e = t.exec();
        die(&format!("Terminal: {e}"));
    }
    match cmd.as_str() {
        "einrichten" | "setup" => setup(root, apps, &u),
        "icloud" => {
            if !ready(root) {
                say("Zuerst wird der Arch-Container eingerichtet (einmalig, ~1 GB)");
                let st = Command::new("/bin/lucent-box").arg("einrichten").uid(u.uid).status();
                if !st.map(|s| s.success()).unwrap_or(false) {
                    die("Einrichten fehlgeschlagen");
                }
            }
            enter(root, apps);
            sync_password(&u);
            icloud_setup(&u);
        }
        "bericht" => {
            if !ready(root) {
                die("noch nicht eingerichtet (lucent-box einrichten)");
            }
            enter(root, apps);
            let mut c = Command::new("bash");
            c.args(["-c", REPORT]).stdin(std::process::Stdio::null());
            as_user(&mut c, &u);
            c.stdout(std::process::Stdio::piped());
            say("Bericht wird erstellt – dauert höchstens ein paar Minuten");
            let mut child = c.spawn().unwrap_or_else(|e| die(&format!("bash: {e}")));
            // Zeile für Zeile zeigen und zugleich speichern (als Benutzer, siehe app_log)
            let mut w = Command::new("tee");
            w.arg(format!("{}/Bericht.txt", u.home)).stdin(std::process::Stdio::piped());
            as_user(&mut w, &u);
            let mut tee = w.spawn().unwrap_or_else(|e| die(&format!("tee: {e}")));
            if let (Some(out), Some(mut to)) = (child.stdout.take(), tee.stdin.take()) {
                use std::io::{BufRead, Write};
                for part in std::io::BufReader::new(out).split(b'\n').map_while(Result::ok) {
                    let l = String::from_utf8_lossy(&part);
                    if harmless(&l) {
                        let _ = writeln!(to, "{l}");
                    }
                }
            }
            let _ = child.wait();
            let _ = tee.wait();
            say("Gespeichert als Bericht.txt im eigenen Ordner (Dateien)");
        }
        "bt" => {
            if !ready(root) {
                die("Bluetooth braucht den Arch-Container (Einstellungen → Apps → Einrichten)");
            }
            enter(root, apps);
            bt_command(&rest);
        }
        // Aus „Dateien“: still einhängen, wenn schon eingerichtet
        "icloud-einhaengen" => {
            if icloud_mounted(&u) {
                return;
            }
            if !ready(root) || !icloud_configured(&u) {
                die("iCloud ist noch nicht eingerichtet");
            }
            enter(root, apps);
            if let Err(e) = icloud_mount(&u) {
                die(&e);
            }
        }
        "flathub" => std::process::exit(flathub_command(root, apps, &u, &rest)),
        "design" => std::process::exit(design_command(root, apps, &u, &rest)),
        "laufwerk" => {
            if !ready(root) {
                die("Laufwerke einrichten braucht den Arch-Container (Einstellungen → Apps → Einrichten)");
            }
            if rest.first().map(String::as_str) != Some("liste") {
                authorize();
            }
            enter(root, apps);
            if let Err(e) = disks::command(&rest, (u.uid, u.gid)) {
                die(&e);
            }
        }
        // theme dark|light [GTK-Thema] [Symbolthema] („-“ = nie gewählt, „Adwaita“ = Standard)
        "theme" => {
            if !ready(root) {
                return;
            }
            let scheme = if rest.first().is_some_and(|s| s == "light") { "light" } else { "dark" };
            let pick = |i: usize| rest.get(i).map(String::as_str).filter(|s| plain_name(s)).unwrap_or("-");
            let (gtk, icons) = (pick(1), pick(2));
            enter(root, apps);
            session_services(&u);
            let code = design_script(&u, &["anwenden", scheme, gtk, icons]);
            // Startmenü und Dock: Symbole aus dem Thema, sobald es sich ändert
            let mark = Path::new(INSIDE_APPS).join(".symbole");
            let want = if matches!(icons, "-" | "Adwaita") { String::new() } else { format!("{icons}\n{}", u.home) };
            if std::fs::read_to_string(&mark).unwrap_or_default() != want {
                let _ = if want.is_empty() { std::fs::remove_file(&mark) } else { std::fs::write(&mark, &want) };
                export_apps("/", INSIDE_APPS);
                // Jetzt liegen die Bilder bereit: Leiste, Dateien und Einstellungen neu zeichnen
                design_script(&u, &["melden"]);
            }
            std::process::exit(code);
        }
        "ton" => std::process::exit(sound_command(root, apps, &u, &rest)),
        "apps" => {
            if !ready(root) {
                die("noch nicht eingerichtet (lucent-box einrichten)");
            }
            // Nach einem Systemupdate einmal neu erzeugen („--neu“, von der Shell beim Start)
            let build = std::fs::read_to_string("/etc/os-release").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("BUILD_ID=").map(String::from))).unwrap_or_default();
            let mark = format!("{apps}/.stand");
            if rest.first().is_some_and(|a| a == "--neu") && std::fs::read_to_string(&mark).is_ok_and(|s| s == build) {
                return;
            }
            let _ = std::fs::write(&mark, build);
            enter(root, apps);
            if rest.first().is_some_and(|a| a == "--spiele") && std::fs::read_to_string(format!("{INSIDE_APPS}/{SEEN_GAMES}")).is_ok_and(|s| s == format!("{:?}", games_with_icons("/"))) {
                return;
            }
            export_apps("/", INSIDE_APPS);
        }
        "suche" | "installieren" | "entfernen" | "aktualisieren" => {
            if !ready(root) {
                die("noch nicht eingerichtet – zuerst: lucent-box einrichten");
            }
            if cmd == "aktualisieren" {
                authorize();
            } else if cmd != "suche" {
                check_pkgs(&rest);
                authorize();
            }
            enter(root, apps);
            if cmd == "suche" {
                search(&u, &rest);
                search_aur(&rest);
                return;
            }
            sync_password(&u);
            enable_multilib();
            let mut c = Command::new("pacman");
            if cmd == "aktualisieren" {
                // Wie „pacman -Syu“: alle Apps im Container auf den neuesten Stand
                c.args(["-Syu", "--noconfirm", "--noprogressbar", "--color", "never"]);
            } else if cmd == "installieren" {
                // Was nicht in den offiziellen Quellen liegt, kommt aus dem AUR (yay baut es)
                c.args(["-Syu", "--noconfirm", "--needed", "--noprogressbar", "--color", "never"]);
                let st = run(Command::new("pacman").args(["-Sy", "--noprogressbar"]).env_clear().env("PATH", "/usr/bin"));
                if !st.success() {
                    die("Paketlisten lassen sich nicht laden – Internet da?");
                }
                let (repo, aur): (Vec<String>, Vec<String>) = rest.iter().cloned().partition(|p| {
                    Command::new("pacman").args(["-Sp", "--print-format", "%n", p]).env_clear().env("PATH", "/usr/bin").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
                });
                if !aur.is_empty() {
                    let st = run(c.args(TOOLS).args(&repo).env_clear().env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin").env("LANG", "de_DE.UTF-8"));
                    let code = if st.success() { install_aur(&u, &aur) } else { st.code().unwrap_or(1) };
                    java_for_prism();
                    export_apps("/", INSIDE_APPS);
                    std::process::exit(code);
                }
            } else {
                c.args(["-Rns", "--noconfirm", "--noprogressbar", "--color", "never"]);
            }
            if cmd != "entfernen" {
                c.args(TOOLS);
            }
            c.args(&rest).env_clear().env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin").env("LANG", "de_DE.UTF-8");
            let st = run(&mut c);
            if cmd == "aktualisieren" && st.success() && !aur_update(&u).success() {
                say("Pakete aus dem AUR ließen sich nicht alle aktualisieren");
            }
            java_for_prism();
            export_apps("/", INSIDE_APPS);
            std::process::exit(st.code().unwrap_or(1));
        }
        "steam" => {
            if !ready(root) {
                say("Zuerst wird der Arch-Container eingerichtet (einmalig, ~1 GB)");
                // Danach geht es mit Steam weiter
                let st = Command::new("/bin/lucent-box").arg("einrichten").uid(u.uid).status();
                if !st.map(|s| s.success()).unwrap_or(false) {
                    die("Einrichten fehlgeschlagen");
                }
            }
            let fresh = !steam_installed(root);
            enter(root, apps);
            sync_password(&u);
            if fresh {
                steam_setup(&u);
                say("Fertig – Steam startet jetzt. Ab dem nächsten Mal direkt über das Startmenü.");
            }
            std::process::exit(steam_run(&u, &rest));
        }
        "browser" => {
            if !ready(root) {
                say("Zuerst wird der Arch-Container eingerichtet (einmalig, ~1 GB)");
                let st = Command::new("/bin/lucent-box").arg("einrichten").uid(u.uid).status();
                if !st.map(|s| s.success()).unwrap_or(false) {
                    die("Einrichten fehlgeschlagen");
                }
            }
            let fresh = !browser_installed(root);
            enter(root, apps);
            sync_password(&u);
            if fresh {
                browser_setup(&u);
                say("Fertig – der Browser startet jetzt. Ab dem nächsten Mal direkt über das Startmenü.");
            }
            session_services(&u);
            let mut c = Command::new("/usr/local/bin/lucent-browser");
            c.args(&rest);
            as_user(&mut c, &u);
            let e = c.exec();
            die(&format!("Browser: {e}"));
        }
        "pacman" | "yay" | "run" | "shell" => {
            if !ready(root) {
                die("noch nicht eingerichtet – zuerst: lucent-box einrichten");
            }
            if cmd == "run" && rest.is_empty() {
                die("welches Programm? (lucent-box run firefox)");
            }
            enter(root, apps);
            sync_password(&u);
            let mut c = match cmd.as_str() {
                "pacman" => {
                    let mut c = Command::new("sudo");
                    c.arg("pacman").args(&rest);
                    c
                }
                "yay" => {
                    let mut c = Command::new("yay");
                    c.args(&rest);
                    c
                }
                "shell" => {
                    let mut c = Command::new("bash");
                    if rest.is_empty() {
                        c.args(["--rcfile", "/etc/vitreos.bashrc", "-i"]);
                    } else {
                        c.args(&rest);
                    }
                    c
                }
                _ => {
                    let mut c = Command::new(&rest[0]);
                    c.args(&rest[1..]);
                    c
                }
            };
            as_user(&mut c, &u);
            // Das Hilfsprogramm der Oberfläche braucht keine Dienste und soll sofort da sein
            if (cmd == "run" || cmd == "shell") && rest.first().map(String::as_str) != Some("lucent-gpu") {
                session_services(&u);
            }
            if cmd == "run" || cmd == "shell" {
                // Im Ordner bleiben, aus dem aufgerufen wurde (soweit ihn der Container auch hat)
                if let Some(d) = here.filter(|d| d.starts_with("/home") && d.is_dir()) {
                    c.current_dir(d);
                }
                // Programm ersetzt lucent-box (keine Rechte mehr übrig)
                let e = c.exec();
                die(&format!("{}: {e}", rest.first().map(String::as_str).unwrap_or("bash")));
            }
            let st = run(&mut c);
            if cmd == "pacman" || cmd == "yay" {
                java_for_prism();
                export_apps("/", INSIDE_APPS);
            }
            std::process::exit(st.code().unwrap_or(1));
        }
        _ => {
            eprintln!("lucent-box: unbekannter Befehl „{cmd}“\n");
            help();
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod design_tests {
    use super::*;

    #[test]
    fn katalog_ist_vollstaendig() {
        let all = designs();
        assert!(all.iter().any(|d| d.id == "papirus") && all.iter().any(|d| d.id == "suru-aspromauros"));
        for d in &all {
            assert!(matches!(d.art.as_str(), "symbole" | "design"), "{}", d.id);
            assert!(d.url.is_empty() || d.url.starts_with("https://"), "{}", d.id);
            for dir in d.dirs.split(',').filter(|x| !x.is_empty()) {
                assert!(plain_name(dir), "{dir}");
            }
            for dep in d.get("braucht").split(',').filter(|x| !x.is_empty()) {
                assert!(all.iter().any(|x| x.id == dep), "{} braucht {dep}", d.id);
            }
            // Was ein Design einstellt, muss es selbst oder über „braucht“ mitbringen
            let mut have: Vec<&str> = d.dirs.split(',').collect();
            for dep in d.get("braucht").split(',') {
                if let Some(x) = all.iter().find(|x| x.id == dep) {
                    have.extend(x.dirs.split(','));
                }
            }
            for k in ["dunkel", "hell", "symbole", "symbole-hell"] {
                let v = d.get(k);
                // VitreOS Mono entsteht auf dem Gerät selbst und muss nicht geladen werden
                let own = v == lucent_ui::pack::MONO || v == lucent_ui::pack::MONO_DARK;
                assert!(v.is_empty() || own || have.contains(&v), "{}: {k}={v}", d.id);
            }
        }
    }

    #[test]
    fn namen_pruefen() {
        for n in ["Papirus-Dark", "Suru++-Asprómauros", "catppuccin-mocha-mauve-standard+default"] {
            assert!(plain_name(n), "{n}");
        }
        for n in ["", "-", ".hidden", "../etc", "a/b", "mit leer", "-x"] {
            assert!(!plain_name(n), "{n}");
        }
    }

    #[test]
    fn app_ordner_eines_themas() {
        let v = IconTheme::sections("[Icon Theme]\nName=X\nDirectories=16x16/apps,48x48/apps,scalable/apps,symbolic/apps,64x64/places\n\n[16x16/apps]\nSize=16\nContext=Applications\n\n[48x48/apps]\nSize=48\nContext=Applications\n\n[scalable/apps]\nSize=64\nType=Scalable\nContext=Applications\n\n[symbolic/apps]\nSize=16\nType=Scalable\nContext=Applications\n\n[64x64/places]\nSize=64\nContext=Places\n\n[../../etc]\nSize=64\n");
        let apps: Vec<&str> = v.iter().filter(|d| d.apps && !d.symbolic).map(|d| d.path.as_str()).collect();
        assert_eq!(apps, ["scalable/apps", "48x48/apps", "16x16/apps"]);
        assert!(v.iter().any(|d| d.path == "64x64/places") && !v.iter().any(|d| d.path.contains("..")));
    }

    #[test]
    fn namen_fuer_symbolthemen() {
        let n = |i: &str, id: &str, c: &str, e: &str| icon_names(i, id, c, e);
        assert!(n("com.spotify.Client", "com.spotify.Client", "spotify", "x").iter().any(|x| x == "spotify-client"));
        assert!(n("app.zen_browser.zen", "app.zen_browser.zen", "", "").iter().any(|x| x == "zen-browser"));
        assert!(n("/opt/Obsidian/icon.png", "obsidian", "", "/usr/bin/obsidian").iter().any(|x| x == "obsidian"));
        // Nichtssagendes darf kein fremdes Symbol treffen
        let v = n("/opt/x/icon.png", "ai-cockpit", "", "python3 /opt/x/start.py");
        assert_eq!(v, ["ai-cockpit"]);
    }

    /// Nur, wo Papirus im System liegt (Arch-Container)
    #[test]
    fn symbol_aus_papirus() {
        let home = std::env::var("HOME").unwrap_or_default();
        if !Path::new("/usr/share/icons/Papirus-Dark/index.theme").exists() || !home.starts_with("/home/") {
            return;
        }
        let out = std::env::temp_dir().join(format!("symbole-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join(".symbole"), format!("Papirus-Dark\n{home}")).unwrap();
        let t = IconTheme::load(out.to_str().unwrap()).unwrap();
        let f = t.app(&["firefox"]).unwrap();
        assert!(f.ends_with("firefox.svg") && !f.contains("/16x16/"), "{f}");
        assert!(t.app(&["../../etc/passwd"]).is_none());
        let _ = std::fs::remove_dir_all(&out);
    }

    /// Kontaktabzug aller Symbole: LUCENT_ABZUG=datei.png, echte Bilder aus Papirus und den Apps hier
    #[test]
    fn eigenes_paket_bauen() {
        let base = std::env::temp_dir().join(format!("mono-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let mut apps = Vec::new();
        for (id, icon) in [("steam", "steam"), ("discord", "discord"), ("obsidian", "obsidian")] {
            if let Some(p) = find_icon("/", icon) {
                apps.push((id.to_string(), p));
            }
        }
        export_mono(base.to_str().unwrap(), &apps);
        let dir = base.join(pack::MONO);
        assert!(dir.join("scalable/places/folder.svg").is_file() && base.join(pack::MONO_DARK).join("index.theme").is_file());
        for (id, _) in &apps {
            assert!(dir.join(format!("128x128/apps/{id}.png")).is_file(), "{id}");
        }
        // Jedes SVG muss sich zeichnen lassen
        if Path::new("/usr/bin/rsvg-convert").exists() {
            for f in ["places/folder", "devices/drive-harddisk", "status/audio-volume-muted", "actions/edit-find"] {
                assert!(svg_png(dir.join(format!("scalable/{f}.svg")).to_str().unwrap()).is_some_and(|d| lucent_ui::png::decode(&d).is_some()), "{f}");
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Neue App und ausgetauschtes Symbol: Das Paket zieht beide Male nach
    #[test]
    fn eigenes_paket_zieht_nach() {
        let base = std::env::temp_dir().join(format!("mono-neu-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let b = base.to_str().unwrap();
        let icon = |n: &str, size: u32| {
            let at = |x: u32, y: u32| if x > size / 4 && y > size / 3 { 0xFFFF_2020u32 } else { 0 };
            let px: Vec<u32> = (0..size * size).map(|i| at(i % size, i / size)).collect();
            let p = base.join(n);
            std::fs::write(&p, lucent_ui::png::encode(&lucent_ui::Image { w: size as i32, h: size as i32, px })).unwrap();
            (n.trim_end_matches(".png").to_string(), p.to_string_lossy().into_owned())
        };
        let out = |n: &str| std::fs::read(base.join(pack::MONO).join(format!("128x128/apps/{n}.png"))).ok();
        let a = icon("alt.png", 64);
        export_mono(b, &[a.clone()]);
        let first = out("alt").unwrap();
        assert!(out("neu").is_none());
        export_mono(b, &[a.clone(), icon("neu.png", 48)]);
        assert!(out("neu").is_some());
        icon("alt.png", 100);
        export_mono(b, &[a]);
        assert_ne!(out("alt").unwrap(), first);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Nie etwas gewählt („-“): Von Hand eingestellte Symbole überstehen den Start der Shell
    #[test]
    fn eigene_einstellung_bleibt() {
        let home = std::env::temp_dir().join(format!("anwenden-{}", std::process::id()));
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // Attrappen: Der Test darf die echte Sitzung nicht umstellen
        for p in ["gsettings", "flatpak"] {
            std::fs::write(bin.join(p), "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(bin.join(p), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let ini = home.join(".config/gtk-3.0/settings.ini");
        std::fs::create_dir_all(ini.parent().unwrap()).unwrap();
        std::fs::write(&ini, "[Settings]\ngtk-icon-theme-name=Papirus-Dark\n").unwrap();
        let go = |a: [&str; 3]| {
            let ok = Command::new("sh").args(["-c", DESIGN, "design", "anwenden"]).args(a).env("HOME", &home).env("PATH", format!("{}:/usr/bin:/bin", bin.display())).status().unwrap().success();
            assert!(ok);
            std::fs::read_to_string(&ini).unwrap()
        };
        assert!(go(["dark", "-", "-"]).contains("gtk-icon-theme-name=Papirus-Dark"));
        assert!(!home.join(".config/kdeglobals").exists());
        assert!(go(["dark", "-", "kora"]).contains("gtk-icon-theme-name=kora"));
        assert!(!go(["dark", "Adwaita", "Adwaita"]).contains("theme-name"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
