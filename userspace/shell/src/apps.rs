//! App-Verzeichnis: /usr/share/lucent/apps/*.app
//!
//! ```text
//! name = Terminal
//! exec = /bin/lucent-term
//! icon = terminal
//! keywords = shell konsole kommandozeile
//! pinned = true
//! ```

#[derive(Clone, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon: String,
    pub keywords: String,
    pub pinned: bool,
}

impl App {
    /// Gehört ein Fenster (Wayland-app_id) zu dieser App?
    pub fn matches(&self, app_id: &str) -> bool {
        let id = self.id.strip_prefix("box-").unwrap_or(&self.id);
        id.eq_ignore_ascii_case(app_id) || self.id == app_id
    }
}

pub const APP_DIR: &str = "/usr/share/lucent/apps";
/// Von lucent-box erzeugte Einträge für Apps aus dem Arch-Container
pub const BOX_DIR: &str = "/data/box/apps";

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
                    if let Some(a) = parse(&id, &text) {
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
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

fn parse(id: &str, text: &str) -> Option<App> {
    let mut a = App { id: id.into(), name: String::new(), exec: String::new(), icon: id.into(), keywords: String::new(), pinned: false };
    for l in text.lines() {
        if let Some((k, v)) = l.split_once('=') {
            let v = v.trim().to_string();
            match k.trim() {
                "name" => a.name = v,
                "exec" => a.exec = v,
                "icon" => a.icon = v,
                "keywords" => a.keywords = v,
                "pinned" => a.pinned = v == "true",
                _ => {}
            }
        }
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
    };
    vec![
        a("terminal", "Terminal", "/bin/lucent-term", "shell konsole kommandozeile", true),
        a("settings", "Einstellungen", "/bin/lucent-settings", "system glas design darstellung", true),
        a("files", "Dateien", "/bin/lucent-files", "ordner dokumente explorer", true),
        a("monitor", "System-Monitor", "/bin/lucent-monitor", "prozesse cpu speicher taskmanager", false),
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

pub fn launch(exec: &str) {
    let mut parts = exec.split_whitespace();
    let Some(cmd) = parts.next() else { return };
    let mut c = std::process::Command::new(cmd);
    c.args(parts).stdin(std::process::Stdio::null());
    // Die Shell ignoriert SIGCHLD; Apps sollen wieder normal auf ihre Kinder warten können.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            lsys::default_signal(lsys::SIGCHLD);
            Ok(())
        });
    }
    if std::env::var("WAYLAND_DISPLAY").is_err() {
        c.env("WAYLAND_DISPLAY", "wayland-0");
    }
    if let Err(e) = c.spawn() {
        eprintln!("lucent-shell: {exec} lässt sich nicht starten: {e}");
    }
}
