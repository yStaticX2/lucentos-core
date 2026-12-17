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
    /// Echtes Symbol (PNG), falls `icon` ein Pfad ist – sonst eigenes Vektorsymbol
    pub image: Option<std::rc::Rc<Image>>,
}

impl App {
    /// Gehört ein Fenster (Wayland-app_id) zu dieser App?
    pub fn matches(&self, app_id: &str) -> bool {
        let id = self.id.strip_prefix("box-").unwrap_or(&self.id);
        id.eq_ignore_ascii_case(app_id) || self.id == app_id
    }
}

use lucent_ui::canvas::{Canvas, Image, Rect};
use lucent_ui::icons::AppIcon;

/// Große Symbole vorab halbieren (2×2-Mittel), damit sie klein sauber aussehen
fn shrink(mut img: Image, max: i32) -> Image {
    while img.w > max && img.w % 2 == 0 && img.h % 2 == 0 {
        let (w, h) = (img.w / 2, img.h / 2);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = |dx: i32, dy: i32| img.px[((2 * y + dy) * img.w + 2 * x + dx) as usize];
                let q = [p(0, 0), p(1, 0), p(0, 1), p(1, 1)];
                let ch = |s: u32| (q.iter().map(|v| (v >> s) & 255).sum::<u32>() + 2) / 4;
                px.push(ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0));
            }
        }
        img = Image { w, h, px };
    }
    img
}

/// Symbol einer App zeichnen: echtes Bild oder eigenes Vektorsymbol
pub fn draw_icon(cv: &mut Canvas, icon: &str, image: Option<&Image>, x: i32, y: i32, sz: i32) {
    match image {
        Some(img) => cv.draw_image_scaled(img, Rect::new(x, y, sz, sz), 1.0),
        None => AppIcon::for_app(icon).draw(cv, x, y, sz),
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
    // Steam aus dem Container ersetzt den Einrichtungs-Eintrag
    // Mac-Fassung (ARM64): kein Arch-Container, also auch kein Steam
    if cfg!(target_arch = "aarch64") {
        apps.retain(|a| a.id != "steam");
    }
    if apps.iter().any(|a| a.id == "box-steam") {
        apps.retain(|a| a.id != "steam");
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

fn parse(id: &str, text: &str) -> Option<App> {
    let mut a = App { id: id.into(), name: String::new(), exec: String::new(), icon: id.into(), keywords: String::new(), pinned: false, image: None };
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
    if a.icon.starts_with('/') && a.icon.ends_with(".png") {
        a.image = std::fs::read(&a.icon).ok().and_then(|d| lucent_ui::png::decode(&d)).map(|i| std::rc::Rc::new(shrink(i, 96)));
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
        image: None,
    };
    vec![
        a("terminal", "Terminal", "/bin/lucent-term", "shell konsole kommandozeile", true),
        a("settings", "Einstellungen", "/bin/lucent-settings", "system glas design darstellung", true),
        a("files", "Dateien", "/bin/lucent-files", "ordner dokumente explorer", true),
        a("assist", "Claude", "/bin/lucent-assist", "assistent ki ai chat fragen hilfe", true),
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
    #[cfg(unix)]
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
