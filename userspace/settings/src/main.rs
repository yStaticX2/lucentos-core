//! lucent-settings – die Einstellungen von LucentOS Core.
//!
//! Jede Änderung wird sofort in `~/.config/lucent/settings.conf` gespeichert; der
//! Compositor beobachtet die Datei und übernimmt sie ohne Neustart.
//!
//! `lucent-settings --preview bild.png [seite] [schriftordner]` zeichnet eine Seite als PNG.

use lucent_ui::anim::{self, Anim};
use lucent_ui::canvas::{Canvas, Color, Image, Paint, Rect};
use lucent_ui::font::{Font, Fonts};
use lucent_ui::settings::Settings;
use lucent_ui::textedit::{Caret, MouseSel, Out};
use lucent_ui::theme::Palette;
use lucent_ui::keymap::{self, Key, Layout, Mods};
use lucent_wayland::client::{Event, Window};
use std::io::Write;
#[cfg(unix)]
use std::os::fd::IntoRawFd;
use std::process::{Child, Command, Stdio};

const W: i32 = 720;
const H: i32 = 600;
const NAV_W: f32 = 176.0;
const ACCENTS: [&str; 10] = ["#0A84FF", "#5E5CE6", "#BF5AF2", "#FF375F", "#FF453A", "#FF9F0A", "#FFD60A", "#32D74B", "#64D2FF", "#8E8E93"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Look,
    Wallpaper,
    Bar,
    Windows,
    Display,
    Input,
    Sound,
    Network,
    Bluetooth,
    Apps,
    Account,
    Power,
    About,
    /// Store: Flathub (Entdecken/Suche), installierte Flathub-Apps
    Store,
    StoreInstalled,
}

/// Seiten, wenn die App als „Store“ läuft
const STORE_PAGES: [(Page, &str); 3] = [(Page::Store, "Flathub"), (Page::StoreInstalled, "Installiert"), (Page::Apps, "Arch-Pakete")];

const PAGES: [(Page, &str); 13] = [
    (Page::Look, "Darstellung"),
    (Page::Wallpaper, "Hintergrund"),
    (Page::Display, "Bildschirm"),
    (Page::Bar, "Leiste"),
    (Page::Windows, "Fenster"),
    (Page::Input, "Maus & Tastatur"),
    (Page::Sound, "Ton"),
    (Page::Network, "Netzwerk"),
    (Page::Bluetooth, "Bluetooth"),
    (Page::Apps, "Apps"),
    (Page::Account, "Konto"),
    (Page::Power, "Energie"),
    (Page::About, "Über VitreOS"),
];

enum Ctl {
    Seg(&'static str, &'static [(&'static str, &'static str)]),
    Switch(&'static str),
    /// Schlüssel, min, max, Nachkommastellen, Einheit
    Range(&'static str, f32, f32, u8, &'static str),
    Swatches(&'static str),
    Text(String),
    /// Passwortfeld (Index in App::fields)
    Field(usize),
    Button(&'static str),
    /// Sichtbares Eingabefeld (Index in App::fields), Platzhalter
    Input(usize, &'static str),
    /// Knopf für eine Aktion (Index in App::actions)
    Act(String, usize),
    /// Mehrere kleine Knöpfe nebeneinander (Beschriftung, Index in App::actions; None = ausgegraut)
    Tools(Vec<(&'static str, Option<usize>)>),
    /// Farbiges Abzeichen (Text, Art: Ok/Bereit/Fehler)
    Badge(&'static str, Tone),
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Ok,
    Ready,
    Bad,
}

struct Row {
    /// Symbol links (z. B. App-Symbol im Store)
    icon: Option<std::rc::Rc<Image>>,
    label: String,
    /// zweite, kleinere Zeile (z. B. Paketbeschreibung)
    sub: String,
    ctl: Ctl,
}

struct Group {
    title: &'static str,
    rows: Vec<Row>,
}

fn row(label: impl Into<String>, ctl: Ctl) -> Row {
    Row { icon: None, label: label.into(), sub: String::new(), ctl }
}

fn row2(label: impl Into<String>, sub: impl Into<String>, ctl: Ctl) -> Row {
    Row { icon: None, label: label.into(), sub: sub.into(), ctl }
}

// ---------------------------------------------------------------- Apps (lucent-box)

const BOX_ROOT_DONE: &str = "/data/arch/.lucent-box";
const BOX_APPS: &str = "/data/box/apps";

fn install_bin() -> String {
    std::env::var("LUCENT_INSTALL").unwrap_or_else(|_| "/bin/lucent-install".into())
}

/// Datenträger laut `lucent-install liste`: Name, Bytes, Modell, Wechseldatenträger, belegt
struct DiskInfo {
    name: String,
    bytes: u64,
    model: String,
    removable: bool,
    busy: bool,
}

fn list_disks() -> Vec<DiskInfo> {
    let Ok(o) = Command::new(install_bin()).arg("liste").stdin(Stdio::null()).stderr(Stdio::null()).output() else { return Vec::new() };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('\t').collect();
            (p.len() >= 5).then(|| DiskInfo { name: p[0].into(), bytes: p[1].parse().unwrap_or(0), model: p[2].into(), removable: p[3] == "1", busy: p[4] == "system" })
        })
        .collect()
}

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g >= 1000.0 {
        format!("{:.1} TB", g / 1000.0)
    } else {
        format!("{g:.0} GB")
    }
}

fn box_bin() -> String {
    std::env::var("LUCENT_BOX").unwrap_or_else(|_| "/bin/lucent-box".into())
}

#[derive(Clone)]
struct Pkg {
    name: String,
    ver: String,
    inst: bool,
    desc: String,
}

#[derive(Clone)]
enum Action {
    /// Bluetooth (Adresse des Geräts)
    BtPower(bool),
    BtScan,
    BtPair(String),
    BtConnect(String),
    BtDisconnect(String),
    BtRemove(String),
    WifiScan,
    /// SSID, Passwort nötig
    WifiConnect(String, bool),
    WifiSubmit,
    WifiCancel,
    WifiDisconnect,
    WifiForget(String),
    /// Installer: Platte gewählt, abgebrochen, wirklich installieren
    DiskPick(String),
    DiskCancel,
    DiskInstall(String),
    /// Update: von USB-Stick (None) oder Adresse; zurück zur alten Fassung; neu starten
    Update(Option<String>),
    /// Online: nach Updates sehen; System + Apps aktualisieren; nur Apps
    UpdateCheck,
    UpdateAll,
    AppsUpdate,
    /// Lesezugang (GitHub-Token) aus Feld 8 speichern, von USB-Stick lesen, Feld zeigen
    TokenSave,
    TokenStick,
    TokenEdit,
    /// Bildschirmmodus wählen („1920x1080@144“)
    SetMode(String),
    Rollback,
    Reboot,
    Setup,
    Search,
    Install(String),
    Remove(String),
    /// Leiste: Modul an Stelle i verschieben / entfernen / hinzufügen
    BarMove(usize, i32),
    BarRemove(usize),
    BarAdd(&'static str),
    /// Leiste: App anheften/lösen, angeheftete App verschieben
    PinToggle(String),
    PinMove(usize, i32),
    /// Flathub: einrichten, App installieren, entfernen, alle aktualisieren
    FlatSetup,
    FlatInstall(String),
    FlatRemove(String),
    FlatUpdate,
    FlatRun(String),
    FlatSearch,
    /// Tongerät (PipeWire-ID) als Standard
    SoundDefault(u32),
    /// App beim Anmelden starten: an/aus
    AutoToggle(String),
    /// Fenster „Was ist neu?“ der Shell zeigen
    News,
}

struct Job {
    action: Action,
    child: Child,
    /// stdout, stderr (−1 = zu)
    fds: [i32; 2],
    out: Vec<u8>,
    last: String,
}

/// Installierte Apps: (Name, Paket), je Paket einmal
fn installed_apps() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(BOX_APPS) else { return v };
    for e in rd.flatten() {
        let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
        let get = |k: &str| t.lines().find_map(|l| l.split_once('=').filter(|(a, _)| a.trim() == k).map(|(_, b)| b.trim().to_string())).unwrap_or_default();
        let (name, pkg) = (get("name"), get("package"));
        if name.is_empty() || pkg.is_empty() || v.iter().any(|x| x.1 == pkg) {
            continue;
        }
        v.push((name, pkg));
    }
    v.sort_by_key(|a| a.0.to_lowercase());
    v
}

/// Modi des Bildschirms, von lucent-shell geschrieben: (aktiv, alle)
fn display_info() -> (String, Vec<String>) {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    let t = std::fs::read_to_string(format!("{dir}/lucent-display")).unwrap_or_default();
    let cur = t.lines().find_map(|l| l.strip_prefix("current=")).unwrap_or("").to_string();
    (cur, t.lines().filter_map(|l| l.strip_prefix("mode=")).map(String::from).collect())
}

/// Nachricht an die Oberfläche (dieselbe Leitung wie Mitteilungen)
fn shell_message(msg: &str) {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::sendto_unix(fd, msg.as_bytes(), &format!("{dir}/lucent-notify"));
        lsys::close(fd);
    }
}

/// Befehl an lucent-init (z. B. „reboot“)
fn init_command(cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::setsockopt_int(fd, lsys::SOL_SOCKET, lsys::SO_PASSCRED, 1);
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), "/run/lucent/init.sock");
        lsys::close(fd);
    }
}

/// Befehl an lucent-net (Steuer-Socket, Absender wird vom Kernel beglaubigt)
/// Laufzeitdateien von lucent-net (für Tests: LUCENT_RUN)
fn run_file(name: &str) -> String {
    format!("{}/{name}", std::env::var("LUCENT_RUN").unwrap_or_else(|_| "/run/lucent".into()))
}

fn net_command(cmd: &str) {
    if let Ok(fd) = lsys::socket(lsys::AF_UNIX, lsys::SOCK_DGRAM | lsys::SOCK_CLOEXEC, 0) {
        let _ = lsys::sendto_unix(fd, cmd.as_bytes(), &run_file("net.sock"));
        lsys::close(fd);
    }
}

fn parse_search(out: &[u8]) -> Vec<Pkg> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            Some(Pkg { name: p.next()?.into(), ver: p.next()?.into(), inst: p.next()? == "1", desc: p.next().unwrap_or("").into() })
        })
        .collect()
}

fn page(p: Page, has_pw: Option<bool>) -> Vec<Group> {
    use Ctl::*;
    match p {
        Page::Look => vec![
            Group {
                title: "Glas",
                rows: vec![
                    row("Glas-Stil", Seg("glass.mode", &[("liquid", "Liquid"), ("frosted", "Milchglas"), ("tinted", "Getönt"), ("solid", "Massiv")])),
                    row("Intensität", Range("glass.intensity", 0.0, 100.0, 0, "")),
                    row("Unschärfe", Range("glass.blur", 4.0, 60.0, 0, " px")),
                    row("Tönung", Swatches("glass.tint")),
                    row("Transparente Fenster", Switch("glass.windows")),
                ],
            },
            Group {
                title: "Terminal",
                rows: vec![row2("Kommandozeile", "Arch: bash mit allen Befehlen aus Arch Linux (fish vorher unter Apps installieren)", Seg("term.program", &[("arch", "Arch"), ("fish", "fish"), ("eigene", "Einfach")]))],
            },
            Group {
                title: "Farben",
                rows: vec![
                    row("Erscheinungsbild", Seg("appearance.scheme", &[("dark", "Dunkel"), ("light", "Hell")])),
                    row("Akzentfarbe", Swatches("appearance.accent")),
                ],
            },
        ],
        // Vollständig in bar_groups()
        Page::Bar => vec![Group { title: "Aufbau", rows: vec![design_row()] }],
        Page::Windows => vec![
            Group {
                title: "Spiele",
                rows: vec![row2("Spiele im Vollbild öffnen", "Wieder als Fenster: Super+F", Switch("games.fullscreen"))],
            },
            Group {
                title: "Anordnung",
                rows: vec![row2("Tiling (wie Hyprland)", "Fenster teilen sich den Platz automatisch – schnell umschalten mit Super+T (Mac: ⌃⌘T)", Switch("windows.tiling"))],
            },
            Group {
                title: "Form",
                rows: vec![
                    row("Eckenradius", Range("windows.radius", 0.0, 28.0, 0, " px")),
                    row("Schatten", Switch("windows.shadows")),
                ],
            },
            Group {
                title: "Abstände",
                rows: vec![
                    row("Zwischen Fenstern", Range("windows.gaps_in", 0.0, 24.0, 0, " px")),
                    row("Zum Bildschirmrand", Range("windows.gaps_out", 0.0, 48.0, 0, " px")),
                ],
            },
            Group {
                title: "Animationen",
                rows: vec![
                    row("Animationen", Switch("anim.enabled")),
                    row("Geschwindigkeit", Range("anim.speed", 0.5, 2.0, 1, "×")),
                ],
            },
        ],
        Page::Input => vec![
            Group {
                title: "Tastatur",
                rows: vec![
                    row("Belegung", Seg("input.keyboard", &[("de", "Deutsch"), ("de-mac", "Deutsch (Mac)"), ("us", "US-Englisch")])),
                    row2("Tastenkürzel wie am Mac", "⌘C kopieren, ⌘Q beenden, ⌘Leertaste Suche, ⌥ für Sonderzeichen", Switch("input.mac")),
                    row2("Home-Taste macht Bildschirmfoto", "Druck geht immer. Aus: Home (Pos1) springt wieder an den Zeilenanfang", Switch("input.home_shot")),
                    row("Verzögerung", Range("input.repeat_delay", 150.0, 800.0, 0, " ms")),
                    row("Wiederholrate", Range("input.repeat_rate", 10.0, 60.0, 0, " /s")),
                ],
            },
            Group {
                title: "Maus und Touchpad",
                rows: vec![
                    row("Zeigergeschwindigkeit", Range("input.pointer_speed", -0.9, 2.0, 1, "")),
                    row2("Beschleunigung", "Schnelle Bewegungen tragen den Zeiger weiter", Switch("input.accel")),
                    row("Scrollgeschwindigkeit", Range("input.scroll_speed", 0.5, 3.0, 1, "×")),
                    row("Natürliches Scrollen", Switch("input.natural_scroll")),
                    row2("Für Linkshänder", "Linke und rechte Maustaste tauschen", Switch("input.left_handed")),
                ],
            },
            Group {
                title: "Zeiger",
                rows: vec![
                    row("Zeigergröße", Range("cursor.size", 0.5, 2.2, 2, "×")),
                    row("Zeigerfarbe", Seg("cursor.style", &[("hell", "Hell"), ("dunkel", "Dunkel"), ("akzent", "Akzent")])),
                ],
            },
        ],
        Page::Network | Page::Display | Page::Sound => Vec::new(),
        Page::Account => {
            let status = match has_pw {
                Some(true) => "Passwort ist gesetzt",
                Some(false) => "Kein Passwort – Sperren ohne Abfrage",
                None => "Passwortdienst nicht erreichbar",
            };
            let rows = vec![
                row("Benutzer", Text(std::env::var("USER").unwrap_or_else(|_| "lucent".into()))),
                row("Status", Text(status.into())),
                row2("Anmeldebildschirm beim Start", "Auch ohne Passwort – dann reicht Eingabetaste oder ein Klick", Switch("session.login")),
            ];
            let mut pw = Vec::new();
            if has_pw == Some(true) {
                pw.push(row("Aktuelles Passwort", Field(0)));
            }
            pw.push(row("Neues Passwort", Field(1)));
            pw.push(row("Wiederholen", Field(2)));
            pw.push(row("", Button("Passwort speichern")));
            vec![
                Group { title: "Benutzer", rows },
                Group { title: "Passwort", rows: pw },
            ]
        }
        Page::Apps | Page::Wallpaper | Page::Bluetooth | Page::Store | Page::StoreInstalled => Vec::new(),
        Page::Power => vec![
            Group {
                title: "Bildschirm",
                rows: vec![
                    row("Abdunkeln nach", Range("power.dim_after", 0.0, 30.0, 0, " min")),
                    row("Ausschalten nach", Range("power.screen_off_after", 0.0, 60.0, 0, " min")),
                    row("Ruhemodus nach", Range("power.sleep_after", 0.0, 180.0, 0, " min")),
                ],
            },
            Group { title: "Mitteilungen", rows: vec![row("Nicht stören", Switch("notifications.dnd"))] },
        ],
        Page::About => {
            let (total, avail) = meminfo();
            vec![
                Group {
                    title: "System",
                    rows: vec![
                        row("Name", Text("VitreOS".into())),
                        row("Version", Text(os_version())),
                        row("Kernel", Text(format!("Linux {}", read_trim("/proc/sys/kernel/osrelease")))),
                        row("Rechnername", Text(read_trim("/etc/hostname"))),
                    ],
                },
                Group {
                    title: "Hardware",
                    rows: vec![
                        row("Prozessor", Text(cpu_name())),
                        row("Arbeitsspeicher", Text(format!("{} GB ({} GB frei)", fmt1(total), fmt1(avail)))),
                    ],
                },
            ]
        }
    }
}

/// Passwort im Speicher überschreiben
fn wipe(s: &mut String) {
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

fn read_trim(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_else(|_| "–".into())
}

fn os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("VERSION=")).map(|l| l[8..].trim_matches('"').to_string()))
        .unwrap_or_else(|| "–".into())
}

fn cpu_name() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_else(|| "–".into())
}

/// (gesamt, verfügbar) in GB
fn meminfo() -> (f32, f32) {
    let t = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| t.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 1048576.0;
    (get("MemTotal:"), get("MemAvailable:"))
}

fn fmt1(v: f32) -> String {
    format!("{v:.1}").replace('.', ",")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Nav(Page),
    Seg(&'static str, &'static str),
    Switch(&'static str),
    Range(&'static str, f32, f32, u8, f32, f32), // Schlüssel, min, max, Stellen, x0, x1
    Swatch(&'static str, &'static str),
    Field(usize),
    Button,
    Act(usize),
    /// Hintergrund (Index in Gallery::cells), Galerie-Kategorie
    Wall(u16),
    GalCat(u8),
}

/// Zeichenfläche in logischen Pixeln: rechnet bei Bildschirmskalierung auf physische um,
/// damit die Oberfläche scharf bleibt.
struct Sc<'a> {
    cv: Canvas<'a>,
    k: f32,
}

impl Sc<'_> {
    fn r(&self, r: Rect) -> Rect {
        let k = self.k;
        let (x0, y0) = ((r.x as f32 * k).round() as i32, (r.y as f32 * k).round() as i32);
        let (x1, y1) = (((r.x + r.w) as f32 * k).round() as i32, ((r.y + r.h) as f32 * k).round() as i32);
        Rect::new(x0, y0, (x1 - x0).max(if r.w > 0 { 1 } else { 0 }), (y1 - y0).max(if r.h > 0 { 1 } else { 0 }))
    }
    fn clear(&mut self, c: Color) {
        self.cv.clear(c);
    }
    fn set_clip(&mut self, r: Rect) {
        let r = self.r(r);
        self.cv.set_clip(r);
    }
    fn reset_clip(&mut self) {
        self.cv.reset_clip();
    }
    fn draw_image_scaled(&mut self, img: &Image, r: Rect, a: f32) {
        let r = self.r(r);
        self.cv.draw_image_scaled(img, r, a);
    }
    fn fill_rect(&mut self, r: Rect, c: Color) {
        let r = self.r(r);
        self.cv.fill_rect(r, c);
    }
    fn fill_rrect(&mut self, r: Rect, rad: f32, p: &Paint, smooth: bool) {
        let k = self.k;
        self.cv.fill_rrect_f(r.x as f32 * k, r.y as f32 * k, r.w as f32 * k, r.h as f32 * k, rad * k, p, smooth);
    }
    #[allow(clippy::too_many_arguments)]
    fn fill_rrect_f(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, p: &Paint, smooth: bool) {
        let k = self.k;
        self.cv.fill_rrect_f(x * k, y * k, w * k, h * k, rad * k, p, smooth);
    }
    fn stroke_rrect(&mut self, r: Rect, rad: f32, width: f32, p: &Paint, smooth: bool) {
        let (r, k) = (self.r(r), self.k);
        self.cv.stroke_rrect(r, rad * k, width * k, p, smooth);
    }
    fn fill_circle(&mut self, x: f32, y: f32, rad: f32, c: Color) {
        let k = self.k;
        self.cv.fill_circle(x * k, y * k, rad * k, c);
    }
}

struct App {
    /// Bildschirmskalierung
    k: f32,
    settings: Settings,
    pal: Palette,
    regular: Option<Font>,
    bold: Option<Font>,
    page: Page,
    /// Gezeigte Scrollposition; `glide` bewegt sie
    scroll: f32,
    glide: lucent_ui::anim::Scroller,
    content_h: f32,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    drag: Option<Hit>,
    /// Gezeigte Stellung der Regler (0..1) und wie weit sie über das Ende gezogen sind (Pixel)
    knobs: std::collections::HashMap<&'static str, (Anim, Anim)>,
    pointer: (f32, f32),
    dirty: bool,
    has_pw: Option<bool>,
    fields: [String; 10],
    disks: Vec<DiskInfo>,
    install_target: Option<String>,
    mixer: Option<lsys::mixer::Mixer>,
    /// Tongeräte (Ausgabe?, ID, Standard?, Name); None = noch nicht geladen
    sound_devs: Option<Vec<(bool, u32, bool, String)>>,
    sound_rx: Option<std::sync::mpsc::Receiver<Vec<(bool, u32, bool, String)>>>,
    /// Passwort für den zweiten Schritt von „Aktualisieren“ (Apps nach dem System)
    chain_pw: Option<String>,
    token_edit: bool,
    /// Ein System-Update wartet auf den Neustart
    sys_ready: bool,
    /// Netz, für das gerade das Passwort eingegeben wird
    wifi_target: Option<String>,
    actions: Vec<Action>,
    job: Option<Job>,
    results: Vec<Pkg>,
    installed: Vec<(String, String)>,
    status: Option<(String, bool)>,
    focus_field: Option<usize>,
    /// Schreibmarke/Markierung im fokussierten Feld (gehört zu `caret_field`)
    caret: Caret,
    caret_field: Option<usize>,
    msel: MouseSel,
    /// Textanfang (x) und „Passwortfeld?“ je Feld, beim Zeichnen gemerkt
    field_geo: [(f32, f32, bool); 10],
    /// Für die Zwischenablage (die Hauptschleife reicht es ans Fenster weiter)
    clip_out: Option<String>,
    want_paste: bool,
    msg: Option<(String, bool)>,
    mods: Mods,
    layout: Layout,
    gal: Gallery,
    /// Läuft als „Store“ (eigene Seitenleiste)
    store_mode: bool,
    store: Store,
    bt: Bt,
    pads: Pads,
}

impl App {
    fn new(fontdir: &str) -> App {
        let settings = Settings::load();
        let layout = Layout::parse(settings.get("input.keyboard"));
        let Fonts { regular, semibold, .. } = Fonts::load(fontdir);
        App {
            k: 1.0,
            pal: Palette::from_settings(&settings),
            settings,
            regular,
            bold: semibold,
            page: Page::Look,
            scroll: 0.0,
            glide: Default::default(),
            content_h: 0.0,
            hits: Vec::new(),
            hover: None,
            drag: None,
            knobs: Default::default(),
            pointer: (0.0, 0.0),
            dirty: true,
            has_pw: None,
            fields: Default::default(),
            actions: Vec::new(),
            wifi_target: None,
            disks: Vec::new(),
            install_target: None,
            mixer: None,
            sound_devs: None,
            sound_rx: None,
            chain_pw: None,
            token_edit: false,
            sys_ready: false,
            job: None,
            results: Vec::new(),
            installed: Vec::new(),
            status: None,
            focus_field: None,
            caret: Caret::default(),
            caret_field: None,
            msel: MouseSel::default(),
            field_geo: [(0.0, 0.0, false); 10],
            clip_out: None,
            want_paste: false,
            msg: None,
            mods: Mods::default(),
            layout,
            gal: Gallery::new(),
            store_mode: false,
            store: Store::new(),
            bt: Bt::default(),
            pads: Pads::default(),
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        if self.settings.get(key) == value {
            return;
        }
        // Ton: direkt an die Soundkarte, nicht in die Einstellungsdatei
        if let Some(what) = key.strip_prefix("sound.") {
            if let Some(m) = &self.mixer {
                match what {
                    "volume" => {
                        m.set_volume(value.parse::<f32>().unwrap_or(0.0).round() as u8);
                        if m.muted() {
                            m.set_muted(false);
                        }
                    }
                    "mute" => {
                        m.set_muted(value == "true");
                    }
                    _ => {}
                }
            }
            self.settings.set(key, value);
            self.dirty = true;
            return;
        }
        self.settings.set(key, value);
        if let Err(e) = self.settings.save() {
            eprintln!("lucent-settings: speichern fehlgeschlagen: {e}");
        }
        self.pal = Palette::from_settings(&self.settings);
        self.dirty = true;
    }

    fn text(&self, cv: &mut Sc, x: f32, y: f32, s: &str, px: f32, c: Color, bold: bool) -> f32 {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        match f {
            Some(f) => f.draw(&mut cv.cv, x * cv.k, y * cv.k, s, px * cv.k, c) / cv.k,
            None => 0.0,
        }
    }

    fn measure(&self, s: &str, px: f32, bold: bool) -> f32 {
        let f = if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() };
        f.map(|f| f.measure(s, px)).unwrap_or(s.len() as f32 * px * 0.55)
    }

    fn draw(&mut self, px: &mut [u32], w: i32, h: i32) {
        let k = self.k;
        let mut cv = Sc { cv: Canvas::new(px, w, h, w), k };
        let (w, h) = ((w as f32 / k).round() as i32, (h as f32 / k).round() as i32);
        let pal = self.pal.clone();
        // Durchsichtig: Der Compositor legt Glas und Tönung darunter (beides zusammen wäre fast deckend)
        cv.clear(if self.settings.bool("glass.windows") { Color::TRANSPARENT } else { pal.window_solid });
        self.hits.clear();

        // Seitenleiste
        cv.fill_rect(Rect::new(NAV_W as i32, 0, 1, h), pal.line);
        let mut y = 12.0;
        for &(p, label) in self.pages() {
            let r = Rect::new(8, y as i32, NAV_W as i32 - 16, 34);
            let on = p == self.page;
            let hov = self.hover == Some(Hit::Nav(p));
            if on || hov {
                cv.fill_rrect(r, 8.0, &Paint::Solid(if on { pal.hover } else { pal.hover.mul_alpha(0.6) }), true);
            }
            self.text(&mut cv, 20.0, y + 22.0, label, 13.5, pal.text, on);
            self.hits.push((r, Hit::Nav(p)));
            y += 36.0;
        }

        // Inhalt
        let x0 = NAV_W + 18.0;
        let cw = w as f32 - x0 - 18.0;
        cv.set_clip(Rect::new(NAV_W as i32 + 1, 0, w - NAV_W as i32 - 1, h));
        let now = lucent_ui::time::ticks();
        self.scroll = self.glide.pos(now);
        self.dirty |= self.glide.running(now);
        let mut y = 8.0 - self.scroll;
        let title = self.pages().iter().find(|(p, _)| *p == self.page).map(|(_, l)| *l).unwrap_or("");
        self.text(&mut cv, x0 + 2.0, y + 30.0, title, 22.0, pal.text, true);
        y += 44.0;
        self.actions.clear();
        if self.page == Page::Wallpaper {
            let end = self.draw_wallpapers(&mut cv, x0, cw, y, &pal);
            self.content_h = end + self.scroll + 16.0;
            cv.reset_clip();
            return;
        }
        let groups = match self.page {
            Page::Apps => self.apps_groups(),
            Page::Bar => self.bar_groups(),
            Page::Store => self.store_groups(false),
            Page::StoreInstalled => self.store_groups(true),
            Page::Network => self.network_groups(),
            Page::Bluetooth => self.bt_groups(),
            Page::Display => self.display_groups(),
            Page::Sound => self.sound_groups(),
            Page::About => {
                let mut g = page(Page::About, self.has_pw);
                g.extend(self.install_groups());
                g
            }
            p => page(p, self.has_pw),
        };
        for g in groups {
            self.text(&mut cv, x0 + 4.0, y + 24.0, g.title, 13.0, pal.text_dim, true);
            y += 32.0;
            let gh = g.rows.len() as f32 * 48.0;
            cv.fill_rrect_f(x0, y, cw, gh, 12.0, &Paint::Solid(pal.card), true);
            for (i, r) in g.rows.iter().enumerate() {
                let ry = y + i as f32 * 48.0;
                if i > 0 {
                    cv.fill_rect(Rect::new((x0 + 14.0) as i32, ry as i32, (cw - 28.0) as i32, 1), pal.line);
                }
                let lx = match &r.icon {
                    Some(img) => {
                        cv.draw_image_scaled(img, Rect::new((x0 + 14.0) as i32, (ry + 8.0) as i32, 32, 32), 1.0);
                        x0 + 56.0
                    }
                    None => x0 + 14.0,
                };
                if r.sub.is_empty() {
                    self.text(&mut cv, lx, ry + 29.0, &r.label, 13.5, pal.text, false);
                } else {
                    let maxw = cw - (lx - x0) - 14.0 - 150.0;
                    let (l, d) = match &self.regular {
                        Some(f) => (f.ellipsize(&r.label, 13.5, maxw), f.ellipsize(&r.sub, 11.5, maxw)),
                        None => (r.label.clone(), r.sub.clone()),
                    };
                    self.text(&mut cv, lx, ry + 21.0, &l, 13.5, pal.text, false);
                    self.text(&mut cv, lx, ry + 38.0, &d, 11.5, pal.text_dim, false);
                }
                self.control(&mut cv, &r.ctl, x0 + cw - 14.0, ry + 24.0, &pal);
            }
            y += gh + 6.0;
        }
        self.content_h = y + self.scroll + 16.0;
        cv.reset_clip();
    }

    /// Zeichnet ein Bedienelement rechtsbündig bis `right`, vertikal mittig um `cy`.
    fn control(&mut self, cv: &mut Sc, ctl: &Ctl, right: f32, cy: f32, pal: &Palette) {
        match ctl {
            Ctl::Switch(key) => {
                let on = self.settings.bool(key);
                let (sw, sh) = (42.0, 26.0);
                let x = right - sw;
                let bg = if on { pal.accent } else { pal.hover };
                cv.fill_rrect_f(x, cy - sh / 2.0, sw, sh, sh / 2.0, &Paint::Solid(bg), false);
                let kx = if on { x + sw - 13.0 } else { x + 13.0 };
                cv.fill_circle(kx, cy + 0.8, 10.5, Color::BLACK.with_alpha(0.18));
                cv.fill_circle(kx, cy, 10.0, Color::WHITE);
                self.hits.push((Rect::new(x as i32, (cy - sh / 2.0) as i32, sw as i32, sh as i32), Hit::Switch(key)));
            }
            Ctl::Seg(key, opts) => {
                let cur = self.settings.get(key).to_string();
                let widths: Vec<f32> = opts.iter().map(|(_, l)| self.measure(l, 12.5, false) + 22.0).collect();
                let total: f32 = widths.iter().sum::<f32>() + 4.0;
                let mut x = right - total;
                cv.fill_rrect_f(x, cy - 15.0, total, 30.0, 9.0, &Paint::Solid(pal.hover), true);
                x += 2.0;
                for ((v, l), bw) in opts.iter().zip(widths) {
                    let on = cur == *v;
                    let hov = self.hover == Some(Hit::Seg(key, v));
                    if on {
                        cv.fill_rrect_f(x, cy - 13.0, bw, 26.0, 7.0, &Paint::Solid(pal.accent), true);
                    } else if hov {
                        cv.fill_rrect_f(x, cy - 13.0, bw, 26.0, 7.0, &Paint::Solid(pal.hover), true);
                    }
                    let c = if on { Color::WHITE } else { pal.text };
                    self.text(cv, x + 11.0, cy + 4.5, l, 12.5, c, on);
                    self.hits.push((Rect::new(x as i32, (cy - 13.0) as i32, bw as i32, 26), Hit::Seg(key, v)));
                    x += bw;
                }
            }
            Ctl::Range(key, lo, hi, dec, unit) => {
                let v = self.settings.num(key, *lo).clamp(*lo, *hi);
                let label = if v == 0.0 && *unit == " min" { "Nie".to_string() } else { format!("{}{}", format!("{:.*}", *dec as usize, v).replace('.', ","), unit) };
                let lw = 64.0;
                self.text(cv, right - lw + (lw - self.measure(&label, 12.5, false)), cy + 4.5, &label, 12.5, pal.text_dim, false);
                let (x1, x0) = (right - lw - 10.0, right - lw - 10.0 - 180.0);
                // Beim Ziehen genau am Zeiger statt in ganzen Schritten, sonst zum Wert gleiten
                let held = matches!(self.drag, Some(Hit::Range(k, ..)) if k == *key);
                let goal = if held { ((self.pointer.0 - x0) / (x1 - x0)).clamp(0.0, 1.0) } else { (v - lo) / (hi - lo) };
                // Hinter dem Ende gibt die Schiene etwas nach
                let pull = if held { anim::rubber(self.pointer.0 - self.pointer.0.clamp(x0, x1), 12.0) } else { 0.0 };
                let now = lucent_ui::time::ticks();
                let ms = |ms: u64| if self.settings.bool("anim.enabled") { ms } else { 0 };
                let (pos, over) = self.knobs.entry(key).or_insert((Anim::fixed(goal), Anim::fixed(0.0)));
                if pos.to != goal {
                    pos.go(goal, now, ms(if held { 60 } else { 240 }), anim::FLUID);
                }
                if over.to != pull {
                    over.go(pull, now, ms(if held { 60 } else { 380 }), if held { anim::FLUID } else { anim::SPRING });
                }
                self.dirty |= pos.running(now) || over.running(now);
                let (t, over) = (pos.value(now), over.value(now));
                let (hit0, hit1) = (x0, x1);
                let (x0, x1) = (x0 + over.min(0.0), x1 + over.max(0.0));
                cv.fill_rrect_f(x0, cy - 2.0, x1 - x0, 4.0, 2.0, &Paint::Solid(pal.hover), false);
                cv.fill_rrect_f(x0, cy - 2.0, (x1 - x0) * t, 4.0, 2.0, &Paint::Solid(pal.accent), false);
                let kx = x0 + (x1 - x0) * t;
                cv.fill_circle(kx, cy + 0.8, 9.5, Color::BLACK.with_alpha(0.2));
                cv.fill_circle(kx, cy, 9.0, Color::WHITE);
                self.hits.push((Rect::new(x0 as i32 - 10, (cy - 14.0) as i32, (x1 - x0) as i32 + 20, 28), Hit::Range(key, *lo, *hi, *dec, hit0, hit1)));
            }
            Ctl::Swatches(key) => {
                let cur = self.settings.get(key).to_ascii_uppercase();
                let n = ACCENTS.len() as f32;
                let mut x = right - n * 24.0 + 12.0;
                for c in ACCENTS {
                    let col = Color::hex(c).unwrap_or(pal.accent);
                    let on = cur == c;
                    let hov = self.hover == Some(Hit::Swatch(key, c));
                    let r = if hov { 10.5 } else { 9.0 };
                    if on {
                        cv.fill_circle(x, cy, 12.5, pal.text);
                        cv.fill_circle(x, cy, 11.0, pal.card.with_alpha(1.0));
                    }
                    cv.fill_circle(x, cy, r, col);
                    self.hits.push((Rect::new(x as i32 - 11, cy as i32 - 11, 22, 22), Hit::Swatch(key, c)));
                    x += 24.0;
                }
            }
            Ctl::Field(i) => {
                let (fw, fh) = (240.0, 30.0);
                let x = right - fw;
                let focused = self.focus_field == Some(*i);
                cv.fill_rrect_f(x, cy - fh / 2.0, fw, fh, 8.0, &Paint::Solid(pal.hover), true);
                if focused {
                    cv.stroke_rrect(Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), 8.0, 2.0, &Paint::Solid(pal.accent), true);
                }
                self.sync_caret();
                self.field_geo[*i] = (x + 10.0, cy, true);
                let t = &self.fields[*i];
                let n = t.chars().count().min(26);
                let idx = |b: usize| t[..b.min(t.len())].chars().count().min(26) as f32;
                if focused && self.caret.has_sel() {
                    let (a, b) = self.caret.range();
                    let (xa, xb) = (x + 10.0 + idx(a) * 8.5, x + 10.0 + idx(b) * 8.5);
                    cv.fill_rrect_f(xa, cy - 9.0, xb - xa, 18.0, 4.0, &Paint::Solid(pal.accent.with_alpha(0.35)), true);
                }
                for k in 0..n {
                    cv.fill_circle(x + 14.0 + k as f32 * 8.5, cy, 3.0, pal.text);
                }
                if focused {
                    let cx = x + 10.0 + idx(self.caret.pos) * 8.5;
                    cv.fill_rect(Rect::new(cx as i32, (cy - 8.0) as i32, 2, 16), pal.accent);
                }
                self.hits.push((Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), Hit::Field(*i)));
            }
            Ctl::Button(label) => {
                let tw = self.measure(label, 13.0, true);
                let (bw, bh) = (tw + 28.0, 30.0);
                let x = right - bw;
                let hov = self.hover == Some(Hit::Button);
                cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, 8.0, &Paint::Solid(if hov { pal.accent.mix(Color::WHITE, 0.12) } else { pal.accent }), true);
                self.text(cv, x + 14.0, cy + 4.5, label, 13.0, Color::WHITE, true);
                self.hits.push((Rect::new(x as i32, (cy - bh / 2.0) as i32, bw as i32, bh as i32), Hit::Button));
                if let Some((m, ok)) = &self.msg {
                    let c = if *ok { Color::rgb(0x32, 0xD7, 0x4B) } else { Color::rgb(0xFF, 0x6B, 0x61) };
                    let m = m.clone();
                    self.text(cv, NAV_W + 32.0, cy + 4.5, &m, 13.0, c, false);
                }
            }
            Ctl::Input(i, placeholder) => {
                let (fw, fh) = (240.0, 30.0);
                let x = right - fw;
                let focused = self.focus_field == Some(*i);
                cv.fill_rrect_f(x, cy - fh / 2.0, fw, fh, 8.0, &Paint::Solid(pal.hover), true);
                if focused {
                    cv.stroke_rrect(Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), 8.0, 2.0, &Paint::Solid(pal.accent), true);
                }
                let t = self.fields[*i].clone();
                self.sync_caret();
                if t.is_empty() && !focused {
                    self.text(cv, x + 10.0, cy + 4.5, placeholder, 13.0, pal.text_dim, false);
                    self.field_geo[*i] = (x + 10.0, cy, false);
                } else {
                    // Langer Text: so verschieben, dass die Schreibmarke sichtbar bleibt
                    let c = if focused { self.caret } else { Caret::at_end(&t) };
                    let cx = self.measure(&t[..c.pos.min(t.len())], 13.0, false);
                    let shift = (cx - (fw - 24.0)).max(0.0);
                    let tx = x + 10.0 - shift;
                    self.field_geo[*i] = (tx, cy, false);
                    cv.set_clip(Rect::new((x + 4.0) as i32, (cy - fh / 2.0) as i32, (fw - 8.0) as i32, fh as i32));
                    if focused && c.has_sel() {
                        let (a, b) = c.range();
                        let xa = tx + self.measure(&t[..a], 13.0, false);
                        let xb = tx + self.measure(&t[..b], 13.0, false);
                        cv.fill_rrect_f(xa, cy - 9.0, xb - xa, 18.0, 4.0, &Paint::Solid(pal.accent.with_alpha(0.35)), true);
                    }
                    self.text(cv, tx, cy + 4.5, &t, 13.0, pal.text, false);
                    if focused {
                        cv.fill_rect(Rect::new((tx + cx) as i32, (cy - 8.0) as i32, 2, 16), pal.accent);
                    }
                    cv.reset_clip();
                }
                self.hits.push((Rect::new(x as i32, (cy - fh / 2.0) as i32, fw as i32, fh as i32), Hit::Field(*i)));
            }
            Ctl::Act(label, i) => {
                let busy = self.job.is_some();
                let tw = self.measure(label, 12.5, true);
                let (bw, bh) = (tw + 24.0, 28.0);
                let x = right - bw;
                let hov = !busy && self.hover == Some(Hit::Act(*i));
                let bg = if busy { pal.hover } else if hov { pal.accent.mix(Color::WHITE, 0.12) } else { pal.accent };
                cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, 8.0, &Paint::Solid(bg), true);
                self.text(cv, x + 12.0, cy + 4.5, label, 12.5, if busy { pal.text_dim } else { Color::WHITE }, true);
                if !busy {
                    self.hits.push((Rect::new(x as i32, (cy - bh / 2.0) as i32, bw as i32, bh as i32), Hit::Act(*i)));
                }
            }
            Ctl::Tools(btns) => {
                let mut x = right;
                for (label, act) in btns.iter().rev() {
                    let tw = self.measure(label, 12.5, true);
                    let (bw, bh) = (tw.max(14.0) + 20.0, 28.0);
                    x -= bw;
                    let hov = act.is_some() && self.hover == act.map(Hit::Act);
                    let bg = if hov { pal.hover.mix(pal.text, 0.08) } else { pal.hover };
                    cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, 8.0, &Paint::Solid(bg), true);
                    let fg = if act.is_some() { pal.text } else { pal.text_dim.mul_alpha(0.5) };
                    self.text(cv, x + (bw - tw) / 2.0, cy + 4.5, label, 12.5, fg, true);
                    if let Some(i) = act {
                        self.hits.push((Rect::new(x as i32, (cy - bh / 2.0) as i32, bw as i32, bh as i32), Hit::Act(*i)));
                    }
                    x -= 6.0;
                }
            }
            Ctl::Badge(t, tone) => {
                let c = match tone {
                    Tone::Ok => Color::rgb(0x30, 0xD1, 0x58),
                    Tone::Ready => pal.accent,
                    Tone::Bad => Color::rgb(0xFF, 0x45, 0x3A),
                };
                let tw = self.measure(t, 12.5, true);
                let (bw, bh) = (tw + 30.0, 26.0);
                let x = right - bw;
                cv.fill_rrect_f(x, cy - bh / 2.0, bw, bh, bh / 2.0, &Paint::Solid(c.mul_alpha(0.2)), true);
                cv.fill_rrect_f(x + 10.0, cy - 3.5, 7.0, 7.0, 3.5, &Paint::Solid(c), true);
                self.text(cv, x + 22.0, cy + 4.5, t, 12.5, c, true);
            }
            Ctl::Text(t) => {
                let maxw = 330.0;
                let s = match &self.regular {
                    Some(f) => f.ellipsize(t, 13.0, maxw),
                    None => t.clone(),
                };
                let tw = self.measure(&s, 13.0, false);
                self.text(cv, right - tw, cy + 4.5, &s, 13.0, pal.text_dim, false);
            }
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| r.contains(x as i32, y as i32)).map(|(_, h)| *h)
    }

    fn click(&mut self, h: Hit) {
        match h {
            Hit::Nav(p) => {
                if self.page != p {
                    self.page = p;
                    self.glide.set(0.0);
                    self.dirty = true;
                    for f in &mut self.fields {
                        wipe(f);
                    }
                    self.msg = None;
                    self.focus_field = None;
                    if p == Page::Wallpaper {
                        self.open_wallpapers();
                    }
                    if p == Page::Bluetooth {
                        self.bt_run(vec!["status".into()], "Lädt …".into());
                    }
                    if p == Page::Network {
                        net_command("scan");
                    }
                    if p == Page::About && self.job.is_none() {
                        self.disks = list_disks();
                    }
                    if p == Page::Apps {
                        self.refresh_account();
                        self.installed = installed_apps();
                        self.focus_field = Some(3);
                    }
                    if p == Page::Store || p == Page::StoreInstalled {
                        self.refresh_account();
                        self.store_open();
                        if p == Page::Store {
                            self.focus_field = Some(9);
                        }
                    }
                    if p == Page::Account {
                        self.refresh_account();
                        self.focus_field = Some(if self.has_pw == Some(true) { 0 } else { 1 });
                    }
                }
            }
            Hit::Seg(k, v) | Hit::Swatch(k, v) => self.set(k, v),
            Hit::Wall(i) => self.click_wallpaper(i as usize),
            Hit::GalCat(c) => {
                if c as usize != self.gal.cat || self.gal.error.is_some() {
                    self.load_gallery(c as usize);
                }
            }
            Hit::Switch(k) => {
                let v = if self.settings.bool(k) { "false" } else { "true" };
                self.set(k, v);
            }
            Hit::Range(..) => {
                self.drag = Some(h);
                self.drag_to(self.pointer.0);
            }
            Hit::Field(i) => {
                self.focus_field = Some(i);
                self.sync_caret();
                let idx = self.field_index_at(i, self.pointer.0);
                let t = self.fields[i].clone();
                let shift = self.mods.shift;
                self.msel.press(&mut self.caret, &t, idx, shift);
                self.dirty = true;
            }
            Hit::Button => self.save_password(),
            Hit::Act(i) if matches!(self.actions.get(i), Some(Action::BarMove(..) | Action::BarRemove(_) | Action::BarAdd(_) | Action::PinToggle(_) | Action::PinMove(..) | Action::AutoToggle(_) | Action::News)) => {
                let a = self.actions[i].clone();
                self.bar_action(a);
            }
            Hit::Act(i) => match self.actions.get(i).cloned() {
                Some(a @ (Action::BtPower(_) | Action::BtScan | Action::BtPair(_) | Action::BtConnect(_) | Action::BtDisconnect(_) | Action::BtRemove(_))) => self.bt_action(a),
                Some(a @ (Action::WifiScan | Action::WifiConnect(..) | Action::WifiSubmit | Action::WifiCancel | Action::WifiDisconnect | Action::WifiForget(_))) => self.wifi_action(a),
                Some(Action::DiskPick(d)) => {
                    self.install_target = Some(d);
                    self.status = None;
                    if self.has_pw == Some(true) {
                        wipe(&mut self.fields[6]);
                        self.focus_field = Some(6);
                    }
                    self.dirty = true;
                }
                Some(Action::Reboot) => init_command("reboot"),
                Some(Action::SetMode(m)) => {
                    let cur = display_info().0;
                    self.settings.set("display.mode_prev", &cur);
                    self.settings.set("display.confirm", "1");
                    // zuletzt: die Shell sieht die Änderung und startet mit dem neuen Modus neu
                    self.set("display.mode", &m);
                }
                Some(Action::TokenEdit) => {
                    self.token_edit = true;
                    self.focus_field = Some(8);
                    self.dirty = true;
                }
                Some(Action::DiskCancel) => {
                    self.install_target = None;
                    wipe(&mut self.fields[6]);
                    self.focus_field = None;
                    self.dirty = true;
                }
                Some(Action::FlatSearch) => self.store_search(),
                Some(Action::SoundDefault(id)) => self.sound_load(Some(id)),
                Some(Action::FlatRun(id)) => {
                    let _ = Command::new(box_bin()).args(["flathub", "starten", &id]).stdin(Stdio::null()).spawn();
                    self.status = Some((format!("{} startet …", self.store.name_of(&id)), true));
                    self.dirty = true;
                }
                Some(a) => self.start(a),
                None => {}
            },
        }
    }

    /// Passwortdienst von lucent-init fragen
    fn refresh_account(&mut self) {
        self.has_pw = lsys::request("/run/lucent/init.sock", b"haspass", 2000).ok().map(|b| b == b"yes");
    }

    fn save_password(&mut self) {
        if self.fields[1] != self.fields[2] {
            self.msg = Some(("Die neuen Passwörter stimmen nicht überein".into(), false));
        } else {
            let req = format!("passwd\n{}\n{}", self.fields[0], self.fields[1]);
            let answer = lsys::request("/run/lucent/init.sock", req.as_bytes(), 5000).ok();
            let removed = self.fields[1].is_empty();
            self.msg = Some(match answer.as_deref() {
                Some(b"ok") if removed => ("Passwort entfernt".into(), true),
                Some(b"ok") => ("Passwort gespeichert".into(), true),
                Some(b"fail") => ("Das aktuelle Passwort ist falsch".into(), false),
                _ => ("Speichern fehlgeschlagen".into(), false),
            });
            if matches!(answer.as_deref(), Some(b"ok")) {
                for f in &mut self.fields {
                    wipe(f);
                }
                self.focus_field = None;
                self.refresh_account();
            }
        }
        self.dirty = true;
    }

    fn key(&mut self, code: u16, pressed: bool) {
        if self.mods.update(code, pressed) || !pressed {
            return;
        }
        let Some(i) = self.focus_field else { return };
        let order: Vec<usize> = match (self.page, self.has_pw == Some(true)) {
            (Page::Network, _) => vec![5],
            (Page::About, true) => vec![8, 6],
            (Page::About, false) => vec![8],
            (Page::Store, true) => vec![9, 4],
            (Page::Store, false) | (Page::StoreInstalled, _) => vec![9],
            (Page::Apps, true) => vec![3, 4],
            (Page::Apps, false) => vec![3],
            (_, true) => vec![0, 1, 2],
            _ => vec![1, 2],
        };
        self.sync_caret();
        let key = keymap::translate(self.layout, code, &self.mods);
        match key {
            Key::Char(_) | Key::Backspace | Key::Delete | Key::Left | Key::Right | Key::Home | Key::End | Key::Insert => {
                let secret = self.field_geo[i].2;
                let mods = self.mods;
                let mut c = self.caret;
                match c.key(&mut self.fields[i], key, &mods, 200, secret) {
                    Out::Ignored => return,
                    Out::Copy(t) => self.clip_out = Some(t),
                    Out::Cut(t) => self.clip_out = Some(t),
                    Out::Paste => self.want_paste = true,
                    Out::Moved | Out::Changed => {}
                }
                self.caret = c;
            }
            Key::Tab | Key::Down => {
                let p = order.iter().position(|&x| x == i).unwrap_or(0);
                self.focus_field = Some(order[(p + 1) % order.len()]);
            }
            Key::Up => {
                let p = order.iter().position(|&x| x == i).unwrap_or(0);
                self.focus_field = Some(order[(p + order.len() - 1) % order.len()]);
            }
            Key::Enter if self.page == Page::Network => self.wifi_action(Action::WifiSubmit),
            Key::Escape if self.page == Page::Network => self.wifi_action(Action::WifiCancel),
            Key::Enter if self.page == Page::Store && i == 9 => {
                self.store_search();
            }
            Key::Enter if self.page == Page::Apps => {
                if i == 3 {
                    self.start(Action::Search);
                }
            }
            Key::Enter => {
                if i == 2 {
                    self.save_password();
                } else {
                    let p = order.iter().position(|&x| x == i).unwrap_or(0);
                    self.focus_field = Some(order[(p + 1).min(order.len() - 1)]);
                }
            }
            Key::Escape => self.focus_field = None,
            _ => return,
        }
        self.msg = None;
        self.dirty = true;
    }

    /// Seite „Bildschirm“: Auflösung, Bildwiederholrate, Skalierung
    fn display_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let (cur, modes) = display_info();
        let mut groups = Vec::new();
        if modes.is_empty() {
            groups.push(Group { title: "Bildschirm", rows: vec![row("Modus", Text("Nicht verfügbar (Desktop läuft nicht)".into()))] });
        } else {
            let (cres, chz) = cur.split_once('@').unwrap_or((&cur, ""));
            let (cres, chz) = (cres.to_string(), chz.to_string());
            let mut rows = vec![row2("Aktuell", "Wechsel startet den Desktop neu (Fenster schließen)", Text(format!("{} · {chz} Hz", cres.replace('x', " × "))))];
            // Auflösungen (je mit der höchsten Bildrate)
            let mut seen: Vec<String> = Vec::new();
            for m in &modes {
                let (res, _) = m.split_once('@').unwrap_or((m, ""));
                if seen.iter().any(|r| r == res) || seen.len() >= 8 {
                    continue;
                }
                seen.push(res.to_string());
                let label = res.replace('x', " × ");
                if res == cres {
                    rows.push(row(label, Text("✓ aktiv".into())));
                } else {
                    let i = self.add_action(Action::SetMode(m.clone()));
                    rows.push(row(label, Act("Wählen".into(), i)));
                }
            }
            groups.push(Group { title: "Auflösung", rows });
            let mut hz = Vec::new();
            for m in modes.iter().filter(|m| m.starts_with(&format!("{cres}@"))) {
                let r = m.rsplit('@').next().unwrap_or("").to_string();
                if r == chz {
                    hz.push(row(format!("{r} Hz"), Text("✓ aktiv".into())));
                } else {
                    let i = self.add_action(Action::SetMode(m.clone()));
                    hz.push(row(format!("{r} Hz"), Act("Wählen".into(), i)));
                }
            }
            if hz.len() > 1 {
                groups.push(Group { title: "Bildwiederholrate", rows: hz });
            }
        }
        groups.push(Group {
            title: "Größe",
            rows: vec![row2("Skalierung", "Text, Leiste, Fenster", Seg("display.scale", &[("auto", "Auto"), ("1", "100 %"), ("1.25", "125 %"), ("1.5", "150 %"), ("2", "200 %")]))],
        });
        groups
    }

    /// Seite „Ton“: Lautstärke direkt an der Soundkarte
    fn sound_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        if self.mixer.is_none() {
            self.mixer = lsys::mixer::Mixer::open();
        }
        let Some(m) = &self.mixer else {
            let mut g = vec![Group { title: "Lautstärke", rows: vec![row("Soundkarte", Text("Keine Soundkarte gefunden".into()))] }];
            g.extend(self.sound_device_groups());
            return g;
        };
        let (vol, muted, card) = (m.volume(), m.muted(), m.card.clone());
        self.settings.set("sound.volume", &vol.to_string());
        self.settings.set("sound.mute", if muted { "true" } else { "false" });
        let mut groups = vec![Group {
            title: "Lautstärke",
            rows: vec![
                row("Soundkarte", Text(if card.is_empty() { "Soundkarte".into() } else { card })),
                row("Lautstärke", Range("sound.volume", 0.0, 100.0, 0, " %")),
                row("Stumm", Switch("sound.mute")),
            ],
        }];
        groups.extend(self.sound_device_groups());
        groups
    }

    /// Ausgabe- und Eingabegeräte (PipeWire im Arch-Container)
    fn sound_device_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        if self.sound_devs.is_none() && self.sound_rx.is_none() {
            self.sound_load(None);
        }
        let Some(devs) = self.sound_devs.clone() else {
            return vec![Group { title: "Geräte", rows: vec![row("Geräte", Text("Werden gesucht …".into()))] }];
        };
        if devs.is_empty() {
            return vec![Group { title: "Geräte", rows: vec![row2("Keine Geräte gefunden", "Der Tondienst läuft im Arch-Container (Einstellungen → Apps)", Text(String::new()))] }];
        }
        let mut groups = Vec::new();
        for (out, title) in [(true, "Ausgabe"), (false, "Eingabe")] {
            let mut rows = Vec::new();
            for (_, id, def, name) in devs.iter().filter(|d| d.0 == out) {
                if *def {
                    rows.push(row(name.clone(), Badge("Aktiv", Tone::Ok)));
                } else {
                    let a = self.add_action(Action::SoundDefault(*id));
                    rows.push(row(name.clone(), Act("Verwenden".into(), a)));
                }
            }
            if rows.is_empty() {
                rows.push(row(if out { "Kein Ausgabegerät" } else { "Kein Mikrofon" }, Text(String::new())));
            }
            groups.push(Group { title, rows });
        }
        groups
    }

    /// Geräteliste im Hintergrund laden (vorher ggf. Standardgerät setzen)
    fn sound_load(&mut self, set: Option<u32>) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.sound_rx = Some(rx);
        std::thread::spawn(move || {
            if let Some(id) = set {
                let _ = Command::new(box_bin()).args(["ton", "standard", &id.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
            let out = Command::new(box_bin()).args(["ton", "liste"]).stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
            let devs = out
                .lines()
                .filter_map(|l| {
                    let mut p = l.splitn(4, '\t');
                    let out = match p.next()? {
                        "aus" => true,
                        "ein" => false,
                        _ => return None,
                    };
                    let id = p.next()?.parse().ok()?;
                    let def = p.next()? == "*";
                    Some((out, id, def, p.next()?.to_string()))
                })
                .collect();
            let _ = tx.send(devs);
        });
    }

    fn sound_busy(&self) -> bool {
        self.sound_rx.is_some()
    }

    fn poll_sound(&mut self) {
        if let Some(Ok(d)) = self.sound_rx.as_ref().map(|r| r.try_recv()) {
            self.sound_devs = Some(d);
            self.sound_rx = None;
            self.dirty = true;
        }
    }

    /// Seite „Netzwerk“: Kabel und WLAN (Zustand von lucent-net)
    fn network_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let net = std::fs::read_to_string(run_file("net")).unwrap_or_default();
        let wifi = std::fs::read_to_string(run_file("wifi")).ok();
        let get = |t: &str, k: &str| t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
        let or_dash = |s: String| if s.is_empty() { "–".to_string() } else { s };
        let mut groups = Vec::new();

        // Verbindung (Adresse, Router, DNS) – egal ob Kabel oder WLAN
        let state = match (get(&net, "state").as_str(), get(&net, "kind").as_str()) {
            ("up", "wifi") => format!("WLAN „{}“", get(&net, "ssid")),
            ("up", _) => "Kabel verbunden".to_string(),
            ("connecting", _) => "Verbinde …".to_string(),
            _ if net.is_empty() => "Netzwerkdienst läuft nicht".to_string(),
            _ => "Nicht verbunden".to_string(),
        };
        let mut rows = vec![row("Status", Text(state))];
        if get(&net, "state") == "up" {
            rows.push(row("Adresse", Text(or_dash(get(&net, "ip")))));
            rows.push(row("Router", Text(or_dash(get(&net, "router")))));
            rows.push(row("DNS", Text(or_dash(get(&net, "dns")))));
        }
        groups.push(Group { title: "Verbindung", rows });

        let Some(w) = wifi else {
            groups.push(Group { title: "WLAN", rows: vec![row("WLAN", Text("Keine WLAN-Karte gefunden".into()))] });
            return groups;
        };
        let cur = get(&w, "ssid");
        let wstate = get(&w, "state");
        let mut rows = Vec::new();
        let status = match wstate.as_str() {
            "connected" => format!("Verbunden mit „{cur}“"),
            "connecting" => format!("Verbinde mit „{cur}“ …"),
            _ => "Nicht verbunden".into(),
        };
        if wstate == "connected" {
            let i = self.add_action(Action::WifiDisconnect);
            rows.push(row2(status, format!("Signal {} dBm", get(&w, "signal")), Act("Trennen".into(), i)));
        } else {
            rows.push(row("Status", Text(status)));
        }
        let err = get(&w, "error");
        if !err.is_empty() {
            rows.push(row("Fehler", Text(err)));
        }
        let scanning = get(&w, "scanning") == "1";
        let i = self.add_action(Action::WifiScan);
        rows.push(row("Netze in der Nähe", if scanning { Text("suche …".into()) } else { Act("Neu suchen".into(), i) }));
        groups.push(Group { title: "WLAN", rows });

        if let Some(t) = self.wifi_target.clone() {
            let i = self.add_action(Action::WifiSubmit);
            let c = self.add_action(Action::WifiCancel);
            groups.push(Group {
                title: "Passwort",
                rows: vec![row(format!("Passwort für „{t}“"), Field(5)), row2("", "", Act("Verbinden".into(), i)), row("", Act("Abbrechen".into(), c))],
            });
        }

        let mut nets = Vec::new();
        let mut saved = Vec::new();
        for l in w.lines().filter_map(|l| l.strip_prefix("net=")) {
            let mut p = l.splitn(4, '\t');
            let (Some(sig), Some(sec), Some(sv), Some(ssid)) = (p.next(), p.next(), p.next(), p.next()) else { continue };
            let sig: i32 = sig.parse().unwrap_or(-90);
            let bars = match sig {
                s if s >= -55 => "●●●●",
                s if s >= -67 => "●●●○",
                s if s >= -78 => "●●○○",
                _ => "●○○○",
            };
            let is_saved = sv == "1";
            let what = match sec {
                "wpa2" => "WPA2",
                "offen" => "offen",
                "wpa3" => "WPA3",
                "veraltet" => "WEP/WPA1 (unsicher, nicht unterstützt)",
                _ => "nicht unterstützt",
            };
            let sub = format!("{bars}  {what}{}", if is_saved { " · gespeichert" } else { "" });
            let ctl = if ssid == cur && wstate != "disconnected" {
                Text(if wstate == "connected" { "verbunden".into() } else { "…".into() })
            } else if sec == "wpa2" || sec == "wpa3" || sec == "offen" {
                let needs_pw = sec != "offen" && !is_saved;
                Act("Verbinden".into(), self.add_action(Action::WifiConnect(ssid.to_string(), needs_pw)))
            } else {
                Text(String::new())
            };
            nets.push(row2(ssid.to_string(), sub, ctl));
            if is_saved {
                saved.push(row(ssid.to_string(), Act("Vergessen".into(), self.add_action(Action::WifiForget(ssid.to_string())))));
            }
            if nets.len() >= 20 {
                break;
            }
        }
        if nets.is_empty() {
            nets.push(row(if scanning { "Suche läuft …" } else { "Keine Netze gefunden" }, Text(String::new())));
        }
        groups.push(Group { title: "Netze", rows: nets });
        if !saved.is_empty() {
            groups.push(Group { title: "Gespeicherte Netze", rows: saved });
        }
        groups
    }

    fn wifi_action(&mut self, a: Action) {
        match a {
            Action::WifiScan => net_command("scan"),
            Action::WifiConnect(ssid, needs_pw) => {
                if needs_pw {
                    wipe(&mut self.fields[5]);
                    self.wifi_target = Some(ssid);
                    self.focus_field = Some(5);
                } else {
                    net_command(&format!("connect\n{ssid}\n"));
                }
            }
            Action::WifiSubmit => {
                if let Some(ssid) = self.wifi_target.take() {
                    let mut cmd = format!("connect\n{ssid}\n{}", self.fields[5]);
                    net_command(&cmd);
                    wipe(&mut cmd);
                    wipe(&mut self.fields[5]);
                    self.focus_field = None;
                }
            }
            Action::WifiCancel => {
                self.wifi_target = None;
                wipe(&mut self.fields[5]);
                self.focus_field = None;
            }
            Action::WifiDisconnect => net_command("disconnect"),
            Action::WifiForget(ssid) => net_command(&format!("forget\n{ssid}")),
            _ => {}
        }
        self.dirty = true;
    }

    /// „Über VitreOS“: auf eine Festplatte installieren
    fn install_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let mut rows = Vec::new();
        if let Some(j) = &self.job {
            if matches!(j.action, Action::Update(_) | Action::Rollback | Action::UpdateAll | Action::AppsUpdate | Action::UpdateCheck | Action::TokenSave | Action::TokenStick) {
                let step = j.last.strip_prefix("schritt=").unwrap_or(&j.last).to_string();
                let what = match j.action {
                    Action::AppsUpdate => "Apps werden aktualisiert",
                    Action::UpdateCheck => "Suche nach Updates",
                    Action::TokenSave | Action::TokenStick => "Lesezugang wird gespeichert",
                    _ => "Update läuft",
                };
                rows.push(row2(what, step, Text("bitte warten …".into())));
                return vec![Group { title: "Updates", rows }];
            }
            if matches!(j.action, Action::DiskInstall(_)) {
                let step = j.last.strip_prefix("schritt=").unwrap_or(&j.last).to_string();
                rows.push(row2("Installation läuft", step, Text("bitte warten …".into())));
                return vec![Group { title: "Installation", rows }];
            }
        }
        if let Some((m, ok)) = self.status.clone() {
            // Update-Ergebnisse zeigt der Bereich „Updates“ selbst deutlich an
            if !m.is_empty() && !(ok && (m.contains("Neustart") || m.contains("aktuell"))) {
                rows.push(row(if ok { "Fertig" } else { "Fehler" }, Text(m)));
            }
        }
        let mut groups = Vec::new();
        {
            let mut u = Vec::new();
            // Ergebnis der letzten Online-Prüfung (lucent-init prüft alle 6 Stunden)
            // LUCENT_UPDATE: anderer Pfad (Vorschau)
            let st = std::fs::read_to_string(std::env::var("LUCENT_UPDATE").unwrap_or_else(|_| "/run/lucent/update".into())).unwrap_or_default();
            let get = |k: &str| st.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
            let check = self.add_action(Action::UpdateCheck);
            let box_ready = std::path::Path::new(BOX_ROOT_DONE).exists();
            let ready = self.sys_ready || std::path::Path::new("/run/lucent/update-bereit").exists() || std::env::var("LUCENT_UPDATE_BEREIT").is_ok();
            let ver = get("version");
            if ready {
                // Heruntergeladen und geprüft: deutlich zum Neustart auffordern
                let r = self.add_action(Action::Reboot);
                let sub = if ver.is_empty() { "Geprüft – wird beim nächsten Neustart installiert".to_string() } else { format!("Version {ver} geprüft – wird beim nächsten Neustart installiert") };
                u.push(row2("Update heruntergeladen", sub, Badge("Bereit", Tone::Ready)));
                u.push(row2("Neustart zum Installieren", "Läuft es nicht, startet wieder die jetzige Fassung", Act("Jetzt neu starten".into(), r)));
            } else {
                match get("stand").as_str() {
                    "neu" => {
                        let all = self.add_action(Action::UpdateAll);
                        let sub = if box_ready { "System und Apps aktualisieren, danach neu starten" } else { "Herunterladen, prüfen, danach neu starten" };
                        u.push(row2(format!("Update verfügbar: {ver}"), format!("Installiert: {}", os_version()), Badge("Neu", Tone::Ready)));
                        u.push(row2("Update installieren", sub, Act("Herunterladen".into(), all)));
                    }
                    "aktuell" => {
                        u.push(row2("VitreOS ist aktuell", format!("Installiert: {}", os_version()), Badge("Aktuell", Tone::Ok)));
                        u.push(row2("Nach Updates suchen", checked_ago(&get("geprueft")), Act("Jetzt prüfen".into(), check)));
                    }
                    "fehler" => {
                        u.push(row2("Prüfen fehlgeschlagen", get("fehler"), Badge("Fehler", Tone::Bad)));
                        u.push(row("Nach Updates suchen", Act("Erneut prüfen".into(), check)));
                    }
                    _ => u.push(row2("Noch nicht geprüft", format!("Installiert: {}", os_version()), Act("Jetzt prüfen".into(), check))),
                }
            }
            if box_ready {
                let apps = self.add_action(Action::AppsUpdate);
                u.push(row2("Apps aus dem Arch-Container", "Wie „pacman -Syu“", Act("Aktualisieren".into(), apps)));
            }
            if self.has_pw == Some(true) && self.install_target.is_none() {
                u.push(row("Passwort", Field(6)));
            }
            if get("zugang") == "nein" || self.token_edit {
                u.push(row2("Lesezugang (GitHub-Token)", "Nur nötig bei einem privaten Repo – leer speichern entfernt ihn", Field(8)));
                let save = self.add_action(Action::TokenSave);
                let stick = self.add_action(Action::TokenStick);
                u.push(row("", Act("Speichern".into(), save)));
                u.push(row2("", format!("Oder „{}“ mit dem Token auf einen USB-Stick legen", "lucentos-zugang.txt"), Act("Vom USB-Stick lesen".into(), stick)));
            } else if !st.is_empty() {
                let edit = self.add_action(Action::TokenEdit);
                u.push(row2("Lesezugang", "eingetragen", Act("Ändern".into(), edit)));
            }
            let usb = self.add_action(Action::Update(None));
            u.push(row2("Von USB-Stick", "„lucentos-update.efi“ und „.sig“ auf einen FAT32-Stick kopieren", Act("Suchen".into(), usb)));
            let back = self.add_action(Action::Rollback);
            u.push(row2("Zurück zur vorherigen Version", "Falls ein Update Probleme macht – deine Dateien, Apps und Einstellungen bleiben", Act("Zurückgehen".into(), back)));
            let news = self.add_action(Action::News);
            u.push(row2("Was ist neu?", "Die Neuigkeiten dieser Version noch einmal ansehen", Act("Anzeigen".into(), news)));
            if !ready && self.status.as_ref().is_some_and(|(m, ok)| *ok && m.contains("Neustart")) {
                let r = self.add_action(Action::Reboot);
                u.push(row("", Act("Jetzt neu starten".into(), r)));
            }
            groups.push(Group { title: "Updates", rows: u });
        }
        if let Some(t) = self.install_target.clone() {
            let d = self.disks.iter().find(|d| d.name == t);
            let what = d.map(|d| format!("{} {}", if d.model.is_empty() { "Datenträger" } else { &d.model }, gb(d.bytes))).unwrap_or_default();
            rows.push(row2(format!("Alle Daten auf {what} werden gelöscht"), format!("/dev/{t} · Einstellungen, Passwort, WLAN, Dateien und Apps werden übernommen"), Text(String::new())));
            if self.has_pw == Some(true) {
                rows.push(row("Passwort", Field(6)));
            }
            let go = self.add_action(Action::DiskInstall(t));
            let no = self.add_action(Action::DiskCancel);
            rows.push(row("", Act("Löschen und installieren".into(), go)));
            rows.push(row("", Act("Abbrechen".into(), no)));
            groups.push(Group { title: "Auf Festplatte installieren", rows });
            return groups;
        }
        let disks: Vec<(String, String, String, bool)> = self
            .disks
            .iter()
            .map(|d| {
                let label = if d.model.is_empty() { format!("/dev/{}", d.name) } else { d.model.clone() };
                let sub = format!("{} · /dev/{}{}", gb(d.bytes), d.name, if d.removable { " · Wechseldatenträger" } else { "" });
                (label, sub, d.name.clone(), d.busy || d.bytes < 4_000_000_000)
            })
            .collect();
        for (label, sub, name, blocked) in disks {
            let ctl = if blocked { Text(if self.disks.iter().any(|d| d.name == name && d.busy) { "läuft gerade".into() } else { "zu klein".into() }) } else { Act("Installieren".into(), self.add_action(Action::DiskPick(name))) };
            rows.push(row2(label, sub, ctl));
        }
        if rows.is_empty() {
            rows.push(row("Keine Festplatte gefunden", Text(String::new())));
        }
        groups.push(Group { title: "Auf Festplatte installieren", rows });
        groups
    }

    fn add_action(&mut self, a: Action) -> usize {
        self.actions.push(a);
        self.actions.len() - 1
    }

    /// Seite „Leiste“: Module, angeheftete Apps, Aussehen
    /// Angeheftete und übrige Apps
    fn bar_app_group(&mut self) -> Group {
        use Ctl::*;
        let apps = bar_apps();
        let classic = self.settings.get("bar.design") == "classic";
        let pinned = pinned_apps(&self.settings, &apps);
        let mut rows = vec![row2("Geöffnete Apps zeigen", "Auch nicht angeheftete Apps, solange ein Fenster offen ist", Switch("bar.running"))];
        for (i, id) in pinned.iter().enumerate() {
            let name = apps.iter().find(|a| &a.0 == id).map(|a| a.1.clone()).unwrap_or_else(|| id.clone());
            let up = if i > 0 { Some(self.add_action(Action::PinMove(i, -1))) } else { None };
            let down = if i + 1 < pinned.len() { Some(self.add_action(Action::PinMove(i, 1))) } else { None };
            let del = Some(self.add_action(Action::PinToggle(id.clone())));
            rows.push(row2(name, if classic { "In der Leiste" } else { "Im Dock" }, Tools(vec![("↑", up), ("↓", down), ("Lösen", del)])));
        }
        for (id, name, _) in apps.iter().filter(|a| !pinned.contains(&a.0)) {
            let i = self.add_action(Action::PinToggle(id.clone()));
            rows.push(row(name.clone(), Act("Anheften".into(), i)));
        }
        Group { title: if classic { "Apps in der Leiste" } else { "Apps im Dock" }, rows }
    }

    fn bar_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let mut groups = vec![Group { title: "Aufbau", rows: vec![design_row()] }];
        if self.settings.get("bar.design") != "classic" {
            groups.push(Group {
                title: "Dock",
                rows: vec![
                    row2("Größe", "Symbole im Dock", Range("bar.height", 26.0, 76.0, 0, " px")),
                    row("Abstand zum Rand", Range("bar.margin", 0.0, 24.0, 0, " px")),
                    row2("Automatisch ausblenden", "Erscheint, wenn der Zeiger den unteren Rand berührt", Switch("bar.autohide")),
                ],
            });
            groups.push(self.bar_app_group());
            groups.push(clock_group());
            return groups;
        }
        let layout = bar_layout(&self.settings);
        let n = layout.len();
        let mut mods = Vec::new();
        for (i, m) in layout.iter().enumerate() {
            let up = if i > 0 { Some(self.add_action(Action::BarMove(i, -1))) } else { None };
            let down = if i + 1 < n { Some(self.add_action(Action::BarMove(i, 1))) } else { None };
            let del = Some(self.add_action(Action::BarRemove(i)));
            let (name, sub) = module_name(m);
            mods.push(row2(name, sub, Tools(vec![("↑", up), ("↓", down), ("Entfernen", del)])));
        }
        if mods.is_empty() {
            mods.push(row2("Keine Module", "Das Logo bleibt trotzdem sichtbar", Text(String::new())));
        }
        groups.push(Group { title: "Module (von links nach rechts)", rows: mods });
        let mut add = Vec::new();
        for m in BAR_MODULES {
            if *m != "sep" && layout.iter().any(|x| x == m) {
                continue;
            }
            let i = self.add_action(Action::BarAdd(m));
            let (name, sub) = module_name(m);
            add.push(row2(name, sub, Act("Hinzufügen".into(), i)));
        }
        let reset = self.add_action(Action::BarAdd("*"));
        add.push(row2("Standard", "Alle Module wie anfangs", Tools(vec![("Zurücksetzen", Some(reset))])));
        groups.push(Group { title: "Modul hinzufügen", rows: add });

        groups.push(self.bar_app_group());
        groups.push(clock_group());
        groups.push(Group {
            title: "Aussehen",
            rows: vec![
                row2("Stil", "Durchgehend: über die ganze Breite, durchscheinend wie bei macOS", Seg("bar.style", &[("island", "Insel"), ("full", "Durchgehend")])),
                row("Position", Seg("bar.position", &[("top", "Oben"), ("bottom", "Unten")])),
                row2("Größe", "Symbole und Uhr wachsen mit", Range("bar.height", 26.0, 76.0, 0, " px")),
                row("Abstand zum Rand", Range("bar.margin", 0.0, 24.0, 0, " px")),
                row("Automatisch ausblenden", Switch("bar.autohide")),
            ],
        });
        groups
    }

    fn bar_action(&mut self, a: Action) {
        match a {
            Action::BarMove(i, d) => {
                let mut l = bar_layout(&self.settings);
                let j = i as i32 + d;
                if i < l.len() && j >= 0 && (j as usize) < l.len() {
                    l.swap(i, j as usize);
                    self.set("bar.layout", &l.join(","));
                }
            }
            Action::BarRemove(i) => {
                let mut l = bar_layout(&self.settings);
                if i < l.len() {
                    l.remove(i);
                    self.set("bar.layout", &l.join(","));
                }
            }
            Action::BarAdd("*") => self.set("bar.layout", BAR_DEFAULT),
            Action::BarAdd(m) => {
                let mut l = bar_layout(&self.settings);
                l.push(m.to_string());
                self.set("bar.layout", &l.join(","));
            }
            Action::News => shell_message("!neuigkeiten"),
            Action::AutoToggle(id) => {
                let mut v: Vec<String> = self.settings.get("session.autostart").split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect();
                match v.iter().position(|x| *x == id) {
                    Some(i) => {
                        v.remove(i);
                    }
                    None => v.push(id),
                }
                self.set("session.autostart", &v.join(","));
            }
            Action::PinToggle(id) => {
                let apps = bar_apps();
                let mut p = pinned_apps(&self.settings, &apps);
                if let Some(k) = p.iter().position(|x| *x == id) {
                    p.remove(k);
                } else {
                    p.push(id);
                }
                self.set("bar.pinned", &if p.is_empty() { "-".to_string() } else { p.join(",") });
            }
            Action::PinMove(i, d) => {
                let apps = bar_apps();
                let mut p = pinned_apps(&self.settings, &apps);
                let j = i as i32 + d;
                if i < p.len() && j >= 0 && (j as usize) < p.len() {
                    p.swap(i, j as usize);
                    self.set("bar.pinned", &p.join(","));
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    /// Seite „Apps“: Arch-Container, installierte Apps, Suche
    /// Zeilen für einen laufenden Auftrag oder die letzte Meldung
    fn job_rows(&self) -> Vec<Row> {
        use Ctl::*;
        let mut v = Vec::new();
        if let Some(j) = &self.job {
            let what = match &j.action {
                Action::WifiScan | Action::WifiConnect(..) | Action::WifiSubmit | Action::WifiCancel | Action::WifiDisconnect | Action::WifiForget(_) | Action::BtPower(_) | Action::BtScan | Action::BtPair(_) | Action::BtConnect(_) | Action::BtDisconnect(_) | Action::BtRemove(_) => String::new(),
                Action::DiskPick(_) | Action::DiskCancel | Action::DiskInstall(_) | Action::Update(_) | Action::Rollback | Action::Reboot => String::new(),
                Action::UpdateCheck | Action::UpdateAll | Action::TokenSave | Action::TokenStick | Action::TokenEdit | Action::SetMode(_) => String::new(),
                Action::AppsUpdate => "Apps werden aktualisiert".to_string(),
                Action::Setup => "Einrichten".to_string(),
                Action::Search => "Suche".to_string(),
                Action::Install(p) => format!("Installiere {p}"),
                Action::Remove(p) => format!("Entferne {p}"),
                Action::BarMove(..) | Action::BarRemove(_) | Action::BarAdd(_) | Action::PinToggle(_) | Action::PinMove(..) | Action::AutoToggle(_) | Action::News => String::new(),
                Action::FlatSetup => "Flathub wird eingerichtet".to_string(),
                Action::FlatInstall(id) => format!("Installiere {}", self.store.name_of(id)),
                Action::FlatRemove(id) => format!("Entferne {}", self.store.name_of(id)),
                Action::FlatUpdate => "Flathub-Apps werden aktualisiert".to_string(),
                Action::FlatRun(_) | Action::FlatSearch | Action::SoundDefault(_) => String::new(),
            };
            v.push(row2(what, j.last.clone(), Text("läuft …".into())));
        } else if let Some((m, _)) = &self.status {
            v.push(row("Status", Text(m.clone())));
        }
        v
    }

    /// Apps, die nach dem Anmelden von selbst starten
    fn autostart_group(&mut self) -> Group {
        let on: Vec<String> = self.settings.get("session.autostart").split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect();
        let mut all = bar_apps();
        // Gewählte zuerst
        all.sort_by_key(|(id, ..)| !on.contains(id));
        let rows = all
            .into_iter()
            .map(|(id, name, _)| {
                let chosen = on.contains(&id);
                let i = self.add_action(Action::AutoToggle(id));
                row2(name, if chosen { "Startet nach dem Anmelden" } else { "" }, Ctl::Act(if chosen { "Nicht mehr starten" } else { "Hinzufügen" }.into(), i))
            })
            .collect();
        Group { title: "Autostart", rows }
    }

    fn apps_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let mut groups = Vec::new();
        if !self.store_mode {
            groups.push(self.autostart_group());
        }
        let mut state = Vec::new();
        if !std::path::Path::new(BOX_ROOT_DONE).exists() {
            let i = self.add_action(Action::Setup);
            state.push(row2("Apps aus Arch Linux", "Einmalig einrichten, lädt etwa 1 GB", Act("Einrichten".into(), i)));
        }
        state.extend(self.job_rows());
        if !state.is_empty() {
            groups.push(Group { title: "Status", rows: state });
        }
        if !std::path::Path::new(BOX_ROOT_DONE).exists() {
            return groups;
        }
        let mut inst = Vec::new();
        for (name, pkg) in self.installed.clone() {
            let i = self.add_action(Action::Remove(pkg.clone()));
            inst.push(row2(name, format!("Paket {pkg}"), Act("Entfernen".into(), i)));
        }
        if inst.is_empty() {
            inst.push(row("Noch keine Apps installiert", Text(String::new())));
        }
        groups.push(Group { title: "Installiert", rows: inst });
        let mut find = vec![row("Paket suchen", Input(3, "z. B. gimp, vlc …"))];
        if self.has_pw == Some(true) {
            find.push(row("Passwort für Änderungen", Field(4)));
        }
        groups.push(Group { title: "Neue Apps (Arch-Pakete und AUR)", rows: find });
        if !self.results.is_empty() {
            let mut res = Vec::new();
            for p in self.results.clone().into_iter().take(40) {
                let ctl = if p.inst { Text("installiert".into()) } else { Act("Installieren".into(), self.add_action(Action::Install(p.name.clone()))) };
                let (src, ver) = p.ver.strip_prefix("aur/").map(|v| ("AUR · ", v)).unwrap_or(("", &p.ver));
                res.push(row2(format!("{}  {ver}", p.name), format!("{src}{}", p.desc), ctl));
            }
            groups.push(Group { title: "Treffer", rows: res });
        }
        groups
    }

    /// lucent-box im Hintergrund starten
    fn start(&mut self, a: Action) {
        if self.job.is_some() {
            return;
        }
        let mut c = Command::new(if matches!(a, Action::DiskInstall(_) | Action::Update(_) | Action::Rollback | Action::UpdateCheck | Action::UpdateAll | Action::TokenSave | Action::TokenStick) { install_bin() } else { box_bin() });
        let mut needs_pw = false;
        let mut pw_field = 4;
        // Zweite Zeile auf stdin (Token), Passwort aus einer Kette statt aus dem Feld
        let mut extra: Option<String> = None;
        let mut pw_override: Option<String> = None;
        match &a {
            // Leisten-Aktionen laufen nie als Hintergrundauftrag
            Action::BarMove(..) | Action::BarRemove(_) | Action::BarAdd(_) | Action::PinToggle(_) | Action::PinMove(..) | Action::FlatRun(_) | Action::FlatSearch | Action::SoundDefault(_) | Action::AutoToggle(_) | Action::News => return,
            Action::DiskInstall(d) => {
                c.args(["auf", d, "--ja"]);
                needs_pw = self.has_pw == Some(true);
                pw_field = 6;
                if needs_pw && self.fields[6].is_empty() {
                    self.status = Some(("Bitte zuerst das Passwort eingeben".into(), false));
                    self.focus_field = Some(6);
                    self.dirty = true;
                    return;
                }
                self.install_target = None;
            }
            Action::DiskPick(_) | Action::DiskCancel | Action::Reboot | Action::TokenEdit | Action::SetMode(_) => return,
            Action::UpdateCheck => {
                c.arg("pruefen");
            }
            Action::UpdateAll | Action::AppsUpdate | Action::TokenSave | Action::TokenStick => {
                match &a {
                    Action::UpdateAll => {
                        c.args(["aktualisieren", "online"]);
                    }
                    Action::AppsUpdate => {
                        c.arg("aktualisieren");
                    }
                    Action::TokenSave => {
                        c.arg("zugang");
                        // Leeres Feld entfernt den Lesezugang (öffentliches Repo braucht keinen)
                        let t = self.fields[8].trim().to_string();
                        extra = Some(t);
                    }
                    _ => {
                        c.args(["zugang", "--stick"]);
                    }
                }
                needs_pw = self.has_pw == Some(true);
                pw_field = 6;
                if let Some(p) = self.chain_pw.take() {
                    pw_override = Some(p);
                } else if needs_pw && self.fields[6].is_empty() {
                    self.status = Some(("Bitte zuerst das Passwort eingeben".into(), false));
                    self.focus_field = Some(6);
                    self.dirty = true;
                    return;
                }
                if matches!(a, Action::UpdateAll) && needs_pw && std::path::Path::new(BOX_ROOT_DONE).exists() {
                    // für den zweiten Schritt (Apps) aufheben
                    self.chain_pw = Some(self.fields[6].clone());
                }
            }
            Action::Update(_) | Action::Rollback => {
                match &a {
                    Action::Update(Some(u)) => {
                        c.args(["aktualisieren", u]);
                    }
                    Action::Update(None) => {
                        c.arg("aktualisieren");
                    }
                    _ => {
                        c.arg("zurueck");
                    }
                }
                needs_pw = self.has_pw == Some(true);
                pw_field = 6;
                if needs_pw && self.fields[6].is_empty() {
                    self.status = Some(("Bitte zuerst das Passwort eingeben".into(), false));
                    self.focus_field = Some(6);
                    self.dirty = true;
                    return;
                }
            }
            Action::Setup => {
                c.arg("einrichten");
            }
            Action::FlatSetup => {
                c.args(["flathub", "einrichten"]);
                needs_pw = self.has_pw == Some(true);
                if needs_pw && self.fields[4].is_empty() {
                    self.status = Some(("Bitte zuerst das Passwort eingeben".into(), false));
                    self.focus_field = Some(4);
                    self.dirty = true;
                    return;
                }
            }
            Action::FlatInstall(id) => {
                c.args(["flathub", "installieren", id]);
            }
            Action::FlatRemove(id) => {
                c.args(["flathub", "entfernen", id]);
            }
            Action::FlatUpdate => {
                c.args(["flathub", "aktualisieren"]);
            }
            Action::Search => {
                let terms: Vec<String> = self.fields[3].split_whitespace().filter(|t| !t.starts_with('-')).map(String::from).collect();
                if terms.is_empty() {
                    return;
                }
                c.arg("suche").args(terms);
            }
            Action::WifiScan | Action::WifiConnect(..) | Action::WifiSubmit | Action::WifiCancel | Action::WifiDisconnect | Action::WifiForget(_) | Action::BtPower(_) | Action::BtScan | Action::BtPair(_) | Action::BtConnect(_) | Action::BtDisconnect(_) | Action::BtRemove(_) => return,
            Action::Install(p) | Action::Remove(p) => {
                c.arg(if matches!(a, Action::Install(_)) { "installieren" } else { "entfernen" }).arg(p);
                needs_pw = self.has_pw == Some(true);
                if needs_pw && self.fields[4].is_empty() {
                    self.status = Some(("Bitte zuerst das Passwort eingeben".into(), false));
                    self.focus_field = Some(4);
                    self.dirty = true;
                    return;
                }
            }
        }
        c.stdin(if needs_pw || extra.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                self.status = Some((format!("lucent-box: {e}"), false));
                self.dirty = true;
                return;
            }
        };
        if let Some(mut si) = child.stdin.take() {
            let mut line = String::new();
            if needs_pw {
                line = pw_override.take().unwrap_or_else(|| self.fields[pw_field].clone());
                line.push('\n');
            }
            if let Some(e) = extra.as_mut() {
                line.push_str(e);
                line.push('\n');
                wipe(e);
            }
            let _ = si.write_all(line.as_bytes());
            wipe(&mut line);
        }
        if let Some(p) = pw_override.as_mut() {
            wipe(p);
        }
        wipe(&mut self.fields[6]);
        if matches!(a, Action::TokenSave) {
            wipe(&mut self.fields[8]);
        }
        #[allow(unused_mut)]
        let mut fds = [-1, -1];
        #[cfg(unix)]
        {
            if let Some(o) = child.stdout.take() {
                fds[0] = o.into_raw_fd();
            }
            if let Some(e) = child.stderr.take() {
                fds[1] = e.into_raw_fd();
            }
        }
        for fd in fds {
            if fd >= 0 {
                let fl = lsys::fcntl(fd, 3, 0).unwrap_or(0); // F_GETFL
                let _ = lsys::fcntl(fd, 4, fl | 0o4000); // F_SETFL O_NONBLOCK
            }
        }
        self.status = None;
        self.job = Some(Job { action: a, child, fds, out: Vec::new(), last: String::new() });
        self.dirty = true;
    }

    fn job_fds(&self) -> Vec<lsys::PollFd> {
        self.job.as_ref().map(|j| j.fds.iter().filter(|&&f| f >= 0).map(|&f| lsys::PollFd::new(f)).collect()).unwrap_or_default()
    }

    /// Ausgabe des Hintergrundauftrags lesen; am Ende auswerten
    fn pump_job(&mut self) {
        let Some(j) = &mut self.job else { return };
        let mut buf = [0u8; 8192];
        for k in 0..2 {
            let fd = j.fds[k];
            if fd < 0 {
                continue;
            }
            loop {
                match lsys::read(fd, &mut buf) {
                    Ok(0) => {
                        lsys::close(fd);
                        j.fds[k] = -1;
                        break;
                    }
                    Ok(n) => {
                        if k == 0 {
                            j.out.extend_from_slice(&buf[..n]);
                        }
                        let t = String::from_utf8_lossy(&buf[..n]);
                        if let Some(l) = t.split(['\n', '\r']).map(str::trim).rfind(|l| !l.is_empty()) {
                            if !matches!(j.action, Action::Search) || k == 1 {
                                j.last = l.chars().take(120).collect();
                            }
                        }
                        self.dirty = true;
                    }
                    Err(e) if e == lsys::Errno::EAGAIN => break,
                    Err(_) => {
                        lsys::close(fd);
                        j.fds[k] = -1;
                        break;
                    }
                }
            }
        }
        if j.fds != [-1, -1] {
            return;
        }
        let mut j = self.job.take().unwrap();
        let ok = j.child.wait().map(|s| s.success()).unwrap_or(false);
        let err = if j.last.is_empty() {
            "fehlgeschlagen".to_string()
        } else {
            j.last.trim_start_matches("lucent-box: ").trim_start_matches("lucent-install: ").trim_start_matches("fehler=").to_string()
        };
        self.status = Some(match (&j.action, ok) {
            (Action::WifiScan | Action::WifiConnect(..) | Action::WifiSubmit | Action::WifiCancel | Action::WifiDisconnect | Action::WifiForget(_) | Action::BtPower(_) | Action::BtScan | Action::BtPair(_) | Action::BtConnect(_) | Action::BtDisconnect(_) | Action::BtRemove(_), _) => (String::new(), ok),
            (Action::Search, true) => {
                self.results = parse_search(&j.out);
                if self.results.is_empty() {
                    ("Keine Treffer".into(), false)
                } else {
                    return self.finish_ok();
                }
            }
            (Action::Install(p), true) => {
                self.results.iter_mut().filter(|r| r.name == *p).for_each(|r| r.inst = true);
                (format!("{p} ist installiert und im Startmenü"), true)
            }
            (Action::Remove(p), true) => {
                self.results.iter_mut().filter(|r| r.name == *p).for_each(|r| r.inst = false);
                (format!("{p} wurde entfernt"), true)
            }
            (Action::Setup, true) => {
                if self.store_mode {
                    self.store_open();
                }
                ("Eingerichtet – jetzt kannst du Apps suchen".into(), true)
            }
            (Action::DiskInstall(_), true) => {
                self.disks = list_disks();
                ("Installiert. Ausschalten, den USB-Stick abziehen und neu starten.".into(), true)
            }
            (Action::DiskPick(_) | Action::DiskCancel | Action::Reboot | Action::TokenEdit | Action::SetMode(_), _) => (String::new(), ok),
            (Action::Update(_), true) => ("Update geprüft und bereit – beim nächsten Neustart wird es gestartet. Läuft es nicht, startet wieder die jetzige Fassung.".into(), true),
            (Action::Rollback, true) => ("Vorherige Version ist bereit – Neustart zum Übernehmen. Zurück zur neuen kommst du genauso.".into(), true),
            (Action::UpdateCheck, true) => (String::new(), true),
            (Action::UpdateAll, true) => {
                self.sys_ready = true;
                ("Update geprüft und bereit – Neustart zum Übernehmen. Läuft es nicht, startet wieder die jetzige Fassung.".into(), true)
            }
            (Action::UpdateAll, false) if err.contains("ist aktuell") => ("VitreOS ist aktuell".into(), true),
            (Action::AppsUpdate, true) if self.sys_ready => ("System und Apps aktualisiert – Neustart zum Übernehmen".into(), true),
            (Action::AppsUpdate, true) => ("Apps sind auf dem neuesten Stand".into(), true),
            (Action::TokenSave | Action::TokenStick, true) => {
                self.token_edit = false;
                ("Lesezugang gespeichert".into(), true)
            }
            (Action::BarMove(..) | Action::BarRemove(_) | Action::BarAdd(_) | Action::PinToggle(_) | Action::PinMove(..) | Action::AutoToggle(_) | Action::News, true) => (String::new(), true),
            (Action::FlatSetup, true) => {
                self.store_open();
                ("Flathub ist eingerichtet – jetzt kannst du Apps installieren".into(), true)
            }
            (Action::FlatInstall(id), true) => {
                let n = self.store.name_of(id);
                self.store_open();
                (format!("{n} ist installiert und im Startmenü"), true)
            }
            (Action::FlatRemove(id), true) => {
                let n = self.store.name_of(id);
                self.store_open();
                (format!("{n} wurde entfernt"), true)
            }
            (Action::FlatRun(_) | Action::FlatSearch | Action::SoundDefault(_), true) => (String::new(), true),
            (Action::FlatUpdate, true) => ("Flathub-Apps sind auf dem neuesten Stand".into(), true),
            (_, false) => (err, false),
        });
        if ok && matches!(j.action, Action::Install(_) | Action::Remove(_)) {
            wipe(&mut self.fields[4]);
        }
        // Wie „pacman -Syu“: nach dem System gleich die Apps; nach neuem Zugang gleich prüfen
        let sys_done = matches!(j.action, Action::UpdateAll) && self.status.as_ref().is_some_and(|s| s.1);
        if sys_done && std::path::Path::new(BOX_ROOT_DONE).exists() {
            let before = self.status.clone();
            self.start(Action::AppsUpdate);
            if self.job.is_some() {
                self.status = before;
            }
        } else if matches!(j.action, Action::TokenSave | Action::TokenStick) && ok {
            self.start(Action::UpdateCheck);
        }
        if let Some(p) = self.chain_pw.as_mut() {
            if self.job.is_none() {
                wipe(p);
            }
        }
        if self.job.is_none() {
            self.chain_pw = None;
        }
        self.installed = installed_apps();
        self.dirty = true;
    }

    fn finish_ok(&mut self) {
        self.status = None;
        self.dirty = true;
    }

    fn drag_to(&mut self, x: f32) {
        if let Some(Hit::Range(k, lo, hi, dec, x0, x1)) = self.drag {
            let t = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let v = lo + (hi - lo) * t;
            self.dirty = true;
            let s = format!("{:.*}", dec as usize, v);
            self.set(k, &s);
        }
    }

    /// Fokus gewechselt? Dann Schreibmarke ans Ende
    fn sync_caret(&mut self) {
        if self.caret_field != self.focus_field {
            self.caret_field = self.focus_field;
            self.caret = self.focus_field.map(|i| Caret::at_end(&self.fields[i])).unwrap_or_default();
        }
        if let Some(i) = self.focus_field {
            self.caret.fix(&self.fields[i]);
        }
    }

    /// Byte-Position im Feld `i` an der x-Koordinate
    fn field_index_at(&self, i: usize, x: f32) -> usize {
        let (x0, _, secret) = self.field_geo[i];
        let t = &self.fields[i];
        if secret {
            Caret::index_at(t, x - x0, |p| p.chars().count() as f32 * 8.5)
        } else {
            Caret::index_at(t, x - x0, |p| self.measure(p, 13.0, false))
        }
    }

    /// Text aus der Zwischenablage ins fokussierte Feld
    fn paste(&mut self, text: &str) {
        let Some(i) = self.focus_field else { return };
        self.sync_caret();
        let mut c = self.caret;
        c.insert(&mut self.fields[i], text, 200);
        self.caret = c;
        self.msg = None;
        self.dirty = true;
    }

    fn motion(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.msel.dragging() {
            if let Some(i) = self.focus_field {
                let idx = self.field_index_at(i, x);
                if self.msel.drag(&mut self.caret, idx) {
                    self.dirty = true;
                }
            }
            return;
        }
        if self.drag.is_some() {
            self.drag_to(x);
            return;
        }
        let h = self.hit_at(x, y);
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    fn scroll_by(&mut self, dy: f32, view_h: f32) {
        let max = (self.content_h - view_h).max(0.0);
        self.glide.scroll(dy * 40.0, max, lucent_ui::time::ticks(), self.settings.bool("anim.enabled"));
        self.dirty = true;
    }
}

fn clip_test(what: &str, text: &str) -> i32 {
    let mut win = match Window::open("Zwischenablage", "clip-test", 120, 60) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let start = std::time::Instant::now();
    let mut set = false;
    while start.elapsed().as_secs() < 6 {
        let Ok(evs) = win.wait(100, &mut []) else { return 2 };
        for e in evs {
            if matches!(e, Event::Configure { .. }) && win.can_draw() {
                win.draw(|px, _, _| px.fill(0xff20_2020));
            }
        }
        if !win.configured || start.elapsed().as_millis() < 500 {
            continue;
        }
        match what {
            "setze" if !set => {
                win.set_clipboard(text);
                set = true;
                eprintln!("Zwischenablage gesetzt");
            }
            "lies" => {
                if let Some(t) = win.clipboard() {
                    println!("{t}");
                    return 0;
                }
            }
            _ => {}
        }
    }
    if what == "setze" {
        0
    } else {
        1
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `lucent-settings modus 1920x1080@60`: wie „Wählen“ auf der Seite Bildschirm
    if args.len() == 3 && args[1] == "modus" {
        let mut s = lucent_ui::settings::Settings::load();
        let (cur, modes) = display_info();
        // „1024x768“ ohne Bildrate: der erste passende Modus
        let want = modes.iter().find(|m| **m == args[2] || m.starts_with(&format!("{}@", args[2]))).cloned();
        let Some(want) = want else {
            eprintln!("lucent-settings: Modus {} gibt es nicht. Möglich: {}", args[2], modes.join(" "));
            std::process::exit(1);
        };
        s.set("display.mode_prev", &cur);
        s.set("display.confirm", "1");
        s.set("display.mode", &want);
        if let Err(e) = s.save() {
            eprintln!("lucent-settings: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Test der Zwischenablage: `--zwischenablage setze TEXT` / `--zwischenablage lies`
    if args.len() > 2 && args[1] == "--zwischenablage" {
        std::process::exit(clip_test(&args[2], args.get(3).map(|s| s.as_str()).unwrap_or("")));
    }
    if args.len() > 2 && args[1] == "--preview" {
        let page = match args.get(3).map(|s| s.as_str()) {
            Some("bar") => Page::Bar,
            Some("windows") => Page::Windows,
            Some("input") => Page::Input,
            Some("display") => Page::Display,
            Some("sound") => Page::Sound,
            Some("network") => Page::Network,
            Some("apps") => Page::Apps,
            Some("store") => Page::Store,
            Some("hintergrund") => Page::Wallpaper,
            Some("bluetooth") => Page::Bluetooth,
            Some("power") => Page::Power,
            Some("account") => Page::Account,
            Some("about") => Page::About,
            _ => Page::Look,
        };
        let mut app = App::new(args.get(4).map(|s| s.as_str()).unwrap_or("/usr/share/fonts/lucent"));
        app.page = page;
        if page == Page::About {
            app.disks = list_disks();
        }
        // Vorschau: LUCENT_BT=Ausgabe von `lucent-box bt status` (\n und \t als Text)
        if page == Page::Bluetooth {
            let demo = std::env::var("LUCENT_BT").unwrap_or_else(|_| "adapter=0".into()).replace("\\n", "\n").replace("\\t", "\t");
            parse_bt(&demo, &mut app.bt);
        }
        if page == Page::Wallpaper {
            app.open_wallpapers();
            // Mit LUCENT_GALERIE=1 auf die Online-Galerie warten (braucht Netz)
            let wait = std::env::var("LUCENT_GALERIE").is_ok();
            let t = std::time::Instant::now();
            while wait && app.gallery_busy() && t.elapsed().as_secs() < 60 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                app.poll_gallery();
            }
            app.poll_gallery();
        }
        if page == Page::Store {
            // Vorschau: Store mit echten Flathub-Daten (braucht Netz), Status aus LUCENT_BOX
            app.store_mode = true;
            app.store_open();
            let t = std::time::Instant::now();
            while app.store_busy() && t.elapsed().as_secs() < 60 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                app.poll_store();
                // Symbole erst nach der Liste anfordern
                let ids: Vec<String> = app.store.items.iter().take(12).map(|a| a.id.clone()).collect();
                for id in ids {
                    let a = app.store.names.get(&id).cloned();
                    if let Some(a) = a {
                        app.store.want_icon(&a);
                    }
                }
            }
            app.poll_store();
        }
        if app.page == Page::Sound {
            // Vorschau: Geräteliste abwarten (LUCENT_BOX kann ein Testskript sein)
            app.sound_load(None);
            let t = std::time::Instant::now();
            while app.sound_busy() && t.elapsed().as_secs() < 10 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                app.poll_sound();
            }
        }
        app.k = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(1.0);
        // LUCENT_HOEHE: höhere Vorschau (um lange Seiten ganz zu sehen)
        let hh = std::env::var("LUCENT_HOEHE").ok().and_then(|v| v.parse().ok()).unwrap_or(H);
        let (pw, ph) = ((W as f32 * app.k).round() as i32, (hh as f32 * app.k).round() as i32);
        let mut img = Image::new(pw, ph);
        lucent_ui::glass::preview_backdrop(&mut img, &app.pal);
        let mut layer = Image::new(pw, ph);
        app.draw(&mut layer.px, pw, ph);
        img.canvas().draw_image(&layer, 0, 0, 1.0);
        if let Err(e) = std::fs::write(&args[2], lucent_ui::png::encode(&img)) {
            eprintln!("{}: {e}", args[2]);
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = run() {
        eprintln!("lucent-settings: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut app = App::new(std::env::var("LUCENT_FONTS").as_deref().unwrap_or("/usr/share/fonts/lucent"));
    // `lucent-settings store`: als eigene App „Store“ (Flathub und Arch-Pakete)
    let args: Vec<String> = std::env::args().collect();
    let store = args.get(1).map(String::as_str) == Some("store");
    let mut win = if store { Window::open_with("Store", "store", W, H, true)? } else { Window::open_with("Einstellungen", "settings", W, H, true)? };
    if store {
        app.store_mode = true;
        app.page = Page::Apps;
        app.click(Hit::Nav(Page::Store));
    }
    // `lucent-settings apps [suchbegriff]` öffnet direkt die Seite „Apps“
    if args.get(1).map(String::as_str) == Some("netzwerk") {
        app.click(Hit::Nav(Page::Network));
        // aus dem WLAN-Menü der Leiste: gleich nach dem Passwort fragen
        if let Some(ssid) = args.get(2) {
            app.wifi_action(Action::WifiConnect(ssid.clone(), true));
        }
    }
    if args.get(1).map(String::as_str) == Some("bluetooth") {
        app.click(Hit::Nav(Page::Bluetooth));
    }
    if args.get(1).map(String::as_str) == Some("hintergrund") {
        app.click(Hit::Nav(Page::Wallpaper));
    }
    if args.get(1).map(String::as_str) == Some("apps") {
        app.click(Hit::Nav(Page::Apps));
        if let Some(t) = args.get(2) {
            app.fields[3] = t.clone();
            app.start(Action::Search);
        }
    }
    let (mut vw, mut vh) = (W, H);
    // Änderungen von außen (z. B. Datei von Hand bearbeitet) übernehmen
    let notify = lsys::inotify_init().map_err(|e| e.to_string())?;
    let path = Settings::path();
    let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    let _ = lsys::inotify_add_watch(notify, &dir, lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);
    let _ = lsys::inotify_add_watch(notify, "/run/lucent", lsys::IN_CLOSE_WRITE | lsys::IN_MOVED_TO);

    loop {
        let mut extra = vec![lsys::PollFd::new(notify)];
        extra.extend(app.job_fds());
        let events = win.wait(if app.gallery_busy() || app.bt_busy() || app.page == Page::Bluetooth || app.store_busy() || app.sound_busy() { 100 } else { -1 }, &mut extra)?;
        app.poll_gallery();
        app.poll_store();
        app.poll_sound();
        app.poll_bt();
        app.poll_pads();
        if extra.len() > 1 {
            app.pump_job();
        }
        if extra[0].readable() {
            let names = lsys::inotify_drain(notify);
            if app.page == Page::Network && names.iter().any(|n| n == "net" || n == "wifi") {
                app.dirty = true;
            }
            let s = Settings::load();
            if s != app.settings {
                app.settings = s;
                app.pal = Palette::from_settings(&app.settings);
                app.dirty = true;
            }
        }
        for ev in events {
            match ev {
                Event::Close => return Ok(()),
                Event::Configure { w, h, .. } => {
                    vw = w;
                    vh = h;
                    app.dirty = true;
                }
                Event::Motion(x, y) => app.motion(x / app.k, y / app.k),
                Event::Scale(k) => {
                    app.k = k;
                    app.dirty = true;
                }
                Event::Button(0x110, true) => {
                    if let Some(h) = app.hit_at(app.pointer.0, app.pointer.1) {
                        app.click(h);
                    }
                }
                Event::Button(0x110, false) => {
                    app.dirty |= app.drag.take().is_some();
                    app.msel.release();
                }
                Event::Scroll(_, dy) => app.scroll_by(dy, vh as f32 / app.k),
                Event::PointerLeave => {
                    app.drag = None;
                    if app.hover.take().is_some() {
                        app.dirty = true;
                    }
                }
                Event::Key(code, pressed) => app.key(code as u16, pressed),
                Event::Focus(false) => app.mods = Mods::default(),
                _ => {}
            }
        }
        // Zwischenablage
        if let Some(t) = app.clip_out.take() {
            win.set_clipboard(&t);
        }
        if std::mem::take(&mut app.want_paste) {
            if let Some(t) = win.clipboard() {
                app.paste(&t);
            }
        }
        // Über Textfeldern den Textcursor zeigen
        win.set_cursor_shape(if matches!(app.hover, Some(Hit::Field(_))) || app.msel.dragging() { 9 } else { 1 });
        if app.dirty && win.can_draw() {
            app.dirty = false;
            let _ = vw;
            win.draw(|px, w, h| app.draw(px, w, h));
        }
    }
}

/// Schnittstelle für die Browser-Vorschau (lucent-web): dieselbe App, ohne Wayland
#[cfg(target_arch = "wasm32")]
pub mod web {
    use super::*;

    pub struct SettingsApp(App);

    pub const SIZE: (i32, i32) = (W, H);

    impl SettingsApp {
        pub fn new() -> SettingsApp {
            SettingsApp(App::new("/usr/share/fonts/lucent"))
        }
        pub fn set_scale(&mut self, k: f32) {
            self.0.k = k;
            self.0.dirty = true;
        }
        pub fn settings(&self) -> &Settings {
            &self.0.settings
        }
        pub fn take_dirty(&mut self) -> bool {
            std::mem::take(&mut self.0.dirty)
        }
        pub fn draw(&mut self, px: &mut [u32], w: i32, h: i32) {
            self.0.draw(px, w, h);
        }
        pub fn motion(&mut self, x: f32, y: f32) {
            self.0.motion(x, y);
        }
        pub fn button(&mut self, pressed: bool) {
            if pressed {
                if let Some(h) = self.0.hit_at(self.0.pointer.0, self.0.pointer.1) {
                    self.0.click(h);
                }
            } else {
                self.0.dirty |= self.0.drag.take().is_some();
            }
        }
        pub fn scroll(&mut self, dy: f32, view_h: f32) {
            self.0.scroll_by(dy, view_h);
        }
        pub fn key(&mut self, code: u16, pressed: bool) {
            self.0.key(code, pressed);
        }
        pub fn leave(&mut self) {
            self.0.drag = None;
            if self.0.hover.take().is_some() {
                self.0.dirty = true;
            }
        }
    }
}

// ---------------------------------------------------------------- Hintergrund

/// Online-Galerie: ausgezeichnete Bilder von Wikimedia Commons (frei lizenziert)
const GAL_CATS: [(&str, &str); 6] = [
    ("Landschaften", "Featured_pictures_of_landscapes"),
    ("Berge", "Featured_pictures_of_mountains"),
    ("Seen", "Featured_pictures_of_lakes"),
    ("Abendrot", "Featured_pictures_of_sunsets"),
    ("Wälder", "Featured_pictures_of_forests"),
    ("Weltraum", "Featured_pictures_of_astronomy"),
];
const THUMB: (i32, i32) = (320, 180);
const CELL_W: f32 = 148.0;

#[derive(Clone)]
struct GalItem {
    title: String,
    thumb: String,
    full: String,
    artist: String,
    license: String,
}

enum GalMsg {
    List(usize, Result<Vec<GalItem>, String>),
    Thumb(String, Image),
    /// Hintergrundarbeit fertig (Liste samt Vorschaubildern, eigene Bilder)
    Done,
    Saved(Result<String, String>),
}

#[derive(Clone)]
enum WallCell {
    Builtin(&'static str),
    Local(String),
    Online(usize),
}

struct Gallery {
    cat: usize,
    items: Vec<GalItem>,
    loading: bool,
    error: Option<String>,
    local: Vec<String>,
    thumbs: std::collections::HashMap<String, Image>,
    cells: Vec<WallCell>,
    downloading: Option<usize>,
    pending: usize,
    tx: std::sync::mpsc::Sender<GalMsg>,
    rx: std::sync::mpsc::Receiver<GalMsg>,
}

impl Gallery {
    fn new() -> Gallery {
        let (tx, rx) = std::sync::mpsc::channel();
        Gallery { cat: 0, items: Vec::new(), loading: false, error: None, local: Vec::new(), thumbs: Default::default(), cells: Vec::new(), downloading: None, pending: 0, tx, rx }
    }
}

fn pictures_dir() -> String {
    format!("{}/Bilder", std::env::var("HOME").unwrap_or_else(|_| "/home/lucent".into()))
}

/// Eigene Bilder: ~/Bilder/Hintergründe und ~/Bilder (neueste zuerst)
fn local_wallpapers() -> Vec<String> {
    let base = pictures_dir();
    let mut v: Vec<(std::time::SystemTime, String)> = Vec::new();
    for dir in [format!("{base}/Hintergründe"), base.clone()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "jpg" | "jpeg" | "png") {
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                v.push((t, p.to_string_lossy().into_owned()));
            }
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p)| p).take(24).collect()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#039;", "'").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Adresse desselben Vorschaubilds in anderer Breite („…/330px-Name.jpg“ → „…/1920px-Name.jpg“)
fn thumb_at(url: &str, width: u32) -> Option<String> {
    let px = url.rfind("px-")?;
    let slash = url[..px].rfind('/')?;
    url[slash + 1..px].bytes().all(|b| b.is_ascii_digit()).then(|| format!("{}{width}{}", &url[..=slash], &url[px..]))
}

/// Welche Fassung laden, damit das Bild einen Bildschirm von `need` Punkten ohne Vergrößern
/// füllt? Feste Breiten liefert Wikimedia schnell aus, sonst das Original (None = zu klein).
fn gallery_source(thumb: &str, original: Option<&str>, size: (u32, u32), need: (u32, u32)) -> Option<String> {
    let fills = |w: u32| w >= need.0 && w as u64 * size.1 as u64 >= need.1 as u64 * size.0 as u64;
    if let Some(w) = [1920, 3840].into_iter().find(|&w| w < size.0 && fills(w)) {
        return thumb_at(thumb, w);
    }
    (fills(size.0) && size.0 as u64 * size.1 as u64 <= 40_000_000).then(|| original.map(String::from)).flatten()
}

/// Antwort der Commons-API in Bilder übersetzen (nur JPEGs, die den Bildschirm scharf füllen)
fn parse_gallery(text: &str, need: (u32, u32)) -> Result<Vec<GalItem>, String> {
    use lucent_ui::json::Json;
    let j = Json::parse(text)?;
    let Some(Json::Obj(pages)) = j.get("query").and_then(|q| q.get("pages")) else { return Err("Keine Bilder gefunden".into()) };
    let mut items = Vec::new();
    for (_, p) in pages {
        let Some(ii) = p.get("imageinfo").and_then(|i| i.arr().first()) else { continue };
        let num = |k: &str| match ii.get(k) {
            Some(Json::Num(n)) => *n as u32,
            _ => 0,
        };
        let size = (num("width"), num("height"));
        let (Some(thumb), Some("image/jpeg")) = (ii.str("thumburl"), ii.str("mime")) else { continue };
        let Some(full) = gallery_source(thumb, ii.str("url"), size, need) else { continue };
        let meta = |k: &str| ii.get("extmetadata").and_then(|m| m.get(k)).and_then(|m| m.str("value")).map(strip_tags).unwrap_or_default();
        let title = p.str("title").unwrap_or("").trim_start_matches("File:").to_string();
        items.push(GalItem { full, thumb: thumb.to_string(), artist: meta("Artist"), license: meta("LicenseShortName"), title });
    }
    items.sort_by(|a, b| a.title.cmp(&b.title));
    items.truncate(48);
    if items.is_empty() {
        return Err("Keine passenden Bilder gefunden".into());
    }
    Ok(items)
}

#[cfg(not(target_arch = "wasm32"))]
mod gal_net {
    use super::*;
    use std::io::Read;
    use std::sync::mpsc::Sender;

    const AGENT: (&str, &str) = ("user-agent", "VitreOS (Hintergrund-Galerie)");

    fn fetch(url: &str) -> Result<Vec<u8>, String> {
        let roots = lucent_crypto::x509::Roots::load(&std::env::var("SSL_CERT_FILE").unwrap_or_else(|_| lucent_fetch::ROOTS.into()));
        let (_, mut b) = lucent_fetch::get_with(url, &roots, &[AGENT])?;
        let mut d = Vec::new();
        b.read_to_end(&mut d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    fn thumb_of(img: &Image) -> Image {
        lucent_ui::wallpaper::cover(img, THUMB.0, THUMB.1)
    }

    /// Größe des Bildschirms (mindestens Full HD): so viele Punkte muss ein Bild haben
    pub fn screen() -> (u32, u32) {
        let (mut w, mut h) = (1920, 1080);
        if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
            for e in rd.flatten() {
                let modes = std::fs::read_to_string(e.path().join("modes")).unwrap_or_default();
                let size = modes.lines().next().and_then(|l| l.split_once('x')).map(|(a, b)| (a.parse().unwrap_or(0), b.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0)));
                if let Some((a, b)) = size {
                    w = w.max(a);
                    h = h.max(b);
                }
            }
        }
        (w, h)
    }

    pub fn list(cat: usize, tx: Sender<GalMsg>) {
        std::thread::spawn(move || {
            let url = format!(
                "https://commons.wikimedia.org/w/api.php?action=query&format=json&generator=categorymembers&gcmtitle=Category:{}&gcmtype=file&gcmlimit=120&prop=imageinfo&iiprop=url%7Csize%7Cmime%7Cextmetadata&iiurlwidth=320&iiextmetadatafilter=Artist%7CLicenseShortName",
                GAL_CATS[cat].1
            );
            let r = fetch(&url).and_then(|d| parse_gallery(&String::from_utf8_lossy(&d), screen()));
            let items = r.as_ref().map(|v| v.clone()).unwrap_or_default();
            let _ = tx.send(GalMsg::List(cat, r));
            for it in items {
                if let Ok(img) = fetch(&it.thumb).and_then(|d| lucent_ui::jpeg::decode(&d)) {
                    if tx.send(GalMsg::Thumb(it.thumb.clone(), thumb_of(&img))).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(GalMsg::Done);
        });
    }

    pub fn local_thumbs(paths: Vec<String>, tx: Sender<GalMsg>) {
        std::thread::spawn(move || {
            for p in paths {
                if let Ok(img) = lucent_ui::wallpaper::load_file(&p) {
                    let _ = tx.send(GalMsg::Thumb(p, thumb_of(&img)));
                }
            }
            let _ = tx.send(GalMsg::Done);
        });
    }

    /// Bild in ~/Bilder/Hintergründe speichern, mit Urheber und Lizenz daneben
    pub fn download(item: GalItem, tx: Sender<GalMsg>) {
        std::thread::spawn(move || {
            let r = (|| -> Result<String, String> {
                let d = fetch(&item.full)?;
                lucent_ui::jpeg::decode(&d).map_err(|e| format!("Bild unlesbar: {e}"))?;
                let dir = format!("{}/Hintergründe", pictures_dir());
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let stem: String = item.title.rsplit_once('.').map(|(s, _)| s).unwrap_or(&item.title).chars().map(|c| if c.is_alphanumeric() || " -_,".contains(c) { c } else { '_' }).take(80).collect();
                let path = format!("{dir}/{stem}.jpg");
                std::fs::write(&path, &d).map_err(|e| e.to_string())?;
                let credit = format!(
                    "{}\nUrheber: {}\nLizenz: {}\nQuelle: https://commons.wikimedia.org/wiki/File:{}\n",
                    item.title,
                    item.artist,
                    item.license,
                    item.title.replace(' ', "_")
                );
                let _ = std::fs::write(format!("{dir}/{stem}.txt"), credit);
                Ok(path)
            })();
            let _ = tx.send(GalMsg::Saved(r));
        });
    }
}

impl App {
    /// Seite „Hintergrund“ betreten: Vorschaubilder vorbereiten, Galerie laden
    fn open_wallpapers(&mut self) {
        let g = &mut self.gal;
        for (name, _) in lucent_ui::wallpaper::BUILTIN {
            if !g.thumbs.contains_key(*name) {
                g.thumbs.insert(name.to_string(), lucent_ui::wallpaper::builtin(name, THUMB.0, THUMB.1));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            g.local = local_wallpapers();
            let missing: Vec<String> = g.local.iter().filter(|p| !g.thumbs.contains_key(*p)).cloned().collect();
            if !missing.is_empty() {
                g.pending += 1;
                gal_net::local_thumbs(missing, g.tx.clone());
            }
            if g.items.is_empty() && !g.loading {
                self.load_gallery(self.gal.cat);
            }
        }
    }

    fn load_gallery(&mut self, cat: usize) {
        let g = &mut self.gal;
        g.cat = cat;
        g.items.clear();
        g.error = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            g.loading = true;
            g.pending += 1;
            gal_net::list(cat, g.tx.clone());
        }
        #[cfg(target_arch = "wasm32")]
        {
            g.error = Some("Die Online-Galerie gibt es nur auf dem Gerät.".into());
        }
        self.dirty = true;
    }

    fn gallery_busy(&self) -> bool {
        self.gal.pending > 0
    }

    fn poll_gallery(&mut self) {
        while let Ok(m) = self.gal.rx.try_recv() {
            self.dirty = true;
            match m {
                GalMsg::List(cat, r) => {
                    if cat == self.gal.cat {
                        self.gal.loading = false;
                        match r {
                            Ok(items) => self.gal.items = items,
                            Err(e) => self.gal.error = Some(e),
                        }
                    }
                }
                GalMsg::Thumb(k, img) => {
                    self.gal.thumbs.insert(k, img);
                }
                GalMsg::Done => self.gal.pending = self.gal.pending.saturating_sub(1),
                GalMsg::Saved(r) => {
                    self.gal.pending = self.gal.pending.saturating_sub(1);
                    self.gal.downloading = None;
                    match r {
                        Ok(path) => {
                            self.set("appearance.wallpaper", &path);
                            self.gal.local.retain(|p| *p != path);
                            self.gal.local.insert(0, path.clone());
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                self.gal.pending += 1;
                                gal_net::local_thumbs(vec![path], self.gal.tx.clone());
                            }
                            self.msg = Some(("Hintergrund gespeichert in ~/Bilder/Hintergründe".into(), true));
                        }
                        Err(e) => self.msg = Some((format!("Download fehlgeschlagen: {e}"), false)),
                    }
                }
            }
        }
    }

    fn click_wallpaper(&mut self, i: usize) {
        let Some(cell) = self.gal.cells.get(i).cloned() else { return };
        match cell {
            WallCell::Builtin(n) => self.set("appearance.wallpaper", n),
            WallCell::Local(p) => self.set("appearance.wallpaper", &p),
            WallCell::Online(i) => {
                if self.gal.downloading.is_some() {
                    return;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(it) = self.gal.items.get(i).cloned() {
                    self.gal.downloading = Some(i);
                    self.gal.pending += 1;
                    gal_net::download(it, self.gal.tx.clone());
                }
                let _ = i;
            }
        }
        self.dirty = true;
    }

    /// Ein Raster aus Vorschaubildern; gibt die Höhe zurück
    #[allow(clippy::too_many_arguments)]
    fn wall_grid(&mut self, cv: &mut Sc, x0: f32, cw: f32, y: f32, cells: Vec<(WallCell, String, String)>, pal: &Palette) -> f32 {
        let gap = 14.0;
        let cols = ((cw + gap) / (CELL_W + gap)).floor().max(1.0) as usize;
        let cellw = (cw - gap * (cols as f32 - 1.0)) / cols as f32;
        let cellh = cellw * 9.0 / 16.0;
        let rowh = cellh + 36.0;
        let cur = self.settings.get("appearance.wallpaper").to_string();
        let n = cells.len();
        for (k, (cell, label, key)) in cells.into_iter().enumerate() {
            let (cx, cy) = (x0 + (k % cols) as f32 * (cellw + gap), y + (k / cols) as f32 * rowh);
            let idx = self.gal.cells.len();
            let selected = match &cell {
                WallCell::Builtin(n) => cur == *n,
                WallCell::Local(p) => cur == *p,
                WallCell::Online(_) => false,
            };
            let busy = matches!(cell, WallCell::Online(i) if self.gal.downloading == Some(i));
            self.gal.cells.push(cell);
            let r = Rect::new(cx as i32, cy as i32, cellw as i32, cellh as i32);
            if selected {
                cv.fill_rrect_f(cx - 3.0, cy - 3.0, cellw + 6.0, cellh + 6.0, 11.0, &Paint::Solid(pal.accent), true);
            }
            match self.gal.thumbs.get(&key) {
                Some(img) => {
                    let pr = cv.r(r);
                    cv.cv.draw_image_scaled(img, pr, 1.0);
                }
                None => cv.fill_rrect_f(cx, cy, cellw, cellh, 8.0, &Paint::Solid(pal.hover), true),
            }
            if self.hover == Some(Hit::Wall(idx as u16)) || busy {
                cv.fill_rect(r, Color::BLACK.with_alpha(if busy { 0.45 } else { 0.15 }));
            }
            if busy {
                let t = "Lädt …";
                let tw = self.measure(t, 12.5, true);
                self.text(cv, cx + (cellw - tw) / 2.0, cy + cellh / 2.0 + 4.0, t, 12.5, Color::WHITE, true);
            }
            let l = self.regular.as_ref().map(|f| f.ellipsize(&label, 11.5, cellw)).unwrap_or(label);
            self.text(cv, cx, cy + cellh + 18.0, &l, 11.5, pal.text_dim, false);
            self.hits.push((r, Hit::Wall(idx as u16)));
        }
        n.div_ceil(cols) as f32 * rowh
    }

    fn draw_wallpapers(&mut self, cv: &mut Sc, x0: f32, cw: f32, mut y: f32, pal: &Palette) -> f32 {
        self.gal.cells.clear();
        let section = |app: &Self, cv: &mut Sc, y: f32, t: &str| app.text(cv, x0 + 4.0, y + 24.0, t, 13.0, pal.text_dim, true);
        section(self, cv, y, "Eingebaut");
        y += 36.0;
        let cells = lucent_ui::wallpaper::BUILTIN.iter().map(|(id, name)| (WallCell::Builtin(id), name.to_string(), id.to_string())).collect();
        y += self.wall_grid(cv, x0, cw, y, cells, pal);
        if !self.gal.local.is_empty() {
            section(self, cv, y, "Eigene Bilder");
            y += 36.0;
            let cells = self
                .gal
                .local
                .iter()
                .map(|p| {
                    let name = p.rsplit('/').next().unwrap_or(p).to_string();
                    (WallCell::Local(p.clone()), name, p.clone())
                })
                .collect();
            y += self.wall_grid(cv, x0, cw, y, cells, pal);
        }
        section(self, cv, y, "Galerie – Wikimedia Commons");
        y += 36.0;
        // Kategorien
        let mut x = x0;
        for (i, (name, _)) in GAL_CATS.iter().enumerate() {
            let bw = self.measure(name, 12.5, false) + 22.0;
            if x + bw > x0 + cw {
                x = x0;
                y += 34.0;
            }
            let on = i == self.gal.cat;
            let hov = self.hover == Some(Hit::GalCat(i as u8));
            let c = if on { pal.accent } else if hov { pal.hover } else { pal.card };
            cv.fill_rrect_f(x, y, bw, 28.0, 14.0, &Paint::Solid(c), true);
            self.text(cv, x + 11.0, y + 18.5, name, 12.5, if on { Color::WHITE } else { pal.text }, on);
            self.hits.push((Rect::new(x as i32, y as i32, bw as i32, 28), Hit::GalCat(i as u8)));
            x += bw + 8.0;
        }
        y += 44.0;
        if self.gal.loading {
            self.text(cv, x0 + 4.0, y + 14.0, "Lädt die Galerie …", 13.0, pal.text_dim, false);
            y += 30.0;
        } else if let Some(e) = self.gal.error.clone() {
            self.text(cv, x0 + 4.0, y + 14.0, &e, 13.0, pal.text_dim, false);
            y += 30.0;
        } else {
            let cells = self
                .gal
                .items
                .iter()
                .enumerate()
                .map(|(i, it)| {
                    let who = if it.artist.is_empty() { it.license.clone() } else { format!("{} · {}", it.artist, it.license) };
                    (WallCell::Online(i), who, it.thumb.clone())
                })
                .collect();
            y += self.wall_grid(cv, x0, cw, y, cells, pal);
        }
        let note = "Bilder: ausgezeichnete Fotos von Wikimedia Commons unter freien Lizenzen. Urheber und Lizenz stehen beim Bild und in der .txt-Datei neben dem gespeicherten Bild.";
        let lines = match &self.regular {
            Some(f) => {
                let mut out = vec![String::new()];
                for wd in note.split(' ') {
                    let cand = if out.last().unwrap().is_empty() { wd.to_string() } else { format!("{} {wd}", out.last().unwrap()) };
                    if f.measure(&cand, 11.5) > cw && !out.last().unwrap().is_empty() {
                        out.push(wd.to_string());
                    } else {
                        *out.last_mut().unwrap() = cand;
                    }
                }
                out
            }
            None => vec![note.to_string()],
        };
        for l in lines {
            self.text(cv, x0 + 4.0, y + 14.0, &l, 11.5, pal.text_dim, false);
            y += 17.0;
        }
        y + 10.0
    }
}

// ---------------------------------------------------------------- Bluetooth

#[derive(Clone, Debug)]
struct BtDev {
    mac: String,
    name: String,
    paired: bool,
    connected: bool,
    /// Schlüssel dauerhaft gespeichert (ohne ihn lehnt BlueZ Eingaben ab)
    bonded: bool,
    /// Der Kernel hat ein Eingabegerät dafür angelegt
    input: bool,
    /// Art laut BlueZ, z. B. „input-gaming“, „audio-headset“
    kind: String,
}

impl BtDev {
    /// Zustand in Worten
    fn state(&self) -> &'static str {
        let hid = self.kind.starts_with("input-");
        match (self.bonded, self.connected, hid, self.input) {
            (false, ..) => "Nicht vollständig gekoppelt – bitte neu koppeln",
            (_, false, true, _) => "Gespeichert · nicht verbunden (Gerät einschalten, dann verbindet es sich)",
            (_, false, ..) => "Gespeichert · nicht verbunden",
            (_, true, true, true) => "Verbunden · Eingaben kommen an",
            (_, true, true, false) => "Verbunden, aber ohne Eingaben – bitte trennen und neu verbinden",
            _ => "Verbunden",
        }
    }

    fn kind_name(&self) -> &'static str {
        match self.kind.as_str() {
            "input-gaming" => "Controller",
            "input-keyboard" => "Tastatur",
            "input-mouse" | "input-tablet" => "Maus",
            "phone" => "Telefon",
            "computer" => "Computer",
            k if k.starts_with("audio-") => "Audio",
            _ => "Gerät",
        }
    }
}

#[derive(Default)]
struct Bt {
    /// None = noch nie abgefragt
    adapter: Option<bool>,
    powered: bool,
    devices: Vec<BtDev>,
    /// Was gerade läuft („Suche …“, „Verbinde mit …“)
    busy: Option<String>,
    error: Option<String>,
    rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
}

// Angeschlossene Controller (USB und Bluetooth) mit Live-Test: zeigt, ob Tasten ankommen

#[derive(Default)]
struct Pads {
    list: Vec<Pad>,
    /// Nächste Suche nach neuen Geräten
    next: Option<std::time::Instant>,
}

struct Pad {
    name: String,
    event: String,
    last: String,
    file: Option<std::fs::File>,
}

/// Controller aus /proc/bus/input/devices: Name und eventN (Kernel meldet für sie auch „js“)
fn parse_pads(t: &str) -> Vec<(String, String)> {
    t.split("\n\n")
        .filter_map(|b| {
            let name = b.lines().find_map(|l| l.strip_prefix("N: Name="))?.trim_matches('"').to_string();
            let h: Vec<&str> = b.lines().find_map(|l| l.strip_prefix("H: Handlers="))?.split_whitespace().collect();
            // Bewegungssensoren und Touchpad des Controllers sind eigene Geräte
            let part = ["Motion Sensors", "Touchpad"].iter().any(|x| name.ends_with(x));
            let js = h.iter().any(|x| x.starts_with("js")) && !part;
            let ev = h.iter().find(|x| x.starts_with("event"))?;
            js.then(|| (name, ev.to_string()))
        })
        .collect()
}

fn pad_button(code: u16) -> String {
    match code {
        0x130 => "unten (A / Kreuz)".into(),
        0x131 => "rechts (B / Kreis)".into(),
        0x133 => "oben (Dreieck / X)".into(),
        0x134 => "links (Viereck / Y)".into(),
        0x136 => "L1".into(),
        0x137 => "R1".into(),
        0x138 => "L2".into(),
        0x139 => "R2".into(),
        0x13a => "Select / Create".into(),
        0x13b => "Start / Options".into(),
        0x13c => "PS / Home".into(),
        0x13d => "linker Stick".into(),
        0x13e => "rechter Stick".into(),
        c => format!("Nr. {}", c as i32 - 0x120),
    }
}

impl App {
    /// Neue Controller finden und Tasten lesen (nur auf der Seite „Bluetooth“)
    fn poll_pads(&mut self) {
        use std::io::Read;
        if self.page != Page::Bluetooth {
            self.pads = Pads::default();
            return;
        }
        let now = std::time::Instant::now();
        if self.pads.next.is_none_or(|t| now >= t) {
            self.pads.next = Some(now + std::time::Duration::from_secs(1));
            let found = parse_pads(&std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default());
            let same = found.len() == self.pads.list.len() && found.iter().zip(&self.pads.list).all(|(f, p)| f.1 == p.event && f.0 == p.name && p.file.is_some());
            if !same {
                self.pads.list = found
                    .into_iter()
                    .map(|(name, event)| {
                        #[cfg(unix)]
                        let file = {
                            use std::os::unix::fs::OpenOptionsExt;
                            std::fs::OpenOptions::new().read(true).custom_flags(lsys::O_NONBLOCK as i32).open(format!("/dev/input/{event}")).ok()
                        };
                        #[cfg(not(unix))]
                        let file = None;
                        let last = if file.is_some() { "Erkannt – drück eine Taste zum Testen" } else { "Erkannt, aber kein Zugriff auf die Eingaben" };
                        Pad { name, event, last: last.into(), file }
                    })
                    .collect();
                self.dirty = true;
            }
        }
        for p in &mut self.pads.list {
            let Some(f) = &mut p.file else { continue };
            // struct input_event (64 Bit): Zeit 16 Bytes, Art u16, Code u16, Wert i32
            let mut buf = [0u8; 24 * 64];
            while let Ok(n) = f.read(&mut buf) {
                if n < 24 {
                    break;
                }
                for e in buf[..n].chunks_exact(24) {
                    let (ty, code, val) = (u16::from_le_bytes([e[16], e[17]]), u16::from_le_bytes([e[18], e[19]]), i32::from_le_bytes([e[20], e[21], e[22], e[23]]));
                    let t = match (ty, code) {
                        (1, c) if val == 1 => format!("Funktioniert · Taste {}", pad_button(c)),
                        (3, 16 | 17) if val != 0 => "Funktioniert · Steuerkreuz".into(),
                        _ => continue,
                    };
                    if p.last != t {
                        p.last = t;
                        self.dirty = true;
                    }
                }
            }
        }
    }
}

fn parse_bt(out: &str, bt: &mut Bt) {
    bt.devices.clear();
    for l in out.lines() {
        if let Some(v) = l.strip_prefix("adapter=") {
            bt.adapter = Some(v == "1");
        } else if let Some(v) = l.strip_prefix("strom=") {
            bt.powered = v == "1";
        } else if let Some(v) = l.strip_prefix("geraet=") {
            let f: Vec<&str> = v.splitn(7, '\t').collect();
            if f.len() == 7 {
                let on = |i: usize| f[i] == "1";
                bt.devices.push(BtDev { mac: f[0].into(), paired: on(1), connected: on(2), bonded: on(3), input: on(4), kind: f[5].into(), name: f[6].into() });
            }
        }
    }
    bt.devices.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

impl App {
    /// `lucent-box bt …` im Hintergrund
    fn bt_run(&mut self, args: Vec<String>, label: String) {
        if self.bt.rx.is_some() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            let bin = box_bin();
            std::thread::spawn(move || {
                let r = Command::new(bin).arg("bt").args(&args).stdin(Stdio::null()).output();
                let _ = tx.send(match r {
                    Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
                    Ok(o) => {
                        let e = String::from_utf8_lossy(&o.stderr).into_owned();
                        Err(e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Fehler").trim_start_matches("lucent-box: ").to_string())
                    }
                    Err(e) => Err(e.to_string()),
                });
            });
            self.bt.rx = Some(rx);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = args;
        self.bt.busy = Some(label);
        self.bt.error = None;
        self.dirty = true;
    }

    fn bt_busy(&self) -> bool {
        self.bt.rx.is_some()
    }

    fn poll_bt(&mut self) {
        let Some(rx) = &self.bt.rx else { return };
        let Ok(r) = rx.try_recv() else { return };
        self.bt.rx = None;
        self.bt.busy = None;
        match r {
            Ok(out) => parse_bt(&out, &mut self.bt),
            Err(e) => {
                self.bt.error = Some(e);
                if self.bt.adapter.is_none() {
                    self.bt.adapter = Some(true);
                }
            }
        }
        self.dirty = true;
    }

    fn bt_action(&mut self, a: Action) {
        let (args, label): (Vec<&str>, String) = match &a {
            Action::BtPower(on) => (vec![if *on { "an" } else { "aus" }], if *on { "Schalte ein …" } else { "Schalte aus …" }.into()),
            Action::BtScan => (vec!["suchen"], "Suche Geräte (10 Sekunden) …".into()),
            Action::BtPair(m) => (vec!["koppeln", m], "Kopple … (kann bis zu einer Minute dauern)".into()),
            Action::BtConnect(m) => (vec!["verbinden", m], "Verbinde …".into()),
            Action::BtDisconnect(m) => (vec!["trennen", m], "Trenne …".into()),
            Action::BtRemove(m) => (vec!["entfernen", m], "Entferne …".into()),
            _ => return,
        };
        let args = args.into_iter().map(String::from).collect();
        self.bt_run(args, label);
    }

    fn bt_groups(&mut self) -> Vec<Group> {
        use Ctl::*;
        let mut groups = Vec::new();
        let mut rows = Vec::new();
        match self.bt.adapter {
            None => rows.push(row("Bluetooth", Text(self.bt.busy.clone().unwrap_or_else(|| "Lädt …".into())))),
            Some(false) => rows.push(row("Bluetooth", Text("Kein Bluetooth-Adapter gefunden".into()))),
            Some(true) => {
                let i = self.add_action(Action::BtPower(!self.bt.powered));
                let state = if self.bt.powered { "Eingeschaltet" } else { "Ausgeschaltet" };
                rows.push(row2("Bluetooth", state, Act(if self.bt.powered { "Ausschalten" } else { "Einschalten" }.into(), i)));
                if let Some(b) = &self.bt.busy {
                    rows.push(row("Status", Text(b.clone())));
                } else {
                    let i = self.add_action(Action::BtScan);
                    rows.push(row2("Neues Gerät koppeln", "Gerät in den Kopplungsmodus bringen, dann suchen", Act("Suchen".into(), i)));
                }
                if let Some(e) = &self.bt.error {
                    rows.push(row2("Fehler", e.clone(), Text(String::new())));
                }
            }
        }
        groups.push(Group { title: "Bluetooth", rows });
        let pads = self.pads.list.iter().map(|p| row2(p.name.clone(), p.last.clone(), Text(String::new()))).collect::<Vec<_>>();
        let pads = if pads.is_empty() { vec![row2("Kein Controller erkannt", "Per USB-Kabel anschließen oder über Bluetooth koppeln", Text(String::new()))] } else { pads };
        groups.push(Group { title: "Controller testen", rows: pads });
        if self.bt.adapter != Some(true) {
            return groups;
        }
        let devs = self.bt.devices.clone();
        let idle = self.bt.busy.is_none();
        let mut mine = Vec::new();
        for d in devs.iter().filter(|d| d.paired) {
            let (label, act) = match (d.bonded, d.connected) {
                (false, _) => ("Neu koppeln", Action::BtPair(d.mac.clone())),
                (_, true) => ("Trennen", Action::BtDisconnect(d.mac.clone())),
                _ => ("Verbinden", Action::BtConnect(d.mac.clone())),
            };
            let i = self.add_action(act);
            let del = self.add_action(Action::BtRemove(d.mac.clone()));
            mine.push(row2(d.name.clone(), d.state(), Tools(vec![(label, idle.then_some(i)), ("Vergessen", idle.then_some(del))])));
        }
        if mine.is_empty() {
            mine.push(row2("Noch keine", "Gekoppelte Geräte bleiben hier gespeichert, auch nach einem Neustart", Text(String::new())));
        }
        groups.push(Group { title: "Gekoppelte Geräte", rows: mine });
        let mut near = Vec::new();
        for d in devs.iter().filter(|d| !d.paired) {
            let i = self.add_action(Action::BtPair(d.mac.clone()));
            near.push(row2(d.name.clone(), format!("{} · neu, noch nicht gekoppelt", d.kind_name()), Tools(vec![("Koppeln", idle.then_some(i))])));
        }
        if !near.is_empty() {
            groups.push(Group { title: "Neue Geräte in der Nähe", rows: near });
        }
        groups
    }
}

// ---------------------------------------------------------------- Leiste

const BAR_DEFAULT: &str = "logo,workspaces,sep,apps,sep,tray,clipboard,control,sep,clock";
const BAR_MODULES: &[&str] = &["logo", "workspaces", "apps", "search", "tray", "clipboard", "control", "clock", "power", "sep"];

fn bar_layout(s: &Settings) -> Vec<String> {
    lucent_ui::settings::bar_modules(s).into_iter().filter(|m| BAR_MODULES.contains(&m.as_str())).collect()
}

fn module_name(m: &str) -> (&'static str, &'static str) {
    match m {
        "logo" => ("Logo", "Öffnet das Menü"),
        "workspaces" => ("Arbeitsflächen", "Punkte für die vier Arbeitsflächen"),
        "apps" => ("Apps", "Angeheftete und geöffnete Apps (unten auswählen)"),
        "search" => ("Suche", "Lupe, öffnet die Suche"),
        "tray" => ("Hintergrund-Apps", "Pfeil mit laufenden Apps ohne Fenster"),
        "clipboard" => ("Zwischenablage", "Verlauf des Kopierten (auch mit Super + V)"),
        "control" => ("Kontrollzentrum", "WLAN, Bluetooth, Ton, Helligkeit; Mausrad ändert die Lautstärke"),
        "clock" => ("Uhr", "Datum und Uhrzeit, öffnet die Mitteilungen"),
        "power" => ("Energie", "Ausschalten, Neustart, Sperren"),
        _ => ("Trennstrich", "Feiner Strich zwischen Gruppen"),
    }
}

fn design_row() -> Row {
    row2("Aufbau", "Klassisch: eine Leiste für alles", Ctl::Seg("bar.design", &[("menu", "Menüleiste + Dock"), ("classic", "Klassisch")]))
}

fn clock_group() -> Group {
    Group { title: "Uhr", rows: vec![row("Datum anzeigen", Ctl::Switch("bar.clock_date")), row("Sekunden anzeigen", Ctl::Switch("bar.seconds"))] }
}

/// Installierte Apps (ID, Name, von sich aus angeheftet) aus den .app-Dateien
fn bar_apps() -> Vec<(String, String, bool)> {
    let mut v = Vec::new();
    for dir in ["/usr/share/lucent/apps", "/data/box/apps"] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "app") {
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let mut name = id.clone();
                let mut pinned = false;
                for l in text.lines() {
                    if let Some((k, val)) = l.split_once('=') {
                        match k.trim() {
                            "name" => name = val.trim().to_string(),
                            "pinned" => pinned = val.trim() == "true",
                            _ => {}
                        }
                    }
                }
                v.push((id, name, pinned));
            }
        }
    }
    if v.is_empty() {
        // Vorschau / Browser: die eingebauten Apps
        for (id, name) in [("terminal", "Terminal"), ("settings", "Einstellungen"), ("files", "Dateien"), ("monitor", "System-Monitor")] {
            v.push((id.into(), name.into(), id != "monitor"));
        }
    }
    if cfg!(target_arch = "aarch64") || v.iter().any(|a| a.0 == "box-steam") {
        v.retain(|a| a.0 != "steam");
    }
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    v
}

/// Angeheftete Apps in Reihenfolge (wie die Leiste sie zeigt)
fn pinned_apps(s: &Settings, apps: &[(String, String, bool)]) -> Vec<String> {
    let list = s.get("bar.pinned");
    if list.is_empty() {
        return apps.iter().filter(|a| a.2).map(|a| a.0.clone()).collect();
    }
    list.split(',').map(|x| x.trim().to_string()).filter(|x| apps.iter().any(|a| &a.0 == x)).collect()
}

// ---------------------------------------------------------------------------
// Store: Flathub durchsuchen, Apps installieren (Flatpak im Arch-Container)

#[derive(Clone)]
struct StoreApp {
    id: String,
    name: String,
    summary: String,
    icon: String,
}

enum StoreMsg {
    /// (Suchnummer, Ergebnis)
    List(u64, Result<Vec<StoreApp>, String>),
    Info(StoreApp),
    Icon(String, Image),
    /// (Container bereit, Flatpak da, installierte IDs)
    Status(bool, bool, Vec<String>),
    Done,
}

struct Store {
    items: Vec<StoreApp>,
    searched: bool,
    loading: bool,
    error: Option<String>,
    seq: u64,
    icons: std::collections::HashMap<String, std::rc::Rc<Image>>,
    asked: std::collections::HashSet<String>,
    names: std::collections::HashMap<String, StoreApp>,
    installed: Vec<String>,
    /// None = Status wird noch gelesen
    state: Option<(bool, bool)>,
    pending: usize,
    tx: std::sync::mpsc::Sender<StoreMsg>,
    rx: std::sync::mpsc::Receiver<StoreMsg>,
}

impl Store {
    fn new() -> Store {
        let (tx, rx) = std::sync::mpsc::channel();
        Store {
            items: Vec::new(),
            searched: false,
            loading: false,
            error: None,
            seq: 0,
            icons: Default::default(),
            asked: Default::default(),
            names: Default::default(),
            installed: Vec::new(),
            state: None,
            pending: 0,
            tx,
            rx,
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.names.get(id).map(|a| a.name.clone()).unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string())
    }

    fn spawn(&mut self, f: impl FnOnce(std::sync::mpsc::Sender<StoreMsg>) + Send + 'static) {
        let tx = self.tx.clone();
        self.pending += 1;
        std::thread::spawn(move || {
            f(tx.clone());
            let _ = tx.send(StoreMsg::Done);
        });
    }

    fn want_icon(&mut self, app: &StoreApp) {
        if app.icon.is_empty() || !self.asked.insert(app.id.clone()) {
            return;
        }
        let (id, url) = (app.id.clone(), app.icon.clone());
        self.spawn(move |tx| {
            if let Some(img) = store_net::fetch(&url).ok().and_then(|d| lucent_ui::png::decode(&d)) {
                let _ = tx.send(StoreMsg::Icon(id, img));
            }
        });
    }
}

/// „Zuletzt geprüft: vor 5 Minuten“ aus Unix-Sekunden
fn checked_ago(secs: &str) -> String {
    let Ok(t) = secs.parse::<u64>() else { return String::new() };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(t);
    let d = now.saturating_sub(t);
    let when = match d {
        0..=59 => "gerade eben".to_string(),
        60..=3599 => format!("vor {} Min.", d / 60),
        _ => format!("vor {} Std.", d / 3600),
    };
    format!("Zuletzt geprüft: {when}")
}

/// Im Browser (wasm) gibt es keinen Store
#[cfg(target_arch = "wasm32")]
mod store_net {
    use super::StoreApp;
    pub fn fetch(_: &str) -> Result<Vec<u8>, String> {
        Err("nicht verfügbar".into())
    }
    pub fn list(_: &str) -> Result<Vec<StoreApp>, String> {
        Err("nicht verfügbar".into())
    }
    pub fn info(_: &str) -> Option<StoreApp> {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod store_net {
    use super::StoreApp;
    use lucent_ui::json::Json;
    use std::io::Read;

    const BASE: &str = "https://flathub.org/api/v2";
    const AGENT: (&str, &str) = ("user-agent", "VitreOS (Store)");

    fn roots() -> lucent_crypto::x509::Roots {
        lucent_crypto::x509::Roots::load(&std::env::var("SSL_CERT_FILE").unwrap_or_else(|_| lucent_fetch::ROOTS.into()))
    }

    pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
        let (_, mut b) = lucent_fetch::get_with(url, &roots(), &[AGENT])?;
        let mut d = Vec::new();
        b.read_to_end(&mut d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    fn app(j: &Json) -> Option<StoreApp> {
        let id = j.str("app_id").or_else(|| j.str("id"))?.to_string();
        if !super::valid_flat_id(&id) {
            return None;
        }
        Some(StoreApp {
            name: j.str("name").unwrap_or(&id).to_string(),
            summary: j.str("summary").unwrap_or("").to_string(),
            icon: j.str("icon").filter(|u| u.starts_with("https://")).unwrap_or("").to_string(),
            id,
        })
    }

    fn hits(text: &str) -> Result<Vec<StoreApp>, String> {
        let j = Json::parse(text)?;
        Ok(j.get("hits").map(|h| h.arr().iter().filter_map(app).collect()).unwrap_or_default())
    }

    /// Beliebte Apps (leere Suche) oder Suchtreffer
    pub fn list(query: &str) -> Result<Vec<StoreApp>, String> {
        let text = if query.is_empty() {
            String::from_utf8_lossy(&fetch(&format!("{BASE}/collection/popular?page=1&per_page=40"))?).into_owned()
        } else {
            let body = Json::obj(vec![("query", Json::s(query))]).dump();
            let mut b = lucent_fetch::post(&format!("{BASE}/search"), &roots(), &[AGENT, ("content-type", "application/json")], body.as_bytes()).map_err(|(c, e)| if c > 0 { format!("Flathub antwortet mit {c}") } else { e })?;
            let mut d = String::new();
            b.read_to_string(&mut d).map_err(|e| e.to_string())?;
            d
        };
        hits(&text)
    }

    /// Angaben zu einer installierten App
    pub fn info(id: &str) -> Option<StoreApp> {
        let d = fetch(&format!("{BASE}/appstream/{id}")).ok()?;
        let j = Json::parse(&String::from_utf8_lossy(&d)).ok()?;
        let mut a = app(&j).or_else(|| Some(StoreApp { id: id.to_string(), name: j.str("name")?.to_string(), summary: String::new(), icon: String::new() }))?;
        if a.icon.is_empty() {
            a.icon = j.str("icon").filter(|u| u.starts_with("https://")).unwrap_or("").to_string();
        }
        Some(a)
    }
}

fn valid_flat_id(id: &str) -> bool {
    id.split('.').count() >= 2 && id.len() < 256 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

impl App {
    fn pages(&self) -> &'static [(Page, &'static str)] {
        if self.store_mode {
            &STORE_PAGES
        } else {
            &PAGES
        }
    }

    fn store_busy(&self) -> bool {
        self.store.pending > 0
    }

    /// Status (Container, Flatpak, installierte Apps) neu lesen; beim ersten Mal beliebte Apps laden
    fn store_open(&mut self) {
        self.store.spawn(|tx| {
            let out = Command::new(box_bin()).args(["flathub", "status"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            let (mut c, mut f, mut ids) = (false, false, Vec::new());
            for l in text.lines() {
                match l.split_once('=') {
                    Some(("container", v)) => c = v == "ja",
                    Some(("flatpak", v)) => f = v == "ja",
                    Some(("app", v)) if valid_flat_id(v) => ids.push(v.to_string()),
                    _ => {}
                }
            }
            let _ = tx.send(StoreMsg::Status(c, f, ids));
        });
        if !self.store.searched && self.store.items.is_empty() && !self.store.loading {
            self.store_load(String::new());
        }
    }

    fn store_search(&mut self) {
        let q = self.fields[9].trim().to_string();
        self.store.searched = !q.is_empty();
        self.store_load(q);
    }

    fn store_load(&mut self, q: String) {
        self.store.seq += 1;
        let seq = self.store.seq;
        self.store.loading = true;
        self.store.error = None;
        self.dirty = true;
        self.store.spawn(move |tx| {
            let _ = tx.send(StoreMsg::List(seq, store_net::list(&q)));
        });
    }

    fn poll_store(&mut self) {
        while let Ok(m) = self.store.rx.try_recv() {
            self.dirty = true;
            match m {
                StoreMsg::List(seq, r) if seq == self.store.seq => {
                    self.store.loading = false;
                    match r {
                        Ok(items) => {
                            for a in &items {
                                self.store.names.insert(a.id.clone(), a.clone());
                            }
                            self.store.items = items;
                        }
                        Err(e) => self.store.error = Some(e),
                    }
                    self.glide.set(0.0);
                }
                StoreMsg::List(..) => {}
                StoreMsg::Info(a) => {
                    self.store.want_icon(&a);
                    self.store.names.insert(a.id.clone(), a);
                }
                StoreMsg::Icon(id, img) => {
                    self.store.icons.insert(id, std::rc::Rc::new(img));
                }
                StoreMsg::Status(c, f, ids) => {
                    self.store.state = Some((c, f));
                    for id in &ids {
                        if !self.store.names.contains_key(id) && self.store.asked.insert(format!("info:{id}")) {
                            let id = id.clone();
                            self.store.spawn(move |tx| {
                                if let Some(a) = store_net::info(&id) {
                                    let _ = tx.send(StoreMsg::Info(a));
                                }
                            });
                        }
                    }
                    self.store.installed = ids;
                }
                StoreMsg::Done => self.store.pending = self.store.pending.saturating_sub(1),
            }
        }
    }

    fn store_row(&mut self, id: &str, installed_page: bool) -> Row {
        use Ctl::*;
        let app = self.store.names.get(id).cloned().unwrap_or(StoreApp { id: id.to_string(), name: self.store.name_of(id), summary: String::new(), icon: String::new() });
        self.store.want_icon(&app);
        let busy = self.job.is_some();
        let inst = self.store.installed.iter().any(|i| i == id);
        let ctl = if inst {
            let run = self.add_action(Action::FlatRun(id.to_string()));
            let rm = self.add_action(Action::FlatRemove(id.to_string()));
            Tools(vec![("Öffnen", Some(run)), ("Entfernen", (!busy).then_some(rm))])
        } else if busy {
            Tools(vec![("Installieren", None)])
        } else {
            Act("Installieren".into(), self.add_action(Action::FlatInstall(id.to_string())))
        };
        let sub = if installed_page && app.summary.is_empty() { id.to_string() } else { app.summary.clone() };
        Row { icon: self.store.icons.get(id).cloned(), label: app.name, sub, ctl }
    }

    fn store_groups(&mut self, installed_page: bool) -> Vec<Group> {
        use Ctl::*;
        let mut groups = Vec::new();
        let state = self.job_rows();
        if !state.is_empty() {
            groups.push(Group { title: "Status", rows: state });
        }
        let Some((container, flatpak)) = self.store.state else {
            groups.push(Group { title: "Flathub", rows: vec![row("Wird geprüft …", Text(String::new()))] });
            return groups;
        };
        if !container || !flatpak {
            let mut rows = Vec::new();
            if !container {
                let i = self.add_action(Action::Setup);
                rows.push(row2("Arch-Container einrichten", "Flathub-Apps laufen darin – einmalig, lädt etwa 1 GB", Act("Einrichten".into(), i)));
            } else {
                let i = self.add_action(Action::FlatSetup);
                rows.push(row2("Flathub einrichten", "Installiert Flatpak im Arch-Container und verbindet Flathub", Act("Einrichten".into(), i)));
                if self.has_pw == Some(true) {
                    rows.push(row("Dein Passwort", Input(4, "Passwort")));
                }
            }
            groups.push(Group { title: "Einmal einrichten", rows });
        }
        if installed_page {
            let ids = self.store.installed.clone();
            let mut rows: Vec<Row> = ids.iter().map(|id| self.store_row(id, true)).collect();
            if rows.is_empty() {
                rows.push(row2("Noch keine Flathub-Apps", "Unter „Flathub“ suchen und installieren", Text(String::new())));
            } else if self.job.is_none() {
                let i = self.add_action(Action::FlatUpdate);
                rows.insert(0, row2("Alle aktualisieren", "Holt neue Versionen aller Flathub-Apps", Act("Aktualisieren".into(), i)));
            }
            groups.push(Group { title: "Flathub-Apps", rows });
            return groups;
        }
        let i = self.add_action(Action::FlatSearch);
        groups.push(Group { title: "Suche", rows: vec![row("Suchen", Input(9, "z. B. GIMP, Spotify, VLC")), row("", Act("Suchen".into(), i))] });
        let title = if self.store.searched { "Treffer" } else { "Beliebt auf Flathub" };
        let mut rows = Vec::new();
        if self.store.loading {
            rows.push(row("Lädt …", Text(String::new())));
        } else if let Some(e) = &self.store.error {
            rows.push(row2("Flathub nicht erreichbar", e.clone(), Text(String::new())));
        } else if self.store.items.is_empty() {
            rows.push(row("Keine Treffer", Text(String::new())));
        } else {
            let ids: Vec<String> = self.store.items.iter().map(|a| a.id.clone()).collect();
            rows = ids.iter().map(|id| self.store_row(id, false)).collect();
        }
        groups.push(Group { title, rows });
        groups
    }
}

#[cfg(test)]
mod bt_tests {
    use super::*;

    #[test]
    fn geraete_lesen() {
        let mut bt = Bt::default();
        parse_bt("strom=1\ngeraet=AA:BB:CC:DD:EE:FF\t1\t1\t1\t1\tinput-gaming\tDualSense Wireless Controller\ngeraet=AA:BB:CC:DD:EE:00\t1\t1\t0\t0\tinput-gaming\tPad\n", &mut bt);
        assert_eq!(bt.devices.len(), 2);
        assert_eq!(bt.devices[0].state(), "Verbunden · Eingaben kommen an");
        assert!(bt.devices[1].state().contains("neu koppeln"));
    }

    #[test]
    fn controller_finden() {
        let t = "I: Bus=0005\nN: Name=\"DualSense Wireless Controller\"\nU: Uniq=aa:bb\nH: Handlers=event20 js0 \n\nI: Bus=0005\nN: Name=\"DualSense Wireless Controller Motion Sensors\"\nH: Handlers=event21 js1 \n\nN: Name=\"AT Keyboard\"\nH: Handlers=sysrq kbd event0 \n\n";
        assert_eq!(parse_pads(t), vec![("DualSense Wireless Controller".to_string(), "event20".to_string())]);
    }
}
