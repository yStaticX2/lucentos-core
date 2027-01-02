//! App-Verzeichnis: /usr/share/lucent/apps/*.app
//!
//! ```text
//! name = Terminal
//! exec = /bin/lucent-term
//! icon = terminal
//! keywords = shell konsole kommandozeile
//! pinned = true
//! ```

#[derive(Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon: String,
    pub keywords: String,
    pub pinned: bool,
    /// Fensterklasse laut .desktop-Datei (StartupWMClass), falls sie anders heißt als die App
    pub wmclass: String,
    /// Echtes Symbol (PNG), falls `icon` ein Pfad ist – sonst eigenes Vektorsymbol
    pub image: Option<std::rc::Rc<Image>>,
    /// Kategorien laut .desktop-Datei (klein, durch Leerzeichen getrennt), fürs App-Register
    pub category: String,
    /// Pfad der .app-Datei, aus der die App geladen wurde (None = eingebaute Ersatz-App)
    pub source: Option<String>,
    /// Arch-Paket der App im Container (für „Deinstallieren“)
    pub package: Option<String>,
    /// Flatpak-ID der App (für „Deinstallieren“)
    pub flatpak: Option<String>,
}

impl App {
    /// Gehört ein Fenster (Wayland-app_id) zu dieser App?
    pub fn matches(&self, app_id: &str) -> bool {
        let id = self.id.strip_prefix("box-").unwrap_or(&self.id);
        if app_id.is_empty() {
            return false;
        }
        // „org.gimp.GIMP“ meldet sich oft nur als „gimp“
        let short = id.rsplit('.').next().unwrap_or(id);
        id.eq_ignore_ascii_case(app_id) || self.id == app_id || self.wmclass.eq_ignore_ascii_case(app_id) || short.len() > 2 && short.eq_ignore_ascii_case(app_id)
    }

    /// Befehl, der die App entfernt (im Terminal, wegen der Passwortfrage). None = nicht entfernbar.
    pub fn uninstall_cmd(&self) -> Option<String> {
        if let Some(f) = &self.flatpak {
            Some(format!("/bin/lucent-box flathub entfernen {f}"))
        } else if let Some(p) = &self.package {
            Some(format!("/bin/lucent-box entfernen {p}"))
        } else {
            None
        }
    }

    /// Ordner der .app-Datei im Dateimanager öffnen. None = keine .app-Datei (Ersatz-App).
    pub fn open_dir_cmd(&self) -> Option<String> {
        let source = self.source.as_deref()?;
        let dir = std::path::Path::new(source).parent()?;
        Some(format!("/bin/lucent-files {}", dir.display()))
    }
}

use lucent_ui::canvas::Image;
pub use lucent_ui::icons::draw_app as draw_icon;

/// Ist dieses Fenster ein Spiel? Proton nennt sie „steam_app_…“, Wine nach der Programmdatei.
pub fn is_game(app_id: &str) -> bool {
    let id = app_id.to_lowercase();
    if id.starts_with("steam_app_") {
        return id != "steam_app_0";
    }
    if id.starts_with("minecraft") || id.starts_with("net.minecraft") {
        return true;
    }
    // Startprogramme, Einrichtung und Windows-Werkzeuge sind keine Spiele
    const NOT: [&str; 22] = ["launcher", "setup", "install", "update", "explorer", "winecfg", "regedit", "control", "notepad", "cmd.", "battle.net", "steam", "crash", "helper", "service", "webview", "cef", "redist", "eadesktop", "ubisoft", "upc.", "gog"];
    id.ends_with(".exe") && !NOT.iter().any(|n| id.contains(n))
}

pub const APP_DIR: &str = "/usr/share/lucent/apps";
/// Von lucent-box erzeugte Einträge für Apps aus dem Arch-Container
pub const BOX_DIR: &str = "/data/box/apps";

/// Hier ändert sich etwas, wenn ein Launcher ein Spiel installiert oder entfernt (gelesen werden
/// die Listen von `box/src/games.rs`)
pub fn game_marks(home: &str) -> Vec<String> {
    let app = |id: &str| format!("{home}/.var/app/{id}");
    let mut v: Vec<String> = [format!("{home}/.local/share"), app("com.valvesoftware.Steam/.local/share")].map(|d| format!("{d}/Steam/steamapps")).into();
    v.extend([format!("{home}/.local/share"), app("org.prismlauncher.PrismLauncher/data")].map(|d| format!("{d}/PrismLauncher/instances")));
    for d in [format!("{home}/.config"), app("com.heroicgameslauncher.hgl/config")] {
        v.extend(["legendaryConfig/legendary/installed.json", "gog_store/installed.json", "nile_config/nile/installed.json", "zoom_store/installed.json", "sideload_apps/library.json"].map(|f| format!("{d}/heroic/{f}")));
    }
    v.push(format!("{home}/.local/share/applications"));
    v
}

/// Hat sich seit dem letzten Einlesen etwas geändert? Wer `flatpak install` selbst im Terminal
/// ruft oder ein Spiel installiert, geht an lucent-box vorbei. Antwort: Zeitpunkt der Änderung
pub fn app_news(marks: &[String], exported: &str) -> Option<std::time::SystemTime> {
    let at = |p: &str| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let new = marks.iter().filter_map(|p| at(p)).max()?;
    // Kurz warten: Meist liest lucent-box gerade selbst neu ein
    let calm = new.elapsed().is_ok_and(|t| t.as_secs() >= 5);
    (calm && new > at(exported)?).then_some(new)
}

pub fn load() -> Vec<App> {
    let mut apps = Vec::new();
    for dir in [APP_DIR, BOX_DIR] {
    let Ok(rd) = std::fs::read_dir(dir) else { continue };
    {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "app").unwrap_or(false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Some(a) = parse(&id, &text, Some(p.to_string_lossy().into_owned())) {
                        apps.push(a);
                    }
                }
            }
        }
    }
    }
    if !apps.iter().any(|a| !a.id.starts_with("box-")) {
        apps.extend(builtin());
    }
    if apps.is_empty() {
        apps = builtin();
    }
    // Steam aus dem Container ersetzt den Einrichtungs-Eintrag
    // Mac-Fassung (ARM64): kein Arch-Container, also auch kein Steam
    if cfg!(target_arch = "aarch64") {
        apps.retain(|a| a.id != "steam" && a.id != "browser");
    }
    if apps.iter().any(|a| a.id == "box-steam") {
        apps.retain(|a| a.id != "steam");
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

pub fn parse(id: &str, text: &str, source: Option<String>) -> Option<App> {
    let mut a = App { id: id.into(), name: String::new(), exec: String::new(), icon: id.into(), keywords: String::new(), pinned: false, wmclass: String::new(), image: None, category: String::new(), source, package: None, flatpak: None };
    for l in text.lines() {
        if let Some((k, v)) = l.split_once('=') {
            let v = v.trim().to_string();
            match k.trim() {
                "name" => a.name = v,
                "exec" => a.exec = v,
                "icon" => a.icon = v,
                "keywords" => a.keywords = v,
                "pinned" => a.pinned = v == "true",
                "wmclass" => a.wmclass = v,
                "category" => a.category = v.to_lowercase(),
                "package" => a.package = Some(v),
                "flatpak" => a.flatpak = Some(v),
                _ => {}
            }
        }
    }
    if a.icon.starts_with('/') && a.icon.ends_with(".png") {
        a.image = std::fs::read(&a.icon).ok().and_then(|d| lucent_ui::png::decode(&d)).map(|i| std::rc::Rc::new(lucent_ui::icons::shrink(i, 128)));
    }
    if a.name.is_empty() || a.exec.is_empty() {
        None
    } else {
        Some(a)
    }
}

/// Fallback (und für die Vorschau), falls keine .app-Dateien vorhanden sind.
pub fn builtin() -> Vec<App> {
    let a = |id: &str, name: &str, exec: &str, kw: &str, pinned: bool| App {
        id: id.into(),
        name: name.into(),
        exec: exec.into(),
        icon: id.into(),
        keywords: kw.into(),
        pinned,
        wmclass: String::new(),
        image: None,
        category: String::new(),
        source: None,
        package: None,
        flatpak: None,
    };
    vec![
        a("terminal", "Terminal", "/bin/lucent-term", "shell konsole kommandozeile", true),
        a("settings", "Einstellungen", "/bin/lucent-settings", "system glas design darstellung", true),
        a("files", "Dateien", "/bin/lucent-files", "ordner dokumente explorer", true),
        a("monitor", "Aufgabenmanager", "/bin/lucent-apps monitor", "prozesse cpu speicher taskmanager", false),
    ]
}

/// Einfache Trefferwertung: Wortanfang im Namen > im Namen > in den Stichwörtern.
pub fn score(app: &App, q: &str) -> Option<u32> {
    let q = q.to_lowercase();
    let name = app.name.to_lowercase();
    if name.starts_with(&q) {
        Some(100)
    } else if name.split_whitespace().any(|w| w.starts_with(&q)) {
        Some(80)
    } else if name.contains(&q) {
        Some(60)
    } else if app.keywords.to_lowercase().split_whitespace().any(|w| w.starts_with(&q)) {
        Some(40)
    } else {
        None
    }
}

/// Apps schreiben in eigene Protokolle statt in das der Oberfläche (nicht in Tests)
static OWN_LOGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const LOG_MAX: u64 = 8 << 20;

pub fn own_logs() {
    OWN_LOGS.store(lsys::serial_debug().is_none(), std::sync::atomic::Ordering::Relaxed);
}

fn log_dir() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".cache/lucent/apps"))
}

/// Name des Protokolls: das Programm selbst, nicht das `lucent-box` davor
fn log_name(exec: &str) -> String {
    let words = lucent_ui::argv::split(exec);
    let mut p = words.iter().map(String::as_str);
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    let mut name = base(p.next().unwrap_or(""));
    if name == "lucent-box" {
        match p.next() {
            Some("run") => name = p.find(|a| *a != "env" && !a.contains('=') && !a.starts_with('-')).map(base).unwrap_or(name),
            Some("steam") => name = "steam".into(),
            _ => {}
        }
    }
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    let name = name.trim_start_matches('.');
    if name.is_empty() { "app".into() } else { name.into() }
}

/// Bei jedem Start leer. Angehängt wird immer am Ende, damit Kürzen im Betrieb klappt.
fn open_log(dir: &std::path::Path, exec: &str) -> Option<std::fs::File> {
    std::fs::create_dir_all(dir).ok()?;
    let f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(log_name(exec) + ".log")).ok()?;
    f.set_len(0).ok()?;
    Some(f)
}

/// Gesprächige Apps sollen die Platte nicht füllen
pub fn trim_logs() {
    let Some(rd) = log_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    for e in rd.flatten() {
        if e.path().extension().is_some_and(|x| x == "log") && e.metadata().is_ok_and(|m| m.is_file() && m.len() > LOG_MAX) {
            let _ = std::fs::OpenOptions::new().write(true).open(e.path()).and_then(|f| f.set_len(0));
        }
    }
}

/// Gibt es dieses Programm, und ist es ausführbar?
fn runnable(cmd: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let ok = |p: &std::path::Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if cmd.contains('/') {
        return ok(cmd.as_ref());
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| ok(&d.join(cmd))))
}

pub fn launch(exec: &str) {
    let mut parts = lucent_ui::argv::split(exec).into_iter();
    let Some(cmd) = parts.next() else { return };
    // Rust wartet nach einem Fehlstart auf das Kind. Das gibt es nicht mehr, weil die Shell SIGCHLD
    // ignoriert, und der ganze Desktop bräche ab.
    if !runnable(&cmd) {
        return eprintln!("lucent-shell: {exec} lässt sich nicht starten: Programm fehlt");
    }
    let mut c = std::process::Command::new(cmd);
    c.args(parts).stdin(std::process::Stdio::null());
    if OWN_LOGS.load(std::sync::atomic::Ordering::Relaxed) {
        let log = log_dir().and_then(|d| open_log(&d, exec));
        let out = || log.as_ref().and_then(|f| f.try_clone().ok()).map_or_else(std::process::Stdio::null, std::process::Stdio::from);
        c.stdout(out()).stderr(out());
    }
    // Die Shell ignoriert SIGCHLD; Apps sollen wieder normal auf ihre Kinder warten können.
    #[cfg(unix)]
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            lsys::default_signal(lsys::SIGCHLD);
            // Eigene Sitzung: Der Kernel teilt die Rechenzeit gerecht zwischen Sitzungen auf
            let _ = lsys::setsid();
            Ok(())
        });
    }
    if std::env::var("WAYLAND_DISPLAY").is_err() {
        c.env("WAYLAND_DISPLAY", "wayland-0");
    }
    // GTK zeichnet unter Wayland sonst seine eigene Titelleiste; die Variable sorgt dafür,
    // dass GTK-Apps die einheitliche VitreOS-Leiste vom Compositor annehmen.
    c.env("GTK_CSD", "0");
    if let Err(e) = c.spawn() {
        eprintln!("lucent-shell: {exec} lässt sich nicht starten: {e}");
    }
}

/// Aussehen fremder Apps: „dark|light GTK-Thema Symbolthema“ („-“ = nie gewählt). Namen mit
/// Leerzeichen oder Pfad gehen nicht durch (launch trennt an Leerzeichen).
pub fn look(s: &lucent_ui::settings::Settings) -> String {
    let name = |k: &str| {
        let v = s.get(k).trim();
        if v.is_empty() || v.starts_with(['-', '.']) || v.contains(['/', '\\']) || v.chars().any(char::is_whitespace) { "-".to_string() } else { v.to_string() }
    };
    let scheme = if s.get("appearance.scheme") == "light" { "light" } else { "dark" };
    // Designs mit hell und dunkel: eigene Wahl für hell (appearance.gtk.light, appearance.icons.light)
    let pick = |k: &str| match name(&format!("{k}.light")) {
        l if scheme == "light" && l != "-" => l,
        _ => name(k),
    };
    format!("{scheme} {} {}", pick("appearance.gtk"), pick("appearance.icons"))
}

/// Hell oder dunkel, GTK-Thema und Symbole an fremde Apps weitergeben (Browser, GTK, Qt, Flatpak …)
pub fn tell_look(look: &str) {
    if std::path::Path::new("/data/arch/.lucent-box").exists() {
        launch(&format!("/bin/lucent-box theme {look}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fehlende_programme_erkennen() {
        assert!(runnable("/bin/sh") && runnable("sh"));
        assert!(!runnable("/nirgends/app") && !runnable("gibt-es-nicht") && !runnable("/etc/passwd") && !runnable("/bin"));
    }

    #[test]
    fn eigene_protokolle() {
        for (exec, name) in [
            ("/bin/lucent-term", "lucent-term"),
            ("/bin/lucent-box steam", "steam"),
            ("/bin/lucent-box run /usr/bin/firefox %u", "firefox"),
            ("/bin/lucent-box run env GDK=1 gimp", "gimp"),
            ("/bin/lucent-box flathub starten org.x.Y", "lucent-box"),
            ("/bin/lucent-box run ..", "app"),
            ("", "app"),
        ] {
            assert_eq!(log_name(exec), name, "{exec}");
        }
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("lucent-protokoll-{}", std::process::id()));
        let mut a = open_log(&dir, "x").unwrap();
        a.write_all(b"alt").unwrap();
        let mut b = open_log(&dir, "x").unwrap();
        b.write_all(b"neu").unwrap();
        a.write_all(b"!").unwrap();
        assert_eq!(std::fs::read(dir.join("x.log")).unwrap(), b"neu!");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn neue_flatpaks_bemerken() {
        let dir = std::env::temp_dir().join(format!("lucent-flatpak-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let now = std::time::SystemTime::now();
        let put = |n: &str, ago: u64| std::fs::File::create(p(n)).unwrap().set_modified(now - std::time::Duration::from_secs(ago)).unwrap();
        let ask = || app_news(&[p("eigen"), p("system")], &p("fertig")).is_some();
        put("eigen", 100);
        assert!(!ask(), "noch nie eingelesen: Das macht der Start der Shell");
        put("fertig", 50);
        assert!(!ask());
        put("system", 20);
        assert!(ask());
        put("system", 0);
        assert!(!ask(), "gerade eben: lucent-box ist vielleicht noch dabei");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn aussehen_fuer_fremde_apps() {
        let mut s = lucent_ui::settings::Settings::defaults();
        assert_eq!(look(&s), "dark - -");
        s.set("appearance.scheme", "light");
        s.set("appearance.gtk", "Orchis-Light");
        s.set("appearance.icons", "Suru++-Asprómauros");
        assert_eq!(look(&s), "light Orchis-Light Suru++-Asprómauros");
        s.set("appearance.gtk", "Orchis-Dark");
        s.set("appearance.gtk.light", "Orchis-Light");
        s.set("appearance.icons", "Papirus-Dark");
        s.set("appearance.icons.light", "Papirus");
        assert_eq!(look(&s), "light Orchis-Light Papirus");
        s.set("appearance.scheme", "dark");
        assert_eq!(look(&s), "dark Orchis-Dark Papirus-Dark");
        s.set("appearance.scheme", "light");
        s.set("appearance.gtk.light", "");
        s.set("appearance.icons.light", "");
        s.set("appearance.gtk", "x; rm -rf /");
        s.set("appearance.icons", "../../etc");
        assert_eq!(look(&s), "light - -");
    }

    #[test]
    fn spiele_erkennen() {
        for g in ["steam_app_252950", "rocketleague.exe", "Minecraft* 1.21", "eldenring.exe"] {
            assert!(is_game(g), "{g}");
        }
        for n in ["steam", "EpicGamesLauncher.exe", "battle.net.exe", "setup.exe", "explorer.exe", "firefox", "steam_app_0", ""] {
            assert!(!is_game(n), "{n}");
        }
    }

    #[test]
    fn fenster_gehoert_zur_app() {
        let a = parse("box-com.heroicgameslauncher.hgl", "name = Heroic\nexec = x\nwmclass = heroic\n", None).unwrap();
        assert!(a.matches("heroic") && a.matches("com.heroicgameslauncher.hgl") && a.matches("hgl"));
        assert!(!a.matches("") && !a.matches("steam"));
        let b = parse("box-vlc", "name = VLC\nexec = x\n", None).unwrap();
        assert!(b.matches("VLC") && !b.matches(""));
    }
}
