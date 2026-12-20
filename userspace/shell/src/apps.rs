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
}

use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::Fonts;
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

/// Symbol einer App zeichnen: echtes Bild, eigenes Vektorsymbol oder – wenn es beides nicht
/// gibt – eine farbige Kachel mit dem Anfangsbuchstaben. Ganz ohne Symbol ist nie etwas.
pub fn draw_icon(cv: &mut Canvas, fonts: &Fonts, icon: &str, name: &str, image: Option<&Image>, x: i32, y: i32, sz: i32) {
    if let Some(img) = image {
        // Seitenverhältnis behalten (manche Symbole sind nicht quadratisch)
        let k = sz as f32 / img.w.max(img.h).max(1) as f32;
        let (w, h) = ((img.w as f32 * k).round() as i32, (img.h as f32 * k).round() as i32);
        return cv.draw_image_scaled(img, Rect::new(x + (sz - w) / 2, y + (sz - h) / 2, w, h), 1.0);
    }
    let known = AppIcon::for_app(icon);
    let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string());
    let (Some(letter), Some(f)) = (letter.filter(|_| known == AppIcon::Generic), fonts.bold()) else {
        return known.draw(cv, x, y, sz);
    };
    const TILES: [(u32, u32); 8] = [(0x5E9BFF, 0x2F6BEA), (0xB07CFF, 0x7A45E0), (0xFF7AA8, 0xE0407A), (0xFF8A65, 0xE2522F), (0xFFC04D, 0xE88F0C), (0x5DD68A, 0x2BA55B), (0x4CCBD8, 0x1C97A8), (0x8D93A6, 0x5B6176)];
    let pick = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) as usize % TILES.len();
    let rgb = |v: u32| Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let (a, b) = TILES[pick];
    cv.fill_rrect(Rect::new(x, y, sz, sz), sz as f32 * 0.233, &Paint::VGradient(vec![(0.0, rgb(a)), (1.0, rgb(b))]), true);
    let px = sz as f32 * 0.56;
    let w = f.measure(&letter, px);
    f.draw(cv, x as f32 + (sz as f32 - w) / 2.0, y as f32 + sz as f32 / 2.0 + f.ascent(px) * 0.37, &letter, px, Color::WHITE);
}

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
    let mut a = App { id: id.into(), name: String::new(), exec: String::new(), icon: id.into(), keywords: String::new(), pinned: false, wmclass: String::new(), image: None };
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
                _ => {}
            }
        }
    }
    if a.icon.starts_with('/') && a.icon.ends_with(".png") {
        a.image = std::fs::read(&a.icon).ok().and_then(|d| lucent_ui::png::decode(&d)).map(|i| std::rc::Rc::new(shrink(i, 128)));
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let a = parse("box-com.heroicgameslauncher.hgl", "name = Heroic\nexec = x\nwmclass = heroic\n").unwrap();
        assert!(a.matches("heroic") && a.matches("com.heroicgameslauncher.hgl") && a.matches("hgl"));
        assert!(!a.matches("") && !a.matches("steam"));
        let b = parse("box-vlc", "name = VLC\nexec = x\n").unwrap();
        assert!(b.matches("VLC") && !b.matches(""));
    }
}
